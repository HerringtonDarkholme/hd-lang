#include "all.h"
#include "config.h"
#include <getopt.h>

extern Target Deftgt;

static FILE *outf;
static int dbg;

static void
data(Dat *d)
{
	if (dbg)
		return;
	if (objmode)
		objdat(d);
	else
		emitdat(d, outf);
	if (d->type == DEnd) {
		if (!objmode)
			fputs("/* end data */\n\n", outf);
		freeall();
	}
}

static void
func(Fn *fn)
{
	compile(fn, dbg ? 0 : outf);
}

static void
dbgfile(char *fn)
{
	if (!objmode)
		emitdbgfile(fn, outf);
}

/* the content of a file, and a 0 */
static char *
readall(FILE *inf)
{
	char *s;
	size_t n, cap;

	cap = 1 << 16;
	s = malloc(cap);
	for (n=0; s;) {
		n += fread(s+n, 1, cap-n, inf);
		if (n < cap)
			break;
		cap *= 2;
		s = realloc(s, cap);
	}
	if (!s)
		die("out of memory");
	s[n] = 0;
	return s;
}

int
main(int ac, char *av[])
{
	Target **t;
	FILE *inf, *hf;
	char *f, *sep, *il;
	QbeObj obj;
	int c;

	T = Deftgt;
	outf = stdout;
	while ((c = getopt(ac, av, "chd:o:t:")) != -1)
		switch (c) {
		case 'c':
			objmode = 1;
			break;
		case 'd':
			for (; *optarg; optarg++)
				if (isalpha(*optarg)) {
					debug[toupper(*optarg)] = 1;
					dbg = 1;
				}
			break;
		case 'o':
			if (strcmp(optarg, "-") != 0) {
				outf = fopen(optarg, "w");
				if (!outf) {
					fprintf(stderr, "cannot open '%s'\n", optarg);
					exit(1);
				}
			}
			break;
		case 't':
			if (strcmp(optarg, "?") == 0) {
				puts(T.name);
				exit(0);
			}
			for (t=targets;; t++) {
				if (!*t) {
					fprintf(stderr, "unknown target '%s'\n", optarg);
					exit(1);
				}
				if (strcmp(optarg, (*t)->name) == 0) {
					T = **t;
					break;
				}
			}
			break;
		case 'h':
		default:
			hf = c != 'h' ? stderr : stdout;
			fprintf(hf, "%s [OPTIONS] {file.ssa, -}\n", av[0]);
			fprintf(hf, "\t%-11s prints this help\n", "-h");
			fprintf(hf, "\t%-11s output to file\n", "-o file");
			fprintf(hf, "\t%-11s write an object, not assembly\n", "-c");
			fprintf(hf, "\t%-11s generate for a target among:\n", "-t <target>");
			fprintf(hf, "\t%-11s ", "");
			for (t=targets, sep=""; *t; t++, sep=", ") {
				fprintf(hf, "%s%s", sep, (*t)->name);
				if (*t == &Deftgt)
					fputs(" (default)", hf);
			}
			fprintf(hf, "\n");
			fprintf(hf, "\t%-11s dump debug information\n", "-d <flags>");
			exit(c != 'h');
		}

	if (dbg)
		objmode = 0;
	if (objmode) {
		if (!T.obj) {
			fprintf(stderr, "no object output for %s\n", T.name);
			exit(1);
		}
		objstart();
	}

	do {
		f = av[optind];
		if (!f || strcmp(f, "-") == 0) {
			inf = stdin;
			f = "-";
		} else {
			inf = fopen(f, "r");
			if (!inf) {
				fprintf(stderr, "cannot open '%s'\n", f);
				exit(1);
			}
		}
		il = readall(inf);
		fclose(inf);
		parse(il, f, dbgfile, data, func);
		free(il);
	} while (++optind < ac);

	if (objmode) {
		objemitfin();
		objend(&obj);
		elfwrite(&obj, outf);
	} else if (!dbg)
		T.emitfin(outf);
	if (fflush(outf) || ferror(outf)) {
		fprintf(stderr, "cannot write the output\n");
		exit(1);
	}

	exit(0);
}
