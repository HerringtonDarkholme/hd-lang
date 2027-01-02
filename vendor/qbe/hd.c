/* hd's own passes: the pinned heap register, dropping zero extensions
 * of 32-bit values whose register is already clean, and bit operations
 * that x86-64 has an instruction for */
#include "amd64/all.h"
#include <ctype.h>
#include <float.h>

enum { MoveWords = 8 }; /* see movebytes() */

static THREAD Ref *sub;
static THREAD uint nsub;

static Ref
subst(Ref r)
{
	while (rtype(r) == RTmp && r.val < nsub && !req(sub[r.val], R))
		r = sub[r.val];
	return r;
}

/* the register holds the zero-extended value after instruction i */
static int
insclean(Ins *i, char *cl)
{
	switch (i->op) {
	case Ocopy:
		return rtype(i->arg[0]) != RTmp || cl[i->arg[0].val];
	case Ocast:
	case Ostoui:
	case Odtoui:
		return 0;
	case Ocall:
		return i->imm;
	default:
		return 1;
	}
}

/* the upper half of an l is 0 */
static int
lclean(Fn *fn, Ref r)
{
	Ins *i;
	int64_t v;
	int n;

	if (rtype(r) != RTmp || !(i = fn->tmp[r.val].def))
		return 0;
	switch (i->op) {
	case Oextub:
	case Oextuh:
	case Oextuw:
	case Oloadub:
	case Oloaduh:
	case Oloaduw:
	case Olzcnt:
	case Otzcnt:
	case Opopcnt:
		return 1;
	case Oshr:
		return isconbits(fn, i->arg[1], &v) && (v & 63) >= 32;
	case Oand:
		for (n=0; n<2; n++)
			if (isconbits(fn, i->arg[n], &v) && !(v >> 32))
				return 1;
	}
	return 0;
}

/* truncl is a move only where a zero extension relies on what it
 * clears: the other uses of a w read the low half of the l */
static void
droptrunc(Fn *fn, char *cl, Ins **copydef, Phi **phidef, int *wl)
{
	Blk *b;
	Phi *p;
	Ins *i;
	char *need;
	int t, top;
	uint a;

	need = emalloc(fn->ntmp);
	top = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oextuw && i->cls == Kl
			&& rtype(i->arg[0]) == RTmp && !need[i->arg[0].val]) {
				need[i->arg[0].val] = 1;
				wl[top++] = i->arg[0].val;
			}
	while (top > 0) {
		t = wl[--top];
		if ((i = copydef[t]) != 0) {
			if (rtype(i->arg[0]) == RTmp && !need[i->arg[0].val]) {
				need[i->arg[0].val] = 1;
				wl[top++] = i->arg[0].val;
			}
		} else if ((p = phidef[t]) != 0) {
			for (a=0; a<p->narg; a++)
				if (rtype(p->arg[a]) == RTmp && !need[p->arg[a].val]) {
					need[p->arg[a].val] = 1;
					wl[top++] = p->arg[a].val;
				}
		}
	}
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->op != Otruncl || rtype(i->arg[0]) != RTmp
			|| isreg(i->arg[0]) || i->arg[0].val >= nsub)
				continue;
			a = lclean(fn, i->arg[0]);
			if (!a && need[i->to.val])
				continue;
			cl[i->arg[0].val] = cl[i->to.val] = a;
			sub[i->to.val] = i->arg[0];
			*i = (Ins){.op = Onop};
		}
	free(need);
}

static void
zext(Fn *fn)
{
	Blk *b;
	Phi *p;
	Ins *i, *ni, t;
	char *cl, *wide;
	Ins **copydef;
	Phi **phidef;
	int *wl, top, n, tv;
	uint a, nins;
	int64_t v;

	cl = emalloc(fn->ntmp);
	wide = emalloc(fn->ntmp);
	copydef = alloc(fn->ntmp * sizeof copydef[0]);
	phidef = alloc(fn->ntmp * sizeof phidef[0]);
	wl = alloc(fn->ntmp * sizeof wl[0]);
	for (n=0; n<fn->ntmp; n++)
		cl[n] = fn->tmp[n].cls == Kw;
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			if (rtype(p->to) == RTmp)
				phidef[p->to.val] = p;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Ocopy && rtype(i->to) == RTmp)
				copydef[i->to.val] = i;
	}
	nsub = fn->ntmp;
	sub = emalloc(nsub * sizeof sub[0]);
	droptrunc(fn, cl, copydef, phidef, wl);

	/* Forward worklist for unclean values: O(I + U) instead of multi-pass. */
	top = 0;
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			if (p->cls == Kw && cl[p->to.val])
			for (a=0; a<p->narg; a++)
				if (rtype(p->arg[a]) == RTmp && !cl[p->arg[a].val]) {
					cl[p->to.val] = 0;
					wl[top++] = p->to.val;
					break;
				}
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (rtype(i->to) == RTmp && cl[i->to.val])
			if (!insclean(i, cl)) {
				cl[i->to.val] = 0;
				wl[top++] = i->to.val;
			}
	}
	while (top > 0) {
		tv = wl[--top];
		Tmp *tp = &fn->tmp[tv];
		for (a=0; a<tp->nuse; a++) {
			Use *u = &tp->use[a];
			if (u->type == UIns) {
				Ins *ui = u->u.ins;
				if (ui->op == Ocopy && rtype(ui->to) == RTmp
				&& cl[ui->to.val] && req(ui->arg[0], TMP(tv))) {
					cl[ui->to.val] = 0;
					wl[top++] = ui->to.val;
				}
			} else if (u->type == UPhi) {
				Phi *up = u->u.phi;
				if (up->cls == Kw && cl[up->to.val]) {
					cl[up->to.val] = 0;
					wl[top++] = up->to.val;
				}
			}
		}
	}

	/* drop the extensions */
	top = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oextuw && i->cls == Kl)
			if (rtype(i->arg[0]) == RTmp && cl[i->arg[0].val]) {
				if (!wide[i->arg[0].val]) {
					wide[i->arg[0].val] = 1;
					wl[top++] = i->arg[0].val;
				}
				sub[i->to.val] = i->arg[0];
				*i = (Ins){.op = Onop};
			}
	/* Backward worklist to widen Kw copies/phis feeding dropped Oextuw. */
	while (top > 0) {
		tv = wl[--top];
		if ((p = phidef[tv]) != 0 && p->cls == Kw) {
			p->cls = Kl;
			for (a=0; a<p->narg; a++)
				if (rtype(p->arg[a]) == RTmp) {
					if (!wide[p->arg[a].val]) {
						wide[p->arg[a].val] = 1;
						wl[top++] = p->arg[a].val;
					}
				} else if (isconbits(fn, p->arg[a], &v))
					p->arg[a] = getcon(v & 0xffffffff, fn);
		} else if ((i = copydef[tv]) != 0 && i->cls == Kw) {
			i->cls = Kl;
			if (rtype(i->arg[0]) == RTmp) {
				if (!wide[i->arg[0].val]) {
					wide[i->arg[0].val] = 1;
					wl[top++] = i->arg[0].val;
				}
			} else if (isconbits(fn, i->arg[0], &v))
				i->arg[0] = getcon(v & 0xffffffff, fn);
		}
	}
	for (n=0; n<(int)nsub; n++)
		if (wide[n])
			fn->tmp[n].cls = Kl, fn->tmp[n].wide = 1;

	/* substitute, and clean what crosses a call */
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++)
				p->arg[a] = subst(p->arg[a]);
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			i->arg[0] = subst(i->arg[0]);
			i->arg[1] = subst(i->arg[1]);
			if ((i->op == Oarg || i->op == Oretval) && i->cls == Kw)
			if (rtype(i->arg[0]) == RTmp && !cl[i->arg[0].val])
				nins++;
		}
		b->jmp.arg = subst(b->jmp.arg);
		if (b->jmp.type == Jretw && rtype(b->jmp.arg) == RTmp
		&& !cl[b->jmp.arg.val])
			nins++;
		if (!nins)
			continue;
		ni = vnew(0, sizeof ni[0], PHeap);
		nins = 0;
		/* keep the args of one call together */
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (isarg(i->op) && (i == b->ins || !isarg((i-1)->op))) {
				Ins *j;
				for (j=i; isarg(j->op); j++)
					if (j->op == Oarg && j->cls == Kw)
					if (rtype(j->arg[0]) == RTmp
					&& j->arg[0].val < nsub
					&& !cl[j->arg[0].val]) {
						t = (Ins){.op = Otruncl, .cls = Kw,
							.to = newtmp("tr", Kw, fn),
							.arg = {j->arg[0]}};
						j->arg[0] = t.to;
						addins(&ni, &nins, &t);
					}
			}
			if (i->op == Oretval && i->cls == Kw
			&& rtype(i->arg[0]) == RTmp && !cl[i->arg[0].val]) {
				t = (Ins){.op = Otruncl, .cls = Kw,
					.to = newtmp("tr", Kw, fn),
					.arg = {i->arg[0]}};
				i->arg[0] = t.to;
				addins(&ni, &nins, &t);
			}
			addins(&ni, &nins, i);
		}
		if (b->jmp.type == Jretw && rtype(b->jmp.arg) == RTmp
		&& !cl[b->jmp.arg.val]) {
			t = (Ins){.op = Otruncl, .cls = Kw,
				.to = newtmp("tr", Kw, fn), .arg = {b->jmp.arg}};
			b->jmp.arg = t.to;
			addins(&ni, &nins, &t);
		}
		idup(b, ni, nins);
		vfree(ni);
	}
	free(sub);
	free(wide);
	free(cl);
}

/* the definition of r if it has op o, class k and no other use */
static Ins *
only(Fn *fn, Ref r, int o, int k)
{
	Ins *i;

	if (rtype(r) != RTmp || fn->tmp[r.val].nuse != 1)
		return 0;
	i = fn->tmp[r.val].def;
	return i && i->op == o && (int)i->cls == k ? i : 0;
}

/* patterns of several bit operations that are one instruction: a
 * rotation, ~a & b, and a & (a-1), which clears the lowest bit */
static void
bitops(Fn *fn)
{
	Blk *b;
	Ins *i, *x, *y;
	int64_t v, w;
	int k, n, sz;
	Ref a, c;

	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			k = i->cls;
			if (k != Kw && k != Kl)
				continue;
			sz = k == Kl ? 64 : 32;
			x = y = 0;
			if (i->op == Oor || i->op == Oxor || i->op == Oadd)
			for (n=0; n<2 && !x; n++) {
				x = only(fn, i->arg[n], Oshl, k);
				y = only(fn, i->arg[!n], Oshr, k);
				if (x && y && req(x->arg[0], y->arg[0])
				&& isconbits(fn, x->arg[1], &v)
				&& isconbits(fn, y->arg[1], &w)
				&& v > 0 && w > 0 && v + w == sz) {
					*i = (Ins){.op = Orotl, .cls = k, .to = i->to,
						.arg = {x->arg[0], x->arg[1]}};
					*y = (Ins){.op = Onop};
				} else
					x = 0;
			}
			if (i->op == Oand && (T.gpr0 == 1 || T.arm64))
			for (n=0; n<2 && !x; n++) {
				a = i->arg[n];
				c = i->arg[!n];
				if (rtype(a) != RTmp)
					continue;
				if (!T.arm64 && (x = only(fn, c, Oadd, k)))
					w = -1;
				else if (!T.arm64 && (x = only(fn, c, Osub, k)))
					w = 1;
				else if ((x = only(fn, c, Oxor, k)))
					w = -1;
				if (!x || !isconbits(fn, x->arg[1], &v)
				|| (k == Kw ? (int32_t)v : v) != w
				|| (x->op != Oxor && !req(x->arg[0], a))) {
					x = 0;
					continue;
				}
				if (x->op == Oxor)
					*i = (Ins){.op = Oxandn, .cls = k, .to = i->to,
						.arg = {x->arg[0], a}};
				else
					*i = (Ins){.op = Oxblsr, .cls = k, .to = i->to,
						.arg = {a}};
			}
			if (x)
				*x = (Ins){.op = Onop};
		}
}

/* what r is a copy of */
static Ref
origin(Fn *fn, Ref r)
{
	Ins *i;

	while (rtype(r) == RTmp && (i = fn->tmp[r.val].def)
	&& i->op == Ocopy)
		r = i->arg[0];
	return r;
}

/* the definition of r, behind copies, if its op is one from o0 to o1 */
static Ins *
defby(Fn *fn, Ref r, int o0, int o1)
{
	Ins *i;

	r = origin(fn, r);
	if (rtype(r) != RTmp)
		return 0;
	i = fn->tmp[r.val].def;
	return i && INRANGE(i->op, o0, o1) ? i : 0;
}

/* is each bit of vector r bit b? */
static int
allbits(Fn *fn, Ref r, int b)
{
	Con *c;
	Ins *i;
	int64_t v;

	if ((i = defby(fn, r, Ovsplat8, Ovsplat64)))
		return isconbits(fn, i->arg[0], &v) && v == -b;
	r = origin(fn, r);
	if (rtype(r) != RCon)
		return 0;
	c = &fn->con[r.val];
	return c->type == CVec && c->bits.i == -b && c->hi == -b;
}

/* Loads and stores in place of a memmove of n bytes. The two ranges may share
 * bytes, so every load comes before the first store. The last word ends where
 * the bytes do, over some that the one before it has too. */
static void
movewords(Ref to, Ref from, int n, Fn *fn)
{
	int at[MoveWords], w, k, op;
	Ref r[MoveWords], a;

	for (w=8; w>n; w/=2)
		;
	op = w == 8 ? 0 : w == 4 ? 1 : w == 2 ? 2 : 3;
	for (k=0; k*w<n; k++)
		at[k] = k*w+w > n ? n-w : k*w;
	n = k;
	for (k=n; k-->0;) {
		static const int st[] = {Ostorel, Ostorew, Ostoreh, Ostoreb};
		r[k] = newtmp("mov", w == 8 ? Kl : Kw, fn);
		a = at[k] ? newtmp("mov", Kl, fn) : to;
		emit(st[op], 0, R, r[k], a);
		if (at[k])
			emit(Oadd, Kl, a, to, getcon(at[k], fn));
	}
	for (k=n; k-->0;) {
		static const int ld[] = {Oload, Oload, Oloaduh, Oloadub};
		a = at[k] ? newtmp("mov", Kl, fn) : from;
		emit(ld[op], w == 8 ? Kl : Kw, r[k], a, R);
		if (at[k])
			emit(Oadd, Kl, a, from, getcon(at[k], fn));
	}
}

/* A call of memmove for a few bytes, whose number is constant once gvn is
 * done, is their loads and stores: up to eight, as LLVM has for x86. Returns 0
 * if there is none. O(I) */
