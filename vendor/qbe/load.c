#include "all.h"

/* must work when w==8; a vector has only the full mask */
#define MASK(w) ((w) > 8 ? (bits)-1 : BIT(8*(w)-1)*2-1)

typedef struct Loc Loc;
typedef struct Slice Slice;
typedef struct Insert Insert;

struct Loc {
	enum {
		LRoot,   /* right above the original load */
		LLoad,   /* inserting a load is allowed */
		LNoLoad, /* only scalar operations allowed */
	} type;
	uint off;
	Blk *blk;
};

struct Slice {
	Ref ref;
	int off;
	short sz;
	short cls; /* load class */
	uchar imm; /* load flags (LoadNoTrap/LoadInvar) */
};

struct Insert {
	uint isphi:1;
	uint num:31;
	uint bid;
	uint off;
	uint next; /* 1 + the phi before it in the block */
	union {
		Ins ins;
		struct {
			Slice m;
			Phi *p;
		} phi;
	} new;
};

static THREAD Fn *curf;
static THREAD Insert *ilog; /* global insertion log */
static THREAD uint nlog;    /* number of entries in the log */
static THREAD uint *phis;   /* 1 + the last phi in the log, by block */
static THREAD int *heaps;   /* a temporary for each word that addresses the heap */
static THREAD uint steps;   /* left to find the content of a load */

/* A load looks at no more than that many instructions and blocks before
 * it, where LLVM stops after 100 instructions in a block.  It bounds the
 * time by a multiple of the loads, and the depth of the recursion. */
enum { MaxSteps = 1024 };

int
loadsz(Ins *l)
{
	switch (l->op) {
	case Oloadsb: case Oloadub: return 1;
	case Oloadsh: case Oloaduh: case Oloadvuh: return 2;
	case Oloadsw: case Oloaduw: case Oloadvuw: return 4;
	case Oload: return KSIZE(l->cls);
	}
	die("unreachable");
}

int
storesz(Ins *s)
{
	switch (s->op) {
	case Ostoreb: return 1;
	case Ostoreh: case Ostorevh: return 2;
	case Ostorew: case Ostorevw: case Ostores: return 4;
	case Ostorel: case Ostored: return 8;
	case Ostorev: return 16;
	}
	die("unreachable");
}

static Ref
iins(int cls, int op, Ref a0, Ref a1, Loc *l)
{
	Insert *ist;

	vgrow(&ilog, ++nlog);
	ist = &ilog[nlog-1];
	ist->isphi = 0;
	ist->num = nlog - 1;
	ist->bid = l->blk->id;
	ist->off = l->off;
	ist->new.ins = (Ins){.op = op, .cls = cls, .arg = {a0, a1}};
	return ist->new.ins.to = newtmp("ld", cls, curf);
}

static int
iscaddr(Ref r)
{
	Ins *d;

	if (rtype(r) == RCon)
		return curf->con[r.val].type == CAddr;
	if (rtype(r) == RTmp) {
		d = curf->tmp[r.val].def;
		if (d && d->op == Ocopy && rtype(d->arg[0]) == RCon)
			return curf->con[d->arg[0].val].type == CAddr;
	}
	return 0;
}

static void
cast(Ref *r, int cls, Loc *l)
{
	int cls0;

	if (rtype(*r) == RCon)
		return;
	assert(rtype(*r) == RTmp);
	cls0 = curf->tmp[r->val].cls;
	if (cls0 == cls || (cls == Kw && cls0 == Kl))
		return;
	if (KWIDE(cls0) < KWIDE(cls)) {
		if (cls0 == Ks)
			*r = iins(Kw, Ocast, *r, R, l);
		*r = iins(Kl, Oextuw, *r, R, l);
		if (cls == Kd)
			*r = iins(Kd, Ocast, *r, R, l);
	} else {
		if (cls0 == Kd && cls != Kl)
			*r = iins(Kl, Ocast, *r, R, l);
		if (cls0 != Kd || cls != Kw)
			*r = iins(cls, Ocast, *r, R, l);
	}
}

static inline void
mask(int cls, Ref *r, bits msk, Loc *l)
{
	cast(r, cls, l);
	*r = iins(cls, Oand, *r, getcon(msk, curf), l);
}

