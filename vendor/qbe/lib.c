/* What main.c and the library share, and the library's calls. */
#include "all.h"
#include "config.h"
#include <math.h>
#include <setjmp.h>
#include <stdarg.h>

THREAD Target T;
THREAD int objmode;

char debug['Z'+1] = {
	['P'] = 0, /* parsing */
	['M'] = 0, /* memory optimization */
	['N'] = 0, /* ssa construction */
	['C'] = 0, /* copy elimination */
	['G'] = 0, /* gvn/gcm */
	['K'] = 0, /* if-conversion */
	['V'] = 0, /* vector legalization */
	['A'] = 0, /* abi lowering */
	['I'] = 0, /* instruction selection */
	['L'] = 0, /* liveness */
	['S'] = 0, /* spilling */
	['R'] = 0, /* reg. allocation */
};

extern Target T_amd64_sysv;
extern Target T_amd64_apple;
extern Target T_amd64_win;
extern Target T_arm64;
extern Target T_arm64_apple;
extern Target T_arm64_win;
extern Target T_rv64;

Target *targets[] = {
	&T_amd64_sysv,
	&T_amd64_apple,
	&T_amd64_win,
	&T_arm64,
	&T_arm64_apple,
	&T_arm64_win,
	&T_rv64,
	0
};
static THREAD jmp_buf *trap; /* where a library call returns errors */
static THREAD char errmsg[512];

/* An error ends the process, or the library call. */
static void
fail(int abrt)
{
	if (trap)
		longjmp(*trap, 1);
	fprintf(stderr, "qbe: %s\n", errmsg);
	if (abrt)
		abort();
	exit(1);
}

/* a mistake in the compiler */
void
die_(char *file, char *s, ...)
{
	va_list ap;
	int n;

	n = snprintf(errmsg, sizeof errmsg, "%s: dying: ", file);
	va_start(ap, s);
	vsnprintf(errmsg+n, sizeof errmsg - n, s, ap);
	va_end(ap);
	fail(1);
	abort();
}

/* a mistake in its input */
void
err(char *s, ...)
{
	va_list ap;
	char *path;
	int n;

	n = parsepos(&path);
	n = snprintf(errmsg, sizeof errmsg, "%s:%d: ", path, n);
	if (n >= (int)sizeof errmsg)
		n = 0;
	va_start(ap, s);
	vsnprintf(errmsg+n, sizeof errmsg - n, s, ap);
	va_end(ap);
	fail(0);
	abort();
}

/* the invariants of SSA form; the text output checks them, as the tests
 * of the passes use it */
static void
check(Fn *fn)
{
	if (!objmode)
		ssacheck(fn);
}

/* fn, from the parser to the output */
void
compile(Fn *fn, FILE *outf)
{
	uint n;
	int dbg, ext32;

	dbg = outf == 0 && !objmode;
	if (dbg)
		fprintf(stderr, "**** Function %s ****", fn->name);
	if (debug['P']) {
		fprintf(stderr, "\n> After parsing:\n");
		printfn(fn, stderr);
	}
	T.abi0(fn);
	if (!T.jtblclob)
		jtguard(fn);
	fillcfg(fn);
	filluse(fn);
	n = promote(fn);
	if (threadvars(fn)) {
		fillcfg(fn);
		n = 1;
	}
	if (n)
		filluse(fn);
	if (ssa(fn))
		filluse(fn);
	check(fn);
	fillalias(fn);
	if (loadopt(fn, 1)) {
		filluse(fn);
		fillalias(fn);
	}
	if (coalesce(fn))
		filluse(fn);
	n = anylane(fn);
	if (T.legal && T.legal(fn))
		n = 1;
	if (n)
		filluse(fn);
	filldom(fn);
	check(fn);
	gvn(fn);
	fieldaddrs(fn);
	simplcfg(fn);
	movebytes(fn);
	filluse(fn);
	filldom(fn);
	gcm(fn);
	filluse(fn);
	/* two reads at an address that was computed twice are now two reads
	 * of one address */
	fillalias(fn);
	if (loadopt(fn, 0))
		filluse(fn);
	check(fn);
	threadjmp(fn);
	if (T.cansel && ifconvert(fn)) {
		fillcfg(fn);
		filluse(fn);
		filldom(fn);
		check(fn);
	}
	ext32 = 0;
	if (bitopt(fn, &ext32)) {
		filluse(fn);
		check(fn);
	}
	if (ext32 && narrow_ext32_uses(fn)) {
		filluse(fn);
		check(fn);
	}
	if (fuse_rotate(fn))
		filluse(fn);
	if (loopaddrs(fn))
		filluse(fn);
	hdopt(fn);
	if (T.gpr0 == 1 && !T.arm64) {
		splitpaths(fn);
		freefp(fn);
	} else if (T.arm64)
		splitpaths(fn);
	T.abi1(fn);
	simpl(fn);
	fillcfg(fn);
	filluse(fn);
	T.isel(fn);
	fillcfg(fn);
	if (T.gpr0 == 1 || T.arm64) {
		keepcalls(fn);
		sinkvalues(fn);
	}
	if (fillloop(fn)) {
		filldom(fn);
		if (T.gpr0 == 1 && !T.arm64)
			amd64_hoist_consts(fn);
		else if (T.arm64)
			arm64_hoist_consts(fn);
	}
	filllive(fn);
	if (loopsplit(fn)) {
		fillcfg(fn);
		filllive(fn);
		fillloop(fn);
	}
	fillcost(fn);
	spill(fn);
	placestores(fn);
	phisplit(fn);
	color(fn);
	rega(fn);
	fillcfg(fn);
	simpljmp(fn);
	fillcfg(fn);
	compact_spill_slots(fn);
	if (strncmp(T.name, "arm64", 5) == 0)
		sort_slot_runs(fn);
	replicatedispatch(fn);
	assert(fn->rpo[0] == fn->start);
	if (T.gpr0 == 1 || T.arm64)
		hdlayout(fn);
	for (n=0;; n++)
		if (n == fn->nblk-1) {
			fn->rpo[n]->link = 0;
			break;
		} else
			fn->rpo[n]->link = fn->rpo[n+1];
	if (T.gpr0 != 1 && !T.arm64)
		layout_cold_blocks(fn);
	if (!dbg) {
		T.emitfn(fn, outf);
		if (!objmode)
			fprintf(outf, "/* end function %s */\n\n", fn->name);
	} else
		fprintf(stderr, "\n");
	freeall();
}

