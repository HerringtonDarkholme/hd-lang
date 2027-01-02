//! The addresses of C's functions in a program that is linked with musl as a static
//! executable, where no dynamic linker knows a function by its name and `dlsym` finds
//! none.

/// [`address`] for these functions, which the linker takes from the C library.
macro_rules! functions {
    ($($name:ident)*) => {
        #[allow(
            clashing_extern_declarations,
            invalid_runtime_symbol_definitions,
            reason = "only the address is taken; `lib/std/rt` declares the parameters"
        )]
        mod c {
            unsafe extern "C" {
                $(pub fn $name();)*
            }
        }

        /// The address of C's function `name`, if `lib/std/rt` declares it.
        ///
        /// cost: one comparison of the name with those of its length.
        pub fn address(name: &str) -> Option<usize> {
            match name {
                $(stringify!($name) => Some(c::$name as *const () as usize),)*
                _ => None,
            }
        }
    };
}

// Those of `@extern("c")` in `lib/std/rt/*.hd` and `selfhost/src/native/*.hd` that Linux
// has. The test below says which one is missing.
functions! {
    __errno_location
    __xpg_strerror_r
    accept
    accept4
    access
    bind
    clock_gettime
    close
    closedir
    confstr
    connect
    copy_file_range
    epoll_create1
    epoll_ctl
    epoll_wait
    eventfd
    fchmod
    fchmodat
    fcntl
    fdatasync
    fdopendir
    fstat
    fstatat
    fsync
    ftruncate
    futimens
    getcwd
    getentropy
    getenv
    getpeername
    getpgrp
    getpid
    getrandom
    getrlimit
    getsockname
    getsockopt
    if_nametoindex
    kill
    linkat
    listen
    lseek
    madvise
    mkdirat
    mmap
    mremap
    munmap
    openat
    pipe
    pipe2
    poll
    posix_spawn
    posix_spawn_file_actions_addchdir_np
    posix_spawn_file_actions_adddup2
    posix_spawn_file_actions_destroy
    posix_spawn_file_actions_init
    posix_spawnattr_destroy
    posix_spawnattr_init
    posix_spawnattr_setflags
    posix_spawnattr_setpgroup
    posix_spawnattr_setsigdefault
    posix_spawnattr_setsigmask
    pread
    pthread_sigmask
    pwritev2
    raise
    read
    readdir
    readlinkat
    realpath
    recv
    recvfrom
    renameat
    send
    sendto
    setrlimit
    setsockopt
    shutdown
    sigaddset
    sigemptyset
    socket
    socketpair
    statx
    strerror_r
    symlinkat
    syscall
    tcgetpgrp
    tcsetpgrp
    tee
    unlinkat
    waitpid
    write
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::path::Path;

    use super::address;

    /// The names that the files of `folder` give to C's functions: the one in
    /// `@extern("c", "name")`, or that of the declaration on the next line.
    fn declared(folder: &str) -> Vec<String> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
        let mut names = Vec::new();
        // cost: one read of each file of the folder, in this test alone.
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "hd") {
                continue;
            }
            let text = std::fs::read_to_string(path).unwrap();
            let mut lines = text.lines();
            while let Some(line) = lines.next() {
                let Some(rest) = line.trim_start().strip_prefix("@extern(\"c\"") else {
                    continue;
                };
                let name = match rest.strip_prefix(", \"") {
                    Some(given) => given.split('"').next(),
                    None => lines
                        .next()
                        .and_then(|next| next.trim_start().strip_prefix("fn "))
                        .and_then(|next| next.split('(').next()),
                };
                names.push(
                    name.unwrap_or_else(|| panic!("a name in {line}"))
                        .to_owned(),
                );
            }
        }
        names
    }

    /// A program would stop at the first call of one that is not in the list, and only
    /// where it is a static executable, which few tests run.
    #[test]
    fn every_function_that_std_and_hd_call_on_linux_is_linked() {
        let mut found = 0;
        let names = ["../../lib/std/rt", "../../selfhost/src/native"].map(declared);
        for name in names.concat() {
            let symbol = CString::new(name.as_str()).unwrap();
            if let Some(known) = crate::os::linux::symbol(&symbol) {
                assert_eq!(address(&name), Some(known), "add `{name}` to the list");
                found += 1;
            }
        }
        // The files were read: std has the heap's functions at least.
        assert!(found >= 5, "{found}");
        assert_eq!(address("no_such_function"), None);
    }
}
