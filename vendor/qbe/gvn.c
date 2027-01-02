#include "all.h"

THREAD Ref con01[2];

static inline uint
mix(uint x0, uint x1)
{
	return x0 + 17*x1;
}

static inline uint
rhash(Ref r)
{
	return mix(r.type, r.val);
}

static uint
ihash(Ins *i)
{
	uint h;

	h = mix(i->op, mix(i->cls, i->imm));
	h = mix(h, rhash(i->arg[0]));
	h = mix(h, rhash(i->arg[1]));

	return h;
}

static int
ieq(Ins *ia, Ins *ib)
{
	if (ia->op == ib->op)
	if (ia->cls == ib->cls)
	if (ia->imm == ib->imm)
	if (req(ia->arg[0], ib->arg[0]))
	if (req(ia->arg[1], ib->arg[1]))
		return 1;
	return 0;
}

typedef struct GvnEnt GvnEnt;
struct GvnEnt {
	Ins *ins;
	Ins *loc;
};

static THREAD GvnEnt *gvntbl;
static THREAD uint gvntbln;

/* The choice that a phi makes between two values by a jump's condition */
typedef struct Choice Choice;
struct Choice {
	Phi *p;
	Blk *b;
	Ref c, t, e;
};

static THREAD Choice *choices;
static THREAD uint nchoices;

static int
gvnmergeok(Blk *b, Blk *b1)
{
	Blk *d;

	if (dom(b1, b) || dom(b, b1))
		return 1;
	d = b->idom;
	return d && d == b1->idom && d->jmp.type == Jjnz
		&& ((d->s1 == b && d->s2 == b1) || (d->s1 == b1 && d->s2 == b));
}

static Ins *
gvndup(Fn *fn, Blk *b, Ins *i)
{
	uint idx;
	GvnEnt *e;

	idx = ihash(i) & (gvntbln-1);
	for (;;) {
		e = &gvntbl[idx];
		if (!e->ins) {
			e->ins = i;
			e->loc = 0;
			fn->tmp[i->to.val].visit = 1;
			return 0;
		}
		if (ieq(i, e->ins)) {
			if (gvnmergeok(b, fn->rpo[fn->tmp[e->ins->to.val].bid]))
				return e->ins;
			if (e->loc && gvnmergeok(b, fn->rpo[fn->tmp[e->loc->to.val].bid]))
				return e->loc;
			e->loc = i;
			fn->tmp[i->to.val].visit = 1;
			return 0;
		}

		idx++;
		idx &= (gvntbln - 1);
	}
}

static void
replaceuse(Fn *fn, Use *u, Ref r1, Ref r2)
{
	Blk *b;
	Ins *i;
	Phi *p;
	Ref *pr;
	Tmp *t2;
	int n;

	t2 = 0;
	if (rtype(r2) == RTmp)
		t2 = &fn->tmp[r2.val];
	b = fn->rpo[u->bid];
	switch (u->type) {
	case UPhi:
		p = u->u.phi;
		for (pr=p->arg; pr<&p->arg[p->narg]; pr++)
			if (req(*pr, r1))
				*pr = r2;
		if (t2)
			adduse(t2, UPhi, b, p);
		break;
	case UIns:
		i = u->u.ins;
		for (n=0; n<2; n++)
			if (req(i->arg[n], r1))
				i->arg[n] = r2;
		if (t2)
			adduse(t2, UIns, b, i);
		break;
	case UJmp:
		if (req(b->jmp.arg, r1))
			b->jmp.arg = r2;
		if (t2)
			adduse(t2, UJmp, b);
		break;
	case UXXX:
		die("unreachable");
	}
}

static void
replaceuses(Fn *fn, Ref r1, Ref r2)
{
	Tmp *t1;
	Use *u;

	assert(rtype(r1) == RTmp);
	t1 = &fn->tmp[r1.val];
	for (u=t1->use; u<&t1->use[t1->nuse]; u++)
		replaceuse(fn, u, r1, r2);
	t1->nuse = 0;
}

