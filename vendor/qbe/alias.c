#include "all.h"

void
getalias(Alias *a, Ref r, Fn *fn)
{
	Con *c;

	switch (rtype(r)) {
	default:
		die("unreachable");
	case RTmp:
		*a = fn->tmp[r.val].alias;
		if (astack(a->type))
			a->type = a->slot->type;
		assert(a->type != ABot);
		break;
	case RCon:
		c = &fn->con[r.val];
		if (c->type == CAddr) {
			a->type = ASym;
			a->u.sym = c->sym;
		} else
			a->type = ACon;
		a->offset = c->bits.i;
		a->slot = 0;
		a->heap = HNone;
		a->more = 0;
		break;
	}
}

/* what hd keeps below its heap is apart from all that addresses into the
 * heap reach, which are the heap's plus an unsigned word */
static int
apart(Alias *a, int sa, Alias *b)
{
	return a->heap == HBase && b->heap == HIn
		&& a->offset < 0 && a->offset + sa <= 0 && b->offset >= 0;
}

/* Constant offsets wrap like the target's address arithmetic
 * (`add %p, -1` from INT64_MIN is valid IL, signed overflow is not C). */
static int64_t
offadd(int64_t a, int64_t b)
{
	return (int64_t)((uint64_t)a + (uint64_t)b);
}

/* makes a the sum of h and p, which is r, if that is an address into the heap,
 * or how far one is from the heap's */
static int
heapsum(Alias *a, Alias *h, Alias *p, Ref r)
{
	if (h->heap == HBase && p->heap == HPos) {
		*a = *p;
		a->offset = offadd(h->offset, p->offset);
		a->heap = HIn;
		return 1;
	}
	if ((h->heap == HIn || h->heap == HPos) && !h->more && p->heap != HIn && p->heap != HBase
	&& p->type == AUnk) {
		*a = *h;
		a->more = p->heap == HPos ? r.val : (uint)p->base;
		if (p->heap == HNone)
			a->offset = offadd(h->offset, p->offset);
		return 1;
	}
	return 0;
}

int
alias(Ref p, int op, int sp, Ref q, int sq, int *delta, Fn *fn)
{
	Alias ap, aq;
	int ovlap;

	getalias(&ap, p, fn);
	getalias(&aq, q, fn);
	ap.offset = offadd(ap.offset, op);
	/* when delta is meaningful (ovlap == 1),
	 * we do not overflow int because sp and
	 * sq are bounded by 2^28 */
	*delta = ap.offset - aq.offset;
	ovlap = ap.offset < aq.offset + sq && aq.offset < ap.offset + sp;

	if (astack(ap.type) && astack(aq.type)) {
		/* if both are offsets of the same
		 * stack slot, they alias iif they
		 * overlap */
		if (ap.base == aq.base && ovlap)
			return MustAlias;
		return NoAlias;
	}

	if (ap.type == ASym && aq.type == ASym) {
		/* they conservatively alias if the
		 * symbols are different, or they
		 * alias for sure if they overlap */
		if (!symeq(ap.u.sym, aq.u.sym))
			return MayAlias;
		if (ovlap)
			return MustAlias;
		return NoAlias;
	}

	if ((ap.type == ACon && aq.type == ACon)
	|| (ap.type == aq.type && ap.base == aq.base && ap.heap == aq.heap
	&& ap.more == aq.more)) {
		assert(ap.type == ACon || ap.type == AUnk);
		/* if they have the same base, we
		 * can rely on the offsets only */
		if (ovlap)
			return MustAlias;
		return NoAlias;
	}

	if (apart(&ap, sp, &aq) || apart(&aq, sq, &ap))
		return NoAlias;

	/* if one of the two is unknown
	 * there may be aliasing unless
	 * the other is provably local */
	if (ap.type == AUnk && aq.type != ALoc)
		return MayAlias;
	if (aq.type == AUnk && ap.type != ALoc)
		return MayAlias;

	return NoAlias;
}

int
escapes(Ref r, Fn *fn)
{
	Alias *a;

	if (rtype(r) != RTmp)
		return 1;
	a = &fn->tmp[r.val].alias;
	return !astack(a->type) || a->slot->type == AEsc;
}

static inline void
esc(Ref r, Fn *fn)
{
	Alias *a;

	assert(rtype(r) <= RType);
	if (rtype(r) == RTmp) {
		a = &fn->tmp[r.val].alias;
		if (astack(a->type))
			a->slot->type = AEsc;
	}
}

