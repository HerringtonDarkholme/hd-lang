#include "../all.h"

#if defined(_MSC_VER) && !defined(__clang__)
void _ReadWriteBarrier(void);
long _InterlockedExchange(long volatile *, long);
long _InterlockedCompareExchange(long volatile *, long, long);
#pragma intrinsic(_ReadWriteBarrier, _InterlockedExchange)
#pragma intrinsic(_InterlockedCompareExchange)

typedef volatile long qbe_atomic_int;
typedef volatile long qbe_spinlock;
#define QBE_SPINLOCK_INIT 0

static inline int
qbe_load_acquire(qbe_atomic_int *p)
{
	int v = (int)*p;
#if defined(_M_ARM64)
	MemoryBarrier();
#else
	_ReadWriteBarrier();
#endif
	return v;
}

static inline int
qbe_load_relaxed(qbe_atomic_int *p)
{
	return (int)*p;
}

static inline void
qbe_store_release(qbe_atomic_int *p, int v)
{
#if defined(_M_ARM64)
	MemoryBarrier();
#else
	_ReadWriteBarrier();
#endif
	*p = (long)v;
}

static inline int
qbe_cas_int(qbe_atomic_int *p, int expected, int desired)
{
	return _InterlockedCompareExchange(p, (long)desired, (long)expected) == (long)expected;
}

static inline void
qbe_spin_lock(qbe_spinlock *l)
{
	while (_InterlockedExchange(l, 1) != 0)
		;
}

static inline void
qbe_spin_unlock(qbe_spinlock *l)
{
#if defined(_M_ARM64)
	MemoryBarrier();
#else
	_ReadWriteBarrier();
#endif
	*l = 0;
}
#else
#include <stdatomic.h>

typedef atomic_int qbe_atomic_int;
typedef atomic_flag qbe_spinlock;
#define QBE_SPINLOCK_INIT ATOMIC_FLAG_INIT

static inline int
qbe_load_acquire(qbe_atomic_int *p)
{
	return atomic_load_explicit(p, memory_order_acquire);
}

static inline int
qbe_load_relaxed(qbe_atomic_int *p)
{
	return atomic_load_explicit(p, memory_order_relaxed);
}

static inline void
qbe_store_release(qbe_atomic_int *p, int v)
{
	atomic_store_explicit(p, v, memory_order_release);
}

static inline int
qbe_cas_int(qbe_atomic_int *p, int expected, int desired)
{
	return atomic_compare_exchange_strong(p, &expected, desired);
}

static inline void
qbe_spin_lock(qbe_spinlock *l)
{
	while (atomic_flag_test_and_set_explicit(l, memory_order_acquire))
		;
}

static inline void
qbe_spin_unlock(qbe_spinlock *l)
{
	atomic_flag_clear_explicit(l, memory_order_release);
}
#endif

typedef struct Amd64Op Amd64Op;

enum Amd64Reg {
	RAX = RXX+1, /* caller-save */
	RCX,  /* caller-save */
	RDX,  /* caller-save */
	RSI,  /* caller-save on sysv, callee-save on win */
	RDI,  /* caller-save on sysv, callee-save on win */
	R8,  /* caller-save */
	R9,  /* caller-save */
	R10,  /* caller-save */
	R11,  /* caller-save */

	RBX, /* callee-save */
	R12,
	R13,
	R14,
	R15,

	RBP, /* globally live */
	RSP,

	XMM0, /* sse */
	XMM1,
	XMM2,
	XMM3,
	XMM4,
	XMM5,
	XMM6,
	XMM7,
	XMM8,
	XMM9,
	XMM10,
	XMM11,
	XMM12,
	XMM13,
	XMM14,
	XMM15,

	NFPR = XMM14 - XMM0 + 1, /* reserve XMM15 */
	NGPR = RSP - RAX + 1,
	NFPS = NFPR,

	NGPS_SYSV = R11 - RAX + 1,
	NCLR_SYSV = R14 - RBX + 1 + 1,  /* +1 for RBP */

	NGPS_WIN = R11 - RAX + 1,
	NCLR_WIN = R14 - RBX + 1 + 1,  /* +1 for RBP */
};
MAKESURE(reg_not_tmp, XMM15 < (int)Tmp0);

/* how a vector operation's instruction takes its operands */
enum {
	VNone,  /* not one instruction */
	VArg2,  /* op src, dst: the result is also the first argument */
	VArg1,  /* op src, dst */
	VShift, /* VArg2, by a vector's low 64 bits or by an immediate */
	VBytes, /* VShift by an immediate only, the instruction's own */
	VInsG,  /* VArg2 from a general register */
	VFromG, /* a general register to a vector */
	VToG,   /* a vector to a general register */
	VToRm,  /* VToG, the general register encoded as the r/m */
};

typedef struct Amd64Vec Amd64Vec;

struct Amd64Vec {
	char *name;
	uchar form;
	enum { P0, P66, PF3, PF2, PS, PD } pfx;
	uchar map;
	uchar opc;
	uchar opc2;
	uchar ext;
	enum { NI = -1, II = -2 } imm;
};

struct Amd64Op {
	char nmem;
	char zflag;
	char lflag;
};

/* targ.c */
extern Amd64Op amd64_op[];

/* ret.c */
bits amd64_retregs(Ref, int[2]);
void amd64_selretvals(Blk *, int *, Fn *);
void amd64_selresults(Ins *, Ins *, int *, Fn *);

/* sysv.c (abi) */
extern int amd64_sysv_rsave[];
extern int amd64_sysv_rclob[];
bits amd64_sysv_argregs(Ref, int[2]);
void amd64_sysv_abi(Fn *);

/* winabi.c */
extern int amd64_winabi_rsave[];
extern int amd64_winabi_rclob[];
bits amd64_winabi_argregs(Ref, int[2]);
void amd64_winabi_abi(Fn *);

/* vec.c */
extern const Amd64Vec amd64_vec[];
int amd64_legal(Fn *);
void amd64_emitvec(Ins, Fn *, FILE *);
void amd64_emitvcon(Con *, int, FILE *);

/* isel.c */
void amd64_isel(Fn *);

/* emit.c */
typedef struct E E;
struct E {
	FILE *f;
	Fn *fn;
	int fp;
	uint64_t fsz;
	int nclob;
	Ref tmpmem; /* for the instructions made in emit.c */
	Ref tmpcon;
};
int amd64_slot(Ref, E *);
void amd64_sysv_emitfn(Fn *, FILE *);
void amd64_winabi_emitfn(Fn *, FILE *);

/* enc.c */
typedef struct Mn Mn;
typedef struct TOpd TOpd;
typedef struct TIns TIns;
typedef struct Tpl Tpl;

enum {
	NTOpd = 3,
	NTIns = 3,
};

struct TOpd {
	char arg;  /* 0 1 =  or  $ literal, r register, f %fs:0, ( sum */
	uchar sz;
	uchar mem; /* the argument is an address */
	short lit;
};

struct TIns {
	const Mn *mn;
	uchar sz;  /* by the suffix, 0 if none */
	uchar nopd;
	TOpd opd[NTOpd];
};

struct Tpl {
	qbe_atomic_int n; /* 0 until it is read */
	TIns ins[NTIns];
};

void amd64_mktpl(Tpl *, char *, int);
void amd64_enc(Tpl *, Ins *, E *);
void amd64_encsym(int, Con *);
void amd64_encjtbl(int, uint);
void amd64_encvec(int, int, int, int, int, int, uint32_t, int);
void amd64_encrip(int, int, int, int, int, int, uint32_t);
void amd64_encprobe(uint64_t);
void amd64_encprobeloop(void);
