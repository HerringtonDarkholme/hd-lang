#include "all.h"

static int
memarg(Ref *r, int op, Ins *i)
{
	if (isload(op) || isvload(op) || op == Ocall)
		return r == &i->arg[0];
	if (isstore(op) || isvstore(op))
		return r == &i->arg[1];
	return 0;
}

static int
immarg(Ref *r, int op, Ins *i)
{
	return rv64_op[op].imm && r == &i->arg[1];
}

static void
fixarg(Ref *r, int k, Ins *i, Fn *fn)
{
	char buf[32];
	Ref r0, r1;
	int s, n, op;
	Con *c;

	r0 = r1 = *r;
	op = i ? i->op : Ocopy;
	switch (rtype(r0)) {
	case RCon:
		c = &fn->con[r0.val];
		if (c->type == CAddr && memarg(r, op, i))
			break;
		if (c->type == CBits && immarg(r, op, i))
		if (INRANGE(op, Osar, Oshl)) {
			/* the count is taken modulo the width, and
			 * as rejects one outside of it */
			r1 = getcon(c->bits.i & (KWIDE(i->cls) ? 63 : 31), fn);
			break;
		}
		if (KBASE(k) == 0)
		if (c->type == CBits && immarg(r, op, i))
		if (-2048 <= c->bits.i && c->bits.i < 2048)
			break;
		r1 = newtmp("isel", k, fn);
		if (KBASE(k) == 1) {
			/* load floating points from memory
			 * slots, they can't be used as
			 * immediates
			 */
			assert(c->type == CBits);
			n = stashbits(c->bits.i, KWIDE(k) ? 8 : 4);
			vgrow(&fn->con, ++fn->ncon);
			c = &fn->con[fn->ncon-1];
			sprintf(buf, "\"%sfp%d\"", T.asloc, n);
			*c = (Con){.type = CAddr};
			c->sym.id = intern(buf);
			emit(Oload, k, r1, CON(c-fn->con), R);
			break;
		}
		emit(Ocopy, k, r1, r0, R);
		break;
	case RTmp:
		if (isreg(r0))
			break;
		s = fn->tmp[r0.val].slot;
		if (s != -1) {
			/* aggregate passed by value on
			 * stack, or fast local address,
			 * replace with slot if we can
			 */
			if (memarg(r, op, i)) {
				r1 = SLOT(s);
				break;
			}
			r1 = newtmp("isel", k, fn);
			emit(Oaddr, k, r1, SLOT(s), R);
			break;
		}
		if (k == Kw && fn->tmp[r0.val].cls == Kl) {
			/* TODO: this sign extension isn't needed
			 * for 32-bit arithmetic instructions
			 */
			r1 = newtmp("isel", k, fn);
			emit(Oextsw, Kl, r1, r0, R);
		} else {
			assert(k == fn->tmp[r0.val].cls);
		}
		break;
	}
	*r = r1;
}

static void
negate(Ref *pr, Fn *fn)
{
	Ref r;

	r = newtmp("isel", Kw, fn);
	emit(Oxor, Kw, *pr, r, getcon(1, fn));
	*pr = r;
}

