#include "all.h"

#define CMP(X) \
	X(Ciule,      "be", "a") \
	X(Ciult,      "b", "ae") \
	X(Cisle,      "le", "g") \
	X(Cislt,      "l", "ge") \
	X(Cisgt,      "g", "le") \
	X(Cisge,      "ge", "l") \
	X(Ciugt,      "a", "be") \
	X(Ciuge,      "ae", "b") \
	X(Cieq,       "z", "nz") \
	X(Cine,       "nz", "z") \
	X(NCmpI+Cfle, "?" , "?") \
	X(NCmpI+Cflt, "?",  "?") \
	X(NCmpI+Cfgt, "a", "be") \
	X(NCmpI+Cfge, "ae", "b") \
	X(NCmpI+Cfo,  "np", "p") \
	X(NCmpI+Cfuo, "p", "np")

enum {
	SLong = 0,
	SWord = 1,
	SShort = 2,
	SByte = 3,

	Ki = -1, /* matches Kw and Kl */
	Ka = -2, /* matches all classes */
};

/* Instruction format strings:
 *
 * if the format string starts with -, the instruction
 * is assumed to be 3-address and is put in 2-address
 * mode using an extra mov if necessary
 *
 * if the format string starts with +, the same as the
 * above applies, but commutativity is also assumed
 *
 * %k  is used to set the class of the instruction,
 *     it'll expand to "l", "q", "ss", "sd", depending
 *     on the instruction class
 * %0  designates the first argument
 * %1  designates the second argument
 * %=  designates the result
 *
 * if %k is not used, a prefix to 0, 1, or = must be
 * added, it can be:
 *   M - memory reference
 *   L - long  (64 bits)
 *   W - word  (32 bits)
 *   H - short (16 bits)
 *   B - byte  (8 bits)
 *   S - single precision float
 *   D - double precision float
 */
static struct {
	short op;
	short cls;
	char *fmt;
} omap[] = {
	{ Oadd,     Ka, "+add%k %1, %=" },
	{ Osub,     Ka, "-sub%k %1, %=" },
	{ Oand,     Ki, "+and%k %1, %=" },
	{ Oor,      Ki, "+or%k %1, %=" },
	{ Oxor,     Ki, "+xor%k %1, %=" },
	{ Osar,     Ki, "-sar%k %B1, %=" },
	{ Oshr,     Ki, "-shr%k %B1, %=" },
	{ Oshl,     Ki, "-shl%k %B1, %=" },
	{ Omul,     Ki, "+imul%k %1, %=" },
	{ Omul,     Ks, "+mulss %1, %=" },
	{ Omul,     Kd, "+mulsd %1, %=" },
	{ Odiv,     Ka, "-div%k %1, %=" },
	{ Ostorel,  Ka, "movq %L0, %M1" },
	{ Ostorew,  Ka, "movl %W0, %M1" },
	{ Ostoreh,  Ka, "movw %H0, %M1" },
	{ Ostoreb,  Ka, "movb %B0, %M1" },
	{ Ostores,  Ka, "movss %S0, %M1" },
	{ Ostored,  Ka, "movsd %D0, %M1" },
	{ Ostorev,  Ka, "movups %D0, %M1" },
	{ Oload,    Ka, "mov%k %M0, %=" },
	{ Oloadsw,  Kl, "movslq %M0, %L=" },
	{ Oloadsw,  Kw, "movl %M0, %W=" },
	{ Oloaduw,  Ki, "movl %M0, %W=" },
	{ Oloadsh,  Ki, "movsw%k %M0, %=" },
	{ Oloaduh,  Ki, "movzw%k %M0, %=" },
	{ Ostorevw, Ka, "movl %W0, %M1" },
	{ Ostorevh, Ka, "movw %H0, %M1" },
	{ Oloadvuw, Ki, "movl %M0, %W=" },
	{ Oloadvuh, Ki, "movzw%k %M0, %=" },
	{ Oloadsb,  Ki, "movsb%k %M0, %=" },
	{ Oloadub,  Ki, "movzb%k %M0, %=" },
	{ Oextsw,   Kl, "movslq %W0, %L=" },
	{ Oextuw,   Kl, "movl %W0, %W=" },
	{ Oextsh,   Ki, "movsw%k %H0, %=" },
	{ Oextuh,   Ki, "movzw%k %H0, %=" },
	{ Oextsb,   Ki, "movsb%k %B0, %=" },
	{ Oextub,   Ki, "movzb%k %B0, %=" },

	{ Oexts,    Kd, "cvtss2sd %0, %=" },
	{ Otruncd,  Ks, "cvtsd2ss %0, %=" },
	{ Ostosi,   Ki, "cvttss2si%k %0, %=" },
	{ Odtosi,   Ki, "cvttsd2si%k %0, %=" },
	{ Oswtof,   Ka, "xorps %D=, %D=\n\tcvtsi2%kl %W0, %=" },
	{ Osltof,   Ka, "xorps %D=, %D=\n\tcvtsi2%kq %L0, %=" },
	{ Ocast,    Ki, "movq %D0, %L=" },
	{ Ocast,    Ka, "movq %L0, %D=" },

	{ Osqrt,    Ka, "-sqrt%k %=, %=" },
	{ Ofloor,   Ka, "round%k $9, %0, %=" },
	{ Oceil,    Ka, "round%k $10, %0, %=" },
	{ Oftrunc,  Ka, "round%k $11, %0, %=" },
	{ Orint,    Ka, "round%k $8, %0, %=" },
	{ Olzcnt,   Ki, "lzcnt%k %0, %=" },
	{ Otzcnt,   Ki, "tzcnt%k %0, %=" },
	{ Opopcnt,  Ki, "popcnt%k %0, %=" },
	{ Oxandn,   Ki, "andn%k %1, %0, %=" },
	{ Oxblsr,   Ki, "blsr%k %0, %=" },
	{ Orotl,    Ki, "-rol%k %B1, %=" },
	{ Orotr,    Ki, "-ror%k %B1, %=" },
	{ Otruncl,  Kw, "movl %W0, %W=" },
	{ Oaddr,    Ki, "lea%k %M0, %=" },
	{ Oswap,    Ki, "xchg%k %0, %1" },
	{ Oxxadd8, Ki, "-lock\n\txaddb %B=, %M1" },
	{ Oxxchg8, Ki, "-xchgb %B=, %M1" },
	{ Oxcas8, Ki, "lock\n\tcmpxchgb %B0, %M1" },
	{ Oxxadd16, Ki, "-lock\n\txaddw %H=, %M1" },
	{ Oxxchg16, Ki, "-xchgw %H=, %M1" },
	{ Oxcas16, Ki, "lock\n\tcmpxchgw %H0, %M1" },
	{ Oxxadd32, Ki, "-lock\n\txaddl %W=, %M1" },
	{ Oxxchg32, Ki, "-xchgl %W=, %M1" },
	{ Oxcas32, Ki, "lock\n\tcmpxchgl %W0, %M1" },
	{ Oxxadd64, Kl, "-lock\n\txaddq %L=, %M1" },
	{ Oxxchg64, Kl, "-xchgq %L=, %M1" },
	{ Oxcas64, Kl, "lock\n\tcmpxchgq %L0, %M1" },
	{ Osign,    Kl, "cqto" },
	{ Osign,    Kw, "cltd" },
	{ Oxmul,   Ki, "mul%k %0" },
	{ Oximul,   Ki, "imul%k %0" },
	{ Oxdiv,    Ki, "div%k %0" },
	{ Oxidiv,   Ki, "idiv%k %0" },
	{ Oxcmp,    Ks, "ucomiss %S0, %S1" },
	{ Oxcmp,    Kd, "ucomisd %D0, %D1" },
	{ Oxcmp,    Ki, "cmp%k %0, %1" },
	{ Oxtest,   Ki, "test%k %0, %1" },
#define X(c, s, _) \
	{ Oflag+c,  Ki, "movl $0, %W=\n\tset" s " %B=" },
	CMP(X)
#undef X
	{ Oflagfeq, Ki, "movl $0, %W=\n\tsetz %B=" },
	{ Oflagfne, Ki, "movl $0, %W=\n\tsetnz %B=" },
	{ NOp, 0, 0 }
};

