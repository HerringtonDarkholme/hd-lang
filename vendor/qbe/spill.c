#include "all.h"

static THREAD PEdit gens; /* see aggreg() */
static THREAD Blk *genhd;

static void
aggreg(Blk *hd, Blk *b)
{
	int k;

	/* aggregate looping information at
	 * loop headers */
	if (hd != genhd) {
		genhd = hd;
		gens.own++;
	}
	hd->gen = psunion(&gens, hd->gen, b->gen);
	if (b->hascall)
		hd->loopcall = 1;
	for (k=0; k<2; k++)
		if (b->nlive[k] > hd->nlive[k])
			hd->nlive[k] = b->nlive[k];
}

static void
tmpuse(Ref r, int use, int loop, Fn *fn)
{
	Mem *m;
	Tmp *t;

	if (rtype(r) == RMem) {
		m = &fn->mem[r.val];
		tmpuse(m->base, 1, loop, fn);
		tmpuse(m->index, 1, loop, fn);
	}
	else if (rtype(r) == RTmp && r.val >= Tmp0) {
		t = &fn->tmp[r.val];
		t->nuse += use;
		t->ndef += !use;
		t->cost += loop;
	}
}

/* what a use in b costs: 64 for each run of it when the function runs once */
static int
weight(Blk *b)
{
	return b->freq > 1 << 14 ? 1 << 20 : 1 + b->freq * 64;
}

/* the slot of the field that i reads, if it never changes, or 0 */
static int
fieldof(Ins *i, Fn *fn)
{
	Mem *m;
	int64_t o;

	if (i->op != Oload || !(i->imm & LoadSame) || rtype(i->arg[0]) != RMem
	|| KBASE(i->cls) != 0)
		return 0;
	m = &fn->mem[i->arg[0].val];
	o = m->offset.type == CUndef ? 0 : m->offset.bits.i;
	if (!req(m->base, TMP(T.hreg)) || !req(m->index, R)
	|| m->offset.type == CAddr || o < 0 || o % loadsz(i)
	|| o > 4095 * loadsz(i)) /* what arm64 has in an instruction */
		return 0;
	return FieldSlots + o / 4;
}

/* evaluate spill costs of temporaries,
 * this also fills usage information
 * requires rpo, preds
 */
void
fillcost(Fn *fn)
{
	int n;
	uint a;
	Blk *b;
	Ins *i;
	Tmp *t;
	Phi *p;

	for (b=fn->start; b; b=b->link) {
		b->hascall = 0;
		b->loopcall = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == Ocall) {
				b->hascall = 1;
				break;
			}
	}
	/* a header's set is one change, by a number that filllive() had not */
	gens = (PEdit){.own = 1u << 31};
	genhd = 0;
	loopiter(fn, aggreg);
	fillfreq(fn);
	if (debug['S']) {
		fprintf(stderr, "\n> Loop information:\n");
		for (b=fn->start; b; b=b->link) {
			for (a=0; a<b->npred; ++a)
				if (b->id <= b->pred[a]->id)
					break;
			if (a != b->npred) {
				fprintf(stderr, "\t%-10s", b->name);
				fprintf(stderr, " (% 3d ", b->nlive[0]);
				fprintf(stderr, "% 3d) ", b->nlive[1]);
				fprintf(stderr, "%u named\n", b->gen
					? b->gen->n[0] + b->gen->n[1] : 0);
			}
		}
	}
	for (t=fn->tmp; t-fn->tmp < fn->ntmp; t++) {
		t->cost = t-fn->tmp < Tmp0 ? UINT_MAX : 0;
		t->nuse = 0;
		t->ndef = 0;
		t->field = 0;
	}
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link) {
			t = &fn->tmp[p->to.val];
			tmpuse(p->to, 0, 0, fn);
			for (a=0; a<p->narg; a++) {
				n = weight(p->blk[a]);
				t->cost += n;
				tmpuse(p->arg[a], 1, n, fn);
			}
		}
		n = weight(b);
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (T.hreg && rtype(i->to) == RTmp && i->to.val >= Tmp0
			&& (fn->tmp[i->to.val].field = fieldof(i, fn)))
				/* it is not stored */
				tmpuse(i->to, 0, 0, fn);
			else
				tmpuse(i->to, 0, n, fn);
			tmpuse(i->arg[0], 1, n, fn);
			tmpuse(i->arg[1], 1, n, fn);
		}
		tmpuse(b->jmp.arg, 1, n, fn);
	}
	if (debug['S']) {
		fprintf(stderr, "\n> Spill costs:\n");
		for (n=Tmp0; n<fn->ntmp; n++)
			fprintf(stderr, "\t%-10s %d\n",
				fn->tmp[n].name,
				fn->tmp[n].cost);
		fprintf(stderr, "\n");
	}
}

