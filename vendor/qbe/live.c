/* Liveness: which temporaries hold a value that is read later, at the start
 * and at the end of each block, as sets that share their nodes (pset.c).
 *
 * A way into a block needs what is live at the block's start, without its
 * phis.  The end of a block is live with what its ways out need and the
 * arguments that they give to phis.  The start has the same set but for the
 * words that the block itself names, so a block that names few temporaries
 * adds few nodes, however many values live through it.  The sets only grow,
 * and a count says if one did.
 *
 * cost: O(I) and for each block O(log) nodes for each word that it names,
 * again in each of the at most depth+2 rounds over the blocks of loops. */
#include "all.h"

typedef struct Named Named;
typedef struct Flow Flow;
typedef struct Live Live;

/* a word of temporaries that a block names */
struct Named {
	uint w;
	bits use; /* read before the block writes them */
	bits def;
};

struct Flow {
	PSet *args; /* what the block gives to phis */
	PSet *way;  /* what a way into it needs */
	Named *word;
	uint nword;
	char dirty; /* a way out needs more than before */
	char grew;
};

struct Live {
	Fn *fn;
	PEdit e;
	bits *cls;  /* temporaries in floating point registers */
	Flow *flow;
	PSet *out;  /* at the end of the block that scan() is in */
	Named *word;
	uint nword;
	uint *at;   /* by number, one more than a word's place in word */
	bits reg;   /* registers live at this point */
	int nlv[2]; /* members live at this point, by class */
};

static Named *
named(Live *l, uint w)
{
	uint n;

	n = l->at[w];
	if (!n) {
		l->word[l->nword] = (Named){w, 0, 0};
		n = l->at[w] = ++l->nword;
	}
	return &l->word[n-1];
}

static void
reads(Live *l, Ref r)
{
	Named *n;
	bits b;

	if (rtype(r) != RTmp)
		return;
	b = BIT(r.val % NBit);
	if (r.val < Tmp0) {
		if (!(l->reg & b))
			l->nlv[KBASE(l->fn->tmp[r.val].cls)]++;
		l->reg |= b;
		return;
	}
	n = named(l, r.val / NBit);
	if (n->use & b)
		return;
	if ((n->def & b) || !pshas(l->out, r.val))
		l->nlv[KBASE(l->fn->tmp[r.val].cls)]++;
	n->use |= b;
}

static void
writes(Live *l, Ref r)
{
	Named *n;
	bits b;

	assert(rtype(r) == RTmp);
	b = BIT(r.val % NBit);
	if (r.val < Tmp0) {
		if (l->reg & b)
			l->nlv[KBASE(l->fn->tmp[r.val].cls)]--;
		l->reg &= ~b;
		return;
	}
	n = named(l, r.val / NBit);
	if ((n->use & b) || (!(n->def & b) && pshas(l->out, r.val)))
		l->nlv[KBASE(l->fn->tmp[r.val].cls)]--;
	n->use &= ~b;
	n->def |= b;
}

static void
most(Live *l, Blk *b)
{
	int k;

	for (k=0; k<2; k++)
		if (l->nlv[k] > b->nlive[k])
			b->nlive[k] = l->nlv[k];
}

/* From the end of b to its start: the words that it names, and how many
 * values live at once.  No register but the global ones lives from block to
 * block. */
static void
scan(Live *l, Blk *b)
{
	Ins *i;
	Mem *m;
	int k, n[2];

	while (l->nword)
		l->at[l->word[--l->nword].w] = 0;
	l->out = b->out;
	l->reg = T.rglob;
	for (k=0; k<2; k++)
		l->nlv[k] = b->out ? b->out->n[k] : 0;
	n[1] = bs_popcnt(l->reg & l->cls[0]);
	l->nlv[0] += bs_popcnt(l->reg) - n[1];
	l->nlv[1] += n[1];
	if (rtype(b->jmp.arg) == RCall) {
		assert(!b->out);
		l->reg |= T.retregs(b->jmp.arg, l->nlv);
	} else
		reads(l, b->jmp.arg);
	for (k=0; k<2; k++)
		b->nlive[k] = l->nlv[k];
	for (i=&b->ins[b->nins]; i!=b->ins;) {
		if ((--i)->op == Ocall && rtype(i->arg[1]) == RCall) {
			l->reg &= ~T.retregs(i->arg[1], n);
			for (k=0; k<2; k++)
				l->nlv[k] += T.nrsave[k] - n[k];
			most(l, b);
			l->reg |= T.argregs(i->arg[1], n);
			for (k=0; k<2; k++)
				l->nlv[k] += n[k] - T.nrsave[k];
		}
		if (!req(i->to, R))
			writes(l, i->to);
		for (k=0; k<2; k++)
			if (rtype(i->arg[k]) == RMem) {
				m = &l->fn->mem[i->arg[k].val];
				reads(l, m->base);
				reads(l, m->index);
			} else
				reads(l, i->arg[k]);
		most(l, b);
	}
	b->livein_r = l->reg;
}

