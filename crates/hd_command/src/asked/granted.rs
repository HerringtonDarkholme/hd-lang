//! What the packages of a program say of their host traits, by which `hd` knows
//! the C libraries that an application grants, and fetches only those
//! (`cli.host.c.asset.*`).

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;

use super::whole;
use crate::disk::{self, Program};
use crate::report::{self, Diag};

/// What the packages of each program that is loaded say
/// (`selfhost/src/graph/owners.hd`), or the reports that stop the check.
///
/// cost: one check of each package's interfaces.
pub(super) fn granted(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let loaded = serde_json::from_str(r.str()).map_err(|e| e.to_string())?;
    whole(r)?;
    let mut owners = Vec::new();
    for program in disk::programs(loaded, None)? {
        match said(&program?) {
            Ok(said) => owners.push(said),
            Err(reports) => return Ok(encode(&reports)),
        }
    }
    let mut out = Writer::default();
    out.bytes = encode(&[]);
    out.len_of(&owners);
    owners.iter().for_each(|said| out.blob(said));
    Ok(out.bytes)
}

fn said(program: &Program) -> Result<Vec<u8>, Vec<Diag>> {
    let store = crate::disk_store();
    let host = hd_driver::Host {
        executor: crate::executor(),
        ..hd_driver::Host::serial(program.std, &program.sources, &store)
    };
    let packages = hd_driver::Packages {
        c_tables: false,
        entry_capabilities: false,
        ..program.packages()
    };
    let (output, owners) = hd_driver::package_hosts(&host, &program.package, &packages);
    if output.diags.has_errors() {
        return Err(report::from_output(&output, None));
    }
    Ok(owners)
}