static char cmov[][2][16] = {
#define X(c, s0, s1) \
	[c] = { \
		"cmov" s0 " %0, %=", \
		"cmov" s1 " %1, %=", \
	},
	CMP(X)
#undef X
};

static char *rname[][4] = {
	[RAX] = {"rax", "eax", "ax", "al"},
	[RBX] = {"rbx", "ebx", "bx", "bl"},
	[RCX] = {"rcx", "ecx", "cx", "cl"},
	[RDX] = {"rdx", "edx", "dx", "dl"},
	[RSI] = {"rsi", "esi", "si", "sil"},
	[RDI] = {"rdi", "edi", "di", "dil"},
	[RBP] = {"rbp", "ebp", "bp", "bpl"},
	[RSP] = {"rsp", "esp", "sp", "spl"},
	[R8 ] = {"r8" , "r8d", "r8w", "r8b"},
	[R9 ] = {"r9" , "r9d", "r9w", "r9b"},
	[R10] = {"r10", "r10d", "r10w", "r10b"},
	[R11] = {"r11", "r11d", "r11w", "r11b"},
	[R12] = {"r12", "r12d", "r12w", "r12b"},
	[R13] = {"r13", "r13d", "r13w", "r13b"},
	[R14] = {"r14", "r14d", "r14w", "r14b"},
	[R15] = {"r15", "r15d", "r15w", "r15b"},
};


int
amd64_slot(Ref r, E *e)
{
	int s;

	if (isfield(r))
		return fieldoff(r);
	s = rsval(r);
	assert(s <= e->fn->slot);
	/* specific to NAlign == 3 */
	if (s < 0) {
		if (e->fp == RSP)
			return 4*-s - 8 + e->fsz + e->nclob*8;
		else
			return 4*-s;
	}
	else if (e->fp == RSP)
		return 4*s + (e->fn->leaf ? e->nclob*8 : (int)e->fn->outargs);
	else if (e->fn->vararg) {
		if (T.windows)
			return -4 * (e->fn->slot - s);
		else
			return -176 + -4 * (e->fn->slot - s);
	} else
		return -4 * (e->fn->slot - s);
}

static void
emitcon(Con *con, E *e)
{
	char *p, *l;

	switch (con->type) {
	case CAddr:
		if (con->sym.type == SPool) {
			fprintf(e->f, "%sfp%u", T.asloc, con->sym.id);
			break;
		}
		l = str(con->sym.id);
		p = l[0] == '"' ? "" : T.assym;
		if (con->sym.type == SThr) {
			assert(!T.apple);
			fprintf(e->f, "%%fs:%s%s@tpoff", p, l);
		} else {
			assert((con->sym.type & ~SExt) == SGlo);
			fprintf(e->f, "%s%s", p, l);
		}
		if (con->bits.i)
			fprintf(e->f, "%+"PRId64, con->bits.i);
		break;
	case CBits:
		fprintf(e->f, "%"PRId64, con->bits.i);
		break;
	default:
		die("unreachable");
	}
}

static char *
regtoa(int reg, int sz)
{
	static THREAD char buf[16];

	assert(reg <= XMM15);
	if (reg >= XMM0) {
		sprintf(buf, "xmm%d", reg-XMM0);
		return buf;
	} else
		return rname[reg][sz];
}

static Ref
getarg(char c, Ins *i)
{
	switch (c) {
	case '0':
		return i->arg[0];
	case '1':
		return i->arg[1];
	case '=':
		return i->to;
	default:
		die("invalid arg letter %c", c);
	}
}

static void emitins(Ins, E *);
static Tpl omaptpl[sizeof omap / sizeof omap[0]][NCls];
static Tpl cmovtpl[NCmp][2][NCls];

static void
emitcopy(Ref r1, Ref r2, int k, E *e)
{
	Ins icp;

	icp.op = Ocopy;
	icp.arg[0] = r2;
	icp.to = r1;
	icp.cls = k;
	emitins(icp, e);
}

/* Each place that emits a line keeps the templates read from it, one
 * for a class.  The line must be a literal, hence the "". */
#define emitf(s, i, e) \
	do { static Tpl tpl_[NCls]; emitt("" s, tpl_, i, e); } while (0)

