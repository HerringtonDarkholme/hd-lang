#include "all.h"

#ifdef QBE_COUNT_WORK
THREAD uint64_t qbe_dom_work;
#define DOM_WORK() (qbe_dom_work++)
#else
#define DOM_WORK() ((void)0)
#endif

Blk *
newblk(void)
{
	static const Blk z = {.weight = -1};
	Blk *b;

	b = alloc(sizeof *b);
	*b = z;
	b->ins = vnew(0, sizeof b->ins[0], PFn);
	b->pred = vnew(0, sizeof b->pred[0], PFn);
	return b;
}

static int
issucc(Blk *bp, Blk *b)
{
	uint32_t k;

	if (bp->s1 == b || bp->s2 == b)
		return 1;
	if (bp->jmp.type == Jjtbl)
		for (k = 0; k < bp->njtbl; k++)
			if (bp->jtbl[k] == b)
				return 1;
	return 0;
}

static void
fixphis(Fn *f)
{
	Blk *b, *bp;
	Phi *p;
	uint n, n0;

	for (b=f->start; b; b=b->link) {
		assert(b->id < f->nblk);
		for (p=b->phi; p; p=p->link) {
			for (n=n0=0; n<p->narg; n++) {
				bp = p->blk[n];
				if (bp->id != -1u)
				if (issucc(bp, b)) {
					p->blk[n0] = bp;
					p->arg[n0] = p->arg[n];
					n0++;
				}
			}
			assert(n0 > 0);
			p->narg = n0;
		}
	}
}

static void
addpred(Blk *bp, Blk *b)
{
	if (b->npred > 0 && b->pred[b->npred-1] == bp)
		return;
	vgrow(&b->pred, ++b->npred);
	b->pred[b->npred-1] = bp;
}

void
fillpreds(Fn *f)
{
	Blk *b;
	uint32_t k;

	for (b=f->start; b; b=b->link)
		b->npred = 0;
	for (b=f->start; b; b=b->link) {
		if (b->s1)
			addpred(b, b->s1);
		if (b->s2 && b->s2 != b->s1)
			addpred(b, b->s2);
		if (b->jmp.type == Jjtbl)
			for (k = 0; k < b->njtbl; k++)
				addpred(b, b->jtbl[k]);
	}
}

static void
fillrpo(Fn *f)
{
	typedef struct { Blk *b; uint k; } PoFrame;
	Blk *b, *s1, *s2, *child, **p;
	PoFrame *stk, *top;
	uint cap, nstk;

	cap = 0;
	for (b=f->start; b; b=b->link) {
		b->id = -1u;
		cap++;
	}
	f->nblk = 0;
	if (f->start) {
		stk = alloc(cap * sizeof stk[0]);
		f->start->id = 0; /* marker */
		stk[0] = (PoFrame){f->start, 0};
		nstk = 1;
		while (nstk) {
			top = &stk[nstk - 1];
			b = top->b;
			if (top->k < 2) {
				s1 = b->s1;
				s2 = b->s2;
				if (s1 && s2 && s1->loop > s2->loop) {
					s1 = b->s2;
					s2 = b->s1;
				}
				child = top->k == 0 ? s1 : s2;
				top->k++;
			} else if (b->jmp.type == Jjtbl && top->k - 2 < b->njtbl) {
				child = b->jtbl[top->k - 2];
				top->k++;
			} else {
				b->id = f->nblk++;
				nstk--;
				continue;
			}
			if (child && child->id == -1u) {
				child->id = 0;
				stk[nstk++] = (PoFrame){child, 0};
			}
		}
	}
	vgrow(&f->rpo, f->nblk);
	for (p=&f->start; (b=*p);) {
		if (b->id == -1u) {
			*p = b->link;
		} else {
			b->id = f->nblk-b->id-1;
			f->rpo[b->id] = b;
			p = &b->link;
		}
	}
}

/* fill rpo, preds; prune dead blks */
void
fillcfg(Fn *f)
{
	fillrpo(f);
	fillpreds(f);
	fixphis(f);
}

/* Dominators by Lengauer and Tarjan (1979), "A Fast Algorithm for Finding
 * Dominators in a Flowgraph", TOPLAS 1(1), balanced path-compression version,
 * iterative (no native recursion): O((V + E) alpha(V)) worst-case time,
 * O(V) scratch space. Also populates the dominator tree children list
 * (dom/dlink), Euler-tour intervals (pre/post) for O(1) dom()/sdom(), and
 * dominator-tree depth (depth). */

typedef struct {
	uint bid;
	uint k;
} DomDfs;

static void
lt_compress(uint v, uint *ancestor, uint *label, uint *semi, uint *stk)
{
	uint n, a, u, au;

	n = 0;
	a = ancestor[v];
	while (ancestor[a] != 0) {
		DOM_WORK();
		stk[n++] = v;
		v = a;
		a = ancestor[a];
	}
	while (n > 0) {
		DOM_WORK();
		u = stk[--n];
		au = ancestor[u];
		if (semi[label[au]] < semi[label[u]])
			label[u] = label[au];
		ancestor[u] = ancestor[au];
	}
}

static uint
lt_eval(uint v, uint *ancestor, uint *label, uint *semi, uint *stk)
{
	DOM_WORK();
	if (ancestor[v] == 0)
		return label[v];
	lt_compress(v, ancestor, label, semi, stk);
	return semi[label[ancestor[v]]] >= semi[label[v]]
		? label[v] : label[ancestor[v]];
}

static void
lt_link(uint v, uint w, uint *ancestor, uint *label, uint *semi,
	uint *size, uint *child)
{
	uint s, t;

	s = w;
	while (semi[label[w]] < semi[label[child[s]]]) {
		if (size[s] + size[child[child[s]]] >= 2 * size[child[s]]) {
			ancestor[child[s]] = s;
			child[s] = child[child[s]];
		} else {
			size[child[s]] = size[s];
			s = ancestor[s] = child[s];
		}
	}
	label[s] = label[w];
	size[v] += size[w];
	if (size[v] < 2 * size[w]) {
		t = s;
		s = child[v];
		child[v] = t;
	}
	while (s != 0) {
		ancestor[s] = v;
		s = child[s];
	}
}

