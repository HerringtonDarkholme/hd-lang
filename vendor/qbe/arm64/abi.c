#include "all.h"

typedef struct Abi Abi;
typedef struct Class Class;
typedef struct Insl Insl;
typedef struct Params Params;

enum {
	Cstk = 1, /* pass on the stack */
	Cptr = 2, /* replaced by a pointer */
	Cgpf = 4, /* arm64_win variadic float: bits passed in a gp register */
};

struct Class {
	char class;
	char ishfa;
	struct {
		char base;
		uchar size;
	} hfa;
	uint size;
	uint align;
	Typ *t;
	uchar nreg;
	uchar ngp;
	uchar nfp;
	int reg[4];
	int cls[4];
};

struct Insl {
	Ins i;
	Insl *link;
};

struct Params {
	uint ngp;
	uint nfp;
	uint stk;
	uint vgp; /* gp argument registers the named parameters consumed */
};

enum { NRetGpr = 9, NRetFpr = 15 };
static int gpreg[12] = {R0, R1, R2, R3, R4, R5, R6, R7};
static int fpreg[12] = {V0, V1, V2, V3, V4, V5, V6, V7};
static const int retreg[NRetGpr] = {R0, R1, R2, R3, R4, R5, R6, R7, R9};
static const int fretreg[NRetFpr] = {
	V0, V1, V2, V3, V4, V5, V6, V7,
	V16, V17, V18, V19, V20, V21, V22
};
static int store[] = {
	[Kw] = Ostorew, [Kl] = Ostorel,
	[Ks] = Ostores, [Kd] = Ostored,
	[Kv] = Ostorev
};

/* layout of call's second argument (RCall)
 *
 *  29  25    20    15 14 13    9    5   2  0
 *  |0.0|xxxxx|xxxxx| x |x|xxxx|xxxx|xxx|xx|     range
 *         |     |    |  |   |    |   |  ` gp regs returned (0..2)
 *         |     |    |  |   |    |   ` fp regs returned    (0..4)
 *         |     |    |  |   |    ` gp regs passed          (0..8)
 *         |     |    |  |   ` fp regs passed               (0..8)
 *         |     |    |  ` indirect result register x8 used (0..1)
 *         |     |    ` env pointer passed in x9            (0..1)
 *         |     ` extra integer results (Oretval/Oresult)  (0..23)
 *         ` extra fp/vec results (Oretval/Oresult)         (0..14)
 */

static Ref
moreret(int *cty, int k)
{
	int ni, nf;

	ni = (*cty & 3) + ((*cty >> 15) & 31);
	nf = ((*cty >> 2) & 7) + ((*cty >> 20) & 31);
	if (KBASE(k) == 0) {
		*cty += 1 << 15;
		if (ni < NRetGpr)
			return TMP(retreg[ni]);
		return TMP(fretreg[NRetFpr - 1 - (ni - NRetGpr)]);
	}
	*cty += 1 << 20;
	assert(nf < NRetFpr);
	return TMP(fretreg[nf]);
}

static int
isfloatv(Typ *t, char *cls)
{
	Field *f;
	uint n;

	for (n=0; n<t->nunion; n++)
		for (f=t->fields[n]; f->type != FEnd; f++)
			switch (f->type) {
			case Fs:
				if (*cls == Kd)
					return 0;
				*cls = Ks;
				break;
			case Fd:
				if (*cls == Ks)
					return 0;
				*cls = Kd;
				break;
			case FTyp:
				if (isfloatv(&typ[f->len], cls))
					break;
				/* fall through */
			default:
				return 0;
			}
	return 1;
}

static void
typclass(Class *c, Typ *t, int *gp, int *fp)
{
	uint64_t sz, hfasz;
	uint n;

	sz = (t->size + 7) & -8;
	c->t = t;
	c->class = 0;
	c->ngp = 0;
	c->nfp = 0;
	c->align = 8;

	if (t->align > 3)
		err("alignments larger than 8 are not supported");

	c->size = sz;
	c->hfa.base = Kx;
	c->ishfa = isfloatv(t, &c->hfa.base);
	hfasz = t->size/(KWIDE(c->hfa.base) ? 8 : 4);
	c->ishfa &= !t->isdark && hfasz <= 4;
	c->hfa.size = hfasz;

	if (c->ishfa) {
		for (n=0; n<hfasz; n++, c->nfp++) {
			c->reg[n] = *fp++;
			c->cls[n] = c->hfa.base;
		}
		c->nreg = n;
	}
	else if (t->isdark || sz > 16 || sz == 0) {
		/* large structs are replaced by a
		 * pointer to some caller-allocated
		 * memory */
		c->class |= Cptr;
		c->size = 8;
		c->ngp = 1;
		*c->reg = *gp;
		*c->cls = Kl;
	}
	else {
		for (n=0; n<sz/8; n++, c->ngp++) {
			c->reg[n] = *gp++;
			c->cls[n] = Kl;
		}
		c->nreg = n;
	}
}

