#include "all.h"

typedef struct Ext Ext;

struct Ext {
	char zext;
	char nopw; /* is a no-op if arg width is <= nopw */
	char usew; /* uses only the low usew bits of arg */
};

static int
ext(Ins *i, Ext *e)
{
	static Ext tbl[] = {
		/*extsb*/ {0,  7,  8},
		/*extub*/ {1,  8,  8},
		/*extsh*/ {0, 15, 16},
		/*extuh*/ {1, 16, 16},
		/*extsw*/ {0, 31, 32},
		/*extuw*/ {1, 32, 32},
	};

	if (!isext(i->op))
		return 0;
	*e = tbl[i->op - Oextsb];
	return 1;
}

static int
bitwidth(uint64_t v)
{
	int n;

	n = 0;
	if (v >> 32) { n += 32; v >>= 32; }
	if (v >> 16) { n += 16; v >>= 16; }
	if (v >>  8) { n +=  8; v >>=  8; }
	if (v >>  4) { n +=  4; v >>=  4; }
	if (v >>  2) { n +=  2; v >>=  2; }
	if (v >>  1) { n +=  1; v >>=  1; }
	return n+v;
}

/* the phis with a visit mark */
static THREAD Phi **marked;
static THREAD uint nmarked;

static void
markphi(Phi *p, int v)
{
	vgrow(&marked, ++nmarked);
	marked[nmarked-1] = p;
	p->visit = v;
}

static int
visit(Fn *fn, Ref r, int w, int f(Fn *, Ref, int))
{
	int ret;

	if (!marked)
		marked = vnew(0, sizeof marked[0], PHeap);
	ret = f(fn, r, w);
	while (nmarked)
		marked[--nmarked]->visit = 0;
	return ret;
}

static THREAD Ref *uwlstk;

static int
uwl(Fn *fn, Ref r, int w)
{
	Ext e;
	Tmp *t;
	Use *u;
	Phi *p;
	Ins *i;
	Ref rc;
	int64_t v;
	uint nstk;

	if (!uwlstk)
		uwlstk = vnew(0, sizeof uwlstk[0], PHeap);
	vgrow(&uwlstk, 1);
	uwlstk[0] = r;
	nstk = 1;
	while (nstk) {
		r = uwlstk[--nstk];
		assert(rtype(r) == RTmp);
		t = &fn->tmp[r.val];
		for (u=t->use; u<&t->use[t->nuse]; u++) {
			switch (u->type) {
			case UPhi:
				p = u->u.phi;
				/* during gvn, phi nodes may be
				 * replaced by other temps; in
				 * this case, the replaced phi
				 * uses are added to the
				 * replacement temp uses and
				 * Phi.to is set to R */
				if (p->visit || req(p->to, R))
					continue;
				markphi(p, 1);
				vgrow(&uwlstk, nstk+1);
				uwlstk[nstk++] = p->to;
				continue;
			case UIns:
				i = u->u.ins;
				assert(i != 0);
				if (i->op == Ocopy) {
					vgrow(&uwlstk, nstk+1);
					uwlstk[nstk++] = i->to;
					continue;
				}
				if (ext(i, &e)) {
					if (e.usew <= w)
						continue;
					vgrow(&uwlstk, nstk+1);
					uwlstk[nstk++] = i->to;
					continue;
				}
				if (i->op == Oand) {
					if (req(r, i->arg[0]))
						rc = i->arg[1];
					else {
						assert(req(r, i->arg[1]));
						rc = i->arg[0];
					}
					if (isconbits(fn, rc, &v)
					&& bitwidth(v) <= w)
						continue;
					return 0;
				}
				return 0;
			default:
				return 0;
			}
		}
	}
	return 1;
}

/* no more than w bits are used */
static int
usewidthle(Fn *fn, Ref r, int w)
{
	return visit(fn, r, w, uwl);
}

static int
min(int v1, int v2)
{
	return v1 < v2 ? v1 : v2;
}

