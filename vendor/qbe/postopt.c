#include "all.h"

/* =========================================================================
 * Post-rega dead two-step reload fusion + spill-slot liveness graph coloring
 * and hot-slot short-displacement layout.
 * ========================================================================= */

static int
ins_reads_physreg(Fn *fn, Ins *ins, int r)
{
	int n;
	Mem *m;

	if (ins->op == Oxidiv || ins->op == Oxdiv
	|| ins->op == Oximul || ins->op == Oxmul)
		return 1;
	for (n = 0; n < 2; n++) {
		if (isreg(ins->arg[n]) && (int)ins->arg[n].val == r)
			return 1;
		if (rtype(ins->arg[n]) == RMem) {
			m = &fn->mem[ins->arg[n].val];
			if ((isreg(m->base) && (int)m->base.val == r)
			|| (isreg(m->index) && (int)m->index.val == r))
				return 1;
		}
	}
	if (ins->op == Ocall) {
		if (rtype(ins->arg[1]) != RCall)
			return 1;
		if (T.argregs(ins->arg[1], 0) & BIT(r))
			return 1;
	}
	return 0;
}

static void
fuse_dead_reloads(Fn *fn)
{
	bits rsave_mask;
	uint bi, k, k1, j;
	int n, r, dead;
	Blk *b;
	Ins *i0, *i1, *ins;

	rsave_mask = 0;
	for (n = 0; T.rsave[n] >= 0; n++)
		rsave_mask |= BIT(T.rsave[n]);

	for (bi = 0; bi < fn->nblk; bi++) {
		b = fn->rpo[bi];
		for (k = 0; k + 1 < b->nins; k++) {
		retry_k:
			i0 = &b->ins[k];
			if ((i0->op != Oload && i0->op != Ocopy)
			|| !isreg(i0->to)
			|| (T.rglob & BIT(i0->to.val))
			|| rtype(i0->arg[0]) != RSlot)
				continue;

			for (k1 = k + 1; k1 < b->nins; k1++) {
				if (b->ins[k1].op != Onop && b->ins[k1].op != Odbgloc)
					break;
			}
			if (k1 >= b->nins)
				continue;

			i1 = &b->ins[k1];
			if (i1->op != Ocopy
			|| !isreg(i1->to)
			|| (T.rglob & BIT(i1->to.val))
			|| !req(i1->arg[0], i0->to)
			|| req(i1->to, i0->to)
			|| i1->cls != i0->cls)
				continue;

			r = (int)i0->to.val;
			dead = 0;
			for (j = k1 + 1; j < b->nins; j++) {
				ins = &b->ins[j];
				if (ins->op == Onop || ins->op == Odbgloc)
					continue;
				if (ins_reads_physreg(fn, ins, r))
					break;
				if (isreg(ins->to) && (int)ins->to.val == r) {
					dead = 1;
					break;
				}
				if (ins->op == Ocall && (rsave_mask & BIT(r))) {
					dead = 1;
					break;
				}
			}
			if (dead) {
				i0->to = i1->to;
				*i1 = (Ins){.op = Onop};
				/* Re-inspect i0 in case of a chained dead copy. */
				goto retry_k;
			}
		}
	}
}

static THREAD const uint32_t *cs_sort_freq;
static THREAD const uint8_t *cs_sort_units;
static THREAD const int *cs_sort_tie;

static int
cs_cmp_desc(const void *pa, const void *pb)
{
	int a = *(const int *)pa;
	int b = *(const int *)pb;

	if (cs_sort_freq[a] != cs_sort_freq[b])
		return cs_sort_freq[a] > cs_sort_freq[b] ? -1 : 1;
	if (cs_sort_units[a] != cs_sort_units[b])
		return cs_sort_units[a] > cs_sort_units[b] ? -1 : 1;
	if (cs_sort_tie)
		return (cs_sort_tie[a] > cs_sort_tie[b]) - (cs_sort_tie[a] < cs_sort_tie[b]);
	return (a > b) - (a < b);
}

static inline uint32_t
cs_sat_add(uint32_t a, uint32_t b)
{
	return (UINT32_MAX - a < b) ? UINT32_MAX : (a + b);
}

static int
cs_record_slot(int s, int units, uint32_t weight, int base, int range,
	uint8_t *slot_units, uint32_t *slot_freq, uint32_t *slot_refs)
{
	int off;

	if (s < base)
		return 1;
	off = s - base;
	if (off >= range)
		return 0;
	if (units != 1 && units != 2)
		return 0;
	/* All QBE targets are little-endian: a 4-byte read of an 8-byte spill
	 * slot reads its low 4 bytes at the same base slot. Promote to the max
	 * observed width (overlap with off+1 is still rejected below, and only
	 * full-width writes kill the slot in liveness). */
	if ((uint8_t)units > slot_units[off])
		slot_units[off] = (uint8_t)units;
	slot_freq[off] = cs_sat_add(slot_freq[off], weight);
	slot_refs[off] = cs_sat_add(slot_refs[off], 1U);
	return 1;
}

/* Swaps the rows and the columns of 64 by 64 bits (Hacker's Delight, 7-3). */
static void
cs_transpose64(uint64_t *a)
{
	uint64_t m, t;
	int j, k;

	m = 0xffffffff;
	for (j = 32; j; j >>= 1, m ^= m << j)
		for (k = 0; k < 64; k = ((k | j) + 1) & ~j) {
			t = ((a[k] >> j) ^ a[k | j]) & m;
			a[k | j] ^= t;
			a[k] ^= t << j;
		}
}

/* Adds to each row v of `to` the rows of `from` that have v. */
static void
cs_transposed(uint64_t *to, const uint64_t *from, int n, int nto, int nwords)
{
	uint64_t a[64], any, row;
	int id, v, w, k, m;

	if (nwords == 1) {
		for (id = 0; id < n; id++)
			for (row = from[id]; row; row &= row - 1)
				to[bs_firstbit(row)] |= 1ULL << id;
		return;
	}
	for (id = 0; id < n; id += 64) {
		m = n - id < 64 ? n - id : 64;
		for (w = 0; w < nwords; w++) {
			any = 0;
			for (k = 0; k < m; k++)
				any |= a[k] = from[(size_t)(id + k) * (size_t)nwords + w];
			if (!any)
				continue;
			for (; k < 64; k++)
				a[k] = 0;
			cs_transpose64(a);
			v = w * 64;
			for (k = 0; k < 64 && v + k < nto; k++)
				to[(size_t)(v + k) * (size_t)nwords + id / 64] |= a[k];
		}
	}
}

static void
cs_add_conflict(uint64_t *adj, int nwords, int u, const uint64_t *live)
{
	uint64_t *row = adj + (size_t)u * (size_t)nwords;
	int w;

	for (w = 0; w < nwords; w++)
		row[w] |= live[w];
}

typedef struct PackItem PackItem;
struct PackItem {
	int kind; /* 0 = alloc, 1 = spill color */
	int idx;
	int sz;
	int align;
	uint32_t refs;   /* static instruction reference count */
	uint32_t weight; /* loop-weighted reference count */
	int tie;
};

static int
cs_pack_cmp(const void *pa, const void *pb)
{
	const PackItem *a = (const PackItem *)pa;
	const PackItem *b = (const PackItem *)pb;
	int a_big = (a->sz > 32);
	int b_big = (b->sz > 32);
	uint64_t lhs, rhs;

	/* Objects > 128B cannot fit inside [-128, -1](%rbp); never let them
	 * block smaller objects from using the disp8 window. */
	if (a_big != b_big)
		return a_big ? 1 : -1;
	lhs = (uint64_t)a->refs * (uint64_t)b->sz;
	rhs = (uint64_t)b->refs * (uint64_t)a->sz;
	if (lhs != rhs)
		return lhs > rhs ? -1 : 1;
	lhs = (uint64_t)a->weight * (uint64_t)b->sz;
	rhs = (uint64_t)b->weight * (uint64_t)a->sz;
	if (lhs != rhs)
		return lhs > rhs ? -1 : 1;
	if (a->sz != b->sz)
		return a->sz < b->sz ? -1 : 1;
	if (a->refs != b->refs)
		return a->refs > b->refs ? -1 : 1;
	return (a->tie > b->tie) - (a->tie < b->tie);
}

static inline void
cs_touch_alloc(Ref r, uint32_t bw, int base, const int *alloc_owner,
	uint32_t *alloc_refs, uint32_t *alloc_freq, int *do_alloc)
{
	int s, ai;

	if (!*do_alloc || rtype(r) != RSlot)
		return;
	s = rsval(r);
	if (s < 0 || s >= base)
		return;
	ai = alloc_owner[s];
	if (ai < 0) {
		*do_alloc = 0;
		return;
	}
	alloc_refs[ai] = cs_sat_add(alloc_refs[ai], 1U);
	alloc_freq[ai] = cs_sat_add(alloc_freq[ai], bw);
}

static int
cs_pack_unified(const PackItem *items, int nitems, int *item_off)
{
	enum { MaxHoles = 64 };
	struct { int s, e; } holes[MaxHoles];
	int nholes = 0;
	int cur = 0;
	int pass, idx;

	for (idx = 0; idx < nitems; idx++)
		item_off[idx] = -1;

	/* Pass 0: greedily fill the 128B (32-unit) disp8 window with the
	 * densest items that fit completely inside [0, 32).
	 * Pass 1: pack all remaining items compactly with hole reuse. */
	for (pass = 0; pass < 2; pass++) {
		for (idx = 0; idx < nitems; idx++) {
			int sz, align, placed;

			if (item_off[idx] >= 0)
				continue;
			sz = items[idx].sz;
			align = items[idx].align;
			if (pass == 0 && sz > 32)
				continue;
			placed = -1;

			/* Holes are only created by align padding (width 1..3 units). */
			if (sz <= 3 && nholes > 0) {
				int hi;
				for (hi = 0; hi < nholes; hi++) {
					int hs = holes[hi].s;
					int he = holes[hi].e;
					int a = (hs + align - 1) & ~(align - 1);
					if (a + sz <= he) {
						placed = a;
						if (a > hs && a + sz < he) {
							holes[hi].e = a;
							if (nholes < MaxHoles) {
								holes[nholes].s = a + sz;
								holes[nholes].e = he;
								nholes++;
							}
						} else if (a > hs) {
							holes[hi].e = a;
						} else if (a + sz < he) {
							holes[hi].s = a + sz;
						} else {
							int mj;
							for (mj = hi + 1; mj < nholes; mj++)
								holes[mj - 1] = holes[mj];
							nholes--;
						}
						break;
					}
				}
			}
			if (placed < 0) {
				int a = (cur + align - 1) & ~(align - 1);
				if (pass == 0 && a + sz > 32)
					continue;
				if (a > cur && nholes < MaxHoles) {
					holes[nholes].s = cur;
					holes[nholes].e = a;
					nholes++;
				}
				placed = a;
				cur = a + sz;
			}
			item_off[idx] = placed;
		}
	}
	return cur;
}

static inline int
cs_spill(Ref r, int base)
{
	return rtype(r) == RSlot && rsval(r) >= base;
}

/* The pre-scan has validated all spill references. A partial write
 * conflicts with live slots but cannot kill the previous value. */
