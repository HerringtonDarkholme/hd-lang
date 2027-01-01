/* Machine code instead of assembly.
 *
 * emit.c describes each instruction by a line of AT&T assembly with
 * holes.  Here such a line is read once, into a template, and every
 * use of it fills the holes and writes bytes.  Text and object output
 * share one instruction selection this way, and a new line needs at
 * most a new row in mns[].
 *
 * The encodings are those that the GNU assembler chooses, so that
 * tools/objcmp.sh can compare the two byte for byte.  The addressing
 * forms and the relocations follow the writer of pion
 * (https://github.com/AFK-surf/pion, vendor/qbe/amd64/elf.c, MIT). */
#include "all.h"

enum Form {
	FAlu,  /* op r/m, r  |  r, r/m  |  imm; opc is the group */
	FTest,
	FMov,
	FMovd, /* movd and movq, to or from an xmm register */
	FExt,  /* op r/m, r */
	FRm,   /* same, with the size of the suffix */
	FImul,
	FUn,   /* op r/m, group opc of f7 */
	FShift,
	FXadd, /* op r, r/m; opc for bytes */
	FXchg,
	FPush,
	FPop,
	FSet,
	FLit,  /* no operand */
	FSse,  /* op xmm/m, xmm; with imm8 if there is one */
	FSseSt, /* same, and opc+1 when it stores */
	FSseR,  /* op xmm, r */
	FCvt,   /* op r/m, xmm; the size is that of the source */
	FCall,
	FBswap,
	FVex,   /* op r/m, vvvv, r */
	FVexUn, /* op r/m, vvvv, group opc of the reg field */
};

struct Mn {
	char *name;
	uchar form;
	uchar pfx;  /* 66, f2 or f3 */
	uchar map;  /* 0: one byte, 1: 0f, 2: 0f 38, 3: 0f 3a */
	uchar opc;
	uchar ext;  /* the reg field, or a second opcode */
	uchar sz;   /* size of the r/m operand: 1, 2, 4, 8 */
	uchar w;    /* rex.w */
};

/* A name that is not here is tried without its last letter, which then
 * gives the size. */
