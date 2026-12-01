//! The `hd` that `cargo install hd-lang` builds: [`hd_command::main`] with the
//! `dist` feature, which this crate's manifest turns on, reading std from the
//! tree `build.rs` installed when `HD_STD` and a release layout name none.

fn main() -> std::process::ExitCode {
    if let Some(root) = option_env!("HD_INSTALLED_STD") {
        hd_command::use_installed_std(root);
    }
    hd_command::main()
}
