#include "../all.h"

enum Arm64Reg {
	R0 = RXX + 1,
	     R1,  R2,  R3,  R4,  R5,  R6,  R7,
	R8,  R9,  R10, R11, R12, R13, R14, R15,
	IP0, IP1, R18, R19, R20, R21, R22, R23,
	R24, R25, R26, R27, R28, FP,  LR,  SP,

	V0,  V1,  V2,  V3,  V4,  V5,  V6,  V7,
	V8,  V9,  V10, V11, V12, V13, V14, V15,
	V16, V17, V18, V19, V20, V21, V22, V23,
	V24, V25, V26, V27, V28, V29, V30, /* V31, */

	NFPR = V30 - V0 + 1,
	NGPR = SP - R0 + 1,
	NGPS = IP0 - R0 + 1 /* LR */ + 1,
	NFPS = (V7 - V0 + 1) + (V30 - V16 + 1),
	NCLR = (R27 - R19 + 1) + (V15 - V8 + 1),
};
MAKESURE(reg_not_tmp, V30 < (int)Tmp0);

/* targ.c */
extern int arm64_rsave[];
extern int arm64_rclob[];

/* abi.c */
bits arm64_retregs(Ref, int[2]);
bits arm64_argregs(Ref, int[2]);
void arm64_abi(Fn *);
void apple_extsb(Fn *);

/* enc.c */
void arm64_encfn(Fn *);

/* isel.c */
int arm64_logimm(uint64_t, int);
int arm64_fpimm(Con *, int);
int arm64_legal(Fn *);
void arm64_isel(Fn *);
typedef struct { int load, cls, lo, hi; uint offset; Ref slot; } ArmSlotPair;
int arm64_slotpair(Ins *, uint padding, ArmSlotPair *);
void arm64_notestores(Fn *, uint padding);
int arm64_loadspair(int base, int64_t off, int size);

static inline int
arm64_is_zcon(const Fn *fn, Ref r)
{
	return rtype(r) == RCon && fn->con[r.val].type == CBits && fn->con[r.val].bits.i == 0;
}

/* Does op read and write R0 and R1 besides its operands (selatom)? */
static inline int
arm64_llsc(int op)
{
	return INRANGE(op, Oatadd8, Oatcas64) || INRANGE(op, Oxcas8, Oxcas64);
}

static inline int
arm64_iscmp(int op)
{
	return op == Oacmp || op == Oacmpsx || op == Oacmn
		|| op == Oatst || op == Oafcmp;
}

static inline int
arm64_samecmp(const Fn *fn, const Ins *a, const Ins *b)
{
	int k;

	if (a->op != b->op || a->cls != b->cls)
		return 0;
	for (k = 0; k < 2; k++) {
		if (req(a->arg[k], b->arg[k]))
			continue;
		if (rtype(a->arg[k]) != RCon || rtype(b->arg[k]) != RCon)
			return 0;
		const Con *ca = &fn->con[a->arg[k].val];
		const Con *cb = &fn->con[b->arg[k].val];
		if (ca->type != CBits || cb->type != CBits)
			return 0;
		if (KWIDE(a->cls)) {
			if (ca->bits.i != cb->bits.i)
				return 0;
		} else {
			if ((uint32_t)ca->bits.i != (uint32_t)cb->bits.i)
				return 0;
		}
	}
	return 1;
}

static inline int
arm64_clobbers_cmp(const Ins *i, const Ins *cmp)
{
	int op = i->op;

	if (op == Onop || op == Odbgloc)
		return 0;
	if (arm64_iscmp(op) || op == Ocall || op == Osalloc || op == Oswap
	|| op == Odiv || op == Oudiv || op == Orem || op == Ourem
	|| op == Ostosi || op == Odtosi
	|| isatom(op) || INRANGE(op, Oxcas8, Oxcas64)
	|| INRANGE(op, Ovand, Ovtruncd))
		return 1;
	if (isreg(i->to) && (req(i->to, cmp->arg[0]) || req(i->to, cmp->arg[1])))
		return 1;
	return 0;
}

typedef struct ArmMov ArmMov;
struct ArmMov {
	uint64_t val; /* what the first instruction sets, and MOVK then changes */
	int k, n; /* class of the register, and how many instructions */
	int op, sh; /* 'z' or 'n', which set 16 bits from sh on, or 'o' */
};
ArmMov arm64_mov(uint64_t, int);
/* emit.c */
typedef struct { uint lsb, width; } ArmUbfx;
int arm64_ubfx(Fn *, Ins *, Ins *, Ins *, uint64_t, ArmUbfx *);
uint32_t arm64_w32_mask(const Ins *, uint32_t);
uint64_t *arm64_compute_gpr_out(Fn *);
#define W32BIT(r) (INRANGE((r), IP0, R18) ? 0u : 1u << ((r) - R0))
typedef struct ArmPageoffLs ArmPageoffLs;
struct ArmPageoffLs {
	const Con *con;
	const char *op;
	uint32_t enc;
	int is_store, sz, base_r, val_r, val_cls, val_fp, val_zero;
};
int arm64_pageoff_ls(Fn *, Ins *, Ins *, Ins *, uint64_t, ArmPageoffLs *);
void arm64_emitfn(Fn *, FILE *);
uint64_t arm64_est_fn_bytes(Fn *);
Ins *arm64_tbz_ins(Blk *, Fn *, uint *);
uchar *arm64_tbz_plan(Fn *);
int arm64_gpcopy(Ins *);
Ins *arm64_can_fuse_cbz(Blk *b, Fn *fn);
Ins *arm64_can_fuse_flag_cbz(Blk *b, Ins *cbz_ins, uint64_t live_out);
int arm64_mem_base_off(Ref r, Fn *fn, int *base_out, int64_t *off_out);
int arm64_reg_dead_after(Fn *fn, Ins *start, Ins *end, Ref reg, uint64_t live_out);
Ins *arm64_lastcopy(Ins *, Ins *, Ins *);
int arm64_moveback(Ins *, Ins *, Ins *);

/* Can fn run without a frame once every call is a tail call? There is
 * no stack slot, no callee-saved register and x30 never named by an instruction, so neither x29 nor x30 has to
 * be saved (a call marks x30 used in fn->reg, a tail call leaves it).
 * Windows always keeps its frame. */
static inline int
arm64_frameless_if(Fn *fn, uint64_t frame)
{
	return frame == 0 && !fn->vararg && !fn->dynalloc
		&& qbe_noslot(fn, LR);
}

static inline int
arm64_frameless(Fn *fn, uint64_t frame, const TailPlan *tp)
{
	return tp->nkeep == 0 && arm64_frameless_if(fn, frame);
}

/* Bytes for qbe_tailplan: the epilogue restores the callee-saved
 * registers (in pairs where it can) and pops x29/x30 with the frame. */
static inline void
arm64_tailcost(Fn *fn, uint64_t frame, TailCost *c)
{
	int *r, n[2] = {0, 0}, k;
	uint64_t o;

	for (r=arm64_rclob; *r>=0; r++)
		if (fn->reg & BIT(*r))
			n[*r >= V0]++;
	k = (n[0] + 1) / 2 + (n[1] + 1) / 2;
	o = frame + 16;
	k += o <= 504 ? 1 : o - 16 <= 4095 ? 2 : o - 16 <= 65535 ? 3 : 4;
	c->call = c->jump = c->br = c->ret = 4;
	c->epi = 4 * k;
	c->epi0 = arm64_frameless_if(fn, frame) ? 0 : c->epi;
}
