/* IL as 32-bit words, for a program that makes it: no names to print,
 * scan and look up.  qbe.h has the format.  It says what the text says,
 * but for aggregate types, thread variables, extern symbols, and data
 * in a section of its own. */
#include "all.h"
#include <math.h>

enum {
	None = 15, /* class of a function without a result */
	Env = 5,
	Dots,
	Sub, /* sb, ub, sh, uh */
	NTy = Sub + 4,
};

/* the operations of ops.h by number; another table has another hash */
uint32_t
wordshash()
{
	uint32_t h;
	int o;
	char *s;

	h = 2166136261u;
	for (o=1; o<NPubOp; o++) {
		for (s=optab[o].name; *s; s++)
			h = (h ^ (uchar)*s) * 16777619u;
		h = (h ^ ' ') * 16777619u;
	}
	return h;
}

int
iswords(const char *il, size_t len)
{
	uint32_t w;

	if (len < 8)
		return 0;
	memcpy(&w, il, 4);
	return w == QBE_WORDS;
}

/* lanes of the vector that an operation's immediate counts */
int
immlanes(int op)
{
	switch (op) {
	case Ovins8:
	case Ovget8s:
	case Ovget8u:
		return 16;
	case Ovins16:
	case Ovget16s:
	case Ovget16u:
		return 8;
	case Ovins32:
	case Ovinss:
	case Ovget32:
		return 4;
	case Ovins64:
	case Ovinsd:
	case Ovget64:
		return 2;
	default:
		return 0;
	}
}

/* the bits that the immediate of a load can have */
uint
loadimms(int op)
{
	return LoadFree | LoadSame | (op == Oloadub ? LoadBit : 0);
}

/* reading */

static THREAD const uint32_t *wp, *wend; /* the rest of the record */
static THREAD const uint32_t *wbeg; /* all of it, or 0 */
static THREAD char **names; /* of the symbols, by number */
static THREAD size_t nnames;
static THREAD int raw; /* Sym.id is the number, not an interned name */
static THREAD Fn *fn;
static THREAD Blk **blks;
static THREAD uint ntmp;

static inline uint32_t
word()
{
	if (wp == wend)
		err("record too short");
	return *wp++;
}

static int64_t
word2()
{
	uint32_t lo;

	lo = word();
	return (int64_t)((uint64_t)word() << 32 | lo);
}

/* where the reader is, for an error; 0 if it does not read words */
int
wordspos()
{
	return wbeg ? wp - wbeg : 0;
}

/* the name of symbol id, or 0 */
char *
symname(uint32_t id)
{
	if (raw)
		return id < nnames ? names[id] : 0;
	return str(id);
}

/* the alignment of symbol id that is known here: words that keep the numbers of their
 * symbols say nothing of it */
uint
symalign(uint32_t id)
{
	return raw ? 1 : getalign(id);
}

static uint32_t
symid(uint32_t n)
{
	char buf[16];

	if (raw)
		return n;
	if (n < nnames && names[n])
		return intern(names[n]);
	sprintf(buf, "s%"PRIu32, n);
	return intern(buf);
}

static Ref
rdtmp()
{
	uint32_t t;

	t = word();
	if (t >= ntmp)
		err("no temporary %"PRIu32, t);
	return TMP(Tmp0 + t);
}

static Ref
rdref(uint k)
{
	Con c;

	switch (k) {
	case QBE_NONE:
		return R;
	case QBE_TMP:
		return rdtmp();
	case QBE_INT:
		return getcon((int32_t)word(), fn);
	case QBE_LONG:
		return getcon(word2(), fn);
	case QBE_ADDR:
		c = (Con){.type = CAddr, .sym.id = symid(word())};
		c.bits.i = (int32_t)word();
		return newcon(&c, fn);
	case QBE_VEC:
		c.bits.i = word2();
		return getvec(c.bits.i, word2(), fn);
	default:
		err("invalid operand");
	}
}

static Blk *
rdblk()
{
	uint32_t n;

	n = word();
	if (n >= fn->nblk)
		err("no block %"PRIu32, n);
	return blks[n];
}

static Blk *
rdtarget()
{
	Blk *b;

	b = rdblk();
	if (b == fn->start)
		err("invalid jump to the start block");
	return b;
}

static Ins *
room()
{
	if (curi - insb >= NIns)
		err("too many instructions");
	*curi = (Ins){.op = Onop};
	return curi++;
}