static void
selcmp(Ins i, int k, int op, Fn *fn)
{
	Ins *icmp;
	Ref r, r0, r1;
	int sign, swap, neg;

	switch (op) {
	case Cieq:
		r = newtmp("isel", k, fn);
		emit(Oreqz, i.cls, i.to, r, R);
		emit(Oxor, k, r, i.arg[0], i.arg[1]);
		icmp = curi;
		fixarg(&icmp->arg[0], k, icmp, fn);
		fixarg(&icmp->arg[1], k, icmp, fn);
		return;
	case Cine:
		r = newtmp("isel", k, fn);
		emit(Ornez, i.cls, i.to, r, R);
		emit(Oxor, k, r, i.arg[0], i.arg[1]);
		icmp = curi;
		fixarg(&icmp->arg[0], k, icmp, fn);
		fixarg(&icmp->arg[1], k, icmp, fn);
		return;
	case Cisge: sign = 1, swap = 0, neg = 1; break;
	case Cisgt: sign = 1, swap = 1, neg = 0; break;
	case Cisle: sign = 1, swap = 1, neg = 1; break;
	case Cislt: sign = 1, swap = 0, neg = 0; break;
	case Ciuge: sign = 0, swap = 0, neg = 1; break;
	case Ciugt: sign = 0, swap = 1, neg = 0; break;
	case Ciule: sign = 0, swap = 1, neg = 1; break;
	case Ciult: sign = 0, swap = 0, neg = 0; break;
	case NCmpI+Cfeq:
	case NCmpI+Cfge:
	case NCmpI+Cfgt:
	case NCmpI+Cfle:
	case NCmpI+Cflt:
		swap = 0, neg = 0;
		break;
	case NCmpI+Cfuo:
		negate(&i.to, fn);
		/* fall through */
	case NCmpI+Cfo:
		r0 = newtmp("isel", i.cls, fn);
		r1 = newtmp("isel", i.cls, fn);
		emit(Oand, i.cls, i.to, r0, r1);
		op = KWIDE(k) ? Oceqd : Oceqs;
		emit(op, i.cls, r0, i.arg[0], i.arg[0]);
		icmp = curi;
		fixarg(&icmp->arg[0], k, icmp, fn);
		fixarg(&icmp->arg[1], k, icmp, fn);
		emit(op, i.cls, r1, i.arg[1], i.arg[1]);
		icmp = curi;
		fixarg(&icmp->arg[0], k, icmp, fn);
		fixarg(&icmp->arg[1], k, icmp, fn);
		return;
	case NCmpI+Cfne:
		swap = 0, neg = 1;
		i.op = KWIDE(k) ? Oceqd : Oceqs;
		break;
	default:
		assert(0 && "unknown comparison");
	}
	if (op < NCmpI)
		i.op = sign ? Ocsltl : Ocultl;
	if (swap) {
		r = i.arg[0];
		i.arg[0] = i.arg[1];
		i.arg[1] = r;
	}
	if (neg)
		negate(&i.to, fn);
	emiti(i);
	icmp = curi;
	fixarg(&icmp->arg[0], k, icmp, fn);
	fixarg(&icmp->arg[1], k, icmp, fn);
}

static void sel(Ins, Fn *);

static Ref
bitop(Ins *v, int *n, int op, Ref a, Ref b, Fn *fn)
{
	Ref r;

	r = newtmp("isel", Kl, fn);
	v[(*n)++] = (Ins){.op = op, .cls = Kl, .to = r, .arg = {a, b}};
	return r;
}

static Ref
bitpopcnt(Ins *v, int *n, Ref x, Fn *fn)
{
	Ref t;

	t = bitop(v, n, Oshr, x, getcon(1, fn), fn);
	t = bitop(v, n, Oand, t, getcon(0x5555555555555555LL, fn), fn);
	x = bitop(v, n, Osub, x, t, fn);
	t = bitop(v, n, Oshr, x, getcon(2, fn), fn);
	t = bitop(v, n, Oand, t, getcon(0x3333333333333333LL, fn), fn);
	x = bitop(v, n, Oand, x, getcon(0x3333333333333333LL, fn), fn);
	x = bitop(v, n, Oadd, x, t, fn);
	t = bitop(v, n, Oshr, x, getcon(4, fn), fn);
	x = bitop(v, n, Oadd, x, t, fn);
	x = bitop(v, n, Oand, x, getcon(0x0f0f0f0f0f0f0f0fLL, fn), fn);
	x = bitop(v, n, Omul, x, getcon(0x0101010101010101LL, fn), fn);
	return bitop(v, n, Oshr, x, getcon(56, fn), fn);
}

/* Baseline RV64GC has no Zbb ctz/clz: lower them to branch-free SWAR
 * on 64 bits, keeping the defined results at 0 (32 / 64):
 *   ctz x = popcount((x & -x) - 1), w: x = extuw x | 2^32
 *   clz x = popcount(~smear(x)),     w: x = extuw x, result - 32 */
