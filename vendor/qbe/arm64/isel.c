#include "all.h"

enum Imm {
	Iother,
	Iplo12,
	Iphi12,
	Iplo24,
	Inlo12,
	Inhi12,
	Inlo24
};

static enum Imm
imm(Con *c, int k, int64_t *pn)
{
	int64_t n;
	int i;

	if (c->type != CBits)
		return Iother;
	n = c->bits.i;
	if (k == Kw)
		n = (int32_t)n;
	i = Iplo12;
	if (n < 0) {
		i = Inlo12;
		n = -(uint64_t)n;
	}
	*pn = n;
	if ((n & 0x000fff) == n)
		return i;
	if ((n & 0xfff000) == n)
		return i + 1;
	if ((n & 0xffffff) == n)
		return i + 2;
	return Iother;
}

int
arm64_logimm(uint64_t x, int k)
{
	uint64_t n;

	if (k == Kw)
		x = (x & 0xffffffff) | x << 32;
	if (x & 1)
		x = ~x;
	if (x == 0)
		return 0;
	if (x == 0xaaaaaaaaaaaaaaaa)
		return 1;
	n = x & 0xf;
	if (0x1111111111111111 * n == x)
		goto Check;
	n = x & 0xff;
	if (0x0101010101010101 * n == x)
		goto Check;
	n = x & 0xffff;
	if (0x0001000100010001 * n == x)
		goto Check;
	n = x & 0xffffffff;
	if (0x0000000100000001 * n == x)
		goto Check;
	n = x;
Check:
	return (n & (n + (n & -n))) == 0;
}

int
arm64_fpimm(Con *c, int k)
{
	uint64_t b;
	uint exp;

	if (c->type != CBits)
		return 0;
	if (k == Kd) {
		b = (uint64_t)c->bits.i;
		if (b == 0)
			return 1;
		if ((b & 0xffffffffffffULL) != 0)
			return 0;
		exp = (uint)((b >> 52) & 0x7ff);
		return 1020 <= exp && exp <= 1027;
	}
	if (k == Ks) {
		b = (uint32_t)c->bits.i;
		if (b == 0)
			return 1;
		if ((b & 0x7ffffU) != 0)
			return 0;
		exp = (uint)((b >> 23) & 0xff);
		return 124 <= exp && exp <= 131;
	}
	return 0;
}

/* x with its 16 bits from sh on set to v */
static uint64_t
sethalf(uint64_t x, int sh, uint64_t v)
{
	return (x & ~((uint64_t)0xffff << sh)) | v << sh;
}

/* The shortest code found that makes u in a register of class k: MOVZ, MOVN or
 * ORR, and a MOVK for each 16 bits that differ from what that sets.
 *
 * For ORR it tries u, each half of u repeated, and u with one half in the place
 * of another.  That finds a pattern with another start or end, as a division by
 * 3 needs.  LLVM's expandMOVImm tries the same.  A write of 32 bits clears the
 * others, so that serves where it is shorter. */
ArmMov
arm64_mov(uint64_t u, int k)
{
	ArmMov m;
	uint64_t try[6], x;
	int w, a, b, c, n, t;

	if (k == Kw)
		u = (uint32_t)u;
	m.n = 5;
	for (;; k=Kw) {
		w = k == Kl ? 64 : 32;
		for (a=0; a<w && m.n>1; a+=16) {
			x = u >> a & 0xffff;
			try[0] = x << a;
			try[1] = sethalf(-(uint64_t)1, a, x);
			try[2] = u;
			try[3] = x * 0x0001000100010001;
			for (n=4, b=(a+16)%w; b!=a && n<6; b=(b+16)%w)
				try[n++] = sethalf(u, b, x);
			for (t=0; t<n; t++) {
				x = k == Kl ? try[t] : (uint32_t)try[t];
				if (t > 1 && !arm64_logimm(x, k))
					continue;
				for (c=1, b=0; b<w; b+=16)
					c += (x >> b & 0xffff) != (u >> b & 0xffff);
				if (c < m.n)
					m = (ArmMov){x, k, c, t > 1 ? 'o' : t ? 'n' : 'z', a};
			}
		}
		if (k == Kw || u >> 32)
			return m;
	}
}

static void
fixarg(Ref *pr, int k, int phi, Fn *fn)
{
	char buf[32];
	Con *c, cc;
	Ref r0, r1, r2, r3;
	int s, n;

	r0 = *pr;
	switch (rtype(r0)) {
	case RCon:
		c = &fn->con[r0.val];
		if (T.apple
		&& c->type == CAddr
		&& (c->sym.type & SThr)) {
			r1 = newtmp("isel", Kl, fn);
			*pr = r1;
			if (c->bits.i) {
				r2 = newtmp("isel", Kl, fn);
				cc = (Con){.type = CBits};
				cc.bits.i = c->bits.i;
				r3 = newcon(&cc, fn);
				emit(Oadd, Kl, r1, r2, r3);
				r1 = r2;
			}
			emit(Ocopy, Kl, r1, TMP(R0), R);
			r1 = newtmp("isel", Kl, fn);
			r2 = newtmp("isel", Kl, fn);
			emit(Ocall, 0, R, r1, CALL(33));
			emit(Ocopy, Kl, TMP(R0), r2, R);
			emit(Oload, Kl, r1, r2, R);
			cc = *c;
			cc.bits.i = 0;
			r3 = newcon(&cc, fn);
			emit(Ocopy, Kl, r2, r3, R);
			break;
		}
		if (KBASE(k) == 0 && phi)
			return;
		r1 = newtmp("isel", k, fn);
		if (k == Kv) {
			if (c->type == CVec
			&& ((c->bits.i == 0 && c->hi == 0)
			 || (c->bits.i == -1 && c->hi == -1))) {
				emit(Ocopy, Kv, r1, r0, R);
			} else {
				assert(c->type == CVec);
				n = stashvec(c->bits.i, c->hi);
				vgrow(&fn->con, ++fn->ncon);
				c = &fn->con[fn->ncon-1];
				*c = (Con){.type = CAddr};
				if (objmode) {
					c->sym = (Sym){.type = SPool, .id = n};
				} else {
					sprintf(buf, "\"%sfp%d\"", T.asloc, n);
					c->sym.id = intern(buf);
					setalign(c->sym.id, 16u);
				}
				r2 = newtmp("isel", Kl, fn);
				emit(Oload, Kv, r1, r2, R);
				emit(Ocopy, Kl, r2, CON(c-fn->con), R);
			}
		} else if (KBASE(k) == 0 || arm64_fpimm(c, k)) {
			emit(Ocopy, k, r1, r0, R);
		} else {
			n = stashbits(c->bits.i, KWIDE(k) ? 8 : 4);
			vgrow(&fn->con, ++fn->ncon);
			c = &fn->con[fn->ncon-1];
			*c = (Con){.type = CAddr};
			if (objmode) {
				c->sym = (Sym){.type = SPool, .id = n};
			} else {
				sprintf(buf, "\"%sfp%d\"", T.asloc, n);
				c->sym.id = intern(buf);
				/* stashbits only reuses slots at least this wide. */
				setalign(c->sym.id, KWIDE(k) ? 8u : 4u);
			}
			r2 = newtmp("isel", Kl, fn);
			emit(Oload, k, r1, r2, R);
			emit(Ocopy, Kl, r2, CON(c-fn->con), R);
		}
		*pr = r1;
		break;
	case RTmp:
		s = fn->tmp[r0.val].slot;
		if (s == -1)
			break;
		r1 = newtmp("isel", Kl, fn);
		emit(Oaddr, Kl, r1, SLOT(s), R);
		*pr = r1;
		break;
	}
}

static Ins *blkdef(Blk *, Ins *, Ref, Fn *);

static Ins *
ssadef(Ref r, Fn *fn)
{
	if (rtype(r) != RTmp || isreg(r))
		return 0;
	if (fn->tmp[r.val].slot != -1)
		return 0;
	if (fn->tmp[r.val].ndef != 1)
		return 0;
	return fn->tmp[r.val].def;
}

static int
iskltmp(Ref r, Fn *fn)
{
	return rtype(r) == RTmp
		&& !isreg(r)
		&& fn->tmp[r.val].slot == -1
		&& fn->tmp[r.val].cls == Kl;
}

static int
iskwtmp(Ref r, Fn *fn)
{
	return rtype(r) == RTmp
		&& !isreg(r)
		&& fn->tmp[r.val].slot == -1
		&& fn->tmp[r.val].cls == Kw;
}

static Ins *
signedidx(Ref r, Blk *b, Ins *cur, Fn *fn)
{
	Ins *d = ssadef(r, fn);

	if (!d || d->op != Oextsw || !iskwtmp(d->arg[0], fn))
		return 0;
	return b && fn->tmp[r.val].bid == b->id && cur && d >= cur ? 0 : d;
}

static Ins *
extidx(Ref r, Blk *b, Ins *cur, Fn *fn)
{
	Ins *d = ssadef(r, fn);

	if (!d)
		return 0;
	if (d->op == Oextsw) {
		if (!iskwtmp(d->arg[0], fn))
			return 0;
	} else if (d->op == Oextuw) {
		if (!iskwtmp(d->arg[0], fn) && !iskltmp(d->arg[0], fn))
			return 0;
	} else
		return 0;
	return b && fn->tmp[r.val].bid == b->id && cur && d >= cur ? 0 : d;
}

/* A different block may already have been selected and copied by idup. */
static void
dropdef(Ins *d, Blk *b, Fn *fn, int *dead_xblk)
{
	Tmp *t = &fn->tmp[d->to.val];
	if (t->nuse)
		return;
	if (t->bid != b->id) {
		*dead_xblk = 1;
		return;
	}
	chuse(d->arg[0], -1, fn);
	chuse(d->arg[1], -1, fn);
	*d = (Ins){.op = Onop};
}

