#include "all.h"

#define NOBID (-1u)

/* by temporary, the value that samenear() read again for it, or itself; or 0 */
static THREAD uint *sameof;
static THREAD uint nsameof;

static int
isdivwl(Ins *i)
{
	switch (i->op) {
	case Odiv:
	case Orem:
	case Oudiv:
	case Ourem:
		return KBASE(i->cls) == 0;
	default:
		return 0;
	}
}

int
pinned(Ins *i)
{
	return optab[i->op].pinned || isdivwl(i);
}

int
pinned_fn(Fn *fn, Ins *i)
{
	if (isload(i->op) && i->imm & LoadSame)
		return 0;
	if (optab[i->op].pinned)
		return 1;
	if (!isdivwl(i))
		return 0;
	if (rtype(i->arg[1]) == RCon && fn->con[i->arg[1].val].type == CBits) {
		int64_t d = KWIDE(i->cls) ? fn->con[i->arg[1].val].bits.i
			: (int64_t)(int32_t)fn->con[i->arg[1].val].bits.i;
		if (i->op == Oudiv || i->op == Ourem)
			return d == 0;
		return d == 0 || d == -1;
	}
	return 1;
}

/* pinned ins that can be eliminated if unused */
static int
canelim(Fn *fn, Ins *i)
{
	return isalloc(i->op)
	|| (isload(i->op) && (!fn->traps || i->imm & LoadFree))
	|| (!fn->traps && isdivwl(i));
}

/* instructions with an effect, or that cannot be dropped when unused */
static int
isroot(Fn *fn, Ins *i)
{
	if (i->op == Onop)
		return 0;
	if (rtype(i->to) != RTmp || i->to.val < Tmp0)
		return 1;
	return pinned_fn(fn, i) && !canelim(fn, i);
}

typedef struct {
	uint tid;
	uchar stage;
} EarlyFrame;

/* Is r a value that has a register until its only use: one that is made where
 * it stands, or is computed from such a one? */
static int
ends(Fn *fn, Ref r, uchar *held)
{
	return rtype(r) == RTmp && r.val >= Tmp0
		&& fn->tmp[r.val].nuse == 1 && held[r.val];
}

/* Does i take two values that end with it, and give one?  Late, it keeps both
 * in registers until there, so it goes to where the second one is made.  This
 * is what a schedule for few registers does (Sethi and Ullman), and why LLVM's
 * MachineSink asks the register pressure before it sinks an instruction.  A
 * comparison stays at its jump, where the two are one instruction. */
static int
joins(Fn *fn, Ins *i, uchar *held)
{
	int k, c;

	return !iscmp(i->op, &k, &c)
		&& !req(i->arg[0], i->arg[1])
		&& ends(fn, i->arg[0], held) && ends(fn, i->arg[1], held);
}

static uint
schedearly(Fn *fn, Ref r, EarlyFrame *stk, uchar *held, Phi **phidef, Phi **phiwl, uint *nphiwl)
{
	Tmp *t, *ct;
	Blk *b;
	Ins *i;
	Phi *p;
	Ref arg;
	uint nstk, b0, b1;

	if (rtype(r) != RTmp)
		return 0;

	t = &fn->tmp[r.val];
	if (t->gcmbid != NOBID)
		return t->gcmbid;

	if (!t->def) {
		/* phis do not move; queue onto phiwl so non-phi DAG finishes first */
		t->gcmbid = t->bid;
		held[r.val] = 1;
		if (phidef && (p = phidef[r.val]))
			phiwl[(*nphiwl)++] = p;
		return t->gcmbid;
	}

	t->gcmbid = 0; /* mark as visiting */
	stk[0] = (EarlyFrame){r.val, 0};
	nstk = 1;
	while (nstk) {
		EarlyFrame *f = &stk[nstk - 1];
		t = &fn->tmp[f->tid];
		i = t->def;
		if (f->stage < 2) {
			arg = i->arg[f->stage++];
			if (rtype(arg) == RTmp) {
				ct = &fn->tmp[arg.val];
				if (ct->gcmbid == NOBID) {
					if (!ct->def) {
						ct->gcmbid = ct->bid;
						held[arg.val] = 1;
						if (phidef && (p = phidef[arg.val]))
							phiwl[(*nphiwl)++] = p;
					} else {
						ct->gcmbid = 0;
						stk[nstk++] = (EarlyFrame){arg.val, 0};
					}
				}
			}
			continue;
		}
		b = fn->rpo[t->bid];
		assert(b->ins <= i && i < &b->ins[b->nins]);
		b0 = rtype(i->arg[0]) == RTmp ? fn->tmp[i->arg[0].val].gcmbid : 0;
		assert(b0 != NOBID);
		b1 = rtype(i->arg[1]) == RTmp ? fn->tmp[i->arg[1].val].gcmbid : 0;
		assert(b1 != NOBID);
		if (fn->rpo[b0]->depth < fn->rpo[b1]->depth) {
			assert(dom(fn->rpo[b0], fn->rpo[b1]));
			b0 = b1;
		}
		t->gcmbid = pinned_fn(fn, i) ? b->id : b0;
		held[f->tid] = pinned_fn(fn, i)
			|| ends(fn, i->arg[0], held) || ends(fn, i->arg[1], held);
		nstk--;
	}
	return fn->tmp[r.val].gcmbid;
}

static void
earlyblk(Fn *fn, uint bid, EarlyFrame *stk, uchar *held, Phi **phidef, Phi **phiwl, uint *nphiwl)
{
	Blk *b;
	Ins *i;

	b = fn->rpo[bid];
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (isroot(fn, i)) {
			schedearly(fn, i->arg[0], stk, held, phidef, phiwl, nphiwl);
			schedearly(fn, i->arg[1], stk, held, phidef, phiwl, nphiwl);
		}
	schedearly(fn, b->jmp.arg, stk, held, phidef, phiwl, nphiwl);
}

/* The least common ancestor in the dominator tree of a set of blocks is
 * the one of the first and the last of them in a walk over the tree. */
typedef struct Span Span;
struct Span {
	Blk *lo, *hi;
};

static void
addbid(Fn *fn, Span *s, uint bid)
{
	Blk *b;

	if (bid == NOBID)
		return;
	b = fn->rpo[bid];
	if (!s->lo || b->pre < s->lo->pre)
		s->lo = b;
	if (!s->hi || b->pre > s->hi->pre)
		s->hi = b;
}

static uint
lcabid(Span *s)
{
	return s->lo ? lca(s->lo, s->hi)->id : NOBID;
}

static uint
bestbid(Fn *fn, uint earlybid, uint latebid)
{
	Blk *curb, *earlyb, *bestb;

	if (latebid == NOBID)
		return NOBID; /* unused */

	assert(earlybid != NOBID);

	earlyb = fn->rpo[earlybid];
	bestb = fn->rpo[latebid];
	assert(dom(earlyb, bestb));

	while ((curb = bestb->outer) && curb->depth >= earlyb->depth)
		bestb = curb;
	return bestb->id;
}

static int
seldom(Blk *b)
{
	return b->jmp.type == Jhlt || b->cold || b->weight == 0;
}

/* top[b] is the first block that runs as often as b: the way up from b goes
 * past tests that leave for a block that seldom runs, such as those of an
 * index. */
static uint *
filltop(Fn *fn)
{
	Blk *b, *d;
	uint *top, n;

	top = alloc(fn->nblk * sizeof top[0]);
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		d = b->npred == 1 ? b->pred[0] : 0;
		if (d && (d->jmp.type == Jjmp || (d->jmp.type == Jjnz
		&& d->s1 != d->s2 && seldom(d->s1 == b ? d->s2 : d->s1))))
			top[n] = top[d->id];
		else
			top[n] = n;
	}
	return top;
}

/* The first block from early to best that runs as often as best, for i, which
 * joins two values.  A value from outside of best's loop has its register for
 * all of that loop anyway. */
static uint
joinbid(Fn *fn, Ins *i, uint early, uint best, uint *top)
{
	Blk *o, *a;
	int n;

	o = fn->rpo[best]->outer;
	for (n=0; n<2 && o; n++) {
		a = fn->rpo[fn->tmp[i->arg[n].val].gcmbid];
		if (a->depth <= o->depth)
			return best;
	}
	return fn->rpo[top[best]]->depth > fn->rpo[early]->depth
		? top[best] : early;
}

/* require rpo dom loop */
static void
fillouter(Fn *fn)
{
	Blk *b, *d;
	uint n;

	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (d=b->idom; d && d->loop >= b->loop; d=d->outer)
			;
		b->outer = d;
	}
}

static uint latephi(Fn *, Phi *, Ref r);
static uint latejmp(Blk *, Ref r);

typedef struct {
	uint tid;
	uint u;
	uint earlybid;
	Span span;
} LateFrame;