static const Mn mns[] = {
	{"add", FAlu, .opc=0}, {"or", FAlu, .opc=1}, {"and", FAlu, .opc=4},
	{"adc", FAlu, .opc=2}, {"sbb", FAlu, .opc=3},
	{"sub", FAlu, .opc=5}, {"xor", FAlu, .opc=6}, {"cmp", FAlu, .opc=7},
	{"test", FTest}, {"mov", FMov},
	{"lea", FRm, .opc=0x8d},
	{"imul", FImul}, {"xchg", FXchg}, {"lock", FLit, .opc=0xf0},
	{"xadd", FXadd, .map=1, .opc=0xc0}, {"cmpxchg", FXadd, .map=1, .opc=0xb0},
	{"not", FUn, .opc=2}, {"neg", FUn, .opc=3}, {"mul", FUn, .opc=4},
	{"div", FUn, .opc=6}, {"idiv", FUn, .opc=7},
	{"rol", FShift, .opc=0}, {"ror", FShift, .opc=1},
	{"shl", FShift, .opc=4}, {"shr", FShift, .opc=5}, {"sar", FShift, .opc=7},
	{"pushq", FPush}, {"popq", FPop},
	{"callq", FCall, .opc=2}, {"jmpq", FCall, .opc=4},
	{"bswap", FBswap},
	{"cltd", FLit, .opc=0x99}, {"cqto", FLit, .opc=0x99, .w=1},
	{"stc", FLit, .opc=0xf9}, {"cmc", FLit, .opc=0xf5},
	{"ret", FLit, .opc=0xc3}, {"leave", FLit, .opc=0xc9},
	{"ud2", FLit, .map=1, .opc=0x0b},
	{"movslq", FExt, .map=0, .opc=0x63, .sz=4, .w=1},
	{"movsbl", FExt, .map=1, .opc=0xbe, .sz=1},
	{"movsbq", FExt, .map=1, .opc=0xbe, .sz=1, .w=1},
	{"movswl", FExt, .map=1, .opc=0xbf, .sz=2},
	{"movswq", FExt, .map=1, .opc=0xbf, .sz=2, .w=1},
	{"movzbl", FExt, .map=1, .opc=0xb6, .sz=1},
	{"movzbq", FExt, .map=1, .opc=0xb6, .sz=1, .w=1},
	{"movzwl", FExt, .map=1, .opc=0xb7, .sz=2},
	{"movzwq", FExt, .map=1, .opc=0xb7, .sz=2, .w=1},
	{"lzcnt", FRm, 0xf3, 1, 0xbd}, {"tzcnt", FRm, 0xf3, 1, 0xbc},
	{"popcnt", FRm, 0xf3, 1, 0xb8},
	{"andn", FVex, .map=2, .opc=0xf2}, {"blsr", FVexUn, .map=2, .opc=0xf3, .ext=1},
#define CC(s, n) \
	{"set" s, FSet, .map=1, .opc=0x90+n}, \
	{"cmov" s, FRm, .map=1, .opc=0x40+n},
	CC("b", 2) CC("ae", 3) CC("z", 4) CC("nz", 5)
	CC("be", 6) CC("a", 7) CC("p", 10) CC("np", 11)
	CC("l", 12) CC("ge", 13) CC("le", 14) CC("g", 15)
#undef CC
	{"addss", FSse, 0xf3, 1, 0x58}, {"addsd", FSse, 0xf2, 1, 0x58},
	{"mulss", FSse, 0xf3, 1, 0x59}, {"mulsd", FSse, 0xf2, 1, 0x59},
	{"subss", FSse, 0xf3, 1, 0x5c}, {"subsd", FSse, 0xf2, 1, 0x5c},
	{"divss", FSse, 0xf3, 1, 0x5e}, {"divsd", FSse, 0xf2, 1, 0x5e},
	{"sqrtss", FSse, 0xf3, 1, 0x51}, {"sqrtsd", FSse, 0xf2, 1, 0x51},
	{"cvtss2sd", FSse, 0xf3, 1, 0x5a}, {"cvtsd2ss", FSse, 0xf2, 1, 0x5a},
	{"ucomiss", FSse, 0, 1, 0x2e}, {"ucomisd", FSse, 0x66, 1, 0x2e},
	{"roundss", FSse, 0x66, 3, 0x0a}, {"roundsd", FSse, 0x66, 3, 0x0b},
	{"xorps", FSse, 0, 1, 0x57}, {"xorpd", FSse, 0x66, 1, 0x57},
	{"movss", FSseSt, 0xf3, 1, 0x10}, {"movsd", FSseSt, 0xf2, 1, 0x10},
	{"movups", FSseSt, 0, 1, 0x10}, {"movaps", FSseSt, 0, 1, 0x28},
	{"movd", FMovd}, {"movq", FMovd, .w=1},
	{"cvttss2sil", FSseR, 0xf3, 1, 0x2c},
	{"cvttss2siq", FSseR, 0xf3, 1, 0x2c, .w=1},
	{"cvttsd2sil", FSseR, 0xf2, 1, 0x2c},
	{"cvttsd2siq", FSseR, 0xf2, 1, 0x2c, .w=1},
	{"cvtsi2ssl", FCvt, 0xf3, 1, 0x2a}, {"cvtsi2sdl", FCvt, 0xf2, 1, 0x2a},
	{"cvtsi2ssq", FCvt, 0xf3, 1, 0x2a, .w=1},
	{"cvtsi2sdq", FCvt, 0xf2, 1, 0x2a, .w=1},
	{0}
};

/* an operand with its holes filled */
typedef struct Opd Opd;
struct Opd {
	enum { XReg, XXmm, XImm, XMem } k;
	uchar r;       /* number of the register */
	uchar fs;      /* relative to %fs */
	uchar rel;     /* relocation of v, or 0 */
	schar base, index; /* -1 if none, base is -2 for %rip */
	uchar scale;
	uint32_t sym;
	int64_t v;     /* immediate or displacement */
};

/* AT&T number of a register */
static const uchar regno[] = {
	[RAX] = 0, [RCX] = 1, [RDX] = 2, [RBX] = 3,
	[RSP] = 4, [RBP] = 5, [RSI] = 6, [RDI] = 7,
	[R8] = 8, [R9] = 9, [R10] = 10, [R11] = 11,
	[R12] = 12, [R13] = 13, [R14] = 14, [R15] = 15,
};

/* reading templates */

static int
suffix(int c)
{
	switch (c) {
	case 'b': return 1;
	case 'w': return 2;
	case 'l': return 4;
	case 'q': return 8;
	default: return 0;
	}
}

