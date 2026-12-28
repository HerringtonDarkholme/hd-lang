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
};

struct Web {
	int up;      /* union-find parent */
	int seg;     /* first range, linked by .next */
	int last;
	int bup;     /* parent in the bundle union-find */
	int bnext;   /* next web of the bundle */
	int blast;   /* last web of the bundle (of the root) */
	int nseg;    /* ranges in the bundle (of the root) */
	int aff;     /* first affinity */
	uint heat;   /* loop weight of the hottest occurrence */
	uint cost;   /* sum of the loop weights of the occurrences */
	char k;      /* register class */
};

struct Aff {
	int to;      /* web, or ~register */
	uint w;
	int next;
};

typedef struct {
	int a, b;    /* ranges */
	uint w;
} Pair;

static THREAD Seg *seg;
static THREAD uint nseg;
static THREAD Web *web;
static THREAD Aff *aff;
static THREAD uint naff;
static THREAD Pair *pair;
static THREAD uint npair;
static THREAD bits *occ;     /* what each register holds, by chunk */
static THREAD int nreg;      /* registers per chunk in occ */
static THREAD int *open;     /* temporary -> its range being built, or -1 */
static THREAD Fn *fn;
static THREAD uint demand[Tmp0]; /* moves that each register could save */
static THREAD uint bw;       /* loop weight of the block being read */
static THREAD bits used;     /* callee-saved registers chosen so far */

static inline int
point(Blk *b, int k)
{
	return (b->chunk + k / ChunkIns) * 64 + 2 * (k % ChunkIns);
}

static int
newseg(int t, int hi)
{
	vgrow(&seg, nseg+1);
	seg[nseg] = (Seg){.t = t, .lo = hi, .hi = hi, .reg = NoReg, .web = nseg, .aff = -1};
	open[t] = nseg;
	return nseg++;
}

static void
occupy(int r, int lo, int hi)
{
	int c;
	bits m;

	for (c=lo/64; c<=hi/64; c++) {
		m = ~(bits)0;
		if (c == lo/64)
			m &= ~(bits)0 << lo%64;
		if (c == hi/64)
			m &= ~(bits)0 >> (63 - hi%64);
		occ[c * nreg + r - T.gpr0] |= m;
	}
}

static int
use(Ref r, int p, int *hi)
{
	int s;

	if (rtype(r) != RTmp)
		return -1;
	if (r.val < Tmp0) {
		if (hi[r.val] == -1)
			hi[r.val] = p;
		return -1;
	}
	s = open[r.val];
	if (s == -1)
		s = newseg(r.val, p);
	seg[s].heat = bw;
	seg[s].cost += bw;
	return s;
}

static void
usemem(Ref r, int p, int *hi)
{
	if (rtype(r) != RMem)
		return;
	use(fn->mem[r.val].base, p, hi);
	use(fn->mem[r.val].index, p, hi);
}

/* the range that ends the life of a value going backwards; a value that is
 * never read has a range of its own */
static int
def(int t, int p)
{
	int s;

	s = open[t];
	if (s == -1)
		s = newseg(t, p);
	seg[s].lo = p;
	seg[s].heat = bw;
	seg[s].cost += bw;
	open[t] = -1;
	return s;
}

static void
addpair(int a, int b)
{
	if (a == -1 || b == -1)
		return;
	vgrow(&pair, npair+1);
	pair[npair++] = (Pair){a, b, bw};
}

static void
addaff(int s, int to, uint w)
{
	vgrow(&aff, naff+1);
	aff[naff] = (Aff){to, w, seg[s].aff};
	seg[s].aff = naff++;
}

static void
addreg(int s, int r)
{
	if (s == -1 || BIT(r) & T.rglob)
		return;
	addaff(s, ~r, bw);
	demand[r] += bw;
}

static inline int
regcpy(Ins *i)
{
	return i->op == Ocopy && isreg(i->arg[0]);
}

