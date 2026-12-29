#include "all.h"

typedef struct Range Range;
typedef struct Store Store;
typedef struct Slot Slot;

typedef struct SroaPtr SroaPtr;
typedef struct SroaAcc SroaAcc;
typedef struct SroaField SroaField;

struct SroaPtr {
	Ref r;
	int64_t off;
	Ins *def;
};

struct SroaAcc {
	int64_t off;
	int sz;
	int k;
	Ins *ins;
};

struct SroaField {
	int64_t off;
	int store_sz;
	int k;
	int nstore;
	int nload;
	Ref tmp;
};

static int
promote_multislot(Fn *fn, Ins *ai, Ins **start_inits, uint *n_start_inits)
{
	SroaPtr work[64];
	SroaField fields[16];
	SroaAcc *loads, *stores;
	uint nwork, head, nloads, nstores, nfields;
	uint w, a, b, j;
	int64_t alloc_sz, off, delta;
	Tmp *t;
	Use *u;
	Ins *l;
	Ref p, other;
	int ok = 0;

	if (rtype(ai->arg[0]) != RCon || fn->con[ai->arg[0].val].type != CBits)
		return 0;
	alloc_sz = fn->con[ai->arg[0].val].bits.i;
	if (alloc_sz <= 0 || alloc_sz > 128)
		return 0;

	loads = vnew(0, sizeof loads[0], PHeap);
	stores = vnew(0, sizeof stores[0], PHeap);
	nloads = 0;
	nstores = 0;
	nfields = 0;

	work[0] = (SroaPtr){.r = ai->to, .off = 0, .def = ai};
	nwork = 1;

	for (head = 0; head < nwork; head++) {
		p = work[head].r;
		off = work[head].off;
		t = &fn->tmp[p.val];
		if (t->ndef != 1)
			goto Fail;
		for (u = t->use; u < &t->use[t->nuse]; u++) {
			if (u->type != UIns)
				goto Fail;
			l = u->u.ins;
			if (l->op == Ocopy) {
				if (l->cls != Kl || !req(l->arg[0], p)
				|| rtype(l->to) != RTmp || l->to.val < Tmp0
				|| req(l->to, p)
				|| fn->tmp[l->to.val].ndef != 1
				|| fn->tmp[l->to.val].def != l)
					goto Fail;
				if (nwork >= 64)
					goto Fail;
				work[nwork++] = (SroaPtr){.r = l->to, .off = off, .def = l};
				continue;
			}
			if (l->op == Oadd) {
				if (l->cls != Kl
				|| rtype(l->to) != RTmp || l->to.val < Tmp0
				|| req(l->to, p)
				|| fn->tmp[l->to.val].ndef != 1
				|| fn->tmp[l->to.val].def != l
				|| req(l->arg[0], l->arg[1]))
					goto Fail;
				if (req(l->arg[0], p))
					other = l->arg[1];
				else if (req(l->arg[1], p))
					other = l->arg[0];
				else
					goto Fail;
				if (rtype(other) != RCon || fn->con[other.val].type != CBits)
					goto Fail;
				delta = fn->con[other.val].bits.i;
				if (delta < -alloc_sz || delta > alloc_sz
				|| off + delta < 0 || off + delta > alloc_sz)
					goto Fail;
				if (nwork >= 64)
					goto Fail;
				work[nwork++] = (SroaPtr){.r = l->to, .off = off + delta, .def = l};
				continue;
			}
			if (isload(l->op)) {
				int lsz = loadsz(l);
				if (!req(l->arg[0], p) || off < 0 || off + lsz > alloc_sz)
					goto Fail;
				vgrow(&loads, ++nloads);
				loads[nloads - 1] = (SroaAcc){.off = off, .sz = lsz, .k = l->cls, .ins = l};
				continue;
			}
			if (isstore(l->op)) {
				int ssz = storesz(l);
				if (!req(l->arg[1], p) || req(l->arg[0], p)
				|| off < 0 || off + ssz > alloc_sz)
					goto Fail;
				vgrow(&stores, ++nstores);
				stores[nstores - 1] = (SroaAcc){
					.off = off,
					.sz = ssz,
					.k = optab[l->op].argcls[0][0],
					.ins = l,
				};
				continue;
			}
			goto Fail;
		}
	}

	/* Ensure no store writes any derived pointer into the aggregate itself. */
	for (j = 0; j < nstores; j++)
		for (w = 0; w < nwork; w++)
			if (req(stores[j].ins->arg[0], work[w].r))
				goto Fail;

	/* Partition stores by offset. */
	for (j = 0; j < nstores; j++) {
		uint fi;
		for (fi = 0; fi < nfields; fi++)
			if (fields[fi].off == stores[j].off)
				break;
		if (fi == nfields) {
			if (nfields >= 16)
				goto Fail;
			fields[nfields++] = (SroaField){
				.off = stores[j].off,
				.store_sz = stores[j].sz,
				.k = stores[j].k,
				.nstore = 1,
				.nload = 0,
				.tmp = R,
			};
		} else {
			if (fields[fi].store_sz != stores[j].sz
			|| fields[fi].k != stores[j].k)
				goto Fail;
			fields[fi].nstore++;
		}
	}

	/* Match loads against store fields and check width/class soundness. */
	for (j = 0; j < nloads; j++) {
		uint fi;
		l = loads[j].ins;
		for (fi = 0; fi < nfields; fi++)
			if (fields[fi].off == loads[j].off)
				break;
		if (fi == nfields)
			goto Fail; /* read without any store at this offset */
		if (loads[j].sz > fields[fi].store_sz)
			goto Fail;
		if (loads[j].sz < fields[fi].store_sz) {
			if (KBASE(fields[fi].k) != 0 || KBASE(l->cls) != 0)
				goto Fail;
		}
		if (KBASE(fields[fi].k) == 1
		&& (l->op == Oloadsw || l->op == Oloaduw)
		&& l->cls == Kl)
			goto Fail;
		fields[fi].nload++;
	}

	if (nfields == 0)
		goto Fail;

	/* Strictly non-overlapping field intervals. */
	for (a = 0; a < nfields; a++)
		for (b = a + 1; b < nfields; b++) {
			if (fields[a].off < fields[b].off) {
				if (fields[a].off + fields[a].store_sz > fields[b].off)
					goto Fail;
			} else {
				if (fields[b].off + fields[b].store_sz > fields[a].off)
					goto Fail;
			}
		}

	/* Allocate scalar temporaries and zero-initializers for live fields. */
	for (a = 0; a < nfields; a++) {
		Ins init;
		if (fields[a].nload == 0)
			continue;
		fields[a].tmp = newtmp("sroa", fields[a].k, fn);
		init = (Ins){
			.op = Ocopy,
			.cls = fields[a].k,
			.to = fields[a].tmp,
			.arg = {CON_Z, R},
		};
		addins(start_inits, n_start_inits, &init);
	}

	/* Eliminate alloc and derived pointer arithmetic. */
	for (w = 0; w < nwork; w++) {
		*work[w].def = (Ins){.op = Onop};
		fn->tmp[work[w].r.val].ndef = 0;
	}

	/* Rewrite stores (dead fields become Onop). */
	for (j = 0; j < nstores; j++) {
		uint fi;
		l = stores[j].ins;
		for (fi = 0; fi < nfields; fi++)
			if (fields[fi].off == stores[j].off)
				break;
		if (fields[fi].nload == 0) {
			*l = (Ins){.op = Onop};
		} else {
			l->cls = fields[fi].k;
			l->op = Ocopy;
			l->to = fields[fi].tmp;
			l->arg[1] = R;
		}
	}

	/* Rewrite loads. */
	for (j = 0; j < nloads; j++) {
		uint fi;
		l = loads[j].ins;
		for (fi = 0; fi < nfields; fi++)
			if (fields[fi].off == loads[j].off)
				break;
		l->arg[0] = fields[fi].tmp;
		l->imm = 0;
		if (l->op == Oload
		|| ((l->op == Oloadsw || l->op == Oloaduw) && l->cls == Kw)) {
			l->op = (KBASE(fields[fi].k) != KBASE(l->cls)) ? Ocast : Ocopy;
		} else {
			l->op = Oextsb + (l->op - Oloadsb);
		}
	}

	ok = 1;
Fail:
	vfree(loads);
	vfree(stores);
	return ok;
}