static const Mn *
findmn(char *s, int n, int *sz)
{
	const Mn *m;
	int try;

	for (try=0; try<2; try++) {
		*sz = try ? suffix(s[n]) : 0;
		for (m=mns; m->name; m++)
			if (strncmp(m->name, s, n) == 0 && !m->name[n])
				return m;
		n--;
	}
	die("no encoding for %s", s);
}

static int
litreg(char *s, int n)
{
	static const struct { char *s; int r; } t[] = {
		{"xmm15", XMM15}, {"rsp", RSP}, {"rbp", RBP}, {0, 0}
	};
	int i;

	for (i=0; t[i].s; i++)
		if ((int)strlen(t[i].s) == n && strncmp(t[i].s, s, n) == 0)
			return t[i].r;
	die("no register %s", s);
}

/* read the hole after a % */
static char *
hole(char *s, TOpd *o, int k)
{
	o->sz = KWIDE(k) ? 8 : 4;
	switch (*s) {
	case 'M':
		o->mem = 1;
		s++;
		break;
	case 'D':
	case 'S':
	case 'L':
		o->sz = 8;
		s++;
		break;
	case 'W':
		o->sz = 4;
		s++;
		break;
	case 'H':
		o->sz = 2;
		s++;
		break;
	case 'B':
		o->sz = 1;
		s++;
		break;
	}
	o->arg = *s;
	assert(*s == '0' || *s == '1' || *s == '=');
	return s+1;
}

/* Read the line s for class k.  The templates are static objects and
 * all threads share them: the first one that has read one keeps it. */
void
amd64_mktpl(Tpl *t0, char *s, int k)
{
	static char *clstoa[] = {"l", "q", "ss", "sd", "ups"};
	static qbe_spinlock lock = QBE_SPINLOCK_INIT;
	char name[32], *p;
	Tpl t;
	TIns *ti;
	TOpd *o;
	int n, sz;

	memset(&t, 0, sizeof t);
	n = 0;
	if (*s == '+' || *s == '-')
		s++;
	for (;;) {
		assert(n < NTIns);
		ti = &t.ins[n++];
		p = name;
		while (*s && *s != ' ' && *s != '\n') {
			assert(p - name < (int)sizeof name - 3);
			if (*s == '%') {
				assert(s[1] == 'k');
				p += sprintf(p, "%s", clstoa[k]);
				s += 2;
			} else
				*p++ = *s++;
		}
		*p = 0;
		ti->mn = findmn(name, p - name, &sz);
		ti->sz = sz;
		ti->nopd = 0;
		while (*s == ' ') {
			s++;
			assert(ti->nopd < NTOpd);
			o = &ti->opd[ti->nopd++];
			if (*s == '*')
				s++;
			if (*s == '$') {
				o->arg = '$';
				o->lit = strtol(s+1, &s, 10);
			} else if (*s == '(') {
				/* the only such line is (%L0, %L1) */
				assert(strncmp(s, "(%L0, %L1)", 10) == 0);
				o->arg = '(';
				s += 10;
			} else if (strncmp(s, "%%fs:0", 6) == 0) {
				o->arg = 'f';
				s += 6;
			} else if (s[0] == '%' && s[1] == '%') {
				s += 2;
				for (p=s; isalnum((uchar)*p); p++)
					;
				o->arg = 'r';
				o->sz = 8;
				o->lit = litreg(s, p - s);
				s = p;
			} else {
				assert(*s == '%');
				s = hole(s+1, o, k);
			}
			if (*s == ',')
				s++;
		}
		if (!*s)
			break;
		assert(s[0] == '\n' && s[1] == '\t');
		s += 2;
	}
	/* nothing dies from here on, which would leave the lock taken */
	qbe_spin_lock(&lock);
	if (!qbe_load_relaxed(&t0->n)) {
		memcpy(t0->ins, t.ins, sizeof t.ins);
		qbe_store_release(&t0->n, n);
	}
	qbe_spin_unlock(&lock);
}

/* filling the holes */

static void
symopd(Opd *x, Con *c)
{
	x->sym = objref(c->sym);
	if (c->sym.type == SThr) {
		/* with a base, that is the thread's block */
		x->fs = x->base < 0;
		x->rel = QBE_TPOFF32;
	} else
		x->rel = x->k == XImm || x->base != -2 ? QBE_ABS32S : QBE_PC32;
}

