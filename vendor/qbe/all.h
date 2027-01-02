#include <assert.h>
#include <ctype.h>
#include <inttypes.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#if defined(_MSC_VER)
#include <intrin.h>
/* stdlib.h has them as macros */
#undef min
#undef max
#endif

#include "qbe.h"

#define MAKESURE(what, x) typedef char make_sure_##what[(x)?1:-1]
#define die(...) die_(__FILE__, __VA_ARGS__)
/* What the writers of machine code need to know of an instruction. Without it
 * they would write another one, so it holds in a release build too. */
#define must(x) ((x) ? (void)0 : die("no machine code: %s", #x))

/* The library compiles functions on several threads at once
 * (lib.c), so every mutable global belongs to one thread. */
#if defined(_MSC_VER)
	#define THREAD __declspec(thread)
#elif defined(__ELF__) && defined(__GNUC__)
	/* no call to __tls_get_addr() in position independent code */
	#define THREAD _Thread_local __attribute__((tls_model("initial-exec")))
#else
	#define THREAD _Thread_local
#endif

#ifdef _MSC_VER
	#define NORETURN __declspec(noreturn)
#else
	#define NORETURN _Noreturn
#endif

typedef unsigned char uchar;
typedef unsigned short ushort;
typedef signed char schar;
typedef unsigned int uint;
typedef unsigned long ulong;
typedef unsigned long long bits;

typedef struct BSet BSet;
typedef struct Ref Ref;
typedef struct Op Op;
typedef struct Ins Ins;
typedef struct Phi Phi;
typedef struct Blk Blk;
typedef struct Use Use;
typedef struct Sym Sym;
typedef struct Num Num;
typedef struct Alias Alias;
typedef struct Tmp Tmp;
typedef struct Seg Seg;
typedef struct Con Con;
typedef struct Addr Mem;
typedef struct Fn Fn;
typedef struct Typ Typ;
typedef struct Field Field;
typedef struct Dat Dat;
typedef struct Lnk Lnk;
typedef struct Shuf Shuf;
typedef struct Target Target;

enum {
	NIns    = 1 << 20,
	NAlign  = 3,
	NField  = 32,
	NBit    = CHAR_BIT * sizeof(bits),
};

struct Target {
	char name[16];
	char apple;
	char windows;
	int gpr0;   /* first general purpose reg */
	int ngpr;
	int fpr0;   /* first floating point reg */
	int nfpr;
	int hreg;   /* pinned heap register (0 if none) */
	bits rglob; /* globally live regs (e.g., sp, fp) */
	int nrglob;
	int *rsave; /* caller-save */
	int nrsave[2];
	int *rclob; /* callee-save */
	int nclr;
	bits (*retregs)(Ref, int[2]);
	bits (*argregs)(Ref, int[2]);
	int (*memargs)(int);
	int (*legal)(Fn *); /* expand what isel does not take, if any */
	int (*tied)(int); /* 1: the result takes the register of an
	                   * argument, 2: of the first; can be 0 */
	void (*abi0)(Fn *);
	void (*abi1)(Fn *);
	void (*isel)(Fn *);
	void (*emitfn)(Fn *, FILE *);
	void (*emitfin)(FILE *);
	char asloc[4];
	char assym[4];
	uint cansel:1;
	uint obj:1; /* writes machine code */
	uint canfsel:1;
	uint arm64:1;
	uint halfv:1; /* a callee keeps half of a vector in rclob */
	bits jtblclob; /* scratch regs clobbered by jtbl */
	int njtblclob;
};

#define BIT(n) ((bits)1 << (n))

enum {
	RXX = 0,
	Tmp0 = NBit, /* first non-reg temporary */
};

struct BSet {
	uint nt;
	bits *t;
};

struct Ref {
	uint type:3;
	uint val:29;
};

enum {
	RTmp,
	RCon,
	RInt,
	RType, /* last kind to come out of the parser */
	RSlot,
	RCall,
	RMem,
};

#define R        (Ref){RTmp, 0}
#define UNDEF    (Ref){RCon, 0}  /* represents uninitialized data */
#define CON_Z    (Ref){RCon, 1}
#define TMP(x)   (Ref){RTmp, x}
#define CON(x)   (Ref){RCon, x}
#define SLOT(x)  mkslot(x)
#define TYPE(x)  (Ref){RType, x}
#define CALL(x)  (Ref){RCall, x}
#define MEM(x)   (Ref){RMem, x}
#define INT(x)   (Ref){RInt, (x)&0x1fffffff}

static inline int req(Ref a, Ref b)
{
	uint32_t x, y;

	/* the two fields at once, which not every compiler does */
	memcpy(&x, &a, sizeof x);
	memcpy(&y, &b, sizeof y);
	return x == y;
}

static inline int rtype(Ref r)
{
	if (req(r, R))
		return -1;
	return r.type;
}

static inline int rsval(Ref r)
{
	return ((int)r.val ^ 0x10000000) - 0x10000000;
}

enum CmpI {
	Cieq,
	Cine,
	Cisge,
	Cisgt,
	Cisle,
	Cislt,
	Ciuge,
	Ciugt,
	Ciule,
	Ciult,
	NCmpI,
};

enum CmpF {
	Cfeq,
	Cfge,
	Cfgt,
	Cfle,
	Cflt,
	Cfne,
	Cfo,
	Cfuo,
	NCmpF,
	NCmp = NCmpI + NCmpF,
};

