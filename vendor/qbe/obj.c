/* The object under construction: sections, symbols and relocations,
 * and the layout of a function's jumps. */
#include "all.h"

typedef struct Buf Buf;
typedef struct Frag Frag;
typedef struct Slot Slot;
typedef struct Fix Fix;

struct Buf {
	uchar *p;
	size_t n, cap;
};

/* a place in a function where the length depends on the layout; the
 * bytes between two of them do not */
struct Frag {
	enum { FJmp, FJcc, FCbz, FTbz, FAlign, FJpad, FLbl, FCold } type;
	uchar cc;
	uchar far; /* the jump takes a longer form */
	uchar reg; /* for FCbz / FTbz: arm64 reg 0..30 */
	uchar fuse; /* for FJcc: the bytes of what it tests */
	uchar aux; /* FCbz: bit0=wide, bit1=nz; FTbz: bit0..5=bit, bit7=nz */
	uint blk;
	uint pos;  /* in code */
	uint adr;  /* in the function, or Apart | in its cold part */
	uint loop; /* for FAlign: how far its loop's last jump is, or 0 */
	uint pad;  /* for FAlign and FJpad: its bytes */
};

/* four bytes that become the distance from here to a jump table */
struct Fix {
	uint pos; /* in code */
	uint jt;
};

struct Slot {
	uint64_t key; /* 0 if free */
	uint32_t val;
};

enum {
	FnAlign = 16,
	Window = 32, /* see looppad() */
	Line = 64,   /* of the cache: processors fetch code by it */
	MaxLoop = 4 * Window,
	SCst = 1 << 8, /* the symbol of a constant in the pool */
	MaxPass = 16,
};

#define Apart 0x80000000u

static THREAD Buf sec[QBE_NSEC];
static THREAD uint32_t secalign[QBE_NSEC];
static THREAD QbeSym *sym;
static THREAD size_t nsym, capsym;
static THREAD QbeRel *rel;
static THREAD size_t nrel, caprel;
static THREAD QbeLoc *loc;
static THREAD size_t nloc, caploc;
static THREAD QbeLoc *cloc;
static THREAD size_t ncloc, capcloc;
static THREAD Slot *tbl;  /* symbols by sort and id */
static THREAD size_t captbl;

/* of the function */
static THREAD Buf code;
static THREAD int inloop; /* see codeloop() */
static THREAD size_t lastins; /* where its last instruction starts */
static THREAD Frag *frag;
static THREAD size_t nfrag, capfrag;
static THREAD Fix *fix;
static THREAD size_t nfix, capfix;
static THREAD uint *adr;  /* of the blocks */
static THREAD size_t capadr;
static THREAD uint *stub; /* arm64: of a cold block, the number of its stub, or 0 */
static THREAD size_t capstub;
static THREAD uint nstub;
static THREAD size_t rel0; /* its first relocation */
static THREAD size_t loc0; /* and location */
static THREAD uint locframed; /* QBE_FRAMED or 0 */
static THREAD uint framesz;

static void *
grow(void *p, size_t *cap, size_t n, size_t esz)
{
	size_t c;

	if (n <= *cap)
		return p;
	c = *cap ? *cap : 64;
	while (c < n)
		c *= 2;
	p = realloc(p, c * esz);
	if (!p)
		die("out of memory");
	*cap = c;
	return p;
}

/* room for n more bytes */
static uchar *
need(Buf *b, size_t n)
{
	b->p = grow(b->p, &b->cap, b->n + n, 1);
	return b->p + b->n;
}

static uint64_t
hash64(uint64_t k)
{
	k *= 0x9e3779b97f4a7c15;
	return k ^ k >> 32;
}

