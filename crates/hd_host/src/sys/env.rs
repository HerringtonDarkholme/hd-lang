//! `Env`: a variable outside the grant reads as unset, with a notice
//! once per name (`cli.cap.env.notice`).

use hd_engine::{Caller, Val};

use crate::host::{Host, Ret, text};

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

/// The value of the variable `name`, which the system finds by its own rule for the
/// case of a name.
pub(crate) fn variable(name: &str) -> Option<String> {
    let value = valid_name(name).then(|| std::env::var_os(name))??;
    Some(value.to_string_lossy().into_owned())
}

/// `Env.get`.
pub(super) fn get(caller: &mut Caller<'_, Host>, params: &[Val]) -> hd_engine::Result<Ret> {
    let name = text(caller, params, 0)?;
    let host = caller.data_mut();
    let value = variable(&name);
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
    let names: Vec<String> = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|n| caller.data().grants.covers_name("Env", n))
        .collect();
    Ret::value(&names)
}

/// `Env.vars`: take one environment snapshot and send only granted pairs.
pub(super) fn vars(caller: &mut Caller<'_, Host>) -> Ret {
    // cost: one pass over the environment, then one grant check per pair;
    // no per-name OS getenv calls.
    let host = caller.data();
    let text = |text: std::ffi::OsString| text.to_string_lossy().into_owned();
    let vars: Vec<(String, String)> = std::env::vars_os()
        .map(|(name, value)| (text(name), text(value)))
        .filter(|(name, _)| valid_name(name) && host.grants.covers_name("Env", name))
        .collect();
    Ret::value(&vars)
}
