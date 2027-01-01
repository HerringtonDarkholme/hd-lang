#include "all.h"
#include <stdarg.h>

#ifdef QBE_COUNT_WORK
static THREAD uint64_t qbe_phi_work;
#define PHI_WORK() (qbe_phi_work++)
#else
#define PHI_WORK() ((void)0)
#endif

void
qbe_ssa_work(uint64_t out[2])
{
#ifdef QBE_COUNT_WORK
	out[0] = qbe_dom_work;
	out[1] = qbe_phi_work;
	qbe_dom_work = 0;
	qbe_phi_work = 0;
#else
	out[0] = 0;
	out[1] = 0;
#endif
}

void
adduse(Tmp *tmp, int ty, Blk *b, ...)
{
	Use *u;
	int n;
	va_list ap;

	if (!tmp->use)
		return;
	va_start(ap, b);
	n = tmp->nuse;
	vgrow(&tmp->use, ++tmp->nuse);
	u = &tmp->use[n];
	u->type = ty;
	u->bid = b->id;
	switch (ty) {
	case UPhi:
		u->u.phi = va_arg(ap, Phi *);
		break;
	case UIns:
		u->u.ins = va_arg(ap, Ins *);
		break;
	case UJmp:
		break;
	default:
		die("unreachable");
	}
	va_end(ap);
}

static inline Use *
pushuse(Tmp *tmp, int ty, Blk *b)
{
	Use *u;
	uint n;

	n = tmp->nuse;
	vgrow(&tmp->use, ++tmp->nuse);
	u = &tmp->use[n];
	u->type = ty;
	u->bid = b->id;
	return u;
}

