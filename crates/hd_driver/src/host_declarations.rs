//! Package metadata needed to validate paired host declarations and form
//! nominal provider identities (`selfhost/src/check/hosts.hd`,
//! `selfhost/src/graph/hosts.hd`).

/// Package metadata needed to validate paired host declarations and form
/// nominal provider identities. It neither installs nor grants a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPackage {
    /// The root is 0; dependency i is i + 1, as in the driver dependency list.
    pub package: u16,
    /// A fetched package's language identity (`module.dep.identity`), or
    /// a local package's directory relative to the root package's, which
    /// no build directory changes (`module.host.package.local-identity`).
    pub identity: String,
    /// Exact `HOST_PATH@VERSION` from dependency selection, not its compatibility line.
    pub versioned_source: Option<String>,
    pub declarations: Option<hd_project::HostDeclarations>,
    /// Manifest path for diagnostics alongside the source declaration.
    pub manifest: String,
}

impl HostPackage {
    /// Whether the package's `[host]` table lists a trait.
    pub(crate) fn lists(&self) -> bool {
        !self.listed().is_empty()
    }

    /// The traits that it lists.
    pub(crate) fn listed(&self) -> &[hd_project::HostProvider] {
        let table = self.declarations.as_ref();
        (table.and_then(|table| table.providers.as_deref())).unwrap_or_default()
    }
}