/* the entry of a symbol, by its sort and its id */
static uint32_t
symfor(uint sort, uint32_t id, char *name)
{
	uint64_t k;
	size_t h, i, n;
	Slot *old;

	if (2 * nsym >= captbl) {
		old = tbl;
		n = captbl;
		captbl = n ? 2*n : 1024;
		tbl = emalloc(captbl * sizeof *tbl);
		for (i=0; i<n; i++)
			if (old[i].key) {
				h = hash64(old[i].key) & (captbl-1);
				while (tbl[h].key)
					h = (h+1) & (captbl-1);
				tbl[h] = old[i];
			}
		free(old);
	}
	k = (uint64_t)(sort + 1) << 32 | id;
	h = hash64(k) & (captbl-1);
	for (; tbl[h].key; h=(h+1) & (captbl-1))
		if (tbl[h].key == k)
			return tbl[h].val;
	sym = grow(sym, &capsym, nsym+1, sizeof *sym);
	sym[nsym] = (QbeSym){.name = name, .id = id, .global = sort != SCst};
	tbl[h] = (Slot){k, nsym};
	return nsym++;
}

static uint32_t
named(uint32_t id)
{
	return symfor(0, id, symname(id));
}

uint32_t
objref(Sym s)
{
	if (s.type == SPool)
		return objconst(s.id);
	return named(s.id);
}

/* constant n of the pool */
uint32_t
objconst(int n)
{
	return symfor(SCst, n, 0);
}

static void
define(uint32_t n, int s, uint64_t off, uint64_t size, int global)
{
	if (sym[n].sec != QBE_UNDEF)
		err("symbol %s (%"PRIu32") defined twice",
			sym[n].name ? sym[n].name : "", sym[n].id);
	sym[n].sec = s;
	sym[n].off = off;
	sym[n].size = size;
	sym[n].global = global;
}

static void
addrel(int s, uint64_t off, int kind, uint32_t n, int64_t add)
{
	rel = grow(rel, &caprel, nrel+1, sizeof *rel);
	rel[nrel++] = (QbeRel){
		.off = off, .add = add, .sym = n, .sec = s, .kind = kind
	};
}

/* bytes of the function */

uchar *
codeneed(int n)
{
	lastins = code.n;
	return need(&code, n);
}

void
codeput(uchar *end)
{
	code.n = end - code.p;
}

/* a relocation off bytes from here */
void
coderel(int off, int kind, uint32_t n, int64_t add)
{
	addrel(QBE_TEXT, code.n + off, kind, n, add);
}

/* the code that follows is of line */
void
codeloc(uint line)
{
	loc = grow(loc, &caploc, nloc+1, sizeof *loc);
	loc[nloc++] = (QbeLoc){.off = code.n, .loc = line | locframed};
}

/* the code that follows has the function's frame, or not, although the
 * function does not start by making it */
void
codeframed(int yes)
{
	uint line;

	line = nloc > loc0 ? loc[nloc-1].loc & ~QBE_FRAMED : QBE_NOLOC;
	locframed = yes ? QBE_FRAMED : 0;
	codeloc(line);
}

static void
addfrag(Frag f)
{
	frag = grow(frag, &capfrag, nfrag+1, sizeof *frag);
	f.pos = code.n;
	frag[nfrag++] = f;
}

/* the code that follows is in a loop */
void
codeloop(int yes)
{
	inloop = yes;
}

/* a jump in a loop is not in two windows, nor is what it tests in another */
static void
padjump(uint fuse)
{
	if (inloop) {
		addfrag((Frag){.type = FJpad});
		frag[nfrag-1].pos -= fuse;
	}
}

void
codejmp(uint blk)
{
	padjump(0);
	addfrag((Frag){.type = FJmp, .blk = blk});
}

/* the bytes from the stack pointer to the return address, once the function
 * has made its frame */
void
codeframe(uint size)
{
	framesz = size;
}

/* the code that follows is the function's cold part, and has its frame or
 * not */
void
codecold(int yes)
{
	addfrag((Frag){.type = FCold});
	codeframed(yes);
}

/* cc is the number of the condition */
void
codejcc(int cc, uint blk)
{
	uint n;

	n = code.n - lastins;
	if (nfrag && frag[nfrag-1].pos > lastins)
		n = 0;
	padjump(n);
	addfrag((Frag){.type = FJcc, .cc = cc, .fuse = n, .blk = blk});
}

