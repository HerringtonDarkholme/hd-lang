//! The runtime stub (`hd-runtime-min-offline`, installed as `hd-runtime-offline`)
//! of a program that imports no `Http`, `HttpServer` or `Net`.

#[cfg(target_env = "musl")]
#[path = "static_runtime/allocator.rs"]
mod allocator;
#[cfg(all(target_env = "musl", target_arch = "x86_64"))]
#[path = "static_runtime/copy.rs"]
mod copy;

fn main() -> std::process::ExitCode {
    hd_host::standalone::runtime_main(hd_host::Network::NONE)
}