static void
selbitcount(Ins i, Fn *fn)
{
	Ins v[48];
	int n, j, w, sh;
	Ref x, t;

	n = 0;
	w = !KWIDE(i.cls);
	x = i.arg[0];
	if (w)
		x = bitop(v, &n, Oextuw, x, R, fn);
	if (i.op == Otzcnt) {
		if (w)
			x = bitop(v, &n, Oor, x, getcon(0x100000000LL, fn), fn);
		t = bitop(v, &n, Oneg, x, R, fn);
		x = bitop(v, &n, Oand, x, t, fn);
		x = bitop(v, &n, Osub, x, getcon(1, fn), fn);
		x = bitpopcnt(v, &n, x, fn);
	} else {
		for (sh=1; sh<64; sh*=2) {
			t = bitop(v, &n, Oshr, x, getcon(sh, fn), fn);
			x = bitop(v, &n, Oor, x, t, fn);
		}
		x = bitop(v, &n, Oxor, x, getcon(-1, fn), fn);
		x = bitpopcnt(v, &n, x, fn);
		if (w)
			x = bitop(v, &n, Osub, x, getcon(32, fn), fn);
	}
	v[n++] = (Ins){.op = Ocopy, .cls = i.cls, .to = i.to, .arg = {x, R}};
	assert(n <= (int)(sizeof v / sizeof v[0]));
	for (j=n-1; j>=0; j--)
		sel(v[j], fn);
}

/* Baseline RV64GC has no Zbb rev8: lower bswap to SWAR swaps on 64
 * bits. Swapping the bytes, then the halfwords, of each word reverses
 * both words in place (the masks keep the words apart), which is the
 * w result in the low word (of extuw x: the steps are l operations);
 * l also swaps the two words. */
static void
selbswap(Ins i, Fn *fn)
{
	static const int64_t mask[2] = {
		0x00ff00ff00ff00ffLL, 0x0000ffff0000ffffLL
	};
	Ins v[24];
	int n, j, sh;
	Ref x, a, b;

	n = 0;
	x = i.arg[0];
	if (!KWIDE(i.cls))
		x = bitop(v, &n, Oextuw, x, R, fn);
	for (j=0, sh=8; j<2; j++, sh*=2) {
		a = bitop(v, &n, Oshr, x, getcon(sh, fn), fn);
		a = bitop(v, &n, Oand, a, getcon(mask[j], fn), fn);
		b = bitop(v, &n, Oand, x, getcon(mask[j], fn), fn);
		b = bitop(v, &n, Oshl, b, getcon(sh, fn), fn);
		x = bitop(v, &n, Oor, a, b, fn);
	}
	if (KWIDE(i.cls)) {
		a = bitop(v, &n, Oshr, x, getcon(32, fn), fn);
		b = bitop(v, &n, Oshl, x, getcon(32, fn), fn);
		x = bitop(v, &n, Oor, a, b, fn);
	}
	v[n++] = (Ins){.op = Ocopy, .cls = i.cls, .to = i.to, .arg = {x, R}};
	assert(n <= (int)(sizeof v / sizeof v[0]));
	for (j=n-1; j>=0; j--)
		sel(v[j], fn);
}