/* dwl() proves a phi narrow coinductively: Phi.visit = w
 * assumes "no wider than w" while the phi is explored and
 * keeps it as a cached result when the exploration succeeds.
 * Both stay sound only while no assumption they rest on has
 * been refuted; a failure refutes every mark set since the
 * enclosing disjunction (the arms of Oand) started, so the
 * marks are logged and rolled back to that point. */
typedef struct DwlMark DwlMark;

struct DwlMark {
	Phi *p;
	int visit;
};

static THREAD DwlMark *dwltrail;
static THREAD uint ndwltrail;

static void
dwlmark(Phi *p, int w)
{
	if (!dwltrail)
		dwltrail = vnew(0, sizeof dwltrail[0], PHeap);
	vgrow(&dwltrail, ndwltrail+1);
	dwltrail[ndwltrail++] = (DwlMark){p, p->visit};
	p->visit = w;
}

static void
dwlundo(uint n)
{
	while (ndwltrail > n) {
		ndwltrail--;
		dwltrail[ndwltrail].p->visit = dwltrail[ndwltrail].visit;
	}
}

typedef struct DwlFrame DwlFrame;

struct DwlFrame {
	enum { DwlEval, DwlPhi, DwlAnd, DwlBin } kind;
	Ref r;
	int w;
	uint top;
	Phi *p;
	uint arg;
};

static THREAD DwlFrame *dwlstk;

/* free what the thread keeps from one function to the next */
void
copyfree()
{
	if (marked)
		vfree(marked);
	marked = 0;
	nmarked = 0;
	if (dwltrail)
		vfree(dwltrail);
	dwltrail = 0;
	ndwltrail = 0;
	if (uwlstk)
		vfree(uwlstk);
	uwlstk = 0;
	if (dwlstk)
		vfree(dwlstk);
	dwlstk = 0;
}

