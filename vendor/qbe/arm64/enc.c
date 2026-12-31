/* Direct ARMv8-A machine-code encoder for QBE object mode (objmode).
 * Emits 32-bit little-endian instructions into obj.c without an external
 * assembler, covering scalar integer/FP, traps, atomics (LL/SC), AdvSIMD
 * (v128), jump tables, late frames, hot/cold splitting, and ARM64 peepholes. */
#include "all.h"

typedef struct Enc Enc;

struct Enc {
	Fn *fn;
	uint64_t frame;     /* total frame bytes above saved x29/x30 (mult of 16) */
	uint64_t gpr_off;   /* [x29 + gpr_off] = start of saved GPRs (x19..x27) */
	uint64_t fpr_off;   /* [x29 + fpr_off] = start of saved FPRs (q8..q15) */
	uint padding;       /* alignment padding between [x29+16] and locals */
	int frameless;      /* 1 if no frame is ever allocated */
	int gprs[16];       /* saved callee-saved GPRs */
	int ngprs;
	int fprs[16];       /* saved callee-saved FPRs */
	int nfprs;
};

/* Condition codes matching CMP(X) order in emit.c; cc ^ 1 is the inverse. */
static const uchar armcc[NCmp] = {
	[Cieq]         = 0x0, /* eq */
	[Cine]         = 0x1, /* ne */
	[Cisge]        = 0xa, /* ge */
	[Cisgt]        = 0xc, /* gt */
	[Cisle]        = 0xd, /* le */
	[Cislt]        = 0xb, /* lt */
	[Ciuge]        = 0x2, /* cs/hs */
	[Ciugt]        = 0x8, /* hi */
	[Ciule]        = 0x9, /* ls */
	[Ciult]        = 0x3, /* cc/lo */
	[NCmpI + Cfeq] = 0x0, /* eq */
	[NCmpI + Cfge] = 0xa, /* ge */
	[NCmpI + Cfgt] = 0xc, /* gt */
	[NCmpI + Cfle] = 0x9, /* ls */
	[NCmpI + Cflt] = 0x4, /* mi */
	[NCmpI + Cfne] = 0x1, /* ne */
	[NCmpI + Cfo]  = 0x7, /* vc */
	[NCmpI + Cfuo] = 0x6, /* vs */
};

enum {
	V31 = 0x1fffffff,
	REG_IP0 = 16,
	REG_IP1 = 17,
	REG_FP  = 29,
	REG_LR  = 30,
	REG_SP  = 31,
	REG_ZR  = 31,
	REG_V31 = 31,
};

/* Trap codes encoded into `udf #imm16` (0x100 + Trap discriminant). */
enum {
	TRAP_OVERFLOW    = 0x102, /* Trap::IntegerOverflow */
	TRAP_DIV_BY_ZERO = 0x107, /* Trap::IntegerDivisionByZero */
	TRAP_UNREACHABLE = 0x108, /* Trap::UnreachableCodeReached */
};

static inline void
w32(uint32_t insn)
{
	uchar *p = codeneed(4);
	p[0] = (uchar)insn;
	p[1] = (uchar)(insn >> 8);
	p[2] = (uchar)(insn >> 16);
	p[3] = (uchar)(insn >> 24);
	codeput(p + 4);
}

static inline uint32_t
gpreg(int r)
{
	if (r == SP)
		return REG_SP;
	assert(R0 <= r && r <= LR);
	return (uint32_t)(r - R0);
}

static inline uint32_t
fpreg(int r)
{
	if (r == V31)
		return REG_V31;
	assert(V0 <= r && r <= V30);
	return (uint32_t)(r - V0);
}

static inline uint32_t
gpref(Ref r, Fn *fn)
{
	if (rtype(r) == RCon) {
		Con *c = &fn->con[r.val];
		assert(c->type == CBits && c->bits.i == 0);
		return REG_ZR;
	}
	assert(isreg(r));
	return gpreg(r.val);
}

static inline uint32_t
fpref(Ref r)
{
	if (req(r, TMP(V31)))
		return REG_V31;
	assert(isreg(r));
	return fpreg(r.val);
}

/* Encode ARM64 logical immediate N:immr:imms into bits [22:10]. */
static uint32_t
enc_logimm(uint64_t val, int wide)
{
	uint esize, ones, lsb, immr, imms, n;
	uint64_t mask, elem, prev, rise;

	if (!wide)
		val = (val & 0xffffffffULL) | (val << 32);
	assert(val != 0 && val != ~0ULL);
	esize = 64;
	while (esize > 2) {
		uint half = esize / 2;
		uint64_t hmask = (1ULL << half) - 1;
		if ((val & hmask) == ((val >> half) & hmask))
			esize = half;
		else
			break;
	}
	mask = esize == 64 ? ~0ULL : (1ULL << esize) - 1;
	elem = val & mask;
	ones = bs_popcnt(elem);
	prev = ((elem << 1) | (elem >> (esize - 1))) & mask;
	rise = elem & ~prev;
	assert(rise != 0);
	lsb = (uint)bs_firstbit(rise);
	immr = (esize - lsb) % esize;
	n = esize == 64 ? 1u : 0u;
	imms = ((~(esize * 2u - 1u)) & 0x3fu) | (ones - 1u);
	return (n << 22) | (immr << 16) | (imms << 10);
}

/* Encode ARM64 8-bit floating-point immediate for fmov s/d, #imm8. */
static uint32_t
enc_fpimm(const Con *c, int k)
{
	uint32_t sign, exp, frac, b;

	if (k == Kd) {
		uint64_t bits = (uint64_t)c->bits.i;
		sign = (uint32_t)((bits >> 63) & 1);
		exp = (uint32_t)((bits >> 52) & 0x7ff);
		frac = (uint32_t)((bits >> 48) & 0xf);
		b = exp < 1024 ? 1u : 0u;
	} else {
		uint32_t bits = (uint32_t)c->bits.i;
		sign = (bits >> 31) & 1;
		exp = (bits >> 23) & 0xff;
		frac = (bits >> 19) & 0xf;
		b = exp < 128 ? 1u : 0u;
	}
	return (sign << 7) | (b << 6) | ((exp & 3u) << 4) | frac;
}

/* Basic integer/FP emitter helpers */

static void
e_mov_reg(uint32_t sf, uint32_t rd, uint32_t rn)
{
	if (rd == REG_SP || rn == REG_SP)
		w32((sf << 31) | 0x11000000u | (rn << 5) | rd); /* add rd, rn, #0 */
	else
		w32((sf << 31) | 0x2a0003e0u | (rn << 16) | rd); /* orr rd, zr, rn */
}

static void
e_add_imm(uint32_t sf, uint32_t rd, uint32_t rn, uint64_t imm)
{
	if (imm == 0 && rd == rn)
		return;
	if (imm <= 0xfff) {
		w32((sf << 31) | 0x11000000u | ((uint32_t)imm << 10) | (rn << 5) | rd);
	} else {
		assert((imm & ~0xfff000ULL) == 0);
		w32((sf << 31) | 0x11400000u | ((uint32_t)(imm >> 12) << 10) | (rn << 5) | rd);
	}
}

static void
e_sub_imm(uint32_t sf, uint32_t rd, uint32_t rn, uint64_t imm)
{
	if (imm == 0 && rd == rn)
		return;
	if (imm <= 0xfff) {
		w32((sf << 31) | 0x51000000u | ((uint32_t)imm << 10) | (rn << 5) | rd);
	} else {
		assert((imm & ~0xfff000ULL) == 0);
		w32((sf << 31) | 0x51400000u | ((uint32_t)(imm >> 12) << 10) | (rn << 5) | rd);
	}
}

static void
e_mov_imm(uint32_t sf, uint32_t rd, uint64_t u)
{
	int64_t n = sf ? (int64_t)u : (int64_t)(int32_t)u;
	uint32_t sh;

	if (!sf)
		u = (uint32_t)u;
	if (n >= 0 && n <= 0xffff) {
		w32((sf << 31) | 0x52800000u | ((uint32_t)n << 5) | rd); /* movz */
	} else if ((n | 0xffff) == -1) {
		w32((sf << 31) | 0x12800000u | ((uint32_t)(~n & 0xffff) << 5) | rd); /* movn */
	} else if (arm64_logimm(u, sf ? Kl : Kw)) {
		w32((sf << 31) | 0x320003e0u | enc_logimm(u, (int)sf) | rd); /* orr rd, zr, #imm */
	} else {
		w32((sf << 31) | 0x52800000u | ((uint32_t)(u & 0xffff) << 5) | rd); /* movz */
		for (sh = 16; (u >>= 16) != 0; sh += 16) {
			if ((!sf && sh == 32) || sh == 64)
				break;
			w32((sf << 31) | 0x72800000u | ((sh / 16) << 21)
				| ((uint32_t)(u & 0xffff) << 5) | rd); /* movk */
		}
	}
}

static void
e_loadaddr(uint32_t rd, const Con *c)
{
	uint32_t sym;

	assert(c->type == CAddr);
	assert(c->sym.type == SGlo || c->sym.type == SPool);
	sym = objref(c->sym);
	coderel(0, QBE_AARCH64_ADRP21, sym, c->bits.i);
	w32(0x90000000u | rd); /* adrp xd, sym@page */
	coderel(0, QBE_AARCH64_ADD12, sym, c->bits.i);
	w32(0x91000000u | (rd << 5) | rd); /* add xd, xd, sym@pageoff */
}

static void
e_loadpool(uint32_t vd, int pool_id)
{
	uint32_t sym = objconst(pool_id);

	coderel(0, QBE_AARCH64_ADRP21, sym, 0);
	w32(0x90000000u | REG_IP1); /* adrp x17, pool@page */
	coderel(0, QBE_AARCH64_ADD12, sym, 0);
	w32(0x91000000u | (REG_IP1 << 5) | REG_IP1); /* add x17, x17, pool@pageoff */
	w32(0x3dc00000u | (REG_IP1 << 5) | vd); /* ldr qd, [x17] */
}

static void
e_vmov(uint32_t vd, uint32_t vn)
{
	if (vd != vn)
		w32(0x4ea01c00u | (vn << 16) | (vn << 5) | vd); /* orr vd.16b, vn.16b, vn.16b */
}

static void
e_fmov_reg(int cls, uint32_t vd, uint32_t vn)
{
	if (vd == vn)
		return;
	if (cls == Kv)
		e_vmov(vd, vn);
	else
		w32(0x1e204000u | ((uint32_t)(cls == Kd) << 22) | (vn << 5) | vd);
}

static void
e_sp_adj_reg(int is_sub, uint64_t n, uint32_t scr)
{
	uint32_t op = is_sub ? 0xd1000000u : 0x91000000u;

	if (n == 0)
		return;
	if (n <= 0xfff) {
		w32(op | ((uint32_t)n << 10) | (REG_SP << 5) | REG_SP);
	} else if (n <= 0xffffff) {
		if (n >> 12)
			w32(op | (1u << 22) | ((uint32_t)(n >> 12) << 10) | (REG_SP << 5) | REG_SP);
		if (n & 0xfff)
			w32(op | ((uint32_t)(n & 0xfff) << 10) | (REG_SP << 5) | REG_SP);
	} else {
		e_mov_imm(1, scr, n);
		/* add/sub sp, sp, scr (uxtx), preserves NZCV flags */
		w32((is_sub ? 0xcb206000u : 0x8b206000u) | (scr << 16) | (REG_SP << 5) | REG_SP);
	}
}

static void
e_sp_adj(int is_sub, uint64_t n)
{
	e_sp_adj_reg(is_sub, n, REG_IP0);
}

static void
e_add_const(uint32_t rd, uint32_t rn, uint64_t imm)
{
	if (imm == 0) {
		if (rd != rn)
			e_mov_reg(1, rd, rn);
	} else if (imm <= 0xfff) {
		w32(0x91000000u | ((uint32_t)imm << 10) | (rn << 5) | rd);
	} else if ((imm & ~0xfff000ULL) == 0) {
		w32(0x91400000u | ((uint32_t)(imm >> 12) << 10) | (rn << 5) | rd);
	} else if (imm <= 0xffffff) {
		w32(0x91400000u | ((uint32_t)(imm >> 12) << 10) | (rn << 5) | rd);
		w32(0x91000000u | ((uint32_t)(imm & 0xfff) << 10) | (rd << 5) | rd);
	} else {
		e_mov_imm(1, rd, imm);
		/* add xd, xn, xd (use extended form if rn == sp) */
		if (rn == REG_SP)
			w32(0x8b206000u | (rd << 16) | (rn << 5) | rd);
		else
			w32(0x8b000000u | (rd << 16) | (rn << 5) | rd);
	}
}

