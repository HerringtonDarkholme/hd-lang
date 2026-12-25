//! Committed and verified release libraries (`cli.host.c.asset.*`).
//! Source trees stay immutable; cache publication verifies the stream first.

use std::path::{Path, PathBuf};

use crate::node::{self, Refusal, TARGET_TRIPLE};
use hd_diag::Code;

fn missing(package: &str, library: &str, detail: &str) -> Refusal {
    Refusal::new(
        Some(Code::NativeProviderMissing),
        format!(
            "package `{package}` has no C provider `{library}` for target `{TARGET_TRIPLE}`: {detail}"
        ),
    )
}

/// A committed library can only name a file inside its package.
fn committed(root: &Path, library: &str) -> Option<PathBuf> {
    let root = hd_run::canonicalize(root).ok()?;
    let path = hd_run::canonicalize(
        root.join("native")
            .join(TARGET_TRIPLE)
            .join(node::c_file(library)),
    )
    .ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

struct Asset {
    #[cfg(feature = "wasmtime")]
    checksum: String,
    #[cfg(feature = "wasmtime")]
    file: String,
    cached: PathBuf,
}

struct Release {
    key: String,
    url: String,
    #[cfg(feature = "wasmtime")]
    file: String,
    local_file: String,
}

impl Release {
    fn of(source: Option<&str>, library: &str) -> Result<Option<Self>, Refusal> {
        let Some(source) = source else {
            return Ok(None);
        };
        let release = hd_deps::release_of(source).map_err(|why| Refusal::new(None, why))?;
        let Some(release) = release else {
            return Ok(None);
        };
        let tag = release.tag.replace('/', "%2F");
        let local_file = node::c_file(library);
        let file = format!("{TARGET_TRIPLE}-{local_file}");
        let url = format!(
            "https://{}/releases/download/{tag}/{file}",
            release.repository
        );
        Ok(Some(Self {
            key: format!("{source}/native/{file}"),
            url,
            #[cfg(feature = "wasmtime")]
            file,
            local_file,
        }))
    }

    fn asset(&self, checksum: &str) -> Asset {
        Asset {
            #[cfg(feature = "wasmtime")]
            checksum: checksum.to_owned(),
            #[cfg(feature = "wasmtime")]
            file: self.file.clone(),
            cached: crate::cache_root()
                .join("native")
                .join(checksum)
                .join(&self.local_file),
        }
    }

    fn pinned(&self, sum: &hd_deps::Sum) -> Option<Asset> {
        sum.entries
            .get(&self.key)
            .and_then(|hash| hash.strip_prefix("sha256:"))
            .map(|hash| self.asset(hash))
    }

    #[cfg(feature = "wasmtime")]
    fn checksum(
        &self,
        package: &str,
        library: &str,
        download: &mut impl FnMut(&str, &mut dyn std::io::Write) -> Result<(), String>,
    ) -> Result<String, Refusal> {
        use std::io::{BufRead as _, Seek as _};
        let Some((base, _)) = self.url.rsplit_once('/') else {
            return Err(Refusal::new(None, "release URL has no asset filename"));
        };
        let url = format!("{base}/SHA256SUMS");
        let absent =
            |why: String| missing(package, library, &format!("{url} for {}: {why}", self.url));
        let scratch = hd_deps::Cache::new(crate::cache_root())
            .scratch()
            .map_err(|why| Refusal::new(None, why))?;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(scratch.path.join("SHA256SUMS"))
            .map_err(|e| absent(e.to_string()))?;
        download(&url, &mut file).map_err(&absent)?;
        file.rewind().map_err(|e| absent(e.to_string()))?;
        // cost: one streaming pass over this release's checksum bytes, only on
        // a cold asset fetch; no source-tree or accumulated-cache traversal.
        let mut found = None;
        for line in std::io::BufReader::new(file).lines() {
            let line = line.map_err(|e| absent(e.to_string()))?;
            let Some((hash, rest)) = line.split_once(' ') else {
                continue;
            };
            let Some(name) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('*')) else {
                continue;
            };
            if name != self.file {
                continue;
            }
            if found.is_some() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(absent("invalid or repeated target checksum".to_owned()));
            }
            found = Some(hash.to_ascii_lowercase());
        }
        found.ok_or_else(|| absent("no checksum for target asset".to_owned()))
    }
}