/* arm64_win variadic composites: classify a homogeneous float
 * aggregate like any other small structure (gp registers) */
static void
winnohfa(Class *c, int *gp)
{
	uint64_t sz;
	uint n;

	c->ishfa = 0;
	c->nfp = 0;
	c->ngp = 0;
	sz = c->size;
	if (sz > 16 || sz == 0) {
		c->class |= Cptr;
		c->size = 8;
		c->ngp = 1;
		*c->reg = *gp;
		*c->cls = Kl;
		return;
	}
	for (n=0; n<sz/8; n++, c->ngp++) {
		c->reg[n] = *gp++;
		c->cls[n] = Kl;
	}
	c->nreg = n;
}

static void
sttmps(Ref tmp[], int cls[], uint nreg, Ref mem, Fn *fn)
{
	uint n;
	uint64_t off;
	Ref r;

	assert(nreg <= 4);
	off = 0;
	for (n=0; n<nreg; n++) {
		tmp[n] = newtmp("abi", cls[n], fn);
		r = newtmp("abi", Kl, fn);
		emit(store[cls[n]], 0, R, tmp[n], r);
		emit(Oadd, Kl, r, mem, getcon(off, fn));
		off += KWIDE(cls[n]) ? 8 : 4;
	}
}

/* todo, may read out of bounds */
static void
ldregs(int reg[], int cls[], int n, Ref mem, Fn *fn)
{
	int i;
	uint64_t off;
	Ref r;

	off = 0;
	for (i=0; i<n; i++) {
		r = newtmp("abi", Kl, fn);
		emit(Oload, cls[i], TMP(reg[i]), r, R);
		emit(Oadd, Kl, r, mem, getcon(off, fn));
		off += KWIDE(cls[i]) ? 8 : 4;
	}
}

static void
selret(Blk *b, Fn *fn)
{
	int j, k, cty;
	Ref r;
	Class cr;
	Ins *i;

	j = b->jmp.type;

	if (!isret(j) || j == Jret0)
		return;

	r = b->jmp.arg;
	b->jmp.type = Jret0;

	if (j == Jretc) {
		typclass(&cr, &typ[fn->retty], gpreg, fpreg);
		if (cr.class & Cptr) {
			assert(rtype(fn->retr) == RTmp);
			emit(Oblit1, 0, R, INT(cr.t->size), R);
			emit(Oblit0, 0, R, r, fn->retr);
			cty = 0;
		} else {
			ldregs(cr.reg, cr.cls, cr.nreg, r, fn);
			cty = (cr.nfp << 2) | cr.ngp;
		}
	} else {
		k = j - Jretw;
		if (KBASE(k) == 0) {
			emit(Ocopy, k, TMP(R0), r, R);
			cty = 1;
		} else {
			emit(Ocopy, k, TMP(V0), r, R);
			cty = 1 << 2;
		}
	}
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op == Oretval) {
			k = i->cls;
			r = moreret(&cty, k);
			if (KBASE(k) == 0 && r.val >= V0) {
				k = KWIDE(k) ? Kd : Ks;
				i->to = newtmp("abi", k, fn);
				emit(Ocopy, k, r, i->to, R);
			} else {
				emit(Ocopy, k, r, i->arg[0], R);
				i->op = Onop;
			}
		}
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op == Oretval) {
			r = newtmp("abi", i->cls, fn);
			emit(Ocast, KWIDE(i->cls) ? Kd : Ks, i->to, r, R);
			emit(Ocopy, i->cls, r, i->arg[0], R);
			*i = (Ins){.op = Onop};
		}

	b->jmp.arg = CALL(cty);
}

/* arm64_win: set by selpar for a variadic function's own parameters */
static THREAD int winvapar;
/* gp argument registers consumed by the last argsclass (8 once a
 * composite that did not fit closed them, NGRN = 8 per C.11) */
static THREAD int argsvgp;