static void
rangesof(Blk *b)
{
	int hi[Tmp0], k, k1, p, end, n, r, s, a0, a1, tied;
	bits rs;
	Ins *i;
	Phi *ph;

	bw = b->loop;
	b->seg0 = nseg;
	end = (b->chunk + b->nins / ChunkIns) * 64 + 63;
	for (r=0; r<Tmp0; r++)
		hi[r] = -1;
	for (rs=b->liveout_r & ~T.rglob; rs; rs&=rs-1)
		hi[bs_firstbit(rs)] = end;
	for (n=0; n<b->nliveout_t; n++)
		newseg(b->liveout_t[n], end);
	use(b->jmp.arg, end, hi);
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
				if (isreg(i->to) && !(BIT(i->to.val) & T.rglob)) {
					s = i->to.val;
					occupy(s, point(b, k1)+1,
						hi[s] != -1 ? hi[s] : point(b, k1)+1);
					hi[s] = -1;
				} else if (rtype(i->to) == RTmp && !isreg(i->to))
				if (open[i->to.val] != -1)
					addreg(def(i->to.val, point(b, k1)+1), r);
				if (hi[r] == -1)
					hi[r] = p;
			}
			continue;
		}
		p = point(b, k);
		if (i->op == Ocall) {
			rs = T.retregs(i->arg[1], 0);
			for (n=0; (r=T.rsave[n])>=0; n++) {
				if (BIT(r) & T.rglob)
					continue;
				occupy(r, p+1, hi[r] != -1 ? hi[r] : p+1);
				hi[r] = -1;
			}
			for (rs=T.argregs(i->arg[1], 0) & ~T.rglob; rs; rs&=rs-1)
				hi[bs_firstbit(rs)] = p;
			use(i->arg[0], p, hi);
			continue;
		}
		s = -1;
		r = -1;
		if (rtype(i->to) == RTmp) {
			r = i->to.val;
			if (r >= Tmp0)
				s = def(r, p+1);
			else if (!(BIT(r) & T.rglob)) {
				occupy(r, p+1, hi[r] != -1 ? hi[r] : p+1);
				hi[r] = -1;
			}
		}
		usemem(i->arg[0], p, hi);
		usemem(i->arg[1], p, hi);
		/* arg 1 first: the result of a two-address operation can't take
		 * its register when it dies here */
		tied = T.tied ? T.tied(i->op) : 0;
		a0 = rtype(i->arg[0]) == RTmp && !isreg(i->arg[0])
			&& open[i->arg[0].val] == -1;
		a1 = rtype(i->arg[1]) == RTmp && !isreg(i->arg[1])
			&& open[i->arg[1].val] == -1;
		if (req(i->arg[0], i->arg[1]))
			a1 = 0;
		k1 = use(i->arg[1], p, hi);
		if (a1 && tied == 2 && s != -1) {
			seg[k1].hi = p+1;
			seg[k1].soft = 1;
		} else if (a1 && (tied == 1 || isxsel(i->op)))
			addpair(s, k1);
		k1 = use(i->arg[0], p, hi);
		if (a0 && (tied || isxsel(i->op) || i->op == Ocopy))
			addpair(s, k1);
		if (i->op == Ocopy && s == -1 && r != -1)
			addreg(k1, r);
	}
	p = b->chunk * 64;
	for (r=0; r<Tmp0; r++)
		if (hi[r] != -1 && !(BIT(r) & T.rglob))
			occupy(r, p, hi[r]);
	b->phiseg = 0;
	for (n=0, ph=b->phi; ph; ph=ph->link)
		n++;
	if (n)
		b->phiseg = alloc(n * sizeof b->phiseg[0]);
	for (n=0, ph=b->phi; ph; ph=ph->link, n++) {
		b->phiseg[n] = -1;
		if (rtype(ph->to) == RTmp && open[ph->to.val] != -1)
			b->phiseg[n] = def(ph->to.val, p);
	}
	b->inseg = alloc((b->nlivein_t + 1) * sizeof b->inseg[0]);
	for (n=0; n<b->nlivein_t; n++) {
		s = open[b->livein_t[n]];
		b->inseg[n] = s;
		if (s == -1)
			continue;
		seg[s].lo = p;
		open[b->livein_t[n]] = -1;
	}
	b->seg1 = nseg;
}

