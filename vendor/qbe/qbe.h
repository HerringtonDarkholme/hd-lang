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
};

typedef struct QbeSym QbeSym;
typedef struct QbeRel QbeRel;
typedef struct QbeLoc QbeLoc;
typedef struct QbeObj QbeObj;

struct QbeSym {
	const char *name; /* 0 for a constant that QBE made */
	uint32_t sec;
	uint32_t global;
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
 * one in the function. */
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
};

/* Compile a file of IL text.  il[len] must be 0.  target is a name
 * that `qbe -h` lists, or 0 for this machine's.  Returns 0 and fills
 * *obj, whose content lives until the thread's next call.  Returns
 * another value for an error, and qbe_error() says which. */
int qbe_compile(const char *target, const char *il, size_t len, QbeObj *obj);
const char *qbe_error(void);

/* Free what this thread keeps between calls.  Call it before the
 * thread ends. */
void qbe_done(void);

#endif
