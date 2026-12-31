/* register choice for a whole function
 *
 * spill() leaves at most as many values in registers as there are, at every
 * point, and rega() then walks the blocks one by one and fixes every
 * disagreement with moves. This pass sits between the two and picks the
 * registers rega() should aim for, from the live ranges of the whole
 * function, the hottest first, so that few moves are left.
 *
 * It follows regalloc2 (Cranelift's allocator): values related by phis and
 * copies are merged into one bundle when their ranges do not overlap, and
 * bundles are given registers by priority, preferring the register that
 * saves the most moves. A bundle that fits no register is split: first into
 * its webs, then a web into blocks. Unlike regalloc2 nothing is spilled
 * here, and a choice is only a wish: rega() stays the one that guarantees a
 * correct assignment, so a range left without a register costs moves only.
 *
 * Each block is cut in chunks of 31 instructions of two points each, the
 * arguments' and the result's, so what a register holds during a chunk is
 * one 64-bit word and overlap is an `and`. With at most R registers, a
 * range costs O(R) per chunk it covers, and at most R ranges cover a
 * point, so the pass is linear in the size of the function times R^2,
 * plus sorting the bundles.
 */
#include "all.h"

typedef struct Web Web;
typedef struct Aff Aff;

enum {
	ChunkIns = 31,
	NoReg = -1,
	MemMoves = 2,  /* the moves that a load or a store counts for */
};

struct Web {
	int up;      /* union-find parent */
	int seg;     /* first range, linked by .next */
	int last;
	int bup;     /* parent in the bundle union-find */
	int bnext;   /* next web of the bundle */
	int blast;   /* last web of the bundle (of the root) */
	int nseg;    /* ranges in the bundle (of the root) */
	int span;    /* and the chunks they lie in, each range's counted */
	int aff;     /* first affinity */
	float heat;  /* loop weight of the hottest occurrence */
	float cost;  /* sum of the loop weights of the occurrences */
	char k;      /* register class */
	uchar soft;  /* any segment in this web has .soft */
	uchar bsoft; /* any web in this bundle has .soft */
	uchar apart; /* found no register for all its ranges */
	float move;  /* what its changes of register cost */
	float park;  /* what a slot in place of the registers costs */
};

struct Aff {
	int to;      /* web, or ~register */
	float w;
	int next;
};

typedef struct {
	int a, b;    /* ranges */
	float w;
} Pair;

typedef struct {
	float heat;
	int nseg;
	float cost;
	int id;
} BunKey;

/* Per-function state kept on the stack of color() to avoid repeated TLS
 * lookups (_tlv_get_addr) in inner loops. */
typedef struct {
	Seg *seg;
	uint nseg;
	Web *web;
	Aff *aff;
	uint naff;
	Pair *pair;
	uint npair;
	bits *occ;     /* what each register holds, by chunk */
	int nreg;      /* registers per chunk in occ */
	int gpr0;
	int ngpr;
	int fpr0;
	int nfpr;
	bits rglob;
	int *open;     /* temporary -> its range being built, or -1 */
	uint *first;   /* chunk -> the first range that ends in it or before */
	uint *over;    /* chunk -> its part of cross, up to the next one's */
	uint *cross;   /* the ranges that begin in the chunk or before, and end after it */
	Fn *fn;
	float demand[Tmp0]; /* moves that each register could save */
	float bw;      /* loop weight of the block being read */
	bits used;     /* callee-saved registers chosen so far */
	int apart;     /* some web is .apart */
} Color;

static inline int
point(Blk *b, int k)
{
	return (b->chunk + k / ChunkIns) * 64 + 2 * (k % ChunkIns);
}

static int
newseg(Color *cs, int t, int hi)
{
	uint n = cs->nseg;

	vgrow(&cs->seg, n+1);
	cs->seg[n] = (Seg){.t = t, .lo = hi, .hi = hi, .reg = NoReg, .web = n, .aff = -1, .at = -1};
	cs->open[t] = n;
	cs->nseg = n + 1;
	return (int)n;
}

static inline void
occupy(Color *cs, int r, int lo, int hi)
{
	int c, c0, c1, nreg, off;
	bits m, *occ;

	c0 = lo >> 6;
	c1 = hi >> 6;
	nreg = cs->nreg;
	off = r - cs->gpr0;
	occ = cs->occ;
	if (c0 == c1) {
		m = (~(bits)0 << (lo & 63)) & (~(bits)0 >> (63 - (hi & 63)));
		occ[c0 * nreg + off] |= m;
		return;
	}
	occ[c0 * nreg + off] |= ~(bits)0 << (lo & 63);
	for (c=c0+1; c<c1; c++)
		occ[c * nreg + off] = ~(bits)0;
	occ[c1 * nreg + off] |= ~(bits)0 >> (63 - (hi & 63));
}

