//! Fetching with the system's `git` (`cli.dep.git`): git's own
//! configuration applies, so its credential helpers, SSH keys and
//! `url.<base>.insteadOf` rewrites reach a private repository, and `hd`
//! stores no credentials (`module.repo.credentials`,
//! `module.repo.no-stored-credentials`). git never asks a question
//! (`cli.dep.no-prompt`), and no message shows a credential
//! (`cli.dep.no-secret`).
//!
//! Every repository `hd` fetches into is a bare scratch repository of its
//! own, named with `--git-dir`, so neither the working directory's
//! repository nor a `GIT_DIR` that a hook set is read or written. A
//! version's files are read from git's objects, not checked out, so no
//! attribute, filter or line-ending setting changes their bytes.

use hd_base::SliceSort as _;
use std::io::{ErrorKind, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::links::{TemplateLink, TemplateLinks};
use crate::query::Refs;

/// How long listing a repository's tags (`git ls-remote`) may take.
const LIST_LIMIT: Duration = Duration::from_mins(1);
/// How long one `git fetch` may take: a pseudo-version's fetch brings the
/// whole history.
const FETCH_LIMIT: Duration = Duration::from_mins(10);
/// How long a git command that reads only the local scratch repository may
/// take.
const LOCAL_LIMIT: Duration = Duration::from_mins(2);
/// How long to wait for a finished (or killed) git's output after it ends:
/// a process it left behind may still hold the pipes.
const DRAIN_GRACE: Duration = Duration::from_secs(2);
/// The variable that sets the limit of the two network commands, in whole
/// seconds, for a slow link (or a test).
const TIMEOUT_VARIABLE: &str = "HD_GIT_TIMEOUT";

/// `default`, or the whole seconds of `HD_GIT_TIMEOUT` when it holds a
/// positive number.
fn network_limit(default: Duration) -> Duration {
    std::env::var(TIMEOUT_VARIABLE)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .map_or(default, Duration::from_secs)
}

/// A pipe of a child, read on its own thread into a buffer the caller can
/// take at any time.
struct Pipe {
    buffer: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

impl Pipe {
    fn drain(mut source: impl Read + Send + 'static) -> Pipe {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&buffer);
        let (sender, done) = mpsc::channel();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match source.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => shared
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = sender.send(());
        });
        Pipe { buffer, done }
    }

    /// What the pipe held when it closed, or by `deadline`.
    fn finish(self, deadline: Instant) -> Vec<u8> {
        let _ = self
            .done
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *self.buffer.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Runs `command` (a git command, named `name` in messages) to its end
/// within `limit`, feeding it `input`. A command that runs longer is killed
/// and reaped, and is an error that says it timed out, so no step of a
/// fetch can hang.
fn run_bounded(
    mut command: Command,
    name: &str,
    limit: Duration,
    input: Option<Vec<u8>>,
) -> Result<Output, GitError> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    // cost: one child start with O(argv/environment bytes) setup.
    let mut child =
        hd_base::process::synchronized(|| command.spawn()).map_err(|e| spawn_error(&e))?;
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        // Ends, closing the pipe, when the input is written or git is gone.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(GitError("git has no output pipes".to_owned()));
    };
    let (stdout, stderr) = (Pipe::drain(stdout), Pipe::drain(stderr));
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => break None,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError(format!("waiting for git failed: {e}")));
            }
        }
    };
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let grace = Instant::now() + DRAIN_GRACE;
    let (stdout, stderr) = (stdout.finish(grace), stderr.finish(grace));
    match status {
        Some(status) => Ok(Output {
            status,
            stdout,
            stderr,
        }),
        None => Err(GitError(format!(
            "`git {name}` timed out after {}",
            seconds(limit)
        ))),
    }
}

/// A limit as `1 second` or `60 seconds`.
fn seconds(limit: Duration) -> String {
    let n = limit.as_secs().max(1);
    format!("{n} second{}", if n == 1 { "" } else { "s" })
}