/* return lca bid of ref uses */
static uint
schedlate(Fn *fn, Ref r, LateFrame *stk, uchar *held, uint *top)
{
	Tmp *t, *ct;
	Blk *b;
	Use *u;
	Ins *i;
	uint nstk, latebid, uselatebid;

	if (rtype(r) != RTmp)
		return NOBID;

	t = &fn->tmp[r.val];
	if (t->visit)
		return t->gcmbid;

	t->visit = 1;
	if (t->gcmbid == NOBID)
		return NOBID; /* not used */

	stk[0] = (LateFrame){r.val, 0, t->gcmbid, {0, 0}};
	/* reuse gcmbid for late bid */
	t->gcmbid = t->bid;
	nstk = 1;
	while (nstk) {
		LateFrame *f = &stk[nstk - 1];
		t = &fn->tmp[f->tid];
		if (f->u < t->nuse) {
			u = &t->use[f->u];
			assert(u->bid < fn->nblk);
			b = fn->rpo[u->bid];
			switch (u->type) {
			default:
				die("unreachable");
			case UPhi:
				uselatebid = latephi(fn, u->u.phi, TMP(f->tid));
				break;
			case UIns:
				i = u->u.ins;
				assert(b->ins <= i && i < &b->ins[b->nins]);
				assert(req(i->arg[0], TMP(f->tid)) || req(i->arg[1], TMP(f->tid)));
				if (rtype(i->to) == RTmp) {
					ct = &fn->tmp[i->to.val];
					if (!ct->visit) {
						ct->visit = 1;
						if (ct->gcmbid != NOBID) {
							uint eb = ct->gcmbid;
							ct->gcmbid = ct->bid;
							stk[nstk++] = (LateFrame){i->to.val, 0, eb, {0, 0}};
							continue;
						}
					}
					latebid = ct->gcmbid;
				} else
					latebid = NOBID;
				if (pinned_fn(fn, i)) {
					if (latebid == NOBID && canelim(fn, i))
						uselatebid = NOBID;
					else
						uselatebid = b->id;
				} else
					uselatebid = latebid;
				break;
			case UJmp:
				uselatebid = latejmp(b, TMP(f->tid));
				break;
			}
			addbid(fn, &f->span, uselatebid);
			f->u++;
			continue;
		}
		latebid = lcabid(&f->span);
		/* latebid may be NOBID if the temp is used
		 * in fixed instructions that may be eliminated
		 * and are themselves unused transitively */
		if (t->def && !pinned_fn(fn, t->def)) {
			t->gcmbid = bestbid(fn, f->earlybid, latebid);
			if (t->gcmbid != NOBID && joins(fn, t->def, held))
				t->gcmbid = joinbid(fn, t->def, f->earlybid,
					t->gcmbid, top);
		}
		/* else, keep the early one */
		nstk--;
	}
	/* now, gcmbid is the best bid */
	return fn->tmp[r.val].gcmbid;
}

static uint
latephi(Fn *fn, Phi *p, Ref r)
{
	uint n;
	Span span;

	if (!p->narg)
		return NOBID; /* marked as unused */

	span = (Span){0};
	for (n = 0; n < p->narg; n++)
		if (req(p->arg[n], r))
			addbid(fn, &span, p->blk[n]->id);

	assert(span.lo);
	return lcabid(&span);
}

static uint
latejmp(Blk *b, Ref r)
{
	if (req(b->jmp.arg, R))
		return NOBID;
	else {
		assert(req(b->jmp.arg, r));
		return b->id;
	}
}

static int
lateblk(Fn *fn, uint bid, LateFrame *stk, uchar *held, uint *top)
{
	Blk *b;
	Phi **pp;
	Ins *i;
	int changed = 0;

	b = fn->rpo[bid];
	for (pp=&b->phi; *(pp);)
		if (schedlate(fn, (*pp)->to, stk, held, top) == NOBID) {
			(*pp)->narg = 0; /* mark unused */
			*pp = (*pp)->link; /* remove phi */
			changed = 1;
		} else
			pp = &(*pp)->link;

	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (pinned_fn(fn, i))
			schedlate(fn, i->to, stk, held, top);
	return changed;
}

static void
addgcmins(Fn *fn, Ins *vins, uint nins, int refresh_defs)
{
	Ins *i;
	Tmp *t;
	Blk *b;

	if (nins == 0)
		return;
	if (refresh_defs)
		for (b=fn->start; b; b=b->link)
			b->visit = 0;
	for (i=vins; i<&vins[nins]; i++) {
		assert(rtype(i->to) == RTmp);
		t = &fn->tmp[i->to.val];
		b = fn->rpo[t->gcmbid];
		addins(&b->ins, &b->nins, i);
		if (refresh_defs)
			b->visit = 1;
	}
	if (refresh_defs)
		for (b=fn->start; b; b=b->link) {
			if (!b->visit)
				continue;
			b->visit = 0;
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (!req(i->to, R)) {
					t = &fn->tmp[i->to.val];
					t->def = i;
					t->bid = b->id;
				}
		}
}

/* move live instructions to the
 * end of their target block; use-
 * before-def errors are fixed by
 * schedblk */
static void
gcmmove(Fn *fn)
{
	Tmp *t;
	Ins *vins, *i;
	uint nins;

	nins = 0;
	vins = vnew(nins, sizeof vins[0], PFn);

	for (t=fn->tmp; t<&fn->tmp[fn->ntmp]; t++) {
		if (t->def == 0)
			continue;
		if (t->bid == t->gcmbid)
			continue;
		i = t->def;
		if (pinned_fn(fn, i) && !canelim(fn, i))
			continue;
		assert(rtype(i->to) == RTmp);
		assert(t == &fn->tmp[i->to.val]);
		if (t->gcmbid != NOBID)
			addins(&vins, &nins, i);
		*i = (Ins){.op = Onop};
		t->def = 0;
	}
	addgcmins(fn, vins, nins, 1);
}

typedef struct {
	Ins *i0, *i1, *cur;
	uint arg;
} SchedFrame;

/* dfs ordering */
static Ins *
schedins(Fn *fn, Blk *b, Ins *i, Ins **pvins, uint *pnins, SchedFrame **pstk)
{
	Ins *i0, *i1, *ret, *c0, *c1;
	Tmp *t;
	uint nstk;
	SchedFrame *f;
	Ref arg;

	igroup(b, i, &i0, &i1);
	ret = i1;
	vgrow(pstk, 1);
	(*pstk)[0] = (SchedFrame){i0, i1, i0, 0};
	nstk = 1;
	while (nstk) {
		f = &(*pstk)[nstk - 1];
		if (f->cur < f->i1) {
			arg = f->cur->arg[f->arg++];
			if (f->arg == 2) {
				f->arg = 0;
				f->cur++;
			}
			if (rtype(arg) == RTmp) {
				t = &fn->tmp[arg.val];
				if (t->bid == b->id && t->def && t->def->op != Onop) {
					igroup(b, t->def, &c0, &c1);
					vgrow(pstk, nstk + 1);
					(*pstk)[nstk++] = (SchedFrame){c0, c1, c0, 0};
				}
			}
			continue;
		}
		for (i = f->i0; i < f->i1; i++) {
			if (i->op != Onop)
				addins(pvins, pnins, i);
			*i = (Ins){.op = Onop};
		}
		nstk--;
	}
	return ret;
}

/* order ins within a block */
static void
schedblk(Fn *fn)
{
	Blk *b;
	Ins *i, *vins;
	SchedFrame *stk;
	uint nins;

	vins = vnew(0, sizeof vins[0], PHeap);
	stk = vnew(0, sizeof stk[0], PHeap);
	for (b=fn->start; b; b=b->link) {
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins];)
			i = schedins(fn, b, i, &vins, &nins, &stk);
		if (b->jmp.type == Jjnz && rtype(b->jmp.arg) == RTmp
		&& b->jmp.arg.val >= Tmp0 && nins >= 2
		&& fn->tmp[b->jmp.arg.val].nuse == 1) {
			uint k;
			int dk, dc;
			for (k = nins; k-- > 0;)
				if (req(vins[k].to, b->jmp.arg)) {
					Ins cand = vins[k];
					if (k + 1 < nins
					&& !pinned_fn(fn, &cand)
					&& ((iscmp(cand.op, &dk, &dc)
					     && dc != NCmpI+Cfeq
					     && dc != NCmpI+Cfne)
					    || cand.op == Oand)
					&& !isreg(cand.to)
					&& !isreg(cand.arg[0])
					&& !isreg(cand.arg[1])) {
						uint j;
						int used = 0;
						for (j = k + 1; j < nins; j++)
							if (vins[j].op == Ocall
							|| req(vins[j].arg[0], cand.to)
							|| req(vins[j].arg[1], cand.to)) {
								used = 1;
								break;
							}
						if (!used) {
							memmove(&vins[k], &vins[k+1], (nins - 1 - k) * sizeof vins[0]);
							vins[nins - 1] = cand;
						}
					}
					break;
				}
		}
		idup(b, vins, nins);
	}
	vfree(stk);
	vfree(vins);
}

static int
cheap(Ins *i)
{
	int x;

	if (KBASE(i->cls) != 0)
		return 0;
	switch (i->op) {
	case Oneg:
	case Oadd:
	case Osub:
	case Omul:
	case Oand:
	case Oor:
	case Oxor:
	case Osar:
	case Oshr:
	case Oshl:
	case Orotr:
		return 1;
	default:
		return iscmp(i->op, &x, &x);
	}
}

/* In an unrolled loop, group independent exact i32-to-f64 conversions
 * before consuming their results. Keep memory and floating arithmetic in
 * source order. The small window bounds both register pressure and cost. */