static int
use(Color *cs, Ref r, int p, int *hi)
{
	int s;

	if (rtype(r) != RTmp)
		return -1;
	if (r.val < Tmp0) {
		if (hi[r.val] == -1)
			hi[r.val] = p;
		return -1;
	}
	s = cs->open[r.val];
	if (s == -1)
		s = newseg(cs, r.val, p);
	cs->seg[s].heat = cs->bw;
	cs->seg[s].cost += cs->bw;
	cs->seg[s].at = p;
	return s;
}

static void
usemem(Color *cs, Ref r, int p, int *hi)
{
	if (rtype(r) != RMem)
		return;
	use(cs, cs->fn->mem[r.val].base, p, hi);
	use(cs, cs->fn->mem[r.val].index, p, hi);
}

/* the range that ends the life of a value going backwards; a value that is
 * never read has a range of its own */
static int
def(Color *cs, int t, int p)
{
	int s;

	s = cs->open[t];
	if (s == -1)
		s = newseg(cs, t, p);
	cs->seg[s].lo = p;
	cs->seg[s].def = 1;
	cs->seg[s].heat = cs->bw;
	cs->seg[s].cost += cs->bw;
	cs->open[t] = -1;
	return s;
}

static void
addpair(Color *cs, int a, int b)
{
	if (a == -1 || b == -1)
		return;
	vgrow(&cs->pair, cs->npair+1);
	cs->pair[cs->npair++] = (Pair){a, b, cs->bw};
}

static void
addaff(Color *cs, int s, int to, float w)
{
	vgrow(&cs->aff, cs->naff+1);
	cs->aff[cs->naff] = (Aff){to, w, cs->seg[s].aff};
	cs->seg[s].aff = cs->naff++;
}

static void
addreg(Color *cs, int s, int r)
{
	if (s == -1 || BIT(r) & cs->rglob)
		return;
	addaff(cs, s, ~r, cs->bw);
	cs->demand[r] += cs->bw;
}

static inline int
regcpy(Ins *i)
{
	return i->op == Ocopy && isreg(i->arg[0]);
}

