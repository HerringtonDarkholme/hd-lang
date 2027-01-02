#include "all.h"
#include <stdarg.h>

enum {
	Ksb = NCls, /* matches Oarg/Opar/Jret */
	Kub,
	Ksh,
	Kuh,
	Kc,
	K0,

	Ke = -2, /* erroneous mode */
	Km = Kl, /* memory pointer */
};

Op optab[NOp] = {
#undef F
#define F(cf, hi, id, co, as, im, ic, lg, cv, pn) \
	.canfold = cf, \
	.hasid = hi, .idval = id, \
	.commutes = co, .assoc = as, \
	.idemp = im, \
	.cmpeqwl = ic, .cmplgtewl = lg, .eqval = cv, \
	.pinned = pn
#define O(op, k, flags) [O##op]={.name = #op, .argcls = k, flags},
	#include "ops.h"
#undef F
};

typedef enum {
	PXXX,
	PLbl,
	PPhi,
	PIns,
	PEnd,
} PState;

enum Token {
	Txxx = 0,

	/* aliases */
	Tloadw = NPubOp,
	Tloadl,
	Tloads,
	Tloadd,
	Tloadv,
	Talloc1,
	Talloc2,

	Tblit,
	Tcall,
	Tenv,
	Tphi,
	Tjmp,
	Tjnz,
	Tjtbl,
	Tret,
	Thlt,
	Texport,
	Tthread,
	Tcontext,
	Textern,
	Tcommon,
	Tfunc,
	Ttype,
	Tdata,
	Tsection,
	Talign,
	Tdbgfile,
	Tl,
	Tw,
	Tsh,
	Tuh,
	Th,
	Tsb,
	Tub,
	Tb,
	Td,
	Ts,
	Tv,
	Tz,

	Tint,
	Tflts,
	Tfltd,
	Tvec,
	Ttmp,
	Tlbl,
	Tglo,
	Ttyp,
	Tstr,

	Tplus,
	Teq,
	Tcomma,
	Tlparen,
	Trparen,
	Tlbrace,
	Trbrace,
	Tnl,
	Tdots,
	Teof,

	Ntok
};

static char *kwmap[Ntok] = {
	[Tloadw] = "loadw",
	[Tloadl] = "loadl",
	[Tloads] = "loads",
	[Tloadd] = "loadd",
	[Tloadv] = "loadv",
	[Talloc1] = "alloc1",
	[Talloc2] = "alloc2",
	[Tblit] = "blit",
	[Tcall] = "call",
	[Tenv] = "env",
	[Tphi] = "phi",
	[Tjmp] = "jmp",
	[Tjnz] = "jnz",
	[Tjtbl] = "jtbl",
	[Tret] = "ret",
	[Thlt] = "hlt",
	[Texport] = "export",
	[Tthread] = "thread",
	[Tcontext] = "context",
	[Textern] = "extern",
	[Tcommon] = "common",
	[Tfunc] = "function",
	[Ttype] = "type",
	[Tdata] = "data",
	[Tsection] = "section",
	[Talign] = "align",
	[Tdbgfile] = "dbgfile",
	[Tsb] = "sb",
	[Tub] = "ub",
	[Tsh] = "sh",
	[Tuh] = "uh",
	[Tb] = "b",
	[Th] = "h",
	[Tw] = "w",
	[Tl] = "l",
	[Ts] = "s",
	[Td] = "d",
	[Tv] = "v",
	[Tz] = "z",
	[Tdots] = "...",
};

enum {
	NPred = 63,

	TMask = 16383, /* for temps hash */
	BMask = 8191, /* for blocks hash */

	K = 362117, /* found by tools/lexh.c */
	M = 19,
};

static THREAD ushort *lexh;
static THREAD char *inptr; /* the next character, a 0 ends the input */
static THREAD char *inpath;
static THREAD int thead;
static THREAD struct {
	char chr;
	double fltd;
	float flts;
	int64_t num;
	int64_t hi; /* with num, a vector */
	char *str;
} tokval;
static THREAD int lnum;

static THREAD Fn *curf;
static THREAD int *tmph;
static THREAD int tmphcap;
static THREAD Phi **plink;
static THREAD Blk *curb;
static THREAD Blk **blink;
static THREAD Blk **blkh;
static THREAD int nblk;
static THREAD int rcls;
static THREAD uint ntyp;

int
parsepos(char **path)
{
	int n;

	if ((n = wordspos())) {
		*path = "word";
		return n;
	}
	*path = inpath;
	return lnum;
}

static char *
kw(int t)
{
	return t < NPubOp ? optab[t].name : kwmap[t];
}

static void
lexinit()
{
	int i;
	long h;

	if (lexh)
		return;
	lexh = emalloc((1 << (32-M)) * sizeof lexh[0]);
	assert(Ntok <= USHRT_MAX);
	for (i=0; i<Ntok; ++i)
		if (kw(i)) {
			h = hash(kw(i))*K >> M;
			assert(lexh[h] == Txxx);
			lexh[h] = i;
		}
}

static int64_t
getint()
{
	uint64_t n;
	int c, m;

	n = 0;
	c = *inptr++;
	m = (c == '-');
	if (m) {
		c = *inptr++;
		if (!isdigit(c))
			err("integer expected");
	}
	do {
		n = 10*n + (c - '0');
		c = *inptr++;
	} while (isdigit(c));
	inptr--;
	if (m)
		n = 1 + ~n;
	return *(int64_t *)&n;
}