/// Why git could not do what `hd` asked: git's last words, masked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitError(pub String);

/// Replaces the user name and password of each URL in `text` with `***`
/// (`cli.dep.no-secret`), as `https://***@github.com/acme/private`.
#[must_use]
pub fn mask_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let scheme_start = rest[..at]
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
            .map_or(0, |i| i + 1);
        let scheme_ok = rest[scheme_start..at]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
        let after = &rest[at + 3..];
        let end = after
            .find(|c: char| c == '/' || c == '@' || c.is_whitespace())
            .unwrap_or(after.len());
        out.push_str(&rest[..at + 3]);
        if scheme_ok && end > 0 && after[end..].starts_with('@') {
            out.push_str("***");
            rest = &after[end..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The variables that would point git at another repository than the one
/// `hd` names, as a hook's `GIT_DIR` does; git runs without them.
const REPOSITORY_VARIABLES: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// How a pseudo-version's commit relates to its base tag
/// (`cli.dep.pseudo.base.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagRelation {
    /// The repository has no such tag.
    Missing,
    /// The tag names the commit itself.
    Same,
    /// The tag's commit is an ancestor of the commit.
    Descends,
    Unrelated,
}

/// The system's `git`, with prompts turned off.
#[derive(Default)]
pub struct Git {
    /// Whether to run ssh in batch mode: when the user set no ssh command.
    batch_ssh: OnceLock<bool>,
}

impl Git {
    #[must_use]
    pub fn new() -> Git {
        Git::default()
    }

    /// A git command: prompts off (`GIT_TERMINAL_PROMPT=0`, no credential
    /// manager dialog), and ssh in batch mode with a connect timeout unless
    /// the user set an ssh command, so a passphrase, an unknown host or an
    /// unreachable one fails instead of asking or hanging.
    fn command(&self) -> Command {
        let mut c = git_command();
        c.env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .stdin(Stdio::null());
        if *self.batch_ssh.get_or_init(no_ssh_command) {
            c.env("GIT_SSH_COMMAND", SSH_COMMAND);
        }
        c
    }

    /// Runs a git command that reads only the local scratch repository.
    fn run(&self, name: &str, args: &[&str]) -> Result<Output, GitError> {
        self.run_limited(name, LOCAL_LIMIT, args, None)
    }

    /// Runs git, killed after `limit` (`name` is its subcommand, for the
    /// message).
    fn run_limited(
        &self,
        name: &str,
        limit: Duration,
        args: &[&str],
        input: Option<Vec<u8>>,
    ) -> Result<Output, GitError> {
        let mut command = self.command();
        command.args(args);
        run_bounded(command, name, limit, input)
    }

    /// Runs git and fails with its complaint unless it succeeds.
    fn must(&self, name: &str, limit: Duration, args: &[&str]) -> Result<String, GitError> {
        let out = self.run_limited(name, limit, args, None)?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(complaint(&out))
        }
    }

    /// Tags HEAD for a package in this worktree (`cli.release.tag`).
    /// No remote, signing process, or build is involved.
    pub fn tag_package(
        &self,
        package: &Path,
        version: &hd_project::Version,
    ) -> Result<String, GitError> {
        let mut command = git_command();
        command
            .stdin(Stdio::null())
            .current_dir(package)
            .args(["rev-parse", "--show-prefix"]);
        // cost: two bounded local git processes per explicit release command.
        let out = run_bounded(command, "rev-parse", LOCAL_LIMIT, None)?;
        if !out.status.success() {
            return Err(complaint(&out));
        }
        let prefix = String::from_utf8(out.stdout)
            .map_err(|e| GitError(format!("the package directory is not UTF-8: {e}")))?;
        let tag =
            crate::version::tag_for_directory(prefix.trim_end().trim_end_matches('/'), version);
        let mut command = git_command();
        command.stdin(Stdio::null()).current_dir(package).args([
            "tag",
            "--no-sign",
            "--",
            &tag,
            "HEAD",
        ]);
        let out = run_bounded(command, "tag", LOCAL_LIMIT, None)?;
        if !out.status.success() {
            return Err(complaint(&out));
        }
        Ok(tag)
    }

    /// The version of HEAD for a package in this worktree, as a dependent
    /// would pin it (`cli.doc.top-bar.version`): the greatest of its version
    /// tags on HEAD, else the pseudo-version of HEAD after its closest
    /// earlier tag (`module.version.pseudo`). `None` outside a git work tree
    /// or before its first commit.
    /// cost: four bounded local git processes, and one pass over the tags.
    pub fn package_version(&self, package: &Path) -> Result<Option<hd_project::Version>, GitError> {
        let mut command = git_command();
        command.stdin(Stdio::null()).current_dir(package).args([
            "rev-parse",
            "--absolute-git-dir",
            "--show-prefix",
            "HEAD",
        ]);
        let out = run_bounded(command, "rev-parse", LOCAL_LIMIT, None)?;
        if !out.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines();
        let (Some(dir), Some(prefix), Some(head)) = (lines.next(), lines.next(), lines.next())
        else {
            return Ok(None);
        };
        let repo = Path::new(dir);
        let directory = prefix.trim_end_matches('/');
        let versions = |tags: Vec<String>| {
            tags.iter()
                .filter_map(|t| crate::version::directory_tag_version(directory, t))
                .max()
        };
        let on_head = self.must(
            "for-each-ref",
            LOCAL_LIMIT,
            &[
                &git_dir(repo),
                "for-each-ref",
                &format!("--points-at={head}"),
                "--format=%(refname)",
                "refs/tags/",
            ],
        )?;
        let tagged = on_head
            .lines()
            .filter_map(|l| l.strip_prefix("refs/tags/"))
            .map(str::to_owned)
            .collect();
        if let Some(version) = versions(tagged) {
            return Ok(Some(version));
        }
        let base = versions(self.merged_tags(repo, head)?);
        let time = self.commit_time(repo, head)?;
        Ok(crate::query::pseudo_version(base.as_ref(), &time, head))
    }

    /// Makes a new bare repository at `repo` to fetch into.
    pub fn init(&self, repo: &Path) -> Result<(), GitError> {
        self.must(
            "init",
            LOCAL_LIMIT,
            &["init", "--bare", "--quiet", &path_arg(repo)],
        )
        .map(drop)
    }

    /// The refs of the repository at `url`: its default branch's head, and
    /// each branch and tag with its commit, an annotated tag peeled
    /// (`cli.dep.query.network`). A repository git cannot reach or read is
    /// an error.
    pub fn list_refs(&self, repo: &Path, url: &str) -> Result<Refs, GitError> {
        let out = self.must(
            "ls-remote",
            network_limit(LIST_LIMIT),
            &[
                &git_dir(repo),
                "ls-remote",
                "--",
                url,
                "HEAD",
                "refs/heads/*",
                "refs/tags/*",
            ],
        )?;
        Ok(parse_refs(&out))
    }

    /// Fetches the commit of `tag` from `url` into `repo`, shallowly, as
    /// `FETCH_HEAD`.
    pub fn fetch_tag(&self, repo: &Path, url: &str, tag: &str) -> Result<(), GitError> {
        self.must(
            "fetch",
            network_limit(FETCH_LIMIT),
            &[
                &git_dir(repo),
                "fetch",
                "--quiet",
                "--depth",
                "1",
                "--no-tags",
                "--",
                url,
                &format!("refs/tags/{tag}"),
            ],
        )
        .map(drop)
    }

    /// Fetches every branch and tag of `url` into `repo`, to find the
    /// commit of a pseudo-version (`cli.dep.pseudo`).
    pub fn fetch_all(&self, repo: &Path, url: &str) -> Result<(), GitError> {
        self.must(
            "fetch",
            network_limit(FETCH_LIMIT),
            &[
                &git_dir(repo),
                "fetch",
                "--quiet",
                "--no-tags",
                "--",
                url,
                "+refs/heads/*:refs/remotes/origin/*",
                "+refs/tags/*:refs/tags/*",
            ],
        )
        .map(drop)
    }

    /// The full hash of the commit of `repo` whose hash starts with
    /// `prefix`, or `None` when it has none.
    pub fn commit(&self, repo: &Path, prefix: &str) -> Result<Option<String>, GitError> {
        let out = self.run(
            "rev-parse",
            &[
                &git_dir(repo),
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{prefix}^{{commit}}"),
            ],
        )?;
        let hash = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok((out.status.success() && hash.starts_with(prefix)).then_some(hash))
    }

    /// A commit's committer time in UTC, as `yyyymmddhhmmss`
    /// (`module.version.pseudo.commit`).
    pub fn commit_time(&self, repo: &Path, commit: &str) -> Result<String, GitError> {
        let out = self.must(
            "log",
            LOCAL_LIMIT,
            &[&git_dir(repo), "log", "-1", "--format=%ct", commit, "--"],
        )?;
        let seconds: i64 = out
            .trim()
            .parse()
            .map_err(|_| GitError(format!("git printed `{}` as a commit time", out.trim())))?;
        Ok(utc_stamp(seconds))
    }

    /// How `commit` relates to the tag `tag` of `repo`.
    pub fn tag_relation(
        &self,
        repo: &Path,
        tag: &str,
        commit: &str,
    ) -> Result<TagRelation, GitError> {
        let found = self.run(
            "rev-parse",
            &[
                &git_dir(repo),
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/tags/{tag}^{{commit}}"),
            ],
        )?;
        if !found.status.success() {
            return Ok(TagRelation::Missing);
        }
        let tagged = String::from_utf8_lossy(&found.stdout).trim().to_owned();
        if tagged == commit {
            return Ok(TagRelation::Same);
        }
        let ancestor = self.run(
            "merge-base",
            &[
                &git_dir(repo),
                "merge-base",
                "--is-ancestor",
                &tagged,
                commit,
            ],
        )?;
        match ancestor.status.code() {
            Some(0) => Ok(TagRelation::Descends),
            Some(1) => Ok(TagRelation::Unrelated),
            _ => Err(complaint(&ancestor)),
        }
    }

    /// The tags of `repo` whose commit is `commit` or an ancestor of it,
    /// for the base of a pseudo-version (`module.version.pseudo`).
    /// `commit` is a full hash that `commit` found.
    pub fn merged_tags(&self, repo: &Path, commit: &str) -> Result<Vec<String>, GitError> {
        let out = self.must(
            "for-each-ref",
            LOCAL_LIMIT,
            &[
                &git_dir(repo),
                "for-each-ref",
                &format!("--merged={commit}"),
                "--format=%(refname)",
                "refs/tags/",
            ],
        )?;
        Ok(out
            .lines()
            .filter_map(|l| l.strip_prefix("refs/tags/"))
            .map(str::to_owned)
            .collect())
    }

    /// Each directory below `subdirectory` in the commit `rev` that holds an
    /// `hd.toml`, relative to `subdirectory` and ending in `/`, sorted
    /// (`cli.dep.target.no-manifest`). Empty when the commit has no such
    /// directory.
    pub fn manifest_dirs(
        &self,
        repo: &Path,
        rev: &str,
        subdirectory: &str,
    ) -> Result<Vec<String>, GitError> {
        let tree = if subdirectory.is_empty() {
            format!("{rev}^{{tree}}")
        } else {
            format!("{rev}:{subdirectory}")
        };
        let listing = self.run(
            "ls-tree",
            &[&git_dir(repo), "ls-tree", "-r", "-z", "--name-only", &tree],
        )?;
        if !listing.status.success() {
            return Ok(Vec::new());
        }
        let mut dirs: Vec<String> = listing
            .stdout
            .split(|&b| b == 0)
            .filter_map(|r| {
                let path = String::from_utf8_lossy(r);
                path.strip_suffix("/hd.toml").map(|d| format!("{d}/"))
            })
            .collect();
        dirs.sort_stable();
        Ok(dirs)
    }

    /// Writes the package directory `subdirectory` of the commit `rev` of
    /// `repo` into the new directory `into` (`cli.dep.tag`), its regular
    /// files only (`cli.sum.tree`), with symbolic links returned as separate metadata: no submodule, and no
    /// file of a subdirectory that holds its own `hd.toml`. Returns false
    /// when the commit has no such directory.
    pub fn export_tree(
        &self,
        repo: &Path,
        rev: &str,
        subdirectory: &str,
        into: &Path,
    ) -> Result<(bool, TemplateLinks), GitError> {
        let tree = if subdirectory.is_empty() {
            format!("{rev}^{{tree}}")
        } else {
            format!("{rev}:{subdirectory}")
        };
        let kind = self.run("cat-file", &[&git_dir(repo), "cat-file", "-t", &tree])?;
        if !kind.status.success() || String::from_utf8_lossy(&kind.stdout).trim() != "tree" {
            return Ok((false, TemplateLinks::default()));
        }
        let listing = self.run("ls-tree", &[&git_dir(repo), "ls-tree", "-r", "-z", &tree])?;
        if !listing.status.success() {
            return Err(complaint(&listing));
        }
        let mut entries: Vec<(String, String, bool)> = Vec::new();
        for record in listing.stdout.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let record = String::from_utf8_lossy(record);
            let Some((meta, path)) = record.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            let (Some(mode), Some(object)) = (meta.next(), meta.nth(1)) else {
                continue;
            };
            if mode != "100644" && mode != "100755" && mode != "120000" {
                continue;
            }
            if !safe_path(path) {
                return Err(GitError(format!(
                    "the tree holds the path `{path}`, which no package file can have"
                )));
            }
            entries.push((path.to_owned(), object.to_owned(), mode == "120000"));
        }
        // cost: sort the listed paths once; coalesce excluded package ranges,
        // then filter in one pass, O(listing bytes * log(entries)) work.
        entries.sort_stable_by(|a, b| a.0.cmp(&b.0));
        let mut packages: Vec<String> = entries
            .iter()
            .filter(|(_, _, link)| !link)
            .filter_map(|(path, _, _)| path.strip_suffix("/hd.toml").map(str::to_owned))
            .collect();
        packages.sort_stable();
        let mut roots: Vec<String> = Vec::new();
        for package in packages {
            if !roots.last().is_some_and(|root| {
                package
                    .strip_prefix(root)
                    .is_some_and(|rest| rest.starts_with('/'))
            }) {
                roots.push(package);
            }
        }
        let prefixes: Vec<String> = roots.iter().map(|root| format!("{root}/")).collect();
        let mut at = 0;
        entries.retain(|(path, _, _)| {
            while at + 1 < prefixes.len() && path >= &prefixes[at + 1] {
                at += 1;
            }
            !prefixes
                .get(at)
                .is_some_and(|prefix| path.starts_with(prefix))
        });
        std::fs::create_dir_all(into).map_err(|e| io_error(into, &e))?;
        let contents = self.blobs(repo, &entries)?;
        let mut links = TemplateLinks {
            links: Vec::new(),
            nested_packages: roots,
        };
        // Git's entry.c likewise interprets S_IFLNK's blob as the target.
        // Keep it as metadata here: dependency trees never hold real links.
        for ((path, _, link), content) in entries.into_iter().zip(contents) {
            if link {
                links.links.push(TemplateLink {
                    path,
                    target: content,
                });
            } else {
                let target = into.join(path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| io_error(parent, &e))?;
                }
                std::fs::write(&target, content).map_err(|e| io_error(&target, &e))?;
            }
        }
        Ok((true, links))
    }

    /// The contents of the blobs of `files`, in order, from one
    /// `git cat-file --batch`.
    fn blobs(
        &self,
        repo: &Path,
        files: &[(String, String, bool)],
    ) -> Result<Vec<Vec<u8>>, GitError> {
        let mut input = String::new();
        for (_, object, _) in files {
            input.push_str(object);
            input.push('\n');
        }
        let out = self.run_limited(
            "cat-file",
            LOCAL_LIMIT,
            &[&git_dir(repo), "cat-file", "--batch"],
            Some(input.into_bytes()),
        )?;
        if !out.status.success() {
            return Err(complaint(&out));
        }
        let mut rest = out.stdout.as_slice();
        let mut blobs = Vec::with_capacity(files.len());
        for (path, object, _) in files {
            let end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
            let header = String::from_utf8_lossy(&rest[..end]).into_owned();
            let cannot = || GitError(format!("git cannot read `{path}`: {}", header.trim()));
            let size = header
                .strip_prefix(object.as_str())
                .and_then(|r| r.strip_prefix(" blob "))
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(cannot)?;
            let body = rest.get(end + 1..end + 1 + size).ok_or_else(cannot)?;
            blobs.push(body.to_vec());
            rest = rest.get(end + 2 + size..).unwrap_or_default();
        }
        Ok(blobs)
    }
}