void
codecbz(int wide, int nz, int reg, uint blk)
{
	addfrag((Frag){.type = FCbz, .reg = reg, .aux = (wide ? 1 : 0) | (nz ? 2 : 0), .blk = blk});
}

void
codetbz(int nz, int reg, uint bit, uint blk)
{
	addfrag((Frag){.type = FTbz, .reg = reg, .aux = (uchar)(bit | (nz ? 0x80 : 0)), .blk = blk});
}

void
codelbl(uint blk)
{
	addfrag((Frag){.type = FLbl, .blk = blk});
}

/* align the loop at block blk */
void
codealign(uint blk)
{
	addfrag((Frag){.type = FAlign, .blk = blk});
}

/* the last 4 bytes (amd64) or 8 bytes (arm64: adrp+add) are those of the
 * address of jump table n */
void
codejtbl(uint n)
{
	fix = grow(fix, &capfix, nfix+1, sizeof *fix);
	fix[nfix++] = (Fix){.pos = code.n - (T.arm64 ? 8 : 4), .jt = n};
}

static uchar *
put32(uchar *p, int32_t d);

static uchar *
nops(uchar *p, uint n)
{
	static const uchar t[] = {
		/* the last n bytes, but for n <= 8 */
		0x66, 0x66, 0x2e, 0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0,
	};
	static const uchar s[9][9] = {
		{0}, {0x90}, {0x66, 0x90}, {0x0f, 0x1f, 0x00},
		{0x0f, 0x1f, 0x40, 0}, {0x0f, 0x1f, 0x44, 0, 0},
		{0x66, 0x0f, 0x1f, 0x44, 0, 0},
		{0x0f, 0x1f, 0x80, 0, 0, 0, 0},
		{0x0f, 0x1f, 0x84, 0, 0, 0, 0, 0},
	};
	uint k;

	if (T.arm64) {
		assert((n & 3) == 0);
		for (; n; n -= 4)
			p = put32(p, (int32_t)0xd503201fu); /* nop */
		return p;
	}
	for (; n; n-=k, p+=k) {
		k = n > 11 ? 11 : n;
		if (k <= 8)
			memcpy(p, s[k], k);
		else if (k == 9) {
			p[0] = 0x66;
			memcpy(p+1, s[8], 8);
		} else
			memcpy(p, t + 11 - k, k);
	}
	return p;
}

static uint
fraglen(Frag *f)
{
	if (T.arm64) {
		switch (f->type) {
		case FJmp:
			return 4;
		case FJcc:
		case FCbz:
		case FTbz:
			return f->far ? 8 : 4;
		default:
			return 0;
		}
	}
	switch (f->type) {
	case FJmp:
		return f->far ? 5 : 2;
	case FJcc:
		return f->far ? 6 : 2;
	default:
		return 0;
	}
}

/* The bytes in front of the jump behind f, or of what it tests, at address a:
 * up to the next window if the jump is in two of them or up against the second.
 * That stops the decoded instructions of x86-64, which come from windows of 32
 * bytes; the processor joins a jump and its test. As LLVM's
 * -mbranches-within-32B-boundaries does, but in loops alone. */
static uint
jumppad(Frag *f, uint a)
{
	uint n;

	n = f[1].pos - f->pos + fraglen(f+1);
	return a / Window != (a + n) / Window ? -a % Window : 0;
}

/* The windows and the lines that a trip of loop f, whose last jump is end, takes
 * its instructions from, and the pads on its way, for a loop that starts at a.
 * Returns -1 if it is long, or if another is in it, which has most of the trips and
 * starts where that one runs best. O(MaxLoop) */
