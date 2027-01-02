/* An object as an ELF64 relocatable file for arm64, for tools/test.sh alone.
 *
 * hd maps the object that QBE leaves in memory and has no use for such a file,
 * so ../elf.c writes x86-64 only.  This is that writer: it gives each kind of
 * relocation that arm64 has the number of one that ../elf.c knows, and then
 * puts arm64's numbers into the file. */
#define _POSIX_C_SOURCE 200809L /* open_memstream */
#define elfwrite elfwrite_amd64
#include "../elf.c"
#undef elfwrite

static const struct {
	uchar kind; /* of arm64 */
	uchar as;   /* of ../elf.c, which writes: */
	uchar amd64;
	uint16_t arm64;
} rels[] = {
	{QBE_ABS64, QBE_ABS64, 1, 257},
	{QBE_PC32, QBE_PC32, 2, 261}, /* PREL32, in jump tables */
	{QBE_AARCH64_CALL26, QBE_PLT32, 4, 283},
	{QBE_AARCH64_ADRP21, QBE_ABS32, 10, 275}, /* ADR_PREL_PG_HI21 */
	{QBE_AARCH64_ADD12, QBE_ABS32S, 11, 277}, /* ADD_ABS_LO12_NC */
};

static uint64_t
get(char *p, int n)
{
	uint64_t v;

	for (v=0; n--;)
		v = v << 8 | (uchar)p[n];
	return v;
}

/* ADD_ABS_LO12_NC, or LDST8_.. to LDST128_ABS_LO12_NC if ins is an access of memory */
static uint
lo12(uint32_t ins)
{
	static const uint16_t access[] = {278, 284, 285, 286};

	if ((ins & 0x3b000000) != 0x39000000)
		return 277;
	return (ins & 0x04800000) == 0x04800000 ? 299 : access[ins >> 30];
}

void
elfwrite(QbeObj *o, FILE *f)
{
	FILE *mem;
	QbeRel *r;
	char *buf, *h, *p, *sec;
	size_t len;
	uint n, k, t;

	for (r=o->rel; r<&o->rel[o->nrel]; r++) {
		for (k=0; rels[k].kind != r->kind;)
			if (++k == sizeof rels / sizeof rels[0])
				err("a relocation that arm64 has not");
		r->kind = rels[k].as;
	}
	mem = open_memstream(&buf, &len);
	if (!mem)
		die("out of memory");
	elfwrite_amd64(o, mem);
	fclose(mem);
	buf[18] = (char)183; /* e_machine */
	h = buf + get(buf+40, 8);
	for (n=get(buf+60, 2); n--; h+=64) {
		if (get(h+4, 4) != 4) /* SHT_RELA */
			continue;
		p = buf + get(h+24, 8);
		/* the section that sh_info names */
		sec = buf + get(buf+40, 8) + 64 * get(h+44, 4);
		sec = buf + get(sec+24, 8);
		for (len=get(h+32, 8)/24; len--; p+=24) {
			for (k=0; rels[k].amd64 != get(p+8, 4); k++)
				;
			t = rels[k].arm64;
			if (t == 277)
				t = lo12(get(sec + get(p, 8), 4));
			p[8] = t;
			p[9] = t >> 8;
		}
	}
	fwrite(buf, 1, h - buf, f);
	free(buf);
}