/// The ssh command `hd` sets when the user set none: it never asks, gives
/// up on a host that does not answer, and drops a connection whose peer
/// stops answering (about 45 seconds). A server that stays alive and says
/// nothing is bounded by the wall-clock limit of each git command instead.
const SSH_COMMAND: &str = "ssh -o BatchMode=yes -o ConnectTimeout=10 \
     -o ServerAliveInterval=15 -o ServerAliveCountMax=3";

/// A `git` child, run without the repository variables and in the C
/// locale, so its messages read the same on every machine.
fn git_command() -> Command {
    let mut c = Command::new("git");
    for v in REPOSITORY_VARIABLES {
        c.env_remove(v);
    }
    c.env("LC_ALL", "C");
    c
}

/// Whether the user set an ssh command, which then stays as it is: the
/// variables `GIT_SSH_COMMAND` or `GIT_SSH`, or git's `core.sshCommand`.
fn no_ssh_command() -> bool {
    if ["GIT_SSH_COMMAND", "GIT_SSH"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()))
    {
        return false;
    }
    let mut command = git_command();
    command
        .args(["config", "--global", "--get", "core.sshCommand"])
        .stdin(Stdio::null());
    let configured = run_bounded(command, "config", LOCAL_LIMIT, None)
        .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty());
    !configured
}