static void
rangesof(Color *cs, Blk *b)
{
	int hi[Tmp0], k, k1, p, end, n, r, s, a0, a1, tied;
	bits rs, rglob = cs->rglob;
	Ins *i;
	Phi *ph;

	cs->bw = b->freq;
	b->seg0 = cs->nseg;
	end = (b->chunk + b->nins / ChunkIns) * 64 + 63;
	for (r=0; r<Tmp0; r++)
		hi[r] = -1;
	for (rs=b->liveout_r & ~rglob; rs; rs&=rs-1)
		hi[bs_firstbit(rs)] = end;
	for (n=0; n<b->nliveout_t; n++)
		newseg(cs, b->liveout_t[n], end);
	use(cs, b->jmp.arg, end, hi);
	for (k=b->nins; k-->0;) {
		i = &b->ins[k];
		if (regcpy(i)) {
			/* copies out of registers happen all at once */
			for (k1=k; k>0 && regcpy(&b->ins[k-1]); k--)
				;
			p = point(b, k);
			for (; k1>=k; k1--) {
				i = &b->ins[k1];
				r = i->arg[0].val;
				if (isreg(i->to) && !(BIT(i->to.val) & rglob)) {
					s = i->to.val;
					occupy(cs, s, point(b, k1)+1,
						hi[s] != -1 ? hi[s] : point(b, k1)+1);
					hi[s] = -1;
				} else if (rtype(i->to) == RTmp && !isreg(i->to))
				if (cs->open[i->to.val] != -1)
					addreg(cs, def(cs, i->to.val, point(b, k1)+1), r);
				if (hi[r] == -1)
					hi[r] = p;
			}
			continue;
		}
		p = point(b, k);
		if (i->op == Ocall) {
			rs = callregs(i);
			for (n=0; (r=T.rsave[n])>=0; n++) {
				if (BIT(r) & rglob || (!(BIT(r) & rs) && hi[r] == -1))
					continue;
				occupy(cs, r, p+1, hi[r] != -1 ? hi[r] : p+1);
				hi[r] = -1;
			}
			for (rs=T.argregs(i->arg[1], 0) & ~rglob; rs; rs&=rs-1)
				hi[bs_firstbit(rs)] = p;
			use(cs, i->arg[0], p, hi);
			continue;
		}
		s = -1;
		r = -1;
		if (rtype(i->to) == RTmp) {
			r = i->to.val;
			if (r >= Tmp0)
				s = def(cs, r, p+1);
			else if (!(BIT(r) & rglob)) {
				occupy(cs, r, p+1, hi[r] != -1 ? hi[r] : p+1);
				hi[r] = -1;
			}
		}
		usemem(cs, i->arg[0], p, hi);
		usemem(cs, i->arg[1], p, hi);
		/* arg 1 first: the result of a two-address operation can't take
		 * its register when it dies here */
		tied = T.tied ? T.tied(i->op) : 0;
		a0 = rtype(i->arg[0]) == RTmp && !isreg(i->arg[0])
			&& cs->open[i->arg[0].val] == -1;
		a1 = rtype(i->arg[1]) == RTmp && !isreg(i->arg[1])
			&& cs->open[i->arg[1].val] == -1;
		if (req(i->arg[0], i->arg[1]))
			a1 = 0;
		k1 = use(cs, i->arg[1], p, hi);
		if (a1 && tied == 2 && s != -1) {
			cs->seg[k1].hi = p+1;
			cs->seg[k1].soft = 1;
		} else if (a1 && (tied == 1 || isxsel(i->op)))
			addpair(cs, s, k1);
		k1 = use(cs, i->arg[0], p, hi);
		if (a0 && (tied || isxsel(i->op)
		|| (i->op == Ocopy && i->imm != ApartCopy)))
			addpair(cs, s, k1);
		if (i->op == Ocopy && s == -1 && r != -1)
			addreg(cs, k1, r);
	}
	p = b->chunk * 64;
	for (r=0; r<Tmp0; r++)
		if (hi[r] != -1 && !(BIT(r) & rglob))
			occupy(cs, r, p, hi[r]);
	b->phiseg = 0;
	for (n=0, ph=b->phi; ph; ph=ph->link)
		n++;
	if (n)
		b->phiseg = alloc(n * sizeof b->phiseg[0]);
	for (n=0, ph=b->phi; ph; ph=ph->link, n++) {
		b->phiseg[n] = -1;
		if (rtype(ph->to) == RTmp && cs->open[ph->to.val] != -1)
			b->phiseg[n] = def(cs, ph->to.val, p);
	}
	b->inseg = alloc((b->nlivein_t + 1) * sizeof b->inseg[0]);
	for (n=0; n<b->nlivein_t; n++) {
		s = cs->open[b->livein_t[n]];
		b->inseg[n] = s;
		if (s == -1)
			continue;
		cs->seg[s].lo = p;
		cs->open[b->livein_t[n]] = -1;
	}
	b->seg1 = cs->nseg;
}

static inline int
find(Web *web, int w)
{
	while (web[w].up != w)
		w = web[w].up = web[web[w].up].up;
	return w;
}

static inline int
bfind(Web *web, int w)
{
	while (web[w].bup != w)
		w = web[w].bup = web[web[w].bup].bup;
	return w;
}

static void
edge(Color *cs, Blk *b, Blk *s)
{
	Phi *p;
	Web *web = cs->web;
	int *outmap = cs->open;
	int n, x, y;
	uint a;

	for (n=0; n<s->nlivein_t; n++) {
		x = s->inseg[n];
		if (x == -1)
			continue;
		y = outmap[s->livein_t[n]];
		if (y == -1)
			continue;
		x = find(web, x);
		y = find(web, y);
		if (x < y)
			web[y].up = x;
		else
			web[x].up = y;
	}
	cs->bw = b->freq < s->freq ? b->freq : s->freq;
	for (n=0, p=s->phi; p; p=p->link, n++) {
		if (s->phiseg[n] == -1)
			continue;
		for (a=0; a<p->narg; a++)
			if (p->blk[a] == b && rtype(p->arg[a]) == RTmp) {
				int tv = p->arg[a].val;
				if (tv >= Tmp0)
					addpair(cs, s->phiseg[n], outmap[tv]);
			}
	}
}

static inline int
overlap(Seg *x, Seg *y)
{
	/* an argument kept apart from its own result only is no conflict
	 * between bundles */
	return x->lo <= y->hi - y->soft && y->lo <= x->hi - x->soft;
}

/* Finds the ranges of each chunk: a block has them by their ends, the last
 * first. As many cross a chunk's end as there are registers, at most. */