static int
selcmp_ex(Ref arg[2], int k, int eqne, Blk *b, Ins *cur, Fn *fn, int *dead_xblk)
{
	Ref r, *iarg;
	Con *c;
	int swap, cmp, fix;
	int64_t n;

	if (KBASE(k) == 1) {
		fix = 1;
		if (rtype(arg[1]) == RCon) {
			c = &fn->con[arg[1].val];
			if (c->type == CBits
			&& ((k == Kd && c->bits.i == 0)
			 || (k == Ks && (uint32_t)c->bits.i == 0)))
				fix = 0;
		}
		emit(Oafcmp, k, R, arg[0], arg[1]);
		iarg = curi->arg;
		fixarg(&iarg[0], k, 0, fn);
		if (fix)
			fixarg(&iarg[1], k, 0, fn);
		return 0;
	}
	swap = rtype(arg[0]) == RCon;
	if (swap) {
		r = arg[1];
		arg[1] = arg[0];
		arg[0] = r;
	}
	/* Fuse `and t, a, b; cmp t, #0` (eq/ne, single-use t in same block) -> `tst a, b` */
	if (eqne && b && rtype(arg[1]) == RCon) {
		c = &fn->con[arg[1].val];
		if (c->type == CBits && (k == Kw ? (int32_t)c->bits.i == 0 : c->bits.i == 0)) {
			Ins *d = blkdef(b, cur, arg[0], fn);
			if (d && d->op == Oand && d->cls == k && fn->tmp[arg[0].val].nuse == 1) {
				Ref a0 = d->arg[0], a1 = d->arg[1];
				int fix1 = 1;
				if (rtype(a0) == RCon && rtype(a1) != RCon) {
					r = a0;
					a0 = a1;
					a1 = r;
				}
				if (rtype(a1) == RCon) {
					Con *mc = &fn->con[a1.val];
					if (mc->type == CBits && arm64_logimm(mc->bits.i, k))
						fix1 = 0;
				}
				emit(Oatst, k, R, a0, a1);
				iarg = curi->arg;
				fixarg(&iarg[0], k, 0, fn);
				if (fix1)
					fixarg(&iarg[1], k, 0, fn);
				chuse(arg[0], -1, fn);
				*d = (Ins){.op = Onop};
				return 0;
			}
			/* Fuse `rem/urem t, x, +/-2^k; cmp t, #0` (eq/ne, single-use t) -> `tst x, #(2^k - 1)` */
			if (d && (d->op == Orem || d->op == Ourem) && d->cls == k
			&& fn->tmp[arg[0].val].nuse == 1 && rtype(d->arg[1]) == RCon) {
				Con *dc = &fn->con[d->arg[1].val];
				if (dc->type == CBits) {
					int64_t dv = KWIDE(k) ? dc->bits.i : (int64_t)(int32_t)dc->bits.i;
					uint64_t ad = (d->op == Ourem)
						? (KWIDE(k) ? (uint64_t)dc->bits.i : (uint64_t)(uint32_t)dc->bits.i)
						: (dv < 0 ? (uint64_t)(-(dv + 1)) + 1ULL : (uint64_t)dv);
					if (ad >= 2 && (ad & (ad - 1)) == 0) {
						uint64_t mask = ad - 1;
						if (arm64_logimm((int64_t)mask, k)) {
							emit(Oatst, k, R, d->arg[0], getcon((int64_t)mask, fn));
							iarg = curi->arg;
							fixarg(&iarg[0], k, 0, fn);
							chuse(arg[0], -1, fn);
							*d = (Ins){.op = Onop};
							return 0;
						}
					}
				}
			}
		}
	}
	fix = 1;
	cmp = Oacmp;
	r = arg[1];
	if (rtype(r) == RCon) {
		c = &fn->con[r.val];
		switch (imm(c, k, &n)) {
		default:
			break;
		case Iplo12:
		case Iphi12:
			r = getcon(n, fn);
			fix = 0;
			break;
		case Inlo12:
		case Inhi12:
			cmp = Oacmn;
			r = getcon(n, fn);
			fix = 0;
			break;
		}
	}
	if (k == Kl && cmp == Oacmp && fix)
	for (int j=1; j>=0; j--) {
		Ins *d = signedidx(arg[j], b, cur, fn);
		if (!d)
			continue;
		emit(Oacmpsx, Kl, R, arg[1-j], d->arg[0]);
		iarg = curi->arg;
		fixarg(&iarg[0], Kl, 0, fn);
		fixarg(&iarg[1], Kw, 0, fn);
		chuse(arg[j], -1, fn);
		chuse(d->arg[0], +1, fn);
		dropdef(d, b, fn, dead_xblk);
		return j ? swap : !swap;
	}
	emit(cmp, k, R, arg[0], r);
	iarg = curi->arg;
	fixarg(&iarg[0], k, 0, fn);
	if (fix)
		fixarg(&iarg[1], k, 0, fn);
	return swap;
}

static int
callable(Ref r, Fn *fn)
{
	Con *c;

	if (rtype(r) == RTmp)
		return 1;
	if (rtype(r) == RCon) {
		c = &fn->con[r.val];
		if (c->type == CAddr)
		if (c->bits.i == 0)
			return 1;
	}
	return 0;
}

static Ins *
blkdef(Blk *b, Ins *cur, Ref r, Fn *fn)
{
	Ins *d;

	if (rtype(r) != RTmp || isreg(r))
		return 0;
	if (fn->tmp[r.val].slot != -1)
		return 0;
	if (fn->tmp[r.val].bid != b->id || fn->tmp[r.val].ndef != 1)
		return 0;
	d = fn->tmp[r.val].def;
	if (!d || d < b->ins || d >= cur)
		return 0;
	return d;
}

/* whether r is the address of a symbol, which an instruction makes in a register */
static int
issymaddr(Ref r, Fn *fn)
{
	Con *c;

	if (rtype(r) != RCon)
		return 0;
	c = &fn->con[r.val];
	return c->type == CAddr && !(c->sym.type & SThr);
}

static int
seladdr(Ref *pr, int sz, Blk *b, Ins *cur, Fn *fn, int *dead_xblk)
{
	Ref addr, a0, a1, base, rhs, idx;
	Ins *def, *shl, *ext;
	Con *c;
	Mem *m;
	int64_t off, s;
	int side;

	addr = *pr;
	/* A local fixed allocation is already an FP-relative slot. Preserve
	 * that representation for memory operations and avoid an address temp. */
	if (rtype(addr) == RTmp && fn->tmp[addr.val].slot >= 0) {
		*pr = SLOT(fn->tmp[addr.val].slot);
		chuse(addr, -1, fn);
		return 1;
	}
	def = blkdef(b, cur, addr, fn);
	if (!def || (def->op != Oadd && def->op != Osub) || def->cls != Kl)
		return 0;
	a0 = def->arg[0];
	a1 = def->arg[1];

	/* Slot indices are four-byte units. Stay in the local region so the
	 * spill-pair pass cannot mistake a user address for a private spill.
	 * Only slot + displacement folds: slot - k would select the wrong slot. */
	for (side = 0; def->op == Oadd && side < 2; side++) {
		Ref local = def->arg[side], disp = def->arg[1-side];
		if (rtype(local) != RTmp || fn->tmp[local.val].slot < 0 || rtype(disp) != RCon)
			continue;
		int slot = fn->tmp[local.val].slot;
		c = &fn->con[disp.val];
		off = c->bits.i;
		if (c->type != CBits || off < 0 || off % 4 || off / 4 >= fn->slot-slot
		|| off / 4 >= (1 << 28)-slot)
			continue;
		*pr = SLOT(slot + (int)(off/4));
		chuse(addr, -1, fn);
		if (fn->tmp[addr.val].nuse == 0) {
			chuse(local, -1, fn);
			*def = (Ins){.op = Onop};
		}
		return 1;
	}

	/* Mode A: unsigned scaled displacement, or a negative signed imm9. */
	base = R;
	c = 0;
	if ((iskltmp(a0, fn) || req(a0, TMP(SP)) || req(a0, TMP(R28))) && rtype(a1) == RCon) {
		base = a0;
		c = &fn->con[a1.val];
	} else if (def->op == Oadd && (iskltmp(a1, fn) || req(a1, TMP(SP)) || req(a1, TMP(R28))) && rtype(a0) == RCon) {
		base = a1;
		c = &fn->con[a0.val];
	}
	if (c && c->type == CBits) {
		off = c->bits.i;
		if (def->op == Osub) {
			if (off < 1 || off > 256)
				return 0;
			off = -off;
		}
		if ((off >= 0 && off <= (int64_t)4095 * sz && off % sz == 0)
		|| (off >= -256 && off < 0 && fn->tmp[addr.val].nuse == 1)) {
			if (req(base, TMP(SP))) {
				if (def->op != Oadd || off < 0)
					return 0;
				for (Ins *scan = def + 1; scan < cur; scan++)
					if (req(scan->to, TMP(SP)) || scan->op == Ocall || scan->op == Osalloc)
						return 0;
			}
			vgrow(&fn->mem, ++fn->nmem);
			m = &fn->mem[fn->nmem - 1];
			memset(m, 0, sizeof *m);
			m->offset.type = CBits;
			m->offset.bits.i = off;
			m->base = base;
			m->index = R;
			m->scale = 0;
			fixarg(&m->base, Kl, 0, fn);
			chuse(addr, -1, fn);
			chuse(m->base, +1, fn);
			if (fn->tmp[addr.val].nuse == 0) {
				chuse(def->arg[0], -1, fn);
				chuse(def->arg[1], -1, fn);
				*def = (Ins){.op = Onop};
			}
			*pr = MEM(fn->nmem - 1);
			return 1;
		}
		return 0;
	}

	/* Mode B: [base, idx, lsl #shift] or [base, idx] */
	if (issymaddr(a1, fn)) {
		a0 = def->arg[1];
		a1 = def->arg[0];
	}
	if (def->op != Oadd
	|| (!iskltmp(a0, fn) && !req(a0, TMP(R28)) && !issymaddr(a0, fn))
	|| (!iskltmp(a1, fn) && !req(a1, TMP(R28))))
		return 0;
	if (req(a0, TMP(R28)) && req(a1, TMP(R28)))
		return 0;

	for (side = 0; side < 2; side++) {
		base = side == 0 ? a0 : a1;
		rhs  = side == 0 ? a1 : a0;
		shl = ssadef(rhs, fn);
		if (!shl || shl->op != Oshl || shl->cls != Kl)
			continue;
		idx = shl->arg[0];
		if (!iskltmp(idx, fn) || rtype(shl->arg[1]) != RCon)
			continue;
		c = &fn->con[shl->arg[1].val];
		if (c->type != CBits)
			continue;
		s = c->bits.i;
		if (s < 0 || s > 3 || (1 << s) != sz)
			continue;
		ext = extidx(idx, b, cur, fn);
		break;
	}
	if (side == 2) {
		if (fn->tmp[addr.val].nuse != 1)
			return 0;
		shl = 0;
		base = a0;
		idx = a1;
		ext = extidx(a1, b, def, fn);
		if (!ext && (ext = extidx(a0, b, def, fn))) {
			base = a1;
			idx = a0;
		}
		sz = 1;
	}
	vgrow(&fn->mem, ++fn->nmem);
	m = &fn->mem[fn->nmem - 1];
	int scale = ext ? (ext->op == Oextsw ? -sz : (16 + sz)) : sz;
	*m = (Mem){.offset.type = CBits, .base = base,
		.index = ext ? ext->arg[0] : idx, .scale = scale};
	fixarg(&m->base, Kl, 0, fn);
	fixarg(&m->index, ext ? fn->tmp[ext->arg[0].val].cls : Kl, 0, fn);
	chuse(addr, -1, fn);
	chuse(m->base, +1, fn);
	chuse(m->index, +1, fn);
	dropdef(def, b, fn, dead_xblk);
	if (shl)
		dropdef(shl, b, fn, dead_xblk);
	if (ext)
		dropdef(ext, b, fn, dead_xblk);
	*pr = MEM(fn->nmem - 1);
	return 1;
}

static void
selatom(Ins *nw, Ins i, Fn *fn)
{
	int k, n;
	Ref r, e;
	Ins *i1;

	n = (i.op - Oatload8) % 4;
	if (INRANGE(i.op, Oatload8, Oatload64)) {
		emiti(i);
		fixarg(&curi->arg[0], Kl, 0, fn);
		return;
	}
	if (INRANGE(i.op, Oatstore8, Oatstore64)) {
		k = n == 3 ? Kl : Kw;
		emiti(i);
		i1 = curi;
		fixarg(&i1->arg[0], k, 0, fn);
		fixarg(&i1->arg[1], Kl, 0, fn);
		return;
	}
	k = i.cls;
	r = newtmp("isel", k, fn);
	if (!req(i.to, R))
		emit(Ocopy, k, i.to, r, R);
	/* Keep R0 (old) and R1 (scratch/new) live across the LL/SC loop so
	 * neither val/new nor addr can alias R0, R1, or IP1 (status). */
	emit(Ocopy, k, r, TMP(R0), R);
	emit(Ocopy, Kl, R, TMP(R1), R);
	if (nw) {
		emit(Oxcas8 + n, k, R, nw->arg[0], i.arg[1]);
		i1 = curi;
		fixarg(&i1->arg[0], k, 0, fn);
		fixarg(&i1->arg[1], Kl, 0, fn);
		emit(Ocopy, Kl, TMP(R1), CON_Z, R);
		if (n == 0 || n == 1 || (n == 2 && k == Kl)) {
			e = newtmp("isel", k, fn);
			emit(Ocopy, k, TMP(R0), e, R);
			emit(n == 0 ? Oextub : n == 1 ? Oextuh : Oextuw, k, e, i.arg[0], R);
			fixarg(&curi->arg[0], Kw, 0, fn);
		} else {
			emit(Ocopy, k, TMP(R0), i.arg[0], R);
			fixarg(&curi->arg[0], k, 0, fn);
		}
	} else {
		emit(i.op, k, R, i.arg[0], i.arg[1]);
		i1 = curi;
		fixarg(&i1->arg[0], k, 0, fn);
		fixarg(&i1->arg[1], Kl, 0, fn);
		emit(Ocopy, Kl, TMP(R1), CON_Z, R);
		emit(Ocopy, Kl, TMP(R0), CON_Z, R);
	}
}

