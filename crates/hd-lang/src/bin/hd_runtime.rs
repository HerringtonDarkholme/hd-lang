//! Standalone executable runtime stub (`hd-runtime`) installed alongside `hd`
//! by `cargo install hd-lang`.

fn main() -> std::process::ExitCode {
    hd_host::standalone::runtime_main(hd_host::Network::ALL)
}