static void
libdbgfile(char *fn)
{
	(void)fn; /* a location is a number alone (qbe.h) */
}

static void
libdat(Dat *d)
{
	objdat(d);
	if (d->type == DEnd)
		freeall();
}

static THREAD uint32_t libseed, librnd;

static void
libfn(Fn *fn)
{
	Blk *b;

	if (libseed) {
		fn->apart = T.obj;
		for (b=fn->start; b; b=b->link) {
			librnd = librnd * 1103515245u + libseed;
			b->weight = librnd >> 30
				? ldexp(librnd >> 20 & 1023, librnd >> 16 & 15) : 0;
		}
	}
	compile(fn, 0);
}

static int
libcompile(const char *target, const char *il, const uint32_t *w, size_t n,
	uint32_t seed, QbeObj *obj)
{
	jmp_buf env;
	Target **t;

	errmsg[0] = 0;
	T = Deftgt;
	if (target) {
		for (t=targets; *t; t++)
			if (strcmp(target, (*t)->name) == 0)
				break;
		if (!*t) {
			snprintf(errmsg, sizeof errmsg,
				"unknown target '%s'", target);
			return 1;
		}
		T = **t;
	}
	if (!T.obj) {
		snprintf(errmsg, sizeof errmsg,
			"no object output for %s", T.name);
		return 1;
	}
	if (setjmp(env)) {
		trap = 0;
		libseed = 0;
		freeall();
		utilreset();
		copyfree();
		spillfree();
		regafree();
		objemitreset();
		wordsreset();
		return 1;
	}
	trap = &env;
	libseed = seed;
	librnd = 1;
	objmode = 1;
	objstart();
	if (w) {
		readwords(w, n, libdat, libfn);
		wordsreset();
	} else
		parse((char *)il, "il", libdbgfile, libdat, libfn);
	objemitfin();
	objend(obj);
	libseed = 0;
	trap = 0;
	return 0;
}

int
qbe_compile(const char *target, const char *il, size_t len, QbeObj *obj)
{
	assert(il[len] == 0);
	return libcompile(target, il, 0, len, 0, obj);
}

int
qbe_compile_seeded(const char *target, const char *il, size_t len,
	uint32_t seed, QbeObj *obj)
{
	assert(il[len] == 0);
	return libcompile(target, il, 0, len, seed, obj);
}

int
qbe_compile_words(const char *target, const uint32_t *il, size_t n,
	QbeObj *obj)
{
	return libcompile(target, 0, il, n, 0, obj);
}

const char *
qbe_error()
{
	return errmsg;
}

void
qbe_done()
{
	freeall();
	utilreset();
	parsefree();
	copyfree();
	spillfree();
	regafree();
	wordsreset();
	objfree();
}
