//! Standalone executable runtime stub (`hd-runtime-min`, installed as `hd-runtime`).

fn main() -> std::process::ExitCode {
    hd_host::standalone::runtime_main(hd_host::Network::ALL)
}
