#include "all.h"

/* boring folding code */

static int
iscon(Con *c, int w, uint64_t k)
{
	if (c->type != CBits)
		return 0;
	if (w)
		return (uint64_t)c->bits.i == k;
	else
		return (uint32_t)c->bits.i == (uint32_t)k;
}

/* Whether d, rounded to zero, is an integer of the class and the sign.
 * What the instructions give for another float is the machine's to say:
 * hd's code and satconv() look for the least value that x86-64 gives, and
 * arm64 gives the nearest integer. So those are not folded. */
static int
hasint(double d, int w, int sgn)
{
	if (sgn)
		return w ? d >= -0x1p63 && d < 0x1p63
			: d > -0x1p31 - 1 && d < 0x1p31;
	return d > -1 && d < (w ? 0x1p64 : 0x1p32);
}

int
foldint(Con *res, int op, int w, Con *cl, Con *cr)
{
	union {
		int64_t s;
		uint64_t u;
		float fs;
		double fd;
	} l, r;
	uint64_t x;
	Sym sym;
	int typ;

	memset(&sym, 0, sizeof sym);
	typ = CBits;
	l.s = cl->bits.i;
	r.s = cr->bits.i;
	if (op == Oadd) {
		if (cl->type == CAddr) {
			if (cr->type == CAddr)
				return 1;
			typ = CAddr;
			sym = cl->sym;
		}
		else if (cr->type == CAddr) {
			typ = CAddr;
			sym = cr->sym;
		}
	}
	else if (op == Osub) {
		if (cl->type == CAddr) {
			if (cr->type != CAddr) {
				typ = CAddr;
				sym = cl->sym;
			} else if (!symeq(cl->sym, cr->sym))
				return 1;
		}
		else if (cr->type == CAddr)
			return 1;
	}
	else if (cl->type == CAddr || cr->type == CAddr)
		return 1;
	if (op == Odiv || op == Orem || op == Oudiv || op == Ourem) {
		if (iscon(cr, w, 0))
			return 1;
		if (op == Odiv || op == Orem) {
			x = w ? INT64_MIN : INT32_MIN;
			if (iscon(cr, w, -1))
			if (iscon(cl, w, x))
				return 1;
		}
	}
	switch (op) {
	case Oadd:  x = l.u + r.u; break;
	case Osub:  x = l.u - r.u; break;
	case Oneg:  x = -l.u; break;
	case Odiv:  x = w ? l.s / r.s : (int32_t)l.s / (int32_t)r.s; break;
	case Orem:  x = w ? l.s % r.s : (int32_t)l.s % (int32_t)r.s; break;
	case Oudiv: x = w ? l.u / r.u : (uint32_t)l.u / (uint32_t)r.u; break;
	case Ourem: x = w ? l.u % r.u : (uint32_t)l.u % (uint32_t)r.u; break;
	case Omul:  x = l.u * r.u; break;
	case Oumulh: {
		uint64_t a0 = (uint32_t)l.u, a1 = l.u >> 32;
		uint64_t b0 = (uint32_t)r.u, b1 = r.u >> 32;
		uint64_t p00 = a0 * b0, p01 = a0 * b1, p10 = a1 * b0, p11 = a1 * b1;
		uint64_t mid = (p00 >> 32) + (uint32_t)p01 + (uint32_t)p10;
		x = p11 + (p01 >> 32) + (p10 >> 32) + (mid >> 32);
		break;
	}
	case Oand:  x = l.u & r.u; break;
	case Oor:   x = l.u | r.u; break;
	case Oxor:  x = l.u ^ r.u; break;
	case Osar:  x = (w ? l.s : (int32_t)l.s) >> (r.u & (31|w<<5)); break;
	case Oshr:  x = (w ? l.u : (uint32_t)l.u) >> (r.u & (31|w<<5)); break;
	case Oshl:  x = l.u << (r.u & (31|w<<5)); break;
	case Orotr: {
		uint s = (uint)(r.u & (31|w<<5));
		if (w)
			x = s == 0 ? l.u : (l.u >> s) | (l.u << (64 - s));
		else {
			uint32_t u = (uint32_t)l.u;
			x = s == 0 ? u : (u >> s) | (u << (32 - s));
		}
		break;
	}
	case Otzcnt:
	case Olzcnt: {
		/* Defined at zero: ctz/clz of 0 is the class width (32 / 64). */
		uint n = w ? 64 : 32;
		uint64_t v = w ? l.u : (uint32_t)l.u;
		x = 0;
		if (op == Otzcnt)
			while (x < n && !(v >> x & 1))
				x++;
		else
			while (x < n && !(v >> (n - 1 - x) & 1))
				x++;
		break;
	}
	case Opopcnt: {
		uint64_t v = w ? l.u : (uint32_t)l.u;
		for (x = 0; v; v &= v - 1)
			x++;
		break;
	}
	case Obswap: {
		/* Byte reversal of the low 4 (w) or 8 (l) bytes. */
		uint n = w ? 8 : 4, j;
		uint64_t v = l.u;
		x = 0;
		for (j = 0; j < n; j++, v >>= 8)
			x = x << 8 | (v & 0xff);
		break;
	}
	case Oextsb: x = (int8_t)l.u;   break;
	case Oextub: x = (uint8_t)l.u;  break;
	case Oextsh: x = (int16_t)l.u;  break;
	case Oextuh: x = (uint16_t)l.u; break;
	case Oextsw: x = (int32_t)l.u;  break;
	case Oextuw: x = (uint32_t)l.u; break;
	case Otruncl: x = (uint32_t)l.u; break;
	case Ostosi:
	case Ostoui:
	case Odtosi:
	case Odtoui: {
		int sgn = op == Ostosi || op == Odtosi;
		double d = op == Ostosi || op == Ostoui
			? (double)cl->bits.s : cl->bits.d;
		if (!hasint(d, w, sgn))
			return 1;
		x = sgn ? (uint64_t)(int64_t)d : (uint64_t)d;
		break;
	}
	case Ocast:
		x = l.u;
		if (cl->type == CAddr) {
			typ = CAddr;
			sym = cl->sym;
		}
		break;
	default:
		if (Ocmpw <= op && op <= Ocmpl1) {
			if (op <= Ocmpw1) {
				l.u = (int32_t)l.u;
				r.u = (int32_t)r.u;
			} else
				op -= Ocmpl - Ocmpw;
			switch (op - Ocmpw) {
			case Ciule: x = l.u <= r.u; break;
			case Ciult: x = l.u < r.u;  break;
			case Cisle: x = l.s <= r.s; break;
			case Cislt: x = l.s < r.s;  break;
			case Cisgt: x = l.s > r.s;  break;
			case Cisge: x = l.s >= r.s; break;
			case Ciugt: x = l.u > r.u;  break;
			case Ciuge: x = l.u >= r.u; break;
			case Cieq:  x = l.u == r.u; break;
			case Cine:  x = l.u != r.u; break;
			default: die("unreachable");
			}
		}
		else if (Ocmps <= op && op <= Ocmps1) {
			switch (op - Ocmps) {
			case Cfle: x = l.fs <= r.fs; break;
			case Cflt: x = l.fs < r.fs;  break;
			case Cfgt: x = l.fs > r.fs;  break;
			case Cfge: x = l.fs >= r.fs; break;
			case Cfne: x = l.fs != r.fs; break;
			case Cfeq: x = l.fs == r.fs; break;
			case Cfo: x = l.fs < r.fs || l.fs >= r.fs; break;
			case Cfuo: x = !(l.fs < r.fs || l.fs >= r.fs); break;
			default: die("unreachable");
			}
		}
		else if (Ocmpd <= op && op <= Ocmpd1) {
			switch (op - Ocmpd) {
			case Cfle: x = l.fd <= r.fd; break;
			case Cflt: x = l.fd < r.fd;  break;
			case Cfgt: x = l.fd > r.fd;  break;
			case Cfge: x = l.fd >= r.fd; break;
			case Cfne: x = l.fd != r.fd; break;
			case Cfeq: x = l.fd == r.fd; break;
			case Cfo: x = l.fd < r.fd || l.fd >= r.fd; break;
			case Cfuo: x = !(l.fd < r.fd || l.fd >= r.fd); break;
			default: die("unreachable");
			}
		}
		else
			die("unreachable");
	}
	*res = (Con){.type=typ, .sym=sym, .bits={.i=x}};
	return 0;
}