static void
emitt(char *s, Tpl *tpl, Ins *i, E *e)
{
	static char clstoa[][4] = {"l", "q", "ss", "sd", "ups"};
	char c;
	int sz;
	Ref ref;
	Mem *m;
	Con off;

	switch (*s) {
	case '+':
		if (req(i->arg[1], i->to)
		/* a load into the result takes the copy's place, and the address
		 * can be in that register */
		|| (rtype(i->arg[1]) == RMem && !req(i->arg[0], i->to))) {
			ref = i->arg[0];
			i->arg[0] = i->arg[1];
			i->arg[1] = ref;
		}
		/* fall through */
	case '-':
		assert((!req(i->arg[1], i->to) || req(i->arg[0], i->to)) &&
			"cannot convert to 2-address");
		emitcopy(i->to, i->arg[0], i->cls, e);
		s++;
		break;
	}

	if (objmode) {
		tpl += i->cls;
		if (!qbe_load_acquire(&tpl->n))
			amd64_mktpl(tpl, s, i->cls);
		amd64_enc(tpl, i, e);
		return;
	}
	fputc('\t', e->f);
Next:
	while ((c = *s++) != '%')
		if (!c) {
			fputc('\n', e->f);
			return;
		} else
			fputc(c, e->f);
	switch ((c = *s++)) {
	case '%':
		fputc('%', e->f);
		break;
	case 'k':
		fputs(clstoa[i->cls], e->f);
		break;
	case '0':
	case '1':
	case '=':
		sz = KWIDE(i->cls) ? SLong : SWord;
		s--;
		goto Opnd;
	case 'D':
	case 'S':
		sz = SLong; /* does not matter for floats */
	Opnd:
		c = *s++;
		ref = getarg(c, i);
		switch (rtype(ref)) {
		case RTmp:
			assert(isreg(ref));
			fprintf(e->f, "%%%s", regtoa(ref.val, sz));
			break;
		case RSlot:
			fprintf(e->f, "%d(%%%s)",
				amd64_slot(ref, e),
				regtoa(isfield(ref) ? T.hreg : e->fp, SLong)
			);
			break;
		case RMem:
		MemOpnd:
			m = &e->fn->mem[ref.val];
			if (rtype(m->base) == RSlot) {
				off.type = CBits;
				off.bits.i = amd64_slot(m->base, e);
				addcon(&m->offset, &off, 1);
				m->base = TMP(e->fp);
			}
			if (m->offset.type != CUndef)
				emitcon(&m->offset, e);
			fputc('(', e->f);
			if (!req(m->base, R))
				fprintf(e->f, "%%%s",
					regtoa(m->base.val, SLong)
				);
			else if (m->offset.type == CAddr)
				fprintf(e->f, "%%rip");
			if (!req(m->index, R))
				fprintf(e->f, ", %%%s, %d",
					regtoa(m->index.val, SLong),
					m->scale
				);
			fputc(')', e->f);
			break;
		case RCon:
			fputc('$', e->f);
			emitcon(&e->fn->con[ref.val], e);
			break;
		default:
			die("unreachable");
		}
		break;
	case 'L':
		sz = SLong;
		goto Opnd;
	case 'W':
		sz = SWord;
		goto Opnd;
	case 'H':
		sz = SShort;
		goto Opnd;
	case 'B':
		sz = SByte;
		goto Opnd;
	case 'M':
		c = *s++;
		ref = getarg(c, i);
		switch (rtype(ref)) {
		case RMem:
			goto MemOpnd;
		case RSlot:
			fprintf(e->f, "%d(%%%s)",
				amd64_slot(ref, e),
				regtoa(isfield(ref) ? T.hreg : e->fp, SLong)
			);
			break;
		case RCon:
			off = e->fn->con[ref.val];
			emitcon(&off, e);
			if (off.type == CAddr)
			if (off.sym.type != SThr)
				fprintf(e->f, "(%%rip)");
			break;
		case RTmp:
			assert(isreg(ref));
			fprintf(e->f, "(%%%s)", regtoa(ref.val, SLong));
			break;
		default:
			die("unreachable");
		}
		break;
	default:
		die("invalid format specifier %%%c", c);
	}
	goto Next;
}

/* a line without operands of the function */
#define emits(s, e) emitf(s, &(Ins){.op = Onop}, e)
static THREAD int id0; /* number of the function's first label */
static THREAD int jt0; /* ditto, jump table */

static Ref
tmpcon(int64_t v, E *e)
{
	e->fn->con[e->tmpcon.val] = (Con){.type = CBits, .bits.i = v};
	return e->tmpcon;
}

static Ref
tmpmem(Ref base, int64_t off, E *e)
{
	e->fn->mem[e->tmpmem.val] = (Mem){
		.offset = {.type = CBits, .bits.i = off},
		.base = base,
	};
	return e->tmpmem;
}

/* store a constant that no single instruction can */
static void
emitstore64(int64_t v, Ref to, E *e)
{
	Ins i;
	int n;

	for (n=0; n<2; n++) {
		i = (Ins){.op = Ostorew, .cls = Kw, .arg = {
			tmpcon((int32_t)(v >> 32*n), e),
			tmpmem(to, 4*n, e)
		}};
		emitf("movl %W0, %M1", &i, e);
	}
}

/* r <- r op the cell of a symbol in the GOT */
static void
emitgot(char *op, int opc, char *sfx, int kind, Sym s, Ref r, E *e)
{
	char *l;

	if (objmode) {
		amd64_encrip(0, 1, 0, opc, r.val, kind, objref(s));
		return;
	}
	l = str(s.id);
	fprintf(e->f, "\t%s %s%s%s(%%rip), %%%s\n",
		op, l[0] == '"' ? "" : T.assym, l, sfx,
		regtoa(r.val, SLong));
}

static const bits negmask[NCls] = {
	[Ks] = 0x80000000,
	[Kd] = 0x8000000000000000,
};

MAKESURE(omap_fits, sizeof omap / sizeof omap[0] < 255);

/* the row of omap for an operation and a class, by a table that the
 * first thread to emit makes */
static int
findomap(int op, int k)
{
	static uchar row[NOp][NCls]; /* 1 + the row */
	static qbe_atomic_int state;
	int o, c;

	if (qbe_load_acquire(&state) != 2) {
		if (qbe_cas_int(&state, 0, 1)) {
			for (o=0; omap[o].op != NOp; o++)
				for (c=0; c<NCls; c++)
					if (omap[o].cls == c
					|| (omap[o].cls == Ki && KBASE(c) == 0)
					|| omap[o].cls == Ka)
					if (!row[omap[o].op][c])
						row[omap[o].op][c] = o+1;
			qbe_store_release(&state, 2);
		} else
			while (qbe_load_acquire(&state) != 2)
				;
	}
	o = row[op][k];
	if (!o)
		die("no match for %s(%c)", optab[op].name, "wlsdv"[k]);
	return o-1;
}