impl Asset {
    fn cached(&self) -> Option<PathBuf> {
        let root = hd_run::canonicalize(crate::cache_root()).ok()?;
        let path = hd_run::canonicalize(&self.cached).ok()?;
        (path.starts_with(root) && path.is_file()).then_some(path)
    }

    #[cfg(feature = "wasmtime")]
    fn fetch_with(
        &self,
        download: impl FnOnce(&mut dyn std::io::Write) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        use sha2::{Digest as _, Sha256};
        use std::io::Write as _;
        if self.cached().is_some() {
            return Ok(());
        }
        let scratch = hd_deps::Cache::new(crate::cache_root())
            .scratch()
            .map_err(|why| Refusal::new(None, why))?;
        let temporary = scratch.path.join("library");
        let io_error =
            |e: std::io::Error| Refusal::new(None, format!("cannot cache {}: {e}", self.file));
        let mut writer = HashWriter {
            file: std::fs::File::create(&temporary).map_err(io_error)?,
            digest: Sha256::new(),
        };
        // cost: N response bytes are written and hashed once, in bounded chunks.
        download(&mut writer)?;
        writer.flush().map_err(io_error)?;
        writer.file.sync_all().map_err(io_error)?;
        let HashWriter { file, digest } = writer;
        drop(file);
        let actual = format!("{:x}", digest.finalize());
        if actual != self.checksum {
            return Err(Refusal::new(
                Some(Code::SumMismatch),
                format!(
                    "release asset {} has hash sha256:{actual}, expected sha256:{}",
                    self.file, self.checksum
                ),
            ));
        }
        let Some(parent) = self.cached.parent() else {
            return Err(Refusal::new(
                None,
                "a native library cache entry has no directory".to_owned(),
            ));
        };
        std::fs::create_dir_all(parent).map_err(io_error)?;
        let mut permissions = std::fs::metadata(&temporary)
            .map_err(io_error)?
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&temporary, permissions).map_err(io_error)?;
        // Verify before publication, as Go modfetch.downloadZip does. A racing
        // winner has the same content address; Windows does not replace it.
        match std::fs::rename(&temporary, &self.cached) {
            Ok(()) => Ok(()),
            Err(_) if self.cached().is_some() => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }
}

#[cfg(feature = "wasmtime")]
fn download_url(url: &str) -> String {
    #[cfg(feature = "testing")]
    if let Ok(base) = std::env::var("HD_TEST_NATIVE_RELEASE_BASE") {
        return format!(
            "{}/{}",
            base.trim_end_matches('/'),
            url.trim_start_matches("https://github.com/")
        );
    }
    url.to_owned()
}

/// Loading never accesses the network. Committed files win; cached bytes
/// require the consumer pin, never a checksum from the dependency tree.
pub(crate) fn library(
    root: &Path,
    source: Option<&str>,
    package: &str,
    name: &str,
    sum: &hd_deps::Sum,
) -> Result<PathBuf, Refusal> {
    if let Some(path) = committed(root, name) {
        return Ok(path);
    }
    if let Some(release) = Release::of(source, name)? {
        return release
            .pinned(sum)
            .and_then(|asset| asset.cached())
            .ok_or_else(|| {
                missing(
                    package,
                    name,
                    &format!("no pinned cached library for {}", release.url),
                )
            });
    }
    Err(missing(
        package,
        name,
        &format!(
            "needs native/{TARGET_TRIPLE}/{} inside the package",
            node::c_file(name)
        ),
    ))
}