static int
groupconverts(Blk *b)
{
	enum { Max = 192 };
	Ins sorted[Max];
	unsigned char early[Max] = {0};
	uint n, j, a, count, dst;
	int dk, dc;
	Ref r;

	if (b->loop <= 1 || b->nins > Max)
		return 0;
	count = 0;
	for (n=0; n<b->nins; n++) {
		Ins *i = &b->ins[n];
		if (i->op == Oswtof && i->cls == Kd) {
			early[n] = 1;
			count++;
		}
		if (isstore(i->op) || isvstore(i->op) || isvload(i->op) || i->op == Ocall)
			return 0;
		/* Only reorder virtual temporaries: a physical register may be
		 * defined more than once, so the def search below would be unsound. */
		if (isreg(i->to) || isreg(i->arg[0]) || isreg(i->arg[1]))
			return 0;
	}
	if (count < 2 || count > 4)
		return 0;
	/* schedblk has placed all local definitions before their uses. */
	for (n=b->nins; n-- > 0;) {
		if (!early[n])
			continue;
		for (a=0; a<2; a++) {
			r = b->ins[n].arg[a];
			if (rtype(r) != RTmp)
				continue;
			for (j=n; j-- > 0;)
				if (req(b->ins[j].to, r)) {
					if (!cheap(&b->ins[j]) || iscmp(b->ins[j].op, &dk, &dc))
						return 0;
					early[j] = 1;
					break;
				}
		}
	}
	dst = 0;
	for (n=0; n<b->nins; n++)
		if (early[n])
			sorted[dst++] = b->ins[n];
	for (n=0; n<b->nins; n++)
		if (!early[n])
			sorted[dst++] = b->ins[n];
	memcpy(b->ins, sorted, dst * sizeof *sorted);
	return 1;
}

/* how often each value, or it and a constant, is an address in other blocks */
static THREAD uint *nfar;

static void
countfar(Fn *fn, Blk *b, Ref r)
{
	Ins *i;
	int64_t k;

	if (rtype(r) != RTmp)
		return;
	i = fn->tmp[r.val].def;
	if (i && i->op == Oadd && isconbits(fn, i->arg[1], &k)
	&& rtype(i->arg[0]) == RTmp)
		r = i->arg[0];
	nfar[r.val] += fn->tmp[r.val].bid != b->id;
}

/* is i an address of a constant and a sum of two registers from before b,
 * where an operand can have all three? Not from before a loop: there one
 * register is better than two. Nor if three accesses or more in other blocks
 * share the sum: one register for them costs one instruction, and a load from
 * a register and a constant takes what was just stored there sooner than one
 * from two registers. */
static int
threeparts(Fn *fn, Blk *b, Ins *i)
{
	Tmp *t;
	int64_t k;

	if (T.gpr0 != 1 || T.arm64 || i->op != Oadd || i->cls != Kl
	|| !isconbits(fn, i->arg[1], &k) || rtype(i->arg[0]) != RTmp)
		return 0;
	t = &fn->tmp[i->arg[0].val];
	if (!t->def || t->def->op != Oadd || fn->rpo[t->bid]->loop < b->loop
	|| rtype(t->def->arg[0]) != RTmp || rtype(t->def->arg[1]) != RTmp)
		return 0;
	return nfar[i->arg[0].val] < 3;
}

/* LLVM's CodeGenPrepare moves all that an address has too
 * (optimizeMemoryInst). */
static void
sinkref(Fn *fn, Blk *b, Ref *pr)
{
	Ins i;
	Tmp *t;
	Ref r, cur;

	cur = *pr;
	if (rtype(cur) != RTmp)
		return;
	t = &fn->tmp[cur.val];
	if (!t->def || pinned_fn(fn, t->def))
		return;
	if (t->bid == b->id) {
		if (threeparts(fn, b, t->def))
			sinkref(fn, b, &t->def->arg[0]);
		return;
	}
	if (!cheap(t->def))
		return;

	/* sink t->def to b */
	i = *t->def;
	r = newtmp("snk", t->cls, fn);
	*pr = r;
	i.to = r;
	fn->tmp[r.val].gcmbid = b->id;
	if (threeparts(fn, b, &i))
		sinkref(fn, b, &i.arg[0]);
	emiti(i);
}

/* which operand of i is the address that it accesses, or -1 */
static int
addrarg(Ins *i)
{
	if (isload(i->op) || INRANGE(i->op, Oatload8, Oatload64))
		return 0;
	return isstore(i->op) || isatom(i->op) ? 1 : -1;
}

/* redistribute trivial ops to point of
 * use to reduce register pressure
 * requires rpo, use; breaks use
 */
static void
sink(Fn *fn)
{
	Blk *b;
	Ins *i;
	int n;

	nfar = alloc(fn->ntmp * sizeof nfar[0]);
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if ((n = addrarg(i)) >= 0)
				countfar(fn, b, i->arg[n]);
	for (b=fn->start; b; b=b->link) {
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if ((n = addrarg(i)) >= 0)
				sinkref(fn, b, &i->arg[n]);
		sinkref(fn, b, &b->jmp.arg);
	}
	addgcmins(fn, curi, &insb[NIns] - curi, 0);
}

/* drops what nothing uses */
static void
elimunused(Fn *fn)
{
	int *wl; /* each temporary goes in at most once */
	Blk *b;
	Phi *p;
	Ins *i;
	Tmp *tmp = fn->tmp;
	size_t nw = 0;
	int t, m;
	uint a;

	wl = alloc(fn->ntmp * sizeof wl[0]);

	for (t=Tmp0; t<fn->ntmp; t++) {
		tmp[t].def = 0;
		tmp[t].bid = NOBID;
		tmp[t].nuse = 0;
	}
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link) {
			if (rtype(p->to) == RTmp && p->to.val >= Tmp0)
				tmp[p->to.val].bid = b->id;
			for (a=0; a<p->narg; a++)
				if (rtype(p->arg[a]) == RTmp && p->arg[a].val >= Tmp0)
					tmp[p->arg[a].val].nuse++;
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->op == Onop)
				continue;
			if (!req(i->to, R) && rtype(i->to) == RTmp && i->to.val >= Tmp0) {
				tmp[i->to.val].def = i;
				tmp[i->to.val].bid = b->id;
			}
			for (m=0; m<2; m++)
				if (rtype(i->arg[m]) == RTmp && i->arg[m].val >= Tmp0)
					tmp[i->arg[m].val].nuse++;
		}
		if (rtype(b->jmp.arg) == RTmp && b->jmp.arg.val >= Tmp0)
			tmp[b->jmp.arg.val].nuse++;
	}
	for (t=Tmp0; t<fn->ntmp; t++) {
		i = tmp[t].def;
		if (i && i->op != Onop && !isroot(fn, i) && tmp[t].nuse == 0)
			wl[nw++] = t;
	}
	while (nw > 0) {
		Ref args[2];
		t = wl[--nw];
		i = tmp[t].def;
		if (!i || i->op == Onop || isroot(fn, i) || tmp[t].nuse != 0)
			continue;
		args[0] = i->arg[0];
		args[1] = i->arg[1];
		*i = (Ins){.op = Onop};
		tmp[t].def = 0;
		tmp[t].bid = NOBID;
		for (m=0; m<2; m++) {
			if (rtype(args[m]) == RTmp && args[m].val >= Tmp0) {
				int tv = args[m].val;
				if (tmp[tv].nuse > 0 && --tmp[tv].nuse == 0) {
					Ins *di = tmp[tv].def;
					if (di && di->op != Onop && !isroot(fn, di))
						wl[nw++] = tv;
				}
			}
		}
	}
}

static inline Ref
lcerep(Ref *rep, Ref r)
{
	while (rtype(r) == RTmp && !req(rep[r.val], R))
		r = rep[r.val];
	return r;
}

static inline int
lcercmp(Ref a, Ref b)
{
	if (rtype(a) != rtype(b))
		return rtype(a) - rtype(b);
	return (int)a.val - (int)b.val;
}

static inline uint
lcehash(const Ins *i)
{
	uint h;

	h = (uint)i->op * 2654435761u ^ ((uint)i->cls << 18) ^ (uint)i->imm;
	h = (h * 16777619u) ^ ((uint)i->arg[0].type << 29) ^ i->arg[0].val;
	h = (h * 16777619u) ^ ((uint)i->arg[1].type << 29) ^ i->arg[1].val;
	return h ^ (h >> 16);
}

typedef struct {
	uint32_t gen;
	uint call; /* the calls before ins in its block */
	Ins *ins;
} LceEnt;

/* Is i the copy of an address, which takes a register and one instruction? */
static int
isaddrcopy(Fn *fn, Ins *i)
{
	return i->op == Ocopy && i->cls == Kl && rtype(i->to) == RTmp
		&& rtype(i->arg[0]) == RCon && fn->con[i->arg[0].val].type == CAddr;
}

/* Same-block local CSE after GCM/sink/schedblk (as in LLVM EarlyCSE restricted
 * to a single basic block), for the duplicates that hoisting makes, such as
 * repeated heap-base additions from sibling branches. It is a trade: the first
 * result now lives to the uses of the second, which takes one more register
 * between them where the operands live on as well. hd's bench programs run
 * faster with it. The address of a symbol is not held over a call, as it takes
 * no more to make it again (see samenear()). O(I + P). */
