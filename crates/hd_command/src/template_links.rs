//! Resolve template links against the exported tree, before writing anything.
//! As Go filepath.walkSymlinks, resolve components before handling `..`.
//! The complete Git tree lets us memoize links with an explicit DFS instead
//! of imposing an OS-dependent link-count limit or following the filesystem.
use hd_base::HashMap;
#[cfg(any(windows, test))]
use hd_base::HashSet;
use std::path::Path;
#[cfg(any(windows, test))]
use std::path::PathBuf;

type Files = [(String, Vec<u8>)];

pub(super) struct TemplateLink {
    pub(super) path: String,
    /// Git stores a symlink's target as the blob bytes, not file contents.
    pub(super) target: Vec<u8>,
}

/// What a template's tree holds beside its files.
#[derive(Default)]
pub(super) struct TemplateLinks {
    pub(super) links: Vec<TemplateLink>,
    /// Package roots omitted from the regular-file tree.
    pub(super) nested_packages: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    File(usize),
    Link(usize),
    Package,
}

struct Node {
    parent: Option<usize>,
    name: String,
    children: HashMap<String, usize>,
    kind: Kind,
}

struct Link {
    path: String,
    target: String,
    node: usize,
}

pub(super) struct Plan {
    nodes: Vec<Node>,
    links: Vec<Link>,
    resolved: Vec<usize>,
    included: Vec<bool>,
    #[cfg(test)]
    steps: usize,
}

#[derive(Clone, Copy)]
enum State {
    New,
    Visiting,
    Done(usize),
}
struct Frame {
    link: usize,
    node: usize,
    part: usize,
}

impl Plan {
    pub(super) fn new(files: &Files, metadata: &TemplateLinks) -> Result<Self, String> {
        let mut plan = Self {
            nodes: vec![Node {
                parent: None,
                name: String::new(),
                children: HashMap::default(),
                kind: Kind::Directory,
            }],
            links: Vec::with_capacity(metadata.links.len()),
            resolved: vec![0; metadata.links.len()],
            included: Vec::new(),
            #[cfg(test)]
            steps: 0,
        };
        // cost: one trie edge per component of the listing, O(input path bytes).
        for (index, (path, _)) in files.iter().enumerate() {
            plan.insert(path, Kind::File(index))?;
        }
        for package in &metadata.nested_packages {
            plan.insert(package, Kind::Package)?;
        }
        for (index, link) in metadata.links.iter().enumerate() {
            let target = String::from_utf8(link.target.clone()).map_err(|_| {
                format!(
                    "template link `{}` is dangling: its target is not a tree path",
                    link.path
                )
            })?;
            if target.starts_with(['/', '\\']) || target.as_bytes().get(1) == Some(&b':') {
                return Err(format!(
                    "template link `{}` has an absolute target `{target}`",
                    link.path
                ));
            }
            if target.is_empty() || target.contains('\0') {
                return Err(format!(
                    "template link `{}` is dangling: its target is empty or invalid",
                    link.path
                ));
            }
            #[cfg(windows)]
            let target = target.replace('\\', "/");
            let node = plan.insert(&link.path, Kind::Link(index))?;
            plan.links.push(Link {
                path: link.path.clone(),
                target,
                node,
            });
        }
        // Mark the ordinary tree once. Nested-package marker parents alone
        // must not cause directories excluded by cli.sum.tree to be copied.
        plan.included = vec![false; plan.nodes.len()];
        plan.included[0] = true;
        for (id, node) in plan.nodes.iter().enumerate() {
            if matches!(node.kind, Kind::File(_) | Kind::Link(_)) {
                let mut at = id;
                while !plan.included[at] {
                    plan.included[at] = true;
                    at = plan.nodes[at].parent.unwrap_or(0);
                }
            }
        }
        let parts: Vec<Vec<&str>> = plan
            .links
            .iter()
            .map(|link| {
                link.target
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .collect()
            })
            .collect();
        let mut states = vec![State::New; plan.links.len()];
        let mut stack: Vec<Frame> = Vec::new();
        // cost: every link is expanded once; each target component is visited
        // once, plus one resume per dependency. O(target bytes + links), with
        // heap depth <= links and no native recursion or arbitrary step cap.
        for start in 0..plan.links.len() {
            if matches!(states[start], State::Done(_)) {
                continue;
            }
            states[start] = State::Visiting;
            stack.push(Frame {
                link: start,
                node: plan.nodes[plan.links[start].node].parent.unwrap_or(0),
                part: 0,
            });
            while let Some(frame) = stack.last_mut() {
                #[cfg(test)]
                {
                    plan.steps += 1;
                }
                let Some(&part) = parts[frame.link].get(frame.part) else {
                    if plan.links[frame.link].target.ends_with('/')
                        && plan.nodes[frame.node].kind != Kind::Directory
                    {
                        return Err(
                            plan.error(frame.link, "is dangling: target is not a directory")
                        );
                    }
                    states[frame.link] = State::Done(frame.node);
                    plan.resolved[frame.link] = frame.node;
                    stack.pop();
                    continue;
                };
                if plan.nodes[frame.node].kind != Kind::Directory {
                    return Err(plan.error(
                        frame.link,
                        "is dangling: a target component is not a directory",
                    ));
                }
                let next = match part {
                    "." => frame.node,
                    ".." => plan.nodes[frame.node]
                        .parent
                        .ok_or_else(|| plan.error(frame.link, "escapes the template tree"))?,
                    name => *plan.nodes[frame.node].children.get(name).ok_or_else(|| {
                        plan.error(frame.link, "is dangling: target does not exist")
                    })?,
                };
                match plan.nodes[next].kind {
                    Kind::Package => {
                        return Err(plan.error(
                            frame.link,
                            &format!("points into nested package `{}`", plan.path(next)),
                        ));
                    }
                    Kind::Link(link) => match states[link] {
                        State::New => {
                            states[link] = State::Visiting;
                            stack.push(Frame {
                                link,
                                node: plan.nodes[next].parent.unwrap_or(0),
                                part: 0,
                            });
                            continue;
                        }
                        State::Visiting => {
                            return Err(
                                plan.error(frame.link, "is dangling: target contains a link cycle")
                            );
                        }
                        State::Done(node) => frame.node = node,
                    },
                    Kind::Directory | Kind::File(_) => frame.node = next,
                }
                frame.part += 1;
            }
        }
        Ok(plan)
    }