static void
e_sub_const(uint32_t rd, uint32_t rn, uint64_t imm)
{
	if (imm == 0) {
		if (rd != rn)
			e_mov_reg(1, rd, rn);
	} else if (imm <= 0xfff) {
		w32(0xd1000000u | ((uint32_t)imm << 10) | (rn << 5) | rd);
	} else if ((imm & ~0xfff000ULL) == 0) {
		w32(0xd1400000u | ((uint32_t)(imm >> 12) << 10) | (rn << 5) | rd);
	} else {
		e_mov_imm(1, rd, imm);
		if (rn == REG_SP)
			w32(0xcb206000u | (rd << 16) | (rn << 5) | rd);
		else
			w32(0xcb000000u | (rd << 16) | (rn << 5) | rd);
	}
}

static uint64_t
slot_off(Ref r, const Enc *e)
{
	int s = rsval(r);

	if (s == -1)
		return 16 + e->frame;
	if (s < 0) {
		return 16 + e->frame - (s + 2);
	}
	return 16 + e->padding + 4 * (uint64_t)s;
}

/* Load/store instruction descriptors for all 3 ARM64 addressing modes. */
typedef struct LsDesc LsDesc;
struct LsDesc {
	uint32_t uimm; /* unsigned scaled imm12 base */
	uint32_t simm; /* unscaled signed imm9 base (ldur/stur) */
	uint32_t rego; /* register-offset base */
	int sz;        /* access size in bytes (1, 2, 4, 8, 16) */
	int shift;     /* log2(sz) */
};

static LsDesc
ls_desc(int op, int cls)
{
	switch (op) {
	case Ostoreb:  return (LsDesc){0x39000000u, 0x38000000u, 0x38200800u, 1, 0};
	case Ostoreh:
	case Ostorevh: return (LsDesc){0x79000000u, 0x78000000u, 0x78200800u, 2, 1};
	case Ostorew:
	case Ostorevw: return (LsDesc){0xb9000000u, 0xb8000000u, 0xb8200800u, 4, 2};
	case Ostorel:  return (LsDesc){0xf9000000u, 0xf8000000u, 0xf8200800u, 8, 3};
	case Ostores:  return (LsDesc){0xbd000000u, 0xbc000000u, 0xbc200800u, 4, 2};
	case Ostored:  return (LsDesc){0xfd000000u, 0xfc000000u, 0xfc200800u, 8, 3};
	case Ostorev:  return (LsDesc){0x3d800000u, 0x3c800000u, 0x3ca00800u, 16, 4};
	case Oloadsb:
		return cls == Kl
			? (LsDesc){0x39800000u, 0x38800000u, 0x38a00800u, 1, 0}
			: (LsDesc){0x39c00000u, 0x38c00000u, 0x38e00800u, 1, 0};
	case Oloadub:  return (LsDesc){0x39400000u, 0x38400000u, 0x38600800u, 1, 0};
	case Oloadsh:
		return cls == Kl
			? (LsDesc){0x79800000u, 0x78800000u, 0x78a00800u, 2, 1}
			: (LsDesc){0x79c00000u, 0x78c00000u, 0x78e00800u, 2, 1};
	case Oloaduh:
	case Oloadvuh: return (LsDesc){0x79400000u, 0x78400000u, 0x78600800u, 2, 1};
	case Oloadsw:
		return cls == Kl
			? (LsDesc){0xb9800000u, 0xb8800000u, 0xb8a00800u, 4, 2}
			: (LsDesc){0xb9400000u, 0xb8400000u, 0xb8600800u, 4, 2};
	case Oloaduw:
	case Oloadvuw: return (LsDesc){0xb9400000u, 0xb8400000u, 0xb8600800u, 4, 2};
	case Oload:
		switch (cls) {
		case Kw: return (LsDesc){0xb9400000u, 0xb8400000u, 0xb8600800u, 4, 2};
		case Kl: return (LsDesc){0xf9400000u, 0xf8400000u, 0xf8600800u, 8, 3};
		case Ks: return (LsDesc){0xbd400000u, 0xbc400000u, 0xbc600800u, 4, 2};
		case Kd: return (LsDesc){0xfd400000u, 0xfc400000u, 0xfc600800u, 8, 3};
		case Kv: return (LsDesc){0x3dc00000u, 0x3cc00000u, 0x3ce00800u, 16, 4};
		default: die("arm64 enc: bad load class %d", cls);
		}
	default:
		die("arm64 enc: bad load/store op %d", op);
	}
}

static void
e_ldst_base_off(LsDesc d, uint32_t rt, uint32_t base, int64_t off)
{
	if (off >= 0 && off <= (int64_t)4095 * d.sz && (off & (d.sz - 1)) == 0) {
		w32(d.uimm | ((uint32_t)(off >> d.shift) << 10) | (base << 5) | rt);
	} else if (off >= -256 && off <= 255) {
		w32(d.simm | (((uint32_t)off & 0x1ffu) << 12) | (base << 5) | rt);
	} else if (off > 0) {
		assert(base != REG_IP1);
		e_add_const(REG_IP1, base, (uint64_t)off);
		w32(d.uimm | (REG_IP1 << 5) | rt);
	} else {
		assert(base != REG_IP1);
		e_sub_const(REG_IP1, base, (uint64_t)(-off));
		w32(d.uimm | (REG_IP1 << 5) | rt);
	}
}

static void
e_ldst(int op, int cls, uint32_t rt, Ref memref, const Enc *e)
{
	LsDesc d = ls_desc(op, cls);

	switch (rtype(memref)) {
	case RTmp:
		assert(isreg(memref));
		w32(d.uimm | (gpreg(memref.val) << 5) | rt);
		break;
	case RSlot:
		e_ldst_base_off(d, rt, REG_FP, (int64_t)slot_off(memref, e));
		break;
	case RMem: {
		Mem *m = &e->fn->mem[memref.val];
		uint32_t base = gpreg(m->base.val);
		if (req(m->index, R)) {
			assert(m->offset.type == CBits);
			e_ldst_base_off(d, rt, base, m->offset.bits.i);
		} else {
			int sxtw = m->scale < 0;
			int uxtw = m->scale >= 16;
			int sc = sxtw ? -m->scale : (uxtw ? m->scale - 16 : m->scale);
			uint32_t idx = gpreg(m->index.val);
			uint32_t opt = sxtw ? 6u : (uxtw ? 2u : 3u); /* sxtw : uxtw : lsl */
			uint32_t sbit = (sc > 1) ? 1u : 0u;
			assert(sc <= 1 || sc == d.sz);
			w32(d.rego | (idx << 16) | (opt << 13) | (sbit << 12) | (base << 5) | rt);
		}
		break;
	}
	default:
		die("arm64 enc: unhandled memory ref");
	}
}

/* Pair load/store at [base, #off] for Kw/Kl/Ks/Kd/Kv (off signed scaled). */
static void
e_pair(int is_load, int cls, uint32_t r1, uint32_t r2, uint32_t base, int64_t off)
{
	uint32_t opc, shift;

	switch (cls) {
	case Kw: opc = 0x29000000u; shift = 2; break;
	case Kl: opc = 0xa9000000u; shift = 3; break;
	case Ks: opc = 0x2d000000u; shift = 2; break;
	case Kd: opc = 0x6d000000u; shift = 3; break;
	case Kv: opc = 0xad000000u; shift = 4; break;
	default: die("arm64 enc: bad pair class");
	}
	if (is_load)
		opc |= 1u << 22;
	assert((off & ((1LL << shift) - 1)) == 0);
	int64_t imm7 = off >> shift;
	assert(imm7 >= -64 && imm7 <= 63);
	w32(opc | (((uint32_t)imm7 & 0x7fu) << 15) | (r2 << 10) | (base << 5) | r1);
}

/* Frame layout, prologue, and epilogue.
 *
 * Frame layout (all section boundaries 16-byte aligned):
 *   [x29 + 0 .. 16)                 : saved x29, x30
 *   [x29 + 16 .. 16 + padding)      : alignment padding
 *   [x29 + 16 + padding .. 16 + 4f) : locals & spill slots
 *   [x29 + gpr_off .. fpr_off)      : saved x19..x27 (8 bytes each, padded to 16)
 *   [x29 + fpr_off .. 16 + frame)   : saved q8..q15  (16 bytes each, full 128-bit)
 *   [x29 + 16 + frame ..)           : caller's frame / incoming stack arguments
 */
static void
framelayout(Enc *e)
{
	int *r;
	uint64_t f, gpr_bytes, fpr_bytes;

	e->ngprs = 0;
	e->nfprs = 0;
	for (r = arm64_rclob; *r >= 0; r++) {
		if (e->fn->reg & BIT(*r)) {
			if (*r >= V0)
				e->fprs[e->nfprs++] = *r;
			else
				e->gprs[e->ngprs++] = *r;
		}
	}
	f = (uint64_t)((e->fn->slot + 3) & -4);
	e->padding = (uint)(4 * (f - (uint64_t)e->fn->slot));
	e->gpr_off = 16 + 4 * f;
	gpr_bytes = (uint64_t)((e->ngprs + 1) & ~1) * 8;
	e->fpr_off = e->gpr_off + gpr_bytes;
	fpr_bytes = (uint64_t)e->nfprs * 16;
	e->frame = 4 * f + gpr_bytes + fpr_bytes;
	e->frameless = !e->fn->late && e->fn->leaf && e->frame == 0 && !e->fn->vararg
		&& !e->fn->dynalloc && qbe_noslot(e->fn, LR);
}

static void
e_save_restore_regs(const Enc *e, int is_load)
{
	int k;
	uint64_t off;
	LsDesc gld = ls_desc(is_load ? Oload : Ostorel, Kl);
	LsDesc fld = ls_desc(is_load ? Oload : Ostorev, Kv);

	off = e->gpr_off;
	for (k = 0; k < e->ngprs; ) {
		uint32_t r0 = gpreg(e->gprs[k]);
		if (k + 1 < e->ngprs && off <= 504 && (off & 7) == 0) {
			uint32_t r1 = gpreg(e->gprs[k + 1]);
			e_pair(is_load, Kl, r0, r1, REG_FP, (int64_t)off);
			off += 16;
			k += 2;
		} else {
			e_ldst_base_off(gld, r0, REG_FP, (int64_t)off);
			off += 8;
			k += 1;
		}
	}
	off = e->fpr_off;
	for (k = 0; k < e->nfprs; ) {
		uint32_t r0 = fpreg(e->fprs[k]);
		if (k + 1 < e->nfprs && off <= 1008 && (off & 15) == 0) {
			uint32_t r1 = fpreg(e->fprs[k + 1]);
			e_pair(is_load, Kv, r0, r1, REG_FP, (int64_t)off);
			off += 32;
			k += 2;
		} else {
			e_ldst_base_off(fld, r0, REG_FP, (int64_t)off);
			off += 16;
			k += 1;
		}
	}
}

static void
e_prologue(const Enc *e)
{
	uint64_t o = e->frame + 16;

	if (o <= 512) {
		/* stp x29, x30, [sp, #-o]! */
		int64_t imm7 = -(int64_t)(o >> 3);
		w32(0xa9800000u | (((uint32_t)imm7 & 0x7fu) << 15)
			| (REG_LR << 10) | (REG_SP << 5) | REG_FP);
	} else {
		e_sp_adj_reg(1, e->frame, REG_IP1);
		/* stp x29, x30, [sp, #-16]! */
		w32(0xa9bf7bfdu);
	}
	e_mov_reg(1, REG_FP, REG_SP); /* mov x29, sp */
	e_save_restore_regs(e, 0);
	codeframed(1);
}

/* Trap-only block frame (FrTrap): links x29/x30 for stack traces, saves nothing. */
static void
e_trapframe(void)
{
	w32(0xa9bf7bfdu); /* stp x29, x30, [sp, #-16]! */
	e_mov_reg(1, REG_FP, REG_SP);
	codeframed(1);
}

/* Kept-call block frame (FrKeep): allocates x29/x30 plus local/spill slots
 * (4*f = gpr_off - 16), saving no callee-saved registers and leaving all
 * allocatable registers (including x16/IP0) and NZCV flags intact. */
static void
e_keepstart(const Enc *e)
{
	uint64_t kframe = e->gpr_off - 16;
	uint64_t o = kframe + 16;

	if (o <= 512) {
		/* stp x29, x30, [sp, #-o]! */
		int64_t imm7 = -(int64_t)(o >> 3);
		w32(0xa9800000u | (((uint32_t)imm7 & 0x7fu) << 15)
			| (REG_LR << 10) | (REG_SP << 5) | REG_FP);
	} else {
		e_sp_adj_reg(1, kframe, REG_IP1);
		/* stp x29, x30, [sp, #-16]! */
		w32(0xa9bf7bfdu);
	}
	e_mov_reg(1, REG_FP, REG_SP); /* mov x29, sp */
	codeframed(1);
}

/* Undoes e_keepstart before the block's terminator, preserving NZCV flags
 * and all allocatable registers (non-S add/ldp never touch flags). */
