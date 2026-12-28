//! What the driver and the hosts read of a package's `hd.toml`, as the program
//! `hd` gives it (`selfhost/src/project`).

use serde::{Deserialize, Serialize};

/// The package's trait-to-provider map and its manifest location.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HostDeclarations {
    /// `None` preserves a non-table value for a located diagnostic.
    pub providers: Option<Vec<HostProvider>>,
    pub line: u32,
}

/// One `[host]` entry: a JavaScript provider file, a C library, or both
/// (`cli.host.declaration.kinds`). The file is relative to the declaring
/// package.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HostProvider {
    pub trait_path: String,
    /// The JavaScript provider file: the string value, or a table's `js`.
    pub path: Option<String>,
    /// A table's `c` library name (`cli.host.c.name`, `cli.host.c.file`).
    pub c: Option<String>,
    /// Why the value is neither a string nor a `{ c, js }` table, kept for
    /// a located diagnostic.
    pub malformed: Option<String>,
    pub line: u32,
}

impl HostProvider {
    /// Whether the entry names a C provider, which holds the trait's
    /// methods to the C value table (`module.host.package.c-types`).
    #[must_use]
    pub fn binds_c(&self) -> bool {
        self.c.is_some()
    }
}

/// What a capability grant gives one host capability trait
/// (`cli.cap.value.*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Wire", into = "Wire")]
pub enum Grant {
    /// `true`: no limit.
    All,
    /// `false`: a total deny.
    Deny,
    /// A list of scope entries.
    Scopes(Vec<String>),
}

/// A [`Grant`] as the stage writes it.
#[derive(Serialize, Deserialize)]
#[serde(rename = "Grant")]
enum Wire {
    All,
    Deny,
    Scopes { entries: Vec<String> },
}

impl From<Wire> for Grant {
    fn from(grant: Wire) -> Grant {
        match grant {
            Wire::All => Grant::All,
            Wire::Deny => Grant::Deny,
            Wire::Scopes { entries } => Grant::Scopes(entries),
        }
    }
}

impl From<Grant> for Wire {
    fn from(grant: Grant) -> Wire {
        match grant {
            Grant::All => Wire::All,
            Grant::Deny => Wire::Deny,
            Grant::Scopes(entries) => Wire::Scopes { entries },
        }
    }
}