/// The refs that `git ls-remote` printed: `HEAD`, branches, and tags, each
/// annotated tag's `^{}` line giving its commit.
fn parse_refs(listing: &str) -> Refs {
    let mut refs = Refs::default();
    for line in listing.lines() {
        let Some((object, name)) = line.split_once('\t') else {
            continue;
        };
        if object.starts_with("ref:") {
            continue;
        }
        if name == "HEAD" {
            refs.head = Some(object.to_owned());
        } else if let Some(branch) = name.strip_prefix("refs/heads/") {
            refs.heads.insert(branch.to_owned(), object.to_owned());
        } else if let Some(tag) = name.strip_prefix("refs/tags/") {
            if let Some(peeled) = tag.strip_suffix("^{}") {
                refs.tags.insert(peeled.to_owned(), object.to_owned());
            } else {
                refs.tags
                    .entry(tag.to_owned())
                    .or_insert_with(|| object.to_owned());
            }
        }
    }
    refs
}

/// `--git-dir=REPO`.
fn git_dir(repo: &Path) -> String {
    format!("--git-dir={}", repo.display())
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn spawn_error(e: &std::io::Error) -> GitError {
    if e.kind() == std::io::ErrorKind::NotFound {
        GitError("the `git` command is not installed or not on PATH".to_owned())
    } else {
        GitError(format!("git did not start: {e}"))
    }
}

fn io_error(path: &Path, e: &std::io::Error) -> GitError {
    GitError(format!("{}: {e}", PathBuf::from(path).display()))
}

/// The lines git adds to every failed connection, which say nothing about
/// the cause.
const GENERIC_COMPLAINTS: &[&str] = &[
    "Could not read from remote repository",
    "Please make sure you have the correct access rights",
    "and the repository exists",
];

/// git's complaint, masked, for a message (never the decision to fall
/// back, which needs only that git failed).
fn complaint(out: &Output) -> GitError {
    let stderr = String::from_utf8_lossy(&out.stderr);
    GitError(mask_credentials(
        &cause(&stderr).unwrap_or_else(|| format!("git exited with {}", out.status)),
    ))
}

/// The text of a line git prints as `fatal: TEXT` or `error: TEXT`.
fn message(line: &str) -> Option<&str> {
    line.strip_prefix("fatal: ")
        .or_else(|| line.strip_prefix("error: "))
}

/// The line of git's `stderr` that names the cause, as ssh's `Permission
/// denied (publickey)` or `fatal: repository ... not found`, not the
/// generic lines or the `hint:` advice around it: the last of git's own
/// `fatal:` or `error:` lines if there are any, else the last line, and
/// the generic ones only when nothing else is left.
fn cause(stderr: &str) -> Option<String> {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("hint:"))
        .collect();
    let informative: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| {
            let text = message(l).unwrap_or(l);
            !GENERIC_COMPLAINTS.iter().any(|g| text.starts_with(g))
        })
        .collect();
    let pool = if informative.is_empty() {
        &lines
    } else {
        &informative
    };
    pool.iter()
        .rev()
        .find_map(|l| message(l))
        .or_else(|| pool.last().copied())
        .map(|l| l.trim_end_matches('.').to_owned())
}

