#include "all.h"

/* Vector operations.
 *
 * amd64_legal() rewrites the ones of ops.h that are not one SSE
 * instruction into ones that are, before GVN and GCM, so that what
 * the parts share is computed once and leaves loops, as LLVM's
 * vector legalization and Cranelift's x64 lowering rules do.
 * amd64_emitvec() prints what is left, by the table of vec.h.
 *
 * It takes SSE4.2, and is linear in the instructions.
 */

const Amd64Vec amd64_vec[NOp] = {
#define ROW(op, n, form, pfx, map, opc, opc2, ext, imm) \
	[O##op] = {n, form, pfx, map, opc, opc2, ext, imm},
	#include "vec.h"
};

typedef struct Lg Lg;

struct Lg {
	Fn *fn;
	Ins *ins; /* the new block */
	uint nins;
	uchar *mask; /* log2 of the width of lanes that are 0 or ~0, or 0,
	              * and HALF if the high half of each 64 bits is 0 */
	uint nmask;
};

enum { HALF = 0x80 };

static Ref
op(Lg *l, int o, int k, Ref a, Ref b, uint imm)
{
	Ins i;

	i = (Ins){
		.op = o, .cls = k, .imm = imm,
		.to = newtmp("vec", k, l->fn), .arg = {a, b}
	};
	addins(&l->ins, &l->nins, &i);
	return i.to;
}

#define V2(o, a, b) op(l, o, Kv, a, b, 0)
#define V1(o, a) op(l, o, Kv, a, R, 0)
#define VI(o, a, imm) op(l, o, Kv, a, R, imm)

static Con *
vcon(Lg *l, Ref r)
{
	Con *c;

	if (rtype(r) != RCon)
		return 0;
	c = &l->fn->con[r.val];
	return c->type == CVec ? c : 0;
}

/* w is the log2 of the lanes' width */
static uint64_t
splatbits(int w, uint64_t v)
{
	int n;

	if (w < 6)
		v &= BIT(1<<w) - 1;
	for (n=1<<w; n<64; n*=2)
		v |= v << n;
	return v;
}

static Ref
splat(Lg *l, int w, uint64_t v)
{
	v = splatbits(w, v);
	return getvec(v, v, l->fn);
}

#define ZERO splat(l, 6, 0)
#define ONES splat(l, 6, -1)

/* c with d added to each lane, or R if a lane is lim and would wrap */
static Ref
stepcon(Lg *l, int w, Con *c, int d, uint64_t lim)
{
	uint64_t v[2], m, x;
	int n, s;

	v[0] = c->bits.i;
	v[1] = c->hi;
	m = w == 6 ? ~0ull : BIT(1<<w) - 1;
	for (n=0; n<2; n++)
		for (s=0; s<64; s+=1<<w) {
			x = (v[n] >> s) & m;
			if (x == (lim & m))
				return R;
			v[n] = (v[n] & ~(m<<s)) | (((x+d) & m) << s);
		}
	return getvec(v[0], v[1], l->fn);
}

static int
maskwidth(Lg *l, Ref r)
{
	Con *c;

	if ((c = vcon(l, r)))
		return (c->bits.i == 0 || c->bits.i == -1)
			&& (c->hi == 0 || c->hi == -1) ? 6 : 0;
	if (rtype(r) == RTmp && r.val < l->nmask)
		return l->mask[r.val] & ~HALF;
	return 0;
}

static int
ishalf(Lg *l, Ref r)
{
	Con *c;

	if ((c = vcon(l, r)))
		return !((uint64_t)c->bits.i >> 32 | (uint64_t)c->hi >> 32);
	return rtype(r) == RTmp && r.val < l->nmask
		&& l->mask[r.val] & HALF;
}

static Ref
geu(Lg *l, int w, Ref a, Ref b)
{
	return V2(Oveq8+w-3, a, V2(Ovmaxu8+w-3, a, b));
}

static void
compare(Lg *l, int o, Ref a, Ref b)
{
	Con *ca, *cb;
	Ref r;
	int w, sgn;
	uint64_t top;

	ca = vcon(l, a);
	cb = vcon(l, b);
	if (INRANGE(o, Ovgtu8, Ovgtu32)) {
		w = 3 + o-Ovgtu8;
		if (cb && !req(r = stepcon(l, w, cb, 1, -1), R))
			geu(l, w, a, r);
		else if (ca && !req(r = stepcon(l, w, ca, -1, 0), R))
			geu(l, w, r, b);
		else
			V2(Ovxor, geu(l, w, b, a), ONES);
	} else if (INRANGE(o, Ovgeu8, Ovgeu32))
		geu(l, 3 + o-Ovgeu8, a, b);
	else {
		assert(INRANGE(o, Ovges8, Ovges64));
		w = 3 + o-Ovges8;
		sgn = (1<<w) - 1;
		top = BIT(sgn);
		if (cb && !req(r = stepcon(l, w, cb, -1, top), R))
			V2(Ovgts8+w-3, a, r);
		else if (ca && !req(r = stepcon(l, w, ca, 1, top-1), R))
			V2(Ovgts8+w-3, r, b);
		else if (w < 6)
			V2(Oveq8+w-3, a, V2(Ovmaxs8+w-3, a, b));
		else
			V2(Ovxor, V2(Ovgts64, b, a), ONES);
	}
}

static void
shift(Lg *l, int o, Ref x, Ref cnt)
{
	Ref c, m, t;
	int64_t v;
	int w, n, op16;

	w = o >= Ovshr8 ? 3 + o-Ovshr8 : o >= Ovsar8 ? 3 + o-Ovsar8 : 3 + o-Ovshl8;
	n = -1;
	if (isconbits(l->fn, cnt, &v)) {
		n = v & ((1<<w) - 1);
		if (n == 0) {
			op(l, Ocopy, Kv, x, R, 0);
			return;
		}
		c = getcon(n, l->fn);
	} else {
		c = op(l, Oand, Kw, cnt, getcon((1<<w) - 1, l->fn), 0);
		c = V1(Oxmovd, c);
	}
	if (o == Ovsar64) {
		if (n == 63) {
			VI(Oxpshufd, V2(Ovsar32, x, getcon(31, l->fn)), 0xF5);
			return;
		}
		/* the sign's bit, where the shift puts it, is
		 * taken from what is not negative */
		if (n >= 0)
			m = splat(l, 6, BIT(63-n));
		else
			m = V2(Ovshr64, splat(l, 6, BIT(63)), c);
		V2(Ovsub64, V2(Ovxor, V2(Ovshr64, x, c), m), m);
		return;
	}
	if (w > 3) {
		V2(o, x, c);
		return;
	}
	/* bytes, by words and a mask */
	if (o == Ovsar8 && n == 7) {
		V2(Ovgts8, ZERO, x);
		return;
	}
	op16 = o == Ovshl8 ? Ovshl16 : Ovshr16;
	if (n >= 0)
		m = splat(l, 3, o == Ovshl8 ? 0xFF<<n : 0xFF>>n);
	else
		m = V2(Oxpshufb, V2(op16, ONES, c), splat(l, 3, o != Ovshl8));
	t = V2(Ovand, V2(op16, x, c), m);
	if (o == Ovsar8) {
		if (n >= 0)
			m = splat(l, 3, 0x80>>n);
		else
			m = V2(Ovshr16, splat(l, 4, 0x80), c),
			m = V2(Ovor, m, V2(Ovshl16, m, getcon(8, l->fn)));
		V2(Ovsub8, V2(Ovxor, t, m), m);
	}
}

static Ref
bytes(Lg *l, uchar b[16])
{
	uint64_t v[2];
	int n;

	v[0] = v[1] = 0;
	for (n=0; n<16; n++)
		v[n/8] |= (uint64_t)b[n] << n%8*8;
	return getvec(v[0], v[1], l->fn);
}

/* whether m moves whole lanes of n bytes; their numbers go to s */
static int
lanes(uchar *m, int n, int *s)
{
	int i, j;

	for (i=0; i<16; i+=n) {
		if (m[i] % n)
			return 0;
		for (j=1; j<n; j++)
			if (m[i+j] != m[i] + j)
				return 0;
		s[i/n] = m[i] / n;
	}
	return 1;
}

static int
ordered(int *s)
{
	return s[0] | s[1]<<2 | s[2]<<4 | s[3]<<6;
}

static int
shuf1(Lg *l, Ref a, uchar *m)
{
	int s[16], i, d;

	if (lanes(m, 4, s)) {
		if (ordered(s) == 0xE4)
			op(l, Ocopy, Kv, a, R, 0);
		else
			VI(Oxpshufd, a, ordered(s));
		return 1;
	}
	if (lanes(m, 2, s)) {
		for (i=0; i<4 && s[i]<4; i++)
			;
		if (i == 4 && s[4]==4 && s[5]==5 && s[6]==6 && s[7]==7) {
			VI(Oxpshuflw, a, ordered(s));
			return 1;
		}
		for (i=4; i<8 && s[i]>=4; i++)
			;
		if (i == 8 && s[0]==0 && s[1]==1 && s[2]==2 && s[3]==3) {
			for (i=4; i<8; i++)
				s[i] -= 4;
			VI(Oxpshufhw, a, ordered(&s[4]));
			return 1;
		}
	}
	d = m[0];
	for (i=0; i<16 && m[i] == (d+i) % 16; i++)
		;
	if (i == 16) {
		op(l, Oxpalignr, Kv, a, a, d);
		return 1;
	}
	return 0;
}

/* two different operands */
static int
shuf2(Lg *l, Ref a, Ref b, uchar *m)
{
	static const struct {
		short lo, hi;
	} unpck[] = {
		{Oxpunpcklbw, Oxpunpckhbw}, {Oxpunpcklwd, Oxpunpckhwd},
		{Oxpunpckldq, Oxpunpckhdq}, {Oxpunpcklqdq, Oxpunpckhqdq},
	};
	Con *cb;
	int s[16], i, n, d, x;

	for (n=0; n<4; n++) {
		if (!lanes(m, 1<<n, s))
			break;
		for (d=0; d<2; d++) {
			x = d ? 8>>n : 0;
			for (i=0; i<16>>n; i++)
				if (s[i] != x + i/2 + (i%2 ? 16>>n : 0))
					break;
			if (i == 16>>n) {
				V2(d ? unpck[n].hi : unpck[n].lo, a, b);
				return 1;
			}
		}
	}
	/* bytes of b:a from the d-th on */
	d = m[0];
	for (i=0; i<16 && m[i] == d+i; i++)
		;
	cb = vcon(l, b);
	x = cb && cb->bits.i == 0 && cb->hi == 0;
	if (i == 16 && d > 0 && d < 16) {
		if (x)
			VI(Oxpsrldq, a, d);
		else
			op(l, Oxpalignr, Kv, b, a, d);
		return 1;
	}
	if (x) {
		/* zeros below a */
		for (d=0; d<16 && m[d] >= 16; d++)
			;
		for (i=d; i<16 && m[i] == i-d; i++)
			;
		if (i == 16 && d < 16) {
			VI(Oxpslldq, a, d);
			return 1;
		}
		return 0;
	}
	if (lanes(m, 2, s)) {
		x = 0;
		for (i=0; i<8 && s[i]%8 == i; i++)
			x |= s[i]/8 << i;
		if (i == 8) {
			op(l, Oxpblendw, Kv, a, b, x);
			return 1;
		}
	}
	if (lanes(m, 4, s))
	if (s[0] < 4 && s[1] < 4 && s[2] >= 4 && s[3] >= 4) {
		s[2] -= 4;
		s[3] -= 4;
		op(l, Oxshufps, Kv, a, b, ordered(s));
		return 1;
	}
	return 0;
}

static void
shuffle(Lg *l, Ref a, Ref b, uchar *m0)
{
	Con *c;
	Ref r[2], t;
	uchar m[16], n[16];
	int i, k, any[2], zero[2];

	memcpy(m, m0, 16);
	any[0] = any[1] = 0;
	for (i=0; i<16; i++) {
		if (req(a, b))
			m[i] &= 15;
		any[m[i]/16] = 1;
	}
	if (!any[0]) {
		a = b;
		for (i=0; i<16; i++)
			m[i] -= 16;
	}
	if (any[0] != any[1]) {
		if (!shuf1(l, a, m))
			V2(Oxpshufb, a, bytes(l, m));
		return;
	}
	for (k=0; k<2; k++) {
		if (shuf2(l, a, b, m))
			return;
		t = a, a = b, b = t;
		for (i=0; i<16; i++)
			m[i] ^= 16;
	}
	r[0] = a;
	r[1] = b;
	for (k=0; k<2; k++) {
		c = vcon(l, r[k]);
		zero[k] = c && c->bits.i == 0 && c->hi == 0;
		if (zero[k])
			continue;
		for (i=0; i<16; i++)
			n[i] = m[i]/16 == k ? m[i]%16 : 0x80;
		r[k] = V2(Oxpshufb, r[k], bytes(l, n));
	}
	if (!zero[0] && !zero[1])
		V2(Ovor, r[0], r[1]);
}

/* the lesser or greater of floats of class k, as IEEE 754-2019's
 * minimum and maximum: both orders differ only for zeros, which an
 * or (and) merges, and for NaNs, where the quiet one is put */
static void
minmax(Lg *l, int k, int w, int max, Ref a, Ref b)
{
	Ref r, u;
	int o;

	o = max ? Oxmaxps : Oxminps;
	r = op(l, o + w-5, k, a, b, 0);
	r = op(l, max ? Ovand : Ovor, k, r, op(l, o + w-5, k, b, a, 0), 0);
	u = op(l, Oxcmpunordps + w-5, k, a, b, 0);
	r = op(l, Ovor, k, r, u, 0);
	u = op(l, Ovshr32 + w-5, k, u, getcon(w == 5 ? 10 : 13, l->fn), 0);
	op(l, Oxpandn, k, u, r, 0);
}

/* a scalar constant as the low lane of a vector, 0 above it */
static Ref
fcon(Lg *l, int k, Ref r)
{
	int64_t v;

	if (isconbits(l->fn, r, &v))
		return getvec(k == Ks ? v & 0xffffffff : v, 0, l->fn);
	return r;
}

static int
legal(Lg *l, Ins *i)
{
	Ref a, b, r, t;
	Con *c;
	uchar m[16];
	int64_t v, v1;
	int k, w, n, o;

	a = i->arg[0];
	b = i->arg[1];
	o = i->op;
	k = i->cls;
	switch (o) {
	default:
		if (INRANGE(o, Ovgtu8, Ovgeu32) || INRANGE(o, Ovges8, Ovges64)) {
			compare(l, o, a, b);
			break;
		}
		if (INRANGE(o, Ovshl8, Ovshr64)) {
			shift(l, o, a, b);
			break;
		}
		return 0;
	case Oatsub8: case Oatsub16: case Oatsub32: case Oatsub64:
		op(l, o - Oatsub8 + Oatadd8, k, op(l, Oneg, k, a, R, 0), b, 0);
		break;
	case Ouwtof:
		/* the extension often is no instruction */
		op(l, Osltof, k, op(l, Oextuw, Kl, a, R, 0), R, 0);
		break;
	case Ofabs:
		w = k == Ks ? 5 : 6;
		op(l, Ovand, k, fcon(l, k, a), splat(l, w, BIT((1<<w)-1) - 1), 0);
		break;
	case Ofcopysign:
		w = k == Ks ? 5 : 6;
		r = splat(l, w, BIT((1<<w)-1));
		t = op(l, Oxpandn, k, r, fcon(l, k, a), 0);
		op(l, Ovor, k, t, op(l, Ovand, k, fcon(l, k, b), r, 0), 0);
		break;
	case Ofmin:
	case Ofmax:
		minmax(l, k, k == Ks ? 5 : 6, o == Ofmax,
			fcon(l, k, a), fcon(l, k, b));
		break;
	case Ovfmin32: case Ovfmin64:
		minmax(l, Kv, 5 + o-Ovfmin32, 0, a, b);
		break;
	case Ovfmax32: case Ovfmax64:
		minmax(l, Kv, 5 + o-Ovfmax32, 1, a, b);
		break;
	case Ovfpmin32: case Ovfpmin64:
		V2(Oxminps + o-Ovfpmin32, b, a);
		break;
	case Ovfpmax32: case Ovfpmax64:
		V2(Oxmaxps + o-Ovfpmax32, b, a);
		break;
	case Ovfabs32: case Ovfabs64:
		w = 5 + o-Ovfabs32;
		V2(Ovand, a, splat(l, w, BIT((1<<w)-1) - 1));
		break;
	case Ovfneg32: case Ovfneg64:
		w = 5 + o-Ovfneg32;
		V2(Ovxor, a, splat(l, w, BIT((1<<w)-1)));
		break;
	case Ovandn:
		if ((c = vcon(l, b)))
			V2(Ovand, a, getvec(~c->bits.i, ~c->hi, l->fn));
		else
			V2(Oxpandn, b, a);
		break;
	case Ovmul64:
		/* the low halves' product, and the other two shifted,
		 * but for one of a half that is 0, as in LLVM's LowerMUL */
		r = V2(Oxpmuludq, a, b);
		t = R;
		if (!ishalf(l, a))
			t = V2(Oxpmuludq, V2(Ovshr64, a, getcon(32, l->fn)), b);
		if (!ishalf(l, b)) {
			b = V2(Oxpmuludq, V2(Ovshr64, b, getcon(32, l->fn)), a);
			t = req(t, R) ? b : V2(Ovadd64, t, b);
		}
		if (!req(t, R))
			V2(Ovadd64, r, V2(Ovshl64, t, getcon(32, l->fn)));
		break;
	case Ovabs64:
		t = VI(Oxpshufd, V2(Ovsar32, a, getcon(31, l->fn)), 0xF5);
		V2(Ovsub64, V2(Ovxor, a, t), t);
		break;
	case Ovpopcnt8:
		t = getvec(0x0302020102010100, 0x0403030203020201, l->fn);
		r = splat(l, 3, 0x0F);
		b = V2(Ovand, V2(Ovshr16, a, getcon(4, l->fn)), r);
		a = V2(Oxpshufb, t, V2(Ovand, a, r));
		V2(Ovadd8, a, V2(Oxpshufb, t, b));
		break;
	case Ovmulq15:
		/* only -1 * -1 is out of range */
		r = V2(Oxpmulhrsw, a, b);
		V2(Ovxor, r, V2(Oveq16, r, splat(l, 4, 0x8000)));
		break;
	case Ovexths8: case Ovexths16: case Ovexths32:
		V1(Ovextls8 + o-Ovexths8, VI(Oxpshufd, a, 0xEE));
		break;
	case Ovexthu8:
		V2(Oxpunpckhbw, a, ZERO);
		break;
	case Ovexthu16:
		V2(Oxpunpckhwd, a, ZERO);
		break;
	case Ovexthu32:
		V2(Oxpunpckhdq, a, ZERO);
		break;
	case Ovmulls8: case Ovmulhs8: case Ovmullu8: case Ovmulhu8:
		w = o == Ovmulls8 ? Ovextls8 : o == Ovmulhs8 ? Ovexths8
			: o == Ovmullu8 ? Ovextlu8 : Ovexthu8;
		for (n=0; n<2; n++) {
			Ins e = {.op = w, .cls = Kv, .arg = {i->arg[n]}};
			if (n && req(a, b)) {
				i->arg[1] = i->arg[0];
				break;
			}
			if (!legal(l, &e))
				V1(w, i->arg[n]);
			i->arg[n] = l->ins[l->nins-1].to;
		}
		V2(Ovmul16, i->arg[0], i->arg[1]);
		break;
	case Ovmulls16: case Ovmulhs16: case Ovmullu16: case Ovmulhu16:
		r = V2(Ovmul16, a, b);
		t = V2(o == Ovmulls16 || o == Ovmulhs16
			? Oxpmulhw : Oxpmulhuw, a, b);
		V2(o == Ovmulls16 || o == Ovmullu16
			? Oxpunpcklwd : Oxpunpckhwd, r, t);
		break;
	case Ovmulls32: case Ovmulhs32: case Ovmullu32: case Ovmulhu32:
		n = o == Ovmulls32 || o == Ovmullu32 ? 0x50 : 0xFA;
		r = VI(Oxpshufd, a, n);
		t = req(a, b) ? r : VI(Oxpshufd, b, n);
		V2(o == Ovmulls32 || o == Ovmulhs32
			? Oxpmuldq : Oxpmuludq, r, t);
		break;
	case Ovpairs8:
		V2(Oxpmaddubsw, splat(l, 3, 1), a);
		break;
	case Ovpairu8:
		V2(Oxpmaddubsw, a, splat(l, 3, 1));
		break;
	case Ovpairs16:
		V2(Ovdot16, a, splat(l, 4, 1));
		break;
	case Ovpairu16:
		r = V2(Ovand, a, splat(l, 5, 0xFFFF));
		V2(Ovadd32, r, V2(Ovshr32, a, getcon(16, l->fn)));
		break;
	case Ovpack:
		if (isconbits(l->fn, a, &v) && isconbits(l->fn, b, &v1))
			op(l, Ocopy, Kv, getvec(v, v1, l->fn), R, 0);
		else if (req(a, b))
			VI(Oxpshufd, V1(Oxmovq, a), 0x44);
		else {
			r = V1(Oxmovq, a);
			if (!isconbits(l->fn, b, &v) || v != 0)
				op(l, Ovins64, Kv, r, b, 1);
		}
		break;
	case Ovsplat8: case Ovsplat16: case Ovsplat32: case Ovsplat64:
		w = 3 + o-Ovsplat8;
		if (isconbits(l->fn, a, &v)) {
			op(l, Ocopy, Kv, splat(l, w, v), R, 0);
			break;
		}
		r = V1(w == 6 ? Oxmovq : Oxmovd, a);
		if (w == 3)
			V2(Oxpshufb, r, ZERO);
		else if (w == 4)
			VI(Oxpshufd, VI(Oxpshuflw, r, 0), 0);
		else
			VI(Oxpshufd, r, w == 6 ? 0x44 : 0);
		break;
	case Ovsplats: case Ovsplatd:
		if (isconbits(l->fn, a, &v))
			op(l, Ocopy, Kv, splat(l, 5 + o-Ovsplats, v), R, 0);
		else
			VI(Oxpshufd, a, o == Ovsplatd ? 0x44 : 0);
		break;
	case Ovinss:
		op(l, Ovinss, Kv, a, fcon(l, Ks, b), i->imm << 4);
		break;
	case Ovinsd:
		b = fcon(l, Kd, b);
		if (i->imm)
			V2(Oxpunpcklqdq, a, b);
		else
			op(l, Oxpblendw, Kv, a, b, 0x0F);
		break;
	case Ovget8s:
		op(l, Oextsb, Kw, op(l, Ovget8u, Kw, a, R, i->imm), R, 0);
		break;
	case Ovget16s:
		op(l, Oextsh, Kw, op(l, Ovget16u, Kw, a, R, i->imm), R, 0);
		break;
	case Ovget32:
	case Ovget64:
		if (KBASE(k) == 0)
			return 0;
		if (i->imm == 0)
			op(l, Ocopy, k, a, R, 0);
		else
			op(l, Oxpshufd, k, a, R, k == Ks ? i->imm : 0xEE);
		break;
	case Ovswiz:
		if ((c = vcon(l, b))) {
			for (n=0; n<16; n++) {
				m[n] = (uint64_t)(n < 8 ? c->bits.i : c->hi) >> n%8*8;
				if (m[n] > 15)
					m[n] = 0x80;
			}
			V2(Oxpshufb, a, bytes(l, m));
		} else
			V2(Oxpshufb, a, V2(Ovaddus8, b, splat(l, 3, 0x70)));
		break;
	case Ovshuf:
		shuffle(l, a, b, l->fn->shuf[i->imm].b);
		break;
	case Ovmask16:
		op(l, Ovmask8, Kw, V2(Ovnars16, a, ZERO), R, 0);
		break;
	case Ovany:
		if (maskwidth(l, a))
			op(l, Ocmpw+Cine, Kw, op(l, Ovmask8, Kw, a, R, 0),
				getcon(0, l->fn), 0);
		else
			op(l, Ocmpw+Cine, Kw, op(l, Ovmask8, Kw,
				V2(Oveq8, a, ZERO), R, 0),
				getcon(0xFFFF, l->fn), 0);
		break;
	case Ovall8: case Ovall16: case Ovall32: case Ovall64:
		w = 3 + o-Ovall8;
		if (maskwidth(l, a) >= w)
			op(l, Ocmpw+Cieq, Kw, op(l, Ovmask8, Kw, a, R, 0),
				getcon(0xFFFF, l->fn), 0);
		else
			op(l, Ocmpw+Cieq, Kw, op(l, Ovmask8, Kw,
				V2(Oveq8+w-3, a, ZERO), R, 0),
				getcon(0, l->fn), 0);
		break;
	case Ovuwtofs:
		/* each half as the low bits of a float's fraction */
		t = V2(Ovor, V2(Ovshr32, a, getcon(16, l->fn)),
			splat(l, 5, 0x53000000)); /* 2^39 */
		t = V2(Ovfsub32, t, splat(l, 5, 0x53000080)); /* +2^23 */
		r = V2(Ovor, V2(Ovand, a, splat(l, 5, 0xFFFF)),
			splat(l, 5, 0x4B000000)); /* 2^23 */
		V2(Ovfadd32, r, t);
		break;
	case Ovuwtofd:
		r = V2(Oxpunpckldq, a, splat(l, 5, 0x43300000)); /* 2^52 */
		V2(Ovfsub64, r, splat(l, 6, 0x4330000000000000));
		break;
	case Ovstosis:
		/* what is out of range is 1<<31: right for the small,
		 * the complement for the large */
		r = V2(Ovand, a, V2(Ovfeq32, a, a));
		t = V2(Ovfle32, splat(l, 5, 0x4F000000), r); /* 2^31 */
		V2(Ovxor, V1(Oxcvttps2dq, r), t);
		break;
	case Ovstouis:
		r = V2(Oxmaxps, a, ZERO);
		t = V2(Ovfsub32, r, splat(l, 5, 0x4F000000));
		b = V2(Ovfle32, splat(l, 5, 0x4F000000), t);
		b = V2(Ovxor, V1(Oxcvttps2dq, t), b);
		r = V1(Oxcvttps2dq, r);
		t = V2(Ovsar32, r, getcon(31, l->fn));
		V2(Ovor, r, V2(Ovand, t, b));
		break;
	case Ovdtosis:
		r = V2(Ovand, V2(Ovfeq64, a, a), splat(l, 6, 0x41DFFFFFFFC00000));
		V1(Oxcvttpd2dq, V2(Oxminpd, a, r)); /* 2^31-1, or 0 for a NaN */
		break;
	case Ovdtouis:
		r = V2(Oxmaxpd, a, ZERO);
		r = V2(Oxminpd, r, splat(l, 6, 0x41EFFFFFFFE00000)); /* 2^32-1 */
		r = V2(Ovfadd64, V1(Ovftrunc64, r), splat(l, 6, 0x4330000000000000));
		op(l, Oxshufps, Kv, r, ZERO, 0x88);
		break;
	}
	return 1;
}

static int
maskof(Lg *l, Ins *i)
{
	int a, b, o;

	o = i->op;
	if (INRANGE(o, Oveq8, Oveq64))
		return 3 + o-Oveq8;
	if (INRANGE(o, Ovgts8, Ovgts64))
		return 3 + o-Ovgts8;
	if (INRANGE(o, Ovges8, Ovges64))
		return 3 + o-Ovges8;
	if (INRANGE(o, Ovgtu8, Ovgtu32))
		return 3 + o-Ovgtu8;
	if (INRANGE(o, Ovgeu8, Ovgeu32))
		return 3 + o-Ovgeu8;
	if (INRANGE(o, Ovfeq32, Ovfle64))
		return 5 + (o-Ovfeq32) % 2;
	if (INRANGE(o, Ovand, Ovandn)) {
		a = maskwidth(l, i->arg[0]);
		b = maskwidth(l, i->arg[1]);
		return a < b ? a : b;
	}
	return 0;
}

static int
halfof(Lg *l, Ins *i)
{
	Ref a, b;
	int64_t v;

	a = i->arg[0];
	b = i->arg[1];
	switch (i->op) {
	case Ovand:
		return ishalf(l, a) || ishalf(l, b);
	case Ovor: case Ovxor:
		return ishalf(l, a) && ishalf(l, b);
	case Ovshr64:
		return isconbits(l->fn, b, &v) && (v & 63) >= 32;
	}
	return 0;
}

static uint64_t
fbits(int k, int e)
{
	return k == Ks ? (uint64_t)(127+e) << 23 : (uint64_t)(1023+e) << 52;
}

static int
fcmp(int k, int c)
{
	return (k == Ks ? Ocmps : Ocmpd) + c;
}

/* Ends b before i: the code after it, up to ie, goes to a new block that
 * is returned, and mid comes between the two. The caller sets the jumps
 * of b and mid. */
static Blk *
split(Lg *l, Blk *b, Ins *i, Ins *ie, Blk *mid)
{
	Blk *next, **ps;
	Phi *p;
	uint a;
	int n;

	next = newblk();
	next->name = strf(PFn, "%s.end", b->name);
	next->cold = b->cold;
	next->jmp = b->jmp;
	next->s1 = b->s1;
	next->s2 = b->s2;
	idup(next, i+1, ie - (i+1));
	for (n=0; n<2; n++) {
		ps = n ? &next->s2 : &next->s1;
		if (!*ps || (n && next->s1 == next->s2))
			continue;
		for (p=(*ps)->phi; p; p=p->link)
			for (a=0; a<p->narg; a++)
				if (p->blk[a] == b)
					p->blk[a] = next;
	}
	next->link = b->link;
	mid->link = next;
	b->link = mid;
	l->fn->nblk += 2;
	return next;
}

static Phi *
phi2(Ref to, int k, Ref r0, Blk *b0, Ref r1, Blk *b1)
{
	Phi *p;

	p = alloc(sizeof *p);
	*p = (Phi){
		.to = to, .cls = k, .narg = 2,
		.arg = vnew(2, sizeof p->arg[0], PFn),
		.blk = vnew(2, sizeof p->blk[0], PFn),
	};
	p->arg[0] = r0, p->blk[0] = b0;
	p->arg[1] = r1, p->blk[1] = b1;
	return p;
}

/* atand, ator and atxor have no instruction that gives the old value:
 * a loop until nothing came between, as LLVM's AtomicExpand makes */
static Blk *
atloop(Lg *l, Blk *b, Ins *i, Ins *ie)
{
	Blk *loop, *next;
	Ref r0, r, x, t, to;
	int k, n, o;

	n = (i->op - Oatload8) % 4;
	o = i->op <= Oatand64 ? Oand : i->op <= Oator64 ? Oor : Oxor;
	k = i->cls;
	to = i->to;
	t = i->arg[0];
	x = i->arg[1];
	r0 = op(l, Oatload8 + n, k, x, R, 0);
	loop = newblk();
	loop->name = strf(PFn, "%s.at", b->name);
	loop->cold = b->cold;
	next = split(l, b, i, ie, loop);
	idup(b, l->ins, l->nins);
	b->jmp.type = Jjmp;
	b->jmp.arg = R;
	b->s1 = loop;
	b->s2 = 0;
	l->nins = 0;
	r = newtmp("at", k, l->fn);
	loop->phi = phi2(r, k, r0, b, to, loop);
	t = op(l, o, k, r, t, 0);
	op(l, Oatnew, k, t, R, 0);
	l->ins[l->nins-1].to = R;
	op(l, Oatcas8 + n, k, r, x, 0);
	l->ins[l->nins-1].to = to;
	t = op(l, (k == Kw ? Ocmpw : Ocmpl) + Cieq, Kw, to, r, 0);
	idup(loop, l->ins, l->nins);
	loop->jmp.type = Jjnz;
	loop->jmp.arg = t;
	loop->s1 = next;
	loop->s2 = loop;
	return next;
}

/* {s,d}to{si,ui}s: cvttsd2si gives what no value in range does for the
 * rest, which a cold block then clamps, as Cranelift does. The new
 * block gets the code after i, up to ie. */
static Blk *
satconv(Lg *l, Blk *b, Ins *i, Ins *ie)
{
	Ref to;
	Blk *slow, *next;
	Ref x, r, r1, t, sgn;
	int k, kf, cvt, uns;

	kf = i->op == Ostosis || i->op == Ostouis ? Ks : Kd;
	uns = i->op == Ostouis || i->op == Odtouis;
	cvt = kf == Ks ? Ostosi : Odtosi;
	k = i->cls;
	x = i->arg[0];
	to = i->to; /* i goes with the old block */
	sgn = getcon(INT64_MIN, l->fn);
	if (!uns) {
		r = op(l, cvt, k, x, R, 0);
		t = k == Kw ? getcon(0x80000000, l->fn) : sgn;
		t = op(l, (k == Kw ? Ocmpw : Ocmpl) + Cieq, Kw, r, t, 0);
	} else {
		r1 = op(l, cvt, Kl, x, R, 0);
		if (k == Kw) {
			r = op(l, Ocopy, Kw, r1, R, 0);
			t = op(l, Oshr, Kl, r1, getcon(32, l->fn), 0);
			t = op(l, Ocmpl+Cine, Kw, t, getcon(0, l->fn), 0);
		} else {
			r = r1;
			t = op(l, Ocmpl+Cislt, Kw, r1, getcon(0, l->fn), 0);
		}
	}

	slow = newblk();
	slow->name = strf(PFn, "%s.sat", b->name);
	slow->cold = 1;
	next = split(l, b, i, ie, slow);
	idup(b, l->ins, l->nins);
	b->jmp.type = Jjnz;
	b->jmp.arg = t;
	b->s1 = slow;
	b->s2 = next;
	slow->jmp.type = Jjmp;
	slow->s1 = next;

#define FCON(e) getcon(fbits(kf, e), l->fn)
	l->nins = 0;
	if (!uns) {
		/* the least, less 1 if it is too large, 0 for a NaN */
		t = op(l, fcmp(kf, Cfge), k, x, FCON(k == Kw ? 31 : 63), 0);
		t = op(l, Osub, k, r, t, 0);
		r1 = op(l, fcmp(kf, Cfo), k, x, x, 0);
	} else {
		if (k == Kw)
			t = r1;
		else {
			t = op(l, Oadd, kf, x, getcon(fbits(kf, 63)
				| (kf == Ks ? 1ull<<31 : 1ull<<63), l->fn), 0);
			t = op(l, cvt, k, t, R, 0);
			t = op(l, Oxor, k, t, sgn, 0);
		}
		r1 = op(l, fcmp(kf, Cfge), k, x, FCON(k == Kw ? 32 : 64), 0);
		r1 = op(l, Osub, k, getcon(0, l->fn), r1, 0);
		t = op(l, Oor, k, t, r1, 0);
		r1 = op(l, fcmp(kf, Cfge), k, x, FCON(0), 0);
	}
	r1 = op(l, Osub, k, getcon(0, l->fn), r1, 0);
	t = op(l, Oand, k, t, r1, 0);
	idup(slow, l->ins, l->nins);

	next->phi = phi2(to, k, r, b, t, slow);
	return next;
}

/* requires rpo; breaks use, and the cfg's analyses if it adds blocks */
static int
expands(Fn *fn, Ins *i)
{
	int op;

	op = i->op;
	return (INRANGE(op, Odiv, Ourem) && isdivcon(fn, i))
		|| INRANGE(op, Ofabs, Ovtruncd) || op == Ouwtof
		|| INRANGE(op, Oatsub8, Oatxor64) || iscas(op);
}

int
amd64_legal(Fn *fn)
{
	Lg l[1];
	Blk *b;
	Ins *i;
	uint n, n0, nblk;
	int m;

	nblk = fn->nblk;
	for (n=0; n<nblk; n++)
		for (b=fn->rpo[n], i=b->ins; i<&b->ins[b->nins]; i++)
			if (expands(fn, i))
				goto Found;
	return 0;
Found:
	l->fn = fn;
	l->nmask = fn->ntmp;
	l->mask = emalloc(l->nmask);
	for (n=0; n<nblk; n++) {
		b = fn->rpo[n];
	Again:
		l->ins = vnew(0, sizeof l->ins[0], PHeap);
		l->nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			m = maskof(l, i);
			if (halfof(l, i))
				m |= HALF;
			n0 = l->nins;
			if (i->op == Onop)
				continue;
			if (INRANGE(i->op, Ostosis, Odtouis)
			|| INRANGE(i->op, Oatand8, Oatxor64)) {
				b = (i->op <= Odtouis ? satconv : atloop)
					(l, b, i, &b->ins[b->nins]);
				vfree(l->ins);
				goto Again;
			}
			if (!expands(fn, i))
				addins(&l->ins, &l->nins, i);
			else if (INRANGE(i->op, Odiv, Ourem))
				divcon(fn, i, &l->ins, &l->nins);
			else if (!legal(l, i))
				addins(&l->ins, &l->nins, i);
			assert(l->nins > n0);
			l->ins[l->nins-1].to = i->to;
			if (m)
				l->mask[i->to.val] = m;
		}
		idup(b, l->ins, l->nins);
		vfree(l->ins);
	}
	free(l->mask);
	if (fn->nblk != nblk)
		fillcfg(fn);
	if (debug['V']) {
		fprintf(stderr, "\n> After vector legalization:\n");
		printfn(fn, stderr);
	}
	return 1;
}