static inline int
cs_write(Ins *i, int base, const int *s2id, const uint8_t *units, int *full)
{
	int d;

	if (isstore(i->op) && cs_spill(i->arg[1], base)) {
		d = s2id[rsval(i->arg[1]) - base];
		*full = storesz(i) == units[d] * 4;
	} else if (i->op == Ocopy && cs_spill(i->to, base)) {
		d = s2id[rsval(i->to) - base];
		*full = (KWIDE(i->cls) ? 2 : 1) == units[d];
	} else
		return -1;
	return d;
}

/* The slot whose value i copies to another slot, or -1. */
static inline int
cs_copied(Ins *i, int base, const int *s2id, const uint8_t *units)
{
	int d, u;

	if (i->op != Ocopy || !cs_spill(i->to, base) || !cs_spill(i->arg[0], base))
		return -1;
	d = s2id[rsval(i->to) - base];
	u = s2id[rsval(i->arg[0]) - base];
	return d != u && units[d] == units[u]
		&& (KWIDE(i->cls) ? 2 : 1) == units[d] ? u : -1;
}

typedef struct SlotCopy SlotCopy;
struct SlotCopy {
	int to, from;
	uint32_t freq;
};

static int
cs_cmp_copy(const void *pa, const void *pb)
{
	const SlotCopy *a = pa, *b = pb;

	if (a->freq != b->freq)
		return a->freq > b->freq ? -1 : 1;
	if (a->to != b->to)
		return a->to < b->to ? -1 : 1;
	return (a->from > b->from) - (a->from < b->from);
}

/* Gives slots that are copied to each other one place, the copies that run
 * most first, unless they hold two values at once.  A phi of values that are
 * all spilled is then no copy.  Merged slots have the id rep[id]. */
static void
cs_coalesce(Fn *fn, int base, const uint8_t *touch, const int *s2id,
	const uint8_t *units, int nsp, int nwords, uint64_t *adj,
	uint32_t *freq, uint32_t *refs, int *rep)
{
	SlotCopy *copy;
	uint64_t *into, *from, bits_w;
	uint bi, k;
	Blk *b;
	Ins *i;
	int n, m, u, v, w, bit;

	for (u = 0; u < nsp; u++)
		rep[u] = u;
	n = 0;
	copy = vnew(0, sizeof copy[0], PFn);
	for (bi = 0; bi < fn->nblk; bi++) {
		if (!(touch[bi] & 1))
			continue;
		b = fn->rpo[bi];
		for (k = 0; k < b->nins; k++) {
			i = &b->ins[k];
			if (i->op != Ocopy || (u = cs_copied(i, base, s2id, units)) < 0)
				continue;
			vgrow(&copy, ++n);
			copy[n-1].to = s2id[rsval(i->to) - base];
			copy[n-1].from = u;
			copy[n-1].freq = b->loop > 0 ? (uint32_t)b->loop : 1U;
		}
	}
	if (n > 1)
		qsort(copy, n, sizeof copy[0], cs_cmp_copy);
	for (m = 0; m < n; m++) {
		for (u = copy[m].to; rep[u] != u; u = rep[u])
			rep[u] = rep[rep[u]];
		for (v = copy[m].from; rep[v] != v; v = rep[v])
			rep[v] = rep[rep[v]];
		into = adj + (size_t)u * (size_t)nwords;
		from = adj + (size_t)v * (size_t)nwords;
		if (u == v || into[v / 64] >> (v % 64) & 1)
			continue;
		rep[v] = u;
		freq[u] = cs_sat_add(freq[u], freq[v]);
		refs[u] = cs_sat_add(refs[u], refs[v]);
		for (w = 0; w < nwords; w++) {
			into[w] |= from[w];
			for (bits_w = from[w]; bits_w; bits_w &= bits_w - 1) {
				bit = w * 64 + bs_firstbit(bits_w);
				adj[(size_t)bit * (size_t)nwords + u / 64]
					|= 1ULL << (u % 64);
			}
		}
	}
	for (u = 0; u < nsp; u++) {
		for (v = u; rep[v] != v; v = rep[v])
			;
		rep[u] = v;
	}
}

static inline void
cs_use(int u, uint64_t *use, const uint64_t *def, int *lo, int *hi)
{
	int w = u / 64;
	uint64_t bit = 1ULL << (u % 64);

	if (!lo) {
		use[0] |= bit & ~def[0];
		return;
	}
	if (!(def[w] & bit)) {
		use[w] |= bit;
		if (w < *lo) *lo = w;
		if (w > *hi) *hi = w;
	}
}

/* Single-word sets need no sparse word bounds. */
static inline void
cs_use_def(Blk *b, int base, const int *s2id, const uint8_t *units,
	uint64_t *use, uint64_t *def, int *lo, int *hi)
{
	for (uint k = 0; k < b->nins; k++) {
		Ins *i = &b->ins[k];
		int d, full;

		if (i->op == Onop || i->op == Odbgloc)
			continue;
		if (rtype(i->to) != RSlot && rtype(i->arg[0]) != RSlot && rtype(i->arg[1]) != RSlot)
			continue;
		if (cs_spill(i->arg[0], base))
			cs_use(s2id[rsval(i->arg[0]) - base], use, def, lo, hi);
		if (!isstore(i->op) && cs_spill(i->arg[1], base))
			cs_use(s2id[rsval(i->arg[1]) - base], use, def, lo, hi);
		d = cs_write(i, base, s2id, units, &full);
		if (d >= 0 && full && !req(i->arg[0], isstore(i->op) ? i->arg[1] : i->to))
			def[d / 64] |= 1ULL << (d % 64);
	}
	if (cs_spill(b->jmp.arg, base))
		cs_use(s2id[rsval(b->jmp.arg) - base], use, def, lo, hi);
}

static inline void
cs_conflicts(Blk *b, int base, const int *s2id, const uint8_t *units,
	uint64_t *adj, int nwords, uint64_t *live)
{
	if (cs_spill(b->jmp.arg, base)) {
		int u = s2id[rsval(b->jmp.arg) - base];
		live[u / 64] |= 1ULL << (u % 64);
	}
	for (uint k = b->nins; k > 0; ) {
		Ins *i = &b->ins[--k];
		int d, u, full;
		uint64_t had;

		if (i->op == Onop || i->op == Odbgloc)
			continue;
		if (rtype(i->to) != RSlot && rtype(i->arg[0]) != RSlot && rtype(i->arg[1]) != RSlot)
			continue;
		d = cs_write(i, base, s2id, units, &full);
		if (d >= 0) {
			u = cs_copied(i, base, s2id, units);
			had = 0;
			if (u >= 0) {
				/* the two hold one value from here on, until
				 * one of them is written */
				had = live[u / 64] & 1ULL << (u % 64);
				live[u / 64] &= ~had;
			}
			cs_add_conflict(adj, nwords, d, live);
			if (u >= 0)
				live[u / 64] |= had;
			if (full)
				live[d / 64] &= ~(1ULL << (d % 64));
			else
				live[d / 64] |= 1ULL << (d % 64);
		}
		if (cs_spill(i->arg[0], base)) {
			int u = s2id[rsval(i->arg[0]) - base];
			live[u / 64] |= 1ULL << (u % 64);
		}
		if (!isstore(i->op) && cs_spill(i->arg[1], base)) {
			int u = s2id[rsval(i->arg[1]) - base];
			live[u / 64] |= 1ULL << (u % 64);
		}
	}
}

static inline void
cs_join(Blk *succ, int nwords, const uint64_t *in, const int *in_lo,
	const int *in_hi, uint64_t *out, int *lo, int *hi)
{
	uint sid = succ->id;
	int first = in_lo[sid], last = in_hi[sid];
	const uint64_t *row = in + (size_t)sid * nwords;

	if (first > last)
		return;
	for (int w = first; w <= last; w++)
		out[w] |= row[w];
	if (first < *lo) *lo = first;
	if (last > *hi) *hi = last;
}

static inline void
cs_remap(Ref *r, int base, const int *s2id, const int *new_s,
	const int *owner, const int *new_alloc)
{
	int s;

	if (rtype(*r) != RSlot)
		return;
	s = rsval(*r);
	if (s >= base)
		*r = SLOT(new_s[s2id[s - base]]);
	else if (new_alloc && s >= 0)
		*r = SLOT(new_alloc[owner[s]]);
}