/* the class, the operation and the reference of a parameter (par) or
 * of an argument */
static void
rdarg(int par)
{
	Ins *i;
	uint32_t w;
	Ref r;
	uint k;

	w = word();
	k = w & 15;
	i = room();
	i->cls = k >= Env ? Kw : k;
	if (par) {
		w >>= 4;
		if (w >= ntmp)
			err("no temporary %"PRIu32, w);
		r = TMP(Tmp0 + w);
	} else if (k == Dots)
		r = R;
	else {
		r = rdref(w >> 4);
		if (req(r, R))
			err("invalid argument");
	}
	if (k <= Kv)
		i->op = par ? Opar : Oarg;
	else if (k == Env) {
		i->op = par ? Opare : Oarge;
		i->cls = Kl;
	} else if (k >= Sub && k < NTy)
		i->op = (par ? Oparsb : Oargsb) + (k-Sub);
	else if (k == Dots && !par)
		i->op = Oargv;
	else
		err("invalid class");
	if (par)
		i->to = r;
	else
		i->arg[0] = r;
}

static void
rdphi(Blk *b, Phi ***plink, uint k)
{
	Phi *p;
	uint32_t n, a;

	if (!*plink || b == fn->start)
		err("unexpected phi instruction");
	p = alloc(sizeof *p);
	p->cls = k;
	p->to = rdtmp();
	n = word();
	if (n > (size_t)(wend - wp) / 3)
		err("record too short");
	p->arg = vnew(n, sizeof p->arg[0], PFn);
	p->blk = vnew(n, sizeof p->blk[0], PFn);
	p->narg = n;
	for (a=0; a<n; a++) {
		p->blk[a] = rdblk();
		p->arg[a] = rdref(word());
		if (req(p->arg[a], R))
			err("invalid instruction argument");
	}
	**plink = p;
	*plink = &p->link;
}

