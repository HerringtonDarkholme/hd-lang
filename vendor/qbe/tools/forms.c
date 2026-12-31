/* Gives the writers of machine code every instruction with every kind of
 * operand, most of which no processor has.
 *
 *     make forms && tools/forms.py
 *
 * A writer must stop at what it has no code for ("no machine code").  It
 * writes the rest, and forms.py asks the assembler if the text output of the
 * same instruction is those bytes.  Here, a register that an instruction uses
 * becomes a temporary that got none, and that must stop too.
 *
 * It is built with NDEBUG, as in a release of hd: an assert is not there. */
#define _POSIX_C_SOURCE 200809L /* sigsetjmp, open_memstream */
#include "../all.h"
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>

extern Target T_amd64_sysv, T_arm64;
THREAD Target T;
THREAD int objmode;
char debug['Z'+1];
Target *targets[] = {0};

static sigjmp_buf trap;

void
die_(char *file, char *s, ...)
{
	(void)file;
	(void)s;
	siglongjmp(trap, 1);
}

void
err(char *s, ...)
{
	(void)s;
	siglongjmp(trap, 1);
}

void
compile(Fn *fn, FILE *f)
{
	(void)fn;
	(void)f;
}

static void
crash(int sig)
{
	(void)sig;
	siglongjmp(trap, 2);
}

enum { MaxCode = 256 };

static Con *con;
static Mem *mem;
static Shuf shuf[1];
static Tmp tmp[Tmp0+1];

static void
makefn(Fn *fn, Blk *b, Ins *i)
{
	static Blk *rpo[1];
	int t;

	memset(fn, 0, sizeof *fn);
	memset(b, 0, sizeof *b);
	/* freeall() takes them back */
	con = vnew(6, sizeof *con, PFn);
	mem = vnew(2, sizeof *mem, PFn);
	con[0] = (Con){.type = CUndef};
	con[1] = (Con){.type = CBits};
	con[2] = (Con){.type = CBits, .bits.i = 7};
	con[3] = (Con){.type = CBits, .bits.i = 0x123456};
	con[4] = (Con){.type = CBits, .bits.i = 0x123456789abc};
	con[5] = (Con){.type = CBits, .bits.i = -3};
	t = T.arm64 ? T.gpr0 + 9 : T.gpr0 + 3;
	mem[0] = (Mem){.offset = {.type = CBits, .bits.i = 8},
		.base = TMP(t), .index = R, .scale = 1};
	mem[1] = (Mem){.offset = {.type = CBits, .bits.i = T.arm64 ? 0 : 8},
		.base = TMP(t), .index = TMP(t+1), .scale = 1};
	for (t=0; t<16; t++)
		shuf[0].b[t] = (5*t + 3) % 32;
	rpo[0] = b;
	b->ins = i;
	b->nins = 1;
	b->jmp.type = Jhlt;
	fn->start = b;
	fn->rpo = rpo;
	fn->nblk = 1;
	fn->tmp = tmp;
	fn->ntmp = Tmp0+1;
	fn->con = con;
	fn->ncon = 6;
	fn->mem = mem;
	fn->nmem = 2;
	fn->shuf = shuf;
	fn->nshuf = 1;
	fn->slot = 8;
	fn->leaf = 1;
	fn->name = "f";
	fn->id = intern("f");
	fn->retty = -1;
	fn->lnk.align = 16;
}

/* the size of the code, or -1 if the writer refuses, or -2 for a crash */
static int
encode(Ins i, uchar *code, int *nrel)
{
	QbeObj o;
	Fn fn;
	Blk b;
	int r;

	if ((r = sigsetjmp(trap, 1))) {
		freeall();
		objemitreset();
		return -r;
	}
	makefn(&fn, &b, &i);
	objmode = 1;
	objstart();
	T.emitfn(&fn, 0);
	objemitfin();
	objend(&o);
	if (o.size[QBE_TEXT] > MaxCode)
		return -2;
	memcpy(code, o.sec[QBE_TEXT], o.size[QBE_TEXT]);
	*nrel = o.nrel;
	freeall();
	return o.size[QBE_TEXT];
}

/* the text of the same */
static int
text(Ins i, FILE *f)
{
	Fn fn;
	Blk b;

	if (sigsetjmp(trap, 1)) {
		freeall();
		return 0;
	}
	makefn(&fn, &b, &i);
	objmode = 0;
	T.emitfn(&fn, f);
	freeall();
	return 1;
}

