#include "all.h"

#ifdef TEST_PMOV
	#undef assert
	#define assert(x) assert_test(#x, x)
#endif

typedef struct RMap RMap;
typedef struct SnapMap SnapMap;

struct SnapMap {
	int t[Tmp0];
	int r[Tmp0];
	int n;
};

struct RMap {
	int t[Tmp0];
	int r[Tmp0];
	int w[Tmp0];     /* wait list, for unmatched hints */
	bits rmask;      /* occupied physical registers (< Tmp0) */
	int n;
};

enum {
	NPm = 64,      /* initial capacity of a parallel move */
};

typedef struct Rega Rega;
struct Rega {
	Tmp *tmp;       /* function temporaries */
	Mem *mem;       /* function mem references */
	int8_t *cur_reg; /* O(1) temp >= Tmp0 -> phys reg in active RMap, or -1 */
	Seg *seg;       /* ranges and their registers from color() */
	int *segof;     /* temp -> its range at this point, or -1 */
	int8_t *aux_reg; /* O(1) temp >= Tmp0 -> phys reg for snapshots, or -1 */
	bits gpr_mask;  /* bitmask of [T.gpr0, T.gpr0 + T.ngpr) */
	bits fpr_mask;  /* bitmask of [T.fpr0, T.fpr0 + T.nfpr) */
	bits rsave_mask; /* bitmask of all T.rsave[] registers */
	bits rglob;     /* cached T.rglob */
	bits regu;      /* registers used */
	int keep;       /* the first slot of keepregs() */
	int loop;       /* current loop level */
	int hascall;    /* current block contains a call */
};

static THREAD Fn *curfn;      /* current function */
static THREAD int pmslot;     /* lazy scratch stack slot for slot-involved pm cycles */
static THREAD bits regu;      /* registers used (synced with Rega for pmgen) */
static THREAD Tmp *tmp;       /* function temporaries */
MAKESURE(tmp0_fits_int8, Tmp0 <= 127);
static THREAD bits gpr_mask;  /* bitmask of [T.gpr0, T.gpr0 + T.ngpr) */
static THREAD bits fpr_mask;  /* bitmask of [T.fpr0, T.fpr0 + T.nfpr) */
static THREAD bits rsave_mask; /* bitmask of all T.rsave[] registers */
static THREAD struct {
	Ref src, dst;
	int cls;
} *pm;                 /* parallel move constructed (grows) */
static THREAD int npm;        /* size of pm */
static THREAD bits pmlive;    /* registers in use around the parallel move */

static THREAD uint stmov;     /* stats: added moves */
static THREAD uint stblk;     /* stats: added blocks */

static inline int *
hint(Tmp *tp, int t)
{
	return &tp[phicls(t, tp)].hint.r;
}

static void
sethint0(Rega *rg, int t, int r, int strict)
{
	Tmp *tp = rg->tmp;
	Tmp *p;
	int av;

	p = &tp[phicls(t, tp)];
	av = (p->hint.m & BIT(r)) != 0;
	if (av && (strict || rg->hascall))
		return;
	if (p->hint.r == -1 || p->hint.w < rg->loop
	|| (!av && p->hint.w == rg->loop && (p->hint.m & BIT(p->hint.r)) != 0)) {
		p->hint.r = r;
		p->hint.w = rg->loop;
		tp[t].visit = -1;
	}
}

static inline void
snapshot(SnapMap *dst, RMap *src)
{
	memcpy(dst->t, src->t, src->n * sizeof src->t[0]);
	memcpy(dst->r, src->r, src->n * sizeof src->r[0]);
	dst->n = src->n;
}

static inline int
snap_find(SnapMap *m, int t)
{
	for (int i=0; i<m->n; i++)
		if (m->t[i] == t)
			return m->r[i];
	return -1;
}

static inline Ref
snap_rref(Tmp *tp, SnapMap *m, int t)
{
	int r = snap_find(m, t);
	if (r == -1) {
		int s = tp[t].slot;
		assert(s != -1 && "should have spilled");
		return SLOT(s);
	}
	return TMP(r);
}

static inline void
snap_load(SnapMap *m, int8_t *tab)
{
	for (int i=0; i<m->n; i++) {
		int t = m->t[i];
		if (t >= Tmp0)
			tab[t] = (int8_t)m->r[i];
	}
}

static inline void
snap_unload(SnapMap *m, int8_t *tab)
{
	for (int i=0; i<m->n; i++) {
		int t = m->t[i];
		if (t >= Tmp0)
			tab[t] = -1;
	}
}

static inline Ref
tab_rref(Tmp *tp, int8_t *tab, int t)
{
	int r = (t < Tmp0) ? t : (int)tab[t];
	if (r == -1) {
		int s = tp[t].slot;
		assert(s != -1 && "should have spilled");
		return SLOT(s);
	}
	return TMP(r);
}

static inline int
cur_has(const Rega *rg, const RMap *m, int t)
{
	return t < Tmp0 ? ((m->rmask & BIT(t)) != 0) : (rg->cur_reg[t] >= 0);
}

static inline int
cur_find(const Rega *rg, const RMap *m, int t)
{
	return t < Tmp0 ? ((m->rmask & BIT(t)) ? t : -1) : (int)rg->cur_reg[t];
}