static void
e_keepend(const Enc *e)
{
	uint64_t kframe = e->gpr_off - 16;
	uint64_t o = kframe + 16;

	if (o <= 504) {
		/* ldp x29, x30, [sp], #o */
		uint32_t imm7 = (uint32_t)(o >> 3);
		w32(0xa8c00000u | (imm7 << 15) | (REG_LR << 10) | (REG_SP << 5) | REG_FP);
	} else {
		/* ldp x29, x30, [sp], #16 */
		w32(0xa8c17bfdu);
		e_sp_adj_reg(0, kframe, REG_IP1);
	}
	codeframed(0);
}

static void
e_epilogue(const Enc *e)
{
	uint64_t o;

	if (e->frameless)
		return;
	e_save_restore_regs(e, 1);
	if (e->fn->dynalloc)
		e_mov_reg(1, REG_SP, REG_FP);
	o = e->frame + 16;
	if (o <= 504) {
		/* ldp x29, x30, [sp], #o */
		uint32_t imm7 = (uint32_t)(o >> 3);
		w32(0xa8c00000u | (imm7 << 15) | (REG_LR << 10) | (REG_SP << 5) | REG_FP);
	} else {
		/* ldp x29, x30, [sp], #16 */
		w32(0xa8c17bfdu);
		e_sp_adj(0, e->frame);
	}
}

/* The jump of a Jtail, for its call i.  The epilogue may restore the register
 * that the callee's address is in, and leaves x17 alone. */
static void
e_tail(const Ins *i, int framed, const Enc *e)
{
	const Con *c;
	uint32_t r;

	if (rtype(i->arg[0]) == RCon) {
		if (framed)
			e_epilogue(e);
		c = &e->fn->con[i->arg[0].val];
		assert(c->type == CAddr && c->sym.type == SGlo && c->bits.i == 0);
		coderel(0, QBE_AARCH64_CALL26, objref(c->sym), 0);
		w32(0x14000000u); /* b sym */
		return;
	}
	r = gpreg(i->arg[0].val);
	if (framed) {
		e_mov_reg(1, REG_IP1, r);
		e_epilogue(e);
		r = REG_IP1;
	}
	w32(0xd61f0000u | (r << 5)); /* br xn */
}

/* Atomics: sequentially consistent via ARMv8.0 acquire/release LL/SC. */
static void
e_atom(Ins *i)
{
	int op = i->op;
	uint32_t sz, addr, val, dst;

	if (INRANGE(op, Oatload8, Oatload64)) {
		sz = (uint32_t)(op - Oatload8);
		dst = gpreg(i->to.val);
		addr = gpreg(i->arg[0].val);
		w32((sz << 30) | 0x08dffc00u | (addr << 5) | dst); /* ldar{b,h,w,x} */
		return;
	}
	if (INRANGE(op, Oatstore8, Oatstore64)) {
		sz = (uint32_t)(op - Oatstore8);
		val = gpreg(i->arg[0].val);
		addr = gpreg(i->arg[1].val);
		w32((sz << 30) | 0x089ffc00u | (addr << 5) | val); /* stlr{b,h,w,x} */
		return;
	}
	if (INRANGE(op, Oxcas8, Oxcas64)) {
		/* selatom: R0 = expected (zero-extended), arg[0] = new, arg[1] = addr;
		 * R1 and IP1 are free; returns loaded old value in R0. */
		sz = (uint32_t)(op - Oxcas8);
		uint32_t sf = sz == 3 ? 1u : 0u;
		val = gpreg(i->arg[0].val);
		addr = gpreg(i->arg[1].val);
		/* L: ldaxr{b,h,w,x} r1, [addr] */
		w32((sz << 30) | 0x085ffc00u | (addr << 5) | 1u);
		/* cmp r1, r0 */
		w32((sf << 31) | 0x6b00001fu | (0u << 16) | (1u << 5));
		/* b.ne +16 (to clrex) */
		w32(0x54000081u);
		/* stlxr{b,h,w,x} w17, val, [addr] */
		w32((sz << 30) | 0x0800fc00u | (REG_IP1 << 16) | (addr << 5) | val);
		/* cbnz w17, L (-4 words) */
		w32(0x35ffff91u);
		/* b +8 (skip clrex) */
		w32(0x14000002u);
		/* clrex */
		w32(0xd5033f5fu);
		/* mov x0, x1 */
		e_mov_reg(1, 0u, 1u);
		return;
	}
	/* RMW: Oatadd, Oatsub, Oatand, Oator, Oatxor, Oatswap.
	 * selatom: R0 = returned old value, R1 = scratch new value, IP1 = status;
	 * arg[0] = val, arg[1] = addr (both disjoint from R0, R1, IP1). */
	sz = (uint32_t)((op - Oatadd8) % 4);
	uint32_t sf = sz == 3 ? 1u : 0u;
	val = gpreg(i->arg[0].val);
	addr = gpreg(i->arg[1].val);
	/* L: ldaxr{b,h,w,x} r0, [addr] */
	w32((sz << 30) | 0x085ffc00u | (addr << 5) | 0u);
	if (INRANGE(op, Oatswap8, Oatswap64)) {
		/* stlxr{b,h,w,x} w17, val, [addr] */
		w32((sz << 30) | 0x0800fc00u | (REG_IP1 << 16) | (addr << 5) | val);
		/* cbnz w17, L (-2 words) */
		w32(0x35ffffd1u);
		return;
	}
	if (INRANGE(op, Oatadd8, Oatadd64))
		w32((sf << 31) | 0x0b000000u | (val << 16) | (0u << 5) | 1u); /* add r1, r0, val */
	else if (INRANGE(op, Oatsub8, Oatsub64))
		w32((sf << 31) | 0x4b000000u | (val << 16) | (0u << 5) | 1u); /* sub r1, r0, val */
	else if (INRANGE(op, Oatand8, Oatand64))
		w32((sf << 31) | 0x0a000000u | (val << 16) | (0u << 5) | 1u); /* and r1, r0, val */
	else if (INRANGE(op, Oator8, Oator64))
		w32((sf << 31) | 0x2a000000u | (val << 16) | (0u << 5) | 1u); /* orr r1, r0, val */
	else if (INRANGE(op, Oatxor8, Oatxor64))
		w32((sf << 31) | 0x4a000000u | (val << 16) | (0u << 5) | 1u); /* eor r1, r0, val */
	else
		die("arm64 enc: unhandled atomic %d", op);
	/* stlxr{b,h,w,x} w17, r1, [addr] */
	w32((sz << 30) | 0x0800fc00u | (REG_IP1 << 16) | (addr << 5) | 1u);
	/* cbnz w17, L (-3 words) */
	w32(0x35ffffb1u);
}