static void
emitprobeloop(E *e)
{
	static THREAD uint probeid;
	uint id;

	if (objmode) {
		amd64_encprobeloop();
		return;
	}
	id = ++probeid;
	fprintf(e->f,
		"%sprobe%u:\n"
		"\tsubq $4096, %%r11\n"
		"\tcmpq %%r10, %%r11\n"
		"\tjbe %sprobed%u\n"
		"\ttestb %%r11b, (%%r11)\n"
		"\tjmp %sprobe%u\n"
		"%sprobed%u:\n"
		"\ttestb %%r10b, (%%r10)\n",
		T.asloc, id, T.asloc, id, T.asloc, id, T.asloc, id);
}

static void
emitprobe(uint64_t n, E *e)
{
	if (objmode) {
		amd64_encprobe(n);
		return;
	}
	fprintf(e->f,
		"\tleaq -%"PRIu64"(%%rsp), %%r10\n"
		"\tmovq %%rsp, %%r11\n",
		n);
	emitprobeloop(e);
}

static void
emitins(Ins i, E *e)
{
	Ref r;
	int64_t val;
	int o, t0, n;
	Ins ineg;
	Con *con;
	char *sym;

	if (i.op == Olea) {
	i.op = Oadd;
	if ( rtype(i.arg[0]) == RTmp && isreg(i.to)
	&& !req(i.to, i.arg[0]) && !req(i.to, i.arg[1])) {
		if (rtype(i.arg[1]) == RTmp && i.arg[0].val == RSP)
			goto Nolea;
		if (rtype(i.arg[1]) == RTmp) {
			emitf("lea%k (%L0, %L1), %=", &i, e);
			return;
		}
		if (rtype(i.arg[1]) == RCon && e->fn->con[i.arg[1].val].type == CBits) {
			i.arg[0] = tmpmem(i.arg[0],
				(int)e->fn->con[i.arg[1].val].bits.i, e);
			emitf("lea%k %M0, %=", &i, e);
			return;
		}
	}
	}
Nolea:
	if (i.op == Oxcmp && KBASE(i.cls) == 0 && rtype(i.arg[1]) == RTmp
	&& rtype(i.arg[0]) == RCon
	&& e->fn->con[i.arg[0].val].type == CBits
	&& (i.cls == Kl ? e->fn->con[i.arg[0].val].bits.i
		: (int32_t)e->fn->con[i.arg[0].val].bits.i) == 0) {
		emitf("test%k %1, %1", &i, e);
		return;
	}
	switch (i.op) {
	default:
		if (isxsel(i.op))
			goto case_Oxsel;
		if (amd64_vec[i.op].form) {
			amd64_emitvec(i, e->fn, e->f);
			break;
		}
	Table:
		/* most instructions are just pulled out of
		 * the table omap[], some special cases are
		 * detailed below */
		o = findomap(i.op, i.cls);
		emitt(omap[o].fmt, omaptpl[o], &i, e);
		break;
	case Onop:
		/* just do nothing for nops, they are inserted
		 * by some passes */
		break;
	case Omul:
		/* here, we try to use the 3-addresss form
		 * of multiplication when possible */
		if (rtype(i.arg[1]) == RCon) {
			r = i.arg[0];
			i.arg[0] = i.arg[1];
			i.arg[1] = r;
		}
		if (KBASE(i.cls) == 0 /* only available for ints */
		&& rtype(i.arg[0]) == RCon
		&& rtype(i.arg[1]) == RTmp) {
			emitf("imul%k %0, %1, %=", &i, e);
			break;
		}
		goto Table;
	case Osub:
		/* we have to use the negation trick to handle
		 * some 3-address subtractions */
		if (req(i.to, i.arg[1]) && !req(i.arg[0], i.to)) {
			ineg = (Ins){.op = Oneg, .cls = i.cls, .to = i.to, .arg = {i.to}};
			emitins(ineg, e);
			if (KBASE(i.cls) == 0 && rtype(i.arg[0]) == RCon
			&& e->fn->con[i.arg[0].val].type == CBits
			&& e->fn->con[i.arg[0].val].bits.i == 0)
				break;
			emitf("add%k %0, %=", &i, e);
			break;
		}
		goto Table;
	case Oneg:
		if (!req(i.to, i.arg[0]))
			emitf("mov%k %0, %=", &i, e);
		if (KBASE(i.cls) == 0)
			emitf("neg%k %=", &i, e);
		else {
			n = stashbits(negmask[i.cls], 16);
			if (objmode)
				amd64_encrip(i.cls == Kd ? 0x66 : 0, 0, 1, 0x57,
					i.to.val, QBE_PC32, objconst(n));
			else
				fprintf(e->f,
					"\txorp%c %sfp%d(%%rip), %%%s\n",
					"xxsd"[i.cls], T.asloc, n,
					regtoa(i.to.val, SLong)
				);
		}
		break;
	case Obswap:
		if (!req(i.to, i.arg[0]))
			emitf("mov%k %0, %=", &i, e);
		emitf("bswap%k %=", &i, e);
		break;
	case Odiv:
		/* use xmm15 to adjust the instruction when the
		 * conversion to 2-address in emitf() would fail */
		if (req(i.to, i.arg[1])) {
			i.arg[1] = TMP(XMM0+15);
			emitf("mov%k %=, %1", &i, e);
			emitf("mov%k %0, %=", &i, e);
			i.arg[0] = i.to;
		}
		goto Table;
	case Ocopy:
		/* copies are used for many things; see my note
		 * to understand how to load big constants:
		 * https://c9x.me/notes/2015-09-19.html */
		must(rtype(i.to) != RMem);
		if (req(i.to, R) || req(i.arg[0], R))
			break;
		if (req(i.to, i.arg[0]))
			break;
		t0 = rtype(i.arg[0]);
		if (t0 == RCon
		&& e->fn->con[i.arg[0].val].type == CVec) {
			con = &e->fn->con[i.arg[0].val];
			amd64_emitvcon(con, isreg(i.to) ? i.to.val : XMM0+15, e->f);
			if (!isreg(i.to)) {
				i.arg[0] = TMP(XMM0+15);
				emitf("mov%k %0, %=", &i, e);
			}
			break;
		}
		if (KBASE(i.cls) == 1 && t0 == RCon) {
			/* fixarg() left a zero */
			if (isreg(i.to))
				emitf("xorps %D=, %D=", &i, e);
			else {
				i.cls = KWIDE(i.cls) ? Kl : Kw;
				i.arg[0] = tmpcon(0, e);
				emitf("mov%k %0, %=", &i, e);
			}
			break;
		}
		if (i.cls == Kl
		&& t0 == RCon
		&& e->fn->con[i.arg[0].val].type == CBits) {
			val = e->fn->con[i.arg[0].val].bits.i;
			if (isreg(i.to))
			if (val >= 0 && val <= UINT32_MAX) {
				emitf("movl %W0, %W=", &i, e);
				break;
			}
			if (rtype(i.to) == RSlot)
			if (val < INT32_MIN || val > INT32_MAX) {
				emitstore64(val, i.to, e);
				break;
			}
		}
		if (isreg(i.to)
		&& t0 == RCon
		&& e->fn->con[i.arg[0].val].type == CAddr) {
			con = &e->fn->con[i.arg[0].val];
			if (con->sym.type == SJtbl) {
				if (objmode)
					amd64_encjtbl(i.to.val, con->sym.id);
				else
					fprintf(e->f, "\tleaq %sjt%d(%%rip), %%%s\n",
						T.asloc, jt0+con->sym.id,
						regtoa(i.to.val, SLong));
				break;
			}
			emitf("lea%k %M0, %=", &i, e);
			break;
		}
		if (rtype(i.to) == RSlot
		&& (t0 == RSlot || t0 == RMem)) {
			if (i.cls != Kv)
				i.cls = KWIDE(i.cls) ? Kd : Ks;
			i.arg[1] = TMP(XMM0+15);
			emitf("mov%k %0, %1", &i, e);
			emitf("mov%k %1, %=", &i, e);
			break;
		}
		if (KBASE(i.cls) == 1 && isreg(i.to) && isreg(i.arg[0])) {
			emitf("movaps %D0, %D=", &i, e);
			break;
		}
		/* conveniently, the assembler knows if it
		 * should use movabsq when reading movq */
		emitf("mov%k %0, %=", &i, e);
		break;
	case Oaddr:
		if (rtype(i.arg[0]) != RCon)
			goto Table;
		con = &e->fn->con[i.arg[0].val];
		must(isreg(i.to) && con->type == CAddr);
		sym = objmode ? 0 : str(con->sym.id);
		if (T.apple && (con->sym.type & SThr)) {
			fprintf(e->f,
				"\tmovq %s%s@tlvp(%%rip), %%%s\n",
				sym[0] == '"' ? "" : T.assym, sym,
				regtoa(i.to.val, SLong));
			break;
		}
		if (T.windows && con->sym.type != SGlo)
			die("extern/thread unsupported on amd64_win");
		switch (con->sym.type) {
		case SThr:
			/* derive the symbol address from the TCB
			 * address at offset 0 of %fs */
			emitf("movq %%fs:0, %L=", &i, e);
			if (objmode) {
				i.arg[0] = tmpmem(i.to, 0, e);
				e->fn->mem[i.arg[0].val].offset = *con;
				emitf("leaq %M0, %L=", &i, e);
				break;
			}
			fprintf(e->f, "\tleaq %s%s@tpoff",
				sym[0] == '"' ? "" : T.assym, sym);
			if (con->bits.i)
				fprintf(e->f, "%+"PRId64,
					con->bits.i);
			fprintf(e->f, "(%%%s), %%%s\n",
				regtoa(i.to.val, SLong),
				regtoa(i.to.val, SLong));
			break;
		case SExtThr:
			/* initial-exec TLS: load offset from
			 * GOT, add to thread-base register */
			must(!con->bits.i);
			emitf("movq %%fs:0, %L=", &i, e);
			emitgot("addq", 0x03, "@gottpoff", QBE_GOTTPOFF,
				con->sym, i.to, e);
			break;
		case SExt:
			/* load address from the GOT */
			must(!con->bits.i);
			emitgot("movq", 0x8b, "@gotpcrel", QBE_GOTPCREL,
				con->sym, i.to, e);
			break;
		default:
			goto Table;
		}
		break;
	case Ocall:
		/* calls simply have a weird syntax in AT&T
		 * assembly... */
		switch (rtype(i.arg[0])) {
		case RCon:
			con = &e->fn->con[i.arg[0].val];
			if (objmode) {
				amd64_encsym(0xe8, con);
				break;
			}
			fprintf(e->f, "\tcallq ");
			emitcon(con, e);
			if (con->type == CAddr
			&& (con->sym.type & SExt)
			&& !T.apple)
				fprintf(e->f, "@plt");
			fprintf(e->f, "\n");
			break;
		case RTmp:
			emitf("callq *%L0", &i, e);
			break;
		default:
			die("invalid call argument");
		}
		break;
	case Osalloc:
		/* there is no good reason why this is here
		 * maybe we should split Osalloc in 2 different
		 * instructions depending on the result
		 */
		must(e->fp == RBP);
		if (T.windows) {
			Ins p;
			if (rtype(i.arg[0]) == RCon
			&& e->fn->con[i.arg[0].val].type == CBits) {
				val = e->fn->con[i.arg[0].val].bits.i;
				if (val >= 4096) {
					p = (Ins){.cls = Kl, .arg = {TMP(R10)}};
					emitf("pushq %L0", &p, e);
					p = (Ins){.cls = Kl, .arg = {TMP(R11)}};
					emitf("pushq %L0", &p, e);
					emitprobe((uint64_t)val - 16, e);
					p = (Ins){.cls = Kl, .arg = {TMP(R11)}};
					emitf("popq %L0", &p, e);
					p = (Ins){.cls = Kl, .arg = {TMP(R10)}};
					emitf("popq %L0", &p, e);
				}
			} else {
				p = (Ins){.cls = Kl, .arg = {TMP(R10)}};
				emitf("pushq %L0", &p, e);
				p = (Ins){.cls = Kl, .arg = {TMP(R11)}};
				emitf("pushq %L0", &p, e);
				p = (Ins){.cls = Kl, .to = TMP(R10), .arg = {i.arg[0]}};
				emitf("movq %L0, %L=", &p, e);
				p = (Ins){.cls = Kl, .to = TMP(R11),
					.arg = {tmpmem(TMP(RSP), 16, e)}};
				emitf("leaq %M0, %L=", &p, e);
				p = (Ins){.cls = Kl, .to = TMP(R11),
					.arg = {TMP(R11), TMP(R10)}};
				emitf("subq %L1, %L=", &p, e);
				p = (Ins){.cls = Kl, .to = TMP(R10), .arg = {TMP(R11)}};
				emitf("movq %L0, %L=", &p, e);
				p = (Ins){.cls = Kl, .to = TMP(R11), .arg = {TMP(RSP)}};
				emitf("movq %L0, %L=", &p, e);
				emitprobeloop(e);
				p = (Ins){.cls = Kl, .arg = {TMP(R11)}};
				emitf("popq %L0", &p, e);
				p = (Ins){.cls = Kl, .arg = {TMP(R10)}};
				emitf("popq %L0", &p, e);
			}
		}
		emitf("subq %L0, %%rsp", &i, e);
		if (!req(i.to, R))
			emitcopy(i.to, TMP(RSP), Kl, e);
		break;
	case Oswap:
		if (KBASE(i.cls) == 0)
			goto Table;
		/* for floats, there is no swap instruction
		 * so we use xmm15 as a temporary
		 */
		emitcopy(TMP(XMM0+15), i.arg[0], i.cls, e);
		emitcopy(i.arg[0], i.arg[1], i.cls, e);
		emitcopy(i.arg[1], TMP(XMM0+15), i.cls, e);
		break;
	case Odbgloc:
		if (objmode)
			codeloc(i.arg[0].val);
		else
			emitdbgloc(i.arg[0].val, i.arg[1].val, e->f);
		break;
	case_Oxsel:
		if (req(i.to, i.arg[1]))
			emitt(cmov[i.op-Oxsel][0], cmovtpl[i.op-Oxsel][0], &i, e);
		else {
			if (!req(i.to, i.arg[0]))
				emitf("mov %0, %=", &i, e);
			emitt(cmov[i.op-Oxsel][1], cmovtpl[i.op-Oxsel][1], &i, e);
		}
		break;
	}
}

