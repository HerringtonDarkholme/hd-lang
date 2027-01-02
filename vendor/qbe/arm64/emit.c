#include "all.h"
#include <stdarg.h>

typedef struct E E;

struct E {
	FILE *f;
	Fn *fn;
	uint64_t frame;
	uint padding;
	int frameless;
};

#define CMP(X) \
	X(Cieq,       "eq", "ne") \
	X(Cine,       "ne", "eq") \
	X(Cisge,      "ge", "lt") \
	X(Cisgt,      "gt", "le") \
	X(Cisle,      "le", "gt") \
	X(Cislt,      "lt", "ge") \
	X(Ciuge,      "cs", "cc") \
	X(Ciugt,      "hi", "ls") \
	X(Ciule,      "ls", "hi") \
	X(Ciult,      "cc", "cs") \
	X(NCmpI+Cfeq, "eq", "ne") \
	X(NCmpI+Cfge, "ge", "lt") \
	X(NCmpI+Cfgt, "gt", "le") \
	X(NCmpI+Cfle, "ls", "hi") \
	X(NCmpI+Cflt, "mi", "pl") \
	X(NCmpI+Cfne, "ne", "eq") \
	X(NCmpI+Cfo,  "vc", "vs") \
	X(NCmpI+Cfuo, "vs", "vc")

enum {
	Ki = -1, /* matches Kw and Kl */
	Ka = -2, /* matches all classes */
	Kf = -3, /* matches Ks and Kd */
};

static struct {
	short op;
	short cls;
	char *fmt;
} omap[] = {
	{ Oadd,    Ki, "add %=, %0, %1" },
	{ Oadd,    Ka, "fadd %=, %0, %1" },
	{ Osub,    Ki, "sub %=, %0, %1" },
	{ Osub,    Ka, "fsub %=, %0, %1" },
	{ Oneg,    Ki, "neg %=, %0" },
	{ Oneg,    Ka, "fneg %=, %0" },
	{ Osqrt,   Ka, "fsqrt %=, %0" },
	{ Ofloor,  Ka, "frintm %=, %0" },
	{ Oceil,   Ka, "frintp %=, %0" },
	{ Oftrunc,  Ka, "frintz %=, %0" },
	{ Oand,    Ki, "and %=, %0, %1" },
	{ Oor,     Ki, "orr %=, %0, %1" },
	{ Oxor,    Ki, "eor %=, %0, %1" },
	{ Oxandn,  Ki, "bic %=, %1, %0" },
	{ Osar,    Ki, "asr %=, %0, %1" },
	{ Oshr,    Ki, "lsr %=, %0, %1" },
	{ Oshl,    Ki, "lsl %=, %0, %1" },
	{ Orotr,    Ki, "ror %=, %0, %1" },
	{ Omul,    Ki, "mul %=, %0, %1" },
	{ Omul,    Ka, "fmul %=, %0, %1" },
	{ Osmulh,  Kl, "smulh %=, %0, %1" },
	{ Oumulh,  Kl, "umulh %=, %0, %1" },
	{ Otzcnt,    Ki, "rbit %=, %0\n\tclz\t%=, %=" },
	{ Olzcnt,    Ki, "clz %=, %0" },
	/* v31 is the emitter's scratch register, never allocated. */
	{ Opopcnt, Kw, "fmov s31, %0\n\tcnt\tv31.8b, v31.8b\n\taddv\tb31, v31.8b\n\tfmov\t%=, s31" },
	{ Opopcnt, Kl, "fmov d31, %0\n\tcnt\tv31.8b, v31.8b\n\taddv\tb31, v31.8b\n\tfmov\t%W=, s31" },
	{ Obswap,  Ki, "rev %=, %0" },
	{ Odiv,    Ki, "sdiv %=, %0, %1" },
	{ Odiv,    Ka, "fdiv %=, %0, %1" },
	{ Oudiv,   Ki, "udiv %=, %0, %1" },
	{ Orem,    Ki, "sdiv %?, %0, %1\n\tmsub\t%=, %?, %1, %0" },
	{ Ourem,   Ki, "udiv %?, %0, %1\n\tmsub\t%=, %?, %1, %0" },
	{ Ocopy,   Ki, "mov %=, %0" },
	{ Ocopy,   Ka, "fmov %=, %0" },
	{ Oswap,   Ki, "mov %?, %0\n\tmov\t%0, %1\n\tmov\t%1, %?" },
	{ Oswap,   Ka, "fmov %?, %0\n\tfmov\t%0, %1\n\tfmov\t%1, %?" },
	{ Ostoreb, Kw, "strb %W0, %M1" },
	{ Ostoreh, Kw, "strh %W0, %M1" },
	{ Ostorevh, Kw, "strh %W0, %M1" },
	{ Ostorew, Kw, "str %W0, %M1" },
	{ Ostorevw, Kw, "str %W0, %M1" },
	{ Ostorel, Kw, "str %L0, %M1" },
	{ Ostores, Kw, "str %S0, %M1" },
	{ Ostored, Kw, "str %D0, %M1" },
	{ Oloadsb, Ki, "ldrsb %=, %M0" },
	{ Oloadub, Ki, "ldrb %W=, %M0" },
	{ Oloadsh, Ki, "ldrsh %=, %M0" },
	{ Oloaduh, Ki, "ldrh %W=, %M0" },
	{ Oloadvuh, Ki, "ldrh %W=, %M0" },
	{ Oloadsw, Kw, "ldr %=, %M0" },
	{ Oloadsw, Kl, "ldrsw %=, %M0" },
	{ Oloaduw, Ki, "ldr %W=, %M0" },
	{ Oloadvuw, Ki, "ldr %W=, %M0" },
	{ Oload,   Ka, "ldr %=, %M0" },
	{ Oextsb,  Ki, "sxtb %=, %W0" },
	{ Oextub,  Ki, "uxtb %W=, %W0" },
	{ Oextsh,  Ki, "sxth %=, %W0" },
	{ Oextuh,  Ki, "uxth %W=, %W0" },
	{ Oextsw,  Ki, "sxtw %L=, %W0" },
	{ Oextuw,  Ki, "mov %W=, %W0" },
	{ Otruncl, Kw, "mov %W=, %W0" },
	{ Oexts,   Kd, "fcvt %=, %S0" },
	{ Otruncd, Ks, "fcvt %=, %D0" },
	{ Ocast,   Kw, "fmov %=, %S0" },
	{ Ocast,   Kl, "fmov %=, %D0" },
	{ Ocast,   Ks, "fmov %=, %W0" },
	{ Ocast,   Kd, "fmov %=, %L0" },
	{ Ostosi,  Ka, "fcvtzs %=, %S0" },
	{ Ostoui,  Ka, "fcvtzu %=, %S0" },
	{ Odtosi,  Ka, "fcvtzs %=, %D0" },
	{ Odtoui,  Ka, "fcvtzu %=, %D0" },
	{ Oswtof,  Ka, "scvtf %=, %W0" },
	{ Ouwtof,  Ka, "ucvtf %=, %W0" },
	{ Osltof,  Ka, "scvtf %=, %L0" },
	{ Oultof,  Ka, "ucvtf %=, %L0" },
	{ Ocall,   Kw, "blr %L0" },

	{ Oacmp,   Ki, "cmp %0, %1" },
	{ Oacmpsx, Kl, "cmp %L0, %W1, sxtw" },
	{ Oacmn,   Ki, "cmn %0, %1" },
	{ Oatst,   Ki, "tst %0, %1" },
	{ Oafcmp,  Ka, "fcmpe %0, %1" },

#define X(c, str, _) \
	{ Oflag+c, Ki, "cset %=, " str },
	CMP(X)
#undef X
#define X(c, str, _) \
	{ Oxsel+c, Ki, "csel %=, %0, %1, " str }, \
	{ Oxsel+c, Kf, "fcsel %=, %0, %1, " str },
	CMP(X)
#undef X
	{ NOp, 0, 0 }
};

enum {
	V31 = 0x1fffffff,  /* local name for V31 */
};

static char *
rname(int r, int k)
{
	static THREAD char buf[4];

	if (r == SP) {
		assert(k == Kl);
		sprintf(buf, "sp");
	}
	else if (R0 <= r && r <= LR)
		switch (k) {
		default: die("invalid class");
		case Kw: sprintf(buf, "w%d", r-R0); break;
		case Kx:
		case Kl: sprintf(buf, "x%d", r-R0); break;
		}
	else if (V0 <= r && r <= V30)
		switch (k) {
		default: die("invalid class");
		case Ks: sprintf(buf, "s%d", r-V0); break;
		case Kx:
		case Kd: sprintf(buf, "d%d", r-V0); break;
		}
	else if (r == V31)
		switch (k) {
		default: die("invalid class");
		case Ks: sprintf(buf, "s31"); break;
		case Kd: sprintf(buf, "d31"); break;
		}
	else
		die("invalid register");
	return buf;
}

static char *
pair_rname(int r, int cls)
{
	if (r < 0)
		return cls == Kl ? "xzr" : "wzr";
	return rname(r, cls);
}

static uint64_t
slot(Ref r, E *e)
{
	int s;

	if (isfield(r))
		return fieldoff(r);
	s = rsval(r);
	if (s == -1)
		return 16 + e->frame;
	if (s < 0) {
		if (e->fn->vararg && T.windows)
			return 16 + e->frame + 64 - (s+2);
		if (e->fn->vararg && !T.apple)
			return 16 + e->frame + 192 - (s+2);
		else
			return 16 + e->frame - (s+2);
	} else
		return 16 + e->padding + 4 * s;
}