    fn insert(&mut self, path: &str, kind: Kind) -> Result<usize, String> {
        // The stage refused every other unsafe path (`safe_path`,
        // `selfhost/src/deps/git.hd`).
        if !Path::new(path)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err(format!(
                "template path `{path}` is not a relative tree path"
            ));
        }
        let mut node = 0;
        for part in path.split('/') {
            let next = if let Some(&next) = self.nodes[node].children.get(part) {
                next
            } else {
                let next = self.nodes.len();
                self.nodes.push(Node {
                    parent: Some(node),
                    name: part.to_owned(),
                    children: HashMap::default(),
                    kind: Kind::Directory,
                });
                self.nodes[node].children.insert(part.to_owned(), next);
                next
            };
            node = next;
        }
        self.nodes[node].kind = kind;
        Ok(node)
    }

    fn path(&self, mut node: usize) -> String {
        let mut parts = Vec::new();
        while let Some(parent) = self.nodes[node].parent {
            parts.push(self.nodes[node].name.as_str());
            node = parent;
        }
        parts.reverse();
        parts.join("/")
    }

    fn error(&self, link: usize, why: &str) -> String {
        format!(
            "template link `{}` {why} (target `{}`)",
            self.links[link].path, self.links[link].target
        )
    }

    pub(super) fn paths(&self) -> impl Iterator<Item = &str> {
        self.links.iter().map(|link| link.path.as_str())
    }

    fn prepare(&self, root: &Path) -> Result<(), String> {
        // Parents whose only Git entries are links still have to exist.
        // Cost: input path bytes once; ordinary file parents already exist.
        for link in &self.links {
            if let Some(parent) = root.join(&link.path).parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
        }
        let mut present = self.included.clone();
        let mut required = vec![false; self.nodes.len()];
        for &target in &self.resolved {
            required[target] = self.nodes[target].kind == Kind::Directory;
        }
        // Parents precede children in the trie. Visit required directories
        // deepest first so one creation covers its required ancestors too;
        // each new parent is marked once, O(input paths + trie nodes).
        for (node, &needed) in required.iter().enumerate().rev() {
            if needed && !present[node] {
                let path = root.join(self.path(node));
                std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut at = node;
                while !present[at] {
                    present[at] = true;
                    at = self.nodes[at].parent.unwrap_or(0);
                }
            }
        }
        Ok(())
    }

    pub(super) fn write(&self, root: &Path, files: &Files) -> Result<(), String> {
        self.prepare(root)?;
        #[cfg(windows)]
        {
            self.write_or_copy(root, files, create_link)
        }
        #[cfg(not(windows))]
        {
            let _ = files;
            for (index, link) in self.links.iter().enumerate() {
                let directory = self.nodes[self.resolved[index]].kind == Kind::Directory;
                create_link(Path::new(&link.target), &root.join(&link.path), directory)
                    .map_err(|error| self.error(index, &error.to_string()))?;
            }
            Ok(())
        }
    }

    #[cfg(any(windows, test))]
    fn write_or_copy(
        &self,
        root: &Path,
        files: &Files,
        create: impl Fn(&Path, &Path, bool) -> std::io::Result<()>,
    ) -> Result<(), String> {
        // cost: two passes over links and one resolution stat per created
        // point. Create all points before checking so forward chains resolve.
        let created: Vec<_> = self
            .links
            .iter()
            .enumerate()
            .map(|(index, link)| {
                let directory = self.nodes[self.resolved[index]].kind == Kind::Directory;
                create(Path::new(&link.target), &root.join(&link.path), directory)
            })
            .collect();
        for (index, result) in created.into_iter().enumerate() {
            let destination = root.join(&self.links[index].path);
            let made = result.is_ok();
            let result = result.and_then(|()| std::fs::metadata(&destination).map(|_| ()));
            if let Err(error) = result {
                if made {
                    remove_created_link(&destination).map_err(|e| {
                        self.error(index, &format!("cannot remove the non-resolving link: {e}"))
                    })?;
                } else if destination.symlink_metadata().is_ok() {
                    return Err(self.error(
                        index,
                        &format!(
                            "cannot create the link without replacing an existing entry: {error}"
                        ),
                    ));
                }
                self.copy(index, &destination, files).map_err(|e| self.error(index, &format!("cannot copy its target after link creation or resolution failed ({error}): {e}")))?;
            }
        }
        Ok(())
    }

    #[cfg(any(windows, test))]
    fn copy(&self, index: usize, destination: &Path, files: &Files) -> std::io::Result<()> {
        enum Task {
            Enter(usize, PathBuf),
            Leave(usize),
        }
        let mut active = HashSet::default();
        let mut work = vec![Task::Enter(self.resolved[index], destination.to_owned())];
        // cost: visit the copied output once. Repeated aliases cost their
        // output bytes; an ancestor directory cycle has no finite copy.
        while let Some(task) = work.pop() {
            match task {
                Task::Leave(node) => {
                    active.remove(&node);
                }
                Task::Enter(node, path) => match self.nodes[node].kind {
                    Kind::File(file) => std::fs::write(path, &files[file].1)?,
                    Kind::Link(link) => work.push(Task::Enter(self.resolved[link], path)),
                    Kind::Directory => {
                        if !active.insert(node) {
                            return Err(std::io::Error::other(
                                "directory link cycle has no finite file copy",
                            ));
                        }
                        std::fs::create_dir_all(&path)?;
                        work.push(Task::Leave(node));
                        for (name, &child) in &self.nodes[node].children {
                            if self.included[child] {
                                work.push(Task::Enter(child, path.join(name)));
                            }
                        }
                    }
                    Kind::Package => {
                        return Err(std::io::Error::other("cannot copy a nested package"));
                    }
                },
            }
        }
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn remove_created_link(path: &Path) -> std::io::Result<()> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !metadata.file_type().is_symlink() {
        return Err(std::io::Error::other(
            "the created link was replaced by another entry",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt as _;
        if metadata.file_type().is_symlink_dir() {
            return std::fs::remove_dir(path);
        }
    }
    std::fs::remove_file(path)
}

#[cfg(unix)]
fn create_link(target: &Path, destination: &Path, _directory: bool) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, destination)
}
#[cfg(windows)]
fn create_link(target: &Path, destination: &Path, directory: bool) -> std::io::Result<()> {
    // Rust forwards target UTF-16 to CreateSymbolicLinkW unchanged. Build
    // native components so relative reparse targets contain backslashes.
    // cost: one pass over the target's components, O(target bytes).
    let target: PathBuf = target.components().collect();
    if directory {
        std::os::windows::fs::symlink_dir(&target, destination)
    } else {
        std::os::windows::fs::symlink_file(&target, destination)
    }
}
#[cfg(not(any(unix, windows)))]
fn create_link(_target: &Path, _destination: &Path, _directory: bool) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "cannot create symbolic links on this filesystem",
    ))
}

