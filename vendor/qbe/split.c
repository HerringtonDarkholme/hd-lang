#include "all.h"

static THREAD Fn *fn;

/* A loop variable p is usually read after its next value a is computed,
 * so the two can't share a register, and the copy between them lands on the
 * edge back to the header, in a block of its own with a jump. When p dies in
 * the block that computes a, compute a after the last read of p, or else
 * copy p just before a and read the copy from there on: a can then take p's
 * register and the edge is empty. (LLVM's two-address pass reschedules and
 * copies for the same reason.) Neither raises the register pressure.
 *
 * Each case walks from a to the last read of p. p is live all the way, so at
 * most as many of these walks cover an instruction as there are registers. */
typedef struct {
	int *phi;     /* argument -> the phi it feeds on the hottest edge */
	uint *w;      /* weight of that edge */
	int *last;    /* index of the last read in this block, or INT_MAX */
	uint *blk;    /* the block last was set in, plus one */
	uint id;
	int n;        /* temporaries that the arrays cover */
	struct {
		int at;
		Ref to, from;
	} *cp;        /* copies to insert, from the last to the first */
	uint ncp;
} Split;

static inline int
lastread(Split *x, int t)
{
	return t < x->n && x->blk[t] == x->id ? x->last[t] : -1;
}

static inline void
setread(Split *x, Ref r, int k)
{
	if (rtype(r) != RTmp || (int)r.val >= x->n || lastread(x, r.val) != -1)
		return;
	x->blk[r.val] = x->id;
	x->last[r.val] = k;
}

/* the temporaries that i reads, at most 4 */
static int
reads(Ins *i, Ref **rs)
{
	int n, k;
	Mem *m;

	for (n=0, k=0; n<2; n++)
		if (rtype(i->arg[n]) == RMem) {
			m = &fn->mem[i->arg[n].val];
			if (rtype(m->base) == RTmp)
				rs[k++] = &m->base;
			if (rtype(m->index) == RTmp)
				rs[k++] = &m->index;
		} else if (rtype(i->arg[n]) == RTmp)
			rs[k++] = &i->arg[n];
	return k;
}

/* does i add a constant to p? */
static int
addsto(Ins *i, int p, int64_t *pv)
{
	int64_t v;

	if ((i->op != Oadd && i->op != Osub) || KBASE(i->cls) != 0
	|| !req(i->arg[0], TMP(p)) || rtype(i->arg[1]) != RCon
	|| fn->con[i->arg[1].val].type != CBits)
		return 0;
	v = fn->con[i->arg[1].val].bits.i;
	if (i->cls == Kw)
		v = (int32_t)v;
	if (i->op == Osub)
		v = -v;
	*pv = v;
	return v == (int32_t)v && v != INT32_MIN;
}

/* to = base + v, as an address because that leaves the flags alone */
static Ins
address(int cls, Ref to, Ref base, int64_t v)
{
	Mem m;

	memset(&m, 0, sizeof m);
	m.offset.type = CBits;
	m.offset.bits.i = v;
	m.base = base;
	vgrow(&fn->mem, ++fn->nmem);
	fn->mem[fn->nmem-1] = m;
	return (Ins){.op = Oaddr, .cls = cls, .to = to,
		.arg = {MEM(fn->nmem-1)}};
}

/* move a = p + constant after the last read of p, if nothing in between
 * reads a */
static int
sinkdef(Split *x, Blk *b, int k, int p)
{
	Ins *i, t;
	Ref *rs[4];
	int l, n, j;
	int64_t v;

	i = &b->ins[k];
	l = lastread(x, p);
	if (!addsto(i, p, &v))
		return 0;
	/* a result that can take p's register needs the copy anyway */
	if ((T.tied && T.tied(b->ins[l].op)) || isxsel(b->ins[l].op)
	|| b->ins[l].op == Ocall)
		return 0;
	for (n=k+1; n<=l; n++)
		for (j=reads(&b->ins[n], rs); j-->0;)
			if (req(*rs[j], i->to))
				return 0;
	t = *i;
	if (T.tied)
		t = address(t.cls, t.to, TMP(p), v);
	for (n=k; n<l; n++) {
		b->ins[n] = b->ins[n+1];
		for (j=reads(&b->ins[n], rs); j-->0;)
			if (lastread(x, rs[j]->val) == n+1)
				x->last[rs[j]->val] = n;
	}
	b->ins[l] = t;
	x->last[p] = l;
	for (n=x->ncp; n-->0 && x->cp[n].at <= l;)
		x->cp[n].at--;
	return 1;
}

