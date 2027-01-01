#include "all.h"
#include <limits.h>

/* For x86_64, do the following:
 *
 * - check that constants are used only in
 *   places allowed
 * - ensure immediates always fit in 32b
 * - expose machine register contraints
 *   on instructions like division.
 * - implement fast locals (the streak of
 *   constant allocX in the first basic block)
 * - recognize complex addressing modes
 *
 * Invariant: the use counts that are used
 *            in sel() must be sound.  This
 *            is not so trivial, maybe the
 *            dce should be moved out...
 */

typedef struct {
	Num *v;
	int *touched;
	int count;
} AddrNums;

static int amatch(Addr *, AddrNums *, Ref, Fn *);

static int
noimm(Ref r, Fn *fn)
{
	int64_t val;

	if (rtype(r) != RCon)
		return 0;
	switch (fn->con[r.val].type) {
	case CAddr:
		/* we only support the 'small'
		 * code model of the ABI, this
		 * means that we can always
		 * address data with 32bits
		 */
		return 0;
	case CBits:
		val = fn->con[r.val].bits.i;
		return (val < INT32_MIN || val > INT32_MAX);
	default:
		die("invalid constant");
	}
}

static int
rslot(Ref r, Fn *fn)
{
	if (rtype(r) != RTmp)
		return -1;
	return fn->tmp[r.val].slot;
}

static int
hascon(Ref r, Con **pc, Fn *fn)
{
	switch (rtype(r)) {
	case RCon:
		*pc = &fn->con[r.val];
		return 1;
	case RMem:
		*pc = &fn->mem[r.val].offset;
		return 1;
	default:
		return 0;
	}
}

static void
fixarg(Ref *r, int k, Ins *i, Fn *fn)
{
	Addr a, *m;
	Con cc, *c;
	Ref r0, r1, r2, r3;
	int s, n, op;

	r1 = r0 = *r;
	if (rtype(r0) == RCon
	&& (k == Kv || fn->con[r0.val].type == CVec)) {
		/* amd64_emitvec() takes them as they are */
		c = &fn->con[r0.val];
		if (c->type != CVec)
			/* undefined, or a scalar in the low
			 * lane, which GVN found to be constant */
			*r = getvec(c->type == CBits ? c->bits.i : 0, 0, fn);
		if (i && i->op == Ostorev) {
			/* only a register can be stored */
			r1 = newtmp("isel", Kv, fn);
			emit(Ocopy, Kv, r1, *r, R);
			*r = r1;
		}
		return;
	}
	s = rslot(r0, fn);
	op = i ? i->op : Ocopy;
	if (KBASE(k) == 1 && rtype(r0) == RCon) {
		if (op == Ocopy
		&& fn->con[r0.val].type == CBits
		&& (k == Kd ? fn->con[r0.val].bits.i == 0
		            : (uint32_t)fn->con[r0.val].bits.i == 0))
			return;
		/* load floating points from memory
		 * slots, they can't be used as
		 * immediates
		 */
		r1 = MEM(fn->nmem);
		vgrow(&fn->mem, ++fn->nmem);
		memset(&a, 0, sizeof a);
		a.offset.type = CAddr;
		n = stashbits(fn->con[r0.val].bits.i, KWIDE(k) ? 8 : 4);
		a.offset.sym = (Sym){.type = SPool, .id = n};
		fn->mem[fn->nmem-1] = a;
	}
	else if (op == Ocall && r == &i->arg[0]
	&& rtype(r0) == RCon && fn->con[r0.val].type != CAddr) {
		/* use a temporary register so that we
		 * produce an indirect call
		 */
		r1 = newtmp("isel", Kl, fn);
		emit(Ocopy, Kl, r1, r0, R);
	}
	else if (op != Ocopy && k == Kl && noimm(r0, fn)) {
		/* load constants that do not fit in
		 * a 32bit signed integer into a
		 * long temporary
		 */
		r1 = newtmp("isel", Kl, fn);
		emit(Ocopy, Kl, r1, r0, R);
	}
	else if (s != -1) {
		/* load fast locals' addresses into
		 * temporaries right before the
		 * instruction
		 */
		r1 = newtmp("isel", Kl, fn);
		emit(Oaddr, Kl, r1, SLOT(s), R);
	}
	else if (op != Ocall && hascon(r0, &c, fn)
	&& c->type == CAddr && ((c->sym.type & SExt)
	 || (T.apple && c->sym.type == SThr))) {
		r1 = newtmp("isel", Kl, fn);
		if (c->bits.i) {
			r2 = newtmp("isel", Kl, fn);
			cc = (Con){.type = CBits};
			cc.bits.i = c->bits.i;
			r3 = newcon(&cc, fn);
			emit(Oadd, Kl, r1, r2, r3);
		} else
			r2 = r1;
		if (T.apple && (c->sym.type & SThr)) {
			emit(Ocopy, Kl, r2, TMP(RAX), R);
			r2 = newtmp("isel", Kl, fn);
			r3 = newtmp("isel", Kl, fn);
			emit(Ocall, 0, R, r3, CALL(17));
			emit(Ocopy, Kl, TMP(RDI), r2, R);
			emit(Oload, Kl, r3, r2, R);
		}
		cc = *c;
		cc.bits.i = 0;
		r3 = newcon(&cc, fn);
		emit(Oaddr, Kl, r2, r3, R);
		if (rtype(r0) == RMem) {
			m = &fn->mem[r0.val];
			m->offset.type = CUndef;
			m->base = r1;
			r1 = r0;
		}
	}
	else if (!((isstore(op) || isvstore(op)) && r == &i->arg[1])
	&& !isload(op) && !isvload(op) && op != Ocall && rtype(r0) == RCon
	&& fn->con[r0.val].type == CAddr) {
		/* turn address operands into
		 * lea/mov instructions
		 */
		r1 = newtmp("isel", Kl, fn);
		emit(Oaddr, Kl, r1, r0, R);
	}
	else if (rtype(r0) == RMem) {
		/* eliminate memory operands of
		 * the form $foo(%rip, ...)
		 */
		m = &fn->mem[r0.val];
		if (req(m->base, R))
		if (m->offset.type == CAddr) {
			r0 = newtmp("isel", Kl, fn);
			emit(Oaddr, Kl, r0, newcon(&m->offset, fn), R);
			m->offset.type = CUndef;
			m->base = r0;
		}
	}
	else if (isxsel(op) && rtype(*r) == RCon) {
		r1 = newtmp("isel", i->cls, fn);
		emit(Ocopy, i->cls, r1, *r, R);
	}
	*r = r1;
}

static void
seladdr(Ref *r, AddrNums *tn, Fn *fn)
{
	Addr a;
	Ref r0;

	r0 = *r;
	if (rtype(r0) == RTmp) {
		memset(&a, 0, sizeof a);
		if (!amatch(&a, tn, r0, fn))
			return;
		if (a.offset.type == CBits)
		if (a.offset.bits.i < INT32_MIN || a.offset.bits.i > INT32_MAX)
			return;
		if (!req(a.base, R))
		if (a.offset.type == CAddr) {
			/* apple as does not support
			 * $foo(%r0, %r1, M); try to
			 * rewrite it or bail out if
			 * impossible
			 */
			if (!req(a.index, R) || rtype(a.base) != RTmp)
				return;
			else {
				a.index = a.base;
				a.scale = 1;
				a.base = R;
			}
		}
		chuse(r0, -1, fn);
		vgrow(&fn->mem, ++fn->nmem);
		fn->mem[fn->nmem-1] = a;
		chuse(a.base, +1, fn);
		chuse(a.index, +1, fn);
		*r = MEM(fn->nmem-1);
	}
}

static int
cmpswap(Ref arg[2], int op)
{
	switch (op) {
	case NCmpI+Cflt:
	case NCmpI+Cfle:
		return 1;
	case NCmpI+Cfgt:
	case NCmpI+Cfge:
		return 0;
	}
	return rtype(arg[0]) == RCon;
}

static void
selcmp(Ref arg[2], int k, int swap, Fn *fn)
{
	Ref r;
	Ins *icmp;

	if (swap) {
		r = arg[1];
		arg[1] = arg[0];
		arg[0] = r;
	}
	emit(Oxcmp, k, R, arg[1], arg[0]);
	icmp = curi;
	if (rtype(arg[0]) == RCon) {
		assert(k != Kw);
		icmp->arg[1] = newtmp("isel", k, fn);
		emit(Ocopy, k, icmp->arg[1], arg[0], R);
		fixarg(&curi->arg[0], k, curi, fn);
	}
	fixarg(&icmp->arg[0], k, icmp, fn);
	fixarg(&icmp->arg[1], k, icmp, fn);
}

/* The registers of address r are used after what is emitted next, whose
 * result is written before the address is read. */
static void
keep(Ref r, Fn *fn)
{
	Ref base, index;

	if (rtype(r) == RMem) {
		base = fn->mem[r.val].base;
		index = fn->mem[r.val].index;
		if (rtype(base) == RTmp && !isreg(base))
			emit(Ocopy, Kl, R, base, R);
		if (rtype(index) == RTmp && !isreg(index))
			emit(Ocopy, Kl, R, index, R);
	} else if (rtype(r) == RTmp && !isreg(r))
		emit(Ocopy, Kl, R, r, R);
}

/* The atomic operations but atload, with the atnew before an atcas. A
 * store takes an exchange, as in LLVM. */
static void
selatom(Ins *nw, Ins i, AddrNums *tn, Fn *fn)
{
	static const short ext[] = {Oextub, Oextuh, Oextuw};
	Ref r, v;
	Ins *i1;
	int k, n;

	k = i.cls;
	n = (i.op - Oatload8) % 4;
	if (INRANGE(i.op, Oatstore8, Oatstore64))
		k = n == 3 ? Kl : Kw;
	seladdr(&i.arg[1], tn, fn);
	v = newtmp("isel", k, fn);
	r = newtmp("isel", k, fn);
	if (!req(i.to, R)) {
		if (n < 2 || (n == 2 && k == Kl))
			emit(ext[n], k, i.to, r, R);
		else
			emit(Ocopy, k, i.to, r, R);
	}
	emit(Ocopy, k, R, r, R); /* even if unused */
	if (nw) {
		emit(Ocopy, k, r, TMP(RAX), R);
		emit(Oxcas8 + n, k, R, v, i.arg[1]);
		i1 = curi;
		emit(Ocopy, k, TMP(RAX), i.arg[0], R);
		fixarg(&curi->arg[0], k, curi, fn);
		i.arg[0] = nw->arg[0];
	} else {
		keep(i.arg[1], fn);
		emit((INRANGE(i.op, Oatadd8, Oatadd64) ? Oxxadd8 : Oxxchg8) + n,
			k, r, v, i.arg[1]);
		i1 = curi;
	}
	emit(Ocopy, k, v, i.arg[0], R);
	fixarg(&curi->arg[0], k, curi, fn);
	fixarg(&i1->arg[1], Kl, i1, fn);
}