static void
localcse(Fn *fn, int ntmp0)
{
	Blk *b;
	Phi *p;
	Ins *i, *e, *w;
	Ref *rep;
	LceEnt *tbl;
	uint bid, maxins, cap, mask, h, a, call;
	uint32_t gen;
	int any, addr;

	maxins = 0;
	for (bid = 0; bid < fn->nblk; bid++)
		if (fn->rpo[bid]->nins > maxins)
			maxins = fn->rpo[bid]->nins;
	if (maxins < 2)
		return;
	cap = 64;
	while (cap < maxins * 2)
		cap *= 2;
	mask = cap - 1;
	tbl = alloc(cap * sizeof tbl[0]);
	rep = alloc(fn->ntmp * sizeof rep[0]);
	gen = 0;
	any = 0;

	for (bid = 0; bid < fn->nblk; bid++) {
		b = fn->rpo[bid];
		gen++;
		call = 0;
		w = b->ins;
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op == Onop)
				continue;
			if (any) {
				i->arg[0] = lcerep(rep, i->arg[0]);
				i->arg[1] = lcerep(rep, i->arg[1]);
			}
			call += i->op == Ocall;
			addr = isaddrcopy(fn, i);
			if ((addr || i->op != Ocopy) && !pinned_fn(fn, i)
			&& rtype(i->to) == RTmp && !isreg(i->to)
			&& (int)i->to.val < ntmp0
			&& !isreg(i->arg[0]) && !isreg(i->arg[1])) {
				Ins key = *i;
				if (optab[key.op].commutes
				&& lcercmp(key.arg[0], key.arg[1]) > 0) {
					Ref t = key.arg[0];
					key.arg[0] = key.arg[1];
					key.arg[1] = t;
				}
				h = lcehash(&key) & mask;
				for (;;) {
					if (tbl[h].gen != gen) {
						if (w != i)
							*w = *i;
						tbl[h] = (LceEnt){gen, call, w};
						w++;
						break;
					}
					e = tbl[h].ins;
					Ref ea0 = e->arg[0], ea1 = e->arg[1];
					if (optab[e->op].commutes && lcercmp(ea0, ea1) > 0) {
						Ref t = ea0;
						ea0 = ea1;
						ea1 = t;
					}
					if (e->op == key.op && e->cls == key.cls
					&& e->imm == key.imm
					&& req(ea0, key.arg[0]) && req(ea1, key.arg[1])) {
						if (addr && tbl[h].call != call) {
							if (w != i)
								*w = *i;
							tbl[h] = (LceEnt){gen, call, w};
							w++;
							break;
						}
						rep[i->to.val] = e->to;
						any = 1;
						break;
					}
					h = (h + 1) & mask;
				}
				continue;
			}
			if (w != i)
				*w = *i;
			w++;
		}
		b->nins = (uint)(w - b->ins);
		if (any)
			b->jmp.arg = lcerep(rep, b->jmp.arg);
	}
	if (any) {
		for (bid = 0; bid < fn->nblk; bid++) {
			b = fn->rpo[bid];
			for (p = b->phi; p; p = p->link)
				for (a = 0; a < p->narg; a++)
					p->arg[a] = lcerep(rep, p->arg[a]);
		}
	}
}

/* LLVM-style LICM load hoisting inside GCM.
 *
 * Uses Tarjan's reverse-RPO union-find natural-loop forest (O((V+E) a(V))),
 * alias.c (escapes/alias) for per-loop memory write summaries propagated
 * bottom-up, precise trap safety (in-bounds stack allocs or unconditional
 * loop-entry prefix with order-preserving hoisting), and a target-aware
 * register-pressure bound (virtual-tree live-through count + header phis vs
 * allocatable/callee-save register budget with headroom). */
enum {
	MaxLoopWrites = 32,
	LicmLiftLog = 16,
};

typedef struct {
	Ref addr;
	int sz;
} LicmWrite;

typedef struct {
	uchar clob_all;
	uchar clob_esc;
	uchar has_call;
	uchar calls; /* one in at least a third of its runs */
	uint nw;
	LicmWrite w[MaxLoopWrites];
} LoopMem;

static uint
licm_uf_find(uint *uf, uint x)
{
	uint r = x, n;

	while (uf[r] != r)
		r = uf[r];
	while (uf[x] != r) {
		n = uf[x];
		uf[x] = r;
		x = n;
	}
	return r;
}

/* Is i a read of what the context holds at a constant offset, and always does? */
static int
isfixed(Fn *fn, Ins *i)
{
	Ins *a, *h;
	int64_t k;

	return isload(i->op) && i->imm & LoadSame
		&& rtype(i->to) == RTmp && rtype(i->arg[0]) == RTmp
		&& (a = fn->tmp[i->arg[0].val].def)
		&& a->op == Oadd && isconbits(fn, a->arg[1], &k)
		&& rtype(a->arg[0]) == RTmp
		&& (h = fn->tmp[a->arg[0].val].def) && h->op == Oheap;
}

/* Is r the address of a symbol of this program? */
static int
isaddr(Fn *fn, Ref r)
{
	return rtype(r) == RCon && fn->con[r.val].type == CAddr
		&& fn->con[r.val].sym.type == SGlo;
}

/* Does operand n of i take a register if it is the address of a symbol, though a
 * value in one would be at hand?  amd64 reads and writes at the address itself, and
 * puts it in an argument's register as fast as another register. */
static int
addrreg(Fn *fn, Ins *i, int n)
{
	if (!isaddr(fn, i->arg[n]) || i->op == Ocopy || i->op == Ocall || ispar(i->op))
		return 0;
	return T.arm64 || (!isarg(i->op) && i->op != Oretval
		&& i->op != Oblit0 && !(isload(i->op) || isvload(i->op))
		&& !(n == 1 && (isstore(i->op) || isvstore(i->op))));
}

typedef struct {
	Ins add, load; /* load.op is Onop for a sum of a field or an address and
			  a constant, and Ocopy for the address of a symbol */
	uint of;       /* what that sum is of, or 0 */
	Ref near;      /* the value that is at hand */
	uint span;     /* in this stretch of code without a call */
} Fixed;

static void
addnear(Ins **pi, uint *pn, Ins *i, Ref to, Ref arg, uint of, Fn *fn)
{
	nsameof = fn->ntmp;
	vgrow(&sameof, nsameof);
	sameof[to.val] = of ? of : to.val;
	addins(pi, pn, i);
	(*pi)[*pn-1].to = to;
	(*pi)[*pn-1].arg[0] = arg;
}

static uint
nearcon(Fixed **pfix, uint *pn, Ref r)
{
	vgrow(pfix, ++*pn);
	(*pfix)[*pn-1] = (Fixed){.load = {.op = Ocopy, .cls = Kl, .arg = {r}},
		.near = R};
	return *pn;
}

/* the value of fix[t-1] at the end of the instructions so far */
static Ref
near(Fixed *fix, uint t, uint span, Ins **pi, uint *pn, Fn *fn)
{
	Fixed *f;
	Ref r, a;

	f = &fix[t-1];
	if (f->span != span) {
		f->span = span;
		r = newtmp("same", f->load.cls, fn);
		if (f->load.op == Ocopy) {
			/* the first stands for all in sameof */
			if (!f->of)
				f->of = r.val;
			addnear(pi, pn, &f->load, r, f->load.arg[0], f->of, fn);
		} else if (f->of)
			/* fix[f->of-1] is no sum, so it has no other below it */
			addnear(pi, pn, &f->add, r, near(fix, f->of, span, pi, pn, fn), 0, fn);
		else {
			a = newtmp("same", Kl, fn);
			addnear(pi, pn, &f->add, a, f->add.arg[0], 0, fn);
			addnear(pi, pn, &f->load, r, a, f->load.to.val, fn);
		}
		f->near = r;
	}
	return f->near;
}

static THREAD Con *addrcon;

static int
addrcmp(const void *pa, const void *pb)
{
	const Con *a, *b;

	a = &addrcon[*(const uint *)pa];
	b = &addrcon[*(const uint *)pb];
	if (a->sym.id != b->sym.id)
		return a->sym.id < b->sym.id ? -1 : 1;
	return (a->bits.i > b->bits.i) - (a->bits.i < b->bits.i);
}

/* An address takes arm64 an instruction or two, and a register.  So of those of one
 * symbol, each that an instruction's immediate can reach from a lower one is a sum
 * of that here, which a load or a store has in itself: GCC has section anchors for
 * this (-fsection-anchors).  addrback() undoes it where one use is all.
 *
 * O(C log C) for the C constants that are an address */
static void
nearaddrs(Fixed *fix, uint *ofcon, Fn *fn)
{
	Con *c, *c0;
	Ref r;
	uint *addr, n, m, t0;

	addr = alloc(fn->ncon * sizeof addr[0]);
	for (n=m=0; m<(uint)fn->ncon; m++)
		if (ofcon[m])
			addr[n++] = m;
	addrcon = fn->con;
	qsort(addr, n, sizeof addr[0], addrcmp);
	t0 = 0;
	for (m=1; m<n; m++) {
		c = &fn->con[addr[m]];
		c0 = &fn->con[addr[t0]];
		if (!symeq(c->sym, c0->sym) || c->bits.i - c0->bits.i > 4095) {
			t0 = m;
			continue;
		}
		r = getcon(c->bits.i - c0->bits.i, fn);
		fix[ofcon[addr[m]]-1] = (Fixed){
			.add = {.op = Oadd, .cls = Kl, .arg = {R, r}},
			.load = {.op = Onop, .cls = Kl},
			.of = ofcon[addr[t0]], .near = R};
	}
}

/* A field of the context that never changes (LoadSame) is one value for gvn and
 * gcm, wherever it is read.  But to hold it over a call takes a register that
 * the call keeps, or a store and a load, and to read it again one load: so each
 * use has a read of its own here, but where one is before it in the block with
 * no call between them.  loadopt() joins those that no call parts, and
 * licm_hoist_loads() takes one out of a loop that has a register for it.
 * LLVM's register allocator does so with an invariant load that it can make
 * again (isReallyTriviallyReMaterializable).  The same is so of the sum of such
 * a field and a constant, which is the address of static data, and of the address
 * of a symbol, where an instruction takes that in a register (see nearaddrs()).
 *
 * Breaks use and def.  Returns 0 if there is none.  O(I) */
