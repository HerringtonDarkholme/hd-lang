//! A guest's environment overlay, shared by named children and Env access.
//! Keep effective edits indexed, rather than accumulating parent edit histories.
use hd_base::HashMap;

#[derive(Clone, Default, Debug)]
pub struct Environment {
    pub(crate) cleared: bool,
    values: HashMap<String, (String, Option<String>)>,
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
        if name.is_empty() || name.contains(['=', '\0']) {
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