static int
color_spill_slots(Fn *fn)
{
	enum { MaxSpillSlots = 16384, MaxSlotRange = 32768 };
	int base, top, range, nsp, nwords, ncolors;
	int is_amd64, do_alloc, has_spill, unified_reordered = 0;
	int off, id, c, w, n, norder, s4, s8, base_aligned, total_spill, new_fn_slot, high_to_low;
	int changed, ai;
	uint nblk, bi, k;
	int mi;
	Blk *b;
	Ins *i;
	Mem *m;
	int *alloc_owner = NULL;
	uint32_t *alloc_refs = NULL;
	uint32_t *alloc_freq = NULL;
	int *new_alloc_s = NULL;
	PackItem *items = NULL;
	int *item_off = NULL;
	uint8_t *slot_units = NULL;
	uint32_t *slot_refs = NULL;
	uint32_t *slot_freq = NULL;
	uint8_t stk_bt[64], *blk_touch = NULL;
	int *s2id = NULL;
	int *orig_s = NULL;
	uint8_t *units = NULL;
	uint32_t *refs = NULL;
	uint32_t *freq = NULL;
	uint64_t *use_bs = NULL;
	uint64_t *def_bs = NULL;
	uint64_t *in_bs = NULL;
	uint64_t *out_bs = NULL;
	uint64_t *live = NULL;
	uint64_t *adj = NULL;
	int *order = NULL;
	int *rep;
	int *slot_color = NULL;
	uint8_t *color_units = NULL;
	uint32_t *color_refs = NULL;
	uint32_t *color_freq = NULL;
	uint64_t *rows, *left, *taken;
	int *corder = NULL;
	int *color_off = NULL;
	int *new_s = NULL;

	base = fn->firstspill;
	top = fn->slot;
	nblk = fn->nblk;
	if (nblk == 0)
		return 0;
	is_amd64 = (strncmp(T.name, "amd64", 5) == 0);
	has_spill = (top > base);
	do_alloc = (is_amd64 && !T.windows && !fn->vararg && fn->nalloc > 0 && base > 0 && top > 20);
	if (!has_spill) {
		if (!do_alloc || fn->nalloc <= 1 || base <= 32)
			return 0;
		range = 0;
	} else {
		range = top - base;
		if (range > MaxSlotRange)
			return 0;
	}

	if (do_alloc) {
		if (base > MaxSlotRange) {
			do_alloc = 0;
		} else {
			alloc_owner = alloc((size_t)base * sizeof *alloc_owner);
			alloc_refs = alloc((size_t)fn->nalloc * sizeof *alloc_refs);
			alloc_freq = alloc((size_t)fn->nalloc * sizeof *alloc_freq);
			memset(alloc_owner, -1, (size_t)base * sizeof *alloc_owner);
			for (ai = 0; ai < fn->nalloc; ai++) {
				AllocSlot *a = &fn->allocs[ai];
				if (a->sz <= 0
				|| (a->align != 1 && a->align != 2 && a->align != 4)
				|| (a->sz % a->align) != 0
				|| a->slot < 0 || a->slot > base - a->sz) {
					do_alloc = 0;
					break;
				}
				for (off = a->slot; off < a->slot + a->sz; off++) {
					if (alloc_owner[off] != -1) {
						do_alloc = 0;
						break;
					}
				}
				if (!do_alloc)
					break;
				alloc_owner[a->slot] = ai;
				for (off = a->slot + 1; off < a->slot + a->sz; off++)
					alloc_owner[off] = -2;
			}
		}
	}
	if (!has_spill && !do_alloc)
		return 0;

	if (has_spill) {
		slot_units = alloc((size_t)range * sizeof *slot_units);
		slot_refs = alloc((size_t)range * sizeof *slot_refs);
		slot_freq = alloc((size_t)range * sizeof *slot_freq);
	}

	blk_touch = (nblk <= 64) ? stk_bt : alloc((size_t)nblk);

	/* 1. Pre-scan all instructions and verify safety invariants. */
	for (bi = 0; bi < nblk; bi++) {
		uint32_t bw;
		uint8_t bt = 0;
		b = fn->rpo[bi];
		assert(b->id == bi);
		bw = b->loop > 0 ? (uint32_t)b->loop : 1U;
		for (k = 0; k < b->nins; k++) {
			i = &b->ins[k];
			if (i->op == Onop || i->op == Odbgloc)
				continue;
			uint r0 = rtype(i->to), r1 = rtype(i->arg[0]), r2 = rtype(i->arg[1]);
			if (r0 != RSlot && r1 != RSlot && r2 != RSlot && r1 != RMem && r2 != RMem)
				continue;

			for (int a = 0; a < 2; a++) {
				if (rtype(i->arg[a]) != RMem)
					continue;
				m = &fn->mem[i->arg[a].val];
				if (has_spill && ((rtype(m->base) == RSlot && rsval(m->base) >= base)
				|| (rtype(m->index) == RSlot && rsval(m->index) >= base)))
					return 0;
				if (do_alloc) {
					if (rtype(m->index) == RSlot && rsval(m->index) >= 0 && rsval(m->index) < base)
						do_alloc = 0;
					else if (rtype(m->base) == RSlot)
						cs_touch_alloc(m->base, bw, base, alloc_owner, alloc_refs, alloc_freq, &do_alloc);
				}
			}
			if (r0 != RSlot && r1 != RSlot && r2 != RSlot)
				continue;

			if (do_alloc) {
				if (r0 == RSlot && rsval(i->to) < base) {
					bt |= 2;
					cs_touch_alloc(i->to, bw, base, alloc_owner, alloc_refs, alloc_freq, &do_alloc);
				}
				if (r1 == RSlot && rsval(i->arg[0]) < base) {
					bt |= 2;
					cs_touch_alloc(i->arg[0], bw, base, alloc_owner, alloc_refs, alloc_freq, &do_alloc);
				}
				if (r2 == RSlot && rsval(i->arg[1]) < base) {
					bt |= 2;
					cs_touch_alloc(i->arg[1], bw, base, alloc_owner, alloc_refs, alloc_freq, &do_alloc);
				}
			}

			if (!has_spill)
				continue;

			if (i->op == Oaddr || i->op == Oblit0 || i->op == Oblit1
			|| i->op == Osalloc || i->op == Oswap) {
				if ((r0 == RSlot && rsval(i->to) >= base)
				|| (r1 == RSlot && rsval(i->arg[0]) >= base)
				|| (r2 == RSlot && rsval(i->arg[1]) >= base))
					return 0;
				continue;
			}

			if (isstore(i->op) || isload(i->op)) {
				int addr = isstore(i->op) ? 1 : 0;
				int sz = addr ? storesz(i) : loadsz(i);
				int u_sz = sz == 8 ? 2 : (sz == 4 ? 1 : 0);
				if (cs_spill(i->to, base) || cs_spill(i->arg[1 - addr], base))
					return 0;
				if (cs_spill(i->arg[addr], base)) {
					bt |= 1;
					if (!cs_record_slot(rsval(i->arg[addr]), u_sz, bw, base, range, slot_units, slot_freq, slot_refs))
						return 0;
				}
			} else if (i->op == Ocopy) {
				if (i->cls == Kv)
					return 0;
				int u_sz = KWIDE(i->cls) ? 2 : 1;
				if (r0 == RSlot && rsval(i->to) >= base) {
					bt |= 1;
					if (!cs_record_slot(rsval(i->to), u_sz, bw, base, range, slot_units, slot_freq, slot_refs))
						return 0;
				}
				if (r1 == RSlot && rsval(i->arg[0]) >= base) {
					bt |= 1;
					if (!cs_record_slot(rsval(i->arg[0]), u_sz, bw, base, range, slot_units, slot_freq, slot_refs))
						return 0;
				}
				if (r2 == RSlot && rsval(i->arg[1]) >= base)
					return 0;
			} else {
				if (r0 == RSlot && rsval(i->to) >= base)
					return 0;
				for (int a = 0; a < 2; a++) {
					if (rtype(i->arg[a]) == RSlot && rsval(i->arg[a]) >= base) {
						int ac = argcls(i, a);
						int u_sz;
						bt |= 1;
						if (ac < Kw || ac > Kd)
							return 0;
						u_sz = KWIDE(ac) ? 2 : 1;
						if (!cs_record_slot(rsval(i->arg[a]), u_sz, bw, base, range, slot_units, slot_freq, slot_refs))
							return 0;
					}
				}
			}
		}
		if (rtype(b->jmp.arg) == RSlot) {
			int js = rsval(b->jmp.arg);
			if (do_alloc && js < base) {
				bt |= 2;
				cs_touch_alloc(b->jmp.arg, bw, base, alloc_owner, alloc_refs, alloc_freq, &do_alloc);
			}
			if (has_spill && js >= base)
				bt |= 1;
		}
		blk_touch[bi] = bt;
	}

	if (has_spill) {
		for (bi = 0; bi < nblk; bi++) {
			if (!(blk_touch[bi] & 1))
				continue;
			b = fn->rpo[bi];
			if (rtype(b->jmp.arg) == RSlot && rsval(b->jmp.arg) >= base) {
				uint32_t bw = b->loop > 0 ? (uint32_t)b->loop : 1U;
				off = rsval(b->jmp.arg) - base;
				if (off >= range || slot_units[off] == 0)
					return 0;
				slot_refs[off] = cs_sat_add(slot_refs[off], 1U);
				slot_freq[off] = cs_sat_add(slot_freq[off], bw);
			}
		}
	}

	/* Defensive check over fn->mem[] before any alloc rewrite. */
	if (do_alloc) {
		for (mi = 0; mi < fn->nmem; mi++) {
			m = &fn->mem[mi];
			if (rtype(m->index) == RSlot && rsval(m->index) >= 0 && rsval(m->index) < base) {
				do_alloc = 0;
				break;
			}
			if (rtype(m->base) == RSlot && rsval(m->base) >= 0 && rsval(m->base) < base) {
				if (alloc_owner[rsval(m->base)] < 0) {
					do_alloc = 0;
					break;
				}
			}
		}
	}

	nsp = 0;
	ncolors = 0;
	if (has_spill) {
		s2id = alloc((size_t)range * sizeof *s2id);
		memset(s2id, -1, (size_t)range * sizeof *s2id);
		for (off = 0; off < range; off++) {
			if (slot_units[off] == 0)
				continue;
			if (slot_units[off] == 2) {
				if (off + 1 >= range || slot_units[off + 1] != 0)
					return 0;
			}
			s2id[off] = nsp++;
		}
		if (nsp > MaxSpillSlots)
			return 0;
		if (nsp == 0 && (!do_alloc || fn->nalloc <= 1 || base <= 32))
			return 0;
	} else if (!do_alloc) {
		return 0;
	}

	if (nsp > 0) {
		orig_s = alloc((size_t)nsp * sizeof *orig_s);
		units = alloc((size_t)nsp * sizeof *units);
		refs = alloc((size_t)nsp * sizeof *refs);
		freq = alloc((size_t)nsp * sizeof *freq);
		for (off = 0; off < range; off++) {
			id = s2id[off];
			if (id >= 0) {
				orig_s[id] = base + off;
				units[id] = slot_units[off];
				refs[id] = slot_refs[off];
				freq[id] = slot_freq[off];
			}
		}

		/* 2. Exact backward liveness dataflow over nsp slots. */
		nwords = (nsp + 63) / 64;
		if (nblk > 1) {
			uint64_t *cs_sc_bs;
			size_t bw_tot = (size_t)nblk * (size_t)nwords;
			size_t need_u64 = bw_tot * 4;
			cs_sc_bs = alloc(need_u64 * sizeof *cs_sc_bs);
			use_bs = cs_sc_bs;
			def_bs = cs_sc_bs + bw_tot;
			in_bs  = cs_sc_bs + bw_tot * 2;
			out_bs = cs_sc_bs + bw_tot * 3;

			if (nwords == 1) {
				for (bi = 0; bi < nblk; bi++) {
					if (!(blk_touch[bi] & 1))
						continue;
					uint64_t ub = 0, db = 0;
					cs_use_def(fn->rpo[bi], base, s2id, units, &ub, &db, NULL, NULL);
					use_bs[bi] = ub;
					def_bs[bi] = db;
				}
				do {
					changed = 0;
					for (bi = nblk; bi > 0; ) {
						uint64_t o = 0, ni;
						bi--;
						b = fn->rpo[bi];
						if (b->s1) o |= in_bs[b->s1->id];
						if (b->s2) o |= in_bs[b->s2->id];
						if (b->jmp.type == Jjtbl) {
							for (uint32_t jk = 0; jk < b->njtbl; jk++)
								o |= in_bs[b->jtbl[jk]->id];
						}
						out_bs[bi] = o;
						ni = use_bs[bi] | (o & ~def_bs[bi]);
						if (ni != in_bs[bi]) {
							in_bs[bi] = ni;
							changed = 1;
						}
					}
				} while (changed);
			} else {
				int *u_lo = alloc((size_t)nblk * sizeof *u_lo);
				int *u_hi = alloc((size_t)nblk * sizeof *u_hi);
				int *in_lo = alloc((size_t)nblk * sizeof *in_lo);
				int *in_hi = alloc((size_t)nblk * sizeof *in_hi);
				for (bi = 0; bi < nblk; bi++) {
					u_lo[bi] = nwords;
					u_hi[bi] = -1;
					in_lo[bi] = nwords;
					in_hi[bi] = -1;
				}
				for (bi = 0; bi < nblk; bi++) {
					if (!(blk_touch[bi] & 1))
						continue;
					uint64_t *ub = use_bs + (size_t)bi * (size_t)nwords;
					uint64_t *db = def_bs + (size_t)bi * (size_t)nwords;
					cs_use_def(fn->rpo[bi], base, s2id, units, ub, db, &u_lo[bi], &u_hi[bi]);
				}
				do {
					changed = 0;
					for (bi = nblk; bi > 0; ) {
						uint64_t *ob, *ib, *ub, *db;
						int lo, hi;
						bi--;
						b = fn->rpo[bi];
						ob = out_bs + (size_t)bi * (size_t)nwords;
						ib = in_bs + (size_t)bi * (size_t)nwords;
						ub = use_bs + (size_t)bi * (size_t)nwords;
						db = def_bs + (size_t)bi * (size_t)nwords;
						lo = u_lo[bi];
						hi = u_hi[bi];
						if (b->s1)
							cs_join(b->s1, nwords, in_bs, in_lo, in_hi, ob, &lo, &hi);
						if (b->s2)
							cs_join(b->s2, nwords, in_bs, in_lo, in_hi, ob, &lo, &hi);
						if (b->jmp.type == Jjtbl)
							for (uint32_t jk = 0; jk < b->njtbl; jk++)
								cs_join(b->jtbl[jk], nwords, in_bs, in_lo, in_hi, ob, &lo, &hi);
						if (lo <= hi) {
							int ilo = in_lo[bi], ihi = in_hi[bi];
							for (w = lo; w <= hi; w++) {
								uint64_t ni = ub[w] | (ob[w] & ~db[w]);
								if (ni != ib[w]) {
									ib[w] = ni;
									if (w < ilo) ilo = w;
									if (w > ihi) ihi = w;
									changed = 1;
								}
							}
							in_lo[bi] = ilo;
							in_hi[bi] = ihi;
						}
					}
				} while (changed);
			}
		}

		/* 3. Build symmetric interference graph. */
		uint64_t *cs_sc_adj;
		size_t adj_need = (size_t)nsp * (size_t)nwords * 2;
		cs_sc_adj = alloc(adj_need * sizeof *cs_sc_adj);
		adj = cs_sc_adj;
		if (nwords == 1) {
			for (bi = 0; bi < nblk; bi++) {
				if (!(blk_touch[bi] & 1))
					continue;
				uint64_t lv = out_bs ? out_bs[bi] : 0;
				cs_conflicts(fn->rpo[bi], base, s2id, units, adj, 1, &lv);
			}
		} else {
			live = alloc((size_t)nwords * sizeof *live);
			for (bi = 0; bi < nblk; bi++) {
				if (!(blk_touch[bi] & 1))
					continue;
				b = fn->rpo[bi];
				if (out_bs)
					memcpy(live, out_bs + (size_t)bi * (size_t)nwords, (size_t)nwords * sizeof *live);
				else
					memset(live, 0, (size_t)nwords * sizeof *live);
				cs_conflicts(b, base, s2id, units, adj, nwords, live);
			}
		}
		for (id = 0; id < nsp; id++)
			adj[(size_t)id * (size_t)nwords + id / 64] &= ~(1ULL << (id % 64));
		rows = adj + (size_t)nsp * (size_t)nwords;
		memcpy(rows, adj, (size_t)nsp * (size_t)nwords * sizeof *rows);
		cs_transposed(adj, rows, nsp, nsp, nwords);

		rep = alloc((size_t)nsp * sizeof *rep);
		cs_coalesce(fn, base, blk_touch, s2id, units, nsp, nwords, adj,
			freq, refs, rep);

		/* 4. Greedy coloring ordered by (freq desc, units desc, orig_s asc).
		 * A color takes all slots that it can, in that order, before the
		 * next one is made, so each slot has the first color that fits. */
		order = alloc((size_t)nsp * sizeof *order);
		slot_color = alloc((size_t)nsp * sizeof *slot_color);
		norder = 0;
		for (id = 0; id < nsp; id++)
			if (rep[id] == id)
				order[norder++] = id;
		cs_sort_freq = freq;
		cs_sort_units = units;
		cs_sort_tie = orig_s;
		if (norder > 1)
			qsort(order, (size_t)norder, sizeof order[0], cs_cmp_desc);

		/* the columns by that order */
		for (n = 0; n < norder; n++)
			memcpy(rows + (size_t)n * (size_t)nwords,
				adj + (size_t)order[n] * (size_t)nwords,
				(size_t)nwords * sizeof *rows);
		memset(adj, 0, (size_t)nsp * (size_t)nwords * sizeof *adj);
		cs_transposed(adj, rows, norder, nsp, nwords);

		color_units = alloc((size_t)norder * sizeof *color_units);
		color_refs = alloc((size_t)norder * sizeof *color_refs);
		color_freq = alloc((size_t)norder * sizeof *color_freq);
		left = alloc((size_t)nwords * 3 * sizeof *left);
		taken = left + 2 * nwords;
		for (n = 0; n < norder; n++)
			left[(units[order[n]] - 1) * nwords + n / 64] |= 1ULL << (n % 64);
		for (n = 0; n < norder; n++) {
			uint64_t *of = left + (units[order[n]] - 1) * nwords, bits_w;
			if (!(of[n / 64] >> (n % 64) & 1))
				continue;
			c = ncolors++;
			color_units[c] = units[order[n]];
			memset(taken, 0, (size_t)nwords * sizeof *taken);
			for (w = n / 64; w < nwords; w++)
				while ((bits_w = of[w] & ~taken[w])) {
					int bit = bs_firstbit(bits_w);
					of[w] &= ~(1ULL << bit);
					id = order[w * 64 + bit];
					slot_color[id] = c;
					color_refs[c] = cs_sat_add(color_refs[c], refs[id]);
					color_freq[c] = cs_sat_add(color_freq[c], freq[id]);
					cs_add_conflict(taken, nwords, 0, adj + (size_t)id * (size_t)nwords);
				}
		}
		for (id = 0; id < nsp; id++)
			slot_color[id] = slot_color[rep[id]];
	}

	/* 5. Pack slots by density/frequency descending into short-disp window. */
	if (do_alloc) {
		int nitems = fn->nalloc + ncolors;
		int total_units, idx;

		items = alloc((size_t)nitems * sizeof *items);
		item_off = alloc((size_t)nitems * sizeof *item_off);
		for (ai = 0; ai < fn->nalloc; ai++) {
			items[ai].kind = 0;
			items[ai].idx = ai;
			items[ai].sz = fn->allocs[ai].sz;
			items[ai].align = fn->allocs[ai].align;
			items[ai].refs = alloc_refs[ai];
			items[ai].weight = alloc_freq[ai];
			items[ai].tie = fn->allocs[ai].slot;
		}
		for (c = 0; c < ncolors; c++) {
			int pos = fn->nalloc + c;
			items[pos].kind = 1;
			items[pos].idx = c;
			items[pos].sz = (int)color_units[c];
			items[pos].align = (int)color_units[c];
			items[pos].refs = color_refs[c];
			items[pos].weight = color_freq[c];
			items[pos].tie = base + c;
		}
		if (nitems > 1)
			qsort(items, (size_t)nitems, sizeof items[0], cs_pack_cmp);

		total_units = cs_pack_unified(items, nitems, item_off);
		new_fn_slot = (total_units + 3) & ~3;
		if (new_fn_slot >= (1 << 28))
			return 0;

		high_to_low = (!T.windows && !fn->nofp && (!fn->leaf || fn->dynalloc));
		new_alloc_s = alloc((size_t)fn->nalloc * sizeof *new_alloc_s);
		if (ncolors > 0)
			color_off = alloc((size_t)ncolors * sizeof *color_off);
		for (idx = 0; idx < nitems; idx++) {
			int sn = high_to_low
				? (new_fn_slot - item_off[idx] - items[idx].sz)
				: item_off[idx];
			assert(sn >= 0 && sn + items[idx].sz <= new_fn_slot);
			assert((sn % items[idx].align) == 0);
			if (items[idx].kind == 0)
				new_alloc_s[items[idx].idx] = sn;
			else
				color_off[items[idx].idx] = sn;
		}
		if (nsp > 0) {
			new_s = alloc((size_t)nsp * sizeof *new_s);
			for (id = 0; id < nsp; id++)
				new_s[id] = color_off[slot_color[id]];
		}

		for (bi = 0; bi < nblk; bi++) {
			if (!(blk_touch[bi] & 3))
				continue;
			b = fn->rpo[bi];
			for (k = 0; k < b->nins; k++) {
				i = &b->ins[k];
				if (i->op == Onop || i->op == Odbgloc)
					continue;
				cs_remap(&i->to, base, s2id, new_s, alloc_owner, new_alloc_s);
				for (int a = 0; a < 2; a++)
					cs_remap(&i->arg[a], base, s2id, new_s, alloc_owner, new_alloc_s);
				if (i->op == Ocopy && rtype(i->to) == RSlot && req(i->to, i->arg[0]))
					*i = (Ins){.op = Onop};
			}
			cs_remap(&b->jmp.arg, base, s2id, new_s, alloc_owner, new_alloc_s);
		}
		for (mi = 0; mi < fn->nmem; mi++) {
			m = &fn->mem[mi];
			if (rtype(m->base) == RSlot) {
				int s = rsval(m->base);
				if (s >= 0 && s < base)
					m->base = SLOT(new_alloc_s[alloc_owner[s]]);
			}
		}
		for (ai = 0; ai < fn->nalloc; ai++)
			fn->allocs[ai].slot = new_alloc_s[ai];
		fn->slot = new_fn_slot;
		unified_reordered = 1;
		return unified_reordered;
	}

	corder = alloc((size_t)ncolors * sizeof *corder);
	color_off = alloc((size_t)ncolors * sizeof *color_off);
	for (c = 0; c < ncolors; c++)
		corder[c] = c;
	cs_sort_freq = color_freq;
	cs_sort_units = color_units;
	cs_sort_tie = NULL;
	if (ncolors > 1)
		qsort(corder, (size_t)ncolors, sizeof corder[0], cs_cmp_desc);

	s4 = 0;
	s8 = 0;
	for (int ci = 0; ci < ncolors; ci++) {
		c = corder[ci];
		if (color_units[c] == 2) {
			color_off[c] = s8;
			if (s4 == s8)
				s4 += 2;
			s8 += 2;
		} else {
			color_off[c] = s4;
			if (s4 == s8) {
				s8 += 2;
				s4 += 1;
			} else {
				s4 = s8;
			}
		}
	}

	base_aligned = (base + 1) & ~1;
	total_spill = (s8 + 3) & ~3;
	new_fn_slot = base_aligned + total_spill;
	if (new_fn_slot >= (1 << 28))
		return 0;

	high_to_low = 0;
	if (strncmp(T.name, "rv64", 4) == 0) {
		high_to_low = 1;
	} else if (!T.windows && strncmp(T.name, "amd64", 5) == 0) {
		if (!fn->nofp && (!fn->leaf || fn->vararg || fn->dynalloc))
			high_to_low = 1;
	}

	new_s = alloc((size_t)nsp * sizeof *new_s);
	for (id = 0; id < nsp; id++) {
		int sn;
		c = slot_color[id];
		if (high_to_low)
			sn = new_fn_slot - color_off[c] - (int)color_units[c];
		else
			sn = base_aligned + color_off[c];
		assert(sn >= fn->firstspill);
		assert(sn + (int)color_units[c] <= new_fn_slot);
		if (color_units[c] == 2)
			assert((sn & 1) == 0);
		new_s[id] = sn;
	}

	for (bi = 0; bi < nblk; bi++) {
		if (!(blk_touch[bi] & 1))
			continue;
		b = fn->rpo[bi];
		for (k = 0; k < b->nins; k++) {
			i = &b->ins[k];
			if (i->op == Onop || i->op == Odbgloc)
				continue;
			cs_remap(&i->to, base, s2id, new_s, NULL, NULL);
			for (int a = 0; a < 2; a++)
				cs_remap(&i->arg[a], base, s2id, new_s, NULL, NULL);
			if (i->op == Ocopy && rtype(i->to) == RSlot && req(i->to, i->arg[0]))
				*i = (Ins){.op = Onop};
		}
		cs_remap(&b->jmp.arg, base, s2id, new_s, NULL, NULL);
	}
	fn->slot = new_fn_slot;
	return unified_reordered;
}

