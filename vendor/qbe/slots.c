#include "all.h"

/* Where the bytes of a program's frame are.
 *
 * hd's programs have a stack of their own in the heap, which a word can point
 * into.  A body asks for bytes there with
 *
 *	%f =w frame            how many bytes the body's slots take, all together
 *	%o =l slot %f, SIZE    where in them one of SIZE bytes is
 *
 * in the function's first block, and moves the top of that stack by %f.  From
 * the new top %n it has the slot's address, and how far that is from the heap's,
 * which is what a reference to it is:
 *
 *	%s =l extuw %n;  %b =l add %heap, %s
 *	%a =l add %b, %o;  %d =l add %s, %o
 *
 * If the address only goes to loads and stores, nobody can tell where the bytes
 * are.  Then the slot is an alloc, which the passes after this one take apart
 * into values, and a frame without other slots takes nothing: the top stays.
 *
 * It is the capture tracking of LLVM's SROA and mem2reg, and as there it goes
 * after inlining: the IL has the bodies of small functions in place of their
 * calls, and a reference that such a call was given is one that goes to loads.
 *
 * A reference is followed through copies, sums with a constant, and variables,
 * to which it is given once or more.  A variable may be 0 as well, once what it
 * named is gone: nothing reads or writes through that, and a test for it is a
 * use that keeps the slot where it is.  The address of 0 is add %heap, 0.  Any
 * other address may share its variable with that of the slot.
 * Cost: O(I + U), as a value's uses are looked at twice at the most: for the
 * place in its slot, and once more if it has several. */

enum {
	Place, /* the address of a byte of the slot */
	Near, /* of one that is not known, or of anything else */
	Dist, /* how far it is from the heap's, l */
	Word, /* the same, w */
};

typedef struct Val Val;
typedef struct Slots Slots;

struct Val {
	int t;
	uint slot; /* whose */
	int kind;
	int64_t off; /* from the slot's start; not of Near */
};

struct Slots {
	Fn *fn;
	Ins **def; /* the slots, in the first block */
	char *kept;
	uint nslot;
	Val *val; /* Tmp.visit is the number of a temporary's, from 1 on */
	uint nval;
	uint *work; /* those whose uses are to be followed */
	uint nwork;
	int again; /* there are variables */
};

static int
isbits(Fn *fn, Ref r, int64_t *n)
{
	Con *c;

	if (rtype(r) != RCon)
		return 0;
	c = &fn->con[r.val];
	*n = c->bits.i;
	return c->type == CBits;
}

/* the one operation that sets r, or 0 */
static Ins *
setby(Fn *fn, Ref r, int op)
{
	Tmp *t;

	if (rtype(r) != RTmp || r.val < Tmp0)
		return 0;
	t = &fn->tmp[r.val];
	return t->ndef == 1 && t->def && t->def->op == op ? t->def : 0;
}

/* r is a place of the slot */
static void
found(Slots *s, Ref r, int kind, uint slot, int64_t off)
{
	Val *v;
	Tmp *t;
	int64_t size;

	t = &s->fn->tmp[r.val];
	isbits(s->fn, s->def[slot]->arg[1], &size);
	if (kind >= Dist && (off < 0 || off > size)) {
		s->kept[slot] = 1; /* the word may start anew */
		return;
	}
	if (t->visit) {
		v = &s->val[t->visit - 1];
		if (v->slot != slot)
			s->kept[v->slot] = s->kept[slot] = 1;
		else if (v->kind == kind && (kind == Near || v->off == off))
			return;
		else if (v->kind >= Dist || kind >= Dist)
			s->kept[slot] = 1;
		else if (v->kind == Place) {
			v->kind = Near;
			vgrow(&s->work, ++s->nwork);
			s->work[s->nwork-1] = t->visit - 1;
		}
		return;
	}
	s->again |= t->ndef != 1;
	vgrow(&s->val, ++s->nval);
	s->val[s->nval-1] = (Val){r.val, slot, kind, off};
	t->visit = s->nval;
	vgrow(&s->work, ++s->nwork);
	s->work[s->nwork-1] = s->nval-1;
}

/* is this an argument of a call that only copies bytes? */
static int
ofmove(Ins *i)
{
	int n;

	for (n=0; n<3 && i->op == Oarg; n++)
		i++;
	return i->op == Ocall && i->imm & MoveCall;
}

