/* Passes from the driver of pion's QBE. */
#include "all.h"

/* A table's index is compared in the block before it, which goes to the
 * first target if the table does not hold the index. That lets the table
 * jump of a target take no register but what it computes. */
void
jtguard(Fn *fn)
{
	Blk *b, *t, *s;
	Phi *p;
	Con c;
	Ref r;
	uint n, a;

	for (b=fn->start; b; b=b->link) {
		if (b->jmp.type != Jjtbl)
			continue;
		t = newblk();
		t->name = objmode ? b->name : strf(PFn, "%s_table", b->name);
		t->jmp = b->jmp;
		t->jtbl = b->jtbl;
		t->njtbl = b->njtbl;
		t->s1 = t->jtbl[0];
		for (n=0; n<t->njtbl; n++) {
			s = t->jtbl[n];
			for (p=s->phi; p; p=p->link) {
				if (p->blk[p->narg-1] == t)
					break; /* the table repeats s */
				for (a=0; p->blk[a]!=b; a++)
					if (a == p->narg-1)
						break;
				if (p->blk[a] != b)
					break;
				if (s != b->s1) {
					p->blk[a] = t;
					continue;
				}
				vgrow(&p->arg, p->narg+1);
				vgrow(&p->blk, p->narg+1);
				p->arg[p->narg] = p->arg[a];
				p->blk[p->narg++] = t;
			}
		}
		c = (Con){.type = CBits, .bits.i = b->njtbl};
		r = newtmp("jt", Kw, fn);
		curi = insb + NIns;
		emit(Ocultw, Kw, r, b->jmp.arg, newcon(&c, fn));
		addins(&b->ins, &b->nins, curi);
		b->jmp.type = Jjnz;
		b->jmp.arg = r;
		b->s2 = b->s1;
		b->s1 = t;
		b->jtbl = 0;
		b->njtbl = 0;
		t->link = b->link;
		b->link = t;
		b = t;
		fn->nblk++;
	}
}

static int
is_hlt(const Blk *b)
{
	return b->jmp.type == Jhlt;
}

static int
is_cold_block(const Blk *b)
{
	const Blk *t = b;
	int depth;

	if (is_hlt(b))
		return 1;
	for (depth = 0; depth < 4 && t->istramp && t->jmp.type == Jjmp && t->s1; depth++) {
		t = t->s1;
		if (is_hlt(t))
			return 1;
	}
	return 0;
}

void
layout_cold_blocks(Fn *fn)
{
	Blk *hot_head, *hot_tail, *cold_head, *cold_tail, *b, *next;

	/* the conditional branches of rv64 reach 4 KB */
	if (strncmp(T.name, "arm64", 5) != 0 && strncmp(T.name, "amd64", 5) != 0)
		return;
	if (!fn->start || !fn->start->link)
		return;
	hot_head = hot_tail = 0;
	cold_head = cold_tail = 0;
	for (b = fn->start->link; b; b = next) {
		next = b->link;
		b->link = 0;
		if (is_cold_block(b)) {
			if (cold_tail)
				cold_tail->link = b;
			else
				cold_head = b;
			cold_tail = b;
		} else {
			if (hot_tail)
				hot_tail->link = b;
			else
				hot_head = b;
			hot_tail = b;
		}
	}
	if (hot_head) {
		fn->start->link = hot_head;
		hot_tail->link = cold_head;
	} else {
		fn->start->link = cold_head;
	}
}

/* Give frequently revisited switch arms separate indirect branch sites.
 * A hot loop-internal predecessor (b->loop >= head->loop, not only a strict
 * back edge) that jumps to a short guard whose one side is a private short
 * jump table takes the guard and its own copy of the table block. The copy
 * branches to exactly the same arms and default. Work after allocation: the
 * incoming edge has already reconciled registers. */
enum { MaxSites = 24, MaxTable = 32 };

static int
shortdispatchblock(Blk *b)
{
	uint j, n;

	n = 0;
	for (j=0; j<b->nins; j++)
		if (b->ins[j].op == Ocall)
			return 0;
		else if (b->ins[j].op != Odbgloc)
			n++;
	return n <= 16;
}

static int
guardedtable(Blk *head, Blk *t)
{
	return t && t->jmp.type == Jjtbl && t->npred == 1 && t->pred[0] == head
		&& !t->phi && t->njtbl <= MaxTable && shortdispatchblock(t);
}