static int
samenear(Fn *fn)
{
	Blk *b, *s;
	Ins *i, *i0, *i1, *ni, last;
	Phi *p;
	Fixed *fix;
	Ref *pr, r;
	uint *of, *ofcon, *from, n, m, nfix, nins, span, t, old, a;
	int64_t k;
	int call;

	old = fn->ntmp;
	nfix = 0;
	fix = 0;
	of = 0;
	ofcon = 0;
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++) {
				if (!isaddr(fn, p->arg[a]))
					continue;
				if (!of) {
					of = alloc(old * sizeof of[0]);
					ofcon = alloc(fn->ncon * sizeof ofcon[0]);
					fix = vnew(0, sizeof fix[0], PFn);
				}
				if (!ofcon[p->arg[a].val])
					ofcon[p->arg[a].val] = nearcon(&fix, &nfix, p->arg[a]);
			}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (!isfixed(fn, i) && !addrreg(fn, i, 0) && !addrreg(fn, i, 1))
				continue;
			if (!of) {
				of = alloc(old * sizeof of[0]);
				ofcon = alloc(fn->ncon * sizeof ofcon[0]);
				fix = vnew(0, sizeof fix[0], PFn);
			}
			for (a=0; a<2; a++) {
				if (!addrreg(fn, i, a) || ofcon[i->arg[a].val])
					continue;
				ofcon[i->arg[a].val] = nearcon(&fix, &nfix, i->arg[a]);
			}
			if (!isfixed(fn, i))
				continue;
			vgrow(&fix, ++nfix);
			fix[nfix-1] = (Fixed){*fn->tmp[i->arg[0].val].def, *i, 0, R, 0};
			of[i->to.val] = nfix;
		}
	}
	if (!of)
		return 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->op != Oadd || i->cls != Kl
			|| rtype(i->to) != RTmp || rtype(i->arg[0]) != RTmp
			|| !isconbits(fn, i->arg[1], &k)
			|| !(t = of[i->arg[0].val]) || fix[t-1].of)
				continue;
			vgrow(&fix, ++nfix);
			fix[nfix-1] = (Fixed){*i, {.op = Onop, .cls = Kl}, t, R, 0};
			of[i->to.val] = nfix;
		}
	if (T.arm64)
		nearaddrs(fix, ofcon, fn);
	sameof = vnew(old, sizeof sameof[0], PFn);
	nsameof = old;
	for (t=0; t<old; t++)
		sameof[t] = t;
	from = alloc(fn->nblk * sizeof from[0]);
	ni = vnew(0, sizeof ni[0], PHeap);
	span = 0;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		span++;
		nins = 0;
		for (i0=b->ins;; i0=i1) {
			if (i0 == &b->ins[b->nins]) {
				i1 = i0;
				pr = &b->jmp.arg;
			} else {
				igroup(b, i0, &i, &i1);
				assert(i == i0);
				pr = i0->arg;
			}
			/* before all of a call and its arguments */
			for (i=i0;;) {
				t = rtype(*pr) == RTmp && pr->val < old ? of[pr->val]
					: i < i1 && addrreg(fn, i, pr - i->arg)
					? ofcon[pr->val] : 0;
				if (t)
					*pr = near(fix, t, span, &ni, &nins, fn);
				if (i == i1)
					break;
				if (pr == i->arg)
					pr++;
				else if (++i < i1)
					pr = i->arg;
				else
					break;
			}
			if (i0 == i1)
				break;
			call = 0;
			for (i=i0; i<i1; i++) {
				call |= i->op == Ocall;
				addins(&ni, &nins, i);
			}
			span += call;
		}
		/* what a phi takes from b; what the jump tests stays last */
		last.op = Onop;
		if (nins && rtype(b->jmp.arg) == RTmp && ni[nins-1].op != Ocall
		&& req(ni[nins-1].to, b->jmp.arg))
			last = ni[--nins];
		for (m=0; m<b->njtbl+2; m++) {
			s = m == 0 ? b->s1 : m == 1 ? b->s2 : b->jtbl[m-2];
			if (!s || from[s->id] == n+1)
				continue;
			from[s->id] = n+1;
			for (p=s->phi; p; p=p->link)
				for (a=0; a<p->narg; a++) {
					if (p->blk[a] != b)
						continue;
					r = p->arg[a];
					t = rtype(r) == RTmp && r.val < old ? of[r.val]
						: isaddr(fn, r) ? ofcon[r.val] : 0;
					if (!t)
						continue;
					p->arg[a] = near(fix, t, span, &ni, &nins, fn);
				}
		}
		if (last.op != Onop)
			addins(&ni, &nins, &last);
		idup(b, ni, nins);
	}
	vfree(ni);
	return 1;
}

/* Gives an instruction the address of a symbol itself again that was for it alone:
 * isel then puts it where it is best.  Requires use.  O(I) */
static void
addrback(Fn *fn)
{
	Blk *b;
	Ins *i, *u;
	Phi *p;
	Tmp *t;
	Con c;
	int64_t k;
	uint n;

	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (!isaddrcopy(fn, i) || i->to.val >= nsameof)
				continue;
			t = &fn->tmp[i->to.val];
			if (t->nuse != 1)
				continue;
			if (t->use[0].type == UIns && t->use[0].bid == b->id
			&& (u = t->use[0].u.ins)->op == Oadd && u->to.val < nsameof
			&& req(u->arg[0], i->to) && isconbits(fn, u->arg[1], &k)) {
				/* the sum is an address too, and its turn comes */
				c = fn->con[i->arg[0].val];
				c.bits.i += k;
				*u = (Ins){.op = Ocopy, .cls = Kl, .to = u->to,
					.arg = {newcon(&c, fn)}};
				*i = (Ins){.op = Onop};
				t->nuse = 0;
				t->def = 0;
				continue;
			}
			if (t->use[0].type == UPhi) {
				p = t->use[0].u.phi;
				for (n=0; n<p->narg; n++)
					if (req(p->arg[n], i->to))
						break;
				if (n == p->narg || p->blk[n] != b)
					continue;
				p->arg[n] = i->arg[0];
			} else if (t->use[0].type == UIns && t->use[0].bid == b->id) {
				u = t->use[0].u.ins;
				for (n=0; n<2; n++)
					if (req(u->arg[n], i->to))
						u->arg[n] = i->arg[0];
			} else
				continue;
			*i = (Ins){.op = Onop};
			t->nuse = 0;
			t->def = 0;
		}
}

static inline int
licm_in_loop(const uint *lpre_ord, const uint *lpost_ord, uint anc, uint desc)
{
	return anc != NOBID && desc != NOBID
		&& lpre_ord[anc] <= lpre_ord[desc]
		&& lpost_ord[desc] <= lpost_ord[anc];
}

static uint
licm_loop_lca(uint a, uint b, const uint *lpar,
	const uint *lpre_ord, const uint *lpost_ord,
	const uint *lidx, const uint *lup, uint logd)
{
	if (a == NOBID || b == NOBID)
		return NOBID;
	if (licm_in_loop(lpre_ord, lpost_ord, a, b))
		return a;
	if (licm_in_loop(lpre_ord, lpost_ord, b, a))
		return b;
	if (!lup) {
		while (a != NOBID && !licm_in_loop(lpre_ord, lpost_ord, a, b))
			a = lpar[a];
		return a;
	}
	for (uint k = logd; k-- > 0;) {
		uint p = lup[lidx[a] * logd + k];
		if (p != NOBID && !licm_in_loop(lpre_ord, lpost_ord, p, b))
			a = p;
	}
	return lpar[a];
}

static void
licm_add_write(LoopMem *m, Ref addr, int sz)
{
	uint k;

	if (m->clob_all)
		return;
	for (k = 0; k < m->nw; k++)
		if (req(m->w[k].addr, addr) && m->w[k].sz == sz)
			return;
	if (m->nw >= MaxLoopWrites) {
		m->clob_all = 1;
		return;
	}
	m->w[m->nw++] = (LicmWrite){addr, sz};
}

static int
licm_may_write(Fn *fn, const LoopMem *m, Ins *ld)
{
	int sz, off;
	uint k;

	if (ld->imm & LoadSame)
		return 0;
	if (m->clob_all)
		return 1;
	if (m->clob_esc && escapes(ld->arg[0], fn))
		return 1;
	if (m->nw == 0)
		return 0;
	sz = loadsz(ld);
	for (k = 0; k < m->nw; k++)
		if (alias(ld->arg[0], 0, sz, m->w[k].addr, m->w[k].sz, &off, fn) != NoAlias)
			return 1;
	return 0;
}

static int
licm_cannot_trap(Fn *fn, Ins *i)
{
	Alias a;
	int sz;

	if (i->imm & LoadSame)
		return 1;
	if (rtype(i->arg[0]) != RTmp)
		return 0;
	getalias(&a, i->arg[0], fn);
	if (!astack(a.type) || !a.slot)
		return 0;
	sz = loadsz(i);
	return a.slot->u.loc.sz >= 0
		&& a.offset >= 0
		&& a.offset <= a.slot->u.loc.sz
		&& sz <= a.slot->u.loc.sz - a.offset;
}

typedef struct {
	uint h;
	uint ord;
} LoopUse;

#define LICM_USE_LT(a, b) ((a).ord < (b).ord)
DEF_INTROSORT(licm_sort_uses, LoopUse, LICM_USE_LT)
#undef LICM_USE_LT

