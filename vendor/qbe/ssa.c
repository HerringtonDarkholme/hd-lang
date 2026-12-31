#include "all.h"
#include <stdarg.h>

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
	INRANGE(O##op, Oloadsb, Oloaduw) ? Wsb + (O##op - Oloadsb) : \
	isext(O##op) ? Wsb + (O##op - Oextsb) : \
	isparbh(O##op) ? Wsb + (O##op - Oparsb) : \
	INRANGE(O##op, Ocmpw, Ocmpd1) ? Wub : WFull,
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
	uint def, livein, liveout, front, queued;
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

static void
phiins(Fn *fn, Var *var, uint nvar)
{
	Blk *a, *b, **todo;
	Mark *mark, *m;
	Phi *p;
	Var *v;
	uint n, x, ntodo;
	short k;

	mark = alloc(fn->nblk * sizeof mark[0]);
	todo = emalloc(fn->nblk * sizeof todo[0]);
	for (x=1; x<nvar; x++) {
		v = &var[x];
		if (v->nuse == 0)
			continue;
		for (n=0; n<v->ndef; n++)
			mark[v->def[n].b->id].def = x;
		ntodo = 0;
		for (n=0; n<v->nuse; n++) {
			mark[v->use[n]->id].livein = x;
			todo[ntodo++] = v->use[n];
		}
		while (ntodo) {
			b = todo[--ntodo];
			for (n=0; n<b->npred; n++) {
				m = &mark[b->pred[n]->id];
				m->liveout = x;
				if (m->def == x || m->livein == x)
					continue;
				m->livein = x;
				todo[ntodo++] = b->pred[n];
			}
		}
		k = Kx;
		for (n=0; n<v->ndef; n++) {
			b = v->def[n].b;
			m = &mark[b->id];
			if (m->liveout != x)
				continue;
			if (v->def[n].cls == Kbad
			|| clsmerge(&k, v->def[n].cls))
				die("invalid input");
			m->queued = x;
			todo[ntodo++] = b;
		}
		while (ntodo) {
			b = todo[--ntodo];
			for (n=0; n<b->nfron; n++) {
				a = b->fron[n];
				m = &mark[a->id];
				if (m->front == x)
					continue;
				m->front = x;
				if (m->livein != x)
					continue;
				p = alloc(sizeof *p);
				p->cls = fn->tmp[v->t].wide ? Kl : k;
				p->visit = 1;
				p->to = TMP(v->t);
				p->link = a->phi;
				p->arg = vnew(a->npred, sizeof p->arg[0], PFn);
				p->blk = vnew(a->npred, sizeof p->blk[0], PFn);
				a->phi = p;
				if (m->queued != x) {
					m->queued = x;
					todo[ntodo++] = a;
				}
			}
		}
	}
	free(todo);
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

	fillfron(fn);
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