static void
splitphi(Split *x, Blk *b)
{
	Ins *i, *ni;
	Ref c, *rs[4];
	int k, n, p, a, j;

	x->id = b->id + 1;
	x->ncp = 0;
	for (n=0; n<b->nliveout_t; n++)
		setread(x, TMP(b->liveout_t[n]), INT_MAX);
	setread(x, b->jmp.arg, INT_MAX);
	for (k=b->nins; k-->0;) {
		i = &b->ins[k];
		if (rtype(i->to) == RTmp && !isreg(i->to)
		&& (i->op != Ocopy || !isreg(i->arg[0]))
		&& (a = i->to.val) < x->n && (p = x->phi[a]) != 0
		&& x->w[a] >= (uint)b->loop && fn->tmp[p].slot == -1
		&& lastread(x, a) != -1
		&& lastread(x, p) > k && lastread(x, p) != INT_MAX) {
			if (sinkdef(x, b, k, p))
				continue;
			c = newtmp("ph", fn->tmp[p].cls, fn);
			fn->tmp[c.val].wide = fn->tmp[p].wide;
			for (n=lastread(x, p); n>=k; n--)
				for (j=reads(&b->ins[n], rs); j-->0;)
					if (req(*rs[j], TMP(p)))
						*rs[j] = c;
			x->last[p] = k;
			vgrow(&x->cp, ++x->ncp);
			x->cp[x->ncp-1].at = k;
			x->cp[x->ncp-1].to = c;
			x->cp[x->ncp-1].from = TMP(p);
		}
		for (j=reads(i, rs); j-->0;)
			setread(x, *rs[j], k);
	}
	if (!x->ncp)
		return;
	ni = vnew(b->nins + x->ncp, sizeof ni[0], PFn);
	for (a=0, n=x->ncp-1, k=0; k<(int)b->nins; k++) {
		for (; n>=0 && x->cp[n].at == k; n--)
			ni[a++] = (Ins){.op = Ocopy,
				.cls = fn->tmp[x->cp[n].to.val].cls,
				.to = x->cp[n].to, .arg = {x->cp[n].from}};
		ni[a++] = b->ins[k];
	}
	b->ins = ni;
	b->nins = a;
}

void
phisplit(Fn *fn_)
{
	Split x;
	Blk *b, *s;
	Phi *p;
	uint a, w;

	fn = fn_;
	x.n = fn->ntmp;
	x.phi = alloc(x.n * sizeof x.phi[0]);
	x.w = alloc(x.n * sizeof x.w[0]);
	x.last = alloc(x.n * sizeof x.last[0]);
	x.blk = alloc(x.n * sizeof x.blk[0]);
	x.cp = vnew(8, sizeof x.cp[0], PFn);
	for (s=fn->start; s; s=s->link)
		for (p=s->phi; p; p=p->link)
			for (a=0; a<p->narg && rtype(p->to) == RTmp; a++)
				if (rtype(p->arg[a]) == RTmp) {
					w = p->blk[a]->loop;
					if (w > x.w[p->arg[a].val]) {
						x.w[p->arg[a].val] = w;
						x.phi[p->arg[a].val] = p->to.val;
					}
				}
	for (b=fn->start; b; b=b->link)
		splitphi(&x, b);
}


/* The old value p of a loop variable can also be read after the loop, on
 * its way out. That keeps p apart from the next value a = p + constant in
 * the whole loop, for a value that the exit can compute as a - constant.
 * So the exit does, in a block of its own when its block has other ways in,
 * and p dies in the loop. (LLVM's loop strength reduction does this with
 * the users of a variable after its increment.)
 *
 * When the loop reads a only to go on, a moves to the end of the blocks that
 * jump back, because p may be read until there, and blocks after the loop
 * that read a compute it from p.
 *
 * p has more than one definition then, which the passes from here on allow.
 */
typedef struct {
	int p, a;
	Blk *h;       /* p's block */
	Blk *b;       /* a's block */
	int k;        /* and instruction */
	Blk *rb;      /* a block that reads a, other than by phis */
	int rloop;    /* highest loop weight of those other than b */
	int only;     /* rb is the only one */
	int move;     /* a goes to the end of its pred */
	int64_t c;    /* the constant */
	int cls;
	Ref r;        /* a computed again in rb */
	int pred;     /* blocks that pass a to a phi */
	int same;     /* first variable with this p */
	int ppred;    /* its blocks that pass p to a phi */
} Var;

typedef struct {
	Blk *b, *s;
	int next;
} Pred;

typedef struct {
	uint blk;     /* id */
	int at;       /* before this instruction */
	uint n;       /* in this order */
	Ins i;
} Add;