static int
lex()
{
	int c, i, esc;
	int t;
	char *end;

	do
		c = (uchar)*inptr++;
	while (isblank(c));
	t = Txxx;
	tokval.chr = c;
	switch (c) {
	case 0:
		inptr--;
		return Teof;
	case ',':
		return Tcomma;
	case '(':
		return Tlparen;
	case ')':
		return Trparen;
	case '{':
		return Tlbrace;
	case '}':
		return Trbrace;
	case '=':
		return Teq;
	case '+':
		return Tplus;
	case 's':
		if (*inptr != '_')
			break;
		tokval.flts = strtof(inptr+1, &end);
		if (end == inptr+1)
			break;
		inptr = end;
		return Tflts;
	case 'd':
		if (*inptr != '_')
			break;
		tokval.fltd = strtod(inptr+1, &end);
		if (end == inptr+1)
			break;
		inptr = end;
		return Tfltd;
	case 'v':
		if (*inptr != '_')
			break;
		tokval.num = strtoll(inptr+1, &end, 10);
		if (end == inptr+1 || *end != '_')
			break;
		inptr = end+1;
		tokval.hi = strtoll(inptr, &end, 10);
		if (end == inptr)
			break;
		inptr = end;
		return Tvec;
	case '%':
		t = Ttmp;
		c = (uchar)*inptr++;
		goto Alpha;
	case '@':
		t = Tlbl;
		c = (uchar)*inptr++;
		goto Alpha;
	case '$':
		t = Tglo;
		if ((c = (uchar)*inptr++) == '"')
			goto Quoted;
		goto Alpha;
	case ':':
		t = Ttyp;
		c = (uchar)*inptr++;
		goto Alpha;
	case '#':
		while (*inptr && *inptr != '\n')
			inptr++;
		if (*inptr)
			inptr++;
		/* fall through */
	case '\n':
		lnum++;
		return Tnl;
	}
	if (isdigit(c) || c == '-') {
		inptr--;
		tokval.num = getint();
		return Tint;
	}
	if (c == '"') {
		t = Tstr;
	Quoted:
		tokval.str[0] = c;
		esc = 0;
		for (i=1;; i++) {
			c = *inptr++;
			if (c == 0)
				err("unterminated string");
			vgrow(&tokval.str, i+2);
			tokval.str[i] = c;
			if (c == '"' && !esc) {
				tokval.str[i+1] = 0;
				return t;
			}
			esc = (c == '\\' && !esc);
		}
	}
Alpha:
	if (!isalpha(c) && c != '.' && c != '_')
		err("invalid character %c (%d)", c, c);
	i = 0;
	do {
		vgrow(&tokval.str, i+2);
		tokval.str[i++] = c;
		c = (uchar)*inptr++;
	} while (isalpha(c) || c == '$' || c == '.' || c == '_' || isdigit(c));
	tokval.str[i] = 0;
	inptr--;
	if (t != Txxx) {
		return t;
	}
	t = lexh[hash(tokval.str)*K >> M];
	if (t == Txxx || strcmp(kw(t), tokval.str) != 0) {
		err("unknown keyword %s", tokval.str);
		return Txxx;
	}
	return t;
}

static int
peek()
{
	if (thead == Txxx)
		thead = lex();
	return thead;
}

static int
next()
{
	int t;

	t = peek();
	thead = Txxx;
	return t;
}

static int
nextnl()
{
	int t;

	while ((t = next()) == Tnl)
		;
	return t;
}

static void
expect(int t)
{
	static char *ttoa[] = {
		[Tlbl] = "label",
		[Tcomma] = ",",
		[Teq] = "=",
		[Tnl] = "newline",
		[Tlparen] = "(",
		[Trparen] = ")",
		[Tlbrace] = "{",
		[Trbrace] = "}",
		[Teof] = 0,
	};
	char buf[128], *s1, *s2;
	int t1;

	t1 = next();
	if (t == t1)
		return;
	s1 = ttoa[t] ? ttoa[t] : "??";
	s2 = ttoa[t1] ? ttoa[t1] : "??";
	sprintf(buf, "%s expected, got %s instead", s1, s2);
	err(buf);
}

static Ref
tmpref()
{
	int t, i;

	if (tmphcap/2 <= curf->ntmp-Tmp0) {
		free(tmph);
		tmphcap = tmphcap ? tmphcap*2 : TMask+1;
		tmph = emalloc(tmphcap * sizeof tmph[0]);
		for (t=Tmp0; t<curf->ntmp; t++) {
			i = hash(curf->tmp[t].name) & (tmphcap-1);
			for (; tmph[i]; i=(i+1) & (tmphcap-1))
				;
			tmph[i] = t;
		}
	}
	i = hash(tokval.str) & (tmphcap-1);
	for (; tmph[i]; i=(i+1) & (tmphcap-1)) {
		t = tmph[i];
		if (strcmp(curf->tmp[t].name, tokval.str) == 0)
			return TMP(t);
	}
	t = curf->ntmp;
	tmph[i] = t;
	newtmp(0, Kx, curf);
	curf->tmp[t].name = strf(PFn, "%s", tokval.str);
	return TMP(t);
}

static Ref
parseref()
{
	Con c;
	int tok;

	memset(&c, 0, sizeof c);
	switch ((tok = next())) {
	case Ttmp:
		return tmpref();
	case Tint:
		c.type = CBits;
		c.bits.i = tokval.num;
		break;
	case Tflts:
		c.type = CBits;
		c.bits.s = tokval.flts;
		c.flt = 1;
		break;
	case Tvec:
		c.type = CVec;
		c.bits.i = tokval.num;
		c.hi = tokval.hi;
		break;
	case Tfltd:
		c.type = CBits;
		c.bits.d = tokval.fltd;
		c.flt = 2;
		break;
	default:
		for (;; tok=next()) {
			switch (tok) {
			case Textern:
				c.sym.type |= SExt;
				continue;
			case Tthread:
				c.sym.type |= SThr;
				continue;
			}
			break;
		}
		if (tok != Tglo)
			return R;
		/* fall through */
	case Tglo:
		c.type = CAddr;
		c.sym.id = intern(tokval.str);
		break;
	}
	return newcon(&c, curf);
}