static int
argsclass(Ins *i0, Ins *i1, Class *carg)
{
	int va, envc, ngp, nfp, *gp, *fp;
	Class *c;
	Ins *i;

	va = 0;
	if (T.windows) {
		/* Windows ARM64 variadic functions use no FP/SIMD
		 * registers and no HFA rule at all: the named
		 * arguments follow the variadic convention too. */
		va = winvapar;
		for (i=i0; i<i1 && !va; i++)
			if (i->op == Oargv)
				va = 1;
	}
	envc = 0;
	gp = gpreg;
	fp = fpreg;
	ngp = 8;
	nfp = 8;
	for (i=i0, c=carg; i<i1; i++, c++)
		switch (i->op) {
		case Oargsb:
		case Oargub:
		case Oparsb:
		case Oparub:
			c->size = 1;
			goto Scalar;
		case Oargsh:
		case Oarguh:
		case Oparsh:
		case Oparuh:
			c->size = 2;
			goto Scalar;
		case Opar:
		case Oarg:
			if (i->cls == Kv)
				c->size = 16;
			else {
				c->size = 8;
				if (T.apple && !KWIDE(i->cls))
					c->size = 4;
			}
		Scalar:
			c->align = c->size;
			*c->cls = i->cls;
			if (va && T.apple) {
				c->class |= Cstk;
				c->size = 8;
				c->align = 8;
				break;
			}
			if (va && T.windows) {
				/* Windows ARM64: variadic arguments of any
				 * class go in x0-x7, then in 8-byte stack
				 * slots */
				c->size = 8;
				c->align = 8;
				if (ngp > 0) {
					ngp--;
					*c->reg = *gp++;
					if (KBASE(i->cls) == 1)
						c->class |= Cgpf;
					break;
				}
				c->class |= Cstk;
				break;
			}
			if (KBASE(i->cls) == 0 && ngp > 0) {
				ngp--;
				*c->reg = *gp++;
				break;
			}
			if (KBASE(i->cls) == 1 && nfp > 0) {
				nfp--;
				*c->reg = *fp++;
				break;
			}
			c->class |= Cstk;
			break;
		case Oparc:
		case Oargc:
			typclass(c, &typ[i->arg[0].val], gp, fp);
			if (va && T.windows && c->ishfa) {
				/* no HFA treatment for variadic arguments */
				winnohfa(c, gp);
			}
			if (va && T.windows) {
				/* everything after the named arguments
				 * goes in x0-x7, then on the stack */
				nfp = 0;
			}
			if (c->ngp <= ngp) {
				if (c->nfp <= nfp) {
					ngp -= c->ngp;
					nfp -= c->nfp;
					gp += c->ngp;
					fp += c->nfp;
					break;
				} else
					nfp = 0;
			} else
				ngp = 0;
			c->class |= Cstk;
			break;
		case Opare:
		case Oarge:
			*c->reg = R9;
			*c->cls = Kl;
			envc = 1;
			break;
		case Oargv:
			va = T.apple || T.windows;
			break;
		default:
			die("unreachable");
		}

	argsvgp = 8 - ngp;
	return envc << 14 | (gp-gpreg) << 5 | (fp-fpreg) << 9;
}

bits
arm64_retregs(Ref r, int p[2])
{
	bits b;
	int n, ni, nf;

	assert(rtype(r) == RCall);
	b = 0;
	ni = (r.val & 3) + ((r.val >> 15) & 31);
	nf = ((r.val >> 2) & 7) + ((r.val >> 20) & 31);
	for (n=0; n<nf; n++)
		b |= BIT(fretreg[n]);
	for (; ni>NRetGpr; ni--, nf++)
		b |= BIT(fretreg[NRetFpr - (ni - NRetGpr)]);
	for (n=0; n<ni; n++)
		b |= BIT(retreg[n]);
	if (p) {
		p[0] = ni;
		p[1] = nf;
	}
	return b;
}

bits
arm64_argregs(Ref r, int p[2])
{
	bits b;
	int ngp, nfp, x8, x9;

	assert(rtype(r) == RCall);
	ngp = (r.val >> 5) & 15;
	nfp = (r.val >> 9) & 15;
	x8 = (r.val >> 13) & 1;
	x9 = (r.val >> 14) & 1;
	if (p) {
		p[0] = ngp + x8 + x9;
		p[1] = nfp;
	}
	b = 0;
	while (ngp--)
		b |= BIT(R0+ngp);
	while (nfp--)
		b |= BIT(V0+nfp);
	return b | ((bits)x8 << R8) | ((bits)x9 << R9);
}

