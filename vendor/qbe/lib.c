/* What main.c and the library share, and the library's calls. */
#include "all.h"
#include "config.h"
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
	if (slots(fn)) {
		fillcfg(fn);
		filluse(fn);
	}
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
	if (remtests(fn))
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
	if (joinsame(fn))
		fillcfg(fn);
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
	if ((n = bitopt(fn, &ext32))) {
		if (n & 2)
			filldom(fn);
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
		unsignedfp(fn);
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
	if (T.gpr0 == 1 || T.arm64)
		sinkvalues(fn);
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

static void
libfn(Fn *fn)
{
	compile(fn, 0);
}

static int
libcompile(const char *target, const char *il, const uint32_t *w, size_t n,
	QbeObj *obj)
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
	objmode = 1;
	objstart();
	if (w) {
		readwords(w, n, libdat, libfn);
		wordsreset();
	} else
		parse((char *)il, "il", libdbgfile, libdat, libfn);
	objemitfin();
	objend(obj);
	trap = 0;
	return 0;
}

int
qbe_compile(const char *target, const char *il, size_t len, QbeObj *obj)
{
	assert(il[len] == 0);
	return libcompile(target, il, 0, len, obj);
}

int
qbe_compile_words(const char *target, const uint32_t *il, size_t n,
	QbeObj *obj)
{
	return libcompile(target, 0, il, n, obj);
}

/* What qbe_code gives, one block of words and then bytes. */
static THREAD uint32_t *flat;
static THREAD size_t capflat;

/* Whether the linker of hd's images knows how to fill in r. */
static int
knownrel(QbeRel *r)
{
	if (r->sec != QBE_TEXT && r->sec != QBE_COLD)
		return 0;
	if (strncmp(T.name, "arm64", 5) == 0)
		return r->kind == 4 || (r->kind >= 9 && r->kind <= 11);
	return r->kind == 4 || r->kind == 5;
}

int
qbe_code(const uint32_t *il, size_t n, uint64_t out[2])
{
	static const int part[3] = {QBE_TEXT, QBE_COLD, QBE_RODATA};
	QbeObj o;
	QbeSym *s;
	QbeRel *r;
	uint32_t *w;
	unsigned char *b;
	uint64_t size;
	size_t k;

	out[0] = (uintptr_t)errmsg;
	if (libcompile(0, 0, il, n, &o)) {
		out[1] = strlen(errmsg);
		return 1;
	}
	size = 8 * 4 + 16 * (uint64_t)o.nsym + 20 * (uint64_t)o.nrel
		+ 8 * ((uint64_t)o.nloc + o.ncloc);
	for (k=0; k<3; k++)
		size += o.size[part[k]];
	if (size > UINT32_MAX) {
		snprintf(errmsg, sizeof errmsg, "its code is too large");
		out[1] = strlen(errmsg);
		return 1;
	}
	if (size > capflat) {
		free(flat);
		capflat = size < 4096 ? 4096 : size + size / 2;
		flat = malloc(capflat);
		if (!flat) {
			capflat = 0;
			snprintf(errmsg, sizeof errmsg, "no memory");
			out[1] = strlen(errmsg);
			return 1;
		}
	}
	w = flat;
	for (k=0; k<3; k++)
		*w++ = o.size[part[k]];
	*w++ = o.align[QBE_TEXT];
	*w++ = o.nsym;
	*w++ = o.nrel;
	*w++ = o.nloc;
	*w++ = o.ncloc;
	for (s=o.sym; s<o.sym+o.nsym; s++) {
		*w++ = s->id;
		*w++ = s->sec << 1 | (s->global != 0);
		*w++ = s->off;
		*w++ = s->frame;
	}
	for (r=o.rel; r<o.rel+o.nrel; r++) {
		if (!knownrel(r)) {
			snprintf(errmsg, sizeof errmsg,
				"a relocation of kind %u in code", r->kind);
			out[1] = strlen(errmsg);
			return 1;
		}
		*w++ = r->sym << 1 | (r->sec == QBE_COLD);
		*w++ = r->off;
		*w++ = r->kind;
		*w++ = (uint64_t)r->add;
		*w++ = (uint64_t)r->add >> 32;
	}
	for (k=0; k<o.nloc; k++) {
		*w++ = o.loc[k].off;
		*w++ = o.loc[k].loc;
	}
	for (k=0; k<o.ncloc; k++) {
		*w++ = o.cloc[k].off;
		*w++ = o.cloc[k].loc;
	}
	b = (unsigned char *)w;
	for (k=0; k<3; k++)
		if (o.size[part[k]]) {
			memcpy(b, o.sec[part[k]], o.size[part[k]]);
			b += o.size[part[k]];
		}
	out[0] = (uintptr_t)flat;
	out[1] = size;
	return 0;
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
	free(flat);
	flat = 0;
	capflat = 0;
}