/* require use; callers must rebuild use when non-zero is returned */
int
promote(Fn *fn)
{
	Blk *b;
	Ins *i, *l, *start_inits;
	Tmp *t;
	Use *u, *ue;
	uint n_start_inits;
	int s, k, changed = 0;

	start_inits = vnew(0, sizeof start_inits[0], PHeap);
	n_start_inits = 0;

	/* promote uniform stack slots to temporaries */
	changed = 0;
	b = fn->start;
	for (i=b->ins; i<&b->ins[b->nins]; i++) {
		if (Oalloc > i->op || i->op > Oalloc1)
			continue;
		/* specific to NAlign == 3 */
		assert(rtype(i->to) == RTmp);
		t = &fn->tmp[i->to.val];
		if (t->ndef != 1)
			goto Skip;
		k = -1;
		s = -1;
		for (u=t->use; u<&t->use[t->nuse]; u++) {
			if (u->type != UIns)
				goto Skip;
			l = u->u.ins;
			if (isload(l->op))
			if (s == -1 || s == loadsz(l)) {
				s = loadsz(l);
				continue;
			}
			if (isstore(l->op))
			if (req(i->to, l->arg[1]) && !req(i->to, l->arg[0]))
			if (s == -1 || s == storesz(l))
			if (k == -1 || k == optab[l->op].argcls[0][0]) {
				s = storesz(l);
				k = optab[l->op].argcls[0][0];
				continue;
			}
			goto Skip;
		}
		/* an l-class loadsw/loaduw extends the low 32
		 * bits; only an integer store gives a source
		 * an extension can take */
		if (k != -1 && KBASE(k) == 1)
		for (u=t->use; u<&t->use[t->nuse]; u++) {
			l = u->u.ins;
			if ((l->op == Oloadsw || l->op == Oloaduw)
			&& l->cls == Kl)
				goto Skip;
		}
		/* get rid of the alloc and replace uses */
		changed = 1;
		*i = (Ins){.op = Onop};
		t->ndef--;
		ue = &t->use[t->nuse];
		for (u=t->use; u!=ue; u++) {
			l = u->u.ins;
			if (isstore(l->op)) {
				l->cls = k;
				l->op = Ocopy;
				l->to = l->arg[1];
				l->arg[1] = R;
				t->nuse--;
				t->ndef++;
			} else {
				if (k == -1)
					err("slot %%%s is read but never stored to",
						fn->tmp[l->arg[0].val].name);
				/* try to turn loads into copies so we
				 * can eliminate them later */
				l->imm = 0;
				switch(l->op) {
				case Oloadsw:
				case Oloaduw:
					/* the slot holds 4 bytes (k is Kw
					 * or Ks); an l result needs the
					 * 32 -> 64 extension */
					if (l->cls == Kl)
						goto Extend;
					/* fall through */
				case Oload:
					if (KBASE(k) != KBASE(l->cls))
						l->op = Ocast;
					else
						l->op = Ocopy;
					break;
				default:
				Extend:
					l->op = Oextsb + (l->op - Oloadsb);
					break;
				}
			}
		}
		continue;
	Skip:
		if (t->ndef == 1 && promote_multislot(fn, i, &start_inits, &n_start_inits))
			changed = 1;
	}
	if (n_start_inits > 0) {
		uint pos = 0;
		Ins *nins;
		while (pos < b->nins && ispar(b->ins[pos].op))
			pos++;
		nins = vnew(b->nins + n_start_inits, sizeof *nins, PFn);
		icpy(nins, b->ins, pos);
		icpy(nins + pos, start_inits, n_start_inits);
		icpy(nins + pos + n_start_inits, b->ins + pos, b->nins - pos);
		b->ins = nins;
		b->nins += n_start_inits;
	}
	vfree(start_inits);
	if (debug['M']) {
		fprintf(stderr, "\n> After slot promotion:\n");
		printfn(fn, stderr);
	}
	return changed;
}