/* A loop variable p is usually read after its next value a is computed,
 * so the two can't share a register, and the copy between them lands on the
 * edge back to the header, in a block of its own with a jump. When p dies in
 * the block that computes a, compute a after the last read of p, or else
 * copy p just before a and read the copy from there on: a can then take p's
 * register and the edge is empty. (LLVM's two-address pass reschedules and
 * copies for the same reason.) Neither raises the register pressure.
 *
 * Each case walks from a to the last read of p. p is live all the way, so at
 * most as many of these walks cover an instruction as there are registers. */
typedef struct {
	int *phi;     /* argument -> the phi it feeds on the hottest edge */
	uint *w;      /* weight of that edge */
	int *last;    /* index of the last read in this block, or INT_MAX */
	uint *blk;    /* the block last was set in, plus one */
	uint id;
	int n;        /* temporaries that the arrays cover */
	struct {
		int at;
		Ref to, from;
	} *cp;        /* copies to insert, from the last to the first */
	uint ncp;
} Split;

static inline int
lastread(Split *x, int t)
{
	return t < x->n && x->blk[t] == x->id ? x->last[t] : -1;
}

static inline void
setread(Split *x, Ref r, int k)
{
	if (rtype(r) != RTmp || (int)r.val >= x->n || lastread(x, r.val) != -1)
		return;
	x->blk[r.val] = x->id;
	x->last[r.val] = k;
}

/* the temporaries that i reads, at most 4 */
static int
reads(Ins *i, Ref **rs)
{
	int n, k;
	Mem *m;

	for (n=0, k=0; n<2; n++)
		if (rtype(i->arg[n]) == RMem) {
			m = &fn->mem[i->arg[n].val];
			if (rtype(m->base) == RTmp)
				rs[k++] = &m->base;
			if (rtype(m->index) == RTmp)
				rs[k++] = &m->index;
		} else if (rtype(i->arg[n]) == RTmp)
			rs[k++] = &i->arg[n];
	return k;
}

/* move a = p + constant after the last read of p, if nothing in between
 * reads a */
static int
sinkdef(Split *x, Blk *b, int k, int p)
{
	Ins *i, t;
	Ref *rs[4];
	int l, n, j;
	int64_t v;
	Mem m;

	i = &b->ins[k];
	l = lastread(x, p);
	if ((i->op != Oadd && i->op != Osub) || KBASE(i->cls) != 0
	|| !req(i->arg[0], TMP(p)) || rtype(i->arg[1]) != RCon
	|| fn->con[i->arg[1].val].type != CBits)
		return 0;
	v = fn->con[i->arg[1].val].bits.i;
	if (i->cls == Kw)
		v = (int32_t)v;
	if (i->op == Osub)
		v = -v;
	if (v != (int32_t)v)
		return 0;
	/* a result that can take p's register needs the copy anyway */
	if ((T.tied && T.tied(b->ins[l].op)) || isxsel(b->ins[l].op)
	|| b->ins[l].op == Ocall)
		return 0;
	for (n=k+1; n<=l; n++)
		for (j=reads(&b->ins[n], rs); j-->0;)
			if (req(*rs[j], i->to))
				return 0;
	t = *i;
	if (T.tied) {
		/* an address, because it leaves the flags alone */
		memset(&m, 0, sizeof m);
		m.offset.type = CBits;
		m.offset.bits.i = v;
		m.base = TMP(p);
		vgrow(&fn->mem, ++fn->nmem);
		fn->mem[fn->nmem-1] = m;
		t.op = Oaddr;
		t.arg[0] = MEM(fn->nmem-1);
		t.arg[1] = R;
	}
	for (n=k; n<l; n++) {
		b->ins[n] = b->ins[n+1];
		for (j=reads(&b->ins[n], rs); j-->0;)
			if (lastread(x, rs[j]->val) == n+1)
				x->last[rs[j]->val] = n;
	}
	b->ins[l] = t;
	x->last[p] = l;
	for (n=x->ncp; n-->0 && x->cp[n].at <= l;)
		x->cp[n].at--;
	return 1;
}