static inline void
radd(Rega *rg, RMap *m, int t, int r)
{
	assert((t >= Tmp0 || t == r) && "invalid temporary");
	assert(((T.gpr0 <= r && r < T.gpr0 + T.ngpr)
		|| (T.fpr0 <= r && r < T.fpr0 + T.nfpr))
		&& "invalid register");
	assert(!cur_has(rg, m, t) && "temporary has mapping");
	assert(!(m->rmask & BIT(r)) && "register already allocated");
	assert(m->n <= T.ngpr+T.nfpr && "too many mappings");
	m->rmask |= BIT(r);
	if (t >= Tmp0)
		rg->cur_reg[t] = (int8_t)r;
	m->t[m->n] = t;
	m->r[m->n] = r;
	m->n++;
	rg->regu |= BIT(r);
}

/* the register that color() chose for t at this point, or -1 */
static inline int
want(const Rega *rg, int t)
{
	int s = rg->segof[t];
	return s != -1 ? rg->seg[s].reg : -1;
}

/* going backwards, t's range ends here */
static inline void
segend(Rega *rg, int t)
{
	if (t >= Tmp0 && rg->segof[t] != -1)
		rg->segof[t] = rg->seg[rg->segof[t]].next;
}

static Ref
ralloctry(Rega *rg, RMap *m, int t, int try)
{
	Tmp *tp = rg->tmp;
	bits regs, rmask_cls, avail;
	int h, r, w;

	if (t < Tmp0) {
		assert(m->rmask & BIT(t));
		return TMP(t);
	}
	if (rg->cur_reg[t] >= 0)
		return TMP(rg->cur_reg[t]);
	w = want(rg, t);
	r = w;
	if (r == -1 || (m->rmask & BIT(r)))
		r = tp[t].visit;
	if (r == -1 || (m->rmask & BIT(r)))
		r = *hint(tp, t);
	if (r == -1 || (m->rmask & BIT(r))) {
		if (try)
			return R;
		regs = tp[phicls(t, tp)].hint.m | m->rmask;
		rmask_cls = KBASE(tp[t].cls) == 0 ? rg->gpr_mask : rg->fpr_mask;
		avail = (~regs) & rmask_cls;
		if (avail) {
			r = bs_firstbit(avail);
			goto Found;
		}
		avail = (~m->rmask) & rmask_cls;
		if (avail) {
			r = bs_firstbit(avail);
			goto Found;
		}
		die("no more regs");
	}
Found:
	radd(rg, m, t, r);
	sethint0(rg, t, r, 0);
	tp[t].visit = r;
	h = *hint(tp, t);
	if (r != w && h != -1 && h != r
	&& (!rg->hascall || (tp[phicls(t, tp)].hint.m & BIT(h)) == 0))
		m->w[h] = t;
	return TMP(r);
}

static inline Ref
ralloc(Rega *rg, RMap *m, int t)
{
	return ralloctry(rg, m, t, 0);
}

static int
rfree(Rega *rg, RMap *m, int t)
{
	int i, k, n, r;

	assert(t >= Tmp0 || !(BIT(t) & rg->rglob));
	r = cur_find(rg, m, t);
	if (r < 0)
		return -1;
	n = m->n;
	for (i=0; m->t[i] != t; i++)
		assert(i+1 < n);
	m->rmask &= ~BIT(r);
	if (t >= Tmp0)
		rg->cur_reg[t] = -1;
	n--;
	m->n = n;
	for (k=i; k<n; k++) {
		m->t[k] = m->t[k+1];
		m->r[k] = m->r[k+1];
	}
	assert(t >= Tmp0 || t == r);
	return r;
}

static void
mdump(SnapMap *m)
{
	int i;

	for (i=0; i<m->n; i++)
		if (m->t[i] >= Tmp0)
			fprintf(stderr, " (%s, R%d)",
				tmp[m->t[i]].name,
				m->r[i]);
	fprintf(stderr, "\n");
}

static void
pmadd(Ref src, Ref dst, int k)
{
	/* An edge can carry more than NPm live values (e.g. a loop
	 * rotating 70 locals): grow instead of dying.
	 */
	if (!pm)
		pm = vnew(NPm, sizeof pm[0], PHeap);
	vgrow(&pm, npm+1);
	pm[npm].src = src;
	pm[npm].dst = dst;
	pm[npm].cls = k;
	npm++;
}

enum PMStat { ToMove, Moving, Moved };

static Ref
pmscratch(void)
{
	if (pmslot == -1) {
		if (!curfn)
			die("pmscratch without fn");
		/* Reserve 4 x 4-byte units (16 bytes) so fn->slot grows by a
		 * multiple of 4, preserving 16-byte alignment of all existing
		 * slots and giving pmslot 16-byte alignment on arm64/rv64/rbp. */
		if (curfn->slot > INT_MAX - 4)
			die("stack frame too large");
		pmslot = curfn->slot;
		curfn->slot += 4;
	}
	return SLOT(pmslot);
}

/* a register that no value uses around the parallel move, or -1; a
 * callee-saved one only if the function already saves it */
static int
pmfree(int k)
{
	bits b;
	int i;

	b = pmlive | T.rglob;
	for (i=0; i<npm; i++) {
		if (rtype(pm[i].src) == RTmp)
			b |= BIT(pm[i].src.val);
		if (rtype(pm[i].dst) == RTmp)
			b |= BIT(pm[i].dst.val);
	}
	b = ~b & (KBASE(k) == 0 ? gpr_mask : fpr_mask) & (rsave_mask | regu);
	return b ? bs_firstbit(b) : -1;
}