int
movebytes(Fn *fn)
{
	Blk *b;
	Ins *i;
	Con *c;
	int new, any, call;

	any = call = 0;
	for (b=fn->start; b; b=b->link) {
		new = 0;
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			--i;
			if (i->op != Ocall || !(i->imm & MoveCall)
			|| rtype(i[-1].arg[0]) != RCon
			|| (c = &fn->con[i[-1].arg[0].val])->type != CBits
			|| (uint64_t)c->bits.i > MoveWords*8) {
				call |= i->op == Ocall;
				if (new)
					emiti(*i);
				continue;
			}
			assert(i - b->ins >= 3 && i[-1].op == Oarg
				&& i[-2].op == Oarg && i[-3].op == Oarg);
			if (!new) {
				curi = &insb[NIns];
				curi -= &b->ins[b->nins] - (i+1);
				icpy(curi, i+1, &b->ins[b->nins] - (i+1));
				new = any = 1;
			}
			i -= 3;
			movewords(i[0].arg[0], i[1].arg[0], c->bits.i, fn);
		}
		if (new)
			idup(b, curi, &insb[NIns]-curi);
	}
	if (any && !call)
		fn->leaf = 1;
	return any;
}

/* A variable of a loop that goes on by a constant.  The blocks that jump back
 * to h have their places in the dominators' tree from lo to hi. */
typedef struct {
	Blk *h;
	Phi *p;
	int64_t c;
	uint lo, hi;
} Step;

/* the product of such a variable, or its next value, and k */
typedef struct {
	uint step;
	uint64_t k;
	int next;
	uint blk, at;
} Elem;

/* an instruction to add to b, before the one that is at that place */
typedef struct {
	Blk *b;
	uint at;
	Ins i;
} Init;

static int
elemcmp(const void *pa, const void *pb)
{
	const Elem *a, *b;

	a = pa;
	b = pb;
	if (a->step != b->step)
		return a->step < b->step ? -1 : 1;
	if (a->k != b->k)
		return a->k < b->k ? -1 : 1;
	if (a->next != b->next)
		return a->next < b->next ? -1 : 1;
	if (a->blk != b->blk)
		return a->blk < b->blk ? -1 : 1;
	return a->at < b->at ? -1 : a->at > b->at;
}

static int
initcmp(const void *pa, const void *pb)
{
	const Init *a, *b;

	a = pa;
	b = pb;
	if (a->b != b->b)
		return a->b->id < b->b->id ? -1 : 1;
	if (a->at != b->at)
		return a->at < b->at ? -1 : 1;
	return a->i.to.val < b->i.to.val ? -1 : a->i.to.val > b->i.to.val;
}

/* The blocks' places in a walk of the dominators' tree, and the sizes of the
 * trees below: dom() in constant time. */
typedef struct {
	uint *at, *size;
} Tree;

static void
filltree(Fn *fn, Tree *t)
{
	Blk *b;
	uint n, *next;

	t->at = alloc(fn->nblk * sizeof t->at[0]);
	t->size = alloc(fn->nblk * sizeof t->size[0]);
	next = alloc(fn->nblk * sizeof next[0]);
	for (n=fn->nblk; n-->0;) {
		t->size[n]++;
		if ((b = fn->rpo[n]->idom))
			t->size[b->id] += t->size[n];
	}
	for (n=0; n<fn->nblk; n++) {
		if ((b = fn->rpo[n]->idom)) {
			t->at[n] = next[b->id];
			next[b->id] += t->size[n];
		}
		next[n] = t->at[n] + 1;
	}
}

static int
covers(Tree *t, Blk *a, Blk *b)
{
	return t->at[b->id] - t->at[a->id] < t->size[a->id];
}

/* The blocks that jump back to b have their places in the dominators' tree from
 * *lo to *hi.  Returns their number. */
static uint
backs(Tree *t, Blk *b, uint *lo, uint *hi)
{
	uint a, n, at;

	*lo = -1;
	*hi = 0;
	for (n=a=0; a<b->npred; a++)
		if (covers(t, b, b->pred[a])) {
			at = t->at[b->pred[a]->id];
			*lo = at < *lo ? at : *lo;
			*hi = at > *hi ? at : *hi;
			n++;
		}
	return n;
}

/* what gives variable p of the loop at b its next value, which is c more */
static Ins *
nextof(Fn *fn, Tree *t, Blk *b, Phi *p, int64_t *c)
{
	Ins *i;
	Ref r;
	uint a, back;

	r = R;
	back = 0;
	for (a=0; a<p->narg; a++)
		if (covers(t, b, p->blk[a])) {
			if (back++ && !req(r, p->arg[a]))
				return 0;
			r = p->arg[a];
		}
	if (back == 0 || back == p->narg)
		return 0;
	i = defby(fn, r, Oadd, Osub);
	if (!i || i->cls != p->cls || !req(i->arg[0], p->to)
	|| !isconbits(fn, i->arg[1], c))
		return 0;
	if (i->op == Osub)
		*c = -(uint64_t)*c;
	return i;
}

/* the variables of loops, and of[t] = 2 * v for the variable v's temporary t
 * and 2 * v + 1 for that of its next value, v from 1 on */
static uint
steps(Fn *fn, Tree *t, Step **st, uint *of)
{
	Blk *b;
	Phi *p;
	Ins *i;
	int64_t c;
	uint n, lo, hi;

	n = 0;
	for (b=fn->start; b; b=b->link) {
		if (!backs(t, b, &lo, &hi))
			continue;
		for (p=b->phi; p; p=p->link) {
			if (p->cls != Kw)
				continue;
			i = nextof(fn, t, b, p, &c);
			if (!i || of[i->to.val])
				continue;
			vgrow(st, ++n + 1);
			(*st)[n] = (Step){b, p, c, lo, hi};
			of[p->to.val] = 2*n;
			of[i->to.val] = 2*n + 1;
		}
	}
	return n;
}

/* adds the n instructions of in to their blocks */
static void
insert(Init *in, uint nin)
{
	Blk *b;
	Ins *ni;
	Init *j;
	uint n, nins;

	qsort(in, nin, sizeof in[0], initcmp);
	for (j=in; j<&in[nin];) {
		b = j->b;
		ni = vnew(0, sizeof ni[0], PHeap);
		nins = 0;
		for (n=0; n<=b->nins; n++) {
			for (; j<&in[nin] && j->b == b && j->at == n; j++)
				addins(&ni, &nins, &j->i);
			if (n < b->nins)
				addins(&ni, &nins, &b->ins[n]);
		}
		idup(b, ni, nins);
		vfree(ni);
	}
}

enum {
	InHeap = 1, /* the heap's address, or it and something more */
	Number = 2, /* read as a number of 64 bits, not only to address the heap */
};

/* Fills is[] with these. O(I) */
static void
heapsums(Fn *fn, uchar *is)
{
	Blk *b;
	Phi *p;
	Ins *i;
	int64_t k;
	uint a, n;
	int m, ok;

#define IS(r, w) (rtype(r) == RTmp && is[r.val] & (w))
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oheap || (i->op == Oadd && i->cls == Kl
			&& (IS(i->arg[0], InHeap) || IS(i->arg[1], InHeap))))
				is[i->to.val] |= InHeap;
	}
	for (n=fn->nblk; n-->0;) {
		b = fn->rpo[n];
		if (rtype(b->jmp.arg) == RTmp)
			is[b->jmp.arg.val] |= Number;
		for (i=&b->ins[b->nins]; i-->b->ins;)
			for (m=0; m<2; m++) {
				if (rtype(i->arg[m]) != RTmp)
					continue;
				switch (i->op) {
				case Oadd:
					ok = i->cls == Kw || IS(i->arg[!m], InHeap);
					break;
				case Omul:
				case Oshl:
					ok = i->cls == Kw || (!IS(i->to, Number)
						&& isconbits(fn, i->arg[!m], &k));
					break;
				case Osub:
				case Ocopy:
					ok = i->cls == Kw;
					break;
				default:
					ok = i->op == Oextuw;
					break;
				}
				if (!ok)
					is[i->arg[m].val] |= Number;
			}
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++)
				if (rtype(p->arg[a]) == RTmp)
					is[p->arg[a].val] |= Number;
	}
#undef IS
}

/* A loop that computes the address of an element for its variable and for the
 * variable's next value multiplies by the element's size twice, in two trips.
 * The product is a variable of the loop too then, that goes on by the size.
 * LLVM's loop strength reduction does so where it saves instructions; here it
 * saves one of two in each trip. A size of 1, 2, 4 or 8 is part of the
 * processor's address and needs none.
 *
 * The product has 64 bits and the variable 32, which may wrap. So the new
 * variable has 32 too, that are always right, and the product is it with
 * zeros: hd's heap has no more than 2^32 bytes, so an address in it is that of
 * the product. One that is not in it is never read or written.
 *
 * Returns 0 if there is none. O(I) and a sort of such products. */
int
loopaddrs(Fn *fn)
{
	Blk *b, *h;
	Ins *i, *x;
	Phi *p, *q;
	Step *st, *s;
	Elem *el, *e, *f, *g, *end;
	Ref r, w;
	int64_t k;
	Tree t;
	Init *in;
	uchar *is;
	uint *of, a, m, n, nel, nin;

	m = 0;
	for (b=fn->start; b && !m; b=b->link)
		for (a=0; a<b->npred; a++)
			m |= b->pred[a]->id >= b->id;
	if (!m)
		return 0; /* no loop */
	of = alloc(fn->ntmp * sizeof of[0]);
	st = vnew(0, sizeof st[0], PFn);
	filltree(fn, &t);
	if (steps(fn, &t, &st, of) == 0)
		return 0;
	el = vnew(0, sizeof el[0], PFn);
	nel = 0;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if ((i->op != Omul && i->op != Oshl) || i->cls != Kl
			|| !isconbits(fn, i->arg[1], &k)
			|| !(x = defby(fn, i->arg[0], Oextuw, Oextuw))
			|| rtype(x->arg[0]) != RTmp || !(m = of[x->arg[0].val])
			|| !covers(&t, st[m/2].h, b))
				continue;
			if (i->op == Oshl)
				k = (uint64_t)1 << (k & 63);
			if (k == 1 || k == 2 || k == 4 || k == 8)
				continue;
			vgrow(&el, ++nel);
			el[nel-1] = (Elem){m/2, k, m&1, n, i - b->ins};
		}
	}
	if (nel < 2)
		return 0;
	is = alloc(fn->ntmp);
	heapsums(fn, is);
	for (m=n=0; n<nel; n++)
		if (!(is[fn->rpo[el[n].blk]->ins[el[n].at].to.val] & Number))
			el[m++] = el[n];
	nel = m;
	fillloop(fn);
	qsort(el, nel, sizeof el[0], elemcmp);
	nin = 0;
	in = vnew(0, sizeof in[0], PFn);
	end = &el[nel];
	for (e=el; e<end; e=g) {
		/* [e, f) is of the variable and [f, g) of its next value */
		for (g=e; g<end && g->step == e->step && g->k == e->k; g++)
			;
		for (f=e; f<g && !f->next; f++)
			;
		s = &st[e->step];
		h = s->h;
		for (m=0; m<(uint)(f-e); m++)
			if (fn->rpo[e[m].blk]->loop >= h->loop)
				break;
		if (m == (uint)(f-e))
			continue;
		for (; f<g; f++) {
			n = f->blk;
			/* in each trip? */
			if (t.at[n] <= s->lo && s->hi - t.at[n] < t.size[n])
				break;
		}
		if (f == g)
			continue;
		r = newtmp("elem", Kw, fn);
		w = newtmp("elem", Kw, fn);
		b = fn->rpo[f->blk];
		vgrow(&in, ++nin);
		in[nin-1] = (Init){b, f->at, {.op = Oadd, .cls = Kw, .to = w,
			.arg = {r, getcon((int32_t)(s->c * f->k), fn)}}};
		i = &b->ins[f->at];
		*i = (Ins){.op = Oextuw, .cls = Kl, .to = i->to, .arg = {w}};
		for (; !e->next; e++) {
			i = &fn->rpo[e->blk]->ins[e->at];
			*i = (Ins){.op = Oextuw, .cls = Kl, .to = i->to, .arg = {r}};
		}
		p = s->p;
		q = alloc(sizeof *q);
		q->to = r;
		q->cls = Kw;
		q->narg = p->narg;
		q->arg = vnew(q->narg, sizeof q->arg[0], PFn);
		q->blk = vnew(q->narg, sizeof q->blk[0], PFn);
		for (a=0; a<p->narg; a++) {
			b = q->blk[a] = p->blk[a];
			q->arg[a] = w;
			if (covers(&t, h, b))
				continue;
			q->arg[a] = newtmp("elem", Kw, fn);
			vgrow(&in, ++nin);
			in[nin-1] = (Init){b, b->nins, {.op = Omul, .cls = Kw,
				.to = q->arg[a], .arg = {p->arg[a],
				getcon((int32_t)f->k, fn)}}};
		}
		q->link = h->phi;
		h->phi = q;
	}
	if (nin == 0)
		return 0;
	insert(in, nin);
	return 1;
}

/* Is variable p of the loop at h, which goes on with i, only there to leave the
 * loop once it is 0?  Each trip tests it then, in the blocks that use it. */
static int
countsdown(Fn *fn, Tree *t, Blk *h, Phi *p, Ins *i, uint lo, uint hi)
{
	Use *u;
	Blk *b;
	uint at;
	int ends;

	u = fn->tmp[i->to.val].use;
	for (; u<&fn->tmp[i->to.val].use[fn->tmp[i->to.val].nuse]; u++)
		if (u->type != UPhi || u->u.phi != p)
			return 0;
	ends = 0;
	u = fn->tmp[p->to.val].use;
	for (; u<&fn->tmp[p->to.val].use[fn->tmp[p->to.val].nuse]; u++) {
		if (u->type == UIns && u->u.ins == i)
			continue;
		if (u->type != UJmp)
			return 0;
		b = fn->rpo[u->bid];
		if (b->jmp.type != Jjnz)
			return 0;
		at = t->at[b->id];
		ends |= b->s2->loop < h->loop
			&& at <= lo && hi - at < t->size[b->id];
	}
	return ends;
}

/* A loop over a list has an address that goes on by the size of an element, and
 * the number of those that are left.  That is 0 when the address is the first
 * one plus all of them, so a comparison with that end stands for it, and the
 * loop counts nothing, as after LLVM's linear function test replacement
 * (IndVarSimplify).  A loop over two lists has two numbers, and two ends of one
 * address.
 *
 * The number is below 2^32 and the address has 64 bits, which do not wrap in as
 * many trips, and the loop ends at 0: so they meet once.
 *
 * Returns 0 if there is none.  O(I), and for each loop its variables. */