enum O {
	Oxxx,
#define O(op, x, y) O##op,
	#include "ops.h"
	NOp,
};

enum J {
	Jxxx,
#define JMPS(X)                                 \
	X(retw)   X(retl)   X(rets)   X(retd)   \
	X(retv)                                 \
	X(retsb)  X(retub)  X(retsh)  X(retuh)  \
	X(retc)   X(ret0)   X(jmp)    X(jnz)    \
	X(jfieq)  X(jfine)  X(jfisge) X(jfisgt) \
	X(jfisle) X(jfislt) X(jfiuge) X(jfiugt) \
	X(jfiule) X(jfiult) X(jffeq)  X(jffge)  \
	X(jffgt)  X(jffle)  X(jfflt)  X(jffne)  \
	X(jffo)   X(jffuo)  X(hlt)    X(jtbl)   \
	X(tail)
#define X(j) J##j,
	JMPS(X)
#undef X
	NJmp
};

enum {
	Ocmpw = Oceqw,
	Ocmpw1 = Ocultw,
	Ocmpl = Oceql,
	Ocmpl1 = Ocultl,
	Ocmps = Oceqs,
	Ocmps1 = Ocuos,
	Ocmpd = Oceqd,
	Ocmpd1 = Ocuod,
	Oalloc = Oalloc4,
	Oalloc1 = Oalloc16,
	Oflag = Oflagieq,
	Oflag1 = Oflagfuo,
	Oxsel = Oxselieq,
	Oxsel1 = Oxselfuo,
	NPubOp = Onop,
	Jjf = Jjfieq,
	Jjf1 = Jjffuo,
};

#define INRANGE(x, l, u) ((unsigned)(x) - l <= u - l) /* linear in x */
#define isstore(o) INRANGE(o, Ostoreb, Ostorev)
#define isload(o) INRANGE(o, Oloadsb, Oload)
#define isatom(o) INRANGE(o, Oatload8, Oatcas64)
#define iscas(o) INRANGE(o, Oatcas8, Oatcas64)
#define isvstore(o) ((o) == Ostorevh || (o) == Ostorevw)
#define isvload(o) ((o) == Oloadvuh || (o) == Oloadvuw)
#define isalloc(o) INRANGE(o, Oalloc4, Oalloc16)
#define isext(o) INRANGE(o, Oextsb, Oextuw)
#define ispar(o) INRANGE(o, Opar, Opare)
#define isarg(o) INRANGE(o, Oarg, Oargv)
#define isret(j) INRANGE(j, Jretw, Jret0)
#define isparbh(o) INRANGE(o, Oparsb, Oparuh)
#define isargbh(o) INRANGE(o, Oargsb, Oarguh)
#define isretbh(j) INRANGE(j, Jretsb, Jretuh)
#define isxsel(o) INRANGE(o, Oxsel, Oxsel1)

enum {
	Kx = -1, /* "top" class (see usecheck() and clsmerge()) */
	Kw,
	Kl,
	Ks,
	Kd,
	Kv, /* 128-bit vector */
	NCls
};

#define KWIDE(k) ((k) == Kl || (k) >= Kd) /* 8 bytes or more */
#define KBASE(k) ((k) >= Ks)              /* 0 for gprs, 1 for fprs */
#define KSIZE(k) ((k) == Kv ? 16 : KWIDE(k) ? 8 : 4)

struct Op {
	char *name;
	short argcls[2][NCls];
	uint canfold:1;
	uint hasid:1;     /* op identity value? */
	uint idval:1;     /* identity value 0/1 */
	uint commutes:1;  /* commutative op? */
	uint assoc:1;     /* associative op? */
	uint idemp:1;     /* idempotent op? */
	uint cmpeqwl:1;   /* Kl/Kw cmp eq/ne? */
	uint cmplgtewl:1; /* Kl/Kw cmp lt/gt/le/ge? */
	uint eqval:1;     /* 1 for eq; 0 for ne */
	uint pinned:1;    /* GCM pinned op? */
};

/* Ins.imm of a load */
enum {
	LoadBit = 1, /* of a byte that is 0 or 1 */
	LoadFree = 2, /* need not trap if unused */
	LoadSame = 4, /* what is there stays, and a read of it never traps */
};

struct Ins {
	uint op:11;
	uint cls:3;
	uint imm:18; /* lane, or index in Fn.shuf (see ops.h) */
	Ref to;
	Ref arg[2];
};

struct Phi {
	Ref to;
	short cls;
	int visit;
	uint narg;
	Ref *arg;
	Blk **blk;
	Phi *link;
};

enum {
	ApartCopy = 1, /* imm of a copy whose ends should not share a register */
	TailCall = 2,  /* in the imm of a call: see tailcall() */
	MoveCall = 4,  /* the same: see movebytes() */
};

enum {
	FrOwn,  /* runs in the function's frame */
	FrNone, /* has none */
	FrMake, /* makes it */
	FrTrap, /* makes a small one, for the call that ends in a trap */
};

struct Blk {
	Phi *phi;
	Ins *ins;
	uint nins;
	struct {
		short type;
		Ref arg;
	} jmp;
	Blk *s1;
	Blk *s2;
	Blk **jtbl;
	uint32_t njtbl;
	Blk *jtbl_owner;
	uint jt; /* amd64: the table's number, clones share it */
	Blk *link;