/* the number of a register in an address */
static int
addrreg(Ref r)
{
	must(rtype(r) == RTmp && INRANGE(r.val, RAX, RSP));
	return regno[r.val];
}

static void
regopd(Opd *x, int r)
{
	must(INRANGE(r, RAX, XMM15));
	if (r >= XMM0) {
		x->k = XXmm;
		x->r = r - XMM0;
	} else {
		x->k = XReg;
		x->r = regno[r];
	}
}

static void
memopd(Opd *x, Mem *m, E *e)
{
	x->k = XMem;
	x->v = m->offset.type == CUndef ? 0 : m->offset.bits.i;
	x->base = -1;
	if (rtype(m->base) == RSlot) {
		x->base = regno[e->fp];
		x->v += amd64_slot(m->base, e);
	} else if (!req(m->base, R))
		x->base = addrreg(m->base);
	else if (m->offset.type == CAddr)
		x->base = -2;
	if (!req(m->index, R)) {
		must(x->base != -2);
		x->index = addrreg(m->index);
		x->scale = m->scale;
		/* %rsp is no index */
		if (x->index == 4) {
			must(x->scale == 1);
			x->index = x->base;
			x->base = 4;
		}
	}
	if (m->offset.type == CAddr)
		symopd(x, &m->offset);
}

static void
fill(Opd *x, TOpd *o, Ins *i, E *e)
{
	Ref r;
	Con *c;

	*x = (Opd){.index = -1, .base = -1};
	switch (o->arg) {
	case '$':
		x->k = XImm;
		x->v = o->lit;
		return;
	case 'r':
		regopd(x, o->lit);
		return;
	case 'f':
		x->k = XMem;
		x->fs = 1;
		return;
	case '(':
		x->k = XMem;
		x->base = addrreg(i->arg[0]);
		x->index = addrreg(i->arg[1]);
		x->scale = 1;
		must(x->index != 4);
		return;
	}
	r = o->arg == '=' ? i->to : i->arg[o->arg - '0'];
	switch (rtype(r)) {
	case RTmp:
		if (o->mem) {
			x->k = XMem;
			x->base = addrreg(r);
		} else
			regopd(x, r.val);
		break;
	case RSlot:
		x->k = XMem;
		x->base = regno[e->fp];
		x->v = amd64_slot(r, e);
		break;
	case RMem:
		memopd(x, &e->fn->mem[r.val], e);
		break;
	case RCon:
		c = &e->fn->con[r.val];
		x->k = o->mem ? XMem : XImm;
		x->v = c->bits.i;
		if (c->type == CAddr) {
			if (o->mem && c->sym.type != SThr)
				x->base = -2;
			symopd(x, c);
		} else
			must(c->type == CBits);
		break;
	default:
		die("unreachable");
	}
}

/* writing bytes */

static uchar *
put32(uchar *p, int64_t v)
{
	p[0] = v;
	p[1] = v >> 8;
	p[2] = v >> 16;
	p[3] = v >> 24;
	return p+4;
}

static int
fits8(int64_t v)
{
	return v == (int8_t)v;
}

static int
fits32(int64_t v)
{
	return v == (int32_t)v;
}

typedef struct Enc Enc;
struct Enc {
	uchar pfx, map, opc;
	uchar w;    /* rex.w */
	uchar byte; /* mask of the byte registers: 1 r/m, 2 reg */
	uchar vex;  /* 1 + the register of vex.vvvv, or 0 */
	uchar nimm; /* bytes of the immediate: 0, 1, 2 or 4 */
	int64_t imm;
	uchar irel; /* relocation of the immediate */
	uint32_t isym;
};

