/* QBE as a library: functions in, machine code out.
 *
 * Any number of threads may compile at the same time.  All the state
 * of a compilation belongs to its thread. */
#ifndef QBE_H
#define QBE_H

#include <stddef.h>
#include <stdint.h>

enum {
	QBE_UNDEF, /* defined elsewhere */
	QBE_TEXT,
	QBE_RODATA,
	QBE_DATA,
	QBE_BSS,
	QBE_COLD, /* code that seldom runs, see QBE_RFUNC */
	QBE_NSEC
};

/* S is the address of the symbol, A the addend, P the address of the
 * field. */
enum {
	QBE_ABS64 = 1,
	QBE_ABS32,    /* S+A, zero-extended */
	QBE_ABS32S,   /* S+A, sign-extended */
	QBE_PC32,     /* S+A-P */
	QBE_PLT32,    /* same, for a call or a jump */
	QBE_GOTPCREL, /* address of a pointer to S, +A-P */
	QBE_TPOFF32,  /* offset in the block of thread variables */
	QBE_GOTTPOFF, /* address of that offset, +A-P */
	QBE_AARCH64_CALL26, /* B / BL imm26: (S+A-P)>>2 */
	QBE_AARCH64_ADRP21, /* ADRP imm21: ((S+A)>>12)-(P>>12) */
	QBE_AARCH64_ADD12,  /* imm12 of ADD, or of an access by its size: (S+A)&0xfff */
};

typedef struct QbeSym QbeSym;
typedef struct QbeRel QbeRel;
typedef struct QbeLoc QbeLoc;
typedef struct QbeObj QbeObj;

struct QbeSym {
	const char *name; /* 0 for a constant that QBE made, and for a
	                   * symbol of IL in words without a name */
	uint32_t id;      /* its number in IL in words */
	uint32_t sec;
	uint32_t global;
	uint32_t frame;   /* of a function: see QBE_FRAMED */
	uint64_t off;     /* in its section */
	uint64_t size;
};

struct QbeRel {
	uint64_t off;     /* in its section */
	int64_t add;
	uint32_t sym;     /* index in sym */
	uint16_t sec;     /* of the field */
	uint16_t kind;
};

/* The code from off in the text on is of `dbgloc loc`, up to the next
 * one in the function.  The number is QBE_NOLOC before the first dbgloc,
 * whose own are less.
 *
 * QBE_FRAMED says that the function has made its frame.  Its return
 * address is `frame` of its symbol above the stack pointer then, or, if
 * that is QBE_RBPFRAME, 8 above %rbp, where the caller's %rbp is.  Else the return
 * address is at the stack pointer, but for the instructions that make the
 * frame.  Those come first in what has one entry here, or in the function:
 * any of `push`, `mov %rsp, %rbp` and `sub $n, %rsp`. */
#define QBE_FRAMED 0x80000000u
#define QBE_NOLOC 0x7fffffffu
#define QBE_RBPFRAME 0xffffffffu
struct QbeLoc {
	uint32_t off;
	uint32_t loc;
};

struct QbeObj {
	unsigned char *sec[QBE_NSEC]; /* 0 for QBE_BSS */
	uint64_t size[QBE_NSEC];
	uint32_t align[QBE_NSEC];
	QbeSym *sym;
	QbeRel *rel;
	QbeLoc *loc; /* in the order of off */
	size_t nsym;
	size_t nrel;
	size_t nloc;
	/* The same for QBE_COLD, where one is at the start of what is of a
	 * function. */
	QbeLoc *cloc;
	size_t ncloc;
};

/* Compile a file of IL text.  il[len] must be 0.  target is a name
 * that `qbe -h` lists, or 0 for this machine's.  Returns 0 and fills
 * *obj, whose content lives until the thread's next call.  Returns
 * another value for an error, and qbe_error() says which. */
int qbe_compile(const char *target, const char *il, size_t len, QbeObj *obj);
const char *qbe_error(void);

/* The same for IL in words (below), n of them.  Names in it are read
 * from it as long as *obj is in use.
 *
 * Records may be split over calls and threads in any way.  What they
 * refer to outside of their call becomes a symbol of sec QBE_UNDEF.
 *
 * Both check the form of the IL, and not that every temporary is
 * defined where it is used: the IL is trusted, as an assembler's input
 * is.  All passes over blocks and value chains are iterative, so stack
 * usage does not grow with function size. */
int qbe_compile_words(const char *target, const uint32_t *il, size_t n,
	QbeObj *obj);

/* As qbe_compile_words for this machine, for a caller that reads no structure
 * of C's.  Returns 0 and gives in out the address and the bytes of one block, which
 * lives until the thread's next call: eight words, which are how many bytes of
 * text, of cold code and of constants there are, what the text's address is a multiple
 * of, and how many symbols, relocations, locations in the text and locations in
 * the cold code; then those, and then the bytes.
 *
 *     symbol: id, sec<<1 | global, off, frame
 *     relocation: sym<<1 | whether the field is in cold code, off, kind,
 *         add (its low word, its high word)
 *     location: off, loc
 *
 * Returns another value for an error, whose text out has in the same way. */