static int
loopcost(Frag *f, Frag *end, uint a)
{
	Frag *g;
	uint n, pos, a0;
	int pads;

	a %= Line;
	a0 = a;
	pads = 0;
	pos = f->pos;
	for (g=f+1; g<=end; g++) {
		a += g->pos - pos;
		pos = g->pos;
		if (g->type == FJpad) {
			n = jumppad(g, a);
			pads += n != 0;
		} else if (g->type == FAlign) {
			if (g->loop)
				return -1;
			n = -a & 15;
		} else
			n = fraglen(g);
		a += n;
		if (a - a0 > MaxLoop)
			return -1;
	}
	return (a + Window-1) / Window - a0 / Window + (a + Line-1) / Line + pads;
}

/* The bytes in front of loop f at address a. A loop starts at a multiple of 16,
 * and a short one with no other in it where it runs best: decoded instructions come from windows of 32
 * bytes on older processors of Intel, and of a line since Ice Lake. That is at the
 * next one, or at the next three behind a jump, as then nothing runs the pad. GCC
 * and LLVM do so for -falign-loops=32, but for all loops, which makes more code. */
static uint
looppad(Frag *f, uint a)
{
	uint pad, best, n, max;
	int cost, c;

	pad = -a & 15;
	if (T.arm64 || !f->loop)
		return pad;
	max = f > frag && f[-1].type == FJmp && f[-1].pos == f->pos ? 48 : 16;
	best = pad;
	cost = loopcost(f, f + f->loop, a + pad);
	for (n=16; cost>2 && n<=max; n+=16) {
		c = loopcost(f, f + f->loop, a + pad + n);
		if (c >= 0 && c < cost) {
			cost = c;
			best = pad + n;
		}
	}
	return best;
}

/* finds the last jump of each loop of the hot part, by the blocks' places in
 * adr; O(frags) */
static void
loops()
{
	Frag *f;

	for (f=frag; f<frag+nfrag && f->type!=FCold; f++)
		if (f->type == FAlign)
			adr[f->blk] = f - frag + 1;
		else if (f->type == FJmp || f->type == FJcc)
		if (adr[f->blk])
			frag[adr[f->blk]-1].loop = f - frag - (adr[f->blk]-1);
}

static int
iscond(Frag *f)
{
	return f->type == FJcc || f->type == FCbz || f->type == FTbz;
}

/* Give every jump the shortest form that reaches.  They all start
 * short, and a jump that became far stays so: each pass but the last
 * makes one far, and in practice two or three passes are enough.
 * After MaxPass of them the other jumps become far too. Those from one
 * part of the function to the other are far. len is of the two parts.
 *
 * On arm64 a conditional jump has no relocation that reaches the cold part,
 * and its far form is taken when the jump is not. So one from the hot part to
 * a cold block goes to a stub behind the hot part, a `b` to the block that
 * all jumps to it share: a bounds check that passes takes no jump. LLVM's
 * branch relaxation and BOLT's long jump pass do the same. */
static void
relax(uint len[2])
{
	Frag *f, *fe;
	uint a, pos, to;
	int64_t d, lim;
	int pass, chg;

	fe = frag + nfrag;
	loops();
	for (pass=0;; pass++) {
		a = 0;
		pos = 0;
		for (f=frag; f<fe; f++) {
			a += f->pos - pos;
			pos = f->pos;
			if (f->type == FCold) {
				len[0] = a; /* without the stubs */
				a = Apart;
			}
			f->adr = a;
			if (f->type == FLbl)
				adr[f->blk] = a;
			if (f->type == FAlign)
				a += f->pad = looppad(f, a);
			else if (f->type == FJpad)
				a += f->pad = jumppad(f, a);
			else
				a += fraglen(f);
		}
		chg = 0;
		for (f=frag; f<fe; f++) {
			if (f->far)
				continue;
			if (T.arm64) {
				if (!iscond(f))
					continue;
				to = adr[f->blk];
				if (to & ~f->adr & Apart) {
					if (!stub[f->blk])
						stub[f->blk] = ++nstub;
					to = len[0] + 4 * (stub[f->blk] - 1);
				} else if (~to & f->adr & Apart) {
					f->far = 1;
					chg = 1;
					continue;
				}
				d = (int64_t)(to & ~Apart) - (int64_t)(f->adr & ~Apart);
				lim = f->type == FTbz ? (1LL << 15) : (1LL << 20);
				if (pass >= MaxPass || d < -lim || d >= lim) {
					f->far = 1;
					chg = 1;
				}
			} else if (f->type == FJmp || f->type == FJcc) {
				d = (int64_t)adr[f->blk] - (f->adr + 2);
				if (pass >= MaxPass || d != (int8_t)d) {
					f->far = 1;
					chg = 1;
				}
			}
		}
		if (!chg)
			break;
	}
	a += code.n - pos;
	len[1] = 0;
	len[a >= Apart] = a & ~Apart;
}