/* conditions by number, the negation is ^1 */
static const char *const ccname[16] = {
	[2] = "b", [3] = "ae", [4] = "z", [5] = "nz",
	[6] = "be", [7] = "a", [10] = "p", [11] = "np",
	[12] = "l", [13] = "ge", [14] = "le", [15] = "g",
};

static const schar ccno[NCmp] = {
	[Ciult] = 2, [Ciuge] = 3, [Cieq] = 4, [Cine] = 5,
	[Ciule] = 6, [Ciugt] = 7, [Cislt] = 12, [Cisge] = 13,
	[Cisle] = 14, [Cisgt] = 15,
	[NCmpI+Cfge] = 3, [NCmpI+Cfgt] = 7,
	[NCmpI+Cfuo] = 10, [NCmpI+Cfo] = 11,
};


static void
emitlbl(Blk *b, E *e)
{
	if (objmode)
		codelbl(b->id);
	else
		fprintf(e->f, "%sbb%d:\n", T.asloc, id0+b->id);
}

static void
emitalign(Blk *b, E *e)
{
	if (objmode)
		codealign(b->id);
	else
		fprintf(e->f, ".p2align 4\n");
}

/* jump on condition cc, or always if it is -1 */
static void
emitjmp(int cc, Blk *b, E *e)
{
	if (objmode) {
		if (cc < 0)
			codejmp(b->id);
		else
			codejcc(cc, b->id);
	} else
		fprintf(e->f, "\tj%s %sbb%d\n",
			cc < 0 ? "mp" : ccname[cc], T.asloc, id0+b->id);
}