/* the instructions of a function */
static void
rdbody()
{
	Blk *b, *b1, **blink;
	Phi **plink;
	Ins *i;
	uint32_t w, n, ret;
	uint op, k;
	uchar mask[16];

	b = 0;
	blink = &fn->start;
	plink = 0;
	ret = fn->retty;
	fn->retty = Kx;
	while (wp != wend) {
		w = word();
		op = w & 1023;
		k = w >> 10 & 7;
		if (k > Kv && op != QBE_LABEL)
			err("invalid class");
		if (!b && op != QBE_LABEL)
			err("label expected");
		if (op == QBE_PHI) {
			rdphi(b, &plink, k);
			continue;
		}
		if (op == QBE_LABEL) {
			b1 = rdblk();
			if (w >> 10)
				b1->weight = ldexp(w >> 15, w >> 10 & 31);
			if (b) {
				b->jmp.type = Jjmp;
				b->s1 = b1;
				idup(b, insb, curi-insb);
				curi = insb;
			}
			if (b1->jmp.type != Jxxx || b1 == b)
				err("multiple definitions of block %"PRIu32,
					(uint32_t)b1->id);
			*blink = b1;
			blink = &b1->link;
			plink = &b1->phi;
			b = b1;
			continue;
		}
		plink = 0;
		switch (op) {
		default:
			if (op == 0 || op >= NPubOp)
				err("invalid instruction");
			if (op == Ovastart && !fn->vararg)
				err("cannot use vastart in non-variadic function");
			i = room();
			i->op = op;
			i->cls = k;
			if (w >> 19 & 1)
				i->to = rdtmp();
			i->arg[0] = rdref(w >> 13 & 7);
			i->arg[1] = rdref(w >> 16 & 7);
			n = w >> 20 & 255;
			if (iscas(op)) {
				/* its third operand goes ahead of it */
				Ins cas = *i;
				*i = (Ins){.op = Oatnew, .cls = k};
				i->arg[0] = rdref(word());
				i = room();
				*i = cas;
			}
			if (op == Ovshuf) {
				for (n=0; n<16; n++) {
					if (n % 4 == 0)
						w = word();
					mask[n] = w >> 8*(n%4);
					if (mask[n] > 31)
						err("invalid shuffle index");
				}
				i->imm = getshuf(mask, fn);
			} else if (n) {
				if (isload(op)
				? (n & ~loadimms(op)) != 0
				: n >= (uint)immlanes(op))
					err("invalid lane");
				i->imm = n;
			}
			continue;
		case QBE_CALL:
			fn->leaf = 0;
			{
				Ins call = {.op = Ocall, .cls = k};
				call.imm = w >> 20 & 7;
				if (w >> 19 & 1)
					call.to = rdtmp();
				call.arg[0] = rdref(w >> 13 & 7);
				if (req(call.arg[0], R))
					err("invalid call");
				for (n=word(); n>0; n--)
					rdarg(0);
				*room() = call;
			}
			continue;
		case QBE_BLIT:
			i = room();
			i->op = Oblit0;
			i->arg[0] = rdref(w >> 13 & 7);
			i->arg[1] = rdref(w >> 16 & 7);
			n = word();
			i = room();
			i->op = Oblit1;
			i->arg[0] = INT(n);
			if (rsval(i->arg[0]) < 0 || (uint32_t)rsval(i->arg[0]) != n)
				err("invalid blit size");
			continue;
		case QBE_LOC:
			i = room();
			i->op = Odbgloc;
			n = word();
			i->arg[0] = INT(n);
			i->arg[1] = INT(0);
			if (i->arg[0].val != n)
				err("location too big");
			continue;
		case QBE_JMP:
			b->jmp.type = Jjmp;
			b->s1 = rdtarget();
			break;
		case QBE_JNZ:
			b->jmp.type = Jjnz;
			b->jmp.arg = rdref(w >> 13 & 7);
			if (req(b->jmp.arg, R))
				err("invalid argument for jnz jump");
			b->s1 = rdtarget();
			b->s2 = rdtarget();
			break;
		case QBE_RET:
			b->jmp.arg = rdref(w >> 13 & 7);
			if (req(b->jmp.arg, R))
				b->jmp.type = Jret0;
			else if (ret <= Kv)
				b->jmp.type = Jretw + ret;
			else if (ret != None)
				b->jmp.type = Jretsb + (ret-Sub);
			else
				err("result in a function without one");
			break;
		case QBE_HLT:
			b->jmp.type = Jhlt;
			b->never = w >> 13 & 1;
			break;
		case QBE_JTBL:
			b->jmp.type = Jjtbl;
			b->jmp.arg = rdref(w >> 13 & 7);
			if (req(b->jmp.arg, R))
				err("invalid argument for jtbl jump");
			b->s1 = rdtarget();
			n = word();
			if (n == 0 || n > (uint32_t)(wend - wp))
				err("invalid size of a jump table");
			b->njtbl = n;
			b->jtbl = alloc(n * sizeof b->jtbl[0]);
			for (n=0; n<b->njtbl; n++)
				b->jtbl[n] = rdtarget();
			break;
		}
		idup(b, insb, curi-insb);
		curi = insb;
		b = 0;
	}
	if (b)
		err("last block misses jump");
	if (!fn->start)
		err("empty function");
}

static Fn *
rdfn(uint32_t w)
{
	Lnk lnk;
	uint32_t n, t, npar;

	lnk = (Lnk){.export = w >> 8 & 1, .align = 16};
	fn = newfn(&lnk);
	fn->traps = 1;
	fn->vararg = w >> 9 & 1;
	fn->apart = w >> 10 & 1;
	fn->context = w >> 11 & 1;
	fn->retty = w >> 16 & 15;
	if (fn->retty != None && (fn->retty >= NTy
	|| fn->retty == Env || fn->retty == Dots))
		err("invalid class");
	fn->id = symid(word());
	fn->name = symname(fn->id);
	npar = word();
	ntmp = word();
	fn->nblk = word();
	/* each is named somewhere, by a word of its own */
	if (ntmp > (size_t)(wend-wp) || fn->nblk > (size_t)(wend-wp))
		err("record too short");
	vgrow(&fn->tmp, Tmp0 + ntmp);
	for (t=0; t<ntmp; t++) {
		newtmp(0, Kx, fn);
		fn->tmp[Tmp0+t].name = objmode ? "t" : strf(PFn, "t%"PRIu32, t);
	}
	blks = alloc(fn->nblk * sizeof blks[0]);
	for (n=0; n<fn->nblk; n++) {
		blks[n] = newblk();
		blks[n]->id = n;
		blks[n]->name = objmode ? "b" : strf(PFn, "b%"PRIu32, n);
	}
	for (n=0; n<npar; n++)
		rdarg(1);
	rdbody();
	fndone(fn);
	return fn;
}

static void
rdaddr(Dat *d)
{
	d->isref = 1;
	d->u.ref.id = symid(word());
	d->u.ref.name = symname(d->u.ref.id);
	d->u.ref.off = (int32_t)word();
}