/* =========================================================================
 * Fused post-rega physical-register copy opt + constant/symbol register reuse.
 * ========================================================================= */

extern int arm64_logimm(uint64_t, int);

typedef struct CrVal CrVal;
struct CrVal {
	Sym sym;
	int64_t bits;
	uchar cls;   /* Kw or Kl */
	uchar type;  /* CBits or CAddr */
};

enum {
	CrGprMax = 32,
	PrStkBlk = 32,
	PRF_BARRIER    = 1 << 0,
	PRF_SIMPLE     = 1 << 1,
	PRF_SAFE_WRITE = 1 << 2,
	PRF_BWD_OK     = 1 << 3,
	BF_NOP         = 1 << 0,
	BF_REG_COPY    = 1 << 1,
};

static THREAD uint8_t pr_flags_x64[NOp];
static THREAD uint8_t pr_flags_a64[NOp];
static THREAD int pr_flags_inited;

static void
pr_init_flags(void)
{
	if (pr_flags_inited)
		return;
	for (int op = 0; op < NOp; op++) {
		uint8_t fx = 0, fa = 0;
		int base_safe = (op == Onop || op == Odbgloc || op == Ocopy || op == Oaddr
			|| INRANGE(op, Oadd, Obswap)
			|| op == Osmulh || op == Oumulh || op == Otzcnt || op == Olzcnt || op == Opopcnt
			|| op == Ofloor || op == Oceil || op == Oftrunc
			|| op == Oxandn
			|| INRANGE(op, Oaadd, Oabic)
			|| op == Oxcmp || op == Oxtest
			|| op == Oacmp || op == Oacmpsx || op == Oacmn || op == Oatst || op == Oafcmp
			|| isload(op) || isstore(op)
			|| INRANGE(op, Oextsb, Ocast)
			|| INRANGE(op, Oflag, Oflag1)
			|| INRANGE(op, Oxsel, Oxsel1));

		if (op == Ocall || op == Oswap || op == Oblit0 || op == Oblit1 || op == Osalloc
		|| isvload(op) || isvstore(op)) {
			fx |= PRF_BARRIER;
			fa |= PRF_BARRIER;
		}
		/* the vector and atomic operations may read or write a register that
		 * their arguments do not name */
		if (!base_safe) {
			fx |= PRF_BARRIER;
			fa |= PRF_BARRIER;
		}
		if (op == Osign || op == Oxmul || op == Oximul || op == Oxdiv || op == Oxidiv
		|| op == Odiv || op == Orem || op == Oudiv || op == Ourem) {
			fx |= PRF_BARRIER;
		}

		if (base_safe && !(fx & PRF_BARRIER)) {
			fx |= PRF_SAFE_WRITE;
			if (!INRANGE(op, Oxsel, Oxsel1)
			&& op != Oshl && op != Oshr && op != Osar && op != Orotr)
				fx |= PRF_SIMPLE;
		}
		if (base_safe && !(fa & PRF_BARRIER)) {
			fa |= PRF_SAFE_WRITE | PRF_SIMPLE;
		}

		if (isload(op) || op == Oaddr || op == Ocopy
		|| INRANGE(op, Oextsb, Ocast) || INRANGE(op, Oflag, Oflag1))
			fx |= PRF_BWD_OK;

		if (isload(op) || op == Oaddr || op == Ocopy
		|| op == Oadd || op == Osub || op == Oneg
		|| op == Omul || op == Osqrt || op == Obswap
		|| op == Oand || op == Oor || op == Oxor || op == Oxandn
		|| INRANGE(op, Oaadd, Oabic)
		|| op == Oshl || op == Oshr || op == Osar || op == Orotr
		|| op == Odiv || op == Oudiv || op == Orem || op == Ourem
		|| INRANGE(op, Oextsb, Ocast)
		|| INRANGE(op, Oflag, Oflag1)
		|| INRANGE(op, Oxsel, Oxsel1))
			fa |= PRF_BWD_OK;

		pr_flags_x64[op] = fx;
		pr_flags_a64[op] = fa;
	}
	pr_flags_inited = 1;
}