/* follows v into l; returns 0 if that may keep the address */
static int
follow(Slots *s, Val v, Ins *l)
{
	Fn *fn;
	Ref x;
	int64_t n;
	int second;

	fn = s->fn;
	if (req(l->arg[0], l->arg[1]))
		return 0;
	second = l->arg[1].val == (uint)v.t && rtype(l->arg[1]) == RTmp;
	x = l->arg[!second];
	if (v.kind <= Near) {
		if (isload(l->op) || l->op == Oblit0)
			return 1;
		if (isstore(l->op))
			return second;
		if (l->op == Oarg)
			return ofmove(l);
		if (l->op == Osub && v.kind == Place
		&& !second && setby(fn, x, Oheap)) {
			found(s, l->to, l->cls == Kl ? Dist : Word, v.slot, v.off);
			return 1;
		}
		if (l->cls != Kl)
			return 0;
		if (l->op == Ocopy)
			found(s, l->to, v.kind, v.slot, v.off);
		else if (l->op == Oadd && isbits(fn, x, &n))
			found(s, l->to, v.kind, v.slot, v.off + n);
		else if (l->op == Oadd)
			found(s, l->to, Near, v.slot, 0);
		else
			return 0;
		return 1;
	}
	if (l->op == Otruncl || (l->op == Ocopy && l->cls == Kw))
		found(s, l->to, Word, v.slot, v.off);
	else if (l->op == Ocopy && l->cls == Kl)
		found(s, l->to, Dist, v.slot, v.off);
	else if (l->op == Oextuw && l->cls == Kl && v.kind == Word)
		found(s, l->to, Dist, v.slot, v.off);
	else if (l->op == Oadd && l->cls == (v.kind == Dist ? Kl : Kw)) {
		if (isbits(fn, x, &n))
			found(s, l->to, v.kind, v.slot,
				v.off + (l->cls == Kw ? (int32_t)n : n));
		else if (l->cls == Kl && setby(fn, x, Oheap))
			found(s, l->to, Place, v.slot, v.off);
		else
			return 0;
	} else
		return 0;
	return 1;
}

static void
followall(Slots *s)
{
	Tmp *t;
	Use *u;
	Val v;

	while (s->nwork) {
		v = s->val[s->work[--s->nwork]];
		t = &s->fn->tmp[v.t];
		for (u=t->use; u<&t->use[t->nuse] && !s->kept[v.slot]; u++)
			if (u->type != UIns || !follow(s, v, u->u.ins))
				s->kept[v.slot] = 1;
	}
}

/* a slot's place in its frame goes to its address and to the distance of that */
static void
followslot(Slots *s, uint slot)
{
	Fn *fn;
	Tmp *t;
	Use *u;
	Ins *l, *d;
	Ref o;

	fn = s->fn;
	o = s->def[slot]->to;
	t = &fn->tmp[o.val];
	if (t->ndef != 1)
		err("slot %%%s is set twice", t->name);
	for (u=t->use; u<&t->use[t->nuse]; u++) {
		l = u->u.ins;
		if (u->type != UIns || l->op != Oadd || !req(l->arg[1], o))
			err("slot %%%s is not added to a frame", t->name);
		if ((d = setby(fn, l->arg[0], Oadd)) && setby(fn, d->arg[0], Oheap))
			found(s, l->to, Place, slot, 0);
		else
			found(s, l->to, Dist, slot, 0);
	}
}

/* what else is given to the variables that have a slot's address */
static void
others(Slots *s)
{
	Fn *fn;
	Blk *b;
	Ins *i;
	Val *v, *w;
	int64_t n;
	int k;

	fn = s->fn;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (rtype(i->to) != RTmp || fn->tmp[i->to.val].ndef < 2
			|| !fn->tmp[i->to.val].visit)
				continue;
			v = &s->val[fn->tmp[i->to.val].visit - 1];
			if (i->op == Ocopy && isbits(fn, i->arg[0], &n) && n == 0)
				continue;
			if (i->op == Oadd && v->kind == Place
			&& setby(fn, i->arg[0], Oheap)
			&& isbits(fn, i->arg[1], &n) && n == 0)
				continue;
			for (k=0; k<2; k++)
				if (rtype(i->arg[k]) == RTmp
				&& fn->tmp[i->arg[k].val].visit) {
					w = &s->val[fn->tmp[i->arg[k].val].visit - 1];
					if (w->slot == v->slot && !isload(i->op))
						break;
				}
			if (k < 2 || v->kind == Near)
				continue;
			if (v->kind >= Dist) {
				s->kept[v->slot] = 1;
				continue;
			}
			v->kind = Near;
			vgrow(&s->work, ++s->nwork);
			s->work[s->nwork-1] = v - s->val;
		}
}