static int
is_zero_cbits(Ref r, int k, Fn *fn)
{
	Con *con;
	int64_t v;

	if (rtype(r) != RCon)
		return 0;
	con = &fn->con[r.val];
	if (con->type != CBits)
		return 0;
	v = KWIDE(k) ? con->bits.i : (int64_t)(int32_t)(uint32_t)con->bits.i;
	return v == 0;
}

static int
is_test_arg_ok(Ref r, int k, Fn *fn)
{
	Con *con;

	if (rtype(r) == RTmp)
		return !isreg(r);
	if (rtype(r) == RCon) {
		con = &fn->con[r.val];
		if (con->type != CBits)
			return 0;
		if (k == Kl && noimm(r, fn))
			return 0;
		return 1;
	}
	return 0;
}

static int
selandtest(Blk *b, Ins *lim, Ref arg[2], int k, int c, Fn *fn)
{
	Ref a, a0, a1;
	Tmp *ta;
	Ins *fi2, *it;

	if (KBASE(k) != 0 || (c != Cieq && c != Cine))
		return 0;
	if (is_zero_cbits(arg[1], k, fn))
		a = arg[0];
	else if (is_zero_cbits(arg[0], k, fn))
		a = arg[1];
	else
		return 0;
	if (rtype(a) != RTmp || isreg(a))
		return 0;
	ta = &fn->tmp[a.val];
	if (ta->nuse != 1 || ta->ndef != 1 || ta->bid != b->id)
		return 0;
	fi2 = ta->def;
	if (!fi2 || fi2 < b->ins || fi2 >= lim)
		return 0;
	if (fi2->op != Oand || fi2->cls != k || !req(fi2->to, a))
		return 0;
	a0 = fi2->arg[0];
	a1 = fi2->arg[1];
	if (!is_test_arg_ok(a0, k, fn) || !is_test_arg_ok(a1, k, fn))
		return 0;
	if (rtype(a0) != RTmp && rtype(a1) != RTmp)
		return 0;
	if (rtype(a1) == RCon) {
		Ref t = a0;
		a0 = a1;
		a1 = t;
	}
	*fi2 = (Ins){.op = Onop};
	chuse(a, -1, fn);
	emit(Oxtest, k, R, a0, a1);
	it = curi;
	fixarg(&it->arg[0], k, it, fn);
	fixarg(&it->arg[1], k, it, fn);
	return 1;
}

/* the definition of r in b, if this is its only use */
static Ins *
soledef(Ref r, Blk *b, Fn *fn)
{
	Tmp *t;

	if (rtype(r) != RTmp || isreg(r))
		return 0;
	t = &fn->tmp[r.val];
	if (t->nuse != 1 || t->ndef != 1 || t->bid != b->id || t->slot != -1)
		return 0;
	return t->def;
}

/* A sum that one lea computes. */
typedef struct Sum Sum;
struct Sum {
	Addr a;
	int odd; /* the index is this many times a.index: 1, 3, 5 or 9 */
	int n; /* parts that were taken apart */
};

/* v is *odd times 1 << *sh, and lea multiplies by *odd */
static int
leatimes(int64_t v, int k, int *odd, int *sh)
{
	uint64_t u;

	u = k == Kw ? (uint32_t)v : (uint64_t)v;
	if (u == 0)
		return 0;
	for (*sh=0; !(u & 1); ++*sh)
		u >>= 1;
	*odd = u;
	return u == 1 || u == 3 || u == 5 || u == 9;
}

/* r times odd, which isn't 1 */
static void
emittimes(Ref to, int k, Ref r, int odd, Fn *fn)
{
	Addr a;

	memset(&a, 0, sizeof a);
	a.base = a.index = r;
	a.scale = odd - 1;
	vgrow(&fn->mem, ++fn->nmem);
	fn->mem[fn->nmem-1] = a;
	emit(Oaddr, k, to, MEM(fn->nmem-1), R);
}

/* Adds a constant v to s->a.offset, checking 32-bit displacement bounds. */
static int
addoff(Sum *s, int64_t v, int k)
{
	v = (uint64_t)s->a.offset.bits.i + (uint64_t)v;
	if (k == Kw)
		v = (int32_t)v;
	if (v < INT32_MIN || v > INT32_MAX)
		return 0;
	s->a.offset.type = CBits;
	s->a.offset.bits.i = v;
	return 1;
}

/* r can be a register of an address: a symbol and a stack slot have none
 * until fixarg() gives them one. */
static int
inreg(Ref r, Fn *fn)
{
	return rtype(r) == RTmp && fn->tmp[r.val].slot == -1;
}

/* Peels constant additions and one scaled index into s without splitting
 * into two non-constant addends; returns 0 if r has no register or no
 * place in s is left. */
static int
addpart1(Sum *s, Ref r, int k, Blk *b, Fn *fn, int allow_split)
{
	Sum s0, sc;
	Ins *i;
	int64_t v;
	int c, odd, sh;

	for (;;) {
		if (isconbits(fn, r, &v))
			return addoff(s, v, k);
		if (!inreg(r, fn))
			return 0;
		i = soledef(r, b, fn);
		if (!i || i->cls != k)
			break;
		s0 = *s;
		c = rtype(i->arg[0]) == RCon;
		if ((i->op == Omul || (i->op == Oshl && !c)) && req(s->a.index, R)
		&& inreg(i->arg[c], fn)
		&& isconbits(fn, i->arg[!c], &v)) {
			odd = 1;
			sh = v;
			if ((i->op == Oshl || leatimes(v, k, &odd, &sh))
			&& (odd == 1 ? 1 : 0) <= sh && sh <= 3) {
				s->n++;
				s->a.index = i->arg[c];
				s->a.scale = 1 << sh;
				s->odd = odd;
				return 1;
			}
		}
		if (i->op == Oadd) {
			if (isconbits(fn, i->arg[0], &v)) {
				if (inreg(i->arg[1], fn) && addoff(s, v, k)) {
					s->n++;
					r = i->arg[1];
					continue;
				}
				*s = s0;
			} else if (isconbits(fn, i->arg[1], &v)) {
				if (inreg(i->arg[0], fn) && addoff(s, v, k)) {
					s->n++;
					r = i->arg[0];
					continue;
				}
				*s = s0;
			} else if (allow_split
			&& req(s->a.base, R) && req(s->a.index, R)) {
				sc = s0;
				sc.n++;
				if (addpart1(&sc, i->arg[0], k, b, fn, 0)
				&& addpart1(&sc, i->arg[1], k, b, fn, 0)) {
					*s = sc;
					return 1;
				}
				*s = s0;
			}
		}
		break;
	}
	if (req(s->a.base, R))
		s->a.base = r;
	else if (req(s->a.index, R)) {
		s->a.index = r;
		s->a.scale = 1;
	} else
		return 0;
	return 1;
}

/* Adds r, of class k, to the sum. A part that has no other use is taken
 * apart. Iterative over constant-add chains; at most one non-constant split
 * (since a Sum holds at most two register slots). */
static int
addpart(Sum *s, Ref r, int k, Blk *b, Fn *fn)
{
	return addpart1(s, r, k, b, fn, 1);
}

/* Makes one lea of a sum that has a scaled index or three parts. The high
 * bits of a w, which lea drops, don't count in any part of it. */
static int
selsum(Ins *i, Blk *b, Fn *fn)
{
	Sum s;
	Ins *f;
	Ref r;

	if (KBASE(i->cls) != 0 || rtype(i->to) != RTmp)
		return 0;
	/* a jump or a select takes the flags, see flagi() */
	for (f=curi; f<&insb[NIns]; f++)
		if (f->op == Ocopy && req(f->to, R)) {
			if (req(f->arg[0], i->to))
				return 0;
		} else if (!amd64_op[f->op].lflag)
			break;
	memset(&s, 0, sizeof s);
	s.a.scale = s.odd = 1;
	if (!addpart(&s, i->arg[0], i->cls, b, fn)
	|| !addpart(&s, i->arg[1], i->cls, b, fn) || s.n == 0)
		return 0;
	chuse(i->arg[0], -1, fn);
	chuse(i->arg[1], -1, fn);
	chuse(s.a.base, +1, fn);
	chuse(s.a.index, +1, fn);
	r = s.a.index;
	if (s.odd != 1) {
		s.a.index = newtmp("isel", i->cls, fn);
		chuse(r, +1, fn);
	}
	vgrow(&fn->mem, ++fn->nmem);
	fn->mem[fn->nmem-1] = s.a;
	emit(Oaddr, i->cls, i->to, MEM(fn->nmem-1), R);
	if (s.odd != 1)
		emittimes(s.a.index, i->cls, r, s.odd, fn);
	return 1;
}

/* the lower half of a product, by its upper half; 0 without one */
static THREAD int *lowof;

/* One multiplication gives both halves of a product: mul, and umulh or smulh,
 * of the same two in a block are one, where the first one is.  O(I). */
static void
pairhalves(Fn *fn)
{
	Blk *b;
	Ins *i, *j;
	uint *at; /* 1 more than the last multiplication of a temporary */
	uint n;
	int a;

	lowof = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oumulh || i->op == Osmulh)
				goto Found;
	return;
Found:
	at = alloc(fn->ntmp * sizeof at[0]);
	lowof = alloc(fn->ntmp * sizeof lowof[0]);
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->cls != Kl || (i->op != Omul
			&& i->op != Oumulh && i->op != Osmulh))
				continue;
			a = rtype(i->arg[0]) != RTmp || (rtype(i->arg[1]) == RTmp
				&& i->arg[1].val > i->arg[0].val);
			if (rtype(i->arg[a]) != RTmp || isreg(i->arg[a]))
				continue;
			n = at[i->arg[a].val];
			at[i->arg[a].val] = i - b->ins + 1;
			if (!n || n > i - b->ins)
				continue;
			j = &b->ins[n-1];
			if ((j->op == Omul) == (i->op == Omul) || j->cls != Kl
			|| !((req(j->arg[0], i->arg[0]) && req(j->arg[1], i->arg[1]))
			  || (req(j->arg[0], i->arg[1]) && req(j->arg[1], i->arg[0]))))
				continue;
			if (rtype(i->to) != RTmp || rtype(j->to) != RTmp)
				continue;
			chuse(i->arg[0], -1, fn);
			chuse(i->arg[1], -1, fn);
			if (i->op == Omul)
				lowof[j->to.val] = i->to.val;
			else {
				lowof[i->to.val] = j->to.val;
				*j = *i;
			}
			fn->tmp[i->to.val].def = fn->tmp[j->to.val].def = j;
			/* the lower half is a use of it */
			chuse(j->to, +1, fn);
			*i = (Ins){.op = Onop};
			at[j->arg[a].val] = 0;
		}
}

/* A sum or a difference with the outcome of an unsigned comparison, as in the
 * long addition of digits: y + (a < b). */