int
loopends(Fn *fn)
{
	Blk *b, *from;
	Phi *p, **pp, *m;
	Ins *i;
	Init *in;
	Use *u;
	Tree t;
	Ref r, end;
	int64_t c, k;
	uint a, lo, hi, nin, nu;

	nin = 0;
	in = 0;
	for (b=fn->start; b; b=b->link) {
		for (a=0; a<b->npred; a++)
			if (b->pred[a]->id >= b->id)
				break;
		if (a == b->npred || b->npred < 2)
			continue;
		if (!in) {
			in = vnew(0, sizeof in[0], PFn);
			filltree(fn, &t);
			fillloop(fn);
		}
		if (backs(&t, b, &lo, &hi) != b->npred - 1)
			continue;
		/* the address, which something reads or writes */
		for (m=b->phi; m; m=m->link)
			if (m->cls == Kl && (i = nextof(fn, &t, b, m, &k))
			&& k == (int32_t)k && k != 0
			&& fn->tmp[m->to.val].nuse > 1)
				break;
		if (!m)
			continue;
		for (a=0; covers(&t, b, m->blk[a]); a++)
			;
		from = m->blk[a];
		for (pp=&b->phi; (p=*pp);) {
			if (p->cls != Kw || !(i = nextof(fn, &t, b, p, &c)) || (int32_t)c != -1
			|| !countsdown(fn, &t, b, p, i, lo, hi)) {
				pp = &p->link;
				continue;
			}
			*pp = p->link;
			for (a=0; p->blk[a] != from; a++)
				;
			if (isconbits(fn, p->arg[a], &c))
				r = getcon((uint64_t)(uint32_t)c * k, fn);
			else {
				vgrow(&in, nin += 2);
				r = newtmp("end", Kl, fn);
				in[nin-2] = (Init){from, from->nins, {.op = Oextuw,
					.cls = Kl, .to = r, .arg = {p->arg[a]}}};
				end = newtmp("end", Kl, fn);
				in[nin-1] = (Init){from, from->nins, {.op = Omul,
					.cls = Kl, .to = end, .arg = {r, getcon(k, fn)}}};
				r = end;
			}
			end = newtmp("end", Kl, fn);
			vgrow(&in, ++nin);
			for (a=0; m->blk[a] != from; a++)
				;
			in[nin-1] = (Init){from, from->nins, {.op = Oadd,
				.cls = Kl, .to = end, .arg = {m->arg[a], r}}};
			nu = fn->tmp[p->to.val].nuse;
			for (u=fn->tmp[p->to.val].use; nu-->0; u++) {
				if (u->type != UJmp)
					continue;
				r = newtmp("end", Kw, fn);
				vgrow(&in, ++nin);
				in[nin-1] = (Init){fn->rpo[u->bid], fn->rpo[u->bid]->nins,
					{.op = Ocnel, .cls = Kw, .to = r,
					.arg = {m->to, end}}};
				fn->rpo[u->bid]->jmp.arg = r;
			}
			*i = (Ins){.op = Onop};
		}
	}
	if (nin == 0)
		return 0;
	insert(in, nin);
	return 1;
}

/* A variable of a loop and its next value are two values at once from the
 * addition to the last use of the variable, which takes a second register and a
 * copy on each trip.  So an addition of a constant goes to the end of its block,
 * or before the first use of the next value, if the variable is used on the way:
 * as LLVM picks the place of an induction variable's increment
 * (LoopStrengthReduce).
 *
 * Returns 0 if none moved.  O(I + P). */
int
latesteps(Fn *fn)
{
	Blk *b;
	Ins *i, *i1, **step;
	Phi *p;
	Init *in;
	uint *of, *last, *open, a, n, v, at, from, nin, nopen;
	Ref r;

	of = alloc(fn->ntmp * sizeof of[0]);
	n = 0;
	for (b=fn->start; b; b=b->link)
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++) {
				i = defby(fn, p->arg[a], Oadd, Osub);
				if (i && req(i->arg[0], p->to) && rtype(i->arg[1]) == RCon) {
					of[i->to.val] = p->to.val;
					n++;
				}
			}
	if (n == 0)
		return 0;
	/* step[v] is the addition to variable v that was passed in this block,
	 * and last[v] is behind the last use of v since then */
	step = alloc(fn->ntmp * sizeof step[0]);
	last = alloc(fn->ntmp * sizeof last[0]);
	open = alloc(n * sizeof open[0]);
	in = vnew(0, sizeof in[0], PFn);
	nin = 0;
	for (b=fn->start; b; b=b->link) {
		nopen = 0;
		for (at=0; at<b->nins;) {
			igroup(b, &b->ins[at], &i, &i1);
			from = at;
			at = i1 - b->ins;
			for (; i<i1; i++) {
				for (n=0; n<2; n++) {
					r = i->arg[n];
					if (rtype(r) != RTmp)
						continue;
					v = of[r.val];
					if (step[r.val])
						last[r.val] = at;
					else if (v && step[v] && req(step[v]->to, r)) {
						if (last[v] && last[v] < at) {
							vgrow(&in, ++nin);
							in[nin-1] = (Init){b, from, *step[v]};
							*step[v] = (Ins){.op = Onop};
						}
						step[v] = 0;
					}
				}
				if (rtype(i->to) == RTmp && (v = of[i->to.val])) {
					step[v] = i;
					last[v] = 0;
					open[nopen++] = v;
				}
			}
		}
		while (nopen) {
			v = open[--nopen];
			if (step[v] && last[v] && !req(b->jmp.arg, TMP(v))) {
				vgrow(&in, ++nin);
				in[nin-1] = (Init){b, b->nins, *step[v]};
				*step[v] = (Ins){.op = Onop};
			}
			step[v] = 0;
		}
	}
	if (nin == 0)
		return 0;
	insert(in, nin);
	return 1;
}

/* What a reference and up to this many bytes, added in 32 bits, wraps to is an
 * address that no program of hd's reads or writes: its data starts there
 * (STATIC_BASE). */
enum { HeapGap = 16 };

/* What *r is the sum of beside constants above 0, of class cls, that are no
 * more than n in all: it goes to *r. Returns the constants' sum. */
static int64_t
constsum(Fn *fn, Ref *r, int cls, int64_t n)
{
	Ins *i;
	int64_t v, sum;
	int k;

	sum = 0;
	while ((i = defby(fn, *r, Oadd, Oadd)) && i->cls == cls) {
		for (k=0; k<2; k++)
			if (isconbits(fn, i->arg[k], &v)
			&& v > 0 && v <= n - sum)
				break;
		if (k == 2)
			break;
		sum += v;
		*r = i->arg[!k];
	}
	return sum;
}

/* The first block of the innermost loop around each block, or 0. */
static THREAD Blk **inner;

static void
setinner(Blk *h, Blk *b)
{
	inner[b->id] = h; /* an inner loop starts after those around it */
}

/* An address is heap + ref + by, where heap + ref is a value of its own: one
 * register for all elements of a list, computed once before a loop.  Where it
 * has no such use, the sum ref + by is one: heap is a register that an
 * operand holds as it is, and the sum is itself a reference, for all that ask
 * for that.  LLVM's Reassociate sorts the operands of a sum by where they are
 * computed for the same reason.
 *
 * The new temporaries are such sums: one is less than 2^32 wherever the address
 * is read or written. O(I) */
static void
heapaddrs(Fn *fn)
{
	Blk *b;
	Phi *p;
	Ins *i, *x, *ni;
	Ref h, r, by;
	int64_t k;
	uint a, n, nins, *cnt, *at;
	int m, any, old;

	any = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			any |= i->op == Oheap;
	if (!any)
		return;
	old = fn->ntmp;
	/* how often each value is used, and the last block, in reverse
	 * postorder, that it needs: that is where it can be computed */
	cnt = alloc(fn->ntmp * sizeof cnt[0]);
	at = alloc(fn->ntmp * sizeof at[0]);
	inner = alloc(fn->nblk * sizeof inner[0]);
	loopiter(fn, setinner);
#define USE(r) if (rtype(r) == RTmp) cnt[(r).val]++
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (p=b->phi; p; p=p->link) {
			at[p->to.val] = n;
			for (a=0; a<p->narg; a++)
				USE(p->arg[a]);
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			a = pinned_fn(fn, i) || ispar(i->op) ? n : 0;
			for (m=0; m<2; m++) {
				USE(i->arg[m]);
				if (rtype(i->arg[m]) == RTmp && at[i->arg[m].val] > a)
					a = at[i->arg[m].val];
			}
			if (rtype(i->to) == RTmp)
				at[i->to.val] = a;
		}
		USE(b->jmp.arg);
	}
#undef USE
	any = 0;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		ni = 0;
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			h = r = by = R;
			if (i->op == Oadd && i->cls == Kl)
			for (m=0; m<2; m++) {
				x = defby(fn, i->arg[m], Oadd, Oadd);
				if (!x || cnt[x->to.val] != 1 || !req(i->arg[m], x->to)
				|| isconbits(fn, i->arg[!m], &k))
					continue;
				a = !defby(fn, x->arg[0], Oheap, Oheap);
				if (a && !defby(fn, x->arg[1], Oheap, Oheap))
					continue;
				h = x->arg[a];
				r = x->arg[!a];
				by = i->arg[!m];
				break;
			}
			if (req(h, R) || rtype(r) != RTmp
			|| (inner[n] && at[r.val] < inner[n]->id)) {
				if (ni)
					addins(&ni, &nins, i);
				continue;
			}
			if (!ni) {
				ni = vnew(0, sizeof ni[0], PHeap);
				for (x=b->ins; x<i; x++)
					addins(&ni, &nins, x);
			}
			x = &(Ins){.op = Oadd, .cls = Kl,
				.to = newtmp("ref", Kl, fn), .arg = {r, by}};
			addins(&ni, &nins, x);
			addins(&ni, &nins, &(Ins){.op = Oadd, .cls = Kl,
				.to = i->to, .arg = {h, x->to}});
		}
		if (ni) {
			idup(b, ni, nins);
			vfree(ni);
			any = 1;
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (rtype(i->to) == RTmp)
					fn->tmp[i->to.val].def = i;
		}
	}
	/* how far such an address is from the heap's, and the address of that */
	for (n=0; any && n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Osub && i->cls == Kw
			&& defby(fn, i->arg[1], Oheap, Oheap)
			&& (x = defby(fn, i->arg[0], Oadd, Oadd))
			&& req(x->arg[0], i->arg[1]))
				*i = (Ins){.op = Ocopy, .cls = Kw,
					.to = i->to, .arg = {x->arg[1]}};
			else if (i->op == Oadd && i->cls == Kl
			&& defby(fn, i->arg[0], Oheap, Oheap)
			&& (x = defby(fn, i->arg[1], Oextuw, Oextuw))
			&& rtype(r = origin(fn, x->arg[0])) == RTmp
			&& (int)r.val >= old)
				i->arg[1] = r;
	}
}

/* A load or a store of heap + extuw(x + c) + d is one of heap + extuw(x) +
 * (c + d) for a small c + d, which its operand holds, where x + c needs an
 * instruction and a register. LLVM moves an addition that it knows not to wrap
 * (X86DAGToDAGISel::matchAddress).
 *
 * arm64 has no operand of two registers and a constant, so there heap +
 * extuw(x) is one value for all fields of x, which gcm places.
 *
 * Does heapaddrs() too, whose sums need no extuw.
 *
 * Returns 0 if there is none. O(I) */
int
fieldaddrs(Fn *fn)
{
	Blk *b;
	Ins *i, *x, *a, *ni;
	Ref r, w, h, to, *sum;
	int64_t c, d;
	uint nins;
	int k, any, old, refs;

	old = fn->ntmp;
	heapaddrs(fn);
	refs = fn->ntmp;
	any = refs > old;
	sum = 0;
	if (T.arm64)
		sum = alloc(fn->ntmp * sizeof sum[0]);
	for (b=fn->start; b; b=b->link) {
		ni = 0;
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			c = d = 0;
			h = R;
			if (isload(i->op) || isstore(i->op)) {
				r = i->arg[isstore(i->op)];
				d = constsum(fn, &r, Kl, HeapGap);
				if ((a = defby(fn, r, Oadd, Oadd)))
				for (k=0; k<2; k++)
					if (defby(fn, a->arg[k], Oheap, Oheap)
					&& (x = defby(fn, a->arg[!k], Oextuw, Oextuw))) {
						h = a->arg[k];
						r = x->arg[0];
						c = constsum(fn, &r, Kw, HeapGap - d);
						break;
					}
			}
			if (!c) {
				if (ni)
					addins(&ni, &nins, i);
				continue;
			}
			if (!ni) {
				ni = vnew(0, sizeof ni[0], PHeap);
				for (x=b->ins; x<i; x++)
					addins(&ni, &nins, x);
			}
			w = sum && rtype(r) == RTmp ? sum[r.val] : R;
			if (req(w, R)) {
				to = origin(fn, r);
				if (rtype(to) != RTmp || (int)to.val < old
				|| (int)to.val >= refs) {
					to = newtmp("fld", Kl, fn);
					addins(&ni, &nins, &(Ins){.op = Oextuw,
						.cls = Kl, .to = to, .arg = {r}});
				}
				w = newtmp("fld", Kl, fn);
				addins(&ni, &nins, &(Ins){.op = Oadd, .cls = Kl,
					.to = w, .arg = {h, to}});
				if (sum && rtype(r) == RTmp)
					sum[r.val] = w;
			}
			to = newtmp("fld", Kl, fn);
			addins(&ni, &nins, &(Ins){.op = Oadd, .cls = Kl,
				.to = to, .arg = {w, getcon(c + d, fn)}});
			addins(&ni, &nins, i);
			ni[nins-1].arg[isstore(i->op)] = to;
		}
		if (ni) {
			idup(b, ni, nins);
			vfree(ni);
			any = 1;
			/* the old ones' memory may hold the new ones */
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (!req(i->to, R))
					fn->tmp[i->to.val].def = i;
		}
	}
	return any;
}

/* "is a bit set in the lanes that are not 0?" asks for a bit of the vector:
 * vany(vxor(veq(x, 0), ones)) is vany(x). It comes before T.legal() expands
 * the operations. LLVM and Cranelift do the same. */
int
anylane(Fn *fn)
{
	Blk *b;
	Ins *i, *x, *e;
	int n, m, any;

	any = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->op != Ovany
			|| !(x = defby(fn, i->arg[0], Ovxor, Ovxor)))
				continue;
			for (n=0; n<2; n++)
				if (allbits(fn, x->arg[!n], 1)
				&& (e = defby(fn, x->arg[n], Oveq8, Oveq64)))
					for (m=0; m<2; m++)
						if (allbits(fn, e->arg[!m], 0)) {
							i->arg[0] = e->arg[m];
							any = 1;
							break;
						}
		}
	return any;
}

static int
grp(int op)
{
	return isarg(op) ? 1 : op == Osel0 || op == Osel1 ? 2 : 0;
}

/* ops that take the heap register as an operand as it is */
static int
direct(Ins *i, int n)
{
	if (isload(i->op) || (isstore(i->op) && n == 1))
		return 1;
	if (isatom(i->op) && (n == 1 || i->op <= Oatload64))
		return 1;
	return i->op == Oadd || i->op == Osub || i->op == Oceql || i->op == Ocnel;
}

/* Each use of the heap's address is of its register, or of a copy next to it:
 * a value that takes one instruction is not worth a second register. */