static void
emitstart(Fn *fn, E *e)
{
	if (objmode)
		objfnstart(fn);
	else
		emitfnlnk(fn->name, &fn->lnk, e->f);
	e->tmpcon = CON(fn->ncon);
	vgrow(&fn->con, ++fn->ncon);
	e->tmpmem = MEM(fn->nmem);
	vgrow(&fn->mem, ++fn->nmem);
}

static void
emitframe(E *e)
{
	Ins i;
	uint64_t probe;

	if (e->fsz) {
		if (T.windows) {
			probe = e->fsz + (!(e->fn->nofp && !e->fn->leaf)
				? 8 * (uint64_t)e->nclob : 0);
			if (probe >= 4096)
				emitprobe(probe, e);
		}
		i = (Ins){.cls = Kl, .arg = {tmpcon(e->fsz, e)}};
		emitf("subq %L0, %%rsp", &i, e);
	}
}

static void
emitunframe(E *e)
{
	Ins i;

	i = (Ins){.cls = Kl, .arg = {tmpcon(e->fsz, e)}};
	emitf("addq %L0, %%rsp", &i, e);
}

/* save register r at off from %base */
static void
emitsave(int r, int base, int off, E *e)
{
	Ins i;

	i = (Ins){.cls = Kl, .arg = {TMP(r), tmpmem(TMP(base), off, e)}};
	if (r >= XMM0)
		emitf("movaps %D0, %M1", &i, e);
	else
		emitf("movq %L0, %M1", &i, e);
}

static void
emitjtbls(Fn *fn, E *e)
{
	Blk *b;
	char *seen;
	uint n;

	seen = alloc(fn->njt);
	for (b=fn->start; b; b=b->link) {
		if (b->jmp.type != Jjtbl || seen[b->jt])
			continue;
		seen[b->jt] = 1;
		fprintf(e->f, ".p2align 2\n%sjt%d:\n", T.asloc, jt0+b->jt);
		for (n=0; n<b->njtbl; n++)
			fprintf(e->f, "\t.long %sbb%d-%sjt%d\n",
				T.asloc, id0+b->jtbl[n]->id,
				T.asloc, jt0+b->jt);
	}
}

static void
emitpushes(int *rclob, int nclr, E *e)
{
	Ins i;
	int *r;

	for (r=rclob; r<&rclob[nclr]; r++)
		if (e->fn->reg & BIT(*r)) {
			i = (Ins){.cls = Kl, .arg = {TMP(*r)}};
			emitf("pushq %L0", &i, e);
		}
}

/* e->nclob is the number of registers in it */
static void
emitprologue(E *e, int *rclob, int nclr)
{
	if (e->fp == RBP)
		emits("pushq %%rbp\n\tmovq %%rsp, %%rbp", e);
	if (e->fn->nofp && !e->fn->leaf) {
		/* slots are at the end, as they may need to be aligned */
		emitpushes(rclob, nclr, e);
		emitframe(e);
	} else {
		emitframe(e);
		emitpushes(rclob, nclr, e);
	}
	if (objmode && (e->fp == RBP || e->fsz + e->nclob))
		codeframed(1);
}