static void
splitphi(Split *x, Blk *b)
{
	Ins *i, *ni;
	Ref c, *rs[4];
	int k, n, p, a, j;

	x->id = b->id + 1;
	x->ncp = 0;
	for (n=0; n<b->nliveout_t; n++)
		setread(x, TMP(b->liveout_t[n]), INT_MAX);
	setread(x, b->jmp.arg, INT_MAX);
	for (k=b->nins; k-->0;) {
		i = &b->ins[k];
		if (rtype(i->to) == RTmp && !isreg(i->to) && !regcpy(i)
		&& (a = i->to.val) < x->n && (p = x->phi[a]) != 0
		&& x->w[a] >= (uint)b->loop && fn->tmp[p].slot == -1
		&& lastread(x, a) != -1
		&& lastread(x, p) > k && lastread(x, p) != INT_MAX) {
			if (sinkdef(x, b, k, p))
				continue;
			c = newtmp("ph", fn->tmp[p].cls, fn);
			fn->tmp[c.val].wide = fn->tmp[p].wide;
			for (n=lastread(x, p); n>=k; n--)
				for (j=reads(&b->ins[n], rs); j-->0;)
					if (req(*rs[j], TMP(p)))
						*rs[j] = c;
			x->last[p] = k;
			vgrow(&x->cp, ++x->ncp);
			x->cp[x->ncp-1].at = k;
			x->cp[x->ncp-1].to = c;
			x->cp[x->ncp-1].from = TMP(p);
		}
		for (j=reads(i, rs); j-->0;)
			setread(x, *rs[j], k);
	}
	if (!x->ncp)
		return;
	ni = vnew(b->nins + x->ncp, sizeof ni[0], PFn);
	for (a=0, n=x->ncp-1, k=0; k<(int)b->nins; k++) {
		for (; n>=0 && x->cp[n].at == k; n--)
			ni[a++] = (Ins){.op = Ocopy,
				.cls = fn->tmp[x->cp[n].to.val].cls,
				.to = x->cp[n].to, .arg = {x->cp[n].from}};
		ni[a++] = b->ins[k];
	}
	b->ins = ni;
	b->nins = a;
}

static void
splitphis(void)
{
	Split x;
	Blk *b, *s;
	Phi *p;
	uint a, w;

	x.n = fn->ntmp;
	x.phi = alloc(x.n * sizeof x.phi[0]);
	x.w = alloc(x.n * sizeof x.w[0]);
	x.last = alloc(x.n * sizeof x.last[0]);
	x.blk = alloc(x.n * sizeof x.blk[0]);
	x.cp = vnew(8, sizeof x.cp[0], PFn);
	for (s=fn->start; s; s=s->link)
		for (p=s->phi; p; p=p->link)
			for (a=0; a<p->narg && rtype(p->to) == RTmp; a++)
				if (rtype(p->arg[a]) == RTmp) {
					w = p->blk[a]->loop;
					if (w > x.w[p->arg[a].val]) {
						x.w[p->arg[a].val] = w;
						x.phi[p->arg[a].val] = p->to.val;
					}
				}
	for (b=fn->start; b; b=b->link)
		splitphi(&x, b);
}

static int
find(int w)
{
	while (web[w].up != w)
		w = web[w].up = web[web[w].up].up;
	return w;
}

static int
bfind(int w)
{
	while (web[w].bup != w)
		w = web[w].bup = web[web[w].bup].bup;
	return w;
}