static void
store(Ref r, int sz, Fn *fn)
{
	Alias *a;
	int64_t off;
	bits m;

	if (rtype(r) == RTmp) {
		a = &fn->tmp[r.val].alias;
		if (a->slot) {
			assert(astack(a->type));
			off = a->offset;
			if (sz >= NBit
			|| (off < 0 || off >= NBit))
				m = -1;
			else
				m = (BIT(sz) - 1) << off;
			a->slot->u.loc.m |= m;
		}
	}
}

void
fillalias(Fn *fn)
{
	uint n;
	int t, sz;
	int64_t x;
	Blk *b;
	Phi *p;
	Ins *i;
	Con *c;
	Alias *a, a0, a1;

	for (t=0; t<fn->ntmp; t++)
		fn->tmp[t].alias.type = ABot;
	for (n=0; n<fn->nblk; ++n) {
		b = fn->rpo[n];
		for (p=b->phi; p; p=p->link) {
			assert(rtype(p->to) == RTmp);
			a = &fn->tmp[p->to.val].alias;
			assert(a->type == ABot);
			a->type = AUnk;
			a->base = p->to.val;
			a->offset = 0;
			a->slot = 0;
			a->heap = HNone;
			a->more = 0;
		}
		for (i=b->ins; i<&b->ins[b->nins]; ++i) {
			a = 0;
			if (!req(i->to, R)) {
				assert(rtype(i->to) == RTmp);
				a = &fn->tmp[i->to.val].alias;
				assert(a->type == ABot);
				a->type = AUnk;
				a->base = i->to.val;
				a->offset = 0;
				a->slot = 0;
				a->heap = HNone;
				a->more = 0;
			}
			switch (i->op) {
			case Oloadsb: case Oloadub: case Oloadsh: case Oloaduh:
			case Oloadsw: case Oloaduw: case Oload:
				continue;
			case Ostoreb: case Ostoreh: case Ostorew: case Ostorel:
			case Ostores: case Ostored: case Ostorev:
				esc(i->arg[0], fn);
				store(i->arg[1], storesz(i), fn);
				continue;
			case Ostorevh: case Ostorevw:
				esc(i->arg[0], fn);
				esc(i->arg[1], fn);
				store(i->arg[1], storesz(i), fn);
				continue;
			case Oalloc4: case Oalloc8: case Oalloc16:
				a->type = ALoc;
				a->slot = a;
				a->u.loc.sz = -1;
				if (rtype(i->arg[0]) == RCon) {
					c = &fn->con[i->arg[0].val];
					x = c->bits.i;
					if (c->type == CBits)
					if (0 <= x && x <= NBit)
						a->u.loc.sz = x;
				}
				continue;
			case Oheap:
				a->heap = HBase;
				continue;
			case Oblit0:
				++i;
				assert(i->op == Oblit1);
				assert(rtype(i->arg[0]) == RInt);
				sz = abs(rsval(i->arg[0]));
				store((i-1)->arg[1], sz, fn);
				continue;
			case Oargc:
				esc(i->arg[0], fn);
				continue;
			case Ocopy:
				assert(a);
				getalias(a, i->arg[0], fn);
				break;
			case Oextuw:
				if (rtype(i->arg[0]) != RTmp)
					break;
				/* the same word gives the same address,
				 * whoever extends it */
				getalias(&a0, i->arg[0], fn);
				if (a0.type == AUnk && a0.heap == HNone
				&& a0.offset == 0) {
					a->base = a0.base;
					a->heap = HPos;
				}
				break;
			case Oadd:
				if (i->cls != Kl)
					break;
				getalias(&a0, i->arg[0], fn);
				getalias(&a1, i->arg[1], fn);
				if (a0.type == ACon) {
					*a = a1;
					a->offset = offadd(a->offset, a0.offset);
				}
				else if (a1.type == ACon) {
					*a = a0;
					a->offset = offadd(a->offset, a1.offset);
				}
				else if (!heapsum(a, &a0, &a1, i->arg[1]))
					heapsum(a, &a1, &a0, i->arg[0]);
				break;
			default:
				break;
			}
			/* a slot whose address went into something else */
			if (!a || a->type == AUnk) {
				esc(i->arg[0], fn);
				esc(i->arg[1], fn);
			}
		}
		if (b->jmp.type != Jretc)
			esc(b->jmp.arg, fn);
	}
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			for (n=0; n<p->narg; n++)
				esc(p->arg[n], fn);
}