static uint32_t
f32_round_bits(uint32_t bits, int op)
{
	uint32_t sign = bits & 0x80000000u;
	uint32_t mag = bits & 0x7fffffffu;
	int exp = (int)(mag >> 23) - 127;
	if (exp >= 23) {
		if (mag > 0x7f800000u)
			return bits | 0x00400000u;
		return bits;
	}
	if (exp < 0) {
		if (mag == 0)
			return bits;
		if (op == Ofloor)
			return sign ? 0xbf800000u : 0x00000000u;
		if (op == Oceil)
			return sign ? 0x80000000u : 0x3f800000u;
		return sign;
	}
	uint32_t step = 1u << (23 - exp);
	uint32_t frac_mask = step - 1u;
	if ((mag & frac_mask) == 0)
		return bits;
	uint32_t trunc_bits = bits & ~frac_mask;
	if ((op == Ofloor && sign != 0) || (op == Oceil && sign == 0))
		trunc_bits += step;
	return trunc_bits;
}

static uint64_t
f64_round_bits(uint64_t bits, int op)
{
	uint64_t sign = bits & 0x8000000000000000ULL;
	uint64_t mag = bits & 0x7fffffffffffffffULL;
	int exp = (int)(mag >> 52) - 1023;
	if (exp >= 52) {
		if (mag > 0x7ff0000000000000ULL)
			return bits | 0x0008000000000000ULL;
		return bits;
	}
	if (exp < 0) {
		if (mag == 0)
			return bits;
		if (op == Ofloor)
			return sign ? 0xbff0000000000000ULL : 0x0000000000000000ULL;
		if (op == Oceil)
			return sign ? 0x8000000000000000ULL : 0x3ff0000000000000ULL;
		return sign;
	}
	uint64_t step = 1ULL << (52 - exp);
	uint64_t frac_mask = step - 1ULL;
	if ((mag & frac_mask) == 0)
		return bits;
	uint64_t trunc_bits = bits & ~frac_mask;
	if ((op == Ofloor && sign != 0) || (op == Oceil && sign == 0))
		trunc_bits += step;
	return trunc_bits;
}

static int
foldflt(Con *res, int op, int w, Con *cl, Con *cr)
{
	float xs, ls, rs;
	double xd, ld, rd;

	if (cl->type != CBits || cr->type != CBits) {
		if (cr->type == CBits &&
		    (op == Ocast || op == Oswtof || op == Ouwtof ||
		     op == Osltof || op == Oultof))
			return 1;
		err("invalid address operand for '%s'", optab[op].name);
	}
	*res = (Con){.type = CBits};
	memset(&res->bits, 0, sizeof(res->bits));
	if (w)  {
		ld = cl->bits.d;
		rd = cr->bits.d;
		switch (op) {
		case Oadd: xd = ld + rd; break;
		case Osub: xd = ld - rd; break;
		case Oneg: xd = -ld; break;
		case Odiv: xd = ld / rd; break;
		case Omul: xd = ld * rd; break;
		case Ofloor:
		case Oceil:
		case Oftrunc: {
			uint64_t lb, rb;
			memcpy(&lb, &ld, sizeof(lb));
			rb = f64_round_bits(lb, op);
			memcpy(&xd, &rb, sizeof(xd));
			break;
		}
		case Oswtof: xd = (int32_t)cl->bits.i; break;
		case Ouwtof: xd = (uint32_t)cl->bits.i; break;
		case Osltof: xd = (int64_t)cl->bits.i; break;
		case Oultof: xd = (uint64_t)cl->bits.i; break;
		case Oexts: xd = cl->bits.s; break;
		case Ocast: xd = ld; break;
		default: die("unreachable");
		}
		res->bits.d = xd;
		res->flt = 2;
	} else {
		ls = cl->bits.s;
		rs = cr->bits.s;
		switch (op) {
		case Oadd: xs = ls + rs; break;
		case Osub: xs = ls - rs; break;
		case Oneg: xs = -ls; break;
		case Odiv: xs = ls / rs; break;
		case Omul: xs = ls * rs; break;
		case Ofloor:
		case Oceil:
		case Oftrunc: {
			uint32_t lb, rb;
			memcpy(&lb, &ls, sizeof(lb));
			rb = f32_round_bits(lb, op);
			memcpy(&xs, &rb, sizeof(xs));
			break;
		}
		case Oswtof: xs = (int32_t)cl->bits.i; break;
		case Ouwtof: xs = (uint32_t)cl->bits.i; break;
		case Osltof: xs = (int64_t)cl->bits.i; break;
		case Oultof: xs = (uint64_t)cl->bits.i; break;
		case Otruncd: xs = cl->bits.d; break;
		case Ocast: xs = ls; break;
		default: die("unreachable");
		}
		res->bits.s = xs;
		res->flt = 1;
	}
	return 0;
}

/* A function with a context is hd's, which takes an address below 2^36 for one of
 * static data (`HEAP_START` in selfhost/src/low/counted.hd).  A symbol is that
 * wherever the system puts it. */
static int
isstatic(Fn *fn, int op, Con *cl, Con *cr)
{
	return fn->context && op == Ocultl && cl->type == CAddr
		&& cl->sym.type == SGlo && cr->type == CBits
		&& cr->bits.i == (int64_t)1 << 36;
}

static Ref
opfold(int op, int cls, Con *cl, Con *cr, Fn *fn)
{
	Ref r;
	Con c;

	if (isstatic(fn, op, cl, cr))
		return getcon(1, fn);
	if (cls == Kw || cls == Kl) {
		if (foldint(&c, op, cls == Kl, cl, cr))
			return R;
	} else {
		if (foldflt(&c, op, cls == Kd, cl, cr))
			return R;
	}
	if (!KWIDE(cls))
		c.bits.i &= 0xffffffff;
	r = newcon(&c, fn);
	assert(!(cls == Ks || cls == Kd) || c.flt);
	return r;
}

/* used by GVN */
Ref
foldref(Fn *fn, Ins *i)
{
	Ref rr;
	Con *cl, *cr;

	if (rtype(i->to) != RTmp)
		return R;
	if (optab[i->op].canfold) {
		if (rtype(i->arg[0]) != RCon)
			return R;
		cl = &fn->con[i->arg[0].val];
		rr = i->arg[1];
		if (req(rr, R))
		    rr = CON_Z;
		if (rtype(rr) != RCon)
			return R;
		cr = &fn->con[rr.val];

		return opfold(i->op, i->cls, cl, cr, fn);
	}
	return R;
}

static uint64_t
cls_mask(int cls)
{
	return cls == Kl ? ~0ULL : 0xffffffffULL;
}

static uint64_t
lowbits_cover(uint64_t v)
{
	v |= v >> 1;
	v |= v >> 2;
	v |= v >> 4;
	v |= v >> 8;
	v |= v >> 16;
	v |= v >> 32;
	return v;
}

static uint
ctz64_nz(uint64_t v)
{
	uint n = 0;

	if ((v & 0xffffffffULL) == 0) { n += 32; v >>= 32; }
	if ((v & 0xffffULL) == 0)     { n += 16; v >>= 16; }
	if ((v & 0xffULL) == 0)       { n += 8;  v >>= 8;  }
	if ((v & 0xfULL) == 0)        { n += 4;  v >>= 4;  }
	if ((v & 0x3ULL) == 0)        { n += 2;  v >>= 2;  }
	if ((v & 0x1ULL) == 0)        { n += 1;            }
	return n;
}

