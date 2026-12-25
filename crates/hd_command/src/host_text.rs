//! The texts beside a program whose package has host traits: its JavaScript
//! glue, its Rust companion and its C header, which the hd program in
//! `selfhost/src/host_abi` writes.

use std::sync::{Mutex, PoisonError};

use hd_driver::HostArtifacts;
use hd_host_abi::c::Table;
use hd_stages::host_abi::HostAbi;

use crate::selfhost::start_host_abi;

/// The program's one instance in this process, which the first text starts.
static STAGE: Mutex<Option<HostAbi>> = Mutex::new(None);

/// What `write` gets of the program. One that fails is dropped, so it never
/// stops the next text.
///
/// cost: the first call loads the program's image; each call is linear in
/// the contract.
fn text(write: impl FnOnce(&mut HostAbi) -> Result<String, String>) -> Result<String, String> {
    let mut held = STAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut stage = match held.take() {
        Some(stage) => stage,
        None => start_host_abi()?,
    };
    let text = write(&mut stage)?;
    *held = Some(stage);
    Ok(text)
}

/// The JavaScript glue of a program's package host traits.
pub(crate) fn javascript(program: &HostArtifacts) -> Result<String, String> {
    let contract = program.contract.encode();
    let tables = hd_host_abi::c::encode(&program.c_tables);
    text(|stage| stage.javascript(&contract, &tables))
}

/// The Rust companion of a program's package host traits.
pub(crate) fn native_rust(program: &HostArtifacts) -> Result<String, String> {
    text(|stage| stage.native_rust(&program.contract.encode()))
}

/// The C header of `package`, whose C-bound traits are each a path, its
/// library and its table.
pub(crate) fn c_header(
    package: &str,
    traits: &[(String, String, Table)],
) -> Result<String, String> {
    let names: Vec<(&str, &str)> = traits
        .iter()
        .map(|(path, library, _)| (path.as_str(), library.as_str()))
        .collect();
    let tables: Vec<Table> = traits.iter().map(|(_, _, table)| table.clone()).collect();
    let tables = hd_host_abi::c::encode(&tables);
    text(|stage| stage.c_header(package, &names, &tables))
}