/* [fs] [pfx] [rex] or [fs] vex, then opcode modrm [sib] [disp] [imm] */
static void
encode(Enc *c, uint reg, Opd *x)
{
	uchar *p, *p0;
	uint rex, base;
	int mod, sib;

	p = p0 = codeneed(24);
	if (x->k == XMem && x->fs)
		*p++ = 0x64;
	if (c->pfx)
		*p++ = c->pfx;
	rex = c->w << 3 | (reg >> 3) << 2;
	if (x->k == XMem) {
		if (x->index >= 0)
			rex |= (x->index >> 3) << 1;
		if (x->base >= 0)
			rex |= x->base >> 3;
	} else
		rex |= x->r >> 3;
	if (c->vex) {
		must(!c->pfx && c->map);
		*p++ = 0xc4;
		*p++ = (~rex & 7) << 5 | c->map;
		*p++ = c->w << 7 | (~(c->vex - 1) & 15) << 3;
		*p++ = c->opc;
		goto Modrm;
	}
	if (rex
	|| ((c->byte & 1) && x->k == XReg && x->r >= 4)
	|| ((c->byte & 2) && reg >= 4))
		*p++ = 0x40 | rex;
	if (c->map) {
		*p++ = 0x0f;
		if (c->map == 2)
			*p++ = 0x38;
		if (c->map == 3)
			*p++ = 0x3a;
	}
	*p++ = c->opc;
Modrm:
	reg = (reg & 7) << 3;
	if (x->k != XMem)
		*p++ = 0xc0 | reg | (x->r & 7);
	else if (x->base == -2) {
		*p++ = reg | 5;
		coderel(p - p0, x->rel, x->sym, x->v - 4 - c->nimm);
		p = put32(p, 0);
	} else {
		if (!fits32(x->v))
			die("displacement too large");
		base = x->base & 7;
		sib = x->base < 0 || x->index >= 0 || base == 4;
		if (x->base < 0)
			mod = 0;
		else if (x->rel || !fits8(x->v))
			mod = 2;
		else
			mod = x->v != 0 || base == 5;
		*p++ = mod << 6 | reg | (sib ? 4 : base);
		if (sib)
			*p++ = (x->index < 0 ? 4 << 3 : (x->index & 7) << 3
				| (x->scale == 8 ? 3 : x->scale >> 1) << 6)
				| (x->base < 0 ? 5 : base);
		if (mod == 1)
			*p++ = x->v;
		else if (mod == 2 || x->base < 0) {
			if (x->rel)
				coderel(p - p0, x->rel, x->sym, x->v);
			p = put32(p, x->rel ? 0 : x->v);
		}
	}
	if (c->nimm == 1)
		*p++ = c->imm;
	else if (c->nimm) {
		if (c->irel)
			coderel(p - p0, c->irel, c->isym, c->imm);
		put32(p, c->irel ? 0 : c->imm);
		p += c->nimm;
	}
	codeput(p);
}

/* the immediate of an instruction on sz bytes */
static void
setimm(Enc *c, Opd *x, int sz, int can8)
{
	c->imm = x->v;
	c->irel = x->rel;
	c->isym = x->sym;
	if (sz == 1)
		c->imm = (int8_t)c->imm;
	else if (sz == 2)
		c->imm = (int16_t)c->imm;
	else if (sz == 4)
		c->imm = (int32_t)c->imm;
	else if (!fits32(c->imm))
		die("immediate too large");
	if (sz == 1 || (can8 && !x->rel && fits8(c->imm)))
		c->nimm = 1;
	else
		c->nimm = sz == 2 ? 2 : 4;
}

/* opcode and immediate, for the short forms on %rax */
static void
accimm(Enc *c)
{
	uchar *p, *p0;

	p = p0 = codeneed(16);
	if (c->pfx)
		*p++ = c->pfx;
	if (c->w)
		*p++ = 0x48;
	*p++ = c->opc;
	if (c->irel)
		coderel(p - p0, c->irel, c->isym, c->imm);
	put32(p, c->irel ? 0 : c->imm);
	codeput(p + c->nimm);
}

static void
opreg(int w, int opc, int r)
{
	uchar *p;

	p = codeneed(4);
	if (w || r >= 8)
		*p++ = 0x40 | w << 3 | r >> 3;
	*p++ = opc | (r & 7);
	codeput(p);
}

static void
mov(Enc *c, Opd *s, Opd *d, int sz)
{
	uchar *p, *p0;
	uint64_t v;
	int n;

	if (s->k == XImm && d->k == XReg) {
		p = p0 = codeneed(16);
		if (sz == 8 && !s->rel && !fits32(s->v)) {
			*p++ = 0x48 | d->r >> 3;
			*p++ = 0xb8 | (d->r & 7);
			for (n=0, v=s->v; n<8; n++, v>>=8)
				*p++ = v;
			codeput(p);
			return;
		}
		if (sz == 4) {
			if (d->r >= 8)
				*p++ = 0x41;
			*p++ = 0xb8 | (d->r & 7);
			if (s->rel)
				coderel(p - p0, QBE_ABS32, s->sym, s->v);
			codeput(put32(p, s->rel ? 0 : s->v));
			return;
		}
	}
	if (s->k == XImm) {
		setimm(c, s, sz, 0);
		c->opc = 0xc6 + (sz > 1);
		encode(c, 0, d);
	} else if (s->k == XReg) {
		c->opc = 0x88 + (sz > 1);
		c->byte = sz == 1 ? 3 : 0;
		encode(c, s->r, d);
	} else {
		c->opc = 0x8a + (sz > 1);
		c->byte = sz == 1 ? 3 : 0;
		encode(c, d->r, s);
	}
}