/* the frame of a block that calls and ends in a trap: it saves nothing */
static void
emittrapframe(E *e)
{
	Ins i;

	if (e->fn->nofp) {
		i = (Ins){.cls = Kl, .arg = {
			tmpcon(e->fsz + 8*e->nclob, e)}};
		emitf("subq %L0, %%rsp", &i, e);
	} else
		emits("pushq %%rbp\n\tmovq %%rsp, %%rbp", e);
	if (objmode)
		codeframed(1);
}

static void
countclob(E *e, int *rclob, int nclr)
{
	int *r;

	for (r=rclob; r<&rclob[nclr]; r++)
		e->nclob += (e->fn->reg & BIT(*r)) != 0;
}

/* undoes the prologue; the return address is on top of the stack then */
static void
emitepilogue(E *e, int *rclob, int nclr)
{
	Fn *fn;
	Ins i;
	int *r;

	fn = e->fn;
	if (fn->dynalloc) {
		i = (Ins){.cls = Kl, .arg = {
			tmpcon(e->fsz + e->nclob * 8, e)}};
		emitf("movq %%rbp, %%rsp\n\tsubq %L0, %%rsp", &i, e);
	}
	if (e->fsz && fn->nofp && !fn->leaf)
		emitunframe(e);
	for (r=&rclob[nclr]; r>rclob;)
		if (fn->reg & BIT(*--r)) {
			i = (Ins){.cls = Kl, .arg = {TMP(*r)}};
			emitf("popq %L0", &i, e);
		}
	if (e->fsz && !(fn->nofp && !fn->leaf))
		emitunframe(e);
	if (e->fp == RBP)
		/* leave is slower */
		emits("popq %%rbp", e);
}

/* the jump of a Jtail, for its call i; %r11 holds no argument, and the
 * epilogue may restore the register that the callee's address is in */
static void
emittail(Ins *i, int framed, E *e, int *rclob, int nclr)
{
	Ins to;
	Con *con;

	if (rtype(i->arg[0]) == RCon) {
		if (framed)
			emitepilogue(e, rclob, nclr);
		con = &e->fn->con[i->arg[0].val];
		if (objmode) {
			amd64_encsym(0xe9, con);
			return;
		}
		fprintf(e->f, "\tjmp ");
		emitcon(con, e);
		fprintf(e->f, "\n");
		return;
	}
	if (framed) {
		to = (Ins){.op = Ocopy, .cls = Kl, .to = TMP(R11),
			.arg = {i->arg[0]}};
		if (i->arg[0].val != R11)
			emitf("movq %L0, %L=", &to, e);
		emitepilogue(e, rclob, nclr);
		to.arg[0] = TMP(R11);
	} else
		to = *i;
	emitf("jmpq *%L0", &to, e);
}

/* whether the flags that i sets say if its result in r, of class k, is 0 */
static int
saysz(Ins *i, Ref r, int k, Fn *fn)
{
	Con *c;

	if (!req(i->to, r) || KBASE(i->cls) != 0 || (KWIDE(i->cls) && !KWIDE(k)))
		return 0;
	switch (i->op) {
	case Oadd: case Osub: case Oneg: case Oand: case Oor: case Oxor:
		return 1;
	case Oshl: case Oshr: case Osar:
		/* a shift by 0 leaves the flags as they were */
		if (rtype(i->arg[1]) != RCon)
			return 0;
		c = &fn->con[i->arg[1].val];
		return c->type == CBits
			&& (c->bits.i & (KWIDE(i->cls) ? 63 : 31)) != 0;
	}
	return 0;
}

/* A test of a register against 0 goes where the instruction that set the
 * register has said so, and only that is asked of it.  As isel's flagi(), but it
 * also sees what folds and copies since then have left: a shift whose result has
 * more uses, a long, a select.  O(instructions): what is between the two is
 * passed once more */
static void
droptests(Blk *b, Fn *fn)
{
	Ins *i, *j, *end;
	Ref r;
	int c;

	end = &b->ins[b->nins];
	for (i=b->ins; i<end; i++) {
		if (KBASE(i->cls) != 0)
			continue;
		if (i->op == Oxtest && req(i->arg[0], i->arg[1]))
			r = i->arg[0];
		else if (i->op == Oxcmp && rtype(i->arg[0]) == RCon
		&& fn->con[i->arg[0].val].type == CBits
		&& (KWIDE(i->cls) ? fn->con[i->arg[0].val].bits.i
			: (int32_t)fn->con[i->arg[0].val].bits.i) == 0)
			r = i->arg[1];
		else
			continue;
		if (!isreg(r))
			continue;
		for (j=i; j-->b->ins;)
			if (!amd64_op[j->op].lflag || req(j->to, r))
				break;
		if (j < b->ins || !saysz(j, r, i->cls, fn))
			continue;
		for (j=i+1; j<end; j++) {
			if (INRANGE(j->op, Oflag, Oflag1))
				c = j->op - Oflag;
			else if (isxsel(j->op))
				c = j->op - Oxsel;
			else if (amd64_op[j->op].lflag)
				continue;
			else
				break;
			if (c != Cieq && c != Cine)
				break;
		}
		if (j < end && (INRANGE(j->op, Oflag, Oflag1) || isxsel(j->op)))
			continue;
		if (j == end && INRANGE(b->jmp.type, Jjf, Jjf1)
		&& b->jmp.type != Jjf+Cieq && b->jmp.type != Jjf+Cine)
			continue;
		*i = (Ins){.op = Onop};
	}
}