static void
rddat(uint32_t w, void data(Dat *))
{
	Lnk lnk;
	Dat d;
	uint32_t k, n;
	uint a;

	a = w >> 16 & 255;
	if (a > 6)
		err("invalid alignment");
	lnk = (Lnk){.export = w >> 8 & 1, .align = 1 << a};
	d = (Dat){.type = DStart, .lnk = &lnk};
	d.id = symid(word());
	d.name = symname(d.id);
	data(&d);
	while (wp != wend) {
		k = word();
		d.isref = 0;
		switch (k) {
		default:
			err("invalid data");
		case QBE_DZERO:
			d.type = DZ;
			d.u.num = word();
			data(&d);
			break;
		case QBE_DADDR:
			d.type = DL;
			rdaddr(&d);
			data(&d);
			break;
		case QBE_DADDR32:
			d.type = DW;
			rdaddr(&d);
			data(&d);
			break;
		case QBE_DBYTES:
			n = word();
			if (n > 4 * (size_t)(wend-wp))
				err("record too short");
			for (; n>=8; n-=8) {
				d.type = DL;
				d.u.num = word2();
				data(&d);
			}
			for (a=0; n>0; n--, a++) {
				if (a % 4 == 0)
					w = word();
				d.type = DB;
				d.u.num = w >> 8*(a%4) & 255;
				data(&d);
			}
			break;
		}
	}
	d.isref = 0;
	d.type = DEnd;
	data(&d);
}

static void
rdname()
{
	uint32_t n;
	size_t len;
	char **v;

	n = word();
	len = (wend-wp) * 4;
	if (!memchr(wp, 0, len))
		err("name without an end");
	if (n > 1<<28)
		err("symbol number too large to name");
	if (n >= nnames) {
		len = nnames ? 2*nnames : 1024;
		while (len <= n)
			len *= 2;
		v = emalloc(len * sizeof v[0]);
		if (nnames)
			memcpy(v, names, nnames * sizeof v[0]);
		free(names);
		names = v;
		nnames = len;
	}
	names[n] = (char *)wp;
}

/* il stays in place until the output is written, as the names are in it */
void
readwords(const uint32_t *il, size_t n, void data(Dat *), void func(Fn *))
{
	const uint32_t *end;
	uint32_t w, len;

	raw = objmode;
	wbeg = il;
	wp = il + 1;
	free(names);
	names = 0;
	nnames = 0;
	end = il + n;
	if (n < 2 || il[0] != QBE_WORDS)
		err("not IL in words");
	if (il[1] != wordshash())
		err("IL for another set of operations");
	for (il+=2; il<end; il+=len) {
		w = il[0];
		len = end - il < 2 ? 0 : il[1];
		if (len < 3 || len > (size_t)(end - il))
			err("record too long");
		wp = il + 2;
		wend = il + len;
		switch (w & 255) {
		case QBE_RFUNC:
			func(rdfn(w));
			break;
		case QBE_RDATA:
			rddat(w, data);
			break;
		case QBE_RNAME:
			rdname();
			break;
		default:
			err("invalid record");
		}
	}
}

/* back to interned names */
void
wordsreset()
{
	raw = 0;
	wbeg = 0;
	free(names);
	names = 0;
	nnames = 0;
}

/* writing: `qbe -w` puts IL text into words */

static FILE *wf;
static uint32_t *wbuf;
static size_t nw, capw;
static char *seen; /* by a symbol's bucket and place in it */
static size_t capseen;

static void
put(uint32_t w)
{
	uint32_t *b;

	if (nw == capw) {
		capw = capw ? 2*capw : 1024;
		b = emalloc(capw * sizeof b[0]);
		if (nw)
			memcpy(b, wbuf, nw * sizeof b[0]);
		free(wbuf);
		wbuf = b;
	}
	wbuf[nw++] = w;
}

static void
put2(int64_t v)
{
	put(v);
	put((uint64_t)v >> 32);
}