/* what is live at the end of b */
static PSet *
ends(Live *l, Blk *b)
{
	PSet *s;
	uint32_t n;

	l->e.own++;
	s = l->flow[b->id].args;
	if (b->s1)
		s = psunion(&l->e, s, l->flow[b->s1->id].way);
	if (b->s2)
		s = psunion(&l->e, s, l->flow[b->s2->id].way);
	if (b->jmp.type == Jjtbl)
		for (n=0; n<b->njtbl; n++)
			s = psunion(&l->e, s, l->flow[b->jtbl[n]->id].way);
	return s;
}

/* what is live at the start of b, from its end and the words it names */
static void
starts(Live *l, Blk *b)
{
	Flow *f;
	Named *n;
	PSet *s;
	Phi *p;
	uint w;

	l->e.own++;
	f = &l->flow[b->id];
	s = b->out;
	for (n=f->word; n<&f->word[f->nword]; n++)
		s = psput(&l->e, s, n->w, (psword(b->out, n->w) & ~n->def) | n->use);
	b->in = s;
	l->e.own++;
	for (p=b->phi; p; p=p->link) {
		w = p->to.val / NBit;
		s = psput(&l->e, s, w, psword(s, w) & ~BIT(p->to.val % NBit));
	}
	f->way = s;
}

static void
dumpset(char *what, PSet *s, Fn *fn, PWord *w)
{
	uint n, k;
	bits b;

	fprintf(stderr, "\t%-10s[", what);
	n = pswords(s, 0, PNot, w);
	for (k=0; k<n; k++)
		for (b=w[k].b; b; b&=b-1)
			fprintf(stderr, " %s", fn->tmp[w[k].w*NBit + bs_firstbit(b)].name);
	fprintf(stderr, " ]\n");
}

/* liveness analysis
 * requires rpo, preds and loops
 */
void
filllive(Fn *fn)
{
	Live l[1];
	PWord *pw;
	Flow *f;
	PSet *out;
	Blk *b;
	Phi *p;
	uint a, k, nw, t;
	int n, again;

	nw = (fn->ntmp + NBit-1) / NBit;
	*l = (Live){.fn = fn};
	l->cls = alloc(nw * sizeof l->cls[0]);
	l->at = alloc(nw * sizeof l->at[0]);
	l->word = alloc(nw * sizeof l->word[0]);
	l->flow = alloc(fn->nblk * sizeof l->flow[0]);
	for (t=0; t<(uint)fn->ntmp; t++)
		if (KBASE(fn->tmp[t].cls))
			l->cls[t/NBit] |= BIT(t%NBit);
	l->e.cls = l->cls;

	/* the arguments of phis, each block's in a change of its own */
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++) {
				if (rtype(p->arg[a]) != RTmp)
					continue;
				t = p->arg[a].val;
				assert(t >= Tmp0);
				f = &l->flow[p->blk[a]->id];
				l->e.own = p->blk[a]->id + 1;
				f->args = psput(&l->e, f->args, t/NBit,
					psword(f->args, t/NBit) | BIT(t%NBit));
			}
	l->e.own = fn->nblk + 1;

	/* each block once, after those that it goes on to, but for loops */
	again = 0;
	for (n=fn->nblk-1; n>=0; n--) {
		b = fn->rpo[n];
		f = &l->flow[n];
		b->out = ends(l, b);
		scan(l, b);
		f->nword = l->nword;
		f->word = alloc(l->nword * sizeof f->word[0]);
		if (l->nword)
			memcpy(f->word, l->word, l->nword * sizeof f->word[0]);
		starts(l, b);
		b->gen = 0;
		if (b->loop > 1) {
			l->e.own++;
			for (k=0; k<f->nword; k++)
				b->gen = psput(&l->e, b->gen, f->word[k].w,
					f->word[k].use | f->word[k].def);
			b->gen = psunion(&l->e, b->gen, f->args);
		}
		for (a=0; a<b->npred; a++)
			if (b->pred[a]->id >= (uint)n) {
				l->flow[b->pred[a]->id].dirty = 1;
				again = 1;
			}
	}

	/* what loops add */
	while (again) {
		again = 0;
		for (n=fn->nblk-1; n>=0; n--) {
			f = &l->flow[n];
			if (!f->dirty)
				continue;
			f->dirty = 0;
			b = fn->rpo[n];
			out = ends(l, b);
			if (!out || (b->out
			&& out->n[0] + out->n[1] == b->out->n[0] + b->out->n[1]))
				continue;
			b->out = out;
			f->grew = 1;
			a = b->in ? b->in->n[0] + b->in->n[1] : 0;
			starts(l, b);
			if (!b->in || b->in->n[0] + b->in->n[1] == a)
				continue;
			for (a=0; a<b->npred; a++)
				l->flow[b->pred[a]->id].dirty = 1;
			again = 1;
		}
	}
	for (n=0; n<(int)fn->nblk; n++)
		if (l->flow[n].grew)
			scan(l, fn->rpo[n]);

	if (debug['L']) {
		pw = alloc(nw * sizeof pw[0]);
		fprintf(stderr, "\n> Liveness analysis:\n");
		for (b=fn->start; b; b=b->link) {
			fprintf(stderr, "%s\n", b->name);
			dumpset("in:", b->in, fn, pw);
			dumpset("out:", b->out, fn, pw);
			dumpset("gen:", b->gen, fn, pw);
			fprintf(stderr, "\t%-10s%d %d\n", "live:",
				b->nlive[0], b->nlive[1]);
		}
	}
}