enum {
	G = 1<<XReg, X = 1<<XXmm, I = 1<<XImm, M = 1<<XMem
};

/* What each operand of a form may be, by the number of them. One of them at
 * most is in memory. */
static const uchar kinds[][NTOpd+1][NTOpd] = {
	[FAlu]   = {[2] = {G|I|M, G|M}},
	[FTest]  = {[2] = {G|I|M, G|M}},
	[FMov]   = {[2] = {G|I|M, G|M}},
	[FMovd]  = {[2] = {G|X|I|M, G|X|M}},
	[FExt]   = {[2] = {G|M, G}},
	[FRm]    = {[2] = {G|M, G}},
	[FImul]  = {[1] = {G|M}, [2] = {G|I|M, G}, [3] = {I, G|M, G}},
	[FUn]    = {[1] = {G|M}},
	[FShift] = {[2] = {G|I, G|M}},
	[FXadd]  = {[2] = {G, G|M}},
	[FXchg]  = {[2] = {G|M, G|M}},
	[FPush]  = {[1] = {G}},
	[FPop]   = {[1] = {G}},
	[FSet]   = {[1] = {G|M}},
	[FSse]   = {[2] = {X|M, X}, [3] = {I, X|M, X}},
	[FSseSt] = {[2] = {X|M, X|M}},
	[FSseR]  = {[2] = {X|M, G}},
	[FCvt]   = {[2] = {G|M, X}},
	[FCall]  = {[1] = {G|M}},
	[FBswap] = {[1] = {G}},
	[FVex]   = {[3] = {G|M, G, G}},
	[FVexUn] = {[2] = {G|M, G}},
};

/* is there an instruction of the form with these operands? */
static int
known(const Mn *m, int nopd, Opd *x)
{
	int n, mem;

	if (m->form == FLit)
		return nopd == 0;
	mem = 0;
	for (n=0; n<nopd; n++) {
		if (!(kinds[m->form][nopd][n] & 1<<x[n].k))
			return 0;
		mem += x[n].k == XMem;
	}
	switch (m->form) {
	case FRm:
		/* lea */
		if (m->opc == 0x8d && x[0].k != XMem)
			return 0;
		break;
	case FMovd:
		if (x[0].k == XImm && x[1].k == XXmm)
			return 0;
		break;
	}
	return nopd > 0 && mem < 2;
}