static void
putsym(uint32_t id)
{
	char *s, *v;
	uint32_t h[3], w;
	size_t n;

	if (id >= capseen) {
		n = capseen ? capseen : 1024;
		while (n <= id)
			n *= 2;
		v = emalloc(n);
		if (capseen)
			memcpy(v, seen, capseen);
		free(seen);
		seen = v;
		capseen = n;
	}
	if (!seen[id]) {
		/* its name goes ahead of the record */
		seen[id] = 1;
		s = str(id);
		n = strlen(s) + 1;
		h[0] = QBE_RNAME;
		h[1] = 3 + (n+3)/4;
		h[2] = id;
		fwrite(h, 4, 3, wf);
		for (; n>0; s+=w, n-=w) {
			w = n < 4 ? n : 4;
			h[0] = 0;
			memcpy(h, s, w);
			fwrite(h, 4, 1, wf);
		}
	}
	put(id);
}

static int
fits(int64_t v)
{
	return v == (int32_t)v;
}

static uint
kind(Ref r, Fn *f)
{
	Con *c;

	if (req(r, R))
		return QBE_NONE;
	if (rtype(r) == RTmp)
		return QBE_TMP;
	if (rtype(r) != RCon)
		err("no words for this operand");
	c = &f->con[r.val];
	if (c->type == CVec)
		return QBE_VEC;
	if (c->type == CAddr) {
		if (c->sym.type != SGlo)
			err("no words for thread and extern symbols");
		assert(fits(c->bits.i));
		return QBE_ADDR;
	}
	return fits(c->bits.i) ? QBE_INT : QBE_LONG;
}

static void
putref(Ref r, Fn *f)
{
	Con *c;

	c = rtype(r) == RCon ? &f->con[r.val] : 0;
	switch (kind(r, f)) {
	case QBE_TMP:
		put(r.val - Tmp0);
		break;
	case QBE_INT:
		put(c->bits.i);
		break;
	case QBE_LONG:
		put2(c->bits.i);
		break;
	case QBE_ADDR:
		putsym(c->sym.id);
		put(c->bits.i);
		break;
	case QBE_VEC:
		put2(c->bits.i);
		put2(c->hi);
		break;
	}
}

/* class of a parameter or argument */
static uint
argty(Ins *i)
{
	switch (i->op) {
	case Oarg:
	case Opar:
		return i->cls;
	case Oarge:
	case Opare:
		return Env;
	case Oargv:
		return Dots;
	case Oargc:
	case Oparc:
		err("no words for aggregate types");
	}
	return Sub + (ispar(i->op) ? i->op - Oparsb : i->op - Oargsb);
}

static void
putjmp(Blk *b, Fn *f)
{
	uint op;

	switch (b->jmp.type) {
	case Jjmp:
		put(QBE_JMP);
		put(b->s1->id);
		break;
	case Jjnz:
		put(QBE_JNZ | kind(b->jmp.arg, f) << 13);
		putref(b->jmp.arg, f);
		put(b->s1->id);
		put(b->s2->id);
		break;
	case Jhlt:
		put(QBE_HLT | b->never << 13);
		break;
	case Jjtbl:
		put(QBE_JTBL | kind(b->jmp.arg, f) << 13);
		putref(b->jmp.arg, f);
		put(b->s1->id);
		put(b->njtbl);
		for (op=0; op<b->njtbl; op++)
			put(b->jtbl[op]->id);
		break;
	case Jretc:
		err("no words for aggregate types");
	default:
		op = b->jmp.type == Jret0 ? QBE_NONE : kind(b->jmp.arg, f);
		put(QBE_RET | op << 13);
		if (op)
			putref(b->jmp.arg, f);
	}
}

/* write the record */
static void
putrec()
{
	wbuf[1] = nw;
	fwrite(wbuf, 4, nw, wf);
	nw = 0;
}

/* b's for its label's word */
static uint
weight(Blk *b)
{
	uint e, m;

	if (b->weight < 0)
		return 0;
	for (e=0; ldexp(b->weight, -(int)e) >= 1<<17; e++)
		;
	m = ldexp(b->weight, -(int)e);
	return m ? m << 5 | e : 1;
}