	uint id;
	uint visit;
	uint pre, post; /* in a walk over the dominator tree */
	Blk *outer; /* the nearest dominator with a lower loop */

	Blk *idom;
	Blk *dom, *dlink;
	int depth;

	Blk **pred;
	uint npred;
	BSet in[1], out[1], gen[1];
	uint in_lo, in_hi;   /* words of in that can be nonzero */
	uint out_lo, out_hi; /* ditto, out */
	int *livein_t;       /* temporaries in registers at the start */
	int *liveout_t;      /* ditto, at the end */
	int nlivein_t;
	int nliveout_t;
	bits livein_r;       /* registers live at the start */
	bits liveout_r;      /* ditto, at the end */
	int chunk;           /* color.c: first chunk, ranges, */
	uint seg0, seg1;     /* and the ranges of phis and livein_t */
	int *phiseg, *inseg;
	int nlive[2];
	int loop;
	float freq;          /* estimated runs for each call of the function */
	float weight; /* how often it ran, compared with the function's others,
	               * or -1 if unknown */
	char cold; /* seldom runs: laid out last */
	char never; /* hlt: no way leads here */
	char frame; /* amd64: see lateframe() */
	char hascall;
	char loopcall;       /* header of a loop with a call */
	char istramp;
	char *name;
};

struct Use {
	enum {
		UXXX,
		UPhi,
		UIns,
		UJmp,
	} type;
	uint bid;
	union {
		Ins *ins;
		Phi *phi;
	} u;
};

struct Sym {
	enum {
		SGlo  = 0, /* direct access */
		SThr  = 1, /* local-exec TLS */
		SExt  = 2, /* GOT/PLT access */
		SExtThr = SExt|SThr, /* initial-exec TLS */
		SPool = 4, /* constant id of stashbits() */
		SJtbl = 5, /* jump table id of the function */
	} type;
	uint32_t id;
};

struct Num {
	uchar n;
	uchar nl, nr;
	Ref l, r;
};

enum {
	NoAlias,
	MayAlias,
	MustAlias
};

struct Alias {
	enum {
		ABot = 0,
		ALoc = 1, /* stack local */
		ACon = 2,
		AEsc = 3, /* stack escaping */
		ASym = 4,
		AUnk = 6,
	#define astack(t) ((t) & 1)
	} type;
	enum {
		HNone,
		HBase, /* hd's heap address, which Oheap gives */
		HPos,  /* the zero-extended word of the base, and more if not 0 */
		HIn,   /* the sum of the two */
		HSome, /* in a Fn.context: any other value made from HBase */
	} heap; /* what the offset is from, if not from the base */
	int base;
	int more;    /* what is added to a word that is an object's: an element's
	              * index times its size, which stays within the heap */
	uint unit;   /* more, or the base if the heap is not in it, is a
	              * multiple of that; 0 is nothing but 0 */
	uchar bits;  /* and below 1<<bits */
	int64_t offset;
	union {
		Sym sym;
		struct {
			int sz; /* -1 if > NBit */
			bits m;
		} loc;
	} u;
	Alias *slot;
};

/* where a temporary stays in a register within a block, see color.c */
struct Seg {
	int lo, hi;  /* first and last point */
	int t;
	int reg;     /* the register to aim for, or -1 */
	uint blk;
	int web;
	int next;    /* in the web; in rega(), of the same temporary */
	int aff;
	float heat, cost;
	bits free;
	char soft;   /* the last point only keeps it apart from a result */
};

struct Tmp {
	/* what filluse() writes comes first, in one cache line */
	Ins *def;
	Use *use;
	uint ndef, nuse;
	uint bid; /* id of a defining block */
	int phi;
	short cls;
	char wide; /* hd: holds a zero-extended w, spilled as l */
	uchar width; /* enum Width, how much of cls is not zeros or signs */
	int visit;
	int slot; /* -1 for unset */
	int field; /* fillcost(): the slot to spill to (isfield), or 0 */
	uint cost;
	uint gcmbid;
	char *name;
	struct {
		int r;  /* register or -1 */
		int w;  /* weight */
		bits m; /* avoid these registers */
	} hint;
	Alias alias;
};

enum Width {
	WFull,
	Wsb, /* must match Oload/Oext order */
	Wub,
	Wsh,
	Wuh,
	Wsw,
	Wuw
};

struct Con {
	enum {
		CUndef,
		CBits,
		CAddr,
		CVec, /* 16 bytes: bits.i, then hi */
	} type;
	Sym sym;
	union {
		int64_t i;
		double d;
		float s;
	} bits;
	int64_t hi;
	char flt; /* 1 to print as s, 2 to print as d */
};

typedef struct Addr Addr;

struct Addr { /* amd64 addressing */
	Con offset;
	Ref base;
	Ref index;
	int scale;
};

struct Lnk {
	char export;
	char thread;
	char common;
	char context;
	char align;
	char *sec;
	char *secf;
};

struct Shuf {
	uchar b[16]; /* 0..15 of arg[0], 16..31 of arg[1] */
};

typedef struct AllocSlot AllocSlot;
struct AllocSlot {
	int slot;
	int sz;
	int align;
};