typedef struct Carry Carry;
struct Carry {
	Ins *cmp, *ext;
	Ref arg[2]; /* a and b */
	Ref y;
	int k, neg; /* the class of a and b, and whether it is a >= b */
};

static int
carry(Carry *c, Ins *i, Blk *b, Fn *fn)
{
	Ref r;
	int n, op;

	if ((i->op != Oadd && i->op != Osub)
	|| KBASE(i->cls) != 0 || rtype(i->to) != RTmp)
		return 0;
	for (n=1; n>=(i->op == Osub); n--) {
		c->y = i->arg[1-n];
		if (!inreg(c->y, fn) || isreg(c->y))
			continue;
		c->ext = 0;
		c->cmp = soledef(i->arg[n], b, fn);
		if (c->cmp && c->cmp->op == Oextuw) {
			c->ext = c->cmp;
			c->cmp = soledef(c->ext->arg[0], b, fn);
		}
		if (!c->cmp || !iscmp(c->cmp->op, &c->k, &op))
			continue;
		c->arg[0] = c->cmp->arg[0];
		c->arg[1] = c->cmp->arg[1];
		if (op == Ciugt || op == Ciule) {
			r = c->arg[0];
			c->arg[0] = c->arg[1];
			c->arg[1] = r;
			op = cmpop(op);
		}
		c->neg = op == Ciuge;
		if (op == Ciult || op == Ciuge)
			return 1;
	}
	return 0;
}

/* 1 more than the index in b of what defines r, or 0 */
static uint
defin(Ref r, Blk *b, Fn *fn)
{
	Ins *d;

	d = isreg(r) ? 0 : fn->tmp[r.val].def;
	return d && d >= b->ins && d < &b->ins[b->nins] ? d - b->ins + 1 : 0;
}

/* whether the carry flag after d is the comparison of c: a sum is below each
 * of its parts, or a difference has a < b */
static int
setscarry(Ins *d, Carry *c)
{
	if (d->cls != c->k)
		return 0;
	if (d->op == Oadd)
		return req(c->arg[0], d->to)
			&& (req(c->arg[1], d->arg[0]) || req(c->arg[1], d->arg[1]));
	return d->op == Osub && req(c->arg[0], d->arg[0])
		&& (req(c->arg[1], d->arg[1]) || req(c->arg[1], d->to));
}

/* An addition goes right before what takes its carry, where the flag still is:
 * the later of the two goes up to the earlier one, if all that it needs is
 * there by then.  O(I). */
static void
placecarries(Fn *fn)
{
	Blk *b;
	Ins *i, *d, *ins;
	Carry c, c1;
	uint *sub, *wait; /* the last difference from a temporary, and its carry */
	uint *pair; /* an addition and what takes its carry */
	uint n, m, y; /* 1 more than an index in b, all of them */

	sub = alloc(fn->ntmp * sizeof sub[0]);
	wait = alloc(fn->ntmp * sizeof wait[0]);
	for (b=fn->start; b; b=b->link) {
		pair = 0;
		for (n=1; n<=b->nins; n++) {
			i = &b->ins[n-1];
			if (carry(&c, i, b, fn)) {
				if (rtype(c.arg[0]) != RTmp)
					continue;
				m = defin(c.arg[0], b, fn);
				if (!m || m >= n || !setscarry(&b->ins[m-1], &c)) {
					m = sub[c.arg[0].val];
					if (!m || m >= n || !setscarry(&b->ins[m-1], &c)) {
						wait[c.arg[0].val] = n;
						continue;
					}
				}
				if (carry(&c1, &b->ins[m-1], b, fn) || (pair && pair[m]))
					continue;
				y = defin(c.y, b, fn);
				if (pair && pair[y] && pair[y] < y)
					y = pair[y];
				if (y > m)
					continue;
			} else if (i->op == Osub && rtype(i->arg[0]) == RTmp) {
				/* its operands are there where they are compared */
				sub[i->arg[0].val] = n;
				m = wait[i->arg[0].val];
				if (!m || m >= n || (pair && pair[m])
				|| !carry(&c, &b->ins[m-1], b, fn) || !setscarry(i, &c))
					continue;
			} else
				continue;
			if (!pair)
				pair = alloc((b->nins+1) * sizeof pair[0]);
			pair[n] = m;
			pair[m] = n;
			pair[c.cmp - b->ins + 1] = c.cmp - b->ins + 1;
			if (c.ext)
				pair[c.ext - b->ins + 1] = c.ext - b->ins + 1;
		}
		if (!pair)
			continue;
		ins = d = alloc(b->nins * sizeof ins[0]);
		for (n=1; n<=b->nins; n++) {
			m = pair[n];
			if (!m)
				*d++ = b->ins[n-1];
			if (m <= n)
				continue;
			if (!carry(&c, i = &b->ins[m-1], b, fn))
				carry(&c, i = &b->ins[n-1], b, fn);
			*d++ = b->ins[i == &b->ins[n-1] ? m-1 : n-1];
			*d++ = *c.cmp;
			if (c.ext)
				*d++ = *c.ext;
			*d++ = *i;
		}
		assert(d == &ins[b->nins]);
		idup(b, ins, b->nins);
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (rtype(i->to) == RTmp && !isreg(i->to)) {
				fn->tmp[i->to.val].def = i;
				if (lowof && lowof[i->to.val])
					fn->tmp[lowof[i->to.val]].def = i;
			}
	}
}

/* It takes the carry flag: `cmp b, a; adc $0, y`, or the flag that the sum or
 * the difference before it left.  LLVM's combineAddOrSubToADCOrSBB. */
static int
selcarry(Ins *i, Blk *b, Ins *ip, Fn *fn)
{
	Carry c, c1;
	Ins *d, *f;
	int plus;

	/* a jump or a select takes the flags, see flagi() */
	for (f=curi; f<&insb[NIns]; f++)
		if (f->op == Ocopy && req(f->to, R)) {
			if (req(f->arg[0], i->to))
				return 0;
		} else if (!amd64_op[f->op].lflag)
			break;
	if (!carry(&c, i, b, fn))
		return 0;
	for (d=ip-1; d>=b->ins && (d->op==Onop || d==c.cmp || d==c.ext); d--)
		;
	if (d < b->ins || !setscarry(d, &c) || carry(&c1, d, b, fn))
		d = 0;
	if (!d && rtype(c.arg[0]) == RCon)
		return 0;
	/* y + (a >= b) is y + 1 - (a < b) */
	plus = (i->op == Oadd) != c.neg;
	emit(plus ? Oxadc : Oxsbb, i->cls, i->to, c.y, getcon(-c.neg, fn));
	if (c.ext)
		*c.ext = (Ins){.op = Onop};
	*c.cmp = (Ins){.op = Onop};
	if (!d) {
		selcmp(c.arg, c.k, 0, fn);
		return 1;
	}
	/* d keeps its flags for it */
	emit(Ocopy, d->cls, R, d->to, R);
	chuse(c.arg[0], -1, fn);
	chuse(c.arg[1], -1, fn);
	chuse(d->to, +1, fn);
	if (d->op == Osub)
		d->op = Oxsub;
	return 1;
}

/* A multiplication by a power of 2, or by 3, 5 or 9 times one, takes
 * shifts and sums, which are faster. */
static int
selmul(Ins *i, Fn *fn)
{
	Ref r;
	int64_t v;
	int n, odd, sh;

	n = rtype(i->arg[0]) == RCon;
	if (KBASE(i->cls) != 0 || rtype(i->arg[n]) != RTmp
	|| fn->tmp[i->arg[n].val].slot != -1
	|| !isconbits(fn, i->arg[!n], &v) || !leatimes(v, i->cls, &odd, &sh))
		return 0;
	r = i->arg[n];
	if (odd != 1) {
		r = sh ? newtmp("isel", i->cls, fn) : i->to;
		chuse(i->arg[n], +1, fn);
	}
	if (sh)
		emit(Oshl, i->cls, i->to, r, getcon(sh, fn));
	else if (odd == 1)
		emit(Ocopy, i->cls, i->to, r, R);
	if (odd != 1)
		emittimes(r, i->cls, i->arg[n], odd, fn);
	return 1;
}