static void
heap(Fn *fn)
{
	Blk *b, *s;
	Phi *p;
	Ins *i, *ni, t;
	char *is;
	int any, n;
	uint a, nins;
	Ref h, x;

	any = 0;
	is = emalloc(fn->ntmp);
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oheap) {
				is[i->to.val] = 1;
				any = 1;
				*i = (Ins){.op = Onop};
			}
	if (!any || !T.hreg) {
		free(is);
		return;
	}
	h = TMP(T.hreg);
	nsub = fn->ntmp;
#define ISH(r) (rtype(r) == RTmp && r.val < nsub && is[r.val])
	for (b=fn->start; b; b=b->link) {
		x = R;
		for (n=0; n<2; n++) {
			s = n ? b->s2 : b->s1;
			for (p=s ? s->phi : 0; p; p=p->link)
				for (a=0; a<p->narg; a++)
					if (p->blk[a] == b && ISH(p->arg[a])) {
						if (req(x, R))
							x = newtmp("hp", Kl, fn);
						p->arg[a] = x;
					}
		}
		ni = vnew(0, sizeof ni[0], PHeap);
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			/* what the jump tests stays last */
			if (!req(x, R) && i == &b->ins[b->nins-1]
			&& !req(i->to, R) && req(i->to, b->jmp.arg)) {
				t = (Ins){.op = Oaddr, .cls = Kl, .to = x, .arg = {h}};
				addins(&ni, &nins, &t);
				x = R;
			}
			if (grp(i->op)) {
				Ins *j;
				if (i == b->ins || grp((i-1)->op) != grp(i->op))
				for (j=i; j<&b->ins[b->nins] && grp(j->op) == grp(i->op); j++)
					for (n=0; n<2; n++)
						if (ISH(j->arg[n])) {
							t = (Ins){.op = Oaddr, .cls = Kl,
								.to = newtmp("ha", Kl, fn), .arg = {h}};
							j->arg[n] = t.to;
							addins(&ni, &nins, &t);
						}
			} else
				for (n=0; n<2; n++)
					if (ISH(i->arg[n])) {
						if (direct(i, n)) {
							i->arg[n] = h;
							continue;
						}
						t = (Ins){.op = Oaddr, .cls = Kl,
							.to = newtmp("ha", Kl, fn), .arg = {h}};
						i->arg[n] = t.to;
						addins(&ni, &nins, &t);
					}
			addins(&ni, &nins, i);
		}
		if (!req(x, R)) {
			t = (Ins){.op = Oaddr, .cls = Kl, .to = x, .arg = {h}};
			addins(&ni, &nins, &t);
		}
		if (ISH(b->jmp.arg)) {
			t = (Ins){.op = Oaddr, .cls = Kl,
				.to = newtmp("ha", Kl, fn), .arg = {h}};
			b->jmp.arg = t.to;
			addins(&ni, &nins, &t);
		}
		idup(b, ni, nins);
		vfree(ni);
	}
	free(is);
}

enum {
	MinCase = 4,   /* comparisons that a table replaces, at least */
	MaxSparse = 4, /* entries of the table for each of them, at most */
	MaxArm = 16,   /* instructions and blocks of a target that others may equal */
	Own = 1 << 30, /* in a key: a value of the target's, or its number */
	Other = 1 << 29, /* and the type of another operand */
};

typedef struct Cmp Cmp;
typedef struct Way Way;
typedef struct Key Key;
typedef struct Arm Arm;

/* what a block compares for its jump */
struct Cmp {
	Ref x;
	uint32_t k;
	char less; /* x < k, not x == k */
	char sgn;  /* as signed numbers */
	char no;   /* the first block is where it does not hold */
	Ins *cmp;
};

/* The values from lo to hi, but for those of a way before it, go from b to
 * its first block, or to its second. */
struct Way {
	Blk *b;
	int no;
	uint32_t lo, hi;
	uint above; /* comparisons before that of b */
	int raw;    /* lo and hi are the constant of an == */
};

/* What targets do, as numbers. A target is a block and those that only it
 * leads to. */
struct Key {
	uint32_t *w;
	uint n;
	uint *place; /* of each temporary set in the target, from first on */
	uint ntmp, first, next;
	uint uses;   /* of the target's values, in it */
	int num;     /* the constant k and the value x are one */
	int own;     /* one of them is in it */
	uint32_t k;
	Ref x;
	Fn *fn;
	Blk *b[MaxArm];
	uint nb;
};

/* the target of a way */
struct Arm {
	uint32_t hash[2];
	uint key[2]; /* what it does; the same without its number */
	uint nkey;   /* 0 if it is not compared, or another stands for it */
	int kind;    /* the key that others share with it, from 1 */
};

static Blk **
wayto(Way *w)
{
	return w->no ? &w->b->s2 : &w->b->s1;
}

/* does no way lead to b? */
static int
isnever(Blk *b)
{
	return b->jmp.type == Jhlt && b->never;
}

/* does b end in a comparison of a word with a constant? */
static int
constcase(Blk *b, Fn *fn, Cmp *t)
{
	Ins *i;

	*t = (Cmp){.x = b->jmp.arg, .no = 1};
	if (b->jmp.type != Jjnz || b->s1 == b->s2
	|| rtype(t->x) != RTmp || t->x.val < Tmp0)
		return 0;
	for (i=&b->ins[b->nins]; i-->b->ins;)
		if (req(i->to, b->jmp.arg)) {
			if (i->op < Oceqw || i->op > Ocultw
			|| rtype(i->arg[0]) != RTmp || i->arg[0].val < Tmp0
			|| rtype(i->arg[1]) != RCon
			|| fn->con[i->arg[1].val].type != CBits
			|| fn->tmp[i->to.val].nuse != 1)
				break;
			t->x = i->arg[0];
			t->k = fn->con[i->arg[1].val].bits.i;
			t->cmp = i;
			t->less = i->op != Oceqw && i->op != Ocnew;
			t->no = 0;
			switch (i->op) {
			case Ocnew:  t->no = 1; break;
			case Ocsgew: t->no = 1; t->sgn = 1; break;
			case Ocsgtw: t->no = 1; t->sgn = 1; t->k++; break;
			case Ocslew: t->sgn = 1; t->k++; break;
			case Ocsltw: t->sgn = 1; break;
			case Ocugew: t->no = 1; break;
			case Ocugtw: t->no = 1; t->k++; break;
			case Oculew: t->k++; break;
			}
			/* nothing is less than the least */
			if (t->less && t->k == (uint32_t)t->sgn << 31)
				return 0;
			break;
		}
	return fn->tmp[t->x.val].cls == Kw;
}

/* does b nothing but compare for its jump? */
static int
onlycmp(Blk *b, Ins *cmp)
{
	Ins *i;

	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i != cmp && i->op != Onop && i->op != Odbgloc)
			return 0;
	return 1;
}

static Blk *
jumpblk(Blk *after, Blk *to, Fn *fn)
{
	Blk *b;

	b = newblk();
	b->name = after->name;
	b->jmp.type = Jjmp;
	b->s1 = to;
	b->link = after->link;
	after->link = b;
	fn->nblk++;
	return b;
}

/* what is left of weight a without b */
static float
without(float a, float b)
{
	return a < 0 || b < 0 ? -1 : a < b ? 0 : a - b;
}

static void addphiarg(Phi *, Blk *, Ref);

/* The comparisons of one value that start with b's: each other block does
 * nothing else, and one way leads to it, from a block before it in *pblk.
 * *pplus is what a value and the bounds of the ways differ by, so that these
 * are in the order that the comparisons ask for. */
static void
decision(Fn *fn, Blk *b, Blk ***pblk, uint *pnblk, Way **pway, uint *pnway, uint32_t *pplus)
{
	Way *way, *stk, w;
	Blk *c;
	Cmp t;
	Ref x;
	uint32_t k;
	uint n, m, s;
	int sgn;

	stk = vnew(1, sizeof stk[0], PHeap);
	stk[0] = (Way){.hi = UINT32_MAX};
	s = 1;
	n = m = 0;
	sgn = -1;
	x = R;
	while (s) {
		w = stk[--s];
		c = w.b ? *wayto(&w) : b;
		/* until an order is known, w has all values */
		k = 0;
		if ((w.b && (c == b || c->npred != 1 || c->phi))
		|| !constcase(c, fn, &t)
		|| (w.b && (!req(t.x, x) || !onlycmp(c, t.cmp)))
		|| (t.less && sgn >= 0 && t.sgn != sgn))
			goto Leaf;
		if (t.less)
			sgn = t.sgn;
		k = t.k;
		if (sgn >= 0) {
			k += (uint32_t)sgn << 31;
			if (k < w.lo + t.less || k > w.hi || w.lo == w.hi)
				goto Leaf;
		}
		x = t.x;
		vgrow(pblk, n+1);
		(*pblk)[n++] = c;
		if (w.b)
			w.above++;
		w.b = c;
		vgrow(&stk, s+2);
		if (t.less) {
			w.no = !t.no;
			stk[s] = w;
			stk[s++].lo = k;
			w.no = t.no;
			stk[s] = w;
			stk[s++].hi = k - 1;
			continue;
		}
		w.no = !t.no;
		stk[s] = w;
		if (sgn >= 0) {
			stk[s].lo += k == w.lo;
			stk[s].hi -= k == w.hi;
		}
		s++;
		w.no = t.no;
		w.lo = w.hi = t.k;
		w.raw = 1;
	Leaf:
		vgrow(pway, m+1);
		(*pway)[m++] = w;
	}
	*pplus = sgn == 0 ? 0 : (uint32_t)1 << 31;
	for (way=*pway; way<&(*pway)[m]; way++)
		if (way->raw)
			way->lo = way->hi += *pplus;
	vfree(stk);
	*pnblk = n;
	*pnway = m;
}

static void
keyref(Key *k, Ref r, int cls)
{
	Con *c;
	uint i;

	if (rtype(r) == RCon) {
		c = &k->fn->con[r.val];
		if (k->num && cls == Kw
		&& c->type == CBits && (uint32_t)c->bits.i == k->k)
			goto Number;
	}
	if (rtype(r) == RTmp && r.val >= Tmp0) {
		if (k->num && req(r, k->x))
			goto Number;
		i = r.val < k->ntmp ? k->place[r.val] : 0;
		if (i >= k->first) {
			k->uses++;
			k->w[k->n++] = Own | (i - k->first + 1);
			k->w[k->n++] = Own | 1;
			return;
		}
	}
	k->w[k->n++] = Other | r.type;
	k->w[k->n++] = r.val;
	return;
Number:
	k->own = 1;
	k->w[k->n++] = Own;
	k->w[k->n++] = 0;
}

/* the comparison with a constant that only the jump of b uses, if b ends in
 * one; b compares with 0 if not */
static Ins *
jumpcmp(Blk *b, Fn *fn)
{
	Ins *i;

	if (b->jmp.type != Jjnz || b->nins == 0)
		return 0;
	i = &b->ins[b->nins-1];
	if (!req(i->to, b->jmp.arg) || (i->op != Oceqw && i->op != Ocnew)
	|| rtype(i->arg[1]) != RCon || fn->tmp[i->to.val].nuse != 1)
		return 0;
	return i;
}

/* the blocks that b goes to: if it compares, the one for equal numbers first */
static void
nextblks(Blk *b, Ins *cmp, Blk *s[2])
{
	int no;

	no = b->jmp.type == Jjnz && (!cmp || cmp->op == Ocnew);
	s[no] = b->s1;
	s[!no] = b->s2;
}

/* is b of no other target than the one that goes to it? */
static int
onlyway(Blk *b)
{
	return b->npred == 1 && !b->phi;
}

/* the blocks of the target b; returns 0 if they are too many, or do much */
static int
target(Blk *b, Key *k)
{
	Blk *s[2];
	uint i, size;
	int a;

	k->b[0] = b;
	k->nb = 1;
	size = 0;
	for (i=0; i<k->nb; i++) {
		b = k->b[i];
		size += b->nins + 1;
		if (size > MaxArm || b->jmp.type == Jjtbl)
			return 0;
		nextblks(b, jumpcmp(b, k->fn), s);
		if (s[0] && s[0] == s[1])
			return 0;
		for (a=0; a<2; a++)
			if (s[a] && onlyway(s[a])) {
				if (k->nb == MaxArm)
					return 0;
				k->b[k->nb++] = s[a];
			}
	}
	return 1;
}

/* Writes what the target does: two do the same if the numbers are, which name
 * the target's values by their place. Returns 0 if one is used after it. */
static int
targetkey(Key *k)
{
	Ins *i, *cmp;
	Phi *p;
	Blk *b, *s[2];
	uint uses, n;
	int a;

	k->own = 0;
	k->uses = 0;
	k->first = k->next;
	uses = 0;
	for (n=0; n<k->nb; n++) {
		b = k->b[n];
		vgrow(&k->w, k->n + 6 * b->nins + 7);
		cmp = jumpcmp(b, k->fn);
		for (i=b->ins; i<&b->ins[b->nins] && i!=cmp; i++) {
			k->w[k->n++] = i->op | i->cls << 11;
			k->w[k->n++] = i->imm;
			for (a=0; a<2; a++)
				keyref(k, i->arg[a], argcls(i, a));
			if (rtype(i->to) == RTmp && i->to.val >= Tmp0
			&& i->to.val < k->ntmp) {
				uses += k->fn->tmp[i->to.val].nuse;
				k->place[i->to.val] = k->next++;
			} else if (!req(i->to, R))
				return 0;
		}
		k->w[k->n++] = b->jmp.type;
		if (b->jmp.type == Jjnz) {
			keyref(k, cmp ? cmp->arg[0] : b->jmp.arg, Kw);
			keyref(k, cmp ? cmp->arg[1] : getcon(0, k->fn), Kw);
		} else
			keyref(k, b->jmp.arg, b->jmp.type == Jretw ? Kw : Kx);
		nextblks(b, cmp, s);
		for (a=0; a<2; a++) {
			if (!s[a])
				continue;
			if (onlyway(s[a])) {
				/* in the order of k->b */
				k->w[k->n++] = Own;
				continue;
			}
			k->w[k->n++] = s[a]->id;
			for (p=s[a]->phi; p; p=p->link) {
				vgrow(&k->w, k->n + 4);
				keyref(k, phiarg(p, b), p->cls);
			}
		}
	}
	return uses == k->uses;
}

static void
numberis(Ref *r, int cls, Key *k)
{
	Con *c;

	if (rtype(*r) != RCon || cls != Kw)
		return;
	c = &k->fn->con[r->val];
	if (c->type == CBits && (uint32_t)c->bits.i == k->k)
		*r = k->x;
}