static int
shift_info(Fn *fn, Ins *d, int alu_op, int *stype_out, int *sh_out)
{
	Con *sc;
	uint maxsh, sh;
	int stype;

	if (!d || KBASE(d->cls)
	|| rtype(d->arg[0]) != RTmp || isreg(d->arg[0]) || fn->tmp[d->arg[0].val].slot != -1
	|| rtype(d->arg[1]) != RCon)
		return 0;
	switch (d->op) {
	case Oshl: stype = 0; break;
	case Oshr: stype = 1; break;
	case Osar: stype = 2; break;
	case Orotr:
		if (alu_op == Oadd || alu_op == Osub)
			return 0;
		stype = 3;
		break;
	default:
		return 0;
	}
	sc = &fn->con[d->arg[1].val];
	maxsh = d->cls == Kl ? 63u : 31u;
	if (sc->type != CBits)
		return 0;
	if (d->op == Orotr) {
		sh = (uint)sc->bits.i & maxsh;
		if (sh == 0)
			return 0;
	} else {
		if (sc->bits.i < 1 || sc->bits.i > (int64_t)maxsh)
			return 0;
		sh = (uint)sc->bits.i;
	}
	*stype_out = stype;
	*sh_out = (int)sh;
	return 1;
}

static int
alu_shift_other(Fn *fn, Ins *u, Ref sh_ref, int sh_cls, Ref *rn_out)
{
	Ref other;

	if (KBASE(u->cls) || u->cls != sh_cls)
		return 0;
	switch (u->op) {
	case Oxandn:
		if (!req(u->arg[0], sh_ref))
			return 0;
		other = u->arg[1];
		break;
	case Osub:
		if (!req(u->arg[1], sh_ref))
			return 0;
		other = u->arg[0];
		break;
	case Oadd:
	case Oand:
	case Oor:
	case Oxor:
		if (req(u->arg[1], sh_ref))
			other = u->arg[0];
		else if (req(u->arg[0], sh_ref))
			other = u->arg[1];
		else
			return 0;
		break;
	default:
		return 0;
	}
	if (req(other, sh_ref) || rtype(other) != RTmp || isreg(other)
	|| fn->tmp[other.val].slot != -1)
		return 0;
	if (rn_out)
		*rn_out = other;
	return 1;
}

/* Whether integer constant u fits in a single AArch64 mov/movn/orr imm. */
static int
arm64_single_imm(uint64_t u, int cls)
{
	return arm64_mov(u, cls).n == 1;
}

/* Whether ui (an Oadd Kl) will be folded into a single load/store addressing
 * mode [base, idx] or [base, idx, lsl #s] by seladdr(), so madd cannot form. */
static int
arm64_add_folded_into_mem(Fn *fn, Ins *ui, Ref other)
{
	Tmp *at;
	Use *au;
	Ins *mi;

	if (ui->cls != Kl || (!iskltmp(other, fn) && !req(other, TMP(R28))))
		return 0;
	if (rtype(ui->to) != RTmp || isreg(ui->to))
		return 0;
	at = &fn->tmp[ui->to.val];
	if (at->nuse != 1)
		return 0;
	au = &at->use[0];
	if (au->type != UIns || au->bid != at->bid)
		return 0;
	mi = au->u.ins;
	if (isload(mi->op) && req(mi->arg[0], ui->to))
		return loadsz(mi) > 0;
	if (isstore(mi->op) && req(mi->arg[1], ui->to) && !req(mi->arg[0], ui->to))
		return storesz(mi) > 0;
	return 0;
}

/* Whether res has a single same-block Oadd/Osub user that arm64/enc.c can
 * fuse with mul into madd/msub (base + prod or base - prod). */
static int
arm64_mul_feeds_madd(Fn *fn, Ref res, int cls)
{
	Tmp *t;
	Use *u;
	Ins *ui;
	Ref other;

	if (rtype(res) != RTmp || isreg(res))
		return 0;
	t = &fn->tmp[res.val];
	if (t->nuse != 1)
		return 0;
	u = &t->use[0];
	if (u->type != UIns || u->bid != t->bid)
		return 0;
	ui = u->u.ins;
	if (ui->cls != cls)
		return 0;
	if (ui->op == Oadd) {
		if (req(ui->arg[0], res))
			other = ui->arg[1];
		else if (req(ui->arg[1], res))
			other = ui->arg[0];
		else
			return 0;
		if (rtype(other) != RTmp || req(other, res))
			return 0;
		return !arm64_add_folded_into_mem(fn, ui, other);
	}
	if (ui->op == Osub)
		return req(ui->arg[1], res)
			&& rtype(ui->arg[0]) == RTmp
			&& !req(ui->arg[0], res);
	return 0;
}

/* Whether mul(x, u) has a 32->64 sign/zero-extended operand and 32-bit
 * constant that AArch64 smull/umull can take directly. */
static int
arm64_mul_is_ext(Fn *fn, Ref x, int cls, uint64_t u)
{
	Ins *d;

	if (cls != Kl)
		return 0;
	if (rtype(x) == RTmp && !isreg(x) && fn->tmp[x.val].wide)
		return u <= UINT32_MAX;
	d = ssadef(x, fn);
	if (!d)
		return 0;
	if (d->op == Oextuw)
		return u <= UINT32_MAX;
	if (d->op == Oextsw)
		return (int64_t)u >= INT32_MIN && (int64_t)u <= INT32_MAX;
	return 0;
}

/* Classify an integer multiply res = mul(x, u) under AArch64's <=2-op cost
 * model (mirrors LLVM's AArch64ISelLowering::performMulCombine against a
 * single 3-cycle, 1/cycle-throughput mul):
 *   1: u = 2^tz               -> 1 op  (lsl #tz)
 *   2: u = (2^k + 1) << tz    -> 1 op (tz==0) or 2 ops (add lsl #k; lsl #tz)
 *   3: u = (2^k - 1), tz == 0 -> 2 ops (lsl #k; sub)
 *   0: > 2 ops (incl. (2^k - 1) << tz with tz > 0 like 56 = 7<<3, 112, 120),
 *      or a 2-op decomposition whose sole use feeds madd/msub or whose
 *      operand is a sign/zero extension for smull/umull -> keep as one mul.
 * Zero UB on all 32/64-bit constants (including UINT64_MAX). */
static int
arm64_mul_plan(Fn *fn, Ref res, Ref x, int cls, uint64_t u,
	uint64_t *odd_out, int *tz_out, int *k_out)
{
	uint64_t odd, p2, t;
	int maxsh = KWIDE(cls) ? 64 : 32;
	int tz = 0, k;

	if (maxsh == 32)
		u = (uint32_t)u;
	if (u < 2)
		return 0;
	odd = u;
	while ((odd & 1) == 0) {
		odd >>= 1;
		tz++;
	}
	if (tz >= maxsh)
		return 0;
	if (odd == 1) {
		if (odd_out) *odd_out = 1;
		if (tz_out) *tz_out = tz;
		if (k_out) *k_out = 0;
		return 1;
	}
	if (odd >= 3 && ((odd - 1) & (odd - 2)) == 0) {
		p2 = odd - 1;
		k = 0;
		for (t = p2; t > 1; t >>= 1)
			k++;
		if (k >= 1 && k < maxsh) {
			if (tz > 0 && (arm64_mul_feeds_madd(fn, res, cls)
			|| arm64_mul_is_ext(fn, x, cls, u)))
				return 0;
			if (odd_out) *odd_out = odd;
			if (tz_out) *tz_out = tz;
			if (k_out) *k_out = k;
			return 2;
		}
	}
	if (tz == 0 && odd >= 3 && odd != UINT64_MAX) {
		p2 = odd + 1;
		if ((p2 & (p2 - 1)) == 0) {
			k = 0;
			for (t = p2; t > 1; t >>= 1)
				k++;
			if (k >= 2 && k < maxsh) {
				if (arm64_mul_feeds_madd(fn, res, cls)
				|| arm64_mul_is_ext(fn, x, cls, u))
					return 0;
				if (odd_out) *odd_out = odd;
				if (tz_out) *tz_out = 0;
				if (k_out) *k_out = k;
				return 3;
			}
		}
	}
	return 0;
}

/* Convert constant power-of-2 multiplies into shifts and split (2^k + 1) << tz
 * (tz > 0, 2 ops total: add lsl #k + lsl #tz) in place before shift-folding
 * and addressing-mode analysis so the trailing shift folds into shifted ALU
 * ops and scaled loads/stores (e.g. struct strides 12, 20, 24, 40, 48). */
static void
lower_const_muls(Fn *fn)
{
	Blk *b;
	Ins *i, *ni;
	Con *c;
	Ref x;
	uint64_t u, odd;
	uint nins;
	int tz, k, plan, expanded = 0;

	for (b = fn->start; b; b = b->link) {
		ni = 0;
		nins = 0;
		for (i = b->ins; i < &b->ins[b->nins]; i++) {
			if (i->op != Omul || KBASE(i->cls)) {
				if (ni)
					addins(&ni, &nins, i);
				continue;
			}
			if (rtype(i->arg[1]) == RCon && rtype(i->arg[0]) != RCon) {
				x = i->arg[0];
				c = &fn->con[i->arg[1].val];
			} else if (rtype(i->arg[0]) == RCon && rtype(i->arg[1]) != RCon) {
				x = i->arg[1];
				c = &fn->con[i->arg[0].val];
			} else {
				if (ni)
					addins(&ni, &nins, i);
				continue;
			}
			if (c->type != CBits) {
				if (ni)
					addins(&ni, &nins, i);
				continue;
			}
			u = KWIDE(i->cls) ? (uint64_t)c->bits.i : (uint64_t)(uint32_t)c->bits.i;
			plan = arm64_mul_plan(fn, i->to, x, i->cls, u, &odd, &tz, &k);
			if (plan == 1) {
				Ins sh = {.op = Oshl, .cls = i->cls, .to = i->to,
					.arg = {x, getcon(tz, fn)}};
				if (ni)
					addins(&ni, &nins, &sh);
				else
					*i = sh;
			} else if (plan == 2 && tz > 0
			&& rtype(x) == RTmp && !isreg(x) && fn->tmp[x.val].slot == -1) {
				if (!ni) {
					ni = vnew(b->nins + 4, sizeof ni[0], PHeap);
					for (Ins *p = b->ins; p < i; p++)
						addins(&ni, &nins, p);
				}
				Ref t = newtmp("mul", i->cls, fn);
				Ins m = {.op = Omul, .cls = i->cls, .to = t,
					.arg = {x, getcon((int64_t)odd, fn)}};
				Ins s = {.op = Oshl, .cls = i->cls, .to = i->to,
					.arg = {t, getcon(tz, fn)}};
				addins(&ni, &nins, &m);
				addins(&ni, &nins, &s);
				expanded = 1;
			} else if (ni)
				addins(&ni, &nins, i);
		}
		if (ni) {
			idup(b, ni, nins);
			vfree(ni);
		}
	}
	if (expanded)
		filluse(fn);
}