static void
chunks(Color *cs, uint nc)
{
	Fn *fn = cs->fn;
	Seg *seg = cs->seg;
	Blk *b;
	uint n, x, pass, *at;
	int c, end;

	cs->first = alloc(nc * sizeof cs->first[0]);
	cs->over = alloc((nc + 1) * sizeof cs->over[0]);
	at = cs->over;
	for (pass=0; pass<2; pass++) {
		for (n=0; n<fn->nblk; n++) {
			b = fn->rpo[n];
			end = b->chunk + b->nins / ChunkIns;
			for (c=end, x=b->seg0; c>=b->chunk; c--) {
				while (x < b->seg1 && seg[x].hi >> 6 > c)
					x++;
				cs->first[c] = x;
			}
			if (end == b->chunk)
				continue;
			for (x=b->seg0; x<b->seg1; x++)
				for (c=seg[x].lo>>6; c<seg[x].hi>>6; c++)
					if (pass)
						cs->cross[at[c]++] = x;
					else
						at[c]++;
		}
		if (pass)
			break;
		for (n=0, x=0; n<=nc; n++) {
			uint k = at[n];
			at[n] = x;
			x += k;
		}
		cs->cross = alloc((x + 1) * sizeof cs->cross[0]);
	}
	/* each part's begin is where the one before it ends now */
	for (n=nc; n-->0;)
		at[n+1] = at[n];
	at[0] = 0;
}

static inline int
meets(const Color *cs, uint x, Seg *s, int b)
{
	return overlap(&cs->seg[x], s) && bfind(cs->web, cs->seg[x].web) == b;
}

/* do two bundles hold values at the same time? looks at the chunks of the
 * one that has fewer */
static int
clash(Color *cs, int a, int b)
{
	Web *web = cs->web;
	Seg *seg = cs->seg;
	Blk **rpo = cs->fn->rpo;
	int w, s, c;
	uint x;
	Blk *bl;

	if (web[a].span > web[b].span) {
		c = a;
		a = b;
		b = c;
	}
	for (w=a; w!=-1; w=web[w].bnext)
		for (s=web[w].seg; s!=-1; s=seg[s].next) {
			Seg *ss = &seg[s];
			int slo = ss->lo;
			bl = rpo[ss->blk];
			c = ss->hi >> 6;
			for (x=cs->over[c]; x<cs->over[c+1]; x++)
				if (meets(cs, cs->cross[x], ss, b))
					return 1;
			for (x=cs->first[c]; x<bl->seg1; x++) {
				if (seg[x].hi < slo)
					break;
				if (meets(cs, x, ss, b))
					return 1;
			}
		}
	return 0;
}

static void
join(Color *cs, int a, int b)
{
	Web *web = cs->web;
	int t;

	a = bfind(web, cs->seg[a].web);
	b = bfind(web, cs->seg[b].web);
	if (a == b || web[a].k != web[b].k)
		return;
	if (web[a].nseg > web[b].nseg) {
		t = a;
		a = b;
		b = t;
	}
	if (clash(cs, a, b))
		return;
	web[a].bup = b;
	web[web[b].blast].bnext = a;
	web[b].blast = web[a].blast;
	web[b].nseg += web[a].nseg;
	web[b].span += web[a].span;
	web[b].cost += web[a].cost;
	web[b].bsoft |= web[a].bsoft;
	if (web[a].heat > web[b].heat)
		web[b].heat = web[a].heat;
}

/* the registers of avail that nothing else holds during a range */
static inline bits
segfree(const Color *cs, const Seg *s, bits avail, int soft)
{
	int c, c0, c1, hi, r, nreg, gpr0;
	bits m, a, *o;

	hi = s->hi;
	if (s->soft && !soft)
		hi--;
	c0 = s->lo >> 6;
	c1 = hi >> 6;
	nreg = cs->nreg;
	gpr0 = cs->gpr0;
	if (c0 == c1) {
		m = (~(bits)0 << (s->lo & 63)) & (~(bits)0 >> (63 - (hi & 63)));
		o = cs->occ + c0 * nreg - gpr0;
		for (a=avail; a; a&=a-1) {
			r = bs_firstbit(a);
			if (o[r] & m)
				avail &= ~BIT(r);
		}
		return avail;
	}
	for (c=c0; c<=c1 && avail; c++) {
		m = ~(bits)0;
		if (c == c0)
			m &= ~(bits)0 << (s->lo & 63);
		if (c == c1)
			m &= ~(bits)0 >> (63 - (hi & 63));
		o = cs->occ + c * nreg - gpr0;
		for (a=avail; a; a&=a-1) {
			r = bs_firstbit(a);
			if (o[r] & m)
				avail &= ~BIT(r);
		}
	}
	return avail;
}