static int
dwl(Fn *fn, Ref r, int w)
{
	Ext e;
	Tmp *t;
	Phi *p;
	Ins *i;
	DwlFrame *f;
	uint nstk;
	int64_t v;
	int x, res;

	if (!dwlstk)
		dwlstk = vnew(0, sizeof dwlstk[0], PHeap);
	vgrow(&dwlstk, 1);
	dwlstk[0] = (DwlFrame){.kind = DwlEval, .r = r, .w = w};
	nstk = 1;
	res = -1;
	for (;;) {
		if (res != -1) {
			if (nstk == 0)
				return res;
			f = &dwlstk[nstk - 1];
			switch (f->kind) {
			case DwlPhi:
				if (res == 0) {
					nstk--;
					continue;
				}
				if (f->arg < f->p->narg) {
					Ref next = f->p->arg[f->arg++];
					int nw = f->w;
					vgrow(&dwlstk, nstk + 1);
					dwlstk[nstk++] = (DwlFrame){.kind = DwlEval, .r = next, .w = nw};
					res = -1;
					continue;
				}
				nstk--;
				res = 1;
				continue;
			case DwlAnd:
				if (res == 1) {
					nstk--;
					continue;
				}
				dwlundo(f->top);
				f->kind = DwlEval;
				res = -1;
				continue;
			case DwlBin:
				if (res == 0) {
					nstk--;
					continue;
				}
				f->kind = DwlEval;
				res = -1;
				continue;
			default:
				die("unreachable");
			}
		}

		f = &dwlstk[nstk - 1];
		r = f->r;
		w = f->w;
		if (isconbits(fn, r, &v)
		&& bitwidth(v) <= w) {
			nstk--;
			res = 1;
			continue;
		}
		if (w <= 0 || rtype(r) != RTmp) {
			nstk--;
			res = 0;
			continue;
		}
		t = &fn->tmp[r.val];
		if (t->cls != Kw) {
			nstk--;
			res = 0;
			continue;
		}

		if (!t->def) {
			/* phi def */
			for (p=fn->rpo[t->bid]->phi; p; p=p->link)
				if (req(p->to, r))
					break;
			assert(p);
			if (p->visit && p->visit <= w) {
				nstk--;
				res = 1;
				continue;
			}
			dwlmark(p, w);
			if (p->narg == 0) {
				nstk--;
				res = 1;
				continue;
			}
			f->kind = DwlPhi;
			f->p = p;
			f->arg = 1;
			vgrow(&dwlstk, nstk + 1);
			dwlstk[nstk++] = (DwlFrame){.kind = DwlEval, .r = p->arg[0], .w = w};
			continue;
		}

		i = t->def;
		if (i->op == Ocopy) {
			f->r = i->arg[0];
			continue;
		}
		if (i->op == Oshr || i->op == Osar) {
			if (isconbits(fn, i->arg[1], &v))
			if (0 < v && v < 32) {
				if (i->op == Oshr && w+v >= 32) {
					nstk--;
					res = 1;
					continue;
				}
				if (w < 32) {
					if (i->op == Osar)
						w = min(31, w+v);
					else
						w = min(32, w+v);
				}
			}
			f->r = i->arg[0];
			f->w = w;
			continue;
		}
		if (iscmp(i->op, &x, &x)) {
			nstk--;
			res = w >= 1;
			continue;
		}
		if (i->op == Oloadub || i->op == Oloaduh) {
			nstk--;
			res = w >= (i->op == Oloaduh ? 16 : i->imm & LoadBit ? 1 : 8);
			continue;
		}
		if (i->op == Oand) {
			f->kind = DwlAnd;
			f->r = i->arg[1];
			f->top = ndwltrail;
			vgrow(&dwlstk, nstk + 1);
			dwlstk[nstk++] = (DwlFrame){.kind = DwlEval, .r = i->arg[0], .w = w};
			continue;
		}
		if (i->op == Oor || i->op == Oxor) {
			f->kind = DwlBin;
			f->r = i->arg[1];
			vgrow(&dwlstk, nstk + 1);
			dwlstk[nstk++] = (DwlFrame){.kind = DwlEval, .r = i->arg[0], .w = w};
			continue;
		}
		if (ext(i, &e)) {
			if (e.zext && e.usew <= w) {
				nstk--;
				res = 1;
				continue;
			}
			f->r = i->arg[0];
			f->w = min(w, e.nopw);
			continue;
		}

		nstk--;
		res = 0;
	}
}

/* is the ref narrower than w bits */
static int
defwidthle(Fn *fn, Ref r, int w)
{
	int ret;

	assert(ndwltrail == 0);
	ret = dwl(fn, r, w);
	/* Restore just the marks written by this query. */
	dwlundo(0);
	return ret;
}

/* is the ref 0 or 1 */
int
isw1(Fn *fn, Ref r)
{
	return defwidthle(fn, r, 1);
}

/* insert early extub/extuh instructions
 * for pars used only narrowly; this
 * helps factoring extensions out of
 * loops
 *
 * needs use; breaks use
 */
/* returns 0 if it changed nothing */
int
narrowpars(Fn *fn)
{
	Blk *b;
	int loop, changed = 0;
	Ins ext, *i, *ins;
	uint npar, nins;
	Ref r;

	/* only useful for functions with loops */
	loop = 0;
	for (b=fn->start; b; b=b->link)
		if (b->loop > 1) {
			loop = 1;
			break;
		}
	if (!loop)
		return 0;

	b = fn->start;

	npar = 0;
	for (i=b->ins; i<&b->ins[b->nins]; i++) {
		if (!ispar(i->op))
			break;
		npar++;
	}
	int need = 0;
	for (i=b->ins; i<&b->ins[npar]; i++)
		if (i->cls == Kw && usewidthle(fn, i->to, 16)) {
			need = 1;
			break;
		}
	if (!need)
		return 0;

	nins = b->nins + npar;
	ins = vnew(nins, sizeof ins[0], PFn);
	icpy(ins, b->ins, npar);
	icpy(ins + 2*npar, b->ins+npar, b->nins-npar);
	b->ins = ins;
	b->nins = nins;

	for (i=b->ins; i<&b->ins[b->nins]; i++) {
		if (!ispar(i->op))
			break;
		ext = (Ins){.op = Onop};
		if (i->cls == Kw)
		if (usewidthle(fn, i->to, 16)) {
			ext.op = Oextuh;
			if (usewidthle(fn, i->to, 8))
				ext.op = Oextub;
			r = newtmp("vw", i->cls, fn);
			ext.cls = i->cls;
			ext.to = i->to;
			ext.arg[0] = r;
			i->to = r;
			changed = 1;
		}
		*(i+npar) = ext;
	}
	return changed;
}