/* does not depend on the order of the arguments */
static uint
phihash(Phi *p)
{
	uint h, n;

	h = 0;
	for (n=0; n<p->narg; n++)
		h += (rhash(p->arg[n]) + 1) * (2*p->blk[n]->id + 0x9e3779b1);
	h += p->cls;
	return h ^ h >> 15;
}

static int
phieq(Phi *pa, Phi *pb)
{
	Ref r;
	uint n;

	assert(pa->narg == pb->narg);
	if (pa->cls != pb->cls)
		return 0; /* constants have no class: a float's bits may be equal */
	for (n=0; n<pa->narg; n++) {
		if (pa->blk[n] == pb->blk[n])
			r = pb->arg[n];
		else
			r = phiarg(pb, pa->blk[n]);
		if (!req(pa->arg[n], r))
			return 0;
	}
	return 1;
}

static void
dedupphi(Fn *fn, Blk *b)
{
	Phi *p, **pp, **tbl;
	Ref r;
	uint h, n, sz;

	n = 0;
	for (p=b->phi; p; p=p->link)
		n++;
	tbl = 0;
	sz = 0;
	if (n > 1) {
		for (sz=4; sz<2*n; sz*=2)
			;
		tbl = alloc(sz * sizeof tbl[0]);
	}
	for (pp=&b->phi; (p=*pp);) {
		r = phicopyref(fn, b, p);
		if (req(r, R) && tbl) {
			/* same as a previous phi */
			for (h=phihash(p) & (sz-1); tbl[h]; h=(h+1) & (sz-1))
				if (phieq(tbl[h], p)) {
					r = tbl[h]->to;
					break;
				}
			if (!tbl[h])
				tbl[h] = p;
		}
		if (!req(r, R)) {
			replaceuses(fn, p->to, r);
			p->to = R;
			*pp = p->link;
		} else
			pp = &p->link;
	}
}

/* which way out of d, 1 or 2, all runs that come to b from its predecessor p
 * have gone; 0 if it is not known */
static int
wayout(Blk *d, Blk *p, Blk *b)
{
	Blk *s;
	int n;

	for (n=1; n<=2; n++) {
		s = n == 1 ? d->s1 : d->s2;
		if (p == d ? s == b : s->npred == 1 && dom(s, p))
			return n;
	}
	return 0;
}

/* A phi of two values that the jump above it chooses between is a function of
 * the jump's condition and of the two, so another that takes the same three, in
 * a block that it dominates, is the same: the gated functions of Ottenstein,
 * Ballance and MacCabe, by which LLVM's and GCC's selects are numbered too.  One
 * is kept for each three.  O(phis) */
static void
dedupchoice(Fn *fn, Blk *b)
{
	Blk *d;
	Phi *p, **pp;
	Choice k, *c;
	int w0, w1;
	uint h;

	d = b->idom;
	if (!b->phi || b->npred != 2 || !d || d->jmp.type != Jjnz || d->s1 == d->s2)
		return;
	w0 = wayout(d, b->pred[0], b);
	w1 = wayout(d, b->pred[1], b);
	if (!w0 || !w1 || w0 == w1)
		return;
	for (pp=&b->phi; (p=*pp);) {
		k = (Choice){p, b, d->jmp.arg,
			phiarg(p, b->pred[w0 == 1 ? 0 : 1]),
			phiarg(p, b->pred[w0 == 1 ? 1 : 0])};
		h = mix(rhash(k.c), mix(rhash(k.t), mix(rhash(k.e), p->cls)));
		for (;; h++) {
			c = &choices[h & (nchoices-1)];
			if (!c->p || (c->p->cls == p->cls && req(c->c, k.c)
			&& req(c->t, k.t) && req(c->e, k.e)))
				break;
		}
		if (c->p && dom(c->b, b)) {
			replaceuses(fn, p->to, c->p->to);
			p->to = R;
			*pp = p->link;
			continue;
		}
		*c = k;
		pp = &p->link;
	}
}

static int
rcmp(Ref a, Ref b)
{
	if (rtype(a) != rtype(b))
		return rtype(a) - rtype(b);
	return a.val - b.val;
}