static char *
xmm(int r)
{
	static char *n[] = {
		"%xmm0", "%xmm1", "%xmm2", "%xmm3",
		"%xmm4", "%xmm5", "%xmm6", "%xmm7",
		"%xmm8", "%xmm9", "%xmm10", "%xmm11",
		"%xmm12", "%xmm13", "%xmm14", "%xmm15"
	};

	assert(INRANGE(r, XMM0, XMM15));
	return n[r-XMM0];
}

static char *
gpr(int r, int wide)
{
	static char *n[][2] = {
		[RAX] = {"%eax", "%rax"}, [RBX] = {"%ebx", "%rbx"},
		[RCX] = {"%ecx", "%rcx"}, [RDX] = {"%edx", "%rdx"},
		[RSI] = {"%esi", "%rsi"}, [RDI] = {"%edi", "%rdi"},
		[RBP] = {"%ebp", "%rbp"}, [RSP] = {"%esp", "%rsp"},
		[R8 ] = {"%r8d", "%r8"}, [R9 ] = {"%r9d", "%r9"},
		[R10] = {"%r10d", "%r10"}, [R11] = {"%r11d", "%r11"},
		[R12] = {"%r12d", "%r12"}, [R13] = {"%r13d", "%r13"},
		[R14] = {"%r14d", "%r14"}, [R15] = {"%r15d", "%r15"},
	};

	assert(INRANGE(r, RAX, RSP));
	return n[r][wide];
}