/* has the block b of the target read the number k->k from k->x */
static void
readnumber(Blk *b, Key *k)
{
	Ins *i;
	Phi *p;
	Blk *s;
	Ref r;
	int a;

	if (k->k == 0 && b->jmp.type == Jjnz && !jumpcmp(b, k->fn)) {
		r = newtmp("eq", Kw, k->fn);
		curi = insb + NIns;
		emit(Ocnew, Kw, r, b->jmp.arg, k->x);
		addins(&b->ins, &b->nins, curi);
		b->jmp.arg = r;
	}
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		for (a=0; a<2; a++)
			numberis(&i->arg[a], argcls(i, a), k);
	numberis(&b->jmp.arg, b->jmp.type == Jretw ? Kw : Kx, k);
	for (s=b->s1; s; s=s==b->s1 && b->s2!=s ? b->s2 : 0)
		for (p=s->phi; p; p=p->link)
			numberis(&p->arg[phiargn(p, b)], p->cls, k);
}

/* a hash of a key; any constants and numbers are the same if not all count */
static uint32_t
keyhash(Key *k, uint at, uint n, int all)
{
	uint32_t h, w;
	uint i;

	h = n;
	for (i=at; i<at+n; i++) {
		w = k->w[i];
		if (!all && (w == Own || w == (Other | RCon)
		|| (w == (Other | RTmp) && k->w[i+1] == k->x.val))) {
			w = Own;
			i++;
		}
		h = (h ^ w) * 0x9E3779B1;
		h ^= h >> 15;
	}
	return h;
}

/* Is key a, which has all constants, key b with the number k->k in it? */
static int
isnum(Key *k, uint a, uint b, uint n)
{
	Con *c;
	uint i;

	for (i=0; i<n; i++) {
		if (k->w[a+i] == k->w[b+i])
			continue;
		if (k->w[b+i] != Own)
			return 0;
		if (k->w[a+i] == (Other | RCon)) {
			c = &k->fn->con[k->w[a+i+1]];
			if (c->type != CBits || (uint32_t)c->bits.i != k->k)
				return 0;
		} else if (k->w[a+i] != (Other | RTmp) || k->w[a+i+1] != k->x.val)
			return 0;
		i++;
	}
	return 1;
}

/* the way leads to the target of the way to, which does the same */
static void
joinways(Key *k, Way *way, Way *to)
{
	Blk *b, *same[MaxArm];
	uint i;

	target(*wayto(way), k);
	memcpy(same, k->b, sizeof same);
	b = *wayto(to);
	target(b, k);
	for (i=0; i<k->nb; i++)
		if (k->b[i]->weight >= 0)
			k->b[i]->weight = same[i]->weight < 0 ? -1
				: k->b[i]->weight + same[i]->weight;
	b->npred++;
	*wayto(way) = b;
}

/* Gives targets of a decision on x that do the same one block, if they do
 * little and one way leads to each. They may differ in a constant that is the
 * number that leads there: it is x. So the `==` of an enum, whose arms each
 * look for their variant in the other value, is one comparison. LLVM's
 * SimplifyCFG sinks what is common to blocks into one after them, and its
 * InstCombine sees that a phi of the numbers of a switch is what it is on.
 *
 * Linear in the size of the targets. */
static int
sametargets(Key *k, Ref x, Way *way, uint nway, uint32_t plus)
{
	Arm *arm, *a, *e;
	Blk *b;
	uint32_t h;
	uint i, j, n, size, *tab;
	int any, num;

	for (size=8; size<4*nway; size*=2)
		;
	/* from 1, the way that has a key first */
	tab = emalloc(size * sizeof tab[0]);
	arm = emalloc(nway * sizeof arm[0]);
	k->n = 0;
	k->x = x;
	any = 0;
	for (i=0; i<nway; i++) {
		a = &arm[i];
		b = *wayto(&way[i]);
		if (!onlyway(b) || isnever(b) || !target(b, k))
			continue;
		k->k = way[i].lo - plus;
		for (num=0; num<2; num++) {
			k->num = num;
			a->key[num] = k->n;
			if ((num && way[i].lo != way[i].hi) || !targetkey(k))
				break;
			n = k->n - a->key[num];
			if (num && !k->own)
				break;
			a->nkey = n;
			h = keyhash(k, a->key[num], n, 1);
			a->hash[num] = h;
			for (j=h; tab[j & (size-1)]; j++) {
				e = &arm[tab[j & (size-1)] - 1];
				if (e->hash[num] == h && e->nkey == n
				&& (!e->kind || e->kind == num+1)
				&& memcmp(&k->w[e->key[num]], &k->w[a->key[num]], n * sizeof k->w[0]) == 0)
					goto Same;
			}
		}
		for (num=0; num<2; num++)
			if (a->nkey && a->hash[num]) {
				for (j=a->hash[num]; tab[j & (size-1)]; j++)
					;
				tab[j & (size-1)] = i + 1;
			}
		continue;
	Same:
		e->kind = num + 1;
		a->nkey = 0;
		joinways(k, &way[i], &way[e - arm]);
		any = 1;
	}
	if (any) {
		/* one may have its number by chance where the others have it too */
		memset(tab, 0, size * sizeof tab[0]);
		for (i=0; i<nway; i++)
			if (arm[i].kind == 2) {
				h = keyhash(k, arm[i].key[1], arm[i].nkey, 0);
				tab[h & (size-1)] = i + 1;
			}
		for (i=0; i<nway; i++) {
			a = &arm[i];
			if (a->nkey == 0 || a->kind || !a->hash[1])
				continue;
			h = keyhash(k, a->key[0], a->nkey, 0);
			if (!tab[h & (size-1)])
				continue;
			e = &arm[tab[h & (size-1)] - 1];
			k->k = way[i].lo - plus;
			if (e->nkey == a->nkey
			&& isnum(k, a->key[0], e->key[1], a->nkey))
				joinways(k, &way[i], &way[e - arm]);
		}
	}
	for (i=0; i<nway; i++)
		if (arm[i].kind == 2) {
			target(*wayto(&way[i]), k);
			k->k = way[i].lo - plus;
			for (j=0; j<k->nb; j++)
				readnumber(k->b[j], k);
		}
	free(arm);
	free(tab);
	return any;
}

/* b goes to s without its comparison */
static void
nocase(Blk *b, Blk *s, Fn *fn)
{
	Cmp t;

	if (constcase(b, fn, &t) && t.cmp)
		*t.cmp = (Ins){.op = Onop};
	b->jmp.type = Jjmp;
	b->jmp.arg = R;
	b->s1 = s;
	b->s2 = 0;
}

/* do two ways end in one block, with the same values? */
static int
sameway(Way *w, Way *v)
{
	Phi *p;

	if (*wayto(w) != *wayto(v))
		return 0;
	for (p=(*wayto(w))->phi; p; p=p->link)
		if (!req(phiarg(p, w->b), phiarg(p, v->b)))
			return 0;
	return 1;
}

/* The block that a table has for a way: its target, or one before it that
 * says which values the phis get. */
static Blk *
tableway(Way *w, Blk *b, Fn *fn)
{
	Blk *e, *s;
	Phi *p;

	s = *wayto(w);
	if (!s->phi)
		return s;
	e = jumpblk(b, s, fn);
	e->weight = w->b->weight;
	for (p=s->phi; p; p=p->link)
		addphiarg(p, e, phiarg(p, w->b));
	return e;
}

/* has b go on by a table, if that saves more than it costs: 7 instructions
 * against 2 for each comparison after the first. How many those are says how
 * often the blocks ran, or the mean over the ways if nothing does. */
static int
table(Fn *fn, Blk *b, Ref x, Blk **blk, uint nblk, Way *way, uint nway, uint32_t plus)
{
	Way *w, *other;
	Blk *t, *d, *s;
	Con con;
	Ref r;
	uint32_t lo, hi, v;
	uint m, size;
	double steps;

	other = way;
	for (w=way; w<&way[nway]; w++)
		if (w->hi == UINT32_MAX)
			other = w;
	lo = UINT32_MAX;
	hi = 0;
	steps = 0;
	for (w=way; w<&way[nway]; w++) {
		steps += w->above;
		if (sameway(w, other))
			continue;
		if (w->lo < lo)
			lo = w->lo;
		if (w->hi > hi)
			hi = w->hi;
	}
	if (nblk < MinCase || lo > hi || (hi - lo) / MaxSparse >= nblk)
		return 0;
	if (b->weight < 0)
		steps /= nway;
	else {
		steps = 0;
		for (m=1; m<nblk; m++)
			steps += blk[m]->weight;
		steps = b->weight > 0 ? steps / b->weight : 0;
	}
	if (steps * 2 <= 7)
		return 0;

	size = hi - lo + 1;
	d = tableway(other, b, fn);
	t = jumpblk(b, 0, fn);
	t->jmp.type = Jjtbl;
	t->jtbl = alloc(size * sizeof t->jtbl[0]);
	t->njtbl = size;
	for (w=way; w<&way[nway]; w++) {
		if (w->lo > hi || w->hi < lo)
			continue;
		s = sameway(w, other) ? d : tableway(w, b, fn);
		for (v=w->lo<lo ? lo : w->lo; v-lo<size && v<=w->hi; v++)
			if (!t->jtbl[v-lo])
				t->jtbl[v-lo] = s;
	}
	t->s1 = t->jtbl[0];
	nocase(b, t, fn);
	lo -= plus;
	if (lo) {
		con = (Con){.type = CBits, .bits.i = (int32_t)lo};
		r = newtmp("sw", Kw, fn);
		curi = insb + NIns;
		emit(Osub, Kw, r, x, newcon(&con, fn));
		addins(&b->ins, &b->nins, curi);
		x = r;
	}
	t->jmp.arg = x;
	t->weight = b->weight;
	if (isnever(d))
		return 1;
	if (d->npred == 1)
		t->weight = without(b->weight, d->weight);
	con = (Con){.type = CBits, .bits.i = size};
	r = newtmp("sw", Kw, fn);
	curi = insb + NIns;
	emit(Ocultw, Kw, r, x, newcon(&con, fn));
	addins(&b->ins, &b->nins, curi);
	b->jmp.type = Jjnz;
	b->jmp.arg = r;
	b->s2 = d;
	return 1;
}

/* the block after b for the numbers below its constant, or for the others */
static Blk *
side(Blk *b, Fn *fn, int below)
{
	Cmp t;

	if (!constcase(b, fn, &t) || !t.less)
		return 0;
	return t.no == below ? b->s2 : b->s1;
}

/* Takes out the comparisons that say nothing any more, as some targets are
 * one now: both ways lead to it, or the comparison after this one asks for
 * more. */
static void
fewer(Fn *fn, Blk **blk, uint nblk)
{
	Blk *b, *c, *to, **s;
	uint i;
	int a;

	for (i=nblk; i-->0;) {
		b = blk[i];
		for (a=0; a<2; a++) {
			s = a ? &b->s2 : &b->s1;
			if ((*s)->visit == 2)
				*s = (*s)->s1;
		}
		to = b->s1 == b->s2 ? b->s1 : 0;
		for (a=0; a<2 && !to; a++) {
			c = side(b, fn, a);
			if (c && c->visit && c->npred == 1 && !c->phi
			&& side(b, fn, !a) == side(c, fn, !a)
			&& !side(b, fn, !a)->phi)
				to = c;
		}
		if (to) {
			nocase(b, to, fn);
			b->visit = 2;
		}
	}
	/* the first goes on to another, whose turn comes */
	for (i=0; i<nblk; i++)
		blk[i]->visit = i == 0 || blk[0]->jmp.type == Jjnz
			|| blk[i] != blk[0]->s1;
}

/* Blocks that compare one value with constants become a table, as in LLVM's
 * SwitchLoweringUtils: hd writes a `match` as a search by halves, and a
 * program may have a row of `==`, which GCC's if-to-switch makes one switch.
 * Before that, the targets that do the same become one.
 *
 * Linear in the size of the function and of the tables, which is linear in
 * the number of comparisons. */
static int
switches(Fn *fn)
{
	Blk *b, **blk;
	Way *way;
	Cmp t;
	Key key;
	uint32_t plus;
	uint j, k, nblk, m, n;
	int a, any;

	any = 0;
	blk = vnew(0, sizeof blk[0], PHeap);
	way = vnew(0, sizeof way[0], PHeap);
	key = (Key){.fn = fn, .next = 1};
	nblk = fn->nblk;
	for (j=0; j<nblk; j++)
		fn->rpo[j]->visit = 0;
	for (j=0; j<nblk; j++) {
		b = fn->rpo[j];
		if (b->visit || !constcase(b, fn, &t))
			goto Never;
		decision(fn, b, &blk, &n, &way, &m, &plus);
		for (k=0; k<n; k++)
			blk[k]->visit = 1;
		if (n < 2)
			goto Never;
		if (!key.place) {
			key.place = alloc(fn->ntmp * sizeof key.place[0]);
			key.ntmp = fn->ntmp;
			key.w = vnew(0, sizeof key.w[0], PHeap);
		}
		if (sametargets(&key, t.x, way, m, plus)) {
			any = 1;
			fewer(fn, blk, n);
			if (b->jmp.type != Jjnz)
				continue;
			decision(fn, b, &blk, &n, &way, &m, &plus);
		}
		if (table(fn, b, t.x, blk, n, way, m, plus)) {
			any = 1;
			continue;
		}
	Never:
		if (b->jmp.type == Jjnz && b->s1 != b->s2)
			for (a=0; a<2; a++)
				if (isnever(a ? b->s2 : b->s1)) {
					nocase(b, a ? b->s1 : b->s2, fn);
					any = 1;
					break;
				}
	}
	if (key.place)
		vfree(key.w);
	vfree(blk);
	vfree(way);
	return any;
}


static int
seldom(Blk *b)
{
	return b->jmp.type == Jhlt || b->cold || b->weight == 0;
}

/* puts the comparison r, from block home, before the jump of b, where isel can
 * fuse the two; in home cmplast() does */
static void
tojump(Fn *fn, Blk *home, Blk *b, Ref r)
{
	Ins *i;
	int x;

	i = fn->tmp[r.val].def;
	if (b != home && fn->tmp[r.val].bid == home->id
	&& iscmp(i->op, &x, &x)) {
		addins(&b->ins, &b->nins, i);
		*i = (Ins){.op = Onop};
	}
}

/* Gives the phis the pieces of the blocks that splitjumps() split: a piece
 * follows its block and has its id, and each one that jumps to the phi takes
 * the argument of the whole block. Reads each argument once, and the pieces of
 * its block. */
static void
splitphis(Fn *fn, char *split)
{
	Blk *s, *b, *q;
	Phi *p;
	Ref r;
	uint a, n;
	int first;

	for (s=fn->start; s; s=s->link)
		for (p=s->phi; p; p=p->link)
			for (a=0, n=p->narg; a<n; a++) {
				b = p->blk[a];
				if (!split[b->id])
					continue;
				r = p->arg[a];
				first = 1;
				for (q=b; q && q->id==b->id; q=q->link) {
					if (q->s1 != s && q->s2 != s)
						continue;
					if (first)
						p->blk[a] = q;
					else
						addphiarg(p, q, r);
					first = 0;
				}
			}
}

