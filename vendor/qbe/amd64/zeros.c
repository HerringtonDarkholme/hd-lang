#include "all.h"

/* Zeros in memory, 16 bytes a store. A store of a zero names it in 4 bytes and
 * mostly its place in the frame in 4 more, so one of 8 bytes takes 9 to 12 and
 * a structure's empty fields are a run of them. Those of a run become stores
 * of XMM15, which no value is in, after one xor that makes it 0. LLVM does so
 * to the constants of adjacent stores (MergeConsecutiveStores) and GCC in its
 * store merging, before they have registers; here the spill slots and what the
 * allocator left are seen too. Go keeps a 0 in X15 for the same stores.
 *
 * A group is the stores of zeros with nothing between them that reads or writes
 * what they do: they come in any order then, and as late as the last one.
 * O(instructions * MaxGroup) at most. */

typedef struct Zero Zero;

enum {
	MaxGroup = 64,
	Slots = -1, /* the base of the function's own slots */
};

struct Zero {
	int ins;
	int base; /* a register, or Slots */
	int64_t off;
	int sz;
};

/* Whether the address is a register or the slots and a distance. */
static int
place(Fn *fn, Ref r, int *base, int64_t *off)
{
	Mem *m;

	if (rtype(r) == RSlot) {
		if (rsval(r) < 0)
			return 0; /* what the caller passed */
		*base = Slots;
		*off = 4 * (int64_t)rsval(r);
		return 1;
	}
	if (isreg(r)) {
		*base = r.val;
		*off = 0;
		return 1;
	}
	if (rtype(r) != RMem)
		return 0;
	m = &fn->mem[r.val];
	if (!req(m->index, R) || m->offset.type == CAddr)
		return 0;
	*off = m->offset.type == CBits ? m->offset.bits.i : 0;
	if (rtype(m->base) == RSlot) {
		if (rsval(m->base) < 0)
			return 0;
		*base = Slots;
		*off += 4 * (int64_t)rsval(m->base);
		return 1;
	}
	*base = m->base.val;
	return isreg(m->base);
}

static int
iszero(Fn *fn, Ref r)
{
	return rtype(r) == RCon && fn->con[r.val].type == CBits
		&& fn->con[r.val].bits.i == 0;
}

static int
zerostore(Fn *fn, Ins *i, Zero *z)
{
	Ref to;

	if (i->op == Ostorel || i->op == Ostorew) {
		z->sz = i->op == Ostorel ? 8 : 4;
		to = i->arg[1];
	} else if (i->op == Ocopy && rtype(i->to) == RSlot && i->cls != Kv) {
		z->sz = KWIDE(i->cls) ? 8 : 4;
		to = i->to;
	} else
		return 0;
	return iszero(fn, i->arg[0]) && place(fn, to, &z->base, &z->off);
}

/* Whether the instruction does no more than read its arguments and write its
 * result, and is written without XMM15. */
int
amd64_plain(Ins *i)
{
	if (i->op == Ocopy)
		return isreg(i->to) || isreg(i->arg[0])
			|| (i->cls != Kv && rtype(i->arg[0]) == RCon);
	if (isstore(i->op))
		return 1;
	if (KBASE(i->cls) != 0)
		return 0;
	if (isload(i->op) || INRANGE(i->op, Oflag, Oflag1) || isxsel(i->op))
		return 1;
	switch (i->op) {
	case Onop: case Odbgloc:
	case Oadd: case Osub: case Oneg: case Omul: case Olea: case Oaddr:
	case Oand: case Oor: case Oxor:
	case Osar: case Oshr: case Oshl: case Orotr: case Orotl:
	case Oextsb: case Oextub: case Oextsh: case Oextuh:
	case Oextsw: case Oextuw: case Otruncl:
	case Oxcmp: case Oxtest:
		return 1;
	}
	return 0;
}

/* Whether what is at r may be one of the zeros. */
static int
touches(Fn *fn, Ref r, Zero *z, int n)
{
	int64_t off;
	int base, k;

	if (!place(fn, r, &base, &off))
		return 1;
	for (k=0; k<n; k++)
		if (z[k].base != base
		|| (off < z[k].off + z[k].sz && z[k].off < off + 16))
			return 1;
	return 0;
}