static void
encins(TIns *t, Ins *i, E *e)
{
	const Mn *m;
	Opd x[NTOpd], *s, *d;
	Enc c;
	int n, sz;
	uchar *p;

	m = t->mn;
	for (n=0; n<t->nopd; n++)
		fill(&x[n], &t->opd[n], i, e);
	if (!known(m, t->nopd, x))
		die("no machine code: %s of %s", m->name, optab[i->op].name);
	s = &x[0];
	d = &x[t->nopd > 0 ? t->nopd - 1 : 0];
	c = (Enc){.pfx = m->pfx, .map = m->map, .opc = m->opc, .w = m->w};
	sz = t->sz;
	if (!sz && m->form <= FXchg && t->nopd)
		/* mov %0, %= has no suffix */
		sz = t->opd[0].sz;
	if (m->form <= FXchg && m->form != FMovd && m->form != FExt) {
		c.w = sz == 8;
		if (sz == 2)
			c.pfx = 0x66;
	}

	switch (m->form) {
	case FAlu:
		if (s->k == XImm) {
			setimm(&c, s, sz, 1);
			if (c.nimm > 1 && d->k == XReg && d->r == 0) {
				c.opc = m->opc << 3 | 5;
				accimm(&c);
				break;
			}
			c.opc = sz == 1 ? 0x80 : c.nimm == 1 ? 0x83 : 0x81;
			encode(&c, m->opc, d);
		} else if (s->k == XMem) {
			c.opc = m->opc << 3 | 3;
			encode(&c, d->r, s);
		} else {
			c.opc = m->opc << 3 | 1;
			encode(&c, s->r, d);
		}
		break;
	case FTest:
		if (s->k == XImm) {
			setimm(&c, s, sz, 0);
			c.opc = 0xa9;
			if (d->k == XReg && d->r == 0)
				accimm(&c);
			else {
				c.opc = 0xf7;
				encode(&c, 0, d);
			}
		} else {
			c.opc = 0x85;
			if (s->k == XMem)
				encode(&c, d->r, s);
			else
				encode(&c, s->r, d);
		}
		break;
	case FMovd:
		if (s->k != XXmm && d->k != XXmm) {
			c.w = 0;
			sz = m->w ? 8 : 4;
			c.w = m->w;
			mov(&c, s, d, sz);
			break;
		}
		c.map = 1;
		c.pfx = 0x66;
		if (m->w && s->k != XReg && d->k == XXmm) {
			c.w = 0;
			c.pfx = 0xf3;
			c.opc = 0x7e;
			encode(&c, d->r, s);
		} else if (m->w && d->k == XMem) {
			c.w = 0;
			c.opc = 0xd6;
			encode(&c, s->r, d);
		} else if (d->k == XXmm) {
			c.opc = 0x6e;
			encode(&c, d->r, s);
		} else {
			c.opc = 0x7e;
			encode(&c, s->r, d);
		}
		break;
	case FMov:
		mov(&c, s, d, sz);
		break;
	case FExt:
		c.byte = m->sz == 1;
		encode(&c, d->r, s);
		break;
	case FRm:
		encode(&c, d->r, s);
		break;
	case FVex:
	case FVexUn:
		c.w = sz == 8;
		n = m->form == FVex;
		c.vex = 1 + x[1].r;
		encode(&c, n ? d->r : m->ext, s);
		break;
	case FImul:
		if (t->nopd == 1) {
			c.opc = 0xf7;
			encode(&c, 5, s);
		} else if (s->k == XImm) {
			setimm(&c, s, sz, 1);
			c.opc = c.nimm == 1 ? 0x6b : 0x69;
			encode(&c, d->r, &x[1]);
		} else {
			c.map = 1;
			c.opc = 0xaf;
			encode(&c, d->r, s);
		}
		break;
	case FUn:
		c.opc = 0xf7;
		encode(&c, m->opc, d);
		break;
	case FShift:
		if (s->k == XImm && (s->v & 0xff) == 1)
			c.opc = 0xd1;
		else if (s->k == XImm) {
			c.opc = 0xc1;
			c.nimm = 1;
			c.imm = s->v;
		} else {
			must(s->k == XReg && s->r == 1);
			c.opc = 0xd3;
		}
		encode(&c, m->opc, d);
		break;
	case FXadd:
		c.opc += sz > 1;
		c.byte = sz == 1 ? 3 : 0;
		encode(&c, s->r, d);
		break;
	case FXchg:
		if (s->k == XReg && d->k == XReg && (s->r == 0 || d->r == 0)) {
			opreg(c.w, 0x90, s->r | d->r);
			break;
		}
		c.opc = 0x86 + (sz > 1);
		c.byte = sz == 1 ? 3 : 0;
		if (s->k == XMem)
			encode(&c, d->r, s);
		else
			encode(&c, s->r, d);
		break;
	case FPush:
		opreg(0, 0x50, s->r);
		break;
	case FPop:
		opreg(0, 0x58, s->r);
		break;
	case FSet:
		c.byte = 1;
		encode(&c, 0, d);
		break;
	case FLit:
		p = codeneed(4);
		if (c.w)
			*p++ = 0x48;
		if (c.map)
			*p++ = 0x0f;
		*p++ = c.opc;
		codeput(p);
		break;
	case FSse:
		if (t->nopd == 3) {
			c.nimm = 1;
			c.imm = s->v;
			s++;
		}
		encode(&c, d->r, s);
		break;
	case FSseSt:
		if (d->k == XMem) {
			c.opc++;
			encode(&c, s->r, d);
		} else
			encode(&c, d->r, s);
		break;
	case FSseR:
		encode(&c, d->r, s);
		break;
	case FCvt:
		c.w = t->opd[0].sz == 8;
		encode(&c, d->r, s);
		break;
	case FCall:
		c.opc = 0xff;
		encode(&c, m->opc, s);
		break;
	case FBswap:
		c.w = sz == 8;
		p = codeneed(3);
		if (c.w || d->r > 7)
			*p++ = 0x40 | c.w << 3 | d->r >> 3;
		*p++ = 0x0f;
		*p++ = 0xc8 | (d->r & 7);
		codeput(p);
		break;
	default:
		die("unreachable");
	}
}