static int
can_copy_ref(Fn *fn, int cls, Ref r)
{
	if (rtype(r) == RTmp && r.val >= Tmp0) {
		int tc = fn->tmp[r.val].cls;
		if (KBASE(tc) == 0 && KWIDE(tc) >= KWIDE(cls))
			return 1;
	}
	return 0;
}

static int
ref_cbits(Fn *fn, Ref r, uint64_t mask, uint64_t *out)
{
	Con *c;

	if (rtype(r) != RCon)
		return 0;
	c = &fn->con[r.val];
	if (c->type != CBits)
		return 0;
	*out = (uint64_t)c->bits.i & mask;
	return 1;
}

static void
get_kb(Fn *fn, Ref r, int cls, const uint64_t *zero, const uint64_t *one,
	uint64_t *rz, uint64_t *ro)
{
	uint64_t m, v;

	m = cls_mask(cls);
	if (ref_cbits(fn, r, m, &v)) {
		*ro = v;
		*rz = (~v) & m;
		return;
	}
	if (rtype(r) == RTmp && r.val >= Tmp0) {
		int tc = fn->tmp[r.val].cls;
		if (KBASE(tc) == 0) {
			if (cls == Kw) {
				*rz = zero[r.val] & 0xffffffffULL;
				*ro = one[r.val] & 0xffffffffULL;
				return;
			}
			if (tc == Kl) {
				*rz = zero[r.val];
				*ro = one[r.val];
				return;
			}
		}
	}
	*rz = 0;
	*ro = 0;
}

static uint64_t
get_umax(Fn *fn, Ref r, int cls, const uint64_t *zero, const uint64_t *umax)
{
	uint64_t m, v, ub, uz;

	m = cls_mask(cls);
	if (ref_cbits(fn, r, m, &v))
		return v;
	if (rtype(r) == RTmp && r.val >= Tmp0) {
		int tc = fn->tmp[r.val].cls;
		if (KBASE(tc) == 0) {
			if (cls == Kw) {
				uz = (~zero[r.val]) & 0xffffffffULL;
				if (tc == Kw)
					ub = umax[r.val] & 0xffffffffULL;
				else
					ub = umax[r.val] <= 0xffffffffULL
						? umax[r.val] : 0xffffffffULL;
				return ub < uz ? ub : uz;
			}
			if (tc == Kl) {
				uz = ~zero[r.val];
				ub = umax[r.val];
				return ub < uz ? ub : uz;
			}
		}
	}
	return m;
}

static void
add_demand(Fn *fn, Ref r, uint64_t d, uint64_t *demand, int *changed)
{
	int tc;
	uint64_t dm;

	if (rtype(r) != RTmp || r.val < Tmp0)
		return;
	tc = fn->tmp[r.val].cls;
	if (KBASE(tc) != 0)
		return;
	dm = d & cls_mask(tc);
	if ((demand[r.val] | dm) != demand[r.val]) {
		demand[r.val] |= dm;
		*changed = 1;
	}
}

static int
bitopt_is_pure_int(int op)
{
	switch (op) {
	case Ocopy:
	case Oand:
	case Oor:
	case Oxor:
	case Oadd:
	case Osub:
	case Omul:
	case Oneg:
	case Oshl:
	case Oshr:
	case Osar:
	case Oextsb:
	case Oextub:
	case Oextsh:
	case Oextuh:
	case Oextsw:
	case Oextuw:
		return 1;
	default:
		return 0;
	}
}

static Ref
resolve_repl(Ref r, const Ref *repl, int nt)
{
	int guard = 0;

	while (rtype(r) == RTmp && r.val < (uint)nt && !req(repl[r.val], R)) {
		r = repl[r.val];
		if (++guard > 64)
			break;
	}
	return r;
}

static void
count_ref_use(Ref r, uint *usecnt, int nt)
{
	if (rtype(r) == RTmp && r.val >= Tmp0 && r.val < (uint)nt)
		usecnt[r.val]++;
}

static void
dec_ref_use(Ref r, uint *usecnt, int nt)
{
	if (rtype(r) == RTmp && r.val >= Tmp0 && r.val < (uint)nt
	&& usecnt[r.val] > 0)
		usecnt[r.val]--;
}

/* What comparison c of a and b comes to, by the bits that are known to be 0
 * and to be 1 in each and by the most that each is; -1 if they do not tell. It
 * is LLVM's ICmpInst::compare() of KnownBits. */
static int
cmpbits(int c, int wide, uint64_t az, uint64_t ao, uint64_t au,
	uint64_t bz, uint64_t bo, uint64_t bu)
{
	uint64_t sign;
	int not;

	if (c == Cieq || c == Cine)
		return (ao & bz) | (az & bo) || au < bo || bu < ao
			? c == Cine : -1;
	if (INRANGE(c, Cisge, Cislt)) {
		/* as unsigned ones if neither is negative */
		sign = 1ull << (wide ? 63 : 31);
		if (!(az & bz & sign))
			return -1;
		c += Ciuge - Cisge;
	}
	not = c == Ciuge || c == Ciule;
	if (c == Ciugt || c == Ciule) {
		sign = ao, ao = bo, bo = sign;
		sign = au, au = bu, bu = sign;
	}
	/* a < b, or its opposite */
	return au < bo ? !not : ao >= bu ? not : -1;
}

typedef struct {
	Blk *b;
	Ins *i; /* NULL for Jjnz */
	Ref x;
	uint m_val;
	uint64_t mask;
	uint64_t target;
	uchar zero_cmp;
	uchar narrow_kl;
} NarrowCand;

static int
match_narrow_add(Fn *fn, Ins **defs, const uint64_t *zero, const uint64_t *one,
	const Ref *repl, int nt, Ref m, int cmp_cls,
	Ref *x_out, uint *m_val_out, uint64_t *mask_out,
	uint64_t *d_out, int *kind_out, int *cls_out)
{
	Ins *mi, *si;
	Ref src, x;
	uint64_t cm, sm, mask, d, xz, xo;
	int src_cls, kind;

	m = resolve_repl(m, repl, nt);
	if (rtype(m) != RTmp || m.val < Tmp0 || m.val >= (uint)nt)
		return 0;
	mi = defs[m.val];
	if (!mi)
		return 0;
	cm = cls_mask(cmp_cls);
	if (mi->op == Oextub || mi->op == Oextuh) {
		mask = mi->op == Oextub ? 0xffULL : 0xffffULL;
		src = mi->arg[0];
		src_cls = Kw;
	} else if (mi->op == Oand && mi->cls == cmp_cls) {
		if (ref_cbits(fn, mi->arg[1], cm, &mask))
			src = mi->arg[0];
		else if (ref_cbits(fn, mi->arg[0], cm, &mask))
			src = mi->arg[1];
		else
			return 0;
		if (mask == 0 || mask == cm || (mask & (mask + 1ULL)) != 0)
			return 0;
		src_cls = cmp_cls;
	} else {
		return 0;
	}
	src = resolve_repl(src, repl, nt);
	if (rtype(src) != RTmp || src.val < Tmp0 || src.val >= (uint)nt)
		return 0;
	si = defs[src.val];
	if (!si || si->cls != src_cls)
		return 0;
	sm = cls_mask(src_cls);
	if (si->op == Oadd) {
		if (ref_cbits(fn, si->arg[1], sm, &d))
			x = si->arg[0];
		else if (ref_cbits(fn, si->arg[0], sm, &d))
			x = si->arg[1];
		else
			return 0;
		kind = 0; /* x + d */
	} else if (si->op == Osub) {
		if (ref_cbits(fn, si->arg[1], sm, &d)) {
			x = si->arg[0];
			kind = 1; /* x - d */
		} else if (ref_cbits(fn, si->arg[0], sm, &d)) {
			x = si->arg[1];
			kind = 2; /* d - x */
		} else {
			return 0;
		}
	} else {
		return 0;
	}
	x = resolve_repl(x, repl, nt);
	if (rtype(x) != RTmp || x.val < Tmp0 || x.val >= (uint)nt)
		return 0;
	if (KBASE(fn->tmp[x.val].cls) != 0
	|| (src_cls == Kl && fn->tmp[x.val].cls != Kl))
		return 0;
	get_kb(fn, x, src_cls, zero, one, &xz, &xo);
	if (((~xz) & (~mask) & sm) != 0)
		return 0;
	*x_out = x;
	*m_val_out = m.val;
	*mask_out = mask;
	*d_out = d;
	*kind_out = kind;
	*cls_out = src_cls;
	return 1;
}