/* The signed long interval of a widened word and an optional small
 * offset fits in int64_t. Compare both endpoints before folding. */
static Ref
widecmp(Fn *fn, Ins *i)
{
	int64_t limit, offset = 0, lo, hi;
	Ins *d;

	if (!INRANGE(i->op, Ocsgel, Ocsltl)
	|| rtype(i->arg[0]) != RTmp || i->arg[0].val < Tmp0
	|| !isconbits(fn, i->arg[1], &limit))
		return R;
	d = fn->tmp[i->arg[0].val].def;
	if (d && d->op == Oadd && d->cls == Kl) {
		if (rtype(d->arg[0]) != RTmp || d->arg[0].val < Tmp0
		|| !isconbits(fn, d->arg[1], &offset)
		|| offset < INT32_MIN || offset > INT32_MAX)
			return R;
		d = fn->tmp[d->arg[0].val].def;
	}
	if (!d || d->cls != Kl || (d->op != Oextsw && d->op != Oextuw))
		return R;
	lo = offset + (d->op == Oextsw ? (int64_t)INT32_MIN : 0);
	hi = offset + (d->op == Oextsw ? (int64_t)INT32_MAX : (int64_t)UINT32_MAX);
	switch (i->op) {
	case Ocsgel: return lo >= limit ? con01[1] : hi < limit ? con01[0] : R;
	case Ocsgtl: return lo > limit ? con01[1] : hi <= limit ? con01[0] : R;
	case Ocslel: return hi <= limit ? con01[1] : lo > limit ? con01[0] : R;
	case Ocsltl: return hi < limit ? con01[1] : lo >= limit ? con01[0] : R;
	default: return R;
	}
}