/* AdvSIMD (v128) instructions. Scratch registers: v31 and x17 only. */
static void
e_vec(Ins *i, const Enc *e)
{
	int op = i->op;
	uint32_t vd, va, vb, rd, ra, rb, sz, imm5;

	switch (op) {
	case Ovand:
		w32(0x4e201c00u | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovor:
		w32(0x4ea01c00u | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovxor:
		w32(0x6e201c00u | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovandn: /* a & ~b = bic vd.16b, va.16b, vb.16b */
		w32(0x4e601c00u | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovadd8: case Ovadd16: case Ovadd32: case Ovadd64:
		sz = (uint32_t)(op - Ovadd8);
		w32(0x4e208400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovsub8: case Ovsub16: case Ovsub32: case Ovsub64:
		sz = (uint32_t)(op - Ovsub8);
		w32(0x6e208400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmul16: case Ovmul32:
		sz = (uint32_t)(op - Ovmul16 + 1);
		w32(0x4e209c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmul64:
		/* Full 64x64->64 lane multiply using only v31 and x17, aliasing-safe. */
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		w32(0x4ea00800u | (vb << 5) | REG_V31);                      /* rev64 v31.4s, vb.4s */
		w32(0x4ea09c00u | (REG_V31 << 16) | (va << 5) | REG_V31);    /* mul v31.4s, va.4s, v31.4s */
		w32(0x4ea0bc00u | (REG_V31 << 16) | (REG_V31 << 5) | REG_V31); /* addp v31.4s, v31.4s, v31.4s */
		w32(0x9e660000u | (REG_V31 << 5) | REG_IP1);                 /* fmov x17, d31 */
		w32(0x6ea0c000u | (vb << 16) | (va << 5) | REG_V31);         /* umull2 v31.2d, va.4s, vb.4s */
		w32(0x2ea0c000u | (vb << 16) | (va << 5) | vd);              /* umull vd.2d, va.2s, vb.2s */
		w32(0x6e180400u | (REG_V31 << 5) | vd);                      /* ins vd.d[1], v31.d[0] */
		w32(0x9e670000u | (REG_IP1 << 5) | REG_V31);                 /* fmov d31, x17 */
		w32(0x2ea13800u | (REG_V31 << 5) | REG_V31);                 /* shll v31.2d, v31.2s, #32 */
		w32(0x4ee08400u | (REG_V31 << 16) | (vd << 5) | vd);         /* add vd.2d, vd.2d, v31.2d */
		return;

	case Ovaddss8: case Ovaddss16:
		sz = (uint32_t)(op - Ovaddss8);
		w32(0x4e200c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovaddus8: case Ovaddus16:
		sz = (uint32_t)(op - Ovaddus8);
		w32(0x6e200c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovsubss8: case Ovsubss16:
		sz = (uint32_t)(op - Ovsubss8);
		w32(0x4e202c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovsubus8: case Ovsubus16:
		sz = (uint32_t)(op - Ovsubus8);
		w32(0x6e202c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovmins8: case Ovmins16: case Ovmins32:
		sz = (uint32_t)(op - Ovmins8);
		w32(0x4e206c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovminu8: case Ovminu16: case Ovminu32:
		sz = (uint32_t)(op - Ovminu8);
		w32(0x6e206c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmaxs8: case Ovmaxs16: case Ovmaxs32:
		sz = (uint32_t)(op - Ovmaxs8);
		w32(0x4e206400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmaxu8: case Ovmaxu16: case Ovmaxu32:
		sz = (uint32_t)(op - Ovmaxu8);
		w32(0x6e206400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovavgu8: case Ovavgu16:
		sz = (uint32_t)(op - Ovavgu8);
		w32(0x6e201400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovabs8: case Ovabs16: case Ovabs32: case Ovabs64:
		sz = (uint32_t)(op - Ovabs8);
		w32(0x4e20b800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovpopcnt8:
		w32(0x4e205800u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovshl8: case Ovshl16: case Ovshl32: case Ovshl64:
	case Ovsar8: case Ovsar16: case Ovsar32: case Ovsar64:
	case Ovshr8: case Ovshr16: case Ovshr32: case Ovshr64: {
		int is_sar = INRANGE(op, Ovsar8, Ovsar64);
		int is_right = is_sar || INRANGE(op, Ovshr8, Ovshr64);
		sz = (uint32_t)((op - Ovshl8) % 4);
		uint64_t mask = (1ULL << (3 + sz)) - 1;
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		if (rtype(i->arg[1]) == RCon) {
			/* shl, sshr / ushr by an immediate, 1 to mask */
			uint32_t n = (uint32_t)e->fn->con[i->arg[1].val].bits.i;
			uint32_t w = 8u << sz;
			w32((is_right ? is_sar ? 0x4f000400u : 0x6f000400u : 0x4f005400u)
				| ((is_right ? 2 * w - n : w + n) << 16) | (va << 5) | vd);
			return;
		}
		rb = gpreg(i->arg[1].val);
		/* and w17, w_rb, #mask */
		w32(0x12000000u | enc_logimm(mask, 0) | (rb << 5) | REG_IP1);
		if (is_right)
			w32(0x4b0003e0u | (REG_IP1 << 16) | REG_IP1); /* neg w17, w17 */
		/* dup v31.16b, w17 (low byte of every lane holds signed shift count) */
		w32(0x4e010c00u | (REG_IP1 << 5) | REG_V31);
		/* sshl / ushl vd, va, v31 */
		w32((is_sar ? 0x4e204400u : 0x6e204400u) | (sz << 22)
			| (REG_V31 << 16) | (va << 5) | vd);
		return;
	}

	case Oveq8: case Oveq16: case Oveq32: case Oveq64:
		sz = (uint32_t)(op - Oveq8);
		w32(0x6e208c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovgts8: case Ovgts16: case Ovgts32: case Ovgts64:
		sz = (uint32_t)(op - Ovgts8);
		w32(0x4e203400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovges8: case Ovges16: case Ovges32: case Ovges64:
		sz = (uint32_t)(op - Ovges8);
		w32(0x4e203c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovgtu8: case Ovgtu16: case Ovgtu32:
		sz = (uint32_t)(op - Ovgtu8);
		w32(0x6e203400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovgeu8: case Ovgeu16: case Ovgeu32:
		sz = (uint32_t)(op - Ovgeu8);
		w32(0x6e203c00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovextls8: case Ovextls16: case Ovextls32:
		sz = (uint32_t)(op - Ovextls8);
		w32(0x0f00a400u | ((1u << sz) << 19) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovexths8: case Ovexths16: case Ovexths32:
		sz = (uint32_t)(op - Ovexths8);
		w32(0x4f00a400u | ((1u << sz) << 19) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovextlu8: case Ovextlu16: case Ovextlu32:
		sz = (uint32_t)(op - Ovextlu8);
		w32(0x2f00a400u | ((1u << sz) << 19) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovexthu8: case Ovexthu16: case Ovexthu32:
		sz = (uint32_t)(op - Ovexthu8);
		w32(0x6f00a400u | ((1u << sz) << 19) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovmulls8: case Ovmulls16: case Ovmulls32:
		sz = (uint32_t)(op - Ovmulls8);
		w32(0x0e20c000u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmulhs8: case Ovmulhs16: case Ovmulhs32:
		sz = (uint32_t)(op - Ovmulhs8);
		w32(0x4e20c000u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmullu8: case Ovmullu16: case Ovmullu32:
		sz = (uint32_t)(op - Ovmullu8);
		w32(0x2e20c000u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovmulhu8: case Ovmulhu16: case Ovmulhu32:
		sz = (uint32_t)(op - Ovmulhu8);
		w32(0x6e20c000u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovpairs8: case Ovpairs16:
		sz = (uint32_t)(op - Ovpairs8);
		w32(0x4e202800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovpairu8: case Ovpairu16:
		sz = (uint32_t)(op - Ovpairu8);
		w32(0x6e202800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovdot16:
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		w32(0x0e60c000u | (vb << 16) | (va << 5) | REG_V31); /* smull v31.4s, va.4h, vb.4h */
		w32(0x4e60c000u | (vb << 16) | (va << 5) | vd);      /* smull2 vd.4s, va.8h, vb.8h */
		w32(0x4ea0bc00u | (vd << 16) | (REG_V31 << 5) | vd); /* addp vd.4s, v31.4s, vd.4s */
		return;
	case Ovmulq15:
		w32(0x6e60b400u | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovnars16: case Ovnars32:
	case Ovnaru16: case Ovnaru32: {
		int uns = op == Ovnaru16 || op == Ovnaru32;
		uint32_t base = uns ? 0x2e212800u : 0x0e214800u; /* sqxtun : sqxtn */
		sz = (op == Ovnars32 || op == Ovnaru32) ? 1u : 0u;
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		uint32_t dst = (vd == vb) ? REG_V31 : vd;
		w32(base | (sz << 22) | (va << 5) | dst);
		w32(base | 0x40000000u | (sz << 22) | (vb << 5) | dst);
		e_vmov(vd, dst);
		return;
	}

	case Ovpack:
		vd = fpref(i->to);
		ra = gpreg(i->arg[0].val);
		rb = gpreg(i->arg[1].val);
		w32(0x9e670000u | (ra << 5) | vd); /* fmov dd, xa */
		w32(0x4e181c00u | (rb << 5) | vd); /* ins vd.d[1], xb */
		return;

	case Ovsplat8: case Ovsplat16: case Ovsplat32: case Ovsplat64:
		sz = (uint32_t)(op - Ovsplat8);
		w32(0x4e000c00u | ((1u << sz) << 16) | (gpreg(i->arg[0].val) << 5) | fpref(i->to));
		return;
	case Ovsplats:
		w32(0x4e040400u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovsplatd:
		w32(0x4e080400u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovswiz:
		w32(0x4e000000u | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovshuf: {
		Shuf *sh = &e->fn->shuf[i->imm];
		uchar m0[16], m1[16];
		int has0 = 0, has1 = 0;
		for (int k = 0; k < 16; k++) {
			if (sh->b[k] < 16) {
				m0[k] = sh->b[k];
				m1[k] = 0xff;
				has0 = 1;
			} else {
				m0[k] = 0xff;
				m1[k] = (uchar)(sh->b[k] - 16);
				has1 = 1;
			}
		}
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		if (has0 && !has1) {
			uint64_t lo, hi;
			memcpy(&lo, m0, 8);
			memcpy(&hi, m0 + 8, 8);
			e_loadpool(REG_V31, stashvec(lo, hi));
			w32(0x4e000000u | (REG_V31 << 16) | (va << 5) | vd); /* tbl */
		} else if (!has0 && has1) {
			uint64_t lo, hi;
			memcpy(&lo, m1, 8);
			memcpy(&hi, m1 + 8, 8);
			e_loadpool(REG_V31, stashvec(lo, hi));
			w32(0x4e000000u | (REG_V31 << 16) | (vb << 5) | vd); /* tbl */
		} else {
			uint64_t lo0, hi0, lo1, hi1;
			memcpy(&lo0, m0, 8);
			memcpy(&hi0, m0 + 8, 8);
			memcpy(&lo1, m1, 8);
			memcpy(&hi1, m1 + 8, 8);
			int p0 = stashvec(lo0, hi0);
			int p1 = stashvec(lo1, hi1);
			if (va == vb) {
				/* one table: the first tbl may write over it */
				for (int k = 0; k < 8; k++) {
					m0[k] = sh->b[k] & 15;
					m1[k] = sh->b[k+8] & 15;
				}
				memcpy(&lo0, m0, 8);
				memcpy(&hi0, m1, 8);
				e_loadpool(REG_V31, stashvec(lo0, hi0));
				w32(0x4e000000u | (REG_V31 << 16) | (va << 5) | vd); /* tbl */
			} else if (vd == vb) {
				e_loadpool(REG_V31, p1);
				w32(0x4e000000u | (REG_V31 << 16) | (vb << 5) | vd); /* tbl */
				e_loadpool(REG_V31, p0);
				w32(0x4e001000u | (REG_V31 << 16) | (va << 5) | vd); /* tbx */
			} else {
				e_loadpool(REG_V31, p0);
				w32(0x4e000000u | (REG_V31 << 16) | (va << 5) | vd); /* tbl */
				e_loadpool(REG_V31, p1);
				w32(0x4e001000u | (REG_V31 << 16) | (vb << 5) | vd); /* tbx */
			}
		}
		return;
	}

	case Ovins8: case Ovins16: case Ovins32: case Ovins64:
		sz = (uint32_t)(op - Ovins8);
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		rb = gpreg(i->arg[1].val);
		e_vmov(vd, va);
		imm5 = (((uint32_t)i->imm << 1) | 1u) << sz;
		w32(0x4e001c00u | (imm5 << 16) | (rb << 5) | vd);
		return;
	case Ovinss: case Ovinsd: {
		sz = op == Ovinsd ? 3u : 2u;
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		uint32_t src = vb;
		if (vd == vb && vd != va) {
			e_fmov_reg(op == Ovinsd ? Kd : Ks, REG_V31, vb);
			src = REG_V31;
		}
		e_vmov(vd, va);
		imm5 = (((uint32_t)i->imm << 1) | 1u) << sz;
		w32(0x6e000400u | (imm5 << 16) | (src << 5) | vd);
		return;
	}

	case Ovget8s: case Ovget8u: case Ovget16s: case Ovget16u: {
		int is_signed = op == Ovget8s || op == Ovget16s;
		sz = (op == Ovget16s || op == Ovget16u) ? 1u : 0u;
		imm5 = (((uint32_t)i->imm << 1) | 1u) << sz;
		w32((is_signed ? 0x0e002c00u : 0x0e003c00u)
			| (imm5 << 16) | (fpref(i->arg[0]) << 5) | gpreg(i->to.val));
		return;
	}
	case Ovget32:
		imm5 = (((uint32_t)i->imm << 1) | 1u) << 2;
		if (i->cls == Ks)
			w32(0x5e000400u | (imm5 << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		else
			w32(0x0e003c00u | (imm5 << 16) | (fpref(i->arg[0]) << 5) | gpreg(i->to.val));
		return;
	case Ovget64:
		imm5 = (((uint32_t)i->imm << 1) | 1u) << 3;
		if (i->cls == Kd)
			w32(0x5e000400u | (imm5 << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		else
			w32(0x4e003c00u | (imm5 << 16) | (fpref(i->arg[0]) << 5) | gpreg(i->to.val));
		return;

	case Ovmask8:
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x6f090400u | (va << 5) | REG_V31);            /* ushr v31.16b, va.16b, #7 */
		e_mov_imm(1, REG_IP1, 0x0102040810204080ULL);
		w32(0x4e183c00u | (REG_V31 << 5) | rd);            /* umov xd, v31.d[1] */
		w32(0x9b007c00u | (REG_IP1 << 16) | (rd << 5) | rd); /* mul xd, xd, x17 */
		w32(0xd378fc00u | (rd << 5) | rd);                 /* lsr xd, xd, #56 */
		w32(0x53185c00u | (rd << 5) | rd);                 /* lsl wd, wd, #8 */
		w32(0x4e181c00u | (rd << 5) | REG_V31);            /* ins v31.d[1], xd */
		w32(0x9e660000u | (REG_V31 << 5) | rd);            /* fmov xd, d31 */
		w32(0x9b007c00u | (REG_IP1 << 16) | (rd << 5) | rd); /* mul xd, xd, x17 */
		w32(0xd378fc00u | (rd << 5) | rd);                 /* lsr xd, xd, #56 */
		w32(0x4e183c00u | (REG_V31 << 5) | REG_IP1);       /* umov x17, v31.d[1] */
		w32(0x2a000000u | (REG_IP1 << 16) | (rd << 5) | rd); /* orr wd, wd, w17 */
		return;
	case Ovmask16:
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x6f110400u | (va << 5) | REG_V31);            /* ushr v31.8h, va.8h, #15 */
		w32(0x0e212800u | (REG_V31 << 5) | REG_V31);       /* xtn v31.8b, v31.8h */
		w32(0x9e660000u | (REG_V31 << 5) | rd);            /* fmov xd, d31 */
		e_mov_imm(1, REG_IP1, 0x0102040810204080ULL);
		w32(0x9b007c00u | (REG_IP1 << 16) | (rd << 5) | rd); /* mul xd, xd, x17 */
		w32(0xd378fc00u | (rd << 5) | rd);                 /* lsr xd, xd, #56 */
		return;
	case Ovmask32:
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x6f210400u | (va << 5) | REG_V31);            /* ushr v31.4s, va.4s, #31 */
		w32(0x0e612800u | (REG_V31 << 5) | REG_V31);       /* xtn v31.4h, v31.4s */
		w32(0x0e212800u | (REG_V31 << 5) | REG_V31);       /* xtn v31.8b, v31.8h */
		w32(0x1e260000u | (REG_V31 << 5) | rd);            /* fmov wd, s31 */
		e_mov_imm(0, REG_IP1, 0x01020408u);
		w32(0x1b007c00u | (REG_IP1 << 16) | (rd << 5) | rd); /* mul wd, wd, w17 */
		w32(0x53187c00u | (rd << 5) | rd);                 /* lsr wd, wd, #24 */
		return;
	case Ovmask64:
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x9e660000u | (va << 5) | rd);                 /* fmov xd, da */
		w32(0x4e183c00u | (va << 5) | REG_IP1);            /* umov x17, va.d[1] */
		w32(0xd37ffc00u | (rd << 5) | rd);                 /* lsr xd, xd, #63 */
		w32(0xd37ffc00u | (REG_IP1 << 5) | REG_IP1);       /* lsr x17, x17, #63 */
		w32(0x2a000400u | (REG_IP1 << 16) | (rd << 5) | rd); /* orr wd, wd, w17, lsl #1 */
		return;

	case Ovany:
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x6ea0a400u | (va << 16) | (va << 5) | REG_V31); /* umaxp v31.4s, va.4s, va.4s */
		w32(0x9e660000u | (REG_V31 << 5) | REG_IP1);         /* fmov x17, d31 */
		w32(0xf100001fu | (REG_IP1 << 5));                   /* cmp x17, #0 */
		w32(0x1a9f07e0u | rd);                               /* cset wd, ne */
		return;

	case Ovall8: case Ovall16: case Ovall32:
		sz = (uint32_t)(op - Ovall8);
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x6e31a800u | (sz << 22) | (va << 5) | REG_V31); /* uminv {b,h,s}31, va */
		w32(0x1e260000u | (REG_V31 << 5) | REG_IP1);         /* fmov w17, s31 */
		w32(0x7100001fu | (REG_IP1 << 5));                   /* cmp w17, #0 */
		w32(0x1a9f07e0u | rd);                               /* cset wd, ne */
		return;
	case Ovall64:
		rd = gpreg(i->to.val);
		va = fpref(i->arg[0]);
		w32(0x4ee09800u | (va << 5) | REG_V31);              /* cmeq v31.2d, va.2d, #0 */
		w32(0x5ef1b800u | (REG_V31 << 5) | REG_V31);         /* addp d31, v31.2d */
		w32(0x9e660000u | (REG_V31 << 5) | REG_IP1);         /* fmov x17, d31 */
		w32(0xf100001fu | (REG_IP1 << 5));                   /* cmp x17, #0 */
		w32(0x1a9f17e0u | rd);                               /* cset wd, eq */
		return;

	/* Vector floating-point operations */
	case Ovfadd32: case Ovfadd64:
		sz = (uint32_t)(op - Ovfadd32);
		w32(0x4e20d400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfsub32: case Ovfsub64:
		sz = (uint32_t)(op - Ovfsub32);
		w32(0x4ea0d400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfmul32: case Ovfmul64:
		sz = (uint32_t)(op - Ovfmul32);
		w32(0x6e20dc00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfdiv32: case Ovfdiv64:
		sz = (uint32_t)(op - Ovfdiv32);
		w32(0x6e20fc00u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfmin32: case Ovfmin64:
		sz = (uint32_t)(op - Ovfmin32);
		w32(0x4ea0f400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfmax32: case Ovfmax64:
		sz = (uint32_t)(op - Ovfmax32);
		w32(0x4e20f400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfpmin32: case Ovfpmin64:
		sz = (uint32_t)(op - Ovfpmin32);
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		w32(0x6ea0e400u | (sz << 22) | (vb << 16) | (va << 5) | REG_V31); /* fcmgt v31, va, vb */
		w32(0x6e601c00u | (va << 16) | (vb << 5) | REG_V31);              /* bsl v31.16b, vb.16b, va.16b */
		e_vmov(vd, REG_V31);
		return;
	case Ovfpmax32: case Ovfpmax64:
		sz = (uint32_t)(op - Ovfpmax32);
		vd = fpref(i->to);
		va = fpref(i->arg[0]);
		vb = fpref(i->arg[1]);
		w32(0x6ea0e400u | (sz << 22) | (va << 16) | (vb << 5) | REG_V31); /* fcmgt v31, vb, va */
		w32(0x6e601c00u | (va << 16) | (vb << 5) | REG_V31);              /* bsl v31.16b, vb.16b, va.16b */
		e_vmov(vd, REG_V31);
		return;

	case Ovfabs32: case Ovfabs64:
		sz = (uint32_t)(op - Ovfabs32);
		w32(0x4ea0f800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfneg32: case Ovfneg64:
		sz = (uint32_t)(op - Ovfneg32);
		w32(0x6ea0f800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfsqrt32: case Ovfsqrt64:
		sz = (uint32_t)(op - Ovfsqrt32);
		w32(0x6ea1f800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovffloor32: case Ovffloor64:
		sz = (uint32_t)(op - Ovffloor32);
		w32(0x4e219800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfceil32: case Ovfceil64:
		sz = (uint32_t)(op - Ovfceil32);
		w32(0x4ea18800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovftrunc32: case Ovftrunc64:
		sz = (uint32_t)(op - Ovftrunc32);
		w32(0x4ea19800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfrint32: case Ovfrint64:
		sz = (uint32_t)(op - Ovfrint32);
		w32(0x4e218800u | (sz << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;

	case Ovfeq32: case Ovfeq64:
		sz = (uint32_t)(op - Ovfeq32);
		w32(0x4e20e400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovfne32: case Ovfne64:
		sz = (uint32_t)(op - Ovfne32);
		vd = fpref(i->to);
		w32(0x4e20e400u | (sz << 22) | (fpref(i->arg[1]) << 16) | (fpref(i->arg[0]) << 5) | vd);
		w32(0x6e205800u | (vd << 5) | vd); /* not vd.16b, vd.16b */
		return;
	case Ovflt32: case Ovflt64:
		sz = (uint32_t)(op - Ovflt32);
		/* a < b == b > a */
		w32(0x6ea0e400u | (sz << 22) | (fpref(i->arg[0]) << 16) | (fpref(i->arg[1]) << 5) | fpref(i->to));
		return;
	case Ovfle32: case Ovfle64:
		sz = (uint32_t)(op - Ovfle32);
		/* a <= b == b >= a */
		w32(0x6e20e400u | (sz << 22) | (fpref(i->arg[0]) << 16) | (fpref(i->arg[1]) << 5) | fpref(i->to));
		return;

	case Ovswtofs:
		w32(0x4e21d800u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovuwtofs:
		w32(0x6e21d800u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovswtofd:
		vd = fpref(i->to);
		w32(0x0f20a400u | (fpref(i->arg[0]) << 5) | vd); /* sxtl vd.2d, va.2s */
		w32(0x4e61d800u | (vd << 5) | vd);               /* scvtf vd.2d, vd.2d */
		return;
	case Ovuwtofd:
		vd = fpref(i->to);
		w32(0x2f20a400u | (fpref(i->arg[0]) << 5) | vd); /* uxtl vd.2d, va.2s */
		w32(0x6e61d800u | (vd << 5) | vd);               /* ucvtf vd.2d, vd.2d */
		return;
	case Ovstosis:
		w32(0x4ea1b800u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovstouis:
		w32(0x6ea1b800u | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ovdtosis:
		vd = fpref(i->to);
		w32(0x4ee1b800u | (fpref(i->arg[0]) << 5) | vd); /* fcvtzs vd.2d, va.2d */
		w32(0x0ea14800u | (vd << 5) | vd);               /* sqxtn vd.2s, vd.2d */
		return;
	case Ovdtouis:
		vd = fpref(i->to);
		w32(0x6ee1b800u | (fpref(i->arg[0]) << 5) | vd); /* fcvtzu vd.2d, va.2d */
		w32(0x2ea14800u | (vd << 5) | vd);               /* uqxtn vd.2s, vd.2d */
		return;
	case Ovexts:
		w32(0x0e617800u | (fpref(i->arg[0]) << 5) | fpref(i->to)); /* fcvtl vd.2d, va.2s */
		return;
	case Ovtruncd:
		w32(0x0e616800u | (fpref(i->arg[0]) << 5) | fpref(i->to)); /* fcvtn vd.2s, va.2d */
		return;

	default:
		die("arm64 enc: unhandled vector op %s", optab[op].name);
	}
}

static void e_ins(Ins *i, const Enc *e);

static void
e_loadcon(const Con *c, uint32_t rd, int k)
{
	if (c->type == CAddr) {
		e_loadaddr(rd, c);
		return;
	}
	if (k == Kv) {
		assert(c->type == CVec);
		if (c->bits.i == 0 && c->hi == 0)
			w32(0x6f00e400u | rd); /* movi vd.2d, #0 */
		else if (c->bits.i == -1 && c->hi == -1)
			w32(0x6f07e7e0u | rd); /* movi vd.2d, #0xffffffffffffffff */
		else
			e_loadpool(rd, stashvec((uint64_t)c->bits.i, (uint64_t)c->hi));
		return;
	}
	assert(c->type == CBits);
	if (KBASE(k) == 1) {
		uint32_t is_d = (k == Kd);
		if (is_d ? c->bits.i == 0 : (uint32_t)c->bits.i == 0) {
			w32((is_d ? 0x9e6703e0u : 0x1e2703e0u) | rd); /* fmov d/s, xzr/wzr */
		} else {
			assert(arm64_fpimm((Con *)c, k));
			w32(0x1e201000u | (is_d << 22) | (enc_fpimm(c, k) << 13) | rd);
		}
		return;
	}
	e_mov_imm((uint32_t)KWIDE(k), rd, (uint64_t)c->bits.i);
}

static void
e_ins(Ins *i, const Enc *e)
{
	int op = i->op, k = i->cls;
	uint32_t sf = (uint32_t)(k == Kl);
	uint32_t ftype = (uint32_t)(k == Kd);
	uint32_t rd, rn, rm;
	Con *c;

	if (isatom(op) || INRANGE(op, Oxcas8, Oxcas64)) {
		e_atom(i);
		return;
	}
	if (INRANGE(op, Ovand, Ovtruncd)) {
		e_vec(i, e);
		return;
	}
	if (isload(op) || isvload(op)) {
		rd = KBASE(k) == 1 ? fpref(i->to) : gpreg(i->to.val);
		e_ldst(op, k, rd, i->arg[0], e);
		return;
	}
	if (isstore(op) || isvstore(op)) {
		int is_fp = (op == Ostores || op == Ostored || op == Ostorev);
		uint32_t rt = is_fp ? fpref(i->arg[0]) : gpref(i->arg[0], e->fn);
		/* If a store from IP1 hits an out-of-range slot, bounce via v31. */
		if (!is_fp && rt == REG_IP1 && rtype(i->arg[1]) == RSlot) {
			LsDesc d = ls_desc(op, k);
			uint64_t s = slot_off(i->arg[1], e);
			if (s > (uint64_t)4095 * d.sz || (s & (d.sz - 1)) != 0) {
				if (op == Ostorel) {
					w32(0x9e670000u | (REG_IP1 << 5) | REG_V31); /* fmov d31, x17 */
					e_ldst(Ostored, Kw, REG_V31, i->arg[1], e);
				} else {
					w32(0x1e270000u | (REG_IP1 << 5) | REG_V31); /* fmov s31, w17 */
					e_ldst(Ostores, Kw, REG_V31, i->arg[1], e);
				}
				return;
			}
		}
		e_ldst(op, k, rt, i->arg[1], e);
		return;
	}

	switch (op) {
	case Onop:
		return;
	case Odbgloc:
		codeloc(i->arg[0].val);
		return;

	case Ocopy:
		if (req(i->to, i->arg[0]))
			return;
		if (rtype(i->to) == RSlot) {
			static const int stop[] = {
				[Kw] = Ostorew, [Kl] = Ostorel,
				[Ks] = Ostores, [Kd] = Ostored, [Kv] = Ostorev
			};
			Ref dst = i->to;
			Ref src = i->arg[0];
			if (!isreg(src) && !(KBASE(k) == 0 && arm64_is_zcon(e->fn, src))) {
				Ref scr = KBASE(k) == 0 ? TMP(IP1) : TMP(V31);
				Ins mv = {.op = Ocopy, .cls = k, .to = scr, .arg = {src, R}};
				e_ins(&mv, e);
				src = scr;
			}
			Ins st = {.op = stop[k], .cls = Kw, .arg = {src, dst}};
			e_ins(&st, e);
			return;
		}
		if (rtype(i->arg[0]) == RSlot) {
			Ins ld = {.op = Oload, .cls = k, .to = i->to, .arg = {i->arg[0], R}};
			e_ins(&ld, e);
			return;
		}
		if (rtype(i->arg[0]) == RCon) {
			rd = KBASE(k) == 1 ? fpref(i->to) : gpreg(i->to.val);
			e_loadcon(&e->fn->con[i->arg[0].val], rd, k);
			return;
		}
		if (KBASE(k) == 1)
			e_fmov_reg(k, fpref(i->to), fpref(i->arg[0]));
		else
			e_mov_reg(sf, gpreg(i->to.val), gpreg(i->arg[0].val));
		return;

	case Oswap:
		assert(isreg(i->arg[0]) && isreg(i->arg[1]));
		if (KBASE(k) == 1) {
			uint32_t a = fpref(i->arg[0]), b = fpref(i->arg[1]);
			e_fmov_reg(k, REG_V31, a);
			e_fmov_reg(k, a, b);
			e_fmov_reg(k, b, REG_V31);
		} else {
			uint32_t a = gpreg(i->arg[0].val), b = gpreg(i->arg[1].val);
			e_mov_reg(sf, REG_IP1, a);
			e_mov_reg(sf, a, b);
			e_mov_reg(sf, b, REG_IP1);
		}
		return;

	case Oaddr:
		rd = gpreg(i->to.val);
		if (rtype(i->arg[0]) == RSlot) {
			e_add_const(rd, REG_FP, slot_off(i->arg[0], e));
		} else if (isreg(i->arg[0])) {
			/* hd.c heap(): copy pinned heap register (x28) to a temp */
			e_mov_reg(1, rd, gpreg(i->arg[0].val));
		} else
			die("arm64 enc: unhandled Oaddr operand");
		return;

	case Osalloc:
		if (rtype(i->arg[0]) == RCon) {
			e_sp_adj(1, (uint64_t)e->fn->con[i->arg[0].val].bits.i);
		} else {
			rm = gpreg(i->arg[0].val);
			w32(0xcb206000u | (rm << 16) | (REG_SP << 5) | REG_SP); /* sub sp, sp, xm */
		}
		if (!req(i->to, R))
			e_mov_reg(1, gpreg(i->to.val), REG_SP);
		return;

	case Ocall:
		if (rtype(i->arg[0]) == RCon) {
			c = &e->fn->con[i->arg[0].val];
			assert(c->type == CAddr && c->sym.type == SGlo && c->bits.i == 0);
			coderel(0, QBE_AARCH64_CALL26, objref(c->sym), 0);
			w32(0x94000000u); /* bl sym */
		} else {
			w32(0xd63f0000u | (gpreg(i->arg[0].val) << 5)); /* blr xn */
		}
		return;

	/* Integer & FP arithmetic */
	case Oadd:
		if (KBASE(k) == 1) {
			w32(0x1e202800u | (ftype << 22) | (fpref(i->arg[1]) << 16)
				| (fpref(i->arg[0]) << 5) | fpref(i->to));
			return;
		}
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		if (rtype(i->arg[1]) == RCon) {
			e_add_imm(sf, rd, rn, (uint64_t)e->fn->con[i->arg[1].val].bits.i);
		} else {
			rm = gpreg(i->arg[1].val);
			if (rd == REG_SP || rn == REG_SP)
				w32((sf << 31) | 0x0b206000u | (rm << 16) | (rn << 5) | rd);
			else
				w32((sf << 31) | 0x0b000000u | (rm << 16) | (rn << 5) | rd);
		}
		return;

	case Osub:
		if (KBASE(k) == 1) {
			w32(0x1e203800u | (ftype << 22) | (fpref(i->arg[1]) << 16)
				| (fpref(i->arg[0]) << 5) | fpref(i->to));
			return;
		}
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		if (rtype(i->arg[1]) == RCon) {
			e_sub_imm(sf, rd, rn, (uint64_t)e->fn->con[i->arg[1].val].bits.i);
		} else {
			rm = gpreg(i->arg[1].val);
			if (rd == REG_SP || rn == REG_SP)
				w32((sf << 31) | 0x4b206000u | (rm << 16) | (rn << 5) | rd);
			else
				w32((sf << 31) | 0x4b000000u | (rm << 16) | (rn << 5) | rd);
		}
		return;

	case Oneg:
		if (KBASE(k) == 1)
			w32(0x1e214000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		else
			w32((sf << 31) | 0x4b0003e0u | (gpref(i->arg[0], e->fn) << 16) | gpreg(i->to.val));
		return;

	case Omul:
		if (KBASE(k) == 1)
			w32(0x1e200800u | (ftype << 22) | (fpref(i->arg[1]) << 16)
				| (fpref(i->arg[0]) << 5) | fpref(i->to));
		else
			w32((sf << 31) | 0x1b007c00u | (gpreg(i->arg[1].val) << 16)
				| (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Osmulh:
		w32(0x9b407c00u | (gpreg(i->arg[1].val) << 16)
			| (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oumulh:
		w32(0x9bc07c00u | (gpreg(i->arg[1].val) << 16)
			| (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;

	case Odiv: case Oudiv: case Orem: case Ourem:
		if (KBASE(k) == 1) {
			w32(0x1e201800u | (ftype << 22) | (fpref(i->arg[1]) << 16)
				| (fpref(i->arg[0]) << 5) | fpref(i->to));
			return;
		}
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		rm = gpreg(i->arg[1].val);
		if (e->fn->traps) {
			/* ARM64 sdiv/udiv do not trap on 0 or INT_MIN / -1. */
			w32((sf << 31) | 0x35000040u | rm); /* cbnz rm, +8 */
			w32(TRAP_DIV_BY_ZERO);              /* udf #TRAP_DIV_BY_ZERO */
			if (op == Odiv) {
				w32((sf << 31) | 0x3100041fu | (rm << 5)); /* cmn rm, #1 */
				w32(0x54000081u);                          /* b.ne +16 */
				/* eor ip1, rn, #INT_MIN (N=sf, immr=1, imms=0) */
				w32((sf << 31) | 0x52010000u | (sf << 22) | (rn << 5) | REG_IP1);
				w32((sf << 31) | 0x35000040u | REG_IP1);   /* cbnz ip1, +8 */
				w32(TRAP_OVERFLOW);                        /* udf #TRAP_OVERFLOW */
			}
		}
		{
			uint32_t sdiv_bit = (op == Odiv || op == Orem) ? 0x0400u : 0x0000u;
			if (op == Odiv || op == Oudiv) {
				w32((sf << 31) | 0x1ac00800u | sdiv_bit | (rm << 16) | (rn << 5) | rd);
			} else {
				w32((sf << 31) | 0x1ac00800u | sdiv_bit | (rm << 16) | (rn << 5) | REG_IP1);
				w32((sf << 31) | 0x1b008000u | (rm << 16) | (rn << 10) | (REG_IP1 << 5) | rd);
			}
		}
		return;

	/* Bitwise & shifts */
	case Oand: case Oor: case Oxor:
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		if (rtype(i->arg[1]) == RCon) {
			uint32_t base = op == Oand ? 0x12000000u : op == Oor ? 0x32000000u : 0x52000000u;
			w32((sf << 31) | base | enc_logimm((uint64_t)e->fn->con[i->arg[1].val].bits.i, (int)sf)
				| (rn << 5) | rd);
		} else {
			uint32_t base = op == Oand ? 0x0a000000u : op == Oor ? 0x2a000000u : 0x4a000000u;
			w32((sf << 31) | base | (gpreg(i->arg[1].val) << 16) | (rn << 5) | rd);
		}
		return;
	case Oxandn:
		/* bic rd, arg[1], arg[0] (= arg[1] & ~arg[0]) */
		w32((sf << 31) | 0x0a200000u | (gpreg(i->arg[0].val) << 16)
			| (gpref(i->arg[1], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oaadd: case Oasub: case Oaand: case Oaor: case Oaxor: case Oabic: {
		static const uint32_t abase[6] = {
			0x0b000000u, 0x4b000000u, 0x0a000000u,
			0x2a000000u, 0x4a000000u, 0x0a200000u,
		};
		uint32_t st = (uint32_t)(i->imm >> 6) & 3u;
		uint32_t sh = (uint32_t)(i->imm & 63);
		w32((sf << 31) | abase[op - Oaadd] | (st << 22)
			| (gpreg(i->arg[1].val) << 16) | (sh << 10)
			| (gpreg(i->arg[0].val) << 5) | gpreg(i->to.val));
		return;
	}

	case Oshl: case Oshr: case Osar: case Orotr:
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		if (rtype(i->arg[1]) == RCon) {
			uint32_t bits = sf ? 64u : 32u;
			uint32_t sh = (uint32_t)e->fn->con[i->arg[1].val].bits.i & (bits - 1u);
			if (sh == 0) {
				e_mov_reg(sf, rd, rn);
			} else if (op == Oshl) {
				/* ubfm rd, rn, #(bits-sh), #(bits-1-sh) */
				w32((sf << 31) | 0x53000000u | (sf << 22)
					| ((bits - sh) << 16) | ((bits - 1u - sh) << 10) | (rn << 5) | rd);
			} else if (op == Oshr) {
				/* ubfm rd, rn, #sh, #(bits-1) */
				w32((sf << 31) | 0x53000000u | (sf << 22)
					| (sh << 16) | ((bits - 1u) << 10) | (rn << 5) | rd);
			} else if (op == Osar) {
				/* sbfm rd, rn, #sh, #(bits-1) */
				w32((sf << 31) | 0x13000000u | (sf << 22)
					| (sh << 16) | ((bits - 1u) << 10) | (rn << 5) | rd);
			} else {
				/* extr rd, rn, rn, #sh */
				w32((sf << 31) | 0x13800000u | (sf << 22)
					| (rn << 16) | (sh << 10) | (rn << 5) | rd);
			}
		} else {
			uint32_t op2 = op == Oshl ? 0x2000u : op == Oshr ? 0x2400u
				: op == Osar ? 0x2800u : 0x2c00u;
			w32((sf << 31) | 0x1ac00000u | op2
				| (gpreg(i->arg[1].val) << 16) | (rn << 5) | rd);
		}
		return;

	case Orotl:
		/* Register-count rotate left: neg w17, w_rm; rorv rd, rn, r17 */
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		rm = gpreg(i->arg[1].val);
		w32(0x4b0003e0u | (rm << 16) | REG_IP1); /* neg w17, wm */
		w32((sf << 31) | 0x1ac02c00u | (REG_IP1 << 16) | (rn << 5) | rd); /* rorv */
		return;

	case Olzcnt:
		w32((sf << 31) | 0x5ac01000u | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Otzcnt:
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		w32((sf << 31) | 0x5ac00000u | (rn << 5) | rd); /* rbit */
		w32((sf << 31) | 0x5ac01000u | (rd << 5) | rd); /* clz */
		return;
	case Opopcnt:
		rd = gpreg(i->to.val);
		rn = gpref(i->arg[0], e->fn);
		w32((sf ? 0x9e670000u : 0x1e270000u) | (rn << 5) | REG_V31); /* fmov d31/s31, xn/wn */
		w32(0x0e205800u | (REG_V31 << 5) | REG_V31);                 /* cnt v31.8b, v31.8b */
		w32(0x0e31b800u | (REG_V31 << 5) | REG_V31);                 /* addv b31, v31.8b */
		w32(0x1e260000u | (REG_V31 << 5) | rd);                      /* fmov wd, s31 */
		return;
	case Obswap:
		w32((sf << 31) | 0x5ac00800u | (sf << 10) | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;

	/* Extensions & truncations */
	case Oextsb:
		w32((sf << 31) | 0x13001c00u | (sf << 22) | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oextub:
		w32(0x53001c00u | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oextsh:
		w32((sf << 31) | 0x13003c00u | (sf << 22) | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oextuh:
		w32(0x53003c00u | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oextsw:
		w32(0x93407c00u | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
		return;
	case Oextuw:
	case Otruncl:
		/* Always emit 32-bit mov even when rd == rn to clear bits 63..32. */
		w32(0x2a0003e0u | (gpref(i->arg[0], e->fn) << 16) | gpreg(i->to.val));
		return;

	/* Scalar floating-point unary/binary/convert */
	case Osqrt:
		w32(0x1e21c000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ofloor:
		w32(0x1e254000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Oceil:
		w32(0x1e24c000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Oftrunc:
		w32(0x1e25c000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Orint:
		w32(0x1e244000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ofabs:
		w32(0x1e20c000u | (ftype << 22) | (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ofmin:
		w32(0x1e205800u | (ftype << 22) | (fpref(i->arg[1]) << 16)
			| (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ofmax:
		w32(0x1e204800u | (ftype << 22) | (fpref(i->arg[1]) << 16)
			| (fpref(i->arg[0]) << 5) | fpref(i->to));
		return;
	case Ofcopysign: {
		uint32_t vd = fpref(i->to), va = fpref(i->arg[0]), vb = fpref(i->arg[1]);
		if (k == Kd) {
			w32(0xb24103f1u);                             /* orr x17, xzr, #0x8000000000000000 */
			w32(0x9e670000u | (REG_IP1 << 5) | REG_V31);  /* fmov d31, x17 */
			w32(0x2e601c00u | (va << 16) | (vb << 5) | REG_V31); /* bsl v31.8b, vb.8b, va.8b */
			w32(0x1e604000u | (REG_V31 << 5) | vd);       /* fmov dd, d31 */
		} else {
			w32(0x320103f1u);                             /* orr w17, wzr, #0x80000000 */
			w32(0x1e270000u | (REG_IP1 << 5) | REG_V31);  /* fmov s31, w17 */
			w32(0x2e601c00u | (va << 16) | (vb << 5) | REG_V31); /* bsl v31.8b, vb.8b, va.8b */
			w32(0x1e204000u | (REG_V31 << 5) | vd);       /* fmov sd, s31 */
		}
		return;
	}
	case Oexts:
		w32(0x1e22c000u | (fpref(i->arg[0]) << 5) | fpref(i->to)); /* fcvt dd, sn */
		return;
	case Otruncd:
		w32(0x1e624000u | (fpref(i->arg[0]) << 5) | fpref(i->to)); /* fcvt sd, dn */
		return;
	case Ocast:
		switch (k) {
		case Kw: w32(0x1e260000u | (fpref(i->arg[0]) << 5) | gpreg(i->to.val)); return;
		case Kl: w32(0x9e660000u | (fpref(i->arg[0]) << 5) | gpreg(i->to.val)); return;
		case Ks: w32(0x1e270000u | (gpref(i->arg[0], e->fn) << 5) | fpref(i->to)); return;
		case Kd: w32(0x9e670000u | (gpref(i->arg[0], e->fn) << 5) | fpref(i->to)); return;
		default: die("arm64 enc: bad Ocast class");
		}
	case Ostosi: case Odtosi: {
		uint32_t src_d = (op == Odtosi);
		uint32_t vn = fpref(i->arg[0]);
		rd = gpreg(i->to.val);
		w32((sf << 31) | 0x1e380000u | (src_d << 22) | (vn << 5) | rd); /* fcvtzs rd, vn */
		if (e->fn->traps && k == Kl) {
			/* selfhost/src/qbe/arithmetic.hd::truncate expects INT64_MIN for NaN
			 * and >= 2^63 (x86 cvttsd2siq convention). Neither f32 nor f64 can
			 * represent INT64_MAX exactly, so rd == INT64_MAX iff >= 2^63. */
			w32(0x1e202000u | (src_d << 22) | (vn << 16) | (vn << 5)); /* fcmp vn, vn */
			w32(0xb24103f1u);                                          /* orr x17, xzr, #INT64_MIN */
			w32(0x9a806000u | (rd << 16) | (REG_IP1 << 5) | rd);       /* csel xd, x17, xd, vs */
			w32(0xb100041fu | (rd << 5));                              /* cmn xd, #1 (V=1 iff INT64_MAX) */
			w32(0x9a806000u | (rd << 16) | (REG_IP1 << 5) | rd);       /* csel xd, x17, xd, vs */
		}
		return;
	}
	case Ostosis: case Odtosis: {
		uint32_t src_d = (op == Odtosis);
		w32((sf << 31) | 0x1e380000u | (src_d << 22) | (fpref(i->arg[0]) << 5) | gpreg(i->to.val));
		return;
	}
	case Ostoui: case Odtoui: case Ostouis: case Odtouis: {
		uint32_t src_d = (op == Odtoui || op == Odtouis);
		w32((sf << 31) | 0x1e390000u | (src_d << 22) | (fpref(i->arg[0]) << 5) | gpreg(i->to.val));
		return;
	}
	case Oswtof:
		w32(0x1e220000u | (ftype << 22) | (gpref(i->arg[0], e->fn) << 5) | fpref(i->to));
		return;
	case Ouwtof:
		w32(0x1e230000u | (ftype << 22) | (gpref(i->arg[0], e->fn) << 5) | fpref(i->to));
		return;
	case Osltof:
		w32(0x9e220000u | (ftype << 22) | (gpref(i->arg[0], e->fn) << 5) | fpref(i->to));
		return;
	case Oultof:
		w32(0x9e230000u | (ftype << 22) | (gpref(i->arg[0], e->fn) << 5) | fpref(i->to));
		return;

	/* Comparisons, flags, conditional select */
	case Oacmp:
	case Oacmn: {
		uint32_t is_cmn = (op == Oacmn);
		rn = gpref(i->arg[0], e->fn);
		if (rtype(i->arg[1]) == RCon) {
			uint64_t n = (uint64_t)e->fn->con[i->arg[1].val].bits.i;
			uint32_t base = is_cmn ? 0x3100001fu : 0x7100001fu;
			if (n <= 0xfff)
				w32((sf << 31) | base | ((uint32_t)n << 10) | (rn << 5));
			else
				w32((sf << 31) | base | (1u << 22) | ((uint32_t)(n >> 12) << 10) | (rn << 5));
		} else {
			uint32_t base = is_cmn ? 0x2b00001fu : 0x6b00001fu;
			rm = gpreg(i->arg[1].val);
			if (rn == REG_SP)
				w32((sf << 31) | (is_cmn ? 0x2b20601fu : 0x6b20601fu) | (rm << 16) | (rn << 5));
			else
				w32((sf << 31) | base | (rm << 16) | (rn << 5));
		}
		return;
	}
	case Oacmpsx:
		w32(0xeb20c01fu | (gpreg(i->arg[1].val) << 16) | (gpref(i->arg[0], e->fn) << 5));
		return;
	case Oatst:
		rn = gpref(i->arg[0], e->fn);
		if (rtype(i->arg[1]) == RCon) {
			w32((sf << 31) | 0x7200001fu
				| enc_logimm((uint64_t)e->fn->con[i->arg[1].val].bits.i, (int)sf)
				| (rn << 5));
		} else {
			w32((sf << 31) | 0x6a00001fu | (gpreg(i->arg[1].val) << 16) | (rn << 5));
		}
		return;
	case Oafcmp:
		rn = fpref(i->arg[0]);
		if (rtype(i->arg[1]) == RCon)
			w32(0x1e202008u | (ftype << 22) | (rn << 5)); /* fcmp vn, #0.0 */
		else
			w32(0x1e202000u | (ftype << 22) | (fpref(i->arg[1]) << 16) | (rn << 5));
		return;

	default:
		if (INRANGE(op, Oflag, Oflag1)) {
			uint32_t cc = armcc[op - Oflag] ^ 1u; /* cset = csinc rd, zr, zr, !cc */
			w32((sf << 31) | 0x1a9f07e0u | (cc << 12) | gpreg(i->to.val));
			return;
		}
		if (isxsel(op)) {
			uint32_t cc = armcc[op - Oxsel];
			if (KBASE(k) == 1)
				w32(0x1e200c00u | (ftype << 22) | (fpref(i->arg[1]) << 16)
					| (cc << 12) | (fpref(i->arg[0]) << 5) | fpref(i->to));
			else
				w32((sf << 31) | 0x1a800000u | (gpref(i->arg[1], e->fn) << 16)
					| (cc << 12) | (gpref(i->arg[0], e->fn) << 5) | gpreg(i->to.val));
			return;
		}
		die("arm64 enc: unhandled op %s(%d)", optab[op].name, k);
	}
}

/* Jump table dispatch using obj.c's ADRP21 + ADD12 + relative 32-bit offsets. */
static void
e_jtbl(Blk *b, const Enc *e, int preloaded)
{
	uint32_t idx;

	if (preloaded) {
		idx = REG_IP0;
	} else if (rtype(b->jmp.arg) == RSlot) {
		e_ldst(Oload, Kw, REG_IP0, b->jmp.arg, e);
		idx = REG_IP0;
	} else {
		assert(isreg(b->jmp.arg));
		idx = gpreg(b->jmp.arg.val);
	}
	if (!qbe_jtbl_bounds_proven(b, e->fn)) {
		if (b->njtbl <= 4095) {
			w32(0x7100001fu | (b->njtbl << 10) | (idx << 5)); /* cmp w_idx, #njtbl */
		} else {
			e_mov_imm(0, REG_IP1, b->njtbl);
			w32(0x6b00001fu | (REG_IP1 << 16) | (idx << 5)); /* cmp w_idx, w17 */
		}
		codejcc(armcc[Ciuge], b->s1->id); /* b.hs default */
	}
	w32(0x90000000u | REG_IP1);                   /* adrp x17, jt@page */
	w32(0x91000000u | (REG_IP1 << 5) | REG_IP1);  /* add x17, x17, jt@pageoff */
	codejtbl(b->jt);
	/* ldrsw x16, [x17, w_idx, uxtw #2] (size=2, V=0, opc=2, opt=010, S=1) */
	w32(0xb8a05800u | (idx << 16) | (REG_IP1 << 5) | REG_IP0);
	w32(0x8b000000u | (REG_IP0 << 16) | (REG_IP1 << 5) | REG_IP1); /* add x17, x17, x16 */
	w32(0xd61f0000u | (REG_IP1 << 5));                             /* br x17 */
}

void
arm64_encfn(Fn *fn)
{
	Enc e = {.fn = fn};
	Blk *b, *next, *s1, *s2, *t, *prev_blk = 0;
	Ins *i, *carry = 0, *carry_cmp = 0;
	uint64_t *live_map;
	int lbl, apart = 0, framed;

	/* hd makes no function with variable arguments, whose registers
	 * this prologue would have to save */
	assert(!fn->vararg || T.apple);
	fn->njt = 0;
	for (b = fn->start; b; b = b->link)
		if (b->jmp.type == Jjtbl && !b->jtbl_owner)
			b->jt = fn->njt++;
	for (b = fn->start; b; b = b->link)
		if (b->jmp.type == Jjtbl && b->jtbl_owner)
			b->jt = b->jtbl_owner->jt;

	objfnstart(fn);
	framelayout(&e);
	live_map = arm64_compute_gpr_out(fn);
	codeframe(e.frameless ? 0 : (uint)(e.frame + 16));
	framed = !fn->late && !e.frameless;
	if (!fn->late && !e.frameless)
		e_prologue(&e);

	for (lbl = 0, b = fn->start; b; b = b->link) {
		if (b->cold && !apart && b != fn->start && fn->apart) {
			codecold(framed);
			apart = 1;
		}
		next = b->link;
		if (next && next->cold && !b->cold && fn->apart)
			next = 0;

		uint64_t live_out = live_map[b->id];
		Ins *tail = b->jmp.type == Jtail ? lastcall(b) : 0;
		Ins *cbz_ins = arm64_can_fuse_cbz(b, fn);
		Ins *flag_ins = arm64_can_fuse_flag_cbz(b, cbz_ins, live_out);
		uint tbz_bit = 0;
		int tbz = 0;
		uint32_t w32_mask = 0;
		if (!cbz_ins) {
			cbz_ins = arm64_tbz_ins(b, fn, &tbz_bit);
			tbz = cbz_ins != 0;
		}
		Ins *mov64 = b->npred > 1 ? 0 : carry;
		carry = 0;

		if (lbl || b->npred > 1) {
			uint p;
			for (p = 0; p < b->npred; p++)
				if (b->pred[p]->id >= b->id && !apart
				&& !b->pred[p]->cold
				&& (b->weight < 0 || 4 * b->pred[p]->weight >= b->weight))
					break;
			if (p != b->npred)
				codealign(b->id);
			codelbl(b->id);
		}

		if (fn->late) {
			if (b->frame == FrMake || b->frame == FrTrap || b->frame == FrKeep
			|| framed != (b->frame == FrOwn))
				codeframed(b->frame == FrOwn);
			framed = b->frame != FrNone;
			switch (b->frame) {
			case FrNone:
			case FrOwn:
				break;
			case FrMake:
				e_prologue(&e);
				break;
			case FrTrap:
				e_trapframe();
				break;
			case FrKeep:
				e_keepstart(&e);
				break;
			default:
				die("arm64 enc: unhandled frame %d", b->frame);
			}
		}

		Ins *last_cmp = (!lbl && b->npred == 1 && b->pred[0] == prev_blk
			&& !(fn->late && (b->frame == FrMake || b->frame == FrTrap || b->frame == FrKeep)))
			? carry_cmp : 0;
		carry_cmp = 0;
		prev_blk = b;
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i == cbz_ins || i == flag_ins) {
				w32_mask = 0;
				last_cmp = 0;
				continue;
			}
			if (arm64_moveback(b->ins, i, mov64))
				continue;
			if (i->op == Oextuw && req(i->to, i->arg[0])
			&& isreg(i->to) && i->to.val >= R0 && i->to.val <= LR
			&& (w32_mask & W32BIT(i->to.val)))
				continue;

			/* ubfx: shr + (extub | extuh | and mask) or and mask + shr */
			ArmUbfx ub;
			if ((i->op == Oshr || i->op == Oand) && i + 1 < &b->ins[b->nins]
			&& i + 1 != cbz_ins && i + 1 != flag_ins
			&& arm64_ubfx(fn, i, i + 1, &b->ins[b->nins], live_out, &ub)) {
				uint32_t sf = (uint32_t)(i->cls == Kl);
				uint32_t imms = ub.lsb + ub.width - 1u;
				w32((sf << 31) | 0x53000000u | (sf << 22)
					| (ub.lsb << 16) | (imms << 10)
					| (gpreg(i->arg[0].val) << 5) | gpreg(i[1].to.val));
				uint32_t bit = W32BIT(i[1].to.val);
				w32_mask = ub.width <= 32 ? w32_mask | bit : w32_mask & ~bit;
				if (last_cmp && arm64_clobbers_cmp(i + 1, last_cmp))
					last_cmp = 0;
				i++;
				continue;
			}

			/* madd / msub: mul + add/sub */
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins
			&& i->op == Omul && KBASE(i->cls) == 0
			&& isreg(i->to) && isreg(i->arg[0]) && isreg(i->arg[1])) {
				Ins *i1 = i + 1;
				if (i1->cls == i->cls && isreg(i1->to)
				&& (req(i1->to, i->to) || arm64_reg_dead_after(fn, i1 + 1, &b->ins[b->nins], i->to, live_out))) {
					uint32_t sf = (uint32_t)(i->cls == Kl);
					if (i1->op == Osub && isreg(i1->arg[0])
					&& req(i1->arg[1], i->to) && !req(i1->arg[0], i->to)) {
						w32((sf << 31) | 0x1b008000u
							| (gpreg(i->arg[1].val) << 16)
							| (gpreg(i1->arg[0].val) << 10)
							| (gpreg(i->arg[0].val) << 5)
							| gpreg(i1->to.val));
						w32_mask = arm64_w32_mask(i1, w32_mask);
						if (last_cmp && arm64_clobbers_cmp(i1, last_cmp))
							last_cmp = 0;
						i++;
						continue;
					}
					if (i1->op == Oadd
					&& ((isreg(i1->arg[0]) && req(i1->arg[1], i->to) && !req(i1->arg[0], i->to))
					 || (isreg(i1->arg[1]) && req(i1->arg[0], i->to) && !req(i1->arg[1], i->to)))) {
						Ref ra_ref = req(i1->arg[1], i->to) ? i1->arg[0] : i1->arg[1];
						w32((sf << 31) | 0x1b000000u
							| (gpreg(i->arg[1].val) << 16)
							| (gpreg(ra_ref.val) << 10)
							| (gpreg(i->arg[0].val) << 5)
							| gpreg(i1->to.val));
						w32_mask = arm64_w32_mask(i1, w32_mask);
						if (last_cmp && arm64_clobbers_cmp(i1, last_cmp))
							last_cmp = 0;
						i++;
						continue;
					}
				}
			}

			/* Shifted-operand ALU: (shl|shr|sar|rotr) + (add|sub|and|or|xor|bic) */
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins
			&& (i->op == Oshl || i->op == Oshr || i->op == Osar || i->op == Orotr)
			&& KBASE(i->cls) == 0 && isreg(i->to) && isreg(i->arg[0])
			&& i->arg[0].val != SP && rtype(i->arg[1]) == RCon) {
				Con *sc = &fn->con[i->arg[1].val];
				if (sc->type == CBits) {
					uint maxsh = i->cls == Kl ? 63u : 31u;
					uint sh = (uint)sc->bits.i & maxsh;
					Ins *i1 = i + 1;
					if (sh >= 1 && i1->cls == i->cls && isreg(i1->to) && i1->to.val != SP
					&& (req(i1->to, i->to) || arm64_reg_dead_after(fn, i1 + 1, &b->ins[b->nins], i->to, live_out))) {
						uint32_t base =
							i1->op == Oadd && i->op != Orotr ? 0x0b000000u :
							i1->op == Osub && i->op != Orotr ? 0x4b000000u :
							i1->op == Oand ? 0x0a000000u :
							i1->op == Oor  ? 0x2a000000u :
							i1->op == Oxor ? 0x4a000000u :
							i1->op == Oxandn ? 0x0a200000u : 0;
						Ref ra_ref =
							i1->op == Oxandn ? (req(i1->arg[0], i->to) ? i1->arg[1] : R)
							: req(i1->arg[1], i->to) ? i1->arg[0]
							: i1->op != Osub && req(i1->arg[0], i->to) ? i1->arg[1] : R;
						if (base && isreg(ra_ref) && ra_ref.val != SP && !req(ra_ref, i->to)) {
							uint32_t sf = (uint32_t)(i->cls == Kl);
							uint32_t stype = i->op == Oshl ? 0u : i->op == Oshr ? 1u
								: i->op == Osar ? 2u : 3u;
							w32((sf << 31) | base | (stype << 22)
								| (gpreg(i->arg[0].val) << 16)
								| (sh << 10)
								| (gpreg(ra_ref.val) << 5)
								| gpreg(i1->to.val));
							w32_mask = arm64_w32_mask(i1, w32_mask);
							if (last_cmp && arm64_clobbers_cmp(i1, last_cmp))
								last_cmp = 0;
							i++;
							continue;
						}
					}
				}
			}

			/* Pair adjacent spill-slot loads/stores into ldp/stp */
			ArmSlotPair pair;
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins
			&& arm64_slotpair(i, e.padding, &pair)) {
				uint32_t rlo = pair.lo < 0 ? REG_ZR
					: (KBASE(pair.cls) ? fpreg(pair.lo) : gpreg(pair.lo));
				uint32_t rhi = pair.hi < 0 ? REG_ZR
					: (KBASE(pair.cls) ? fpreg(pair.hi) : gpreg(pair.hi));
				e_pair(pair.load, pair.cls, rlo, rhi, REG_FP, (int64_t)pair.offset);
				w32_mask = arm64_w32_mask(i + 1, arm64_w32_mask(i, w32_mask));
				if (last_cmp && (arm64_clobbers_cmp(i, last_cmp) || arm64_clobbers_cmp(i + 1, last_cmp)))
					last_cmp = 0;
				i++;
				continue;
			}

			/* Pair adjacent memory loads/stores into ldp/stp */
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins) {
				Ins *i1 = i + 1;
				int b0, b1;
				int64_t o0, o1;
				int c0 = i->op == Oloaduw ? Kw : (i->op == Oload ? i->cls : -1);
				int c1 = i1->op == Oloaduw ? Kw : (i1->op == Oload ? i1->cls : -1);
				if (c0 >= 0 && c0 == c1
				&& (c0 == Kl || c0 == Kd || c0 == Kw || c0 == Ks || c0 == Kv)
				&& isreg(i->to) && isreg(i1->to)
				&& i->to.val != SP && i1->to.val != SP
				&& i->to.val != i1->to.val
				&& arm64_mem_base_off(i->arg[0], fn, &b0, &o0)
				&& arm64_mem_base_off(i1->arg[0], fn, &b1, &o1)
				&& b0 == b1 && i->to.val != b0) {
					int64_t step = c0 == Kv ? 16 : (c0 == Kl || c0 == Kd) ? 8 : 4;
					int64_t mino = -64 * step, maxo = 63 * step;
					int asc = (o0 >= mino && o0 <= maxo && o1 == o0 + step);
					int desc = (o1 >= mino && o1 <= maxo && o0 == o1 + step);
					if (asc || desc) {
						int64_t lo_off = desc ? o1 : o0;
						if ((lo_off & (step - 1)) == 0) {
							int r_lo = desc ? i1->to.val : i->to.val;
							int r_hi = desc ? i->to.val : i1->to.val;
							uint32_t u1 = KBASE(c0) ? fpreg(r_lo) : gpreg(r_lo);
							uint32_t u2 = KBASE(c0) ? fpreg(r_hi) : gpreg(r_hi);
							e_pair(1, c0, u1, u2, gpreg(b0), lo_off);
							w32_mask = arm64_w32_mask(i + 1, arm64_w32_mask(i, w32_mask));
							if (last_cmp && (arm64_clobbers_cmp(i, last_cmp) || arm64_clobbers_cmp(i + 1, last_cmp)))
								last_cmp = 0;
							i++;
							continue;
						}
					}
				}
				if ((i->op == Ostorel || i->op == Ostored || i->op == Ostorew
				  || i->op == Ostores || i->op == Ostorev)
				&& i1->op == i->op
				&& arm64_mem_base_off(i->arg[1], fn, &b0, &o0)
				&& arm64_mem_base_off(i1->arg[1], fn, &b1, &o1)
				&& b0 == b1) {
					int is_int = (i->op == Ostorel || i->op == Ostorew);
					int v0 = -2, v1 = -2;
					if (isreg(i->arg[0]) && i->arg[0].val != SP)
						v0 = i->arg[0].val;
					else if (is_int && arm64_is_zcon(fn, i->arg[0]))
						v0 = -1;
					if (isreg(i1->arg[0]) && i1->arg[0].val != SP)
						v1 = i1->arg[0].val;
					else if (is_int && arm64_is_zcon(fn, i1->arg[0]))
						v1 = -1;
					if (v0 != -2 && v1 != -2) {
						int sc = i->op == Ostorev ? Kv : i->op == Ostored ? Kd
							: i->op == Ostorel ? Kl : i->op == Ostores ? Ks : Kw;
						int64_t step = sc == Kv ? 16 : (sc == Kl || sc == Kd) ? 8 : 4;
						int64_t mino = -64 * step, maxo = 63 * step;
						int asc = (o0 >= mino && o0 <= maxo && o1 == o0 + step);
						int desc = (o1 >= mino && o1 <= maxo && o0 == o1 + step);
						if (asc || desc) {
							int64_t lo_off = desc ? o1 : o0;
							if ((lo_off & (step - 1)) == 0) {
								int r_lo = desc ? v1 : v0;
								int r_hi = desc ? v0 : v1;
								uint32_t u1 = r_lo < 0 ? REG_ZR
									: (KBASE(sc) ? fpreg(r_lo) : gpreg(r_lo));
								uint32_t u2 = r_hi < 0 ? REG_ZR
									: (KBASE(sc) ? fpreg(r_hi) : gpreg(r_hi));
								e_pair(0, sc, u1, u2, gpreg(b0), lo_off);
								i++;
								continue;
							}
						}
					}
				}
			}

			/* cinc: add tmp, ra, #1; cmp ...; csel ra, tmp, ra, cc */
			if (i + 2 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 2 != cbz_ins
			&& i + 1 != flag_ins && i + 2 != flag_ins
			&& i->op == Oadd && KBASE(i->cls) == 0
			&& isreg(i->to) && i->to.val != SP) {
				Ref ra = R;
				int is_inc1 = 0;
				if (isreg(i->arg[0]) && i->arg[0].val != SP && !req(i->arg[0], i->to)
				&& rtype(i->arg[1]) == RCon && fn->con[i->arg[1].val].type == CBits
				&& fn->con[i->arg[1].val].bits.i == 1) {
					ra = i->arg[0];
					is_inc1 = 1;
				} else if (isreg(i->arg[1]) && i->arg[1].val != SP && !req(i->arg[1], i->to)
				&& rtype(i->arg[0]) == RCon && fn->con[i->arg[0].val].type == CBits
				&& fn->con[i->arg[0].val].bits.i == 1) {
					ra = i->arg[1];
					is_inc1 = 1;
				}
				if (is_inc1) {
					Ins *i1 = i + 1, *i2 = i + 2;
					if ((i1->op == Oacmp || i1->op == Oacmpsx || i1->op == Oacmn
					  || i1->op == Oatst || i1->op == Oafcmp)
					&& !req(i1->arg[0], i->to) && !req(i1->arg[1], i->to)
					&& isxsel(i2->op) && i2->cls == i->cls && req(i2->to, ra)
					&& arm64_reg_dead_after(fn, i2 + 1, &b->ins[b->nins], i->to, live_out)) {
						int inv = -1;
						if (req(i2->arg[0], i->to) && req(i2->arg[1], ra))
							inv = 0;
						else if (req(i2->arg[0], ra) && req(i2->arg[1], i->to))
							inv = 1;
						if (inv >= 0) {
							uint32_t sf = (uint32_t)(i2->cls == Kl);
							uint32_t r = gpreg(ra.val);
							/* cinc r, r, cc = csinc r, r, r, cc^1 */
							uint32_t cc = armcc[i2->op - Oxsel] ^ (uint32_t)(inv ^ 1);
							if (!last_cmp || !arm64_samecmp(fn, last_cmp, i1))
								e_ins(i1, &e);
							w32((sf << 31) | 0x1a800400u | (r << 16) | (cc << 12) | (r << 5) | r);
							w32_mask = arm64_w32_mask(i2, w32_mask);
							last_cmp = arm64_clobbers_cmp(i2, i1) ? 0 : i1;
							i += 2;
							continue;
						}
					}
				}
			}

			if (i == tail)
				break;
			if (i->op == Ocall && !framed)
				die("arm64 enc: call without frame in %s", fn->name);
			if (arm64_iscmp(i->op)) {
				if (last_cmp && arm64_samecmp(fn, last_cmp, i))
					continue;
				last_cmp = i;
			} else if (last_cmp && arm64_clobbers_cmp(i, last_cmp)) {
				last_cmp = 0;
			}
			uint32_t next_w32 = arm64_w32_mask(i, w32_mask);
			e_ins(i, &e);
			w32_mask = next_w32;
			if (i->op != Onop && i->op != Odbgloc)
				mov64 = arm64_gpcopy(i) ? i : 0;
		}

		int jtbl_preloaded = 0;
		if (fn->late && b->frame == FrKeep) {
			if (b->jmp.type == Jjtbl && rtype(b->jmp.arg) == RSlot) {
				e_ldst(Oload, Kw, REG_IP0, b->jmp.arg, &e);
				jtbl_preloaded = 1;
			}
			e_keepend(&e);
			framed = 0;
		}

		lbl = 1;
		switch (b->jmp.type) {
		case Jhlt:
			w32(TRAP_UNREACHABLE); /* udf #TRAP_UNREACHABLE */
			break;
		case Jret0:
			if (!(fn->late && (b->frame == FrNone || b->frame == FrKeep)))
				e_epilogue(&e);
			w32(0xd65f03c0u); /* ret */
			break;
		case Jtail:
			e_tail(tail, !(fn->late && (b->frame == FrNone || b->frame == FrKeep)), &e);
			break;
		case Jjmp:
			if (b->s1 != next)
				codejmp(b->s1->id);
			else {
				lbl = 0;
				carry = arm64_lastcopy(b->ins, &b->ins[b->nins], mov64);
				carry_cmp = last_cmp;
			}
			break;
		case Jjtbl:
			e_jtbl(b, &e, jtbl_preloaded);
			break;
		default: {
			int c = b->jmp.type - Jjf;
			int n;
			if (c < 0 || c >= NCmp)
				die("arm64 enc: unhandled jump %d", b->jmp.type);
			s1 = b->s1;
			s2 = b->s2;
			if (next == s2 || (next != s1 && prefer_cond(b, s1, s2))) {
				t = s1;
				s1 = s2;
				s2 = t;
				n = 0;
			} else
				n = 1;
			if (flag_ins) {
				int fc = flag_ins->op - Oflag;
				int fn_inv = (c == Cieq) ? (n ^ 1) : n;
				codejcc(armcc[fc] ^ fn_inv, s2->id);
			} else if (tbz) {
				int nz = (c == Cine || c == Cislt) ^ n;
				codetbz(nz, (int)gpreg(cbz_ins->arg[0].val), tbz_bit, s2->id);
			} else if (cbz_ins) {
				int nz = (c == Cine) ^ n;
				codecbz(cbz_ins->cls == Kl, nz, (int)gpreg(cbz_ins->arg[0].val), s2->id);
			} else {
				codejcc(armcc[c] ^ n, s2->id);
			}
			if (s1 != next)
				codejmp(s1->id);
			else {
				lbl = 0;
				carry_cmp = last_cmp;
			}
			break;
		}
		}
	}
	objfnend(fn);
}