void
amd64_enc(Tpl *t, Ins *i, E *e)
{
	int n, len;

	len = qbe_load_relaxed(&t->n);
	for (n=0; n<len; n++)
		encins(&t->ins[n], i, e);
}

/* r <- the address of jump table n of the function */
void
amd64_encjtbl(int r, uint n)
{
	uchar *p;

	p = codeneed(7);
	r = regno[r];
	*p++ = 0x48 | r >> 3 << 2;
	*p++ = 0x8d;
	*p++ = (r & 7) << 3 | 5;
	codeput(put32(p, 0));
	codejtbl(n);
}

/* call, or jump to, a symbol */
void
amd64_encsym(int opc, Con *c)
{
	uchar *p;

	p = codeneed(8);
	*p = opc;
	if (c->type == CAddr) {
		coderel(1, QBE_PLT32, objref(c->sym), c->bits.i - 4);
		codeput(put32(p+1, 0));
	} else
		die("invalid call argument");
}

/* one of the instructions of vec.h, with a register or with constant
 * sym of the pool as its r/m operand; the immediate is imm, or none if
 * that is negative */
void
amd64_encvec(int pfx, int w, int map, int opc, int reg, int rm, uint32_t sym, int imm)
{
	Enc c;
	Opd x;

	c = (Enc){.pfx = pfx, .w = w, .map = map, .opc = opc};
	if (imm >= 0) {
		c.nimm = 1;
		c.imm = imm;
	}
	x = (Opd){.k = XMem, .base = -2, .index = -1, .rel = QBE_PC32, .sym = sym};
	if (rm >= 0)
		regopd(&x, rm);
	if (reg >= XMM0)
		reg -= XMM0;
	else if (reg > 0)
		reg = regno[reg];
	encode(&c, reg, &x);
}

/* op sym(%rip), r with the given relocation */
void
amd64_encrip(int pfx, int w, int map, int opc, int r, int rel, uint32_t sym)
{
	Enc c;
	Opd x;

	c = (Enc){.pfx = pfx, .w = w, .map = map, .opc = opc};
	x = (Opd){.k = XMem, .base = -2, .index = -1, .rel = rel, .sym = sym};
	encode(&c, r >= XMM0 ? r - XMM0 : regno[r], &x);
}

/* 20-byte Windows x64 4 KiB page-probe loop with target in %r10 and cursor in %r11. */
void
amd64_encprobeloop(void)
{
	static const uchar loop[20] = {
		0x49, 0x81, 0xeb, 0x00, 0x10, 0x00, 0x00, /* sub $4096, %r11 */
		0x4d, 0x39, 0xd3,                         /* cmp %r10, %r11 */
		0x76, 0x05,                               /* jbe .Lprobed */
		0x45, 0x84, 0x1b,                         /* test %r11b, (%r11) */
		0xeb, 0xef,                               /* jmp .Lprobe */
		0x45, 0x84, 0x12,                         /* test %r10b, (%r10) */
	};
	uchar *p;

	p = codeneed(sizeof loop);
	memcpy(p, loop, sizeof loop);
	codeput(p + sizeof loop);
}

/* 31-byte inline Windows x64 4 KiB stack probe for `n` bytes below %rsp.
 * Leaves %rsp untouched so prologue unwinding sees the exact stack depth
 * before, during, and after the probe. */
void
amd64_encprobe(uint64_t n)
{
	uchar *p;

	if (!fits32(-(int64_t)n))
		die("stack probe too large");
	p = codeneed(11);
	*p++ = 0x4c; *p++ = 0x8d; *p++ = 0x94; *p++ = 0x24; /* lea -n(%rsp), %r10 */
	p = put32(p, -(int64_t)n);
	*p++ = 0x49; *p++ = 0x89; *p++ = 0xe3;              /* mov %rsp, %r11 */
	codeput(p);
	amd64_encprobeloop();
}
