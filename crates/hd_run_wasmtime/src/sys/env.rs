//! `Env`: a variable outside the grant reads as unset, with a notice
//! once per name (`cli.cap.env.notice`).

use wasmtime::{Caller, Val};

use crate::host::{Host, Ret, int_arg, text};

/// `Env.get`.
pub(super) fn get(caller: &mut Caller<'_, Host>, params: &[Val]) -> wasmtime::Result<Ret> {
    let name = text(caller, int_arg(params, 0)?)?;
    let host = caller.data_mut();
    let value = host.env_overlay.get(&name);
    Ok(if host.grants.covers_name("Env", &name) {
        Ret::value(&value)
    } else {
        // Outside the grant, a variable reads as unset.
        if value.is_some() && host.noticed.insert(name.clone()) {
            host.err(&format!("{}\n", hd_run::env_notice(&name)));
        }
        Ret::value(&None::<String>)
    })
}

/// `Env.names`: the granted names of the process's variables.
pub(super) fn names(caller: &mut Caller<'_, Host>) -> Ret {
    let names = caller.data().env_overlay.names();
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| caller.data().grants.covers_name("Env", n))
        .collect();
    Ret::value(&names)
}