static uchar *
mark_foldable_shifts(Fn *fn, const uint *ebb)
{
	uchar *fold = alloc(fn->ntmp);
	int t, stype, sh;

	for (t = Tmp0; t < fn->ntmp; t++) {
		Tmp *tp = &fn->tmp[t];
		if (tp->slot != -1 || tp->ndef != 1 || tp->nuse == 0 || !tp->def)
			continue;
		Ins *d = tp->def;
		if (!shift_info(fn, d, Oand, &stype, &sh))
			continue;
		Ref r = TMP(t);
		uint def_ebb = ebb[tp->bid];
		int ok = 1;
		for (uint n = 0; n < tp->nuse; n++) {
			Use *u = &tp->use[n];
			if (u->type != UIns || ebb[u->bid] != def_ebb) {
				ok = 0;
				break;
			}
			Ins *ui = u->u.ins;
			if (!shift_info(fn, d, ui->op, &stype, &sh)
			|| !alu_shift_other(fn, ui, r, d->cls, 0)) {
				ok = 0;
				break;
			}
		}
		if (ok)
			fold[t] = 1;
	}
	return fold;
}

static int
selshiftalu(Ins i, Blk *b, Ins *cur, Fn *fn, const uchar *fold_shift,
	const uint *ebb, int ntmp0, int *dead_xblk)
{
	int aop, stype, sh, side, best_side = -1;
	Ins *best_d = 0;
	Ref best_rn = R, best_sh = R;

	switch (i.op) {
	case Oadd: aop = Oaadd; break;
	case Osub: aop = Oasub; break;
	case Oand: aop = Oaand; break;
	case Oor:  aop = Oaor;  break;
	case Oxor: aop = Oaxor; break;
	case Oxandn: aop = Oabic; break;
	default: return 0;
	}
	for (side = 1; side >= 0; side--) {
		Ref sr = i.arg[side];
		Ins *d = blkdef(b, cur, sr, fn);
		if (!d && rtype(sr) == RTmp && !isreg(sr)
		&& (int)sr.val < ntmp0 && fold_shift[sr.val]
		&& ebb[fn->tmp[sr.val].bid] == ebb[b->id])
			d = ssadef(sr, fn);
		Ref rn;
		if (!d || !shift_info(fn, d, i.op, &stype, &sh))
			continue;
		if (!alu_shift_other(fn, &i, sr, d->cls, &rn))
			continue;
		int can = (fn->tmp[sr.val].nuse == 1)
			|| ((int)sr.val < ntmp0 && fold_shift[sr.val]);
		if (!can)
			continue;
		best_side = side;
		best_d = d;
		best_rn = rn;
		best_sh = sr;
		if (fn->tmp[sr.val].nuse == 1)
			break;
	}
	if (best_side >= 0) {
		shift_info(fn, best_d, i.op, &stype, &sh);
		Ins si = {
			.op = aop,
			.cls = i.cls,
			.to = i.to,
			.arg = {best_rn, best_d->arg[0]},
			.imm = (stype << 6) | sh,
		};
		emiti(si);
		Ref *iarg = curi->arg;
		fixarg(&iarg[0], i.cls, 0, fn);
		fixarg(&iarg[1], i.cls, 0, fn);
		chuse(best_sh, -1, fn);
		chuse(best_d->arg[0], +1, fn);
		dropdef(best_d, b, fn, dead_xblk);
		return 1;
	}
	return 0;
}

static void
sel(Ins i, Blk *b, Ins *cur, Fn *fn, const uchar *fold_shift,
	const uint *ebb, int ntmp0, int *dead_xblk)
{
	Ref *iarg, r;
	Ins *i0;
	Con *c;
	int ck, cc, fix1;
	int64_t n;

	if (i.op == Onop)
		return;
	if (INRANGE(i.op, Oalloc, Oalloc1)) {
		i0 = curi - 1;
		salloc(i.to, i.arg[0], fn);
		fixarg(&i0->arg[0], Kl, 0, fn);
		return;
	}
	if (iscmp(i.op, &ck, &cc)) {
		emit(Oflag, i.cls, i.to, R, R);
		i0 = curi;
		if (selcmp_ex(i.arg, ck, cc == Cieq || cc == Cine, b, cur, fn, dead_xblk))
			i0->op += cmpop(cc);
		else
			i0->op += cc;
		return;
	}
	if (i.op == Ocall)
	if (callable(i.arg[0], fn)) {
		emiti(i);
		return;
	}
	if (isload(i.op) || isvload(i.op)) {
		emiti(i);
		iarg = curi->arg;
		if (!seladdr(&iarg[0], loadsz(&i), b, cur, fn, dead_xblk))
			fixarg(&iarg[0], argcls(&i, 0), 0, fn);
		return;
	}
	if (isstore(i.op) || isvstore(i.op)) {
		emiti(i);
		iarg = curi->arg;
		/* Selection runs backwards: keep the address next to the store. */
		if (!seladdr(&iarg[1], storesz(&i), b, cur, fn, dead_xblk))
			fixarg(&iarg[1], argcls(&i, 1), 0, fn);
		if (!((i.op == Ostoreb || i.op == Ostoreh || i.op == Ostorevh
		    || i.op == Ostorew || i.op == Ostorevw || i.op == Ostorel)
		   && arm64_is_zcon(fn, iarg[0])))
			fixarg(&iarg[0], argcls(&i, 0), 0, fn);
		return;
	}
	fix1 = 1;
	if (INRANGE(i.op, Ovshl8, Ovshr64) && isconbits(fn, i.arg[1], &n)) {
		/* the instruction holds the count, which wraps */
		n &= (8 << (i.op - Ovshl8) % 4) - 1;
		if (n == 0) {
			i.op = Ocopy;
			i.arg[1] = R;
		} else
			i.arg[1] = getcon(n, fn);
		fix1 = 0;
	}
	if (KBASE(i.cls) == 0) {
		switch (i.op) {
		case Oadd:
			if (rtype(i.arg[0]) == RCon && rtype(i.arg[1]) != RCon) {
				r = i.arg[0];
				i.arg[0] = i.arg[1];
				i.arg[1] = r;
			}
			/* fall through */
		case Osub:
			if (i.op == Osub && arm64_is_zcon(fn, i.arg[0])) {
				i.op = Oneg;
				i.arg[0] = i.arg[1];
				i.arg[1] = R;
				fix1 = 0;
				break;
			}
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				switch (imm(c, i.cls, &n)) {
				case Iplo12:
				case Iphi12:
					i.arg[1] = getcon(n, fn);
					fix1 = 0;
					break;
				case Inlo12:
				case Inhi12:
					i.op = i.op == Oadd ? Osub : Oadd;
					i.arg[1] = getcon(n, fn);
					fix1 = 0;
					break;
				default:
					break;
				}
			}
			break;
		case Oshl:
		case Oshr:
		case Osar:
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				if (c->type == CBits) {
					n = c->bits.i;
					if (n >= 0 && n < (KWIDE(i.cls) ? 64 : 32)) {
						i.arg[1] = getcon(n, fn);
						fix1 = 0;
					}
				}
			}
			break;
		case Orotr:
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				if (c->type == CBits) {
					n = c->bits.i & (KWIDE(i.cls) ? 63 : 31);
					i.arg[1] = getcon(n, fn);
					fix1 = 0;
				}
			}
			break;
		case Orotl:
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				if (c->type == CBits) {
					int m = KWIDE(i.cls) ? 63 : 31;
					n = (-c->bits.i) & m;
					i.op = Orotr;
					i.arg[1] = getcon(n, fn);
					fix1 = 0;
				}
			}
			break;
		case Oand:
		case Oor:
		case Oxor:
			if (rtype(i.arg[0]) == RCon && rtype(i.arg[1]) != RCon) {
				r = i.arg[0];
				i.arg[0] = i.arg[1];
				i.arg[1] = r;
			}
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				if (c->type == CBits && arm64_logimm(c->bits.i, i.cls))
					fix1 = 0;
			}
			break;
		case Odiv:
		case Orem:
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				if (c->type == CBits) {
					int k = i.cls;
					int W = KWIDE(k) ? 64 : 32;
					int64_t d = KWIDE(k) ? c->bits.i : (int64_t)(int32_t)c->bits.i;
					int64_t min_d = KWIDE(k) ? INT64_MIN : (int64_t)INT32_MIN;
					if (d != min_d && (d >= 2 || d <= -2)) {
						uint64_t ad = d < 0 ? (uint64_t)(0ULL - (uint64_t)d) : (uint64_t)d;
						Ref rx = i.arg[0];
						int need_fix_x = (rtype(rx) == RCon
							|| (rtype(rx) == RTmp && fn->tmp[rx.val].slot != -1));
						if (need_fix_x)
							rx = newtmp("div", k, fn);

						if ((ad & (ad - 1ULL)) == 0) {
							int sh = 0;
							while ((1ULL << sh) != ad)
								sh++;
							Ref q, t2;
							if (i.op == Orem) {
								q = newtmp("div", k, fn);
								Ins si = {.op = Oasub, .cls = k, .to = i.to,
									.arg = {rx, q}, .imm = sh};
								emiti(si);
							} else if (d < 0) {
								q = newtmp("div", k, fn);
								emit(Oneg, k, i.to, q, R);
							} else {
								q = i.to;
							}
							t2 = newtmp("div", k, fn);
							emit(Osar, k, q, t2, getcon(sh, fn));
							if (sh == 1) {
								Ins si = {.op = Oaadd, .cls = k, .to = t2,
									.arg = {rx, rx}, .imm = (1 << 6) | (W - 1)};
								emiti(si);
							} else {
								Ref t0 = newtmp("div", k, fn);
								Ins si = {.op = Oaadd, .cls = k, .to = t2,
									.arg = {rx, t0}, .imm = (1 << 6) | (W - sh)};
								emiti(si);
								emit(Osar, k, t0, rx, getcon(W - 1, fn));
							}
						} else {
							MagicS mg = KWIDE(k) ? magic_s64(d) : magic_s32((int32_t)d);
							Ref q, q2, q1, q0;
							if (i.op == Orem) {
								Ref prod = newtmp("div", k, fn);
								Ref dreg = newtmp("div", k, fn);
								q = newtmp("div", k, fn);
								emit(Osub, k, i.to, rx, prod);
								emit(Omul, k, prod, q, dreg);
								emit(Ocopy, k, dreg, getcon(d, fn), R);
							} else {
								q = i.to;
							}
							q2 = newtmp("div", k, fn);
							{
								Ins si = {.op = Oaadd, .cls = k, .to = q,
									.arg = {q2, q2}, .imm = (1 << 6) | (W - 1)};
								emiti(si);
							}
							if (mg.s > 0) {
								q1 = newtmp("div", k, fn);
								emit(Osar, k, q2, q1, getcon(mg.s, fn));
							} else {
								q1 = q2;
							}
							if (mg.add != 0) {
								q0 = newtmp("div", k, fn);
								emit(mg.add > 0 ? Oadd : Osub, k, q1, q0, rx);
							} else {
								q0 = q1;
							}
							if (KWIDE(k)) {
								Ref mreg = newtmp("div", Kl, fn);
								emit(Osmulh, Kl, q0, rx, mreg);
								emit(Ocopy, Kl, mreg, getcon(mg.m, fn), R);
							} else {
								Ref x64 = newtmp("div", Kl, fn);
								Ref mreg = newtmp("div", Kl, fn);
								Ref p64 = newtmp("div", Kl, fn);
								Ref q64 = newtmp("div", Kl, fn);
								emit(Ocopy, Kw, q0, q64, R);
								emit(Osar, Kl, q64, p64, getcon(32, fn));
								emit(Omul, Kl, p64, x64, mreg);
								emit(Ocopy, Kl, mreg, getcon(mg.m, fn), R);
								emit(Oextsw, Kl, x64, rx, R);
							}
						}
						if (need_fix_x) {
							if (rtype(i.arg[0]) == RCon)
								emit(Ocopy, k, rx, i.arg[0], R);
							else
								emit(Oaddr, Kl, rx, SLOT(fn->tmp[i.arg[0].val].slot), R);
						}
						return;
					}
				}
			}
			break;
		case Omul:
			if (rtype(i.arg[0]) == RCon && rtype(i.arg[1]) != RCon) {
				r = i.arg[0];
				i.arg[0] = i.arg[1];
				i.arg[1] = r;
			}
			if (rtype(i.arg[1]) == RCon) {
				c = &fn->con[i.arg[1].val];
				if (c->type == CBits) {
					uint64_t u = KWIDE(i.cls) ? (uint64_t)c->bits.i : (uint64_t)(uint32_t)c->bits.i;
					uint64_t odd;
					int tz, sh, plan = arm64_mul_plan(fn, i.to, i.arg[0], i.cls, u, &odd, &tz, &sh);
					if (plan == 1) {
						i.op = Oshl;
						i.arg[1] = getcon(tz, fn);
						fix1 = 0;
					} else if (plan == 2) {
						if (tz == 0) {
							Ins si = {.op = Oaadd, .cls = i.cls, .to = i.to,
								.arg = {i.arg[0], i.arg[0]}, .imm = sh};
							emiti(si);
							iarg = curi->arg;
							fixarg(&iarg[0], i.cls, 0, fn);
							iarg[1] = iarg[0];
						} else {
							Ref r1 = newtmp("mul", i.cls, fn);
							emit(Oshl, i.cls, i.to, r1, getcon(tz, fn));
							Ins si = {.op = Oaadd, .cls = i.cls, .to = r1,
								.arg = {i.arg[0], i.arg[0]}, .imm = sh};
							emiti(si);
							iarg = curi->arg;
							fixarg(&iarg[0], i.cls, 0, fn);
							iarg[1] = iarg[0];
						}
						return;
					} else if (plan == 3) {
						Ref r1 = newtmp("mul", i.cls, fn);
						Ref x = i.arg[0];
						emit(Osub, i.cls, i.to, r1, x);
						iarg = curi->arg;
						fixarg(&iarg[1], i.cls, 0, fn);
						emit(Oshl, i.cls, r1, iarg[1], getcon(sh, fn));
						return;
					}
				}
			}
			break;
		}
		if (fix1 && (i.op == Oadd || i.op == Osub || i.op == Oand
		|| i.op == Oor || i.op == Oxor || i.op == Oxandn)
		&& selshiftalu(i, b, cur, fn, fold_shift, ebb, ntmp0, dead_xblk))
			return;
	}
	emiti(i);
	iarg = curi->arg; /* fixarg() can change curi */
	fixarg(&iarg[0], argcls(&i, 0), 0, fn);
	if (fix1)
		fixarg(&iarg[1], argcls(&i, 1), 0, fn);
}