/* the range of a temporary at the end of a block */
static int
outseg(Blk *b, int t)
{
	int l, h, m;

	l = 0;
	h = b->nliveout_t;
	while (l < h) {
		m = (l + h) / 2;
		if (b->liveout_t[m] < t)
			l = m + 1;
		else
			h = m;
	}
	if (l == b->nliveout_t || b->liveout_t[l] != t)
		return -1;
	return b->seg0 + l;
}

static void
edge(Blk *b, Blk *s)
{
	Phi *p;
	int n, x, y;
	uint a;

	for (n=0; n<s->nlivein_t; n++) {
		x = s->inseg[n];
		y = outseg(b, s->livein_t[n]);
		if (x == -1 || y == -1)
			continue;
		x = find(x);
		y = find(y);
		if (x < y)
			web[y].up = x;
		else
			web[x].up = y;
	}
	bw = (b->loop + s->loop) / 2;
	for (n=0, p=s->phi; p; p=p->link, n++) {
		if (s->phiseg[n] == -1)
			continue;
		for (a=0; a<p->narg; a++)
			if (p->blk[a] == b && rtype(p->arg[a]) == RTmp)
				addpair(s->phiseg[n], outseg(b, p->arg[a].val));
	}
}

static inline int
overlap(Seg *x, Seg *y)
{
	/* an argument kept apart from its own result only is no conflict
	 * between bundles */
	return x->lo <= y->hi - y->soft && y->lo <= x->hi - x->soft;
}

/* do two bundles hold values at the same time? looks at the blocks of the
 * smaller one */
static int
clash(int a, int b)
{
	int w, s;
	uint x;
	Blk *bl;

	for (w=a; w!=-1; w=web[w].bnext)
		for (s=web[w].seg; s!=-1; s=seg[s].next) {
			bl = fn->rpo[seg[s].blk];
			for (x=bl->seg0; x<bl->seg1; x++) {
				if (seg[x].hi < seg[s].lo)
					break;
				if (overlap(&seg[x], &seg[s])
				&& bfind(seg[x].web) == b)
					return 1;
			}
		}
	return 0;
}

static void
join(int a, int b)
{
	int t;

	a = bfind(seg[a].web);
	b = bfind(seg[b].web);
	if (a == b || web[a].k != web[b].k)
		return;
	if (web[a].nseg > web[b].nseg) {
		t = a;
		a = b;
		b = t;
	}
	if (clash(a, b))
		return;
	web[a].bup = b;
	web[web[b].blast].bnext = a;
	web[b].blast = web[a].blast;
	web[b].nseg += web[a].nseg;
	web[b].cost += web[a].cost;
	if (web[a].heat > web[b].heat)
		web[b].heat = web[a].heat;
}

/* the registers of avail that nothing else holds during a range */
static bits
segfree(Seg *s, bits avail, int soft)
{
	int c, c0, c1, hi, r;
	bits m, a, *o;

	hi = s->hi;
	if (s->soft && !soft)
		hi--;
	c0 = s->lo / 64;
	c1 = hi / 64;
	for (c=c0; c<=c1 && avail; c++) {
		m = ~(bits)0;
		if (c == c0)
			m &= ~(bits)0 << s->lo%64;
		if (c == c1)
			m &= ~(bits)0 >> (63 - hi%64);
		o = &occ[c * nreg];
		for (a=avail; a; a&=a-1) {
			r = bs_firstbit(a);
			if (o[r - T.gpr0] & m)
				avail &= ~BIT(r);
		}
	}
	return avail;
}

static bits
webfree(int w, bits avail, int soft)
{
	int s;

	for (s=web[w].seg; s!=-1 && avail; s=seg[s].next)
		if (seg[s].reg == NoReg)
			avail = segfree(&seg[s], avail, soft);
	return avail;
}