void
writefn(Fn *f)
{
	Blk *b;
	Ins *i, *a, *e;
	Phi *p;
	uint n, ret;
	uint32_t w;

	ret = None;
	for (b=f->start; b; b=b->link)
		if (INRANGE(b->jmp.type, Jretw, Jretv))
			ret = b->jmp.type - Jretw;
		else if (INRANGE(b->jmp.type, Jretsb, Jretuh))
			ret = Sub + (b->jmp.type - Jretsb);
	put(QBE_RFUNC | (f->lnk.export ? 1<<8 : 0)
		| (f->vararg ? 1<<9 : 0) | (f->apart ? 1<<10 : 0)
		| (f->context ? 1<<11 : 0) | ret << 16);
	put(0);
	putsym(f->id);
	b = f->start;
	for (i=b->ins; i<&b->ins[b->nins] && ispar(i->op); i++)
		;
	put(i - b->ins);
	put(f->ntmp - Tmp0);
	put(f->nblk);
	for (i=b->ins; i<&b->ins[b->nins] && ispar(i->op); i++)
		put(argty(i) | (i->to.val - Tmp0) << 4);
	for (b=f->start; b; b=b->link, i=0) {
		put(QBE_LABEL | weight(b) << 10);
		put(b->id);
		for (p=b->phi; p; p=p->link) {
			put(QBE_PHI | (uint)p->cls << 10 | 1 << 19);
			put(p->to.val - Tmp0);
			put(p->narg);
			for (n=0; n<p->narg; n++) {
				put(p->blk[n]->id);
				put(kind(p->arg[n], f));
				putref(p->arg[n], f);
			}
		}
		if (!i)
			i = b->ins;
		for (e=&b->ins[b->nins]; i<e; i++) {
			if (isarg(i->op)) {
				/* they come before their call */
				for (a=i; a->op != Ocall; a++)
					;
				put(QBE_CALL | a->cls << 10
					| kind(a->arg[0], f) << 13
					| (uint)!req(a->to, R) << 19
					| a->imm << 20);
				if (!req(a->arg[1], R))
					err("no words for aggregate types");
				if (!req(a->to, R))
					put(a->to.val - Tmp0);
				putref(a->arg[0], f);
				put(a - i);
				for (; i<a; i++) {
					put(argty(i) | kind(i->arg[0], f) << 4);
					putref(i->arg[0], f);
				}
				continue;
			}
			if (i->op == Odbgloc) {
				put(QBE_LOC);
				put(i->arg[0].val);
				continue;
			}
			a = i;
			if (i->op == Oatnew)
				i++;
			w = i->op;
			if (i->op == Ocall)
				w = QBE_CALL;
			else if (i->op == Oblit0)
				w = QBE_BLIT;
			w |= i->cls << 10 | kind(i->arg[0], f) << 13
				| kind(i->arg[1], f) << 16
				| (uint)!req(i->to, R) << 19;
			if (i->op != Ovshuf)
				w |= i->imm << 20;
			put(w);
			if (!req(i->to, R))
				put(i->to.val - Tmp0);
			putref(i->arg[0], f);
			putref(i->arg[1], f);
			if (iscas(i->op)) {
				put(kind(a->arg[0], f));
				putref(a->arg[0], f);
			} else if (i->op == Ocall)
				put(0);
			else if (i->op == Oblit0) {
				i++;
				put(rsval(i->arg[0]));
			} else if (i->op == Ovshuf)
				for (n=0; n<16; n+=4) {
					memcpy(&w, &f->shuf[i->imm].b[n], 4);
					put(w);
				}
		}
		putjmp(b, f);
	}
	putrec();
	freeall();
}

void
writedat(Dat *d)
{
	static const uchar size[] = {[DB] = 1, [DH] = 2, [DW] = 4, [DL] = 8};
	char *s;
	uint a;

	switch (d->type) {
	case DStart:
		if (d->lnk->thread || d->lnk->common || d->lnk->sec)
			err("no words for thread, common or section data");
		for (a=0; 1<<a < d->lnk->align; a++)
			;
		put(QBE_RDATA | (d->lnk->export ? 1<<8 : 0) | a << 16);
		put(0);
		putsym(d->id);
		break;
	case DEnd:
		putrec();
		freeall();
		break;
	case DZ:
		put(QBE_DZERO);
		put(d->u.num);
		break;
	default:
		if (d->isref) {
			if (d->type != DW && d->type != DL)
				err("no words for a short address");
			put(d->type == DL ? QBE_DADDR : QBE_DADDR32);
			putsym(d->u.ref.id);
			put(d->u.ref.off);
		} else if (d->isstr) {
			for (s=d->u.str+1; *s != '"';) {
				put(QBE_DBYTES);
				put(1);
				put((uchar)strbyte(&s));
			}
		} else {
			put(QBE_DBYTES);
			put(size[d->type]);
			put(d->u.num);
			if (d->type == DL)
				put(d->u.num >> 32);
		}
	}
}

void
writestart(FILE *f)
{
	uint32_t h[2] = {QBE_WORDS, wordshash()};

	wf = f;
	fwrite(h, 4, 2, f);
}