/* which of the edges out of its block does a phi read over? */
static uint
edgeof(Pred *pr)
{
	return 2*pr->b->id + (pr->b->s1 != pr->s);
}

/* is p dead, or free to be computed again, wherever b goes? p goes to phis
 * on the edges that have the number id in to */
static int
leaves(Blk *b, Var *v, uint *to, uint id)
{
	Blk *s;
	int n;

	if (b->s1 == b->s2 || req(b->jmp.arg, TMP(v->p)))
		return 0;
	for (n=0; n<2; n++) {
		s = n ? b->s2 : b->s1;
		if (!s)
			continue;
		if (s == v->h) {
			if (to[2*b->id+n] == id)
				return 0;
		} else if (s->loop >= b->loop
		&& (bshas(s->in, v->p)
		 || to[2*b->id+n] == id
		 || (v->move && bshas(s->in, v->a))))
			return 0;
	}
	return 1;
}

static int
addcmp(const void *pa, const void *pb)
{
	const Add *a, *b;

	a = pa;
	b = pb;
	if (a->blk != b->blk)
		return a->blk < b->blk ? -1 : 1;
	if (a->at != b->at)
		return a->at < b->at ? -1 : 1;
	return a->n < b->n ? -1 : 1;
}

static void
addpred(Pred **pr, uint *npr, int *head, Blk *b, Blk *s)
{
	vgrow(pr, ++*npr);
	(*pr)[*npr-1] = (Pred){b, s, *head};
	*head = *npr-1;
}

static Blk *
newedge(Blk *b, Blk *s)
{
	Blk *e;

	e = newblk();
	e->name = b->name;
	e->id = fn->nblk++;
	e->jmp.type = Jjmp;
	e->s1 = s;
	e->link = fn->start->link;
	fn->start->link = e;
	return e;
}

static void
insert(Add **add, uint *nadd, Blk *b, int at, Ins i)
{
	vgrow(add, ++*nadd);
	(*add)[*nadd-1] = (Add){b->id, at, *nadd, i};
}

static void
readvar(Var *v, Blk *b)
{
	if (v->rb == b)
		return;
	v->only = !v->rb;
	v->rb = b;
	if (b->loop > v->rloop)
		v->rloop = b->loop;
}