static void
filldom_lt(Fn *fn)
{
	enum { DomSmall = 64 };
	uint sbuf[12 * (DomSmall + 1)];
	DomDfs sdfs[DomSmall];
	uint *buf, *dfn, *vertex, *parent, *semi, *label, *ancestor;
	uint *size, *child, *bucket, *bnext, *domnum, *stk;
	DomDfs *dfs;
	Blk *b, *s;
	uint nblk, stride, ndfs, nd, i, p, w, v, u, pw;

	nblk = fn->nblk;
	for (b=fn->start; b; b=b->link)
		b->idom = 0;

	stride = nblk + 1;
	if (nblk <= DomSmall) {
		buf = sbuf;
		dfs = sdfs;
	} else {
		buf = malloc(12 * (size_t)stride * sizeof buf[0]);
		dfs = malloc((size_t)nblk * sizeof dfs[0]);
		if (!buf || !dfs)
			die("filldom, out of memory");
	}
	dfn      = buf + 0 * stride;
	vertex   = buf + 1 * stride;
	parent   = buf + 2 * stride;
	semi     = buf + 3 * stride;
	label    = buf + 4 * stride;
	ancestor = buf + 5 * stride;
	size     = buf + 6 * stride;
	child    = buf + 7 * stride;
	bucket   = buf + 8 * stride;
	bnext    = buf + 9 * stride;
	domnum   = buf + 10 * stride;
	stk      = buf + 11 * stride;

	memset(dfn, 0, (size_t)nblk * sizeof dfn[0]);

	/* Step 1: iterative DFS preorder numbering from fn->start (id == 0). */
	dfn[0] = 1;
	vertex[1] = 0;
	parent[1] = 0;
	ndfs = 1;
	dfs[0] = (DomDfs){0, 0};
	nd = 1;
	while (nd > 0) {
		DomDfs *fr = &dfs[nd - 1];
		b = fn->rpo[fr->bid];
		s = 0;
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
			nd--;
			continue;
		}
		if (s && !dfn[s->id]) {
			w = ++ndfs;
			dfn[s->id] = w;
			vertex[w] = s->id;
			parent[w] = dfn[b->id];
			dfs[nd++] = (DomDfs){s->id, 0};
		}
	}
	assert(ndfs == nblk);

	semi[0] = 0;
	label[0] = 0;
	ancestor[0] = 0;
	size[0] = 0;
	child[0] = 0;
	bucket[0] = 0;
	for (i=1; i<=ndfs; i++) {
		semi[i] = i;
		label[i] = i;
		ancestor[i] = 0;
		size[i] = 1;
		child[i] = 0;
		bucket[i] = 0;
		bnext[i] = 0;
		domnum[i] = 0;
	}

	/* Steps 2 & 3: semidominators and implicit immediate dominators. */
	for (i=ndfs; i>=2; i--) {
		w = i;
		b = fn->rpo[vertex[w]];
		for (p=0; p<b->npred; p++) {
			v = dfn[b->pred[p]->id];
			if (!v)
				continue;
			u = lt_eval(v, ancestor, label, semi, stk);
			if (semi[u] < semi[w])
				semi[w] = semi[u];
		}
		bnext[w] = bucket[semi[w]];
		bucket[semi[w]] = w;
		pw = parent[w];
		lt_link(pw, w, ancestor, label, semi, size, child);
		while (bucket[pw] != 0) {
			v = bucket[pw];
			bucket[pw] = bnext[v];
			u = lt_eval(v, ancestor, label, semi, stk);
			domnum[v] = semi[u] < semi[v] ? u : pw;
		}
	}

	/* Step 4: explicit immediate dominators. */
	domnum[1] = 0;
	for (i=2; i<=ndfs; i++) {
		if (domnum[i] != semi[i])
			domnum[i] = domnum[domnum[i]];
		fn->rpo[vertex[i]]->idom = fn->rpo[vertex[domnum[i]]];
	}

	if (nblk > DomSmall) {
		free(buf);
		free(dfs);
	}
}

/* Bounded Cooper-Harvey-Kennedy fast path (at most 4 passes and 4*nblk
 * intersect hops = O(V + E)) that falls back to balanced iterative
 * Lengauer-Tarjan (O((V + E) alpha(V))) whenever the CFG has deep merges
 * or slow convergence. On acyclic CFGs (no back-edges in RPO), one pass
 * is exact. */
void
filldom(Fn *fn)
{
	Blk *b, *d, *b1, *b2, *bt;
	uint nblk, n, p, budget, pass;
	int ch, has_back, fallback;
	int depth;

	for (b=fn->start; b; b=b->link) {
		b->idom = 0;
		b->dom = 0;
		b->dlink = 0;
	}
	nblk = fn->nblk;
	if (!fn->start || nblk == 0)
		return;
	if (nblk == 1) {
		fn->start->pre = 0;
		fn->start->post = 1;
		fn->start->depth = 0;
		return;
	}

	budget = 4 * nblk;
	has_back = 0;
	fallback = 0;
	for (pass=0; pass<4; pass++) {
		ch = 0;
		for (n=1; n<nblk; n++) {
			b = fn->rpo[n];
			if (b->npred == 1) {
				d = b->pred[0];
				if (d->id >= n)
					has_back = 1;
				if (!d->idom && d != fn->start)
					d = 0;
			} else {
				d = 0;
				for (p=0; p<b->npred; p++) {
					b2 = b->pred[p];
					if (b2->id >= n)
						has_back = 1;
					if (!b2->idom && b2 != fn->start)
						continue;
					if (!d) {
						d = b2;
						continue;
					}
					b1 = d;
					while (b1 != b2) {
						if (b1->id < b2->id) {
							bt = b1;
							b1 = b2;
							b2 = bt;
						}
						while (b1->id > b2->id) {
							DOM_WORK();
							if (budget == 0) {
								fallback = 1;
								goto DoneCHK;
							}
							budget--;
							b1 = b1->idom;
							assert(b1);
						}
					}
					d = b1;
				}
			}
			if (d != b->idom) {
				ch = 1;
				b->idom = d;
			}
		}
		if (!ch || (!has_back && pass == 0))
			break;
	}
	if (pass == 4)
		fallback = 1;
DoneCHK:
	if (fallback)
		filldom_lt(fn);

	for (b=fn->start; b; b=b->link)
		if ((d=b->idom)) {
			assert(d != b);
			b->dlink = d->dom;
			d->dom = b;
		}

	/* b1 dominates b2 when its interval contains b2's */
	n = 0;
	depth = 0;
	for (b=fn->start; b;) {
		b->pre = n++;
		b->depth = depth;
		if (b->dom) {
			b = b->dom;
			depth++;
			continue;
		}
		for (; b; b=b->idom, depth--) {
			b->post = n++;
			if (b->dlink) {
				b = b->dlink;
				break;
			}
		}
	}
}

int
sdom(Blk *b1, Blk *b2)
{
	assert(b1 && b2);
	return b1->pre < b2->pre && b2->post < b1->post;
}

int
dom(Blk *b1, Blk *b2)
{
	return b1 == b2 || sdom(b1, b2);
}

static void
loopmark(Blk *hd, Blk *b, void f(Blk *, Blk *), Blk **stk)
{
	uint nstk, p;
	Blk *cur, *pred;

	if (b->id < hd->id || b->visit == hd->id)
		return;
	b->visit = hd->id;
	stk[0] = b;
	nstk = 1;
	while (nstk) {
		cur = stk[--nstk];
		f(hd, cur);
		for (p=cur->npred; p-- > 0;) {
			pred = cur->pred[p];
			if (pred->id < hd->id || pred->visit == hd->id)
				continue;
			pred->visit = hd->id;
			stk[nstk++] = pred;
		}
	}
}

void
loopiter(Fn *fn, void f(Blk *, Blk *))
{
	uint n, p;
	Blk *b, **stk;

	stk = alloc(fn->nblk * sizeof stk[0]);
	for (b=fn->start; b; b=b->link)
		b->visit = -1u;
	for (n=0; n<fn->nblk; ++n) {
		b = fn->rpo[n];
		for (p=0; p<b->npred; ++p)
			if (b->pred[p]->id >= n)
				loopmark(b, b->pred[p], f, stk);
	}
}

/* dominator tree depth */
void
filldepth(Fn *fn)
{
	Blk *b, *d;
	int depth;

	for (b=fn->start; b; b=b->link)
		b->depth = -1;

	fn->start->depth = 0;

	for (b=fn->start; b; b=b->link) {
		if (b->depth != -1)
			continue;
		depth = 1;
		for (d=b->idom; d->depth==-1; d=d->idom)
			depth++;
		depth += d->depth;
		b->depth = depth;
		for (d=b->idom; d->depth==-1; d=d->idom)
			d->depth = --depth;
	}
}

/* least common ancestor in dom tree */
Blk *
lca(Blk *b1, Blk *b2)
{
	if (!b1)
		return b2;
	if (!b2)
		return b1;
	while (b1->depth > b2->depth)
		b1 = b1->idom;
	while (b2->depth > b1->depth)
		b2 = b2->idom;
	while (b1 != b2) {
		b1 = b1->idom;
		b2 = b2->idom;
	}
	return b1;
}

static THREAD int loop_found;

void
multloop(Blk *hd, Blk *b)
{
	(void)hd;
	if (b->loop < 100000000)
		b->loop *= 10;
	loop_found = 1;
}

int
fillloop(Fn *fn)
{
	Blk *b;

	for (b=fn->start; b; b=b->link)
		b->loop = 1;
	loop_found = 0;
	loopiter(fn, multloop);
	return loop_found;
}