static int
pmrec(enum PMStat *status, int *stk, int depth, int i, int *k, int *slotcyc)
{
	int j, c, p, pos, hasslot, r;
	Ref s;

	/* note, this routine might emit
	 * too many large instructions
	 */
	if (req(pm[i].src, pm[i].dst)) {
		status[i] = Moved;
		return -1;
	}
	assert(KBASE(pm[i].cls) == KBASE(*k));
	if (pm[i].cls > *k)
		*k = pm[i].cls; /* a base's classes go by size */
	for (j=0; j<npm; j++)
		if (req(pm[j].dst, pm[i].src))
			break;
	switch (j == npm ? Moved : status[j]) {
	case Moving:
		c = j; /* start of cycle */
		stk[depth] = i;
		for (pos = depth; pos >= 0 && stk[pos] != j; pos--)
			;
		assert(pos >= 0);
		hasslot = 0;
		for (p = pos; p <= depth; p++) {
			int e = stk[p];
			if (rtype(pm[e].src) == RSlot || rtype(pm[e].dst) == RSlot) {
				hasslot = 1;
				break;
			}
		}
		r = pmfree(pm[i].cls);
		if (hasslot || r != -1) {
			/* Break the cycle with copies through a free register:
			 * processors rename plain copies away, while a swap is
			 * three operations with latency. Without a free one, a
			 * cycle with a stack slot goes through a scratch slot,
			 * so Oswap is strictly register-to-register. Emitted in
			 * reverse execution order:
			 *   last  (emitted first): pm[i].dst = copy s
			 *   mid                  : pm[e].dst = copy pm[e].src
			 *   first (emitted last) : s = copy pm[i].src
			 */
			s = r != -1 ? TMP(r) : pmscratch();
			if (r != -1)
				regu |= BIT(r);
			emit(Ocopy, pm[i].cls, pm[i].dst, s, R);
			for (p = depth - 1; p >= pos; p--) {
				int e = stk[p];
				emit(Ocopy, pm[e].cls, pm[e].dst, pm[e].src, R);
			}
			emit(Ocopy, pm[i].cls, s, pm[i].src, R);
			*slotcyc = 1;
		} else {
			emit(Oswap, *k, R, pm[i].src, pm[i].dst);
		}
		break;
	case ToMove:
		status[i] = Moving;
		stk[depth] = i;
		c = pmrec(status, stk, depth + 1, j, k, slotcyc);
		if (c == i) {
			c = -1; /* end of cycle */
			*slotcyc = 0;
			break;
		}
		if (c != -1) {
			if (!*slotcyc)
				emit(Oswap, *k, R, pm[i].src, pm[i].dst);
			break;
		}
		/* fall through */
	case Moved:
		c = -1;
		emit(Ocopy, pm[i].cls, pm[i].dst, pm[i].src, R);
		break;
	default:
		die("unreachable");
	}
	status[i] = Moved;
	return c;
}

static THREAD enum PMStat *status;
static THREAD int *stk;

static void
pmgen()
{
	int i, slotcyc;

	if (!status)
		status = vnew(NPm, sizeof status[0], PHeap);
	if (!stk)
		stk = vnew(NPm, sizeof stk[0], PHeap);
	vgrow(&status, npm);
	vgrow(&stk, npm);
	memset(status, 0, (size_t)npm * sizeof status[0]);
	assert(!npm || status[npm-1] == ToMove);
	for (i=0; i<npm; i++)
		if (status[i] == ToMove) {
			slotcyc = 0;
			pmrec(status, stk, 0, i, (int[]){pm[i].cls}, &slotcyc);
		}
}

static void
move(Rega *rg, int r, Ref to, RMap *m)
{
	int n, t, r1;

	r1 = req(to, R) ? -1 : rfree(rg, m, to.val);
	if (r1 != -1)
		segend(rg, to.val);
	if (m->rmask & BIT(r)) {
		/* r is used and not by to */
		assert(r1 != r);
		for (n=0; m->r[n] != r; n++)
			assert(n+1 < m->n);
		t = m->t[n];
		rfree(rg, m, t);
		m->rmask |= BIT(r);
		ralloc(rg, m, t);
		m->rmask &= ~BIT(r);
	}
	t = req(to, R) ? r : to.val;
	radd(rg, m, t, r);
}

static inline int
regcpy(Ins *i)
{
	return i->op == Ocopy && isreg(i->arg[0]);
}