static int
licm_hoist_loads(Fn *fn)
{
	uint nblk = fn->nblk;
	uint *uf, *lhdr, *lpar, *lpre, *lidx, *ldepth, *mark, *wl, *body, *field;
	uint *lchild, *lsib, *lpre_ord, *lpost_ord, *lup;
	uint *eff_bid, *guar_blk, *hoist_loop;
	uchar *was_hoisted;
	LoopMem *lmem;
	int (*live_in)[2], (*diff)[2], (*limit)[2], (*hoisted_reg)[2];
	int heldlimit;
	uint (*hoisted_cnt)[2], (*max_cnt)[2];
	uint h, n, p, bid, nloops, max_depth, logd, nhoisted, irred_budget;
	int cfg_changed;
	Blk *b, **loop_target;
	Phi *phi;
	Ins *i;

	if (nblk == 0)
		return 0;

	/* 1. Natural-loop forest via reverse-RPO + union-find (O((V+E) a(V))). */
	uf = alloc(nblk * sizeof uf[0]);
	lhdr = alloc(nblk * sizeof lhdr[0]);
	lpar = alloc(nblk * sizeof lpar[0]);
	lpre = alloc(nblk * sizeof lpre[0]);
	lidx = alloc(nblk * sizeof lidx[0]);
	ldepth = alloc(nblk * sizeof ldepth[0]);
	mark = alloc(nblk * sizeof mark[0]);
	wl = alloc(nblk * sizeof wl[0]);
	body = alloc(nblk * sizeof body[0]);
	for (n = 0; n < nblk; n++) {
		uf[n] = n;
		lhdr[n] = NOBID;
		lpar[n] = NOBID;
		lpre[n] = NOBID;
		lidx[n] = NOBID;
		mark[n] = NOBID;
	}
	nloops = 0;
	irred_budget = nblk * 4;
	for (h = nblk; h-- > 0;) {
		Blk *hb = fn->rpo[h];
		uint nback = 0, nout = 0, out_pred = NOBID;
		for (p = 0; p < hb->npred; p++) {
			Blk *pb = hb->pred[p];
			if (dom(hb, pb))
				nback++;
			else {
				nout++;
				out_pred = pb->id;
			}
		}
		if (nback == 0)
			continue;
		uint nwl = 0, body_n = 0;
		int irred = 0;
		mark[h] = h;
		for (p = 0; p < hb->npred; p++) {
			Blk *pb = hb->pred[p];
			if (!dom(hb, pb))
				continue;
			uint r = licm_uf_find(uf, pb->id);
			if (r != h && mark[r] != h) {
				mark[r] = h;
				wl[nwl++] = r;
			}
		}
		while (nwl > 0) {
			uint u = wl[--nwl];
			if (!dom(hb, fn->rpo[u])) {
				irred = 1;
				break;
			}
			body[body_n++] = u;
			Blk *ub = fn->rpo[u];
			for (p = 0; p < ub->npred; p++) {
				uint r = licm_uf_find(uf, ub->pred[p]->id);
				if (r == h || mark[r] == h)
					continue;
				if (!dom(hb, fn->rpo[r])) {
					irred = 1;
					break;
				}
				mark[r] = h;
				wl[nwl++] = r;
			}
			if (irred)
				break;
		}
		if (irred) {
			if (irred_budget <= body_n)
				return 0;
			irred_budget -= body_n;
			continue;
		}
		lidx[h] = nloops++;
		lhdr[h] = h;
		lpre[h] = (nout == 1) ? out_pred : NOBID;
		for (uint k = 0; k < body_n; k++) {
			uint u = body[k];
			if (lidx[u] != NOBID)
				lpar[u] = h;
			else
				lhdr[u] = h;
			uf[u] = h;
		}
	}
	if (nloops == 0)
		return 0;

	/* Euler tour + depths (+ optional binary lifting for deep loop trees). */
	lchild = alloc(nblk * sizeof lchild[0]);
	lsib = alloc(nblk * sizeof lsib[0]);
	lpre_ord = alloc(nblk * sizeof lpre_ord[0]);
	lpost_ord = alloc(nblk * sizeof lpost_ord[0]);
	for (n = 0; n < nblk; n++) {
		lchild[n] = NOBID;
		lsib[n] = NOBID;
	}
	max_depth = 0;
	for (h = 0; h < nblk; h++) {
		if (lidx[h] == NOBID)
			continue;
		ldepth[h] = (lpar[h] == NOBID) ? 1 : ldepth[lpar[h]] + 1;
		if (ldepth[h] > max_depth)
			max_depth = ldepth[h];
		if (lpar[h] != NOBID) {
			lsib[h] = lchild[lpar[h]];
			lchild[lpar[h]] = h;
		}
	}
	{
		uint *stk = wl;
		uint *nxt = body;
		uint ord = 0;
		for (h = 0; h < nblk; h++) {
			if (lidx[h] == NOBID || lpar[h] != NOBID)
				continue;
			uint top = 0;
			stk[top] = h;
			nxt[top] = lchild[h];
			lpre_ord[h] = ord++;
			top++;
			while (top > 0) {
				uint c = nxt[top - 1];
				if (c != NOBID) {
					nxt[top - 1] = lsib[c];
					stk[top] = c;
					nxt[top] = lchild[c];
					lpre_ord[c] = ord++;
					top++;
				} else {
					lpost_ord[stk[--top]] = ord++;
				}
			}
		}
	}
	lup = 0;
	logd = 0;
	if (max_depth > 8) {
		while ((1u << logd) <= max_depth && logd < LicmLiftLog)
			logd++;
		lup = alloc((size_t)nloops * logd * sizeof lup[0]);
		for (h = 0; h < nblk; h++) {
			if (lidx[h] == NOBID)
				continue;
			uint li = lidx[h];
			lup[li * logd + 0] = lpar[h];
			for (uint k = 1; k < logd; k++) {
				uint mid = lup[li * logd + (k - 1)];
				lup[li * logd + k] = (mid != NOBID)
					? lup[lidx[mid] * logd + (k - 1)] : NOBID;
			}
		}
	}

	/* 2. Memory write summaries via alias.c (on valid post-GCM SSA),
	 *    propagated bottom-up through the loop forest. */
	lmem = alloc(nloops * sizeof lmem[0]);
	if (nsameof) {
		for (bid = 0; bid < nblk; bid++) {
			b = fn->rpo[bid];
			b->hascall = 0;
			for (i = b->ins; i < &b->ins[b->nins]; i++)
				b->hascall |= i->op == Ocall;
		}
		fillfreq(fn);
	}
	for (bid = 0; bid < nblk; bid++) {
		h = lhdr[bid];
		if (h == NOBID)
			continue;
		LoopMem *m = &lmem[lidx[h]];
		b = fn->rpo[bid];
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op == Onop)
				continue;
			if (isstore(i->op))
				licm_add_write(m, i->arg[1], storesz(i));
			else if (i->op == Oblit0) {
				assert(i + 1 < &b->ins[b->nins] && (i + 1)->op == Oblit1);
				licm_add_write(m, i->arg[1], abs(rsval((i + 1)->arg[0])));
				i++;
			} else if (i->op == Ocall) {
				m->clob_esc = 1;
				m->has_call = 1;
				m->calls |= b->freq * 3 >= fn->rpo[h]->freq;
			} else if (isatom(i->op) || isvstore(i->op) || isvload(i->op))
				m->clob_esc = 1;
			else if (i->op == Ovaarg || i->op == Ovastart)
				m->clob_all = 1;
		}
	}
	for (h = nblk; h-- > 0;) {
		if (lidx[h] == NOBID || lpar[h] == NOBID)
			continue;
		LoopMem *cm = &lmem[lidx[h]];
		LoopMem *pm = &lmem[lidx[lpar[h]]];
		pm->has_call |= cm->has_call;
		pm->calls |= cm->calls;
		pm->clob_esc |= cm->clob_esc;
		pm->clob_all |= cm->clob_all;
		if (!pm->clob_all)
			for (uint k = 0; k < cm->nw; k++)
				licm_add_write(pm, cm->w[k].addr, cm->w[k].sz);
	}

	/* 3. Register-pressure estimate per loop: live phis + virtual-tree
	 *    live-through count against target allocatable/callee-save budget. */
	live_in = alloc(nloops * sizeof live_in[0]);
	diff = alloc(nloops * sizeof diff[0]);
	limit = alloc(nloops * sizeof limit[0]);
	hoisted_reg = alloc(nloops * sizeof hoisted_reg[0]);
	hoisted_cnt = alloc(nloops * sizeof hoisted_cnt[0]);
	max_cnt = alloc(nloops * sizeof max_cnt[0]);

	for (h = 0; h < nblk; h++) {
		if (lidx[h] == NOBID)
			continue;
		uint li = lidx[h];
		for (phi = fn->rpo[h]->phi; phi; phi = phi->link)
			live_in[li][KBASE(phi->cls)]++;
	}
	{
		LoopUse *ubuf = vnew(0, sizeof ubuf[0], PHeap);
		for (int t = Tmp0; t < fn->ntmp; t++) {
			Tmp *tp = &fn->tmp[t];
			if (tp->nuse == 0 || tp->ndef == 0)
				continue;
			if (T.hreg && tp->def && tp->def->op == Oheap)
				continue;
			uint def_h = lhdr[tp->bid];
			int k = KBASE(tp->cls);
			uint nu = 0, last_uh = NOBID;
			for (uint ui = 0; ui < tp->nuse; ui++) {
				Use *u = &tp->use[ui];
				if (u->type == UPhi) {
					Phi *up = u->u.phi;
					for (uint a = 0; a < up->narg; a++) {
						if (!req(up->arg[a], TMP(t)))
							continue;
						uint uh = lhdr[up->blk[a]->id];
						if (uh == NOBID || uh == last_uh
						|| licm_in_loop(lpre_ord, lpost_ord, uh, def_h))
							continue;
						vgrow(&ubuf, nu + 1);
						ubuf[nu++] = (LoopUse){uh, lpre_ord[uh]};
						last_uh = uh;
					}
				} else {
					uint uh = lhdr[u->bid];
					if (uh == NOBID || uh == last_uh
					|| licm_in_loop(lpre_ord, lpost_ord, uh, def_h))
						continue;
					vgrow(&ubuf, nu + 1);
					ubuf[nu++] = (LoopUse){uh, lpre_ord[uh]};
					last_uh = uh;
				}
			}
			if (nu == 0)
				continue;
			if (nu > 1)
				licm_sort_uses(ubuf, nu);
			uint prev_h = NOBID;
			for (uint j = 0; j < nu; j++) {
				uint uh = ubuf[j].h;
				if (uh == prev_h)
					continue;
				uint stop = licm_loop_lca(def_h, uh, lpar,
					lpre_ord, lpost_ord, lidx, lup, logd);
				uint cut = stop;
				if (prev_h != NOBID) {
					uint c = licm_loop_lca(prev_h, uh, lpar,
						lpre_ord, lpost_ord, lidx, lup, logd);
					if (c != NOBID && (cut == NOBID || ldepth[c] > ldepth[cut]))
						cut = c;
				}
				diff[lidx[uh]][k]++;
				if (cut != NOBID)
					diff[lidx[cut]][k]--;
				prev_h = uh;
			}
		}
		vfree(ubuf);
	}
	for (h = nblk; h-- > 0;) {
		if (lidx[h] == NOBID)
			continue;
		uint li = lidx[h];
		live_in[li][0] += diff[li][0];
		live_in[li][1] += diff[li][1];
		if (lpar[h] != NOBID) {
			uint pli = lidx[lpar[h]];
			diff[pli][0] += diff[li][0];
			diff[pli][1] += diff[li][1];
		}
		int avail[2], head;
		if (lmem[li].has_call) {
			avail[0] = T.ngpr - T.nrglob - T.nrsave[0];
			avail[1] = T.nfpr - T.nrsave[1];
			head = 2;
		} else {
			avail[0] = T.ngpr - T.nrglob;
			avail[1] = T.nfpr;
			head = 4;
		}
		for (int k = 0; k < 2; k++) {
			limit[li][k] = avail[k] > head ? avail[k] - head : 0;
			max_cnt[li][k] = avail[k] > 0 ? (uint)avail[k] : 0;
		}
	}

	/* 4. Single forward RPO walk: hoist invariant, alias-free, trap-safe
	 *    loads (and pure ops that become invariant because of them) within
	 *    register-pressure bounds. */
	eff_bid = alloc(fn->ntmp * sizeof eff_bid[0]);
	hoist_loop = alloc(fn->ntmp * sizeof hoist_loop[0]);
	was_hoisted = alloc(fn->ntmp * sizeof was_hoisted[0]);
	for (int t = 0; t < fn->ntmp; t++) {
		eff_bid[t] = fn->tmp[t].bid;
		hoist_loop[t] = NOBID;
	}
	guar_blk = alloc(nblk * sizeof guar_blk[0]);
	for (n = 0; n < nblk; n++)
		guar_blk[n] = NOBID;

	/* the loop that a field of the context is read before, by the value that
	 * samenear() had of it: the next read of it there takes no register */
	field = alloc((nsameof + 1) * sizeof field[0]);
	for (n = 0; n < nsameof; n++)
		field[n] = NOBID;

	nhoisted = 0;
	for (bid = 0; bid < nblk; bid++) {
		b = fn->rpo[bid];
		uint cur_guar = guar_blk[bid];
		if (lidx[bid] != NOBID && cur_guar == NOBID)
			cur_guar = bid;

		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op == Onop || i->op == Odbgloc)
				continue;

			int is_addr = isaddrcopy(fn, i);
			if (!pinned_fn(fn, i) && !isload(i->op) && !is_addr) {
				if (rtype(i->to) == RTmp && !isreg(i->to)
				&& lhdr[bid] != NOBID
				&& !isreg(i->arg[0]) && !isreg(i->arg[1])) {
					uint b0 = rtype(i->arg[0]) == RTmp ? eff_bid[i->arg[0].val] : 0;
					uint b1 = rtype(i->arg[1]) == RTmp ? eff_bid[i->arg[1].val] : 0;
					if (fn->rpo[b0]->depth < fn->rpo[b1]->depth)
						b0 = b1;
					eff_bid[i->to.val] = b0;
					int dep_hoisted =
						(rtype(i->arg[0]) == RTmp && was_hoisted[i->arg[0].val])
						|| (rtype(i->arg[1]) == RTmp && was_hoisted[i->arg[1].val]);
					if (dep_hoisted) {
						Ins *d;
						int issum = i->op == Oadd && rtype(i->arg[1]) == RCon
							&& (d = fn->tmp[i->arg[0].val].def)
							&& (isaddrcopy(fn, d)
							|| (d->imm & LoadSame && isload(d->op)));
						uint best_h = NOBID;
						int k = KBASE(i->cls);
						int net = 1;
						if ((rtype(i->arg[0]) == RTmp && fn->tmp[i->arg[0].val].nuse == 1
						     && KBASE(fn->tmp[i->arg[0].val].cls) == k)
						|| (rtype(i->arg[1]) == RTmp && fn->tmp[i->arg[1].val].nuse == 1
						    && KBASE(fn->tmp[i->arg[1].val].cls) == k))
							net = 0;
						for (h = lhdr[bid]; h != NOBID; h = lpar[h]) {
							uint li = lidx[h];
							if (licm_in_loop(lpre_ord, lpost_ord, h, lhdr[b0]))
								break;
							uint pre = lpre[h];
							if (pre == NOBID)
								break;
							Blk *pb = fn->rpo[pre];
							if (pb->jmp.type != Jjmp
							&& !(pb->jmp.type == Jjnz && pb->s1 != pb->s2))
								break;
							/* one add, and a register that a call keeps */
							if (issum && (lmem[li].calls
							|| b->freq * 4 < fn->rpo[h]->freq))
								break;
							if (hoisted_cnt[li][k] >= max_cnt[li][k])
								break;
							if (net > 0 && live_in[li][k] + hoisted_reg[li][k] >= limit[li][k])
								break;
							if (!(lidx[pre] != NOBID && pb->nins == 0
							      && pb->jmp.type == Jjmp && pb->s1 == fn->rpo[h]))
								best_h = h;
						}
						if (best_h != NOBID) {
							hoist_loop[i->to.val] = best_h;
							eff_bid[i->to.val] = lpre[best_h];
							was_hoisted[i->to.val] = 1;
							nhoisted++;
							for (h = lhdr[bid]; ; h = lpar[h]) {
								uint li = lidx[h];
								hoisted_cnt[li][k]++;
								hoisted_reg[li][k] += net;
								if (h == best_h)
									break;
							}
						}
					}
				}
				continue;
			}

			if ((isload(i->op) || is_addr) && rtype(i->to) == RTmp && !isreg(i->to)
			&& lhdr[bid] != NOBID && !isreg(i->arg[0])
			&& (rtype(i->arg[0]) == RTmp
			    || (rtype(i->arg[0]) == RCon && fn->con[i->arg[0].val].type != CUndef))) {
				int no_trap = is_addr || licm_cannot_trap(fn, i);
				uint a_bid = rtype(i->arg[0]) == RTmp ? eff_bid[i->arg[0].val] : 0;
				uint best_h = NOBID;
				int k = KBASE(i->cls);
				int net = 1;
				uint *held = (uint)i->to.val < nsameof
					&& (is_addr || i->imm & LoadSame) ? &field[sameof[i->to.val]] : 0;
				if (k == 0 && rtype(i->arg[0]) == RTmp
				&& fn->tmp[i->arg[0].val].nuse == 1
				&& !(T.hreg && fn->tmp[i->arg[0].val].def
				     && fn->tmp[i->arg[0].val].def->op == Oheap))
					net = 0;

				for (h = lhdr[bid]; h != NOBID; h = lpar[h]) {
					uint li = lidx[h];
					if (licm_in_loop(lpre_ord, lpost_ord, h, lhdr[a_bid]))
						break;
					uint pre = lpre[h];
					if (pre == NOBID)
						break;
					Blk *pb = fn->rpo[pre];
					if (pb->jmp.type != Jjmp
					&& !(pb->jmp.type == Jjnz && pb->s1 != pb->s2))
						break;
					if (!no_trap
					&& (cur_guar == NOBID
					    || !licm_in_loop(lpre_ord, lpost_ord, cur_guar, h)))
						break;
					if (!is_addr && licm_may_write(fn, &lmem[li], i))
						break;
					/* a register for all of the loop must save
					 * enough reads */
					if (held && (b->freq * 4 < fn->rpo[h]->freq
					|| (lmem[li].calls && live_in[li][k]
						+ hoisted_reg[li][k] >= limit[li][k] / 2)))
						break;
					if (held && *held != NOBID
					&& licm_in_loop(lpre_ord, lpost_ord, *held, h)) {
						best_h = h;
						continue;
					}
					if (hoisted_cnt[li][k] >= max_cnt[li][k])
						break;
					/* what one instruction makes again may have
					 * the register that the others leave */
					heldlimit = lmem[li].calls ? limit[li][k]
						: T.ngpr - T.nrglob - 2;
					if (net > 0 && live_in[li][k] + hoisted_reg[li][k]
					>= (held ? heldlimit : limit[li][k]))
						break;
					/* Avoid splitting an empty outer-loop header coalesced with
					 * this inner loop header: placing hoisted loads there forces
					 * alignment NOPs inside the enclosing loop on every outer
					 * iteration (still allow climbing past it to an outer loop). */
					if (!(lidx[pre] != NOBID && pb->nins == 0
					      && pb->jmp.type == Jjmp && pb->s1 == fn->rpo[h]))
						best_h = h;
				}
				if (best_h != NOBID) {
					hoist_loop[i->to.val] = best_h;
					eff_bid[i->to.val] = lpre[best_h];
					was_hoisted[i->to.val] = 1;
					nhoisted++;
					for (h = lhdr[bid]; ; h = lpar[h]) {
						uint li = lidx[h];
						if (!held || *held == NOBID
						|| !licm_in_loop(lpre_ord, lpost_ord, *held, h)) {
							hoisted_cnt[li][k]++;
							hoisted_reg[li][k] += net;
						}
						if (h == best_h)
							break;
					}
					if (held && (*held == NOBID || ldepth[best_h] < ldepth[*held]))
						*held = best_h;
					if (!no_trap && cur_guar != NOBID
					&& ldepth[cur_guar] < ldepth[best_h])
						cur_guar = best_h;
				} else if (!no_trap)
					cur_guar = NOBID;
				continue;
			}

			if (!isalloc(i->op) && !ispar(i->op))
				cur_guar = NOBID;
		}

		if (cur_guar != NOBID && b->jmp.type == Jjmp && b->s1 && b->s1 != b) {
			uint sid = b->s1->id;
			if (sid > bid && licm_in_loop(lpre_ord, lpost_ord, cur_guar, lhdr[sid])
			&& (b->s1->npred == 1 || (lidx[sid] != NOBID && lpre[sid] == bid)))
				guar_blk[sid] = cur_guar;
		}
	}

	if (nhoisted == 0)
		return 0;

	/* Pull along any loop-internal pure address/operand chain (such as
	 * sink()-cloned address adds) needed by hoisted instructions in one
	 * reverse-RPO pass (O(I)). */
	for (bid = nblk; bid-- > 0;) {
		b = fn->rpo[bid];
		for (i = &b->ins[b->nins]; i-- > b->ins;) {
			if (rtype(i->to) != RTmp)
				continue;
			uint th = hoist_loop[i->to.val];
			if (th == NOBID)
				continue;
			for (int m = 0; m < 2; m++) {
				Ref arg = i->arg[m];
				if (rtype(arg) != RTmp || isreg(arg))
					continue;
				int at = arg.val;
				uint ab = fn->tmp[at].bid;
				if (!licm_in_loop(lpre_ord, lpost_ord, th, lhdr[ab]))
					continue;
				uint ah = hoist_loop[at];
				if (ah == NOBID || ldepth[th] < ldepth[ah]) {
					assert(fn->tmp[at].def && !pinned_fn(fn, fn->tmp[at].def));
					hoist_loop[at] = th;
				}
			}
		}
	}

	/* 5. Materialize dedicated preheaders on demand and move hoisted
	 *    instructions in RPO program order to the end of their target
	 *    preheader (after any stores already there). */
	loop_target = alloc(nblk * sizeof loop_target[0]);
	cfg_changed = 0;
	for (int t = 0; t < fn->ntmp; t++) {
		h = hoist_loop[t];
		if (h == NOBID || loop_target[h])
			continue;
		Blk *hb = fn->rpo[h];
		Blk *pb = fn->rpo[lpre[h]];
		if (pb->jmp.type == Jjmp && pb->s1 == hb)
			loop_target[h] = pb;
		else {
			Blk *ph = newblk();
			ph->name = strf(PFn, "licm.%u", h);
			ph->jmp.type = Jjmp;
			ph->s1 = hb;
			ph->s2 = 0;
			if (pb->weight >= 0 && hb->weight >= 0)
				ph->weight = pb->weight < hb->weight ? pb->weight : hb->weight;
			if (pb->s1 == hb)
				pb->s1 = ph;
			else {
				assert(pb->s2 == hb);
				pb->s2 = ph;
			}
			for (phi = hb->phi; phi; phi = phi->link)
				for (uint a = 0; a < phi->narg; a++)
					if (phi->blk[a] == pb)
						phi->blk[a] = ph;
			ph->link = pb->link;
			pb->link = ph;
			loop_target[h] = ph;
			cfg_changed = 1;
		}
	}
	for (bid = 0; bid < nblk; bid++) {
		b = fn->rpo[bid];
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (rtype(i->to) != RTmp)
				continue;
			h = hoist_loop[i->to.val];
			if (h == NOBID)
				continue;
			Blk *dst = loop_target[h];
			addins(&dst->ins, &dst->nins, i);
			*i = (Ins){.op = Onop};
		}
	}
	if (cfg_changed) {
		fillcfg(fn);
		filldom(fn);
		fillloop(fn);
	}
	for (b = fn->start; b; b = b->link) {
		for (phi = b->phi; phi; phi = phi->link)
			if (rtype(phi->to) == RTmp)
				fn->tmp[phi->to.val].bid = b->id;
		for (i = b->ins; i < &b->ins[b->nins]; i++)
			if (i->op != Onop && rtype(i->to) == RTmp) {
				fn->tmp[i->to.val].def = i;
				fn->tmp[i->to.val].bid = b->id;
			}
	}
	return 1;
}