static void
uffind(Blk **pb, Blk **uf)
{
	Blk *r, *x, *next;

	r = *pb;
	while (uf[r->id])
		r = uf[r->id];
	x = *pb;
	while (uf[x->id] && uf[x->id] != r) {
		next = uf[x->id];
		uf[x->id] = r;
		x = next;
	}
	*pb = r;
}

/* requires rpo and no phis, breaks cfg */
void
simpljmp(Fn *fn)
{

	Blk **uf; /* union-find */
	Blk **p, *b, *ret;

	/* The return registers every return agrees on, for the tail calls
	 * of the emitters: the merged return block below carries none, so
	 * only the first call (before any merge) records them. retok: 0 not
	 * recorded yet, 1 retarg holds them, -1 no return or they differ. */
	if (fn->retok == 0) {
		fn->retok = -1;
		for (b=fn->start; b; b=b->link)
			if (b->jmp.type == Jret0) {
				if (fn->retok < 0) {
					fn->retarg = b->jmp.arg;
					fn->retok = 1;
				} else if (!req(fn->retarg, b->jmp.arg)) {
					fn->retarg = R;
					fn->retok = -1;
					break;
				}
			}
	}
	ret = newblk();
	ret->id = fn->nblk++;
	ret->jmp.type = Jret0;
	uf = alloc(fn->nblk * sizeof uf[0]);
	for (b=fn->start; b; b=b->link) {
		assert(!b->phi);
		if (b->jmp.type == Jret0) {
			b->jmp.type = Jjmp;
			b->s1 = ret;
		}
		if (b->nins == 0)
		if (b->jmp.type == Jjmp) {
			uffind(&b->s1, uf);
			if (b->s1 != b)
				uf[b->id] = b->s1;
		}
	}
	for (p=&fn->start; (b=*p); p=&b->link) {
		if (b->s1)
			uffind(&b->s1, uf);
		if (b->s2)
			uffind(&b->s2, uf);
		if (b->s1 && b->s1 == b->s2) {
			b->jmp.type = Jjmp;
			b->jmp.arg = R; /* a jnz selector left on a jmp (rv64 keeps jnz to here) */
			b->s2 = 0;
		}
		if (b->jmp.type == Jjtbl) {
			uint32_t k;
			int allsame = 1;
			for (k = 0; k < b->njtbl; k++) {
				uffind(&b->jtbl[k], uf);
				if (b->jtbl[k] != b->s1)
					allsame = 0;
			}
			if (allsame) {
				b->jmp.type = Jjmp;
				b->jmp.arg = R;
				b->jtbl = 0;
				b->njtbl = 0;
			}
		}
		/* only conditional jumps share a return: a jump to
		 * one is a taken branch more, as in LLVM's tail
		 * duplication */
		if (b->jmp.type == Jjmp && b->s1 == ret) {
			b->jmp.type = Jret0;
			b->s1 = 0;
		}
	}
	*p = ret;
}

int
ifgraph(Blk *ifb, Blk **pthenb, Blk **pelseb, Blk **pjoinb)
{
	Blk *s1, *s2, **t;

	if (ifb->jmp.type != Jjnz)
		return 0;

	s1 = ifb->s1;
	s2 = ifb->s2;
	if (s1->id > s2->id) {
		s1 = ifb->s2;
		s2 = ifb->s1;
		t = pthenb;
		pthenb = pelseb;
		pelseb = t;
	}
	if (s1 == s2)
		return 0;

	if (s1->jmp.type != Jjmp || s1->npred != 1)
		return 0;

	if (s1->s1 == s2) {
		/* if-then / if-else */
		if (s2->npred != 2)
			return 0;
		*pthenb = s1;
		*pelseb = ifb;
		*pjoinb = s2;
		return 1;
	}

	if (s2->jmp.type != Jjmp || s2->npred != 1)
		return 0;
	if (s1->s1 != s2->s1 || s1->s1->npred != 2)
		return 0;

	assert(s1->s1 != ifb);
	*pthenb = s1;
	*pelseb = s2;
	*pjoinb = s1->s1;
	return 1;
}

typedef struct Jmp Jmp;

struct Jmp {
	int type;
	Ref arg;
	Blk *s1, *s2;
	Blk **jtbl;
	uint32_t njtbl;
};

static int
jmpeq(Jmp *a, Jmp *b)
{
	if (a->type == Jjtbl || b->type == Jjtbl)
		return 0;
	return a->type == b->type && req(a->arg, b->arg)
		&& a->s1 == b->s1 && a->s2 == b->s2;
}

static int
jmpnophi(Jmp *j)
{
	uint32_t k;

	if (j->s1 && j->s1->phi)
		return 0;
	if (j->s2 && j->s2->phi)
		return 0;
	if (j->type == Jjtbl)
		for (k = 0; k < j->njtbl; k++)
			if (j->jtbl[k]->phi)
				return 0;
	return 1;
}

/* require cfg rpo, breaks use */
void
simplcfg(Fn *fn)
{
	Ins cpy, *i;
	Blk *b, *bb, **pb;
	Jmp *jmp, *j, *jj;
	Phi *p;
	int *empty, done;
	uint n;

	if (debug['C']) {
		fprintf(stderr, "\n> Before CFG simplification:\n");
		printfn(fn, stderr);
	}

	cpy = (Ins){.op = Ocopy};
	for (b=fn->start; b; b=b->link)
		if (b->npred == 1) {
			bb = b->pred[0];
			for (p=b->phi; p; p=p->link) {
				cpy.cls = p->cls;
				cpy.to = p->to;
				cpy.arg[0] = phiarg(p, bb);
				addins(&bb->ins, &bb->nins, &cpy);
			}
			b->phi = 0;
		}

	int cfg_changed = 0;
	jmp = alloc(fn->nblk * sizeof jmp[0]);
	empty = alloc(fn->nblk * sizeof empty[0]);
	for (b=fn->start; b; b=b->link) {
		jmp[b->id].type = b->jmp.type;
		jmp[b->id].arg = b->jmp.arg;
		jmp[b->id].s1 = b->s1;
		jmp[b->id].s2 = b->s2;
		jmp[b->id].jtbl = b->jtbl;
		jmp[b->id].njtbl = b->njtbl;
		empty[b->id] = !b->phi;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op != Onop && i->op != Odbgloc) {
				empty[b->id] = 0;
				break;
			}
	}

	do {
		done = 1;
		for (b=fn->start; b; b=b->link) {
			if (b->id == -1u)
				continue;
			j = &jmp[b->id];
			if (j->type == Jjmp && j->s1->npred == 1) {
				assert(!j->s1->phi);
				addbins(&b->ins, &b->nins, j->s1);
				empty[b->id] &= empty[j->s1->id];
				jj = &jmp[j->s1->id];
				pb = (Blk*[]){jj->s1, jj->s2, 0};
				for (; (bb=*pb); pb++)
					for (p=bb->phi; p; p=p->link) {
						n = phiargn(p, j->s1);
						p->blk[n] = b;
					}
				if (jj->type == Jjtbl) {
					uint32_t jk, jp;
					for (jk = 0; jk < jj->njtbl; jk++) {
						bb = jj->jtbl[jk];
						if (bb == jj->s1)
							continue;
						for (jp = 0; jp < jk; jp++)
							if (jj->jtbl[jp] == bb)
								break;
						if (jp < jk)
							continue;
						for (p=bb->phi; p; p=p->link) {
							n = phiargn(p, j->s1);
							p->blk[n] = b;
						}
					}
				}
				j->s1->id = -1u;
				*j = *jj;
				done = 0;
				cfg_changed = 1;
			}
			else if (j->type == Jjnz
			&& empty[j->s1->id] && empty[j->s2->id]
			&& jmpeq(&jmp[j->s1->id], &jmp[j->s2->id])
			&& jmpnophi(&jmp[j->s1->id])) {
				*j = jmp[j->s1->id];
				done = 0;
				cfg_changed = 1;
			}
		}
	} while (!done);

	if (cfg_changed) {
		for (b=fn->start; b; b=b->link)
			if (b->id != -1u) {
				j = &jmp[b->id];
				b->jmp.type = j->type;
				b->jmp.arg = j->arg;
				b->s1 = j->s1;
				b->s2 = j->s2;
				b->jtbl = j->jtbl;
				b->njtbl = j->njtbl;
				assert(!j->s1 || j->s1->id != -1u);
				assert(!j->s2 || j->s2->id != -1u);
				if (j->type == Jjtbl) {
					uint32_t jk;
					for (jk = 0; jk < j->njtbl; jk++)
						assert(j->jtbl[jk]->id != -1u);
				}
			}
		fillcfg(fn);
	}

	if (debug['C']) {
		fprintf(stderr, "\n> After CFG simplification:\n");
		printfn(fn, stderr);
	}
}