static THREAD Tmp *tmp;  /* current temporaries (for tcmpX) */
static THREAD int locs;  /* stack size used by locals */
static THREAD int slot4; /* next slot of 4 bytes */
static THREAD int slot8; /* ditto, 8 bytes */
static THREAD bits mask0_w0, mask1_w0; /* registers of each class */

/* Tracked active set for v: exact list of live temps >= Tmp0 + per-class counts. */
static THREAD int *v_list;
static THREAD int *v_pos;
static THREAD int v_n;
static THREAD int v_tcnt[2];

/* Stamp array for preferred/favorite sets (avoids bszero(w) per instruction). */
static THREAD uint32_t *fav_mark;
static THREAD uint32_t fav_gen;

/* Reusable sort buffers for limit/limit2_v/reloads. */
static THREAD int *tarr0, *tarr1;
static THREAD int tarr_cap;

void
spillfree()
{
	free(tarr0);
	free(tarr1);
	tarr0 = tarr1 = 0;
	tarr_cap = 0;
}

static void
ensure_tarr(int need)
{
	if (need <= tarr_cap)
		return;
	int nc = tarr_cap ? tarr_cap : 128;
	while (nc < need)
		nc *= 2;
	free(tarr0);
	free(tarr1);
	tarr0 = emalloc((size_t)nc * sizeof tarr0[0]);
	tarr1 = emalloc((size_t)nc * sizeof tarr1[0]);
	tarr_cap = nc;
}

/* Next use of each temporary in the block being processed (Belady order).
 *
 * The loop-weighted use count `cost` cannot tell apart the temporaries of a
 * long straight-line block: in an unrolled hash round (SHA-256: 344 temps of
 * equal cost) or a field multiplication, every short-lived intermediate and
 * every value loaded at the top costs the same, and the tie-break on the temp
 * number then evicts the value needed by the very next instruction while
 * keeping one used a hundred instructions later.  When one instruction does
 * not fit, the candidates are therefore ordered by their next use in the
 * block (Belady): the temporaries not used again in the block are evicted
 * first (among them the lowest cost first, as before), then the ones used
 * later in the block, furthest next use first.  The block's jump argument is
 * not recorded as a use: the flag or comparison a `jnz` reads is computed
 * just before it, after every eviction point, and recording it changed no
 * output (compiler, invar, crypto kernels).
 *
 * This only applies where register pressure is a property of the block:
 * blocks inside a loop (`loop > 1`) and blocks of at least SpillNearIns
 * instructions.  Call sites (`dopm`) and block boundaries keep the cost order,
 * which measured better there (live-through values around calls).
 *
 * Both limits are empirical, chosen on a handful of workloads (the
 * compiler itself, invar's jsx_app, pion-packages crypto kernels), not
 * derived: with 128 a single-block field squaring (between 128 and 256
 * instructions by the time it is spilled) still benefits and the compiler's
 * own amd64 .text shrinks by 5.4 KB of 7.57 MB; with 256 the squaring loses
 * it; ordering every eviction this way grew the compiler by 1.8%, mostly in
 * call-dense driver functions.  SpillNearGpr = 16 keeps the rule to amd64
 * (14 allocatable): on an Apple M4 (28) it made the Ed25519 field
 * multiplication 3.0% and signing 1.8% slower (stack loads in fe_mul 32 ->
 * 59), for no gain on SHA-256 or PBKDF2 beyond what the rotate fusion gives.
 */
