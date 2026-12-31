#include "all.h"

void
liveon(BSet *v, Blk *b, Blk *s)
{
	Phi *p;
	uint a;

	bscopy(v, s->in);
	for (p=s->phi; p; p=p->link)
		if (rtype(p->to) == RTmp)
			bsclr(v, p->to.val);
	for (p=s->phi; p; p=p->link)
		for (a=0; a<p->narg; a++)
			if (p->blk[a] == b)
			if (rtype(p->arg[a]) == RTmp) {
				bsset(v, p->arg[a].val);
				bsset(b->gen, p->arg[a].val);
			}
}

static inline void
bset_live(Ref r, Blk *b, int *nlv, Tmp *tmp)
{
	uint w;

	if (rtype(r) != RTmp)
		return;
	bsset(b->gen, r.val);
	if (!bshas(b->in, r.val)) {
		nlv[KBASE(tmp[r.val].cls)]++;
		bsset(b->in, r.val);
		w = (uint)r.val / NBit;
		if (w < b->in_lo)
			b->in_lo = w;
		if (w > b->in_hi)
			b->in_hi = w;
	}
}

static inline void
bset_nlive(Ref r, BSet *u, int *nlv, Tmp *tmp)
{
	if (rtype(r) != RTmp)
		return;
	if (!bshas(u, r.val)) {
		nlv[KBASE(tmp[r.val].cls)]++;
		bsset(u, r.val);
	}
}

static inline void
out_set(Blk *b, int t)
{
	uint w = (uint)t / NBit;

	bsset(b->out, t);
	if (w < b->out_lo)
		b->out_lo = w;
	if (w > b->out_hi)
		b->out_hi = w;
}

static void
seed_phi_edge(Blk *b, Blk *s)
{
	Phi *p;
	uint a;

	for (p=s->phi; p; p=p->link)
		for (a=0; a<p->narg; a++)
			if (p->blk[a] == b)
			if (rtype(p->arg[a]) == RTmp) {
				out_set(b, p->arg[a].val);
				bsset(b->gen, p->arg[a].val);
			}
}

/* Union (s->in \ phi_defs(s)) into b->out; return 1 if b->out gained any bit. */
static int
union_succ_in(Blk *b, Blk *s, BSet *scratch)
{
	Phi *p;
	uint w, lo, hi;
	int chg = 0;

	if (s->in_lo > s->in_hi)
		return 0;
	lo = s->in_lo;
	hi = s->in_hi;

	if (!s->phi) {
		for (w=lo; w<=hi; w++) {
			bits sw = s->in->t[w];
			if (!sw)
				continue;
			bits ow = b->out->t[w];
			bits nw = ow | sw;
			if (nw != ow) {
				b->out->t[w] = nw;
				chg = 1;
				if (w < b->out_lo)
					b->out_lo = w;
				if (w > b->out_hi)
					b->out_hi = w;
			}
		}
		return chg;
	}

	int saved[64];
	int nsav = 0;
	for (p=s->phi; p; p=p->link) {
		if (rtype(p->to) != RTmp)
			continue;
		int tv = p->to.val;
		if (!bshas(s->in, tv))
			continue;
		if (nsav == 64) {
			/* Fallback for rare >64 live phis on one block. */
			for (int k=0; k<nsav; k++)
				bsset(s->in, saved[k]);
			for (w=lo; w<=hi; w++)
				scratch->t[w] = s->in->t[w];
			for (p=s->phi; p; p=p->link)
				if (rtype(p->to) == RTmp) {
					uint pw = (uint)p->to.val / NBit;
					if (pw >= lo && pw <= hi)
						bsclr(scratch, p->to.val);
				}
			for (w=lo; w<=hi; w++) {
				bits sw = scratch->t[w];
				if (!sw)
					continue;
				bits ow = b->out->t[w];
				bits nw = ow | sw;
				if (nw != ow) {
					b->out->t[w] = nw;
					chg = 1;
					if (w < b->out_lo)
						b->out_lo = w;
					if (w > b->out_hi)
						b->out_hi = w;
				}
			}
			return chg;
		}
		bsclr(s->in, tv);
		saved[nsav++] = tv;
	}
	for (w=lo; w<=hi; w++) {
		bits sw = s->in->t[w];
		if (!sw)
			continue;
		bits ow = b->out->t[w];
		bits nw = ow | sw;
		if (nw != ow) {
			b->out->t[w] = nw;
			chg = 1;
			if (w < b->out_lo)
				b->out_lo = w;
			if (w > b->out_hi)
				b->out_hi = w;
		}
	}
	for (int k=0; k<nsav; k++)
		bsset(s->in, saved[k]);
	return chg;
}