struct Fn {
	Blk *start;
	Tmp *tmp;
	Con *con;
	Mem *mem;
	Shuf *shuf; /* byte masks of vshuf */
	uint nshuf;
	int ntmp;
	int ncon;
	int nmem;
	uint nblk;
	uint njt; /* amd64: jump tables */
	int retty; /* index in typ[], -1 if no aggregate return */
	Ref retr;
	Ref retarg; /* return registers (CALL) all Jret0 agreed on before simpljmp */
	int retok; /* 1: retarg is valid (first simpljmp); 0: not yet; -1: none or differing */
	Blk **rpo;
	bits reg;
	Seg *seg;
	int slot;
	int firstspill; /* first compiler-private spill slot */
	AllocSlot *allocs;
	int nalloc;
	int salign;
	char vararg;
	char dynalloc;
	char leaf;
	char late; /* amd64: a block after the first one makes the frame */
	char nofp; /* amd64: %rbp holds values, not the frame's address */
	uint outargs; /* amd64: with nofp, bytes for arguments of calls */
	int inargs; /* bytes of its own arguments on the stack; -1: no call may leave as a jump */
	char split; /* amd64: splitpaths() found what runs without calls */
	char apart; /* amd64: the cold blocks go to a section of their own */
	char traps; /* unused loads and divisions stay */
	char context; /* no address but one from Oheap is of what is there */
	char *name;
	uint32_t id; /* its symbol */
	Lnk lnk;
};

struct Typ {
	char *name;
	char isdark;
	char isunion;
	int align;
	uint64_t size;
	uint nunion;
	struct Field {
		enum {
			FEnd,
			Fb,
			Fh,
			Fw,
			Fl,
			Fs,
			Fd,
			FPad,
			FTyp,
		} type;
		uint len; /* or index in typ[] for FTyp */
	} (*fields)[NField+1];
};

struct Dat {
	enum {
		DStart,
		DEnd,
		DB,
		DH,
		DW,
		DL,
		DZ
	} type;
	char *name;
	uint32_t id; /* its symbol */
	Lnk *lnk;
	union {
		int64_t num;
		double fltd;
		float flts;
		char *str;
		struct {
			char *name;
			uint32_t id;
			int64_t off;
		} ref;
	} u;
	char isref;
	char isstr;
};

/* lib.c */
extern THREAD Target T;
extern THREAD int objmode; /* write an object, not assembly */
extern char debug['Z'+1];
extern Target *targets[];
void compile(Fn *, FILE *);
NORETURN void die_(char *, char *, ...);
NORETURN void err(char *, ...);

/* util.c */
typedef enum {
	PHeap, /* free() necessary */
	PFn, /* discarded after processing the function */
} Pool;

typedef struct Vec Vec;
struct Vec {
	ulong mag;
	Pool pool;
	size_t esz;
	ulong cap;
	union {
		long long ll;
		long double ld;
		void *ptr;
	} align[];
};

enum {
	VMag = 0xcabba9e,
};

extern THREAD Typ *typ;
extern THREAD Ins *insb, *curi; /* insb[NIns] */
uint32_t hash(char *);

static inline Ref mkslot(int s)
{
	if (s < -(1 << 28) || s >= (1 << 28))
		die("qbe: stack slot index out of 29-bit range");
	return (Ref){RSlot, (uint)s & 0x1fffffffu};
}

/* The lowest slots are no part of the frame but fields of the context at
 * T.hreg, by offset / 4: a value that is read from one that never changes
 * (LoadSame) has it as its slot, and is never stored. */
enum { FieldSlots = -(1 << 28), NFieldSlot = 1 << 27 };

static inline int isfield(Ref r)
{
	return rtype(r) == RSlot && rsval(r) < FieldSlots + NFieldSlot;
}

static inline int64_t fieldoff(Ref r)
{
	return 4 * (int64_t)(rsval(r) - FieldSlots);
}
void *emalloc(size_t);
void *alloc(size_t);
void freeall(void);
void utilreset(void);
void *vnew(ulong, size_t, Pool);
void vfree(void *);
void vgrow_slow(void *, ulong);
static inline void
vgrow(void *vp, ulong len)
{
	Vec *v;

	/* the pointer has another type, and this is inlined */
	memcpy(&v, vp, sizeof v);
	v--;
	assert(v + 1 && v->mag == VMag);
	if (v->cap >= len)
		return;
	vgrow_slow(vp, len);
}
void addins(Ins **, uint *, Ins *);
void addbins(Ins **, uint *, Blk *);
/* Direct tail calls of the arm64 and amd64 SysV emitters (never COFF):
 * tc[b->id] is the direct call that ends block b and leaves as a jump
 * once the frame is torn down; dead[b->id] marks an empty return block
 * reached only from such blocks; nkeep counts the calls left. */
typedef struct {
	Ins **tc;
	char *dead;
	uint ntail;
	uint nkeep;
} TailPlan;
/* Code bytes the target spends, so that a tail call is taken only where
 * it does not grow the function: a direct call, a tail jump, a jump to
 * another block, a return, the epilogue with the frame kept (epi) and
 * the epilogue once every call is a tail call (epi0, 0 when frame-free). */
typedef struct {
	int call, jump, br, ret;
	int epi, epi0;
} TailCost;
void qbe_tailplan(Fn *, TailPlan *, TailCost *);
int qbe_noslot(Fn *, int);
char *strf(Pool, char *, ...);
uint32_t intern(char *);
char *str(uint32_t);
int argcls(Ins *, int);
void setalign(uint32_t, uint);
uint getalign(uint32_t);
static inline int
isreg(Ref r)
{
	return rtype(r) == RTmp && r.val < Tmp0;
}