Ref
copyref(Fn *fn, Blk *b, Ins *i)
{
	/* which extensions are copies for a given
	 * argument width */
	static bits extcpy[] = {
		[WFull] = 0,
		[Wsb] = BIT(Wsb) | BIT(Wsh) | BIT(Wsw),
		[Wub] = BIT(Wub) | BIT(Wuh) | BIT(Wuw),
		[Wsh] = BIT(Wsh) | BIT(Wsw),
		[Wuh] = BIT(Wuh) | BIT(Wuw),
		[Wsw] = BIT(Wsw),
		[Wuw] = BIT(Wuw),
	};
	Ext e;
	Tmp *t;
	Ins *d;
	int64_t v;
	int w, z;

	if (i->op == Ocopy)
		return i->arg[0];
	if (INRANGE(i->op, Ocsgel, Ocsltl)) {
		Ref folded = widecmp(fn, i);
		if (!req(folded, R))
			return folded;
	}

	/* op identity value */
	if (optab[i->op].hasid
	&& KBASE(i->cls) == 0 /* integer only - fp NaN! */
	&& req(i->arg[1], con01[optab[i->op].idval])
	&& (!optab[i->op].cmpeqwl || isw1(fn, i->arg[0]))
	/* do not break typing by returning a
	 * narrower temp (e.g. =l cnew %w, 0) */
	&& (rtype(i->arg[0]) != RTmp
	    || KWIDE(i->cls) <= KWIDE(fn->tmp[i->arg[0].val].cls)))
		return i->arg[0];

	/* idempotent op with identical args */
	if (optab[i->op].idemp
	&& req(i->arg[0], i->arg[1]))
		return i->arg[0];

	/* integer cmp with identical args */
	if ((optab[i->op].cmpeqwl || optab[i->op].cmplgtewl)
	&& req(i->arg[0], i->arg[1]))
		return con01[optab[i->op].eqval];

	/* cmpeq/ne 0 with 0/non-0 inference */
	if (optab[i->op].cmpeqwl
	&& req(i->arg[1], CON_Z)
	&& zeroval(fn, b, i->arg[0], argcls(i, 0), &z))
		return con01[optab[i->op].eqval^z^1];

	/* redundant and mask */
	if (i->op == Oand
	&& isconbits(fn, i->arg[1], &v)
	&& (v > 0 && (((uint64_t)v + 1) & (uint64_t)v) == 0)
	&& (rtype(i->arg[0]) != RTmp
	    || KWIDE(i->cls) <= KWIDE(fn->tmp[i->arg[0].val].cls))
	&& defwidthle(fn, i->arg[0], bitwidth(v)))
		return i->arg[0];

	if (i->cls == Kw
	&& (i->op == Oextsw || i->op == Oextuw))
		return i->arg[0];

	/* the low half of an extended word */
	if (i->op == Otruncl && rtype(i->arg[0]) == RTmp) {
		d = fn->tmp[i->arg[0].val].def;
		if (d && d->cls == Kl && (d->op == Oextuw || d->op == Oextsw)
		&& rtype(d->arg[0]) == RTmp && fn->tmp[d->arg[0].val].cls == Kw)
			return d->arg[0];
	}

	if (ext(i, &e) && rtype(i->arg[0]) == RTmp) {
		t = &fn->tmp[i->arg[0].val];
		assert(KBASE(t->cls) == 0);

		/* do not break typing by returning
		 * a narrower temp */
		if (KWIDE(i->cls) > KWIDE(t->cls))
			return R;

		w  = Wsb + (i->op - Oextsb);
		if (BIT(w) & extcpy[t->width])
			return i->arg[0];

		/* avoid eliding extensions of params
		 * inserted in the start block; their
		 * point is to make further extensions
		 * redundant */
		if ((!t->def || !ispar(t->def->op))
		&& usewidthle(fn, i->to, e.usew))
			return i->arg[0];

		if (defwidthle(fn, i->arg[0], e.nopw))
			return i->arg[0];
	}

	return R;
}

Ref
phicopyref(Fn *fn, Blk *b, Phi *p)
{
	Blk *d, **s;
	Ref r;
	uint n, c;

	/* identical args */
	r = R;
	for (n=0; n<p->narg; n++)
		if (!req(p->arg[n], p->to)) {
			if (req(r, R))
				r = p->arg[n];
			else if (!req(p->arg[n], r))
				break;
		}
	if (n == p->narg)
		return r;

	/* can be replaced by a
	 * dominating jnz arg */
	d = b->idom;
	if (p->narg != 2
	|| p->cls != Kw
	|| d->jmp.type != Jjnz
	|| !isw1(fn, d->jmp.arg))
		return R;

	s = (Blk*[]){0, 0};
	for (n=0; n<2; n++)
		for (c=0; c<2; c++)
			if (req(p->arg[n], con01[c]))
				s[c] = p->blk[n];

	/* if s1 ends with a jnz on either b
	 * or s2; the inference below is wrong
	 * without the jump type checks */
	if (d->s1 == s[1] && d->s2 == s[0]
	&& d->s1->jmp.type == Jjmp
	&& d->s2->jmp.type == Jjmp
	/* the jnz argument is a w value; do not
	 * replace a wider (or fp) phi by it */
	&& KBASE(p->cls) == 0
	&& (rtype(d->jmp.arg) != RTmp
	    || KWIDE(p->cls) <= KWIDE(fn->tmp[d->jmp.arg.val].cls)))
		return d->jmp.arg;

	return R;
}

static int
is_narrow_jmp(int jt)
{
	return jt == Jjnz || jt == Jjtbl || jt == Jretw
		|| jt == Jretsb || jt == Jretub || jt == Jretsh || jt == Jretuh;
}