static Ref
load(Slice sl, bits msk, Loc *l)
{
	Alias *a;
	Ref r, r1;
	int ld, cls, all;
	int64_t off;
	Con c;

	ld = (int[]){
		[1] = Oloadub,
		[2] = Oloaduh,
		[4] = Oloaduw,
		[8] = Oload,
		[16] = Oload
	}[sl.sz];
	all = msk == MASK(sl.sz);
	if (all)
		cls = sl.cls;
	else
		cls = sl.sz > 4 ? Kl : Kw;
	r = sl.ref;
	/* sl.ref might not be live here,
	 * but its alias base ref will be
	 * (see killsl() below) */
	if (rtype(r) == RTmp) {
		a = &curf->tmp[r.val].alias;
		switch (a->type) {
		default:
			die("unreachable");
		case ALoc:
		case AEsc:
		case AUnk:
			r = TMP(a->base);
			if (a->heap == HPos || a->heap == HIn)
				r = iins(Kl, Oextuw, r, R, l);
			if (a->heap == HIn) {
				r1 = iins(Kl, Oheap, R, R, l);
				r = iins(Kl, Oadd, r1, r, l);
			}
			off = a->offset + sl.off;
			if (!off)
				break;
			r1 = getcon(off, curf);
			r = iins(Kl, Oadd, r, r1, l);
			break;
		case ACon:
		case ASym:
			memset(&c, 0, sizeof c);
			c.type = CAddr;
			c.sym = a->u.sym;
			c.bits.i = a->offset + sl.off;
			r = newcon(&c, curf);
			break;
		}
	}
	r = iins(cls, ld, r, R, l);
	ilog[nlog-1].new.ins.imm = sl.imm;
	if (!all)
		mask(cls, &r, msk, l);
	return r;
}

static void
rebase(Slice *sl)
{
	Alias *a;
	int64_t off;
	int *t;

	if (rtype(sl->ref) != RTmp)
		return;
	a = &curf->tmp[sl->ref.val].alias;
	if (a->heap == HIn) {
		t = &heaps[a->base];
		if (*t == 0)
			*t = sl->ref.val;
		off = a->offset - curf->tmp[*t].alias.offset;
		if (off == (short)off) {
			sl->ref = TMP(*t);
			sl->off = off;
		}
		return;
	}
	if (a->heap == HNone || a->heap == HBase)
	if (a->offset == (short)a->offset)
	if (a->type == ALoc
	|| a->type == AEsc
	|| a->type == AUnk) {
		sl->ref = TMP(a->base);
		sl->off = a->offset;
	}
}

static int
killsl(Ref r, Slice sl)
{
	Alias *a;

	if (rtype(sl.ref) != RTmp)
		return 0;
	a = &curf->tmp[sl.ref.val].alias;
	switch (a->type) {
	default:   die("unreachable");
	case ALoc:
	case AEsc:
	case AUnk: return req(TMP(a->base), r);
	case ACon:
	case ASym: return 0;
	}
}

/* returns a ref containing the contents of the slice
 * passed as argument, all the bits set to 0 in the
 * mask argument are zeroed in the result;
 * the returned ref has an integer class when the
 * mask does not cover all the bits of the slice,
 * otherwise, it has class sl.cls
 * the procedure returns R when it fails */