typedef struct { uint lo, hi, depth; } SortFrame;

/* Defines NAME(a, n), which sorts the n of a by LT(x, y), which takes values.
 * An introsort: quicksort, heapsort past a depth, insertion sort for a few.
 * It never recurses, takes O(n log n) at worst, and gives one order of equal
 * elements on every system, as qsort() need not. */
#define DEF_INTROSORT(NAME, T, LT)                                            \
static void                                                                   \
NAME##_heap(T *a, uint n)                                                     \
{                                                                             \
	uint start = n / 2, end = n;                                          \
	while (end > 1) {                                                     \
		uint root;                                                    \
		if (start > 0) {                                              \
			start--;                                              \
		} else {                                                      \
			T tmp = a[0];                                         \
			end--;                                                \
			a[0] = a[end];                                        \
			a[end] = tmp;                                         \
		}                                                             \
		root = start;                                                 \
		while (2 * root + 1 < end) {                                  \
			uint ch = 2 * root + 1;                               \
			if (ch + 1 < end && LT(a[ch], a[ch + 1]))             \
				ch++;                                         \
			if (LT(a[root], a[ch])) {                             \
				T tmp = a[root];                              \
				a[root] = a[ch];                              \
				a[ch] = tmp;                                  \
				root = ch;                                    \
			} else                                                \
				break;                                        \
		}                                                             \
	}                                                                     \
}                                                                             \
static void                                                                   \
NAME(T *a, uint n)                                                            \
{                                                                             \
	SortFrame stk[64];                                                    \
	int sp = 0;                                                           \
	uint d = 0, m = n;                                                    \
	while (m > 1) { d += 2; m >>= 1; }                                    \
	if (n <= 1) return;                                                   \
	stk[sp++] = (SortFrame){0, n, d};                                     \
	while (sp > 0) {                                                      \
		uint lo = stk[--sp].lo;                                       \
		uint hi = stk[sp].hi;                                         \
		uint dl = stk[sp].depth;                                      \
		while (hi - lo > 16) {                                        \
			if (dl == 0) {                                        \
				NAME##_heap(a + lo, hi - lo);                 \
				lo = hi;                                      \
				break;                                        \
			}                                                     \
			dl--;                                                 \
			uint mid = lo + ((hi - lo) >> 1);                     \
			if (LT(a[mid], a[lo])) { T t = a[lo]; a[lo] = a[mid]; a[mid] = t; } \
			if (LT(a[hi-1], a[lo])) { T t = a[lo]; a[lo] = a[hi-1]; a[hi-1] = t; } \
			if (LT(a[hi-1], a[mid])) { T t = a[mid]; a[mid] = a[hi-1]; a[hi-1] = t; } \
			T piv = a[mid];                                       \
			uint i = lo, j = hi;                                  \
			for (;;) {                                            \
				while (LT(a[i], piv)) i++;                    \
				do { j--; } while (LT(piv, a[j]));            \
				if (i >= j) break;                            \
				T t = a[i]; a[i] = a[j]; a[j] = t;            \
				i++;                                          \
			}                                                     \
			uint cut = j + 1;                                     \
			if (cut - lo < hi - cut) {                            \
				if (hi - cut > 1)                             \
					stk[sp++] = (SortFrame){cut, hi, dl}; \
				hi = cut;                                     \
			} else {                                              \
				if (cut - lo > 1)                             \
					stk[sp++] = (SortFrame){lo, cut, dl}; \
				lo = cut;                                     \
			}                                                     \
		}                                                             \
		for (uint i = lo + 1; i < hi; i++) {                          \
			T v = a[i];                                           \
			uint j = i;                                           \
			while (j > lo && LT(v, a[j - 1])) {                   \
				a[j] = a[j - 1];                              \
				j--;                                          \
			}                                                     \
			a[j] = v;                                             \
		}                                                             \
	}                                                                     \
}

/* When neither successor of a conditional branch is the fallthrough block,
 * prefer placing the hotter successor on the conditional jump (1 branch
 * taken) and the colder successor on the trailing unconditional jump
 * (2 branches). Also avoids arm64 cold stubs when only s2 is cold. */