/* requires use dom
 * maintains rpo pred dom use
 */
void
gcm(Fn *fn)
{
	Tmp *t;
	Phi *p, **pp, **phidef, **phiwl;
	uint bid, n, nphi, nphiwl, pi, *top;
	int has_loop;

	EarlyFrame *estk;
	uchar *held;
	LateFrame *lstk;

	filldepth(fn);
	has_loop = fillloop(fn);
	fillouter(fn);

	for (t=fn->tmp; t<&fn->tmp[fn->ntmp]; t++) {
		t->visit = 0;
		t->gcmbid = NOBID;
	}
	phidef = 0;
	phiwl = 0;
	nphi = nphiwl = 0;
	for (bid=0; bid<fn->nblk; bid++)
		for (p=fn->rpo[bid]->phi; p; p=p->link) {
			if (!phidef)
				phidef = alloc(fn->ntmp * sizeof phidef[0]);
			phidef[p->to.val] = p;
			nphi++;
		}
	if (nphi)
		phiwl = alloc(nphi * sizeof phiwl[0]);
	estk = alloc(fn->ntmp * sizeof estk[0]);
	held = alloc(fn->ntmp);
	for (bid=0; bid<fn->nblk; bid++)
		earlyblk(fn, bid, estk, held, phidef, phiwl, &nphiwl);
	/* ADCE: propagate liveness from effectful roots through phis on a
	 * worklist, then drop unreached phis (including dead loop rings) before
	 * late scheduling so dead rings neither survive nor constrain live LCAs. */
	for (pi=0; pi<nphiwl; pi++) {
		p = phiwl[pi];
		for (n=0; n<p->narg; n++)
			schedearly(fn, p->arg[n], estk, held, phidef, phiwl, &nphiwl);
	}
	if (nphiwl < nphi) {
		for (bid=0; bid<fn->nblk; bid++)
			for (pp=&fn->rpo[bid]->phi; *pp;)
				if (fn->tmp[(*pp)->to.val].gcmbid == NOBID) {
					(*pp)->narg = 0;
					*pp = (*pp)->link;
				} else
					pp = &(*pp)->link;
	}
	lstk = alloc(fn->ntmp * sizeof lstk[0]);
	top = filltop(fn);
	for (bid=0; bid<fn->nblk; bid++)
		lateblk(fn, bid, lstk, held, top);

	gcmmove(fn);
	int ntmp0 = fn->ntmp;
	curi = &insb[NIns];
	sink(fn);
	elimunused(fn);
	schedblk(fn);
	localcse(fn, ntmp0);
	nsameof = 0;
	filluse(fn);
	if (samenear(fn)) {
		elimunused(fn);
		filluse(fn);
	}
	/* two reads at an address that was computed twice are now two reads
	 * of one address */
	fillalias(fn);
	if (loadopt(fn, 0)) {
		filluse(fn);
		fillalias(fn);
	}
	if (storeopt(fn)) {
		elimunused(fn);
		filluse(fn);
		fillalias(fn);
	}
	n = 0;
	if (has_loop && licm_hoist_loads(fn)) {
		int ntmp1 = fn->ntmp;
		curi = &insb[NIns];
		sink(fn);
		elimunused(fn);
		schedblk(fn);
		localcse(fn, ntmp1);
		/* and before the loop a read can have one content */
		filluse(fn);
		fillalias(fn);
		n = loadopt(fn, 0);
	}
	for (Blk *b = fn->start; b; b = b->link)
		n |= groupconverts(b);
	if (n || nsameof)
		filluse(fn);
	addrback(fn);

	if (debug['G']) {
		fprintf(stderr, "\n> After GCM:\n");
		printfn(fn, stderr);
	}
}
