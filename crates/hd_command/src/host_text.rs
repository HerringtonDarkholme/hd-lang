//! The JavaScript glue of a module's host traits, which the hd program in
//! `selfhost/src/host_abi` writes, for a run on Node.

use std::sync::{Mutex, PoisonError};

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

/// The JavaScript glue of the host traits that the module `wasm` names.
pub(crate) fn javascript(wasm: &[u8]) -> Result<String, String> {
    let said = hd_host_abi::schema::module_metadata(wasm)?;
    let contract = said.contract.unwrap_or_default().encode();
    let tables = hd_host_abi::c::encode(&said.c_tables);
    text(|stage| stage.javascript(&contract, &tables))
}