/// Prepares native assets while preserving the selection's transactional
/// sums, and gives the `hd.sum` lines it added to them: those of assets that
/// were not pinned.
#[cfg(feature = "wasmtime")]
pub(crate) fn prepare_selected(
    selection: &mut hd_deps::Selection,
    members: &[PathBuf],
) -> Result<Vec<Pin>, Vec<crate::report::Diag>> {
    let mut sum = hd_deps::Sum {
        entries: std::mem::take(&mut selection.sums),
    };
    let result = prepare_graph(selection, members, &mut sum);
    selection.sums = sum.entries;
    result
}

#[cfg(feature = "wasmtime")]
fn prepare_graph(
    selection: &hd_deps::Selection,
    members: &[PathBuf],
    sum: &mut hd_deps::Sum,
) -> Result<Vec<Pin>, Vec<crate::report::Diag>> {
    use crate::{caps, disk, report};
    let fail = |message: String| vec![report::Diag::error(None, &message)];
    // cost: one pass over selected host entries; a warm pinned cache hit or
    // a graph with no release candidates does not invoke the driver query.
    let mut cold = false;
    for package in &selection.packages {
        for entry in package
            .manifest
            .host
            .iter()
            .flat_map(|d| d.providers.iter().flatten())
        {
            let Some(library) = &entry.c else { continue };
            if committed(&package.directory, library).is_some() {
                continue;
            }
            let release =
                Release::of(package.fetched.as_deref(), library).map_err(|e| vec![e.diag()])?;
            cold |= release.is_some_and(|r| r.pinned(sum).and_then(|a| a.cached()).is_none());
        }
    }
    let mut pins = Vec::new();
    if !cold {
        return Ok(pins);
    }
    let store = crate::disk_store();
    // Selection puts workspace members first, in the order supplied.
    for (index, member) in members.iter().enumerate() {
        let program =
            disk::load_selected_package(member, "src/lib.hd", selection, index).map_err(fail)?;
        let grants = caps::grants(&program.capabilities, member, &[]);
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
        let diags = report::from_output(&output, None);
        if output.diags.has_errors() {
            return Err(diags);
        }
        let mut prepared = std::collections::BTreeSet::new();
        for provider in granted {
            if !prepared.insert((provider.package, provider.library.clone())) {
                continue;
            }
            let root = program
                .package_directory(provider.package)
                .ok_or_else(|| fail("selected C provider has no package directory".to_owned()))?;
            let Some(package) = program
                .host_packages
                .get(usize::from(provider.package))
                .filter(|p| p.package == provider.package)
            else {
                return Err(fail(
                    "selected C provider has no package metadata".to_owned(),
                ));
            };
            let pin = prepare(
                root,
                package.versioned_source.as_deref(),
                &disk::package_name(root).unwrap_or_default(),
                &provider.library,
                sum,
            )
            .map_err(|e| vec![e.for_trait(&provider.trait_path).diag()])?;
            pins.extend(pin);
        }
    }
    Ok(pins)
}

/// An `hd.sum` line of a release asset: its key and the hash of its bytes.
#[cfg(feature = "wasmtime")]
type Pin = (String, String);

/// Fetching calls this only after root consent has selected the declaring trait.
/// Without Wasmtime, dependency commands never download or demand asset hashes.
/// Gives the line it added to `sum`.
#[cfg(feature = "wasmtime")]
pub(crate) fn prepare(
    root: &Path,
    source: Option<&str>,
    package: &str,
    name: &str,
    sum: &mut hd_deps::Sum,
) -> Result<Option<Pin>, Refusal> {
    prepare_with(root, source, package, name, sum, &mut |url, output| {
        hd_run_wasmtime::release_asset::download(&download_url(url), output)
    })
}