static void
sel(Ins i, Fn *fn)
{
	Ins *i0;
	int ck, cc;

	if (i.op == Otzcnt || i.op == Olzcnt) {
		selbitcount(i, fn);
		return;
	}
	if (i.op == Obswap) {
		selbswap(i, fn);
		return;
	}

	if (INRANGE(i.op, Oalloc, Oalloc1)) {
		i0 = curi - 1;
		salloc(i.to, i.arg[0], fn);
		fixarg(&i0->arg[0], Kl, i0, fn);
		return;
	}
	if (iscmp(i.op, &ck, &cc)) {
		selcmp(i, ck, cc, fn);
		return;
	}
	if (i.op == Ofloor || i.op == Oceil || i.op == Oftrunc) {
		int k = i.cls;
		int isd = (k == Kd);
		int ik = isd ? Kl : Kw;
		int64_t abs_mask = isd ? 0x7fffffffffffffffLL : 0x7fffffffLL;
		int64_t thresh = isd ? 0x4330000000000000LL : 0x4b000000LL;
		int64_t inf_bits = isd ? 0x7ff0000000000000LL : 0x7f800000LL;
		int64_t qbit = isd ? 0x0008000000000000LL : 0x00400000LL;
		int ftoi_op = isd ? Odtosi : Ostosi;
		int itof_op = isd ? Osltof : Oswtof;
		int fgt_op = isd ? Ocgtd : Ocgts;
		Ref rx = (rtype(i.arg[0]) == RTmp) ? i.arg[0] : newtmp("rnd", k, fn);
		Ref bits = newtmp("rnd", ik, fn);
		Ref abs = newtmp("rnd", ik, fn);
		Ref sign = newtmp("rnd", ik, fn);
		Ref inrng = newtmp("rnd", ik, fn);
		Ref mask = newtmp("rnd", ik, fn);
		Ref safe_bits = newtmp("rnd", ik, fn);
		Ref rx_safe = newtmp("rnd", k, fn);
		Ref iv = newtmp("rnd", ik, fn);
		Ref t0 = newtmp("rnd", k, fn);
		Ref tbits = newtmp("rnd", ik, fn);
		Ref tsign = newtmp("rnd", ik, fn);
		Ref is_nan = newtmp("rnd", ik, fn);
		Ref nan_mask = newtmp("rnd", ik, fn);
		Ref nan_q = newtmp("rnd", ik, fn);
		Ref fb = newtmp("rnd", ik, fn);
		Ref diff = newtmp("rnd", ik, fn);
		Ref masked = newtmp("rnd", ik, fn);
		Ref rbits = newtmp("rnd", ik, fn);

		emit(Ocast, k, i.to, rbits, R);
		emit(Oxor, ik, rbits, fb, masked);
		emit(Oand, ik, masked, diff, mask);
		emit(Oxor, ik, diff, tsign, fb);
		emit(Oor, ik, fb, bits, nan_q);
		emit(Oand, ik, nan_q, nan_mask, getcon(qbit, fn));
		i0 = curi;
		fixarg(&i0->arg[1], ik, i0, fn);
		emit(Osub, ik, nan_mask, CON_Z, is_nan);
		i0 = curi;
		fixarg(&i0->arg[0], ik, i0, fn);
		emit(Ocultl, ik, is_nan, getcon(inf_bits, fn), abs);
		i0 = curi;
		fixarg(&i0->arg[0], ik, i0, fn);
		emit(Oor, ik, tsign, tbits, sign);
		if (i.op != Oftrunc) {
			Ref adj = newtmp("rnd", ik, fn);
			Ref iv2 = newtmp("rnd", ik, fn);
			Ref t = newtmp("rnd", k, fn);
			emit(Ocast, ik, tbits, t, R);
			emit(itof_op, k, t, iv2, R);
			emit(i.op == Ofloor ? Osub : Oadd, ik, iv2, iv, adj);
			if (i.op == Ofloor)
				emit(fgt_op, ik, adj, t0, rx_safe);
			else
				emit(fgt_op, ik, adj, rx_safe, t0);
		} else {
			emit(Ocast, ik, tbits, t0, R);
		}
		emit(itof_op, k, t0, iv, R);
		emit(ftoi_op, ik, iv, rx_safe, R);
		emit(Ocast, k, rx_safe, safe_bits, R);
		emit(Oand, ik, safe_bits, bits, mask);
		emit(Osub, ik, mask, CON_Z, inrng);
		i0 = curi;
		fixarg(&i0->arg[0], ik, i0, fn);
		emit(Ocultl, ik, inrng, abs, getcon(thresh, fn));
		i0 = curi;
		fixarg(&i0->arg[1], ik, i0, fn);
		emit(Oxor, ik, sign, bits, abs);
		emit(Oand, ik, abs, bits, getcon(abs_mask, fn));
		i0 = curi;
		fixarg(&i0->arg[1], ik, i0, fn);
		emit(Ocast, ik, bits, rx, R);
		if (!req(rx, i.arg[0])) {
			emit(Ocopy, k, rx, i.arg[0], R);
			i0 = curi;
			fixarg(&i0->arg[0], k, i0, fn);
		}
		return;
	}
	if (i.op == Orotr) {
		int k = i.cls;
		int W = KWIDE(k) ? 64 : 32;
		if (rtype(i.arg[1]) == RCon && fn->con[i.arg[1].val].type == CBits) {
			int sh = (int)(fn->con[i.arg[1].val].bits.i & (W - 1));
			if (sh == 0) {
				emit(Ocopy, k, i.to, i.arg[0], R);
				i0 = curi;
				fixarg(&i0->arg[0], k, i0, fn);
				return;
			}
			Ref r0 = newtmp("ror", k, fn);
			Ref r1 = newtmp("ror", k, fn);
			emit(Oor, k, i.to, r0, r1);
			emit(Oshl, k, r1, i.arg[0], getcon(W - sh, fn));
			i0 = curi;
			fixarg(&i0->arg[0], k, i0, fn);
			emit(Oshr, k, r0, i.arg[0], getcon(sh, fn));
			i0 = curi;
			fixarg(&i0->arg[0], k, i0, fn);
			return;
		}
		Ref r0 = newtmp("ror", k, fn);
		Ref r1 = newtmp("ror", k, fn);
		Ref nk = newtmp("ror", Kw, fn);
		emit(Oor, k, i.to, r0, r1);
		emit(Oshl, k, r1, i.arg[0], nk);
		i0 = curi;
		fixarg(&i0->arg[0], k, i0, fn);
		emit(Oshr, k, r0, i.arg[0], i.arg[1]);
		i0 = curi;
		fixarg(&i0->arg[0], k, i0, fn);
		fixarg(&i0->arg[1], Kw, i0, fn);
		emit(Osub, Kw, nk, CON_Z, i.arg[1]);
		i0 = curi;
		fixarg(&i0->arg[0], Kw, i0, fn);
		fixarg(&i0->arg[1], Kw, i0, fn);
		return;
	}
	if (i.op != Onop) {
		emiti(i);
		i0 = curi; /* fixarg() can change curi */
		fixarg(&i0->arg[0], argcls(&i, 0), i0, fn);
		fixarg(&i0->arg[1], argcls(&i, 1), i0, fn);
	}
}