void
objfnstart(Fn *fn)
{
	code.n = 0;
	nfrag = 0;
	nfix = 0;
	rel0 = nrel;
	loc0 = nloc;
	locframed = 0;
	inloop = 0;
	adr = grow(adr, &capadr, fn->nblk, sizeof *adr);
	memset(adr, 0, fn->nblk * sizeof *adr);
	nstub = 0;
	if (T.arm64) {
		stub = grow(stub, &capstub, fn->nblk, sizeof *stub);
		memset(stub, 0, fn->nblk * sizeof *stub);
	}
}

static uchar *
put32(uchar *p, int32_t d)
{
	*p++ = d;
	*p++ = d >> 8;
	*p++ = d >> 16;
	*p++ = d >> 24;
	return p;
}

/* The jump tables follow the code of the function: for each entry, the
 * distance from the table to the block. Returns the size of both; at
 * holds the places of the tables. */
static uint
tableplaces(Fn *fn, uint len, uint *at)
{
	Blk *b;

	for (b=fn->start; b; b=b->link)
		if (b->jmp.type == Jjtbl && !at[b->jt]) {
			len = (len + 3) & -4;
			at[b->jt] = len;
			len += 4 * b->njtbl;
		}
	return len;
}

void
objfnend(Fn *fn)
{
	Buf *t;
	Frag *f;
	uint pos, len[2], n, end, *at, a, algn;
	uint64_t off;
	Fix *x;
	Blk *b;
	int32_t d;
	size_t r, r1, l, l1;
	uint32_t part[2];
	uchar *p, *p0;
	int s;

	relax(len);
	end = len[0];
	at = alloc(fn->njt * sizeof at[0]);
	len[0] = tableplaces(fn, end + 4 * nstub, at);
	t = &sec[QBE_TEXT];
	/* A loop knows its place in a line and a window only if the function does, so
	 * that one starts a line: the same loop 32 bytes further on takes up to a tenth
	 * longer.  Another function does if it would be in one line more elsewhere. */
	algn = FnAlign;
	n = -t->n & (FnAlign-1);
	if ((t->n+n) % Line + len[0] > (len[0] + Line-1) / Line * Line)
		algn = Line;
	for (f=frag; f<frag+nfrag; f++)
		if (f->type == FAlign || f->type == FJpad)
			algn = Line;
	n = -t->n & (algn-1);
	need(t, n + len[0]);
	nops(t->p + t->n, n);
	t->n += n;
	off = t->n;
	p = p0 = t->p + off;
	part[0] = named(fn->id);
	define(part[0], QBE_TEXT, off, len[0], fn->lnk.export);
	sym[part[0]].frame = framesz;
	if (len[1]) {
		part[1] = nsym;
		sym = grow(sym, &capsym, nsym+1, sizeof *sym);
		sym[nsym++] = (QbeSym){.id = fn->id, .sec = QBE_COLD,
			.off = sec[QBE_COLD].n, .size = len[1],
			.frame = framesz};
	}
	s = QBE_TEXT;
	pos = 0;
	r = rel0;
	r1 = nrel;
	l = loc0;
	l1 = nloc;
	nloc = l;
	x = fix;
	for (f=frag;; f++) {
		n = (f < frag+nfrag ? f->pos : code.n) - pos;
		if (n)
			memcpy(p, code.p + pos, n);
		for (; r<r1 && rel[r].off<pos+n; r++) {
			rel[r].off += off + (p - p0) - pos;
			rel[r].sec = s;
		}
		for (; l<l1 && loc[l].off<pos+n; l++) {
			loc[l].off += off + (p - p0) - pos;
			if (s == QBE_COLD) {
				cloc = grow(cloc, &capcloc, ncloc+1,
					sizeof *cloc);
				cloc[ncloc++] = loc[l];
			} else
				nloc = l + 1;
		}
		for (; x<fix+nfix && x->pos<pos+n; x++) {
			a = (p - p0) + (x->pos - pos);
			if (T.arm64) {
				addrel(s, off + a, QBE_AARCH64_ADRP21, part[0],
					(int64_t)at[x->jt]);
				addrel(s, off + a + 4, QBE_AARCH64_ADD12, part[0],
					(int64_t)at[x->jt]);
			} else if (s == QBE_COLD)
				addrel(s, off + a, QBE_PC32, part[0],
					(int64_t)at[x->jt] - 4);
			else
				put32(p0 + a, at[x->jt] - (a + 4));
		}
		p += n;
		pos += n;
		if (f == frag+nfrag)
			break;
		switch (f->type) {
		case FAlign:
		case FJpad:
			p = nops(p, f->pad);
			break;
		case FLbl:
			break;
		case FCold:
			assert(p == p0 + end);
			t = &sec[QBE_COLD];
			need(t, len[1]);
			off = t->n;
			p = p0 = t->p + off;
			s = QBE_COLD;
			break;
		default:
			if (T.arm64) {
				int cross = ((adr[f->blk] ^ f->adr) & Apart) != 0;
				if (f->type == FJmp) {
					if (cross) {
						addrel(s, off + (p - p0), QBE_AARCH64_CALL26,
							part[s == QBE_TEXT],
							(int64_t)(adr[f->blk] & ~Apart));
						p = put32(p, (int32_t)0x14000000u);
					} else {
						d = (int32_t)((adr[f->blk] & ~Apart) - (f->adr & ~Apart));
						p = put32(p, (int32_t)(0x14000000u | (((uint32_t)d >> 2) & 0x3ffffffu)));
					}
					break;
				}
				if (!f->far) {
					a = cross ? end + 4 * (stub[f->blk] - 1) : adr[f->blk] & ~Apart;
					d = (int32_t)(a - (f->adr & ~Apart));
					uint32_t w;
					if (f->type == FJcc)
						w = 0x54000000u | ((((uint32_t)d >> 2) & 0x7ffffu) << 5) | f->cc;
					else if (f->type == FCbz)
						w = ((uint32_t)(f->aux & 1) << 31) | 0x34000000u
							| ((uint32_t)((f->aux >> 1) & 1) << 24)
							| ((((uint32_t)d >> 2) & 0x7ffffu) << 5) | f->reg;
					else {
						uint bit = f->aux & 63;
						uint nz = (f->aux >> 7) & 1;
						w = ((bit >> 5) << 31) | 0x36000000u | (nz << 24)
							| ((bit & 31) << 19)
							| ((((uint32_t)d >> 2) & 0x3fffu) << 5) | f->reg;
					}
					p = put32(p, (int32_t)w);
					break;
				}
				/* Far branch: inverted short skip over +8, then unconditional b */
				uint32_t skip;
				if (f->type == FJcc)
					skip = 0x54000000u | (2u << 5) | (f->cc ^ 1u);
				else if (f->type == FCbz)
					skip = ((uint32_t)(f->aux & 1) << 31) | 0x34000000u
						| ((uint32_t)(((f->aux >> 1) & 1) ^ 1) << 24)
						| (2u << 5) | f->reg;
				else {
					uint bit = f->aux & 63;
					uint nz = ((f->aux >> 7) & 1) ^ 1;
					skip = ((bit >> 5) << 31) | 0x36000000u | (nz << 24)
						| ((bit & 31) << 19) | (2u << 5) | f->reg;
				}
				p = put32(p, (int32_t)skip);
				if (cross) {
					addrel(s, off + (p - p0), QBE_AARCH64_CALL26,
						part[s == QBE_TEXT],
						(int64_t)(adr[f->blk] & ~Apart));
					p = put32(p, (int32_t)0x14000000u);
				} else {
					d = (int32_t)((adr[f->blk] & ~Apart) - ((f->adr & ~Apart) + 4));
					p = put32(p, (int32_t)(0x14000000u | (((uint32_t)d >> 2) & 0x3ffffffu)));
				}
				break;
			}
			d = adr[f->blk] - (f->adr + fraglen(f));
			if (!f->far) {
				*p++ = f->type == FJmp ? 0xeb : 0x70 | f->cc;
				*p++ = d;
				break;
			}
			if (f->type == FJcc) {
				*p++ = 0x0f;
				*p++ = 0x80 | f->cc;
			} else
				*p++ = 0xe9;
			if ((adr[f->blk] ^ f->adr) & Apart) {
				addrel(s, off + (p - p0), QBE_PC32,
					part[s == QBE_TEXT],
					(int64_t)(adr[f->blk] & ~Apart) - 4);
				d = 0;
			}
			p = put32(p, d);
		}
	}
	if (s == QBE_COLD) {
		assert(p == p0 + len[1]);
		t->n += len[1];
		t = &sec[QBE_TEXT];
		off = t->n;
		p0 = t->p + off;
		p = p0 + end;
	}
	assert(p == p0 + end);
	for (f=frag, n=0; n<nstub; f++)
		if (iscond(f) && !(f->adr & Apart) && stub[f->blk] == n + 1) {
			addrel(QBE_TEXT, off + (p - p0), QBE_AARCH64_CALL26,
				part[1], (int64_t)(adr[f->blk] & ~Apart));
			p = put32(p, (int32_t)0x14000000u);
			n++;
		}
	for (b=fn->start; b; b=b->link)
		if (b->jmp.type == Jjtbl && at[b->jt] >= p - p0) {
			for (; p<p0+at[b->jt]; p++)
				*p = T.arm64 ? 0 : 0xcc;
			for (n=0; n<b->njtbl; n++) {
				a = adr[b->jtbl[n]->id];
				d = a - at[b->jt];
				if (a & Apart) {
					addrel(QBE_TEXT, off + (p - p0),
						QBE_PC32, part[1],
						(a & ~Apart) + (p - p0)
						- at[b->jt]);
					d = 0;
				}
				p = put32(p, d);
			}
		}
	assert(p == p0 + len[0]);
	t->n += len[0];
	secalign[QBE_TEXT] = Line;
}