static Ins *
selsel(Fn *fn, Blk *b, Ins *i, int *dead_xblk)
{
	Ref r, cr[2];
	Ins *isel0, *isel1, *ir, *first_sel;
	int ck, cc, nsels, k, swap;

	assert(i->op == Osel1);
	for (isel0 = i; isel0 > b->ins; isel0--) {
		if (isel0->op == Osel0)
			break;
		assert(isel0->op == Osel1);
	}
	assert(isel0->op == Osel0);
	r = isel0->arg[0];
	ir = 0;
	for (Ins *p = isel0; p > b->ins;) {
		--p;
		if (req(p->to, r)) {
			ir = p;
			break;
		}
	}
	if (ir && rtype(r) == RTmp && fn->tmp[r.val].nuse == 1
	&& iscmp(ir->op, &ck, &cc)
	&& !isreg(ir->arg[0]) && !isreg(ir->arg[1])) {
		cr[0] = ir->arg[0];
		cr[1] = ir->arg[1];
		*ir = (Ins){.op = Onop};
	} else {
		cr[0] = r;
		cr[1] = CON_Z;
		ck = Kw;
		cc = Cine;
	}
	nsels = 0;
	for (isel1 = i; isel1 > isel0; --isel1) {
		emit(Oxsel + cc, isel1->cls, isel1->to, isel1->arg[0], isel1->arg[1]);
		nsels++;
	}
	first_sel = curi;
	swap = selcmp_ex(cr, ck, cc == Cieq || cc == Cine, b, isel0, fn, dead_xblk);
	if (swap) {
		int swcc = cmpop(cc);
		for (k = 0; k < nsels; k++)
			first_sel[k].op = Oxsel + swcc;
	}
	for (k = 0; k < nsels; k++) {
		int ksel = first_sel[k].cls;
		if (!(KBASE(ksel) == 0 && arm64_is_zcon(fn, first_sel[k].arg[0])))
			fixarg(&first_sel[k].arg[0], ksel, 0, fn);
		if (!(KBASE(ksel) == 0 && arm64_is_zcon(fn, first_sel[k].arg[1])))
			fixarg(&first_sel[k].arg[1], ksel, 0, fn);
	}
	*isel0 = (Ins){.op = Onop};
	return isel0;
}

static void
seljmp(Blk *b, Fn *fn, int *dead_xblk)
{
	Ref r;
	Ins *i, *ir;
	int ck, cc, use;

	if (b->jmp.type == Jret0
	|| b->jmp.type == Jjmp
	|| b->jmp.type == Jtail
	|| b->jmp.type == Jhlt)
		return;
	if (b->jmp.type == Jjtbl) {
		fixarg(&b->jmp.arg, Kw, 0, fn);
		return;
	}
	assert(b->jmp.type == Jjnz);
	r = b->jmp.arg;
	use = -1;
	b->jmp.arg = R;
	ir = 0;
	i = &b->ins[b->nins];
	while (i > b->ins)
		if (req((--i)->to, r)) {
			use = fn->tmp[r.val].nuse;
			ir = i;
			break;
		}
	if (ir && use == 1
	&& iscmp(ir->op, &ck, &cc)) {
		if (selcmp_ex(ir->arg, ck, cc == Cieq || cc == Cine, b, ir, fn, dead_xblk))
			cc = cmpop(cc);
		b->jmp.type = Jjf + cc;
		*ir = (Ins){.op = Onop};
	}
	else {
		selcmp_ex((Ref[]){r, CON_Z}, Kw, 1, b, &b->ins[b->nins], fn, dead_xblk);
		b->jmp.type = Jjfine;
	}
}

static int
is_shift_alu_pair(Fn *fn, Ins *d, Ins *u)
{
	Ref other;
	Con *sc;
	uint maxsh;

	if (!d || (d->op != Oshl && d->op != Oshr && d->op != Osar && d->op != Orotr)
	|| KBASE(d->cls)
	|| (d->op == Orotr && (u->op == Oadd || u->op == Osub))
	|| rtype(d->to) != RTmp || isreg(d->to) || fn->tmp[d->to.val].nuse != 1
	|| rtype(d->arg[0]) != RTmp || isreg(d->arg[0]) || fn->tmp[d->arg[0].val].slot != -1
	|| rtype(d->arg[1]) != RCon)
		return 0;
	sc = &fn->con[d->arg[1].val];
	maxsh = d->cls == Kl ? 63u : 31u;
	if (sc->type != CBits || (d->op == Orotr ? !((uint)sc->bits.i & maxsh)
		: sc->bits.i < 1 || sc->bits.i > (int64_t)maxsh))
		return 0;
	if (u->op == Oextub || u->op == Oextuh)
		return d->op == Oshr && req(u->arg[0], d->to);
	if (d->cls != u->cls)
		return 0;
	if (u->op == Oxandn)
		other = req(u->arg[0], d->to) ? u->arg[1] : R;
	else if (req(u->arg[1], d->to))
		other = u->arg[0];
	else if (u->op != Osub && req(u->arg[0], d->to))
		other = u->arg[1];
	else
		return 0;
	return !req(other, d->to) && rtype(other) == RTmp && !isreg(other)
		&& fn->tmp[other.val].slot == -1;
}

static void
refreshdefs(Fn *fn, Ins *p, Ins *end)
{
	for (; p<end; p++)
		if (rtype(p->to) == RTmp && !isreg(p->to) && fn->tmp[p->to.val].ndef == 1)
			fn->tmp[p->to.val].def = p;
}

static void
sink_shifted_alu(Fn *fn)
{
	Blk *b;
	Ins *u, *d, *p, shift;
	int k, a;

	for (b=fn->start; b; b=b->link)
	for (k=(int)b->nins-1; k>=2; k--) {
		u = &b->ins[k];
		if (KBASE(u->cls) || (u->op != Oadd && u->op != Osub
		&& u->op != Oand && u->op != Oor && u->op != Oxor && u->op != Oxandn
		&& u->op != Oextub && u->op != Oextuh))
			continue;
		/* Only the two local definitions can match. Pick the nearest
		 * before walking back, so unrelated ALUs cost constant time. */
		d = 0;
		for (a=0; a<2; a++) {
			p = blkdef(b, u, u->arg[a], fn);
			if (is_shift_alu_pair(fn, p, u) && (!d || p > d))
				d = p;
		}
		if (!d || d == u-1 || u - d > 64)
			continue;
		for (p=u-1; p>d; p--)
			if (p->op == Ocall || req(p->to, d->arg[0])
			|| req(p->arg[0], d->to) || req(p->arg[1], d->to))
				break;
		if (p != d)
			continue;
		shift = *d;
		memmove(d, d+1, (size_t)(u-1-d) * sizeof *d);
		u[-1] = shift;
		/* blkdef and ssadef keep pointers into the instruction array. */
		refreshdefs(fn, d, u);
	}
}

/* Only duplicate an extension if hot users can consume a word index. */
/* A shifted index must feed an add before the matching memory access. */
static int
addruses(Ref r, Fn *fn, int sz, int needadd)
{
	if (!iskltmp(r, fn) || !fn->tmp[r.val].nuse)
		return 0;
	Tmp *t = &fn->tmp[r.val];
	for (uint n=0; n<t->nuse; n++) {
		Use *u = &t->use[n];
		if (u->type != UIns)
			return 0;
		Ins *i = u->u.ins;
		if (needadd) {
			if (!req(i->arg[0], r) && !req(i->arg[1], r))
				return 0;
			if (i->op != Oadd || i->cls != Kl || !addruses(i->to, fn, sz, 0))
				return 0;
		} else if (isload(i->op) && req(i->arg[0], r)) {
			if (sz && loadsz(i) != sz)
				return 0;
		} else if (!isstore(i->op) || !req(i->arg[1], r) || req(i->arg[0], r)
		|| (sz && storesz(i) != sz))
			return 0;
	}
	return 1;
}

static int
hotuses(Tmp *t, Ref r, Fn *fn)
{
	int k, cc;

	for (uint n=0; n<t->nuse; n++) {
		Use *u = &t->use[n];
		if (u->type != UIns)
			return 0;
		if (fn->rpo[u->bid]->jmp.type == Jhlt)
			continue;
		Ins *i = u->u.ins;
		/* sink_shifted_alu can have moved the original user. */
		if (!req(i->arg[0], r) && !req(i->arg[1], r))
			return 0;
		if (iscmp(i->op, &k, &cc) && k == Kl) {
			Ref other = i->arg[req(i->arg[0], r)];
			if (req(other, r) || (rtype(other) == RCon
			&& imm(&fn->con[other.val], Kl, &(int64_t){0}) != Iother))
				return 0;
			continue;
		}
		if (i->op == Oadd && i->cls == Kl && addruses(i->to, fn, 0, 0))
			continue;
		if (i->op != Oshl || i->cls != Kl || rtype(i->arg[1]) != RCon)
			return 0;
		Con *c = &fn->con[i->arg[1].val];
		if (c->type != CBits || c->bits.i < 0 || c->bits.i > 3
		|| !addruses(i->to, fn, 1 << c->bits.i, 1))
			return 0;
	}
	return 1;
}

