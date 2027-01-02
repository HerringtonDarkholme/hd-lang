/* What the system says of a fault in compiled code, as words, and the way out of
 * that code. This is all that runs inside a signal handler or an exception
 * handler: it takes no lock, allocates nothing and calls no hd. Which trap the
 * words mean is decided after the code has left (trap.rs, lib/std/rt/trap.hd).
 *
 * Prior art: Go's `sigtramp` and `sighandler` (runtime/sys_linux_amd64.s,
 * signal_unix.go) change the context so that the thread goes on in `sigpanic`,
 * outside of the handler. */
#define _GNU_SOURCE
#define _DARWIN_C_SOURCE
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#include <signal.h>
#endif
#ifdef _MSC_VER
#define PER_THREAD __declspec(thread)
#else
#define PER_THREAD _Thread_local
#endif

/* `Kind` in trap.rs, and the constants of lib/std/rt/trap.hd. */
enum { ILLEGAL, DIVIDE, MEMORY, STACK };
/* How code left (switch.rs). */
enum { TRAPPED = 2 };

/* `Activation` in switch.rs, which checks these places. */
struct activation {
	uint64_t host, code, number, buffer, low, high;
	uint64_t kind, address, pc, sp;
	/* In the order of their numbers in instructions. */
	uint64_t registers[31];
};

static PER_THREAD struct activation *running;
/* `switch_to(unused, stack, how)` of arch. */
static uint64_t leave;

/* Where this thread says whose code it runs, or none. */
struct activation **hd_trap_running(void)
{
	return &running;
}

/* The activation whose stack `sp` is on: the thread runs its code, or C that it
 * called. */
static struct activation *of_stack(uint64_t sp)
{
	struct activation *on = running;
	return on && on->low <= sp && sp <= on->high ? on : NULL;
}

static void note(struct activation *on, int kind, uint64_t address, uint64_t pc, uint64_t sp)
{
	on->kind = (uint64_t)kind;
	on->address = address;
	on->pc = pc;
	on->sp = sp;
}

#ifdef _WIN32

static LONG CALLBACK handle(EXCEPTION_POINTERS *why)
{
	EXCEPTION_RECORD *record = why->ExceptionRecord;
	CONTEXT *at = why->ContextRecord;
	struct activation *on = of_stack(at->Rsp);
	uint64_t address = 0;
	int kind;

	if (!on)
		return EXCEPTION_CONTINUE_SEARCH;
	switch (record->ExceptionCode) {
	case EXCEPTION_ILLEGAL_INSTRUCTION:
		kind = ILLEGAL;
		break;
	case EXCEPTION_INT_DIVIDE_BY_ZERO:
	case EXCEPTION_INT_OVERFLOW:
		kind = DIVIDE;
		break;
	case EXCEPTION_ACCESS_VIOLATION:
		kind = MEMORY;
		if (record->NumberParameters >= 2)
			address = record->ExceptionInformation[1];
		break;
	case EXCEPTION_GUARD_PAGE:
	case EXCEPTION_STACK_OVERFLOW:
		kind = STACK;
		break;
	default:
		return EXCEPTION_CONTINUE_SEARCH;
	}
	note(on, kind, address, at->Rip, at->Rsp);
	/* `Rax` to `R15` are in the order of their numbers. */
	memcpy(on->registers, &at->Rax, 16 * sizeof(uint64_t));
	at->Rip = leave;
	at->Rdx = on->host;
	at->R8 = TRAPPED;
	return EXCEPTION_CONTINUE_EXECUTION;
}

int hd_trap_install(uint64_t to)
{
	leave = to;
	return AddVectoredExceptionHandler(1, handle) != NULL;
}

#else

static const int SIGNALS[] = {SIGSEGV, SIGBUS, SIGILL, SIGFPE};
enum { COUNT = sizeof SIGNALS / sizeof *SIGNALS };
/* What handled each before. */
static struct sigaction before[COUNT];

/* Takes the fault if it is of compiled code. */
static int take(int signal, siginfo_t *info, void *context)
{
	ucontext_t *uc = context;
	struct activation *on;
	int kind = signal == SIGILL ? ILLEGAL : signal == SIGFPE ? DIVIDE : MEMORY;
	uint64_t address = (uint64_t)(uintptr_t)info->si_addr;
#if defined(__x86_64__) && defined(__linux__)
	static const unsigned char ORDER[] = {
		REG_RAX, REG_RCX, REG_RDX, REG_RBX, REG_RSP, REG_RBP, REG_RSI, REG_RDI,
		REG_R8, REG_R9, REG_R10, REG_R11, REG_R12, REG_R13, REG_R14, REG_R15,
	};
	greg_t *at = uc->uc_mcontext.gregs;

	if (!(on = of_stack((uint64_t)at[REG_RSP])))
		return 0;
	note(on, kind, address, (uint64_t)at[REG_RIP], (uint64_t)at[REG_RSP]);
	for (size_t k = 0; k < sizeof ORDER; k++)
		on->registers[k] = (uint64_t)at[ORDER[k]];
	at[REG_RIP] = (greg_t)leave;
	at[REG_RSI] = (greg_t)on->host;
	at[REG_RDX] = TRAPPED;
#elif defined(__aarch64__) && defined(__linux__)
	mcontext_t *at = &uc->uc_mcontext;

	if (!(on = of_stack(at->sp)))
		return 0;
	note(on, kind, address, at->pc, at->sp);
	memcpy(on->registers, at->regs, sizeof on->registers);
	at->pc = leave;
	at->regs[1] = on->host;
	at->regs[2] = TRAPPED;
#elif defined(__aarch64__) && defined(__APPLE__)
	_STRUCT_ARM_THREAD_STATE64 *at = &uc->uc_mcontext->__ss;

	if (!(on = of_stack(at->__sp)))
		return 0;
	note(on, kind, address, at->__pc, at->__sp);
	memcpy(on->registers, at->__x, 29 * sizeof(uint64_t));
	on->registers[29] = at->__fp;
	on->registers[30] = at->__lr;
	at->__pc = leave;
	at->__x[1] = on->host;
	at->__x[2] = TRAPPED;
#else
#error "no signal context for this system"
#endif
	return 1;
}

static void handle(int signal, siginfo_t *info, void *context)
{
	struct sigaction *old = before;

	if (take(signal, info, context))
		return;
	/* It is for whoever had the signal. */
	while (SIGNALS[old - before] != signal)
		old++;
	if (old->sa_flags & SA_SIGINFO)
		old->sa_sigaction(signal, info, context);
	else if (old->sa_handler == SIG_DFL || old->sa_handler == SIG_IGN)
		/* The instruction meets the default when it runs again. */
		sigaction(signal, old, NULL);
	else
		old->sa_handler(signal);
}

/* Once a process, before any code runs. */
int hd_trap_install(uint64_t to)
{
	struct sigaction now;

	leave = to;
	memset(&now, 0, sizeof now);
	now.sa_sigaction = handle;
	now.sa_flags = SA_SIGINFO | SA_ONSTACK | SA_NODEFER;
	sigemptyset(&now.sa_mask);
	/* The handler reads what was before from its first signal on. */
	for (int k = 0; k < COUNT; k++)
		if (sigaction(SIGNALS[k], NULL, &before[k]) || sigaction(SIGNALS[k], &now, NULL))
			return 0;
	return 1;
}

#endif