static inline int
cr_arm64_single_imm(int64_t n, int wide)
{
	uint64_t u = wide ? (uint64_t)n : (uint64_t)(uint32_t)n;
	uint64_t inv = wide ? ~u : ((~u) & 0xffffffffULL);
	int nchunks = wide ? 4 : 2;

	for (int s = 0; s < nchunks; s++) {
		uint64_t mask = 0xffffULL << (s * 16);
		if ((u & ~mask) == 0 || (inv & ~mask) == 0)
			return 1;
	}
	return arm64_logimm(u, wide ? Kl : Kw);
}

static inline int
cr_ref_is_tls(const Fn *fn, Ref r)
{
	if (rtype(r) == RCon) {
		const Con *c = &fn->con[r.val];
		return c->type == CAddr && (c->sym.type & SThr) != 0;
	}
	if (rtype(r) == RMem) {
		const Con *c = &fn->mem[r.val].offset;
		return c->type == CAddr && (c->sym.type & SThr) != 0;
	}
	return 0;
}

static inline int
cr_find_reg(const CrVal *rv, int gpr0, bits valid_mask, int exclude_reg,
	int type, Sym sym, int64_t bits_val, int match_sz)
{
	bits m = exclude_reg >= 0 ? (valid_mask & ~BIT(exclude_reg)) : valid_mask;

	while (m) {
		int r = bs_firstbit(m);
		const CrVal *v = &rv[r - gpr0];
		m &= m - 1;
		if (v->type != type)
			continue;
		if (type == CAddr) {
			if (v->cls == Kl && symeq(v->sym, sym) && v->bits == bits_val)
				return r;
		} else {
			if (match_sz == 8) {
				if (v->cls == Kl && v->bits == bits_val)
					return r;
			} else if (match_sz == 4) {
				if ((uint32_t)v->bits == (uint32_t)bits_val)
					return r;
			} else if (match_sz == 2) {
				if ((uint16_t)v->bits == (uint16_t)bits_val)
					return r;
			} else if (match_sz == 1) {
				if ((uint8_t)v->bits == (uint8_t)bits_val)
					return r;
			}
		}
	}
	return -1;
}

static inline bits
pr_arg_reads(const Fn *fn, const Ins *i)
{
	bits m = 0;
	Ref a0 = i->arg[0], a1 = i->arg[1];

	if (isreg(a0))
		m |= BIT(a0.val);
	else if (rtype(a0) == RMem) {
		const Mem *mem = &fn->mem[a0.val];
		if (isreg(mem->base)) m |= BIT(mem->base.val);
		if (isreg(mem->index)) m |= BIT(mem->index.val);
	}
	if (isreg(a1))
		m |= BIT(a1.val);
	else if (rtype(a1) == RMem) {
		const Mem *mem = &fn->mem[a1.val];
		if (isreg(mem->base)) m |= BIT(mem->base.val);
		if (isreg(mem->index)) m |= BIT(mem->index.val);
	}
	return m;
}

static bits
pr_ins_reads_slow(const Fn *fn, const Ins *i, int is_amd64, bits all_regs)
{
	bits m = pr_arg_reads(fn, i);

	if (i->op == Ocall) {
		m |= (rtype(i->arg[1]) == RCall)
			? T.argregs(i->arg[1], 0)
			: all_regs;
		return m;
	}
	if (i->op == Oswap)
		return m;
	if (i->op == Oblit0 || i->op == Oblit1)
		return all_regs;
	if (i->op == Osalloc)
		return m;
	if (is_amd64) {
		if (INRANGE(i->op, Oxsel, Oxsel1)) {
			if (isreg(i->to))
				m |= BIT(i->to.val);
			return m;
		}
		if (i->op == Oshl || i->op == Oshr || i->op == Osar || i->op == Orotr)
			return rtype(i->arg[1]) == RCon ? m : all_regs;
	}
	return all_regs;
}

static bits
pr_ins_may_write_slow(const Fn *fn, const Ins *i, int fn_has_tls, uint8_t f, bits call_clob, bits all_regs)
{
	bits m;

	if (i->op == Ocall)
		return (rtype(i->arg[1]) == RCall)
			? (call_clob | T.retregs(i->arg[1], 0))
			: all_regs;
	if (i->op == Oswap) {
		m = 0;
		if (isreg(i->arg[0])) m |= BIT(i->arg[0].val);
		if (isreg(i->arg[1])) m |= BIT(i->arg[1].val);
		return m;
	}
	if (i->op == Osalloc)
		return (isreg(i->to) ? BIT(i->to.val) : 0) | call_clob;
	if (!(f & PRF_SAFE_WRITE))
		return all_regs;
	m = isreg(i->to) ? BIT(i->to.val) : 0;
	if (fn_has_tls && (cr_ref_is_tls(fn, i->arg[0]) || cr_ref_is_tls(fn, i->arg[1])))
		m |= call_clob;
	return m;
}

static inline bits
pr_ins_must_kill(const Ins *i, uint8_t f)
{
	if (!isreg(i->to))
		return 0;
	if (f & PRF_SIMPLE)
		return (i->op == Ocopy && req(i->to, i->arg[0])) ? 0 : BIT(i->to.val);
	if (i->op == Oswap || i->op == Ocall || i->op == Oblit0 || i->op == Oblit1)
		return 0;
	if (INRANGE(i->op, Oxsel, Oxsel1))
		return 0;
	if (i->op == Ocopy && req(i->to, i->arg[0]))
		return 0;
	return BIT(i->to.val);
}

static inline int
pr_bwd_op_ok(const Ins *p, int rB, int is_amd64, const uint8_t *opf)
{
	if (!(opf[p->op] & PRF_BWD_OK))
		return 0;
	if (is_amd64) {
		if (req(p->arg[0], p->to) || req(p->arg[1], p->to)
		|| req(p->arg[0], TMP(rB)) || req(p->arg[1], TMP(rB)))
			return 0;
	}
	return 1;
}