static void
normins(Fn *fn, Ins *i)
{
	uint n;
	int64_t v;
	Ref r;

	/* truncate constant bits to
	 * 32 bits for s/w uses */
	for (n=0; n<2; n++) {
		if (!KWIDE(argcls(i, n)))
		if (isconbits(fn, i->arg[n], &v))
		if ((v & 0xffffffff) != v)
			i->arg[n] = getcon(v & 0xffffffff, fn);
	}
	/* the upper half cleared is a move */
	if (i->op == Oand && i->cls == Kl)
	for (n=0; n<2; n++)
		if (isconbits(fn, i->arg[n], &v) && v == 0xffffffff)
		if (rtype(i->arg[1-n]) == RTmp) {
			i->op = Oextuw;
			i->arg[0] = i->arg[1-n];
			i->arg[1] = R;
			return;
		}
	/* twice a float is a sum, which loads no constant */
	if (i->op == Omul && KBASE(i->cls) == 1)
	for (n=0; n<2; n++)
		if (isconbits(fn, i->arg[n], &v)
		&& v == (i->cls == Kd ? 0x4000000000000000 : 0x40000000)) {
			i->op = Oadd;
			i->arg[n] = i->arg[1-n];
			break;
		}
	/* unsigned comparisons against 0 or 1 that are equivalent to == 0 or != 0:
	 * lets arm64 emit cbz/cbnz, amd64 emit test (and reuse flags), and GVN
	 * deduplicate them with equality against zero. */
	if (INRANGE(i->op, Ocugew, Ocultw) || INRANGE(i->op, Ocugel, Ocultl)) {
		int is64 = INRANGE(i->op, Ocugel, Ocultl);
		int rel = i->op - (is64 ? Ocugel : Ocugew);
		int to_eq = 0, to_ne = 0;
		Ref x = R;

		if (isconbits(fn, i->arg[1], &v)) {
			x = i->arg[0];
			if ((rel == 3 && v == 1) || (rel == 2 && v == 0))
				to_eq = 1;
			else if ((rel == 0 && v == 1) || (rel == 1 && v == 0))
				to_ne = 1;
		} else if (isconbits(fn, i->arg[0], &v)) {
			x = i->arg[1];
			if ((rel == 1 && v == 1) || (rel == 0 && v == 0))
				to_eq = 1;
			else if ((rel == 2 && v == 1) || (rel == 3 && v == 0))
				to_ne = 1;
		}
		if (to_eq || to_ne) {
			i->op = to_eq
				? (is64 ? Oceql : Oceqw)
				: (is64 ? Ocnel : Ocnew);
			i->arg[0] = x;
			i->arg[1] = getcon(0, fn);
		}
	}
	/* order arg[0] <= arg[1] for
	 * commutative ops, preferring
	 * RTmp in arg[0] */
	if (optab[i->op].commutes)
	if (rcmp(i->arg[0], i->arg[1]) > 0) {
		r = i->arg[1];
		i->arg[1] = i->arg[0];
		i->arg[0] = r;
	}
}

static int
negcon(int cls, Con *c)
{
	static Con z = {.type = CBits, .bits.i = 0};

	return foldint(c, Osub, cls, &z, c);
}

static void
assoccon(Fn *fn, Blk *b, Ins *i1)
{
	Tmp *t2;
	Ins *i2;
	int op, fail;
	Con c, c1, c2;

	op = i1->op;
	if (op == Osub)
		op = Oadd;

	if (!optab[op].assoc
	|| KBASE(i1->cls) != 0
	|| rtype(i1->arg[0]) != RTmp
	|| rtype(i1->arg[1]) != RCon)
		return;
	c1 = fn->con[i1->arg[1].val];

	t2 = &fn->tmp[i1->arg[0].val];
	if (t2->def == 0)
		return;
	i2 = t2->def;

	if (op != (i2->op == Osub ? Oadd : i2->op)
	|| rtype(i2->arg[1]) != RCon)
		return;
	c2 = fn->con[i2->arg[1].val];

	assert(KBASE(i2->cls) == 0);
	assert(KWIDE(i2->cls) >= KWIDE(i1->cls));

	if (i1->op == Osub && negcon(i1->cls, &c1))
		return;
	if (i2->op == Osub && negcon(i2->cls, &c2))
		return;
	if (foldint(&c, op, i1->cls, &c1, &c2))
		return;
	/* 1 and -1 are 0 */
	if (i1->cls == Kw && c.type == CBits)
		c.bits.i &= 0xffffffff;

	if (op == Oadd && c.type == CBits)
	if ((i1->cls == Kl  && c.bits.i < 0)
	|| (i1->cls == Kw && (int32_t)c.bits.i < 0)) {
		fail = negcon(i1->cls, &c);
		assert(fail == 0);
		op = Osub;
	}
	/* foldint does not truncate: keep a word constant within 32 bits
	 * (as opfold does), or two zero-extended negatives sum to an
	 * immediate above 2^32 (`addl $0x10000000e`). */
	if (c.type == CBits && !KWIDE(i1->cls))
		c.bits.i &= 0xffffffff;

	i1->op = op;
	i1->arg[0] = i2->arg[0];
	i1->arg[1] = newcon(&c, fn);
	adduse(&fn->tmp[i1->arg[0].val], UIns, b, i1);
}