/* data */

static void
align(int s, uint n)
{
	uint k;

	if (secalign[s] < n)
		secalign[s] = n;
	k = -sec[s].n & (n-1);
	if (k && s != QBE_BSS)
		memset(need(&sec[s], k), 0, k);
	sec[s].n += k;
}

int
strbyte(char **ps)
{
	char *s;
	int c, n;

	s = *ps;
	c = *s++;
	if (c == '\\')
		switch ((c = *s++)) {
		case 'n': c = '\n'; break;
		case 't': c = '\t'; break;
		case 'r': c = '\r'; break;
		case 'b': c = '\b'; break;
		case 'f': c = '\f'; break;
		case 'x':
			for (c=0; isxdigit((uchar)*s); s++)
				c = 16*c + (*s <= '9' ? *s-'0' : (*s|32)-'a'+10);
			break;
		default:
			if (c < '0' || c > '7')
				break;
			for (n=1, c-='0'; n<3 && *s>='0' && *s<='7'; n++)
				c = 8*c + *s++ - '0';
		}
	*ps = s;
	return c;
}

void
objdat(Dat *d)
{
	static const uchar size[] = {[DB] = 1, [DH] = 2, [DW] = 4, [DL] = 8};
	static THREAD uint64_t off;
	static THREAD int64_t zero; /* only zeros so far, or -1 */
	Buf *b;
	char *s;
	uchar *p;
	int n, i;

	b = &sec[QBE_DATA];
	switch (d->type) {
	case DStart:
		zero = 0;
		break;
	case DEnd:
		if (d->lnk->thread || d->lnk->common || d->lnk->sec)
			err("no thread, common or section data in objects");
		n = zero != -1 ? QBE_BSS : QBE_DATA;
		if (n == QBE_BSS) {
			align(n, d->lnk->align);
			off = sec[n].n;
			sec[n].n += zero;
		}
		define(named(d->id), n, off, sec[n].n - off,
			d->lnk->export);
		break;
	case DZ:
		if (zero != -1)
			zero += d->u.num;
		else {
			memset(need(b, d->u.num), 0, d->u.num);
			b->n += d->u.num;
		}
		break;
	default:
		if (zero != -1) {
			align(QBE_DATA, d->lnk->align);
			off = b->n;
			if (zero)
				memset(need(b, zero), 0, zero);
			b->n += zero;
			zero = -1;
		}
		if (d->isstr) {
			if (d->type != DB)
				err("strings only supported for 'b' currently");
			p = need(b, strlen(d->u.str));
			for (s=d->u.str+1; *s != '"';)
				*p++ = strbyte(&s);
			b->n = p - b->p;
			break;
		}
		n = size[d->type];
		p = need(b, n);
		if (d->isref) {
			if (n < 4)
				err("address in less than 4 bytes");
			addrel(QBE_DATA, b->n, n == 8 ? QBE_ABS64 : QBE_ABS32,
				named(d->u.ref.id), d->u.ref.off);
			memset(p, 0, n);
		} else
			for (i=0; i<n; i++)
				p[i] = d->u.num >> 8*i;
		b->n += n;
	}
}