static void
stkblob(Ref r, Class *c, Fn *fn, Insl **ilp)
{
	Insl *il;
	int al;
	uint64_t sz;

	il = alloc(sizeof *il);
	al = c->t->align - 2; /* NAlign == 3 */
	if (al < 0)
		al = 0;
	sz = c->class & Cptr ? c->t->size : c->size;
	il->i = (Ins){.op = Oalloc+al, .cls = Kl, .to = r, .arg = {getcon(sz, fn)}};
	il->link = *ilp;
	*ilp = il;
}

static uint
align(uint x, uint al)
{
	return (x + al-1) & -al;
}

static void
selcall(Fn *fn, Ins *i0, Ins *i1, Ins *ie, Insl **ilp)
{
	Ins *i;
	Class *ca, *c, cr;
	int op, cty, k;
	uint n, stk, off;
	Ref r, rstk, tmp[4];

	ca = alloc((i1-i0) * sizeof ca[0]);
	cty = argsclass(i0, i1, ca);

	stk = 0;
	for (i=i0, c=ca; i<i1; i++, c++) {
		if (c->class & Cptr) {
			i->arg[0] = newtmp("abi", Kl, fn);
			stkblob(i->arg[0], c, fn, ilp);
			i->op = Oarg;
		}
		if (c->class & Cstk) {
			stk = align(stk, c->align);
			stk += c->size;
		}
	}
	stk = align(stk, 16);
	rstk = getcon(stk, fn);
	if (stk)
		emit(Oadd, Kl, TMP(SP), TMP(SP), rstk);

	if (!req(i1->arg[1], R)) {
		typclass(&cr, &typ[i1->arg[1].val], gpreg, fpreg);
		stkblob(i1->to, &cr, fn, ilp);
		cty |= (cr.nfp << 2) | cr.ngp;
		if (cr.class & Cptr) {
			/* spill & rega expect calls to be
			 * followed by copies from regs,
			 * so we emit a dummy
			 */
			cty |= 1 << 13 | 1;
			emit(Ocopy, Kw, R, TMP(R0), R);
		} else {
			sttmps(tmp, cr.cls, cr.nreg, i1->to, fn);
			for (n=0; n<cr.nreg; n++) {
				r = TMP(cr.reg[n]);
				emit(Ocopy, cr.cls[n], tmp[n], r, R);
			}
		}
	} else {
		if (KBASE(i1->cls) == 0) {
			emit(Ocopy, i1->cls, i1->to, TMP(R0), R);
			cty |= 1;
		} else {
			emit(Ocopy, i1->cls, i1->to, TMP(V0), R);
			cty |= 1 << 2;
		}
	}

	for (i=i1+1; i<ie; i++)
		if (i->op == Oresult) {
			i->arg[0] = moreret(&cty, i->cls);
			if (KBASE(i->cls) == 0 && i->arg[0].val >= V0) {
				k = KWIDE(i->cls) ? Kd : Ks;
				r = newtmp("abi", k, fn);
				emit(Ocast, i->cls, i->to, r, R);
				i->to = r;
				i->cls = k;
			}
		}
	for (i=i1+1; i<ie; i++)
		if (i->op == Oresult)
			emit(Ocopy, i->cls, i->to, i->arg[0], R);
	emit(Ocall, 0, R, i1->arg[0], CALL(cty));

	if (cty & (1 << 13))
		/* struct return argument */
		emit(Ocopy, Kl, TMP(R8), i1->to, R);

	for (i=i0, c=ca; i<i1; i++, c++) {
		if ((c->class & Cstk) != 0)
			continue;
		if (c->class & Cgpf) {
			r = newtmp("abi", KWIDE(*c->cls) ? Kl : Kw, fn);
			emit(Ocopy, KWIDE(*c->cls) ? Kl : Kw, TMP(*c->reg), r, R);
			emit(Ocast, KWIDE(*c->cls) ? Kl : Kw, r, i->arg[0], R);
		} else if (i->op == Oarg || i->op == Oarge || isargbh(i->op))
			emit(Ocopy, *c->cls, TMP(*c->reg), i->arg[0], R);
		if (i->op == Oargc)
			ldregs(c->reg, c->cls, c->nreg, i->arg[1], fn);
	}

	/* populate the stack */
	off = 0;
	for (i=i0, c=ca; i<i1; i++, c++) {
		if ((c->class & Cstk) == 0)
			continue;
		off = align(off, c->align);
		r = newtmp("abi", Kl, fn);
		if (i->op == Oarg || isargbh(i->op)) {
			switch (c->size) {
			case 1: op = Ostoreb; break;
			case 2: op = Ostoreh; break;
			case 4:
			case 8:
			case 16: op = store[*c->cls]; break;
			default: die("unreachable");
			}
			emit(op, 0, R, i->arg[0], r);
		} else {
			assert(i->op == Oargc);
			emit(Oblit1, 0, R, INT(c->size), R);
			emit(Oblit0, 0, R, i->arg[1], r);
		}
		emit(Oadd, Kl, r, TMP(SP), getcon(off, fn));
		off += c->size;
	}
	if (stk)
		emit(Osub, Kl, TMP(SP), TMP(SP), rstk);

	for (i=i0, c=ca; i<i1; i++, c++)
		if (c->class & Cptr) {
			emit(Oblit1, 0, R, INT(c->t->size), R);
			emit(Oblit0, 0, R, i->arg[1], i->arg[0]);
		}
}