#[cfg(test)]
mod tests {
    use super::Plan;
    use super::{TemplateLink, TemplateLinks};

    fn links(values: &[(&str, &str)]) -> TemplateLinks {
        TemplateLinks {
            links: values
                .iter()
                .map(|(path, target)| TemplateLink {
                    path: (*path).into(),
                    target: target.as_bytes().to_vec(),
                })
                .collect(),
            nested_packages: Vec::new(),
        }
    }

    #[test]
    fn targets_resolve_components_before_parent_segments_and_name_refusals() -> Result<(), String> {
        let files = vec![
            ("real/sub/file".into(), b"hello".to_vec()),
            ("real/other".into(), b"other".to_vec()),
        ];
        let metadata = links(&[("alias", "real/sub"), ("file", "alias/../other")]);
        let plan = Plan::new(&files, &metadata)?;
        assert_eq!(plan.path(plan.resolved[1]), "real/other");
        for (target, reason) in [
            ("/outside", "absolute"),
            ("../outside", "escapes"),
            ("missing", "dangling"),
            ("real/other/../sub", "not a directory"),
        ] {
            let error = Plan::new(&files, &links(&[("bad", target)]))
                .err()
                .ok_or("accepted invalid link")?;
            assert!(error.contains("`bad`"), "{error}");
            assert!(error.contains(reason), "{error}");
        }
        let mut nested = links(&[("bad", "outer/nested/file")]);
        nested.nested_packages.push("outer/nested".into());
        let error = Plan::new(&files, &nested)
            .err()
            .ok_or("accepted nested package link")?;
        assert!(error.contains("`bad`") && error.contains("nested package `outer/nested`"));
        Ok(())
    }