static void
sink_cold_extsw(Fn *fn, int *dead_xblk)
{
	uchar *eligible = 0;

	for (Blk *b=fn->start; b; b=b->link) {
		Ins head[4];
		uint n = 0;
		if (b->jmp.type != Jhlt || b->phi || !b->nins)
			continue;
		for (uint j=0; j<b->nins && n<4; j++)
		for (int a=0; a<2 && n<4; a++) {
			Ref r = b->ins[j].arg[a];
			Ins *d = signedidx(r, b, 0, fn);
			if (!d || fn->tmp[r.val].bid == b->id || !iskltmp(r, fn))
				continue;
			/* Check each original use list once, before changing nuse. */
			if (!eligible)
				eligible = alloc(fn->ntmp);
			if (!eligible[r.val])
				eligible[r.val] = hotuses(&fn->tmp[r.val], r, fn) ? 1 : 2;
			if (eligible[r.val] != 1)
				continue;
			/* Keep register copies adjacent to the call for spill. */
			Ref loc = newtmp("cx", Kl, fn);
			head[n] = *d;
			head[n++].to = loc;
			fn->tmp[loc.val].bid = b->id;
			fn->tmp[loc.val].nuse = 0;
			chuse(d->arg[0], 1, fn);
			for (uint l=0; l<b->nins; l++)
			for (int x=0; x<2; x++)
				if (req(b->ins[l].arg[x], r)) {
					b->ins[l].arg[x] = loc;
					chuse(r, -1, fn);
					chuse(loc, 1, fn);
				}
			dropdef(d, b, fn, dead_xblk);
		}
		if (!n)
			continue;
		vgrow(&b->ins, b->nins+n);
		memmove(b->ins+n, b->ins, b->nins * sizeof(Ins));
		icpy(b->ins, head, n);
		b->nins += n;
		refreshdefs(fn, b->ins, &b->ins[b->nins]);
	}
}

/* a division that becomes a multiplication; isel does those by a power of two
 * with a sign, some of them as a test of bits */
static int
divides(Fn *fn, Ins *i)
{
	int64_t d;

	if (!isdivcon(fn, i))
		return 0;
	if (i->op == Oudiv || i->op == Ourem)
		return 1;
	isconbits(fn, i->arg[1], &d);
	if (i->cls == Kw)
		d = (int32_t)d;
	return ((uint64_t)d & (0 - (uint64_t)d)) != (uint64_t)(d < 0 ? 0 - (uint64_t)d : (uint64_t)d);
}

/* Whether r is a 64-bit left shift by 1..63 (or power-of-two multiply that
 * lower_pow2_muls turns into one), which arm64 folds into scaled-index
 * load/store addressing and shifted add. */
static int
is_scaled_idx(Ref r, Fn *fn)
{
	Ins *d = ssadef(r, fn);
	int64_t v;
	uint64_t u;

	if (!d || d->cls != Kl)
		return 0;
	if (d->op == Oshl)
		return iskltmp(d->arg[0], fn)
			&& isconbits(fn, d->arg[1], &v)
			&& v >= 1 && v <= 63;
	if (d->op == Omul) {
		int side = rtype(d->arg[0]) == RCon;
		if (!iskltmp(d->arg[side], fn) || !isconbits(fn, d->arg[!side], &v))
			return 0;
		u = (uint64_t)v;
		return u >= 2 && (u & (u - 1)) == 0;
	}
	return 0;
}

/* Unwrap shl/mul and extuw/extsw to find the index operand whose block
 * determines whether (scaled +/- C) is already loop-invariant before GCM. */
static Ref
scaled_root(Ref r, Fn *fn)
{
	Ins *d = ssadef(r, fn);

	if (!d)
		return r;
	if (d->op == Oshl)
		r = d->arg[0];
	else if (d->op == Omul)
		r = d->arg[rtype(d->arg[0]) == RCon];
	d = ssadef(r, fn);
	if (d && (d->op == Oextuw || d->op == Oextsw)
	&& rtype(d->arg[0]) == RTmp && !isreg(d->arg[0]))
		r = d->arg[0];
	return r;
}

/* Reassociate base + (scaled +/- C) -> (base +/- C) + scaled before GVN/GCM.
 *
 * ARM64 cannot encode both a scaled register index and a constant displacement
 * in one load/store or shifted add. Keeping C on the scaled side blocks both
 * seladdr Mode B ([base, idx, lsl/uxtw/sxtw #s]) and selshiftalu, leaving an
 * explicit lsl + add/sub on the index critical path. Moving C onto base frees
 * the scaled index to fold, removes the offset add from the index path, and
 * lets GVN/GCM share and hoist (base +/- C) out of loops.
 *
 * Mirrors LLVM's rank-based reassociation: skip when base is deeper in a loop
 * than the index root, where (scaled +/- C) is already loop-invariant.
 * O(1) per add (with at most one O(V+E) filldom+fillloop per function). */
static int
reassoc_scaled(Fn *fn, Ins *i, int *has_loop,
	int *op_out, Ref *base_out, Ref *con_out, Ref *scaled_out)
{
	int side;

	if (i->op != Oadd || i->cls != Kl)
		return 0;
	for (side = 0; side < 2; side++) {
		Ref base = i->arg[side];
		Ref rhs = i->arg[1 - side];
		Ins *off;
		Ref scaled, con;
		int op;

		if (!iskltmp(base, fn) || is_scaled_idx(base, fn))
			continue;
		if (!iskltmp(rhs, fn) || fn->tmp[rhs.val].nuse != 1)
			continue;
		off = ssadef(rhs, fn);
		if (!off || off->cls != Kl)
			continue;
		if (off->op == Oadd) {
			int cside = rtype(off->arg[0]) == RCon;
			if (rtype(off->arg[!cside]) != RCon
			|| fn->con[off->arg[!cside].val].type != CBits)
				continue;
			scaled = off->arg[cside];
			con = off->arg[!cside];
			op = Oadd;
		} else if (off->op == Osub) {
			if (rtype(off->arg[1]) != RCon
			|| fn->con[off->arg[1].val].type != CBits)
				continue;
			scaled = off->arg[0];
			con = off->arg[1];
			op = Osub;
		} else
			continue;
		if (!is_scaled_idx(scaled, fn))
			continue;
		Ref root = scaled_root(scaled, fn);
		uint b_base = fn->tmp[base.val].bid;
		uint b_sc = fn->tmp[root.val].bid;
		if (b_base != 0 && b_base != b_sc) {
			if (!*has_loop) {
				filldom(fn);
				fillloop(fn);
				*has_loop = 1;
			}
			if (fn->rpo[b_base]->loop > fn->rpo[b_sc]->loop)
				continue;
		}
		*op_out = op;
		*base_out = base;
		*con_out = con;
		*scaled_out = scaled;
		return 1;
	}
	return 0;
}

/* Combine chained constant multiplies mul/shl(mul(x, c1), c2) when the inner
 * product has a single use and re-factor under arm64_mul_plan's <=2-op cost
 * model before GVN/GCM/loopaddrs:
 *  - 56 = 7 * 8 (would cost 3 ops: lsl #3; sub; lsl #3) -> single mul(x, 56)
 *  - 48 = 6 * 8 (would cost mul + lsl #3)               -> mul(x, 3) << 4 (2 ops)
 *  - 24 = 3 * 8, 40 = 5 * 8                             -> already 2 ops, kept. */
static int
combine_mul_chain(Fn *fn, Ins *i, Ref *x_out, int *plan_out,
	uint64_t *u_out, uint64_t *odd_out, int *tz_out)
{
	Ref lhs, x;
	Ins *d;
	int64_t c1, c2;
	uint64_t u1, u2, u, odd;
	int maxsh, tz, k, plan;

	if (KBASE(i->cls))
		return 0;
	maxsh = KWIDE(i->cls) ? 64 : 32;
	if (i->op == Omul) {
		if (isconbits(fn, i->arg[1], &c2))
			lhs = i->arg[0];
		else if (isconbits(fn, i->arg[0], &c2))
			lhs = i->arg[1];
		else
			return 0;
		u2 = maxsh == 64 ? (uint64_t)c2 : (uint64_t)(uint32_t)c2;
	} else if (i->op == Oshl) {
		if (!isconbits(fn, i->arg[1], &c2) || c2 < 1 || c2 >= maxsh)
			return 0;
		lhs = i->arg[0];
		u2 = 1ULL << c2;
	} else
		return 0;
	if (rtype(lhs) != RTmp || isreg(lhs) || fn->tmp[lhs.val].nuse != 1)
		return 0;
	d = ssadef(lhs, fn);
	if (!d || d->op != Omul || d->cls != i->cls)
		return 0;
	if (isconbits(fn, d->arg[1], &c1))
		x = d->arg[0];
	else if (isconbits(fn, d->arg[0], &c1))
		x = d->arg[1];
	else
		return 0;
	if (rtype(x) != RTmp || isreg(x) || fn->tmp[x.val].slot != -1)
		return 0;
	u1 = maxsh == 64 ? (uint64_t)c1 : (uint64_t)(uint32_t)c1;
	u = maxsh == 64 ? u1 * u2 : (uint64_t)(uint32_t)(u1 * u2);
	if (u < 2)
		return 0;
	plan = arm64_mul_plan(fn, i->to, x, i->cls, u, &odd, &tz, &k);
	if (plan == 2 && tz > 0) {
		/* Already in optimal (2^k + 1) * (1 << tz) split (e.g. 24=3*8, 40=5*8). */
		if (u1 == odd && u2 == (1ULL << tz))
			return 0;
	} else if (plan == 0) {
		/* Fold to a single mul(x, u) unless u would worsen immediate materialization. */
		if (!arm64_single_imm(u, i->cls) && arm64_single_imm(u1, i->cls))
			return 0;
	}
	*x_out = x;
	*plan_out = plan;
	*u_out = u;
	*odd_out = odd;
	*tz_out = tz;
	return 1;
}

/* Expands divisions by constants, combines chained constant multiplies under
 * AArch64's <=2-op cost model, and reassociates base + (scaled +/- C) before
 * GVN and GCM, as amd64_legal() does for divisions, so that shared base
 * offsets merge and leave loops. */