/* A jump to a block that seldom runs, or never, for one of several reasons is
 * a jump for each. A bounds check has two of them, "starts behind the end, or
 * has no room there", which `a | b` makes values of, joins and tests, where
 * the machine compares and jumps, and a jump that is not taken costs next to
 * nothing. Two jumps that are hard to predict would cost more, so all others
 * keep their joined test. LLVM splits such a jump as well. Linear: a split is
 * O(1), and splitphis() then goes over the phis once for all of them.
 *
 * requires rpo and use, and breaks them if it returns 1 */
static int
splitjumps(Fn *fn)
{
	Blk *b, *c, *to, *home;
	Ins *i;
	Ref r[2];
	uint n;
	char *flag; /* 0 or 1, and nothing but one flag or jump reads it */
	char *split; /* by a block's id: is it in pieces? */
	int x, any;

	flag = emalloc(fn->ntmp);
	for (n=0; n<fn->nblk; n++)
		for (b=fn->rpo[n], i=b->ins; i<&b->ins[b->nins]; i++)
			if (rtype(i->to) == RTmp && fn->tmp[i->to.val].nuse == 1)
				flag[i->to.val] = iscmp(i->op, &x, &x)
					|| ((i->op == Oand || i->op == Oor)
					&& rtype(i->arg[0]) == RTmp
					&& rtype(i->arg[1]) == RTmp
					&& flag[i->arg[0].val]
					&& flag[i->arg[1].val]);
	split = emalloc(fn->nblk);
	any = 0;
	home = fn->start;
	for (b=fn->start; b; b=b->link) {
		if (b->id != home->id)
			home = b;
		while (b->jmp.type == Jjnz && b->s1 != b->s2
		&& rtype(b->jmp.arg) == RTmp && flag[b->jmp.arg.val]) {
			i = fn->tmp[b->jmp.arg.val].def;
			if (i->op != Oand && i->op != Oor)
				break;
			to = i->op == Oor ? b->s1 : b->s2;
			if (!seldom(to))
				break;
			r[0] = i->arg[0];
			r[1] = i->arg[1];
			*i = (Ins){.op = Onop};
			c = newblk();
			c->name = b->name;
			c->id = home->id; /* until fillcfg() */
			c->loop = b->loop;
			c->cold = b->cold;
			c->weight = b->weight;
			c->jmp = b->jmp;
			c->jmp.arg = r[1];
			c->s1 = b->s1;
			c->s2 = b->s2;
			c->link = b->link;
			b->link = c;
			fn->nblk++;
			split[home->id] = 1;
			b->jmp.arg = r[0];
			if (to == b->s1)
				b->s2 = c;
			else
				b->s1 = c;
			tojump(fn, home, b, r[0]);
			tojump(fn, home, c, r[1]);
			any = 1;
		}
	}
	if (any)
		splitphis(fn, split);
	free(split);
	free(flag);
	return any;
}

/* Whether an unsigned value is below 2^k says whether any of its bits from k on is
 * set.  arm64 has a test with such a mask (`tst`), which takes no register, and a
 * comparison with 2^k only up to 2^23.  O(I) */
static void
highbits(Fn *fn)
{
	Blk *b;
	Con *con;
	Ins *i, *ni, t;
	uint64_t v;
	uint n, nins;
	int k, c, any;

	ni = vnew(0, sizeof ni[0], PHeap);
	for (b=fn->start; b; b=b->link) {
		nins = 0;
		any = 0;
		for (i=b->ins; i<&b->ins[b->nins]; addins(&ni, &nins, i++)) {
			if (!iscmp(i->op, &k, &c) || KBASE(k) != 0)
				continue;
			n = rtype(i->arg[1]) == RCon;
			if (rtype(i->arg[n]) != RCon || rtype(i->arg[1-n]) != RTmp)
				continue;
			if (!n)
				c = cmpop(c);
			con = &fn->con[i->arg[n].val];
			if ((c != Ciult && c != Ciuge) || con->type != CBits)
				continue;
			v = k == Kw ? (uint32_t)con->bits.i : (uint64_t)con->bits.i;
			if (v < 1 << 24 || (v & (v-1)))
				continue;
			v = -v;
			t = (Ins){.op = Oand, .cls = k, .to = newtmp("high", k, fn)};
			t.arg[0] = i->arg[1-n];
			t.arg[1] = getcon(k == Kw ? (int32_t)v : (int64_t)v, fn);
			addins(&ni, &nins, &t);
			i->op = (k == Kw ? Ocmpw : Ocmpl) + (c == Ciult ? Cieq : Cine);
			i->arg[0] = t.to;
			i->arg[1] = CON_Z;
			any = 1;
		}
		if (any)
			idup(b, ni, nins);
	}
	vfree(ni);
}

static int cmplast(Fn *);

/* returns 0 if fn and its uses are as they were */
int
hdopt(Fn *fn)
{
	if (T.gpr0 != 1)
		return 0;
	if (switches(fn)) {
		fillcfg(fn);
		filluse(fn);
	}
	if (splitjumps(fn)) {
		fillcfg(fn);
		filluse(fn);
	}
	bitops(fn);
	zext(fn);
	heap(fn);
	if (T.arm64)
		highbits(fn);
	filluse(fn);
	return cmplast(fn);
}

/* a compare, or other operation that leaves flags, whose only use is the
 * block's jump goes last, so that
 * isel can fuse the two */
static int
cmplast(Fn *fn)
{
	Blk *b;
	Ins *i, *e, t;
	int x, moved;

	moved = 0;
	for (b=fn->start; b; b=b->link) {
		if (b->jmp.type != Jjnz || rtype(b->jmp.arg) != RTmp)
			continue;
		if (fn->tmp[b->jmp.arg.val].nuse != 1)
			continue;
		e = &b->ins[b->nins];
		for (i=b->ins; i<e-1; i++)
			if (req(i->to, b->jmp.arg) && (iscmp(i->op, &x, &x)
			|| (KBASE(i->cls) == 0 && (i->op == Oand || i->op == Oor
			 || i->op == Oxor || i->op == Oadd || i->op == Osub)))) {
				t = *i;
				memmove(i, i+1, (e-i-1) * sizeof *i);
				e[-1] = t;
				moved = 1;
				break;
			}
	}
	return moved;
}

/* Block order.
 *
 * A block is followed by the successor it reaches most often, if all ways
 * into that one from above are placed already, or else by the next block in
 * reverse postorder. A loop that starts with a test and ends in a jump to it
 * has the test moved to its end, which saves the jump in each iteration, and
 * the block after the loop follows the test. When the loop has other ways
 * out it stays as it is: it may end before it gets back to the test, and the
 * jump into the loop would come on top. What traps goes last. These are
 * the rules of LLVM's block placement, with the loop depth as the only
 * estimate of frequency. Linear in the size of the function times the depth
 * of its loops.
 */
enum { Placed = 1, Test = 2, Back = 4, Cold = 8, Head = 16,
	Joins = 32 };

/* does the loop from h to block n end only at h? */
static int
oneexit(Fn *fn, Blk *h, uint n, char *st)
{
	Blk *b;
	uint k;

	for (; n>h->id; n--) {
		b = fn->rpo[n];
		if (b->loop < h->loop)
			continue;
		if (b->s1 && b->s1->loop < h->loop && !(st[b->s1->id] & Cold))
			return 0;
		if (b->s2 && b->s2->loop < h->loop && !(st[b->s2->id] & Cold))
			return 0;
		if (!b->s1 && !(st[n] & Cold))
			return 0;
		for (k=0; k<b->njtbl; k++)
			if (b->jtbl[k]->loop < h->loop
			&& !(st[b->jtbl[k]->id] & Cold))
				return 0;
	}
	return 1;
}

/* can s follow b? */
static int
follows(Blk *b, Blk *s, char *st, int out)
{
	uint p;

	if (!s || st[s->id] & (Placed | Test | Cold))
		return 0;
	if (s->loop < b->loop && !out)
		return 0;
	for (p=0; p<s->npred; p++)
		if (s->pred[p]->id < s->id && !(st[s->pred[p]->id] & Placed))
			return 0;
	return 1;
}

static void
eachref(Fn *fn, Blk *b, void f(Ref, char *, int, Fn *), char *is, int v)
{
	Ins *i;

	for (i=b->ins; i<&b->ins[b->nins]; i++) {
		f(i->arg[0], is, v, fn);
		f(i->arg[1], is, v, fn);
	}
	f(b->jmp.arg, is, v, fn);
}

static void
markref(Ref r, char *is, int v, Fn *fn)
{
	Mem *m;

	if (rtype(r) == RMem) {
		m = &fn->mem[r.val];
		markref(m->base, is, v, fn);
		markref(m->index, is, v, fn);
	} else if (rtype(r) == RTmp && r.val >= Tmp0)
		is[r.val] |= v;
}

/* how often b goes on to s, and not to o */
static float
edgefreq(float *run, Blk *b, Blk *s, Blk *o)
{
	float w;

	w = run[b->id];
	if (o && o != s) {
		if (s->npred == 1)
			w = run[s->id];
		else if (o->npred == 1)
			w -= run[o->id];
		else if (run[s->id] + run[o->id] > 0)
			w *= run[s->id] / (run[s->id] + run[o->id]);
	}
	return w < 0 ? 0 : w > run[b->id] ? run[b->id] : w;
}

static int
calls(Blk *b)
{
	Ins *i;

	if (b->jmp.type != Jhlt)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Ocall)
				return 1;
	return 0;
}

/* blocks that share a table go to the same blocks */
static void
goesto(Blk *b, Blk *from, Blk *to)
{
	uint k;

	if (b->s1 == from)
		b->s1 = to;
	if (b->s2 == from)
		b->s2 = to;
	for (k=0; k<b->njtbl; k++)
		if (b->jtbl[k] == from)
			b->jtbl[k] = to;
}

static void
tocopies(Blk *b, Blk **copy)
{
	uint k;

	if (b->s1 && copy[b->s1->id])
		b->s1 = copy[b->s1->id];
	if (b->s2 && copy[b->s2->id])
		b->s2 = copy[b->s2->id];
	for (k=0; k<b->njtbl; k++)
		if (copy[b->jtbl[k]->id])
			b->jtbl[k] = copy[b->jtbl[k]->id];
}

/* marks v for what b leads to, and what that leads to, but not through or to
 * a block with mark no */
static void
spread(Blk *b, char *st, int v, int no, Blk **stk)
{
	Blk *t;
	uint k, n;

	n = 0;
	for (;;) {
		for (k=0; k<2+b->njtbl; k++) {
			t = k == 0 ? b->s1 : k == 1 ? b->s2 : b->jtbl[k-2];
			if (!t || st[t->id] & (v | no))
				continue;
			st[t->id] |= v;
			stk[n++] = t;
		}
		if (n == 0)
			break;
		b = stk[--n];
	}
}

static void
addphiarg(Phi *p, Blk *b, Ref r)
{
	vgrow(&p->arg, p->narg+1);
	vgrow(&p->blk, p->narg+1);
	p->arg[p->narg] = r;
	p->blk[p->narg++] = b;
}

/* Gives a function two versions of the blocks that it reaches both with and
 * without a call, when many of its runs end without one.  A value that lives
 * across a call is in a register that the function saves, or on the stack,
 * and to save registers and to make a frame is wasted on a run that calls
 * nothing.  So those runs have blocks of their own, and on the way to a call
 * the values go to copies, which the blocks behind it use.
 *
 * It is "shrink-wrapping" (Chow, "Minimizing Register Usage Penalty at
 * Procedure Calls", 1988) for paths that come together again.  Only for a
 * function with weights, as the copies cost space.
 *
 * requires rpo, pred, use, breaks them */
