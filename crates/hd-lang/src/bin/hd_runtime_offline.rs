//! The runtime stub (`hd-runtime-offline`) of a program that imports no `Http`,
//! `HttpServer` or `Net`, built beside `hd-runtime`.

fn main() -> std::process::ExitCode {
    hd_host::standalone::runtime_main(hd_host::Network::NONE)
}