static void
emitf(char *s, Ins *i, E *e)
{
	Ref r;
	int k, c;
	Con *pc;
	uint64_t n;
	uint sp;

	fputc('\t', e->f);

	sp = 0;
	for (;;) {
		k = i->cls;
		while ((c = *s++) != '%')
			if (c == ' ' && !sp) {
				fputc('\t', e->f);
				sp = 1;
			} else if (!c) {
				fputc('\n', e->f);
				return;
			} else
				fputc(c, e->f);
	Switch:
		switch ((c = *s++)) {
		default:
			die("invalid escape");
		case 'W':
			k = Kw;
			goto Switch;
		case 'L':
			k = Kl;
			goto Switch;
		case 'S':
			k = Ks;
			goto Switch;
		case 'D':
			k = Kd;
			goto Switch;
		case '?':
			if (KBASE(k) == 0)
				fputs(rname(IP1, k), e->f);
			else
				fputs(rname(V31, k), e->f);
			break;
		case '=':
		case '0':
			r = c == '=' ? i->to : i->arg[0];
			if (c == '0' && rtype(r) == RCon) {
				pc = &e->fn->con[r.val];
				assert(KBASE(k) == 0 && pc->type == CBits && pc->bits.i == 0);
				fputs(k == Kl ? "xzr" : "wzr", e->f);
				break;
			}
			assert(isreg(r) || req(r, TMP(V31)));
			fputs(rname(r.val, k), e->f);
			break;
		case '1':
			r = i->arg[1];
			switch (rtype(r)) {
			default:
				die("invalid second argument");
			case RTmp:
				assert(isreg(r));
				fputs(rname(r.val, k), e->f);
				break;
			case RCon:
				pc = &e->fn->con[r.val];
				n = pc->bits.i;
				assert(pc->type == CBits);
				if (isxsel(i->op)) {
					assert(KBASE(k) == 0 && n == 0);
					fputs(k == Kl ? "xzr" : "wzr", e->f);
				} else if (i->op == Oafcmp) {
					assert(k == Kd ? n == 0 : (uint32_t)n == 0);
					fputs("#0.0", e->f);
				} else if (i->op == Oand || i->op == Oor || i->op == Oxor || i->op == Oatst) {
					if (k == Kw)
						n = (uint32_t)n;
					assert(arm64_logimm(n, k));
					fprintf(e->f, "#0x%"PRIx64, n);
				} else if (n & 0xfff000) {
					assert(!(n & ~0xfff000ull));
					fprintf(e->f, "#%"PRIu64", lsl #12",
						n>>12);
				} else {
					assert(!(n & ~0xfffull));
					fprintf(e->f, "#%"PRIu64, n);
				}
				break;
			}
			break;
		case 'M':
			c = *s++;
			assert(c == '0' || c == '1' || c == '=');
			r = c == '=' ? i->to : i->arg[c - '0'];
			switch (rtype(r)) {
			default:
				die("todo (arm emit): unhandled ref");
			case RTmp:
				assert(isreg(r));
				fprintf(e->f, "[%s]", rname(r.val, Kl));
				break;
			case RSlot:
				fprintf(e->f, "[%s, %"PRIu64"]",
					isfield(r) ? "x28" : "x29", slot(r, e));
				break;
			case RMem: {
				Mem *m = &e->fn->mem[r.val];
				assert(isreg(m->base));
				if (req(m->index, R)) {
					if (m->offset.bits.i == 0)
						fprintf(e->f, "[%s]",
							rname(m->base.val, Kl));
					else
						fprintf(e->f, "[%s, #%"PRIi64"]",
							rname(m->base.val, Kl),
							m->offset.bits.i);
				} else {
					int sxtw = m->scale < 0;
					int uxtw = m->scale >= 16;
					int sc = sxtw ? -m->scale : (uxtw ? m->scale - 16 : m->scale);
					int sh = 0;
					assert(isreg(m->index));
					if (sc == 2)
						sh = 1;
					else if (sc == 4)
						sh = 2;
					else if (sc == 8)
						sh = 3;
					else
						assert(sc <= 1);
					fprintf(e->f, "[%s, ",
						rname(m->base.val, Kl));
					if (sxtw || uxtw) {
						const char *extn = sxtw ? "sxtw" : "uxtw";
						if (sh)
							fprintf(e->f, "%s, %s #%d]",
								rname(m->index.val, Kw),
								extn, sh);
						else
							fprintf(e->f, "%s, %s]",
								rname(m->index.val, Kw),
								extn);
					} else if (sh)
						fprintf(e->f, "%s, lsl #%d]",
							rname(m->index.val, Kl),
							sh);
					else
						fprintf(e->f, "%s]",
							rname(m->index.val, Kl));
				}
				break;
			}
			}
			break;
		}
	}
}

/* arm64_win: IMAGE_REL_ARM64_PAGEBASE_REL21 + PAGEOFFSET_12A on the
 * bare symbol. COFF keeps relocation addends in the instruction
 * immediates (21 bits for adrp, 12 for add), so a constant offset is
 * added separately instead of riding on the relocations. */
static void
winloadaddr(Con *c, char *rn, E *e)
{
	char *l;
	int64_t off;
	uint64_t a;

	l = str(c->sym.id);
	fprintf(e->f, "\tadrp\t%s, %s\n", rn, l);
	fprintf(e->f, "\tadd\t%s, %s, :lo12:%s\n", rn, rn, l);
	off = c->bits.i;
	if (off == 0)
		return;
	a = off < 0 ? -(uint64_t)off : (uint64_t)off;
	if (a > 0xffffff) {
		/* a full 64-bit constant in a scratch register: x17
		 * (IP1), or x16 kept in d31 when rn is x17 itself */
		char *t = strcmp(rn, "x17") == 0 ? "x16" : "x17";
		uint64_t u = (uint64_t)off;
		int sh;
		if (t[2] == '6')
			fputs("\tfmov\td31, x16\n", e->f);
		fprintf(e->f, "\tmov\t%s, #%"PRIu64"\n", t, u & 0xffff);
		for (sh=16; sh<64; sh+=16)
			if ((u >> sh) & 0xffff)
				fprintf(e->f, "\tmovk\t%s, #%"PRIu64", lsl #%d\n",
					t, (u >> sh) & 0xffff, sh);
		fprintf(e->f, "\tadd\t%s, %s, %s\n", rn, rn, t);
		if (t[2] == '6')
			fputs("\tfmov\tx16, d31\n", e->f);
		return;
	}
	if (a >> 12)
		fprintf(e->f, "\t%s\t%s, %s, #%"PRIu64", lsl #12\n",
			off < 0 ? "sub" : "add", rn, rn, a >> 12);
	if (a & 0xfff)
		fprintf(e->f, "\t%s\t%s, %s, #%"PRIu64"\n",
			off < 0 ? "sub" : "add", rn, rn, a & 0xfff);
}

static void
loadaddr(Con *c, char *rn, E *e)
{
	char *p, *l, *s;

	switch (c->sym.type) {
	default:
		die("unreachable");
	case SGlo:
		if (T.windows) {
			winloadaddr(c, rn, e);
			return;
		}
		if (T.apple)
			s = "\tadrp\tR, S@pageO\n"
			    "\tadd\tR, R, S@pageoffO\n";
		else
			s = "\tadrp\tR, SO\n"
			    "\tadd\tR, R, #:lo12:SO\n";
		break;
	case SExtThr:
		if (T.windows)
			die("extern/thread unsupported on arm64_win");
		if (!T.apple)
			die("extern thread unavailable on arm64");
		/* fall through */
	case SThr:
		if (T.windows)
			die("extern/thread unsupported on arm64_win");
		if (T.apple)
			s = "\tadrp\tR, S@tlvppage\n"
			    "\tldr\tR, [R, S@tlvppageoff]\n";
		else
			s = "\tmrs\tR, tpidr_el0\n"
			    "\tadd\tR, R, #:tprel_hi12:SO, lsl #12\n"
			    "\tadd\tR, R, #:tprel_lo12_nc:SO\n";
		break;
	case SExt:
		if (T.windows)
			die("extern/thread unsupported on arm64_win");
		if (T.apple)
			s = "\tadrp\tR, S@gotpageO\n"
			    "\tldr\tR, [R, S@gotpageoffO]\n";
		else
			s = "\tadrp\tR, :got:SO\n"
			    "\tldr\tR, [R, #:got_lo12:SO]\n";
		break;
	}

	l = str(c->sym.id);
	p = l[0] == '"' ? "" : T.assym;
	for (; *s; s++)
		switch (*s) {
		default:
			fputc(*s, e->f);
			break;
		case 'R':
			fputs(rn, e->f);
			break;
		case 'S':
			fputs(p, e->f);
			fputs(l, e->f);
			break;
		case 'O':
			if (c->bits.i)
				/* todo, handle large offsets */
				fprintf(e->f, "+%"PRIi64, c->bits.i);
			break;
		}
}

static void
loadcon(Con *c, int r, int k, E *e)
{
	char *rn, buf[64];
	int64_t n;
	uint half;
	ArmMov m;
	int sh;

	rn = rname(r, k);
	n = c->bits.i;
	if (c->type == CAddr) {
		rn = rname(r, Kl);
		loadaddr(c, rn, e);
		return;
	}
	assert(c->type == CBits);
	if (KBASE(k) == 1) {
		assert(arm64_fpimm(c, k));
		if (k == Kd) {
			if (n == 0) {
				fprintf(e->f, "\tfmov\t%s, xzr\n", rn);
				return;
			}
			snprintf(buf, sizeof buf, "%.17g", c->bits.d);
		} else {
			if ((uint32_t)n == 0) {
				fprintf(e->f, "\tfmov\t%s, wzr\n", rn);
				return;
			}
			snprintf(buf, sizeof buf, "%.17g", (double)c->bits.s);
		}
		if (!strchr(buf, '.'))
			strcat(buf, ".0");
		fprintf(e->f, "\tfmov\t%s, #%s\n", rn, buf);
		return;
	}
	m = arm64_mov(n, k);
	rn = rname(r, m.k);
	half = m.val >> m.sh & 0xffff;
	/* A mov alias may assemble as another instruction. */
	if (m.op == 'o')
		fprintf(e->f, "\torr\t%s, %s, #0x%"PRIx64"\n", rn,
			m.k == Kl ? "xzr" : "wzr", m.val);
	else if (m.op == 'n')
		fprintf(e->f, "\tmovn\t%s, #%u, lsl #%d\n", rn, half ^ 0xffff, m.sh);
	else if (m.sh)
		fprintf(e->f, "\tmovz\t%s, #%u, lsl #%d\n", rn, half, m.sh);
	else
		fprintf(e->f, "\tmov\t%s, #%u\n", rn, half);
	for (sh=0; sh<(m.k == Kl ? 64 : 32); sh+=16) {
		half = (uint64_t)n >> sh & 0xffff;
		if (half != (m.val >> sh & 0xffff))
			fprintf(e->f, "\tmovk\t%s, #0x%x, lsl #%d\n", rn, half, sh);
	}
}

static void emitins(Ins *, E *);

static int
fixarg(Ref *pr, int sz, int t, E *e)
{
	Ins *i;
	Ref r;
	uint64_t s;

	r = *pr;
	if (rtype(r) == RSlot) {
		s = slot(r, e);
		if (s > sz * 4095u || s % sz != 0) {
			if (t < 0)
				return 1;
			i = &(Ins){.op = Oaddr, .cls = Kl, .to = TMP(t), .arg = {r}};
			emitins(i, e);
			*pr = TMP(t);
		}
	}
	return 0;
}

