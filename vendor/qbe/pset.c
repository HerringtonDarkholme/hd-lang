/* Sets that share what they have in common, for what is live at each block's
 * start and end.  A bitset for each block grows with the blocks times the
 * values, and most of it says the same as the next block's.  Here a set is a
 * tree that nobody changes: the set of the next block is a new path to the
 * words that differ, and the rest of the same tree.
 *
 * The trees are Okasaki and Gill's big-endian Patricia trees (Fast Mergeable
 * Integer Maps, 1998) with a word of 64 members at each leaf, as in Haskell's
 * Data.IntSet, in which GHC keeps its live registers.  A branch is where two
 * words' numbers first differ, so a set of k words that are not 0 has 2k-1
 * nodes, however large the function is, and equal sets have the same shape.
 *
 * A node counts its members, so equal counts of a set and of one that holds
 * it say that they are equal.  A change under way marks the nodes that it
 * made with its number, and changes them in place, as Clojure's transients.
 *
 * Every walk goes down one branching bit at a time, so the recursion is at
 * most as deep as the 23 bits of a word's number. */
#include "all.h"

/* the bits up to the branching one */
static inline uint
below(PSet *s)
{
	return s->key ^ (s->key - 1);
}

/* is word w on one of the sides of branch s? */
static inline int
under(uint w, PSet *s)
{
	return ((w ^ s->key) & ~below(s)) == 0;
}

static void
count(PEdit *e, PSet *s, bits b)
{
	uint n;

	n = e->cls ? bs_popcnt(b & e->cls[s->key]) : 0;
	s->u.b = b;
	s->n[0] = bs_popcnt(b) - n;
	s->n[1] = n;
}

static PSet *
leaf(PEdit *e, uint w, bits b)
{
	PSet *s;

	s = alloc(sizeof *s);
	s->key = w;
	s->leaf = 1;
	s->own = e->own;
	count(e, s, b);
	return s;
}

static PSet *
branch(PEdit *e, uint key, PSet *l, PSet *r)
{
	PSet *s;

	s = alloc(sizeof *s);
	s->key = key;
	s->own = e->own;
	s->u.kid[0] = l;
	s->u.kid[1] = r;
	s->n[0] = l->n[0] + r->n[0];
	s->n[1] = l->n[1] + r->n[1];
	return s;
}

/* two sets, neither of them on a side of the other */
static PSet *
join(PEdit *e, PSet *a, PSet *b)
{
	uint x, m;

	x = a->key ^ b->key;
	for (m=x; (x &= x-1);)
		m = x;
	x = (a->key & ~(2*m-1)) | m;
	return a->key < b->key ? branch(e, x, a, b) : branch(e, x, b, a);
}

/* s with other sides, or the one that is left */
static PSet *
sides(PEdit *e, PSet *s, PSet *l, PSet *r)
{
	if (!l || !r)
		return l ? l : r;
	if (s->own != e->own) {
		if (l == s->u.kid[0] && r == s->u.kid[1])
			return s;
		return branch(e, s->key, l, r);
	}
	s->u.kid[0] = l;
	s->u.kid[1] = r;
	s->n[0] = l->n[0] + r->n[0];
	s->n[1] = l->n[1] + r->n[1];
	return s;
}

/* s with b as its word w */
PSet *
psput(PEdit *e, PSet *s, uint w, bits b)
{
	PSet *l, *r;

	if (!s)
		return b ? leaf(e, w, b) : 0;
	if (s->leaf ? s->key != w : !under(w, s))
		return b ? join(e, leaf(e, w, b), s) : s;
	if (s->leaf) {
		if (s->u.b == b)
			return s;
		if (!b)
			return 0;
		if (s->own != e->own)
			return leaf(e, w, b);
		count(e, s, b);
		return s;
	}
	l = s->u.kid[0];
	r = s->u.kid[1];
	if (w < s->key)
		l = psput(e, l, w, b);
	else
		r = psput(e, r, w, b);
	return sides(e, s, l, r);
}

/* What a and b hold.  It is a itself if that holds b, unless this change
 * made a.  cost: O(the nodes that the two do not share) */
PSet *
psunion(PEdit *e, PSet *a, PSet *b)
{
	PSet *l, *r, *l0, *r0;

	if (!b || a == b)
		return a;
	if (!a)
		return b;
	if (b->leaf)
		return psput(e, a, b->key, b->u.b | psword(a, b->key));
	if (a->leaf)
		return psput(e, b, a->key, a->u.b | psword(b, a->key));
	if (a->key == b->key) {
		l0 = b->u.kid[0];
		r0 = b->u.kid[1];
		l = psunion(e, a->u.kid[0], l0);
		r = psunion(e, a->u.kid[1], r0);
		if (l == l0 && r == r0 && a->own != e->own
		&& (l != a->u.kid[0] || r != a->u.kid[1]))
			return b;
		return sides(e, a, l, r);
	}
	if (below(a) > below(b) && under(b->key, a)) {
		l = a->u.kid[0];
		r = a->u.kid[1];
		if (b->key < a->key)
			l = psunion(e, l, b);
		else
			r = psunion(e, r, b);
		return sides(e, a, l, r);
	}
	if (below(b) > below(a) && under(a->key, b)) {
		l = b->u.kid[0];
		r = b->u.kid[1];
		if (a->key < b->key)
			l = psunion(e, a, l);
		else
			r = psunion(e, a, r);
		return sides(e, b, l, r);
	}
	return join(e, a, b);
}

/* The words of a in their order, with what b holds of them (PAnd) or does not
 * (PNot, and PTodo for no more than what nobody called done), where that is
 * not 0.  Returns how many.  cost: for PNot O(the nodes that a does not share
 * with b), and for PAnd O(the nodes where both have words) */
uint
pswords(PSet *a, PSet *b, int how, PWord *out)
{
	bits x;
	uint n;
	int k;

	if (!a || (how == PAnd ? !b : a == b) || (how == PTodo && a->done))
		return 0;
	if (a->leaf) {
		x = psword(b, a->key);
		x = a->u.b & (how == PAnd ? x : ~x);
		if (!x)
			return 0;
		*out = (PWord){a->key, x};
		return 1;
	}
	while (b && !b->leaf && below(b) > below(a) && under(a->key, b))
		b = b->u.kid[a->key > b->key];
	if (b && !b->leaf && b->key == a->key) {
		n = pswords(a->u.kid[0], b->u.kid[0], how, out);
		return n + pswords(a->u.kid[1], b->u.kid[1], how, out+n);
	}
	/* b is on side k of a, or on none */
	k = !b || !under(b->key, a) ? -1 : b->key >= a->key;
	n = pswords(a->u.kid[0], k == 0 ? b : 0, how, out);
	return n + pswords(a->u.kid[1], k == 1 ? b : 0, how, out+n);
}