/* what the result of an operation is an extension of, for one of class l */
static const uchar opwidth[NOp] = {
#define O(op, t, f) [O##op] = \
	INRANGE(O##op, Oloadsb, Oloaduw) ? (uchar)(Wsb + (O##op - Oloadsb)) : \
	isext(O##op) ? (uchar)(Wsb + (O##op - Oextsb)) : \
	isparbh(O##op) ? (uchar)(Wsb + (O##op - Oparsb)) : \
	INRANGE(O##op, Ocmpw, Ocmpd1) ? (uchar)Wub : (uchar)WFull,
#include "ops.h"
};

/* fill usage, width, phi, and class information
 * must not change .visit fields
 */
void
filluse(Fn *fn)
{
	Blk *b;
	Phi *p;
	Ins *i;
	int m, t, tp, w;
	uint a;
	Tmp *tmp;

	tmp = fn->tmp;
	for (t=Tmp0; t<fn->ntmp; t++) {
		tmp[t].def = 0;
		tmp[t].bid = -1u;
		tmp[t].ndef = 0;
		tmp[t].nuse = 0;
		tmp[t].cls = 0;
		tmp[t].phi = 0;
		tmp[t].width = WFull;
		if (tmp[t].use == 0)
			tmp[t].use = vnew(0, sizeof(Use), PFn);
	}
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link) {
			assert(rtype(p->to) == RTmp);
			tp = p->to.val;
			tmp[tp].bid = b->id;
			tmp[tp].ndef++;
			tmp[tp].cls = tmp[tp].wide ? Kl : p->cls;
			tp = phicls(tp, fn->tmp);
			for (a=0; a<p->narg; a++)
				if (rtype(p->arg[a]) == RTmp) {
					t = p->arg[a].val;
					if (t >= Tmp0)
						pushuse(&tmp[t], UPhi, b)->u.phi = p;
					t = phicls(t, fn->tmp);
					if (t != tp)
						tmp[t].phi = tp;
				}
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (!req(i->to, R)) {
				assert(rtype(i->to) == RTmp);
				w = opwidth[i->op];
				if ((w == Wsw || w == Wuw) && i->cls == Kw)
					w = WFull;
				t = i->to.val;
				tmp[t].width = w;
				tmp[t].def = i;
				tmp[t].bid = b->id;
				tmp[t].ndef++;
				tmp[t].cls = tmp[t].wide ? Kl : i->cls;
			}
			for (m=0; m<2; m++)
				if (rtype(i->arg[m]) == RTmp && i->arg[m].val >= Tmp0) {
					t = i->arg[m].val;
					pushuse(&tmp[t], UIns, b)->u.ins = i;
				}
		}
		if (rtype(b->jmp.arg) == RTmp && b->jmp.arg.val >= Tmp0)
			pushuse(&tmp[b->jmp.arg.val], UJmp, b);
	}
}

/* SSA construction, after R. Cytron et al.: phis go to the iterated
 * dominance frontier of the definitions, where the variable is live.
 *
 * Only the variables that need it take part: those with more than one
 * definition, and those with one that does not dominate each use.  Each
 * is looked at alone, over the blocks in which it lives.  So the memory
 * is linear in the function, and the time is linear in it plus the sum
 * of the sizes of those live ranges. */
enum { Kbad = -2 };

typedef struct Var Var;
typedef struct Def Def;
typedef struct Mark Mark;

struct Def {
	Blk *b;
	short cls; /* of all the definitions in b; Kbad if they disagree */
};

struct Var {
	int t;
	uint ndef, nuse;
	uint in; /* id+1 of the last block that defined t */
	Def *def;
	Blk **use; /* blocks that use t before they define it */
};

/* what a block is to the variable whose number each field holds */
struct Mark {
	uint def, livein, liveout;
};

/* the one definition of t comes before each use */
static int
isssa(Fn *fn, int t)
{
	Tmp *v;
	Use *u;
	Blk *b;

	v = &fn->tmp[t];
	b = fn->rpo[v->bid];
	for (u=v->use; u<&v->use[v->nuse]; u++)
		if (u->bid == v->bid) {
			if (u->type == UIns && u->u.ins <= v->def)
				return 0;
		} else if (!dom(b, fn->rpo[u->bid]))
			return 0;
	return 1;
}

static void
varuse(Ref r, Blk *b, uint *index, Var *var)
{
	Var *v;

	if (rtype(r) != RTmp || !index[r.val])
		return;
	v = &var[index[r.val]];
	if (v->in != b->id+1)
	if (!v->nuse || v->use[v->nuse-1] != b)
		v->use[v->nuse++] = b;
}

/* find the variables, var[1..n-1], and set tmp.visit for them only */
static uint
findvars(Fn *fn, Var **pvar)
{
	Blk *b;
	Ins *i;
	Tmp *t;
	Var *var, *v;
	Def *def;
	Blk **use;
	uint *index, nvar, ndef, nuse;

	index = 0;
	nvar = 1;
	ndef = nuse = 0;
	for (t=fn->tmp; t<&fn->tmp[fn->ntmp]; t++) {
		t->visit = 0;
		if (t < &fn->tmp[Tmp0] || t->phi != 0 || !t->ndef)
			continue;
		if (t->ndef == 1)
		if (!t->def || t->bid == fn->start->id
		|| isssa(fn, t-fn->tmp))
			continue;
		if (!index)
			index = alloc(fn->ntmp * sizeof index[0]);
		index[t-fn->tmp] = nvar++;
		ndef += t->ndef;
		nuse += t->nuse;
		t->visit = 1;
	}
	if (nvar == 1)
		return nvar;
	var = alloc(nvar * sizeof var[0]);
	def = alloc(ndef * sizeof def[0]);
	use = alloc(nuse * sizeof use[0]);
	v = var;
	for (t=&fn->tmp[Tmp0]; t<&fn->tmp[fn->ntmp]; t++)
		if (t->visit) {
			v++;
			v->t = t-fn->tmp;
			v->def = def;
			v->use = use;
			def += t->ndef;
			use += t->nuse;
		}
	for (b=fn->start; b; b=b->link) {
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			varuse(i->arg[0], b, index, var);
			varuse(i->arg[1], b, index, var);
			if (rtype(i->to) != RTmp || !index[i->to.val])
				continue;
			v = &var[index[i->to.val]];
			if (v->in != b->id+1) {
				v->in = b->id+1;
				v->def[v->ndef++] = (Def){b, Kx};
			}
			def = &v->def[v->ndef-1];
			if (def->cls != Kbad)
			if (clsmerge(&def->cls, i->cls))
				def->cls = Kbad;
		}
		varuse(b->jmp.arg, b, index, var);
	}
	*pvar = var;
	return nvar;
}

/* Sreedhar & Gao (1995) DJ-graph iterated dominance frontier (LLVM's
 * IDFCalculator) without materializing per-block dominance frontiers.
 *
 * Three tiers preserve exact pruned SSA (identical phi set and class checks
 * to Cytron et al. + per-variable liveness):
 *  1. Strictly-dominating single-reaching-def fast path: O(ndef + nuse).
 *     If the deepest def d* strictly dominates every upward-exposed use and
 *     no other def lies in d*'s strict dominator subtree, only d* can reach
 *     any use and 0 phis are needed.
 *  2. Budgeted IDFCalculator using global any_livein and bottom-up subtree
 *     min_j[u] pruning: if IDF(defs) completes within budget and every
 *     candidate block is provably live-in by dominance, no backward liveness
 *     walk is needed.
 *  3. General exact pruned-SSA fallback: backward liveness walk from v->use,
 *     live-out class merge, and live-in-pruned IDFCalculator (or filtering
 *     Tier 2's completed IDF, which is identical by IDF(D) ∩ LiveIn ==
 *     IDF_pruned(liveout(D), LiveIn)). */

typedef struct IdfCtx IdfCtx;
struct IdfCtx {
	Mark *mark;
	uint *vis;
	uint *in_idf;
	uint *in_def;
	int *min_j;
	uchar *any_livein;
	Blk **heap;
	Blk **dfs;
	Blk **cand;
	uint stamp;
};

static void
idf_heap_push(Blk **heap, uint *pn, Blk *b)
{
	uint i, p;
	int d;

	i = (*pn)++;
	d = b->depth;
	while (i > 0) {
		p = (i - 1) >> 1;
		if (heap[p]->depth >= d)
			break;
		heap[i] = heap[p];
		i = p;
	}
	heap[i] = b;
}

static Blk *
idf_heap_pop(Blk **heap, uint *pn)
{
	Blk *top, *last;
	uint n, i, c;
	int d;

	top = heap[0];
	n = --(*pn);
	if (n == 0)
		return top;
	last = heap[n];
	d = last->depth;
	i = 0;
	for (;;) {
		c = 2 * i + 1;
		if (c >= n)
			break;
		if (c + 1 < n && heap[c + 1]->depth > heap[c]->depth)
			c++;
		if (heap[c]->depth <= d)
			break;
		heap[i] = heap[c];
		i = c;
	}
	heap[i] = last;
	return top;
}

static int
idf_run(Fn *fn, IdfCtx *ctx, Blk **seeds, uint nseed,
	uint x, int use_live, uint budget, uint *pncand)
{
	uint stamp, nheap, ndfs, ncand, steps, i;
	uint *vis = ctx->vis;
	uint *in_idf = ctx->in_idf;
	uint *in_def = ctx->in_def;
	int *min_j = ctx->min_j;
	uchar *any_livein = ctx->any_livein;
	Mark *mark = ctx->mark;
	Blk **heap = ctx->heap;
	Blk **dfs = ctx->dfs;
	Blk **cand = ctx->cand;

	stamp = ++ctx->stamp;
	nheap = 0;
	ncand = 0;
	steps = 0;

	for (i=0; i<nseed; i++) {
		Blk *b = seeds[i];
		if (b == fn->start && b->npred == 0)
			continue;
		if (in_def[b->id] == stamp)
			continue;
		in_def[b->id] = stamp;
		if (min_j[b->id] <= b->depth)
			idf_heap_push(heap, &nheap, b);
	}

	while (nheap > 0) {
		Blk *root = idf_heap_pop(heap, &nheap);
		int root_level = root->depth;

		if (min_j[root->id] > root_level)
			continue;
		vis[root->id] = stamp;
		dfs[0] = root;
		ndfs = 1;
		while (ndfs > 0) {
			Blk *u = dfs[--ndfs];
			Blk *c;
			uint32_t k, nedge;

			if (budget && ++steps > budget)
				return 0;
			PHI_WORK();

			nedge = 2 + (u->jmp.type == Jjtbl ? u->njtbl : 0);
			for (k=0; k<nedge; k++) {
				Blk *w = k == 0 ? u->s1 : k == 1 ? u->s2 : u->jtbl[k - 2];
				PHI_WORK();
				if (!w || w->idom == u)
					continue;
				if (!any_livein[w->id] || w->depth > root_level)
					continue;
				if (use_live && mark[w->id].livein != x)
					continue;
				if (in_idf[w->id] != stamp) {
					in_idf[w->id] = stamp;
					cand[ncand++] = w;
					if (in_def[w->id] != stamp
					&& (!use_live || mark[w->id].liveout == x)
					&& min_j[w->id] <= w->depth)
						idf_heap_push(heap, &nheap, w);
				}
			}

			for (c=u->dom; c; c=c->dlink) {
				if (vis[c->id] == stamp || min_j[c->id] > root_level)
					continue;
				if (use_live) {
					if (mark[c->id].livein != x
					|| mark[c->id].liveout != x
					|| mark[c->id].def == x)
						continue;
				}
				vis[c->id] = stamp;
				dfs[ndfs++] = c;
			}
		}
	}

	*pncand = ncand;
	return 1;
}

static void
addphi(Fn *fn, Blk *a, int t, short k)
{
	Phi *p;

	p = alloc(sizeof *p);
	p->cls = fn->tmp[t].wide ? Kl : k;
	p->visit = 1;
	p->to = TMP(t);
	p->link = a->phi;
	p->arg = vnew(a->npred, sizeof p->arg[0], PFn);
	p->blk = vnew(a->npred, sizeof p->blk[0], PFn);
	a->phi = p;
}

/* Topological SCC order topo[bid] (every edge u -> w has topo[u] <= topo[w])
 * and min_succ_topo[bid] = min_{u -> w} topo[w] (UINT_MAX for sinks).
 * If min_succ_topo[d] > max_{u in v->use} topo[u], no path leaving d can
 * reach any upward-exposed use of v, proving d is dead (not live-out) in O(1).
 * Cost: O(V + E), zero native recursion. */
static void
filltopo(Fn *fn, uint *topo, uint *min_succ_topo)
{
	enum { TopoSmall = 64 };
	typedef struct { uint bid; uint k; } SccFrame;
	uint nblk = fn->nblk, n, i, has_back;

	has_back = 0;
	for (n=0; n<nblk && !has_back; n++) {
		Blk *b = fn->rpo[n];
		if (b->s1 && b->s1->id <= n)
			has_back = 1;
		else if (b->s2 && b->s2->id <= n)
			has_back = 1;
		else if (b->jmp.type == Jjtbl) {
			uint32_t jk;
			for (jk=0; jk<b->njtbl; jk++)
				if (b->jtbl[jk]->id <= n) {
					has_back = 1;
					break;
				}
		}
	}

	if (!has_back) {
		for (n=0; n<nblk; n++)
			topo[n] = n;
	} else {
		uint sbuf[4 * TopoSmall];
		uchar son[TopoSmall];
		SccFrame scf[TopoSmall];
		uint *buf, *idx, *low, *tstk, *scc;
		uchar *onstk;
		SccFrame *cf;
		uint cur_idx = 0, nscc = 0, ntstk = 0, ncf = 0;

		if (nblk <= TopoSmall) {
			buf = sbuf;
			onstk = son;
			cf = scf;
		} else {
			buf = malloc(4 * (size_t)nblk * sizeof buf[0]);
			onstk = malloc((size_t)nblk);
			cf = malloc((size_t)nblk * sizeof cf[0]);
			if (!buf || !onstk || !cf)
				die("filltopo, out of memory");
		}
		idx = buf;
		low = buf + nblk;
		tstk = buf + 2 * nblk;
		scc = buf + 3 * nblk;
		memset(idx, 0, (size_t)nblk * sizeof idx[0]);
		memset(onstk, 0, (size_t)nblk);

		for (i=0; i<nblk; i++) {
			if (idx[i])
				continue;
			idx[i] = low[i] = ++cur_idx;
			tstk[ntstk++] = i;
			onstk[i] = 1;
			cf[ncf++] = (SccFrame){i, 0};
			while (ncf > 0) {
				SccFrame *fr = &cf[ncf - 1];
				uint u = fr->bid;
				Blk *b = fn->rpo[u];
				Blk *s = 0;
				if (fr->k == 0) {
					s = b->s1;
					fr->k = 1;
				} else if (fr->k == 1) {
					s = b->s2;
					fr->k = 2;
				} else if (b->jmp.type == Jjtbl && fr->k - 2 < b->njtbl) {
					s = b->jtbl[fr->k - 2];
					fr->k++;
				} else {
					ncf--;
					if (low[u] == idx[u]) {
						for (;;) {
							uint w = tstk[--ntstk];
							onstk[w] = 0;
							scc[w] = nscc;
							if (w == u)
								break;
						}
						nscc++;
					}
					if (ncf > 0) {
						uint p = cf[ncf - 1].bid;
						if (low[u] < low[p])
							low[p] = low[u];
					}
					continue;
				}
				if (!s)
					continue;
				if (!idx[s->id]) {
					uint v = s->id;
					idx[v] = low[v] = ++cur_idx;
					tstk[ntstk++] = v;
					onstk[v] = 1;
					cf[ncf++] = (SccFrame){v, 0};
				} else if (onstk[s->id]) {
					if (idx[s->id] < low[u])
						low[u] = idx[s->id];
				}
			}
		}
		for (n=0; n<nblk; n++)
			topo[n] = nscc - 1 - scc[n];
		if (nblk > TopoSmall) {
			free(buf);
			free(onstk);
			free(cf);
		}
	}

	for (n=0; n<nblk; n++) {
		Blk *b = fn->rpo[n];
		uint mt = -1u;
		if (b->s1 && topo[b->s1->id] < mt)
			mt = topo[b->s1->id];
		if (b->s2 && topo[b->s2->id] < mt)
			mt = topo[b->s2->id];
		if (b->jmp.type == Jjtbl) {
			uint32_t jk;
			for (jk=0; jk<b->njtbl; jk++)
				if (topo[b->jtbl[jk]->id] < mt)
					mt = topo[b->jtbl[jk]->id];
		}
		min_succ_topo[n] = mt;
	}
}

static void
phiins(Fn *fn, Var *var, uint nvar)
{
	enum { PhiSmall = 64 };
	Mark smark[PhiSmall];
	uint svis[PhiSmall], sin_idf[PhiSmall], sin_def[PhiSmall];
	uint stopo[PhiSmall], smst[PhiSmall];
	int smin_j[PhiSmall];
	uchar sany[PhiSmall];
	Blk *stodo[PhiSmall], *sdfs[PhiSmall], *sheap[PhiSmall], *scand[PhiSmall];
	IdfCtx ctx;
	Mark *mark, *m;
	Blk **todo, *b, *a;
	uint *topo, *min_succ_topo;
	Var *v;
	void *zbuf, *pbuf, *tbuf;
	uint nblk, n, x, y, ntodo, ncand;
	int idf_ready, topo_ready;
	short k;

	nblk = fn->nblk;
	if (nblk == 0)
		return;
	zbuf = pbuf = tbuf = 0;
	mark = 0;
	todo = 0;
	topo = min_succ_topo = 0;
	memset(&ctx, 0, sizeof ctx);
	idf_ready = 0;
	topo_ready = 0;

	for (x=1; x<nvar; x++) {
		uint min_pre, max_post, max_use_topo;
		int best, all_same_cls, tier2_ok;
		short first_k;

		v = &var[x];
		if (v->nuse == 0)
			continue;

		/* Tier 1: strictly-dominating single-reaching-def fast path. */
		min_pre = -1u;
		max_post = 0;
		for (n=0; n<v->nuse; n++) {
			Blk *u = v->use[n];
			PHI_WORK();
			if (u->pre < min_pre)
				min_pre = u->pre;
			if (u->post > max_post)
				max_post = u->post;
		}
		best = -1;
		for (n=0; n<v->ndef; n++) {
			Blk *d = v->def[n].b;
			if (d->pre < min_pre && max_post < d->post) {
				if (best < 0 || d->pre > v->def[best].b->pre)
					best = (int)n;
			}
		}
		if (best >= 0) {
			Blk *dstar = v->def[best].b;
			int other_inside = 0;
			for (n=0; n<v->ndef; n++) {
				if ((int)n != best && sdom(dstar, v->def[n].b)) {
					other_inside = 1;
					break;
				}
			}
			if (other_inside) {
				/* Re-check ignoring defs provably dead by SCC
				 * topological order (e.g. drop-cleanup stores
				 * after the last use, as in live-strings). */
				if (!topo_ready) {
					if (nblk <= PhiSmall) {
						topo = stopo;
						min_succ_topo = smst;
					} else {
						tbuf = malloc(2 * (size_t)nblk * sizeof topo[0]);
						if (!tbuf)
							die("phiins, out of memory");
						topo = tbuf;
						min_succ_topo = topo + nblk;
					}
					filltopo(fn, topo, min_succ_topo);
					topo_ready = 1;
				}
				max_use_topo = 0;
				for (n=0; n<v->nuse; n++) {
					uint tu = topo[v->use[n]->id];
					if (tu > max_use_topo)
						max_use_topo = tu;
				}
				other_inside = 0;
				for (n=0; n<v->ndef; n++) {
					Blk *d = v->def[n].b;
					if ((int)n != best && sdom(dstar, d)
					&& min_succ_topo[d->id] <= max_use_topo) {
						other_inside = 1;
						break;
					}
				}
			}
			if (!other_inside) {
				if (v->def[best].cls == Kbad)
					die("invalid input");
				continue;
			}
		}

		/* Lazy one-time O(V + E) setup for IDFCalculator:
		 * scratch buffers, any_livein[b], and bottom-up subtree min_j[b]. */
		if (!idf_ready) {
			if (nblk <= PhiSmall) {
				memset(smark, 0, (size_t)nblk * sizeof smark[0]);
				memset(svis, 0, (size_t)nblk * sizeof svis[0]);
				memset(sin_idf, 0, (size_t)nblk * sizeof sin_idf[0]);
				memset(sin_def, 0, (size_t)nblk * sizeof sin_def[0]);
				memset(sany, 0, (size_t)nblk * sizeof sany[0]);
				mark = smark;
				ctx.vis = svis;
				ctx.in_idf = sin_idf;
				ctx.in_def = sin_def;
				ctx.min_j = smin_j;
				ctx.any_livein = sany;
				todo = stodo;
				ctx.dfs = sdfs;
				ctx.heap = sheap;
				ctx.cand = scand;
			} else {
				size_t msz = (size_t)nblk * sizeof mark[0];
				size_t usz = (size_t)nblk * sizeof ctx.vis[0];
				size_t psz = (size_t)nblk * sizeof todo[0];
				size_t isz = (size_t)nblk * sizeof ctx.min_j[0];
				zbuf = emalloc(msz + 3 * usz + (size_t)nblk);
				pbuf = malloc(4 * psz + isz);
				if (!pbuf)
					die("phiins, out of memory");
				mark = zbuf;
				ctx.vis = (uint *)((uchar *)zbuf + msz);
				ctx.in_idf = ctx.vis + nblk;
				ctx.in_def = ctx.in_idf + nblk;
				ctx.any_livein = (uchar *)(ctx.in_def + nblk);
				todo = pbuf;
				ctx.dfs = todo + nblk;
				ctx.heap = ctx.dfs + nblk;
				ctx.cand = ctx.heap + nblk;
				ctx.min_j = (int *)(ctx.cand + nblk);
			}
			ctx.mark = mark;
			ctx.stamp = 0;
			ntodo = 0;
			for (y=x; y<nvar; y++) {
				Var *vy = &var[y];
				for (n=0; n<vy->nuse; n++) {
					uint id = vy->use[n]->id;
					if (!ctx.any_livein[id]) {
						ctx.any_livein[id] = 1;
						todo[ntodo++] = vy->use[n];
					}
				}
			}
			while (ntodo) {
				b = todo[--ntodo];
				for (n=0; n<b->npred; n++) {
					Blk *pr = b->pred[n];
					if (!ctx.any_livein[pr->id]) {
						ctx.any_livein[pr->id] = 1;
						todo[ntodo++] = pr;
					}
				}
			}
			for (n=0; n<nblk; n++)
				ctx.min_j[n] = INT_MAX;
			for (n=nblk; n-- > 0;) {
				int mj = ctx.min_j[n];
				b = fn->rpo[n];
				if (b->s1 && b->s1->idom != b
				&& ctx.any_livein[b->s1->id] && b->s1->depth < mj)
					mj = b->s1->depth;
				if (b->s2 && b->s2->idom != b
				&& ctx.any_livein[b->s2->id] && b->s2->depth < mj)
					mj = b->s2->depth;
				if (b->jmp.type == Jjtbl) {
					uint32_t jk;
					for (jk=0; jk<b->njtbl; jk++) {
						Blk *s = b->jtbl[jk];
						if (s->idom != b
						&& ctx.any_livein[s->id] && s->depth < mj)
							mj = s->depth;
					}
				}
				ctx.min_j[n] = mj;
				if (b->idom && mj < ctx.min_j[b->idom->id])
					ctx.min_j[b->idom->id] = mj;
			}
			idf_ready = 1;
		}

		max_use_topo = 0;
		if (topo_ready) {
			for (n=0; n<v->nuse; n++) {
				uint tu = topo[v->use[n]->id];
				if (tu > max_use_topo)
					max_use_topo = tu;
			}
		}

		/* Collect defs that could possibly be live-out. */
		ntodo = 0;
		first_k = Kx;
		all_same_cls = 1;
		for (n=0; n<v->ndef; n++) {
			Blk *d = v->def[n].b;
			mark[d->id].def = x;
			if (topo_ready && min_succ_topo[d->id] > max_use_topo)
				continue;
			if (v->def[n].cls == Kbad) {
				all_same_cls = 0;
			} else if (first_k == Kx) {
				first_k = v->def[n].cls;
			} else if (v->def[n].cls != first_k) {
				all_same_cls = 0;
			}
			todo[ntodo++] = d;
		}
		if (ntodo == 0)
			continue;

		/* Tier 2: budgeted IDF(live-capable defs) without backward liveness walk. */
		tier2_ok = 0;
		ncand = 0;
		if (all_same_cls) {
			uint budget = 8 * (ntodo + 1);
			tier2_ok = idf_run(fn, &ctx, todo, ntodo, x, 0, budget, &ncand);
			if (tier2_ok) {
				if (ncand == 0)
					continue;
				if (ncand <= 64 / ntodo) {
					int all_live = 1;
					for (n=0; n<ncand; n++) {
						uint j;
						a = ctx.cand[n];
						if (!(a->pre <= min_pre && max_post <= a->post)) {
							all_live = 0;
							break;
						}
						if (a->pre == min_pre && a->post == max_post)
							continue;
						if (mark[a->id].def == x) {
							all_live = 0;
							break;
						}
						for (j=0; j<ntodo; j++)
							if (sdom(a, todo[j])) {
								all_live = 0;
								break;
							}
						if (!all_live)
							break;
					}
					if (all_live) {
						for (n=0; n<ncand; n++)
							addphi(fn, ctx.cand[n], v->t, first_k);
						continue;
					}
				}
			}
		}

		/* Tier 3: exact backward liveness + pruned IDF. */
		ntodo = 0;
		for (n=0; n<v->nuse; n++) {
			mark[v->use[n]->id].livein = x;
			todo[ntodo++] = v->use[n];
		}
		while (ntodo) {
			b = todo[--ntodo];
			for (n=0; n<b->npred; n++) {
				PHI_WORK();
				m = &mark[b->pred[n]->id];
				m->liveout = x;
				if (m->def == x || m->livein == x)
					continue;
				m->livein = x;
				todo[ntodo++] = b->pred[n];
			}
		}
		k = Kx;
		ntodo = 0;
		for (n=0; n<v->ndef; n++) {
			b = v->def[n].b;
			m = &mark[b->id];
			if (m->liveout != x)
				continue;
			if (v->def[n].cls == Kbad
			|| clsmerge(&k, v->def[n].cls))
				die("invalid input");
			todo[ntodo++] = b;
		}
		if (tier2_ok) {
			for (n=0; n<ncand; n++) {
				a = ctx.cand[n];
				if (mark[a->id].livein == x)
					addphi(fn, a, v->t, k);
			}
		} else if (ntodo > 0) {
			idf_run(fn, &ctx, todo, ntodo, x, 1, 0, &ncand);
			for (n=0; n<ncand; n++)
				addphi(fn, ctx.cand[n], v->t, k);
		}
	}
	free(tbuf);
	free(zbuf);
	free(pbuf);
}

/* The names of the variables at a point of the walk over the dominator
 * tree; the log undoes what a block and those below it changed. */
typedef struct Undo Undo;
struct Undo {
	int t;
	Ref r;
};

static THREAD Ref *name; /* R if the variable has no definition yet */
static THREAD int nname;
static THREAD Undo *undo;
static THREAD uint nundo;

static void
rendef(Ref *r, Fn *fn)
{
	Ref r1;
	int t;

	t = r->val;
	if (req(*r, R) || !fn->tmp[t].visit)
		return;
	r1 = newtmp(fn->tmp[t].name, fn->tmp[t].cls, fn);
	fn->tmp[r1.val].visit = t;
	fn->tmp[r1.val].wide = fn->tmp[t].wide;
	vgrow(&undo, ++nundo);
	undo[nundo-1] = (Undo){t, name[t]};
	name[t] = r1;
	*r = r1;
}

static void
renuse(Ref *r, Fn *fn)
{
	if (rtype(*r) != RTmp || (int)r->val >= nname || !fn->tmp[r->val].visit)
		return;
	*r = name[r->val];
	if (req(*r, R))
		/* uh, oh, warn */
		*r = UNDEF;
}

/* add the names at the end of b to the phis of its successor s */
static void
renphis(Blk *b, Blk *s, Fn *fn)
{
	Phi *p;
	int t;
	uint a;

	for (p=s->phi; p; p=p->link) {
		if (!p->visit) {
			for (a=0; a<p->narg; a++)
				if (p->blk[a] == b)
					renuse(&p->arg[a], fn);
			continue;
		}
		t = fn->tmp[p->to.val].visit;
		/* a table may name a block more than once */
		if (p->narg && p->blk[p->narg-1] == b)
			continue;
		/* a phi whose block is renamed names its variable */
		vgrow(&p->arg, p->narg+1);
		vgrow(&p->blk, p->narg+1);
		p->arg[p->narg] = req(name[t], R) ? UNDEF : name[t];
		p->blk[p->narg++] = b;
	}
}

static void
renblk(Blk *b, Fn *fn)
{
	Phi *p;
	Ins *i;
	uint n;

	for (p=b->phi; p; p=p->link)
		rendef(&p->to, fn);
	for (i=b->ins; i<&b->ins[b->nins]; i++) {
		renuse(&i->arg[0], fn);
		renuse(&i->arg[1], fn);
		rendef(&i->to, fn);
	}
	renuse(&b->jmp.arg, fn);
	if (b->s1)
		renphis(b, b->s1, fn);
	if (b->s2 && b->s2 != b->s1)
		renphis(b, b->s2, fn);
	if (b->jmp.type == Jjtbl)
		for (n=0; n<b->njtbl; n++)
			if (b->jtbl[n] != b->s1)
				renphis(b, b->jtbl[n], fn);
}

/* adds phis for the variables, and gives each definition a name */
static void
renvars(Fn *fn, Var *var, uint nvar)
{
	Blk *b;
	Phi *p;
	Var *v;
	uint *mark;

	phiins(fn, var, nvar);
	for (v=&var[1]; v<&var[nvar]; v++)
		fn->tmp[v->t].visit = v->t;
	nname = fn->ntmp;
	name = alloc(nname * sizeof name[0]);
	mark = alloc(fn->nblk * sizeof mark[0]);
	undo = vnew(0, sizeof undo[0], PFn);
	nundo = 0;
	for (b=fn->start; b;) {
		mark[b->id] = nundo;
		renblk(b, fn);
		if (b->dom) {
			b = b->dom;
			continue;
		}
		for (; b; b=b->idom) {
			while (nundo > mark[b->id]) {
				nundo--;
				name[undo[nundo].t] = undo[nundo].r;
			}
			if (b->dlink) {
				b = b->dlink;
				break;
			}
		}
	}
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			p->visit = 0;
}

/* Gives values that a pass left with several definitions, among them phis,
 * one each again.  requires rpo and use, breaks use */
void
redefine(Fn *fn)
{
	Blk *b, *s;
	Phi *p;
	Ins *i;
	Var *var, *v;
	Def *def;
	Blk **use;
	uint *index, nvar, ndef, nuse, a, k;
	int t;

	filldom(fn);
	index = alloc(fn->ntmp * sizeof index[0]);
	nvar = 1;
	ndef = nuse = 0;
	for (t=0; t<fn->ntmp; t++) {
		fn->tmp[t].visit = 0;
		if (t >= Tmp0 && fn->tmp[t].ndef > 1) {
			index[t] = nvar++;
			ndef += fn->tmp[t].ndef;
			nuse += fn->tmp[t].nuse;
		}
	}
	if (nvar == 1)
		return;
	var = alloc(nvar * sizeof var[0]);
	def = alloc(ndef * sizeof def[0]);
	use = alloc(nuse * sizeof use[0]);
	for (t=Tmp0; t<fn->ntmp; t++)
		if (index[t]) {
			v = &var[index[t]];
			v->t = t;
			v->def = def;
			v->use = use;
			def += fn->tmp[t].ndef;
			use += fn->tmp[t].nuse;
		}
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link) {
			p->visit = 0;
			if (index[p->to.val]) {
				v = &var[index[p->to.val]];
				v->in = b->id+1;
				v->def[v->ndef++] = (Def){b, p->cls};
			}
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			varuse(i->arg[0], b, index, var);
			varuse(i->arg[1], b, index, var);
			if (rtype(i->to) != RTmp || !index[i->to.val])
				continue;
			v = &var[index[i->to.val]];
			assert(v->in != b->id+1);
			v->in = b->id+1;
			v->def[v->ndef++] = (Def){b, i->cls};
		}
		varuse(b->jmp.arg, b, index, var);
		for (k=0; k<2+b->njtbl; k++) {
			s = k == 0 ? b->s1 : k == 1 ? b->s2 : b->jtbl[k-2];
			for (p=s ? s->phi : 0; p; p=p->link)
				for (a=0; a<p->narg; a++)
					if (p->blk[a] == b)
						varuse(p->arg[a], b, index, var);
		}
	}
	renvars(fn, var, nvar);
}