static inline int
prefer_cond(Blk *b, Blk *s1, Blk *s2)
{
	if (s1->cold != s2->cold)
		return !s1->cold;
	if (s1->weight >= 0 && s2->weight >= 0 && s1->weight != s2->weight)
		return s1->weight > s2->weight;
	if (s1->loop != s2->loop)
		return s1->loop > s2->loop;
	return s1->id <= b->id && s2->id > b->id;
}
static inline int
iscmp(int op, int *pk, int *pc)
{
	if (Ocmpw <= op && op <= Ocmpw1) {
		*pc = op - Ocmpw;
		*pk = Kw;
	}
	else if (Ocmpl <= op && op <= Ocmpl1) {
		*pc = op - Ocmpl;
		*pk = Kl;
	}
	else if (Ocmps <= op && op <= Ocmps1) {
		*pc = NCmpI + op - Ocmps;
		*pk = Ks;
	}
	else if (Ocmpd <= op && op <= Ocmpd1) {
		*pc = NCmpI + op - Ocmpd;
		*pk = Kd;
	}
	else
		return 0;
	return 1;
}
void igroup(Blk *, Ins *, Ins **, Ins **);
void emit(int, int, Ref, Ref, Ref);
void emiti(Ins);
void idup(Blk *, Ins *, ulong);
Ins *icpy(Ins *, Ins *, ulong);
int cmpop(int);
int cmpwlneg(int);
int clsmerge(short *, short);
int phicls_slow(int, Tmp *);
static inline int
phicls(int t, Tmp *tmp)
{
	if (!tmp[t].phi)
		return t;
	return phicls_slow(t, tmp);
}
uint phiargn(Phi *, Blk *);
Ref phiarg(Phi *, Blk *);
Ref newtmp(char *, int, Fn *);
void chuse(Ref, int, Fn *);
static inline int
symeq(Sym s0, Sym s1)
{
	return s0.type == s1.type && s0.id == s1.id;
}
Ref newcon(Con *, Fn *);
Ref getcon(int64_t, Fn *);
Ref getvec(int64_t, int64_t, Fn *);
uint getshuf(uchar [16], Fn *);
int addcon(Con *, Con *, int);
int isconbits(Fn *fn, Ref r, int64_t *v);
typedef struct {
	int64_t m;
	int s;
	int add;
} MagicS;
MagicS magic_s32(int32_t);
MagicS magic_s64(int64_t);
void salloc(Ref, Ref, Fn *);
void dumpts(BSet *, Tmp *, FILE *);
void runmatch(uchar *, Num *, Ref, Ref *);
void bsinit(BSet *, uint);
MAKESURE(NBit_is_64, NBit == 64);
MAKESURE(ref_is_a_word, sizeof(Ref) == sizeof(uint32_t)); /* req() */

static inline uint
bs_popcnt(bits b)
{
#if (defined(__GNUC__) || defined(__clang__)) && \
	(defined(__POPCNT__) || defined(__aarch64__) || defined(_M_ARM64))
	return (uint)__builtin_popcountll(b);
#else
	b -= (b >> 1) & 0x5555555555555555ULL;
	b = (b & 0x3333333333333333ULL) + ((b >> 2) & 0x3333333333333333ULL);
	b = (b + (b >> 4)) & 0x0f0f0f0f0f0f0f0fULL;
	return (uint)((b * 0x0101010101010101ULL) >> 56);
#endif
}

static inline int
bs_firstbit(bits b)
{
#if defined(__GNUC__) || defined(__clang__)
	/* bsiter only calls bs_firstbit on a nonzero word. */
	return __builtin_ctzll(b);
#elif defined(_MSC_VER) && defined(_M_X64)
	unsigned long idx;
	_BitScanForward64(&idx, b);
	return (int)idx;
#else
	int n = 0;
	if (!(b & 0xffffffff)) {
		n += 32;
		b >>= 32;
	}
	if (!(b & 0xffff)) {
		n += 16;
		b >>= 16;
	}
	if (!(b & 0xff)) {
		n += 8;
		b >>= 8;
	}
	if (!(b & 0xf)) {
		n += 4;
		b >>= 4;
	}
	n += (char[16]){4,0,1,0,2,0,1,0,3,0,1,0,2,0,1,0}[b & 0xf];
	return n;
#endif
}

static inline uint
bsmax(BSet *bs)
{
	return bs->nt * NBit;
}

static inline void
bszero(BSet *bs)
{
	if (bs->nt)
		memset(bs->t, 0, bs->nt * sizeof bs->t[0]);
}

static inline uint
bscount(BSet *bs)
{
	uint i, n = 0;
	for (i = 0; i < bs->nt; i++)
		n += bs_popcnt(bs->t[i]);
	return n;
}

static inline void
bsset(BSet *bs, uint elt)
{
	assert(elt < bsmax(bs));
	bs->t[elt/NBit] |= BIT(elt%NBit);
}

static inline void
bsclr(BSet *bs, uint elt)
{
	assert(elt < bsmax(bs));
	bs->t[elt/NBit] &= ~BIT(elt%NBit);
}

static inline void
bscopy(BSet *a, BSet *b)
{
	assert(a->nt == b->nt);
	if (a->nt && a->t != b->t)
		memmove(a->t, b->t, a->nt * sizeof a->t[0]);
}

static inline void
bsunion(BSet *a, BSet *b)
{
	uint i;
	assert(a->nt == b->nt);
	for (i = 0; i < a->nt; i++)
		a->t[i] |= b->t[i];
}

static inline void
bsinter(BSet *a, BSet *b)
{
	uint i;
	assert(a->nt == b->nt);
	for (i = 0; i < a->nt; i++)
		a->t[i] &= b->t[i];
}

static inline void
bsdiff(BSet *a, BSet *b)
{
	uint i;
	assert(a->nt == b->nt);
	for (i = 0; i < a->nt; i++)
		a->t[i] &= ~b->t[i];
}

static inline int
bsequal(BSet *a, BSet *b)
{
	assert(a->nt == b->nt);
	return !a->nt || !memcmp(a->t, b->t, a->nt * sizeof a->t[0]);
}

/* iterates on a bitset:
 *   for (i=0; bsiter(set, &i); i++)
 *       use(i);
 */