/* Whether the zeros may come after i. */
static int
passes(Fn *fn, Ins *i, Zero *z, int n)
{
	int a, k;

	if (!amd64_plain(i))
		return 0;
	if (i->op == Onop || zerostore(fn, i, &(Zero){0}))
		return 1;
	if (i->op == Oaddr)
		;
	else if (i->op == Odbgloc) {
		/* a store that traps does so at its own place */
		for (k=0; k<n; k++)
			if (z[k].base != Slots)
				return 0;
		return 1;
	} else {
		if (isstore(i->op) && touches(fn, i->arg[1], z, n))
			return 0;
		if (isload(i->op) && touches(fn, i->arg[0], z, n))
			return 0;
		for (a=0; a<2; a++)
			if ((rtype(i->arg[a]) == RSlot || rtype(i->arg[a]) == RMem)
			&& !(isstore(i->op) && a == 1)
			&& touches(fn, i->arg[a], z, n))
				return 0;
		if (rtype(i->to) == RSlot && touches(fn, i->to, z, n))
			return 0;
	}
	if (isreg(i->to))
		for (k=0; k<n; k++)
			if (z[k].base == (int)i->to.val)
				return 0;
	return 1;
}

static int
zerocmp(const void *a, const void *b)
{
	const Zero *x, *y;

	x = a;
	y = b;
	if (x->base != y->base)
		return x->base < y->base ? -1 : 1;
	if (x->off != y->off)
		return x->off < y->off ? -1 : 1;
	return x->ins - y->ins;
}

/* the address of off bytes past the base */
static Ref
addr(Fn *fn, int base, int64_t off)
{
	if (base == Slots && off % 4 == 0)
		return SLOT(off / 4);
	vgrow(&fn->mem, ++fn->nmem);
	fn->mem[fn->nmem-1] = (Mem){
		.offset = {.type = CBits, .bits.i = off},
		.base = base == Slots ? SLOT(0) : TMP(base),
	};
	return MEM(fn->nmem-1);
}

/* Has one store write the 16 bytes from lo, for the zeros z[k..] that are in
 * them, and gives the first one that is not. It is at the last of these. What is
 * between two zeros does not touch the first, but may the second: so if one that
 * it writes a part of comes later still, there is no such store. r[0..n] are the
 * zeros that go on without a gap. */
static int
wide(Fn *fn, Ins *ins, Zero *r, int n, int k, int64_t lo)
{
	int j, k1, at;

	at = r[k].ins;
	for (k1=k+1; k1<n && r[k1].off + r[k1].sz <= lo + 16; k1++)
		if (at < r[k1].ins)
			at = r[k1].ins;
	for (j=0; j<n; j++)
		if (r[j].off < lo + 16 && lo < r[j].off + r[j].sz
		&& r[j].ins > at)
			return k;
	for (j=k; j<k1; j++)
		ins[r[j].ins] = (Ins){.op = Onop};
	ins[at] = (Ins){.op = Ostorev, .cls = Kw,
		.arg = {CON_Z, addr(fn, r[k].base, lo)}};
	return k1;
}

/* Writes the zeros of a group. */
static void
flush(Fn *fn, Ins *ins, Zero *z, int n)
{
	int left[MaxGroup];
	int j, k, k1, e, nleft, some;
	int64_t lo, hi;

	if (n < 2)
		return;
	qsort(z, n, sizeof *z, zerocmp);
	nleft = some = 0;
	for (k=0; k<n; k=k1) {
		hi = z[k].off + z[k].sz;
		for (k1=k+1; k1<n && z[k1].base == z[k].base && z[k1].off <= hi; k1++)
			if (hi < z[k1].off + z[k1].sz)
				hi = z[k1].off + z[k1].sz;
		for (j=k; j<k1;) {
			lo = z[j].off;
			if (lo + 16 > hi)
				lo = hi - 16; /* some of it is 0 already */
			if (lo >= z[k].off) {
				e = k + wide(fn, ins, &z[k], k1-k, j-k, lo);
				if (e != j) {
					some = 1;
					j = e;
					continue;
				}
			}
			if (z[j].sz == 8)
				left[nleft++] = j;
			j++;
		}
	}
	/* the xor takes 4 bytes, and a store of it 3 less */
	if (some || nleft > 2)
		for (j=0; j<nleft; j++) {
			k = left[j];
			ins[z[k].ins] = (Ins){.op = Ostored, .cls = Kw,
				.arg = {CON_Z, addr(fn, z[k].base, z[k].off)}};
		}
}

void
amd64_zeros(Fn *fn)
{
	Zero z[MaxGroup];
	Blk *b;
	uint i;
	int n;

	for (b=fn->start; b; b=b->link) {
		n = 0;
		for (i=0; i<b->nins; i++) {
			if (n && !passes(fn, &b->ins[i], z, n)) {
				flush(fn, b->ins, z, n);
				n = 0;
			}
			if (zerostore(fn, &b->ins[i], &z[n])) {
				z[n].ins = i;
				if (++n == MaxGroup) {
					flush(fn, b->ins, z, n);
					n = 0;
				}
			}
		}
		flush(fn, b->ins, z, n);
	}
}