    #[test]
    fn memoized_resolution_is_linear_at_width_1000_and_depth_20_without_a_cap() -> Result<(), String>
    {
        let files = vec![("target".into(), b"hello".to_vec())];
        let mut metadata = TemplateLinks::default();
        for chain in 0..1000 {
            for depth in 0..20 {
                let target = if depth == 19 {
                    "target".to_owned()
                } else {
                    format!("link{chain}-{}", depth + 1)
                };
                metadata.links.push(TemplateLink {
                    path: format!("link{chain}-{depth}"),
                    target: target.into_bytes(),
                });
            }
        }
        let plan = Plan::new(&files, &metadata)?;
        assert_eq!(plan.links.len(), 20_000);
        assert!(plan.steps <= 3 * metadata.links.len());
        let mut deep = links(&[]);
        for n in 0..1000 {
            deep.links.push(TemplateLink {
                path: format!("link{n}"),
                target: if n == 999 {
                    b"target".to_vec()
                } else {
                    format!("link{}", n + 1).into_bytes()
                },
            });
        }
        let plan = Plan::new(&files, &deep)?;
        assert!(plan.steps <= 3 * deep.links.len());
        let cycle = links(&[("first", "second"), ("second", "first")]);
        assert!(
            Plan::new(&files, &cycle)
                .err()
                .is_some_and(|error| error.contains("cycle"))
        );
        Ok(())
    }

    #[test]
    fn directory_and_file_copy_fallbacks_preserve_contents_and_nested_aliases() -> Result<(), String>
    {
        let root = hd_testkit::Scratch::unmade(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "template-link-copy",
        );
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let files = vec![("real/sub/file".into(), b"hello".to_vec())];
        let mut metadata = links(&[
            ("real/alias", "sub"),
            ("directory", "real"),
            ("file", "real/sub/file"),
        ]);
        metadata
            .nested_packages
            .push("real/excluded/package".into());
        let plan = Plan::new(&files, &metadata)?;
        plan.copy(1, &root.join("directory"), &files)
            .map_err(|e| e.to_string())?;
        plan.copy(2, &root.join("file"), &files)
            .map_err(|e| e.to_string())?;
        assert_eq!(
            std::fs::read(root.join("directory/alias/file")).map_err(|e| e.to_string())?,
            b"hello"
        );
        assert_eq!(
            std::fs::read(root.join("directory/sub/file")).map_err(|e| e.to_string())?,
            b"hello"
        );
        assert_eq!(
            std::fs::read(root.join("file")).map_err(|e| e.to_string())?,
            b"hello"
        );
        assert!(!root.join("directory/excluded").exists());
        let cycle = Plan::new(&files, &links(&[("real/self", "."), ("directory", "real")]))?;
        assert!(cycle.copy(1, &root.join("cycle"), &files).is_err());
        Ok(())
    }
}

#[cfg(test)]
mod resolution_tests {
    use super::{Plan, create_link};
    use super::{TemplateLink, TemplateLinks};
    use std::path::Path;