static void
sel(Ins i, Blk *b, Ins *ip, AddrNums *tn, Fn *fn)
{
	Ref r0, r1, tmp[7];
	int x, j, k, kc, sh, swap;
	int64_t v;
	Ins *i0, *i1;

	if (rtype(i.to) == RTmp)
	if (!isreg(i.to) && (!isreg(i.arg[0]) || i.arg[0].val == R15)
	&& (!isreg(i.arg[1]) || i.arg[1].val == R15))
	if (fn->tmp[i.to.val].nuse == 0 && !isatom(i.op)
	&& !(fn->traps && pinned(&i))) {
		chuse(i.arg[0], -1, fn);
		chuse(i.arg[1], -1, fn);
		return;
	}
	i0 = curi;
	k = i.cls;
	switch (i.op) {
	case Odiv:
	case Orem:
	case Oudiv:
	case Ourem:
		if (KBASE(k) == 1)
			goto Emit;
		if ((i.op == Odiv || i.op == Orem) && rtype(i.arg[1]) == RCon
		&& fn->con[i.arg[1].val].type == CBits) {
			int W = KWIDE(k) ? 64 : 32;
			int64_t d = KWIDE(k) ? fn->con[i.arg[1].val].bits.i
				: (int64_t)(int32_t)fn->con[i.arg[1].val].bits.i;
			int64_t min_d = KWIDE(k) ? INT64_MIN : (int64_t)INT32_MIN;
			if (d != min_d && (d >= 2 || d <= -2)) {
				uint64_t ad = d < 0 ? (uint64_t)(0ULL - (uint64_t)d) : (uint64_t)d;
				Ref rx = i.arg[0];
				int need_fix_x = (rtype(rx) == RCon || rslot(rx, fn) != -1);
				if (need_fix_x)
					rx = newtmp("div", k, fn);

				if ((ad & (ad - 1ULL)) == 0) {
					int sh = 0;
					while ((1ULL << sh) != ad)
						sh++;
					Ref q, t1, t2;
					if (i.op == Orem) {
						Ref prod = newtmp("div", k, fn);
						q = newtmp("div", k, fn);
						emit(Osub, k, i.to, rx, prod);
						emit(Oshl, k, prod, q, getcon(sh, fn));
					} else if (d < 0) {
						q = newtmp("div", k, fn);
						emit(Oneg, k, i.to, q, R);
					} else {
						q = i.to;
					}
					t2 = newtmp("div", k, fn);
					t1 = newtmp("div", k, fn);
					emit(Osar, k, q, t2, getcon(sh, fn));
					emit(Oadd, k, t2, rx, t1);
					if (sh == 1) {
						emit(Oshr, k, t1, rx, getcon(W - 1, fn));
					} else {
						Ref t0 = newtmp("div", k, fn);
						emit(Oshr, k, t1, t0, getcon(W - sh, fn));
						emit(Osar, k, t0, rx, getcon(W - 1, fn));
					}
				} else {
					MagicS mg = KWIDE(k) ? magic_s64(d) : magic_s32((int32_t)d);
					Ref q, q2, q1, q0, sgn, mreg;
					if (i.op == Orem) {
						Ref prod = newtmp("div", k, fn);
						q = newtmp("div", k, fn);
						emit(Osub, k, i.to, rx, prod);
						emit(Omul, k, prod, q, getcon(d, fn));
						fixarg(&curi->arg[1], k, curi, fn);
					} else {
						q = i.to;
					}
					q2 = newtmp("div", k, fn);
					sgn = newtmp("div", k, fn);
					emit(Oadd, k, q, q2, sgn);
					emit(Oshr, k, sgn, q2, getcon(W - 1, fn));
					if (mg.s > 0) {
						q1 = newtmp("div", k, fn);
						emit(Osar, k, q2, q1, getcon(mg.s, fn));
					} else {
						q1 = q2;
					}
					if (mg.add != 0) {
						q0 = newtmp("div", k, fn);
						emit(mg.add > 0 ? Oadd : Osub, k, q1, q0, rx);
					} else {
						q0 = q1;
					}
					mreg = newtmp("div", k, fn);
					emit(Ocopy, k, q0, TMP(RDX), R);
					emit(Ocopy, k, R, TMP(RAX), R);
					emit(Oximul, k, TMP(RDX), mreg, R);
					emit(Ocopy, k, TMP(RAX), rx, R);
					emit(Ocopy, k, mreg, getcon(mg.m, fn), R);
				}
				if (need_fix_x) {
					emit(Ocopy, k, rx, i.arg[0], R);
					fixarg(&curi->arg[0], k, curi, fn);
				}
				break;
			}
		}
		if (i.op == Odiv || i.op == Oudiv)
			r0 = TMP(RAX), r1 = TMP(RDX);
		else
			r0 = TMP(RDX), r1 = TMP(RAX);
		emit(Ocopy, k, i.to, r0, R);
		emit(Ocopy, k, R, r1, R);
		if (rtype(i.arg[1]) == RCon) {
			/* immediates not allowed for
			 * divisions in x86
			 */
			r0 = newtmp("isel", k, fn);
		} else
			r0 = i.arg[1];
		if (fn->tmp[r0.val].slot != -1)
			err("unlikely argument %%%s in %s",
				fn->tmp[r0.val].name, optab[i.op].name);
		if (i.op == Odiv || i.op == Orem) {
			emit(Oxidiv, k, R, r0, R);
			emit(Osign, k, TMP(RDX), TMP(RAX), R);
		} else {
			emit(Oxdiv, k, R, r0, R);
			emit(Ocopy, k, TMP(RDX), CON_Z, R);
		}
		emit(Ocopy, k, TMP(RAX), i.arg[0], R);
		fixarg(&curi->arg[0], k, curi, fn);
		if (rtype(i.arg[1]) == RCon)
			emit(Ocopy, k, r0, i.arg[1], R);
		break;
	case Oumulh:
	case Osmulh:
		if (rtype(i.arg[1]) == RCon) {
			/* the multiplication overwrites %rax anyway */
			r0 = i.arg[1];
			i.arg[1] = i.arg[0];
			i.arg[0] = r0;
		}
		emit(Ocopy, k, i.to, TMP(RDX), R);
		r0 = R;
		if (lowof && rtype(i.to) == RTmp && lowof[i.to.val])
			r0 = TMP(lowof[i.to.val]);
		emit(Ocopy, k, r0, TMP(RAX), R);
		r1 = r0 = i.arg[1];
		if (rtype(r1) == RCon || rslot(r1, fn) != -1)
			r0 = newtmp("isel", k, fn);
		emit(i.op == Oumulh ? Oxmul : Oximul, k, TMP(RDX), r0, R);
		emit(Ocopy, k, TMP(RAX), i.arg[0], R);
		fixarg(&curi->arg[0], k, curi, fn);
		if (!req(r0, r1)) {
			emit(Ocopy, k, r0, r1, R);
			fixarg(&curi->arg[0], k, curi, fn);
		}
		break;
	case Osar:
	case Oshr:
	case Oshl:
	case Orotl:
	case Orotr:
		r0 = i.arg[1];
		if (rtype(r0) == RCon)
			goto Emit;
		if (fn->tmp[r0.val].slot != -1)
			err("unlikely argument %%%s in %s",
				fn->tmp[r0.val].name, optab[i.op].name);
		if (ip && rtype(r0) == RTmp && !isreg(r0) && !req(i.arg[0], r0)) {
			Tmp *ta = &fn->tmp[r0.val];
			if (ta->nuse == 1 && ta->ndef == 1 && ta->bid == b->id && ta->slot == -1) {
				Ins *fi2 = ta->def;
				if (fi2 && fi2 >= b->ins && fi2 < ip
				&& fi2->op == Oand && (fi2->cls == Kw || fi2->cls == Kl)
				&& req(fi2->to, r0)) {
					Ref a0 = fi2->arg[0], a1 = fi2->arg[1], src = R, conref = R;
					if (rtype(a0) == RCon && rtype(a1) == RTmp)
						conref = a0, src = a1;
					else if (rtype(a1) == RCon && rtype(a0) == RTmp)
						conref = a1, src = a0;
					if (!req(src, R) && !isreg(src) && fn->tmp[src.val].slot == -1) {
						Con *c = &fn->con[conref.val];
						uint64_t want = (k == Kl) ? 63ULL : 31ULL;
						if (c->type == CBits && ((uint64_t)c->bits.i & want) == want) {
							*fi2 = (Ins){.op = Onop};
							chuse(r0, -1, fn);
							r0 = src;
						}
					}
				}
			}
		}
		i.arg[1] = TMP(RCX);
		emit(Ocopy, Kw, R, TMP(RCX), R);
		emiti(i);
		i1 = curi;
		emit(Ocopy, Kw, TMP(RCX), r0, R);
		fixarg(&i1->arg[0], argcls(&i, 0), i1, fn);
		break;
	case Ouwtof:
		r0 = newtmp("utof", Kl, fn);
		emit(Osltof, k, i.to, r0, R);
		emit(Oextuw, Kl, r0, i.arg[0], R);
		fixarg(&curi->arg[0], k, curi, fn);
		break;
	case Oultof:
		/* %mask =l and %arg.0, 1
		 * %isbig =l shr %arg.0, 63
		 * %divided =l shr %arg.0, %isbig
		 * %or =l or %mask, %divided
		 * %float =d sltof %or
		 * %cast =l cast %float
		 * %addend =l shl %isbig, 52
		 * %sum =l add %cast, %addend
		 * %result =d cast %sum
		 */
		r0 = newtmp("utof", k, fn);
		if (k == Ks)
			kc = Kw, sh = 23;
		else
			kc = Kl, sh = 52;
		for (j=0; j<4; j++)
			tmp[j] = newtmp("utof", Kl, fn);
		for (; j<7; j++)
			tmp[j] = newtmp("utof", kc, fn);
		emit(Ocast, k, i.to, tmp[6], R);
		emit(Oadd, kc, tmp[6], tmp[4], tmp[5]);
		emit(Oshl, kc, tmp[5], tmp[1], getcon(sh, fn));
		emit(Ocast, kc, tmp[4], r0, R);
		emit(Osltof, k, r0, tmp[3], R);
		emit(Oor, Kl, tmp[3], tmp[0], tmp[2]);
		emit(Oshr, Kl, tmp[2], i.arg[0], tmp[1]);
		sel(*curi++, b, 0, 0, fn);
		emit(Oshr, Kl, tmp[1], i.arg[0], getcon(63, fn));
		fixarg(&curi->arg[0], Kl, curi, fn);
		emit(Oand, Kl, tmp[0], i.arg[0], getcon(1, fn));
		fixarg(&curi->arg[0], Kl, curi, fn);
		break;
	case Ostoui:
		i.op = Ostosi;
		kc = Ks;
		tmp[4] = getcon(0xdf000000, fn);
		goto Oftoui;
	case Odtoui:
		i.op = Odtosi;
		kc = Kd;
		tmp[4] = getcon(0xc3e0000000000000, fn);
	Oftoui:
		if (k == Kw) {
			r0 = newtmp("ftou", Kl, fn);
			emit(Ocopy, Kw, i.to, r0, R);
			i.cls = Kl;
			i.to = r0;
			goto Emit;
		}
		/* %try0 =l {s,d}tosi %fp
		 * %mask =l sar %try0, 63
		 *
		 *    mask is all ones if the first
		 *    try was oob, all zeroes o.w.
		 *
		 * %fps ={s,d} sub %fp, (1<<63)
		 * %try1 =l {s,d}tosi %fps
		 *
		 * %tmp =l and %mask, %try1
		 * %res =l or %tmp, %try0
		 */
		r0 = newtmp("ftou", kc, fn);
		for (j=0; j<4; j++)
			tmp[j] = newtmp("ftou", Kl, fn);
		emit(Oor, Kl, i.to, tmp[0], tmp[3]);
		emit(Oand, Kl, tmp[3], tmp[2], tmp[1]);
		emit(i.op, Kl, tmp[2], r0, R);
		emit(Oadd, kc, r0, tmp[4], i.arg[0]);
		i1 = curi; /* fixarg() can change curi */
		fixarg(&i1->arg[0], kc, i1, fn);
		fixarg(&i1->arg[1], kc, i1, fn);
		emit(Osar, Kl, tmp[1], tmp[0], getcon(63, fn));
		emit(i.op, Kl, tmp[0], i.arg[0], R);
		fixarg(&curi->arg[0], Kl, curi, fn);
		break;
	case Onop:
		break;
	case Olzcnt: case Otzcnt: case Opopcnt:
	case Oxandn: case Oxblsr:
		if (rtype(i.arg[0]) != RCon)
			goto Emit;
		r0 = newtmp("isel", k, fn);
		r1 = i.arg[0];
		i.arg[0] = r0;
		emiti(i);
		emit(Ocopy, k, r0, r1, R);
		break;
	case Ostorev:
	case Ostored:
	case Ostores:
	case Ostorel:
	case Ostorew:
	case Ostorevw:
	case Ostoreh:
	case Ostorevh:
	case Ostoreb:
		if (rtype(i.arg[0]) == RCon) {
			if (i.op == Ostored)
				i.op = Ostorel;
			if (i.op == Ostores)
				i.op = Ostorew;
		}
		seladdr(&i.arg[1], tn, fn);
		goto Emit;
	case_Oload:
		seladdr(&i.arg[0], tn, fn);
		goto Emit;
	case Osub:
		if (KBASE(k) == 0 && rtype(i.arg[0]) == RTmp
		&& rtype(i.arg[1]) == RCon
		&& fn->con[i.arg[1].val].type == CBits
		&& fn->con[i.arg[1].val].bits.i != INT32_MIN) {
			/* an add can be a lea, and can overwrite the
			 * register of a constant that takes one */
			i.op = Oadd;
			v = -(uint64_t)fn->con[i.arg[1].val].bits.i;
			i.arg[1] = getcon(k == Kw ? (int32_t)v : v, fn);
			if (selsum(&i, b, fn))
				break;
		} else if (selcarry(&i, b, ip, fn))
			break;
		goto Emit;
	case Oadd:
		if (selcarry(&i, b, ip, fn) || selsum(&i, b, fn))
			break;
		goto Emit;
	case Omul:
		if (selmul(&i, fn))
			break;
		goto Emit;
	case Odbgloc:
	case Ocall:
	case Osalloc:
	case Ocopy:
	case Oneg:
	case Obswap:
	case Oand:
	case Oor:
	case Oxor:
	case Oxtest: case Oxsub:
	case Ostosi:
	case Odtosi:
	case Oswtof:
	case Osltof:
	case Oexts:
	case Otruncd:
	case Ocast:
	case Osqrt: case Ofloor: case Oceil: case Oftrunc: case Orint:
	case Otruncl: case Oaddr:
	case_Oxsel:
	case_Oext:
Emit:
		emiti(i);
		i1 = curi; /* fixarg() can change curi */
		fixarg(&i1->arg[0], argcls(&i, 0), i1, fn);
		fixarg(&i1->arg[1], argcls(&i, 1), i1, fn);
		break;
	case Oatload8: case Oatload16: case Oatload32: case Oatload64:
		/* no load passes another, nor an exchange */
		i.op = i.op == Oatload8 ? Oloadub : i.op == Oatload16 ? Oloaduh
			: i.op == Oatload32 && k == Kl ? Oloaduw : Oload;
		goto case_Oload;
	case Oalloc4:
	case Oalloc8:
	case Oalloc16:
		salloc(i.to, i.arg[0], fn);
		break;
	default:
		if (amd64_vec[i.op].form) {
			/* the scalars go in registers; amd64_emitvec()
			 * takes the vector constants */
			for (j=0; j<2; j++) {
				tmp[j] = R;
				k = argcls(&i, j);
				if (rtype(i.arg[j]) == RCon
				&& fn->con[i.arg[j].val].type != CVec && k != Kv
				&& amd64_vec[i.op].form != VShift) {
					tmp[j] = i.arg[j];
					i.arg[j] = newtmp("isel", k, fn);
				}
			}
			emiti(i);
			i1 = curi;
			for (j=0; j<2; j++)
				if (!req(tmp[j], R)) {
					emit(Ocopy, argcls(&i, j), i.arg[j], tmp[j], R);
					fixarg(&curi->arg[0], argcls(&i, j), curi, fn);
				} else if (amd64_vec[i.op].form != VShift || j == 0)
					fixarg(&i1->arg[j], argcls(&i, j), i1, fn);
			break;
		}
		if (isatom(i.op)) {
			selatom(0, i, tn, fn);
			break;
		}
		if (isext(i.op))
			goto case_Oext;
		if (isxsel(i.op))
			goto case_Oxsel;
		if (isload(i.op) || isvload(i.op))
			goto case_Oload;
		if (iscmp(i.op, &kc, &x)) {
			switch (x) {
			case NCmpI+Cfeq:
				/* zf is set when operands are
				 * unordered, so we may have to
				 * check pf
				 */
				r0 = newtmp("isel", Kw, fn);
				r1 = newtmp("isel", Kw, fn);
				emit(Oand, Kw, i.to, r0, r1);
				emit(Oflagfo, k, r1, R, R);
				i.to = r0;
				break;
			case NCmpI+Cfne:
				r0 = newtmp("isel", Kw, fn);
				r1 = newtmp("isel", Kw, fn);
				emit(Oor, Kw, i.to, r0, r1);
				emit(Oflagfuo, k, r1, R, R);
				i.to = r0;
				break;
			}
			swap = cmpswap(i.arg, x);
			if (swap)
				x = cmpop(x);
			emit(Oflag+x, k, i.to, R, R);
			if (!ip || !selandtest(b, ip, i.arg, kc, x, fn))
				selcmp(i.arg, kc, swap, fn);
			break;
		}
		die("unknown instruction %s", optab[i.op].name);
	}

	while (i0>curi && --i0) {
		assert(rslot(i0->arg[0], fn) == -1);
		assert(rslot(i0->arg[1], fn) == -1);
	}
}