enum {
	SpillNearIns = 128,
	SpillNearGpr = 16,
};
static THREAD int *nu_pos;          /* index in the block of the nearest later use */
static THREAD uint32_t *nu_stamp;   /* nu_gen of the block nu_pos was set in */
static THREAD uint32_t nu_gen;
static THREAD int nu_order;         /* comparing inside one instruction's eviction */

static inline uint
nextuse(int t)
{
	return nu_stamp[t] == nu_gen ? (uint)nu_pos[t] : UINT_MAX;
}

static inline void
nu_note(Ref r, int pos)
{
	if (rtype(r) == RTmp && r.val >= Tmp0) {
		nu_pos[r.val] = pos;
		nu_stamp[r.val] = nu_gen;
	}
}

static void
nu_args(Fn *fn, Ins *i, int pos)
{
	int n;
	Mem *m;

	for (n=0; n<2; n++)
		if (rtype(i->arg[n]) == RMem) {
			m = &fn->mem[i->arg[n].val];
			nu_note(m->base, pos);
			nu_note(m->index, pos);
		} else
			nu_note(i->arg[n], pos);
}

static int
tcmp0(const void *pa, const void *pb)
{
	int ta, tb;
	uint ca, cb;

	ta = *(const int *)pa;
	tb = *(const int *)pb;
	ca = tmp[ta].cost;
	cb = tmp[tb].cost;
	if (ca != cb)
		return (cb < ca) ? -1 : 1;
	return (ta > tb) - (ta < tb);
}

static int
tcmp_fav(const void *pa, const void *pb)
{
	int ta = *(const int *)pa;
	int tb = *(const int *)pb;
	int c = (fav_mark[tb] == fav_gen) - (fav_mark[ta] == fav_gen);
	return c ? c : tcmp0(pa, pb);
}

/* tcmp_fav, then next use within the block, then tcmp0 (see nu_pos) */
static int
tcmp_fav_near(const void *pa, const void *pb)
{
	int ta = *(const int *)pa;
	int tb = *(const int *)pb;
	int c = (fav_mark[tb] == fav_gen) - (fav_mark[ta] == fav_gen);
	uint na, nb;

	if (c)
		return c;
	na = nextuse(ta);
	nb = nextuse(tb);
	if (na != nb)
		return (na < nb) ? -1 : 1;
	return tcmp0(pa, pb);
}

static Ref
slot(int t)
{
	int s;

	assert(t >= Tmp0 && "cannot spill register");
	s = tmp[t].slot;
	if (s == -1 && tmp[t].field)
		/* GCC's reload has such a value in its reg_equiv_memory_loc */
		s = tmp[t].slot = tmp[t].field;
	if (s == -1) {
		/* specific to NAlign == 3 */
		/* nice logic to pack stack slots
		 * on demand, there can be only
		 * one hole and slot4 points to it
		 *
		 * invariant: slot4 <= slot8
		 */
		if (tmp[t].cls == Kv) {
			s = slot8;
			if (slot4 == slot8)
				slot4 += 4;
			slot8 += 4;
		} else if (KWIDE(tmp[t].cls)) {
			s = slot8;
			if (slot4 == slot8)
				slot4 += 2;
			slot8 += 2;
		} else {
			s = slot4;
			if (slot4 == slot8) {
				slot8 += 2;
				slot4 += 1;
			} else
				slot4 = slot8;
		}
		s += locs;
		tmp[t].slot = s;
	}
	return SLOT(s);
}

static inline void
v_clear(BSet *v)
{
	v->t[0] = 0;
	for (int i=0; i<v_n; i++) {
		int t = v_list[i];
		bsclr(v, t);
		v_pos[t] = -1;
	}
	v_n = 0;
	v_tcnt[0] = 0;
	v_tcnt[1] = 0;
}

static inline void
v_add(BSet *v, int t)
{
	if (t < Tmp0) {
		v->t[0] |= BIT(t);
		return;
	}
	if (v_pos[t] < 0) {
		bsset(v, t);
		v_pos[t] = v_n;
		v_list[v_n++] = t;
		v_tcnt[KBASE(tmp[t].cls)]++;
	}
}