static void
emitins(Ins *i, E *e)
{
	char *l, *p, *rn;
	uint64_t s;
	int o, t;
	Ref r;
	Con *c;

	switch (i->op) {
	default:
		if (isload(i->op) || isvload(i->op))
			fixarg(&i->arg[0], loadsz(i), IP1, e);
		if (isvstore(i->op)) {
			t = (T.apple || T.windows) ? -1 : R18;
			if (fixarg(&i->arg[1], storesz(i), t, e))
				fixarg(&i->arg[1], storesz(i), req(i->arg[0], TMP(IP1)) ? IP0 : IP1, e);
		}
		if (isstore(i->op)) {
			/* x18 is the platform register on Apple and
			 * the TEB pointer on Windows: never written. */
			t = (T.apple || T.windows) ? -1 : R18;
			if (fixarg(&i->arg[1], storesz(i), t, e)) {
				if (req(i->arg[0], TMP(IP1))) {
					/* decide width by the store op: Ocopy to
					 * RSlot resets i->cls to Kw before we get
					 * here, so i->cls would truncate storel */
					if (i->op == Ostorel) {
						fprintf(e->f, "\tfmov\td31, x17\n");
						i->op = Ostored;
					} else {
						fprintf(e->f, "\tfmov\ts31, w17\n");
						i->op = Ostores;
					}
					i->arg[0] = TMP(V31);
				}
				fixarg(&i->arg[1], storesz(i), IP1, e);
			}
		}
	Table:
		/* most instructions are just pulled out of
		 * the table omap[], some special cases are
		 * detailed below */
		for (o=0;; o++) {
			/* this linear search should really be a binary
			 * search */
			if (omap[o].op == NOp)
				die("no match for %s(%c)",
					optab[i->op].name, "wlsd"[i->cls]);
			if (omap[o].op == i->op)
			if (omap[o].cls == i->cls || omap[o].cls == Ka
			|| (omap[o].cls == Ki && KBASE(i->cls) == 0)
			|| (omap[o].cls == Kf && KBASE(i->cls) == 1))
				break;
		}
		emitf(omap[o].fmt, i, e);
		break;
	case Onop:
		break;
	case Oaadd: case Oasub: case Oaand: case Oaor: case Oaxor: case Oabic: {
		static const char *const mn[6] = {"add", "sub", "and", "orr", "eor", "bic"};
		static const char *const shn[4] = {"lsl", "lsr", "asr", "ror"};
		int st = (i->imm >> 6) & 3;
		int sh = i->imm & 63;
		char r0[8], r1[8], r2[8];
		strcpy(r0, rname(i->to.val, i->cls));
		strcpy(r1, rname(i->arg[0].val, i->cls));
		strcpy(r2, rname(i->arg[1].val, i->cls));
		fprintf(e->f, "\t%s\t%s, %s, %s, %s #%d\n",
			mn[i->op - Oaadd], r0, r1, r2, shn[st], sh);
		break;
	}
	case Oswap:
		if (!isreg(i->arg[0]) || !isreg(i->arg[1]))
			die("arm64: invalid Oswap operand");
		goto Table;
	case Ocopy:
		if (req(i->to, i->arg[0]))
			break;
		if (rtype(i->to) == RSlot) {
			r = i->to;
			if (!isreg(i->arg[0])
			&& !(KBASE(i->cls) == 0 && arm64_is_zcon(e->fn, i->arg[0]))) {
				i->to = TMP(KBASE(i->cls) == 0 ? IP1 : V31);
				emitins(i, e);
				i->arg[0] = i->to;
			}
			i->op = Ostorew + i->cls;
			i->cls = Kw;
			i->arg[1] = r;
			emitins(i, e);
			break;
		}
		assert(isreg(i->to) || req(i->to, TMP(V31)));
		switch (rtype(i->arg[0])) {
		case RCon:
			c = &e->fn->con[i->arg[0].val];
			loadcon(c, i->to.val, i->cls, e);
			break;
		case RSlot:
			i->op = Oload;
			emitins(i, e);
			break;
		default:
			assert(i->to.val != IP1);
			goto Table;
		}
		break;
	case Oaddr:
		rn = rname(i->to.val, Kl);
		if (isreg(i->arg[0])) {
			/* the heap's register, by hd.c; rname has one buffer */
			fprintf(e->f, "\tmov\t%s, ", rn);
			fprintf(e->f, "%s\n", rname(i->arg[0].val, Kl));
			break;
		}
		assert(rtype(i->arg[0]) == RSlot);
		s = slot(i->arg[0], e);
		if (s <= 4095)
			fprintf(e->f, "\tadd\t%s, x29, #%"PRIu64"\n", rn, s);
		else if (s <= 65535)
			fprintf(e->f,
				"\tmov\t%s, #%"PRIu64"\n"
				"\tadd\t%s, x29, %s\n",
				rn, s, rn, rn
			);
		else
			fprintf(e->f,
				"\tmov\t%s, #%"PRIu64"\n"
				"\tmovk\t%s, #%"PRIu64", lsl #16\n"
				"\tadd\t%s, x29, %s\n",
				rn, s & 0xFFFF, rn, s >> 16, rn, rn
			);
		break;
	case Ocall:
		if (rtype(i->arg[0]) != RCon)
			goto Table;
		c = &e->fn->con[i->arg[0].val];
		if (c->type != CAddr
		|| (c->sym.type & SThr)
		|| c->bits.i)
			die("invalid call argument");
		l = str(c->sym.id);
		p = l[0] == '"' ? "" : T.assym;
		fprintf(e->f, "\tbl\t%s%s\n", p, l);
		break;
	case Osalloc:
		if (T.windows) {
			/* dynamic allocation: step sp down one 4 KB page
			 * at a time and touch each page (single guard
			 * page), then settle on the exact new sp */
			static THREAD int salloc_id;
			int k = salloc_id++;
			emitf("sub x17, sp, %0", i, e);
			fprintf(e->f,
				"%ssalloc%d:\n"
				"\tsub\tsp, sp, #1, lsl #12\n"
				"\tcmp\tsp, x17\n"
				"\tb.ls\t%ssallocd%d\n"
				"\tldr\txzr, [sp]\n"
				"\tb\t%ssalloc%d\n"
				"%ssallocd%d:\n"
				"\tmov\tsp, x17\n"
				"\tldr\txzr, [sp]\n",
				T.asloc, k, T.asloc, k, T.asloc, k,
				T.asloc, k);
		} else
			emitf("sub sp, sp, %0", i, e);
		if (!req(i->to, R))
			emitf("mov %=, sp", i, e);
		break;
	case Odbgloc:
		emitdbgloc(i->arg[0].val, i->arg[1].val, e->f);
		break;
	}
}

static void
framelayout(E *e)
{
	int *r;
	uint o;
	uint64_t f;

	for (o=0, r=arm64_rclob; *r>=0; r++)
		o += 1 & (e->fn->reg >> *r);
	f = e->fn->slot;
	f = (f + 3) & -4;
	o += o & 1;
	e->padding = 4*(f-e->fn->slot);
	e->frame = 4*f + 8*o;
	/* arm64_win keeps the callee-save area right above the saved
	 * x29/x30 (see winprologue), below the padding and the slots. */
	if (T.windows)
		e->padding += 8*o;
}

/*

  Stack-frame layout:

  +=============+
  | varargs     |
  |  save area  |
  +-------------+
  | callee-save |  ^
  |  registers  |  |
  +-------------+  |
  |    ...      |  |
  | spill slots |  |
  |    ...      |  | e->frame
  +-------------+  |
  |    ...      |  |
  |   locals    |  |
  |    ...      |  |
  +-------------+  |
  | e->padding  |  v
  +-------------+
  |  saved x29  |
  |  saved x30  |
  +=============+ <- x29

*/

/*

  arm64_win stack-frame layout (x29 == sp after the prologue):

  +=============+
  | x0-x7 home  |  64 bytes, variadic functions only; contiguous
  +-------------+  with the caller's stack arguments (va_list)
  |    ...      |
  | spill slots |
  |   locals    |
  +-------------+
  | padding     |
  +-------------+
  | callee-save |  k-th saved register at x29 + 16 + 8*k
  +-------------+
  |  saved x29  |
  |  saved x30  |
  +=============+ <- x29

  Frames of 4 KB or more first touch each page below sp in order
  (Windows commits the stack behind a single guard page).

*/

/* x16 = n */
static void
winmovx16(E *e, uint64_t n)
{
	fprintf(e->f, "\tmov\tx16, #%"PRIu64"\n", n & 0xffff);
	if (n >> 16) {
		fprintf(e->f, "\tmovk\tx16, #%"PRIu64", lsl #16\n",
			(n >> 16) & 0xffff);
	}
	if (n >> 32)
		die("arm64_win: stack frame too large");
}

/* sp = sp op n, n a multiple of 16 */
static void
winspadj(E *e, char *op, uint64_t n)
{
	if (n == 0)
		return;
	if (n <= 0xffffff) {
		if (n >> 12) {
			fprintf(e->f, "\t%s\tsp, sp, #%"PRIu64", lsl #12\n",
				op, n >> 12);
		}
		if (n & 0xfff) {
			fprintf(e->f, "\t%s\tsp, sp, #%"PRIu64"\n",
				op, n & 0xfff);
		}
		return;
	}
	winmovx16(e, n);
	fprintf(e->f, "\t%s\tsp, sp, x16\n", op);
}

/* Touch every 4 KB page in [sp - n, sp) from the top down, using
 * only the intra-procedure-call scratch registers x16 and x17. */
static void
winprobe(E *e, uint64_t n)
{
	static THREAD int id;
	int k;

	k = id++;
	winmovx16(e, n);
	fputs("\tsub\tx16, sp, x16\n", e->f);
	fputs("\tmov\tx17, sp\n", e->f);
	fprintf(e->f, "%sprobe%d:\n", T.asloc, k);
	fputs("\tsub\tx17, x17, #1, lsl #12\n", e->f);
	fputs("\tcmp\tx17, x16\n", e->f);
	fprintf(e->f, "\tb.ls\t%sprobed%d\n", T.asloc, k);
	fputs("\tldr\txzr, [x17]\n", e->f);
	fprintf(e->f, "\tb\t%sprobe%d\n", T.asloc, k);
	fprintf(e->f, "%sprobed%d:\n", T.asloc, k);
	fputs("\tldr\txzr, [x16]\n", e->f);
}

/* Saves (ld == 0) or restores the callee-saved registers the
 * function uses, sp-relative; consecutive registers of one class
 * pair up as stp/ldp, which save_regp/save_fregp describe. */
static void
wincsave(E *e, int ld)
{
	int saved[NCLR], nsaved, k, r0, fp, pair;
	uint64_t off;
	int *r;
	char rn0[4];

	nsaved = 0;
	for (r=arm64_rclob; *r>=0; r++)
		if (e->fn->reg & BIT(*r))
			saved[nsaved++] = *r;
	for (k=0; k<nsaved; k+=1+pair) {
		r0 = saved[k];
		fp = r0 >= V0;
		off = 16 + 8*(uint64_t)k;
		pair = k+1 < nsaved && saved[k+1] == r0+1
			&& (saved[k+1] >= V0) == fp;
		strcpy(rn0, rname(r0, fp ? Kd : Kl));
		if (pair) {
			fprintf(e->f, "\t%s\t%s, %s, [sp, #%"PRIu64"]\n",
				ld ? "ldp" : "stp", rn0,
				rname(r0+1, fp ? Kd : Kl), off);
		} else {
			fprintf(e->f, "\t%s\t%s, [sp, #%"PRIu64"]\n",
				ld ? "ldr" : "str", rn0, off);
		}
	}
}