/* is b empty, on the way to a join that has phis? */
static int
isway(Fn *fn, Blk *b)
{
	Ins *i;

	if (b == fn->start || b->jmp.type != Jjmp || b->phi
	|| !b->s1->phi || b->s1 == b)
		return 0;
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op != Onop && i->op != Odbgloc)
			return 0;
	return 1;
}

typedef struct Class Class;

/* the empty blocks of the class of whose argument of one more phi is arg */
struct Class {
	uint of;
	uint is;
	Ref arg;
};

/* Leaves one of the empty blocks that give a join the same values. Each has the
 * same moves once its values have registers, and the one that is not laid out in
 * front of the join would be a jump more on its way. In LLVM the phi has the
 * value for each way instead (TryToSimplifyUncondBranchFromEmptyBlock), and the
 * moves of a critical edge go to one block again after that.
 *
 * The phis of a join part its empty blocks into classes, each phi those that the
 * one before it left: as Hopcroft's algorithm parts the states of a machine, but
 * in one round. Linear in the blocks and the arguments of the phis.
 *
 * Requires rpo and preds, and returns 1 if it breaks them and use. */
int
joinsame(Fn *fn)
{
	Blk *b, *s, **one, **same;
	Class *tab, *c;
	Phi *p;
	uint n, a, h, size, narg, next, *way, *cls;
	int any;

	way = alloc(fn->nblk * sizeof way[0]);
	cls = alloc(fn->nblk * sizeof cls[0]);
	any = 0;
	for (b=fn->start; b; b=b->link)
		if (isway(fn, b)) {
			cls[b->id] = b->s1->id + 1;
			any |= ++way[b->s1->id] > 1;
		}
	if (!any)
		return 0;
	narg = 0;
	for (b=fn->start; b; b=b->link)
		if (way[b->id] > 1)
			for (p=b->phi; p; p=p->link)
				narg += way[b->id];
	for (size=8; size<2*narg; size*=2)
		;
	tab = alloc(size * sizeof tab[0]);
	next = fn->nblk + 1;
	for (b=fn->start; b; b=b->link)
		if (way[b->id] > 1)
			for (p=b->phi; p; p=p->link)
				for (a=0; a<p->narg; a++) {
					n = p->blk[a]->id;
					if (!cls[n])
						continue;
					h = (cls[n] ^ p->arg[a].val * 8
						^ p->arg[a].type) * 0x9E3779B1;
					h ^= h >> 15;
					for (;; h++) {
						c = &tab[h & (size-1)];
						if (!c->of) {
							c->of = cls[n];
							c->is = next++;
							c->arg = p->arg[a];
							break;
						}
						if (c->of == cls[n] && req(c->arg, p->arg[a]))
							break;
					}
					cls[n] = c->is;
				}

	one = alloc(next * sizeof one[0]);
	same = alloc(fn->nblk * sizeof same[0]);
	any = 0;
	for (b=fn->start; b; b=b->link) {
		same[b->id] = b;
		if (!cls[b->id] || way[b->s1->id] < 2)
			continue;
		s = one[cls[b->id]];
		if (!s) {
			one[cls[b->id]] = b;
			continue;
		}
		same[b->id] = s;
		if (s->weight >= 0)
			s->weight = b->weight < 0 ? -1 : s->weight + b->weight;
		any = 1;
	}
	if (!any)
		return 0;
	for (b=fn->start; b; b=b->link) {
		if (b->s1)
			b->s1 = same[b->s1->id];
		if (b->s2)
			b->s2 = same[b->s2->id];
		for (a=0; a<b->njtbl; a++)
			b->jtbl[a] = same[b->jtbl[a]->id];
		if (b->jmp.type == Jjnz && b->s1 == b->s2) {
			b->jmp.type = Jjmp;
			b->jmp.arg = R;
			b->s2 = 0;
		}
	}
	return 1;
}

static int
is_pure_int_op(Ins *i)
{
	int op = i->op;

	if (optab[op].pinned || KBASE(i->cls) != 0)
		return 0;
	if (op == Odiv || op == Orem || op == Oudiv || op == Ourem)
		return 0;
	if (op == Ocopy || isext(op))
		return 1;
	if (!optab[op].canfold)
		return 0;
	if (op == Ostosi || op == Ostoui || op == Odtosi || op == Odtoui
	|| op == Ocast || (Ocmps <= op && op <= Ocmpd1))
		return 0;
	return 1;
}

/* What the constant r is, where a jump is threaded: a number, or an address,
 * which only that of hd's heap is. A reference to nothing has that address. */
static int
constant(Fn *fn, Ref r, Con *c)
{
	Tmp *t;

	if (rtype(r) == RCon && fn->con[r.val].type == CBits) {
		*c = fn->con[r.val];
		return 1;
	}
	if (rtype(r) != RTmp)
		return 0;
	t = &fn->tmp[r.val];
	*c = (Con){.type = CAddr};
	return t->ndef == 1 && t->def && t->def->op == Oheap;
}

/* i's value for the constants a and b */
static int
evalins(Con *c, Ins *i, Con *a, Con *b)
{
	if (i->op == Ocopy) {
		*c = *a;
		return a->type == CBits || i->cls == Kl;
	}
	if (a->type == CAddr && b->type == CBits && b->bits.i == 0
	&& i->op == Oadd && i->cls == Kl) {
		*c = *a;
		return 1;
	}
	if (a->type == CAddr && b->type == CAddr) {
		*c = (Con){.type = CBits, .bits.i = i->op == Oceql};
		return i->op == Oceql || i->op == Ocnel;
	}
	return a->type == CBits && b->type == CBits
		&& !foldint(c, i->op, KWIDE(i->cls), a, b) && c->type == CBits;
}

static int
thread_eval_ref(Fn *fn, Blk *b, Blk *P, Ref r, Ref *eref, Con *econ, int neval, Con *out)
{
	Phi *q;
	Ref a;
	int k;

	if (constant(fn, r, out))
		return 1;
	if (rtype(r) != RTmp)
		return 0;
	for (k = 0; k < neval; k++)
		if (req(eref[k], r)) {
			*out = econ[k];
			return 1;
		}
	for (q = b->phi; q; q = q->link)
		if (req(q->to, r)) {
			a = phiarg(q, P);
			return constant(fn, a, out);
		}
	return 0;
}

static void
phi_append(Phi *p, Blk *bp, Ref arg)
{
	vgrow(&p->arg, p->narg + 1);
	vgrow(&p->blk, p->narg + 1);
	p->arg[p->narg] = arg;
	p->blk[p->narg] = bp;
	p->narg++;
}

/* what is known of temporaries at a place of a walk over blocks */
typedef struct {
	uint *gen;  /* con is of this walk if it is cur */
	uint cur;
	Con *con;
} Known;

static int
knownref(Fn *fn, Known *k, Ref r, Con *c)
{
	if (constant(fn, r, c))
		return 1;
	if (rtype(r) != RTmp || k->gen[r.val] != k->cur)
		return 0;
	*c = k->con[r.val];
	return 1;
}