static int
all_uses_narrow(Fn *fn, int t, signed char *narrow_cache)
{
	Tmp *tmp;
	Use *u;
	Ins *ui;
	Blk *ub;
	Ref tr;

	if (narrow_cache[t])
		return narrow_cache[t] > 0;
	tmp = &fn->tmp[t];
	tr = TMP(t);
	for (u = tmp->use; u < &tmp->use[tmp->nuse]; u++) {
		switch (u->type) {
		case UIns:
			ui = u->u.ins;
			if (!ui || ui->op == Onop || ui->op == Odbgloc) {
				narrow_cache[t] = -1;
				return 0;
			}
			if ((req(ui->arg[0], tr) && argcls(ui, 0) != Kw)
			|| (req(ui->arg[1], tr) && argcls(ui, 1) != Kw)) {
				narrow_cache[t] = -1;
				return 0;
			}
			break;
		case UJmp:
			ub = fn->rpo[u->bid];
			if (!is_narrow_jmp(ub->jmp.type)) {
				narrow_cache[t] = -1;
				return 0;
			}
			break;
		default:
			narrow_cache[t] = -1;
			return 0;
		}
	}
	narrow_cache[t] = 1;
	return 1;
}

static Ref
ext32_src(Fn *fn, Ref r)
{
	Ins *d;
	Ref a;

	if (rtype(r) != RTmp || r.val < Tmp0)
		return R;
	d = fn->tmp[r.val].def;
	if (!d || (d->op != Oextuw && d->op != Oextsw))
		return R;
	a = d->arg[0];
	if (rtype(a) != RTmp || a.val < Tmp0
	|| fn->tmp[a.val].slot != -1
	|| KBASE(fn->tmp[a.val].cls) != 0)
		return R;
	return a;
}

/* Unwrap Oextuw/Oextsw chains only when every use of the extension is narrow,
 * so the extension becomes dead and is deleted without overlapping live ranges. */
static Ref
unwrap_ext32(Fn *fn, Ref r, signed char *narrow_cache)
{
	Ref cur = r, a;

	while (!req((a = ext32_src(fn, cur)), R)
	&& all_uses_narrow(fn, cur.val, narrow_cache))
		cur = a;
	return cur;
}

/* Strip redundant extuw/extsw from 32-bit (Kw) operands and narrow jumps
 * (jnz/jtbl/retw/retsb/retub/retsh/retuh) after threadjmp/ifconvert/bitopt,
 * then drop now-dead 32-bit extensions so isel can fuse comparisons directly
 * into branches and conditional selects. Canonicalize surviving extsw
 * to extuw when the source sign bit is known zero.
 *
 * needs use; updates nuse only (callers needing use[] must call filluse) */