static bits
webfree(const Color *cs, int w, bits avail, int soft)
{
	const Seg *seg = cs->seg;
	int s;

	for (s=cs->web[w].seg; s!=-1 && avail; s=seg[s].next)
		if (seg[s].reg == NoReg)
			avail = segfree(cs, &seg[s], avail, soft);
	return avail;
}

/* what each register would save a web in moves */
static void
score(const Color *cs, int w, float *sc)
{
	const Aff *aff = cs->aff;
	const Web *web = cs->web;
	const Seg *seg = cs->seg;
	int a, r, n;

	for (a=web[w].aff; a!=-1; a=aff[a].next) {
		n = aff[a].to;
		if (n < 0)
			r = ~n;
		else
			r = seg[web[n].seg].reg;
		if (r != NoReg)
			sc[r] += 2 * aff[a].w;
	}
}

/* the best register of a set: the one that saves the most moves, then a
 * caller-saved one or one that is saved already, then the one others want
 * the least */
static int
pick(const Color *cs, bits set, float *sc)
{
	int r, best;
	float s, bs, d, bd;
	bits used = cs->used;
	const float *demand = cs->demand;

	best = NoReg;
	bs = bd = 0;
	for (; set; set&=set-1) {
		r = bs_firstbit(set);
		/* a callee-saved register costs a push and a pop, once */
		s = sc[r] + (used & BIT(r) ? 4 : 0);
		d = demand[r];
		if (best == NoReg || s > bs || (s == bs && d < bd)) {
			best = r;
			bs = s;
			bd = d;
		}
	}
	return best;
}

static inline void
assign(Color *cs, Seg *s, int r)
{
	s->reg = r;
	cs->used |= BIT(r);
	/* the point that keeps an argument apart from its result was only
	 * tested: the result holds it now or never */
	occupy(cs, r, s->lo, s->hi - s->soft);
}

static void
colorweb(Color *cs, int w, bits cls)
{
	float sc[Tmp0], cov[Tmp0];
	Seg *seg = cs->seg;
	Blk **rpo = cs->fn->rpo;
	int s, r, left, first;
	bits f, a;

	memset(sc, 0, sizeof sc);
	score(cs, w, sc);
	if (cs->web[w].soft) {
		if (!(f = webfree(cs, w, cls, 1)))
			f = webfree(cs, w, cls, 0);
	} else {
		f = webfree(cs, w, cls, 0);
	}
	if (f) {
		r = pick(cs, f, sc);
		for (s=cs->web[w].seg; s!=-1; s=seg[s].next)
			assign(cs, &seg[s], r);
		return;
	}
	/* no register is free everywhere: cover the hottest blocks with one,
	 * then go on with what is left; each round takes a register away.
	 * Each round only occupies the removed register r, so seg[s].free
	 * computed on round 0 stays exact when intersected with cls. */
	cs->web[w].apart = 1;
	cs->apart = 1;
	first = 1;
	do {
		memset(cov, 0, sizeof cov);
		left = 0;
		for (s=cs->web[w].seg; s!=-1; s=seg[s].next)
			if (seg[s].reg == NoReg) {
				bits sf = first ? segfree(cs, &seg[s], cls, 0) : (seg[s].free & cls);
				seg[s].free = sf;
				if (sf) {
					/* more than none where no run goes */
					float lp = rpo[seg[s].blk]->freq + 1e-9f;
					for (a=sf; a; a&=a-1)
						cov[bs_firstbit(a)] += lp;
					left = 1;
				}
			}
		first = 0;
		if (!left)
			break;
		f = 0;
		for (r=0; r<Tmp0; r++)
			if (cov[r]) {
				f |= BIT(r);
				cov[r] = 2*cov[r] + sc[r];
			}
		r = pick(cs, f, cov);
		for (s=cs->web[w].seg; s!=-1; s=seg[s].next)
			if (seg[s].reg == NoReg && seg[s].free & BIT(r))
				assign(cs, &seg[s], r);
		cls &= ~BIT(r);
	} while (cls);
}