static inline void
v_del(BSet *v, int t)
{
	if (t < Tmp0) {
		v->t[0] &= ~BIT(t);
		return;
	}
	int p = v_pos[t];
	if (p >= 0) {
		bsclr(v, t);
		int last = v_list[--v_n];
		v_list[p] = last;
		v_pos[last] = p;
		v_pos[t] = -1;
		v_tcnt[KBASE(tmp[t].cls)]--;
	}
}

static inline int
v_fits(BSet *v, int kg, int kf)
{
	int gpr = (int)bs_popcnt(v->t[0] & mask0_w0) + v_tcnt[0];
	int fpr = (int)bs_popcnt(v->t[0] & mask1_w0) + v_tcnt[1];
	return gpr <= kg && fpr <= kf;
}

static inline void
sort_ints_asc(int *a, int n)
{
	for (int i=1; i<n; i++) {
		int x = a[i];
		int j = i - 1;
		while (j >= 0 && a[j] > x) {
			a[j+1] = a[j];
			j--;
		}
		a[j+1] = x;
	}
}

static void
save_compact_v(BSet *v, int **out_t, int *out_n, bits *out_r)
{
	*out_r = v->t[0];
	*out_n = v_n;
	if (v_n > 0) {
		int *arr = alloc((size_t)v_n * sizeof *arr);
		memcpy(arr, v_list, (size_t)v_n * sizeof *arr);
		sort_ints_asc(arr, v_n);
		*out_t = arr;
	} else {
		*out_t = 0;
	}
}

/* Adds at most k of the nt temporaries in tarr0 to v, those with the
 * largest spill cost, and gives slots to the others. */
static void
keep(BSet *v, int nt, int k)
{
	int i;

	if (nt > k && nt > 1)
		qsort(tarr0, nt, sizeof tarr0[0], tcmp0);
	for (i=0; i<nt; i++)
		if (i < k)
			v_add(v, tarr0[i]);
		else
			slot(tarr0[i]);
}

/* puts the temporaries of class k into tarr0, in their order, but for those
 * with a slot if they are to have none */
static int
members(PWord *w, uint nw, int k, int noslot)
{
	bits b;
	uint i;
	int n, t;

	for (n=0, i=0; i<nw; i++)
		n += bs_popcnt(w[i].b);
	ensure_tarr(n);
	for (n=0, i=0; i<nw; i++)
		for (b=w[i].b; b; b&=b-1) {
			t = w[i].w*NBit + bs_firstbit(b);
			if (KBASE(tmp[t].cls) == k)
			if (!noslot || tmp[t].slot == -1)
				tarr0[n++] = t;
		}
	return n;
}

/* The temporaries in registers at the end of a block that goes back to hd:
 * those that hd's loop names come before those that only live through it.
 * cost: O(what the loop names, and the temporaries without a slot) */
static void
backedge(BSet *v, Blk *b, Blk *hd, int clob, PWord *w)
{
	int j, k, n, lim, nreg, nu;

	v->t[0] |= T.rglob; /* don't spill registers */
	for (k=0; k<2; k++) {
		nreg = bs_popcnt(T.rglob & (k ? mask1_w0 : mask0_w0));
		n = k ? T.nfpr : T.ngpr - clob;
		nu = members(w, pswords(b->out, hd->gen, PAnd, w), k, 0);
		if (nu + nreg >= n) {
			keep(v, nu, n - nreg);
			continue;
		}
		keep(v, nu, nu);
		j = (b->out ? (int)b->out->n[k] : 0) - nu; /* live through */
		lim = n - (hd->nlive[k] - j);
		if (k == 0 && hd->loopcall) {
			n = T.ngpr - T.nrsave[0] - clob - nreg - nu;
			if (n < lim)
				lim = n;
		}
		/* Do not pull already-spilled live-through
		 * temps (unused in loop hd) back into regs. */
		keep(v, members(w, pswords(b->out, hd->gen, PTodo, w), k, 1), lim);
	}
}

