//! Which C libraries of a package an application grants: `hd` fetches only
//! those (`cli.host.c.asset.*`), and the checker knows them.

use std::path::Path;
use std::time::SystemTime;

use hd_base::wire::{Reader, Writer};
use hd_driver::GrantedCProvider;
use hd_driver::diagnostics::encode;

use super::{put_text, whole};
use crate::disk::{self, Program};
use crate::report::{self, Diag};

/// The libraries that the packages which the program has loaded grant, or the
/// reports that stop the check.
///
/// cost: one check of each package.
pub(super) fn granted(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let loaded = serde_json::from_str(r.str()).map_err(|e| e.to_string())?;
    whole(r)?;
    let mut out = Writer::default();
    let mut wanted = Writer::default();
    let mut count = 0;
    for program in disk::programs(loaded, SystemTime::now())? {
        let program = program?;
        let providers = match providers(&program) {
            Ok(providers) => providers,
            Err(reports) => {
                out.bytes = encode(&reports);
                return Ok(out.bytes);
            }
        };
        count += providers.len();
        for provider in &providers {
            put(&mut wanted, &program, provider)
                .ok_or("a selected C provider has no package")?;
        }
    }
    out.bytes = encode(&[]);
    out.u32(u32::try_from(count).unwrap_or(u32::MAX));
    out.bytes.extend(wanted.bytes);
    Ok(out.bytes)
}

fn put(out: &mut Writer, program: &Program, provider: &GrantedCProvider) -> Option<()> {
    let hosts = &program.host_packages;
    let host = hosts.iter().find(|p| p.package == provider.package)?;
    let directory = program.package_directory(provider.package)?;
    out.str(&directory.to_string_lossy());
    put_text(out, host.versioned_source.as_deref());
    out.str(program.package_name(provider.package)?);
    out.str(&provider.library);
    out.str(&provider.trait_path);
    Some(())
}

/// The C providers of `program`'s packages whose traits it grants.
fn providers(program: &Program) -> Result<Vec<GrantedCProvider>, Vec<Diag>> {
    let root = program.package_dir.as_deref().unwrap_or(Path::new("."));
    let grants = crate::caps::grants(&program.capabilities, root, &[]);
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
    let (output, granted) =
        hd_driver::granted_c_providers(&host, &program.package, &packages, &|selectors| {
            grants.consent.package_selectors(selectors).is_ok()
        });
    if output.diags.has_errors() {
        return Err(report::from_output(&output, None));
    }
    Ok(granted)
}