/* [a, b) with 0 <= a */
struct Range {
	int a, b;
};

struct Store {
	int ip;
	Ins *i;
};

struct Slot {
	int t;
	int sz;
	bits m;
	bits l;
	Range r;
	Slot *s;
	Store *st;
	int nst;
};

static inline int
rin(Range r, int n)
{
	return r.a <= n && n < r.b;
}

static inline int
rovlap(Range r0, Range r1)
{
	return r0.b && r1.b && r0.a < r1.b && r1.a < r0.b;
}

static inline void
radd(Range *r, int n)
{
	if (!r->b)
		*r = (Range){n, n+1};
	else if (n < r->a)
		r->a = n;
	else if (n >= r->b)
		r->b = n+1;
}

static inline int
slot(Slot **ps, int64_t *off, Ref r, Fn *fn, Slot *sl)
{
	Alias *a;
	Tmp *t;
	int at;

	if (rtype(r) != RTmp)
		return 0;
	a = &fn->tmp[r.val].alias;
	at = a->type;
	if (astack(at))
		at = a->slot->type;
	if (at != ALoc)
		return 0;
	t = &fn->tmp[a->base];
	if (t->visit < 0)
		return 0;
	*off = a->offset;
	*ps = &sl[t->visit];
	return 1;
}

static void
load(Ref r, bits x, int ip, Fn *fn, Slot *sl)
{
	int64_t off;
	Slot *s;

	if (slot(&s, &off, r, fn, sl)) {
		s->l |= x << off;
		s->l &= s->m;
		if (s->l)
			radd(&s->r, ip);
	}
}