/* Gives a slot to each temporary of s that is not in v.  A tree whose members
 * all have one is done, for each set that it is part of, so the walks over
 * the sets of all blocks are O(their nodes). */
static int
slotrest(PSet *s, BSet *v)
{
	bits b;
	int t, all;

	if (!s || s->done)
		return 1;
	if (s->leaf) {
		all = 1;
		for (b=s->u.b; b; b&=b-1) {
			t = s->key*NBit + bs_firstbit(b);
			if (!bshas(v, t))
				slot(t);
			else if (tmp[t].slot == -1)
				all = 0;
		}
	} else {
		all = slotrest(s->u.kid[0], v);
		all &= slotrest(s->u.kid[1], v);
	}
	s->done = all;
	return all;
}

/* Fast O(|v|) limit2 over tracked active set v.
 * Preserves exact slot() allocation order (GPR class then FPR class, sorted
 * by tcmp0/tcmp_fav) and optionally records evicted temps in ev_out. */
static void
limit2_v(BSet *v, int k1, int k2, int use_fav, int *ev_out, int ev_cap, int *nev_out)
{
	int gpr_regs = (int)bs_popcnt(v->t[0] & mask0_w0);
	int fpr_regs = (int)bs_popcnt(v->t[0] & mask1_w0);
	int lim0 = (T.ngpr - k1) - gpr_regs;
	int lim1 = (T.nfpr - k2) - fpr_regs;
	int over0 = v_tcnt[0] > lim0;
	int over1 = v_tcnt[1] > lim1;

	if (!over0 && !over1)
		return;
	if (lim0 < 0)
		lim0 = 0;
	if (lim1 < 0)
		lim1 = 0;

	ensure_tarr(v_n);
	int n0 = 0, n1 = 0;
	for (int i=0; i<v_n; i++) {
		int t = v_list[i];
		if (KBASE(tmp[t].cls) == 0) {
			if (over0)
				tarr0[n0++] = t;
		} else {
			if (over1)
				tarr1[n1++] = t;
		}
	}

	int (*cmp)(const void *, const void *) =
		use_fav ? (nu_order ? tcmp_fav_near : tcmp_fav) : tcmp0;
	if (over0) {
		if (n0 > 1)
			qsort(tarr0, n0, sizeof tarr0[0], cmp);
		for (int i=lim0; i<n0; i++) {
			int t = tarr0[i];
			slot(t);
			v_del(v, t);
			if (ev_out) {
				assert(*nev_out < ev_cap);
				ev_out[(*nev_out)++] = t;
			}
		}
	}
	if (over1) {
		if (n1 > 1)
			qsort(tarr1, n1, sizeof tarr1[0], cmp);
		for (int i=lim1; i<n1; i++) {
			int t = tarr1[i];
			slot(t);
			v_del(v, t);
			if (ev_out) {
				assert(*nev_out < ev_cap);
				ev_out[(*nev_out)++] = t;
			}
		}
	}
}

/* Evicts the vectors that live across a call from a callee that keeps
 * only half of each (AAPCS64 keeps the low 64 bits of v8-v15), so that
 * no register holds one there. cost: O(|v|), as sethint_v at each call */
static void
halve_v(BSet *v, int *ev, int *nev)
{
	int i, n, t;

	n = 0;
	for (i=0; i<v_n; i++)
		if (tmp[v_list[i]].cls == Kv)
			ev[n++] = v_list[i];
	sort_ints_asc(ev, n);
	for (i=0; i<n; i++) {
		t = ev[i];
		slot(t);
		v_del(v, t);
	}
	*nev = n;
}

static inline void
sethint_v(bits r)
{
	/* T.rglob registers are globally occupied in cur_rmask and never allocated;
	 * skipping pure T.rglob avoids touching all live temps on >95% of insns. */
	bits rr = r & ~T.rglob;
	if (!rr)
		return;
	for (int i=0; i<v_n; i++)
		tmp[phicls(v_list[i], tmp)].hint.m |= rr;
}