static uint64_t
narrow_add_target(uint64_t k, uint64_t d, uint64_t mask, int kind)
{
	return (kind == 0 ? k - d : kind == 1 ? k + d : d - k) & mask;
}

static void
mark_need(Ref r, uint64_t mask, uint64_t *need, int nt)
{
	if (rtype(r) == RTmp && r.val >= Tmp0 && r.val < (uint)nt)
		need[r.val] |= mask;
}

/* Linear Known-Bits (Sub-pass 1, forward RPO) followed by Demanded-Bits
 * (Sub-pass 2, reverse RPO), then copy-replacement and reverse pure-int DCE.
 * Kept strictly sequential so the two passes cannot mutually eliminate
 * redundant masks. A comparison that the known bits decide is a constant, and
 * so is a jump: it returns 1 if instructions changed, and 2 if jumps did, which
 * leaves the dominators to be found again. */
int
bitopt(Fn *fn, int *has_ext32_out)
{
	uint64_t *zero, *one, *umax, *demand;
	unsigned char *visited;
	Ins **defs;
	Ref *repl;
	uint *usecnt;
	uint bi, n, k, w;
	int nt, iter, iter_changed, converged, changed, jumps, holds;
	Blk *b;
	Phi *p;
	Ins *i;

	int has_ext32 = 0, has_bit_cand = 0, has_surviving_bit = 0;
	int has_ext_and = 0, has_small_ext = 0, has_narrow_ext = 0, has_narrow_store = 0;
	if (has_ext32_out)
		*has_ext32_out = 0;
	nt = fn->ntmp;
	if (nt <= Tmp0 || fn->nblk == 0)
		return 0;

	/* Fast pre-scan: skip known bits without constant bitwise ops or
	 * narrow ext + narrow store. */
	for (bi = 0; bi < fn->nblk; bi++) {
		b = fn->rpo[bi];
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			int op = i->op;
			if (op == Oextuw || op == Oextsw) {
				if (rtype(i->to) == RTmp && i->to.val >= Tmp0
				&& rtype(i->arg[0]) == RTmp && i->arg[0].val >= Tmp0)
					has_ext32 = 1;
			} else if ((op == Oextub || op == Oextuh)
			&& rtype(i->to) == RTmp && i->to.val >= Tmp0) {
				has_narrow_ext = 1;
			} else if (op == Ostoreb || op == Ostoreh) {
				has_narrow_store = 1;
			} else if ((op == Oand || op == Oor || op == Oxor)
			&& KBASE(i->cls) == 0 && rtype(i->to) == RTmp && i->to.val >= Tmp0
			&& ((rtype(i->arg[1]) == RCon && fn->con[i->arg[1].val].type == CBits)
			 || (rtype(i->arg[0]) == RCon && fn->con[i->arg[0].val].type == CBits))) {
				has_bit_cand = 1;
			}
		}
	}
	if (!has_bit_cand && !(has_narrow_ext && has_narrow_store)) {
		if (has_ext32_out)
			*has_ext32_out = has_ext32;
		return 0;
	}

	changed = jumps = 0;
	zero = alloc(nt * sizeof zero[0]);
	one = alloc(nt * sizeof one[0]);
	umax = alloc(nt * sizeof umax[0]);
	defs = alloc(nt * sizeof defs[0]);
	repl = alloc(nt * sizeof repl[0]);
	visited = alloc(fn->nblk);
	memset(umax, 0xff, (size_t)nt * sizeof *umax);

	/* Sub-pass 1: forward RPO Known-Bits + unsigned upper bound [0, umax]. */
	for (bi = 0; bi < fn->nblk; bi++) {
		b = fn->rpo[bi];
		for (p = b->phi; p; p = p->link) {
			uint64_t m, pz, po, pu, az, ao, au;
			int all_vis;

			if (rtype(p->to) != RTmp || p->to.val < Tmp0
			|| KBASE(p->cls) != 0 || p->narg == 0)
				continue;
			m = cls_mask(p->cls);
			pz = m;
			po = m;
			pu = 0;
			all_vis = 1;
			for (n = 0; n < p->narg; n++) {
				if (!p->blk[n] || p->blk[n]->id >= fn->nblk
				|| !visited[p->blk[n]->id]) {
					all_vis = 0;
					break;
				}
				get_kb(fn, p->arg[n], p->cls, zero, one, &az, &ao);
				au = get_umax(fn, p->arg[n], p->cls, zero, umax);
				pz &= az;
				po &= ao;
				if (au > pu)
					pu = au;
			}
			if (all_vis) {
				uint64_t ub_from_z = (~pz) & m;
				if (ub_from_z < pu)
					pu = ub_from_z;
				pz |= (~lowbits_cover(pu)) & m;
				zero[p->to.val] = pz & m;
				one[p->to.val] = po & m;
				umax[p->to.val] = pu & m;
			}
		}

		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			uint64_t m, rz, ro, ru, az, ao, bz, bo, au, bu, cv;
			int cx, cc;

			if (rtype(i->to) != RTmp || i->to.val < Tmp0
			|| KBASE(i->cls) != 0)
				continue;
			defs[i->to.val] = i;
			k = i->cls;
			m = cls_mask((int)k);
			w = k == Kl ? 64u : 32u;
			rz = 0;
			ro = 0;
			ru = m;

			switch (i->op) {
			case Ocopy:
				get_kb(fn, i->arg[0], (int)k, zero, one, &rz, &ro);
				ru = get_umax(fn, i->arg[0], (int)k, zero, umax);
				break;
			case Oand: {
				Ref x;
				int has_c = 0;

				get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
				get_kb(fn, i->arg[1], (int)k, zero, one, &bz, &bo);
				au = get_umax(fn, i->arg[0], (int)k, zero, umax);
				bu = get_umax(fn, i->arg[1], (int)k, zero, umax);
				rz = (az | bz) & m;
				ro = (ao & bo) & m;
				ru = au < bu ? au : bu;
				if (ref_cbits(fn, i->arg[1], m, &cv)) {
					x = i->arg[0];
					has_c = 1;
				} else if (ref_cbits(fn, i->arg[0], m, &cv)) {
					x = i->arg[1];
					has_c = 1;
				}
				if (has_c) {
					uint64_t xz, xo;
					get_kb(fn, x, (int)k, zero, one, &xz, &xo);
					if (((~xz) & cv & m) == 0) {
						i->op = Ocopy;
						i->arg[0] = getcon(0, fn);
						i->arg[1] = R;
						rz = m;
						ro = 0;
						ru = 0;
						changed = 1;
					} else if (((~xz) & (~cv) & m) == 0
					&& can_copy_ref(fn, (int)k, x)) {
						i->op = Ocopy;
						i->arg[0] = x;
						i->arg[1] = R;
						repl[i->to.val] = x;
						rz = xz;
						ro = xo;
						ru = get_umax(fn, x, (int)k, zero, umax);
						changed = 1;
					} else {
						has_surviving_bit = 1;
						if (cv == 0xffULL || cv == 0xffffULL) {
							has_ext_and = 1;
							has_small_ext = 1;
						} else if (k == Kl && cv == 0xffffffffULL) {
							has_ext_and = 1;
						}
					}
				}
				break;
			}
			case Oor: {
				Ref x;
				int has_c = 0;

				get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
				get_kb(fn, i->arg[1], (int)k, zero, one, &bz, &bo);
				rz = (az & bz) & m;
				ro = (ao | bo) & m;
				ru = (~rz) & m;
				if (ref_cbits(fn, i->arg[1], m, &cv)) {
					x = i->arg[0];
					has_c = 1;
				} else if (ref_cbits(fn, i->arg[0], m, &cv)) {
					x = i->arg[1];
					has_c = 1;
				}
				if (has_c) {
					uint64_t xz, xo;
					get_kb(fn, x, (int)k, zero, one, &xz, &xo);
					if (cv == m) {
						i->op = Ocopy;
						i->arg[0] = getcon((int64_t)cv, fn);
						i->arg[1] = R;
						rz = 0;
						ro = m;
						ru = m;
						changed = 1;
					} else if ((xo & cv) == cv
					&& can_copy_ref(fn, (int)k, x)) {
						i->op = Ocopy;
						i->arg[0] = x;
						i->arg[1] = R;
						repl[i->to.val] = x;
						rz = xz;
						ro = xo;
						ru = get_umax(fn, x, (int)k, zero, umax);
						changed = 1;
					} else {
						has_surviving_bit = 1;
					}
				}
				break;
			}
			case Oxor: {
				Ref x;
				int has_c = 0;

				get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
				get_kb(fn, i->arg[1], (int)k, zero, one, &bz, &bo);
				rz = ((az & bz) | (ao & bo)) & m;
				ro = ((az & bo) | (ao & bz)) & m;
				ru = (~rz) & m;
				if (ref_cbits(fn, i->arg[1], m, &cv)) {
					x = i->arg[0];
					has_c = 1;
				} else if (ref_cbits(fn, i->arg[0], m, &cv)) {
					x = i->arg[1];
					has_c = 1;
				}
				if (has_c) {
					if (cv == 0 && can_copy_ref(fn, (int)k, x)) {
						i->op = Ocopy;
						i->arg[0] = x;
						i->arg[1] = R;
						repl[i->to.val] = x;
						ru = get_umax(fn, x, (int)k, zero, umax);
						changed = 1;
					} else {
						has_surviving_bit = 1;
					}
				}
				break;
			}
			case Oshl:
				if (ref_cbits(fn, i->arg[1], ~0ULL, &cv)) {
					uint s = (uint)(cv & (w - 1u));
					get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
					au = get_umax(fn, i->arg[0], (int)k, zero, umax);
					if (s == 0) {
						rz = az;
						ro = ao;
						ru = au;
					} else {
						uint64_t lo_z = (1ULL << s) - 1ULL;
						rz = ((az << s) | lo_z) & m;
						ro = (ao << s) & m;
						ru = (au >> (w - s)) == 0 ? ((au << s) & m) : m;
					}
				}
				break;
			case Oshr:
				if (ref_cbits(fn, i->arg[1], ~0ULL, &cv)) {
					uint s = (uint)(cv & (w - 1u));
					get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
					au = get_umax(fn, i->arg[0], (int)k, zero, umax);
					if (s == 0) {
						rz = az;
						ro = ao;
						ru = au;
					} else {
						uint64_t hi_z = m ^ (m >> s);
						rz = ((az >> s) | hi_z) & m;
						ro = (ao >> s) & m;
						ru = au >> s;
					}
				}
				break;
			case Osar:
				if (ref_cbits(fn, i->arg[1], ~0ULL, &cv)) {
					uint s = (uint)(cv & (w - 1u));
					get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
					if (s == 0) {
						rz = az;
						ro = ao;
					} else {
						uint64_t sbit = 1ULL << (w - 1u);
						uint64_t hi_fill = m ^ (m >> s);
						rz = (az >> s) & m;
						ro = (ao >> s) & m;
						if (az & sbit)
							rz |= hi_fill;
						else if (ao & sbit)
							ro |= hi_fill;
					}
				}
				break;
			case Oudiv:
				if (ref_cbits(fn, i->arg[1], m, &cv) && cv != 0) {
					au = get_umax(fn, i->arg[0], (int)k, zero, umax);
					ru = au / cv;
				}
				break;
			case Ourem:
				if (ref_cbits(fn, i->arg[1], m, &cv) && cv != 0) {
					uint64_t lim = cv - 1ULL;
					au = get_umax(fn, i->arg[0], (int)k, zero, umax);
					ru = au < lim ? au : lim;
				}
				break;
			case Oextub:
				get_kb(fn, i->arg[0], Kw, zero, one, &az, &ao);
				au = get_umax(fn, i->arg[0], Kw, zero, umax);
				rz = (az & 0xffULL) | (m & ~0xffULL);
				ro = ao & 0xffULL;
				ru = au < 0xffULL ? au : 0xffULL;
				break;
			case Oextuh:
				get_kb(fn, i->arg[0], Kw, zero, one, &az, &ao);
				au = get_umax(fn, i->arg[0], Kw, zero, umax);
				rz = (az & 0xffffULL) | (m & ~0xffffULL);
				ro = ao & 0xffffULL;
				ru = au < 0xffffULL ? au : 0xffffULL;
				break;
			case Oextuw:
				get_kb(fn, i->arg[0], Kw, zero, one, &az, &ao);
				au = get_umax(fn, i->arg[0], Kw, zero, umax);
				rz = (az & 0xffffffffULL) | (m & ~0xffffffffULL);
				ro = ao & 0xffffffffULL;
				ru = au < 0xffffffffULL ? au : 0xffffffffULL;
				break;
			case Oloadub:
				rz = m & ~0xffULL;
				ru = 0xffULL;
				break;
			case Oloaduh:
				rz = m & ~0xffffULL;
				ru = 0xffffULL;
				break;
			case Oloaduw:
				rz = m & ~0xffffffffULL;
				ru = 0xffffffffULL;
				break;
			case Oextsb:
				get_kb(fn, i->arg[0], Kw, zero, one, &az, &ao);
				rz = az & 0xffULL;
				ro = ao & 0xffULL;
				if (az & 0x80ULL)
					rz |= m & ~0xffULL;
				else if (ao & 0x80ULL)
					ro |= m & ~0xffULL;
				break;
			case Oextsh:
				get_kb(fn, i->arg[0], Kw, zero, one, &az, &ao);
				rz = az & 0xffffULL;
				ro = ao & 0xffffULL;
				if (az & 0x8000ULL)
					rz |= m & ~0xffffULL;
				else if (ao & 0x8000ULL)
					ro |= m & ~0xffffULL;
				break;
			case Oextsw:
				get_kb(fn, i->arg[0], Kw, zero, one, &az, &ao);
				rz = az & 0xffffffffULL;
				ro = ao & 0xffffffffULL;
				if (az & 0x80000000ULL) {
					rz |= m & ~0xffffffffULL;
					if (i->cls == Kl) {
						i->op = Oextuw;
						has_ext32 = changed = 1;
					}
				} else if (ao & 0x80000000ULL)
					ro |= m & ~0xffffffffULL;
				break;
			case Oadd: {
				uint64_t max_a, max_b;
				get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
				get_kb(fn, i->arg[1], (int)k, zero, one, &bz, &bo);
				au = get_umax(fn, i->arg[0], (int)k, zero, umax);
				bu = get_umax(fn, i->arg[1], (int)k, zero, umax);
				max_a = (~az) & m;
				max_b = (~bz) & m;
				ru = (au <= m - bu) ? (au + bu) : m;
				if ((max_a & max_b) == 0) {
					rz = (az & bz) & m;
					ro = (ao | bo) & m;
				} else {
					uint64_t u = max_a | max_b;
					if (u != 0)
						rz |= ((u & (~u + 1ULL)) - 1ULL) & m;
				}
				break;
			}
			case Omul: {
				uint64_t max_a, max_b;
				get_kb(fn, i->arg[0], (int)k, zero, one, &az, &ao);
				get_kb(fn, i->arg[1], (int)k, zero, one, &bz, &bo);
				au = get_umax(fn, i->arg[0], (int)k, zero, umax);
				bu = get_umax(fn, i->arg[1], (int)k, zero, umax);
				max_a = (~az) & m;
				max_b = (~bz) & m;
				ru = (au == 0 || bu == 0) ? 0
					: (au <= m / bu ? au * bu : m);
				if (max_a == 0 || max_b == 0) {
					rz = m;
					ro = 0;
				} else {
					uint tz = ctz64_nz(max_a) + ctz64_nz(max_b);
					if (tz >= w)
						rz = m;
					else if (tz > 0)
						rz |= ((1ULL << tz) - 1ULL) & m;
				}
				break;
			}
			default:
				if (!iscmp(i->op, &cx, &cc))
					break;
				rz = m & ~1ULL;
				ru = 1ULL;
				if (KBASE(cx) != 0)
					break;
				get_kb(fn, i->arg[0], cx, zero, one, &az, &ao);
				get_kb(fn, i->arg[1], cx, zero, one, &bz, &bo);
				au = get_umax(fn, i->arg[0], cx, zero, umax);
				bu = get_umax(fn, i->arg[1], cx, zero, umax);
				holds = cmpbits(cc, KWIDE(cx), az, ao, au, bz, bo, bu);
				if (holds < 0)
					break;
				i->op = Ocopy;
				i->arg[0] = getcon(holds, fn);
				i->arg[1] = R;
				ro = ru = holds;
				rz = m ^ ro;
				changed = 1;
				break;
			}

			rz &= m;
			ro &= m;
			ru &= m;
			{
				uint64_t ub_from_z = (~rz) & m;
				if (ub_from_z < ru)
					ru = ub_from_z;
				rz |= (~lowbits_cover(ru)) & m;
			}
			zero[i->to.val] = rz & m;
			one[i->to.val] = ro & m;
			umax[i->to.val] = ru;
		}
		if (b->jmp.type == Jjnz) {
			uint64_t rz, ro;

			get_kb(fn, b->jmp.arg, Kw, zero, one, &rz, &ro);
			if (ro != 0 || rz == 0xffffffffULL) {
				if (ro == 0)
					b->s1 = b->s2;
				b->s2 = 0;
				b->jmp.type = Jjmp;
				b->jmp.arg = R;
				jumps = 1;
			}
		}
		visited[bi] = 1;
	}


	/* Sub-pass 1b: collect eq/ne/jnz on a masked narrow add/sub of a
	 * zero-extended value once into a candidate list, compute need[] only if
	 * a candidate compares with 0, and rewrite in one pass over the list.
	 * Also enable Sub-pass 2 for extub/extuh only when stored narrowly or
	 * matched as a candidate. O(I + P + B). */
	if (has_surviving_bit || (has_narrow_ext && has_narrow_store)) {
		NarrowCand *cands = 0;
		uint ncands = 0, ci;
		int any_zero_cand = 0;

		for (bi = 0; bi < fn->nblk; bi++) {
			b = fn->rpo[bi];
			for (i = b->ins; i < &b->ins[b->nins]; i++) {
				int ck, scls, kind;
				uint m_val;
				uint64_t cm, kv, mask, d, target;
				Ref m, x;

				if (has_narrow_ext && !has_surviving_bit
				&& (i->op == Ostoreb || i->op == Ostoreh)) {
					Ref sv = resolve_repl(i->arg[0], repl, nt);
					if (rtype(sv) == RTmp && sv.val >= Tmp0 && sv.val < (uint)nt
					&& defs[sv.val]
					&& (defs[sv.val]->op == Oextub || defs[sv.val]->op == Oextuh))
						has_surviving_bit = 1;
					continue;
				}
				if (i->op != Oceqw && i->op != Ocnew
				&& i->op != Oceql && i->op != Ocnel)
					continue;
				ck = (i->op == Oceql || i->op == Ocnel) ? Kl : Kw;
				cm = cls_mask(ck);
				if (ref_cbits(fn, i->arg[1], cm, &kv))
					m = i->arg[0];
				else if (ref_cbits(fn, i->arg[0], cm, &kv))
					m = i->arg[1];
				else
					continue;
				if (!match_narrow_add(fn, defs, zero, one, repl, nt,
					m, ck, &x, &m_val, &mask, &d, &kind, &scls))
					continue;
				if ((kv & (~mask) & cm) != 0)
					continue;
				target = narrow_add_target(kv, d, mask, kind);
				if (!cands)
					cands = vnew(0, sizeof cands[0], PHeap);
				vgrow(&cands, ncands + 1);
				cands[ncands++] = (NarrowCand){
					.b = b, .i = i, .x = x, .m_val = m_val,
					.mask = mask, .target = target,
					.zero_cmp = (kv == 0 && target != 0),
					.narrow_kl = (scls == Kw && ck == Kl),
				};
				if (kv == 0 && target != 0)
					any_zero_cand = 1;
			}
			if (b->jmp.type == Jjnz) {
				Ref x;
				uint m_val;
				uint64_t mask, d, target;
				int kind, scls;
				if (match_narrow_add(fn, defs, zero, one, repl, nt,
					b->jmp.arg, Kw, &x, &m_val, &mask, &d, &kind, &scls)) {
					target = narrow_add_target(0, d, mask, kind);
					if (!cands)
						cands = vnew(0, sizeof cands[0], PHeap);
					vgrow(&cands, ncands + 1);
					cands[ncands++] = (NarrowCand){
						.b = b, .i = 0, .x = x, .m_val = m_val,
						.mask = mask, .target = target,
						.zero_cmp = (target != 0),
					};
					if (target != 0)
						any_zero_cand = 1;
				}
			}
		}

		if (ncands > 0) {
			uint64_t *need = 0;

			if (any_zero_cand) {
				need = alloc(nt * sizeof need[0]);
				ci = 0;
				for (bi = 0; bi < fn->nblk; bi++) {
					b = fn->rpo[bi];
					for (p = b->phi; p; p = p->link)
						for (n = 0; n < p->narg; n++)
							mark_need(resolve_repl(p->arg[n], repl, nt), ~0ULL, need, nt);
					for (i = b->ins; i < &b->ins[b->nins]; i++) {
						uint64_t cv;
						if (ci < ncands && cands[ci].i == i) {
							ci++;
							continue;
						}
						if (i->op == Onop)
							continue;
						if (i->op == Ostoreb || i->op == Ostoreh) {
							mark_need(resolve_repl(i->arg[0], repl, nt),
								i->op == Ostoreb ? 0xffULL : 0xffffULL, need, nt);
							mark_need(resolve_repl(i->arg[1], repl, nt), ~0ULL, need, nt);
						} else if (i->op == Oextub || i->op == Oextuh) {
							mark_need(resolve_repl(i->arg[0], repl, nt),
								i->op == Oextub ? 0xffULL : 0xffffULL, need, nt);
						} else if (i->op == Oand && KBASE(i->cls) == 0
						&& ref_cbits(fn, i->arg[1], cls_mask(i->cls), &cv)) {
							mark_need(resolve_repl(i->arg[0], repl, nt), cv, need, nt);
						} else if (i->op == Oand && KBASE(i->cls) == 0
						&& ref_cbits(fn, i->arg[0], cls_mask(i->cls), &cv)) {
							mark_need(resolve_repl(i->arg[1], repl, nt), cv, need, nt);
						} else {
							mark_need(resolve_repl(i->arg[0], repl, nt), ~0ULL, need, nt);
							mark_need(resolve_repl(i->arg[1], repl, nt), ~0ULL, need, nt);
						}
					}
					if (ci < ncands && cands[ci].b == b && !cands[ci].i) {
						ci++;
					} else {
						mark_need(resolve_repl(b->jmp.arg, repl, nt), ~0ULL, need, nt);
					}
				}
			}

			for (ci = 0; ci < ncands; ci++) {
				NarrowCand *c = &cands[ci];
				if (c->zero_cmp && (need[c->m_val] & ~c->mask) != 0)
					continue;
				if (c->i) {
					if (c->narrow_kl)
						c->i->op = (c->i->op == Oceql) ? Oceqw : Ocnew;
					c->i->arg[0] = c->x;
					c->i->arg[1] = getcon((int64_t)c->target, fn);
				} else if (c->target == 0) {
					c->b->jmp.arg = c->x;
				} else {
					Ref cr = newtmp("bit", Kw, fn);
					Ins ci_ins = {.op = Ocnew, .cls = Kw, .to = cr,
						.arg = {c->x, getcon((int64_t)c->target, fn)}};
					addins(&c->b->ins, &c->b->nins, &ci_ins);
					c->b->jmp.arg = cr;
				}
				changed = 1;
				has_surviving_bit = 1;
			}
			vfree(cands);
		}
	}

	/* Sub-pass 2: reverse-RPO Demanded-Bits fixpoint analysis and rewrite. */
	if (fn->ntmp > nt) {
		Ref *nrepl = alloc(fn->ntmp * sizeof nrepl[0]);
		memcpy(nrepl, repl, (size_t)nt * sizeof repl[0]);
		repl = nrepl;
		nt = fn->ntmp;
		demand = alloc(nt * sizeof demand[0]);
	} else {
		demand = zero;
	}
	converged = 0;
	if (has_surviving_bit) {
	memset(demand, 0, (size_t)nt * sizeof *demand);
	for (iter = 0; iter < 8; iter++) {
		iter_changed = 0;
		for (bi = fn->nblk; bi > 0; bi--) {
			b = fn->rpo[bi - 1];
			add_demand(fn, b->jmp.arg, ~0ULL, demand, &iter_changed);
			for (n = b->nins; n > 0; n--) {
				uint64_t m, d, cv;
				i = &b->ins[n - 1];
				if (i->op == Onop)
					continue;
				if (rtype(i->to) != RTmp || i->to.val < Tmp0
				|| KBASE(i->cls) != 0) {
					switch (i->op) {
					case Ostoreb:
						add_demand(fn, i->arg[0], 0xffULL, demand, &iter_changed);
						add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
						break;
					case Ostoreh:
						add_demand(fn, i->arg[0], 0xffffULL, demand, &iter_changed);
						add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
						break;
					case Ostorew:
						add_demand(fn, i->arg[0], 0xffffffffULL, demand, &iter_changed);
						add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
						break;
					default:
						add_demand(fn, i->arg[0], ~0ULL, demand, &iter_changed);
						add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
						break;
					}
					continue;
				}
				k = i->cls;
				m = cls_mask((int)k);
				w = k == Kl ? 64u : 32u;
				d = demand[i->to.val] & m;

				switch (i->op) {
				case Ocopy:
					if (can_copy_ref(fn, (int)k, i->arg[0]))
						add_demand(fn, i->arg[0], d, demand, &iter_changed);
					else
						add_demand(fn, i->arg[0], ~0ULL, demand, &iter_changed);
					break;
				case Oand:
					if (ref_cbits(fn, i->arg[1], m, &cv))
						add_demand(fn, i->arg[0], d & cv, demand, &iter_changed);
					else if (ref_cbits(fn, i->arg[0], m, &cv))
						add_demand(fn, i->arg[1], d & cv, demand, &iter_changed);
					else {
						add_demand(fn, i->arg[0], d, demand, &iter_changed);
						add_demand(fn, i->arg[1], d, demand, &iter_changed);
					}
					break;
				case Oor:
					if (ref_cbits(fn, i->arg[1], m, &cv))
						add_demand(fn, i->arg[0], d & ~cv, demand, &iter_changed);
					else if (ref_cbits(fn, i->arg[0], m, &cv))
						add_demand(fn, i->arg[1], d & ~cv, demand, &iter_changed);
					else {
						add_demand(fn, i->arg[0], d, demand, &iter_changed);
						add_demand(fn, i->arg[1], d, demand, &iter_changed);
					}
					break;
				case Oxor:
					add_demand(fn, i->arg[0], d, demand, &iter_changed);
					add_demand(fn, i->arg[1], d, demand, &iter_changed);
					break;
				case Oadd:
				case Osub:
				case Omul: {
					uint64_t low = lowbits_cover(d) & m;
					add_demand(fn, i->arg[0], low, demand, &iter_changed);
					add_demand(fn, i->arg[1], low, demand, &iter_changed);
					break;
				}
				case Oneg: {
					uint64_t low = lowbits_cover(d) & m;
					add_demand(fn, i->arg[0], low, demand, &iter_changed);
					break;
				}
				case Oshl:
					if (ref_cbits(fn, i->arg[1], ~0ULL, &cv)) {
						uint s = (uint)(cv & (w - 1u));
						add_demand(fn, i->arg[0], d >> s, demand, &iter_changed);
					} else {
						add_demand(fn, i->arg[0], ~0ULL, demand, &iter_changed);
						add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
					}
					break;
				case Oshr:
					if (ref_cbits(fn, i->arg[1], ~0ULL, &cv)) {
						uint s = (uint)(cv & (w - 1u));
						add_demand(fn, i->arg[0], (d << s) & m, demand, &iter_changed);
					} else {
						add_demand(fn, i->arg[0], ~0ULL, demand, &iter_changed);
						add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
					}
					break;
				case Oextub:
					add_demand(fn, i->arg[0], d & 0xffULL, demand, &iter_changed);
					break;
				case Oextuh:
					add_demand(fn, i->arg[0], d & 0xffffULL, demand, &iter_changed);
					break;
				case Oextuw:
					add_demand(fn, i->arg[0], d & 0xffffffffULL, demand, &iter_changed);
					break;
				case Oextsb: {
					uint64_t req = (d & 0xffULL) | ((d & ~0xffULL) ? 0x80ULL : 0ULL);
					add_demand(fn, i->arg[0], req, demand, &iter_changed);
					break;
				}
				case Oextsh: {
					uint64_t req = (d & 0xffffULL) | ((d & ~0xffffULL) ? 0x8000ULL : 0ULL);
					add_demand(fn, i->arg[0], req, demand, &iter_changed);
					break;
				}
				case Oextsw: {
					uint64_t req = (d & 0xffffffffULL) | ((d & ~0xffffffffULL) ? 0x80000000ULL : 0ULL);
					add_demand(fn, i->arg[0], req, demand, &iter_changed);
					break;
				}
				default:
					add_demand(fn, i->arg[0], ~0ULL, demand, &iter_changed);
					add_demand(fn, i->arg[1], ~0ULL, demand, &iter_changed);
					break;
				}
			}
			for (p = b->phi; p; p = p->link) {
				uint64_t pd;
				if (rtype(p->to) == RTmp && p->to.val >= Tmp0
				&& KBASE(p->cls) == 0)
					pd = demand[p->to.val] & cls_mask(p->cls);
				else
					pd = ~0ULL;
				for (n = 0; n < p->narg; n++)
					add_demand(fn, p->arg[n], pd, demand, &iter_changed);
			}
		}
		if (!iter_changed) {
			converged = 1;
			break;
		}
	}

	if (converged) {
		for (bi = 0; bi < fn->nblk; bi++) {
			b = fn->rpo[bi];
			for (i = b->ins; i < &b->ins[b->nins]; i++) {
				uint64_t m, d, cv;
				Ref x;

				if (rtype(i->to) != RTmp || i->to.val < Tmp0
				|| KBASE(i->cls) != 0)
					continue;
				if (i->op == Oextub || i->op == Oextuh) {
					m = cls_mask(i->cls);
					cv = i->op == Oextub ? 0xffULL : 0xffffULL;
					x = i->arg[0];
					if (can_copy_ref(fn, i->cls, x)
					&& ((demand[i->to.val] & m) & (~cv) & m) == 0) {
						i->op = Ocopy;
						i->arg[0] = x;
						i->arg[1] = R;
						repl[i->to.val] = x;
						changed = 1;
					}
					continue;
				}
				if (i->op != Oand && i->op != Oor && i->op != Oxor)
					continue;
				m = cls_mask(i->cls);
				if (ref_cbits(fn, i->arg[1], m, &cv))
					x = i->arg[0];
				else if (ref_cbits(fn, i->arg[0], m, &cv))
					x = i->arg[1];
				else
					continue;
				if (!can_copy_ref(fn, i->cls, x))
					continue;
				d = demand[i->to.val] & m;
				if (i->op == Oand) {
					if ((d & (~cv) & m) == 0) {
						i->op = Ocopy;
						i->arg[0] = x;
						i->arg[1] = R;
						repl[i->to.val] = x;
						changed = 1;
					}
				} else {
					/* Oor / Oxor: bits modified by cv are not demanded. */
					if ((d & cv & m) == 0) {
						i->op = Ocopy;
						i->arg[0] = x;
						i->arg[1] = R;
						repl[i->to.val] = x;
						changed = 1;
					}
				}
			}
		}
	}

	}

	if (changed) {
		/* Substitute rewritten RTmp copies (repl[] never holds RCon);
		 * reverse-DCE below drops every Ocopy whose uses were replaced. */
		for (bi = 0; bi < fn->nblk; bi++) {
			b = fn->rpo[bi];
			for (p = b->phi; p; p = p->link)
				for (n = 0; n < p->narg; n++)
					p->arg[n] = resolve_repl(p->arg[n], repl, nt);
			for (i = b->ins; i < &b->ins[b->nins]; i++) {
				if (i->op == Onop)
					continue;
				i->arg[0] = resolve_repl(i->arg[0], repl, nt);
				i->arg[1] = resolve_repl(i->arg[1], repl, nt);
			}
			if (!req(b->jmp.arg, R))
				b->jmp.arg = resolve_repl(b->jmp.arg, repl, nt);
		}

		/* One-pass reverse DCE of zero-use pure integer ops. */
		usecnt = alloc(nt * sizeof *usecnt);
		for (bi = 0; bi < fn->nblk; bi++) {
			b = fn->rpo[bi];
			for (p = b->phi; p; p = p->link)
				for (n = 0; n < p->narg; n++)
					count_ref_use(p->arg[n], usecnt, nt);
			for (i = b->ins; i < &b->ins[b->nins]; i++) {
				if (i->op == Onop)
					continue;
				count_ref_use(i->arg[0], usecnt, nt);
				count_ref_use(i->arg[1], usecnt, nt);
			}
			count_ref_use(b->jmp.arg, usecnt, nt);
		}
		for (bi = fn->nblk; bi > 0; bi--) {
			b = fn->rpo[bi - 1];
			for (n = b->nins; n > 0; n--) {
				i = &b->ins[n - 1];
				if (i->op == Onop)
					continue;
				if (KBASE(i->cls) == 0 && bitopt_is_pure_int(i->op)
				&& rtype(i->to) == RTmp && i->to.val >= Tmp0
				&& i->to.val < (uint)nt && usecnt[i->to.val] == 0) {
					dec_ref_use(i->arg[0], usecnt, nt);
					dec_ref_use(i->arg[1], usecnt, nt);
					*i = (Ins){.op = Onop};
				}
			}
		}
	}


	/* Normalize surviving Oand x, 0xff/0xffff/0xffffffff to Oextub/Oextuh/Oextuw.
	 * Preserve Oand with 0xff/0xffff when its sole use is a zero-test (jnz, sel0,
	 * or ceq/cne against 0) so backends can fuse it directly into test/tst. */
	if (has_ext_and) {

		uint *ztest_use = 0;
		usecnt = 0;
		if (has_small_ext) {
			usecnt = alloc(nt * sizeof *usecnt);
			ztest_use = alloc(nt * sizeof *ztest_use);
			for (bi = 0; bi < fn->nblk; bi++) {
				b = fn->rpo[bi];
				for (p = b->phi; p; p = p->link)
					for (n = 0; n < p->narg; n++)
						count_ref_use(p->arg[n], usecnt, nt);
				for (i = b->ins; i < &b->ins[b->nins]; i++) {
					if (i->op == Onop)
						continue;
					count_ref_use(i->arg[0], usecnt, nt);
					count_ref_use(i->arg[1], usecnt, nt);
					if (i->op == Osel0
					&& rtype(i->arg[0]) == RTmp
					&& i->arg[0].val >= Tmp0
					&& i->arg[0].val < (uint)nt
					&& fn->tmp[i->arg[0].val].cls == Kw) {
						ztest_use[i->arg[0].val]++;
					} else if (i->op == Oceqw || i->op == Ocnew
					|| i->op == Oceql || i->op == Ocnel) {
						int ck = (i->op == Oceql || i->op == Ocnel) ? Kl : Kw;
						uint64_t cm = cls_mask(ck), z;
						Ref tested = R;
						if (ref_cbits(fn, i->arg[1], cm, &z) && z == 0)
							tested = i->arg[0];
						else if (ref_cbits(fn, i->arg[0], cm, &z) && z == 0)
							tested = i->arg[1];
						if (rtype(tested) == RTmp && tested.val >= Tmp0
						&& tested.val < (uint)nt
						&& fn->tmp[tested.val].cls == ck)
							ztest_use[tested.val]++;
					}
				}
				count_ref_use(b->jmp.arg, usecnt, nt);
				if (b->jmp.type == Jjnz
				&& rtype(b->jmp.arg) == RTmp
				&& b->jmp.arg.val >= Tmp0
				&& b->jmp.arg.val < (uint)nt
				&& fn->tmp[b->jmp.arg.val].cls == Kw)
					ztest_use[b->jmp.arg.val]++;
			}
		}

		for (bi = 0; bi < fn->nblk; bi++) {
			b = fn->rpo[bi];
			for (i = b->ins; i < &b->ins[b->nins]; i++) {
				uint64_t m, cv;
				Ref x;
				int new_op = 0;

				if (i->op != Oand || KBASE(i->cls) != 0
				|| rtype(i->to) != RTmp || i->to.val < Tmp0)
					continue;
				k = i->cls;
				m = cls_mask((int)k);
				if (ref_cbits(fn, i->arg[1], m, &cv))
					x = i->arg[0];
				else if (ref_cbits(fn, i->arg[0], m, &cv))
					x = i->arg[1];
				else
					continue;
				if (!can_copy_ref(fn, (int)k, x))
					continue;
				if (cv == 0xffULL)
					new_op = Oextub;
				else if (cv == 0xffffULL)
					new_op = Oextuh;
				else if (k == Kl && cv == 0xffffffffULL)
					new_op = Oextuw;
				else
					continue;
				if (new_op != Oextuw && usecnt
				&& usecnt[i->to.val] == 1 && ztest_use[i->to.val] == 1)
					continue;
				i->op = new_op;
				i->arg[0] = x;
				i->arg[1] = R;
				if (new_op == Oextuw && rtype(x) == RTmp && x.val >= Tmp0)
					has_ext32 = 1;
				changed = 1;
			}
		}

	}

	if (has_ext32_out)
		*has_ext32_out = has_ext32;
	if (jumps)
		fillcfg(fn);
	return changed | jumps << 1;
}