#[cfg(feature = "wasmtime")]
fn prepare_with(
    root: &Path,
    source: Option<&str>,
    package: &str,
    name: &str,
    sum: &mut hd_deps::Sum,
    download: &mut impl FnMut(&str, &mut dyn std::io::Write) -> Result<(), String>,
) -> Result<Option<Pin>, Refusal> {
    if committed(root, name).is_some() {
        return Ok(None);
    }
    if let Some(release) = Release::of(source, name)? {
        // cost: a pin selects its content address directly; only an unpinned
        // asset scans this release's checksum file. Fetch still hashes bytes once.
        let asset = match release.pinned(sum) {
            Some(asset) => asset,
            None => release.asset(&release.checksum(package, name, download)?),
        };
        asset.fetch_with(|output| {
            download(&release.url, output)
                .map_err(|why| missing(package, name, &format!("{}: {why}", release.url)))
        })?;
        if !sum.entries.contains_key(&release.key) {
            let pin = (release.key, format!("sha256:{}", asset.checksum));
            sum.entries.insert(pin.0.clone(), pin.1.clone());
            return Ok(Some(pin));
        }
    }
    Ok(None)
}

#[cfg(feature = "wasmtime")]
struct HashWriter {
    file: std::fs::File,
    digest: sha2::Sha256,
}

#[cfg(feature = "wasmtime")]
impl std::io::Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest as _;
        let written = std::io::Write::write(&mut self.file, bytes)?;
        self.digest.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::Write::flush(&mut self.file)
    }
}

#[cfg(all(test, feature = "wasmtime"))]
mod tests {
    use super::{Asset, Refusal};
    use hd_diag::Code;
    use sha2::{Digest as _, Sha256};

    fn fixture(bytes: &[u8]) -> Result<(hd_deps::cache::Scratch, Asset), String> {
        let scratch = hd_deps::Cache::new(crate::cache_root()).scratch()?;
        let checksum = format!("{:x}", Sha256::digest(bytes));
        let asset = Asset {
            cached: scratch.path.join(&checksum).join("library"),
            checksum,
            file: "probe.so".to_owned(),
        };
        Ok((scratch, asset))
    }

    #[test]
    fn a_verified_asset_is_published_and_reused_without_transport() -> Result<(), String> {
        let bytes = b"\0verified native bytes\xff";
        let (_scratch, asset) = fixture(bytes)?;
        let calls = std::cell::Cell::new(0);
        asset
            .fetch_with(|output| {
                calls.set(calls.get() + 1);
                output
                    .write_all(bytes)
                    .map_err(|e| Refusal::new(None, e.to_string()))
            })
            .map_err(|why| why.diag().message)?;
        assert_eq!(
            std::fs::read(&asset.cached).map_err(|e| e.to_string())?,
            bytes
        );
        asset
            .fetch_with(|_| {
                calls.set(calls.get() + 1);
                Err(Refusal::new(
                    None,
                    "transport must stay unused on a cache hit",
                ))
            })
            .map_err(|why| why.diag().message)?;
        assert_eq!(calls.get(), 1);
        assert!(
            std::fs::metadata(&asset.cached)
                .map_err(|e| e.to_string())?
                .permissions()
                .readonly()
        );
        Ok(())
    }

    #[test]
    fn mismatched_bytes_never_enter_the_verified_cache() -> Result<(), String> {
        let (_scratch, asset) = fixture(b"expected native bytes")?;
        let result = asset.fetch_with(|output| {
            output
                .write_all(b"different bytes")
                .map_err(|e| Refusal::new(None, e.to_string()))
        });
        let error = match result {
            Err(why) => why.diag(),
            Ok(()) => return Err("mismatched bytes were accepted".to_owned()),
        };
        assert_eq!(error.code, Some(Code::SumMismatch));
        assert!(error.message.contains(&asset.file));
        assert!(!asset.cached.exists());
        Ok(())
    }

