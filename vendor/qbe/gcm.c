#include "all.h"

#define NOBID (-1u)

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

static uint
schedearly(Fn *fn, Ref r, EarlyFrame *stk, Phi **phidef, Phi **phiwl, uint *nphiwl)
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
		nstk--;
	}
	return fn->tmp[r.val].gcmbid;
}

static void
earlyblk(Fn *fn, uint bid, EarlyFrame *stk, Phi **phidef, Phi **phiwl, uint *nphiwl)
{
	Blk *b;
	Ins *i;

	b = fn->rpo[bid];
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (isroot(fn, i)) {
			schedearly(fn, i->arg[0], stk, phidef, phiwl, nphiwl);
			schedearly(fn, i->arg[1], stk, phidef, phiwl, nphiwl);
		}
	schedearly(fn, b->jmp.arg, stk, phidef, phiwl, nphiwl);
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
schedlate(Fn *fn, Ref r, LateFrame *stk)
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
		if (t->def && !pinned_fn(fn, t->def))
			t->gcmbid = bestbid(fn, f->earlybid, latebid);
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
lateblk(Fn *fn, uint bid, LateFrame *stk)
{
	Blk *b;
	Phi **pp;
	Ins *i;
	int changed = 0;

	b = fn->rpo[bid];
	for (pp=&b->phi; *(pp);)
		if (schedlate(fn, (*pp)->to, stk) == NOBID) {
			(*pp)->narg = 0; /* mark unused */
			*pp = (*pp)->link; /* remove phi */
			changed = 1;
		} else
			pp = &(*pp)->link;

	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (pinned_fn(fn, i))
			schedlate(fn, i->to, stk);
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
static void
groupconverts(Blk *b)
{
	enum { Max = 192 };
	Ins sorted[Max];
	unsigned char early[Max] = {0};
	uint n, j, a, count, dst;
	int dk, dc;
	Ref r;

	if (b->loop <= 1 || b->nins > Max)
		return;
	count = 0;
	for (n=0; n<b->nins; n++) {
		Ins *i = &b->ins[n];
		if (i->op == Oswtof && i->cls == Kd) {
			early[n] = 1;
			count++;
		}
		if (isstore(i->op) || isvstore(i->op) || isvload(i->op) || i->op == Ocall)
			return;
		/* Only reorder virtual temporaries: a physical register may be
		 * defined more than once, so the def search below would be unsound. */
		if (isreg(i->to) || isreg(i->arg[0]) || isreg(i->arg[1]))
			return;
	}
	if (count < 2 || count > 4)
		return;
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
						return;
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

static void
elimsunk(Fn *fn)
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
		if (i && i->op != Onop && !pinned_fn(fn, i) && tmp[t].nuse == 0)
			wl[nw++] = t;
	}
	while (nw > 0) {
		Ref args[2];
		t = wl[--nw];
		i = tmp[t].def;
		if (!i || i->op == Onop || pinned_fn(fn, i) || tmp[t].nuse != 0)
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
					if (di && di->op != Onop && !pinned_fn(fn, di))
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
	Ins *ins;
} LceEnt;

/* Same-block local CSE after GCM/sink/schedblk (as in LLVM EarlyCSE restricted
 * to a single basic block), for the duplicates that hoisting makes, such as
 * repeated heap-base additions from sibling branches. It is a trade: the first
 * result now lives to the uses of the second, which takes one more register
 * between them where the operands live on as well. hd's bench programs run
 * faster with it. O(I + P). */
static void
localcse(Fn *fn, int ntmp0)
{
	Blk *b;
	Phi *p;
	Ins *i, *e, *w;
	Ref *rep;
	LceEnt *tbl;
	uint bid, maxins, cap, mask, h, a;
	uint32_t gen;
	int any;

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
		w = b->ins;
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op == Onop)
				continue;
			if (any) {
				i->arg[0] = lcerep(rep, i->arg[0]);
				i->arg[1] = lcerep(rep, i->arg[1]);
			}
			if (i->op != Ocopy && !pinned_fn(fn, i)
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
						tbl[h].gen = gen;
						tbl[h].ins = w;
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

/* requires use dom
 * maintains rpo pred dom
 * breaks use
 */
void
gcm(Fn *fn)
{
	Tmp *t;
	Phi *p, **pp, **phidef, **phiwl;
	uint bid, n, nphi, nphiwl, pi;

	EarlyFrame *estk;
	LateFrame *lstk;

	filldepth(fn);
	fillloop(fn);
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
	for (bid=0; bid<fn->nblk; bid++)
		earlyblk(fn, bid, estk, phidef, phiwl, &nphiwl);
	/* ADCE: propagate liveness from effectful roots through phis on a
	 * worklist, then drop unreached phis (including dead loop rings) before
	 * late scheduling so dead rings neither survive nor constrain live LCAs. */
	for (pi=0; pi<nphiwl; pi++) {
		p = phiwl[pi];
		for (n=0; n<p->narg; n++)
			schedearly(fn, p->arg[n], estk, phidef, phiwl, &nphiwl);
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
	for (bid=0; bid<fn->nblk; bid++)
		lateblk(fn, bid, lstk);

	gcmmove(fn);
	int ntmp0 = fn->ntmp;
	curi = &insb[NIns];
	sink(fn);
	elimsunk(fn);
	schedblk(fn);
	localcse(fn, ntmp0);
	for (Blk *b = fn->start; b; b = b->link)
		groupconverts(b);
	
	if (debug['G']) {
		fprintf(stderr, "\n> After GCM:\n");
		printfn(fn, stderr);
	}
}