/* as in amd64/sysv.c */
static int
seltail(Fn *fn, Blk *b, Ins *i0, Ins *i1)
{
	Ins *i;
	Class *ca, *c;
	int cty;
	uint off;

	ca = alloc((i1-i0) * sizeof ca[0]);
	cty = argsclass(i0, i1, ca);
	off = 0;
	for (i=i0, c=ca; i<i1; i++, c++)
		if (i->op != Oarg)
			return 0;
		else if (c->class & Cstk)
			off = align(off, c->align) + c->size;
	if ((int)align(off, 8) > fn->inargs)
		return 0;
	b->jmp.type = Jtail;
	b->jmp.arg = R;
	/* spill() and rega() expect a copy after a call */
	emit(Ocopy, Kw, R, TMP(R0), R);
	emit(Ocall, 0, R, i1->arg[0], CALL(cty | 1));
	for (i=i0, c=ca; i<i1; i++, c++)
		if (!(c->class & Cstk))
			emit(Ocopy, *c->cls, TMP(*c->reg), i->arg[0], R);
	off = 0;
	for (i=i0, c=ca; i<i1; i++, c++)
		if (c->class & Cstk) {
			off = align(off, c->align);
			emit(store[*c->cls], 0, R, i->arg[0], SLOT(-(off+2)));
			off += c->size;
		}
	return 1;
}

static Params
selpar(Fn *fn, Ins *i0, Ins *i1)
{
	Class *ca, *c, cr;
	Insl *il;
	Ins *i;
	int op, n, cty, vgp;
	uint off;
	Ref r, tmp[16], *t;

	ca = alloc((i1-i0) * sizeof ca[0]);
	curi = &insb[NIns];

	winvapar = T.windows && fn->vararg;
	cty = argsclass(i0, i1, ca);
	winvapar = 0;
	vgp = argsvgp;
	fn->reg = arm64_argregs(CALL(cty), 0);

	il = 0;
	t = tmp;
	for (i=i0, c=ca; i<i1; i++, c++) {
		if (i->op != Oparc || (c->class & (Cptr|Cstk)))
			continue;
		sttmps(t, c->cls, c->nreg, i->to, fn);
		stkblob(i->to, c, fn, &il);
		t += c->nreg;
	}
	for (; il; il=il->link)
		emiti(il->i);

	if (fn->retty >= 0) {
		typclass(&cr, &typ[fn->retty], gpreg, fpreg);
		if (cr.class & Cptr) {
			fn->retr = newtmp("abi", Kl, fn);
			emit(Ocopy, Kl, fn->retr, TMP(R8), R);
			fn->reg |= BIT(R8);
		}
	}

	t = tmp;
	off = 0;
	for (i=i0, c=ca; i<i1; i++, c++)
		if (i->op == Oparc && !(c->class & Cptr)) {
			if (c->class & Cstk) {
				off = align(off, c->align);
				fn->tmp[i->to.val].slot = -(off+2);
				off += c->size;
			} else
				for (n=0; n<c->nreg; n++) {
					r = TMP(c->reg[n]);
					emit(Ocopy, c->cls[n], *t++, r, R);
				}
		} else if (c->class & Cstk) {
			off = align(off, c->align);
			if (isparbh(i->op))
				op = Oloadsb + (i->op - Oparsb);
			else
				op = Oload;
			emit(op, *c->cls, i->to, SLOT(-(off+2)), R);
			off += c->size;
		} else {
			if (c->class & Cgpf) {
				/* named FP parameter of an arm64_win
				 * variadic function: bits in a gp register */
				r = newtmp("abi", KWIDE(*c->cls) ? Kl : Kw, fn);
				emit(Ocast, *c->cls, i->to, r, R);
				emit(Ocopy, KWIDE(*c->cls) ? Kl : Kw, r, TMP(*c->reg), R);
			} else
				emit(Ocopy, *c->cls, i->to, TMP(*c->reg), R);
		}

	return (Params){
		.stk = align(off, 8),
		.ngp = (cty >> 5) & 15,
		.nfp = (cty >> 9) & 15,
		.vgp = vgp,
	};
}