static inline int
bsiter(BSet *bs, int *elt)
{
	bits b;
	uint t, i;

	i = *elt;
	t = i / NBit;
	if (t >= bs->nt)
		return 0;
	b = bs->t[t];
	b &= ~(BIT(i % NBit) - 1);
	while (!b) {
		++t;
		while (t < bs->nt && bs->nt - t >= 4 &&
		       !(bs->t[t] | bs->t[t+1] | bs->t[t+2] | bs->t[t+3]))
			t += 4;
		if (t >= bs->nt)
			return 0;
		b = bs->t[t];
	}
	*elt = NBit * t + bs_firstbit(b);
	return 1;
}

static inline int
bshas(BSet *bs, uint elt)
{
	assert(elt < bs->nt * NBit);
	return (bs->t[elt/NBit] & BIT(elt%NBit)) != 0;
}

/* parse.c */
extern Op optab[NOp];
Fn *newfn(Lnk *);
void fndone(Fn *);
void parse(char *, char *, void (char *), void (Dat *), void (Fn *));
void printfn(Fn *, FILE *);
void printref(Ref, Fn *, FILE *);
int parsepos(char **);
void parsefree(void);

/* abi.c */
void elimsb(Fn *);

/* cfg.c */
Blk *newblk(void);
void fillpreds(Fn *);
void fillcfg(Fn *);
void filldom(Fn *);
int sdom(Blk *, Blk *);
int dom(Blk *, Blk *);
void loopiter(Fn *, void (*)(Blk *, Blk *));
void filldepth(Fn *);
Blk *lca(Blk *, Blk *);
int fillloop(Fn *);
void simpljmp(Fn *);
int ifgraph(Blk *, Blk **, Blk **, Blk **);
void simplcfg(Fn *);
int joinsame(Fn *);
int threadjmp(Fn *);
int threadvars(Fn *);

/* slots.c */
int slots(Fn *);
/* mem.c */
int promote(Fn *);
int coalesce(Fn *);

/* alias.c */
void fillalias(Fn *);
void getalias(Alias *, Ref, Fn *);
int alias(Ref, int, int, Ref, int, int *, Fn *);
int escapes(Ref, Fn *);

/* load.c */
int loadsz(Ins *);
int storesz(Ins *);
int loadopt(Fn *, int);
int storeopt(Fn *);

/* ssa.c */
void adduse(Tmp *, int, Blk *, ...);
void filluse(Fn *);
int ssa(Fn *);
void redefine(Fn *);
void ssacheck(Fn *);
void qbe_ssa_work(uint64_t [2]);
#ifdef QBE_COUNT_WORK
extern THREAD uint64_t qbe_dom_work;
#endif

/* copy.c */
void copyfree(void);
int narrowpars(Fn *fn);
int narrow_ext32_uses(Fn *fn);
Ref copyref(Fn *, Blk *, Ins *);
Ref phicopyref(Fn *, Blk *, Phi *);
int isw1(Fn *, Ref);

/* fold.c */
int foldint(Con *, int, int, Con *, Con *);
Ref foldref(Fn *, Ins *);
int bitopt(Fn *, int *);

/* gvn.c */
extern THREAD Ref con01[2];  /* 0 and 1 */
int zeroval(Fn *, Blk *, Ref, int, int *);
void gvn(Fn *);

/* gcm.c */
int pinned(Ins *);
int pinned_fn(Fn *, Ins *);
void gcm(Fn *);

/* hd.c */
int anylane(Fn *);
int movebytes(Fn *);
int fieldaddrs(Fn *);
int loopaddrs(Fn *);
int loopends(Fn *);
int latesteps(Fn *);
int hdopt(Fn *);
void splitpaths(Fn *);
void hdlayout(Fn *);
void freefp(Fn *);
void unsignedfp(Fn *);
void sinkvalues(Fn *);
Ins *tailcall(Blk *);
Ins *lastcall(Blk *);
int hasalloc(Fn *);

/* ifopt.c */
int ifconvert(Fn *fn);

/* div.c */
int isdivcon(Fn *, Ins *);
void divcon(Fn *, Ins *, Ins **, uint *);
int remtests(Fn *);

/* simpl.c */
void simpl(Fn *);

/* live.c */
void liveon(BSet *, Blk *, Blk *);
void filllive(Fn *);

/* spill.c */
void fillcost(Fn *);
void spill(Fn *);
void spillfree(void);

/* color.c */
void color(Fn *);

/* split.c */
int loopsplit(Fn *);

/* loop.c */
void jtguard(Fn *);
void layout_cold_blocks(Fn *);
void replicatedispatch(Fn *);
int fuse_rotate(Fn *);
void phisplit(Fn *);
void fillfreq(Fn *);
void placestores(Fn *);

/* postopt.c */
void compact_spill_slots(Fn *);
void sort_slot_runs(Fn *);

/* rega.c */
void rega(Fn *);
void regafree(void);

/* emit.c */
void emitfnlnk(char *, Lnk *, FILE *);
void emitdat(Dat *, FILE *);
void emitdbgfile(char *, FILE *);
void emitdbgloc(uint, uint, FILE *);
int stashbits(bits, int);
int stashvec(bits, bits);
void objemitfin(void);
void objemitreset(void);
void elf_emitfnfin(char *, FILE *);
void elf_emitfin(FILE *);
void macho_emitfin(FILE *);
void pe_emitfin(FILE *);