int qbe_code(const uint32_t *il, size_t n, uint64_t out[2]);

/* Free what this thread keeps between calls.  Call it before the
 * thread ends. */
void qbe_done(void);

/* IL in words of 32 bits, low byte first.
 *
 *     QBE_WORDS, hash of the operations, records
 *
 * `qbe -l` prints the hash, and the number of each operation of the IL.
 * Those change when an operation is added, and then QBE refuses the old
 * words.  Temporaries and blocks have the numbers from 0 in their
 * function.  A symbol has any number, the same in all that is linked;
 * low ones are best if they have names.
 *
 * A record starts with its sort and flags, and its length in words
 * (all of it):
 *
 *     QBE_RFUNC | exported<<8 | variadic<<9 | apart<<10 | context<<11 | class<<16,
 *         length, symbol,
 *         parameters, temporaries, blocks (the number of each),
 *         a word for each parameter: class | temporary<<4,
 *         instructions
 *     QBE_RDATA | exported<<8 | log2(alignment)<<16, length, symbol, items
 *     QBE_RNAME, length, symbol, characters and a 0, filled with zeros
 *
 * If a function is `apart`, what of it seldom runs goes to QBE_COLD: the
 * blocks that end in a trap or never ran, and those that lead nowhere
 * else.  That part has a symbol without a name, which is not global and
 * has the number of the function's.
 *
 * If a function has a `context`, `heap` gives the address of one, and only an
 * address that is made from that is of anything in it: none from memory, from
 * an argument or from a call is.
 *
 * Classes: 0 w, 1 l, 2 s, 3 d, 4 v; for parameters, arguments and
 * results also 7 sb, 8 ub, 9 sh, 10 uh; 5 is env and 6 the `...` of a
 * call; 15 is a function without a result.
 *
 * An instruction is QBE_INS(op, class, kind, kind, result, lane), then
 * the temporary of its result if result is 1, then the words of its two
 * operands.  A load has QBE_BIT for its lane if its byte is 0 or 1, and
 * QBE_FREE if it may go when unused, though it could trap, and QBE_SAME if what
 * it reads is the same all the time that the function runs, at an address that
 * is always there.  A shuffle has the 16 bytes of its mask after them, and
 * atcas the kind and the words of its third operand.  A kind says what an
 * operand is, and thereby its words:
 */
enum {
	QBE_NONE, /* there is none */
	QBE_TMP,  /* the temporary */
	QBE_INT,  /* 32 bits, sign-extended */
	QBE_LONG, /* 64 bits, low word first; also a float's */
	QBE_ADDR, /* symbol, offset */
	QBE_VEC,  /* 128 bits */
};

#define QBE_BIT 1
#define QBE_FREE 2
#define QBE_SAME 4

#define QBE_INS(op, cls, a, b, res, lane) \
	((uint32_t)(op) | (uint32_t)(cls)<<10 | (uint32_t)(a)<<13 \
	| (uint32_t)(b)<<16 | (uint32_t)(res)<<19 | (uint32_t)(lane)<<20)

/* The op of what the IL writes in another way.  A block starts with its
 * label; the first one is the start.  The bits of the label's word from
 * 10 on are how often the block ran, compared with the others of its
 * function: 0 if that is unknown, or else w for (w >> 5) << (w & 31) times,
 * so that 1 is never.
 */
enum {
	QBE_LABEL = 1000, /* block */
	QBE_PHI,   /* result; the count, then for each: block, kind, operand */
	QBE_CALL,  /* result, callee; the count, then for each argument:
	            * class | kind<<4, operand.  Lane 1 says that a w result
	            * comes with zeros in the upper half of its register, and
	            * lane 2 that the call may take the place of the function
	            * in its caller's stack: its block returns its results.
	            * Lane 4 says that it is C's `memmove`. */
	QBE_BLIT,  /* from, to; bytes */
	QBE_LOC,   /* the number of a dbgloc */
	QBE_JMP,   /* block */
	QBE_JNZ,   /* operand; block if it is not 0, block if it is */
	QBE_RET,   /* operand, or QBE_NONE */
	QBE_HLT,   /* 1 in the kind if no way leads here */
	QBE_JTBL,  /* operand w; the block for a value past the table;
	            * the count, then the block for 0, 1 and so on */
};

enum {
	QBE_WORDS = 0x57454251, /* "QBEW" */

	QBE_RFUNC = 1,
	QBE_RDATA,
	QBE_RNAME,

	/* items of data */
	QBE_DZERO = 0, /* n: that many zeros */
	QBE_DBYTES,    /* n, and as many bytes, filled to a word */
	QBE_DADDR,     /* symbol, offset: 8 bytes */
	QBE_DADDR32,   /* the same in 4 bytes */
};

#endif
