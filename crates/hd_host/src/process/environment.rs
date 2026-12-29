//! A guest's environment overlay, shared by named children and Env access.
//! Keep effective edits indexed, rather than accumulating parent edit histories.
use hd_base::HashMap;

#[derive(Clone, Default, Debug)]
pub struct Environment {
    pub(crate) cleared: bool,
    values: HashMap<String, (String, Option<String>)>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

fn key(name: &str) -> String {
    if cfg!(windows) {
        name.to_uppercase()
    } else {
        name.to_owned()
    }
}

impl Environment {
    pub(crate) fn is_default(&self) -> bool {
        !self.cleared && self.values.is_empty()
    }

    #[must_use]
    pub fn child(&self, edits: &[(String, Option<String>)], cleared: bool) -> Self {
        // cost: clone the effective parent changes once, then one indexed visit
        // per child edit. Repeated writes never grow the retained history.
        let mut result = if cleared {
            Self {
                cleared: true,
                ..Self::default()
            }
        } else {
            self.clone()
        };
        for (name, value) in edits {
            let canonical = key(name);
            if result.cleared && value.is_none() {
                result.values.remove(&canonical);
            } else {
                result
                    .values
                    .entry(canonical)
                    .or_insert_with(|| (name.clone(), None))
                    .1
                    .clone_from(value);
            }
        }
        result
    }

    #[must_use]
    pub fn edits(&self) -> Vec<(String, Option<String>)> {
        self.values.values().cloned().collect()
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        if !valid_name(name) {
            return None;
        }
        let selected = if self.values.is_empty() {
            None
        } else if cfg!(windows) {
            self.values.get(&key(name))
        } else {
            self.values.get(name)
        };
        match selected {
            Some((_, value)) => value.clone(),
            None if self.cleared => None,
            None => std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()),
        }
    }

    /// Snapshot the effective environment without a getenv lookup per name.
    /// Rust `vars_os` already copies the inherited pairs in one pass.
    #[must_use]
    pub fn vars(&self) -> Vec<(String, String)> {
        // cost: O(inherited bytes + effective edit bytes), expected linear
        // indexed merging. Cleared environments never inspect inherited state.
        if self.values.is_empty() {
            return if self.cleared {
                Vec::new()
            } else {
                std::env::vars_os()
                    .map(|(name, value)| {
                        (
                            name.to_string_lossy().into_owned(),
                            value.to_string_lossy().into_owned(),
                        )
                    })
                    .filter(|(name, _)| valid_name(name))
                    .collect()
            };
        }
        let mut vars = HashMap::default();
        if !self.cleared {
            for (name, value) in std::env::vars_os() {
                let name = name.to_string_lossy().into_owned();
                if valid_name(&name) {
                    vars.insert(key(&name), (name, value.to_string_lossy().into_owned()));
                }
            }
        }
        for (canonical, (name, value)) in &self.values {
            if !valid_name(name) {
                continue;
            }
            if let Some(value) = value {
                vars.entry(canonical.clone())
                    .and_modify(|entry| entry.1.clone_from(value))
                    .or_insert_with(|| (name.clone(), value.clone()));
            } else {
                vars.remove(canonical);
            }
        }
        vars.into_values().collect()
    }

    #[must_use]
    pub fn names(&self) -> Vec<String> {
        if self.values.is_empty() {
            return if self.cleared {
                Vec::new()
            } else {
                std::env::vars_os()
                    .map(|(name, _)| name.to_string_lossy().into_owned())
                    .collect()
            };
        }
        // cost: one pass over inherited names and effective edits, not a scan
        // of the growing output list for every changed name.
        let mut names = HashMap::default();
        if !self.cleared {
            for (name, _) in std::env::vars_os() {
                let name = name.to_string_lossy().into_owned();
                names.insert(key(&name), name);
            }
        }
        for (canonical, (name, value)) in &self.values {
            if value.is_some() {
                names
                    .entry(canonical.clone())
                    .or_insert_with(|| name.clone());
            } else {
                names.remove(canonical);
            }
        }
        names.into_values().collect()
    }
}