void
splitpaths(Fn *fn)
{
	enum { Call = 1, Free = 2, After = 4 };
	enum { Rounds = 8, MaxCopy = 300, MaxMoves = 1000 };
	Blk *b, *c, *s, *t, **stk, **copy;
	Phi *p, *q, **pq;
	Ins *i;
	Tmp *v;
	char *st, *is;
	float *run, *part, in, w, e;
	uint n, k, m, a, size, nblk, *above;
	int x, ntmp, *of, *next;

	nblk = fn->nblk;
	if (fn->leaf || fn->vararg || fn->dynalloc || T.windows
	|| fn->start->weight <= 0 || calls(fn->start))
		return;
	st = alloc(nblk);
	stk = alloc(nblk * sizeof stk[0]);
	run = alloc(nblk * sizeof run[0]);
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		run[n] = b->weight < 0 ? 0 : b->weight;
		if (calls(b))
			st[n] |= Call;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (isalloc(i->op))
				return;
	}
	st[0] |= Free;
	spread(fn->start, st, Free, Call, stk);
	for (n=0; n<nblk; n++)
		if (st[n] & Call && !(st[n] & After)) {
			st[n] |= After;
			spread(fn->rpo[n], st, After, 0, stk);
		}
	/* what part of a block's runs come without a call before */
	part = alloc(nblk * sizeof part[0]);
	size = 0;
	for (n=0; n<nblk; n++) {
		part[n] = st[n] == Free;
		if (st[n] == (Free | After))
			size += fn->rpo[n]->nins + 1;
	}
	if (size > MaxCopy)
		return;
	for (m=0; m<Rounds; m++)
		for (n=1; n<nblk; n++) {
			if (st[n] != (Free | After))
				continue;
			b = fn->rpo[n];
			in = w = 0;
			for (a=0; a<b->npred; a++) {
				s = b->pred[a];
				e = s->njtbl ? run[s->id] / s->njtbl
					: edgefreq(run, s, b, s->s1 == b ? s->s2 : s->s1);
				in += e;
				w += e * part[s->id];
			}
			part[n] = in > 0 ? w / in : 0;
		}
	w = 0;
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		if (st[n] & Free && !b->s1)
			w += run[n] * part[n];
	}
	if (w < run[0] / 4)
		return;

	/* the values from before a call that are used behind it */
	filldom(fn);
	ntmp = fn->ntmp;
	is = alloc(ntmp);
	for (n=0; n<nblk; n++)
		if (st[n] & After) {
			b = fn->rpo[n];
			eachref(fn, b, markref, is, 1);
			for (p=b->phi; p; p=p->link)
				for (a=0; a<p->narg; a++)
					markref(p->arg[a], is, 1, fn);
		}

	/* those of each block, and the nearest block above it with some */
	of = alloc(nblk * sizeof of[0]);
	next = alloc(ntmp * sizeof next[0]);
	above = alloc(nblk * sizeof above[0]);
	for (x=ntmp; x-->Tmp0;) {
		v = &fn->tmp[x];
		if (is[x] && v->ndef == 1 && st[v->bid] & Free) {
			next[x] = of[v->bid];
			of[v->bid] = x;
		}
	}
	for (n=1; n<nblk; n++) {
		k = fn->rpo[n]->idom->id;
		above[n] = of[k] ? k : above[k];
	}
	m = 0;
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		a = (b->s1 && st[b->s1->id] & Call)
			+ (b->s2 && st[b->s2->id] & Call);
		for (k=0; k<b->njtbl; k++)
			a += (st[b->jtbl[k]->id] & Call) != 0;
		if (!(st[n] & Free) || !a)
			continue;
		for (k=n;; k=above[k]) {
			for (x=of[k]; x; x=next[x])
				if ((m += a) > MaxMoves)
					return;
			if (k == 0)
				break;
		}
	}

	copy = alloc(nblk * sizeof copy[0]);
	for (n=0; n<nblk; n++)
		if (st[n] == (Free | After)) {
			b = fn->rpo[n];
			c = newblk();
			copy[n] = c;
			c->name = b->name;
			c->loop = b->loop;
			c->cold = b->cold;
			c->weight = run[n] * (1 - part[n]);
			b->weight = run[n] * part[n];
			c->jmp = b->jmp;
			c->s1 = b->s1;
			c->s2 = b->s2;
			c->njtbl = b->njtbl;
			if (b->njtbl) {
				c->jtbl = vnew(b->njtbl, sizeof c->jtbl[0], PFn);
				memcpy(c->jtbl, b->jtbl, b->njtbl * sizeof c->jtbl[0]);
			}
			idup(c, b->ins, b->nins);
			c->link = b->link;
			b->link = c;
		}
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		if (!(st[n] & Free))
			tocopies(b, copy);
	}
	for (n=0; n<nblk; n++) {
		c = copy[n];
		if (!c)
			continue;
		tocopies(c, copy);
		pq = &c->phi;
		for (p=fn->rpo[n]->phi; p; p=p->link) {
			q = alloc(sizeof *q);
			q->to = p->to;
			q->cls = p->cls;
			q->arg = vnew(0, sizeof q->arg[0], PFn);
			q->blk = vnew(0, sizeof q->blk[0], PFn);
			for (a=0; a<p->narg; a++) {
				s = p->blk[a];
				if (copy[s->id])
					addphiarg(q, copy[s->id], p->arg[a]);
				else if (!(st[s->id] & Free))
					addphiarg(q, s, p->arg[a]);
			}
			*pq = q;
			pq = &q->link;
			for (a=0; a<p->narg;)
				if (st[p->blk[a]->id] & Free)
					a++;
				else {
					p->arg[a] = p->arg[--p->narg];
					p->blk[a] = p->blk[p->narg];
				}
		}
	}
	for (n=0; n<nblk; n++) {
		c = fn->rpo[n];
		if (!(st[n] & Free))
			for (p=c->phi; p; p=p->link)
				for (a=p->narg; a-->0;)
					if (copy[p->blk[a]->id])
						addphiarg(p, copy[p->blk[a]->id], p->arg[a]);
		if (!(st[n] & Call))
			continue;
		for (k=0; k<c->npred; k++) {
			b = c->pred[k];
			if (!(st[b->id] & Free) || (k > 0 && c->pred[k-1] == b))
				continue;
			t = newblk();
			t->name = c->name;
			t->loop = b->loop;
			t->jmp.type = Jjmp;
			t->s1 = c;
			t->weight = part[b->id] * (b->njtbl ? run[b->id] / b->njtbl
				: edgefreq(run, b, c, b->s1 == c ? b->s2 : b->s1));
			t->link = b->link;
			b->link = t;
			goesto(b, c, t);
			for (p=c->phi; p; p=p->link)
				for (a=0; a<p->narg; a++)
					if (p->blk[a] == b)
						p->blk[a] = t;
			for (a=b->id;; a=above[a]) {
				for (x=of[a]; x; x=next[x])
					addins(&t->ins, &t->nins, &(Ins){
						.op = Ocopy, .cls = fn->tmp[x].cls,
						.imm = ApartCopy, .to = TMP(x),
						.arg = {TMP(x)}});
				if (a == 0)
					break;
			}
		}
	}
	fillcfg(fn);
	filluse(fn);
	redefine(fn);
	fn->split = 1;
	/* what is not used behind that call after all */
	filluse(fn);
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Ocopy && i->imm == ApartCopy
			&& fn->tmp[i->to.val].nuse == 0)
				*i = (Ins){.op = Onop};
}

/* Is x below 2^63 by how it is made? */
static int
belowsign(Ref x, Fn *fn)
{
	Con *c;
	Ins *i;
	int k;

	if (rtype(x) != RTmp || !(i = fn->tmp[x.val].def))
		return 0;
	if (i->op == Oextuw || i->op == Oextub || i->op == Oextuh)
		return 1;
	for (k=0; k<2; k++)
		if (rtype(i->arg[k]) == RCon) {
			c = &fn->con[i->arg[k].val];
			if (c->type == CBits)
			if ((i->op == Oand && c->bits.i >= 0)
			|| (i->op == Oshr && k == 1 && (c->bits.i & 63)))
				return 1;
		}
	return 0;
}

/* x86-64 converts a signed l alone. An unsigned one below 2^63 is the same, and
 * nearly all are: a branch takes the others to where half of the number, its last
 * bit kept for the rounding, is converted and doubled. LLVM and GCC do the same
 * where the branch is not worth a vector's lane. Linear: each block is split at
 * its conversions in one pass, and the phis after it are changed once. */
void
unsignedfp(Fn *fn)
{
	Blk *b, *home, *big, *fit, *rest, *s;
	Ref neg, one, half, odd, d0, d1, d2;
	Ins *i, *end, *from;
	uint k, a, n;
	Phi *p;

	n = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oultof) {
				if (belowsign(i->arg[0], fn))
					i->op = Osltof;
				else
					n++;
			}
	if (!n)
		return;
	for (b=fn->start; b; b=rest->link) {
		home = rest = b;
		from = b->ins;
		end = &b->ins[b->nins];
		for (i=from; i<end; i++) {
			if (i->op != Oultof)
				continue;
			b = rest;
			rest = jumpblk(b, 0, fn);
			rest->loop = b->loop;
			rest->cold = b->cold;
			rest->weight = b->weight;
			rest->jmp = b->jmp;
			rest->s1 = b->s1;
			rest->s2 = b->s2;
			rest->jtbl = b->jtbl;
			rest->njtbl = b->njtbl;
			b->jtbl = 0;
			b->njtbl = 0;
			big = jumpblk(b, rest, fn);
			fit = jumpblk(b, rest, fn);
			big->loop = fit->loop = b->loop;
			fit->cold = b->cold;
			fit->weight = b->weight;
			big->cold = 1;
			big->weight = 0;
			neg = newtmp("utof", Kw, fn);
			one = newtmp("utof", Kl, fn);
			half = newtmp("utof", Kl, fn);
			odd = newtmp("utof", Kl, fn);
			d0 = newtmp("utof", i->cls, fn);
			d1 = newtmp("utof", i->cls, fn);
			d2 = newtmp("utof", i->cls, fn);
			addins(&fit->ins, &fit->nins, &(Ins){
				.op = Osltof, .cls = i->cls, .to = d0, .arg = {i->arg[0]}});
			addins(&big->ins, &big->nins, &(Ins){
				.op = Oand, .cls = Kl, .to = one,
				.arg = {i->arg[0], getcon(1, fn)}});
			addins(&big->ins, &big->nins, &(Ins){
				.op = Oshr, .cls = Kl, .to = half,
				.arg = {i->arg[0], getcon(1, fn)}});
			addins(&big->ins, &big->nins, &(Ins){
				.op = Oor, .cls = Kl, .to = odd, .arg = {half, one}});
			addins(&big->ins, &big->nins, &(Ins){
				.op = Osltof, .cls = i->cls, .to = d1, .arg = {odd}});
			addins(&big->ins, &big->nins, &(Ins){
				.op = Oadd, .cls = i->cls, .to = d2, .arg = {d1, d1}});
			p = alloc(sizeof *p);
			p->to = i->to;
			p->cls = i->cls;
			p->arg = vnew(0, sizeof p->arg[0], PFn);
			p->blk = vnew(0, sizeof p->blk[0], PFn);
			addphiarg(p, fit, d0);
			addphiarg(p, big, d2);
			rest->phi = p;
			/* what is before it stays, or goes to the last piece */
			n = i - from;
			b->ins = vnew(n + 1, sizeof b->ins[0], PFn);
			memcpy(b->ins, from, n * sizeof from[0]);
			b->ins[n] = (Ins){
				.op = Ocsltl, .cls = Kw, .to = neg,
				.arg = {i->arg[0], getcon(0, fn)}};
			b->nins = n + 1;
			b->jmp.type = Jjnz;
			b->jmp.arg = neg;
			b->s1 = big;
			b->s2 = fit;
			from = i + 1;
		}
		if (rest == home)
			continue;
		n = end - from;
		rest->ins = vnew(n, sizeof rest->ins[0], PFn);
		memcpy(rest->ins, from, n * sizeof from[0]);
		rest->nins = n;
		for (k=0; k<rest->njtbl+2; k++) {
			s = k == 0 ? rest->s1 : k == 1 ? rest->s2 : rest->jtbl[k-2];
			if (s)
				for (p=s->phi; p; p=p->link)
					for (a=0; a<p->narg; a++)
						if (p->blk[a] == home)
							p->blk[a] = rest;
		}
	}
	fillcfg(fn);
	filluse(fn);
}

/* the nearest block that dominates two; an id is above those of the
 * dominators */
static Blk *
above(Blk *a, Blk *b)
{
	if (!a)
		return b;
	while (a != b)
		if (a->id > b->id)
			a = a->idom;
		else
			b = b->idom;
	return a;
}

/* Marks what s reaches in st, which has a char for each block: Below if s
 * dominates it, or else Aside. Returns 0 if s reaches itself. */
enum { Below = 8, Aside = 16 };

static int
reach(Fn *fn, Blk *s, char *st, Blk **stk)
{
	Blk *b, *t;
	uint n, k, nstk;

	for (n=0; n<fn->nblk; n++)
		st[n] &= ~(Below | Aside);
	nstk = 0;
	stk[nstk++] = s;
	while (nstk) {
		b = stk[--nstk];
		for (k=0; k<2+b->njtbl; k++) {
			t = k == 0 ? b->s1 : k == 1 ? b->s2 : b->jtbl[k-2];
			if (t == s)
				return 0;
			if (!t || st[t->id] & (Below | Aside))
				continue;
			st[t->id] |= dom(s, t) ? Below : Aside;
			stk[nstk++] = t;
		}
	}
	return 1;
}

static void
sunkref(Ref *r, int *sunk, char *is, Fn *fn)
{
	Mem *m;

	if (rtype(*r) == RMem) {
		m = &fn->mem[r->val];
		sunkref(&m->base, sunk, is, fn);
		sunkref(&m->index, sunk, is, fn);
	} else if (rtype(*r) == RTmp && r->val >= Tmp0 && is[r->val])
		*r = TMP(sunk[r->val]);
}

/* A value that lives across a call is in a register that the function saves,
 * or on the stack, from its definition on. On a path that ends before any
 * call that is wasted. So the block that all the calls come after copies the
 * values that it and the blocks below use, for the calls to find them in the
 * copies; those that die before it stay where they came. */
void
sinkvalues(Fn *fn)
{
	enum { Own = 1, Out = 2, Used = 4 };
	Blk *b, *s, **stk;
	Phi *p;
	Ins *i, *ni;
	char *st, *is;
	int *sunk, t, ntmp, nsunk;
	uint n, a;

	if (fn->leaf || fn->vararg || fn->dynalloc || T.windows || fn->split)
		return;
	for (i=fn->start->ins; i<&fn->start->ins[fn->start->nins]; i++)
		if (i->op == Ocall && fn->start->jmp.type != Jhlt)
			return;
	filldom(fn);
	s = 0;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		if (b->jmp.type == Jhlt)
			continue;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Ocall) {
				s = above(s, b);
				break;
			}
	}
	if (!s)
		return;
	st = alloc(fn->nblk);
	stk = alloc(fn->nblk * sizeof stk[0]);
	while (s != fn->start && !reach(fn, s, st, stk))
		s = s->idom;
	if (s == fn->start)
		return;

	st[s->id] |= Below;
	ntmp = fn->ntmp;
	is = alloc(ntmp);
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		if (st[n] & Below) {
			eachref(fn, b, markref, is, Used);
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (rtype(i->to) == RTmp && i->to.val >= Tmp0)
					is[i->to.val] |= Own;
		} else if (st[n] & Aside)
			eachref(fn, b, markref, is, Out);
		for (p=b->phi; p; p=p->link) {
			if (st[n] & Below)
				is[p->to.val] |= Own;
			for (a=0; a<p->narg; a++)
				if (st[p->blk[a]->id] & Below)
					markref(p->arg[a], is, Used, fn);
				else if (st[p->blk[a]->id] & Aside)
					markref(p->arg[a], is, Out, fn);
		}
	}
	sunk = alloc(ntmp * sizeof sunk[0]);
	nsunk = 0;
	for (t=Tmp0; t<ntmp; t++)
		if (is[t] == Used && fn->tmp[t].slot == -1) {
			sunk[t] = newtmp("sink", fn->tmp[t].cls, fn).val;
			fn->tmp[sunk[t]].wide = fn->tmp[t].wide;
			nsunk++;
		} else
			is[t] = 0;
	if (!nsunk)
		return;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		if (st[n] & Below) {
			for (i=b->ins; i<&b->ins[b->nins]; i++) {
				sunkref(&i->arg[0], sunk, is, fn);
				sunkref(&i->arg[1], sunk, is, fn);
			}
			sunkref(&b->jmp.arg, sunk, is, fn);
		}
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++)
				if (st[p->blk[a]->id] & Below)
					sunkref(&p->arg[a], sunk, is, fn);
	}
	ni = vnew(s->nins + nsunk, sizeof ni[0], PFn);
	i = ni;
	for (t=Tmp0; t<ntmp; t++)
		if (is[t])
			*i++ = (Ins){.op = Ocopy, .cls = fn->tmp[t].cls,
				.imm = ApartCopy,
				.to = TMP(sunk[t]), .arg = {TMP(t)}};
	icpy(i, s->ins, s->nins);
	s->ins = ni;
	s->nins += nsunk;
}

/* The call that ends b, if the IL asks that it leaves the function (Tail in
 * its imm) and b returns its results as they are; else 0.  The target's
 * lowering of calls makes a jump of it, and of b's end a Jtail, where the
 * arguments that go on the stack have room in the place of the function's
 * own: a sibling call, as in LLVM. */
Ins *
tailcall(Blk *b)
{
	Ins *c, *e, *p, *q;

	e = &b->ins[b->nins];
	c = lastcall(b);
	if (!c || !(c->imm & TailCall))
		return 0;
	if (b->jmp.type == Jret0) {
		if (!req(c->to, R))
			return 0;
	} else if (!INRANGE(b->jmp.type, Jretw, Jretw + Kv)
	|| b->jmp.type != Jretw + c->cls || !req(b->jmp.arg, c->to))
		return 0;
	/* the other results, in the order of both */
	p = q = c + 1;
	for (;;) {
		for (; p<e && p->op != Oresult; p++)
			if (p->op != Onop && p->op != Odbgloc && p->op != Oretval)
				return 0;
		for (; q<e && q->op != Oretval; q++)
			;
		if (p == e || q == e)
			return p == e && q == e ? c : 0;
		if (p->cls != q->cls || !req(p->to, q->arg[0]))
			return 0;
		p++;
		q++;
	}
}