static void
killins(Fn *fn, Ins *i, Ref r)
{
	replaceuses(fn, i->to, r);
	*i = (Ins){.op = Onop};
}

static Ref
narrowcmpl(Fn *fn, Blk *b, Ins *i)
{
	Tmp *t;
	Ins *d;
	int64_t v;
	int inrange;

	if ((i->op != Oceql && i->op != Ocnel)
	|| rtype(i->arg[0]) != RTmp || i->arg[0].val < Tmp0
	|| !isconbits(fn, i->arg[1], &v))
		return R;
	t = &fn->tmp[i->arg[0].val];
	d = t->def;
	if (!d || d->cls != Kl || (d->op != Oextuw && d->op != Oextsw))
		return R;
	if (rtype(d->arg[0]) != RTmp || d->arg[0].val < Tmp0)
		return R;
	if (d->op == Oextuw)
		inrange = (uint64_t)v <= UINT32_MAX;
	else
		inrange = v >= INT32_MIN && v <= INT32_MAX;
	if (!inrange)
		return con01[i->op == Ocnel];
	i->op = (i->op == Oceql) ? Oceqw : Ocnew;
	i->arg[0] = d->arg[0];
	if (v == 0 || v == 1) {
		i->arg[1] = con01[v];
	} else {
		Con c = {.type = CBits, .bits.i = (uint64_t)(uint32_t)v};
		i->arg[1] = newcon(&c, fn);
	}
	adduse(&fn->tmp[i->arg[0].val], UIns, b, i);
	return R;
}

/* A truth value's opposite is a comparison with 0, and that of a
 * comparison is the opposite comparison, but for one that tells which of
 * two floats is less: with no number, it and its opposite are both 0. */
static void
opposite(Fn *fn, Blk *b, Ins *i)
{
	static const struct { ushort op, neg; } fp[] = {
		{Oceqs, Ocnes}, {Ocnes, Oceqs}, {Ocos, Ocuos}, {Ocuos, Ocos},
		{Oceqd, Ocned}, {Ocned, Oceqd}, {Ocod, Ocuod}, {Ocuod, Ocod},
	};
	Ins *d;
	int op;
	uint n;

	if (i->op == Oxor && i->cls == Kw && req(i->arg[1], con01[1])
	&& isw1(fn, i->arg[0])) {
		i->op = Oceqw;
		i->arg[1] = CON_Z;
	}
	if (i->op != Oceqw || !req(i->arg[1], CON_Z)
	|| rtype(i->arg[0]) != RTmp)
		return;
	d = fn->tmp[i->arg[0].val].def;
	if (!d)
		return;
	op = 0;
	if (INRANGE(d->op, Ocmpw, Ocmpw1) || INRANGE(d->op, Ocmpl, Ocmpl1))
		op = cmpwlneg(d->op);
	for (n=0; n<sizeof fp/sizeof fp[0]; n++)
		if (d->op == fp[n].op)
			op = fp[n].neg;
	if (!op)
		return;
	i->op = op;
	for (n=0; n<2; n++) {
		i->arg[n] = d->arg[n];
		if (rtype(i->arg[n]) == RTmp)
			adduse(&fn->tmp[i->arg[n].val], UIns, b, i);
	}
}