int
arm64_legal(Fn *fn)
{
	Blk *b;
	Ins *i, *ins;
	uint n, nins, any;
	int has_loop = 0, rop, mplan, mtz;
	uint64_t mu, modd;
	Ref rbase, rcon, rscaled, mx;

	any = 0;
	for (n=0; n<fn->nblk; n++) {
		b = fn->rpo[n];
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (divides(fn, i)
			|| combine_mul_chain(fn, i, &mx, &mplan, &mu, &modd, &mtz)
			|| reassoc_scaled(fn, i, &has_loop, &rop, &rbase, &rcon, &rscaled))
				break;
		if (i == &b->ins[b->nins])
			continue;
		any = 1;
		ins = vnew(0, sizeof ins[0], PHeap);
		nins = 0;
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			if (divides(fn, i)) {
				divcon(fn, i, &ins, &nins);
				ins[nins-1].to = i->to;
			} else if (combine_mul_chain(fn, i, &mx, &mplan, &mu, &modd, &mtz)) {
				if (mplan == 1) {
					Ins t0 = {.op = Oshl, .cls = i->cls, .to = i->to,
						.arg = {mx, getcon(mtz, fn)}};
					addins(&ins, &nins, &t0);
				} else if (mplan == 2 && mtz > 0) {
					Ref tmp = newtmp("mul", i->cls, fn);
					Ins t0 = {.op = Omul, .cls = i->cls, .to = tmp,
						.arg = {mx, getcon((int64_t)modd, fn)}};
					Ins t1 = {.op = Oshl, .cls = i->cls, .to = i->to,
						.arg = {tmp, getcon(mtz, fn)}};
					addins(&ins, &nins, &t0);
					addins(&ins, &nins, &t1);
				} else {
					Ins t0 = {.op = Omul, .cls = i->cls, .to = i->to,
						.arg = {mx, getcon((int64_t)mu, fn)}};
					addins(&ins, &nins, &t0);
				}
			} else if (reassoc_scaled(fn, i, &has_loop, &rop, &rbase, &rcon, &rscaled)) {
				Ref bc = newtmp("leg", Kl, fn);
				Ins t0 = {.op = rop, .cls = Kl, .to = bc, .arg = {rbase, rcon}};
				Ins t1 = {.op = Oadd, .cls = Kl, .to = i->to, .arg = {bc, rscaled}};
				addins(&ins, &nins, &t0);
				addins(&ins, &nins, &t1);
			} else
				addins(&ins, &nins, i);
		idup(b, ins, nins);
		vfree(ins);
		refreshdefs(fn, b->ins, &b->ins[b->nins]);
	}
	return any;
}

void
arm64_isel(Fn *fn)
{
	Blk *b, **sb;
	Ins *i;
	Phi *p;
	uint n;
	int al, maxa = 1, dead_xblk = 0;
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
	 * aligned (both 0 + 4*s and 4*(f - fn->slot + s)). */
	if (maxa > 1) {
		int rem = fn->slot & (maxa - 1);
		if (rem) {
			int pad = maxa - rem;
			if (pad > INT_MAX - fn->slot)
				die("alloc too large");
			fn->slot += pad;
		}
	}

	lower_const_muls(fn);
	sink_shifted_alu(fn);
	sink_cold_extsw(fn, &dead_xblk);
	/* Extended basic block roots in RPO order: blocks in the same EBB
	 * execute at most once per entry and never cross a loop header. */
	uint *ebb = alloc(fn->nblk * sizeof ebb[0]);
	for (n = 0; n < fn->nblk; n++) {
		Blk *rb = fn->rpo[n];
		if (rb != fn->start && rb->npred == 1 && rb->pred[0]->id < n)
			ebb[n] = ebb[rb->pred[0]->id];
		else
			ebb[n] = n;
	}
	int ntmp0 = fn->ntmp;
	uchar *fold_shift = mark_foldable_shifts(fn, ebb);
	for (b=fn->start; b; b=b->link) {
		curi = &insb[NIns];
		for (sb=(Blk*[3]){b->s1, b->s2, 0}; *sb; sb++)
			for (p=(*sb)->phi; p; p=p->link) {
				for (n=0; p->blk[n] != b; n++)
					assert(n+1 < p->narg);
				fixarg(&p->arg[n], p->cls, 1, fn);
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
					fixarg(&p->arg[n], p->cls, 1, fn);
				}
			}
		}
		seljmp(b, fn, &dead_xblk);
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			--i;
			assert(i->op != Osel0);
			if (i->op == Osel1)
				i = selsel(fn, b, i, &dead_xblk);
			else if (INRANGE(i->op, Oatcas8, Oatcas64)) {
				assert(i > b->ins && (i-1)->op == Oatnew);
				selatom(i-1, *i, fn);
				i--;
			} else if (isatom(i->op))
				selatom(0, *i, fn);
			else
				sel(*i, b, i, fn, fold_shift, ebb, ntmp0, &dead_xblk);
		}
		idup(b, curi, &insb[NIns]-curi);
		refreshdefs(fn, b->ins, &b->ins[b->nins]);
	}

	/* Visit consumers before producers, including shl -> extsw chains. */
	if (dead_xblk)
	for (int bi=(int)fn->nblk-1; bi>=0; bi--) {
		b = fn->rpo[bi];
		for (n=b->nins; n>0; n--) {
			i = &b->ins[n-1];
			if ((i->op == Oshl || i->op == Oshr || i->op == Osar || i->op == Orotr
			|| i->op == Oextsw || i->op == Oextuw)
			&& rtype(i->to) == RTmp && !isreg(i->to)
			&& fn->tmp[i->to.val].slot == -1)
				dropdef(i, b, fn, &dead_xblk);
		}
		n = 0;
		for (uint j=0; j<b->nins; j++)
			if (b->ins[j].op != Onop)
				b->ins[n++] = b->ins[j];
		b->nins = n;
		refreshdefs(fn, b->ins, &b->ins[b->nins]);
	}

	if (debug['I']) {
		fprintf(stderr, "\n> After instruction selection:\n");
		printfn(fn, stderr);
	}
}

static void
arm64_subst_tmp(Fn *fn, Ref oldr, Ref newr)
{
	Blk *b;
	Phi *p;
	uint k;
	int mi;

	for (b = fn->start; b; b = b->link) {
		for (p = b->phi; p; p = p->link)
			for (k = 0; k < p->narg; k++)
				if (req(p->arg[k], oldr)) {
					p->arg[k] = newr;
					chuse(oldr, -1, fn);
					chuse(newr, +1, fn);
				}
		for (k = 0; k < b->nins; k++) {
			if (req(b->ins[k].arg[0], oldr)) {
				b->ins[k].arg[0] = newr;
				chuse(oldr, -1, fn);
				chuse(newr, +1, fn);
			}
			if (req(b->ins[k].arg[1], oldr)) {
				b->ins[k].arg[1] = newr;
				chuse(oldr, -1, fn);
				chuse(newr, +1, fn);
			}
		}
		if (req(b->jmp.arg, oldr)) {
			b->jmp.arg = newr;
			chuse(oldr, -1, fn);
			chuse(newr, +1, fn);
		}
	}
	for (mi = 0; mi < fn->nmem; mi++) {
		if (req(fn->mem[mi].base, oldr)) {
			fn->mem[mi].base = newr;
			chuse(oldr, -1, fn);
			chuse(newr, +1, fn);
		}
		if (req(fn->mem[mi].index, oldr)) {
			fn->mem[mi].index = newr;
			chuse(oldr, -1, fn);
			chuse(newr, +1, fn);
		}
	}
}

static int
arm64_only_used_by_mul(Blk *b, Fn *fn, Ref r)
{
	uint m, nuse = 0;

	if (fn->tmp[r.val].nuse <= 0)
		return 0;
	for (m = 0; m < b->nins; m++) {
		Ins *u = &b->ins[m];
		if (req(u->arg[0], r) || req(u->arg[1], r)) {
			if (u->op != Omul || KBASE(u->cls) != 0)
				return 0;
			if (req(u->arg[0], r))
				nuse++;
			if (req(u->arg[1], r))
				nuse++;
		}
	}
	return nuse == (uint)fn->tmp[r.val].nuse;
}

static int
arm64_innerfirst(const void *a, const void *b)
{
	const Blk *x = *(Blk *const *)a, *y = *(Blk *const *)b;

	if (x->loop != y->loop)
		return x->loop < y->loop ? 1 : -1;
	return x->id < y->id ? -1 : x->id > y->id;
}