static int
findtyp(int i)
{
	while (--i >= 0)
		if (strcmp(tokval.str, typ[i].name) == 0)
			return i;
	err("undefined type :%s", tokval.str);
}

static int
parsecls(int *tyn)
{
	switch (next()) {
	default:
		err("invalid class specifier");
	case Ttyp:
		*tyn = findtyp(ntyp);
		return Kc;
	case Tsb:
		return Ksb;
	case Tub:
		return Kub;
	case Tsh:
		return Ksh;
	case Tuh:
		return Kuh;
	case Tw:
		return Kw;
	case Tl:
		return Kl;
	case Ts:
		return Ks;
	case Td:
		return Kd;
	case Tv:
		return Kv;
	}
}

static int
parserefl(int arg)
{
	int k, ty, env, hasenv, vararg;
	Ref r;

	hasenv = 0;
	vararg = 0;
	expect(Tlparen);
	while (peek() != Trparen) {
		if (curi - insb >= NIns)
			err("too many instructions");
		if (!arg && vararg)
			err("no parameters allowed after '...'");
		switch (peek()) {
		case Tdots:
			if (vararg)
				err("only one '...' allowed");
			vararg = 1;
			if (arg) {
				*curi = (Ins){.op = Oargv};
				curi++;
			}
			next();
			goto Next;
		case Tenv:
			if (hasenv)
				err("only one environment allowed");
			hasenv = 1;
			env = 1;
			next();
			k = Kl;
			break;
		default:
			env = 0;
			k = parsecls(&ty);
			break;
		}
		r = parseref();
		if (req(r, R))
			err("invalid argument");
		if (!arg && rtype(r) != RTmp)
			err("invalid function parameter");
		if (env)
			if (arg)
				*curi = (Ins){.op = Oarge, .cls = k, .arg = {r}};
			else
				*curi = (Ins){.op = Opare, .cls = k, .to = r};
		else if (k == Kc)
			if (arg)
				*curi = (Ins){.op = Oargc, .cls = Kl, .arg = {TYPE(ty), r}};
			else
				*curi = (Ins){.op = Oparc, .cls = Kl, .to = r, .arg = {TYPE(ty)}};
		else if (k >= Ksb)
			if (arg)
				*curi = (Ins){.op = Oargsb+(k-Ksb), .cls = Kw, .arg = {r}};
			else
				*curi = (Ins){.op = Oparsb+(k-Ksb), .cls = Kw, .to = r};
		else
			if (arg)
				*curi = (Ins){.op = Oarg, .cls = k, .arg = {r}};
			else
				*curi = (Ins){.op = Opar, .cls = k, .to = r};
		curi++;
	Next:
		if (peek() == Trparen)
			break;
		expect(Tcomma);
	}
	expect(Trparen);
	return vararg;
}

static Blk *
findblk()
{
	Blk *b;
	uint32_t h;

	h = hash(tokval.str) & BMask;
	for (b=blkh[h]; b; b=b->dlink)
		if (strcmp(b->name, tokval.str) == 0)
			return b;
	b = newblk();
	b->id = nblk++;
	b->name = strf(PFn, "%s", tokval.str);
	b->dlink = blkh[h];
	blkh[h] = b;
	return b;
}

static void
closeblk()
{
	idup(curb, insb, curi-insb);
	blink = &curb->link;
	curi = insb;
}

/* the constants after an instruction's arguments: a lane, or the 16
 * bytes of a shuffle as two integers */
static uint
parseimm(int op, Ref *arg, int narg)
{
	uchar b[16];
	int64_t v[2];
	int i, n, nimm, lanes;

	if (isload(op) && narg == 2) {
		if (!isconbits(curf, arg[1], &v[0]) || v[0] & ~(int64_t)loadimms(op))
			err("%s takes no such constant", optab[op].name);
		arg[1] = R;
		return v[0];
	}
	lanes = immlanes(op);
	if (!lanes && op != Ovshuf)
		return 0;
	n = INRANGE(op, Ovget8s, Ovget64) ? 1 : 2;
	nimm = lanes ? 1 : 2;
	if (narg != n + nimm)
		err("%s takes %d constants", optab[op].name, nimm);
	for (i=0; i<nimm; i++) {
		if (!isconbits(curf, arg[n+i], &v[i]))
			err("%s takes a constant", optab[op].name);
		arg[n+i] = R;
	}
	if (lanes) {
		if (v[0] < 0 || v[0] >= lanes)
			err("invalid lane");
		return v[0];
	}
	for (i=0; i<16; i++) {
		b[i] = (uint64_t)v[i/8] >> i%8*8;
		if (b[i] > 31)
			err("invalid shuffle index");
	}
	return getshuf(b, curf);
}