/* what each register would save a web in moves */
static void
score(int w, uint *sc)
{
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
pick(bits set, uint *sc)
{
	int r, best;
	uint s, bs, d, bd;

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

static void
assign(Seg *s, int r)
{
	s->reg = r;
	used |= BIT(r);
	/* the point that keeps an argument apart from its result was only
	 * tested: the result holds it now or never */
	occupy(r, s->lo, s->hi - s->soft);
}

static void
colorweb(int w, bits cls)
{
	uint sc[Tmp0], cov[Tmp0];
	int s, r, left;
	bits f, a;

	memset(sc, 0, sizeof sc);
	score(w, sc);
	if (!(f = webfree(w, cls, 1)))
		f = webfree(w, cls, 0);
	if (f) {
		r = pick(f, sc);
		for (s=web[w].seg; s!=-1; s=seg[s].next)
			assign(&seg[s], r);
		return;
	}
	/* no register is free everywhere: cover the hottest blocks with one,
	 * then go on with what is left; each round takes a register away */
	do {
		memset(cov, 0, sizeof cov);
		left = 0;
		for (s=web[w].seg; s!=-1; s=seg[s].next)
			if (seg[s].reg == NoReg) {
				seg[s].free = segfree(&seg[s], cls, 0);
				for (a=seg[s].free; a; a&=a-1)
					cov[bs_firstbit(a)] += fn->rpo[seg[s].blk]->loop;
				left |= seg[s].free != 0;
			}
		if (!left)
			break;
		f = 0;
		for (r=0; r<Tmp0; r++)
			if (cov[r]) {
				f |= BIT(r);
				cov[r] = 2*cov[r] + sc[r];
			}
		r = pick(f, cov);
		for (s=web[w].seg; s!=-1; s=seg[s].next)
			if (seg[s].reg == NoReg && seg[s].free & BIT(r))
				assign(&seg[s], r);
		cls &= ~BIT(r);
	} while (cls);
}

static void
colorbundle(int b)
{
	uint sc[Tmp0];
	int w, s, r, soft;
	bits f, cls;

	cls = web[b].k == 0
		? (BIT(T.ngpr) - 1) << T.gpr0
		: (BIT(T.nfpr) - 1) << T.fpr0;
	cls &= ~T.rglob;
	if (web[b].bnext == -1) {
		colorweb(b, cls);
		return;
	}
	f = 0;
	for (soft=1; soft>=0 && !f; soft--)
		for (f=cls, w=b; w!=-1 && f; w=web[w].bnext)
			f = webfree(w, f, soft);
	if (f) {
		memset(sc, 0, sizeof sc);
		for (w=b; w!=-1; w=web[w].bnext)
			score(w, sc);
		r = pick(f, sc);
		for (w=b; w!=-1; w=web[w].bnext)
			for (s=web[w].seg; s!=-1; s=seg[s].next)
				assign(&seg[s], r);
	} else
		for (w=b; w!=-1; w=web[w].bnext)
			colorweb(w, cls);
}

static int
bcmp_(const void *pa, const void *pb)
{
	int a, b;

	a = *(const int *)pa;
	b = *(const int *)pb;
	if (web[a].heat != web[b].heat)
		return web[a].heat > web[b].heat ? -1 : 1;
	if (web[a].nseg != web[b].nseg)
		return web[a].nseg > web[b].nseg ? -1 : 1;
	if (web[a].cost != web[b].cost)
		return web[a].cost > web[b].cost ? -1 : 1;
	return a < b ? -1 : a > b;
}

static int
pcmp(const void *pa, const void *pb)
{
	const Pair *a, *b;

	a = pa;
	b = pb;
	if (a->w != b->w)
		return a->w > b->w ? -1 : 1;
	if (a->a != b->a)
		return a->a < b->a ? -1 : 1;
	return a->b < b->b ? -1 : a->b > b->b;
}

/* requires rpo, loops, spill() */
void
color(Fn *fn_)
{
	Blk *b;
	uint n, x;
	int nc, w, *bun, nb, a;

	fn = fn_;
	seg = vnew(256, sizeof seg[0], PFn);
	aff = vnew(64, sizeof aff[0], PFn);
	pair = vnew(64, sizeof pair[0], PFn);
	nseg = naff = npair = 0;
	splitphis();
	nreg = T.fpr0 + T.nfpr - T.gpr0;
	memset(demand, 0, sizeof demand);
	open = alloc(fn->ntmp * sizeof open[0]);
	for (a=0; a<fn->ntmp; a++)
		open[a] = -1;
	for (nc=0, n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		b->chunk = nc;
		nc += b->nins / ChunkIns + 1;
	}
	occ = alloc((ulong)nc * nreg * sizeof occ[0]);

	/* 1. ranges */
	for (n=0; n<fn->nblk; n++) {
		rangesof(fn->rpo[n]);
		for (x=fn->rpo[n]->seg0; x<nseg; x++)
			seg[x].blk = n;
	}

	/* 2. webs: the ranges of a value that are in a register on both sides
	 * of an edge */
	web = alloc((nseg + 1) * sizeof web[0]);
	for (x=0; x<nseg; x++)
		web[x].up = x;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		if (b->s1)
			edge(b, b->s1);
		if (b->s2 && b->s2 != b->s1)
			edge(b, b->s2);
	}
	for (x=0; x<nseg; x++) {
		w = find(x);
		seg[x].web = w;
		seg[x].next = -1;
		if (w == (int)x) {
			web[w].bup = w;
			web[w].bnext = -1;
			web[w].blast = w;
			web[w].seg = x;
			web[w].aff = -1;
			web[w].k = KBASE(fn->tmp[seg[x].t].cls);
		} else
			seg[web[w].last].next = x;
		web[w].last = x;
		web[w].nseg++;
		web[w].cost += seg[x].cost;
		if (seg[x].heat > web[w].heat)
			web[w].heat = seg[x].heat;
	}
	for (x=0; x<nseg; x++) {
		w = seg[x].web;
		for (a=seg[x].aff; a!=-1;) {
			int nx = aff[a].next;
			aff[a].next = web[w].aff;
			web[w].aff = a;
			a = nx;
		}
	}

	/* 3. bundles, the hottest moves first */
	if (npair > 1)
		qsort(pair, npair, sizeof pair[0], pcmp);
	for (x=0; x<npair; x++) {
		join(pair[x].a, pair[x].b);
		a = seg[pair[x].a].web;
		w = seg[pair[x].b].web;
		if (a == w)
			continue;
		vgrow(&aff, naff+2);
		aff[naff] = (Aff){w, pair[x].w, web[a].aff};
		web[a].aff = naff++;
		aff[naff] = (Aff){a, pair[x].w, web[w].aff};
		web[w].aff = naff++;
	}

	/* 4. registers, the hottest bundles first */
	used = 0;
	for (n=0; T.rsave[n]>=0; n++)
		used |= BIT(T.rsave[n]);
	bun = alloc((nseg + 1) * sizeof bun[0]);
	for (nb=0, x=0; x<nseg; x++)
		if (seg[x].web == (int)x && web[x].bup == (int)x)
			bun[nb++] = x;
	if (nb > 1)
		qsort(bun, nb, sizeof bun[0], bcmp_);
	for (a=0; a<nb; a++)
		colorbundle(bun[a]);
	fn->seg = seg;

	if (debug['R']) {
		fprintf(stderr, "\n> Register wishes:\n");
		for (n=0; n<fn->nblk; n++) {
			b = fn->rpo[n];
			fprintf(stderr, "\t%s (%d)\n", b->name, b->loop);
			for (x=b->seg0; x<b->seg1; x++)
				fprintf(stderr, "\t\t%-10s %d.%d-%d.%d web %d bundle %d R%d\n",
					fn->tmp[seg[x].t].name,
					seg[x].lo/64 - b->chunk, seg[x].lo%64,
					seg[x].hi/64 - b->chunk, seg[x].hi%64,
					seg[x].web, bfind(seg[x].web), seg[x].reg);
		}
	}
}