static Blk *
split(Fn *fn, Blk *b)
{
	Blk *bn;

	++fn->nblk;
	bn = newblk();
	idup(bn, curi, &insb[NIns]-curi);
	curi = &insb[NIns];
	bn->visit = ++b->visit;
	bn->name = strf(PFn, "%s.%d", b->name, b->visit);
	bn->loop = b->loop;
	bn->link = b->link;
	b->link = bn;
	return bn;
}

static void
chpred(Blk *b, Blk *bp, Blk *bp1)
{
	Phi *p;
	uint a;

	for (p=b->phi; p; p=p->link) {
		for (a=0; p->blk[a]!=bp; a++)
			assert(a+1<p->narg);
		p->blk[a] = bp1;
	}
}

static void
apple_selvaarg(Fn *fn, Blk *b, Ins *i)
{
	Ref ap, stk, stk8, c8;

	(void)b;
	c8 = getcon(8, fn);
	ap = i->arg[0];
	stk8 = newtmp("abi", Kl, fn);
	stk = newtmp("abi", Kl, fn);

	emit(Ostorel, 0, R, stk8, ap);
	emit(Oadd, Kl, stk8, stk, c8);
	emit(Oload, i->cls, i->to, stk, R);
	emit(Oload, Kl, stk, ap, R);
}

static void
arm64_selvaarg(Fn *fn, Blk *b, Ins *i)
{
	Ref loc, lreg, lstk, nr, r0, r1, c8, c16, c24, c28, ap;
	Blk *b0, *bstk, *breg;
	int isgp;

	c8 = getcon(8, fn);
	c16 = getcon(16, fn);
	c24 = getcon(24, fn);
	c28 = getcon(28, fn);
	ap = i->arg[0];
	isgp = KBASE(i->cls) == 0;

	/* @b [...]
	       r0 =l add ap, (24 or 28)
	       nr =l loadsw r0
	       r1 =w csltw nr, 0
	       jnz r1, @breg, @bstk
	   @breg
	       r0 =l add ap, (8 or 16)
	       r1 =l loadl r0
	       lreg =l add r1, nr
	       r0 =w add nr, (8 or 16)
	       r1 =l add ap, (24 or 28)
	       storew r0, r1
	   @bstk
	       lstk =l loadl ap
	       r0 =l add lstk, 8
	       storel r0, ap
	   @b0
	       %loc =l phi @breg %lreg, @bstk %lstk
	       i->to =(i->cls) load %loc
	*/

	loc = newtmp("abi", Kl, fn);
	emit(Oload, i->cls, i->to, loc, R);
	b0 = split(fn, b);
	b0->jmp = b->jmp;
	b0->s1 = b->s1;
	b0->s2 = b->s2;
	b0->jtbl = b->jtbl;
	b0->njtbl = b->njtbl;
	b->jtbl = 0;
	b->njtbl = 0;
	if (b->s1)
		chpred(b->s1, b, b0);
	if (b->s2 && b->s2 != b->s1)
		chpred(b->s2, b, b0);
	if (b0->jmp.type == Jjtbl) {
		uint32_t jk, jp;
		for (jk = 0; jk < b0->njtbl; jk++) {
			Blk *jt = b0->jtbl[jk];
			if (jt == b0->s1)
				continue;
			for (jp = 0; jp < jk; jp++)
				if (b0->jtbl[jp] == jt)
					break;
			if (jp == jk)
				chpred(jt, b, b0);
		}
	}

	lreg = newtmp("abi", Kl, fn);
	nr = newtmp("abi", Kl, fn);
	r0 = newtmp("abi", Kw, fn);
	r1 = newtmp("abi", Kl, fn);
	emit(Ostorew, Kw, R, r0, r1);
	emit(Oadd, Kl, r1, ap, isgp ? c24 : c28);
	emit(Oadd, Kw, r0, nr, isgp ? c8 : c16);
	r0 = newtmp("abi", Kl, fn);
	r1 = newtmp("abi", Kl, fn);
	emit(Oadd, Kl, lreg, r1, nr);
	emit(Oload, Kl, r1, r0, R);
	emit(Oadd, Kl, r0, ap, isgp ? c8 : c16);
	breg = split(fn, b);
	breg->jmp.type = Jjmp;
	breg->s1 = b0;

	lstk = newtmp("abi", Kl, fn);
	r0 = newtmp("abi", Kl, fn);
	emit(Ostorel, Kw, R, r0, ap);
	emit(Oadd, Kl, r0, lstk, c8);
	emit(Oload, Kl, lstk, ap, R);
	bstk = split(fn, b);
	bstk->jmp.type = Jjmp;
	bstk->s1 = b0;

	b0->phi = alloc(sizeof *b0->phi);
	*b0->phi = (Phi){
		.cls = Kl, .to = loc,
		.narg = 2,
		.blk = vnew(2, sizeof b0->phi->blk[0], PFn),
		.arg = vnew(2, sizeof b0->phi->arg[0], PFn),
	};
	b0->phi->blk[0] = bstk;
	b0->phi->blk[1] = breg;
	b0->phi->arg[0] = lstk;
	b0->phi->arg[1] = lreg;
	r0 = newtmp("abi", Kl, fn);
	r1 = newtmp("abi", Kw, fn);
	b->jmp.type = Jjnz;
	b->jmp.arg = r1;
	b->s1 = breg;
	b->s2 = bstk;
	emit(Ocmpw+Cislt, Kw, r1, nr, CON_Z);
	emit(Oloadsw, Kl, nr, r0, R);
	emit(Oadd, Kl, r0, ap, isgp ? c24 : c28);
}