static void
winprologue(E *e)
{
	uint64_t fs, n;
	int k;

	fs = e->frame + 16;
	/* everything the prologue allocates, the x0-x7 home area of a
	 * variadic function included, is probed from the entry sp */
	n = fs + (e->fn->vararg ? 64 : 0);
	if (n >= 4096)
		winprobe(e, n);
	if (e->fn->vararg) {
		fputs("\tsub\tsp, sp, #64\n", e->f);
	}
	if (fs <= 504) {
		fprintf(e->f, "\tstp\tx29, x30, [sp, #-%"PRIu64"]!\n", fs);
	} else {
		winspadj(e, "sub", e->frame);
		fputs("\tstp\tx29, x30, [sp, #-16]!\n", e->f);
	}
	wincsave(e, 0);
	fputs("\tmov\tx29, sp\n", e->f);
	if (e->fn->vararg) {
		/* home x0-x7 next to the caller's stack arguments */
		if (fs <= 4095)
			fprintf(e->f, "\tadd\tx16, x29, #%"PRIu64"\n", fs);
		else {
			fprintf(e->f, "\tmov\tx16, #%"PRIu64"\n", fs & 0xffff);
			if (fs >> 16)
				fprintf(e->f, "\tmovk\tx16, #%"PRIu64", lsl #16\n",
					fs >> 16);
			fputs("\tadd\tx16, x29, x16\n", e->f);
		}
		for (k=0; k<8; k+=2)
			fprintf(e->f, "\tstp\tx%d, x%d, [x16, #%d]\n",
				k, k+1, 8*k);
	}
}

static void
winepilogue(E *e)
{
	uint64_t fs;

	fs = e->frame + 16;
	if (e->fn->dynalloc) {
		fputs("\tmov\tsp, x29\n", e->f);
	}
	wincsave(e, 1);
	if (fs <= 504) {
		fprintf(e->f, "\tldp\tx29, x30, [sp], #%"PRIu64"\n", fs);
	} else {
		fputs("\tldp\tx29, x30, [sp], #16\n", e->f);
		winspadj(e, "add", e->frame);
	}
	if (e->fn->vararg) {
		fputs("\tadd\tsp, sp, #64\n", e->f);
	}
	fputs("\tret\n", e->f);
}

Ins *
arm64_can_fuse_cbz(Blk *b, Fn *fn)
{
	Ins *p;
	Con *c;

	if (b->jmp.type != Jjfieq && b->jmp.type != Jjfine)
		return 0;
	for (p = &b->ins[b->nins]; p > b->ins;) {
		--p;
		if (p->op == Onop || p->op == Odbgloc)
			continue;
		if (p->op == Oacmp && KBASE(p->cls) == 0
		&& isreg(p->arg[0]) && p->arg[0].val != SP
		&& rtype(p->arg[1]) == RCon) {
			c = &fn->con[p->arg[1].val];
			if (c->type == CBits && c->bits.i == 0)
				return p;
		}
		return 0;
	}
	return 0;
}

Ins *
arm64_can_fuse_flag_cbz(Blk *b, Ins *cbz_ins, uint64_t live_out)
{
	Ins *p;

	if (!cbz_ins)
		return 0;
	for (p = cbz_ins; p > b->ins;) {
		--p;
		if (p->op == Onop || p->op == Odbgloc)
			continue;
		if (INRANGE(p->op, Oflag, Oflag1)
		&& req(p->to, cbz_ins->arg[0])
		&& (live_out & BIT(p->to.val)) == 0)
			return p;
		return 0;
	}
	return 0;
}

int
arm64_mem_base_off(Ref r, Fn *fn, int *base_out, int64_t *off_out)
{
	if (rtype(r) == RTmp && isreg(r)) {
		*base_out = r.val;
		*off_out = 0;
		return 1;
	}
	if (rtype(r) == RMem) {
		Mem *m = &fn->mem[r.val];
		if (isreg(m->base) && req(m->index, R) && m->offset.type == CBits && m->offset.bits.i >= 0) {
			*base_out = m->base.val;
			*off_out = m->offset.bits.i;
			return 1;
		}
	}
	return 0;
}

uint32_t
arm64_w32_mask(const Ins *i, uint32_t mask)
{
	uint32_t bit;

	if (i->op == Ocall || i->op == Oswap)
		return 0;
	if (arm64_llsc(i->op))
		return mask & ~(W32BIT(R0) | W32BIT(R1));
	if (!isreg(i->to) || i->to.val < R0 || i->to.val > LR
	|| (i->op == Ocopy && req(i->to, i->arg[0])))
		return mask;
	bit = W32BIT(i->to.val);
	if ((i->cls == Kw && i->op != Oaddr && i->op != Osalloc
		&& !(i->op == Ocopy && rtype(i->arg[0]) == RCon))
	|| i->op == Oloadub || i->op == Oloaduh || i->op == Oloaduw
	|| i->op == Oloadvuh || i->op == Oloadvuw
	|| i->op == Oextub || i->op == Oextuh || i->op == Oextuw)
		return mask | bit;
	return mask & ~bit;
}

/* The registers live after each block. Precompute each block's exact
 * transfer function in[b] = gen[b] | (out[b] & keep[b]) in one linear
 * instruction pass, then run the backward dataflow fixpoint on bitmasks
 * alone (O(I + V * iters) instead of O(I * iters)). */
uint64_t *
arm64_compute_gpr_out(Fn *fn)
{
	uint64_t *in, *out, *gen, *keep, *base_out;
	uint64_t call_pres = 0, all_reg = 0;
	int r, changed;
	uint n;
	Blk *b;
	Ins *ins;

	in = alloc(fn->nblk * sizeof *in);
	out = alloc(fn->nblk * sizeof *out);
	gen = alloc(fn->nblk * sizeof *gen);
	keep = alloc(fn->nblk * sizeof *keep);
	base_out = alloc(fn->nblk * sizeof *base_out);
	for (r = R19; r <= LR; r++)
		call_pres |= BIT(r);
	call_pres |= BIT(SP);
	for (r = V8; r <= V15; r++)
		call_pres |= BIT(r);
	for (r = R0; r <= LR; r++)
		all_reg |= BIT(r);
	all_reg |= BIT(SP);
	for (r = V0; r <= V30; r++)
		all_reg |= BIT(r);

	for (n = 0; n < fn->nblk; n++) {
		uint64_t g = 0, k = all_reg, bo = 0;
		b = fn->rpo[n];
		if (b->jmp.type == Jret0) {
			bo = call_pres;
			if (rtype(b->jmp.arg) == RCall)
				bo |= arm64_retregs(b->jmp.arg, 0) & all_reg;
			else if (fn->retok == 1) {
				if (rtype(fn->retarg) == RCall)
					bo |= arm64_retregs(fn->retarg, 0) & all_reg;
			} else
				bo |= BIT(R0) | BIT(R1) | BIT(V0) | BIT(V1) | BIT(V2) | BIT(V3);
		} else if (b->jmp.type == Jtail) {
			bo = call_pres;
		}
		if (isreg(b->jmp.arg) && (all_reg & BIT(b->jmp.arg.val)))
			bo |= BIT(b->jmp.arg.val);
		base_out[b->id] = bo;

		for (ins = &b->ins[b->nins]; ins > b->ins;) {
			int j;
			--ins;
			if (ins->op == Ocall) {
				uint64_t args;
				if (rtype(ins->arg[1]) == RCall)
					args = arm64_argregs(ins->arg[1], 0) & all_reg;
				else
					args = BIT(R0) | BIT(R1) | BIT(R2) | BIT(R3) | BIT(R4) | BIT(R5) | BIT(R6) | BIT(R7) | BIT(R8)
						| BIT(V0) | BIT(V1) | BIT(V2) | BIT(V3) | BIT(V4) | BIT(V5) | BIT(V6) | BIT(V7);
				if (isreg(ins->arg[0]) && (all_reg & BIT(ins->arg[0].val)))
					args |= BIT(ins->arg[0].val);
				g = (g & call_pres) | args;
				k &= call_pres;
				continue;
			}
			if (arm64_llsc(ins->op))
				g |= BIT(R0) | BIT(R1);
			if (isreg(ins->to) && (all_reg & BIT(ins->to.val))
			&& ins->op != Osel0 && !isxsel(ins->op)) {
				uint64_t db = ~BIT(ins->to.val);
				g &= db;
				k &= db;
			}
			for (j = 0; j < 2; j++) {
				Ref a = ins->arg[j];
				if (isreg(a) && (all_reg & BIT(a.val)))
					g |= BIT(a.val);
				else if (rtype(a) == RMem) {
					Mem *m = &fn->mem[a.val];
					if (isreg(m->base) && (all_reg & BIT(m->base.val)))
						g |= BIT(m->base.val);
					if (isreg(m->index) && (all_reg & BIT(m->index.val)))
						g |= BIT(m->index.val);
				}
			}
		}
		gen[b->id] = g;
		keep[b->id] = k;
	}

	do {
		changed = 0;
		for (n = fn->nblk; n-- > 0;) {
			b = fn->rpo[n];
			uint id = b->id;
			uint64_t live = base_out[id];
			if (b->jmp.type == Jjtbl) {
				uint32_t j;
				if (b->s1)
					live |= in[b->s1->id];
				for (j = 0; j < b->njtbl; j++)
					live |= in[b->jtbl[j]->id];
			} else if (b->jmp.type != Jret0 && b->jmp.type != Jtail && b->jmp.type != Jhlt) {
				if (b->s1)
					live |= in[b->s1->id];
				if (b->s2)
					live |= in[b->s2->id];
			}
			out[id] = live;
			uint64_t bi = gen[id] | (live & keep[id]);
			if (bi != in[id]) {
				in[id] = bi;
				changed = 1;
			}
		}
	} while (changed);
	return out;
}