/* a vector constant to register r */
void
amd64_emitvcon(Con *c, int r, FILE *f)
{
	if (objmode) {
		if (c->type != CVec || (c->bits.i == 0 && c->hi == 0))
			amd64_encvec(0x66, 0, 1, 0xEF, r, r, 0, -1);
		else if (c->bits.i == -1 && c->hi == -1)
			amd64_encvec(0x66, 0, 1, 0x76, r, r, 0, -1);
		else
			amd64_encvec(0, 0, 1, 0x28, r, -1,
				objconst(stashvec(c->bits.i, c->hi)), -1);
		return;
	}
	if (c->type != CVec || (c->bits.i == 0 && c->hi == 0))
		fprintf(f, "\tpxor %s, %s\n", xmm(r), xmm(r));
	else if (c->bits.i == -1 && c->hi == -1)
		fprintf(f, "\tpcmpeqd %s, %s\n", xmm(r), xmm(r));
	else
		fprintf(f, "\tmovaps %sfp%d(%%rip), %s\n", T.asloc,
			stashvec(c->bits.i, c->hi), xmm(r));
}

static void
move(int r0, int r1, FILE *f)
{
	must(INRANGE(r0, XMM0, XMM15) && INRANGE(r1, XMM0, XMM15));
	if (objmode)
		amd64_encvec(0, 0, 1, 0x28, r1, r0, 0, -1);
	else
		fprintf(f, "\tmovaps %s, %s\n", xmm(r0), xmm(r1));
}