static void
dedupins(Fn *fn, Blk *b, Ins *i)
{
	Ref r;
	Ins *i1;

	normins(fn, i);
	if (i->op == Onop || pinned_fn(fn, i))
		return;
	opposite(fn, b, i);

	/* when sel instructions are inserted
	 * before gvn, we may want to optimize
	 * them here */
	assert(i->op != Osel0);
	assert(!req(i->to, R));
	assoccon(fn, b, i);

	r = narrowcmpl(fn, b, i);
	if (!req(r, R)) {
		killins(fn, i, r);
		return;
	}
	if (req(i->arg[0], i->arg[1])) {
		if (i->op == Oceqd)
			i->op = Ocod;
		else if (i->op == Ocned)
			i->op = Ocuod;
		else if (i->op == Oceqs)
			i->op = Ocos;
		else if (i->op == Ocnes)
			i->op = Ocuos;
	}

	r = copyref(fn, b, i);
	if (!req(r, R)) {
		killins(fn, i, r);
		return;
	}
	r = foldref(fn, i);
	if (!req(r, R)) {
		killins(fn, i, r);
		return;
	}
	i1 = gvndup(fn, b, i);
	if (i1) {
		killins(fn, i, i1->to);
		return;
	}
}

int
cmpeqz(Fn *fn, Ref r, Ref *arg, int *cls, int *eqval)
{
	Ins *i;

	if (rtype(r) != RTmp)
		return 0;
	i = fn->tmp[r.val].def;
	if (i)
	if (optab[i->op].cmpeqwl)
	if (req(i->arg[1], CON_Z)) {
		*arg = i->arg[0];
		*cls = argcls(i, 0);
		*eqval = optab[i->op].eqval;
		return 1;
	}
	return 0;
}

/* b runs only after bif went to bbr1, and not to bbr2, last: bbr1 is
 * entered from bif, or from what it dominates */
static int
branchdom(Blk *bif, Blk *bbr1, Blk *bbr2, Blk *b)
{
	Blk *p;
	uint n;

	assert(bif->jmp.type == Jjnz);
	if (b == bif || bbr1 == bbr2 || !dom(bbr1, b))
		return 0;
	for (n=0; n<bbr1->npred; n++) {
		p = bbr1->pred[n];
		if (p != bif && !dom(bbr1, p)
		&& (p->s1 == bbr1 || p->s2 == bbr1 || p->jmp.type == Jjtbl))
			return 0;
	}
	return 1;
}

static int
domzero(Blk *d, Blk *b, int *z)
{
	if (branchdom(d, d->s1, d->s2, b)) {
		*z = 0;
		return 1;
	}
	if (branchdom(d, d->s2, d->s1, b)) {
		*z = 1;
		return 1;
	}
	return 0;
}

/* whether a jnz on t in a block that dominates b says if it is zero */
static int
jnzval(Fn *fn, Tmp *t, Blk *b, int *z)
{
	Use *u;
	Blk *d;

	for (u=t->use; u<&t->use[t->nuse]; u++) {
		if (u->type != UJmp)
			continue;
		d = fn->rpo[u->bid];
		if (d->jmp.type == Jjnz
		&& req(d->jmp.arg, TMP(t-fn->tmp))
		&& sdom(d, b)
		&& domzero(d, b, z))
			return 1;
	}
	return 0;
}

/* infer 0/non-0 value from dominating jnz, of r or of its compare
 * with 0 */
int
zeroval(Fn *fn, Blk *b, Ref r, int cls, int *z)
{
	Tmp *t;
	Use *u;
	Ref arg;
	int cls1, eqval;

	if (rtype(r) != RTmp)
		return 0;
	t = &fn->tmp[r.val];
	if (cls == Kw && jnzval(fn, t, b, z))
		return 1;
	for (u=t->use; u<&t->use[t->nuse]; u++)
		if (u->type == UIns
		&& optab[u->u.ins->op].cmpeqwl
		&& cmpeqz(fn, u->u.ins->to, &arg, &cls1, &eqval)
		&& req(r, arg)
		&& cls == cls1
		&& jnzval(fn, &fn->tmp[u->u.ins->to.val], b, z)) {
			*z ^= eqval;
			return 1;
		}
	return 0;
}