int
arm64_reg_dead_after(Fn *fn, Ins *start, Ins *end, Ref reg, uint64_t live_out)
{
	Ins *ins;
	int j;

	for (ins = start; ins < end; ins++) {
		if (ins->op == Ocall) {
			uint64_t rbit;
			if (!isreg(reg))
				return 0;
			rbit = BIT(reg.val);
			/* Heap/global registers, LR (passed on by tail calls),
			 * and callee-saved registers stay live across a call. */
			if ((rbit & T.rglob) || reg.val == LR)
				return 0;
			if (!((reg.val >= R0 && reg.val <= IP0)
			|| (reg.val >= V0 && reg.val <= V7)
			|| (reg.val >= V16 && reg.val <= V30)))
				return 0;
			/* Indirect target and the call's own argument registers stay live. */
			if (req(ins->arg[0], reg) || rtype(ins->arg[1]) != RCall)
				return 0;
			return (arm64_argregs(ins->arg[1], 0) & rbit) == 0;
		}
		if (arm64_llsc(ins->op) && (reg.val == R0 || reg.val == R1))
			return 0;
		for (j = 0; j < 2; j++) {
			Ref a = ins->arg[j];
			if (req(a, reg))
				return 0;
			if (rtype(a) == RMem) {
				Mem *m = &fn->mem[a.val];
				if (req(m->base, reg) || req(m->index, reg))
					return 0;
			}
		}
		if (req(ins->to, reg) && ins->op != Osel0 && !isxsel(ins->op))
			return 1;
	}
	return (live_out & BIT(reg.val)) == 0;
}

int
arm64_ubfx(Fn *fn, Ins *i, Ins *u, Ins *end, uint64_t live_out, ArmUbfx *out)
{
	uint bits = KWIDE(i->cls) ? 64 : 32, width;
	Con *c;
	uint64_t m;

	if ((i->op != Oshr && i->op != Oand) || KBASE(i->cls) || !isreg(i->to) || i->to.val == SP
	|| !isreg(i->arg[0]) || i->arg[0].val == SP || rtype(i->arg[1]) != RCon
	|| !req(u->arg[0], i->to) || !isreg(u->to) || u->to.val == SP)
		return 0;
	if (i->op == Oand) {
		Con *cs;
		if (u->op != Oshr || u->cls != i->cls || rtype(u->arg[1]) != RCon)
			return 0;
		c = &fn->con[i->arg[1].val];
		cs = &fn->con[u->arg[1].val];
		if (c->type != CBits || cs->type != CBits
		|| cs->bits.i < 1 || cs->bits.i >= bits)
			return 0;
		out->lsb = (uint)cs->bits.i;
		m = (uint64_t)c->bits.i;
		if (bits == 32)
			m &= UINT32_MAX;
		m >>= out->lsb;
		if (!m || (m & (m+1)))
			return 0;
		width = 0;
		while (m) {
			width++;
			m >>= 1;
		}
		out->width = width;
		return req(u->to, i->to) || arm64_reg_dead_after(fn, u+1, end, i->to, live_out);
	}
	c = &fn->con[i->arg[1].val];
	if (c->type != CBits || c->bits.i < 1 || c->bits.i >= bits)
		return 0;
	out->lsb = c->bits.i;
	if (u->op == Oextub || u->op == Oextuh)
		width = u->op == Oextub ? 8 : 16;
	else if (u->op == Oand && u->cls == i->cls && rtype(u->arg[1]) == RCon) {
		c = &fn->con[u->arg[1].val];
		if (c->type != CBits)
			return 0;
		m = c->bits.i;
		if (bits == 32)
			m &= UINT32_MAX;
		if (!m || (m & (m+1)) || (m >> (bits-1)))
			return 0;
		width = 0;
		while (m) {
			width++;
			m >>= 1;
		}
	} else
		return 0;
	out->width = width > bits - out->lsb ? bits - out->lsb : width;
	return req(u->to, i->to) || arm64_reg_dead_after(fn, u+1, end, i->to, live_out);
}

/* A scaled low-12 relocation needs both S and A aligned, even for
 * targets where an unaligned access itself would be valid. */
int
arm64_pageoff_ls(Fn *fn, Ins *i, Ins *ls, Ins *end, uint64_t live_out, ArmPageoffLs *out)
{
	const Con *c;
	Ref val;
	int store, k;
	struct Access { const char *op; uint32_t enc; int sz, cls; };
	static const struct Access access[] = {
		[Ostoreb] = {"strb", 0x39000000u, 1, Kw},
		[Ostoreh] = {"strh", 0x79000000u, 2, Kw},
		[Ostorew] = {"str",  0xb9000000u, 4, Kw},
		[Ostorel] = {"str",  0xf9000000u, 8, Kl},
		[Ostores] = {"str",  0xbd000000u, 4, Ks},
		[Ostored] = {"str",  0xfd000000u, 8, Kd},
		[Oloadsb] = {"ldrsb", 0x39c00000u, 1, Kw},
		[Oloadub] = {"ldrb",  0x39400000u, 1, Kw},
		[Oloadsh] = {"ldrsh", 0x79c00000u, 2, Kw},
		[Oloaduh] = {"ldrh",  0x79400000u, 2, Kw},
		[Oloadsw] = {"ldr",   0xb9400000u, 4, Kw},
		[Oloaduw] = {"ldr",   0xb9400000u, 4, Kw},
	};
	static const struct Access load[] = {
		[Kw] = {"ldr", 0xb9400000u, 4, Kw},
		[Kl] = {"ldr", 0xf9400000u, 8, Kl},
		[Ks] = {"ldr", 0xbd400000u, 4, Ks},
		[Kd] = {"ldr", 0xfd400000u, 8, Kd},
	};
	struct Access a;

	if (i->op != Ocopy || i->cls != Kl || !isreg(i->to)
	|| i->to.val < R0 || i->to.val >= SP || rtype(i->arg[0]) != RCon)
		return 0;
	c = &fn->con[i->arg[0].val];
	if (c->type != CAddr || c->sym.type != SGlo
	|| (T.windows && c->bits.i)
	|| (T.apple && (c->bits.i < -(1LL<<23) || c->bits.i >= (1LL<<23))))
		return 0;
	store = isstore(ls->op);
	if ((!store && !isload(ls->op)) || !req(ls->arg[store], i->to))
		return 0;
	k = ls->cls;
	if (k == Kv)
		return 0;
	if (ls->op == Oload)
		a = load[k];
	else if (k == Kl && ls->op == Oloadsb)
		a = (struct Access){"ldrsb", 0x39800000u, 1, Kl};
	else if (k == Kl && ls->op == Oloadsh)
		a = (struct Access){"ldrsh", 0x79800000u, 2, Kl};
	else if (k == Kl && ls->op == Oloadsw)
		a = (struct Access){"ldrsw", 0xb9800000u, 4, Kl};
	else
		a = access[ls->op];
	/* words name no symbol, and hd's static data has the alignment that il.hd says */
	if (a.sz > 1 && ((fn->context ? 8 : symalign(c->sym.id)) < (uint)a.sz
	|| ((uint64_t)c->bits.i & (a.sz-1))))
		return 0;
	val = store ? ls->arg[0] : ls->to;
	if (store && req(val, i->to))
		return 0;
	if (!req(val, i->to) && !arm64_reg_dead_after(fn, ls+1, end, i->to, live_out))
		return 0;
	int fp = KBASE(a.cls);
	int zero = store && !fp && arm64_is_zcon(fn, val);
	if (!zero && (!isreg(val) || (fp ? val.val < V0 : val.val < R0 || val.val >= SP)))
		return 0;
	*out = (ArmPageoffLs){c, a.op, a.enc, store, a.sz, i->to.val, val.val, a.cls, fp, zero};
	return 1;
}

static void
emit_pageoff_ls(FILE *f, ArmPageoffLs *pl)
{
	char base[4], off[32] = "";
	const char *l = str(pl->con->sym.id);
	const char *p = T.windows || *l == '"' ? "" : T.assym;
	const char *lo = T.apple ? "" : T.windows ? ":lo12:" : "#:lo12:";
	const char *val;

	strcpy(base, rname(pl->base_r, Kl));
	val = pl->val_zero ? (pl->val_cls == Kl ? "xzr" : "wzr") : rname(pl->val_r, pl->val_cls);
	if (pl->con->bits.i)
		snprintf(off, sizeof off, "%+" PRIi64, pl->con->bits.i);
	fprintf(f, "\tadrp\t%s, %s%s%s%s\n", base, p, l, T.apple ? "@page" : "", off);
	fprintf(f, "\t%s\t%s, [%s, %s%s%s%s%s]\n", pl->op, val, base, lo, p, l,
		T.apple ? "@pageoff" : "", off);
}

static uint64_t
sat_add_u64(uint64_t a, uint64_t b)
{
	return (a > UINT64_MAX - b) ? UINT64_MAX : (a + b);
}

static uint64_t
sat_mul_u64(uint64_t a, uint64_t b)
{
	if (a == 0 || b == 0)
		return 0;
	return (a > UINT64_MAX / b) ? UINT64_MAX : (a * b);
}

uint64_t
arm64_est_fn_bytes(Fn *fn)
{
	uint64_t est = 512; /* prologue / vararg save / callee-save / epilogue margin */
	Blk *b;
	Ins *i;

	for (b = fn->start; b; b = b->link) {
		est = sat_add_u64(est, 64); /* terminator / epilogue / jtbl overhead */
		est = sat_add_u64(est, sat_mul_u64((uint64_t)b->nins, 40));
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op == Oblit1) {
				int sz = rsval(i->arg[0]);
				if (sz > 0)
					est = sat_add_u64(est, sat_mul_u64((uint64_t)sz, 4));
			}
		}
		if (b->jmp.type == Jjtbl) {
			est = sat_add_u64(est, sat_mul_u64((uint64_t)b->njtbl, 4));
		} else if (b->jmp.type == Jjmp) {
			Blk *ht = qbe_threaded_jtbl_target(b, fn);
			if (ht)
				est = sat_add_u64(est, sat_add_u64(40, sat_mul_u64((uint64_t)ht->nins, 40)));
		}
	}
	return est;
}

/* Fold a trailing one-bit tst (eq/ne) or cmp against zero (signed lt/ge)
 * into tbz/tbnz. Return the instruction to omit and the bit to test. */
Ins *
arm64_tbz_ins(Blk *b, Fn *fn, uint *bit)
{
	Ins *p;
	Con *c;
	uint64_t v;
	uint k;
	int sign = b->jmp.type == Jjfislt || b->jmp.type == Jjfisge;

	if (!sign && b->jmp.type != Jjfieq && b->jmp.type != Jjfine)
		return 0;
	for (p = &b->ins[b->nins]; p > b->ins;) {
		--p;
		if (p->op == Onop || p->op == Odbgloc)
			continue;
		if (p->op != (sign ? Oacmp : Oatst) || KBASE(p->cls) != 0
		|| !isreg(p->arg[0]) || p->arg[0].val == SP
		|| rtype(p->arg[1]) != RCon)
			return 0;
		c = &fn->con[p->arg[1].val];
		if (c->type != CBits)
			return 0;
		v = (uint64_t)c->bits.i;
		if (!KWIDE(p->cls))
			v = (uint32_t)v;
		if (sign) {
			if (v != 0)
				return 0;
			*bit = KWIDE(p->cls) ? 63 : 31;
			return p;
		}
		if (v == 0 || (v & (v - 1)) != 0)
			return 0;
		for (k = 0; !(v & 1); k++)
			v >>= 1;
		*bit = k;
		return p;
	}
	return 0;
}