static void
post_rega_copy_opt(Fn *fn)
{
	int is_amd64 = strncmp(T.name, "amd64", 5) == 0;
	int is_arm64 = strncmp(T.name, "arm64", 5) == 0;
	const uint8_t *opf;
	bits forbidden, all_regs, call_clob, gpr_mask, cr_rsave_mask;
	int gpr0, r_end, ngpr, fn_has_tls = 0, any_reg_copy = 0, any_nop = 0;
	uint nblk = fn->nblk;
	size_t stride;
	bits stk_has[PrStkBlk], stk_rv_valid[PrStkBlk];
	bits stk_in[PrStkBlk], stk_out[PrStkBlk], stk_gen[PrStkBlk], stk_kill[PrStkBlk], stk_jmp[PrStkBlk];
	uint8_t stk_bf[PrStkBlk];
	uint stk_fc[PrStkBlk], *first_copy;
	bits *cfg_has = NULL, *blk_rv_valid = NULL;
	int8_t *cfg_src = NULL;
	uint8_t *cfg_cls = NULL;
	CrVal *rv_out = NULL;
	bits *in, *out, *bgen, *bkill, *bjmp;
	uint8_t *blk_flags;
	int converged;

	if ((!is_amd64 && !is_arm64) || nblk == 0)
		return;
	if (T.gpr0 + T.ngpr > 64 || T.fpr0 + T.nfpr > 64)
		return;

	pr_init_flags();
	opf = is_amd64 ? pr_flags_x64 : pr_flags_a64;

	for (int ci = 0; ci < fn->ncon; ci++) {
		const Con *c = &fn->con[ci];
		if (c->type == CAddr && (c->sym.type & SThr)) {
			fn_has_tls = 1;
			break;
		}
	}
	if (!fn_has_tls) {
		for (int mi = 0; mi < fn->nmem; mi++) {
			const Con *c = &fn->mem[mi].offset;
			if (c->type == CAddr && (c->sym.type & SThr)) {
				fn_has_tls = 1;
				break;
			}
		}
	}

	forbidden = T.rglob | T.jtblclob;
	all_regs = 0;
	for (int r = T.gpr0; r < T.gpr0 + T.ngpr; r++)
		all_regs |= BIT(r);
	for (int r = T.fpr0; r < T.fpr0 + T.nfpr; r++)
		all_regs |= BIT(r);
	call_clob = 0;
	for (int ri = 0; T.rsave[ri] >= 0; ri++) {
		if (T.rsave[ri] < 64)
			call_clob |= BIT(T.rsave[ri]);
	}

	gpr0 = T.gpr0;
	r_end = gpr0 + T.ngpr;
	if (r_end > Tmp0)
		r_end = Tmp0;
	ngpr = r_end - gpr0;
	assert(ngpr > 0 && ngpr <= CrGprMax);
	stride = (size_t)ngpr;
	gpr_mask = 0;
	for (int r = gpr0; r < r_end; r++) {
		if (!(forbidden & BIT(r)))
			gpr_mask |= BIT(r);
	}
	cr_rsave_mask = call_clob & gpr_mask;

	if (nblk <= PrStkBlk) {
		blk_flags = stk_bf;
		first_copy = stk_fc;
		memset(blk_flags, 0, (size_t)nblk);
		bgen = stk_gen;
		bkill = stk_kill;
		bjmp = stk_jmp;
	} else {
		blk_flags = alloc((size_t)nblk);
		first_copy = alloc((size_t)nblk * sizeof(*first_copy));
		bgen = alloc((size_t)nblk * sizeof(*bgen));
		bkill = alloc((size_t)nblk * sizeof(*bkill));
		bjmp = alloc((size_t)nblk * sizeof(*bjmp));
	}

	if (nblk > 1) {
		if (nblk <= PrStkBlk) {
			cfg_has = stk_has;
			blk_rv_valid = stk_rv_valid;
		} else {
			cfg_has = alloc((size_t)nblk * sizeof(*cfg_has));
			blk_rv_valid = alloc((size_t)nblk * sizeof(*blk_rv_valid));
		}
		cfg_src = alloc((size_t)nblk * 64 * sizeof *cfg_src);
		cfg_cls = alloc((size_t)nblk * 64 * sizeof *cfg_cls);
		rv_out = alloc((size_t)nblk * stride * sizeof *rv_out);
	}

	/* Phase 1: Fused forward copy-prop + constant-reg reuse + (bgen, bkill, bjmp). */
	for (uint bi = 0; bi < nblk; bi++) {
		Blk *b = fn->rpo[bi];
		bits has_copy = 0, copy_src_mask = 0, rv_valid = 0;
		bits g = 0, kl = 0, ju = 0;
		int8_t copy_src[64];
		uint8_t copy_cls[64];
		CrVal rv[CrGprMax];
		uint8_t bf = 0;
		uint fc = b->nins;
		int jtbl_reg = (b->jmp.type == Jjtbl && isreg(b->jmp.arg))
			? (int)b->jmp.arg.val
			: -1;

		if (bi > 0 && b->npred > 0) {
			int all_fwd;
			if (b->npred == 1) {
				all_fwd = (b->pred[0]->id < bi);
			} else {
				all_fwd = 1;
				for (uint pi = 0; pi < b->npred; pi++) {
					if (b->pred[pi]->id >= bi) {
						all_fwd = 0;
						break;
					}
				}
			}
			if (all_fwd) {
				uint p0 = b->pred[0]->id;
				has_copy = cfg_has[p0];
				rv_valid = blk_rv_valid[p0];
				if (b->npred == 1) {
					if (has_copy) {
						const int8_t *s0 = cfg_src + (size_t)p0 * 64;
						const uint8_t *c0 = cfg_cls + (size_t)p0 * 64;
						bits m = has_copy;
						while (m) {
							int r = bs_firstbit(m);
							m &= m - 1;
							copy_src[r] = s0[r];
							copy_cls[r] = c0[r];
							copy_src_mask |= BIT(s0[r]);
						}
					}
					if (rv_valid) {
						const CrVal *p0v = rv_out + (size_t)p0 * stride;
						bits m = rv_valid;
						while (m) {
							int r = bs_firstbit(m);
							m &= m - 1;
							rv[r - gpr0] = p0v[r - gpr0];
						}
					}
				} else {
					for (uint pi = 1; (has_copy | rv_valid) && pi < b->npred; pi++) {
						uint pid = b->pred[pi]->id;
						has_copy &= cfg_has[pid];
						rv_valid &= blk_rv_valid[pid];
					}
					if (has_copy) {
						const int8_t *s0 = cfg_src + (size_t)p0 * 64;
						const uint8_t *c0 = cfg_cls + (size_t)p0 * 64;
						bits m = has_copy;
						while (m) {
							int r = bs_firstbit(m);
							int8_t sr = s0[r];
							uint8_t cl = c0[r];
							int ok = 1;
							m &= m - 1;
							for (uint pi = 1; pi < b->npred; pi++) {
								uint pid = b->pred[pi]->id;
								if (cfg_src[(size_t)pid * 64 + r] != sr
								|| cfg_cls[(size_t)pid * 64 + r] != cl) {
									ok = 0;
									break;
								}
							}
							if (ok) {
								copy_src[r] = sr;
								copy_cls[r] = cl;
								copy_src_mask |= BIT(sr);
							} else {
								has_copy &= ~BIT(r);
							}
						}
					}
					if (rv_valid) {
						const CrVal *p0v = rv_out + (size_t)p0 * stride;
						bits m = rv_valid;
						while (m) {
							int r = bs_firstbit(m);
							int idx = r - gpr0;
							CrVal v0 = p0v[idx];
							int ok = 1;
							m &= m - 1;
							for (uint pi = 1; pi < b->npred; pi++) {
								const CrVal *pv = rv_out + (size_t)b->pred[pi]->id * stride + idx;
								if (pv->cls != v0.cls || pv->type != v0.type
								|| pv->bits != v0.bits
								|| (v0.type == CAddr && !symeq(pv->sym, v0.sym))) {
									ok = 0;
									break;
								}
							}
							if (ok)
								rv[idx] = v0;
							else
								rv_valid &= ~BIT(r);
						}
					}
				}
			}
		}

		for (uint k = 0; k < b->nins; k++) {
			Ins *i = &b->ins[k];
			uint8_t f;
			bits wmask, rd, ki;
			int is_tls;

			if (i->op == Onop || i->op == Odbgloc)
				continue;

			f = opf[i->op];
			is_tls = fn_has_tls && (cr_ref_is_tls(fn, i->arg[0]) || cr_ref_is_tls(fn, i->arg[1]));

			if ((f & PRF_BARRIER) || is_tls) {
				if (has_copy) {
					wmask = pr_ins_may_write_slow(fn, i, fn_has_tls, f, call_clob, all_regs);
					if (wmask) {
						has_copy &= ~wmask;
						if (has_copy && (wmask & copy_src_mask)) {
							bits m = has_copy, nsm = 0;
							while (m) {
								int r = bs_firstbit(m);
								m &= m - 1;
								if (wmask & BIT(copy_src[r]))
									has_copy &= ~BIT(r);
								else
									nsm |= BIT(copy_src[r]);
							}
							copy_src_mask = nsm;
						}
						if (!has_copy)
							copy_src_mask = 0;
					}
				}
				if (rv_valid) {
					if (is_tls || i->op == Ocall || i->op == Osalloc
					|| (is_amd64 && (f & PRF_BARRIER) && i->op != Oswap && i->op != Oblit0 && i->op != Oblit1))
						rv_valid &= ~cr_rsave_mask;
					else if (i->op == Oswap) {
						if (isreg(i->arg[0])) rv_valid &= ~BIT(i->arg[0].val);
						if (isreg(i->arg[1])) rv_valid &= ~BIT(i->arg[1].val);
					} else
						rv_valid = 0;
					if (isreg(i->to))
						rv_valid &= ~BIT(i->to.val);
				}
				rd = pr_ins_reads_slow(fn, i, is_amd64, all_regs);
				if (i->op == Ocall)
					ki = call_clob | (rtype(i->arg[1]) == RCall ? T.retregs(i->arg[1], 0) : 0);
				else
					ki = pr_ins_must_kill(i, f);
				g |= rd & ~kl;
				kl |= ki;
				continue;
			}

			/* Fast path for the common non-Ocopy, non-Oaddr, non-RCon-store simple insns. */
			if ((f & PRF_SIMPLE) && i->op != Ocopy && i->op != Oaddr
			&& (!is_amd64 || !INRANGE(i->op, Ostoreb, Ostorel) || rtype(i->arg[0]) != RCon)) {
				Ref a0 = i->arg[0], a1 = i->arg[1], to = i->to;
				bits rd_fast = 0;
				if (isreg(a0)) {
					int ar = (int)a0.val;
					if (has_copy & BIT(ar)) {
						int sr = copy_src[ar];
						if (sr != ar && !(forbidden & BIT(sr))
						&& !(is_amd64 && req(a0, to))) {
							int acls = argcls(i, 0), ccls = copy_cls[ar];
							if (acls >= 0 && ((ccls == Kl && KBASE(acls) == 0)
							|| (ccls == Kd && KBASE(acls) == 1 && acls != Kv) || ccls == acls)) {
								a0 = TMP(sr);
								i->arg[0] = a0;
								ar = sr;
							}
						}
					}
					rd_fast |= BIT(ar);
				} else if (rtype(a0) == RMem) {
					const Mem *mem = &fn->mem[a0.val];
					if (isreg(mem->base)) rd_fast |= BIT(mem->base.val);
					if (isreg(mem->index)) rd_fast |= BIT(mem->index.val);
				}
				if (isreg(a1)) {
					int ar = (int)a1.val;
					if (has_copy & BIT(ar)) {
						int sr = copy_src[ar];
						if (sr != ar && !(forbidden & BIT(sr))
						&& !(is_amd64 && req(a1, to))
						&& !(is_amd64 && i->op == Osub && isreg(to) && sr == (int)to.val && !req(a0, to))) {
							int acls = argcls(i, 1), ccls = copy_cls[ar];
							if (acls >= 0 && ((ccls == Kl && KBASE(acls) == 0)
							|| (ccls == Kd && KBASE(acls) == 1 && acls != Kv) || ccls == acls)) {
								a1 = TMP(sr);
								i->arg[1] = a1;
								ar = sr;
							}
						}
					}
					rd_fast |= BIT(ar);
				} else if (rtype(a1) == RMem) {
					const Mem *mem = &fn->mem[a1.val];
					if (isreg(mem->base)) rd_fast |= BIT(mem->base.val);
					if (isreg(mem->index)) rd_fast |= BIT(mem->index.val);
				}
				bits to_bit = isreg(to) ? BIT(to.val) : 0;
				if (to_bit) {
					rv_valid &= ~to_bit;
					if (has_copy) {
						has_copy &= ~to_bit;
						if (has_copy && (to_bit & copy_src_mask)) {
							bits m = has_copy, nsm = 0;
							while (m) {
								int r = bs_firstbit(m);
								m &= m - 1;
								if (to_bit & BIT(copy_src[r]))
									has_copy &= ~BIT(r);
								else
									nsm |= BIT(copy_src[r]);
							}
							copy_src_mask = nsm;
						}
						if (!has_copy)
							copy_src_mask = 0;
					}
				}
				g |= rd_fast & ~kl;
				kl |= to_bit;
				continue;
			}

			/* Copy propagation on non-barrier instructions */
			if (has_copy) {
				for (int n = 0; n < 2; n++) {
					Ref a = i->arg[n];
					int ar, sr, acls, ccls;
					if (!isreg(a))
						continue;
					ar = (int)a.val;
					if (!(has_copy & BIT(ar)))
						continue;
					sr = copy_src[ar];
					if (sr == ar || (forbidden & BIT(sr)))
						continue;
					acls = argcls(i, n);
					ccls = copy_cls[ar];
					if (acls < 0)
						continue;
					if (!((ccls == Kl && KBASE(acls) == 0)
					|| (ccls == Kd && KBASE(acls) == 1 && acls != Kv)
					|| ccls == acls))
						continue;
					if (is_amd64 && i->op != Ocopy && req(i->arg[n], i->to))
						continue;
					if (is_amd64 && i->op == Osub && n == 1
					&& isreg(i->to) && sr == (int)i->to.val && !req(i->arg[0], i->to))
						continue;
					if (is_amd64 && n == 1
					&& (i->op == Oshl || i->op == Oshr || i->op == Osar || i->op == Orotr))
						continue;
					if (is_amd64 && INRANGE(i->op, Oxsel, Oxsel1)
					&& i->cls == Kw && isreg(i->to) && sr == (int)i->to.val)
						continue;
					if (i->op == Ocopy && i->cls != Kl && i->cls != Kd
					&& isreg(i->to) && sr == (int)i->to.val)
						continue;
					i->arg[n] = TMP(sr);
				}
			}

			/* Redundant full-width copy elimination */
			if (i->op == Ocopy && (i->cls == Kl || i->cls == Kd)
			&& isreg(i->to) && isreg(i->arg[0])) {
				int d = (int)i->to.val;
				int sr = (int)i->arg[0].val;
				if (d == sr
				|| ((has_copy & BIT(d)) && copy_src[d] == sr && copy_cls[d] == i->cls)
				|| ((has_copy & BIT(sr)) && copy_src[sr] == d && copy_cls[sr] == i->cls)) {
					*i = (Ins){.op = Onop};
					bf |= BF_NOP;
					continue;
				}
			}

			/* Constant/symbol register reuse */
			if (rv_valid && rtype(i->arg[0]) == RCon) {
				if (is_amd64 && INRANGE(i->op, Ostoreb, Ostorel)) {
					int ssz = storesz(i);
					const Con *c = &fn->con[i->arg[0].val];
					if ((ssz == 1 || ssz == 2 || ssz == 4 || ssz == 8)
					&& (c->type == CBits
					    || (c->type == CAddr && (c->sym.type & ~SExt) == SGlo && ssz == 8))) {
						int found = cr_find_reg(rv, gpr0, rv_valid, -1,
							c->type, c->sym, c->bits.i, ssz);
						if (found >= 0)
							i->arg[0] = TMP(found);
					}
				} else if (is_amd64 && i->op == Ocopy && !KBASE(i->cls)
				&& rtype(i->to) == RSlot) {
					const Con *c = &fn->con[i->arg[0].val];
					if ((c->type == CAddr && (c->sym.type & ~SExt) == SGlo && i->cls == Kl)
					|| (c->type == CBits && (i->cls == Kl || i->cls == Kw))) {
						int msz = (i->cls == Kl) ? 8 : 4;
						int found = cr_find_reg(rv, gpr0, rv_valid, -1,
							c->type, c->sym, c->bits.i, msz);
						if (found >= 0)
							i->arg[0] = TMP(found);
					}
				}
			}

			int cr_handled = 0;
			if ((i->op == Ocopy || i->op == Oaddr) && !KBASE(i->cls)
			&& (i->op != Oaddr || i->cls == Kl)
			&& isreg(i->to) && (gpr_mask & BIT(i->to.val))
			&& rtype(i->arg[0]) == RCon) {
				int dst = (int)i->to.val;
				int didx = dst - gpr0;
				int cls = (i->op == Oaddr) ? Kl : i->cls;
				const Con *c = &fn->con[i->arg[0].val];
				if ((c->type == CAddr && (c->sym.type & ~SExt) == SGlo && cls == Kl)
				|| (c->type == CBits && (cls == Kw || cls == Kl))) {
					int64_t nbits = (c->type == CBits && cls == Kw)
						? (int64_t)(uint32_t)c->bits.i
						: c->bits.i;
					if ((rv_valid & BIT(dst)) && rv[didx].cls == cls
					&& rv[didx].type == c->type && rv[didx].bits == nbits
					&& (c->type != CAddr || symeq(rv[didx].sym, c->sym))
					&& !(dst == jtbl_reg && cls == Kw)) {
						*i = (Ins){.op = Onop};
						bf |= BF_NOP;
						continue;
					}
					if (rv_valid) {
						int worth = 0;
						if (c->type == CAddr)
							worth = 1;
						else if (nbits != 0)
							worth = is_amd64 ? 1 : !cr_arm64_single_imm(nbits, cls == Kl);
						if (worth) {
							int msz = (cls == Kl) ? 8 : 4;
							int found = cr_find_reg(rv, gpr0, rv_valid, dst,
								c->type, c->sym, nbits, msz);
							if (found >= 0) {
								i->op = Ocopy;
								i->cls = cls;
								i->arg[0] = TMP(found);
								i->arg[1] = R;
							}
						}
					}
					rv_valid |= BIT(dst);
					rv[didx].cls = (uchar)cls;
					rv[didx].type = (uchar)c->type;
					rv[didx].sym = c->sym;
					rv[didx].bits = nbits;
					cr_handled = 1;
				}
			}

			if (has_copy) {
				wmask = (f & PRF_SAFE_WRITE)
					? (isreg(i->to) ? BIT(i->to.val) : 0)
					: pr_ins_may_write_slow(fn, i, fn_has_tls, f, call_clob, all_regs);
				if (wmask) {
					has_copy &= ~wmask;
					if (has_copy && (wmask & copy_src_mask)) {
						bits m = has_copy, nsm = 0;
						while (m) {
							int r = bs_firstbit(m);
							m &= m - 1;
							if (wmask & BIT(copy_src[r]))
								has_copy &= ~BIT(r);
							else
								nsm |= BIT(copy_src[r]);
						}
						copy_src_mask = nsm;
					}
					if (!has_copy)
						copy_src_mask = 0;
				}
			}

			if (i->op == Ocopy && isreg(i->to)) {
				int dst = (int)i->to.val;
				if (!(forbidden & BIT(dst))) {
					if (!(bf & BF_REG_COPY)) {
						bf |= BF_REG_COPY;
						fc = k;
					}
					any_reg_copy = 1;
				}
				if (isreg(i->arg[0])) {
					int sr = (int)i->arg[0].val;
					if (dst != sr && !(forbidden & BIT(dst)) && !(forbidden & BIT(sr))) {
						copy_src[dst] = (int8_t)sr;
						copy_cls[dst] = (uint8_t)i->cls;
						has_copy |= BIT(dst);
						copy_src_mask |= BIT(sr);
					}
					if (!cr_handled && !KBASE(i->cls) && (gpr_mask & BIT(dst))) {
						if (rv_valid & BIT(sr)) {
							int didx = dst - gpr0, sidx = sr - gpr0;
							if (i->cls == Kl && rv[sidx].cls == Kl) {
								rv[didx] = rv[sidx];
								rv_valid |= BIT(dst);
							} else if (i->cls == Kw && rv[sidx].type == CBits) {
								rv[didx].cls = Kw;
								rv[didx].type = CBits;
								rv[didx].bits = (int64_t)(uint32_t)rv[sidx].bits;
								rv_valid |= BIT(dst);
							} else {
								rv_valid &= ~BIT(dst);
							}
						} else {
							rv_valid &= ~BIT(dst);
						}
						cr_handled = 1;
					}
				}
			}

			if (!cr_handled && rv_valid) {
				if (!(f & PRF_SAFE_WRITE))
					rv_valid = 0;
				else if (isreg(i->to))
					rv_valid &= ~BIT(i->to.val);
			}

			if (f & PRF_SIMPLE) {
				rd = pr_arg_reads(fn, i);
				ki = (isreg(i->to) && !(i->op == Ocopy && req(i->to, i->arg[0])))
					? BIT(i->to.val) : 0;
			} else {
				rd = pr_ins_reads_slow(fn, i, is_amd64, all_regs);
				ki = pr_ins_must_kill(i, f);
			}
			g |= rd & ~kl;
			kl |= ki;
		}

		if (b->jmp.type == Jret0) {
			if (rtype(b->jmp.arg) == RCall)
				ju |= T.retregs(b->jmp.arg, 0);
			else if (fn->retok == 1 && rtype(fn->retarg) == RCall)
				ju |= T.retregs(fn->retarg, 0);
			else
				ju |= all_regs;
		} else if (isret(b->jmp.type)) {
			ju |= all_regs;
		} else if (rtype(b->jmp.arg) == RCall) {
			ju |= T.retregs(b->jmp.arg, 0);
		} else if (isreg(b->jmp.arg)) {
			ju |= BIT(b->jmp.arg.val);
		}

		bgen[bi] = g;
		bkill[bi] = kl;
		bjmp[bi] = ju;
		blk_flags[bi] = bf;
		first_copy[bi] = fc;
		if (bf & BF_NOP)
			any_nop = 1;

		if (nblk > 1) {
			int has_fwd_succ = (b->s1 && b->s1->id > bi) || (b->s2 && b->s2->id > bi) || (b->jmp.type == Jjtbl);
			cfg_has[bi] = has_copy;
			blk_rv_valid[bi] = rv_valid;
			if (has_fwd_succ) {
			if (has_copy) {
				int8_t *ds = cfg_src + (size_t)bi * 64;
				uint8_t *dc = cfg_cls + (size_t)bi * 64;
				bits m = has_copy;
				while (m) {
					int r = bs_firstbit(m);
					m &= m - 1;
					ds[r] = copy_src[r];
					dc[r] = copy_cls[r];
				}
			}
			if (rv_valid) {
				CrVal *dv = rv_out + (size_t)bi * stride;
				bits m = rv_valid;
				while (m) {
					int r = bs_firstbit(m);
					m &= m - 1;
					dv[r - gpr0] = rv[r - gpr0];
				}
			}
			}
		}
	}



	if (any_reg_copy) {
		if (nblk <= PrStkBlk) {
			in = stk_in;
			out = stk_out;
			memset(in, 0, (size_t)nblk * sizeof(*in));
			memset(out, 0, (size_t)nblk * sizeof(*out));
		} else {
			in = alloc((size_t)nblk * sizeof(*in));
			out = alloc((size_t)nblk * sizeof(*out));
		}

		if (nblk == 1) {
			out[0] = bjmp[0];
			converged = 1;
		} else {
			converged = 0;
			for (int iter = 0; iter < 64; iter++) {
				int changed = 0;
				for (uint bi = nblk; bi > 0; ) {
					Blk *b;
					bits live;
					bi--;
					b = fn->rpo[bi];
					live = bjmp[bi];
					if (b->s1) live |= in[b->s1->id];
					if (b->s2) live |= in[b->s2->id];
					if (b->jmp.type == Jjtbl) {
						for (uint32_t j = 0; j < b->njtbl; j++)
							if (b->jtbl[j]) live |= in[b->jtbl[j]->id];
					}
					out[bi] = live;
					live = bgen[bi] | (live & ~bkill[bi]);
					if (live != in[bi]) {
						in[bi] = live;
						changed = 1;
					}
				}
				if (!changed) {
					converged = 1;
					break;
				}
			}
		}

		if (converged) {
			for (uint bi = 0; bi < nblk; bi++) {
				if (!(blk_flags[bi] & BF_REG_COPY))
					continue;
				Blk *b = fn->rpo[bi];
				bits live = out[bi];

				uint stop_k = first_copy[bi];
				for (uint k = b->nins; k > stop_k; k--) {
					Ins *i = &b->ins[k - 1];
					uint8_t f;
					if (i->op == Onop || i->op == Odbgloc)
						continue;

					if (i->op == Ocopy && isreg(i->to)) {
						int rB = (int)i->to.val;
						if (!(forbidden & BIT(rB)) && !(live & BIT(rB))) {
							*i = (Ins){.op = Onop};
							blk_flags[bi] |= BF_NOP;
							any_nop = 1;
							continue;
						}
						if (isreg(i->arg[0])) {
							int rA = (int)i->arg[0].val;
							if (rB != rA
							&& !(forbidden & BIT(rB)) && !(forbidden & BIT(rA))
							&& !(live & BIT(rA))) {
								int steps = 0, coalesced = 0;
								for (uint j = k - 1; j > 0 && steps < 6; j--) {
									Ins *p = &b->ins[j - 1];
									uint8_t pf;
									bits pread, pwrite;
									if (p->op == Onop || p->op == Odbgloc)
										continue;
									steps++;
									pf = opf[p->op];
									if ((pf & PRF_BARRIER) || (fn_has_tls && (cr_ref_is_tls(fn, p->arg[0]) || cr_ref_is_tls(fn, p->arg[1]))))
										break;
									pread = (pf & PRF_SIMPLE)
										? pr_arg_reads(fn, p)
										: pr_ins_reads_slow(fn, p, is_amd64, all_regs);
									pwrite = (pf & PRF_SAFE_WRITE)
										? (isreg(p->to) ? BIT(p->to.val) : 0)
										: pr_ins_may_write_slow(fn, p, fn_has_tls, pf, call_clob, all_regs);
									if (isreg(p->to) && (int)p->to.val == rA) {
										if (p->cls == i->cls
										&& pr_ins_must_kill(p, pf) == BIT(rA)
										&& !(pwrite & ~BIT(rA))
										&& !(p->op == Ocopy && p->cls != Kl && p->cls != Kd && req(p->arg[0], TMP(rB)))
										&& pr_bwd_op_ok(p, rB, is_amd64, opf)) {
											p->to = TMP(rB);
											*i = (Ins){.op = Onop};
											blk_flags[bi] |= BF_NOP;
											any_nop = 1;
											coalesced = 1;
										}
										break;
									}
									if ((pread | pwrite) & (BIT(rA) | BIT(rB)))
										break;
								}
								if (coalesced)
									continue;
							}
						}
					}

					f = opf[i->op];
					if (f & PRF_SIMPLE) {
						if (isreg(i->to) && !(i->op == Ocopy && req(i->to, i->arg[0])))
							live &= ~BIT(i->to.val);
						live |= pr_arg_reads(fn, i);
					} else if (i->op == Ocall) {
						bits retm = (rtype(i->arg[1]) == RCall) ? T.retregs(i->arg[1], 0) : 0;
						live &= ~(call_clob | retm);
						live |= pr_ins_reads_slow(fn, i, is_amd64, all_regs);
					} else {
						live &= ~pr_ins_must_kill(i, f);
						live |= pr_ins_reads_slow(fn, i, is_amd64, all_regs);
					}
				}
			}
		}
	}

	if (any_nop) {
		for (uint bi = 0; bi < nblk; bi++) {
			if (!(blk_flags[bi] & BF_NOP))
				continue;
			Blk *b = fn->rpo[bi];
			uint w = 0;
			for (uint k = 0; k < b->nins; k++) {
				if (b->ins[k].op != Onop) {
					if (w != k)
						b->ins[w] = b->ins[k];
					w++;
				}
			}
			b->nins = w;
		}
	}
}

