/* Narrow Node-API bindings for OS operations Node does not expose:
 * per-descriptor terminal dimensions, routed-file position, and Windows paths.
 * No Node private handles, streams, event listeners, chdir or retained state.
 * Node-API owns every returned value. Callbacks retain no native state.
 */
#include <stddef.h>
#include <stdbool.h>
#include <stdint.h>
#include <errno.h>
#ifdef _WIN32
#include <windows.h>
#define EXPORT __declspec(dllexport)
#else
#include <sys/ioctl.h>
#include <sys/types.h>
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
 V(napi_get_value_bigint_int64, (napi_env, napi_value, int64_t *, bool *)) \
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
#ifdef _WIN32
#define WINDOWS_API(V) \
 V(napi_get_value_string_utf16, (napi_env, napi_value, uint16_t *, size_t, size_t *)) \
 V(napi_create_string_utf16, (napi_env, const uint16_t *, size_t, napi_value *))
WINDOWS_API(DECLARE)
#endif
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

#ifdef _WIN32
/* Node's path.resolve does not use Windows' per-drive current directories.
 * Ask the OS directly, as Rust std::path::absolute does. No process, chdir,
 * filesystem operation, or retained allocation. Cost: O(input + output).
 */
static napi_value absolute_path(napi_env env, napi_callback_info info) {
    napi_value argv[1], value;
    size_t argc = 1, length = 0;
    DWORD error = ERROR_INVALID_PARAMETER;
    WCHAR *input = NULL, *output = NULL;
    if (napi_get_cb_info(env, info, &argc, argv, NULL, NULL) != 0 || argc != 1 ||
        napi_get_value_string_utf16(env, argv[0], NULL, 0, &length) != 0 ||
        length == 0 || length >= SIZE_MAX / sizeof(WCHAR)) goto done;
    input = HeapAlloc(GetProcessHeap(), 0, (length + 1) * sizeof(WCHAR));
    if (!input) { error = ERROR_NOT_ENOUGH_MEMORY; goto done; }
    if (napi_get_value_string_utf16(env, argv[0], (uint16_t *)input, length + 1, &length) != 0) goto done;
    for (size_t i = 0; i < length; ++i) {
        if (input[i] == 0) { error = ERROR_INVALID_NAME; goto done; }
    }
    DWORD capacity = GetFullPathNameW(input, 0, NULL, NULL);
    if (capacity == 0) { error = GetLastError(); goto done; }
    if ((size_t)capacity > SIZE_MAX / sizeof(WCHAR)) { error = ERROR_NOT_ENOUGH_MEMORY; goto done; }
    output = HeapAlloc(GetProcessHeap(), 0, (size_t)capacity * sizeof(WCHAR));
    if (!output) { error = ERROR_NOT_ENOUGH_MEMORY; goto done; }
    DWORD written = GetFullPathNameW(input, capacity, output, NULL);
    if (written == 0) { error = GetLastError(); goto done; }
    /* A concurrent cwd change can outgrow the queried capacity. Report the
     * OS condition instead of retrying against moving process-global state.
     */
    if (written >= capacity) { error = ERROR_INSUFFICIENT_BUFFER; goto done; }
    if (napi_create_string_utf16(env, (const uint16_t *)output, written, &value) != 0) {
        HeapFree(GetProcessHeap(), 0, output);
        HeapFree(GetProcessHeap(), 0, input);
        return NULL;
    }
    HeapFree(GetProcessHeap(), 0, output);
    HeapFree(GetProcessHeap(), 0, input);
    return value;
done:
    if (output) HeapFree(GetProcessHeap(), 0, output);
    if (input) HeapFree(GetProcessHeap(), 0, input);
    if (napi_create_double(env, -(double)error, &value) != 0) return NULL;
    return value;
}
#endif

/* A routed file is no longer accessible through its guest handle. Set its
 * shared OS cursor once before inheritance, preserving Node's logical cursor
 * without reopening the path or copying any file contents. */
static napi_value seek_file(napi_env env, napi_callback_info info) {
    napi_value argv[2], value;
    size_t argc = 2;
    int32_t fd;
    int64_t offset;
    bool lossless = false;
    int error = EINVAL;
    if (napi_get_cb_info(env, info, &argc, argv, NULL, NULL) != 0 || argc != 2 ||
        napi_get_value_int32(env, argv[0], &fd) != 0 || fd < 0 ||
        napi_get_value_bigint_int64(env, argv[1], &offset, &lossless) != 0 ||
        !lossless || offset < 0) goto done;
#ifdef _WIN32
    /* libuv's public conversion uses Node's own CRT descriptor table. */
    typedef HANDLE (__cdecl *os_handle_fn)(int);
    os_handle_fn os_handle = (os_handle_fn)GetProcAddress(GetModuleHandleW(NULL), "uv_get_osfhandle");
    if (!os_handle) { error = ERROR_PROC_NOT_FOUND; goto done; }
    HANDLE handle = os_handle(fd);
    LARGE_INTEGER position;
    position.QuadPart = offset;
    error = SetFilePointerEx(handle, position, NULL, FILE_BEGIN) ? 0 : (int)GetLastError();
#else
    error = lseek(fd, (off_t)offset, SEEK_SET) == (off_t)-1 ? errno : 0;
#endif
done:
    if (napi_create_double(env, -(double)error, &value) != 0) return NULL;
    return value;
}

EXPORT napi_value napi_register_module_v1(napi_env env, napi_value exports) {
#ifdef _WIN32
    HMODULE executable = GetModuleHandleW(NULL);
#define BIND(name, args) name = (name##_fn)GetProcAddress(executable, #name); if (!name) return NULL;
    API(BIND)
    WINDOWS_API(BIND)
#undef BIND
#endif
    napi_value function;
    if (napi_create_function(env, "seek_file", (size_t)-1, seek_file, NULL, &function) != 0 ||
        napi_set_named_property(env, exports, "seek_file", function) != 0) return NULL;
    if (napi_create_function(env, "terminal_size", (size_t)-1, query, NULL, &function) != 0 ||
        napi_set_named_property(env, exports, "terminal_size", function) != 0) return NULL;
#ifdef _WIN32
    if (napi_create_function(env, "absolute", (size_t)-1, absolute_path, NULL, &function) != 0 ||
        napi_set_named_property(env, exports, "absolute", function) != 0) return NULL;
#endif
    return exports;
}