/* obj.c */
void objstart(void);
void objend(QbeObj *);
void objfree(void);
void objfnstart(Fn *);
void objfnend(Fn *);
void objdat(Dat *);
int strbyte(char **);
void objpool(int, bits, bits, int);
uint32_t objref(Sym);
uint32_t objconst(int);
uchar *codeneed(int);
void codeput(uchar *);
void coderel(int, int, uint32_t, int64_t);
void codeloop(int);
void codejmp(uint);
void codejcc(int, uint);
void codecbz(int, int, int, uint);
void codetbz(int, int, uint, uint);
void codelbl(uint);
void codeloc(uint);
void codeframed(int);
void codeframe(uint);
void codecold(int);
void codealign(uint);
void codejtbl(uint);

/* words.c */
uint32_t wordshash(void);
int iswords(const char *, size_t);
int immlanes(int);
uint loadimms(int);
char *symname(uint32_t);
uint symalign(uint32_t);
void readwords(const uint32_t *, size_t, void (Dat *), void (Fn *));
int wordspos(void);
void wordsreset(void);
void writestart(FILE *);
void writefn(Fn *);
void writedat(Dat *);

/* elf.c */
void elfwrite(QbeObj *, FILE *);

/* arm64/isel.c */
void arm64_hoist_consts(Fn *);

/* amd64/isel.c */
void amd64_hoist_consts(Fn *, int);

/* Shared-table threaded Jjtbl dispatch predicate used by all amd64/arm64 emitters. */
static inline int
qbe_ref_no_reloc(Ref r, const Fn *fn)
{
	if (rtype(r) == RCon)
		return fn->con[r.val].type == CBits;
	if (rtype(r) == RMem)
		return fn->mem[r.val].offset.type != CAddr;
	return 1;
}

/* is entry n the first one of b's table for its target? Looks back a bit
 * only, so that some target may come more often. */
static inline int
firstto(Blk *b, uint n)
{
	uint k;

	if (b->jtbl[n] == b->s1)
		return 0;
	for (k=n; k>0 && n-k<16; k--)
		if (b->jtbl[k-1] == b->jtbl[n])
			return 0;
	return 1;
}

static inline int
qbe_is_threaded_jtbl(const Blk *h, const Fn *fn)
{
	if (!h || h->jmp.type != Jjtbl || h->njtbl < 64)
		return 0;
	uint real = 0;
	for (uint n = 0; n < h->nins; n++) {
		const Ins *i = &h->ins[n];
		int op = i->op;
		if (op == Onop || op == Odbgloc)
			continue;
		if (++real > 6)
			return 0;
		if (KBASE(i->cls) != 0)
			return 0;
		int ok = isload(op) || op == Ocopy || op == Oand || op == Oshl
			|| op == Oshr || op == Osar || op == Oadd || op == Osub
			|| (op >= Oextsb && op <= Oextuw);
		if (!ok)
			return 0;
		if (!qbe_ref_no_reloc(i->arg[0], fn) || !qbe_ref_no_reloc(i->arg[1], fn))
			return 0;
	}
	return 1;
}

static inline Blk *
qbe_threaded_jtbl_target(const Blk *b, const Fn *fn)
{
	if (b->jmp.type != Jjmp || b->s1 == b->link)
		return 0;
	Blk *ht = b->s1;
	for (int hop = 0; hop < 3 && ht && ht->nins == 0 && ht->jmp.type == Jjmp && ht->s1 != ht; hop++)
		ht = ht->s1;
	if (ht != b && qbe_is_threaded_jtbl(ht, fn))
		return ht;
	return 0;
}

/* True when b->jmp.arg (as Kw) is statically guaranteed < b->njtbl by instructions
 * inside b, so the range check (cmp + jae/bhs) before table lookup is dead. */
static inline int
qbe_jtbl_bounds_proven(const Blk *b, const Fn *fn)
{
	if (!b || b->jmp.type != Jjtbl || !isreg(b->jmp.arg) || b->njtbl == 0)
		return 0;
	Ref cur = b->jmp.arg;
	for (uint n = b->nins; n; n--) {
		const Ins *i = &b->ins[n - 1];
		if (i->op == Onop || i->op == Odbgloc)
			continue;
		if (req(i->to, cur)) {
			switch (i->op) {
			case Oloadub:
			case Oextub:
				return b->njtbl >= 256u;
			case Oloaduh:
			case Oextuh:
				return b->njtbl >= 65536u;
			case Oand:
				if (i->cls == Kw || i->cls == Kl) {
					Ref cr = rtype(i->arg[1]) == RCon ? i->arg[1]
						: (rtype(i->arg[0]) == RCon ? i->arg[0] : R);
					if (rtype(cr) == RCon && fn->con[cr.val].type == CBits) {
						uint32_t m = (uint32_t)fn->con[cr.val].bits.i;
						return m < b->njtbl;
					}
				}
				return 0;
			case Oextuw:
			case Oextsw:
			case Ocopy:
				if ((i->cls == Kw || i->cls == Kl) && isreg(i->arg[0])) {
					cur = i->arg[0];
					continue;
				}
				return 0;
			default:
				return 0;
			}
		}
		if (i->op == Ocall || i->op == Oswap || i->op == Osign
		|| i->op == Oxdiv || i->op == Oxidiv || i->op == Oximul || i->op == Oxmul
		|| i->op == Odiv || i->op == Oudiv || i->op == Orem || i->op == Ourem)
			return 0;
	}
	return 0;
}