static inline void
emit_reloads_sorted(int *ev, int nev)
{
	if (nev <= 0)
		return;
	if (nev > 1)
		sort_ints_asc(ev, nev);
	for (int i=0; i<nev; i++) {
		int t = ev[i];
		if (t >= Tmp0)
			emit(Oload, tmp[t].cls, TMP(t), slot(t), R);
	}
}

static inline void
store(Ref r, int s)
{
	if (s != -1 && !isfield(SLOT(s)))
		emit(Ostorew + tmp[r.val].cls, 0, R, r, SLOT(s));
}

static inline int
regcpy(Ins *i)
{
	return i->op == Ocopy && isreg(i->arg[0]);
}

static Ins *
dopm(Blk *b, Ins *i, BSet *v)
{
	int n, t;
	Ins *i1;
	bits r;
	int ev_buf[256];
	int *ev = ev_buf;
	int ev_cap = (int)(sizeof ev_buf / sizeof ev_buf[0]);
	int nev = 0;

	i1 = ++i;
	do {
		i--;
		t = i->to.val;
		if (!req(i->to, R))
		if (bshas(v, t)) {
			v_del(v, t);
			store(i->to, tmp[t].slot);
		}
		v_add(v, i->arg[0].val);
	} while (i != b->ins && regcpy(i-1));
	if (v_n > ev_cap) {
		ev_cap = v_n;
		ev = alloc((size_t)ev_cap * sizeof *ev);
	}
	if (i != b->ins && (i-1)->op == Ocall) {
		v->t[0] &= ~T.retregs((i-1)->arg[1], 0);
		if (T.halfv)
			halve_v(v, ev, &nev);
		limit2_v(v, T.nrsave[0], T.nrsave[1], 0, ev, ev_cap, &nev);
		for (n=0, r=0; T.rsave[n]>=0; n++)
			r |= BIT(T.rsave[n]);
		v->t[0] |= T.argregs((i-1)->arg[1], 0);
	} else {
		limit2_v(v, 0, 0, 0, ev, ev_cap, &nev);
		r = v->t[0];
	}
	sethint_v(r);
	emit_reloads_sorted(ev, nev);
	do
		emiti(*--i1);
	while (i1 != i);
	return i;
}

static void
merge_succ_compact(BSet *v, Blk *bu, Blk *bv, int is_first, uint32_t prev_gen)
{
	Phi *p;
	uint a;
	int keep_all = (bu->loop <= bv->loop);

	v->t[0] |= bv->livein_r;
	for (int k=0; k<bv->nlivein_t; k++) {
		int t = bv->livein_t[k];
		if (is_first || fav_mark[t] == prev_gen)
			fav_mark[t] = fav_gen;
		if (keep_all || tmp[t].slot == -1)
			v_add(v, t);
	}
	for (p=bv->phi; p; p=p->link)
		for (a=0; a<p->narg; a++)
			if (p->blk[a] == bu && rtype(p->arg[a]) == RTmp) {
				int t = p->arg[a].val;
				if (t < Tmp0) {
					v->t[0] |= BIT(t);
				} else {
					if (is_first || fav_mark[t] == prev_gen)
						fav_mark[t] = fav_gen;
					if (keep_all || tmp[t].slot == -1)
						v_add(v, t);
				}
			}
}

/* spill code insertion
 * requires spill costs, rpo, liveness
 *
 * Note: this populates each block's compact post-spill liveout_t/livein_t
 * for rega().
 */