static void
colorbundle(Color *cs, int b)
{
	float sc[Tmp0];
	Web *web = cs->web;
	Seg *seg = cs->seg;
	int w, s, r, soft;
	bits f, cls;

	cls = web[b].k == 0
		? (BIT(cs->ngpr) - 1) << cs->gpr0
		: (BIT(cs->nfpr) - 1) << cs->fpr0;
	cls &= ~cs->rglob;
	if (web[b].bnext == -1) {
		colorweb(cs, b, cls);
		return;
	}
	f = 0;
	for (soft=web[b].bsoft ? 1 : 0; soft>=0 && !f; soft--)
		for (f=cls, w=b; w!=-1 && f; w=web[w].bnext)
			f = webfree(cs, w, f, soft);
	if (f) {
		memset(sc, 0, sizeof sc);
		for (w=b; w!=-1; w=web[w].bnext)
			score(cs, w, sc);
		r = pick(cs, f, sc);
		for (w=b; w!=-1; w=web[w].bnext)
			for (s=web[w].seg; s!=-1; s=seg[s].next)
				assign(cs, &seg[s], r);
	} else
		for (w=b; w!=-1; w=web[w].bnext)
			colorweb(cs, w, cls);
}

/* what the edge from b to s costs the webs that found no register */
static void
edgecost(Color *cs, Blk *b, Blk *s)
{
	int *out = cs->open;
	Seg *seg = cs->seg;
	Web *web;
	float f;
	Phi *p;
	int n, x, y;
	uint a;

	f = b->freq < s->freq ? b->freq : s->freq;
	for (n=0; n<s->nlivein_t; n++) {
		x = s->inseg[n];
		y = out[s->livein_t[n]];
		if (x != -1 && y != -1 && seg[x].reg != seg[y].reg)
			cs->web[seg[x].web].move += f;
	}
	for (p=s->phi; p; p=p->link)
		for (a=0; a<p->narg; a++)
			if (p->blk[a] == b && rtype(p->arg[a]) == RTmp
			&& (y = out[p->arg[a].val]) != -1) {
				web = &cs->web[seg[y].web];
				web->park += MemMoves * f;
			}
}

static inline int
parks(const Color *cs, int s)
{
	const Web *w;

	if (s == -1)
		return 0;
	w = &cs->web[cs->seg[s].web];
	return w->apart && w->move > w->park;
}

/* Gives a slot to each web that found no register for all its ranges and
 * whose moves from one register to the next cost more than to store it once
 * and load it where a block reads it. It is mostly a value that a hot loop
 * only passes by, for a path that seldom runs or for what comes later.
 * (LLVM's greedy allocator splits such a range around the loop.)
 * Is linear, apart from sorting the new instructions. */
static int
park(Color *cs)
{
	static const int units[] = {1, 2, 1, 2, 4};
	Fn *fn = cs->fn;
	Seg *s;
	Blk *b;
	Phi *p;
	Ins i;
	Tmp *t;
	Add *add;
	uint n, a, x, nadd;
	int k, m, cls;

	for (x=0; x<cs->nseg; x++) {
		s = &cs->seg[x];
		if (s->def || s->at != -1)
			cs->web[s->web].park += MemMoves * fn->rpo[s->blk]->freq;
	}
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (k=0; k<b->nliveout_t; k++)
			cs->open[b->liveout_t[k]] = (int)b->seg0 + k;
		if (b->s1)
			edgecost(cs, b, b->s1);
		if (b->s2 && b->s2 != b->s1)
			edgecost(cs, b, b->s2);
		for (x=0; x<b->njtbl; x++)
			if (firstto(b, x))
				edgecost(cs, b, b->jtbl[x]);
		for (k=0; k<b->nliveout_t; k++)
			cs->open[b->liveout_t[k]] = -1;
	}
	add = vnew(0, sizeof add[0], PFn);
	nadd = 0;
	for (x=0; x<cs->nseg; x++) {
		s = &cs->seg[x];
		if (!parks(cs, x))
			continue;
		b = fn->rpo[s->blk];
		t = &fn->tmp[s->t];
		cls = t->cls;
		if (t->slot == -1) {
			fn->slot += -fn->slot & (units[cls] - 1);
			t->slot = fn->slot;
			fn->slot += units[cls];
		}
		if (s->def) {
			k = s->lo == b->chunk * 64 ? 0
				: ((s->lo >> 6) - b->chunk) * ChunkIns
				+ (s->lo & 63) / 2 + 1;
			/* a load from the slot itself stores nothing */
			if (k && b->ins[k-1].op == Oload
			&& req(b->ins[k-1].arg[0], SLOT(t->slot)))
				continue;
			while (k && k < (int)b->nins && regcpy(&b->ins[k-1])
			&& regcpy(&b->ins[k]))
				k++;
			i = (Ins){.op = Ostorew + cls,
				.arg = {TMP(s->t), SLOT(t->slot)}};
			putins(&add, &nadd, b, k, i);
		} else if (s->at != -1) {
			k = ((s->at >> 6) - b->chunk) * ChunkIns + (s->at & 63) / 2;
			if (k > (int)b->nins)
				k = b->nins;
			i = (Ins){.op = Oload, .cls = cls,
				.to = TMP(s->t), .arg = {SLOT(t->slot)}};
			putins(&add, &nadd, b, k, i);
		}
	}
	if (!nadd)
		return 0;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (k=0; k<b->nliveout_t; k++)
			cs->open[b->liveout_t[k]] = (int)b->seg0 + k;
		for (x=0; x<2+b->njtbl; x++) {
			Blk *to = x == 0 ? b->s1 : x == 1 ? b->s2 : b->jtbl[x-2];
			if (!to)
				continue;
			for (p=to->phi; p; p=p->link)
				for (a=0; a<p->narg; a++)
					if (p->blk[a] == b && rtype(p->arg[a]) == RTmp
					&& parks(cs, cs->open[p->arg[a].val]))
						p->arg[a] = SLOT(fn->tmp[p->arg[a].val].slot);
		}
		for (k=0; k<b->nliveout_t; k++)
			cs->open[b->liveout_t[k]] = -1;
		for (k=m=0; k<b->nliveout_t; k++)
			if (!parks(cs, (int)b->seg0 + k))
				b->liveout_t[m++] = b->liveout_t[k];
		b->nliveout_t = m;
		for (k=m=0; k<b->nlivein_t; k++)
			if (!parks(cs, b->inseg[k]))
				b->livein_t[m++] = b->livein_t[k];
		b->nlivein_t = m;
	}
	insertall(fn, add, nadd, 0, fn->nblk);
	return 1;
}