static Ref
def(Slice sl, bits msk, Blk *b, Ins *i, Loc *il)
{
	Slice sl1;
	Blk *bp;
	bits msk1, msks;
	int off, cls, cls1, op, sz, ld;
	uint n, np, oldl, oldt;
	Ref r, r1;
	Phi *p;
	Insert *ist;
	Loc l;

	/* invariants:
	 * -1- b dominates il->blk; so we can use
	 *     temporaries of b in il->blk
	 * -2- if il->type != LNoLoad, then il->blk
	 *     postdominates the original load; so it
	 *     is safe to load in il->blk
	 * -3- if il->type != LNoLoad, then b
	 *     postdominates il->blk (and by 2, the
	 *     original load)
	 */
	assert(dom(b, il->blk));
	oldl = nlog;
	oldt = curf->ntmp;
	if (0) {
	Load:
		curf->ntmp = oldt;
		while (nlog > oldl)
			if (ilog[--nlog].isphi)
				phis[ilog[nlog].bid] = ilog[nlog].next;
		if (il->type != LLoad)
			return R;
		return load(sl, msk, il);
	}

	if (!i)
		i = &b->ins[b->nins];
	cls = sl.sz > 4 ? Kl : Kw;
	msks = MASK(sl.sz);

	if (steps == 0)
		goto Load;
	steps--;
	while (i > b->ins) {
		if (steps == 0)
			goto Load;
		steps--;
		--i;
		if (killsl(i->to, sl))
			goto Load;
		if ((i->op == Ocall
		|| (!(sl.imm & LoadInvar)
		&& (isatom(i->op) || isvstore(i->op) || isvload(i->op))))
		&& escapes(sl.ref, curf))
			goto Load;
		ld = isload(i->op);
		if (ld) {
			if ((i->imm & LoadVolatile) || mem_disjoint(sl.imm, i->imm))
				continue;
			sz = loadsz(i);
			r1 = i->arg[0];
			r = i->to;
		} else if (sl.imm & LoadInvar) {
			continue;
		} else if (isstore(i->op)) {
			if (mem_disjoint(sl.imm, i->imm))
				continue;
			sz = storesz(i);
			r1 = i->arg[1];
			r = i->arg[0];
		} else if (i->op == Oblit1) {
			assert(rtype(i->arg[0]) == RInt);
			sz = abs(rsval(i->arg[0]));
			assert(i > b->ins);
			--i;
			assert(i->op == Oblit0);
			r1 = i->arg[1];
		} else
			continue;
		switch (alias(sl.ref, sl.off, sl.sz, r1, sz, &off, curf)) {
		case MustAlias:
			if (sl.sz > 8 || (sz > 8 && i->op != Oblit0)) {
				/* a vector is not built from
				 * pieces, nor cut into them */
				if (i->op == Oblit0 || off != 0 || sz != sl.sz)
					goto Load;
				return r;
			}
			if (i->op == Oblit0) {
				sl1 = sl;
				sl1.ref = i->arg[0];
				sl1.imm = 0;
				if (off >= 0) {
					assert(off < sz);
					sl1.off = off;
					sz -= off;
					off = 0;
				} else {
					sl1.off = 0;
					sl1.sz += off;
				}
				if (sz > sl1.sz)
					sz = sl1.sz;
				assert(sz <= 8);
				sl1.sz = sz;
			}
			if (off < 0) {
				off = -off;
				msk1 = (MASK(sz) << 8*off) & msks;
				op = Oshl;
			} else {
				msk1 = (MASK(sz) >> 8*off) & msks;
				op = Oshr;
			}
			if ((msk1 & msk) == 0)
				continue;
			if (i->op == Oblit0) {
				r = def(sl1, MASK(sz), b, i, il);
				if (req(r, R))
					goto Load;
			}
			if (iscaddr(r) &&
			    (off != 0 ||
			     (msk1 & msk) != msk1 || off + sz < sl.sz ||
			     (msk & ~msk1) != 0 ||
			     (msk == msks && KBASE(sl.cls) != 0)))
				goto Load;
			if (off) {
				cls1 = cls;
				if (op == Oshr && off + sl.sz > 4)
					cls1 = Kl;
				cast(&r, cls1, il);
				r1 = getcon(8*off, curf);
				r = iins(cls1, op, r, r1, il);
			}
			/* r holds sz valid bytes; after the shift
			 * they end at byte sz-off (Oshr) or sz+off
			 * (Oshl), and whatever r has above them
			 * must not reach the bytes of the slice */
			if ((msk1 & msk) != msk1
			|| (op == Oshr ? sz - off : sz + off) < sl.sz)
				mask(cls, &r, msk1 & msk, il);
			if ((msk & ~msk1) != 0) {
				r1 = def(sl, msk & ~msk1, b, i, il);
				if (req(r1, R))
					goto Load;
				r = iins(cls, Oor, r, r1, il);
			}
			if (msk == msks)
				cast(&r, sl.cls, il);
			return r;
		case MayAlias:
			if (ld)
				continue;
			else
				goto Load;
		case NoAlias:
			continue;
		default:
			die("unreachable");
		}
	}

	for (n=phis[b->id]; n; n=ist->next) {
		ist = &ilog[n-1];
		if (req(ist->new.phi.m.ref, sl.ref))
		if (ist->new.phi.m.off == sl.off)
		if (ist->new.phi.m.sz == sl.sz) {
			r = ist->new.phi.p->to;
			if (msk != msks)
				mask(cls, &r, msk, il);
			else
				cast(&r, sl.cls, il);
			return r;
		}
	}

	for (p=b->phi; p; p=p->link)
		if (killsl(p->to, sl))
			/* scanning predecessors in that
			 * case would be unsafe */
			goto Load;

	if (b->npred == 0)
		goto Load;
	if (b->npred == 1) {
		bp = b->pred[0];
		assert(bp->loop >= il->blk->loop);
		l = *il;
		if (bp->s2 || bp->jmp.type == Jjtbl)
			l.type = LNoLoad;
		r1 = def(sl, msk, bp, 0, &l);
		if (req(r1, R))
			goto Load;
		return r1;
	}

	r = newtmp("ld", sl.cls, curf);
	p = alloc(sizeof *p);
	vgrow(&ilog, ++nlog);
	ist = &ilog[nlog-1];
	ist->isphi = 1;
	ist->num = nlog - 1;
	ist->bid = b->id;
	ist->next = phis[b->id];
	phis[b->id] = nlog;
	ist->new.phi.m = sl;
	ist->new.phi.p = p;
	p->to = r;
	p->cls = sl.cls;
	p->narg = b->npred;
	p->arg = vnew(p->narg, sizeof p->arg[0], PFn);
	p->blk = vnew(p->narg, sizeof p->blk[0], PFn);
	for (np=0; np<b->npred; ++np) {
		bp = b->pred[np];
		if (!bp->s2 && bp->jmp.type != Jjtbl
		&& il->type != LNoLoad
		&& bp->loop < il->blk->loop)
			l.type = LLoad;
		else
			l.type = LNoLoad;
		l.blk = bp;
		l.off = bp->nins;
		r1 = def(sl, msks, bp, 0, &l);
		if (req(r1, R))
			goto Load;
		p->arg[np] = r1;
		p->blk[np] = bp;
		/* XXX - multiplicity in predecessors!!! */
	}
	if (msk != msks)
		mask(cls, &r, msk, il);
	return r;
}