/* what the assembler has no line for, or reads in another way */
static int
noasm(Ins *i)
{
	switch (i->op) {
	case Osar: case Oshr: case Oshl: case Orotr: case Orotl:
		/* the count is modulo the size, and 0 is a copy on arm64 */
		return rtype(i->arg[1]) == RCon
			&& (i->arg[1].val > 2 || (T.arm64 && i->arg[1].val == 1));
	case Osalloc:
		return i->cls != Kl
			|| (T.arm64 && rtype(i->arg[0]) == RCon);
	case Oaddr:
		/* a copy of a register is there for the start of the heap */
		return T.arm64 && isreg(i->arg[0]);
	case Oafcmp:
		/* fcmpe, which differs in a flag that nothing reads */
	case Oswap:
		/* the same with its operands in another order */
	case Odbgloc:
		return 1;
	}
	return 0;
}

static char *
show(Ref r)
{
	static char buf[4][32];
	static int n;
	char *s;

	s = buf[n++ % 4];
	if (req(r, R))
		return "-";
	switch (rtype(r)) {
	case RTmp:
		sprintf(s, r.val >= Tmp0 ? "tmp" : (int)r.val >= T.fpr0
			? "f%d" : "r%d", r.val);
		break;
	case RCon:
		sprintf(s, "#%d", r.val);
		break;
	case RSlot:
		return "slot";
	case RMem:
		return r.val ? "mem+index" : "mem";
	}
	return s;
}

int
main(int ac, char *av[])
{
	static uchar code[MaxCode], other[MaxCode];
	Ref to[5], arg[2][12], *r, old;
	Ins i;
	char *buf;
	size_t sz;
	FILE *f;
	int op, k, x, y, z, n, m, p, q, rel, rel1, ncase, nbad, nno, nrel, notext;

	if (ac != 2)
		return 1;
	T = strcmp(av[1], "arm64") == 0 ? T_arm64 : T_amd64_sysv;
	signal(SIGSEGV, crash);
	signal(SIGABRT, crash);
	to[0] = R;
	to[1] = TMP(T.gpr0 + 1);
	to[2] = TMP(T.fpr0 + 1);
	to[3] = SLOT(0);
	for (p=0; p<2; p++) {
		n = 0;
		arg[p][n++] = R;
		arg[p][n++] = TMP(T.gpr0 + 5 + p);
		arg[p][n++] = TMP(T.fpr0 + 5 + p);
		for (q=1; q<6; q++)
			arg[p][n++] = CON(q);
		arg[p][n++] = SLOT(2);
		arg[p][n++] = MEM(0);
		arg[p][n++] = MEM(1);
	}
	q = n;
	ncase = nbad = nno = nrel = notext = 0;
	for (op=1; op<NOp; op++)
	for (k=0; k<=Kv; k++)
	for (x=0; x<4; x++)
	for (y=0; y<q; y++)
	for (z=0; z<q; z++) {
		i = (Ins){.op = op, .cls = k, .to = to[x],
			.arg = {arg[0][y], arg[1][z]}};
		n = encode(i, code, &rel);
		if (n < 0) {
			nno++;
			if (n == -2) {
				nbad++;
				fprintf(stderr, "crash: %s.%d %s %s %s\n",
					optab[op].name, k, show(i.to),
					show(i.arg[0]), show(i.arg[1]));
			}
			continue;
		}
		/* registers that are there matter, or are not looked at */
		for (p=0; p<3; p++) {
			r = p == 2 ? &i.to : &i.arg[p];
			if (!isreg(*r))
				continue;
			old = *r;
			*r = TMP(old.val + 7);
			m = encode(i, other, &rel1);
			if (m != n || memcmp(code, other, n) != 0) {
				*r = TMP(Tmp0);
				if (encode(i, other, &rel1) != -1) {
					nbad++;
					fprintf(stderr, "takes no register:"
						" %s.%d %s %s %s\n",
						optab[op].name, k, show(i.to),
						show(i.arg[0]), show(i.arg[1]));
				}
			}
			*r = old;
		}
		if (rel) {
			nrel++;
			continue;
		}
		if (noasm(&i)) {
			notext++;
			continue;
		}
		f = open_memstream(&buf, &sz);
		m = text(i, f);
		fclose(f);
		if (!m)
			/* the text output has less instructions */
			notext++;
		else {
			printf("//case %s.%d %s %s %s\n.text\n.balign %d, 0xcc\n%s",
				optab[op].name, k, show(i.to), show(i.arg[0]),
				show(i.arg[1]), MaxCode, buf);
			printf(".section .ours,\"a\"\n.balign %d, 0xcc\n.byte ",
				MaxCode);
			for (m=0; m<n; m++)
				printf(m ? ",%d" : "%d", code[m]);
			printf("\n");
			ncase++;
		}
		free(buf);
	}
	fprintf(stderr, "%s: %d refused, %d for the assembler, %d with a"
		" relocation, %d without text, %d wrong\n",
		av[1], nno, ncase, nrel, notext, nbad);
	return nbad != 0;
}