/* constant n of the pool; they come with the largest first */
void
objpool(int n, bits v, bits hi, int size)
{
	Buf *b;
	uchar *p;
	int i;

	b = &sec[QBE_RODATA];
	align(QBE_RODATA, size);
	p = need(b, size);
	for (i=0; i<size; i++)
		p[i] = (i < 8 ? v : hi) >> 8*(i&7);
	define(objconst(n), QBE_RODATA, b->n, size, 0);
	b->n += size;
}

/* the whole object */

void
objstart()
{
	int s;

	for (s=0; s<QBE_NSEC; s++) {
		sec[s].n = 0;
		secalign[s] = 1;
	}
	nsym = 0;
	nrel = 0;
	nloc = 0;
	ncloc = 0;
	if (captbl)
		memset(tbl, 0, captbl * sizeof *tbl);
}

void
objend(QbeObj *o)
{
	int s;

	*o = (QbeObj){
		.sym = sym, .nsym = nsym,
		.rel = rel, .nrel = nrel,
		.loc = loc, .nloc = nloc,
		.cloc = cloc, .ncloc = ncloc,
	};
	for (s=0; s<QBE_NSEC; s++) {
		o->sec[s] = s == QBE_BSS ? 0 : sec[s].p;
		o->size[s] = sec[s].n;
		o->align[s] = secalign[s];
	}
}

void
objfree()
{
	int s;

	for (s=0; s<QBE_NSEC; s++) {
		free(sec[s].p);
		sec[s] = (Buf){0};
	}
	free(sym);
	free(rel);
	free(loc);
	free(cloc);
	free(tbl);
	free(code.p);
	free(frag);
	free(fix);
	free(adr);
	free(stub);
	sym = 0;
	rel = 0;
	loc = 0;
	cloc = 0;
	tbl = 0;
	frag = 0;
	fix = 0;
	adr = 0;
	stub = 0;
	code = (Buf){0};
	caploc = nloc = 0;
	capcloc = ncloc = 0;
	capsym = caprel = captbl = capfrag = capfix = capadr = capstub = 0;
	nsym = nrel = 0;
}