/* requires rpo and use, breaks use; returns 0 if it changed nothing */
int
ssa(Fn *fn)
{
	Blk *b, *b1;
	Var *var;
	uint nvar;

	filldom(fn);
	if (debug['N']) {
		fprintf(stderr, "\n> Dominators:\n");
		for (b1=fn->start; b1; b1=b1->link) {
			if (!b1->dom)
				continue;
			fprintf(stderr, "%10s:", b1->name);
			for (b=b1->dom; b; b=b->dlink)
				fprintf(stderr, " %s", b->name);
			fprintf(stderr, "\n");
		}
	}
	nvar = findvars(fn, &var);
	if (nvar > 1)
		renvars(fn, var, nvar);
	if (debug['N']) {
		fprintf(stderr, "\n> After SSA construction:\n");
		printfn(fn, stderr);
	}
	return nvar > 1;
}

static int
phicheck(Phi *p, Blk *b, Ref t)
{
	Blk *b1;
	uint n;

	for (n=0; n<p->narg; n++)
		if (req(p->arg[n], t)) {
			b1 = p->blk[n];
			if (b1 != b && !sdom(b, b1))
				return 1;
		}
	return 0;
}

/* require use and ssa */
void
ssacheck(Fn *fn)
{
	Tmp *t;
	Ins *i;
	Phi *p;
	Use *u;
	Blk *b, *bu;
	Ref r;

	for (t=&fn->tmp[Tmp0]; t-fn->tmp < fn->ntmp; t++) {
		if (t->ndef > 1)
			err("ssa temporary %%%s defined more than once",
				t->name);
		if (t->nuse > 0 && t->ndef == 0) {
			bu = fn->rpo[t->use[0].bid];
			goto Err;
		}
	}
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link) {
			r = p->to;
			t = &fn->tmp[r.val];
			for (u=t->use; u<&t->use[t->nuse]; u++) {
				bu = fn->rpo[u->bid];
				if (u->type == UPhi) {
					if (phicheck(u->u.phi, b, r))
						goto Err;
				} else
					if (bu != b && !sdom(b, bu))
						goto Err;
			}
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (rtype(i->to) != RTmp)
				continue;
			r = i->to;
			t = &fn->tmp[r.val];
			for (u=t->use; u<&t->use[t->nuse]; u++) {
				bu = fn->rpo[u->bid];
				if (u->type == UPhi) {
					if (phicheck(u->u.phi, b, r))
						goto Err;
				} else {
					if (bu == b) {
						if (u->type == UIns)
							if (u->u.ins <= i)
								goto Err;
					} else
						if (!sdom(b, bu))
							goto Err;
				}
			}
		}
	}
	return;
Err:
	if (t->visit)
		die("%%%s violates ssa invariant", t->name);
	else
		err("ssa temporary %%%s is used undefined in @%s",
			t->name, bu->name);
}
