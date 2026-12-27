//! `Env`: a variable outside the grant reads as unset, with a notice
//! once per name (`cli.cap.env.notice`).

use wasmtime::{Caller, Val};

use crate::host::{Host, Ret, text, usize_arg};

/// `Env.get`.
pub(super) fn get(caller: &mut Caller<'_, Host>, params: &[Val]) -> wasmtime::Result<Ret> {
    let name = text(caller, usize_arg(params, 0)?)?;
    let host = caller.data_mut();
    // One that is not set reads the same, granted or not.
    let mut value = host.env_overlay.get(&name);
    if value.is_some() && !host.grants.covers_name("Env", &name) {
        value = None;
        if host.noticed.insert(name.clone()) {
            host.err(&format!("{}\n", hd_run::env_notice(&name)));
        }
    }
    Ok(Ret::value(&value))
}

/// `Env.names`: the granted names of the process's variables.
pub(super) fn names(caller: &mut Caller<'_, Host>) -> Ret {
    let host = caller.data();
    let mut names = host.env_overlay.names();
    keep_granted(host, &mut names, |name| name);
    Ret::value(&names)
}

/// `Env.vars`: take one environment snapshot and send only granted pairs.
pub(super) fn vars(caller: &mut Caller<'_, Host>) -> Ret {
    // cost: one environment/overlay pass, then one grant check for all of it;
    // no per-name OS getenv calls or repeated traversal of inherited state.
    let host = caller.data();
    let mut vars = host.env_overlay.vars();
    keep_granted(host, &mut vars, |(name, _)| name);
    Ret::value(&vars)
}

/// Drops each of `items` whose name the grant does not cover.
fn keep_granted<T>(host: &Host, items: &mut Vec<T>, name: impl Fn(&T) -> &String) {
    let names: Vec<&str> = items.iter().map(|item| name(item).as_str()).collect();
    let mut covered = host.grants.covers_variables(&names).into_iter();
    items.retain(|_| covered.next() == Some(true));
}
