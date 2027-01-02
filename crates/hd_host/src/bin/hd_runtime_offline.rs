//! The runtime stub (`hd-runtime-min-offline`, installed as `hd-runtime-offline`)
//! of most programs: one without the network, a C library or a Wasm memory
//! (`selfhost/src/unified/executables.hd`).

#[cfg(target_env = "musl")]
#[path = "static_runtime/allocator.rs"]
mod allocator;
#[cfg(all(target_env = "musl", target_arch = "x86_64"))]
#[path = "static_runtime/copy.rs"]
mod copy;
#[cfg(target_env = "musl")]
#[path = "static_runtime/stop.rs"]
mod stop;

fn main() -> std::process::ExitCode {
    #[cfg(target_env = "musl")]
    stop::prepare();
    hd_host::standalone::runtime_main(hd_host::Network::NONE)
}