/* the slot is an alloc, whose address is the slot's */
static void
toalloc(Slots *s, uint slot)
{
	Tmp *t;
	Use *u;
	Ins *i, *l;
	int64_t n;

	i = s->def[slot];
	t = &s->fn->tmp[i->to.val];
	for (u=t->use; u<&t->use[t->nuse]; u++) {
		l = u->u.ins;
		if (s->val[s->fn->tmp[l->to.val].visit - 1].kind <= Near)
			*l = (Ins){.op = Ocopy, .cls = Kl, .to = l->to, .arg = {i->to}};
		else
			*l = (Ins){.op = Onop};
	}
	isbits(s->fn, i->arg[1], &n);
	*i = (Ins){
		.op = n <= 4 ? Oalloc4 : n <= 8 ? Oalloc8 : Oalloc16,
		.cls = Kl, .to = i->to, .arg = {i->arg[1]},
	};
}

/* All that takes v, how far an address is from the heap's: nothing now, and the
 * address by it is one in the alloc. */
static void
byalloc(Slots *s, Val *v)
{
	Fn *fn;
	Tmp *t;
	Use *u;
	Ins *l;
	int64_t n;

	fn = s->fn;
	t = &fn->tmp[v->t];
	if ((l = setby(fn, TMP(v->t), Osub)))
		*l = (Ins){.op = Onop};
	for (u=t->use; u<&t->use[t->nuse]; u++) {
		l = u->u.ins;
		if (l->op == Oadd && l->cls == Kl && !isbits(fn, l->arg[0], &n)
		&& !isbits(fn, l->arg[1], &n)) {
			l->arg[0] = s->def[v->slot]->to;
			l->arg[1] = getcon(v->off, fn);
		} else
			*l = (Ins){.op = Onop};
	}
}

/* All that takes the address v from its variable takes a value, which the start
 * block has after the slots: SSA form would give a phi, and promote() leaves an
 * alloc whose address goes to one in memory. */
static void
novar(Slots *s, Val *v, Ins **add, uint *nadd)
{
	Fn *fn;
	Tmp *t;
	Use *u;
	Ref a, r;
	int k;

	fn = s->fn;
	r = TMP(v->t);
	a = newtmp("slot", Kl, fn);
	fn->tmp[a.val].visit = 0;
	t = &fn->tmp[v->t];
	for (u=t->use; u<&t->use[t->nuse]; u++)
		for (k=0; k<2; k++)
			if (req(u->u.ins->arg[k], r))
				u->u.ins->arg[k] = a;
	vgrow(add, ++*nadd);
	(*add)[*nadd-1] = (Ins){
		.op = Oadd, .cls = Kl, .to = a,
		.arg = {s->def[v->slot]->to, getcon(v->off, fn)},
	};
}

static int
isvar(Slots *s, Val *v)
{
	return !s->kept[v->slot] && v->kind == Place && s->fn->tmp[v->t].ndef > 1;
}