/* The instruction before i whose flags say if the word r is zero. Those of
 * an operation on longs say it of all 64 bits, and r may be the low half. */
static Ins *
flagi(Ins *i0, Ins *i, Ref r)
{
	int k, c;

	while (i>i0) {
		i--;
		if (amd64_op[i->op].zflag)
			return req(i->to, r) && (i->cls != Kl
				|| iscmp(i->op, &k, &c)) ? i : 0;
		if (amd64_op[i->op].lflag)
			continue;
		return 0;
	}
	return 0;
}

static Ins*
selsel(Fn *fn, Blk *b, Ins *i, AddrNums *tn)
{
	Ref r, cr[2];
	int c, k, swap, gencmp, gencpy;
	Ins *isel0, *isel1, *fi, *cmpfi;
	Tmp *t;

	assert(i->op == Osel1);
	for (isel0=i; b->ins<isel0; isel0--) {
		if (isel0->op == Osel0)
			break;
		assert(isel0->op == Osel1);
	}
	assert(isel0->op == Osel0);
	r = isel0->arg[0];
	assert(rtype(r) == RTmp);
	t = &fn->tmp[r.val];
	fi = flagi(b->ins, isel0, r);
	cmpfi = 0;
	cr[0] = cr[1] = R;
	gencmp = gencpy = swap = 0;
	k = Kw;
	c = Cine;
	if (!fi) {
		gencmp = 1;
		cr[0] = r;
		cr[1] = CON_Z;
	}
	else if (iscmp(fi->op, &k, &c)) {
		if (c == NCmpI+Cfeq
		|| c == NCmpI+Cfne) {
			/* these are selected as 'and'
			 * or 'or', so we check their
			 * result with Cine
			 */
			c = Cine;
			goto Other;
		}
		swap = cmpswap(fi->arg, c);
		if (swap)
			c = cmpop(c);
		if (t->nuse == 1) {
			gencmp = 1;
			cmpfi = fi;
			cr[0] = fi->arg[0];
			cr[1] = fi->arg[1];
			*fi = (Ins){.op = Onop};
		}
	}
	else if (fi->op == Oand && t->nuse == 1
	     && (rtype(fi->arg[0]) == RTmp ||
	         rtype(fi->arg[1]) == RTmp)) {
		fi->op = Oxtest;
		fi->to = R;
		if (rtype(fi->arg[1]) == RCon) {
			r = fi->arg[1];
			fi->arg[1] = fi->arg[0];
			fi->arg[0] = r;
		}
	}
	else {
	Other:
		/* since flags are not tracked in liveness,
		 * the result of the flag-setting instruction
		 * has to be marked as live (other uses may
		 * become dead later during isel)
		 */
		gencpy = 1;
	}
	/* generate conditional moves */
	for (isel1=i; isel0<isel1; --isel1) {
		isel1->op = Oxsel+c;
		sel(*isel1, b, 0, tn, fn);
	}
	assert(!gencmp || !gencpy);
	if (gencmp) {
		if (!cmpfi || !selandtest(b, cmpfi, cr, k, c, fn))
			selcmp(cr, k, swap, fn);
	}
	if (gencpy)
		emit(Ocopy, Kw, R, r, R);
	*isel0 = (Ins){.op = Onop};
	return isel0;
}

/* jtguard() has compared the index: the target is the table's address and
 * its entry there. */
static void
seljtbl(Blk *b, Fn *fn)
{
	Ref idx, tbl, off, to;
	Con c;

	b->jt = fn->njt++;
	idx = newtmp("jt", Kl, fn);
	tbl = newtmp("jt", Kl, fn);
	off = newtmp("jt", Kl, fn);
	to = newtmp("jt", Kl, fn);
	vgrow(&fn->mem, ++fn->nmem);
	fn->mem[fn->nmem-1] = (Addr){.base = tbl, .index = idx, .scale = 4};
	emit(Oadd, Kl, to, off, tbl);
	emit(Oloadsw, Kl, off, MEM(fn->nmem-1), R);
	c = (Con){.type = CAddr, .sym = {.type = SJtbl, .id = b->jt}};
	emit(Ocopy, Kl, tbl, newcon(&c, fn), R);
	emit(Oextuw, Kl, idx, b->jmp.arg, R);
	fixarg(&curi->arg[0], Kw, curi, fn);
	b->jmp.arg = to;
}

static void
seljmp(Blk *b, Fn *fn)
{
	Ref r;
	int c, k, swap;
	Ins *fi;
	Tmp *t;

	if (b->jmp.type == Jret0
	|| b->jmp.type == Jjmp
	|| b->jmp.type == Jtail
	|| b->jmp.type == Jhlt)
		return;
	if (b->jmp.type == Jjtbl) {
		seljtbl(b, fn);
		return;
	}
	assert(b->jmp.type == Jjnz);
	r = b->jmp.arg;
	t = &fn->tmp[r.val];
	b->jmp.arg = R;
	assert(rtype(r) == RTmp);
	if (b->s1 == b->s2) {
		chuse(r, -1, fn);
		b->jmp.type = Jjmp;
		b->s2 = 0;
		return;
	}
	fi = flagi(b->ins, &b->ins[b->nins], r);
	if (!fi) {
		selcmp((Ref[2]){r, CON_Z}, Kw, 0, fn);
		b->jmp.type = Jjf + Cine;
	}
	else if (iscmp(fi->op, &k, &c)
	     && c != NCmpI+Cfeq /* see sel(), selsel() */
	     && c != NCmpI+Cfne) {
		swap = cmpswap(fi->arg, c);
		if (swap)
			c = cmpop(c);
		if (t->nuse == 1) {
			if (!selandtest(b, fi, fi->arg, k, c, fn))
				selcmp(fi->arg, k, swap, fn);
			*fi = (Ins){.op = Onop};
		}
		b->jmp.type = Jjf + c;
	}
	else if (fi->op == Oand && t->nuse == 1
	     && (rtype(fi->arg[0]) == RTmp ||
	         rtype(fi->arg[1]) == RTmp)) {
		fi->op = Oxtest;
		fi->to = R;
		b->jmp.type = Jjf + Cine;
		if (rtype(fi->arg[1]) == RCon) {
			r = fi->arg[1];
			fi->arg[1] = fi->arg[0];
			fi->arg[0] = r;
		}
	}
	else {
		/* since flags are not tracked in liveness,
		 * the result of the flag-setting instruction
		 * has to be marked as live (other uses may
		 * become dead later during isel)
		 */
		emit(Ocopy, Kw, R, r, R);
		b->jmp.type = Jjf + Cine;
	}
}