static void
apple_selvastart(Fn *fn, Params p, Ref ap)
{
	Ref off, stk, arg;

	off = getcon(p.stk, fn);
	stk = newtmp("abi", Kl, fn);
	arg = newtmp("abi", Kl, fn);

	emit(Ostorel, 0, R, arg, ap);
	emit(Oadd, Kl, arg, stk, off);
	emit(Oaddr, Kl, stk, SLOT(-1), R);
}

/* arm64_win: va_list is a char * to the first variadic argument,
 * inside the x0-x7 home area the prologue stores right below the
 * caller's stack arguments (see winprologue), so one pointer walks
 * both in 8-byte steps (apple_selvaarg). */
static void
win_selvastart(Fn *fn, Params p, Ref ap)
{
	Ref off, stk, arg;
	uint ngp;

	/* the first unnamed argument follows the named ones: in the
	 * x0-x7 home area while gp registers remain, else on the stack
	 * after the named stack arguments (a named composite that did
	 * not fit in the remaining registers closed them, C.11) */
	ngp = p.vgp < 8 ? p.vgp : 8;
	off = getcon(8*ngp + (ngp == 8 ? p.stk : 0), fn);
	stk = newtmp("abi", Kl, fn);
	arg = newtmp("abi", Kl, fn);

	emit(Ostorel, 0, R, arg, ap);
	emit(Oadd, Kl, arg, stk, off);
	emit(Oaddr, Kl, stk, SLOT(-1), R);
}

static void
arm64_selvastart(Fn *fn, Params p, Ref ap)
{
	Ref r0, r1, rsave;

	rsave = newtmp("abi", Kl, fn);

	r0 = newtmp("abi", Kl, fn);
	emit(Ostorel, Kw, R, r0, ap);
	emit(Oadd, Kl, r0, rsave, getcon(p.stk + 192, fn));

	r0 = newtmp("abi", Kl, fn);
	r1 = newtmp("abi", Kl, fn);
	emit(Ostorel, Kw, R, r1, r0);
	emit(Oadd, Kl, r1, rsave, getcon(64, fn));
	emit(Oadd, Kl, r0, ap, getcon(8, fn));

	r0 = newtmp("abi", Kl, fn);
	r1 = newtmp("abi", Kl, fn);
	emit(Ostorel, Kw, R, r1, r0);
	emit(Oadd, Kl, r1, rsave, getcon(192, fn));
	emit(Oaddr, Kl, rsave, SLOT(-1), R);
	emit(Oadd, Kl, r0, ap, getcon(16, fn));

	r0 = newtmp("abi", Kl, fn);
	emit(Ostorew, Kw, R, getcon((p.ngp-8)*8, fn), r0);
	emit(Oadd, Kl, r0, ap, getcon(24, fn));

	r0 = newtmp("abi", Kl, fn);
	emit(Ostorew, Kw, R, getcon((p.nfp-8)*16, fn), r0);
	emit(Oadd, Kl, r0, ap, getcon(28, fn));
}