static inline int
bkey_lt(BunKey a, BunKey b)
{
	if (a.heat != b.heat)
		return a.heat > b.heat;
	if (a.nseg != b.nseg)
		return a.nseg > b.nseg;
	if (a.cost != b.cost)
		return a.cost > b.cost;
	return a.id < b.id;
}

static inline int
pair_lt(Pair a, Pair b)
{
	if (a.w != b.w)
		return a.w > b.w;
	if (a.a != b.a)
		return a.a < b.a;
	return a.b < b.b;
}

DEF_INTROSORT(sort_bkeys, BunKey, bkey_lt)
DEF_INTROSORT(sort_pairs, Pair, pair_lt)

static int
colorall(Fn *fn_, int again)
{
	Color cs;
	Blk *b;
	uint n, x;
	int nc, w, nb, a;
	BunKey *bkeys;

	memset(&cs, 0, sizeof cs);
	cs.fn = fn_;
	cs.seg = vnew(256, sizeof cs.seg[0], PFn);
	cs.aff = vnew(64, sizeof cs.aff[0], PFn);
	cs.pair = vnew(64, sizeof cs.pair[0], PFn);
	cs.gpr0 = T.gpr0;
	cs.ngpr = T.ngpr;
	cs.fpr0 = T.fpr0;
	cs.nfpr = T.nfpr;
	cs.rglob = T.rglob;
	cs.nreg = T.fpr0 + T.nfpr - T.gpr0;
	cs.open = alloc(fn_->ntmp * sizeof cs.open[0]);
	for (a=0; a<fn_->ntmp; a++)
		cs.open[a] = -1;
	for (nc=0, n=0; n<fn_->nblk; n++) {
		b = fn_->rpo[n];
		b->chunk = nc;
		nc += b->nins / ChunkIns + 1;
	}
	cs.occ = alloc((ulong)nc * cs.nreg * sizeof cs.occ[0]);

	/* 1. ranges */
	for (n=0; n<fn_->nblk; n++) {
		rangesof(&cs, fn_->rpo[n]);
		for (x=fn_->rpo[n]->seg0; x<cs.nseg; x++)
			cs.seg[x].blk = n;
	}
	chunks(&cs, nc);

	/* 2. webs: the ranges of a value that are in a register on both sides
	 * of an edge. Reuse cs.open[] as an O(1) outseg map per block. */
	for (a=0; a<fn_->ntmp; a++)
		cs.open[a] = -1;
	cs.web = alloc((cs.nseg + 1) * sizeof cs.web[0]);
	for (x=0; x<cs.nseg; x++)
		cs.web[x].up = x;
	for (n=0; n<fn_->nblk; n++) {
		b = fn_->rpo[n];
		for (a=0; a<b->nliveout_t; a++)
			cs.open[b->liveout_t[a]] = (int)(b->seg0 + a);
		if (b->s1)
			edge(&cs, b, b->s1);
		if (b->s2 && b->s2 != b->s1)
			edge(&cs, b, b->s2);
		for (x=0; x<b->njtbl; x++)
			if (firstto(b, x))
				edge(&cs, b, b->jtbl[x]);
		for (a=0; a<b->nliveout_t; a++)
			cs.open[b->liveout_t[a]] = -1;
	}
	for (x=0; x<cs.nseg; x++) {
		w = find(cs.web, x);
		cs.seg[x].web = w;
		cs.seg[x].next = -1;
		if (w == (int)x) {
			cs.web[w].bup = w;
			cs.web[w].bnext = -1;
			cs.web[w].blast = w;
			cs.web[w].seg = x;
			cs.web[w].aff = -1;
			cs.web[w].k = KBASE(fn_->tmp[cs.seg[x].t].cls);
		} else
			cs.seg[cs.web[w].last].next = x;
		cs.web[w].last = x;
		cs.web[w].nseg++;
		cs.web[w].span += 1 + (cs.seg[x].hi >> 6) - (cs.seg[x].lo >> 6);
		cs.web[w].cost += cs.seg[x].cost;
		if (cs.seg[x].soft) {
			cs.web[w].soft = 1;
			cs.web[w].bsoft = 1;
		}
		if (cs.seg[x].heat > cs.web[w].heat)
			cs.web[w].heat = cs.seg[x].heat;
	}
	for (x=0; x<cs.nseg; x++) {
		w = cs.seg[x].web;
		for (a=cs.seg[x].aff; a!=-1;) {
			int nx = cs.aff[a].next;
			cs.aff[a].next = cs.web[w].aff;
			cs.web[w].aff = a;
			a = nx;
		}
	}

	/* 3. bundles, the hottest moves first */
	if (cs.npair > 1)
		sort_pairs(cs.pair, cs.npair);
	for (x=0; x<cs.npair; x++) {
		join(&cs, cs.pair[x].a, cs.pair[x].b);
		a = cs.seg[cs.pair[x].a].web;
		w = cs.seg[cs.pair[x].b].web;
		if (a == w)
			continue;
		vgrow(&cs.aff, cs.naff+2);
		cs.aff[cs.naff] = (Aff){w, cs.pair[x].w, cs.web[a].aff};
		cs.web[a].aff = cs.naff++;
		cs.aff[cs.naff] = (Aff){a, cs.pair[x].w, cs.web[w].aff};
		cs.web[w].aff = cs.naff++;
	}

	/* 4. registers, the hottest bundles first */
	cs.used = 0;
	for (n=0; T.rsave[n]>=0; n++)
		cs.used |= BIT(T.rsave[n]);
	bkeys = alloc((cs.nseg + 1) * sizeof bkeys[0]);
	for (nb=0, x=0; x<cs.nseg; x++)
		if (cs.seg[x].web == (int)x && cs.web[x].bup == (int)x) {
			Web *wb = &cs.web[x];
			bkeys[nb++] = (BunKey){wb->heat, wb->nseg, wb->cost, (int)x};
		}
	if (nb > 1)
		sort_bkeys(bkeys, (uint)nb);
	for (a=0; a<nb; a++)
		colorbundle(&cs, bkeys[a].id);
	fn_->seg = cs.seg;
	if (cs.apart && !again) {
		for (a=0; a<fn_->ntmp; a++)
			cs.open[a] = -1;
		if (park(&cs))
			return 1;
	}

	if (debug['R']) {
		fprintf(stderr, "\n> Register wishes:\n");
		for (n=0; n<fn_->nblk; n++) {
			b = fn_->rpo[n];
			fprintf(stderr, "\t%s (%d)\n", b->name, b->loop);
			for (x=b->seg0; x<b->seg1; x++)
				fprintf(stderr, "\t\t%-10s %d.%d-%d.%d web %d bundle %d R%d\n",
					fn_->tmp[cs.seg[x].t].name,
					cs.seg[x].lo/64 - b->chunk, cs.seg[x].lo%64,
					cs.seg[x].hi/64 - b->chunk, cs.seg[x].hi%64,
					cs.seg[x].web, bfind(cs.web, cs.seg[x].web), cs.seg[x].reg);
		}
	}
	return 0;
}

/* requires rpo, loops, freq, spill() */
void
color(Fn *fn)
{
	if (colorall(fn, 0))
		colorall(fn, 1);
}