static void
seljmp(Blk *b, Fn *fn)
{
	/* TODO: replace cmp+jnz with beq/bne/blt[u]/bge[u] */
	if (b->jmp.type == Jjnz || b->jmp.type == Jjtbl)
		fixarg(&b->jmp.arg, Kw, 0, fn);
}

void
rv64_isel(Fn *fn)
{
	Blk *b, **sb;
	Ins *i;
	Phi *p;
	uint n;
	int al, maxa = 1;
	int64_t sz;

	/* assign slots to fast allocs */
	b = fn->start;
	/* specific to NAlign == 3 */ /* or change n=16 and sz /= 4 below */
	/* Largest alignment first: every size is rounded to its own
	 * alignment, so each slot offset stays a multiple of it (an
	 * alloc16 after an alloc4 used to land 4 bytes off). */
	for (al=Oalloc1, n=16; al>=Oalloc; al--, n/=2)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (i->op == al) {
				if (rtype(i->arg[0]) != RCon)
					break;
				sz = fn->con[i->arg[0].val].bits.i;
				if (sz < 0 || sz >= INT_MAX-15)
					err("invalid alloc size %"PRId64, sz);
				sz = (sz + n-1) & -n;
				sz /= 4;
				if (sz > INT_MAX - fn->slot)
					die("alloc too large");
				fn->tmp[i->to.val].slot = fn->slot;
				if ((int)(n / 4) > maxa)
					maxa = (int)(n / 4);
				fn->slot += sz;
				*i = (Ins){.op = Onop};
			}
	/* Frame bases are 16-byte aligned: keep the slot area a multiple
	 * of the largest alloc alignment so offsets from either end stay
	 * aligned (both 0 + 4*s and -4*(fn->slot - s)). */
	if (maxa > 1) {
		int rem = fn->slot & (maxa - 1);
		if (rem) {
			int pad = maxa - rem;
			if (pad > INT_MAX - fn->slot)
				die("alloc too large");
			fn->slot += pad;
		}
	}

	for (b=fn->start; b; b=b->link) {
		curi = &insb[NIns];
		for (sb=(Blk*[3]){b->s1, b->s2, 0}; *sb; sb++)
			for (p=(*sb)->phi; p; p=p->link) {
				for (n=0; p->blk[n] != b; n++)
					assert(n+1 < p->narg);
				fixarg(&p->arg[n], p->cls, 0, fn);
			}
		if (b->jmp.type == Jjtbl) {
			uint32_t jk, jp;
			for (jk = 0; jk < b->njtbl; jk++) {
				Blk *jt = b->jtbl[jk];
				if (jt == b->s1)
					continue;
				for (jp = 0; jp < jk; jp++)
					if (b->jtbl[jp] == jt)
						break;
				if (jp < jk)
					continue;
				for (p=jt->phi; p; p=p->link) {
					for (n=0; p->blk[n] != b; n++)
						assert(n+1 < p->narg);
					fixarg(&p->arg[n], p->cls, 0, fn);
				}
			}
		}
		seljmp(b, fn);
		for (i=&b->ins[b->nins]; i!=b->ins;)
			sel(*--i, fn);
		idup(b, curi, &insb[NIns]-curi);
	}

	if (debug['I']) {
		fprintf(stderr, "\n> After instruction selection:\n");
		printfn(fn, stderr);
	}
}