static int
usecls(Fn *fn, Use *u, Ref r, int cls)
{
	int k;

	switch (u->type) {
	case UIns:
		k = Kx;  /* widest use */
		if (req(u->u.ins->arg[0], r))
			k = argcls(u->u.ins, 0);
		if (req(u->u.ins->arg[1], r))
		if (k == Kx || !KWIDE(k))
			k = argcls(u->u.ins, 1);
		return k == Kx ? cls : k;
	case UPhi:
		if (req(u->u.phi->to, R))
			return cls; /* eliminated */
		return u->u.phi->cls;
	case UJmp:
		switch (fn->rpo[u->bid]->jmp.type) {
		case Jretl:
		case Jretc:
			return Kl;
		case Jrets:
			return Ks;
		case Jretd:
			return Kd;
		case Jretw:
		case Jretsb:
		case Jretub:
		case Jretsh:
		case Jretuh:
		case Jjnz:
		case Jjtbl:
			return Kw;
		default:
			return Kx; /* unknown: never cls */
		}
	default:
		break;
	}
	die("unreachable");
}

static void
propjnz(Fn *fn, Blk *bif, Blk *to, Blk *other, Ref r, int cls, Ref val)
{
	Blk *b;
	Tmp *t;
	Use *u;

	if (to->npred != 1 || rtype(r) != RTmp)
		return;
	t = &fn->tmp[r.val];
	for (u=t->use; u<&t->use[t->nuse]; u++) {
		b = fn->rpo[u->bid];
		/* we may compare an l temp with a w
		 * comparison; so check that the use
		 * does not involve high bits */
		if (usecls(fn, u, r, cls) == cls)
		if (branchdom(bif, to, other, b))
			replaceuse(fn, u, r, val);
	}
}

static int
dedupjmp(Fn *fn, Blk *b)
{
	Blk **ps;
	int64_t v;
	Ref arg;
	int cls, eqval, z;

	if (b->jmp.type == Jjtbl) {
		if (isconbits(fn, b->jmp.arg, &v)) {
			uint32_t idx = (uint32_t)v;
			if (idx < b->njtbl)
				b->s1 = b->jtbl[idx];
			b->jtbl = 0;
			b->njtbl = 0;
			b->jmp.type = Jjmp;
			b->jmp.arg = R;
			return 1;
		}
		return 0;
	}
	if (b->jmp.type != Jjnz)
		return 0;

	/* propagate jmp arg as 0 through s2 */
	propjnz(fn, b, b->s2, b->s1, b->jmp.arg, Kw, CON_Z);
	/* and a truth value as 1 through s1 */
	if (isw1(fn, b->jmp.arg))
		propjnz(fn, b, b->s1, b->s2, b->jmp.arg, Kw, con01[1]);
	/* propagate cmp eq/ne 0 def of jmp arg as 0 */
	if (cmpeqz(fn, b->jmp.arg, &arg, &cls, &eqval)) {
		ps = (Blk*[]){b->s1, b->s2};
		propjnz(fn, b, ps[eqval^1], ps[eqval], arg, cls, CON_Z);
	}

	/* strip 32->64 ext wrapper on jnz (jnz only tests low 32 bits) */
	while (rtype(b->jmp.arg) == RTmp && b->jmp.arg.val >= Tmp0) {
		Ins *jd = fn->tmp[b->jmp.arg.val].def;
		if (!jd || jd->cls != Kl || (jd->op != Oextuw && jd->op != Oextsw))
			break;
		b->jmp.arg = jd->arg[0];
		if (rtype(b->jmp.arg) == RTmp)
			adduse(&fn->tmp[b->jmp.arg.val], UJmp, b, 0);
	}

	/* a comparison with 0 is the jump's own */
	while (cmpeqz(fn, b->jmp.arg, &arg, &cls, &eqval) && cls == Kw
	&& rtype(arg) == RTmp) {
		if (eqval) {
			ps = (Blk*[]){b->s1, b->s2};
			b->s1 = ps[1];
			b->s2 = ps[0];
		}
		b->jmp.arg = arg;
		adduse(&fn->tmp[arg.val], UJmp, b, 0);
	}

	/* collapse trivial/constant jnz to jmp */
	v = 1;
	z = 0;
	if (b->s1 == b->s2
	|| isconbits(fn, b->jmp.arg, &v)
	|| zeroval(fn, b, b->jmp.arg, Kw, &z)) {
		if ((uint32_t)v == 0 || z)
			b->s1 = b->s2;
		/* we later move active ins out of dead blks */
		b->s2 = 0;
		b->jmp.type = Jjmp;
		b->jmp.arg = R;
		return 1;
	}
	return 0;
}

