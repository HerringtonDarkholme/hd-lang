/* Integer division by a constant, as multiplications and shifts.
 *
 * Granlund and Montgomery, "Division by Invariant Integers using
 * Multiplication" (1994), and Warren, "Hacker's Delight", chapter 10.
 * LLVM and Cranelift divide in the same way. */
#include "all.h"

typedef struct Out Out;
struct Out {
	Fn *fn;
	Ins **ins;
	uint *nins;
};

static Ref
op(Out *o, int op, int k, Ref a, Ref b)
{
	Ins i;

	i = (Ins){.op = op, .cls = k, .to = newtmp("div", k, o->fn), .arg = {a, b}};
	addins(o->ins, o->nins, &i);
	return i.to;
}

/* 2^p / d and what is left; c is the bit of m above its 64 */
typedef struct Pow Pow;
struct Pow {
	int p;
	uint64_t m, r;
	int c;
};

static void
twice(Pow *x, uint64_t d)
{
	int c;

	c = x->r >> 63;
	x->r <<= 1;
	x->c = x->m >> 63;
	x->m <<= 1;
	if (c || x->r >= d) {
		x->r -= d;
		x->m |= 1;
	}
	x->p++;
}

/* The least p from p0 on for which x / d is x * m >> p with m = 2^p / d + 1,
 * for all x below 2^bits: m is too large by less than 2^(p-bits) / 2^p. d
 * is no power of two. */
static Pow
magic(uint64_t d, int bits, int p0)
{
	Pow x = {0, 0, 1, 0};

	while (x.p < p0
	|| (x.p-bits < 64 && d - x.r > (uint64_t)1 << (x.p-bits)))
		twice(&x, d);
	x.m++; /* does not carry: 2^p / d has a 0 bit */
	return x;
}

#define C(v) getcon(v, o->fn)

/* the quotient by d, which is at least 2 */
static Ref
udiv(Out *o, int k, Ref a, uint64_t d)
{
	Pow x;
	Ref q;
	int n, z;

	for (z=0; !(d >> z & 1); z++)
		;
	if (d >> z == 1)
		return op(o, Oshr, k, a, C(z));
	if (k == Kw) {
		x = magic(d, 32, 32);
		a = op(o, Oextuw, Kl, a, R);
		if (x.m >> 32)
			/* of 33 bits */
			q = op(o, Oumulh, Kl, a, C(x.m << (64 - x.p)));
		else {
			q = op(o, Omul, Kl, a, C(x.m));
			q = op(o, Oshr, Kl, q, C(x.p));
		}
		return op(o, Otruncl, Kw, q, R);
	}
	x = magic(d, 64, 64);
	if (x.c && z) {
		/* the dividend loses z bits, and the constant so many */
		a = op(o, Oshr, Kl, a, C(z));
		x = magic(d >> z, 64-z, 64);
		assert(!x.c);
	}
	q = op(o, Oumulh, Kl, a, C(x.m));
	n = x.p - 64;
	if (x.c) {
		/* of 65 bits: (a + q) >> n without its carry */
		a = op(o, Osub, Kl, a, q);
		a = op(o, Oshr, Kl, a, C(1));
		q = op(o, Oadd, Kl, q, a);
		n--;
	}
	return n ? op(o, Oshr, Kl, q, C(n)) : q;
}

/* the same rounded to zero, signed; d is at most 2^63 */
static Ref
sdiv(Out *o, int k, Ref a, uint64_t d)
{
	Pow x;
	Ref q, s;
	int bits, z;

	bits = k == Kw ? 32 : 64;
	for (z=0; !(d >> z & 1); z++)
		;
	if (d >> z == 1) {
		/* a negative dividend is rounded up by adding d-1 */
		s = z == 1 ? a : op(o, Osar, k, a, C(bits-1));
		s = op(o, Oshr, k, s, C(bits-z));
		return op(o, Osar, k, op(o, Oadd, k, a, s), C(z));
	}
	if (k == Kw) {
		x = magic(d, 31, 32);
		a = op(o, Oextsw, Kl, a, R);
		q = op(o, Omul, Kl, a, C(x.m));
		q = op(o, Osar, Kl, q, C(x.p));
		q = op(o, Oadd, Kl, q, op(o, Oshr, Kl, a, C(63)));
		return op(o, Otruncl, Kw, q, R);
	}
	x = magic(d, 63, 64);
	q = op(o, Osmulh, Kl, a, C(x.m));
	if (x.m >> 63)
		/* smulh took it for m - 2^64 */
		q = op(o, Oadd, Kl, q, a);
	if (x.p > 64)
		q = op(o, Osar, Kl, q, C(x.p - 64));
	return op(o, Oadd, Kl, q, op(o, Oshr, Kl, a, C(63)));
}

int
isdivcon(Fn *fn, Ins *i)
{
	int64_t d;

	if (!INRANGE(i->op, Odiv, Ourem) || KBASE(i->cls) != 0
	|| !isconbits(fn, i->arg[1], &d) || rtype(i->arg[0]) != RTmp)
		return 0;
	return i->cls == Kw ? (int32_t)d != 0 : d != 0;
}

