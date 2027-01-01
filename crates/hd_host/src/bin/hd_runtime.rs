//! Standalone executable runtime stub (`hd-runtime-min` / `hd-runtime`).

fn main() -> std::process::ExitCode {
    hd_host::standalone::runtime_main()
}