/* an address has bits too: what is added to it */
static int
iszero(Con *c)
{
	return c->type == CBits && c->bits.i == 0;
}

static void
knownins(Fn *fn, Known *k, Ins *i)
{
	Con c0, c1, c;

	if (rtype(i->to) != RTmp)
		return;
	k->gen[i->to.val] = 0;
	if (i->op == Oand
	&& ((knownref(fn, k, i->arg[0], &c0) && iszero(&c0))
	|| (knownref(fn, k, i->arg[1], &c0) && iszero(&c0)))) {
		k->gen[i->to.val] = k->cur;
		k->con[i->to.val] = c0;
		return;
	}
	if (!is_pure_int_op(i) || !knownref(fn, k, i->arg[0], &c0))
		return;
	c1 = (Con){.type = CBits};
	if (!req(i->arg[1], R) && !knownref(fn, k, i->arg[1], &c1))
		return;
	if (!evalins(&c, i, &c0, &c1))
		return;
	k->gen[i->to.val] = k->cur;
	k->con[i->to.val] = c;
}

/* what the jump to p tells of the value that it tests */
static void
knownjmp(Fn *fn, Known *k, Blk *p)
{
	Blk *q;
	Ins *i;
	Ref r;
	int one, x;

	if (p->npred != 1)
		return;
	q = p->pred[0];
	r = q->jmp.arg;
	if (q->jmp.type != Jjnz || q->s1 == q->s2
	|| rtype(r) != RTmp || fn->tmp[r.val].cls != Kw)
		return;
	one = p == q->s1;
	if (one) {
		/* not 0, which is 1 only for a comparison */
		for (i=&q->ins[q->nins]; i-->q->ins;)
			if (req(i->to, r))
				break;
		if (i < q->ins || !iscmp(i->op, &x, &x))
			return;
	}
	k->gen[r.val] = k->cur;
	k->con[r.val] = (Con){.type = CBits, .bits.i = one};
}

/* does ifconvert() take b for one side of an if */
static int
isarm(Blk *b)
{
	Ins *i;
	uint n;

	n = 0;
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (is_pure_int_op(i))
			n += i->op != Ocopy;
		else if (i->op != Onop && i->op != Odbgloc)
			return 0;
	return b->npred == 1 && n <= 3;
}

/* What a block does that threadvars() may copy to the end of a block that
 * jumps to it.  A way goes over those from TJoin on. */
enum {
	TNo,
	TRet, /* returns */
	TJoin, /* goes on to another */
	TTest, /* computes something and tests it */
	TBare, /* tests a variable */
};

enum { MaxThread = 24, MaxWork = 8, MaxWay = 4 * MaxThread };

static int
threadkind(Fn *fn, Blk *b)
{
	Ins *i;
	uint a, work, loads;
	int kind;

	if (isret(b->jmp.type))
		kind = TRet;
	else if (b->jmp.type == Jjmp && !b->s1->phi)
		kind = TJoin;
	else if (b->jmp.type == Jjnz && b->s1 != b->s2
	&& !b->s1->phi && !b->s2->phi)
		kind = TTest;
	else
		return TNo;
	if (b->phi || b->nins > MaxThread)
		return TNo;
	/* a loop keeps its one way in */
	for (a=0; a<b->npred; a++)
		if (b->pred[a]->id >= b->id)
			return TNo;
	work = loads = 0;
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (rtype(i->to) == RTmp && fn->tmp[i->to.val].phi)
			return TNo;
		else if (i->op == Onop || i->op == Odbgloc || i->op == Ocopy)
			continue;
		else if (kind != TRet && isload(i->op))
			loads++;
		else if (++work > MaxWork
		|| !(is_pure_int_op(i) || (kind == TRet && i->op == Oretval)))
			return TNo;
	return kind == TTest && work + loads == 0 ? TBare : kind;
}

/* the instructions of b run at the end of p too, which no longer goes there */
static void
copyend(Blk *p, Blk *b)
{
	addbins(&p->ins, &p->nins, b);
	if (b->weight > 0 && p->weight > 0)
		b->weight = p->weight < b->weight ? b->weight - p->weight : 0;
}

static void
endas(Fn *fn, Blk *p, Blk *b, char *kind)
{
	copyend(p, b);
	p->jmp = b->jmp;
	p->s1 = b->s1;
	p->s2 = b->s2;
	kind[p->id] = threadkind(fn, p);
}

/* Jump threading, after LLVM's JumpThreading: a block that ends in a test of
 * what a block before it has set is copied to the end of that block, which
 * then goes straight on. `&&`, `||` and an inlined function that gives a bool
 * leave a variable that each way sets, and that one block tests for all.
 *
 * ssa() has yet to run, so a copy of an instruction only sets its variable
 * once more.  It leaves alone what has phis already.
 *
 * A block also knows what the jump to it tells: past `if a`, `a && b` is 0 on
 * the way where a is.  Such a test may load, as one of a text against a short
 * literal does, whose load is safe only for one length: the way that knows the
 * answer drops the load, and the other one has no join in front of its test.
 *
 * A way goes on for as long as it knows the answers. An inlined function that
 * compares gives one of three numbers, which its caller tests one after the
 * other, or hands on as a number of its own: whoever sets it goes to what
 * becomes of it at once. It stops in front of a loop, which keeps one way in.
 *
 * A block that only returns goes to the end of each that jumps to it, so
 * that a way through the function which needs no frame ends without one, as
 * in LLVM's TailDuplicator.
 *
 * A test that ifconvert() can turn into a conditional move stays.
 *
 * cost: a block is read three times, and at most MaxWay instructions more
 * for each block that ends in a jump: its way is no longer than that.  Without
 * a bound, n arms that each set a constant in front of n tests of it would read
 * and copy n * n of them.  A way past it still ends in the test it had.
 *
 * requires rpo pred use, before ssa; breaks them */
int
threadvars(Fn *fn)
{
	Known k;
	Blk *b, *p, *to, **way;
	Ins *i;
	Con c;
	uint n, a, nway, end, work;
	char *kind;
	int any, changed;
	Ref r;

	changed = 0;
	kind = alloc(fn->nblk);
	any = 0;
	for (n=fn->nblk; n-->1;) {
		b = fn->rpo[n];
		/* a join that leads to no test is of no use */
		if (b->jmp.type != Jjmp || kind[b->s1->id] >= TJoin)
			kind[n] = threadkind(fn, b);
		any |= kind[n];
	}
	if (!any)
		return 0;
	k.gen = alloc(fn->ntmp * sizeof k.gen[0]);
	k.con = alloc(fn->ntmp * sizeof k.con[0]);
	k.cur = 0;

	/* What is known: from p on, over each block that p decides. A block in
	 * front of p has gone on already, so p is still what it was. */
	way = vnew(0, sizeof way[0], PFn);
	for (n=0; n<fn->nblk; n++) {
		p = fn->rpo[n];
		if (p->jmp.type != Jjmp || kind[p->s1->id] < TJoin)
			continue;
		k.cur++;
		knownjmp(fn, &k, p);
		for (i=p->ins; i<&p->ins[p->nins]; i++)
			knownins(fn, &k, i);
		nway = end = work = 0;
		to = 0;
		for (b=p->s1; kind[b->id] >= TJoin;) {
			work += b->nins + 1;
			if (work > MaxWay)
				break;
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				knownins(fn, &k, i);
			vgrow(&way, ++nway);
			way[nway-1] = b;
			if (b->jmp.type == Jjmp)
				b = b->s1;
			else if (knownref(fn, &k, b->jmp.arg, &c)
			&& c.type == CBits) {
				b = (uint32_t)c.bits.i ? b->s1 : b->s2;
				to = b;
				end = nway;
			} else
				break;
		}
		if (!end)
			continue;
		for (a=0; a<end; a++)
			copyend(p, way[a]);
		p->s1 = to;
		if (kind[to->id] == TRet)
			endas(fn, p, to, kind);
		changed = 1;
	}

	/* What is not: a test alone, and the way out. The successors of a block
	 * are done before it. */
	for (n=fn->nblk; n-->1;) {
		b = fn->rpo[n];
		if (kind[n] != TRet && kind[n] != TBare)
			continue;
		for (a=0; a<b->npred; a++) {
			p = b->pred[a];
			if (p->jmp.type != Jjmp || p->s1 != b)
				continue;
			if (kind[n] == TBare && b->npred == 2 && isarm(p)) {
				r = b->jmp.arg;
				for (i=&b->ins[b->nins]; i-->b->ins;)
					if (i->op == Ocopy && req(i->to, r))
						r = i->arg[0];
				for (i=p->ins; i<&p->ins[p->nins]; i++)
					if (req(i->to, r))
						break;
				if (rtype(r) != RTmp || i == &p->ins[p->nins])
					continue;
			}
			endas(fn, p, b, kind);
			changed = 1;
		}
	}
	return changed;
}

