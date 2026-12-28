/* hd's own passes: the pinned heap register, dropping zero extensions
 * of 32-bit values whose register is already clean, and bit operations
 * that x86-64 has an instruction for */
#include "all.h"
#include <ctype.h>

#define HREG ((int)T.gpr0 + 13) /* R15, experiment: amd64 only */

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
droptrunc(Fn *fn, char *cl)
{
	Blk *b;
	Phi *p;
	Ins *i;
	char *need;
	int chg;
	uint a;

	need = emalloc(fn->ntmp);
	do {
		chg = 0;
		for (b=fn->start; b; b=b->link) {
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if ((i->op == Oextuw && i->cls == Kl)
				|| (i->op == Ocopy && need[i->to.val]))
				if (rtype(i->arg[0]) == RTmp && !need[i->arg[0].val])
					need[i->arg[0].val] = chg = 1;
			for (p=b->phi; p; p=p->link)
				if (need[p->to.val])
				for (a=0; a<p->narg; a++)
					if (rtype(p->arg[a]) == RTmp && !need[p->arg[a].val])
						need[p->arg[a].val] = chg = 1;
		}
	} while (chg);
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
	int chg, n;
	uint a, nins;
	int64_t v;

	cl = emalloc(fn->ntmp);
	wide = emalloc(fn->ntmp);
	for (n=0; n<fn->ntmp; n++)
		cl[n] = fn->tmp[n].cls == Kw;
	nsub = fn->ntmp;
	sub = emalloc(nsub * sizeof sub[0]);
	droptrunc(fn, cl);
	do {
		chg = 0;
		for (b=fn->start; b; b=b->link) {
			for (p=b->phi; p; p=p->link)
				if (p->cls == Kw && cl[p->to.val])
				for (a=0; a<p->narg; a++)
					if (rtype(p->arg[a]) == RTmp && !cl[p->arg[a].val]) {
						cl[p->to.val] = 0;
						chg = 1;
						break;
					}
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (rtype(i->to) == RTmp && cl[i->to.val])
				if (!insclean(i, cl)) {
					cl[i->to.val] = 0;
					chg = 1;
				}
		}
	} while (chg);

	/* drop the extensions */
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Oextuw && i->cls == Kl)
			if (rtype(i->arg[0]) == RTmp && cl[i->arg[0].val]) {
				wide[i->arg[0].val] = 1;
				sub[i->to.val] = i->arg[0];
				*i = (Ins){.op = Onop};
			}
	do {
		chg = 0;
		for (b=fn->start; b; b=b->link) {
			for (p=b->phi; p; p=p->link)
				if (p->cls == Kw && wide[p->to.val]) {
					p->cls = Kl;
					chg = 1;
					for (a=0; a<p->narg; a++)
						if (rtype(p->arg[a]) == RTmp)
							wide[p->arg[a].val] = 1;
						else if (isconbits(fn, p->arg[a], &v))
							p->arg[a] = getcon(v & 0xffffffff, fn);
				}
			for (i=b->ins; i<&b->ins[b->nins]; i++)
				if (i->op == Ocopy && i->cls == Kw && wide[i->to.val]) {
					i->cls = Kl;
					chg = 1;
					if (rtype(i->arg[0]) == RTmp)
						wide[i->arg[0].val] = 1;
					else if (isconbits(fn, i->arg[0], &v))
						i->arg[0] = getcon(v & 0xffffffff, fn);
				}
		}
	} while (chg);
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
			if (i->op == Oand)
			for (n=0; n<2 && !x; n++) {
				a = i->arg[n];
				c = i->arg[!n];
				if (rtype(a) != RTmp)
					continue;
				if ((x = only(fn, c, Oadd, k)))
					w = -1;
				else if ((x = only(fn, c, Osub, k)))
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
	return i->op == Oadd || i->op == Osub;
}

static void
heap(Fn *fn)
{
	Blk *b;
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
	if (!any) {
		free(is);
		return;
	}
	h = TMP(HREG);
	x = R;
	nsub = fn->ntmp;
#define ISH(r) (rtype(r) == RTmp && r.val < nsub && is[r.val])
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			for (a=0; a<p->narg; a++)
				if (ISH(p->arg[a])) {
					if (req(x, R))
						x = newtmp("hp", Kl, fn);
					p->arg[a] = x;
				}
		ni = vnew(0, sizeof ni[0], PHeap);
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (grp(i->op)) {
				Ins *j;
				if (i == b->ins || grp((i-1)->op) != grp(i->op))
				for (j=i; grp(j->op) == grp(i->op) && j<&b->ins[b->nins]; j++)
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
		if (ISH(b->jmp.arg)) {
			t = (Ins){.op = Oaddr, .cls = Kl,
				.to = newtmp("ha", Kl, fn), .arg = {h}};
			b->jmp.arg = t.to;
			addins(&ni, &nins, &t);
		}
		idup(b, ni, nins);
		vfree(ni);
	}
	if (!req(x, R)) {
		b = fn->start;
		ni = vnew(0, sizeof ni[0], PHeap);
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins] && ispar(i->op); i++)
			addins(&ni, &nins, i);
		t = (Ins){.op = Oaddr, .cls = Kl, .to = x, .arg = {h}};
		addins(&ni, &nins, &t);
		for (; i<&b->ins[b->nins]; i++)
			addins(&ni, &nins, i);
		idup(b, ni, nins);
		vfree(ni);
	}
	free(is);
}

static int cmplast(Fn *);

/* returns 0 if fn and its uses are as they were */
int
hdopt(Fn *fn)
{
	if (T.gpr0 != 1)
		return 0;
	bitops(fn);
	zext(fn);
	heap(fn);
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
enum { Placed = 1, Test = 2, Back = 4, Cold = 8 };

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

void
hdlayout(Fn *fn)
{
	Blk **o, *b, *h;
	char *st;
	uint n, k, m, next;
	int f1, f2;

	fillloop(fn);
	o = emalloc(fn->nblk * sizeof o[0]);
	st = emalloc(fn->nblk);
	/* rpo[n]->id == n here */
	for (n=fn->nblk; n-->0;) {
		b = fn->rpo[n];
		if (b->jmp.type == Jhlt || b->cold)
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
		h = b->s1;
		if (b->jmp.type == Jjmp && h->id <= n && h->id > 0
		&& h->s2 && h != b && !(st[h->id] & (Test | Cold))
		&& (h->s1->loop < h->loop || h->s2->loop < h->loop)
		&& oneexit(fn, h, n, st)) {
			st[h->id] |= Test;
			st[n] |= Back;
		}
	}
	k = 0;
	for (m=0; m<2; m++)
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
						 && b->s1->id < b->s2->id);
				b = f1 ? b->s1 : f2 ? b->s2 : 0;
			}
		}
	if (k != fn->nblk)
		die("layout");
	for (n=0; n<k; n++) {
		fn->rpo[n] = o[n];
		o[n]->id = n;
	}
	free(o);
	free(st);
}