/* A 64-bit move between two general registers (x0-x28): what
 * `mov xA, xB` emits for an Ocopy of class l. */
int
arm64_gpcopy(Ins *i)
{
	return i->op == Ocopy && i->cls == Kl
		&& isreg(i->to) && isreg(i->arg[0])
		&& i->to.val != i->arg[0].val
		&& i->to.val >= R0 && i->to.val <= R28
		&& i->arg[0].val >= R0 && i->arg[0].val <= R28;
}

/* prev if it is the last real instruction (Onop / Odbgloc aside) before
 * end in [start, end), or if there is none there (prev then came before
 * start, in the block this one falls into); else 0. */
Ins *
arm64_lastcopy(Ins *start, Ins *end, Ins *prev)
{
	Ins *p;

	for (p = end; p > start;) {
		--p;
		if (p->op == Onop || p->op == Odbgloc)
			continue;
		return p == prev ? prev : 0;
	}
	return prev;
}

/* Is i the move back of the move just emitted (`mov xA, xB` then
 * `mov xB, xA`)? prev is the last instruction emitted on its own as a
 * 64-bit register move, 0 if none: one of this block, or the last of the
 * block that falls into this one when this one has no other predecessor
 * (no label in between). It must be the real instruction right before i
 * (none but Onop / Odbgloc between), so a label, a branch, a fused pair,
 * a skipped compare or any other instruction between the two keeps the
 * second move. xB already holds that value in all 64 bits, so the second
 * move changes nothing; class w moves (which clear bits 32-63) never take
 * part. Text asm and --obj agree. */
int
arm64_moveback(Ins *start, Ins *i, Ins *prev)
{
	if (!prev || !arm64_gpcopy(i))
		return 0;
	prev = arm64_lastcopy(start, i, prev);
	return prev
		&& i->to.val == prev->arg[0].val
		&& i->arg[0].val == prev->to.val;
}

/* Which candidate blocks may branch with tbz / tbnz (plan[b->id]). The
 * branch reaches +-32 KiB, so there are none unless the whole function is
 * certain to be shorter. Returns 0 when no block does. */
uchar *
arm64_tbz_plan(Fn *fn)
{
	uchar *plan;
	Blk *b;
	uint bit;

	if (arm64_est_fn_bytes(fn) > 32768u)
		return 0;
	plan = 0;
	for (b = fn->start; b; b = b->link)
		if (arm64_tbz_ins(b, fn, &bit)) {
			if (!plan)
				plan = alloc(fn->nblk);
			plan[b->id] = 1;
		}
	return plan;
}

static void
arm64_emit_jtbl(Blk *b, int id0, int far, E *e, int emit_table)
{
	int jtid = id0 + ((emit_table || !b->jtbl_owner) ? b->id : b->jtbl_owner->id);
	int idx_r;
	uint32_t jk;
	if (rtype(b->jmp.arg) == RSlot) {
		Ins li = {.op = Oload, .cls = Kw, .to = TMP(IP0),
			.arg = {b->jmp.arg, R}};
		emitins(&li, e);
		idx_r = IP0;
	} else {
		assert(isreg(b->jmp.arg));
		idx_r = b->jmp.arg.val;
	}
	if (!qbe_jtbl_bounds_proven(b, e->fn)) {
		if (b->njtbl <= 4095) {
			fprintf(e->f, "\tcmp\t%s, #%"PRIu32"\n",
				rname(idx_r, Kw), b->njtbl);
		} else if (b->njtbl <= 65535) {
			fprintf(e->f,
				"\tmov\tw17, #%"PRIu32"\n"
				"\tcmp\t%s, w17\n",
				b->njtbl, rname(idx_r, Kw));
		} else {
			fprintf(e->f,
				"\tmov\tw17, #%"PRIu32"\n"
				"\tmovk\tw17, #%"PRIu32", lsl #16\n"
				"\tcmp\t%s, w17\n",
				b->njtbl & 0xffffu, b->njtbl >> 16,
				rname(idx_r, Kw));
		}
		if (!far) {
			fprintf(e->f,
				"\tbhs\t%s%d\n",
				T.asloc, id0 + b->s1->id);
		} else {
			fprintf(e->f,
				"\tbcc\t1f\n"
				"\tb\t%s%d\n"
				"1:\n",
				T.asloc, id0 + b->s1->id);
		}
	}
	fprintf(e->f,
		"\tadr\tx17, %sjt%d\n"
		"\tldrsw\tx16, [x17, %s, uxtw #2]\n"
		"\tadd\tx17, x17, x16\n"
		"\tbr\tx17\n",
		T.asloc, jtid,
		rname(idx_r, Kw));
	if (!emit_table)
		return;
	fprintf(e->f, "%sjt%d:\n", T.asloc, jtid);
	for (jk = 0; jk < b->njtbl; jk++)
		fprintf(e->f, "\t.long\t%s%d - %sjt%d\n",
			T.asloc, id0 + b->jtbl[jk]->id,
			T.asloc, jtid);
}

/* Restore the callee-saved registers and pop the frame (no ret). */
static void
epilogue(E *e)
{
	int s, *r;
	uint64_t o;
	Ins *i;

	if (e->frameless)
		return;
	s = (e->frame - e->padding) / 4;
	{
		int saved[NCLR], nsaved = 0;
		for (r=arm64_rclob; *r>=0; r++)
			if (e->fn->reg & BIT(*r))
				saved[nsaved++] = *r;
		for (int k = 0; k < nsaved; ) {
			int r0 = saved[k];
			if (k + 1 < nsaved && (r0 >= V0) == (saved[k + 1] >= V0)) {
				int r1 = saved[k + 1];
				int s1 = s - 4;
				uint64_t lo = slot(SLOT(s1), e);
				if ((lo & 7) == 0 && lo <= 504) {
					int cls = r0 >= V0 ? Kd : Kl;
					char rn1[4], rn0[4];
					strcpy(rn1, rname(r1, cls));
					strcpy(rn0, rname(r0, cls));
					fprintf(e->f, "\tldp\t%s, %s, [x29, #%"PRIu64"]\n", rn1, rn0, lo);
					s = s1;
					k += 2;
					continue;
				}
			}
			s -= 2;
			i = &(Ins){.op = Oload, .to = TMP(r0), .arg = {SLOT(s)}};
			i->cls = r0 >= V0 ? Kd : Kl;
			emitins(i, e);
			k++;
		}
	}
	if (e->fn->dynalloc)
		fputs("\tmov sp, x29\n", e->f);
	o = e->frame + 16;
	if (e->fn->vararg && !T.apple)
		o += 192;
	if (o <= 504)
		fprintf(e->f,
			"\tldp\tx29, x30, [sp], %"PRIu64"\n",
			o
		);
	else if (o - 16 <= 4095)
		fprintf(e->f,
			"\tldp\tx29, x30, [sp], 16\n"
			"\tadd\tsp, sp, #%"PRIu64"\n",
			o - 16
		);
	else if (o - 16 <= 65535)
		fprintf(e->f,
			"\tldp\tx29, x30, [sp], 16\n"
			"\tmov\tx16, #%"PRIu64"\n"
			"\tadd\tsp, sp, x16\n",
			o - 16
		);
	else
		fprintf(e->f,
			"\tldp\tx29, x30, [sp], 16\n"
			"\tmov\tx16, #%"PRIu64"\n"
			"\tmovk\tx16, #%"PRIu64", lsl #16\n"
			"\tadd\tsp, sp, x16\n",
			(o - 16) & 0xFFFF, (o - 16) >> 16
		);
}

