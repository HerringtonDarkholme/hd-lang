#include "all.h"

/* A function's results past the first one (Oretval, Oresult), which both
 * ABIs return in the same registers. An RCall value counts them from bit 13
 * (integers) and bit 18 (floats and vectors); its low bits count the
 * registers of the ABI's own result: two bits of each on System V, one on
 * Windows. */

static const uchar retreg[] = {RAX, RDX, RCX, RSI, RDI, R8, R9, R10, R11};
enum { NRetGpr = sizeof retreg };

static void
nret(int ca, int *ni, int *nf)
{
	int w;

	w = T.windows ? 1 : 2;
	*ni = (ca & ((1<<w)-1)) + (ca >> 13 & 31);
	*nf = (ca >> w & ((1<<w)-1)) + (ca >> 18 & 31);
}

bits
amd64_retregs(Ref r, int p[2])
{
	bits b;
	int n, ni, nf;

	assert(rtype(r) == RCall);
	b = 0;
	nret(r.val, &ni, &nf);
	for (n=0; n<nf; n++)
		b |= BIT(XMM0+n);
	for (; ni>NRetGpr; ni--, nf++)
		b |= BIT(XMM0+NFPR-(ni-NRetGpr));
	for (n=0; n<ni; n++)
		b |= BIT(retreg[n]);
	if (p) {
		p[0] = ni;
		p[1] = nf;
	}
	return b;
}

/* the register of one more result of class k, after those counted in
 * the RCall value ca; an integer past the general registers takes a
 * vector register, from the last one down */
static Ref
moreret(int *ca, int k)
{
	int ni, nf, over;

	*ca += KBASE(k) == 0 ? 1 << 13 : 1 << 18;
	nret(*ca, &ni, &nf);
	over = ni - NRetGpr;
	if (nf + (over > 0 ? over : 0) > NFPR)
		err("too many results");
	if (KBASE(k) == 1)
		return TMP(XMM0 + nf-1);
	return TMP(over > 0 ? XMM0 + NFPR-over : retreg[ni-1]);
}

/* the Oretval of a block, for the end of it */
void
amd64_selretvals(Blk *b, int *ca, Fn *fn)
{
	Ins *i;
	Ref r;
	int k;

	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op == Oretval) {
			k = i->cls;
			r = moreret(ca, k);
			if (KBASE(k) == 0 && r.val >= XMM0) {
				k = KWIDE(k) ? Kd : Ks;
				i->to = newtmp("abi", k, fn);
				emit(Ocopy, k, r, i->to, R);
			} else {
				emit(Ocopy, k, r, i->arg[0], R);
				i->op = Onop;
			}
		}
	for (i=b->ins; i<&b->ins[b->nins]; i++)
		if (i->op == Oretval) {
			r = newtmp("abi", i->cls, fn);
			emit(Ocast, KWIDE(i->cls) ? Kd : Ks, i->to, r, R);
			emit(Ocopy, i->cls, r, i->arg[0], R);
			*i = (Ins){.op = Onop};
		}
}

/* the Oresult from i to ie, which follow a call */
void
amd64_selresults(Ins *i0, Ins *ie, int *ca, Fn *fn)
{
	Ins *i;
	Ref r;
	int k;

	for (i=i0; i<ie; i++)
		if (i->op == Oresult) {
			i->arg[0] = moreret(ca, i->cls);
			if (KBASE(i->cls) == 0 && i->arg[0].val >= XMM0) {
				k = KWIDE(i->cls) ? Kd : Ks;
				r = newtmp("abi", k, fn);
				emit(Ocast, i->cls, i->to, r, R);
				i->to = r;
				i->cls = k;
			}
		}
	for (i=i0; i<ie; i++)
		if (i->op == Oresult)
			emit(Ocopy, i->cls, i->to, i->arg[0], R);
}