int
narrow_ext32_uses(Fn *fn)
{
	signed char *narrow_cache = 0;
	uint32_t *dead_dec = 0, *add_inc = 0;
	int t, changed = 0;

	/* Scan virtual tmps for Oextuw/Oextsw defs and inspect only their Use lists. */
	for (t = Tmp0; t < fn->ntmp; t++) {
		Tmp *tm = &fn->tmp[t];
		Ins *d = tm->def;
		if (!d || (d->op != Oextuw && d->op != Oextsw))
			continue;
		if (tm->nuse == 0)
			continue;
		Ref a = TMP(t);
		uint nuse = tm->nuse;
		Use *uses = tm->use;
		int any_t = 0;
		Ref nr = R;
		for (uint ui = 0; ui < nuse; ui++) {
			Use *u = &uses[ui];
			if (u->type == UIns) {
				Ins *i = u->u.ins;
				if (i->op == Onop || i->op == Odbgloc)
					continue;
				for (int n = 0; n < 2; n++) {
					if (!req(i->arg[n], a) || argcls(i, n) != Kw)
						continue;
					if (!any_t) {
						if (!narrow_cache)
							narrow_cache = alloc((size_t)fn->ntmp * sizeof *narrow_cache);
						nr = unwrap_ext32(fn, a, narrow_cache);
						any_t = 1;
						if (req(nr, a))
							goto next_tmp;
					}
					if (!dead_dec) {
						dead_dec = alloc((size_t)fn->ntmp * sizeof *dead_dec);
						add_inc = alloc((size_t)fn->ntmp * sizeof *add_inc);
					}
					dead_dec[t]++;
					if (rtype(nr) == RTmp && nr.val >= Tmp0)
						add_inc[nr.val]++;
					i->arg[n] = nr;
					changed = 1;
				}
			} else if (u->type == UJmp) {
				Blk *b = fn->rpo[u->bid];
				if (!is_narrow_jmp(b->jmp.type) || !req(b->jmp.arg, a))
					continue;
				if (!any_t) {
					if (!narrow_cache)
						narrow_cache = alloc((size_t)fn->ntmp * sizeof *narrow_cache);
					nr = unwrap_ext32(fn, a, narrow_cache);
					any_t = 1;
					if (req(nr, a))
						goto next_tmp;
				}
				if (b->jmp.type == Jjtbl && fn->tmp[nr.val].cls != Kw)
					continue;
				if (!dead_dec) {
					dead_dec = alloc((size_t)fn->ntmp * sizeof *dead_dec);
					add_inc = alloc((size_t)fn->ntmp * sizeof *add_inc);
				}
				dead_dec[t]++;
				if (rtype(nr) == RTmp && nr.val >= Tmp0)
					add_inc[nr.val]++;
				b->jmp.arg = nr;
				changed = 1;
			}
		}

	next_tmp:;
	}

	if (!changed)
		goto canonicalize;

	/* Delete dead Oextuw/Oextsw in reverse RPO-safe worklist (ext_list + chain). */
	for (uint bi = fn->nblk; bi-- > 0; ) {
		Blk *b = fn->rpo[bi];
		for (uint k = b->nins; k-- > 0; ) {
			Ins *i = &b->ins[k];
			if ((i->op == Oextuw || i->op == Oextsw)
			&& rtype(i->to) == RTmp && i->to.val >= Tmp0
			&& dead_dec[i->to.val] >= fn->tmp[i->to.val].nuse + add_inc[i->to.val]) {
				if (rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0)
					dead_dec[i->arg[0].val]++;
				*i = (Ins){.op = Onop};
			}
		}
	}
	for (t = Tmp0; t < fn->ntmp; t++) {
		if (add_inc[t] || dead_dec[t]) {
			uint32_t tot = fn->tmp[t].nuse + add_inc[t];
			fn->tmp[t].nuse = (tot > dead_dec[t]) ? (tot - dead_dec[t]) : 0;
		}
	}
canonicalize:
	for (t = Tmp0; t < fn->ntmp; t++) {
		Tmp *tm = &fn->tmp[t], *src;
		Ins *d = tm->def, *sd;
		int k, c;
		if (!d || !tm->nuse || d->cls != Kl || d->op != Oextsw
		|| rtype(d->arg[0]) != RTmp || isreg(d->arg[0]))
			continue;
		src = &fn->tmp[d->arg[0].val];
		sd = src->def;
		if (!sd || src->ndef != 1 || src->slot != -1)
			continue;
		int nonneg = sd->op == Oextub || sd->op == Oextuh
			|| sd->op == Oloadub || sd->op == Oloaduh || iscmp(sd->op, &k, &c);
		if (sd->cls == Kw && (sd->op == Oshr || sd->op == Oand))
		for (int a = sd->op == Oshr; a < 2; a++) {
			Ref r = sd->arg[a];
			if (rtype(r) != RCon || fn->con[r.val].type != CBits)
				continue;
			int64_t v = fn->con[r.val].bits.i;
			nonneg |= sd->op == Oshr ? v >= 1 && v <= 31 : !(v & 0x80000000u);
		}
		if (nonneg) {
			d->op = Oextuw;
			tm->width = Wuw;
			changed = 1;
		}
	}
	return changed;
}