static void
rebuildcfg(Fn *fn)
{
	uint n, nblk;
	Blk *b, *s, **rpo;
	Ins *i;

	nblk = fn->nblk;
	rpo = alloc(nblk * sizeof rpo[0]);
	memcpy(rpo, fn->rpo, nblk * sizeof rpo[0]);

	fillcfg(fn);

	/* move instructions that were in
	 * killed blocks and may be active
	 * in the computation in the start
	 * block */
	s = fn->start;
	for (n=0; n<nblk; n++) {
		b = rpo[n];
		if (b->id != -1u)
			continue;
		/* blk unreachable after GVN */
		assert(b != s);
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (!optab[i->op].pinned
			&& rtype(i->to) == RTmp
			&& fn->tmp[i->to.val].visit)
				addins(&s->ins, &s->nins, i);
	}
}

/* whether no run takes the edge from p to b any more, for a p that is done: its
 * id is less than b's. A jump by table that is left may go to each of its
 * blocks. */
static int
deadedge(Blk *p, Blk *b, char *dead)
{
	return p->id < b->id && (dead[p->id]
		|| (p->jmp.type != Jjtbl && p->s1 != b && p->s2 != b));
}

/* Leaves the edges that no run takes out of b's phis, for what a constant jump
 * decided to be seen below it: a phi with one value left is that value, as in
 * the conditional constant propagation of Wegman and Zadeck. Returns 1 if no
 * run comes to b: each way in is dead, or comes from a block that only b leads
 * to, as the end of its loop. A phi with just the values of such a loop could
 * be its own value. O(edges + arguments of the phis there) */
static int
livephis(Blk *b, char *dead)
{
	Phi *p;
	Blk *d;
	uint n, n0, live, loop;

	n0 = live = loop = 0;
	for (n=0; n<b->npred; n++) {
		d = b->pred[n];
		if (deadedge(d, b, dead))
			n0++;
		else if (d->id < b->id)
			live = 1;
		else if (dom(b, d))
			loop++;
	}
	if (n0 == 0)
		return 0;
	if (!live)
		/* else a loop with two ways in, whose phis stay as they are */
		return n0 + loop == b->npred;
	for (p=b->phi; p; p=p->link) {
		for (n=n0=0; n<p->narg; n++)
			if (!deadedge(p->blk[n], b, dead)) {
				p->blk[n0] = p->blk[n];
				p->arg[n0++] = p->arg[n];
			}
		p->narg = n0;
	}
	return 0;
}

/* the value that r is a copy of */
static Ref
copyof(Fn *fn, Ref r)
{
	Ins *i;

	while (rtype(r) == RTmp) {
		i = fn->tmp[r.val].def;
		if (!i || i->op != Ocopy || i->cls != fn->tmp[r.val].cls
		|| rtype(i->arg[0]) != RTmp
		|| fn->tmp[i->arg[0].val].cls != i->cls)
			break;
		r = i->arg[0];
	}
	return r;
}

#define ROOT CALL(0) /* above every value */

/* the last value that is on all ways to a and to b */
static Ref
joinof(Ref a, Ref b, Ref *up, uint *num)
{
	uint na, nb;

	while (!req(a, b)) {
		if (req(a, ROOT) || req(b, ROOT))
			return ROOT;
		na = rtype(a) == RTmp ? num[a.val] : 0;
		nb = rtype(b) == RTmp ? num[b.val] : 0;
		if (na < nb)
			b = up[b.val];
		else
			a = na ? up[a.val] : ROOT;
	}
	return a;
}

