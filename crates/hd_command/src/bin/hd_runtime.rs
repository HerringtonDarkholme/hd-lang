//! Standalone executable runtime stub (`hd-runtime`) built alongside `hd`
//! in checkouts and CI (`--features native`).

fn main() -> std::process::ExitCode {
    hd_host::standalone::runtime_main(hd_host::Network::ALL)
}