enum {
	Pob,
	Pbis,
	Pois,
	Pobis,
	Pbi1,
	Pobi1,
};

/* mgen generated code
 *
 * (with-vars (o b i s)
 *   (patterns
 *     (ob   (add (con o) (tmp b)))
 *     (bis  (add (tmp b) (mul (tmp i) (con s 1 2 4 8))))
 *     (ois  (add (con o) (mul (tmp i) (con s 1 2 4 8))))
 *     (obis (add (con o) (tmp b) (mul (tmp i) (con s 1 2 4 8))))
 *     (bi1  (add (tmp b) (tmp i)))
 *     (obi1 (add (con o) (tmp b) (tmp i)))
 * ))
 */

static int
opn(int op, int l, int r)
{
	static uchar Oaddtbl[91] = {
		2,
		2,2,
		4,4,5,
		6,6,8,8,
		4,4,9,10,9,
		7,7,5,8,9,5,
		4,4,12,10,12,12,12,
		4,4,9,10,9,9,12,9,
		11,11,5,8,9,5,12,9,5,
		7,7,5,8,9,5,12,9,5,5,
		11,11,5,8,9,5,12,9,5,5,5,
		4,4,9,10,9,9,12,9,9,9,9,9,
		7,7,5,8,9,5,12,9,5,5,5,9,5,
	};
	int t;

	if (l < r)
		t = l, l = r, r = t;
	switch (op) {
	case Omul:
		if (2 <= l)
		if (r == 0) {
			return 3;
		}
		return 2;
	case Oadd:
		return Oaddtbl[(l + l*l)/2 + r];
	default:
		return 2;
	}
}

/* Every write to the numbering table first enters here.  Nonzero
 * states distinguish touched slots; state 2 is the default temporary.
 * opn() never returns 0, so a slot is recorded at most once per block
 * and touched[] needs one entry per temporary. */
static Num *
touch(AddrNums *tn, int t)
{
	Num *v = &tn->v[t];

	if (!v->n) {
		tn->touched[tn->count++] = t;
		v->n = 2;
	}
	return v;
}

static int
refn(Ref r, AddrNums *tn, Con *con)
{
	int64_t n;

	switch (rtype(r)) {
	case RTmp:
		return touch(tn, r.val)->n;
	case RCon:
		if (con[r.val].type != CBits)
			return 1;
		n = con[r.val].bits.i;
		if (n == 8 || n == 4 || n == 2 || n == 1)
			return 0;
		return 1;
	default:
		return INT_MIN;
	}
}

static bits match[13] = {
	[4] = BIT(Pob),
	[5] = BIT(Pbi1),
	[6] = BIT(Pob) | BIT(Pois),
	[7] = BIT(Pob) | BIT(Pobi1),
	[8] = BIT(Pbi1) | BIT(Pbis),
	[9] = BIT(Pbi1) | BIT(Pobi1),
	[10] = BIT(Pbi1) | BIT(Pbis) | BIT(Pobi1) | BIT(Pobis),
	[11] = BIT(Pob) | BIT(Pobi1) | BIT(Pobis),
	[12] = BIT(Pbi1) | BIT(Pobi1) | BIT(Pobis),
};

static uchar m_Pbi1[] = {
	1,3,1,3,2,0
};
static uchar m_Pbis[] = {
	5,1,8,5,27,1,5,1,2,5,13,3,1,1,3,3,3,2,0,1,
	3,3,3,2,3,1,0,1,29
};
static uchar m_Pob[] = {
	1,3,0,3,1,0
};
static uchar m_Pobi1[] = {
	5,3,9,9,10,33,12,35,45,1,5,3,11,9,7,9,4,9,
	17,1,3,0,3,1,3,2,0,3,1,1,3,0,34,1,37,1,5,2,
	5,7,2,7,8,37,29,1,3,0,1,32
};
static uchar m_Pobis[] = {
	5,2,10,7,11,19,49,1,1,3,3,3,2,1,3,0,3,1,0,
	1,3,0,5,1,8,5,25,1,5,1,2,5,13,3,1,1,3,3,3,
	2,0,1,3,3,3,2,26,1,51,1,5,1,6,5,9,1,3,0,51,
	3,1,1,3,0,45
};
static uchar m_Pois[] = {
	1,3,0,1,3,3,3,2,0
};

static uchar *matcher[] = {
	[Pbi1] = m_Pbi1,
	[Pbis] = m_Pbis,
	[Pob] = m_Pob,
	[Pobi1] = m_Pobi1,
	[Pobis] = m_Pobis,
	[Pois] = m_Pois,
};

/* end of generated code */

static void
anumber(AddrNums *tn, Blk *b, Fn *fn)
{
	Ins *i;
	Num *n;
	int64_t v;
	int op;

	for (i=b->ins; i<&b->ins[b->nins]; i++) {
		if (rtype(i->to) != RTmp)
			continue;
		n = touch(tn, i->to.val);
		if (i->cls == Kw)
			/* its sum wraps at 32 bits, and that of an
			 * address does not: see selsum() */
			continue;
		n->l = i->arg[0];
		n->r = i->arg[1];
		op = i->op;
		if (op == Oshl && i->cls == Kl)
		if (isconbits(fn, n->r, &v) && v >= 1 && v <= 3) {
			/* a scaled index */
			op = Omul;
			n->r = getcon(1 << v, fn);
		}
		n->nl = refn(n->l, tn, fn->con);
		n->nr = refn(n->r, tn, fn->con);
		n->n = opn(op, n->nl, n->nr);
	}
}

static int
addcon_disp32(Con *c0, const Con *c1, int m)
{
	int64_t base, prod, sum;

	if (m != 1 && c1->type == CAddr)
		return 0;
	if (c0->type != CUndef && c0->type == CAddr && c1->type == CAddr)
		return 0;
	if (m < 1 || m > 8)
		return 0;
	if (c1->bits.i < -(INT64_C(1) << 33) || c1->bits.i > (INT64_C(1) << 33))
		return 0;
	base = (c0->type == CUndef) ? 0 : c0->bits.i;
	if (base < INT32_MIN || base > INT32_MAX)
		return 0;
	prod = c1->bits.i * (int64_t)m;
	sum = base + prod;
	if (sum < INT32_MIN || sum > INT32_MAX)
		return 0;
	if (c0->type == CUndef) {
		*c0 = *c1;
		c0->bits.i = sum;
	} else {
		if (c1->type == CAddr) {
			c0->type = CAddr;
			c0->sym = c1->sym;
		}
		c0->bits.i = sum;
	}
	return 1;
}

static THREAD uint64_t isel_total_nins;

static int
slot_disp32_ok(const Con *off, int s, const Fn *fn)
{
	uint64_t max_slot_final, max_frame, arg_extra;
	int64_t v;

	if (s < -(1 << 28) || s >= (1 << 28))
		return 0;
	v = (off->type == CUndef) ? 0 : off->bits.i;
	if (v < INT32_MIN || v > INT32_MAX)
		return 0;
	if (isel_total_nins > (UINT64_C(1) << 28) || (uint64_t)fn->ntmp > (UINT64_C(1) << 28))
		return 0;
	max_slot_final = (uint64_t)(fn->slot > 0 ? fn->slot : 0)
		+ 2ULL * ((uint64_t)fn->ntmp + 16ULL * isel_total_nins) + 8ULL;
	arg_extra = (s < 0) ? 4ULL * (uint64_t)(-(int64_t)s) : 0ULL;
	if (max_slot_final > (uint64_t)INT32_MAX / 4ULL)
		return 0;
	max_frame = 176ULL + 128ULL + 4ULL * max_slot_final + arg_extra;
	if (max_frame > (uint64_t)INT32_MAX)
		return 0;
	return v + (int64_t)max_frame <= INT32_MAX && v - (int64_t)max_frame >= INT32_MIN;
}

static Ref
adisp(Con *c, AddrNums *tn, Ref r, Fn *fn, int s)
{
	Ref v[2];
	int n;

	while (!req(r, R)) {
		assert(rtype(r) == RTmp);
		n = refn(r, tn, fn->con);
		if (!(match[n] & BIT(Pob)))
			break;
		runmatch(matcher[Pob], tn->v, r, v);
		assert(rtype(v[0]) == RCon);
		if (!addcon_disp32(c, &fn->con[v[0].val], s))
			break;
		r = v[1];
	}
	return r;
}

static int
amatch(Addr *a, AddrNums *tn, Ref r, Fn *fn)
{
	static int pat[] = {Pobis, Pobi1, Pbis, Pois, Pbi1, -1};
	Ref ro, rb, ri, rs, v[4];
	Con *c, co;
	int s, n, *p;

	if (rtype(r) != RTmp)
		return 0;

	n = refn(r, tn, fn->con);
	memset(v, 0, sizeof v);
	for (p=pat; *p>=0; p++)
		if (match[n] & BIT(*p)) {
			runmatch(matcher[*p], tn->v, r, v);
			break;
		}
	if (*p < 0)
		v[1] = r;

	memset(&co, 0, sizeof co);
	ro = v[0];
	rb = adisp(&co, tn, v[1], fn, 1);
	ri = v[2];
	rs = v[3];
	s = 1;

	if (*p < 0 && co.type != CUndef)
	if (amatch(a, tn, rb, fn)) {
		if (!addcon_disp32(&a->offset, &co, 1))
			return 0;
		if (rtype(a->base) == RSlot && !slot_disp32_ok(&a->offset, rsval(a->base), fn))
			return 0;
		return 1;
	}
	if (!req(ro, R)) {
		assert(rtype(ro) == RCon);
		c = &fn->con[ro.val];
		if (!addcon_disp32(&co, c, 1))
			return 0;
	}
	if (!req(rs, R)) {
		assert(rtype(rs) == RCon);
		c = &fn->con[rs.val];
		assert(c->type == CBits);
		s = c->bits.i;
	}
	ri = adisp(&co, tn, ri, fn, s);
	*a = (Addr){co, rb, ri, s};

	if (rtype(ri) == RTmp)
	if (fn->tmp[ri.val].slot != -1) {
		if (a->scale != 1
		|| fn->tmp[rb.val].slot != -1)
			return 0;
		a->base = ri;
		a->index = rb;
	}
	if (!req(a->base, R)) {
		assert(rtype(a->base) == RTmp);
		s = fn->tmp[a->base.val].slot;
		if (s != -1) {
			if (!slot_disp32_ok(&a->offset, s, fn))
				return 0;
			a->base = SLOT(s);
		}
	}
	return 1;
}

/* instruction selection
 * requires use counts (as given by parsing)
 */
typedef struct {
	Ins *shift;
	uint defs, uses, owner;
	int rewritten;
} IndexInfo;