static int
dom_by_single_pred_succ(Blk *b, Blk *x)
{
	uint32_t k;

	if (b->s1 && b->s1->npred == 1 && dom(b->s1, x))
		return 1;
	if (b->s2 && b->s2->npred == 1 && dom(b->s2, x))
		return 1;
	if (b->jmp.type == Jjtbl)
		for (k = 0; k < b->njtbl; k++)
			if (b->jtbl[k]->npred == 1 && dom(b->jtbl[k], x))
				return 1;
	return 0;
}

/* what an argument of an instruction in b is on the way from p */
static Ref
argfrom(Fn *fn, Blk *b, Blk *p, Ref r)
{
	Phi *q;

	if (rtype(r) == RTmp && r.val >= Tmp0)
		for (q=b->phi; q; q=q->link)
			if (req(q->to, r))
				return phiarg(q, p);
	return r;
}

/* Two whole numbers that are the same one on the way from p compare as 0 and 0
 * do.  Who returns the shorter of two lengths for equal bytes has its caller
 * find that it is no less than the shorter one. */
static int
cmpself(Fn *fn, Blk *b, Blk *p, Ins *i, Con *res)
{
	static const Con zero = {.type = CBits};
	Con c;
	int k, cc;

	if (!iscmp(i->op, &k, &cc) || KBASE(k) != 0
	|| rtype(i->arg[0]) != RTmp
	|| !req(argfrom(fn, b, p, i->arg[0]), argfrom(fn, b, p, i->arg[1])))
		return 0;
	c = zero;
	return evalins(res, i, &c, &c);
}