static void
emitblks(E *e, int *rclob, int nclr)
{
	Blk *b, *s, *next;
	Ins *i, *tail, itmp;
	Fn *fn;
	int c, n, lbl, live, framed, apart;
	uint p;

	fn = e->fn;
	framed = !fn->late && (e->fp == RBP || e->fsz + e->nclob);
	apart = 0;

	for (lbl=0, b=fn->start; b; b=b->link) {
		if (b->cold && !apart && b != fn->start && fn->apart) {
			if (objmode)
				codecold(framed);
			else
				emits(".section .text.unlikely,\"ax\",@progbits", e);
			apart = 1;
		}
		if (objmode)
			codeloop(b->loop > 1 && !apart);
		/* where the code goes on without a jump */
		next = b->link;
		if (next && next->cold && !b->cold && fn->apart)
			next = 0;
		if (lbl || b->npred > 1) {
			/* a loop, and not where code that seldom runs
			 * comes back to */
			for (p=0; p<b->npred; p++)
				if (b->pred[p]->id >= b->id && !apart
				&& (b->weight < 0
				 || 4 * b->pred[p]->weight >= b->weight))
					break;
			if (p != b->npred)
				emitalign(b, e);
			emitlbl(b, e);
		}
		if (fn->late) {
			if (objmode && (b->frame == FrMake || b->frame == FrTrap
			|| framed != (b->frame == FrOwn)))
				codeframed(b->frame == FrOwn);
			framed = b->frame != FrNone;
			if (b->frame == FrMake)
				emitprologue(e, rclob, nclr);
			else if (b->frame == FrTrap)
				emittrapframe(e);
		}
		droptests(b, fn);
		/* an add can be a lea, and a 0 an xor, if the flags
		 * are not used */
		live = b->jmp.type >= Jjf && b->jmp.type <= Jjf1;
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			i--;
			if (i->op == Oadd && KBASE(i->cls) == 0 && !live)
				i->op = Olea;
			if (i->op == Ocopy && KBASE(i->cls) == 0 && !live)
			if (isreg(i->to) && rtype(i->arg[0]) == RCon
			&& fn->con[i->arg[0].val].type == CBits
			&& fn->con[i->arg[0].val].bits.i == 0)
				*i = (Ins){.op = Oxor, .cls = Kw,
					.to = i->to, .arg = {i->to, i->to}};
			if (INRANGE(i->op, Oflag, Oflag1) || isxsel(i->op))
				live = 1;
			else if (amd64_op[i->op].zflag || i->op == Ocall)
				live = 0;
		}
		tail = b->jmp.type == Jtail ? lastcall(b) : 0;
		for (i=b->ins; i!=&b->ins[b->nins] && i!=tail; i++)
			emitins(*i, e);
		lbl = 1;
		switch (b->jmp.type) {
		case Jhlt:
			emits("ud2", e);
			break;
		case Jret0:
			if (fn->late && b->frame == FrNone) {
				emits("ret", e);
				break;
			}
			emitepilogue(e, rclob, nclr);
			emits("ret", e);
			break;
		case Jtail:
			emittail(tail, !(fn->late && b->frame == FrNone),
				e, rclob, nclr);
			break;
		case Jjmp:
		Jump:
			if (b->s1 != next)
				emitjmp(-1, b->s1, e);
			else
				lbl = 0;
			break;
		case Jjtbl:
			itmp = (Ins){.op = Onop, .arg = {b->jmp.arg}};
			emitf("jmpq *%L0", &itmp, e);
			break;
		default:
			c = b->jmp.type - Jjf;
			if (0 <= c && c < NCmp) {
				if ((next && next == b->s2)
				|| (next != b->s1 && prefer_cond(b, b->s1, b->s2))) {
					s = b->s1;
					b->s1 = b->s2;
					b->s2 = s;
					n = 0;
				} else
					n = 1;
				if (!ccno[c])
					die("unhandled jump %d", b->jmp.type);
				emitjmp(ccno[c] ^ n, b->s2, e);
				goto Jump;
			}
			die("unhandled jump %d", b->jmp.type);
		}
	}
	if (objmode)
		objfnend(fn);
	else {
		if (apart)
			emits(".text", e);
		emitjtbls(fn, e);
		id0 += fn->nblk;
		jt0 += fn->njt;
	}
}

static void
sysv_framesz(E *e)
{
	uint64_t i, o, f;

	/* specific to NAlign == 3 */
	o = 0;
	if (!e->fn->leaf) {
		for (i=0, o=0; i<NCLR_SYSV; i++)
			o ^= e->fn->reg >> amd64_sysv_rclob[i];
		o = (o ^ e->fn->nofp) & 1;
	}
	f = e->fn->slot;
	f = (f + 3) & -4;
	if (e->fn->nofp)
		f += e->fn->outargs / 4;
	if (f > 0
	&& e->fn->leaf
	&& e->fp == RSP
	&& e->fn->salign == 4)
		f += 2;
	e->fsz = 4*f + 8*o + 176*e->fn->vararg;
}

void
amd64_sysv_emitfn(Fn *fn, FILE *f)
{
	int *r, o, n;
	E *e;

	e = &(E){.f = f, .fn = fn};
	emitstart(fn, e);
	e->fp = fn->nofp || (fn->leaf && !fn->vararg && !fn->dynalloc)
		? RSP : RBP;
	sysv_framesz(e);
	countclob(e, amd64_sysv_rclob, NCLR_SYSV);
	if (objmode)
		codeframe(e->fp == RSP ? e->fsz + 8*e->nclob : QBE_RBPFRAME);
	if (!fn->late)
		emitprologue(e, amd64_sysv_rclob, NCLR_SYSV);
	if (fn->vararg) {
		o = -176;
		for (r=amd64_sysv_rsave; r<&amd64_sysv_rsave[6]; r++, o+=8)
			emitsave(*r, RBP, o, e);
		for (n=0; n<8; ++n, o+=16)
			emitsave(XMM0+n, RBP, o, e);
	}
	emitblks(e, amd64_sysv_rclob, NCLR_SYSV);
	if (!objmode && !T.apple)
		elf_emitfnfin(fn->name, f);
}

static void
winabi_framesz(E *e)
{
	uint64_t i, o, f;

	/* specific to NAlign == 3 */
	o = 0;
	if (!e->fn->leaf) {
		for (i=0, o=0; i<NCLR_WIN; i++)
			o ^= e->fn->reg >> amd64_winabi_rclob[i];
		o = (o ^ e->fn->nofp) & 1;
	}
	f = e->fn->slot;
	f = (f + 3) & -4;
	if (e->fn->nofp)
		f += e->fn->outargs / 4;
	if (f > 0
	&& e->fn->leaf
	&& e->fp == RSP
	&& e->fn->salign == 4)
		f += 2;
	e->fsz = 4*f + 8*o;
}

void
amd64_winabi_emitfn(Fn *fn, FILE *f)
{
	static const int par[] = {RCX, RDX, R8, R9};
	E *e;
	int n;

	e = &(E){.f = f, .fn = fn};
	emitstart(fn, e);
	if (fn->vararg)
		for (n=0; n<4; n++)
			emitsave(par[n], RSP, 8+8*n, e);
	e->fp = fn->nofp || (fn->leaf && !fn->vararg && !fn->dynalloc)
		? RSP : RBP;
	winabi_framesz(e);
	countclob(e, amd64_winabi_rclob, NCLR_WIN);
	if (objmode)
		codeframe(e->fp == RSP ? e->fsz + 8*e->nclob : QBE_RBPFRAME);
	emitprologue(e, amd64_winabi_rclob, NCLR_WIN);
	emitblks(e, amd64_winabi_rclob, NCLR_WIN);
}