int
loopsplit(Fn *fn_)
{
	Var *var, *v;
	Pred *pr;
	Add *add;
	Blk *b, *s, **edge, **nblk;
	Phi *p;
	Ins *i, *ni;
	Ref *rs[4];
	int *of, *ofp, n, e, j, k, ok, again, ntmp;
	uint a, nvar, npr, nadd, nnew, nold, x, m, *to, *seen;
	int64_t c;

	fn = fn_;
	if (!T.tied)
		return 0;
	var = vnew(0, sizeof var[0], PFn);
	of = 0;
	ofp = 0;
	nvar = 0;
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++) {
				if (rtype(p->arg[a]) != RTmp
				|| p->blk[a]->id < b->id
				|| KBASE(p->cls) != 0)
					continue;
				if (!of) {
					of = alloc(fn->ntmp * sizeof of[0]);
					ofp = alloc(fn->ntmp * sizeof of[0]);
				}
				if (of[p->arg[a].val])
					continue;
				vgrow(&var, ++nvar);
				var[nvar-1] = (Var){.p = p->to.val,
					.a = p->arg[a].val, .h = b,
					.pred = -1, .ppred = -1};
				of[p->arg[a].val] = nvar;
				if (!ofp[p->to.val])
					ofp[p->to.val] = nvar;
				var[nvar-1].same = ofp[p->to.val] - 1;
			}
	if (!nvar)
		return 0;

	/* where they are defined and read */
	pr = vnew(0, sizeof pr[0], PFn);
	npr = 0;
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++) {
				if (rtype(p->arg[a]) != RTmp)
					continue;
				n = p->arg[a].val;
				if (of[n])
					addpred(&pr, &npr, &var[of[n]-1].pred,
						p->blk[a], b);
				if (ofp[n])
					addpred(&pr, &npr, &var[ofp[n]-1].ppred,
						p->blk[a], b);
			}
		for (k=0; k<(int)b->nins; k++) {
			i = &b->ins[k];
			for (j=reads(i, rs); j-->0;)
				if (of[rs[j]->val])
					readvar(&var[of[rs[j]->val]-1], b);
			if (rtype(i->to) == RTmp && of[i->to.val]) {
				v = &var[of[i->to.val]-1];
				if (addsto(i, v->p, &c)) {
					v->b = b;
					v->k = k;
				}
			}
		}
		if (rtype(b->jmp.arg) == RTmp && of[b->jmp.arg.val])
			readvar(&var[of[b->jmp.arg.val]-1], b);
	}

	add = vnew(0, sizeof add[0], PFn);
	nadd = 0;
	nold = fn->nblk;
	nblk = vnew(0, sizeof nblk[0], PFn);
	nnew = 0;
	edge = alloc(2 * nold * sizeof edge[0]);
	to = alloc(2 * nold * sizeof to[0]);
	seen = alloc(nold * sizeof seen[0]);
	again = 0;
	ntmp = fn->ntmp;
	x = 0;
	for (v=var; v<&var[nvar]; v++) {
		b = v->b;
		if (!b || !bshas(b->out, v->p))
			continue;
		if (x != (uint)v->same + 1) { /* they follow each other */
			x = v->same + 1;
			for (n=var[v->same].ppred; n!=-1; n=pr[n].next)
				to[edgeof(&pr[n])] = x;
		}
		v->move = v->rloop < b->loop;
		ok = v->move || (v->only && v->rb == b);
		for (n=v->pred; ok && n!=-1; n=pr[n].next)
			if ((pr[n].b != b && !v->move)
			|| pr[n].b->loop > b->loop
			|| !leaves(pr[n].b, v, to, x))
				ok = 0;
		if (!ok) {
			v->move = 0;
			continue;
		}
		i = &b->ins[v->k];
		addsto(i, v->p, &c);
		for (n=v->pred; n!=-1; n=pr[n].next) {
			b = pr[n].b;
			if (seen[b->id] == v - var + 1u)
				continue; /* two phis read a */
			seen[b->id] = v - var + 1;
			if (v->move)
				insert(&add, &nadd, b, b->nins, address(i->cls,
					TMP(v->a), TMP(v->p), c));
			for (e=0; e<2; e++) {
				s = e ? b->s2 : b->s1;
				if (!s || s == v->h)
					continue;
				if (!bshas(s->in, v->p)
				&& to[2*b->id+e] != x
				&& !(v->move
				 && bshas(s->in, v->a)))
					continue;
				if (s->npred != 1 || s->phi) {
					if (!edge[2*b->id+e]) {
						vgrow(&nblk, ++nnew);
						nblk[nnew-1] = newedge(b, s);
						edge[2*b->id+e] = nblk[nnew-1];
					}
					s = edge[2*b->id+e];
				}
				insert(&add, &nadd, s, 0, address(i->cls,
					TMP(v->p), TMP(v->a), -c));
			}
		}
		again |= v->move && v->rb;
		v->c = c;
		v->cls = i->cls;
		if (v->move)
			*i = (Ins){.op = Onop};
	}
	if (!nadd)
		return 0;

	/* blocks that read a after it moved */
	for (b=fn->start; again && b; b=b->link)
		for (k=0; k<=(int)b->nins; k++) {
			if (k < (int)b->nins)
				j = reads(&b->ins[k], rs);
			else {
				rs[0] = &b->jmp.arg;
				j = rtype(b->jmp.arg) == RTmp;
			}
			while (j-->0) {
				n = rs[j]->val;
				if (n >= ntmp || !of[n] || !var[of[n]-1].move)
					continue;
				v = &var[of[n]-1];
				if (v->rb != b || req(v->r, R)) {
					v->rb = b;
					v->r = newtmp("ph", v->cls, fn);
					insert(&add, &nadd, b, k, address(
						v->cls, v->r, TMP(v->p), v->c));
				}
				*rs[j] = v->r;
			}
		}

	qsort(add, nadd, sizeof add[0], addcmp);
	for (x=0; x<nadd; x=m) {
		for (m=x; m<nadd && add[m].blk == add[x].blk; m++)
			;
		n = add[x].blk;
		b = n < (int)nold ? fn->rpo[n] : nblk[n-nold];
		ni = vnew(b->nins + m-x, sizeof ni[0], PFn);
		for (n=0, k=0; k<=(int)b->nins; k++) {
			for (; x<m && add[x].at == k; x++)
				ni[n++] = add[x].i;
			if (k < (int)b->nins)
				ni[n++] = b->ins[k];
		}
		b->ins = ni;
		b->nins = n;
	}
	for (n=0; nnew && n<2*(int)nold; n++) {
		if (!edge[n])
			continue;
		b = fn->rpo[n/2];
		s = edge[n]->s1;
		for (p=s->phi; p; p=p->link)
			for (a=0; a<p->narg; a++)
				if (p->blk[a] == b)
					p->blk[a] = edge[n];
		if (n%2)
			b->s2 = edge[n];
		else
			b->s1 = edge[n];
	}
	return 1;
}