void
arm64_emitfn(Fn *fn, FILE *out)
{
	static char *ctoa[][2] = {
	#define X(c, s, n) [c] = {s, n},
		CMP(X)
	#undef X
	};
	static THREAD int id0;
	int s, n, c, lbl, far, *r;
	Blk *b, *s1, *s2, *t, *prev_blk = 0;
	Ins *i;
	E *e;
	TailPlan tp = {0};
	TailCost tc;
	uchar *tbzp;
	Ins *carry = 0, *carry_cmp = 0;

	if (objmode) {
		arm64_encfn(fn);
		return;
	}
	e = &(E){.f = out, .fn = fn};
	uint64_t *gpr_out = arm64_compute_gpr_out(fn);
	/* past this bound a conditional branch may not reach */
	far = arm64_est_fn_bytes(fn) >= 983040u;
	tbzp = arm64_tbz_plan(fn);
	if (T.apple || T.windows)
		e->fn->lnk.align = 4;
	emitfnlnk(e->fn->name, &e->fn->lnk, e->f);
	framelayout(e);
	arm64_notestores(fn, e->padding);
	if (T.windows) {
		winprologue(e);
		goto Body;
	}
	arm64_tailcost(fn, e->frame, &tc);
	qbe_tailplan(fn, &tp, &tc);
	e->frameless = arm64_frameless(fn, e->frame, &tp);
	/* bti c: Linux enforces BTI on the pages of a binary marked for it;
	 * Apple platforms never do, so their functions start without it */
	if (!T.apple)
		fputs("\thint\t#34\n", e->f);
	if (e->frameless)
		goto Body;

	if (e->fn->vararg && !T.apple) {
		for (n=7; n>=0; n--)
			fprintf(e->f, "\tstr\tq%d, [sp, -16]!\n", n);
		for (n=7; n>=0; n-=2)
			fprintf(e->f, "\tstp\tx%d, x%d, [sp, -16]!\n", n-1, n);
	}

	if (e->frame + 16 <= 512)
		fprintf(e->f,
			"\tstp\tx29, x30, [sp, -%"PRIu64"]!\n",
			e->frame + 16
		);
	else if (e->frame <= 4095)
		fprintf(e->f,
			"\tsub\tsp, sp, #%"PRIu64"\n"
			"\tstp\tx29, x30, [sp, -16]!\n",
			e->frame
		);
	else if (e->frame <= 65535)
		fprintf(e->f,
			"\tmov\tx16, #%"PRIu64"\n"
			"\tsub\tsp, sp, x16\n"
			"\tstp\tx29, x30, [sp, -16]!\n",
			e->frame
		);
	else
		fprintf(e->f,
			"\tmov\tx16, #%"PRIu64"\n"
			"\tmovk\tx16, #%"PRIu64", lsl #16\n"
			"\tsub\tsp, sp, x16\n"
			"\tstp\tx29, x30, [sp, -16]!\n",
			e->frame & 0xFFFF, e->frame >> 16
		);
	fputs("\tmov\tx29, sp\n", e->f);
	s = (e->frame - e->padding) / 4;
	{
		int saved[NCLR], nsaved = 0;
		for (r=arm64_rclob; *r>=0; r++)
			if (e->fn->reg & BIT(*r))
				saved[nsaved++] = *r;
		for (int k = 0; k < nsaved; ) {
			int r0 = saved[k];
			if (k + 1 < nsaved && (r0 >= V0) == (saved[k + 1] >= V0)) {
				int r1 = saved[k + 1];
				int s1 = s - 4;
				uint64_t lo = slot(SLOT(s1), e);
				if ((lo & 7) == 0 && lo <= 504) {
					int cls = r0 >= V0 ? Kd : Kl;
					char rn1[4], rn0[4];
					strcpy(rn1, rname(r1, cls));
					strcpy(rn0, rname(r0, cls));
					fprintf(e->f, "\tstp\t%s, %s, [x29, #%"PRIu64"]\n", rn1, rn0, lo);
					s = s1;
					k += 2;
					continue;
				}
			}
			s -= 2;
			i = &(Ins){.arg = {TMP(r0), SLOT(s)}};
			i->op = r0 >= V0 ? Ostored : Ostorel;
			emitins(i, e);
			k++;
		}
	}

Body:
	for (lbl=0, b=e->fn->start; b; b=b->link) {
		uint64_t live_out = gpr_out[b->id];
		Ins *cbz_ins = arm64_can_fuse_cbz(b, e->fn);
		Ins *flag_ins = arm64_can_fuse_flag_cbz(b, cbz_ins, live_out);
		uint tbz_bit = 0;
		int tbz = 0;
		uint32_t w32_mask = 0;
		if (!cbz_ins && tbzp && tbzp[b->id]) {
			/* the bit test goes into the branch like cbz's compare */
			cbz_ins = arm64_tbz_ins(b, e->fn, &tbz_bit);
			tbz = cbz_ins != 0;
		}
		Ins *tail = tp.tc ? tp.tc[b->id] : 0;
		/* a move carried in from the block falling into this one */
		Ins *mov64 = b->npred > 1 ? 0 : carry;
		carry = 0;
		if (tp.dead && tp.dead[b->id]) {
			/* empty return block only tail calls led to */
			lbl = 1;
			carry_cmp = 0;
			continue;
		}
		if (lbl || b->npred > 1)
			fprintf(e->f, "%s%d:\n", T.asloc, id0+b->id);
		Ins *last_cmp = (!lbl && b->npred == 1 && b->pred[0] == prev_blk)
			? carry_cmp : 0;
		carry_cmp = 0;
		prev_blk = b;
		for (i=b->ins; i!=&b->ins[b->nins]; i++) {
			if (i == cbz_ins || i == flag_ins || i == tail) {
				w32_mask = 0;
				last_cmp = 0;
				continue;
			}
			if (arm64_moveback(b->ins, i, mov64)) {
				continue;
			}
			if (i->op == Oextuw && req(i->to, i->arg[0])
			&& isreg(i->to) && i->to.val >= R0 && i->to.val <= LR && (w32_mask & W32BIT(i->to.val)))
				continue;
			ArmUbfx ub;
			if ((i->op == Oshr || i->op == Oand) && i+1 < b->ins+b->nins && i+1 != cbz_ins
			&& i+1 != flag_ins && i+1 != tail
			&& arm64_ubfx(fn, i, i+1, b->ins+b->nins, live_out, &ub)) {
				uint32_t bit = W32BIT(i[1].to.val);
				char rd[4];
				strcpy(rd, rname(i[1].to.val, i->cls));
				fprintf(e->f, "\tubfx\t%s, %s, #%u, #%u\n", rd,
					rname(i->arg[0].val, i->cls), ub.lsb, ub.width);
				w32_mask = ub.width <= 32 ? w32_mask | bit : w32_mask & ~bit;
				if (last_cmp && arm64_clobbers_cmp(i+1, last_cmp))
					last_cmp = 0;
				i++;
				continue;
			}
			ArmPageoffLs pl;
			if (i->op == Ocopy && i + 1 < &b->ins[b->nins]
			&& i + 1 != cbz_ins && i + 1 != flag_ins && i + 1 != tail
			&& arm64_pageoff_ls(fn, i, i+1, &b->ins[b->nins], live_out, &pl)) {
				emit_pageoff_ls(e->f, &pl);
				w32_mask = arm64_w32_mask(i+1, arm64_w32_mask(i, w32_mask));
				if (last_cmp && (arm64_clobbers_cmp(i, last_cmp) || arm64_clobbers_cmp(i+1, last_cmp)))
					last_cmp = 0;
				i++;
				continue;
			}
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins
			&& i->op == Omul && KBASE(i->cls) == 0
			&& isreg(i->to) && isreg(i->arg[0]) && isreg(i->arg[1])) {
				Ins *i1 = i + 1;
				if (i1->cls == i->cls && isreg(i1->to)
				&& (req(i1->to, i->to) || arm64_reg_dead_after(fn, i1 + 1, &b->ins[b->nins], i->to, live_out))) {
					if (i1->op == Osub && isreg(i1->arg[0])
					&& req(i1->arg[1], i->to) && !req(i1->arg[0], i->to)) {
						char rd[4], rn[4], rm[4], ra[4];
						strcpy(rd, rname(i1->to.val, i1->cls));
						strcpy(rn, rname(i->arg[0].val, i->cls));
						strcpy(rm, rname(i->arg[1].val, i->cls));
						strcpy(ra, rname(i1->arg[0].val, i->cls));
						fprintf(e->f, "\tmsub\t%s, %s, %s, %s\n", rd, rn, rm, ra);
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
						char rd[4], rn[4], rm[4], ra[4];
						strcpy(rd, rname(i1->to.val, i1->cls));
						strcpy(rn, rname(i->arg[0].val, i->cls));
						strcpy(rm, rname(i->arg[1].val, i->cls));
						strcpy(ra, rname(ra_ref.val, i->cls));
						fprintf(e->f, "\tmadd\t%s, %s, %s, %s\n", rd, rn, rm, ra);
						w32_mask = arm64_w32_mask(i1, w32_mask);
						if (last_cmp && arm64_clobbers_cmp(i1, last_cmp))
							last_cmp = 0;
						i++;
						continue;
					}
				}
			}
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins
			&& (i->op == Oshl || i->op == Oshr || i->op == Osar || i->op == Orotr) && KBASE(i->cls) == 0
			&& isreg(i->to) && isreg(i->arg[0]) && i->arg[0].val != SP
			&& rtype(i->arg[1]) == RCon) {
				Con *sc = &fn->con[i->arg[1].val];
				if (sc->type == CBits) {
					uint maxsh = (i->cls == Kl) ? 63u : 31u;
					uint sh = (uint)sc->bits.i & maxsh;
					const char *shname = (i->op == Oshl) ? "lsl"
						: (i->op == Oshr ? "lsr" : i->op == Osar ? "asr" : "ror");
					Ins *i1 = i + 1;
					if (sh >= 1 && i1->cls == i->cls && isreg(i1->to) && i1->to.val != SP
					&& (req(i1->to, i->to) || arm64_reg_dead_after(fn, i1 + 1, &b->ins[b->nins], i->to, live_out))) {
						const char *opname =
							i1->op == Oadd && i->op != Orotr ? "add" :
							i1->op == Osub && i->op != Orotr ? "sub" :
							i1->op == Oand ? "and" :
							i1->op == Oor ? "orr" :
							i1->op == Oxor ? "eor" :
							i1->op == Oxandn ? "bic" : 0;
						Ref ra_ref =
							i1->op == Oxandn ? (req(i1->arg[0], i->to) ? i1->arg[1] : R)
							: req(i1->arg[1], i->to) ? i1->arg[0]
							: i1->op != Osub && req(i1->arg[0], i->to) ? i1->arg[1] : R;
						if (opname && isreg(ra_ref)
						&& ra_ref.val != SP && !req(ra_ref, i->to)) {
							char rd[4], rbase[4], rsh[4];
							strcpy(rd, rname(i1->to.val, i1->cls));
							strcpy(rbase, rname(ra_ref.val, i->cls));
							strcpy(rsh, rname(i->arg[0].val, i->cls));
							fprintf(e->f, "\t%s\t%s, %s, %s, %s #%u\n", opname, rd, rbase, rsh, shname, sh);
							w32_mask = arm64_w32_mask(i1, w32_mask);
							if (last_cmp && arm64_clobbers_cmp(i1, last_cmp))
								last_cmp = 0;
							i++;
							continue;
						}
					}
				}
			}
			ArmSlotPair pair;
			if (i+1 < b->ins+b->nins && i+1 != cbz_ins && i+1 != flag_ins
			&& arm64_slotpair(i, e->padding, &pair)
			&& (!pair.load || arm64_loadspair(FP, 4 * (int64_t)rsval(pair.slot),
				KWIDE(pair.cls) ? 8 : 4))) {
				char lo[8], hi[8];
				assert(pair.offset == slot(pair.slot, e));
				strcpy(lo, pair_rname(pair.lo, pair.cls));
				strcpy(hi, pair_rname(pair.hi, pair.cls));
				fprintf(e->f, "\t%s\t%s, %s, [x29, #%u]\n",
					pair.load ? "ldp" : "stp", lo, hi, pair.offset);
				w32_mask = arm64_w32_mask(i+1, arm64_w32_mask(i, w32_mask));
				if (last_cmp && (arm64_clobbers_cmp(i, last_cmp) || arm64_clobbers_cmp(i+1, last_cmp)))
					last_cmp = 0;
				i++;
				continue;
			}
			/* Pair adjacent 64-bit or 32-bit loads/stores into ldp/stp */
			if (i + 1 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 1 != flag_ins) {
				Ins *i1 = i + 1;
				int b0, b1;
				int64_t o0, o1;
				int c0 = i->op == Oloaduw ? Kw : (i->op == Oload ? i->cls : -1);
				int c1 = i1->op == Oloaduw ? Kw : (i1->op == Oload ? i1->cls : -1);
				if (c0 >= 0 && c0 == c1
				&& (c0 == Kl || c0 == Kd || c0 == Kw || c0 == Ks)
				&& isreg(i->to) && isreg(i1->to)
				&& i->to.val != SP && i1->to.val != SP
				&& i->to.val != i1->to.val
				&& arm64_mem_base_off(i->arg[0], fn, &b0, &o0)
				&& arm64_mem_base_off(i1->arg[0], fn, &b1, &o1)
				&& b0 == b1 && i->to.val != b0) {
					int64_t step = (c0 == Kl || c0 == Kd) ? 8 : 4;
					int64_t mino = (step == 8) ? -512 : -256;
					int64_t maxo = (step == 8) ? 504 : 252;
					int asc = (o0 >= mino && o0 <= maxo && o1 == o0 + step);
					int desc = (o1 >= mino && o1 <= maxo && o0 == o1 + step);
					if (asc || desc) {
						int64_t lo_off = desc ? o1 : o0;
						if ((lo_off & (step - 1)) == 0
						&& arm64_loadspair(b0, lo_off, (int)step)) {
							int r_lo = desc ? i1->to.val : i->to.val;
							int r_hi = desc ? i->to.val : i1->to.val;
							char r1[8], r2[8], rb[8];
							strcpy(r1, rname(r_lo, c0));
							strcpy(r2, rname(r_hi, c0));
							strcpy(rb, rname(b0, Kl));
							if (lo_off == 0)
								fprintf(e->f, "\tldp\t%s, %s, [%s]\n", r1, r2, rb);
							else
								fprintf(e->f, "\tldp\t%s, %s, [%s, #%"PRIi64"]\n", r1, r2, rb, lo_off);
							w32_mask = arm64_w32_mask(i+1, arm64_w32_mask(i, w32_mask));
							if (last_cmp && (arm64_clobbers_cmp(i, last_cmp) || arm64_clobbers_cmp(i+1, last_cmp)))
								last_cmp = 0;
							i++;
							continue;
						}
					}
				}
				if ((i->op == Ostorel || i->op == Ostored || i->op == Ostorew || i->op == Ostores)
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
						int64_t step = (i->op == Ostorel || i->op == Ostored) ? 8 : 4;
						int64_t mino = (step == 8) ? -512 : -256;
						int64_t maxo = (step == 8) ? 504 : 252;
						int asc = (o0 >= mino && o0 <= maxo && o1 == o0 + step);
						int desc = (o1 >= mino && o1 <= maxo && o0 == o1 + step);
						if (asc || desc) {
							int64_t lo_off = desc ? o1 : o0;
							if ((lo_off & (step - 1)) == 0) {
								int sc = (i->op == Ostored) ? Kd : (i->op == Ostorel ? Kl : (i->op == Ostores ? Ks : Kw));
								int r_lo = desc ? v1 : v0;
								int r_hi = desc ? v0 : v1;
								char r1[8], r2[8], rb[8];
								strcpy(r1, pair_rname(r_lo, sc));
								strcpy(r2, pair_rname(r_hi, sc));
								strcpy(rb, rname(b0, Kl));
								if (lo_off == 0)
									fprintf(e->f, "\tstp\t%s, %s, [%s]\n", r1, r2, rb);
								else
									fprintf(e->f, "\tstp\t%s, %s, [%s, #%"PRIi64"]\n", r1, r2, rb, lo_off);
								i++;
								continue;
							}
						}
					}
				}
			}
			if (i + 2 < &b->ins[b->nins] && i + 1 != cbz_ins && i + 2 != cbz_ins
			&& i + 1 != flag_ins && i + 2 != flag_ins
			&& i->op == Oadd && KBASE(i->cls) == 0
			&& isreg(i->to) && i->to.val != SP) {
				Ref ra = R;
				int is_inc1 = 0;
				if (isreg(i->arg[0]) && i->arg[0].val != SP && !req(i->arg[0], i->to)
				&& rtype(i->arg[1]) == RCon) {
					Con *ac = &fn->con[i->arg[1].val];
					if (ac->type == CBits && ac->bits.i == 1) {
						ra = i->arg[0];
						is_inc1 = 1;
					}
				} else if (isreg(i->arg[1]) && i->arg[1].val != SP && !req(i->arg[1], i->to)
				&& rtype(i->arg[0]) == RCon) {
					Con *ac = &fn->con[i->arg[0].val];
					if (ac->type == CBits && ac->bits.i == 1) {
						ra = i->arg[1];
						is_inc1 = 1;
					}
				}
				if (is_inc1) {
					Ins *i1 = i + 1;
					Ins *i2 = i + 2;
					if ((i1->op == Oacmp || i1->op == Oacmpsx || i1->op == Oacmn || i1->op == Oatst || i1->op == Oafcmp)
					&& !req(i1->arg[0], i->to) && !req(i1->arg[1], i->to)
					&& isxsel(i2->op) && i2->cls == i->cls && req(i2->to, ra)
					&& arm64_reg_dead_after(fn, i2 + 1, &b->ins[b->nins], i->to, live_out)) {
						int inv = -1;
						if (req(i2->arg[0], i->to) && req(i2->arg[1], ra))
							inv = 0;
						else if (req(i2->arg[0], ra) && req(i2->arg[1], i->to))
							inv = 1;
						if (inv >= 0) {
							char rbuf[4];
							int cc_idx = (int)i2->op - Oxsel;
							if (!last_cmp || !arm64_samecmp(fn, last_cmp, i1)) {
								Ins ctmp = *i1;
								emitins(&ctmp, e);
							}
							strcpy(rbuf, rname(ra.val, i2->cls));
							fprintf(e->f, "\tcinc\t%s, %s, %s\n", rbuf, rbuf, ctoa[cc_idx][inv]);
							w32_mask = arm64_w32_mask(i2, w32_mask);
							last_cmp = arm64_clobbers_cmp(i2, i1) ? 0 : i1;
							i += 2;
							continue;
						}
					}
				}
			}
			if (b->jmp.type == Jtail && i == lastcall(b))
				break;
			if (arm64_iscmp(i->op)) {
				if (last_cmp && arm64_samecmp(fn, last_cmp, i))
					continue;
				last_cmp = i;
			} else if (last_cmp && arm64_clobbers_cmp(i, last_cmp)) {
				last_cmp = 0;
			}
			uint32_t next_w32 = arm64_w32_mask(i, w32_mask);
			Ins tmp = *i;
			emitins(&tmp, e);
			w32_mask = next_w32;
			if (i->op != Onop && i->op != Odbgloc)
				mov64 = arm64_gpcopy(i) ? i : 0;
		}
		lbl = 1;
		if (tail) {
			/* direct tail call: pop the frame, then jump */
			char *l = str(fn->con[tail->arg[0].val].sym.id);
			epilogue(e);
			fprintf(e->f, "\tb\t%s%s\n",
				l[0] == '"' ? "" : T.assym, l);
			continue;
		}
		switch (b->jmp.type) {
		case Jhlt:
			fprintf(e->f, "\tbrk\t#1000\n");
			break;
		case Jret0:
			if (T.windows) {
				winepilogue(e);
				break;
			}
			epilogue(e);
			fprintf(e->f, "\tret\n");
			break;
		case Jtail:
			i = lastcall(b);
			if (rtype(i->arg[0]) != RCon)
				fprintf(e->f, "\tmov\tx17, %s\n",
					rname(i->arg[0].val, Kl));
			epilogue(e);
			if (rtype(i->arg[0]) == RCon) {
				char *l = str(fn->con[i->arg[0].val].sym.id);
				fprintf(e->f, "\tb\t%s%s\n",
					l[0] == '"' ? "" : T.assym, l);
			} else
				fprintf(e->f, "\tbr\tx17\n");
			break;
		case Jjmp: {
			Blk *ht = !far ? qbe_threaded_jtbl_target(b, fn) : 0;
			if (ht) {
				for (uint hn = 0; hn < ht->nins; hn++) {
					if (ht->ins[hn].op == Onop || ht->ins[hn].op == Odbgloc)
						continue;
					Ins tmp = ht->ins[hn];
					emitins(&tmp, e);
				}
				arm64_emit_jtbl(ht, id0, far, e, 0);
				break;
			}
			if (b->s1 != b->link)
				fprintf(e->f,
					"\tb\t%s%d\n",
					T.asloc, id0+b->s1->id
				);
			else {
				lbl = 0;
				carry = arm64_lastcopy(b->ins, &b->ins[b->nins], mov64);
				carry_cmp = last_cmp;
			}
			break;
		}
		case Jjtbl:
			arm64_emit_jtbl(b, id0, far, e, !b->jtbl_owner || far);
			break;
		default:
			c = b->jmp.type - Jjf;
			if (c < 0 || c > NCmp)
				die("unhandled jump %d", b->jmp.type);
			s1 = b->s1;
			s2 = b->s2;
			if (b->link == s2
			|| (b->link != s1 && prefer_cond(b, s1, s2))) {
				t = s1;
				s1 = s2;
				s2 = t;
				n = 0;
			} else
				n = 1;
			if (flag_ins) {
				int fc = flag_ins->op - Oflag;
				int fn_inv = (c == Cieq) ? (n ^ 1) : n;
				if (!far) {
					fprintf(e->f,
						"\tb%s\t%s%d\n",
						ctoa[fc][fn_inv], T.asloc, id0+s2->id
					);
				} else {
					fprintf(e->f,
						"\tb%s\t1f\n"
						"\tb\t%s%d\n"
						"1:\n",
						ctoa[fc][fn_inv ^ 1],
						T.asloc, id0+s2->id
					);
				}
			} else if (tbz) {
				fprintf(e->f,
					"\t%s\t%s, #%u, %s%d\n",
					(c == Cine || c == Cislt) ^ n ? "tbnz" : "tbz",
					rname(cbz_ins->arg[0].val, tbz_bit >= 32 ? Kl : Kw),
					tbz_bit, T.asloc, id0+s2->id
				);
			} else if (cbz_ins) {
				int is_nz = (c == Cine) ^ n;
				if (!far) {
					fprintf(e->f,
						"\t%s\t%s, %s%d\n",
						is_nz ? "cbnz" : "cbz",
						rname(cbz_ins->arg[0].val, cbz_ins->cls),
						T.asloc, id0+s2->id
					);
				} else {
					fprintf(e->f,
						"\t%s\t%s, 1f\n"
						"\tb\t%s%d\n"
						"1:\n",
						is_nz ? "cbz" : "cbnz",
						rname(cbz_ins->arg[0].val, cbz_ins->cls),
						T.asloc, id0+s2->id
					);
				}
			} else {
				if (!far) {
					fprintf(e->f,
						"\tb%s\t%s%d\n",
						ctoa[c][n], T.asloc, id0+s2->id
					);
				} else {
					fprintf(e->f,
						"\tb%s\t1f\n"
						"\tb\t%s%d\n"
						"1:\n",
						ctoa[c][n ^ 1],
						T.asloc, id0+s2->id
					);
				}
			}
			if (s1 != b->link)
				fprintf(e->f,
					"\tb\t%s%d\n",
					T.asloc, id0+s1->id
				);
			else {
				lbl = 0;
				carry_cmp = last_cmp;
			}
			break;
		}
	}
	id0 += e->fn->nblk;
	if (!T.apple && !T.windows)
		elf_emitfnfin(fn->name, out);
}