static int
icmp(const void *pa, const void *pb)
{
	Insert *a, *b;

	a = (Insert *)pa;
	b = (Insert *)pb;
	if (a->bid != b->bid)
		return (a->bid > b->bid) - (a->bid < b->bid);
	if (a->isphi != b->isphi)
		return a->isphi ? -1 : +1;
	if (!a->isphi && a->off != b->off)
		return (a->off > b->off) - (a->off < b->off);
	return (a->num > b->num) - (a->num < b->num);
}

/* require rpo ssa alias */
int
loadopt(Fn *fn)
{
	Ins *i, *ib;
	Blk *b;
	Tmp *tmp0 = fn->tmp;
	int sz, hit;
	uint n, ni, ext, nt;
	Insert *ist;
	Slice sl;
	Loc l;

	curf = fn;
	ilog = 0;
	nlog = 0;
	phis = 0;
	heaps = 0;
	hit = 0;
	for (b=fn->start; b; b=b->link) {
		int prior_eff = 0;
		for (i=b->ins; i<&b->ins[b->nins]; ++i) {
			if (!isload(i->op)) {
				if (fn->traps && (i->op == Ocall || isstore(i->op)
				|| isvstore(i->op) || isvload(i->op) || isatom(i->op)
				|| i->op == Oblit0 || i->op == Odiv || i->op == Orem
				|| i->op == Oudiv || i->op == Ourem))
					prior_eff = 1;
				continue;
			}
			if (i->imm & LoadVolatile) {
				prior_eff = 1;
				continue;
			}
			if (!ilog) {
				ilog = vnew(0, sizeof ilog[0], PHeap);
				phis = alloc(fn->nblk * sizeof phis[0]);
				heaps = alloc(fn->ntmp * sizeof heaps[0]);
			}
			sz = loadsz(i);
			sl = (Slice){i->arg[0], 0, sz, i->cls, (uchar)i->imm};
			l = (Loc){
				(fn->traps && !(i->imm & LoadNoTrap) && prior_eff) ? LNoLoad : LRoot,
				(uint)(i - b->ins),
				b
			};
			rebase(&sl);
			steps = MaxSteps;
			i->arg[1] = def(sl, MASK(sz), b, i, &l);
			hit |= !req(i->arg[1], R);
			if (fn->traps && !(i->imm & LoadNoTrap))
				prior_eff = 1;
		}
	}
	if (!ilog)
		return 0;
	if (nlog == 0 && !hit) {
		vfree(ilog);
		/* def() may have grown fn->tmp before it gave up, and
		 * then Alias.slot points into the old table */
		return fn->tmp != tmp0;
	}
	qsort(ilog, nlog, sizeof ilog[0], icmp);
	vgrow(&ilog, nlog+1);
	ilog[nlog].bid = fn->nblk; /* add a sentinel */
	ib = vnew(0, sizeof(Ins), PHeap);
	for (ist=ilog, n=0; n<fn->nblk; ++n) {
		b = fn->rpo[n];
		for (; ist->bid == n && ist->isphi; ++ist) {
			ist->new.phi.p->link = b->phi;
			b->phi = ist->new.phi.p;
		}
		ni = 0;
		nt = 0;
		for (;;) {
			if (ist->bid == n && ist->off == ni)
				i = &ist++->new.ins;
			else {
				if (ni == b->nins)
					break;
				i = &b->ins[ni++];
				if (isload(i->op)
				&& !req(i->arg[1], R)) {
					ext = Oextsb + i->op - Oloadsb;
					switch (i->op) {
					default:
						die("unreachable");
					case Oloadsb:
					case Oloadub:
					case Oloadsh:
					case Oloaduh:
						i->op = ext;
						break;
					case Oloadsw:
					case Oloaduw:
						if (i->cls == Kl) {
							i->op = ext;
							break;
						}
						/* fall through */
					case Oload:
						i->op = Ocopy;
						break;
					}
					i->arg[0] = i->arg[1];
					i->arg[1] = R;
					i->imm = 0;
				}
			}
			vgrow(&ib, ++nt);
			ib[nt-1] = *i;
		}
		idup(b, ib, nt);
	}
	vfree(ib);
	vfree(ilog);
	if (debug['M']) {
		fprintf(stderr, "\n> After load elimination:\n");
		printfn(fn, stderr);
	}
	return 1;
}