/* Phis that merge just each other and one value more are that value, as where
 * loops in each other carry one round that none of them changes. Each of them
 * alone has two values, so phicopyref() sees none.
 *
 * Values go from phi to phi as control goes from block to block. A phi is the
 * first value that all ways to it have, so this finds the dominators in that
 * graph, by the algorithm of Cooper, Harvey and Kennedy. A phi comes after its
 * dominator in the order of the blocks, as the value of a way without a cycle
 * goes through the phis there is a way through. Braun et al., Simple and
 * Efficient Construction of SSA Form, remove the same phis by their strongly
 * connected components.
 * O(arguments of the phis), once more for each loop that loops are in. */
static void
joinphis(Fn *fn)
{
	Blk *b;
	Phi *p, **pp;
	Ref *up, r, a;
	uint *num, n, k, nphi;
	int ch;

	nphi = 0;
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			nphi++;
	if (nphi < 2)
		return;
	num = alloc(fn->ntmp * sizeof num[0]);
	up = alloc(fn->ntmp * sizeof up[0]);
	nphi = 0;
	for (n=0; n<fn->nblk; n++)
		for (p=fn->rpo[n]->phi; p; p=p->link)
			num[p->to.val] = ++nphi;
	do {
		ch = 0;
		for (n=0; n<fn->nblk; n++)
			for (p=fn->rpo[n]->phi; p; p=p->link) {
				r = R;
				for (k=0; k<p->narg; k++) {
					a = copyof(fn, p->arg[k]);
					if (rtype(a) == RTmp && num[a.val]
					&& req(up[a.val], R))
						continue; /* not known yet */
					r = req(r, R) ? a : joinof(r, a, up, num);
				}
				if (!req(r, up[p->to.val])) {
					up[p->to.val] = r;
					ch = 1;
				}
			}
	} while (ch);
	for (n=0; n<fn->nblk; n++)
		for (pp=&fn->rpo[n]->phi; (p=*pp);) {
			r = up[p->to.val];
			if (rtype(r) == RTmp && num[r.val])
			if (!req(up[r.val], ROOT))
				r = up[r.val];
			up[p->to.val] = r;
			if (req(r, ROOT) || req(r, R)
			|| (rtype(r) == RTmp && fn->tmp[r.val].cls != p->cls)) {
				pp = &p->link;
				continue;
			}
			replaceuses(fn, p->to, r);
			p->to = R;
			*pp = p->link;
		}
}

/* requires rpo pred ssa use dom
 * recreates rpo preds
 * breaks pred use dom ssa (GCM fixes ssa)
 */
void
gvn(Fn *fn)
{
	Blk *b;
	Phi *p;
	Ins *i;
	uint n, nins, nphi;

	con01[0] = getcon(0, fn);
	con01[1] = getcon(1, fn);

	/* copy.c uses the visit bit */
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			p->visit = 0;

	fillloop(fn);
	if (narrowpars(fn))
		filluse(fn);

	for (n=0; n<(uint)fn->ntmp; n++)
		fn->tmp[n].visit = 0;
	joinphis(fn);
	nins = nphi = 0;
	for (b=fn->start; b; b=b->link) {
		b->visit = 0;
		nins += b->nins;
		for (p=b->phi; p; p=p->link)
			nphi++;
	}

	for (gvntbln=16; gvntbln<2*nins+1;)
		gvntbln *= 2;
	gvntbl = alloc(gvntbln * sizeof gvntbl[0]);
	for (nchoices=16; nchoices<2*nphi+1;)
		nchoices *= 2;
	choices = alloc(nchoices * sizeof choices[0]);
	{
		int jmp_changed = 0;
		char *dead = alloc(fn->nblk);
		for (n=0; n<fn->nblk; n++) {
			b = fn->rpo[n];
			if ((dead[n] = livephis(b, dead)))
				continue;
			dedupphi(fn, b);
			dedupchoice(fn, b);
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				dedupins(fn, b, i);
			jmp_changed |= dedupjmp(fn, b);
		}
		if (jmp_changed)
			rebuildcfg(fn);
	}
	gvntbl = 0;
	choices = 0;

	if (debug['G']) {
		fprintf(stderr, "\n> After GVN:\n");
		printfn(fn, stderr);
	}
}
