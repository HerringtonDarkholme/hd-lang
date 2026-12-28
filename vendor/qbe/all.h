#include <assert.h>
#include <ctype.h>
#include <inttypes.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "qbe.h"

#define MAKESURE(what, x) typedef char make_sure_##what[(x)?1:-1]
#define die(...) die_(__FILE__, __VA_ARGS__)

/* The library compiles functions on several threads at once
 * (lib.c), so every mutable global belongs to one thread. */
#if defined(__ELF__) && defined(__GNUC__)
	/* no call to __tls_get_addr() in position independent code */
	#define THREAD _Thread_local __attribute__((tls_model("initial-exec")))
#else
	#define THREAD _Thread_local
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
	bits rglob; /* globally live regs (e.g., sp, fp) */
	int nrglob;
	int *rsave; /* caller-save */
	int nrsave[2];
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
#define SLOT(x)  (Ref){RSlot, (x)&0x1fffffff}
#define TYPE(x)  (Ref){RType, x}
#define CALL(x)  (Ref){RCall, x}
#define MEM(x)   (Ref){RMem, x}
#define INT(x)   (Ref){RInt, (x)&0x1fffffff}

static inline int req(Ref a, Ref b)
{
	return a.type == b.type && a.val == b.val;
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
	X(jffo)   X(jffuo)  X(hlt)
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
	Blk *link;

	uint id;
	uint visit;
	uint pre, post; /* in a walk over the dominator tree */
	Blk *outer; /* the nearest dominator with a lower loop */

	Blk *idom;
	Blk *dom, *dlink;
	Blk **fron;
	uint nfron;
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
	char cold; /* seldom runs: laid out last */
	char hascall;
	char loopcall;       /* header of a loop with a call */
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
	int base;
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
	char align;
	char *sec;
	char *secf;
};

struct Shuf {
	uchar b[16]; /* 0..15 of arg[0], 16..31 of arg[1] */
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
	int retty; /* index in typ[], -1 if no aggregate return */
	Ref retr;
	Blk **rpo;
	bits reg;
	Seg *seg;
	int slot;
	int salign;
	char vararg;
	char dynalloc;
	char leaf;
	char traps; /* unused loads and divisions stay */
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
void die_(char *, char *, ...) __attribute__((noreturn));
void err(char *, ...) __attribute__((noreturn));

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
char *strf(Pool, char *, ...);
uint32_t intern(char *);
char *str(uint32_t);
int argcls(Ins *, int);
int isreg(Ref);
int iscmp(int, int *, int *);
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
int symeq(Sym, Sym);
Ref newcon(Con *, Fn *);
Ref getcon(int64_t, Fn *);
Ref getvec(int64_t, int64_t, Fn *);
uint getshuf(uchar [16], Fn *);
int addcon(Con *, Con *, int);
int isconbits(Fn *fn, Ref r, int64_t *v);
void salloc(Ref, Ref, Fn *);
void dumpts(BSet *, Tmp *, FILE *);
void runmatch(uchar *, Num *, Ref, Ref *);
void bsinit(BSet *, uint);
MAKESURE(NBit_is_64, NBit == 64);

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
void fillfron(Fn *);
void loopiter(Fn *, void (*)(Blk *, Blk *));
void filldepth(Fn *);
Blk *lca(Blk *, Blk *);
void fillloop(Fn *);
void simpljmp(Fn *);
int ifgraph(Blk *, Blk **, Blk **, Blk **);
void simplcfg(Fn *);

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
int loadopt(Fn *);

/* ssa.c */
void adduse(Tmp *, int, Blk *, ...);
void filluse(Fn *);
int ssa(Fn *);
void ssacheck(Fn *);

/* copy.c */
void copyfree(void);
int narrowpars(Fn *fn);
Ref copyref(Fn *, Blk *, Ins *);
Ref phicopyref(Fn *, Blk *, Phi *);

/* fold.c */
int foldint(Con *, int, int, Con *, Con *);
Ref foldref(Fn *, Ins *);

/* gvn.c */
extern THREAD Ref con01[2];  /* 0 and 1 */
int zeroval(Fn *, Blk *, Ref, int, int *);
void gvn(Fn *);

/* gcm.c */
int pinned(Ins *);
void gcm(Fn *);

/* hd.c */
int hdopt(Fn *);
void hdlayout(Fn *);

/* ifopt.c */
int ifconvert(Fn *fn);

/* div.c */
int isdivcon(Fn *, Ins *);
void divcon(Fn *, Ins *, Ins **, uint *);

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
void phisplit(Fn *);
void fillfreq(Fn *);
void placestores(Fn *);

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
void codejmp(uint);
void codejcc(int, uint);
void codelbl(uint);
void codeloc(uint);
void codealign(void);

/* words.c */
uint32_t wordshash(void);
int iswords(const char *, size_t);
int immlanes(int);
char *symname(uint32_t);
void readwords(const uint32_t *, size_t, void (Dat *), void (Fn *));
int wordspos(void);
void wordsreset(void);
void writestart(FILE *);
void writefn(Fn *);
void writedat(Dat *);

/* elf.c */
void elfwrite(QbeObj *, FILE *);