static Ins *
dopm(Rega *rg, Blk *b, Ins *i, RMap *m)
{
	SnapMap m0;
	Tmp *tp = rg->tmp;
	int8_t *aux_reg = rg->aux_reg;
	int n, r, r1, t, s;
	Ins *i1, *ip;
	bits def, m0_rmask = 0, clob_drop = 0;

	snapshot(&m0, m);
	i1 = ++i;
	do {
		i--;
		move(rg, i->arg[0].val, i->to, m);
	} while (i != b->ins && regcpy(i-1));
	assert(m0.n <= m->n);
	if (i != b->ins && (i-1)->op == Ocall) {
		def = T.retregs((i-1)->arg[1], 0) | rg->rglob
			| ~callregs(i-1);
		bits rs_keep = T.argregs((i-1)->arg[1], 0) | rg->rglob;
		for (r=0; T.rsave[r]>=0; r++) {
			int rr = T.rsave[r];
			if (!(BIT(rr) & def)) {
				if (!(m->rmask & BIT(rr))) {
					/* Unoccupied caller-saved reg: reserve in rmask and regu.
					 * Only materialize into m->t/m->r if Ocall keeps it. */
					m->rmask |= BIT(rr);
					rg->regu |= BIT(rr);
					if (BIT(rr) & rs_keep) {
						m->t[m->n] = rr;
						m->r[m->n] = rr;
						m->n++;
					} else {
						clob_drop |= BIT(rr);
					}
				} else {
					move(rg, rr, R, m);
				}
			}
		}
	}
	for (n=0; n<m0.n; n++) {
		int mt = m0.t[n];
		if (mt < Tmp0)
			m0_rmask |= BIT(mt);
		else
			aux_reg[mt] = (int8_t)m0.r[n];
	}
	for (npm=0, n=0; n<m->n; n++) {
		t = m->t[n];
		s = tp[t].slot;
		r1 = m->r[n];
		r = (t < Tmp0) ? ((m0_rmask & BIT(t)) ? t : -1) : (int)aux_reg[t];
		if (r != -1)
			pmadd(TMP(r1), TMP(r), tp[t].cls);
		else if (s != -1)
			pmadd(TMP(r1), SLOT(s), tp[t].cls);
	}
	snap_unload(&m0, aux_reg);
	for (ip=i; ip<i1; ip++) {
		if (!req(ip->to, R))
			rfree(rg, m, ip->to.val);
		r = ip->arg[0].val;
		if (!cur_has(rg, m, r))
			radd(rg, m, r, r);
	}
	if (clob_drop)
		m->rmask &= ~clob_drop;
	pmlive = 0; /* the move holds every value */
	regu = rg->regu;
	pmgen();
	rg->regu = regu;
	return i;
}

static inline int
prio1(Tmp *tp, Ref r1, Ref r2)
{
	/* trivial heuristic to begin with,
	 * later we can use the distance to
	 * the definition instruction
	 */
	(void) r2;
	return *hint(tp, r1.val) != -1;
}

static inline void
insert(Tmp *tp, Ref *r, Ref **rs, int p)
{
	int i;

	rs[i = p] = r;
	while (i-- > 0 && prio1(tp, *r, *rs[i])) {
		rs[i+1] = rs[i];
		rs[i] = r;
	}
}

/* A call that keeps all registers: the block stores those that it changes and
 * that hold values, and loads them behind it.  Vectors have the first slots,
 * so that each is aligned. */
static Ins *
keepregs(Rega *rg, Fn *fn, Ins *i, bits rs, RMap *cur)
{
	static const int as[] = {Kl, Kl, Kd, Kd, Kv};
	Ins call;
	int k, w, t, r, s, vec, slot[Tmp0];

	call = *i;
	curi++;
	s = rg->keep;
	for (vec=1; vec>=0; vec--)
		for (k=0; k<cur->n; k++) {
			t = cur->t[k];
			slot[k] = vec ? -1 : slot[k];
			if (t < Tmp0 || !(BIT(cur->r[k]) & rg->rsave_mask)
			|| (rg->tmp[t].cls == Kv) != vec)
				continue;
			slot[k] = s;
			s += vec ? 4 : 2;
		}
	if (fn->slot < s)
		fn->slot = s;
	for (k=0, w=0; k<cur->n; k++) {
		t = cur->t[k];
		r = cur->r[k];
		if (t < Tmp0 && !(BIT(r) & rs)) {
			cur->rmask &= ~BIT(r);
			continue;
		}
		cur->t[w] = t;
		cur->r[w] = r;
		slot[w++] = slot[k];
		if (slot[k] != -1)
			emit(Oload, as[rg->tmp[t].cls], TMP(r), SLOT(slot[k]), R);
	}
	cur->n = w;
	emiti(call);
	i = curi;
	for (k=0; k<cur->n; k++)
		if (slot[k] != -1)
			emit(Ostorew + as[rg->tmp[cur->t[k]].cls], 0, R,
				TMP(cur->r[k]), SLOT(slot[k]));
	return i;
}