/* the bytes of an instruction whose first argument is in place */
/* is the r/m operand of the form a vector? */
static int
xmmrm(int form)
{
	return form != VInsG && form != VFromG && form != VToRm;
}

static void
encvec(const Amd64Vec *v, Ins *i, int wide, Fn *fn)
{
	static const uchar pfx[][2] = {
		[P66] = {0x66, 0x66}, [PF3] = {0xF3, 0xF3},
		[PF2] = {0xF2, 0xF2}, [PS] = {0xF3, 0}, [PD] = {0xF2, 0x66},
	};
	Con *c;
	Ref rm;
	int reg, imm, sym, pre, opc;

	must(isreg(i->to));
	reg = i->to.val;
	imm = v->imm == NI ? -1 : v->imm == II ? (int)i->imm : (int)v->imm;
	switch (v->form) {
	case VShift:
		if (rtype(i->arg[1]) != RCon) {
			rm = i->arg[1];
			break;
		}
		c = &fn->con[i->arg[1].val];
		must(c->type == CBits
			&& (uint64_t)c->bits.i < 8u << (i->op - Ovshl8) % 4);
		imm = fn->con[i->arg[1].val].bits.i & 0xFF;
		/* fall through */
	case VBytes:
		must(reg >= XMM0);
		amd64_encvec(0x66, 0, v->map, v->opc2, XMM0 + v->ext,
			reg, 0, imm);
		return;
	case VToRm:
		must(isreg(i->arg[0]));
		reg = i->arg[0].val;
		rm = i->to;
		break;
	case VArg2:
	case VInsG:
		rm = i->arg[1];
		break;
	default:
		rm = i->arg[0];
	}
	must((reg >= XMM0) == (v->form != VToG));
	sym = 0;
	if (rtype(rm) == RCon) {
		c = &fn->con[rm.val];
		must(c->type == CVec && xmmrm(v->form));
		sym = objconst(stashvec(c->bits.i, c->hi));
	} else
		must(isreg(rm) && ((int)rm.val >= XMM0) == xmmrm(v->form));
	/* round has its class in the opcode */
	pre = pfx[v->pfx][i->cls == Kv];
	opc = v->opc;
	if (v->map == 3 && v->pfx != P66) {
		pre = 0x66;
		opc += i->cls == Kv ? 0 : 2;
	}
	amd64_encvec(pre, wide, v->map, opc, reg,
		rtype(rm) == RCon ? -1 : (int)rm.val, sym, imm);
}

