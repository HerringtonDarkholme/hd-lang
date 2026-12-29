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
	|| (!fn->traps && (isload(i->op) || isdivwl(i)));
}

typedef struct {
	uint tid;
	uchar stage;
} EarlyFrame;

static uint
schedearly(Fn *fn, Ref r, EarlyFrame *stk)
{
	Tmp *t, *ct;
	Blk *b;
	Ins *i;
	Ref arg;
	uint nstk, b0, b1;

	if (rtype(r) != RTmp)
		return 0;

	t = &fn->tmp[r.val];
	if (t->gcmbid != NOBID)
		return t->gcmbid;

	if (!t->def) {
		/* phis do not move */
		t->gcmbid = t->bid;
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
earlyblk(Fn *fn, uint bid, EarlyFrame *stk)
{
	Blk *b;
	Phi *p;
	Ins *i;
	uint n;

	b = fn->rpo[bid];
	for (p=b->phi; p; p=p->link)
		for (n=0; n<p->narg; n++)
			schedearly(fn, p->arg[n], stk);
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (pinned_fn(fn, i)) {
			schedearly(fn, i->arg[0], stk);
			schedearly(fn, i->arg[1], stk);
		}
	schedearly(fn, b->jmp.arg, stk);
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

/* Whether sinking def d from a lower loop depth into a deeper loop block b
 * for an address operand is expected to fold into the target's addressing mode
 * (avoiding undoing LICM on unfoldable ops like Omul or out-of-range offsets). */
static int
can_sink_into_loop(Fn *fn, Ins *d, Ins *use_ins)
{
	int sz = 8;
	Con *c = 0;

	if (d->cls != Kl)
		return 0;
	if (isload(use_ins->op))
		sz = loadsz(use_ins);
	else if (isstore(use_ins->op))
		sz = storesz(use_ins);
	if (d->op == Oadd || d->op == Osub) {
		if (rtype(d->arg[1]) == RCon)
			c = &fn->con[d->arg[1].val];
		else if (d->op == Oadd && rtype(d->arg[0]) == RCon)
			c = &fn->con[d->arg[0].val];
		if (c) {
			int64_t off;
			if (c->type != CBits)
				return !T.arm64;
			off = c->bits.i;
			if (d->op == Osub)
				off = -(uint64_t)off;
			if (T.arm64) {
				if (off >= 0 && off <= (int64_t)4095 * sz && (off % sz) == 0)
					return 1;
				if (off >= -256 && off < 0)
					return 1;
				return 0;
			}
			return off >= INT32_MIN && off <= INT32_MAX;
		}
		/* base + index folds into [base, idx] when single-use (so elimsunk
		 * deletes the hoisted add instead of extending both operands' live ranges). */
		return d->op == Oadd && fn->tmp[d->to.val].nuse <= 1;
	}
	return 0;
}

/* =========================================================================
 * Loop-Invariant Load Hoisting (hoistloads)
 *
 * Follows LLVM's LoopInfoBase::analyze (O((V+E) alpha(V)) bottom-up natural
 * loop discovery via union-find, strictly iterative) + LLVM LICM
 * (innermost-to-outermost hoisting with guaranteed-entry preheader creation
 * and O(1) per-query alias/effect verification via 16-byte-granule byte-mask
 * hash tables with small-to-large merging).
 * ========================================================================= */

typedef struct {
	int base;
	int64_t gran; /* floor(offset / 16) */
	uint16_t mask; /* bit b set => byte (gran*16 + b) written */
	uchar type;   /* Alias.type (ALoc, AUnk, ASym, ACon) */
	uchar heap;   /* Alias.heap (HNone, HBase, HPos, HIn) */
	uchar used;
} StoreGran;

typedef struct {
	uchar state; /* 0 = empty, 1 = single (type, heap, base), 2 = wild */
	uchar type;
	uchar heap;
	int base;
} RegionWrite;

typedef struct {
	uint hdr;          /* header rpo id */
	int parent;        /* parent loop index, or -1 */
	int first_child;   /* child loop linked list */
	int next_sib;
	uint pre, post;    /* Euler tour over loop tree for O(1) in_loop */
	Blk *prehdr;       /* dedicated guaranteed-entry preheader, lazily found/created */
	int *blks;         /* direct blocks in RPO order (header first) */
	uint nblks;
	uint capblks;
	StoreGran *gtab;   /* open-addressed 16-byte-granule byte-mask table */
	uint gcap;
	uint gn;
	RegionWrite rw_heap; /* non-ALoc stores that may write MemHeap */
	RegionWrite rw_meta; /* non-ALoc stores that may write MemMeta */
	uchar irred;
	uchar has_call;
	uchar has_atom_blit;
	uchar wild_hbase_neg; /* non-HBase/non-ALoc store that may alias HBase < 0 */
	uint nhoisted_gpr;
	uint nhoisted_fpr;
} LoopInfo;

static inline int64_t
gran16(int64_t off)
{
	if (off >= 0)
		return off / 16;
	if (off == INT64_MIN)
		return INT64_MIN / 16;
	return -(((-off - 1) / 16) + 1);
}

static inline uint
gran_hash(int base, int64_t gran, uchar type, uchar heap)
{
	uint64_t h = (uint64_t)(uint)base * 2654435761ULL;
	h ^= (uint64_t)gran * 11400714819323198485ULL;
	h ^= ((uint64_t)type << 17) ^ ((uint64_t)heap << 29);
	h ^= h >> 33;
	return (uint)h;
}

static void
gran_grow(LoopInfo *L, uint need)
{
	uint ncap = L->gcap ? L->gcap : 16;
	StoreGran *ntab;

	while (ncap < need * 2)
		ncap *= 2;
	ntab = alloc(ncap * sizeof ntab[0]);
	for (uint k = 0; k < L->gcap; k++) {
		if (!L->gtab[k].used)
			continue;
		StoreGran *e = &L->gtab[k];
		uint idx = gran_hash(e->base, e->gran, e->type, e->heap) & (ncap - 1);
		while (ntab[idx].used)
			idx = (idx + 1) & (ncap - 1);
		ntab[idx] = *e;
	}
	L->gtab = ntab;
	L->gcap = ncap;
}

static void
gran_add(LoopInfo *L, int base, int64_t gran, uchar type, uchar heap, uint16_t mask)
{
	if (L->gn * 2 >= L->gcap)
		gran_grow(L, L->gn + 1);
	uint idx = gran_hash(base, gran, type, heap) & (L->gcap - 1);
	for (;;) {
		StoreGran *e = &L->gtab[idx];
		if (!e->used) {
			*e = (StoreGran){
				.base = base, .gran = gran, .mask = mask,
				.type = type, .heap = heap, .used = 1,
			};
			L->gn++;
			return;
		}
		if (e->base == base && e->gran == gran
		&& e->type == type && e->heap == heap) {
			e->mask |= mask;
			return;
		}
		idx = (idx + 1) & (L->gcap - 1);
	}
}

static uint16_t
gran_query(const LoopInfo *L, int base, int64_t gran, uchar type, uchar heap)
{
	if (!L->gcap)
		return 0;
	uint idx = gran_hash(base, gran, type, heap) & (L->gcap - 1);
	for (;;) {
		const StoreGran *e = &L->gtab[idx];
		if (!e->used)
			return 0;
		if (e->base == base && e->gran == gran
		&& e->type == type && e->heap == heap)
			return e->mask;
		idx = (idx + 1) & (L->gcap - 1);
	}
}

static void
rw_record(RegionWrite *rw, uchar type, uchar heap, int base)
{
	if (rw->state == 0) {
		rw->state = 1;
		rw->type = type;
		rw->heap = heap;
		rw->base = base;
	} else if (rw->state == 1
	&& (rw->type != type || rw->heap != heap || rw->base != base)) {
		rw->state = 2;
	}
}

static void
rw_merge(RegionWrite *dst, const RegionWrite *src)
{
	if (src->state == 0 || dst->state == 2)
		return;
	if (src->state == 2) {
		dst->state = 2;
		return;
	}
	rw_record(dst, src->type, src->heap, src->base);
}

static inline int
alias_key_base(const Alias *a)
{
	if (a->type == ASym)
		return (int)a->u.sym.id;
	if (a->type == ACon)
		return 0;
	return a->base;
}

static int
uf_find(int *uf, int x)
{
	int r = x, next;

	while (uf[r] != r)
		r = uf[r];
	while (uf[x] != r) {
		next = uf[x];
		uf[x] = r;
		x = next;
	}
	return r;
}

static inline int
blk_in_loop(const int *bloop, const LoopInfo *li, uint bid, int lidx)
{
	int bl = bloop[bid];

	if (bl < 0)
		return 0;
	return li[lidx].pre <= li[bl].pre && li[bl].post <= li[lidx].post;
}

static void
fix_alias_slots(Fn *fn, Tmp *old_tmp)
{
	int t;

	if (fn->tmp == old_tmp)
		return;
	for (t = 0; t < fn->ntmp; t++)
		if (fn->tmp[t].alias.slot)
			fn->tmp[t].alias.slot = &fn->tmp[fn->tmp[t].alias.base].alias;
}

static void
gran_add_range(LoopInfo *L, int base, uchar type, uchar heap, int64_t off, int sz, int *overflow)
{
	if (sz <= 0 || sz > 16 || off > INT64_MAX - sz) {
		*overflow = 1;
		return;
	}
	int64_t g0 = gran16(off);
	int64_t g1 = gran16(off + sz - 1);
	int b0 = (int)(off - g0 * 16);
	if (g0 == g1) {
		uint16_t m = (uint16_t)(((1u << sz) - 1u) << b0);
		gran_add(L, base, g0, type, heap, m);
	} else {
		int lo = 16 - b0;
		int hi = sz - lo;
		uint16_t m0 = (uint16_t)(((1u << lo) - 1u) << b0);
		uint16_t m1 = (uint16_t)((1u << hi) - 1u);
		gran_add(L, base, g0, type, heap, m0);
		gran_add(L, base, g1, type, heap, m1);
	}
}

static int
gran_overlaps(const LoopInfo *L, int base, uchar type, uchar heap, int64_t off, int sz)
{
	if (sz <= 0 || sz > 16 || off > INT64_MAX - sz)
		return 1;
	int64_t g0 = gran16(off);
	int64_t g1 = gran16(off + sz - 1);
	int b0 = (int)(off - g0 * 16);
	if (g0 == g1) {
		uint16_t m = (uint16_t)(((1u << sz) - 1u) << b0);
		return (gran_query(L, base, g0, type, heap) & m) != 0;
	}
	int lo = 16 - b0;
	int hi = sz - lo;
	uint16_t m0 = (uint16_t)(((1u << lo) - 1u) << b0);
	uint16_t m1 = (uint16_t)((1u << hi) - 1u);
	return (gran_query(L, base, g0, type, heap) & m0) != 0
		|| (gran_query(L, base, g1, type, heap) & m1) != 0;
}

static void
loop_record_store(Fn *fn, LoopInfo *L, Ref addr, int sz, uchar imm)
{
	Alias a;
	int ovf = 0;

	getalias(&a, addr, fn);
	if (a.type == ALoc) {
		/* Non-escaping stack local: never aliases any non-ALoc address. */
		gran_add_range(L, a.base, ALoc, HNone, a.offset, sz, &ovf);
		if (ovf)
			L->has_atom_blit = 1;
		return;
	}
	int kb = alias_key_base(&a);
	int may_heap = !(imm & MemMeta);
	int may_meta = !(imm & MemHeap);
	/* Track whether this store can alias negative HBase (VMctx/globals). */
	if (may_meta) {
		if (a.heap == HBase && a.offset >= 0) {
			/* heap + off>=0 cannot alias HBase < 0 */
		} else if (a.heap == HIn && a.offset >= 0) {
			/* heap + extuw + off>=0 cannot alias HBase < 0 */
		} else if (a.heap == HBase && a.offset < 0) {
			/* exact negative HBase store: tracked in granule table below */
		} else {
			L->wild_hbase_neg = 1;
		}
	}
	if (a.heap == HIn || a.type == AEsc) {
		if (may_heap)
			L->rw_heap.state = 2;
		if (may_meta)
			L->rw_meta.state = 2;
		return;
	}
	gran_add_range(L, kb, (uchar)a.type, (uchar)a.heap, a.offset, sz, &ovf);
	if (ovf) {
		if (may_heap)
			L->rw_heap.state = 2;
		if (may_meta)
			L->rw_meta.state = 2;
		if (may_meta)
			L->wild_hbase_neg = 1;
		return;
	}
	if (may_heap)
		rw_record(&L->rw_heap, (uchar)a.type, (uchar)a.heap, kb);
	if (may_meta)
		rw_record(&L->rw_meta, (uchar)a.type, (uchar)a.heap, kb);
}

static int
rw_clobbers(const RegionWrite *rw, const Alias *a, int kb)
{
	if (rw->state == 0)
		return 0;
	if (rw->state == 2)
		return 1;
	/* A single (type, heap, base) wrote to this region: no cross-base alias
	 * if it matches our exact (type, heap, base) (checked via granule table). */
	if (rw->type == (uchar)a->type && rw->heap == (uchar)a->heap && rw->base == kb)
		return 0;
	return 1;
}

static int
loop_clobbers_load(Fn *fn, const LoopInfo *L, Ins *ld)
{
	int lsz;
	Alias a;

	if (ld->imm & LoadInvar)
		return 0;
	if (L->has_call || L->has_atom_blit)
		return 1;
	lsz = loadsz(ld);
	getalias(&a, ld->arg[0], fn);
	if (a.type == ALoc)
		return gran_overlaps(L, a.base, ALoc, HNone, a.offset, lsz);
	if ((ld->imm & MemMeta) && L->rw_meta.state == 0)
		return 0;
	if ((ld->imm & MemHeap) && L->rw_heap.state == 0)
		return 0;
	int kb = alias_key_base(&a);
	if (a.heap == HBase && a.offset < 0 && a.offset <= -(int64_t)lsz) {
		if (L->wild_hbase_neg)
			return 1;
		return gran_overlaps(L, kb, (uchar)a.type, HBase, a.offset, lsz);
	}
	if (a.heap == HIn || a.type == AEsc)
		return 1;
	if ((ld->imm & MemMeta) && rw_clobbers(&L->rw_meta, &a, kb))
		return 1;
	if ((ld->imm & MemHeap) && rw_clobbers(&L->rw_heap, &a, kb))
		return 1;
	if (!(ld->imm & MemRegionMask)
	&& (rw_clobbers(&L->rw_heap, &a, kb) || rw_clobbers(&L->rw_meta, &a, kb)))
		return 1;
	return gran_overlaps(L, kb, (uchar)a.type, (uchar)a.heap, a.offset, lsz);
}

static int
is_trapping_or_eff(Fn *fn, Ins *i)
{
	if (i->op == Onop || i->op == Odbgloc)
		return 0;
	if (i->op == Ocall || isstore(i->op) || isvstore(i->op)
	|| isvload(i->op) || isatom(i->op) || i->op == Oblit0
	|| i->op == Oblit1 || i->op == Ovastart || i->op == Ovaarg)
		return 1;
	if (isload(i->op))
		return !(i->imm & LoadNoTrap);
	if (isdivwl(i))
		return pinned_fn(fn, i);
	return 0;
}

typedef struct {
	int tid;
	uchar stage;
} PureFrame;

/* Collect all pure (non-pinned) instructions inside loop lidx needed to
 * compute r, in post-order (def-before-use), with no chain-length cap.
 * Uses an epoch-stamped visited array (0..epoch-1 unvisited, epoch on-stack,
 * epoch+1 verified invariant & emitted, loop_bad proven loop-variant) so each
 * temp in the loop is explored at most once. */
static int
collect_pure_chain(Fn *fn, Ref r, const int *bloop, const LoopInfo *li, int lidx,
	PureFrame *stk, int *out, uint *nout, uint *vis, int orig_ntmp,
	uint *pepoch, uint loop_bad)
{
	uint nstk = 0, on_stk, done;
	Tmp *t;
	Ins *d;

	*nout = 0;
	if (rtype(r) != RTmp)
		return 1;
	if (isreg(r))
		return 0;
	t = &fn->tmp[r.val];
	if (t->bid == NOBID || !blk_in_loop(bloop, li, t->bid, lidx))
		return 1;
	if ((int)r.val >= orig_ntmp)
		return 0;
	if (vis[r.val] == loop_bad)
		return 0;
	if (!t->def || pinned_fn(fn, t->def) || t->def->op == Onop) {
		vis[r.val] = loop_bad;
		return 0;
	}

	on_stk = *pepoch;
	done = on_stk + 1;
	*pepoch += 2;

	vis[r.val] = on_stk;
	stk[nstk++] = (PureFrame){(int)r.val, 0};
	while (nstk) {
		int tid = stk[nstk - 1].tid;
		uchar st = stk[nstk - 1].stage;
		d = fn->tmp[tid].def;
		if (st < 2) {
			Ref a = d->arg[st];
			stk[nstk - 1].stage = st + 1;
			if (rtype(a) != RTmp)
				continue;
			if (isreg(a))
				goto fail;
			t = &fn->tmp[a.val];
			if (t->bid == NOBID || !blk_in_loop(bloop, li, t->bid, lidx))
				continue;
			if ((int)a.val >= orig_ntmp)
				goto fail;
			if (vis[a.val] == done)
				continue;
			if (vis[a.val] == on_stk || vis[a.val] == loop_bad)
				goto fail;
			if (!t->def || pinned_fn(fn, t->def) || t->def->op == Onop) {
				vis[a.val] = loop_bad;
				goto fail;
			}
			vis[a.val] = on_stk;
			stk[nstk++] = (PureFrame){(int)a.val, 0};
			continue;
		}
		nstk--;
		vis[tid] = done;
		out[(*nout)++] = tid;
	}
	return 1;
fail:
	while (nstk) {
		vis[stk[--nstk].tid] = loop_bad;
	}
	*nout = 0;
	return 0;
}

/* Obtain or lazily create a guaranteed-entry preheader for loop lidx.
 * Sets *cfg_changed = 1 when a new block is inserted. */
static Blk *
get_preheader(Fn *fn, LoopInfo *li, int lidx, int *bloop, Blk **allblks,
	Blk **prev_link, uint *pnext_bid, int *cfg_changed)
{
	LoopInfo *L = &li[lidx];
	Blk *H = allblks[L->hdr];
	Blk *P, *Q, *out_single = 0;
	uint nout = 0, p, k;
	Phi *phi;

	if (L->prehdr)
		return L->prehdr;

	for (p = 0; p < H->npred; p++) {
		Q = H->pred[p];
		if (!blk_in_loop(bloop, li, Q->id, lidx)) {
			if (nout == 0)
				out_single = Q;
			nout++;
		}
	}
	if (nout == 0)
		return 0;

	/* Reuse existing single unconditional preheader if available. */
	if (nout == 1 && out_single->jmp.type == Jjmp
	&& out_single->s1 == H && !out_single->s2) {
		L->prehdr = out_single;
		return out_single;
	}

	/* Create a dedicated guaranteed-entry preheader P right before H so it
	 * naturally falls through into the loop header. O(1) via prev_link[]. */
	P = newblk();
	P->name = objmode ? H->name : strf(PFn, "%s_ph", H->name);
	P->id = (*pnext_bid)++;
	P->jmp.type = Jjmp;
	P->s1 = H;
	P->loop = L->parent >= 0 ? allblks[li[L->parent].hdr]->loop : 1;
	{
		Blk *prev = prev_link[H->id];
		qbe_tls_preheader_steps++;
		if (prev) {
			P->link = H;
			prev->link = P;
			prev_link[P->id] = prev;
			prev_link[H->id] = P;
		} else {
			Blk *after = fn->start->link;
			P->link = after;
			fn->start->link = P;
			prev_link[P->id] = fn->start;
			if (after)
				prev_link[after->id] = P;
		}
	}
	fn->nblk++;
	allblks[P->id] = P;
	bloop[P->id] = L->parent;
	*cfg_changed = 1;

	/* Redirect all outside predecessors of H to P. */
	for (p = 0; p < H->npred; p++) {
		Q = H->pred[p];
		if (blk_in_loop(bloop, li, Q->id, lidx))
			continue;
		if (Q->s1 == H)
			Q->s1 = P;
		if (Q->s2 == H)
			Q->s2 = P;
		if (Q->jmp.type == Jjtbl) {
			for (k = 0; k < Q->njtbl; k++)
				if (Q->jtbl[k] == H)
					Q->jtbl[k] = P;
		}
	}

	/* Update H's phis to take their outside inputs via P. */
	for (phi = H->phi; phi; phi = phi->link) {
		uint n_out = 0;
		Ref same = R;
		int all_same = 1;

		for (p = 0; p < phi->narg; p++) {
			if (!blk_in_loop(bloop, li, phi->blk[p]->id, lidx)) {
				if (n_out == 0)
					same = phi->arg[p];
				else if (!req(same, phi->arg[p]))
					all_same = 0;
				n_out++;
			}
		}
		if (n_out == 0)
			continue;
		if (all_same) {
			uint w = 0;
			for (p = 0; p < phi->narg; p++) {
				if (blk_in_loop(bloop, li, phi->blk[p]->id, lidx)) {
					phi->blk[w] = phi->blk[p];
					phi->arg[w] = phi->arg[p];
					w++;
				}
			}
			vgrow(&phi->blk, w + 1);
			vgrow(&phi->arg, w + 1);
			phi->blk[w] = P;
			phi->arg[w] = same;
			phi->narg = w + 1;
		} else {
			Phi *np = alloc(sizeof *np);
			Tmp *old_tmp = fn->tmp;
			Ref r = newtmp("ph", phi->cls, fn);
			fix_alias_slots(fn, old_tmp);
			fn->tmp[r.val].bid = P->id;
			fn->tmp[r.val].def = 0;
			fn->tmp[r.val].alias = (Alias){.type = AUnk, .base = (int)r.val};
			np->to = r;
			np->cls = phi->cls;
			np->narg = n_out;
			np->blk = vnew(n_out, sizeof np->blk[0], PFn);
			np->arg = vnew(n_out, sizeof np->arg[0], PFn);
			uint oi = 0, w = 0;
			for (p = 0; p < phi->narg; p++) {
				if (blk_in_loop(bloop, li, phi->blk[p]->id, lidx)) {
					phi->blk[w] = phi->blk[p];
					phi->arg[w] = phi->arg[p];
					w++;
				} else {
					np->blk[oi] = phi->blk[p];
					np->arg[oi] = phi->arg[p];
					oi++;
				}
			}
			np->link = P->phi;
			P->phi = np;
			vgrow(&phi->blk, w + 1);
			vgrow(&phi->arg, w + 1);
			phi->blk[w] = P;
			phi->arg[w] = r;
			phi->narg = w + 1;
		}
	}

	/* If P lies inside a parent loop, register P in the parent loop's block list
	 * so the parent loop can hoist invariants out of P as well. */
	if (L->parent >= 0) {
		LoopInfo *PL = &li[L->parent];
		if (PL->nblks == PL->capblks) {
			uint nc = PL->capblks ? PL->capblks * 2 : 8;
			int *nb = alloc(nc * sizeof nb[0]);
			if (PL->nblks)
				memcpy(nb, PL->blks, PL->nblks * sizeof nb[0]);
			PL->blks = nb;
			PL->capblks = nc;
		}
		PL->blks[PL->nblks++] = (int)P->id;
	}

	L->prehdr = P;
	return P;
}

static void
refresh_blk_defs(Fn *fn, Blk *b)
{
	uint k;

	for (k = 0; k < b->nins; k++) {
		Ins *i = &b->ins[k];
		if (i->op != Onop && !req(i->to, R) && rtype(i->to) == RTmp) {
			fn->tmp[i->to.val].def = i;
			fn->tmp[i->to.val].bid = b->id;
		}
	}
}

/* Hoist loop-invariant loads (and their pure address chains) out of natural
 * loops, innermost-to-outermost. Returns:
 *   0 = no change, 1 = instructions moved (CFG intact), 2 = preheader(s) added. */
int
hoistloads(Fn *fn)
{
	uint nblk = fn->nblk, n, p, nloops = 0, next_bid;
	int *uf, *bloop, *hdr_to_loop;
	uint *stk;
	LoopInfo *li;
	Blk **allblks;
	int any_back = 0, changed = 0, cfg_changed = 0;

	if (nblk <= 1)
		return 0;

	/* Fast path: skip loop analysis if there are no backedges at all. */
	for (n = 0; n < nblk; n++) {
		Blk *b = fn->rpo[n];
		for (p = 0; p < b->npred; p++)
			if (b->pred[p]->id >= n && dom(b, b->pred[p])) {
				any_back = 1;
				break;
			}
		if (any_back)
			break;
	}
	if (!any_back)
		return 0;

	/* Step 1: Bottom-up natural loop discovery (LLVM LoopInfoBase::analyze). */
	uf = alloc(nblk * sizeof uf[0]);
	hdr_to_loop = alloc(nblk * sizeof hdr_to_loop[0]);
	stk = alloc(nblk * sizeof stk[0]);
	li = alloc(nblk * sizeof li[0]);
	for (n = 0; n < nblk; n++) {
		uf[n] = (int)n;
		hdr_to_loop[n] = -1;
	}

	/* bloop, allblks, and prev_link sized for nblk + at most nblk preheaders. */
	bloop = alloc(2 * nblk * sizeof bloop[0]);
	allblks = alloc(2 * nblk * sizeof allblks[0]);
	Blk **prev_link = alloc(2 * nblk * sizeof prev_link[0]);
	for (n = 0; n < nblk; n++) {
		bloop[n] = -1;
		allblks[n] = fn->rpo[n];
	}
	for (n = nblk; n < 2 * nblk; n++) {
		bloop[n] = -1;
		allblks[n] = 0;
	}
	for (Blk *b = fn->start; b && b->link; b = b->link) {
		prev_link[b->link->id] = b;
		qbe_tls_preheader_steps++;
	}

	for (n = nblk; n-- > 0;) {
		Blk *H = fn->rpo[n];
		uint nstk = 0;
		for (p = 0; p < H->npred; p++) {
			Blk *P = H->pred[p];
			if (P->id >= n && dom(H, P)) {
				if (P != H)
					stk[nstk++] = P->id;
			}
		}
		if (nstk == 0) {
			/* Check self-loop */
			int self = 0;
			for (p = 0; p < H->npred; p++)
				if (H->pred[p] == H) {
					self = 1;
					break;
				}
			if (!self)
				continue;
		}
		int lidx = (int)nloops++;
		LoopInfo *L = &li[lidx];
		memset(L, 0, sizeof *L);
		L->hdr = n;
		L->parent = -1;
		L->first_child = -1;
		L->next_sib = -1;
		hdr_to_loop[n] = lidx;
		bloop[n] = lidx;

		while (nstk) {
			uint x = stk[--nstk];
			int r = uf_find(uf, (int)x);
			if (r == (int)n)
				continue;
			if (!dom(H, fn->rpo[r])) {
				L->irred = 1;
				continue;
			}
			if (bloop[r] == -1) {
				bloop[r] = lidx;
			} else {
				int sub = hdr_to_loop[r];
				assert(sub >= 0);
				li[sub].parent = lidx;
				li[sub].next_sib = L->first_child;
				L->first_child = sub;
				if (li[sub].irred)
					L->irred = 1;
			}
			uf[r] = (int)n;
			Blk *rb = fn->rpo[r];
			for (p = 0; p < rb->npred; p++) {
				uint pid = rb->pred[p]->id;
				if (pid != n)
					stk[nstk++] = pid;
			}
		}
	}
	if (nloops == 0)
		return 0;

	/* Euler tour over loop tree for O(1) blk_in_loop(). */
	{
		typedef struct { int lidx; int child; } TourFrame;
		TourFrame tstk_buf[64];
		TourFrame *tstk = nloops <= 64
			? tstk_buf : alloc(nloops * sizeof *tstk);
		uint timer = 0;
		for (uint i = 0; i < nloops; i++) {
			if (li[i].parent >= 0)
				continue;
			uint top = 0;
			tstk[top++] = (TourFrame){(int)i, li[i].first_child};
			li[i].pre = timer++;
			while (top) {
				int cur = tstk[top - 1].lidx;
				int ch = tstk[top - 1].child;
				if (ch >= 0) {
					tstk[top - 1].child = li[ch].next_sib;
					li[ch].pre = timer++;
					tstk[top++] = (TourFrame){ch, li[ch].first_child};
				} else {
					li[cur].post = timer++;
					top--;
				}
			}
		}
	}

	/* Populate each loop's direct blocks in RPO order (header first). */
	for (n = 0; n < nblk; n++) {
		int lidx = bloop[n];
		if (lidx < 0)
			continue;
		LoopInfo *L = &li[lidx];
		if (L->nblks == L->capblks) {
			uint nc = L->capblks ? L->capblks * 2 : 8;
			int *nb = alloc(nc * sizeof nb[0]);
			if (L->nblks)
				memcpy(nb, L->blks, L->nblks * sizeof nb[0]);
			L->blks = nb;
			L->capblks = nc;
		}
		L->blks[L->nblks++] = (int)n;
	}

	/* Step 2 & 3 (fused bottom-up, innermost-to-outermost):
	 * Summarize each loop's memory effects (consuming children's granule tables
	 * via small-to-large swap for O(N log N) worst-case total merges), then hoist
	 * loop-invariant loads into guaranteed-entry preheaders (which are registered
	 * in parent->blks before parent runs).
	 *
	 * Register-pressure budget: cap hoisted live-ins per loop to half the
	 * target's register file (T.ngpr / 2 GPRs, T.nfpr / 2 FPRs), reserving the
	 * other half for loop induction variables, pointers, and scratch temps so
	 * hoisting does not induce spill traffic inside the loop. */
	{
		int orig_ntmp = fn->ntmp;
		PureFrame *pstk = alloc((size_t)orig_ntmp * sizeof pstk[0]);
		int *pchain = alloc((size_t)orig_ntmp * sizeof pchain[0]);
		uint *pvis = alloc((size_t)orig_ntmp * sizeof pvis[0]);
		uint epoch = 1;
		uint gpr_cap = (uint)(T.ngpr > 2 ? T.ngpr / 2 : 1);
		uint fpr_cap = (uint)(T.nfpr > 2 ? T.nfpr / 2 : 1);

		next_bid = nblk;
		for (uint lidx = 0; lidx < nloops; lidx++) {
			LoopInfo *L = &li[lidx];
			Blk *H = allblks[L->hdr];

			/* Consume child summaries (small-to-large granule-table swap). */
			for (int ch = L->first_child; ch >= 0; ch = li[ch].next_sib) {
				LoopInfo *C = &li[ch];
				L->has_call |= C->has_call;
				L->has_atom_blit |= C->has_atom_blit;
				L->wild_hbase_neg |= C->wild_hbase_neg;
				rw_merge(&L->rw_heap, &C->rw_heap);
				rw_merge(&L->rw_meta, &C->rw_meta);
				if (C->gn > L->gn) {
					StoreGran *gt = L->gtab; uint gc = L->gcap, gn = L->gn;
					L->gtab = C->gtab; L->gcap = C->gcap; L->gn = C->gn;
					C->gtab = gt; C->gcap = gc; C->gn = gn;
				}
				for (uint k = 0; k < C->gcap; k++)
					if (C->gtab[k].used)
						gran_add(L, C->gtab[k].base, C->gtab[k].gran,
							C->gtab[k].type, C->gtab[k].heap, C->gtab[k].mask);
			}
			for (uint bi = 0; bi < L->nblks; bi++) {
				Blk *b = allblks[L->blks[bi]];
				for (Ins *i = b->ins; i < &b->ins[b->nins]; i++) {
					if (i->op == Ocall) {
						L->has_call = 1;
						L->rw_heap.state = 2;
						L->rw_meta.state = 2;
						L->wild_hbase_neg = 1;
					} else if (isatom(i->op) || i->op == Oblit0
					|| i->op == Ovastart || i->op == Ovaarg) {
						L->has_atom_blit = 1;
						L->rw_heap.state = 2;
						L->rw_meta.state = 2;
						L->wild_hbase_neg = 1;
					} else if (isstore(i->op) || isvstore(i->op)) {
						loop_record_store(fn, L, i->arg[1], storesz(i), (uchar)i->imm);
					}
				}
			}

			/* Never hoist loads across calls: reloading a VMctx slot is cheaper
			 * than pinning a callee-saved register or spilling across a call. */
			if (L->irred || H == fn->start || L->has_call)
				continue;

			uint loop_bad = epoch++;
			if (epoch >= UINT_MAX - 4) {
				memset(pvis, 0, (size_t)orig_ntmp * sizeof pvis[0]);
				loop_bad = 1;
				epoch = 2;
			}

			for (uint bi = 0; bi < L->nblks; bi++) {
				Blk *b = allblks[L->blks[bi]];
				int is_hdr = (b == H);
				int no_prior_eff = is_hdr;
				Ins last_loc = {.op = Onop};

				for (uint k = 0; k < b->nins; k++) {
					Ins *i = &b->ins[k];
					if (i->op == Onop)
						continue;
					if (i->op == Odbgloc) {
						last_loc = *i;
						continue;
					}
					if (!isload(i->op) || (i->imm & LoadVolatile)
					|| req(i->to, R) || rtype(i->to) != RTmp || isreg(i->to)) {
						if (no_prior_eff && is_trapping_or_eff(fn, i))
							no_prior_eff = 0;
						continue;
					}
					int notrap = (i->imm & LoadNoTrap) != 0;
					int is_fp = KBASE(i->cls) != 0;
					if (is_fp ? (L->nhoisted_fpr >= fpr_cap) : (L->nhoisted_gpr >= gpr_cap)) {
						if (!notrap)
							no_prior_eff = 0;
						continue;
					}
					if (!notrap && !no_prior_eff)
						continue;
					if (loop_clobbers_load(fn, L, i)) {
						if (!notrap)
							no_prior_eff = 0;
						continue;
					}
					if (epoch >= UINT_MAX - 4) {
						memset(pvis, 0, (size_t)orig_ntmp * sizeof pvis[0]);
						loop_bad = 1;
						epoch = 2;
					}
					uint nchain = 0;
					if (!collect_pure_chain(fn, i->arg[0], bloop, li, (int)lidx,
					    pstk, pchain, &nchain, pvis, orig_ntmp, &epoch, loop_bad)) {
						if (!notrap)
							no_prior_eff = 0;
						continue;
					}
					Blk *P = get_preheader(fn, li, (int)lidx, bloop, allblks, prev_link, &next_bid, &cfg_changed);
					if (!P) {
						if (!notrap)
							no_prior_eff = 0;
						continue;
					}
					/* Hoist pure address chain first (def-before-use). */
					for (uint c = 0; c < nchain; c++) {
						int tid = pchain[c];
						Ins *di = fn->tmp[tid].def;
						Ins mv = *di;
						*di = (Ins){.op = Onop};
						addins(&P->ins, &P->nins, &mv);
						fn->tmp[tid].bid = P->id;
					}
					/* Preserve dbgloc if hoisting a potentially-trapping load. */
					if (!notrap && last_loc.op == Odbgloc)
						addins(&P->ins, &P->nins, &last_loc);
					{
						Ins mv = *i;
						int tid = (int)mv.to.val;
						*i = (Ins){.op = Onop};
						addins(&P->ins, &P->nins, &mv);
						fn->tmp[tid].bid = P->id;
					}
					/* Refresh defs in P (vgrow may have relocated P->ins). */
					refresh_blk_defs(fn, P);
					if (is_fp)
						L->nhoisted_fpr++;
					else
						L->nhoisted_gpr++;
					changed = 1;
				}
			}
		}
	}

	return cfg_changed ? 2 : changed;
}

/* =========================================================================
 * Post-GCM Dominator-Tree CSE (gcm_cse)
 *
 * When GCM hoists identical loop-invariant computations out of sibling
 * branches (e.g., arms of a match/switch inside a loop) into the same
 * preheader block, GVN could not merge them beforehand because neither arm
 * dominated the other. This iterative O(N) scoped-hash-table pass walks the
 * dominator tree after gcmmove + schedblk and merges every pure duplicate,
 * preventing register-pressure blowups and redundant stack spills.
 * ========================================================================= */

typedef struct {
	int op, cls;
	uint imm;
	Ref a0, a1;
	Ref res;
	uint bucket;
	int next;
} CseEnt;

static inline uint
cse_hash(int op, int cls, uint imm, Ref a0, Ref a1)
{
	uint h = (uint)op * 2654435761u ^ ((uint)cls << 11) ^ (imm * 40503u);
	h ^= (a0.val * 2246822519u) ^ (a0.type * 3266489917u);
	h ^= (a1.val * 668265263u) ^ (a1.type * 374761393u);
	return h ^ (h >> 16);
}

static inline int
cse_rcmp(Ref a, Ref b)
{
	if (rtype(a) != rtype(b))
		return rtype(a) - rtype(b);
	return (a.val > b.val) - (a.val < b.val);
}

static inline Ref
cse_subst(const Ref *sub, int nsub, Ref r)
{
	while (rtype(r) == RTmp && (int)r.val < nsub && !req(sub[r.val], R))
		r = sub[r.val];
	return r;
}

static void
gcm_cse(Fn *fn)
{
	uint nblk = fn->nblk, nins = 0, nbuckets;
	int ntmp = fn->ntmp;
	int *head;
	CseEnt *pool;
	uint npool = 0;
	Ref *sub, *cval;
	Blk *b;
	int changed = 0;

	if (nblk == 0 || ntmp <= Tmp0)
		return;
	for (b = fn->start; b; b = b->link)
		nins += b->nins;
	if (nins < 2)
		return;

	for (nbuckets = 16; nbuckets < nins * 2; nbuckets *= 2)
		;
	head = alloc(nbuckets * sizeof head[0]);
	for (uint k = 0; k < nbuckets; k++)
		head[k] = -1;
	pool = alloc(nins * sizeof pool[0]);
	sub = alloc(ntmp * sizeof sub[0]);
	cval = alloc(ntmp * sizeof cval[0]);

	typedef struct { Blk *b; Blk *child; uint undo; } DomFrame;
	DomFrame *stk = alloc(nblk * sizeof stk[0]);
	uint top = 0;

	stk[top++] = (DomFrame){fn->start, fn->start->dom, 0};
	{
		/* Enter start block, then iterative DFS over dominator tree. */
		int entering = 1;
		while (top) {
			DomFrame *f = &stk[top - 1];
			if (entering) {
				b = f->b;
				f->undo = npool;
				for (Ins *i = b->ins; i < &b->ins[b->nins]; i++) {
					if (i->op == Onop)
						continue;
					i->arg[0] = cse_subst(sub, ntmp, i->arg[0]);
					i->arg[1] = cse_subst(sub, ntmp, i->arg[1]);
					if (i->op == Ocopy && i->imm == 0
					&& rtype(i->to) == RTmp && i->to.val >= Tmp0) {
						if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0
						&& fn->tmp[i->arg[0].val].cls == i->cls) {
							sub[i->to.val] = i->arg[0];
							fn->tmp[i->to.val].def = 0;
							*i = (Ins){.op = Onop};
							changed = 1;
							continue;
						}
						if (rtype(i->arg[0]) == RCon) {
							cval[i->to.val] = i->arg[0];
							continue;
						}
					}
					if (i->op == Ocall) {
						/* Never CSE across a call in the same block: extending a
						 * temp's live range across a call forces a callee-saved reg
						 * or spill/reload. */
						while (npool > f->undo) {
							npool--;
							head[pool[npool].bucket] = pool[npool].next;
						}
						continue;
					}
					if (pinned_fn(fn, i) || i->op == Ocopy
					|| req(i->to, R) || rtype(i->to) != RTmp || i->to.val < Tmp0
					|| isreg(i->arg[0]) || isreg(i->arg[1]))
						continue;
					/* Fold ops whose operands became constants (e.g. from post-GCM loadopt). */
					if ((rtype(i->arg[0]) == RTmp && !req(cval[i->arg[0].val], R))
					|| (rtype(i->arg[1]) == RTmp && !req(cval[i->arg[1].val], R))) {
						Ins probe = *i;
						if (rtype(probe.arg[0]) == RTmp && !req(cval[probe.arg[0].val], R))
							probe.arg[0] = cval[probe.arg[0].val];
						if (rtype(probe.arg[1]) == RTmp && !req(cval[probe.arg[1].val], R))
							probe.arg[1] = cval[probe.arg[1].val];
						Ref folded = foldref(fn, &probe);
						if (!req(folded, R)) {
							if (rtype(folded) == RCon) {
								i->op = Ocopy;
								i->arg[0] = folded;
								i->arg[1] = R;
								i->imm = 0;
								cval[i->to.val] = folded;
								changed = 1;
								continue;
							}
							if (rtype(folded) == RTmp && folded.val >= Tmp0
							&& fn->tmp[folded.val].cls == i->cls) {
								sub[i->to.val] = folded;
								fn->tmp[i->to.val].def = 0;
								*i = (Ins){.op = Onop};
								changed = 1;
								continue;
							}
						}
					}
					Ref a0 = i->arg[0], a1 = i->arg[1];
					if (optab[i->op].commutes && cse_rcmp(a0, a1) > 0) {
						Ref tmp = a0;
						a0 = a1;
						a1 = tmp;
						i->arg[0] = a0;
						i->arg[1] = a1;
					}
					uint bkt = cse_hash(i->op, i->cls, i->imm, a0, a1) & (nbuckets - 1);
					int e;
					for (e = head[bkt]; e != -1; e = pool[e].next) {
						if (pool[e].op == (int)i->op
						&& pool[e].cls == (int)i->cls
						&& pool[e].imm == i->imm
						&& req(pool[e].a0, a0)
						&& req(pool[e].a1, a1))
							break;
					}
					if (e != -1) {
						sub[i->to.val] = pool[e].res;
						fn->tmp[i->to.val].def = 0;
						*i = (Ins){.op = Onop};
						changed = 1;
					} else {
						int idx = (int)npool++;
						pool[idx] = (CseEnt){
							.op = (int)i->op,
							.cls = (int)i->cls,
							.imm = i->imm,
							.a0 = a0,
							.a1 = a1,
							.res = i->to,
							.bucket = bkt,
							.next = head[bkt],
						};
						head[bkt] = idx;
					}
				}
				/* Flush local CSE table before descending into child blocks:
				 * only same-block duplicates (between calls) are merged, while
				 * sub[]/cval[] propagate across the dominator tree. */
				while (npool > f->undo) {
					npool--;
					head[pool[npool].bucket] = pool[npool].next;
				}
				b->jmp.arg = cse_subst(sub, ntmp, b->jmp.arg);
				entering = 0;
			}
			if (f->child) {
				Blk *ch = f->child;
				f->child = ch->dlink;
				stk[top++] = (DomFrame){ch, ch->dom, 0};
				entering = 1;
			} else {
				while (npool > f->undo) {
					npool--;
					head[pool[npool].bucket] = pool[npool].next;
				}
				top--;
			}
		}
	}

	if (changed) {
		for (b = fn->start; b; b = b->link) {
			for (Phi *p = b->phi; p; p = p->link)
				for (uint a = 0; a < p->narg; a++)
					p->arg[a] = cse_subst(sub, ntmp, p->arg[a]);
		}
	}
}

static void
refresh_gcm_defs(Fn *fn)
{
	for (int tv = Tmp0; tv < fn->ntmp; tv++) {
		fn->tmp[tv].def = 0;
		fn->tmp[tv].nuse = 0;
	}
	for (Blk *b = fn->start; b; b = b->link) {
		for (Phi *p = b->phi; p; p = p->link) {
			if (rtype(p->to) == RTmp && p->to.val >= Tmp0)
				fn->tmp[p->to.val].bid = b->id;
			for (uint a = 0; a < p->narg; a++)
				if (rtype(p->arg[a]) == RTmp && p->arg[a].val >= Tmp0)
					fn->tmp[p->arg[a].val].nuse++;
		}
		for (Ins *i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op == Onop)
				continue;
			if (!req(i->to, R) && rtype(i->to) == RTmp && i->to.val >= Tmp0) {
				fn->tmp[i->to.val].def = i;
				fn->tmp[i->to.val].bid = b->id;
			}
			for (int m = 0; m < 2; m++)
				if (rtype(i->arg[m]) == RTmp && i->arg[m].val >= Tmp0)
					fn->tmp[i->arg[m].val].nuse++;
		}
		if (rtype(b->jmp.arg) == RTmp && b->jmp.arg.val >= Tmp0)
			fn->tmp[b->jmp.arg.val].nuse++;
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

static void
sinkref(Fn *fn, Blk *b, Ref *pr, Ins *use_ins)
{
	Ins i;
	Tmp *t;
	Ref r, cur;
	int x;

	cur = *pr;
	if (rtype(cur) != RTmp)
		return;
	t = &fn->tmp[cur.val];
	if (!t->def
	|| t->bid == b->id
	|| pinned_fn(fn, t->def)
	|| !cheap(t->def))
		return;

	if (use_ins) {
		/* Never undo LICM by sinking an unfoldable op into a deeper loop. */
		if (fn->rpo[t->bid]->loop < b->loop
		&& !can_sink_into_loop(fn, t->def, use_ins))
			return;
	} else {
		/* For jumps, only sink comparisons / bit-tests that fuse with jnz,
		 * and never sink into a deeper loop. */
		if (b->jmp.type != Jjnz
		|| fn->rpo[t->bid]->loop < b->loop
		|| (!iscmp(t->def->op, &x, &x) && t->def->op != Oand))
			return;
	}

	/* sink t->def to b */
	i = *t->def;
	r = newtmp("snk", t->cls, fn);
	*pr = r;
	i.to = r;
	fn->tmp[r.val].gcmbid = b->id;
	emiti(i);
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

	for (b=fn->start; b; b=b->link) {
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (isload(i->op) || INRANGE(i->op, Oatload8, Oatload64))
				sinkref(fn, b, &i->arg[0], i);
			else if (isstore(i->op) || isatom(i->op))
				sinkref(fn, b, &i->arg[1], i);
		sinkref(fn, b, &b->jmp.arg, 0);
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

/* requires use dom
 * maintains rpo pred dom
 * breaks use
 */
int
gcm_sched(Fn *fn)
{
	Tmp *t;
	uint bid;
	int has_loop;

	EarlyFrame *estk;
	LateFrame *lstk;

	filldepth(fn);
	has_loop = fillloop(fn);
	fillouter(fn);

	for (t=fn->tmp; t<&fn->tmp[fn->ntmp]; t++) {
		t->visit = 0;
		t->gcmbid = NOBID;
	}
	estk = alloc(fn->ntmp * sizeof estk[0]);
	for (bid=0; bid<fn->nblk; bid++)
		earlyblk(fn, bid, estk);
	lstk = alloc(fn->ntmp * sizeof lstk[0]);
	for (bid=0; bid<fn->nblk; bid++)
		lateblk(fn, bid, lstk);

	gcmmove(fn);
	schedblk(fn);
	gcm_cse(fn);
	return has_loop;
}

void
gcm_finish(Fn *fn)
{
	refresh_gcm_defs(fn);
	curi = &insb[NIns];
	sink(fn);
	elimsunk(fn);
	schedblk(fn);
	for (Blk *b = fn->start; b; b = b->link)
		groupconverts(b);

	if (debug['G']) {
		fprintf(stderr, "\n> After GCM:\n");
		printfn(fn, stderr);
	}
}

void
gcm(Fn *fn)
{
	gcm_sched(fn);
	gcm_finish(fn);
}