/* adds the instructions for i, the last of which defines the result */
void
divcon(Fn *fn, Ins *i, Ins **ins, uint *nins)
{
	Out o[1] = {{fn, ins, nins}};
	Ref a, q;
	int64_t v;
	uint64_t d;
	int k, sig, rem, neg;

	a = i->arg[0];
	k = i->cls;
	sig = i->op == Odiv || i->op == Orem;
	rem = i->op == Orem || i->op == Ourem;
	isconbits(fn, i->arg[1], &v);
	if (k == Kw)
		v = sig ? (int32_t)v : (int64_t)(uint32_t)v;
	neg = sig && v < 0;
	d = neg ? -(uint64_t)v : (uint64_t)v;
	if (d == 1) {
		if (rem)
			op(o, Ocopy, k, C(0), R);
		else
			op(o, neg ? Oneg : Ocopy, k, a, R);
		return;
	}
	if (rem && !sig && (d & (d-1)) == 0) {
		op(o, Oand, k, a, C(d-1));
		return;
	}
	q = sig ? sdiv(o, k, a, d) : udiv(o, k, a, d);
	if (rem)
		/* it has the sign of the dividend alone */
		op(o, Osub, k, a, op(o, Omul, k, q, C(d)));
	else if (neg)
		op(o, Oneg, k, q, R);
}

/* does nothing ask of r, a remainder, but whether it is 0? */
static int
onlyzero(Fn *fn, Ref r, int k)
{
	Tmp *t;
	Use *u;
	Ins *i;
	int64_t v;

	t = &fn->tmp[r.val];
	for (u=t->use; u<&t->use[t->nuse]; u++) {
		if (u->type == UJmp && k == Kw
		&& fn->rpo[u->bid]->jmp.type == Jjnz)
			continue;
		if (u->type != UIns)
			return 0;
		i = u->u.ins;
		if (i->op != (k == Kw ? Oceqw : Oceql)
		&& i->op != (k == Kw ? Ocnew : Ocnel))
			return 0;
		if (!isconbits(fn, i->arg[req(i->arg[0], r)], &v)
		|| (k == Kw ? (int32_t)v : v) != 0)
			return 0;
	}
	return t->nuse != 0;
}

/* Adds whether the remainder by d is not 0.
 *
 * d is o * 2^z with an odd o, whose inverse m in the ring of 2^bits takes the
 * multiples of o to their quotients, in 0 .. max/o, and all other numbers to
 * what is left, above them. What is no multiple of 2^z has a low bit among its
 * z lowest, which the rotation puts on top. The quotients of a signed number
 * go from -max/o to max/o, so half of that is added first. */
static void
remtest(Out *o, int k, Ref a, uint64_t d, int sig)
{
	uint64_t m, ones, half, lim;
	Ref r;
	int n, z;

	if ((d & (d-1)) == 0) {
		r = op(o, Oand, k, a, C(d-1));
		op(o, k == Kw ? Ocnew : Ocnel, Kw, r, C(0));
		return;
	}
	ones = k == Kw ? UINT32_MAX : UINT64_MAX;
	for (z=0; !(d >> z & 1); z++)
		;
	d >>= z;
	/* right in 3 bits, and in twice as many after each step */
	for (m=d, n=3; n<64; n*=2)
		m *= 2 - d*m;
	r = op(o, Omul, k, a, C(m & ones));
	lim = ones / d >> z;
	if (sig) {
		half = (ones >> 1) / d >> z << z;
		lim = 2*half >> z;
		r = op(o, Oadd, k, r, C(half));
	}
	if (z)
		r = op(o, Orotr, k, r, C(z));
	op(o, k == Kw ? Ocugtw : Ocugtl, Kw, r, C(lim));
}

/* A remainder by a constant that is only compared with 0 needs no division:
 * a power of two leaves the bits below it, and else one multiplication tells
 * the multiples ("Hacker's Delight", 10-17), as in LLVM's `prepareREMEqFold`
 * and Go's divisibility rules.
 *
 * Linear: each use of such a remainder is read twice.
 *
 * requires rpo and use, and breaks use if it returns 1 */
int
remtests(Fn *fn)
{
	Out o[1];
	Blk *b;
	Ins *i, *j, *ins;
	Tmp *t;
	Use *u;
	uint n, nins;
	int64_t v;
	char *test; /* by temporary: is it such a remainder? */
	int sig;

	test = 0;
	n = fn->ntmp;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if ((i->op != Orem && i->op != Ourem)
			|| !isdivcon(fn, i) || !onlyzero(fn, i->to, i->cls))
				continue;
			if (!test)
				test = emalloc(n);
			test[i->to.val] = 1;
			if (i->cls == Kw)
				continue;
			t = &fn->tmp[i->to.val];
			t->cls = Kw;
			for (u=t->use; u<&t->use[t->nuse]; u++)
				u->u.ins->op = u->u.ins->op == Oceql ? Oceqw : Ocnew;
		}
	if (!test)
		return 0;
	for (b=fn->start; b; b=b->link) {
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (rtype(i->to) == RTmp && test[i->to.val])
				break;
		if (i == &b->ins[b->nins])
			continue;
		ins = vnew(0, sizeof ins[0], PHeap);
		nins = 0;
		o[0] = (Out){fn, &ins, &nins};
		for (j=b->ins; j<&b->ins[b->nins]; j++) {
			if (j < i || rtype(j->to) != RTmp || !test[j->to.val]) {
				addins(&ins, &nins, j);
				continue;
			}
			sig = j->op == Orem;
			isconbits(fn, j->arg[1], &v);
			if (j->cls == Kw)
				v = sig ? (int32_t)v : (int64_t)(uint32_t)v;
			remtest(o, j->cls, j->arg[0],
				sig && v < 0 ? -(uint64_t)v : (uint64_t)v, sig);
			ins[nins-1].to = j->to;
		}
		idup(b, ins, nins);
		vfree(ins);
	}
	free(test);
	return 1;
}