static void
recompute_nlive(Fn *f, Blk *b, BSet *u, BSet *fp_mask)
{
	Ins *i;
	Mem *ma;
	int k, t, m[2], nlv[2];
	uint w;

	memset(nlv, 0, sizeof nlv);
	bszero(u);
	if (b->out_lo <= b->out_hi) {
		for (w=b->out_lo; w<=b->out_hi; w++) {
			bits word = b->out->t[w];
			u->t[w] = word;
			if (!word)
				continue;
			bits fp = word & fp_mask->t[w];
			nlv[0] += (int)bs_popcnt(word ^ fp);
			nlv[1] += (int)bs_popcnt(fp);
		}
	}
	if (rtype(b->jmp.arg) == RCall) {
		u->t[0] |= T.retregs(b->jmp.arg, nlv);
	} else
		bset_nlive(b->jmp.arg, u, nlv, f->tmp);
	for (k=0; k<2; k++)
		b->nlive[k] = nlv[k];
	for (i=&b->ins[b->nins]; i!=b->ins;) {
		if ((--i)->op == Ocall && rtype(i->arg[1]) == RCall) {
			u->t[0] &= ~T.retregs(i->arg[1], m);
			for (k=0; k<2; k++) {
				nlv[k] -= m[k];
				nlv[k] += iskept(i) ? 0 : T.nrsave[k];
				if (nlv[k] > b->nlive[k])
					b->nlive[k] = nlv[k];
			}
			u->t[0] |= T.argregs(i->arg[1], m);
			for (k=0; k<2; k++) {
				nlv[k] -= iskept(i) ? 0 : T.nrsave[k];
				nlv[k] += m[k];
			}
		}
		if (!req(i->to, R)) {
			t = i->to.val;
			if (bshas(u, t))
				nlv[KBASE(f->tmp[t].cls)]--;
			bsclr(u, t);
		}
		for (k=0; k<2; k++)
			switch (rtype(i->arg[k])) {
			case RMem:
				ma = &f->mem[i->arg[k].val];
				bset_nlive(ma->base, u, nlv, f->tmp);
				bset_nlive(ma->index, u, nlv, f->tmp);
				break;
			default:
				bset_nlive(i->arg[k], u, nlv, f->tmp);
				break;
			}
		for (k=0; k<2; k++)
			if (nlv[k] > b->nlive[k])
				b->nlive[k] = nlv[k];
	}
}

/* liveness analysis
 * requires rpo computation
 */
