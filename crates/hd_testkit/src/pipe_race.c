// Test-only Darwin interposition, loaded only in our own selected test process.
// Pause after pipe() and before Rust's fcntl(CLOEXEC); the Rust test schedules
// a competing hd spawn on the correct side of this bounded handshake.
#define _DARWIN_C_SOURCE
#include <fcntl.h>
#include <limits.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

static atomic_int used;

static int paused_pipe(int fds[2]) {
    int result = pipe(fds);
    const char *base = getenv("HD_TEST_PIPE_GAP");
    if (result != 0 || base == NULL) return result;
    char arm[PATH_MAX], ready[PATH_MAX], release[PATH_MAX];
    if (snprintf(arm, sizeof arm, "%s.arm", base) >= (int)sizeof arm ||
        snprintf(ready, sizeof ready, "%s.ready", base) >= (int)sizeof ready ||
        snprintf(release, sizeof release, "%s.release", base) >= (int)sizeof release)
        _exit(81);
    if (access(arm, F_OK) != 0 || atomic_exchange(&used, 1)) return result;
    int out = open(ready, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
    if (out < 0) _exit(82);
    close(out);
    const struct timespec pause = {0, 1000000};
    // At most ten seconds, solely a deadlock guard for the IPC handshake.
    for (int n = 0; n < 10000; ++n) {
        if (access(release, F_OK) == 0) return result;
        nanosleep(&pause, NULL);
    }
    _exit(83);
}

__attribute__((used, section("__DATA,__interpose")))
static const struct { const void *replacement; const void *original; } interpose_pipe = {
    (const void *)(uintptr_t)&paused_pipe,
    (const void *)(uintptr_t)&pipe,
};