/* Tidies a function after register allocation. pion's copy of QBE also merges
 * equal ends of blocks here; that would give the traps of two places in the
 * source one place in the code. */
void
compact_spill_slots(Fn *fn)
{
	fuse_dead_reloads(fn);
	color_spill_slots(fn);
	post_rega_copy_opt(fn);
}

static int
sp_slot_load(const Ins *x, int *out_s, int *out_r, int *out_cls)
{
	int c, r;

	if ((x->op != Oload && x->op != Ocopy && x->op != Oloaduw)
	|| rtype(x->arg[0]) != RSlot || rsval(x->arg[0]) < 0
	|| !isreg(x->to))
		return 0;
	c = x->op == Oloaduw ? Kw : x->cls;
	if (c != Kw && c != Kl && c != Ks && c != Kd)
		return 0;
	r = x->to.val;
	if (KBASE(c) == 0) {
		/* Exclude arm64's trailing 3 GPR slots: FP, LR, SP. */
		if (r < T.gpr0 || r >= T.gpr0 + T.ngpr - 3)
			return 0;
	} else {
		if (r < T.fpr0 || r >= T.fpr0 + T.nfpr)
			return 0;
	}
	*out_s = rsval(x->arg[0]);
	*out_r = r;
	*out_cls = c;
	return 1;
}