    #[test]
    fn first_download_pins_bytes_and_changed_release_cannot_replace_them() -> Result<(), String> {
        crate::selfhost::install_packages();
        let root = hd_deps::Cache::new(crate::cache_root()).scratch()?;
        let source = Some("github.com/fixture/native-pin-protocol@1.0.0");
        let Some(release) = super::Release::of(source, "protocol").map_err(|e| e.diag().message)?
        else {
            return Err("tagged GitHub dependency has no release".to_owned());
        };
        let bytes = b"first trusted release for native pin protocol";
        let checksum = format!("{:x}", Sha256::digest(bytes));
        let path = release.asset(&checksum).cached;
        hd_deps::cache::remove_tree(&path).map_err(|e| e.to_string())?;
        let mut sum = hd_deps::Sum::default();
        let mut requests = Vec::new();
        let mut first = |url: &str, output: &mut dyn std::io::Write| {
            requests.push(url.to_owned());
            let body = if url.ends_with("/SHA256SUMS") {
                format!(
                    "{}  other-target-libprotocol.so\n{checksum} *{}\n",
                    "0".repeat(64),
                    release.file
                )
                .into_bytes()
            } else {
                bytes.to_vec()
            };
            output.write_all(&body).map_err(|e| e.to_string())
        };
        super::prepare_with(
            &root.path, source, "fixture", "protocol", &mut sum, &mut first,
        )
        .map_err(|e| e.diag().message)?;
        assert_eq!(requests.len(), 2);
        assert!(requests[0].ends_with("/SHA256SUMS"));
        assert_eq!(requests[1], release.url);
        assert_eq!(
            sum.entries.get(&release.key),
            Some(&format!("sha256:{checksum}"))
        );
        let original_sum = sum.clone();
        super::prepare_with(
            &root.path,
            source,
            "fixture",
            "protocol",
            &mut sum,
            &mut |_, _| Err("warm build accessed transport".to_owned()),
        )
        .map_err(|e| e.diag().message)?;
        hd_deps::cache::remove_tree(&path).map_err(|e| e.to_string())?;
        let mut pinned_requests = Vec::new();
        super::prepare_with(
            &root.path,
            source,
            "fixture",
            "protocol",
            &mut sum,
            &mut |url, output| {
                pinned_requests.push(url.to_owned());
                if url != release.url {
                    return Err("a pinned download must not request SHA256SUMS".to_owned());
                }
                output.write_all(bytes).map_err(|e| e.to_string())
            },
        )
        .map_err(|e| e.diag().message)?;
        assert_eq!(pinned_requests, std::slice::from_ref(&release.url));
        assert_eq!(sum, original_sum);
        hd_deps::cache::remove_tree(&path).map_err(|e| e.to_string())?;
        let changed = b"changed release";
        let changed_hash = format!("{:x}", Sha256::digest(changed));
        let mut later_requests = 0;
        let result = super::prepare_with(
            &root.path,
            source,
            "fixture",
            "protocol",
            &mut sum,
            &mut |url, output| {
                later_requests += 1;
                if url != release.url {
                    return Err("a pinned download must not request SHA256SUMS".to_owned());
                }
                output.write_all(changed).map_err(|e| e.to_string())
            },
        );
        let error = match result {
            Err(error) => error.diag(),
            Ok(_) => return Err("changed release replaced consumer pin".to_owned()),
        };
        assert_eq!(error.code, Some(Code::SumMismatch));
        assert!(error.message.contains(&release.file));
        assert!(error.message.contains(&format!("sha256:{checksum}")));
        assert!(error.message.contains(&format!("sha256:{changed_hash}")));
        assert_eq!(later_requests, 1);
        assert_eq!(sum, original_sum);
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn a_failed_transfer_never_publishes_partial_bytes() -> Result<(), String> {
        let (_scratch, asset) = fixture(b"complete native bytes")?;
        let result = asset.fetch_with(|output| {
            output
                .write_all(b"partial")
                .map_err(|e| Refusal::new(None, e.to_string()))?;
            Err(Refusal::new(
                Some(Code::NativeProviderMissing),
                "transfer failed",
            ))
        });
        assert!(result.is_err());
        assert!(!asset.cached.exists());
        Ok(())
    }
}