void
replicatedispatch(Fn *fn)
{
	Blk *b, *head, *table, *other, *clone;
	Ins *seq;
	uint n, sites = 0;

	for (n=0; n<fn->nblk && sites<MaxSites; n++) {
		b = fn->rpo[n];
		head = b->s1;
		if (b->jmp.type != Jjmp || !head || b == head
		|| head->loop <= 1 || b->loop < head->loop
		|| head->npred < 3 || head->phi || !shortdispatchblock(head)
		|| !head->s1 || !head->s2)
			continue;
		/* Either side may be the table; check both in full. */
		if (guardedtable(head, head->s1))
			table = head->s1;
		else if (guardedtable(head, head->s2))
			table = head->s2;
		else
			continue;
		clone = newblk();
		clone->name = strf(PFn, "dispatch.%u", sites++);
		/* ARM64 text emission may lower instructions in place. */
		idup(clone, table->ins, table->nins);
		clone->jmp = table->jmp;
		clone->s1 = table->s1;
		clone->jtbl = table->jtbl;
		clone->njtbl = table->njtbl;
		clone->jt = table->jt;
		clone->jtbl_owner = table;
		clone->loop = table->loop;
		clone->link = b->link;
		b->link = clone;
		if (b->nins + head->nins > 0) {
			seq = alloc((b->nins + head->nins) * sizeof *seq);
			icpy(icpy(seq, b->ins, b->nins), head->ins, head->nins);
			b->ins = seq;
			b->nins += head->nins;
		}
		b->jmp = head->jmp;
		b->s1 = head->s1 == table ? clone : head->s1;
		b->s2 = head->s2 == table ? clone : head->s2;
		/* The other side gained b as a predecessor: keep a table there
		 * from passing as private until fillcfg recounts. */
		other = table == head->s1 ? head->s2 : head->s1;
		if (other != table)
			other->npred++;
	}
	if (sites) {
		fillcfg(fn);
		for (n=0; n<fn->nblk; n++) {
			Blk *o;
			b = fn->rpo[n];
			o = b->jtbl_owner;
			if (!o || (o->id < fn->nblk && fn->rpo[o->id] == o))
				continue;
			/* Original owner became unreachable: promote b to own the table
			 * and repoint remaining clones of o to b. */
			b->jtbl_owner = 0;
			for (uint k=n+1; k<fn->nblk; k++)
				if (fn->rpo[k]->jtbl_owner == o)
					fn->rpo[k]->jtbl_owner = b;
		}
	}
}

/* Rotate idiom: `or|xor|add (shr x, c), (shl x, W - c)` -> `ror x, c`.
 *
 * Exact for every value of x when, as checked below:
 *   - the right shift is logical (`shr`, never `sar`) and both shifts and the
 *     combining instruction have the class of the result (`w`: W = 32, `l`:
 *     W = 64; a `w` shift reads the low 32 bits of x, as `ror w` does);
 *   - both counts are constants with 0 < c < W and c + c' == W, so the two
 *     shifted values have disjoint bits and `or`, `xor` and `add` all equal
 *     the rotation (variable counts are left alone: `x << (W - n)` is not a
 *     rotation for n == 0 and QBE masks counts);
 *   - both shifts read the same value, possibly through `copy` chains (the
 *     front end reloads a promoted local for each use).
 *
 * It runs after the last GCM and if-conversion, inside the window qbe_tv
 * validates (`After GCM` against `After rotate fusion`, printed by `-d K`,
 * which also covers threadjmp, ifconvert and bitopt; qbe_tv proves each
 * fused rotation exact), and before the FP-rounding and
 * ABI lowering, so every operand is still a virtual temporary (no physical
 * register, no ABI copy) and the uses filled by the last of those passes
 * are current.  No later pass removes dead code before isel, so a shift
 * whose last use was fused becomes a nop here.  Returns 1 if anything
 * changed. */
/* The value a shift reads: follow `copy` only while its source is another
 * SSA temporary or a constant; stop at any other source (a register, a
 * memory slot, ...) and return the copy's own temporary, never the source. */
static Ref
rotate_root(Fn *fn, Ref r)
{
	Ins *d;
	Ref a;

	while (rtype(r) == RTmp && r.val >= Tmp0) {
		d = fn->tmp[r.val].def;
		if (!d || d->op != Ocopy)
			break;
		a = d->arg[0];
		if (!(rtype(a) == RTmp && a.val >= Tmp0) && rtype(a) != RCon)
			break;
		r = a;
	}
	return r;
}

int
fuse_rotate(Fn *fn)
{
	Blk *b;
	Ins *i, *d0, *d1, *sr, *sl;
	int64_t cr, cl, w;
	int changed;

	changed = 0;
	for (b=fn->start; b; b=b->link)
		for (i=b->ins; i<&b->ins[b->nins]; i++) {
			if (i->op != Oor && i->op != Oxor && i->op != Oadd)
				continue;
			if (KBASE(i->cls) != 0
			|| rtype(i->arg[0]) != RTmp || i->arg[0].val < Tmp0
			|| rtype(i->arg[1]) != RTmp || i->arg[1].val < Tmp0)
				continue;
			d0 = fn->tmp[i->arg[0].val].def;
			d1 = fn->tmp[i->arg[1].val].def;
			if (!d0 || !d1 || d0->cls != i->cls || d1->cls != i->cls)
				continue;
			if (d0->op == Oshr && d1->op == Oshl) {
				sr = d0;
				sl = d1;
			} else if (d0->op == Oshl && d1->op == Oshr) {
				sr = d1;
				sl = d0;
			} else
				continue;
			if (rtype(sr->arg[1]) != RCon || fn->con[sr->arg[1].val].type != CBits
			|| rtype(sl->arg[1]) != RCon || fn->con[sl->arg[1].val].type != CBits)
				continue;
			cr = fn->con[sr->arg[1].val].bits.i;
			cl = fn->con[sl->arg[1].val].bits.i;
			w = KWIDE(i->cls) ? 64 : 32;
			if (cr <= 0 || cr >= w || cl <= 0 || cl >= w || cr + cl != w)
				continue;
			if (rtype(sr->arg[0]) != RTmp || sr->arg[0].val < Tmp0
			|| rtype(sl->arg[0]) != RTmp || sl->arg[0].val < Tmp0)
				continue;
			if (!req(rotate_root(fn, sr->arg[0]), rotate_root(fn, sl->arg[0])))
				continue;
			i->op = Orotr;
			i->arg[0] = sr->arg[0];
			i->arg[1] = sr->arg[1];
			if (--fn->tmp[sr->to.val].nuse == 0)
				*sr = (Ins){.op = Onop};
			if (--fn->tmp[sl->to.val].nuse == 0)
				*sl = (Ins){.op = Onop};
			changed = 1;
		}
	return changed;
}