    #[test]
    fn a_created_but_non_resolving_directory_or_file_link_is_replaced_by_its_contents()
    -> Result<(), String> {
        let root = hd_testkit::Scratch::unmade(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "template-nonresolving",
        );
        std::fs::create_dir_all(root.join("real/sub")).map_err(|e| e.to_string())?;
        std::fs::write(root.join("real/sub/file"), b"skill").map_err(|e| e.to_string())?;
        let files = vec![("real/sub/file".into(), b"skill".to_vec())];
        let metadata = TemplateLinks {
            links: vec![
                TemplateLink {
                    path: "directory".into(),
                    target: b"real/sub".to_vec(),
                },
                TemplateLink {
                    path: "file".into(),
                    target: b"real/sub/file".to_vec(),
                },
            ],
            nested_packages: vec![],
        };
        let plan = Plan::new(&files, &metadata)?;
        plan.prepare(&root)?;
        plan.write_or_copy(&root, &files, |_target, destination, directory| {
            create_link(Path::new("missing-target"), destination, directory)
        })?;
        assert_eq!(
            std::fs::read(root.join("directory/file")).map_err(|e| e.to_string())?,
            b"skill"
        );
        assert_eq!(
            std::fs::read(root.join("file")).map_err(|e| e.to_string())?,
            b"skill"
        );
        for name in ["directory", "file"] {
            assert!(
                !std::fs::symlink_metadata(root.join(name))
                    .map_err(|e| e.to_string())?
                    .file_type()
                    .is_symlink()
            );
        }
        Ok(())
    }

    #[test]
    fn all_points_are_created_before_forward_link_chains_are_checked() -> Result<(), String> {
        let root = hd_testkit::Scratch::unmade(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "template-forward-links",
        );
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        std::fs::write(root.join("real"), b"skill").map_err(|e| e.to_string())?;
        let files = vec![("real".into(), b"skill".to_vec())];
        let metadata = TemplateLinks {
            links: vec![
                TemplateLink {
                    path: "a".into(),
                    target: b"z".to_vec(),
                },
                TemplateLink {
                    path: "z".into(),
                    target: b"real".to_vec(),
                },
            ],
            nested_packages: vec![],
        };
        let plan = Plan::new(&files, &metadata)?;
        plan.prepare(&root)?;
        let made = std::cell::Cell::new(0);
        plan.write_or_copy(&root, &files, |target, destination, directory| {
            let result = create_link(target, destination, directory);
            if result.is_ok() {
                made.set(made.get() + 1);
            }
            result
        })?;
        assert_eq!(
            std::fs::read(root.join("a")).map_err(|e| e.to_string())?,
            b"skill"
        );
        if made.get() == 2 {
            assert!(
                std::fs::symlink_metadata(root.join("a"))
                    .map_err(|e| e.to_string())?
                    .file_type()
                    .is_symlink()
            );
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_relative_reparse_targets_are_native_and_resolve() -> Result<(), String> {
        use std::io::Write as _;
        let root = hd_testkit::Scratch::unmade(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "template-native-target",
        );
        std::fs::create_dir_all(root.join(".agents/skills/X")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join(".claude/skills")).map_err(|e| e.to_string())?;
        std::fs::write(root.join(".agents/skills/X/SKILL.md"), b"skill")
            .map_err(|e| e.to_string())?;
        let target = Path::new("../../.agents/skills/X");
        let raw = root.join(".claude/skills/raw");
        match std::os::windows::fs::symlink_dir(target, &raw) {
            Ok(()) => {}
            Err(error)
                if error
                    .raw_os_error()
                    .and_then(|code| u32::try_from(code).ok())
                    == Some(windows_sys::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error.to_string()),
        }
        let raw_target = std::fs::read_link(&raw).map_err(|e| e.to_string())?;
        let raw_resolves = std::fs::metadata(&raw).is_ok();
        super::remove_created_link(&raw).map_err(|e| e.to_string())?;
        let native = root.join(".claude/skills/X");
        create_link(target, &native, true).map_err(|e| e.to_string())?;
        let native_target = std::fs::read_link(&native).map_err(|e| e.to_string())?;
        let native_resolves = std::fs::metadata(&native).is_ok();
        let evidence = format!(
            "Windows relative reparse probe: raw_target={raw_target:?}, raw_resolves={raw_resolves}; native_target={native_target:?}, native_resolves={native_resolves}\n"
        );
        std::io::stderr()
            .write_all(evidence.as_bytes())
            .map_err(|e| e.to_string())?;
        assert!(!native_target.to_string_lossy().contains('/'));
        assert!(native_resolves);
        assert_eq!(
            std::fs::read(native.join("SKILL.md")).map_err(|e| e.to_string())?,
            b"skill"
        );
        Ok(())
    }
}