static int
threadjmp_round(Fn *fn)
{
	Blk **tp_pred, **tp_tgt, **utgt;
	uchar *touched;
	uint orig_nblk, bi, pi, nreal, nt, nu, k, m, ui;
	int orig_ntmp, changed = 0;

	orig_nblk = fn->nblk;
	orig_ntmp = fn->ntmp;
	{
		int any_cand = 0;
		for (bi = 0; bi < orig_nblk; bi++) {
			Blk *b = fn->rpo[bi];
			if (b != fn->start && b->npred > 0 && b->phi
			&& ((b->jmp.type == Jjnz && b->s1 != b->s2) || b->jmp.type == Jjtbl)) {
				any_cand = 1;
				break;
			}
		}
		if (!any_cand)
			return 0;
	}
	touched = alloc(orig_nblk);
	tp_pred = vnew(0, sizeof tp_pred[0], PHeap);
	tp_tgt = vnew(0, sizeof tp_tgt[0], PHeap);
	utgt = vnew(0, sizeof utgt[0], PHeap);

	for (bi = 0; bi < orig_nblk; bi++) {
		Blk *b = fn->rpo[bi];
		Ins *i;
		Phi *q;
		int ok;

		if (touched[b->id])
			continue;
		if (b == fn->start || b->npred == 0 || !b->phi)
			continue;
		if (!((b->jmp.type == Jjnz && b->s1 != b->s2) || b->jmp.type == Jjtbl))
			continue;

		/* Reject self-loops, loop headers (partial threading past a
		 * loop header creates an irreducible multi-entry loop), and
		 * blocks adjacent to already-threaded regions in this round. */
		ok = 1;
		for (pi = 0; pi < b->npred; pi++)
			if (b->pred[pi] == b || touched[b->pred[pi]->id] || dom(b, b->pred[pi])) {
				ok = 0;
				break;
			}
		if (!ok || b->s1 == b || b->s2 == b)
			continue;
		if ((b->s1 && touched[b->s1->id]) || (b->s2 && touched[b->s2->id]))
			continue;
		if (b->jmp.type == Jjtbl) {
			uint32_t jk;
			for (jk = 0; jk < b->njtbl; jk++)
				if (b->jtbl[jk] == b || touched[b->jtbl[jk]->id]) {
					ok = 0;
					break;
				}
			if (!ok)
				continue;
		}

		/* Check all real instructions in b: <= 8 pure integer ops,
		 * outputs used strictly inside b (non-Phi). */
		nreal = 0;
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			Tmp *ti;
			if (i->op == Onop || i->op == Odbgloc)
				continue;
			if (++nreal > 8 || !is_pure_int_op(i)) {
				ok = 0;
				break;
			}
			if (rtype(i->to) != RTmp || i->to.val < Tmp0 || i->to.val >= orig_ntmp) {
				ok = 0;
				break;
			}
			ti = &fn->tmp[i->to.val];
			for (ui = 0; ui < ti->nuse; ui++) {
				Use *u = &ti->use[ui];
				if (u->bid != b->id || u->type == UPhi || touched[u->bid]) {
					ok = 0;
					break;
				}
			}
			if (!ok)
				break;
		}
		if (!ok)
			continue;

		/* Evaluate branch target for each threadable predecessor P. */
		nt = 0;
		for (pi = 0; pi < b->npred; pi++) {
			Blk *P = b->pred[pi];
			Blk *T;
			Ref eref[8];
			Con econ[8], cjmp;
			int neval = 0;

			if (!(P->jmp.type == Jjmp || (P->jmp.type == Jjnz && P->s1 != P->s2)))
				continue;

			for (i = b->ins; i < &b->ins[b->nins]; i++) {
				Con c0, c1, res;
				if (i->op == Onop || i->op == Odbgloc)
					continue;
				if (!cmpself(fn, b, P, i, &res)) {
					if (!thread_eval_ref(fn, b, P, i->arg[0], eref, econ, neval, &c0))
						continue;
					c1 = (Con){.type = CBits};
					if (!req(i->arg[1], R)
					&& !thread_eval_ref(fn, b, P, i->arg[1], eref, econ, neval, &c1))
						continue;
					if (!evalins(&res, i, &c0, &c1))
						continue;
				}
				eref[neval] = i->to;
				econ[neval] = res;
				neval++;
			}

			if (!thread_eval_ref(fn, b, P, b->jmp.arg, eref, econ, neval, &cjmp)
			|| cjmp.type != CBits)
				continue;

			if (b->jmp.type == Jjnz) {
				T = ((uint32_t)cjmp.bits.i != 0) ? b->s1 : b->s2;
			} else {
				uint32_t idx = (uint32_t)cjmp.bits.i;
				T = (idx < b->njtbl) ? b->jtbl[idx] : b->s1;
			}
			if (!T || T == b || dom(b, P) || dom(T, P))
				continue;
			if (T->phi != 0 && issucc(P, T))
				continue;

			vgrow(&tp_pred, nt + 1);
			vgrow(&tp_tgt, nt + 1);
			tp_pred[nt] = P;
			tp_tgt[nt] = T;
			nt++;
		}
		if (nt == 0)
			continue;

		/* SSA dominance check for all external uses of b's Phis. */
		for (q = b->phi; q && ok; q = q->link) {
			Tmp *tq;
			if (rtype(q->to) != RTmp || q->to.val >= orig_ntmp) {
				ok = 0;
				break;
			}
			tq = &fn->tmp[q->to.val];
			for (ui = 0; ui < tq->nuse && ok; ui++) {
				Use *u = &tq->use[ui];
				if (touched[u->bid]) {
					ok = 0;
					break;
				}
				if (u->type == UPhi) {
					Phi *tp = u->u.phi;
					if (u->bid == b->id) {
						ok = 0;
						break;
					}
					for (m = 0; m < tp->narg; m++) {
						if (req(tp->arg[m], q->to)) {
							if (touched[tp->blk[m]->id]
							|| (tp->blk[m] != b
							&& !dom_by_single_pred_succ(b, tp->blk[m]))) {
								ok = 0;
								break;
							}
						}
					}
				} else {
					if (u->bid == b->id)
						continue;
					if (!dom_by_single_pred_succ(b, fn->rpo[u->bid]))
						ok = 0;
				}
			}
		}
		if (!ok)
			continue;

		/* Collect unique target blocks T. */
		nu = 0;
		for (k = 0; k < nt; k++) {
			uint u2;
			for (u2 = 0; u2 < nu; u2++)
				if (utgt[u2] == tp_tgt[k])
					break;
			if (u2 == nu) {
				vgrow(&utgt, nu + 1);
				utgt[nu++] = tp_tgt[k];
			}
		}

		/* Mark this region touched before mutating IR so subsequent
		 * candidates in the same round stay strictly disjoint. */
		touched[b->id] = 1;
		for (k = 0; k < nt; k++)
			touched[tp_pred[k]->id] = 1;
		for (k = 0; k < nu; k++)
			touched[utgt[k]->id] = 1;

		/* 1. Update existing Phis in each target T. */
		for (k = 0; k < nu; k++) {
			Blk *T = utgt[k];
			Phi *tp;
			for (tp = T->phi; tp; tp = tp->link) {
				Ref v = phiarg(tp, b);
				Phi *bq = 0;
				for (q = b->phi; q; q = q->link)
					if (req(q->to, v)) {
						bq = q;
						break;
					}
				for (m = 0; m < nt; m++) {
					if (tp_tgt[m] != T)
						continue;
					phi_append(tp, tp_pred[m], bq ? phiarg(bq, tp_pred[m]) : v);
				}
			}
		}

		/* 2. Split b's Phis into each target T with original T->npred == 1. */
		{
			int partial = (nt < b->npred);
			for (k = 0; k < nu; k++) {
				Blk *T = utgt[k];
				if (T->npred != 1)
					continue;
				for (q = b->phi; q; q = q->link) {
					Tmp *tq = &fn->tmp[q->to.val];
					int has_dom_use = 0;
					for (ui = 0; ui < tq->nuse && !has_dom_use; ui++) {
						Use *u = &tq->use[ui];
						if (u->type == UPhi) {
							Phi *tp = u->u.phi;
							for (m = 0; m < tp->narg; m++)
								if (req(tp->arg[m], q->to) && dom(T, tp->blk[m])) {
									has_dom_use = 1;
									break;
								}
						} else if (u->bid != b->id && dom(T, fn->rpo[u->bid])) {
							has_dom_use = 1;
						}
					}
					if (!has_dom_use)
						continue;

					Phi *qT = alloc(sizeof *qT);
					qT->cls = q->cls;
					qT->to = newtmp("th", q->cls, fn);
					qT->narg = 0;
					qT->arg = vnew(0, sizeof qT->arg[0], PFn);
					qT->blk = vnew(0, sizeof qT->blk[0], PFn);
					for (m = 0; m < nt; m++) {
						if (tp_tgt[m] != T)
							continue;
						phi_append(qT, tp_pred[m], phiarg(q, tp_pred[m]));
					}
					if (partial)
						phi_append(qT, b, q->to);
					qT->link = T->phi;
					T->phi = qT;

					/* Re-fetch tq after newtmp (fn->tmp may have grown). */
					tq = &fn->tmp[q->to.val];
					for (ui = 0; ui < tq->nuse; ui++) {
						Use *u = &tq->use[ui];
						if (u->type == UIns) {
							if (u->bid != b->id && dom(T, fn->rpo[u->bid])) {
								if (req(u->u.ins->arg[0], q->to)) {
									u->u.ins->arg[0] = qT->to;
									touched[u->bid] = 1;
								}
								if (req(u->u.ins->arg[1], q->to)) {
									u->u.ins->arg[1] = qT->to;
									touched[u->bid] = 1;
								}
							}
						} else if (u->type == UJmp) {
							if (u->bid != b->id && dom(T, fn->rpo[u->bid])) {
								if (req(fn->rpo[u->bid]->jmp.arg, q->to)) {
									fn->rpo[u->bid]->jmp.arg = qT->to;
									touched[u->bid] = 1;
								}
							}
						} else if (u->type == UPhi) {
							Phi *tp = u->u.phi;
							for (m = 0; m < tp->narg; m++)
								if (req(tp->arg[m], q->to) && dom(T, tp->blk[m])) {
									tp->arg[m] = qT->to;
									touched[u->bid] = 1;
									touched[tp->blk[m]->id] = 1;
								}
						}
					}
				}
			}
		}

		/* 3. Redirect each threaded predecessor P from b to T(P). */
		for (k = 0; k < nt; k++) {
			Blk *P = tp_pred[k];
			Blk *T = tp_tgt[k];
			if (P->jmp.type == Jjmp) {
				assert(P->s1 == b);
				P->s1 = T;
			} else {
				assert(P->jmp.type == Jjnz);
				if (P->s1 == b)
					P->s1 = T;
				else {
					assert(P->s2 == b);
					P->s2 = T;
				}
				if (P->s1 == P->s2) {
					P->jmp.type = Jjmp;
					P->jmp.arg = R;
					P->s2 = 0;
				}
			}
		}
		changed = 1;
	}

	vfree(tp_pred);
	vfree(tp_tgt);
	vfree(utgt);
	return changed;
}