static void
arg(Ref r, Fn *fn, FILE *f)
{
	Con *c;

	if (rtype(r) == RCon) {
		c = &fn->con[r.val];
		assert(c->type == CVec);
		fprintf(f, "%sfp%d(%%rip)", T.asloc,
			stashvec(c->bits.i, c->hi));
	} else {
		assert(isreg(r));
		fputs(xmm(r.val), f);
	}
}

void
amd64_emitvec(Ins i, Fn *fn, FILE *f)
{
	const Amd64Vec *v;
	Con *c;
	Ref r;
	int wide, two;

	v = &amd64_vec[i.op];
	two = v->form == VArg2 || v->form == VShift
		|| v->form == VBytes || v->form == VInsG;
	if (two && !req(i.arg[0], i.to)) {
		if (req(i.arg[1], i.to)) {
			if (optab[i.op].commutes) {
				r = i.arg[0];
				i.arg[0] = i.arg[1];
				i.arg[1] = r;
			} else {
				move(i.to.val, XMM15, f);
				i.arg[1] = TMP(XMM15);
			}
		}
		if (rtype(i.arg[0]) == RCon)
			amd64_emitvcon(&fn->con[i.arg[0].val], i.to.val, f);
		else if (!req(i.arg[0], i.to))
			move(i.arg[0].val, i.to.val, f);
	}
	if (v->form == VToG || v->form == VToRm)
	if (rtype(i.arg[0]) == RCon) {
		amd64_emitvcon(&fn->con[i.arg[0].val], XMM15, f);
		i.arg[0] = TMP(XMM15);
	}
	wide = i.op == Oxmovq || i.op == Ovins64 || i.op == Ovget64;
	if (objmode) {
		encvec(v, &i, wide, fn);
		return;
	}
	fprintf(f, "\t%s", v->name);
	if (v->pfx == PS || v->pfx == PD)
		fprintf(f, "%c%c", i.cls == Kv ? 'p' : 's',
			v->pfx == PS ? 's' : 'd');
	fputc(' ', f);
	if (v->imm != NI)
		fprintf(f, "$%d", v->imm == II ? (int)i.imm : (int)v->imm);
	if (v->imm != NI && v->form != VBytes)
		fputs(", ", f);
	switch (v->form) {
	case VArg1:
		arg(i.arg[0], fn, f);
		break;
	case VShift:
		if (rtype(i.arg[1]) == RCon) {
			c = &fn->con[i.arg[1].val];
			assert(c->type == CBits);
			fprintf(f, "$%d", (int)c->bits.i);
			break;
		}
		/* fall through */
	case VArg2:
		arg(i.arg[1], fn, f);
		break;
	case VInsG:
		fputs(gpr(i.arg[1].val, wide), f);
		break;
	case VFromG:
		fputs(gpr(i.arg[0].val, wide), f);
		break;
	case VToG:
	case VToRm:
		arg(i.arg[0], fn, f);
		fprintf(f, ", %s\n", gpr(i.to.val, wide));
		return;
	}
	fprintf(f, ", %s\n", xmm(i.to.val));
}