void
filllive(Fn *f)
{
	Blk *b;
	Ins *i;
	int k, t, m[2], n, chg, nlv[2];
	uint w, tot_ins = 0, kill_cur = 0;
	BSet u[1], v[1], fp_mask[1];
	uchar *dirty = alloc(f->nblk * sizeof *dirty);
	uchar *out_dirty_nlive = alloc(f->nblk * sizeof *out_dirty_nlive);
	uint *kill_off = alloc(f->nblk * sizeof *kill_off);
	uint *kill_len = alloc(f->nblk * sizeof *kill_len);
	bits *kill_w0 = alloc(f->nblk * sizeof *kill_w0);
	int *kill_buf;
	Mem *ma;

	bsinit(u, f->ntmp);
	bsinit(v, f->ntmp);
	bsinit(fp_mask, f->ntmp);
	for (t=0; t<f->ntmp; t++)
		if (KBASE(f->tmp[t].cls))
			bsset(fp_mask, t);
	uint bnt = (f->ntmp + NBit - 1) / NBit;
	size_t pool_words = 0;
	if (bnt > 0 && f->nblk > 0) {
		if ((size_t)f->nblk > SIZE_MAX / 3 / (size_t)bnt / sizeof(bits))
			die("filllive: bitset pool overflow");
		pool_words = (size_t)f->nblk * 3 * (size_t)bnt;
	}
	bits *bpool = pool_words ? alloc(pool_words * sizeof *bpool) : 0;
	bits *bp = bpool;
	for (b=f->start; b; b=b->link) {
		b->in->nt = bnt;
		b->in->t = bp;
		bp += bnt;
		b->out->nt = bnt;
		b->out->t = bp;
		bp += bnt;
		b->gen->nt = bnt;
		b->gen->t = bp;
		bp += bnt;
		b->in_lo = bnt;
		b->in_hi = 0;
		b->out_lo = bnt;
		b->out_hi = 0;
		tot_ins += b->nins;
	}
	kill_buf = alloc((tot_ins ? tot_ins : 1) * sizeof *kill_buf);

	/* Static outgoing phi edge uses enter b->out and b->gen once. */
	for (b=f->start; b; b=b->link) {
		if (b->s1 && b->s1->phi)
			seed_phi_edge(b, b->s1);
		if (b->s2 && b->s2->phi)
			seed_phi_edge(b, b->s2);
		if (b->jmp.type == Jjtbl) {
			uint32_t jk;
			for (jk = 0; jk < b->njtbl; jk++)
				if (b->jtbl[jk]->phi)
					seed_phi_edge(b, b->jtbl[jk]);
		}
	}

	/* Pass 1 (reverse RPO): full transfer + nlive + static kill_list. */
	chg = 0;
	for (n=f->nblk-1; n>=0; n--) {
		b = f->rpo[n];
		if (b->s1)
			union_succ_in(b, b->s1, v);
		if (b->s2)
			union_succ_in(b, b->s2, v);
		if (b->jmp.type == Jjtbl) {
			uint32_t jk;
			for (jk = 0; jk < b->njtbl; jk++)
				union_succ_in(b, b->jtbl[jk], v);
		}
		memset(nlv, 0, sizeof nlv);
		if (T.rglob) {
			b->out->t[0] |= T.rglob;
			b->out_lo = 0;
		}
		if (b->out_lo <= b->out_hi) {
			b->in_lo = b->out_lo;
			b->in_hi = b->out_hi;
			for (w=b->out_lo; w<=b->out_hi; w++) {
				bits word = b->out->t[w];
				b->in->t[w] = word;
				if (!word)
					continue;
				bits fp = word & fp_mask->t[w];
				nlv[0] += (int)bs_popcnt(word ^ fp);
				nlv[1] += (int)bs_popcnt(fp);
			}
		}
		if (rtype(b->jmp.arg) == RCall) {
			assert((int)bscount(b->in) == T.nrglob &&
				b->in->t[0] == T.rglob);
			b->in->t[0] |= T.retregs(b->jmp.arg, nlv);
			if (b->in->t[0])
				b->in_lo = 0;
		} else
			bset_live(b->jmp.arg, b, nlv, f->tmp);
		for (k=0; k<2; k++)
			b->nlive[k] = nlv[k];

		uint kstart = kill_cur;
		bits kw0 = 0;
		for (i=&b->ins[b->nins]; i!=b->ins;) {
			if ((--i)->op == Ocall && rtype(i->arg[1]) == RCall) {
				bits retm = T.retregs(i->arg[1], m);
				kw0 |= retm;
				b->in->t[0] &= ~retm;
				for (k=0; k<2; k++) {
					nlv[k] -= m[k];
					nlv[k] += iskept(i) ? 0 : T.nrsave[k];
					if (nlv[k] > b->nlive[k])
						b->nlive[k] = nlv[k];
				}
				bits argm = T.argregs(i->arg[1], m);
				b->in->t[0] |= argm;
				if (argm)
					b->in_lo = 0;
				for (k=0; k<2; k++) {
					nlv[k] -= iskept(i) ? 0 : T.nrsave[k];
					nlv[k] += m[k];
				}
			}
			if (!req(i->to, R)) {
				assert(rtype(i->to) == RTmp);
				t = i->to.val;
				if (bshas(b->in, t))
					nlv[KBASE(f->tmp[t].cls)]--;
				bsset(b->gen, t);
				bsclr(b->in, t);
				if (t < Tmp0)
					kw0 |= BIT(t);
				else
					kill_buf[kill_cur++] = t;
			}
			for (k=0; k<2; k++)
				switch (rtype(i->arg[k])) {
				case RMem:
					ma = &f->mem[i->arg[k].val];
					bset_live(ma->base, b, nlv, f->tmp);
					bset_live(ma->index, b, nlv, f->tmp);
					break;
				default:
					bset_live(i->arg[k], b, nlv, f->tmp);
					break;
				}
			for (k=0; k<2; k++)
				if (nlv[k] > b->nlive[k])
					b->nlive[k] = nlv[k];
		}

		/* Keep only truly killed defs (not upward-exposed in b). */
		uint kw = kstart;
		for (uint kr=kstart; kr<kill_cur; kr++) {
			int kt = kill_buf[kr];
			if (!bshas(b->in, kt))
				kill_buf[kw++] = kt;
		}
		kill_off[b->id] = kstart;
		kill_len[b->id] = kw - kstart;
		kill_cur = kw;
		kill_w0[b->id] = kw0 & ~b->in->t[0];

		/* In reverse RPO, forward preds (id < b->id) haven't run yet;
		 * only back-edge preds (id >= b->id) need Pass 2+. */
		for (uint j=0; j<b->npred; j++) {
			uint pid = b->pred[j]->id;
			if (pid >= b->id) {
				dirty[pid] = 1;
				chg = 1;
			}
		}
	}

	/* Pass 2+: monotone bitset propagation using precomputed kill_list. */
	while (chg) {
		chg = 0;
		for (n=f->nblk-1; n>=0; n--) {
			b = f->rpo[n];
			if (!dirty[b->id])
				continue;
			dirty[b->id] = 0;

			int ochg = 0;
			if (b->s1)
				ochg |= union_succ_in(b, b->s1, v);
			if (b->s2)
				ochg |= union_succ_in(b, b->s2, v);
			if (b->jmp.type == Jjtbl) {
				uint32_t jk;
				for (jk = 0; jk < b->njtbl; jk++)
					ochg |= union_succ_in(b, b->jtbl[jk], v);
			}
			if (!ochg)
				continue;
			out_dirty_nlive[b->id] = 1;

			int ichg = 0;
			bits add0 = b->out->t[0] & ~kill_w0[b->id];
			if ((b->in->t[0] | add0) != b->in->t[0]) {
				b->in->t[0] |= add0;
				b->in_lo = 0;
				ichg = 1;
			}
			if (b->out_hi >= 1) {
				uint ks = kill_off[b->id];
				uint ke = ks + kill_len[b->id];
				/* Temporarily set killed bits (all guaranteed 0 in b->in)
				 * so delta = out & ~in automatically masks them out. */
				for (uint ki=ks; ki<ke; ki++)
					bsset(b->in, kill_buf[ki]);
				uint wlo = b->out_lo > 0 ? b->out_lo : 1;
				for (w=wlo; w<=b->out_hi; w++) {
					bits delta = b->out->t[w] & ~b->in->t[w];
					if (delta) {
						b->in->t[w] |= delta;
						ichg = 1;
						if (w < b->in_lo)
							b->in_lo = w;
						if (w > b->in_hi)
							b->in_hi = w;
					}
				}
				for (uint ki=ks; ki<ke; ki++)
					bsclr(b->in, kill_buf[ki]);
			}
			if (ichg) {
				chg = 1;
				for (uint j=0; j<b->npred; j++)
					dirty[b->pred[j]->id] = 1;
			}
		}
	}

	/* Recompute exact nlive[2] only for blocks whose b->out grew in Pass 2+. */
	for (n=0; n<(int)f->nblk; n++) {
		b = f->rpo[n];
		if (out_dirty_nlive[b->id])
			recompute_nlive(f, b, u, fp_mask);
	}

	if (debug['L']) {
		fprintf(stderr, "\n> Liveness analysis:\n");
		for (b=f->start; b; b=b->link) {
			fprintf(stderr, "\t%-10sin:   ", b->name);
			dumpts(b->in, f->tmp, stderr);
			fprintf(stderr, "\t          out:  ");
			dumpts(b->out, f->tmp, stderr);
			fprintf(stderr, "\t          gen:  ");
			dumpts(b->gen, f->tmp, stderr);
			fprintf(stderr, "\t          live: ");
			fprintf(stderr, "%d %d\n", b->nlive[0], b->nlive[1]);
		}
	}
}