void
arm64_hoist_consts(Fn *fn)
{
	Blk *b, *d, **order, **outer;
	Ins *i, ins;
	Con *c;
	uint *nhoist_fp, *nhoist_int;
	uint k, n, j, pos;

	if (fn->nblk == 0)
		return;
	nhoist_fp = alloc(fn->nblk * sizeof *nhoist_fp);
	nhoist_int = alloc(fn->nblk * sizeof *nhoist_int);
	order = alloc(fn->nblk * sizeof *order);
	/* Nearest block that dominates b, or is b, in the fewest loops (O(V) RPO). */
	outer = alloc(fn->nblk * sizeof *outer);
	for (k = 0; k < fn->nblk; k++) {
		b = fn->rpo[k];
		outer[k] = b;
		if (b->idom && outer[b->idom->id]->loop < b->loop)
			outer[k] = outer[b->idom->id];
	}
	n = 0;
	for (b = fn->start; b; b = b->link) {
		b->hascall = 0;
		for (k = 0; k < b->nins; k++) {
			if (b->ins[k].op == Ocall) {
				b->hascall = 1;
				break;
			}
		}
		if (b->loop > 1)
			order[n++] = b;
	}
	qsort(order, n, sizeof order[0], arm64_innerfirst);
	for (int pass = 0; pass < 2; pass++)
	for (j = 0; j < n; j++) {
		b = order[j];
		if (pass == 1 && (b->hascall || b->loop < 10))
			continue;
		for (k = 0; k < b->nins; k++) {
			int is_int;
			i = &b->ins[k];
			if (i->op != Ocopy)
				continue;
			is_int = (KBASE(i->cls) == 0);
			if (pass == 1 && !is_int)
				continue;
			if (!is_int && KBASE(i->cls) != 1)
				continue;
			if (rtype(i->arg[0]) != RCon)
				continue;
			if (rtype(i->to) != RTmp || isreg(i->to))
				continue;
			if (fn->tmp[i->to.val].slot != -1 || fn->tmp[i->to.val].ndef != 1)
				continue;
			c = &fn->con[i->arg[0].val];
			/* Hoist read-only FP/vector constant-pool loads: Ocopy addr, CAddr(SPool/".LfpN") + Oload dst, addr */
			if (pass == 0 && is_int && i->cls == Kl && c->type == CAddr && c->bits.i == 0
			&& k + 1 < b->nins && b->ins[k + 1].op == Oload
			&& KBASE(b->ins[k + 1].cls) == 1
			&& req(b->ins[k + 1].arg[0], i->to)
			&& rtype(b->ins[k + 1].to) == RTmp && !isreg(b->ins[k + 1].to)
			&& fn->tmp[i->to.val].nuse == 1
			&& fn->tmp[b->ins[k + 1].to.val].slot == -1
			&& fn->tmp[b->ins[k + 1].to.val].ndef == 1) {
				int is_pool = (c->sym.type == SPool);
				if (!is_pool && !objmode) {
					char *sname = str(c->sym.id);
					size_t alen = strlen(T.asloc);
					is_pool = (sname[0] == '"'
						&& strncmp(sname + 1, T.asloc, alen) == 0
						&& strncmp(sname + 1 + alen, "fp", 2) == 0);
				}
				if (is_pool) {
					d = outer[b->id];
					if (d == b)
						d = 0;
					if (d) {
						/* Reuse an already-hoisted identical .Lfp load in preheader d */
						Ref existing = R;
						for (uint m = 0; m + 1 < d->nins; m++) {
							Ref cand = d->ins[m + 1].to;
							if (d->ins[m].op == Ocopy && d->ins[m].cls == Kl
							&& rtype(d->ins[m].arg[0]) == RCon
							&& d->ins[m + 1].op == Oload
							&& d->ins[m + 1].cls == b->ins[k + 1].cls
							&& req(d->ins[m + 1].arg[0], d->ins[m].to)
							&& rtype(cand) == RTmp && !isreg(cand)
							&& fn->tmp[cand.val].slot == -1
							&& fn->tmp[cand.val].ndef == 1) {
								Con *ec = &fn->con[d->ins[m].arg[0].val];
								if (ec->type == CAddr && ec->bits.i == 0
								&& symeq(ec->sym, c->sym)) {
									existing = cand;
									break;
								}
							}
						}
						if (!req(existing, R)) {
							Ref oldr = b->ins[k + 1].to;
							b->ins[k] = (Ins){.op = Onop};
							b->ins[k + 1] = (Ins){.op = Onop};
							arm64_subst_tmp(fn, oldr, existing);
							k++;
							continue;
						}
					}
					if (d && nhoist_fp[d->id] < 8) {
						Ins ins0 = *i;
						Ins ins1 = b->ins[k + 1];
						pos = d->nins;
						while (pos > 0) {
							int op = d->ins[pos - 1].op;
							if (op == Oacmp || op == Oacmpsx || op == Oacmn || op == Oatst || op == Oafcmp
							 || INRANGE(op, Oflag, Oflag1)
							 || isxsel(op))
								pos--;
							else
								break;
						}
						vgrow(&d->ins, d->nins + 2);
						if (pos < d->nins)
							memmove(&d->ins[pos + 2], &d->ins[pos],
								(d->nins - pos) * sizeof(Ins));
						d->ins[pos] = ins0;
						d->ins[pos + 1] = ins1;
						d->nins += 2;
						nhoist_fp[d->id]++;
						fn->tmp[ins0.to.val].bid = d->id;
						fn->tmp[ins0.to.val].def = &d->ins[pos];
						fn->tmp[ins1.to.val].bid = d->id;
						fn->tmp[ins1.to.val].def = &d->ins[pos + 1];
						b->ins[k] = (Ins){.op = Onop};
						b->ins[k + 1] = (Ins){.op = Onop};
						k++;
						continue;
					}
				}
			}
			if (c->type != CBits || c->bits.i == 0)
				continue;
			if (is_int) {
				int single_insn;
				if (b->hascall)
					continue;
				single_insn = arm64_mov(c->bits.i, i->cls).n == 1;
				if (pass == 0) {
					if (single_insn)
						continue;
				} else {
					if (!single_insn || !arm64_only_used_by_mul(b, fn, i->to))
						continue;
				}
			}

			d = outer[b->id];
			if (d == b)
				continue;
			/* Reuse an already-hoisted identical CBits constant in preheader d */
			{
				Ref existing = R;
				for (uint m = 0; m < d->nins; m++) {
					Ref cand = d->ins[m].to;
					if (d->ins[m].op == Ocopy && d->ins[m].cls == i->cls
					&& rtype(d->ins[m].arg[0]) == RCon
					&& rtype(cand) == RTmp && !isreg(cand)
					&& fn->tmp[cand.val].slot == -1
					&& fn->tmp[cand.val].ndef == 1) {
						Con *ec = &fn->con[d->ins[m].arg[0].val];
						if (ec->type == CBits && ec->bits.i == c->bits.i) {
							existing = cand;
							break;
						}
					}
				}
				if (!req(existing, R)) {
					Ref oldr = i->to;
					b->ins[k] = (Ins){.op = Onop};
					arm64_subst_tmp(fn, oldr, existing);
					continue;
				}
			}
			if (is_int ? (nhoist_int[d->id] >= (pass == 0 ? 4 : 5)) : (nhoist_fp[d->id] >= 8))
				continue;

			ins = *i;
			pos = d->nins;
			while (pos > 0) {
				int op = d->ins[pos - 1].op;
				if (op == Oacmp || op == Oacmpsx || op == Oacmn || op == Oatst || op == Oafcmp
				 || INRANGE(op, Oflag, Oflag1)
				 || isxsel(op))
					pos--;
				else
					break;
			}
			vgrow(&d->ins, d->nins + 1);
			if (pos < d->nins)
				memmove(&d->ins[pos + 1], &d->ins[pos],
					(d->nins - pos) * sizeof(Ins));
			d->ins[pos] = ins;
			d->nins++;
			if (is_int)
				nhoist_int[d->id]++;
			else
				nhoist_fp[d->id]++;
			fn->tmp[ins.to.val].bid = d->id;
			fn->tmp[ins.to.val].def = &d->ins[pos];
			b->ins[k] = (Ins){.op = Onop};
		}
	}
	for (b = fn->start; b; b = b->link) {
		if (!nhoist_fp[b->id] && !nhoist_int[b->id])
			continue;
		for (k = 0; k < b->nins; k++) {
			Ref to = b->ins[k].to;
			if (rtype(to) == RTmp && !isreg(to) && fn->tmp[to.val].ndef == 1)
				fn->tmp[to.val].def = &b->ins[k];
		}
	}
}

/* Pair two adjacent load/store instructions on local frame slots
 * (rsval >= 0) into one stp/ldp [x29, #off].
 *
 * Incoming stack arguments (negative slots) are never paired.  Both
 * instructions must be of the same kind (two stores or two loads) and
 * the same effective class (Kw/Kl/Ks/Kd; Oloaduw always uses Kw for a
 * 32-bit zero-extending ldp wLo, wHi), touching two disjoint, adjacent
 * w-byte cells.  Integer stores may also use CON_Z (encoded as -1 for
 * xzr/wzr).  Two loads must target distinct registers (ldp Rt1 == Rt2
 * is CONSTRAINED UNPREDICTABLE).  The low-address cell is always Rt,
 * independent of instruction order.  The offset formula is the s >= 0
 * case of slot()/me_slot(); it must be w-aligned and fit the scaled
 * imm7 (off/w <= 63, positive only), otherwise the caller falls back
 * to two single ldr/str. */
int
arm64_slotpair(Ins *i, uint padding, ArmSlotPair *p)
{
	int kind[2], cls[2], reg[2];
	uint64_t off[2];
	Ref sl[2];
	int j, lo, hi;
	uint w;

	for (j = 0; j < 2; j++) {
		Ins *x = i+j;
		Ref r, s;
		if ((x->op == Oload || x->op == Ocopy || x->op == Oloaduw) && rtype(x->arg[0]) == RSlot) {
			kind[j] = 1;
			cls[j] = x->op == Oloaduw ? Kw : x->cls;
			s = x->arg[0];
			r = x->to;
		} else if ((x->op == Ostorew || x->op == Ostorel || x->op == Ostores || x->op == Ostored)
		&& rtype(x->arg[1]) == RSlot) {
			kind[j] = 0;
			cls[j] = x->op == Ostorew ? Kw : x->op == Ostorel ? Kl : x->op == Ostores ? Ks : Kd;
			s = x->arg[1];
			r = x->arg[0];
		} else if (x->op == Ocopy && rtype(x->to) == RSlot) {
			kind[j] = 0;
			cls[j] = x->cls;
			s = x->to;
			r = x->arg[0];
		} else
			return 0;
		if ((cls[j] != Kw && cls[j] != Kl && cls[j] != Ks && cls[j] != Kd) || rsval(s) < 0)
			return 0;
		if (KBASE(cls[j]) == 0) {
			if (isreg(r) && r.val >= R0 && r.val < FP)
				reg[j] = r.val;
			else if (kind[j] == 0 && rtype(r) == RCon && req(r, CON_Z))
				reg[j] = -1;
			else
				return 0;
		} else {
			if (isreg(r) && r.val >= V0 && r.val <= V30)
				reg[j] = r.val;
			else
				return 0;
		}
		sl[j] = s;
		off[j] = 16ULL + (uint64_t)padding + 4ULL * (uint64_t)rsval(s);
	}
	if (kind[0] != kind[1] || cls[0] != cls[1])
		return 0;
	if (kind[0] && reg[0] == reg[1])
		return 0;
	lo = off[1] < off[0];
	hi = 1-lo;
	w = (cls[0] == Kw || cls[0] == Ks) ? 4 : 8;
	if (off[hi] != off[lo] + w || off[lo] % w || off[lo] / w > 63)
		return 0;
	*p = (ArmSlotPair){
		.load = kind[0], .cls = cls[0], .lo = reg[lo], .hi = reg[hi],
		.offset = (uint)off[lo], .slot = sl[lo],
	};
	return 1;
}

/* A store of this function: in which register its base is, and how far from it */
typedef struct {
	int64_t off;
	int base;
	uchar is; /* 0 for none here */
} Stored;

enum {
	Salone = 1, /* one store wrote this place and nothing else */
	Slow   = 2, /* STP wrote it, and the place after it */
	Shigh  = 4, /* STP wrote it, and the place before it */
};

static THREAD Stored *stored;
static THREAD uint storedn; /* a power of two, or 0 */

static Stored *
storedat(int base, int64_t off)
{
	uint h;

	h = ((uint)off * 31 + (uint)base) * 2654435761u;
	for (h=(h^h>>16)&(storedn-1); stored[h].is; h=(h+1)&(storedn-1))
		if (stored[h].base == base && stored[h].off == off)
			break;
	return &stored[h];
}

static void
notestore(int base, int64_t off, int is)
{
	Stored *s;

	s = storedat(base, off);
	s->base = base;
	s->off = off;
	s->is |= is;
}

/* the size of store i, or 0 if i is none that STP has */
static int
pairstore(Ins *i)
{
	switch (i->op) {
	case Ostorew: case Ostores: return 4;
	case Ostorel: case Ostored: return 8;
	case Ostorev: return 16;
	default: return 0;
	}
}

/* Notes what the function writes, for arm64_loadspair(): any place of an object, and
 * of its own frame what a loop writes.  O(I) */
void
arm64_notestores(Fn *fn, uint padding)
{
	Blk *b;
	Ins *i, *end;
	ArmSlotPair p;
	int64_t o0, o1;
	uint n;
	int b0, b1, sz;

	n = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++)
			n += pairstore(i) || (i->op == Ocopy && rtype(i->to) == RSlot);
	storedn = 0;
	if (!n)
		return;
	for (storedn=8; storedn<2*n; storedn*=2)
		;
	stored = alloc(storedn * sizeof stored[0]);
	for (b=fn->start; b; b=b->link) {
		end = &b->ins[b->nins];
		for (i=b->ins; i<end; i++) {
			if ((i->op == Ocopy && rtype(i->to) == RSlot)
			|| (pairstore(i) && rtype(i->arg[1]) == RSlot)) {
				if (b->freq <= 1)
					continue;
				if (i+1 < end && arm64_slotpair(i, padding, &p) && !p.load) {
					o0 = 4 * (int64_t)rsval(p.slot);
					notestore(FP, o0, Slow);
					notestore(FP, o0 + (KWIDE(p.cls) ? 8 : 4), Shigh);
					i++;
					continue;
				}
				o0 = rsval(i->op == Ocopy ? i->to : i->arg[1]);
				notestore(FP, 4 * o0, Salone);
				continue;
			}
			sz = pairstore(i);
			if (!sz || !arm64_mem_base_off(i->arg[1], fn, &b0, &o0))
				continue;
			if (i+1 < end && i[1].op == i->op
			&& arm64_mem_base_off(i[1].arg[1], fn, &b1, &o1) && b1 == b0
			&& (o1 == o0 + sz || o0 == o1 + sz)) {
				notestore(b0, o0 < o1 ? o0 : o1, Slow);
				notestore(b0, o0 < o1 ? o1 : o0, Shigh);
				i++;
			} else
				notestore(b0, o0, Salone);
		}
	}
}

/* Are two loads, of the places at off and after it, better one?  Not if this function
 * writes one of them by itself: a processor gives what it stored just before to a load
 * of the same bytes, but LDP asks for more, and may wait until the store is in the
 * cache.  So is a field that a loop or each call counts up, next to one that stays.
 * Two loads cost one instruction more.  GCC's -mavoid-store-forwarding does the same
 * in a window of 20 instructions, and does not see what goes around a loop.  O(1) */
int
arm64_loadspair(int base, int64_t off, int size)
{
	if (!storedn)
		return 1;
	return !(storedat(base, off)->is & (Salone|Shigh))
		&& !(storedat(base, off + size)->is & (Salone|Slow));
}