static PState
parseline(PState ps)
{
	Ref arg[NPred] = {R};
	Blk *blk[NPred];
	Phi *phi;
	Ref r;
	Blk *b;
	Con *c;
	int t, op, i, k, ty;
	uint imm;
	char *s;

	imm = 0;
	t = nextnl();
	if (ps == PLbl && t != Tlbl && t != Trbrace)
		err("label or } expected");
	switch (t) {
	case Ttmp:
		r = tmpref();
		expect(Teq);
		k = parsecls(&ty);
		op = next();
		break;
	default:
		if (isstore(t) || INRANGE(t, Oatstore8, Oatstore64)) {
		case Tblit:
		case Oretval:
		case Tcall:
		case Ovastart:
			/* operations without result */
			r = R;
			k = Kw;
			op = t;
			break;
		}
		err("label, instruction or jump expected");
	case Trbrace:
		return PEnd;
	case Tlbl:
		b = findblk();
		if (curb && curb->jmp.type == Jxxx) {
			closeblk();
			curb->jmp.type = Jjmp;
			curb->s1 = b;
		}
		if (b->jmp.type != Jxxx)
			err("multiple definitions of block @%s", b->name);
		*blink = b;
		curb = b;
		plink = &curb->phi;
		expect(Tnl);
		return PPhi;
	case Tret:
		curb->jmp.type = Jretw + rcls;
		if (peek() == Tnl)
			curb->jmp.type = Jret0;
		else if (rcls != K0) {
			r = parseref();
			if (req(r, R))
				err("invalid return value");
			curb->jmp.arg = r;
		}
		goto Close;
	case Tjmp:
		curb->jmp.type = Jjmp;
		goto Jump;
	case Tjnz:
		curb->jmp.type = Jjnz;
		r = parseref();
		if (req(r, R))
			err("invalid argument for jnz jump");
		curb->jmp.arg = r;
		expect(Tcomma);
	Jump:
		expect(Tlbl);
		curb->s1 = findblk();
		if (curb->jmp.type != Jjmp) {
			expect(Tcomma);
			expect(Tlbl);
			curb->s2 = findblk();
		}
		if (curb->s1 == curf->start || curb->s2 == curf->start)
			err("invalid jump to the start block");
		goto Close;
	case Tjtbl:
		curb->jmp.type = Jjtbl;
		r = parseref();
		if (req(r, R))
			err("invalid argument for jtbl jump");
		curb->jmp.arg = r;
		curb->jtbl = vnew(0, sizeof curb->jtbl[0], PFn);
		for (i=-1; i<0 || peek()==Tcomma; i++) {
			expect(Tcomma);
			expect(Tlbl);
			b = findblk();
			if (b == curf->start)
				err("invalid jump to the start block");
			if (i < 0) {
				curb->s1 = b;
				continue;
			}
			vgrow(&curb->jtbl, i+1);
			curb->jtbl[i] = b;
		}
		if (i == 0)
			err("jtbl needs a target besides the default");
		curb->njtbl = i;
		goto Close;
	case Thlt:
		curb->jmp.type = Jhlt;
		/* a number says that no way leads here */
		if (peek() == Tint) {
			next();
			curb->never = 1;
		}
	Close:
		expect(Tnl);
		closeblk();
		return PLbl;
	case Odbgloc:
		op = t;
		k = Kw;
		r = R;
		expect(Tint);
		arg[0] = INT(tokval.num);
		if (arg[0].val != tokval.num)
			err("line number too big");
		if (peek() == Tcomma) {
			next();
			expect(Tint);
			arg[1] = INT(tokval.num);
			if (arg[1].val != tokval.num)
				err("column number too big");
		} else
			arg[1] = INT(0);
		goto Emit;
	}
	if (op == Oretval) {
		if (r.val || rtype(r) != rtype(R))
			err("retval has no result");
		k = parsecls(&ty);
		if (k > Kv)
			err("size class must be w, l, s, d, or v");
		arg[0] = parseref();
		expect(Tnl);
		goto Emit;
	}
	if (op == Tcall) {
		curf->leaf = 0;
		arg[0] = parseref();
		if (rtype(arg[0]) == RCon) {
			c = &curf->con[arg[0].val];
			if (c->type == CAddr) {
				/* f and a number is a function of hd: a w it
				 * returns comes with zeros above */
				s = str(c->sym.id);
				imm = s[0] == 'f' && isdigit((uchar)s[1]);
				if (strcmp(s, "memmove") == 0)
					imm = MoveCall;
			}
		}
		parserefl(1);
		op = Ocall;
		expect(Tnl);
		if (k == Kc) {
			k = Kl;
			arg[1] = TYPE(ty);
		}
		if (k >= Ksb)
			k = Kw;
		goto Emit;
	}
	if (op == Tloadw)
		op = Oloadsw;
	if (op >= Tloadl && op <= Tloadv)
		op = Oload;
	if (op == Talloc1 || op == Talloc2)
		op = Oalloc;
	if (op == Ovastart && !curf->vararg)
		err("cannot use vastart in non-variadic function");
	if (k >= Ksb)
		err("size class must be w, l, s, d, or v");
	i = 0;
	if (peek() != Tnl)
		for (;;) {
			if (i == NPred)
				err("too many arguments");
			if (op == Tphi) {
				expect(Tlbl);
				blk[i] = findblk();
			}
			arg[i] = parseref();
			if (req(arg[i], R))
				err("invalid instruction argument");
			i++;
			t = peek();
			if (t == Tnl)
				break;
			if (t != Tcomma)
				err(", or end of line expected");
			next();
		}
	next();
	switch (op) {
	case Tphi:
		if (ps != PPhi || curb == curf->start)
			err("unexpected phi instruction");
		phi = alloc(sizeof *phi);
		phi->to = r;
		phi->cls = k;
		phi->arg = vnew(i, sizeof arg[0], PFn);
		memcpy(phi->arg, arg, i * sizeof arg[0]);
		phi->blk = vnew(i, sizeof blk[0], PFn);
		memcpy(phi->blk, blk, i * sizeof blk[0]);
		phi->narg = i;
		*plink = phi;
		plink = &phi->link;
		return PPhi;
	case Tblit:
		if (curi - insb >= NIns-1)
			err("too many instructions");
		memset(curi, 0, 2 * sizeof(Ins));
		curi->op = Oblit0;
		curi->arg[0] = arg[0];
		curi->arg[1] = arg[1];
		curi++;
		if (rtype(arg[2]) != RCon)
			err("blit size must be constant");
		c = &curf->con[arg[2].val];
		r = INT(c->bits.i);
		if (c->type != CBits
		|| rsval(r) < 0
		|| rsval(r) != c->bits.i)
			err("invalid blit size");
		curi->op = Oblit1;
		curi->arg[0] = r;
		curi++;
		return PIns;
	default:
		if (op >= NPubOp)
			err("invalid instruction");
		if (iscas(op)) {
			if (i != 3)
				err("%s takes 3 arguments", optab[op].name);
			if (curi - insb >= NIns-1)
				err("too many instructions");
			*curi++ = (Ins){.op = Oatnew, .cls = k, .arg = {arg[1]}};
			arg[1] = arg[2];
		}
		imm = parseimm(op, arg, i);
	Emit:
		if (curi - insb >= NIns)
			err("too many instructions");
		curi->op = op;
		curi->cls = k;
		curi->imm = imm;
		curi->to = r;
		curi->arg[0] = arg[0];
		curi->arg[1] = arg[1];
		curi++;
		return PIns;
	}
}