static int
threadjmp_post_cleanup(Fn *fn)
{
	Ref *cmap;
	uint *cgen;
	Con *cval;
	uint bi, n, gen;
	int t, sub_changed = 0, fold_changed = 0, sweep_changed = 0;

	/* Same-class Ocopy forward propagation (RTmp -> RTmp, single-def). */
	cmap = alloc(fn->ntmp * sizeof cmap[0]);
	for (t = 0; t < fn->ntmp; t++)
		cmap[t] = TMP(t);

	for (bi = 0; bi < fn->nblk; bi++) {
		Blk *b = fn->rpo[bi];
		for (n = 0; n < b->nins; n++) {
			Ins *i = &b->ins[n];
			Ref src;
			if (i->op != Ocopy
			|| rtype(i->to) != RTmp || i->to.val < Tmp0
			|| fn->tmp[i->to.val].ndef != 1)
				continue;
			src = i->arg[0];
			if (rtype(src) == RTmp && src.val >= Tmp0)
				src = cmap[src.val];
			if (rtype(src) == RTmp && src.val >= Tmp0
			&& fn->tmp[src.val].cls == i->cls
			&& !req(src, i->to)) {
				cmap[i->to.val] = src;
				*i = (Ins){.op = Onop};
				sub_changed = 1;
			}
		}
	}

	if (sub_changed) {
		for (bi = 0; bi < fn->nblk; bi++) {
			Blk *b = fn->rpo[bi];
			Phi *p;
			for (p = b->phi; p; p = p->link)
				for (n = 0; n < p->narg; n++)
					if (rtype(p->arg[n]) == RTmp && p->arg[n].val >= Tmp0)
						p->arg[n] = cmap[p->arg[n].val];
			for (n = 0; n < b->nins; n++) {
				Ins *i = &b->ins[n];
				if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0)
					i->arg[0] = cmap[i->arg[0].val];
				if (rtype(i->arg[1]) == RTmp && i->arg[1].val >= Tmp0)
					i->arg[1] = cmap[i->arg[1].val];
			}
			if (rtype(b->jmp.arg) == RTmp && b->jmp.arg.val >= Tmp0)
				b->jmp.arg = cmap[b->jmp.arg.val];
		}
	}
	/* Intra-block constant Ocopy branch folding (Jjnz / Jjtbl -> Jjmp). */
	cgen = alloc(fn->ntmp * sizeof cgen[0]);
	cval = alloc(fn->ntmp * sizeof cval[0]);
	gen = 0;
	for (bi = 0; bi < fn->nblk; bi++) {
		Blk *b = fn->rpo[bi];
		Con cjmp;
		int has_jmp;

		if (b->jmp.type != Jjnz && b->jmp.type != Jjtbl)
			continue;
		gen++;
		for (n = 0; n < b->nins; n++) {
			Ins *i = &b->ins[n];
			Con c0, c1, res;
			if (i->op == Onop || i->op == Odbgloc)
				continue;
			if (rtype(i->to) != RTmp || i->to.val < Tmp0 || !is_pure_int_op(i))
				continue;
			if (rtype(i->arg[0]) == RCon && fn->con[i->arg[0].val].type == CBits)
				c0 = fn->con[i->arg[0].val];
			else if (rtype(i->arg[0]) == RTmp && cgen[i->arg[0].val] == gen)
				c0 = cval[i->arg[0].val];
			else
				continue;

			if (i->op == Ocopy) {
				res = c0;
			} else {
				if (!req(i->arg[1], R)) {
					if (rtype(i->arg[1]) == RCon && fn->con[i->arg[1].val].type == CBits)
						c1 = fn->con[i->arg[1].val];
					else if (rtype(i->arg[1]) == RTmp && cgen[i->arg[1].val] == gen)
						c1 = cval[i->arg[1].val];
					else
						continue;
				} else {
					c1 = (Con){.type = CBits};
				}
				if (foldint(&res, i->op, KWIDE(i->cls), &c0, &c1) != 0
				|| res.type != CBits)
					continue;
			}
			cval[i->to.val] = res;
			cgen[i->to.val] = gen;
		}

		has_jmp = 0;
		if (rtype(b->jmp.arg) == RCon && fn->con[b->jmp.arg.val].type == CBits) {
			cjmp = fn->con[b->jmp.arg.val];
			has_jmp = 1;
		} else if (rtype(b->jmp.arg) == RTmp && cgen[b->jmp.arg.val] == gen) {
			cjmp = cval[b->jmp.arg.val];
			has_jmp = 1;
		}
		if (has_jmp) {
			if (b->jmp.type == Jjnz) {
				b->s1 = ((uint32_t)cjmp.bits.i != 0) ? b->s1 : b->s2;
				b->s2 = 0;
				b->jmp.type = Jjmp;
				b->jmp.arg = R;
				fold_changed = 1;
			} else {
				uint32_t idx = (uint32_t)cjmp.bits.i;
				b->s1 = (idx < b->njtbl) ? b->jtbl[idx] : b->s1;
				b->s2 = 0;
				b->jtbl = 0;
				b->njtbl = 0;
				b->jmp.type = Jjmp;
				b->jmp.arg = R;
				fold_changed = 1;
			}
		}
	}

	if (fold_changed) {
		fillcfg(fn);
		simplcfg(fn);
		filluse(fn);
		filldom(fn);
		for (bi = fn->nblk; bi > 0; bi--) {
			Blk *b = fn->rpo[bi - 1];
			for (n = b->nins; n > 0; n--) {
				Ins *i = &b->ins[n - 1];
				if (i->op == Onop || i->op == Odbgloc)
					continue;
				if (rtype(i->to) == RTmp && i->to.val >= Tmp0
				&& fn->tmp[i->to.val].nuse == 0 && !optab[i->op].pinned) {
					if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0
					&& fn->tmp[i->arg[0].val].nuse > 0)
						fn->tmp[i->arg[0].val].nuse--;
					if (rtype(i->arg[1]) == RTmp && i->arg[1].val >= Tmp0
					&& fn->tmp[i->arg[1].val].nuse > 0)
						fn->tmp[i->arg[1].val].nuse--;
					*i = (Ins){.op = Onop};
					sweep_changed = 1;
				}
			}
		}
		if (sweep_changed)
			filluse(fn);
	} else {
		if (sub_changed) {
			uint32_t *tpc_uc = alloc(fn->ntmp * sizeof tpc_uc[0]);
			for (bi = 0; bi < fn->nblk; bi++) {
				Blk *b = fn->rpo[bi];
				Phi *p;
				for (p = b->phi; p; p = p->link)
					for (n = 0; n < p->narg; n++)
						if (rtype(p->arg[n]) == RTmp && p->arg[n].val >= Tmp0)
							tpc_uc[p->arg[n].val]++;
				for (n = 0; n < b->nins; n++) {
					Ins *i = &b->ins[n];
					if (i->op == Onop || i->op == Odbgloc) continue;
					if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0)
						tpc_uc[i->arg[0].val]++;
					if (rtype(i->arg[1]) == RTmp && i->arg[1].val >= Tmp0)
						tpc_uc[i->arg[1].val]++;
				}
				if (rtype(b->jmp.arg) == RTmp && b->jmp.arg.val >= Tmp0)
					tpc_uc[b->jmp.arg.val]++;
			}
			for (bi = fn->nblk; bi > 0; bi--) {
				Blk *b = fn->rpo[bi - 1];
				for (n = b->nins; n > 0; n--) {
					Ins *i = &b->ins[n - 1];
					if (i->op == Onop || i->op == Odbgloc) continue;
					if (rtype(i->to) == RTmp && i->to.val >= Tmp0
					&& tpc_uc[i->to.val] == 0 && !optab[i->op].pinned) {
						if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0 && tpc_uc[i->arg[0].val] > 0)
							tpc_uc[i->arg[0].val]--;
						if (rtype(i->arg[1]) == RTmp && i->arg[1].val >= Tmp0 && tpc_uc[i->arg[1].val] > 0)
							tpc_uc[i->arg[1].val]--;
						*i = (Ins){.op = Onop};
						sweep_changed = 1;
					}
				}
			}
			filluse(fn);
		} else {
			for (bi = fn->nblk; bi > 0; bi--) {
				Blk *b = fn->rpo[bi - 1];
				for (n = b->nins; n > 0; n--) {
					Ins *i = &b->ins[n - 1];
					if (i->op == Onop || i->op == Odbgloc) continue;
					if (rtype(i->to) == RTmp && i->to.val >= Tmp0
					&& fn->tmp[i->to.val].nuse == 0 && !optab[i->op].pinned) {
						if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0 && fn->tmp[i->arg[0].val].nuse > 0)
							fn->tmp[i->arg[0].val].nuse--;
						if (rtype(i->arg[1]) == RTmp && i->arg[1].val >= Tmp0 && fn->tmp[i->arg[1].val].nuse > 0)
							fn->tmp[i->arg[1].val].nuse--;
						*i = (Ins){.op = Onop};
						sweep_changed = 1;
					}
				}
			}
			if (sweep_changed)
				filluse(fn);
		}
	}

	return sub_changed || fold_changed;
}

int
threadjmp(Fn *fn)
{
	int outer, round, any = 0;

	for (outer = 0; outer < 2; outer++) {
		int inner = 0;
		for (round = 0; round < 16; round++) {
			if (!threadjmp_round(fn))
				break;
			any = 1;
			inner = 1;
			fillcfg(fn);
			simplcfg(fn);
			filluse(fn);
			filldom(fn);
		}
		if (!inner)
			break;
		if (!threadjmp_post_cleanup(fn))
			break;
	}
	if (any && !objmode)
		ssacheck(fn);
	return any;
}
