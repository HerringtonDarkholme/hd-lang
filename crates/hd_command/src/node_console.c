/* A narrow Node-API binding for per-descriptor terminal dimensions.
 * No Node private handles, TTY streams, event listeners, or descriptor mutations.
 * Node-API owns every returned value. The callback retains no native state.
 */
#include <stddef.h>
#include <stdint.h>
#include <errno.h>
#ifdef _WIN32
#include <windows.h>
#define EXPORT __declspec(dllexport)
#else
#include <sys/ioctl.h>
#include <unistd.h>
#define EXPORT __attribute__((visibility("default")))
#endif

typedef struct napi_env__ *napi_env;
typedef struct napi_value__ *napi_value;
typedef struct napi_callback_info__ *napi_callback_info;
typedef int napi_status;
typedef napi_value (*napi_callback)(napi_env, napi_callback_info);
#define API(V) \
 V(napi_get_cb_info, (napi_env, napi_callback_info, size_t *, napi_value *, napi_value *, void **)) \
 V(napi_get_value_int32, (napi_env, napi_value, int32_t *)) \
 V(napi_create_double, (napi_env, double, napi_value *)) \
 V(napi_create_function, (napi_env, const char *, size_t, napi_callback, void *, napi_value *)) \
 V(napi_set_named_property, (napi_env, napi_value, const char *, napi_value))

#ifdef _WIN32
/* Resolve Node-API from the executable, so no node.lib or Node headers are
 * needed by cargo install. Each environment initializes its calling thread.
 * Thread-local pointers avoid shared writes when Node workers load the addon.
 */
#ifdef _MSC_VER
#define LOCAL __declspec(thread)
#else
#define LOCAL _Thread_local
#endif
#define DECLARE(name, args) typedef napi_status (__cdecl *name##_fn) args; static LOCAL name##_fn name;
#else
#define DECLARE(name, args) extern napi_status name args;
#endif
API(DECLARE)
#undef DECLARE

static int dimensions(int fd, uint16_t *columns, uint16_t *rows) {
#ifdef _WIN32
    HANDLE owned = INVALID_HANDLE_VALUE;
    HANDLE handle;
    if (fd == 0) {
        /* Console input and its active output buffer belong to the attached
         * console; GetConsoleScreenBufferInfo requires the output handle.
         * No bytes are read and the input handle is never replaced.
         */
        owned = CreateFileW(L"CONOUT$", GENERIC_READ,
                            FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                            OPEN_EXISTING, 0, NULL);
        if (owned == INVALID_HANDLE_VALUE) return (int)GetLastError();
        handle = owned;
    } else {
        handle = GetStdHandle(fd == 1 ? STD_OUTPUT_HANDLE : STD_ERROR_HANDLE);
    }
    CONSOLE_SCREEN_BUFFER_INFO info;
    int error = 0;
    if (!GetConsoleScreenBufferInfo(handle, &info)) {
        error = (int)GetLastError();
    } else {
        int width = (int)info.srWindow.Right - (int)info.srWindow.Left + 1;
        int height = (int)info.srWindow.Bottom - (int)info.srWindow.Top + 1;
        if (width < 0 || width > UINT16_MAX || height < 0 || height > UINT16_MAX) {
            error = ERROR_INVALID_DATA;
        } else {
            *columns = (uint16_t)width;
            *rows = (uint16_t)height;
        }
    }
    if (owned != INVALID_HANDLE_VALUE) CloseHandle(owned);
    return error;
#else
    struct winsize size;
    if (ioctl(fd, TIOCGWINSZ, &size) != 0) return errno;
    *columns = size.ws_col;
    *rows = size.ws_row;
    return 0;
#endif
}

static napi_value query(napi_env env, napi_callback_info info) {
    napi_value argv[1], value;
    size_t argc = 1;
    int32_t fd;
    uint16_t columns = 0, rows = 0;
    int error = EINVAL;
    if (napi_get_cb_info(env, info, &argc, argv, NULL, NULL) == 0 && argc == 1 &&
        napi_get_value_int32(env, argv[0], &fd) == 0 && fd >= 0 && fd <= 2) {
        error = dimensions(fd, &columns, &rows);
    }
    /* Both u16 dimensions fit exactly in a JavaScript Number. A negative
     * value carries the OS error; this private boundary allocates one scalar.
     */
    double result = error ? -(double)(uint32_t)error
                          : (double)((uint32_t)columns | ((uint32_t)rows << 16));
    if (napi_create_double(env, result, &value) != 0) return NULL;
    return value;
}

EXPORT napi_value napi_register_module_v1(napi_env env, napi_value exports) {
#ifdef _WIN32
    HMODULE executable = GetModuleHandleW(NULL);
#define BIND(name, args) name = (name##_fn)GetProcAddress(executable, #name); if (!name) return NULL;
    API(BIND)
#undef BIND
#endif
    napi_value function;
    if (napi_create_function(env, "terminal_size", (size_t)-1, query, NULL, &function) != 0 ||
        napi_set_named_property(env, exports, "terminal_size", function) != 0) return NULL;
    return exports;
}