static int
usecheck(Ref r, int k, Fn *fn)
{
	return rtype(r) != RTmp || fn->tmp[r.val].cls == k
		|| (fn->tmp[r.val].cls == Kl && k == Kw);
}

static void
typecheck(Fn *fn)
{
	Blk *b;
	Phi *p;
	Ins *i;
	uint n;
	int k;
	Tmp *t;
	Ref r;
	BSet pb[1], ppb[1];

	fillpreds(fn);
	bsinit(pb, fn->nblk);
	bsinit(ppb, fn->nblk);
	for (b=fn->start; b; b=b->link) {
		for (p=b->phi; p; p=p->link)
			fn->tmp[p->to.val].cls = p->cls;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (rtype(i->to) == RTmp) {
				t = &fn->tmp[i->to.val];
				if (clsmerge(&t->cls, i->cls))
					err("temporary %%%s is assigned with"
						" multiple types", t->name);
			}
	}
	for (b=fn->start; b; b=b->link) {
		if (b->phi) {
			bszero(pb);
			for (n=0; n<b->npred; n++)
				bsset(pb, b->pred[n]->id);
		}
		for (p=b->phi; p; p=p->link) {
			bszero(ppb);
			t = &fn->tmp[p->to.val];
			for (n=0; n<p->narg; n++) {
				k = t->cls;
				if (bshas(ppb, p->blk[n]->id))
					err("multiple entries for @%s in phi %%%s",
						p->blk[n]->name, t->name);
				if (!usecheck(p->arg[n], k, fn))
					err("invalid type for operand %%%s in phi %%%s",
						fn->tmp[p->arg[n].val].name, t->name);
				bsset(ppb, p->blk[n]->id);
			}
			if (!bsequal(pb, ppb))
				err("predecessors not matched in phi %%%s", t->name);
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			for (n=0; n<2; n++) {
				k = optab[i->op].argcls[n][i->cls];
				r = i->arg[n];
				t = &fn->tmp[r.val];
				if (k == Ke)
					err("invalid instruction type in %s",
						optab[i->op].name);
				if (rtype(r) == RType)
					continue;
				if (rtype(r) != -1 && k == Kx)
					err("no %s operand expected in %s",
						n == 1 ? "second" : "first",
						optab[i->op].name);
				if (rtype(r) == -1 && k != Kx)
					err("missing %s operand in %s",
						n == 1 ? "second" : "first",
						optab[i->op].name);
				if (!usecheck(r, k, fn))
					err("invalid type for %s operand %%%s in %s",
						n == 1 ? "second" : "first",
						t->name, optab[i->op].name);
			}
		r = b->jmp.arg;
		if (isret(b->jmp.type)) {
			if (b->jmp.type == Jretc)
				k = Kl;
			else if (b->jmp.type >= Jretsb)
				k = Kw;
			else
				k = b->jmp.type - Jretw;
			if (!usecheck(r, k, fn))
				goto JErr;
		}
		if ((b->jmp.type == Jjnz || b->jmp.type == Jjtbl)
		&& !usecheck(r, Kw, fn))
		JErr:
			err("invalid type for jump argument %%%s in block @%s",
				fn->tmp[r.val].name, b->name);
		if (b->s1 && b->s1->jmp.type == Jxxx)
			err("block @%s is used undefined", b->s1->name);
		if (b->s2 && b->s2->jmp.type == Jxxx)
			err("block @%s is used undefined", b->s2->name);
		for (n=0; n<b->njtbl; n++)
			if (b->jtbl[n]->jmp.type == Jxxx)
				err("block @%s is used undefined",
					b->jtbl[n]->name);
	}
}

Fn *
newfn(Lnk *lnk)
{
	Fn *fn;
	int i;

	if (!insb)
		insb = emalloc(NIns * sizeof insb[0]);
	curi = insb;
	fn = alloc(sizeof *fn);
	fn->ntmp = 0;
	fn->ncon = 2;
	fn->tmp = vnew(fn->ntmp, sizeof fn->tmp[0], PFn);
	fn->con = vnew(fn->ncon, sizeof fn->con[0], PFn);
	for (i=0; i<Tmp0; ++i)
		if (T.fpr0 <= i && i < T.fpr0 + T.nfpr)
			newtmp(0, Kd, fn);
		else
			newtmp(0, Kl, fn);
	fn->con[0].type = CBits;
	fn->con[0].bits.i = 0xdeaddead;  /* UNDEF */
	fn->con[1].type = CBits;
	fn->lnk = *lnk;
	fn->leaf = 1;
	fn->retty = Kx;
	return fn;
}

/* fn has its blocks, whose number is nblk */
void
fndone(Fn *fn)
{
	fn->mem = vnew(0, sizeof fn->mem[0], PFn);
	fn->nmem = 0;
	fn->rpo = vnew(fn->nblk, sizeof fn->rpo[0], PFn);
	typecheck(fn);
}

static Fn *
parsefn(Lnk *lnk)
{
	Blk *b;
	int i;
	PState ps;

	curb = 0;
	nblk = 0;
	curf = newfn(lnk);
	curf->context = lnk->context;
	blink = &curf->start;
	if (peek() != Tglo)
		rcls = parsecls(&curf->retty);
	else
		rcls = K0;
	if (next() != Tglo)
		err("function name expected");
	curf->name = strf(PFn, "%s", tokval.str);
	curf->id = intern(tokval.str);
	curf->vararg = parserefl(0);
	if (nextnl() != Tlbrace)
		err("function body must start with {");
	ps = PLbl;
	do
		ps = parseline(ps);
	while (ps != PEnd);
	if (!curb)
		err("empty function");
	if (curb->jmp.type == Jxxx)
		err("last block misses jump");
	curf->nblk = nblk;
	for (b=curf->start; b; b=b->link)
		b->dlink = 0; /* was trashed by findblk() */
	for (i=0; i<BMask+1; ++i)
		blkh[i] = 0;
	if (tmphcap)
		memset(tmph, 0, tmphcap * sizeof tmph[0]);
	fndone(curf);
	return curf;
}

static void
parsefields(Field *fld, Typ *ty, int t)
{
	Typ *ty1;
	int n, c, a, al, type;
	uint64_t sz, s;

	n = 0;
	sz = 0;
	al = ty->align;
	while (t != Trbrace) {
		ty1 = 0;
		switch (t) {
		default: err("invalid type member specifier");
		case Td: type = Fd; s = 8; a = 3; break;
		case Tl: type = Fl; s = 8; a = 3; break;
		case Ts: type = Fs; s = 4; a = 2; break;
		case Tw: type = Fw; s = 4; a = 2; break;
		case Th: type = Fh; s = 2; a = 1; break;
		case Tb: type = Fb; s = 1; a = 0; break;
		case Ttyp:
			type = FTyp;
			ty1 = &typ[findtyp(ntyp-1)];
			s = ty1->size;
			a = ty1->align;
			break;
		}
		if (a > al)
			al = a;
		a = (1 << a) - 1;
		a = ((sz + a) & ~a) - sz;
		if (a) {
			if (n < NField) {
				/* padding */
				fld[n].type = FPad;
				fld[n].len = a;
				n++;
			}
		}
		t = nextnl();
		if (t == Tint) {
			c = tokval.num;
			t = nextnl();
		} else
			c = 1;
		sz += a + c*s;
		if (type == FTyp)
			s = ty1 - typ;
		for (; c>0 && n<NField; c--, n++) {
			fld[n].type = type;
			fld[n].len = s;
		}
		if (t != Tcomma)
			break;
		t = nextnl();
	}
	if (t != Trbrace)
		err(", or } expected");
	fld[n].type = FEnd;
	a = 1 << al;
	if (sz < ty->size)
		sz = ty->size;
	ty->size = (sz + a - 1) & -a;
	ty->align = al;
}

static void
parsetyp()
{
	Typ *ty;
	int t, al;
	uint n;

	/* be careful if extending the syntax
	 * to handle nested types, any pointer
	 * held to typ[] might be invalidated!
	 */
	vgrow(&typ, ntyp+1);
	ty = &typ[ntyp++];
	ty->isdark = 0;
	ty->isunion = 0;
	ty->align = -1;
	ty->size = 0;
	if (nextnl() != Ttyp ||  nextnl() != Teq)
		err("type name and then = expected");
	ty->name = strf(PHeap, "%s", tokval.str);
	t = nextnl();
	if (t == Talign) {
		if (nextnl() != Tint)
			err("alignment expected");
		for (al=0; tokval.num /= 2; al++)
			;
		ty->align = al;
		t = nextnl();
	}
	if (t != Tlbrace)
		err("type body must start with {");
	t = nextnl();
	if (t == Tint) {
		ty->isdark = 1;
		ty->size = tokval.num;
		if (ty->align == -1)
			err("dark types need alignment");
		if (nextnl() != Trbrace)
			err("} expected");
		return;
	}
	n = 0;
	ty->fields = vnew(1, sizeof ty->fields[0], PHeap);
	if (t == Tlbrace) {
		ty->isunion = 1;
		do {
			if (t != Tlbrace)
				err("invalid union member");
			vgrow(&ty->fields, n+1);
			parsefields(ty->fields[n++], ty, nextnl());
			t = nextnl();
		} while (t != Trbrace);
	} else
		parsefields(ty->fields[n++], ty, t);
	ty->nunion = n;
}

static void
parsedatref(Dat *d)
{
	int t;

	d->isref = 1;
	d->u.ref.name = strf(PFn, "%s", tokval.str);
	d->u.ref.id = intern(tokval.str);
	d->u.ref.off = 0;
	t = peek();
	if (t == Tplus) {
		next();
		if (next() != Tint)
			err("invalid token after offset in ref");
		d->u.ref.off = tokval.num;
	}
}

static void
parsedatstr(Dat *d)
{
	d->isstr = 1;
	d->u.str = strf(PFn, "%s", tokval.str);
}

static void
parsedat(void cb(Dat *), Lnk *lnk)
{
	char *name;
	int t;
	Dat d;

	if (nextnl() != Tglo || nextnl() != Teq)
		err("data name, then = expected");
	name = strf(PFn, "%s", tokval.str);
	d.id = intern(tokval.str);
	t = nextnl();
	lnk->align = 8;
	if (t == Talign) {
		if (nextnl() != Tint)
			err("alignment expected");
		if (tokval.num <= 0 || tokval.num > CHAR_MAX
		|| (tokval.num & (tokval.num-1)) != 0)
			err("invalid alignment");
		lnk->align = tokval.num;
		t = nextnl();
	}
	d.type = DStart;
	d.name = name;
	d.lnk = lnk;
	cb(&d);

	if (t != Tlbrace)
		err("expected data contents in { .. }");
	for (;;) {
		switch (nextnl()) {
		default: err("invalid size specifier %c in data", tokval.chr);
		case Trbrace: goto Done;
		case Tl: d.type = DL; break;
		case Tw: d.type = DW; break;
		case Th: d.type = DH; break;
		case Tb: d.type = DB; break;
		case Ts: d.type = DW; break;
		case Td: d.type = DL; break;
		case Tz: d.type = DZ; break;
		}
		t = nextnl();
		do {
			d.isstr = 0;
			d.isref = 0;
			memset(&d.u, 0, sizeof d.u);
			if (t == Tflts)
				d.u.flts = tokval.flts;
			else if (t == Tfltd)
				d.u.fltd = tokval.fltd;
			else if (t == Tint)
				d.u.num = tokval.num;
			else if (t == Tglo)
				parsedatref(&d);
			else if (t == Tstr)
				parsedatstr(&d);
			else
				err("constant literal expected");
			cb(&d);
			t = nextnl();
		} while (t == Tint || t == Tflts || t == Tfltd || t == Tstr || t == Tglo);
		if (t == Trbrace)
			break;
		if (t != Tcomma)
			err(", or } expected");
	}
Done:
	d.type = DEnd;
	cb(&d);
}

static int
parselnk(Lnk *lnk)
{
	int t, haslnk;

	for (haslnk=0;; haslnk=1)
		switch ((t=nextnl())) {
		case Texport:
			lnk->export = 1;
			break;
		case Tthread:
			lnk->thread = 1;
			break;
		case Tcontext:
			lnk->context = 1;
			break;
		case Tcommon:
			lnk->common = 1;
			break;
		case Tsection:
			if (lnk->sec)
				err("only one section allowed");
			if (next() != Tstr)
				err("section \"name\" expected");
			lnk->sec = strf(PFn, "%s", tokval.str);
			if (peek() == Tstr) {
				next();
				lnk->secf = strf(PFn, "%s", tokval.str);
			}
			break;
		default:
			if (t == Tfunc && lnk->thread)
				err("only data may have thread linkage");
			if (t != Tfunc && lnk->context)
				err("only a function may have a context");
			if (haslnk && t != Tdata && t != Tfunc)
				err("only data and function have linkage");
			return t;
		}
}

void
parse(char *il, char *path, void dbgfile(char *), void data(Dat *), void func(Fn *))
{
	Lnk lnk;
	uint n;

	lexinit();
	inptr = il;
	inpath = path;
	lnum = 1;
	thead = Txxx;
	ntyp = 0;
	typ = vnew(0, sizeof typ[0], PHeap);
	if (!tokval.str)
		tokval.str = vnew(128, 1, PHeap);
	/* an error may have left these */
	if (blkh)
		memset(blkh, 0, (BMask+1) * sizeof blkh[0]);
	else
		blkh = emalloc((BMask+1) * sizeof blkh[0]);
	if (tmph)
		memset(tmph, 0, tmphcap * sizeof tmph[0]);
	for (;;) {
		lnk = (Lnk){0};
		switch (parselnk(&lnk)) {
		default:
			err("top-level definition expected");
		case Tdbgfile:
			expect(Tstr);
			dbgfile(tokval.str);
			break;
		case Tfunc:
			lnk.align = 16;
			func(parsefn(&lnk));
			break;
		case Tdata:
			parsedat(data, &lnk);
			break;
		case Ttype:
			parsetyp();
			break;
		case Teof:
			for (n=0; n<ntyp; n++) {
				free(typ[n].name);
				if (typ[n].nunion)
					vfree(typ[n].fields);
			}
			vfree(typ);
			return;
		}
	}
}

/* what a thread keeps between files */
void
parsefree()
{
	if (tokval.str)
		vfree(tokval.str);
	tokval.str = 0;
	free(tmph);
	tmph = 0;
	tmphcap = 0;
	free(blkh);
	blkh = 0;
	free(lexh);
	lexh = 0;
}

static void
printcon(Con *c, FILE *f)
{
	switch (c->type) {
	case CUndef:
		break;
	case CAddr:
		if (c->sym.type == SPool) {
			fprintf(f, "$.fp%u", c->sym.id);
			break;
		}
		if (c->sym.type & SExt)
			fprintf(f, "extern ");
		if (c->sym.type & SThr)
			fprintf(f, "thread ");
		fprintf(f, "$%s", str(c->sym.id));
		if (c->bits.i)
			fprintf(f, "%+"PRIi64, c->bits.i);
		break;
	case CBits:
		if (c->flt == 1)
			fprintf(f, "s_%f", c->bits.s);
		else if (c->flt == 2)
			fprintf(f, "d_%lf", c->bits.d);
		else
			fprintf(f, "%"PRIi64, c->bits.i);
		break;
	case CVec:
		fprintf(f, "v_%"PRIi64"_%"PRIi64, c->bits.i, c->hi);
		break;
	}
}

void
printref(Ref r, Fn *fn, FILE *f)
{
	int i;
	Mem *m;

	switch (rtype(r)) {
	case RTmp:
		if (r.val < Tmp0)
			fprintf(f, "R%d", r.val);
		else
			fprintf(f, "%%%s", fn->tmp[r.val].name);
		break;
	case RCon:
		if (req(r, UNDEF))
			fprintf(f, "UNDEF");
		else
			printcon(&fn->con[r.val], f);
		break;
	case RSlot:
		fprintf(f, "S%d", rsval(r));
		break;
	case RCall:
		fprintf(f, "%04x", r.val);
		break;
	case RType:
		fprintf(f, ":%s", typ[r.val].name);
		break;
	case RMem:
		i = 0;
		m = &fn->mem[r.val];
		fputc('[', f);
		if (m->offset.type != CUndef) {
			printcon(&m->offset, f);
			i = 1;
		}
		if (!req(m->base, R)) {
			if (i)
				fprintf(f, " + ");
			printref(m->base, fn, f);
			i = 1;
		}
		if (!req(m->index, R)) {
			if (i)
				fprintf(f, " + ");
			fprintf(f, "%d * ", m->scale);
			printref(m->index, fn, f);
		}
		fputc(']', f);
		break;
	case RInt:
		fprintf(f, "%d", rsval(r));
		break;
	case -1:
		fprintf(f, "R");
		break;
	}
}

void
printfn(Fn *fn, FILE *f)
{
	static char ktoc[] = "wlsdv";
	static char *jtoa[NJmp] = {
	#define X(j) [J##j] = #j,
		JMPS(X)
	#undef X
	};
	Blk *b;
	Phi *p;
	Ins *i;
	uint n;

	fprintf(f, "function $%s() {\n", fn->name);
	for (b=fn->start; b; b=b->link) {
		fprintf(f, "@%s\n", b->name);
		for (p=b->phi; p; p=p->link) {
			fprintf(f, "\t");
			printref(p->to, fn, f);
			fprintf(f, " =%c phi ", ktoc[p->cls]);
			assert(p->narg);
			for (n=0;; n++) {
				fprintf(f, "@%s ", p->blk[n]->name);
				printref(p->arg[n], fn, f);
				if (n == p->narg-1) {
					fprintf(f, "\n");
					break;
				} else
					fprintf(f, ", ");
			}
		}
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			fprintf(f, "\t");
			if (!req(i->to, R)) {
				printref(i->to, fn, f);
				fprintf(f, " =%c ", ktoc[i->cls]);
			}
			assert(optab[i->op].name);
			fprintf(f, "%s", optab[i->op].name);
			if (req(i->to, R))
				switch (i->op) {
				case Oarg:
				case Oswap:
				case Oxcmp:
				case Oacmp:
				case Oacmpsx:
				case Oacmn:
				case Oafcmp:
				case Oxtest:
				case Oxdiv:
				case Oxidiv:
				case Oximul:
				case Oxmul:
					fputc(ktoc[i->cls], f);
				}
			if (!req(i->arg[0], R)) {
				fprintf(f, " ");
				printref(i->arg[0], fn, f);
			}
			if (!req(i->arg[1], R)) {
				fprintf(f, ", ");
				printref(i->arg[1], fn, f);
			}
			if (i->op == Ovshuf)
				for (n=0; n<16; n++)
					fprintf(f, "%s%d", n ? " " : ", ",
						fn->shuf[i->imm].b[n]);
			else if (i->imm)
				fprintf(f, ", #%d", i->imm);
			fprintf(f, "\n");
		}
		switch (b->jmp.type) {
		case Jret0:
		case Jretsb:
		case Jretub:
		case Jretsh:
		case Jretuh:
		case Jretw:
		case Jretl:
		case Jrets:
		case Jretd:
		case Jretv:
		case Jretc:
			fprintf(f, "\t%s", jtoa[b->jmp.type]);
			if (b->jmp.type != Jret0 || !req(b->jmp.arg, R)) {
				fprintf(f, " ");
				printref(b->jmp.arg, fn, f);
			}
			if (b->jmp.type == Jretc)
				fprintf(f, ", :%s", typ[fn->retty].name);
			fprintf(f, "\n");
			break;
		case Jtail:
			fprintf(f, "\ttail\n");
			break;
		case Jhlt:
			fprintf(f, b->never ? "\thlt 0\n" : "\thlt\n");
			break;
		case Jjmp:
			if (b->s1 != b->link)
				fprintf(f, "\tjmp @%s\n", b->s1->name);
			break;
		case Jjtbl:
			fprintf(f, "\tjtbl ");
			printref(b->jmp.arg, fn, f);
			fprintf(f, ", @%s", b->s1->name);
			for (n=0; n<b->njtbl; n++)
				fprintf(f, ", @%s", b->jtbl[n]->name);
			fprintf(f, "\n");
			break;
		default:
			fprintf(f, "\t%s ", jtoa[b->jmp.type]);
			if (b->jmp.type == Jjnz) {
				printref(b->jmp.arg, fn, f);
				fprintf(f, ", ");
			}
			assert(b->s1 && b->s2);
			fprintf(f, "@%s, @%s\n", b->s1->name, b->s2->name);
			break;
		}
	}
	fprintf(f, "}\n");
}
