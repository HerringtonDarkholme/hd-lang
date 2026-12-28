/* An object as an ELF64 relocatable file, for x86-64. */
#include "all.h"


static const char shstr[] =
	"\0.text\0.rodata\0.data\0.bss\0.rela.text\0.rela.rodata\0"
	".rela.data\0.symtab\0.strtab\0.shstrtab\0.note.GNU-stack\0"
	".text.unlikely\0.rela.text.unlikely";

static void
put(FILE *f, uint64_t v, int n)
{
	while (n--) {
		fputc(v & 0xff, f);
		v >>= 8;
	}
}

static uint
shname(char *s)
{
	uint i;

	for (i=0; i<sizeof shstr; i++)
		if (i == 0 || !shstr[i-1])
		if (strcmp(shstr+i, s) == 0)
			return i;
	die("unreachable");
}

/* ELF section number of ours, and of its relocations */
static const uchar secno[QBE_NSEC] = {
	[QBE_TEXT] = 1, [QBE_RODATA] = 2, [QBE_DATA] = 3, [QBE_BSS] = 4,
	[QBE_COLD] = 12,
};
static const uchar relsec[QBE_NSEC] = {
	[QBE_TEXT] = 5, [QBE_RODATA] = 6, [QBE_DATA] = 7, [QBE_COLD] = 13,
};

static const uchar relno[] = {
	[QBE_ABS64] = 1, [QBE_ABS32] = 10, [QBE_ABS32S] = 11,
	[QBE_PC32] = 2, [QBE_PLT32] = 4, [QBE_GOTPCREL] = 9,
	[QBE_TPOFF32] = 23, [QBE_GOTTPOFF] = 22,
};

typedef struct Sh Sh;
struct Sh {
	char *name;
	uint type, flags;
	uint64_t off, size;
	uint link, info, align, ent;
};

void
elfwrite(QbeObj *o, FILE *f)
{
	static char *const sname[] = {".text", ".rodata", ".data", ".bss",
		".text.unlikely"};
	static char *const rname[] = {".rela.text", ".rela.rodata",
		".rela.data", 0, ".rela.text.unlikely"};
	static const uchar flags[] = {2|4, 2, 2|1, 2|1, 2|4};
	Sh sh[14], *h;
	uint32_t *no;
	uint64_t off, str, cnt[QBE_NSEC];
	QbeSym *s;
	QbeRel *r;
	size_t i, nloc;
	uint n, pass, k;

	/* local symbols come first */
	no = emalloc((o->nsym+1) * sizeof *no);
	nloc = 1;
	for (i=0; i<o->nsym; i++)
		if (!o->sym[i].global)
			no[i] = nloc++;
	n = nloc;
	for (i=0; i<o->nsym; i++)
		if (o->sym[i].global)
			no[i] = n++;
	memset(cnt, 0, sizeof cnt);
	for (r=o->rel; r<&o->rel[o->nrel]; r++)
		cnt[r->sec]++;
	str = 1;
	for (s=o->sym; s<&o->sym[o->nsym]; s++)
		if (s->name)
			str += strlen(s->name) + 1;

	memset(sh, 0, sizeof sh);
	sh[0].name = "";
	off = 64;
#define ALIGN(n) (off = (off + (n)-1) & -(uint64_t)(n))
	for (n=QBE_TEXT; n<QBE_NSEC; n++) {
		h = &sh[secno[n]];
		*h = (Sh){.name = sname[n-1], .type = n == QBE_BSS ? 8 : 1,
			.flags = flags[n-1], .size = o->size[n],
			.align = o->align[n]};
		h->off = ALIGN(h->align);
		if (n != QBE_BSS)
			off += h->size;
	}
	for (n=QBE_TEXT; n<QBE_NSEC; n++) {
		if (n == QBE_BSS)
			continue;
		h = &sh[relsec[n]];
		*h = (Sh){.name = rname[n-1], .type = 4, .flags = 0x40,
			.size = 24*cnt[n], .link = 8, .info = secno[n],
			.align = 8, .ent = 24};
		h->off = ALIGN(8);
		off += h->size;
	}
	sh[8] = (Sh){.name = ".symtab", .type = 2, .off = ALIGN(8),
		.size = 24*(o->nsym+1), .link = 9, .info = nloc,
		.align = 8, .ent = 24};
	off += sh[8].size;
	sh[9] = (Sh){.name = ".strtab", .type = 3, .off = off,
		.size = str, .align = 1};
	off += str;
	sh[10] = (Sh){.name = ".shstrtab", .type = 3, .off = off,
		.size = sizeof shstr, .align = 1};
	off += sizeof shstr;
	sh[11] = (Sh){.name = ".note.GNU-stack", .type = 1, .off = off,
		.align = 1};
	ALIGN(8);

	/* header */
	fwrite("\177ELF\2\1\1\0\0\0\0\0\0\0\0\0", 1, 16, f);
	put(f, 1, 2);
	put(f, 62, 2);
	put(f, 1, 4);
	put(f, 0, 8);
	put(f, 0, 8);
	put(f, off, 8);
	put(f, 0, 4);
	put(f, 64, 2);
	put(f, 0, 4);
	put(f, 64, 2);
	put(f, 14, 2);
	put(f, 10, 2);

	off = 64;
#define PAD(h) for (; off<(h).off; off++) fputc(0, f)
	for (n=QBE_TEXT; n<QBE_NSEC; n++) {
		if (n == QBE_BSS)
			continue;
		PAD(sh[secno[n]]);
		if (o->size[n])
			fwrite(o->sec[n], 1, o->size[n], f);
		off += o->size[n];
	}
	for (n=QBE_TEXT; n<QBE_NSEC; n++) {
		if (n == QBE_BSS)
			continue;
		PAD(sh[relsec[n]]);
		for (r=o->rel; r<&o->rel[o->nrel]; r++)
			if (r->sec == n) {
				put(f, r->off, 8);
				put(f, relno[r->kind], 4);
				put(f, no[r->sym], 4);
				put(f, r->add, 8);
			}
		off += 24*cnt[n];
	}
	PAD(sh[8]);
	for (k=0; k<24; k++)
		fputc(0, f);
	str = 1;
	for (pass=0; pass<2; pass++) {
		str = 1;
		for (s=o->sym; s<&o->sym[o->nsym]; s++) {
			if (s->global == pass) {
				put(f, s->name ? str : 0, 4);
				k = s->sec == QBE_UNDEF ? 0
					: s->sec == QBE_TEXT || s->sec == QBE_COLD
					? 2 : 1;
				put(f, s->global << 4 | k, 1);
				put(f, 0, 1);
				put(f, secno[s->sec], 2);
				put(f, s->off, 8);
				put(f, s->size, 8);
			}
			if (s->name)
				str += strlen(s->name) + 1;
		}
	}
	fputc(0, f);
	for (s=o->sym; s<&o->sym[o->nsym]; s++)
		if (s->name)
			fwrite(s->name, 1, strlen(s->name) + 1, f);
	fwrite(shstr, 1, sizeof shstr, f);
	off = sh[11].off;
	PAD(((Sh){.off = (off+7) & -(uint64_t)8}));
	for (h=sh; h<&sh[14]; h++) {
		put(f, shname(h->name), 4);
		put(f, h->type, 4);
		put(f, h->flags, 8);
		put(f, 0, 8);
		put(f, h->off, 8);
		put(f, h->size, 8);
		put(f, h->link, 4);
		put(f, h->info, 4);
		put(f, h->align ? h->align : 1, 8);
		put(f, h->ent, 8);
	}
	free(no);
}