static void
novars(Slots *s, Ins **add, uint *nadd)
{
	Blk *b;
	Ins *i;
	uint k, n;

	for (b=s->fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (rtype(i->to) == RTmp) {
				n = s->fn->tmp[i->to.val].visit;
				if (n && n <= s->nval && s->val[n-1].t == (int)i->to.val
				&& isvar(s, &s->val[n-1]))
					*i = (Ins){.op = Onop};
			}
	for (k=0; k<s->nval; k++)
		if (isvar(s, &s->val[k]))
			novar(s, &s->val[k], add, nadd);
}

/* all that takes t takes the number n */
static void
number(Fn *fn, Ins *i, int64_t n)
{
	Tmp *t;
	Use *u;
	Ref c;
	int k;

	c = getcon(n, fn);
	t = &fn->tmp[i->to.val];
	for (u=t->use; u<&t->use[t->nuse]; u++)
		if (u->type == UIns)
			for (k=0; k<2; k++)
				if (req(u->u.ins->arg[k], i->to))
					u->u.ins->arg[k] = c;
	*i = (Ins){.op = Ocopy, .cls = i->cls, .to = i->to, .arg = {c}};
}

static void
nostore(Fn *fn, Ref r)
{
	Tmp *t;
	Use *u;

	t = &fn->tmp[r.val];
	for (u=t->use; u<&t->use[t->nuse]; u++)
		if (u->type == UIns && u->u.ins->op == Ostorew
		&& req(u->u.ins->arg[0], r))
			*u->u.ins = (Ins){.op = Onop};
}

/* A frame of no bytes leaves the top of the stack as it is, and has room. */
static void
noframe(Fn *fn, Ins *f)
{
	Tmp *t, *c;
	Use *u, *w;
	Ins *l;
	Blk *b;

	t = &fn->tmp[f->to.val];
	for (u=t->use; u<&t->use[t->nuse]; u++) {
		if (u->type != UIns)
			continue;
		l = u->u.ins;
		c = &fn->tmp[l->to.val];
		if ((l->op == Osub || l->op == Oadd) && c->ndef == 1)
			nostore(fn, l->to);
		if (l->op != Ocultw || c->ndef != 1)
			continue;
		for (w=c->use; w<&c->use[c->nuse]; w++)
			if (w->type == UJmp) {
				b = fn->rpo[w->bid];
				if (b->jmp.type != Jjnz || b->s1->phi || b->s2->phi)
					continue;
				b->jmp.type = Jjmp;
				b->jmp.arg = R;
				b->s1 = b->s2;
				b->s2 = 0;
			}
	}
}

/* requires rpo and use, breaks both if it does not return 0 */
int
slots(Fn *fn)
{
	Slots s[1] = {{0}};
	Blk *b;
	Ins *i, *ins, *add;
	int64_t n, size;
	uint k, nframe, nadd;
	int t;

	b = fn->start;
	nframe = 0;
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		nframe += i->op == Oframe;
	if (!nframe)
		return 0;
	s->fn = fn;
	s->def = vnew(0, sizeof s->def[0], PHeap);
	s->val = vnew(0, sizeof s->val[0], PHeap);
	s->work = vnew(0, sizeof s->work[0], PHeap);
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op == Oslot) {
			if (!isbits(fn, i->arg[1], &n) || n < 0 || n > INT32_MAX
			|| !setby(fn, i->arg[0], Oframe))
				err("slot %%%s of no frame", fn->tmp[i->to.val].name);
			vgrow(&s->def, ++s->nslot);
			s->def[s->nslot-1] = i;
		}
	s->kept = emalloc(s->nslot + 1);
	for (t=0; t<fn->ntmp; t++)
		fn->tmp[t].visit = 0;
	for (k=0; k<s->nslot; k++)
		followslot(s, k);
	followall(s);
	if (s->again) {
		others(s);
		followall(s);
	}
	for (k=0; k<s->nval; k++)
		if (!s->kept[s->val[k].slot] && s->val[k].kind >= Dist)
			byalloc(s, &s->val[k]);
	for (k=0; k<s->nslot; k++) {
		i = s->def[k];
		if (!s->kept[k]) {
			toalloc(s, k);
			continue;
		}
		/* a frame has no other use for visit: that is its size so far */
		isbits(fn, i->arg[1], &size);
		t = i->arg[0].val;
		n = fn->tmp[t].visit;
		if (n + size > INT32_MAX - 7)
			err("frame too large");
		fn->tmp[t].visit = n + ((size + 7) & ~7);
		number(fn, i, n);
	}
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op == Oframe) {
			n = fn->tmp[i->to.val].visit;
			if (n == 0)
				noframe(fn, i);
			number(fn, i, n);
		}
	add = vnew(0, sizeof add[0], PHeap);
	nadd = 0;
	if (s->again)
		novars(s, &add, &nadd);
	if (nadd) {
		/* they go after the last slot */
		k = s->def[s->nslot-1] - b->ins + 1;
		ins = vnew(b->nins + nadd, sizeof ins[0], PFn);
		memcpy(ins, b->ins, k * sizeof ins[0]);
		memcpy(&ins[k], add, nadd * sizeof ins[0]);
		memcpy(&ins[k+nadd], &b->ins[k], (b->nins-k) * sizeof ins[0]);
		b->ins = ins;
		b->nins += nadd;
	}
	vfree(add);
	vfree(s->def);
	vfree(s->val);
	vfree(s->work);
	free(s->kept);
	return 1;
}