static void
indexuse(Ref r, Fn *fn, IndexInfo *info)
{
	if (rtype(r) == RTmp)
		info[r.val].uses++;
	else if (rtype(r) == RMem) {
		Addr *a = &fn->mem[r.val];
		if (rtype(a->base) == RTmp)
			info[a->base.val].uses++;
		if (rtype(a->index) == RTmp)
			info[a->index.val].uses++;
	}
}

/* After local address matching, a scaled temporary may still be carried
 * over a block edge only to serve as a scale-one SIB operand. Keep the
 * unscaled SSA value live instead, with no arithmetic at the use. */
static void
rematindex(Fn *fn)
{
	IndexInfo *info;
	int has_cand_mem = 0, has_shl = 0, any_rewritten = 0;

	for (int m=0; m<fn->nmem; m++) {
		Addr *a = &fn->mem[m];
		if (a->scale == 1 && rtype(a->base) == RTmp && rtype(a->index) == RTmp
		&& a->base.val >= Tmp0 && a->index.val >= Tmp0) {
			has_cand_mem = 1;
			break;
		}
	}
	if (!has_cand_mem)
		return;
	for (Blk *b=fn->start; b && !has_shl; b=b->link) {
		for (uint n=0; n<b->nins; n++) {
			Ins *i = b->ins+n;
			if (i->op == Oshl && i->cls == Kl
			&& rtype(i->to) == RTmp && i->to.val >= Tmp0
			&& rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0
			&& rtype(i->arg[1]) == RCon) {
				Con *c = &fn->con[i->arg[1].val];
				if (c->type == CBits && c->bits.i >= 1 && c->bits.i <= 3) {
					has_shl = 1;
					break;
				}
			}
		}
	}
	if (!has_shl)
		return;
	info = alloc(fn->ntmp * sizeof info[0]);
	for (Blk *b=fn->start; b; b=b->link) {
		for (Phi *p=b->phi; p; p=p->link)
			info[p->to.val].defs++;
		for (uint n=0; n<b->nins; n++) {
			Ins *i = b->ins+n;
			if (rtype(i->to) != RTmp || i->to.val < Tmp0)
				continue;
			IndexInfo *t = &info[i->to.val];
			t->defs++;
			if (i->op == Oshl && i->cls == Kl && rtype(i->arg[0]) == RTmp
			&& i->arg[0].val >= Tmp0 && rtype(i->arg[1]) == RCon) {
				Con *c = &fn->con[i->arg[1].val];
				if (c->type == CBits && c->bits.i >= 1 && c->bits.i <= 3) {
					t->shift = i;
					t->owner = b->id;
				}
			}
		}
	}
	for (Blk *b=fn->start; b; b=b->link) {
		for (uint n=0; n<b->nins; n++)
		for (int k=0; k<2; k++) {
			Ref r = b->ins[n].arg[k];
			if (rtype(r) != RMem)
				continue;
			Addr *a = &fn->mem[r.val];
			if (a->scale != 1 || rtype(a->base) != RTmp || rtype(a->index) != RTmp
			|| a->base.val < Tmp0 || a->index.val < Tmp0)
				continue;
			for (int swap=0; swap<2; swap++) {
				Ref scaled = swap ? a->base : a->index;
				IndexInfo *t = info+scaled.val;
				if (!t->shift || t->owner == b->id || t->defs != 1)
					continue;
				Ref src = t->shift->arg[0];
				if (info[src.val].defs != 1 || fn->tmp[src.val].slot != -1)
					continue;
				if (swap)
					a->base = a->index;
				a->index = src;
				a->scale = 1 << fn->con[t->shift->arg[1].val].bits.i;
				t->rewritten = 1;
				any_rewritten = 1;
				break;
			}
		}
	}
	if (!any_rewritten)
		return;
	for (Blk *b=fn->start; b; b=b->link) {
		for (Phi *p=b->phi; p; p=p->link)
			for (uint j=0; j<p->narg; j++)
				indexuse(p->arg[j], fn, info);
		indexuse(b->jmp.arg, fn, info);
		for (uint j=0; j<b->nins; j++) {
			indexuse(b->ins[j].arg[0], fn, info);
			indexuse(b->ins[j].arg[1], fn, info);
		}
	}
	for (int t=Tmp0; t<fn->ntmp; t++)
		if (info[t].rewritten && info[t].uses == 0)
			*info[t].shift = (Ins){.op=Onop};
}

/* Count uses in the selected IR, including address components and edges. */
static void
countselected(Ref r, Fn *fn, uint *uses)
{
	if (rtype(r) == RTmp)
		uses[r.val]++;
	else if (rtype(r) == RMem) {
		Addr *a = &fn->mem[r.val];
		if (rtype(a->base) == RTmp)
			uses[a->base.val]++;
		if (rtype(a->index) == RTmp)
			uses[a->index.val]++;
	}
}

/* The side of i on which it can read its operand in memory: 0, 1, 2 for either,
 * or -1.  The other one is a register then, or a constant that is compared with
 * memory on the left.  A subtraction and a division have the memory on the
 * right, and so does what commutes, once the operands are exchanged. */
static int
memside(Ins *i)
{
	switch (i->op) {
	case Oxcmp:
		return KBASE(i->cls) == 0 ? 2 : -1;
	case Oand:
	case Oor:
	case Oxor:
		return KBASE(i->cls) == 0 ? 2 : -1;
	case Oadd:
	case Omul:
		return i->cls == Kv ? -1 : 2;
	case Osub:
	case Odiv:
		return KBASE(i->cls) == 1 && i->cls != Kv ? 1 : -1;
	}
	return -1;
}

/* A load of the same class that i alone uses becomes its operand, as LLVM folds
 * loads, if nothing between the two in their block can change memory.
 *
 *  - Under XMM pressure spill may still leave the left operand of a scalar FP
 *    Osub in a slot (amd64_op[Osub].nmem == 2); the two-address emitters copy it
 *    into the register destination first, so no instruction gets two memory
 *    operands. Odiv (nmem == 0) always reloads it.
 *  - It computes IEEE-754 `a - [m]` / `a / [m]` exactly as a direct subs[sd] /
 *    divs[sd] (and C) does, bit for bit. When the unfolded allocation put the
 *    load temporary in the result register (req(to, arg[1])), emit lowered the
 *    sub as `neg; add`, which can flip the sign of a NaN result and, when both
 *    operands are NaN, swap which NaN payload is selected; the folded memory
 *    form has no arg[1] register and matches direct subs[sd]. IEEE-754 does not
 *    specify NaN sign or payload selection, nor which of an exchanged addition's
 *    or multiplication's.
 *
 * A comparison reads no indexed address: Intel's cores split the two again
 * when they are issued, which takes longer than a load and a comparison.
 *
 * O(I + P).  Lean: tests/lean/proofs/QbeAmd64FpRhsLoadFold.lean. */
static void
foldoperandloads(Fn *fn)
{
	Blk *b, *c;
	Phi *p;
	Ins *i, *ld;
	Ref m, other;
	uint *uses, *at, j, k, n, from, best;
	int side;

	uses = 0;
	/* 1 more than where its block loads a temporary */
	at = alloc(fn->ntmp * sizeof at[0]);
	for (b=fn->start; b; b=b->link) {
		from = 0; /* behind what changed memory last */
		for (j=0; j<b->nins; j++) {
			i = &b->ins[j];
			if ((i->op == Oload || (i->cls == Kw
			&& (i->op == Oloadsw || i->op == Oloaduw)))
			&& rtype(i->to) == RTmp) {
				at[i->to.val] = j+1;
				continue;
			}
			if (optab[i->op].pinned && !isload(i->op))
				from = j;
			side = memside(i);
			if (side == -1)
				continue;
			best = 0;
			for (n=0; n<2; n++) {
				m = i->arg[n];
				other = i->arg[1-n];
				if ((side != 2 && side != (int)n)
				|| rtype(m) != RTmp || m.val < Tmp0 || req(m, other)
				|| (rtype(other) != RTmp
				    && (i->op != Oxcmp || n == 0 || rtype(other) != RCon)))
					continue;
				k = at[m.val];
				if (k <= from || k > j || !req(b->ins[k-1].to, m)
				|| b->ins[k-1].cls != i->cls)
					continue;
				if (k > best)
					best = k;
			}
			if (!best)
				continue;
			ld = &b->ins[best-1];
			m = ld->arg[0];
			if (rtype(m) == RMem) {
				Addr *a = &fn->mem[m.val];
				if ((isreg(a->base) && !(BIT(a->base.val) & T.rglob))
				|| (isreg(a->index) && !(BIT(a->index.val) & T.rglob)))
					continue;
				if (i->op == Oxcmp && !req(a->index, R))
					continue;
			} else if (rtype(m) != RTmp
			|| (isreg(m) && !(BIT(m.val) & T.rglob)))
				continue;
			if (!uses) {
				uses = alloc(fn->ntmp * sizeof uses[0]);
				for (c=fn->start; c; c=c->link) {
					for (p=c->phi; p; p=p->link)
						for (n=0; n<p->narg; n++)
							countselected(p->arg[n], fn, uses);
					countselected(c->jmp.arg, fn, uses);
					for (n=0; n<c->nins; n++) {
						countselected(c->ins[n].arg[0], fn, uses);
						countselected(c->ins[n].arg[1], fn, uses);
					}
				}
			}
			if (uses[ld->to.val] != 1)
				continue;
			if (rtype(m) == RTmp) {
				vgrow(&fn->mem, ++fn->nmem);
				fn->mem[fn->nmem-1] = (Addr){.base = m, .scale = 1};
				m = MEM(fn->nmem-1);
			}
			n = req(i->arg[1], ld->to);
			if (!n && i->op != Oxcmp) {
				i->arg[0] = i->arg[1];
				n = 1;
			}
			i->arg[n] = m;
			*ld = (Ins){.op = Onop};
		}
	}
}

/* For a private xor/or reduction, carry the unshifted bits through
 * the loop. The old accumulator at every step is seed op (raw >> k).
 * Both entry edges use zero for raw, so skipping the loop also returns
 * seed. On amd64 this saves a shift and often a copy per iteration.
 * See QbeAmd64ShiftReduction.lean for the fold invariant. */
