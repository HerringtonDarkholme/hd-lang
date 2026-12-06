//! Template-only metadata, kept outside the dependency tree and its h1 hash.
use hd_base::wire::{Reader, Writer};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateLink {
    pub path: String,
    /// Git stores a symlink's target as the blob bytes, not file contents.
    pub target: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemplateLinks {
    pub links: Vec<TemplateLink>,
    /// Package roots omitted from the regular-file tree.
    pub nested_packages: Vec<String>,
}

impl TemplateLinks {
    pub(crate) fn encode(&self, hash: &str) -> Vec<u8> {
        let mut out = Writer::default();
        out.str("hd-template-links-1");
        out.str(hash);
        out.len_of(&self.nested_packages);
        for path in &self.nested_packages {
            out.str(path);
        }
        out.len_of(&self.links);
        for link in &self.links {
            out.str(&link.path);
            out.blob(&link.target);
        }
        out.bytes
    }

    pub(crate) fn decode(bytes: &[u8], hash: &str) -> Option<Self> {
        let mut input = Reader::new(bytes);
        if input.str() != "hd-template-links-1" || input.str() != hash {
            return None;
        }
        let nested_packages = (0..input.count()).map(|_| input.str().to_owned()).collect();
        let links = (0..input.count())
            .map(|_| TemplateLink {
                path: input.str().to_owned(),
                target: input.blob().to_vec(),
            })
            .collect();
        (input.ok() && input.at_end()).then_some(Self {
            links,
            nested_packages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{TemplateLink, TemplateLinks};

    #[test]
    fn records_preserve_blob_bytes_and_reject_corruption_or_other_trees() {
        let links = TemplateLinks {
            links: vec![TemplateLink {
                path: "alias".into(),
                target: vec![0, 255, b'\n'],
            }],
            nested_packages: vec!["nested".into()],
        };
        let bytes = links.encode("h1:tree");
        assert_eq!(TemplateLinks::decode(&bytes, "h1:tree"), Some(links));
        assert_eq!(TemplateLinks::decode(&bytes, "h1:other"), None);
        for length in 0..bytes.len() {
            assert_eq!(TemplateLinks::decode(&bytes[..length], "h1:tree"), None);
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert_eq!(TemplateLinks::decode(&trailing, "h1:tree"), None);
    }
}