static int
sp_slot_store(const Ins *x, int *out_s, int *out_cls)
{
	int c;
	Ref s, src;

	if ((x->op == Ostorew || x->op == Ostorel)
	&& rtype(x->arg[1]) == RSlot && rsval(x->arg[1]) >= 0) {
		c = x->op == Ostorel ? Kl : Kw;
		s = x->arg[1];
		src = x->arg[0];
	} else if ((x->op == Ostores || x->op == Ostored)
	&& rtype(x->arg[1]) == RSlot && rsval(x->arg[1]) >= 0) {
		c = x->op == Ostored ? Kd : Ks;
		s = x->arg[1];
		src = x->arg[0];
	} else if (x->op == Ocopy
	&& rtype(x->to) == RSlot && rsval(x->to) >= 0) {
		c = x->cls;
		if (c != Kw && c != Kl && c != Ks && c != Kd)
			return 0;
		s = x->to;
		src = x->arg[0];
	} else
		return 0;

	if (KBASE(c) == 0) {
		/* Exclude arm64's trailing 3 GPR slots: FP, LR, SP. */
		if (!((isreg(src) && src.val >= T.gpr0 && src.val < T.gpr0 + T.ngpr - 3)
		   || (rtype(src) == RCon && req(src, CON_Z))))
			return 0;
	} else {
		if (!(isreg(src) && src.val >= T.fpr0 && src.val < T.fpr0 + T.nfpr))
			return 0;
	}
	*out_s = rsval(s);
	*out_cls = c;
	return 1;
}

void
sort_slot_runs(Fn *fn)
{
	Blk *b;

	if (fn->slot <= 0)
		return;

	for (b = fn->start; b; b = b->link) {
		uint r, w, i, j, k, m, t, nins = b->nins;
		int n_ld = 0, n_st = 0;
		Ins *ins = b->ins;

		if (nins < 2)
			continue;
		w = 0;
		for (r = 0; r < nins; r++) {
			const Ins *p = &ins[r];
			if (p->op == Onop)
				continue;
			if (rtype(p->arg[0]) == RSlot)
				n_ld++;
			if (rtype(p->arg[1]) == RSlot || rtype(p->to) == RSlot)
				n_st++;
			if (w != r)
				ins[w] = *p;
			w++;
		}
		b->nins = w;

		if (n_ld >= 2) {
			for (i = 0; i < b->nins; ) {
				int si, ri, ci;
				uint64_t seen_gpr = 0, seen_fpr = 0;

				if (rtype(b->ins[i].arg[0]) != RSlot || !sp_slot_load(&b->ins[i], &si, &ri, &ci)) {
					i++;
					continue;
				}
				if (KBASE(ci) == 0)
					seen_gpr |= 1ULL << (uint)(ri - T.gpr0);
				else
					seen_fpr |= 1ULL << (uint)(ri - T.fpr0);
				j = i + 1;
				while (j < b->nins) {
					int sj, rj, cj;
					uint64_t bit;

					if (rtype(b->ins[j].arg[0]) != RSlot || !sp_slot_load(&b->ins[j], &sj, &rj, &cj))
						break;
					if (KBASE(cj) == 0) {
						bit = 1ULL << (uint)(rj - T.gpr0);
						if (seen_gpr & bit)
							break;
						seen_gpr |= bit;
					} else {
						bit = 1ULL << (uint)(rj - T.fpr0);
						if (seen_fpr & bit)
							break;
						seen_fpr |= bit;
					}
					j++;
				}
				if (j - i >= 2) {
					for (k = i + 1; k < j; k++) {
						Ins key = b->ins[k];
						int ks, kr, kc;
						sp_slot_load(&key, &ks, &kr, &kc);
						m = k;
						while (m > i) {
							int ms, mr, mc;
							sp_slot_load(&b->ins[m - 1], &ms, &mr, &mc);
							if (mc < kc || (mc == kc && ms <= ks))
								break;
							b->ins[m] = b->ins[m - 1];
							m--;
						}
						b->ins[m] = key;
					}
				}
				i = j;
			}
		}

		if (n_st >= 2) {
			for (i = 0; i < b->nins; ) {
				int si, ci;

				if ((rtype(b->ins[i].arg[1]) != RSlot && rtype(b->ins[i].to) != RSlot)
				|| !sp_slot_store(&b->ins[i], &si, &ci)) {
					i++;
					continue;
				}
				j = i + 1;
				while (j < b->nins && j - i < 64) {
					int sj, cj, wj, overlap = 0;

					if ((rtype(b->ins[j].arg[1]) != RSlot && rtype(b->ins[j].to) != RSlot)
					|| !sp_slot_store(&b->ins[j], &sj, &cj))
						break;
					wj = (cj == Kl || cj == Kd) ? 2 : 1;
					for (t = i; t < j; t++) {
						int st, ct, wt;
						sp_slot_store(&b->ins[t], &st, &ct);
						wt = (ct == Kl || ct == Kd) ? 2 : 1;
						if (sj < st + wt && st < sj + wj) {
							overlap = 1;
							break;
						}
					}
					if (overlap)
						break;
					j++;
				}
				if (j - i >= 2) {
					for (k = i + 1; k < j; k++) {
						Ins key = b->ins[k];
						int ks, kc;
						sp_slot_store(&key, &ks, &kc);
						m = k;
						while (m > i) {
							int ms, mc;
							sp_slot_store(&b->ins[m - 1], &ms, &mc);
							if (mc < kc || (mc == kc && ms <= ks))
								break;
							b->ins[m] = b->ins[m - 1];
							m--;
						}
						b->ins[m] = key;
					}
				}
				i = j;
			}
		}
	}
}