void
spill(Fn *fn)
{
	Blk *b, *s1, *s2, *hd, **bp;
	int j, t, ntmp, lvarg[2];
	int preferred[5], np, pi;
	uint n;
	BSet v[1];
	PWord *w;
	Ins *i;
	Phi *p;
	Mem *m;
	bits r;

	tmp = fn->tmp;
	ntmp = fn->ntmp;
	bsinit(v, ntmp);
	w = alloc(v->nt * sizeof w[0]);
	locs = fn->firstspill = fn->slot;
	slot4 = 0;
	slot8 = 0;
	/* the other registers count as general ones */
	mask1_w0 = (BIT(T.nfpr) - 1) << T.fpr0;
	mask0_w0 = ~mask1_w0;

	v_list = alloc((size_t)(ntmp ? ntmp : 1) * sizeof *v_list);
	v_pos = alloc((size_t)(ntmp ? ntmp : 1) * sizeof *v_pos);
	memset(v_pos, -1, (size_t)(ntmp ? ntmp : 1) * sizeof *v_pos);
	v_n = 0;
	v_tcnt[0] = 0;
	v_tcnt[1] = 0;
	fav_mark = alloc((size_t)(ntmp ? ntmp : 1) * sizeof *fav_mark);
	fav_gen = 0;
	nu_pos = 0;   /* allocated on the first eviction that needs it */
	nu_stamp = 0;
	nu_gen = 0;
	nu_order = 0;

	for (bp=&fn->rpo[fn->nblk]; bp!=fn->rpo;) {
		b = *--bp;
		/* invariant: all blocks with bigger rpo got
		 * their livein_t/livein_r updated. */

		/* 1. find temporaries in registers at
		 * the end of the block (put them in v) */
		curi = 0;
		s1 = b->s1;
		s2 = b->s2;
		hd = 0;
		if (s1 && s1->id <= b->id)
			hd = s1;
		if (s2 && s2->id <= b->id)
		if (!hd || s2->id >= hd->id)
			hd = s2;
		if (b->jmp.type == Jjtbl) {
			uint32_t jk;
			for (jk = 0; jk < b->njtbl; jk++)
				if (b->jtbl[jk]->id <= b->id)
				if (!hd || b->jtbl[jk]->id >= hd->id)
					hd = b->jtbl[jk];
		}
		int clob = (b->jmp.type == Jjtbl) ? T.njtblclob : 0;
		v_clear(v);
		if (hd) {
			/* back-edge */
			backedge(v, b, hd, clob, w);
		} else if (s1) {
			/* avoid reloading temporaries
			 * in the middle of loops */
			fav_gen++;
			merge_succ_compact(v, b, s1, 1, 0);
			if (s2) {
				uint32_t pg = fav_gen++;
				merge_succ_compact(v, b, s2, 0, pg);
			}
			if (b->jmp.type == Jjtbl) {
				uint32_t jk;
				for (jk = 0; jk < b->njtbl; jk++) {
					uint32_t pg = fav_gen++;
					merge_succ_compact(v, b, b->jtbl[jk], 0, pg);
				}
			}
			limit2_v(v, clob, 0, 1, NULL, 0, NULL);
		} else {
			assert(!b->out);
			v->t[0] = T.rglob;
			if (rtype(b->jmp.arg) == RCall)
				v->t[0] |= T.retregs(b->jmp.arg, 0);
		}
		if (rtype(b->jmp.arg) == RTmp) {
			t = b->jmp.arg.val;
			assert(KBASE(tmp[t].cls) == 0);
			v_add(v, t);
			limit2_v(v, clob, 0, 0, NULL, 0, NULL);
			if (!bshas(v, t))
				b->jmp.arg = slot(t);
		}
		if (b->jmp.type == Jjtbl && T.jtblclob)
			sethint_v(T.jtblclob);
		slotrest(b->out, v);
		save_compact_v(v, &b->liveout_t, &b->nliveout_t, &b->liveout_r);

		/* 2. process the block instructions */
		curi = &insb[NIns];
		int near = T.ngpr <= SpillNearGpr
			&& (b->loop > 1 || b->nins >= SpillNearIns);
		/* next uses are only recorded once the block first needs an
		 * eviction (catching up on the instructions already passed), so
		 * blocks that never overflow pay nothing */
		int nu_live = 0;
		nu_gen++;
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			i--;
			if (nu_live)
				nu_args(fn, i, (int)(i - b->ins));
			if (regcpy(i)) {
				i = dopm(b, i, v);
				continue;
			}
			np = 0;
			if (!req(i->to, R)) {
				assert(rtype(i->to) == RTmp);
				t = i->to.val;
				if (bshas(v, t))
					v_del(v, t);
				else if (t >= Tmp0 && tmp[t].field)
					/* each use reads it again */
					continue;
				else {
					/* make sure we have a reg
					 * for the result */
					assert(t >= Tmp0 && "dead reg");
					v_add(v, t);
					preferred[np++] = t;
				}
			}
			j = T.memargs(i->op);
			for (n=0; n<2; n++)
				if (rtype(i->arg[n]) == RMem)
					j--;
			for (n=0; n<2; n++)
				switch (rtype(i->arg[n])) {
				case RMem:
					t = i->arg[n].val;
					m = &fn->mem[t];
					if (rtype(m->base) == RTmp) {
						v_add(v, m->base.val);
						preferred[np++] = m->base.val;
					}
					if (rtype(m->index) == RTmp) {
						v_add(v, m->index.val);
						preferred[np++] = m->index.val;
					}
					break;
				case RTmp:
					t = i->arg[n].val;
					lvarg[n] = bshas(v, t);
					v_add(v, t);
					if (j-- <= 0)
						preferred[np++] = t;
					break;
				}
			if (!v_fits(v, T.ngpr, T.nfpr)) {
				int ev[32];
				int nev = 0;
				if (near && !nu_live) {
					Ins *k;
					if (!nu_pos) {
						nu_pos = alloc((size_t)ntmp * sizeof *nu_pos);
						nu_stamp = alloc((size_t)ntmp * sizeof *nu_stamp);
						memset(nu_stamp, 0, (size_t)ntmp * sizeof *nu_stamp);
					}
					for (k=&b->ins[b->nins]; k!=i;) {
						k--;
						nu_args(fn, k, (int)(k - b->ins));
					}
					nu_live = 1;
				}
				fav_gen++;
				for (pi=0; pi<np; pi++)
					if (preferred[pi] >= Tmp0)
						fav_mark[preferred[pi]] = fav_gen;
				nu_order = near;
				limit2_v(v, 0, 0, 1, ev, (int)(sizeof ev / sizeof ev[0]), &nev);
				nu_order = 0;
				for (n=0; n<2; n++)
					if (rtype(i->arg[n]) == RTmp) {
						t = i->arg[n].val;
						if (!bshas(v, t)) {
							/* do not reload if the
							 * argument is dead
							 */
							if (!lvarg[n]) {
								for (int ei=0; ei<nev; ei++)
									if (ev[ei] == t)
										ev[ei] = -1;
							}
							i->arg[n] = slot(t);
						}
					}
				emit_reloads_sorted(ev, nev);
			}
			if (!req(i->to, R)) {
				t = i->to.val;
				store(i->to, tmp[t].slot);
				if (t >= Tmp0)
					/* in case i->to was a
					 * dead temporary */
					v_del(v, t);
			}
			emiti(*i);
			r = v->t[0]; /* Tmp0 is NBit */
			if (r)
				sethint_v(r);
		}
		if (b == fn->start)
			assert(v->t[0] == (T.rglob | fn->reg));
		else
			assert(v->t[0] == T.rglob);

		for (p=b->phi; p; p=p->link) {
			assert(rtype(p->to) == RTmp);
			t = p->to.val;
			if (bshas(v, t)) {
				v_del(v, t);
				store(p->to, tmp[t].slot);
			} else if (pshas(b->in, t))
				/* only if the phi is live */
				p->to = slot(p->to.val);
		}
		save_compact_v(v, &b->livein_t, &b->nlivein_t, &b->livein_r);
		idup(b, curi, &insb[NIns]-curi);
	}

	/* align the locals to a 16 byte boundary */
	/* specific to NAlign == 3 */
	slot8 += slot8 & 3;
	fn->slot += slot8;

	if (debug['S']) {
		fprintf(stderr, "\n> Block information:\n");
		for (b=fn->start; b; b=b->link) {
			fprintf(stderr, "\t%-10s (% 5d) ", b->name, b->loop);
			for (j=0; j<b->nliveout_t; j++)
				fprintf(stderr, " %s", tmp[b->liveout_t[j]].name);
			fprintf(stderr, "\n");
		}
		fprintf(stderr, "\n> After spilling:\n");
		printfn(fn, stderr);
	}
}