/// Whether a path of a tree is one a package file can have: relative
/// segments, none empty, `.`, `..` or `.git`.
#[must_use]
pub fn safe_path(path: &str) -> bool {
    path.split('/').all(|s| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && !s.eq_ignore_ascii_case(".git")
            && !s.contains('\\')
    })
}

/// Seconds since the Unix epoch as `yyyymmddhhmmss` in UTC.
fn utc_stamp(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::{cause, mask_credentials, parse_refs, safe_path, utc_stamp};

    /// `run_bounded` is tested on Unix only: the cases drive `sh`.
    #[cfg(unix)]
    mod bounded {
        use super::super::run_bounded;
        use std::process::Command;
        use std::time::{Duration, Instant};

        fn shell(script: &str) -> Command {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        }

        #[test]
        fn a_command_that_outlives_its_limit_is_killed() {
            let start = Instant::now();
            let err = run_bounded(shell("sleep 30"), "fetch", Duration::from_secs(1), None)
                .expect_err("times out");
            assert_eq!(err.0, "`git fetch` timed out after 1 second");
            assert!(start.elapsed() < Duration::from_secs(10));
        }

        #[test]
        fn a_left_behind_process_does_not_hold_the_output() {
            let start = Instant::now();
            let out = run_bounded(
                shell("sleep 30 >&2 & echo done"),
                "fetch",
                Duration::from_secs(20),
                None,
            )
            .expect("exits");
            assert_eq!(out.stdout, b"done\n");
            assert!(start.elapsed() < Duration::from_secs(10));
        }

        #[test]
        fn input_reaches_the_command() {
            let out = run_bounded(
                shell("cat"),
                "cat-file",
                Duration::from_secs(20),
                Some(b"abc\n".to_vec()),
            )
            .expect("exits");
            assert_eq!(out.stdout, b"abc\n");
        }
    }

    #[test]
    fn the_cause_is_not_the_generic_trailer() {
        let denied = "git@github.com: Permission denied (publickey).\n\
            fatal: Could not read from remote repository.\n\n\
            Please make sure you have the correct access rights\n\
            and the repository exists.\n";
        assert_eq!(
            cause(denied).as_deref(),
            Some("git@github.com: Permission denied (publickey)")
        );
        let prompt =
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled\n";
        assert_eq!(
            cause(prompt).as_deref(),
            Some("could not read Username for 'https://github.com': terminal prompts disabled")
        );
        let missing = "remote: Repository not found.\n\
            fatal: repository 'https://github.com/acme/x/' not found\n\
            hint: check the URL\n";
        assert_eq!(
            cause(missing).as_deref(),
            Some("repository 'https://github.com/acme/x/' not found")
        );
        let timeout = "ssh: connect to host example.com port 22: Connection timed out\n\
            fatal: Could not read from remote repository.\n";
        assert_eq!(
            cause(timeout).as_deref(),
            Some("ssh: connect to host example.com port 22: Connection timed out")
        );
        // Nothing else is left: the generic line stays.
        assert_eq!(
            cause("fatal: Could not read from remote repository.\n").as_deref(),
            Some("Could not read from remote repository")
        );
        assert_eq!(cause(""), None);
    }

    #[test]
    fn credentials_are_masked() {
        assert_eq!(
            mask_credentials("fatal: could not read https://bot:t0ken@github.com/acme/private"),
            "fatal: could not read https://***@github.com/acme/private"
        );
        assert_eq!(
            mask_credentials("'https://user@host.example/x' and ssh://git@h/y"),
            "'https://***@host.example/x' and ssh://***@h/y"
        );
        assert_eq!(
            mask_credentials("https://github.com/acme/a@1.0.0"),
            "https://github.com/acme/a@1.0.0"
        );
        assert_eq!(mask_credentials("no url here"), "no url here");
        assert_eq!(mask_credentials("://x@y"), "://x@y");
    }

    #[test]
    fn tree_paths_stay_inside() {
        assert!(safe_path("src/lib.hd"));
        assert!(safe_path(".github/ci.yml"));
        for bad in [
            "../x",
            "a/../b",
            "/abs",
            "a//b",
            ".git/config",
            "a/.GIT/x",
            "a\\b",
        ] {
            assert!(!safe_path(bad), "{bad}");
        }
    }

    #[test]
    fn refs_peel_annotated_tags() {
        let listing = "ref: refs/heads/main\tHEAD\n\
            aaa\tHEAD\n\
            aaa\trefs/heads/main\n\
            bbb\trefs/heads/feature/x\n\
            ccc\trefs/tags/v1.0.0\n\
            ddd\trefs/tags/v1.1.0\n\
            eee\trefs/tags/v1.1.0^{}\n\
            fff\trefs/remotes/origin/HEAD\n";
        let refs = parse_refs(listing);
        assert_eq!(refs.head.as_deref(), Some("aaa"));
        assert_eq!(refs.heads.len(), 2);
        assert_eq!(refs.heads.get("feature/x").map(String::as_str), Some("bbb"));
        assert_eq!(refs.tags.get("v1.0.0").map(String::as_str), Some("ccc"));
        assert_eq!(refs.tags.get("v1.1.0").map(String::as_str), Some("eee"));
    }

    #[test]
    fn utc_stamps() {
        assert_eq!(utc_stamp(0), "19700101000000");
        assert_eq!(utc_stamp(1_757_665_500), "20250912082500");
        assert_eq!(utc_stamp(951_782_400), "20000229000000");
    }
}

#[cfg(all(test, target_os = "macos"))]
mod pipe_race_tests;