static void
shiftreduction(Fn *fn, Blk *b, Blk *exit, Phi *p)
{
	Tmp *t;
	Use *u;
	Phi *q;
	Ins *op, *shr;
	Ref seed, next, v, k, result, shifted;
	uint back, from, side;
	int cls = p->cls;

	if (KBASE(cls) || p->narg != 2 || isreg(p->to)
	|| fn->tmp[p->to.val].ndef != 1 || fn->tmp[p->to.val].nuse != 1)
		return;
	back = phiargn(p, b);
	if (back >= 2 || p->blk[!back] == exit)
		return;
	seed = p->arg[!back];
	next = p->arg[back];
	if (rtype(next) != RTmp || isreg(next)
	|| !((rtype(seed) == RTmp && !isreg(seed))
	|| (rtype(seed) == RCon && fn->con[seed.val].type == CBits)))
		return;
	/* Only the back edge and the exit may observe the update. */
	t = &fn->tmp[next.val];
	op = t->def;
	if (!op || t->bid != b->id || t->ndef != 1 || t->nuse != 2
	|| (op->op != Oxor && op->op != Oor) || op->cls != cls)
		return;
	u = &t->use[t->use[0].bid == b->id];
	if (u->type != UPhi || u->bid != exit->id)
		return;
	q = u->u.phi;
	if (q->cls != cls || q->narg != 2 || isreg(q->to)
	|| fn->tmp[q->to.val].ndef != 1)
		return;
	from = phiargn(q, b);
	if (from >= 2 || !req(q->arg[from], next)
	|| q->blk[!from] != p->blk[!back] || !req(q->arg[!from], seed))
		return;
	side = req(op->arg[0], p->to);
	v = op->arg[side];
	if (!req(op->arg[!side], p->to) || rtype(v) != RTmp || isreg(v))
		return;
	t = &fn->tmp[v.val];
	shr = t->def;
	if (!shr || t->bid != b->id || t->ndef != 1 || t->nuse != 1
	|| shr->op != Oshr || shr->cls != cls
	|| rtype(shr->arg[0]) != RTmp || isreg(shr->arg[0]))
		return;
	k = shr->arg[1];
	if (rtype(k) != RCon || fn->con[k.val].type != CBits
	|| fn->con[k.val].bits.i <= 0 || fn->con[k.val].bits.i >= (cls == Kw ? 32 : 64))
		return;

	/* Reuse the dead shift's name for the raw result phi. Emit
	 * backwards, as in sel(), leaving uses of the final value alone. */
	p->arg[!back] = q->arg[!from] = CON_Z;
	op->arg[side] = shr->arg[0];
	*shr = (Ins){.op = Onop};
	result = q->to;
	q->to = v;
	shifted = result;
	if (!is_zero_cbits(seed, cls, fn)) {
		shifted = newtmp("isel", cls, fn);
		emit(op->op, cls, result, shifted, seed);
	}
	emit(Oshr, cls, shifted, v, k);
}

static void
selectreductions(Fn *fn)
{
	Blk *b, *exit;
	Phi *p;
	uint n;
	int changed = 0;

	for (b=fn->start; b; b=b->link) {
		if (!b->phi || b->npred != 2 || b->jmp.type != Jjnz
		|| (b->s1 == b) == (b->s2 == b))
			continue;
		exit = b->s1 == b ? b->s2 : b->s1;
		if (!exit->phi || exit->npred != 2)
			continue;
		curi = &insb[NIns];
		for (p=b->phi; p; p=p->link)
			shiftreduction(fn, b, exit, p);
		n = &insb[NIns] - curi;
		if (n) {
			/* The two predecessors are b and its entry. The exit
			 * cannot itself be another self-loop. */
			vgrow(&exit->ins, exit->nins + n);
			icpy(exit->ins + n, exit->ins, exit->nins);
			icpy(exit->ins, curi, n);
			exit->nins += n;
			changed = 1;
		}
	}
	if (changed)
		filluse(fn);
}

void
amd64_isel(Fn *fn)
{
	static const Num znum;
	Blk *b, **sb;
	Ins *i;
	Phi *p;
	uint a;
	int n, al, maxa = 1;
	int64_t sz;
	AddrNums num;

	selectreductions(fn);

	/* assign slots to fast allocs */
	b = fn->start;
	fn->allocs = 0;
	fn->nalloc = 0;
	{
		int na = 0;
		for (al=Oalloc1, n=16; al>=Oalloc; al--, n/=2)
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (i->op == al) {
					if (rtype(i->arg[0]) != RCon)
						break;
					na++;
				}
		if (na > 0)
			fn->allocs = alloc((size_t)na * sizeof *fn->allocs);
	}
	/* specific to NAlign == 3 */ /* or change n=16 and sz /= 4 below */
	/* Largest alignment first: every size is rounded to its own
	 * alignment, so each slot offset stays a multiple of it (an
	 * alloc16 after an alloc4 used to land 4 bytes off). */
	for (al=Oalloc1, n=16; al>=Oalloc; al--, n/=2)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == al) {
				if (rtype(i->arg[0]) != RCon)
					break;
				sz = fn->con[i->arg[0].val].bits.i;
				if (sz < 0 || sz >= INT_MAX-15)
					err("invalid alloc size %"PRId64, sz);
				sz = (sz + n-1) & -n;
				sz /= 4;
				if (sz > INT_MAX - fn->slot)
					die("alloc too large");
				fn->tmp[i->to.val].slot = fn->slot;
				if (fn->allocs) {
					fn->allocs[fn->nalloc].slot = fn->slot;
					fn->allocs[fn->nalloc].sz = (int)sz;
					fn->allocs[fn->nalloc].align = n / 4;
					fn->nalloc++;
				}
				if (n / 4 > maxa)
					maxa = n / 4;
				fn->slot += sz;
				if (fn->salign < 2 + al - Oalloc)
					fn->salign = 2 + al - Oalloc;
				*i = (Ins){.op = Onop};
			}
	/* Frame bases are 16-byte aligned: keep the slot area a multiple
	 * of the largest alloc alignment so offsets from either end stay
	 * aligned (both 0 + 4*s and -4*(fn->slot - s)). */
	if (maxa > 1) {
		int rem = fn->slot & (maxa - 1);
		if (rem) {
			int pad = maxa - rem;
			if (pad > INT_MAX - fn->slot)
				die("alloc too large");
			fn->slot += pad;
		}
	}

	pairhalves(fn);
	placecarries(fn);

	/* process basic blocks */
	isel_total_nins = 0;
	for (b=fn->start; b; b=b->link) {
		isel_total_nins += b->nins;
		for (p=b->phi; p; p=p->link)
			isel_total_nins += p->narg;
	}
	n = fn->ntmp;
	num.v = alloc(n * sizeof num.v[0]);
	num.touched = alloc(n * sizeof num.touched[0]);
	num.count = 0;
	for (b=fn->start; b; b=b->link) {
		curi = &insb[NIns];
		for (sb=(Blk*[3]){b->s1, b->s2, 0}; *sb; sb++)
			for (p=(*sb)->phi; p; p=p->link) {
				for (a=0; p->blk[a] != b; a++)
					assert(a+1 < p->narg);
				fixarg(&p->arg[a], p->cls, 0, fn);
			}
		if (b->jmp.type == Jjtbl) {
			uint32_t jk, jp;
			for (jk = 0; jk < b->njtbl; jk++) {
				Blk *jt = b->jtbl[jk];
				if (jt == b->s1)
					continue;
				for (jp = 0; jp < jk; jp++)
					if (b->jtbl[jp] == jt)
						break;
				if (jp < jk)
					continue;
				for (p=jt->phi; p; p=p->link) {
					for (a=0; p->blk[a] != b; a++)
						assert(a+1 < p->narg);
					fixarg(&p->arg[a], p->cls, 0, fn);
				}
			}
		}
		while (num.count)
			num.v[num.touched[--num.count]] = znum;
		anumber(&num, b, fn);
		seljmp(b, fn);
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			--i;
			assert(i->op != Osel0);
			if (i->op == Osel1)
				i = selsel(fn, b, i, &num);
			else if (iscas(i->op)) {
				i--;
				assert(i->op == Oatnew);
				selatom(i, i[1], &num, fn);
			} else
				sel(*i, b, i, &num, fn);
		}
		idup(b, curi, &insb[NIns]-curi);
	}
	rematindex(fn);
	foldoperandloads(fn);

	if (debug['I']) {
		fprintf(stderr, "\n> After instruction selection:\n");
		printfn(fn, stderr);
	}
}

static int
innerfirst(const void *a, const void *b)
{
	const Blk *x = *(Blk *const *)a, *y = *(Blk *const *)b;

	if (x->loop != y->loop)
		return x->loop < y->loop ? 1 : -1;
	return x->id < y->id ? -1 : x->id > y->id;
}

void
amd64_hoist_consts(Fn *fn)
{
	Blk *b, *d, **order, **outer;
	Ins *i, ins;
	Con *c;
	uint *nhoist;
	uint k, n, j, pos;

	if (fn->nblk == 0)
		return;
	nhoist = alloc(fn->nblk * sizeof *nhoist);
	order = alloc(fn->nblk * sizeof *order);
	/* the nearest block that dominates b, or is b, in the fewest loops */
	outer = alloc(fn->nblk * sizeof *outer);
	for (n = 0; n < fn->nblk; n++) {
		b = fn->rpo[n];
		outer[n] = b;
		if (b->idom && outer[b->idom->id]->loop < b->loop)
			outer[n] = outer[b->idom->id];
	}
	n = 0;
	for (b = fn->start; b; b = b->link) {
		b->hascall = 0;
		for (k = 0; k < b->nins; k++) {
			if (b->ins[k].op == Ocall) {
				b->hascall = 1;
				break;
			}
		}
		if (b->loop > 1)
			order[n++] = b;
	}
	qsort(order, n, sizeof order[0], innerfirst);
	for (j = 0; j < n; j++) {
		b = order[j];
		if (b->hascall)
			continue;
		for (k = 0; k < b->nins; k++) {
			i = &b->ins[k];
			if (i->op != Ocopy || i->cls != Kl)
				continue;
			if (rtype(i->arg[0]) != RCon)
				continue;
			if (rtype(i->to) != RTmp || isreg(i->to))
				continue;
			if (fn->tmp[i->to.val].slot != -1 || fn->tmp[i->to.val].ndef != 1)
				continue;
			c = &fn->con[i->arg[0].val];
			if (c->type != CBits)
				continue;
			if (c->bits.i >= INT32_MIN && c->bits.i <= INT32_MAX)
				continue;

			d = outer[b->id];
			if (d == b || nhoist[d->id] >= 3)
				continue;

			ins = *i;
			pos = d->nins;
			while (pos > 0) {
				int op = d->ins[pos - 1].op;
				if (op == Oxcmp || op == Oxtest
						 || INRANGE(op, Oflag, Oflag1)
				 || isxsel(op))
					pos--;
				else
					break;
			}
			vgrow(&d->ins, d->nins + 1);
			if (pos < d->nins)
				memmove(&d->ins[pos + 1], &d->ins[pos],
					(d->nins - pos) * sizeof(Ins));
			d->ins[pos] = ins;
			d->nins++;
			nhoist[d->id]++;
			fn->tmp[ins.to.val].bid = d->id;
			fn->tmp[ins.to.val].def = &d->ins[pos];
			b->ins[k] = (Ins){.op = Onop};
		}
	}
	for (b = fn->start; b; b = b->link) {
		if (!nhoist[b->id])
			continue;
		for (k = 0; k < b->nins; k++) {
			Ref to = b->ins[k].to;
			if (rtype(to) == RTmp && !isreg(to) && fn->tmp[to.val].ndef == 1)
				fn->tmp[to.val].def = &b->ins[k];
		}
	}
}