static void
doblk(Rega *rg, Fn *fn, Blk *b, RMap *cur)
{
	Tmp *tp = rg->tmp;
	Mem *mem = rg->mem;
	bits rglob = rg->rglob;
	bits rsave_m = rg->rsave_mask;
	int t, x, r, rf, rt, nr;
	bits rs;
	Ins *i, *i1;
	Mem *m;
	Ref *ra[4];

	if (rtype(b->jmp.arg) == RTmp)
		b->jmp.arg = ralloc(rg, cur, b->jmp.arg.val);
	curi = &insb[NIns];
	for (i1=&b->ins[b->nins]; i1!=b->ins;) {
		emiti(*--i1);
		i = curi;
		rf = -1;
		switch (i->op) {
		case Ocall:
			rs = T.argregs(i->arg[1], 0) | rglob;
			if (iskept(i))
				i = keepregs(rg, fn, i, rs, cur);
			else {
				bits drop = rsave_m & ~rs & cur->rmask;
				if (drop) {
					bits dropped = 0;
					int w = 0;
					for (int k = 0; k < cur->n; k++) {
						int tk = cur->t[k];
						if (tk < Tmp0 && (BIT(tk) & drop)) {
							assert(cur->r[k] == tk);
							dropped |= BIT(tk);
							continue;
						}
						assert(!(BIT(cur->r[k]) & drop));
						cur->t[w] = tk;
						cur->r[w] = cur->r[k];
						w++;
					}
					assert(dropped == drop);
					cur->n = w;
					cur->rmask &= ~drop;
				}
			}
			break;
		case Ocopy:
			if (regcpy(i)) {
				curi++;
				i1 = dopm(rg, b, i1, cur);
				stmov += i+1 - curi;
				continue;
			}
			if (isreg(i->to))
			if (rtype(i->arg[0]) == RTmp)
				sethint0(rg, i->arg[0].val, i->to.val, 1);
			/* fall through */
		default:
			if (!req(i->to, R)) {
				assert(rtype(i->to) == RTmp);
				r = i->to.val;
				if (r < Tmp0 && (BIT(r) & rglob))
					break;
				if (r >= Tmp0 && fn->traps && pinned(i) && !cur_has(rg, cur, r))
					ralloc(rg, cur, r);
				rf = rfree(rg, cur, r);
				segend(rg, r);
				if (rf == -1) {
					assert(!isreg(i->to));
					curi++;
					continue;
				}
				i->to = TMP(rf);
			}
			break;
		}
		for (x=0, nr=0; x<2; x++)
			switch (rtype(i->arg[x])) {
			case RMem:
				m = &mem[i->arg[x].val];
				if (rtype(m->base) == RTmp)
					insert(tp, &m->base, ra, nr++);
				if (rtype(m->index) == RTmp)
					insert(tp, &m->index, ra, nr++);
				break;
			case RTmp:
				insert(tp, &i->arg[x], ra, nr++);
				break;
			}
		for (r=0; r<nr; r++)
			*ra[r] = ralloc(rg, cur, ra[r]->val);
		if (i->op == Ocopy && req(i->to, i->arg[0]))
			curi++;

		/* try to change the register of a hinted
		 * temporary if rf is available */
		if (rf != -1 && (t = cur->w[rf]) != 0)
		if (!(cur->rmask & BIT(rf)) && *hint(tp, t) == rf && want(rg, t) == -1
		&& (rt = rfree(rg, cur, t)) != -1) {
			tp[t].visit = -1;
			ralloc(rg, cur, t);
			assert(cur->rmask & BIT(rf));
			emit(Ocopy, tp[t].cls, TMP(rt), TMP(rf), R);
			stmov += 1;
			cur->w[rf] = 0;
			for (r=0; r<nr; r++)
				if (req(*ra[r], TMP(rt)))
					*ra[r] = TMP(rf);
			/* one could iterate this logic with
			 * the newly freed rt, but in this case
			 * the above loop must be changed */
		}
	}
	idup(b, curi, &insb[NIns]-curi);
}

/* qsort() comparison function to peel
 * loop nests from inside out */
static int
carve(const void *a, const void *b)
{
	Blk *ba, *bb;

	/* todo, evaluate if this order is really
	 * better than the simple postorder */
	ba = *(Blk**)a;
	bb = *(Blk**)b;
	/* what seldom runs follows the choices of the rest */
	if ((ba->freq == 0) != (bb->freq == 0))
		return ba->freq == 0 ? +1 : -1;
	if (ba->loop != bb->loop)
		return ba->loop > bb->loop ? -1 : +1;
	if ((ba->jmp.type == Jjtbl) != (bb->jmp.type == Jjtbl))
		return ba->jmp.type == Jjtbl ? -1 : +1;
	return ba->id > bb->id ? -1 : ba->id < bb->id;
}

/* comparison function to order temporaries
 * for allocation at the end of blocks */
static inline int
prio2(Tmp *tp, int t1, int t2)
{
	if ((tp[t1].visit ^ tp[t2].visit) < 0)  /* != signs */
		return tp[t1].visit != -1 ? +1 : -1;
	if ((*hint(tp, t1) ^ *hint(tp, t2)) < 0)
		return *hint(tp, t1) != -1 ? +1 : -1;
	return (tp[t1].cost > tp[t2].cost) - (tp[t1].cost < tp[t2].cost);
}

/* kept from function to function */
static THREAD SnapMap *sc_end, *sc_beg;
static THREAD size_t sc_snap_cap;
static THREAD int8_t *sc_cur_reg, *sc_aux_reg; /* -1 between functions */
static THREAD size_t sc_reg_cap;

void
regafree()
{
	free(sc_end);
	free(sc_beg);
	free(sc_cur_reg);
	free(sc_aux_reg);
	sc_end = sc_beg = 0;
	sc_cur_reg = sc_aux_reg = 0;
	sc_snap_cap = sc_reg_cap = 0;
	if (pm)
		vfree(pm);
	if (status)
		vfree(status);
	if (stk)
		vfree(stk);
	pm = 0;
	npm = 0;
	status = 0;
	stk = 0;
}

/* register allocation
 * depends on rpo, phi, cost, (and obviously spill)
 */