static void
store(Ref r, bits x, int ip, Ins *i, Fn *fn, Slot *sl)
{
	int64_t off;
	Slot *s;

	if (slot(&s, &off, r, fn, sl)) {
		if (s->l) {
			radd(&s->r, ip);
			s->l &= ~(x << off);
		} else {
			vgrow(&s->st, ++s->nst);
			s->st[s->nst-1].ip = ip;
			s->st[s->nst-1].i = i;
		}
	}
}

static int
scmp(const void *pa, const void *pb)
{
	Slot *a, *b;

	a = (Slot *)pa, b = (Slot *)pb;
	if (a->sz != b->sz)
		return b->sz - a->sz;
	if (a->r.a != b->r.a)
		return a->r.a - b->r.a;
	return (a->t > b->t) - (a->t < b->t);
}

static void
maxrpo(Blk *hd, Blk *b)
{
	if (hd->loop < (int)b->id)
		hd->loop = b->id;
}

/* returns 0 if it changed nothing */
int
coalesce(Fn *fn)
{
	Range r, *br;
	Slot *s, *s0, *sl;
	Blk *b, **ps, *succ[3];
	Ins *i, **bl;
	Use *u;
	Tmp *t, *ts;
	Ref *arg;
	bits x;
	int64_t off0, off1;
	int n, m, ip, sz, nsl, nbl, *stk, changed = 0;
	uint total, freed, fused;

	/* minimize the stack usage
	 * by coalescing slots
	 */
	nsl = 0;
	sl = vnew(0, sizeof sl[0], PHeap);
	for (n=Tmp0; n<fn->ntmp; n++) {
		t = &fn->tmp[n];
		t->visit = -1;
		if (t->alias.type == ALoc)
		if (t->alias.slot == &t->alias)
		if (t->bid == fn->start->id)
		if (t->alias.u.loc.sz != -1) {
			t->visit = nsl;
			vgrow(&sl, ++nsl);
			s = &sl[nsl-1];
			s->t = n;
			s->sz = t->alias.u.loc.sz;
			s->m = t->alias.u.loc.m;
			s->s = 0;
			s->st = vnew(0, sizeof s->st[0], PHeap);
			s->nst = 0;
		}
	}
	if (nsl == 0 && !debug['M']) {
		vfree(sl);
		return 0;
	}

	if (nsl == 0) {
		vfree(sl);
		return 0;
	}

	/* one-pass liveness analysis */
	for (b=fn->start; b; b=b->link)
		b->loop = -1;
	loopiter(fn, maxrpo);
	nbl = 0;
	bl = vnew(0, sizeof bl[0], PHeap);
	br = emalloc(fn->nblk * sizeof br[0]);
	ip = INT_MAX - 1;
	for (n=fn->nblk-1; n>=0; n--) {
		b = fn->rpo[n];
		succ[0] = b->s1;
		succ[1] = b->s2;
		succ[2] = 0;
		br[n].b = ip--;
		for (s=sl; s<&sl[nsl]; s++) {
			s->l = 0;
			for (ps=succ; *ps; ps++) {
				m = (*ps)->id;
				if (m > n && rin(s->r, br[m].a)) {
					s->l = s->m;
					radd(&s->r, ip);
				}
			}
			if (b->jmp.type == Jjtbl) {
				uint32_t jk;
				for (jk = 0; jk < b->njtbl; jk++) {
					m = b->jtbl[jk]->id;
					if (m > n && rin(s->r, br[m].a)) {
						s->l = s->m;
						radd(&s->r, ip);
					}
				}
			}
		}
		if (b->jmp.type == Jretc)
			load(b->jmp.arg, -1, --ip, fn, sl);
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			--i;
			arg = i->arg;
			if (i->op == Oargc) {
				load(arg[1], -1, --ip, fn, sl);
			}
			if (isload(i->op)) {
				x = BIT(loadsz(i)) - 1;
				load(arg[0], x, --ip, fn, sl);
			}
			if (isstore(i->op)) {
				x = BIT(storesz(i)) - 1;
				store(arg[1], x, ip--, i, fn, sl);
			}
			if (i->op == Oblit0) {
				assert((i+1)->op == Oblit1);
				assert(rtype((i+1)->arg[0]) == RInt);
				sz = abs(rsval((i+1)->arg[0]));
				x = sz >= NBit ? (bits)-1 : BIT(sz) - 1;
				store(arg[1], x, ip--, i, fn, sl);
				load(arg[0], x, ip, fn, sl);
				vgrow(&bl, ++nbl);
				bl[nbl-1] = i;
			}
		}
		for (s=sl; s<&sl[nsl]; s++)
			if (s->l) {
				radd(&s->r, ip);
				if (b->loop != -1) {
					assert(b->loop >= n);
					radd(&s->r, br[b->loop].b - 1);
				}
			}
		br[n].a = ip;
	}
	free(br);

	/* kill dead stores */
	for (s=sl; s<&sl[nsl]; s++)
		for (n=0; n<s->nst; n++)
			if (!rin(s->r, s->st[n].ip)) {
				i = s->st[n].i;
				if (i->op == Oblit0)
					*(i+1) = (Ins){.op = Onop};
				*i = (Ins){.op = Onop};
				changed = 1;
			}

	/* kill slots with an empty live range */
	total = 0;
	freed = 0;
	stk = vnew(0, sizeof stk[0], PHeap);
	n = 0;
	for (s=s0=sl; s<&sl[nsl]; s++) {
		total += s->sz;
		if (!s->r.b) {
			vfree(s->st);
			vgrow(&stk, ++n);
			stk[n-1] = s->t;
			freed += s->sz;
		} else
			*s0++ = *s;
	}
	nsl = s0-sl;
	if (debug['M']) {
		fputs("\n> Slot coalescing:\n", stderr);
		if (n) {
			fputs("\tkill [", stderr);
			for (m=0; m<n; m++)
				fprintf(stderr, " %%%s",
					fn->tmp[stk[m]].name);
			fputs(" ]\n", stderr);
		}
	}
	if (n > 0)
		changed = 1;
	while (n--) {
		t = &fn->tmp[stk[n]];
		assert(t->ndef == 1 && t->def);
		i = t->def;
		if (isload(i->op)) {
			i->op = Ocopy;
			i->arg[0] = UNDEF;
			continue;
		}
		*i = (Ins){.op = Onop};
		for (u=t->use; u<&t->use[t->nuse]; u++) {
			if (u->type == UJmp) {
				b = fn->rpo[u->bid];
				assert(isret(b->jmp.type));
				b->jmp.type = Jret0;
				b->jmp.arg = R;
				continue;
			}
			assert(u->type == UIns);
			i = u->u.ins;
			if (!req(i->to, R)) {
				assert(rtype(i->to) == RTmp);
				vgrow(&stk, ++n);
				stk[n-1] = i->to.val;
			} else if (isarg(i->op)) {
				assert(i->op == Oargc);
				i->arg[1] = CON_Z;  /* crash */
			} else {
				if (i->op == Oblit0)
					*(i+1) = (Ins){.op = Onop};
				*i = (Ins){.op = Onop};
			}
		}
	}
	vfree(stk);

	/* fuse slots by decreasing size */
	qsort(sl, nsl, sizeof *sl, scmp);
	fused = 0;
	for (n=0; n<nsl; n++) {
		s0 = &sl[n];
		if (s0->s)
			continue;
		s0->s = s0;
		r = s0->r;
		for (s=s0+1; s<&sl[nsl]; s++) {
			if (s->s || !s->r.b)
				goto Skip;
			if (rovlap(r, s->r))
				/* O(n); can be approximated
				 * by 'goto Skip;' if need be
				 */
				for (m=n; &sl[m]<s; m++)
					if (sl[m].s == s0)
					if (rovlap(sl[m].r, s->r))
						goto Skip;
			radd(&r, s->r.a);
			radd(&r, s->r.b - 1);
			s->s = s0;
			fused += s->sz;
		Skip:;
		}
	}

	/* substitute fused slots */
	for (s=sl; s<&sl[nsl]; s++) {
		t = &fn->tmp[s->t];
		/* the visit link is stale,
		 * reset it before the slot()
		 * calls below
		 */
		t->visit = s-sl;
		assert(t->ndef == 1 && t->def);
		if (s->s == s)
			continue;
		changed = 1;
		*t->def = (Ins){.op = Onop};
		ts = &fn->tmp[s->s->t];
		assert(t->bid == ts->bid);
		if (t->def < ts->def) {
			/* make sure the slot we
			 * selected has a def that
			 * dominates its new uses
			 */
			*t->def = *ts->def;
			*ts->def = (Ins){.op = Onop};
			ts->def = t->def;
		}
		for (u=t->use; u<&t->use[t->nuse]; u++) {
			if (u->type == UJmp) {
				b = fn->rpo[u->bid];
				b->jmp.arg = TMP(s->s->t);
				continue;
			}
			assert(u->type == UIns);
			arg = u->u.ins->arg;
			for (n=0; n<2; n++)
				if (req(arg[n], TMP(s->t)))
					arg[n] = TMP(s->s->t);
		}
	}

	/* fix newly overlapping blits */
	for (n=0; n<nbl; n++) {
		i = bl[n];
		if (i->op == Oblit0)
		if (slot(&s, &off0, i->arg[0], fn, sl))
		if (slot(&s0, &off1, i->arg[1], fn, sl))
		if (s->s == s0->s) {
			if (off0 < off1) {
				sz = rsval((i+1)->arg[0]);
				assert(sz >= 0);
				(i+1)->arg[0] = INT(-sz);
				changed = 1;
			} else if (off0 == off1) {
				*i = (Ins){.op = Onop};
				*(i+1) = (Ins){.op = Onop};
				changed = 1;
			}
		}
	}
	vfree(bl);

	if (debug['M']) {
		for (s0=sl; s0<&sl[nsl]; s0++) {
			if (s0->s != s0)
				continue;
			fprintf(stderr, "\tfuse (% 3db) [", s0->sz);
			for (s=s0; s<&sl[nsl]; s++) {
				if (s->s != s0)
					continue;
				fprintf(stderr, " %%%s", fn->tmp[s->t].name);
				if (s->r.b)
					fprintf(stderr, "[%d,%d)",
						s->r.a-ip, s->r.b-ip);
				else
					fputs("{}", stderr);
			}
			fputs(" ]\n", stderr);
		}
		fprintf(stderr, "\tsums %u/%u/%u (killed/fused/total)\n\n",
			freed, fused, total);
		printfn(fn, stderr);
	}

	for (s=sl; s<&sl[nsl]; s++)
		vfree(s->st);
	vfree(sl);
	return changed;
}