void
arm64_abi(Fn *fn)
{
	Blk *b;
	Ins *i, *i0;
	Insl *il;
	int n0, n1, ioff;
	Params p;

	for (b=fn->start; b; b=b->link)
		b->visit = 0;

	/* lower parameters */
	for (b=fn->start, i=b->ins; i<&b->ins[b->nins]; i++)
		if (!ispar(i->op))
			break;
	p = selpar(fn, b->ins, i);
	fn->inargs = hasalloc(fn) ? -1 : p.stk;
	n0 = &insb[NIns] - curi;
	ioff = i - b->ins;
	n1 = b->nins - ioff;
	vgrow(&b->ins, n0+n1);
	icpy(b->ins+n0, b->ins+ioff, n1);
	icpy(b->ins, curi, n0);
	b->nins = n0+n1;

	/* lower calls, returns, and vararg instructions */
	il = 0;
	b = fn->start;
	do {
		if (!(b = b->link))
			b = fn->start; /* do it last */
		if (b->visit)
			continue;
		curi = &insb[NIns];
		i = tailcall(b);
		if (i) {
			for (i0=i; i0>b->ins && isarg((i0-1)->op); i0--)
				;
			i = seltail(fn, b, i0, i) ? i0 : 0;
		}
		if (!i) {
			selret(b, fn);
			i = &b->ins[b->nins];
		}
		while (i!=b->ins) {
			switch ((--i)->op) {
			default:
				emiti(*i);
				break;
			case Oresult:
				break;
			case Ocall: {
				Ins *ie;
				for (ie=i+1; ie<&b->ins[b->nins] && ie->op==Oresult; ie++)
					;
				for (i0=i; i0>b->ins; i0--)
					if (!isarg((i0-1)->op))
						break;
				selcall(fn, i0, i, ie, &il);
				i = i0;
				break;
			}
			case Ovastart:
				if (T.windows)
					win_selvastart(fn, p, i->arg[0]);
				else if (T.apple)
					apple_selvastart(fn, p, i->arg[0]);
				else
					arm64_selvastart(fn, p, i->arg[0]);
				break;
			case Ovaarg:
				if (T.apple || T.windows)
					apple_selvaarg(fn, b, i);
				else
					arm64_selvaarg(fn, b, i);
				break;
			case Oarg:
			case Oargc:
				die("unreachable");
			}
		}
		if (b == fn->start)
			for (; il; il=il->link)
				emiti(il->i);
		idup(b, curi, &insb[NIns]-curi);
	} while (b != fn->start);

	if (debug['A']) {
		fprintf(stderr, "\n> After ABI lowering:\n");
		printfn(fn, stderr);
	}
}

/* abi0 for apple target; introduces
 * necessary sign extensions in calls
 * and returns
 */
void
apple_extsb(Fn *fn)
{
	Blk *b;
	Ins *i0, *i1, *i;
	int j, op;
	Ref r;

	for (b=fn->start; b; b=b->link) {
		curi = &insb[NIns];
		j = b->jmp.type;
		if (isretbh(j)) {
			r = newtmp("abi", Kw, fn);
			op = Oextsb + (j - Jretsb);
			emit(op, Kw, r, b->jmp.arg, R);
			b->jmp.arg = r;
			b->jmp.type = Jretw;
		}
		for (i=&b->ins[b->nins]; i>b->ins;) {
			emiti(*--i);
			if (i->op != Ocall)
				continue;
			for (i0=i1=i; i0>b->ins; i0--)
				if (!isarg((i0-1)->op))
					break;
			for (i=i1; i>i0;) {
				emiti(*--i);
				if (isargbh(i->op)) {
					i->to = newtmp("abi", Kl, fn);
					curi->arg[0] = i->to;
				}
			}
			for (i=i1; i>i0;)
				if (isargbh((--i)->op)) {
					op = Oextsb + (i->op - Oargsb);
					emit(op, Kw, i->to, i->arg[0], R);
				}
		}
		idup(b, curi, &insb[NIns]-curi);
	}

	if (debug['A']) {
		fprintf(stderr, "\n> After Apple pre-ABI:\n");
		printfn(fn, stderr);
	}
}