void
rega(Fn *fn)
{
	Rega rg;
	int j, t, r, x, rl[Tmp0];
	Blk *b, *b1, *s, *blist, **blk, **bp;
	SnapMap *end, *beg, *m;
	RMap cur;
	bits *entryregs;
	uchar *allocd;
	int **livein_t;
	int *nlivein_t;
	Ins *i;
	Phi *p;
	uint u, n;
	Ref src, dst;
	Tmp *tp;
	int8_t *cur_reg, *aux_reg;
	Seg *seg;
	int *segof;

	/* 1. setup */
	curfn = fn;
	pmslot = -1;
	stmov = 0;
	stblk = 0;
	regu = 0;
	tp = tmp = fn->tmp;
	gpr_mask = (T.ngpr >= 64 ? ~0ULL : ((1ULL << T.ngpr) - 1)) << T.gpr0;
	fpr_mask = (T.nfpr >= 64 ? ~0ULL : ((1ULL << T.nfpr) - 1)) << T.fpr0;
	rsave_mask = 0;
	for (r=0; T.rsave[r]>=0; r++)
		rsave_mask |= BIT(T.rsave[r]);
	size_t nreg;

	seg = fn->seg;
	segof = alloc(fn->ntmp * sizeof segof[0]);
	for (t=0; t<fn->ntmp; t++)
		segof[t] = -1;
	blk = alloc(fn->nblk * sizeof blk[0]);
	if ((size_t)fn->nblk > sc_snap_cap) {
		size_t nc = sc_snap_cap ? sc_snap_cap : 64;
		while (nc < (size_t)fn->nblk)
			nc *= 2;
		sc_end = realloc(sc_end, nc * sizeof *sc_end);
		sc_beg = realloc(sc_beg, nc * sizeof *sc_beg);
		if (!sc_end || !sc_beg)
			die("rega, out of memory");
		sc_snap_cap = nc;
	}
	end = sc_end;
	beg = sc_beg;
	allocd = alloc(fn->nblk * sizeof allocd[0]);
	entryregs = alloc(fn->nblk * sizeof *entryregs);
	livein_t = alloc(fn->nblk * sizeof *livein_t);
	nlivein_t = alloc(fn->nblk * sizeof *nlivein_t);
	nreg = fn->ntmp ? (size_t)fn->ntmp : 1;
	if (nreg > sc_reg_cap) {
		size_t old_cap = sc_reg_cap;
		size_t nc = old_cap ? old_cap : 256;
		while (nc < nreg)
			nc *= 2;
		sc_cur_reg = realloc(sc_cur_reg, nc * sizeof *sc_cur_reg);
		sc_aux_reg = realloc(sc_aux_reg, nc * sizeof *sc_aux_reg);
		if (!sc_cur_reg || !sc_aux_reg)
			die("rega, out of memory");
		memset(sc_cur_reg + old_cap, -1, (nc - old_cap) * sizeof *sc_cur_reg);
		memset(sc_aux_reg + old_cap, -1, (nc - old_cap) * sizeof *sc_aux_reg);
		sc_reg_cap = nc;
	}
	cur_reg = sc_cur_reg;
	aux_reg = sc_aux_reg;

	rg = (Rega){
		.tmp = tp,
		.mem = fn->mem,
		.cur_reg = cur_reg,
		.seg = seg,
		.segof = segof,
		.aux_reg = aux_reg,
		.gpr_mask = gpr_mask,
		.fpr_mask = fpr_mask,
		.rsave_mask = rsave_mask,
		.rglob = T.rglob,
		.regu = 0,
		.keep = (fn->slot + 3) & -4,
		.loop = 0,
		.hascall = 0,
	};

	for (t=0; t<fn->ntmp; t++) {
		tp[t].hint.r = t < Tmp0 ? t : -1;
		tp[t].hint.w = 0;
		tp[t].visit = -1;
	}
	for (bp=blk, b=fn->start; b; b=b->link)
		*bp++ = b;
	qsort(blk, fn->nblk, sizeof blk[0], carve);
	for (bp=blk; bp<&blk[fn->nblk]; bp++) {
		b = *bp;
		rg.loop = b->loop;
		rg.hascall = b->hascall;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->op != Ocopy)
				continue;
			if (isreg(i->arg[0]) && !(BIT(i->arg[0].val) & rg.rglob)
			&& rtype(i->to) == RTmp && i->to.val >= Tmp0
			&& (BIT(i->arg[0].val) & (KBASE(tp[i->to.val].cls) == 0 ? rg.gpr_mask : rg.fpr_mask)))
				sethint0(&rg, i->to.val, i->arg[0].val, 1);
			else if (isreg(i->to) && !(BIT(i->to.val) & rg.rglob)
			&& rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0
			&& (BIT(i->to.val) & (KBASE(tp[i->arg[0].val].cls) == 0 ? rg.gpr_mask : rg.fpr_mask)))
				sethint0(&rg, i->arg[0].val, i->to.val, 1);
		}
	}

	/* 2. assign registers */
	for (bp=blk; bp<&blk[fn->nblk]; bp++) {
		b = *bp;
		n = b->id;
		rg.loop = b->loop;
		rg.hascall = b->hascall;
		/* Seed visit registers from the hottest already-allocated
		 * successor so end[b] aligns directly with beg[s].
		 * Priority: higher loop depth > call-free block > fall-through. */
		s = 0;
		if (b->s1 && allocd[b->s1->id])
			s = b->s1;
		if (b->s2 && allocd[b->s2->id]) {
			if (!s
			|| b->s2->loop > s->loop
			|| (b->s2->loop == s->loop && !b->s2->hascall && s->hascall)
			|| (b->s2->loop == s->loop && b->s2->hascall == s->hascall
			    && b->s2 == b->link && s != b->link))
				s = b->s2;
		}
		if (s) {
			snap_load(&beg[s->id], aux_reg);
			for (int oi=0; oi<b->nliveout_t; oi++) {
				t = b->liveout_t[oi];
				r = aux_reg[t];
				if (r != -1)
					tp[t].visit = r;
			}
			for (p=s->phi; p; p=p->link) {
				if (rtype(p->to) != RTmp)
					continue;
				int pt = p->to.val;
				r = (pt < Tmp0) ? snap_find(&beg[s->id], pt) : (int)aux_reg[pt];
				if (r == -1)
					continue;
				for (u=0; u<p->narg; u++)
					if (p->blk[u] == b) {
						if (rtype(p->arg[u]) == RTmp && p->arg[u].val >= Tmp0)
							tp[p->arg[u].val].visit = r;
						break;
					}
			}
			snap_unload(&beg[s->id], aux_reg);
		}
		cur.n = 0;
		cur.rmask = 0;
		memset(cur.w, 0, sizeof cur.w);
		for (x=0; x<b->nliveout_t; x++) {
			t = b->liveout_t[x];
			j = x;
			rl[j] = t;
			while (j-- > 0 && prio2(tp, t, rl[j]) > 0) {
				rl[j+1] = rl[j];
				rl[j] = t;
			}
		}
		bits outr = b->liveout_r;
		while (outr) {
			r = bs_firstbit(outr);
			radd(&rg, &cur, r, r);
			outr &= outr - 1;
		}
		if (b->jmp.type == Jjtbl && T.jtblclob) {
			bits cm = T.jtblclob & rg.gpr_mask & ~cur.rmask;
			while (cm) {
				r = bs_firstbit(cm);
				radd(&rg, &cur, r, r);
				cm &= cm - 1;
			}
		}
		for (j=b->seg1; j-->(int)b->seg0;) {
			seg[j].next = segof[seg[j].t];
			segof[seg[j].t] = j;
		}
		for (j=0; j<x; j++) {
			t = rl[j];
			r = want(&rg, t);
			if (r != -1 && !(cur.rmask & BIT(r)))
				ralloc(&rg, &cur, t);
		}
		for (j=0; j<x; j++)
			ralloctry(&rg, &cur, rl[j], 1);
		for (j=0; j<x; j++)
			ralloc(&rg, &cur, rl[j]);
		if (b->jmp.type == Jjtbl && T.jtblclob) {
			bits cm = T.jtblclob & rg.gpr_mask;
			while (cm) {
				r = bs_firstbit(cm);
				rfree(&rg, &cur, r);
				cm &= cm - 1;
			}
		}
		snapshot(&end[n], &cur);
		doblk(&rg, fn, b, &cur);
		for (j=b->seg0; j<(int)b->seg1; j++)
			segof[seg[j].t] = -1;
		snapshot(&beg[n], &cur);
		entryregs[n] = cur.rmask;
		/* Build compact sorted live-in list for Step 4 and reset cur_reg in O(cur.n). */
		for (p=b->phi; p; p=p->link)
			if (rtype(p->to) == RTmp && p->to.val >= Tmp0)
				cur_reg[p->to.val] = -1;
		int li_buf[Tmp0];
		int nli = 0;
		for (j=0; j<cur.n; j++) {
			t = cur.t[j];
			if (t >= Tmp0 && cur_reg[t] >= 0) {
				cur_reg[t] = -1;
				int pos = nli++;
				while (pos > 0 && li_buf[pos-1] > t) {
					li_buf[pos] = li_buf[pos-1];
					pos--;
				}
				li_buf[pos] = t;
			}
		}
		nlivein_t[n] = nli;
		if (nli > 0) {
			livein_t[n] = alloc((size_t)nli * sizeof livein_t[n][0]);
			memcpy(livein_t[n], li_buf, (size_t)nli * sizeof li_buf[0]);
		} else {
			livein_t[n] = 0;
		}
		allocd[n] = 1;
	}
	regu = rg.regu;

	/* 3. emit copies shared by multiple edges
	 * to the same block */
	for (s=fn->start; s; s=s->link) {
		if (s->npred <= 1)
			continue;
		m = &beg[s->id];

		/* rl maps a register that is live at the
		 * beginning of s to the one used in all
		 * predecessors (if any, -1 otherwise) */
		memset(rl, 0, sizeof rl);
		bits phi_done = 0;

		/* to find the register of a phi in a
		 * predecessor, we have to find the
		 * corresponding argument */
		if (s->phi) {
			snap_load(m, cur_reg);
			for (p=s->phi; p; p=p->link) {
				if (rtype(p->to) != RTmp)
					continue;
				int pt = p->to.val;
				r = (pt < Tmp0) ? snap_find(m, pt) : (int)cur_reg[pt];
				if (r == -1)
					continue;
				for (u=0; u<p->narg; u++) {
					b = p->blk[u];
					src = p->arg[u];
					if (rtype(src) != RTmp)
						continue;
					x = snap_find(&end[b->id], src.val);
					if (x == -1) /* spilled */
						continue;
					rl[r] = (!rl[r] || rl[r] == x) ? x : -1;
				}
				if (rl[r] == 0)
					rl[r] = -1;
				phi_done |= BIT(r);
			}
			snap_unload(m, cur_reg);
		}

		/* process non-phis temporaries (pred-outer for O(1) end[b] lookup) */
		for (bp=s->pred; bp<&s->pred[s->npred]; bp++) {
			SnapMap *eb = &end[(*bp)->id];
			snap_load(eb, aux_reg);
			for (j=0; j<m->n; j++) {
				t = m->t[j];
				r = m->r[j];
				if (t < Tmp0 || (phi_done & BIT(r)) || rl[r] == -1)
					continue;
				x = aux_reg[t];
				if (x == -1) /* spilled */
					continue;
				rl[r] = (!rl[r] || rl[r] == x) ? x : -1;
			}
			snap_unload(eb, aux_reg);
		}
		for (j=0; j<m->n; j++) {
			r = m->r[j];
			if (m->t[j] >= Tmp0 && !(phi_done & BIT(r)) && rl[r] == 0)
				rl[r] = -1;
		}

		npm = 0;
		for (j=0; j<m->n; j++) {
			t = m->t[j];
			r = m->r[j];
			x = rl[r];
			assert(x != 0 || t < Tmp0 /* todo, ditto */);
			if (x > 0 && !(entryregs[s->id] & BIT(x))) {
				pmadd(TMP(x), TMP(r), tmp[t].cls);
				m->r[j] = x;
				entryregs[s->id] |= BIT(x);
			}
		}
		curi = &insb[NIns];
		pmlive = entryregs[s->id];
		pmgen();
		j = &insb[NIns] - curi;
		if (j == 0)
			continue;
		stmov += j;
		s->nins += j;
		i = alloc(s->nins * sizeof(Ins));
		icpy(icpy(i, curi, j), s->ins, s->nins-j);
		s->ins = i;
	}

	if (debug['R'])  {
		fprintf(stderr, "\n> Register mappings:\n");
		for (n=0; n<fn->nblk; n++) {
			b = fn->rpo[n];
			fprintf(stderr, "\t%-10s beg", b->name);
			mdump(&beg[n]);
			fprintf(stderr, "\t           end");
			mdump(&end[n]);
		}
		fprintf(stderr, "\n");
	}

	/* 4. emit remaining copies in new blocks */
	blist = 0;
	for (b=fn->start;; b=b->link) {
		Blk **e2[2] = {&b->s1, &b->s2};
		uint32_t ne = 2 + (b->jmp.type == Jjtbl ? b->njtbl : 0);
		Blk ***edges = e2;
		Blk **origs = 0;
		Blk **tramps = 0;
		uint32_t ei;
		if (b->jmp.type == Jjtbl) {
			edges = alloc(ne * sizeof edges[0]);
			origs = alloc(ne * sizeof origs[0]);
			tramps = alloc(ne * sizeof tramps[0]);
			edges[0] = &b->s1;
			edges[1] = &b->s2;
			for (ei = 0; ei < b->njtbl; ei++)
				edges[2 + ei] = &b->jtbl[ei];
		}
		snap_load(&end[b->id], aux_reg);
		for (ei = 0; ei < ne; ei++) {
			s = *edges[ei];
			if (!s)
				continue;
			if (origs) {
				uint32_t ek;
				for (ek = 0; ek < ei; ek++)
					if (origs[ek] == s)
						break;
				if (ek < ei) {
					if (tramps[ek])
						*edges[ei] = tramps[ek];
					continue;
				}
				origs[ei] = s;
				tramps[ei] = 0;
			}
			npm = 0;
			snap_load(&beg[s->id], cur_reg);
			for (p=s->phi; p; p=p->link) {
				dst = p->to;
				assert(rtype(dst)==RSlot || rtype(dst)==RTmp);
				if (rtype(dst) == RTmp) {
					r = (dst.val < Tmp0) ? snap_find(&beg[s->id], dst.val) : (int)cur_reg[dst.val];
					if (r == -1)
						continue;
					dst = TMP(r);
				}
				for (u=0; p->blk[u]!=b; u++)
					assert(u+1 < p->narg);
				src = p->arg[u];
				if (rtype(src) == RTmp)
					src = (src.val < Tmp0) ? snap_rref(tp, &end[b->id], src.val) : tab_rref(tp, aux_reg, src.val);
				pmadd(src, dst, p->cls);
			}
			int *li = livein_t[s->id];
			int nli = nlivein_t[s->id];
			for (j = 0; j < nli; j++) {
				t = li[j];
				src = tab_rref(tp, aux_reg, t);
				dst = tab_rref(tp, cur_reg, t);
				pmadd(src, dst, tp[t].cls);
			}
			snap_unload(&beg[s->id], cur_reg);
			curi = &insb[NIns];
			pmlive = 0;
			pmgen();
			if (curi == &insb[NIns])
				continue;
			b1 = newblk();
			b1->istramp = 1;
			b1->loop = (b->loop+s->loop) / 2;
			if (b->weight == 0 || s->weight == 0)
				b1->weight = 0;
			b1->link = blist;
			blist = b1;
			b1->id = fn->nblk++;
			b1->name = objmode ? b->name
				: strf(PFn, "%s_%s", b->name, s->name);
			stmov += &insb[NIns]-curi;
			stblk += 1;
			idup(b1, curi, &insb[NIns]-curi);
			b1->jmp.type = Jjmp;
			b1->s1 = s;
			*edges[ei] = b1;
			if (tramps)
				tramps[ei] = b1;
		}
		snap_unload(&end[b->id], aux_reg);
		if (!b->link) {
			b->link = blist;
			break;
		}
	}
	for (b=fn->start; b; b=b->link)
		b->phi = 0;
	fn->reg = regu;

	if (debug['R']) {
		fprintf(stderr, "\n> Register allocation statistics:\n");
		fprintf(stderr, "\tnew moves:  %d\n", stmov);
		fprintf(stderr, "\tnew blocks: %d\n", stblk);
		fprintf(stderr, "\n> After register allocation:\n");
		printfn(fn, stderr);
	}
}
