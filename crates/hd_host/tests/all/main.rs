//! The native host's integration tests, linked once: what a program that
//! embeds the engine sees. What a program run by `hd` sees is tested through
//! `hd` (`crates/hd_command/tests/command`), on each engine. Tests that re-run
//! this binary as a child process select their test by its full name, module
//! included. `no_threads.rs` stays its own binary: it checks that no other
//! test in the process started the I/O runtime.

#[expect(dead_code, reason = "the unit tests use the rest")]
#[path = "../support/guest.rs"]
mod guest;

mod native_companion;