/* the last call of b, or 0 */
Ins *
lastcall(Blk *b)
{
	Ins *i;

	for (i=&b->ins[b->nins]; i>b->ins;)
		if ((--i)->op == Ocall)
			return i;
	return 0;
}

/* whether fn has memory in its frame, which a call may have the address of */
int
hasalloc(Fn *fn)
{
	Blk *b;
	Ins *i;

	if (fn->vararg)
		return 1;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (isalloc(i->op) || i->op == Osalloc)
				return 1;
	return 0;
}

/* Lets the function have values in %rbp, if its stack pointer stays where it
 * is once the frame is made: its slots are at a distance from that then.
 * selcall() puts arguments at the end of the frame. */
void
freefp(Fn *fn)
{
	Blk *b;
	Ins *i;

	fn->nofp = !fn->vararg && !fn->dynalloc && !T.apple;
	for (b=fn->start; b && fn->nofp; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (isalloc(i->op) && (b != fn->start
			|| rtype(i->arg[0]) != RCon))
				fn->nofp = 0;
	T.rglob = BIT(RSP) | BIT(R15) | (fn->nofp ? 0 : BIT(RBP));
	T.nrglob = 3 - fn->nofp;
}

/* does the block use registers that the function saves, its slots or the
 * frame's registers? */
static int
framerefs(Fn *fn, Blk *b)
{
	Ins *i;
	Mem *m;
	Ref r[6];
	int n, k;
	bits saved;

	saved = T.rglob;
	if (T.hreg)
		saved &= ~BIT(T.hreg);
	if (T.arm64)
		saved = (saved & ~BIT(T.gpr0 + 17)) | BIT(T.gpr0 + 30); /* excl IP1, incl LR */
	for (n=0; n<T.nclr; n++)
		saved |= BIT(T.rclob[n]);
	for (i=b->ins; i<=&b->ins[b->nins]; i++) {
		if (i == &b->ins[b->nins]) {
			r[0] = b->jmp.arg;
			n = 1;
		} else {
			if (i->op == Osalloc)
				return 1;
			r[0] = i->to;
			r[1] = i->arg[0];
			r[2] = i->arg[1];
			n = 3;
		}
		for (k=0; k<n; k++) {
			if (rtype(r[k]) == RMem) {
				m = &fn->mem[r[k].val];
				r[k] = m->base;
				if (!req(m->index, R) && n < 6)
					r[n++] = m->index;
			}
			if ((rtype(r[k]) == RSlot && !isfield(r[k]))
			|| (isreg(r[k]) && saved & BIT(r[k].val)))
				return 1;
		}
	}
	return 0;
}

/* Often a function ends early, before it calls another one.  So the frame is
 * made only on the way to the blocks that need it, and all blocks behind
 * those have it: no path makes it twice.  A path to a trap doesn't count, as
 * its call can have a frame of its own. */
static void
lateframe(Fn *fn)
{
	enum { Need = 1, Trap = 2, Short = 4, Framed = 8, MaxShort = 4 };
	Blk *b, *c, *p, **stk;
	Ins *i, *tail;
	char *st;
	float *run;
	uint n, m, nblk, in, call;

	fn->late = 0;
	if (fn->leaf || fn->vararg || fn->dynalloc || T.windows)
		return;
	if (framerefs(fn, fn->start) || fn->start->npred)
		return;
	nblk = fn->nblk;
	st = alloc(nblk);
	stk = alloc(nblk * sizeof stk[0]);
	run = alloc(nblk * sizeof run[0]);
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		run[n] = b->weight < 0 ? 0 : b->weight;
		call = 0;
		tail = b->jmp.type == Jtail ? lastcall(b) : 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			call |= i->op == Ocall && i != tail;
		if (framerefs(fn, b) || (call && b->jmp.type != Jhlt))
			st[n] = Need;
		else if (call)
			st[n] = Trap;
		else if (b->jmp.type == Jret0 && b->nins <= MaxShort)
			st[n] = Short;
	}
	for (n=0; n<nblk; n++)
		if (st[n] & Need && !(st[n] & Framed)) {
			st[n] |= Framed;
			spread(fn->rpo[n], st, Framed, 0, stk);
		}
	/* the blocks that share a table, and so where they go to */
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		if (!b->jtbl_owner || !((st[n] ^ st[b->jtbl_owner->id]) & Framed))
			continue;
		if (st[n] & Framed)
			b = b->jtbl_owner;
		st[b->id] |= Framed;
		spread(b, st, Framed, 0, stk);
		n = -1;
	}
	if (st[0] & Framed)
		return;
	fn->late = 1;
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
		b->frame = st[n] & Framed ? FrOwn : st[n] & Trap ? FrTrap : FrNone;
		if (!(st[n] & Framed))
			continue;
		in = 0;
		for (m=0; m<b->npred; m++)
			in += st[b->pred[m]->id] & Framed ? 1 : 0;
		if (in == b->npred)
			continue;
		if (in == 0) {
			b->frame = FrMake;
			continue;
		}
		/* A short end that both kinds of paths come to is there
		 * twice; another block is entered by one that makes the
		 * frame. */
		c = newblk();
		c->name = b->name;
		c->loop = b->loop;
		c->freq = b->freq;
		c->weight = b->weight < 0 ? -1 : 0;
		c->cold = b->cold;
		if (st[n] & Short) {
			c->jmp = b->jmp;
			idup(c, b->ins, b->nins);
			c->frame = FrNone;
		} else {
			c->jmp.type = Jjmp;
			c->s1 = b;
			c->frame = FrMake;
		}
		c->link = b->link;
		b->link = c;
		for (m=0; m<b->npred; m++) {
			p = b->pred[m];
			if (st[p->id] & Framed)
				continue;
			if (b->weight >= 0 && p->njtbl == 0)
				c->weight += edgefreq(run, p, b,
					p->s1 == b ? p->s2 : p->s1);
			goesto(p, b, c);
		}
	}
	fillcfg(fn);
}

typedef struct Edge Edge;
struct Edge {
	float gain;
	uint from, to;
};

/* the most first, and else in the order of the blocks */
static int
edgecmp(const void *a, const void *b)
{
	const Edge *x, *y;

	x = a;
	y = b;
	if (x->gain != y->gain)
		return x->gain < y->gain ? 1 : -1;
	if (x->from != y->from)
		return x->from < y->from ? -1 : 1;
	return x->to < y->to ? -1 : x->to > y->to;
}

/* Lays out the blocks of a function with weights, but for the cold ones.
 * Joins blocks to chains, one after the other where the code goes on most
 * often, the most frequent ways first; then come the chains, those that run
 * most first (Pettis and Hansen, "Profile Guided Code Positioning", 1990,
 * bottom-up).  To save a jump counts for more than to have a branch go on
 * instead of being taken, which puts a loop's test at its end.  Sorts the
 * edges, and is linear apart from that. */
static uint
chains(Fn *fn, Blk **o, char *st)
{
	Blk *b, *s, *t;
	Edge *e, *c;
	float *run, most, w;
	uint *end, *next, n, m, k, ne;

	n = fn->nblk;
	run = alloc(n * sizeof run[0]);
	end = alloc(n * sizeof end[0]); /* of a chain, at both its ends */
	next = alloc(n * sizeof next[0]);
	e = alloc(2 * n * sizeof e[0]);
	for (m=0; m<n; m++) {
		b = fn->rpo[m];
		run[m] = b->weight;
		end[m] = m;
		next[m] = n;
		if (b->weight >= 0)
			continue;
		/* made after the weights, on the way from one block to one */
		if (b->npred == 1 && b->s1 && !b->s2) {
			s = b->pred[0];
			t = s->s1 == b ? s->s2 : s->s1;
			w = b->s1->weight;
			run[m] = s->weight;
			if (t && t->weight >= 0 && t->npred == 1)
				run[m] -= t->weight;
			else if (t && t->weight < 0 && t->s1)
				t = t->s1;
			if (t && t->npred > 1 && w + t->weight > 0)
				run[m] *= w / (w + t->weight);
			if (run[m] > w)
				run[m] = w;
		}
		if (run[m] < 0)
			run[m] = 0;
		b->weight = run[m];
	}
	ne = 0;
	for (m=0; m<n; m++) {
		b = fn->rpo[m];
		if (st[m] & Cold || !b->s1)
			continue;
		for (k=0; k<2; k++) {
			s = k ? b->s2 : b->s1;
			t = k ? b->s1 : b->s2;
			if (!s || s->id == 0 || s == b || st[s->id] & Cold)
				continue;
			e[ne++] = (Edge){edgefreq(run, b, s, t)
				* (t ? 1 : 1.5f), m, s->id};
		}
	}
	qsort(e, ne, sizeof e[0], edgecmp);
	st[0] |= Head;
	for (m=1; m<n; m++)
		if (!(st[m] & Cold))
			st[m] |= Head;
	for (c=e; c<&e[ne]; c++)
		if (next[c->from] == n && st[c->to] & Head
		&& end[c->from] != c->to) {
			next[c->from] = c->to;
			st[c->to] &= ~Head;
			k = end[c->from];
			m = end[c->to];
			end[k] = m;
			end[m] = k;
		}
	ne = 0;
	for (m=0; m<n; m++)
		if (st[m] & Head) {
			most = 0;
			for (k=m; k<n; k=next[k])
				if (run[k] > most)
					most = run[k];
			e[ne++] = (Edge){m ? most : FLT_MAX, m, 0};
		}
	qsort(e, ne, sizeof e[0], edgecmp);
	m = 0;
	for (c=e; c<&e[ne]; c++)
		for (k=c->from; k<n; k=next[k]) {
			o[m++] = fn->rpo[k];
			st[k] |= Placed;
		}
	return m;
}

/* Ends the function early: of a test's two ways, the one that goes on is the
 * likelier one (the return heuristic of Ball and Larus, "Branch prediction for
 * free", 1993, and GCC's "early return").  An error that `?` hands on ends so. */
static int
ends(Blk *b)
{
	return b->jmp.type == Jret0;
}

/* Instructions that run from b on in the blocks that only its way comes to, if
 * each test goes either way as often */
static float
waylen(Blk *b, float *len)
{
	float l;

	l = b->nins + 1;
	if (b->s1 && b->s1->idom == b && b->s1->npred == 1)
		l += len[b->s1->id] / (b->s2 ? 2 : 1);
	if (b->s2 && b->s2->idom == b && b->s2->npred == 1)
		l += len[b->s2->id] / 2;
	return l;
}

/* Whether b goes on with its first way, where nothing says which is the likelier
 * one.  A taken branch costs the more of a way the shorter that is, and a loop
 * that has its short way at hand is a short loop, as where a byte below 0x80 is
 * a character and another one starts a sequence.  Less than half as long is
 * short.  Else the ways stay in their order, and also where they join below b: the
 * first one then has a jump over the other. */
static int
shorter(Blk *b, float *len, int joins)
{
	Blk *x, *y;

	x = b->s1;
	y = b->s2;
	if (!joins && x->idom == b && y->idom == b
	&& x->npred == 1 && y->npred == 1) {
		if (2 * len[x->id] < len[y->id])
			return 1;
		if (2 * len[y->id] < len[x->id])
			return 0;
	}
	return x->id < y->id;
}

void
hdlayout(Fn *fn)
{
	Blk **o, *b, *h;
	char *st;
	uint n, k, m, next, hot;
	float *len;
	int f1, f2;

	lateframe(fn);
	filldom(fn);
	fillloop(fn);
	o = emalloc(fn->nblk * sizeof o[0]);
	len = emalloc(fn->nblk * sizeof len[0]);
	for (n=fn->nblk; n-->0;)
		len[n] = waylen(fn->rpo[n], len);
	st = emalloc(fn->nblk);
	/* rpo[n]->id == n here */
	for (n=fn->nblk; n-->0;) {
		b = fn->rpo[n];
		if (b->jmp.type == Jhlt || b->cold || b->weight == 0)
			st[n] |= Cold;
		else if (b->s1 && b->s1->id > n && st[b->s1->id] & Cold
		&& (!b->s2 || (b->s2->id > n && st[b->s2->id] & Cold))) {
			st[n] |= Cold;
			for (k=0; k<b->njtbl; k++)
				if (b->jtbl[k]->id <= n
				|| !(st[b->jtbl[k]->id] & Cold))
					st[n] &= ~Cold;
		}
	}
	st[0] &= ~Cold;
	for (n=1; n<fn->nblk; n++) {
		b = fn->rpo[n];
		if (b->npred > 1)
			st[b->idom->id] |= Joins;
	}
	k = 0;
	if (fn->start->weight > 0)
		k = chains(fn, o, st);
	for (n=1; n<fn->nblk && !k; n++) {
		b = fn->rpo[n];
		h = b->s1;
		if (b->jmp.type == Jjmp && h->id <= n && h->id > 0
		&& h->s2 && h != b && !(st[h->id] & (Test | Cold))
		&& (h->s1->loop < h->loop || h->s2->loop < h->loop)
		&& oneexit(fn, h, n, st)) {
			st[h->id] |= Test;
			st[n] |= Back;
		}
	}
	hot = 0;
	for (m=k!=0; m<2; m++) {
		hot = k;
		for (next=0; next<fn->nblk;) {
			if (st[next] & (Placed | Test)
			|| (m == 0 && st[next] & Cold)) {
				next++;
				continue;
			}
			for (b=fn->rpo[next]; b;) {
				o[k++] = b;
				st[b->id] |= Placed;
				if (st[b->id] & Back && st[b->s1->id] & Test) {
					b = b->s1;
					st[b->id] &= ~Test;
					continue;
				}
				while (next < fn->nblk && (st[next] & (Placed | Test)
				|| (m == 0 && st[next] & Cold)))
					next++;
				/* leave the loop when it is all placed */
				n = next == fn->nblk || fn->rpo[next]->loop < b->loop;
				f1 = follows(b, b->s1, st, n);
				f2 = follows(b, b->s2, st, n);
				if (f1 && f2)
					f1 = b->s1->loop > b->s2->loop
						|| (b->s1->loop == b->s2->loop
						 && (ends(b->s1) != ends(b->s2)
						  ? ends(b->s2)
						  : shorter(b, len, st[b->id] & Joins)));
				b = f1 ? b->s1 : f2 ? b->s2 : 0;
			}
		}
	}
	if (k != fn->nblk)
		die("layout");
	for (n=0; n<k; n++) {
		fn->rpo[n] = o[n];
		o[n]->cold = n >= hot;
		o[n]->id = n;
	}
	free(o);
	free(st);
	free(len);
}
