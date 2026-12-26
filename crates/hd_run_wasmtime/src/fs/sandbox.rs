//! The path sandbox (`cli.cap.scope.path`, `cli.cap.scope.path.resolved`).
//!
//! `Grants::covers_path` decides whether a path is granted, on the path
//! resolved at that moment. The operation must then touch that same file,
//! even when the tree changes between the check and the open. So a trait
//! with scope entries opens each granted directory once, from the file
//! system root without following any symbolic link, and keeps the handle
//! for the run. Every operation then resolves under that handle with
//! `cap-std`, which never leaves it: not by `..`, not by an absolute path,
//! and not by a symbolic link, wherever the link points. A path that would
//! leave is refused as `NotGranted`.
//!
//! The path an operation acts on is the resolved path the grant check
//! compared, relative to the entry that covers it. An operation that does
//! not follow a final link (`stat`, `remove`, `rename`) acts on the path
//! with only its parent resolved, which must also lie in a grant. An
//! operation on an entry itself goes through the entry's parent directory,
//! by the entry's name, and never follows a link there, since a link at
//! the entry's name leads to a path the entry does not name.

use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::Dir;
use hd_run::{Grants, Limit};

use crate::abi::EntryKind;

/// What `cap-std` reports for a path that would leave its directory, and
/// what this module reports for a symbolic link the sandbox will not follow.
const ESCAPE: &str = "a path led outside of the filesystem";

/// The handles of a program's granted directories, each opened at its
/// first use and kept for the run.
#[derive(Default)]
pub struct Sandbox {
    open: Mutex<Vec<(PathBuf, Arc<Dir>)>>,
}

/// Where a file operation acts.
pub enum Place {
    /// By name, with `std::fs`: the trait has no limit.
    Ambient(PathBuf),
    /// Under a granted directory's handle.
    Under {
        dir: Arc<Dir>,
        rel: PathBuf,
        /// `rel` is a granted entry's own name, and `dir` its parent: a
        /// symbolic link there is never followed.
        entry: bool,
        /// The resolved path, so that removing it can forget a handle.
        target: PathBuf,
    },
    /// A granted directory that could not be opened; every operation
    /// fails with this error.
    Unreachable(io::Error),
}

/// What an operation learns of a file.
pub(crate) struct Stat {
    pub(crate) dir: bool,
    pub(crate) kind: EntryKind,
    pub(crate) len: u64,
    pub(crate) modified: Option<(i64, u32)>,
    pub(crate) accessed: Option<(i64, u32)>,
    pub(crate) created: Option<(i64, u32)>,
    pub(crate) readonly: bool,
    pub(crate) changed: Option<(i64, u32)>,
    pub(crate) file_id: Option<(u64, u64)>,
    /// The permission bits (`std-fs.entry.mode`).
    pub(crate) mode: u32,
    /// A FIFO, a device or a socket: opening it can wait on another
    /// process. Never set on Windows, where a named pipe goes by its name
    /// (`Place::is_special`).
    pub(crate) special: bool,
}

// Cost: constant work from the same metadata result; no path query or open.
fn entry_kind(regular: bool, directory: bool, link: bool, unix_mode: u32) -> EntryKind {
    if link {
        return EntryKind::Symlink;
    }
    if directory {
        return EntryKind::Directory;
    }
    if regular {
        return EntryKind::File;
    }
    #[cfg(unix)]
    {
        use rustix::fs::FileType;
        match FileType::from_raw_mode(unix_mode as rustix::fs::RawMode) {
            FileType::Fifo => EntryKind::Fifo,
            FileType::Socket => EntryKind::Socket,
            FileType::BlockDevice => EntryKind::BlockDevice,
            FileType::CharacterDevice => EntryKind::CharDevice,
            _ => EntryKind::Other,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = unix_mode;
        EntryKind::Other
    }
}

/// The permission bits of a Unix mode, or on Windows the bits Go and Node
/// synthesize from the read-only attribute: `0o444` or `0o666`, plus
/// `0o111` on a directory (`std-fs.entry.mode.windows`).
fn mode_bits(unix: u32, readonly: bool, dir: bool) -> u32 {
    if cfg!(windows) {
        (if readonly { 0o444 } else { 0o666 }) | if dir { 0o111 } else { 0 }
    } else {
        unix & 0o7777
    }
}

impl From<std::fs::Metadata> for Stat {
    fn from(st: std::fs::Metadata) -> Self {
        let link = st.file_type().is_symlink();
        #[cfg(unix)]
        let unix = std::os::unix::fs::MetadataExt::mode(&st);
        #[cfg(not(unix))]
        let unix = 0;
        Stat {
            dir: st.is_dir(),
            kind: entry_kind(st.is_file(), st.is_dir(), link, unix),
            len: st.len(),
            modified: modified_time(st.modified()),
            accessed: modified_time(st.accessed()),
            created: modified_time(st.created()),
            readonly: st.permissions().readonly(),
            #[cfg(unix)]
            changed: changed_time(
                std::os::unix::fs::MetadataExt::ctime(&st),
                std::os::unix::fs::MetadataExt::ctime_nsec(&st),
            ),
            #[cfg(not(unix))]
            changed: None,
            #[cfg(unix)]
            file_id: Some((
                std::os::unix::fs::MetadataExt::dev(&st),
                std::os::unix::fs::MetadataExt::ino(&st),
            )),
            #[cfg(not(unix))]
            file_id: None,
            mode: mode_bits(unix, st.permissions().readonly(), st.is_dir()),
            special: cfg!(unix) && !st.is_file() && !st.is_dir() && !link,
        }
    }
}

impl From<cap_std::fs::Metadata> for Stat {
    fn from(st: cap_std::fs::Metadata) -> Self {
        let link = st.file_type().is_symlink();
        #[cfg(unix)]
        let unix = cap_std::fs::MetadataExt::mode(&st);
        #[cfg(not(unix))]
        let unix = 0;
        Stat {
            dir: st.is_dir(),
            kind: entry_kind(st.is_file(), st.is_dir(), link, unix),
            len: st.len(),
            modified: modified_time(st.modified().map(cap_std::time::SystemTime::into_std)),
            accessed: modified_time(st.accessed().map(cap_std::time::SystemTime::into_std)),
            created: modified_time(st.created().map(cap_std::time::SystemTime::into_std)),
            readonly: st.permissions().readonly(),
            #[cfg(unix)]
            changed: changed_time(
                cap_std::fs::MetadataExt::ctime(&st),
                cap_std::fs::MetadataExt::ctime_nsec(&st),
            ),
            #[cfg(not(unix))]
            changed: None,
            #[cfg(unix)]
            file_id: Some((
                cap_std::fs::MetadataExt::dev(&st),
                cap_std::fs::MetadataExt::ino(&st),
            )),
            #[cfg(windows)]
            file_id: {
                use cap_primitives::fs::_WindowsByHandle;
                _WindowsByHandle::volume_serial_number(&st)
                    .zip(_WindowsByHandle::file_index(&st))
                    .map(|(volume, index)| (u64::from(volume), index))
            },
            #[cfg(not(any(unix, windows)))]
            file_id: None,
            mode: mode_bits(unix, st.permissions().readonly(), st.is_dir()),
            special: cfg!(unix) && !st.is_file() && !st.is_dir() && !link,
        }
    }
}

#[cfg(windows)]
fn ambient_metadata(path: &Path, follow: bool) -> io::Result<Stat> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let flags = FILE_FLAG_BACKUP_SEMANTICS
        | if follow {
            0
        } else {
            FILE_FLAG_OPEN_REPARSE_POINT
        };
    // Cost: one attributes-only handle, metadata and identity queries, then
    // close. No content read; directories and links are handled as entries.
    // cap-primitives uses this same by-handle path for scoped metadata.
    let identity = (|| {
        let file = std::fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(flags)
            .open(path)?;
        cap_std::fs::File::from_std(file).metadata().map(Stat::from)
    })();
    match identity {
        Ok(metadata) => Ok(metadata),
        // Some filesystems can report basic metadata without by-handle
        // identity. Preserve their stat result, with file_id absent.
        Err(_identity_error) => {
            let metadata = if follow {
                std::fs::metadata(path)
            } else {
                std::fs::symlink_metadata(path)
            };
            metadata.map(Stat::from)
        }
    }
}

// Unknown or unrepresentable metadata is absent rather than a filesystem
// error. Keep the established signed millisecond resolution; Clock uses
// the full-precision helper directly.
#[must_use]
pub fn modified_time(time: io::Result<SystemTime>) -> Option<(i64, u32)> {
    let nanos = match time.ok()?.duration_since(std::time::UNIX_EPOCH) {
        Ok(delta) => i128::try_from(delta.as_nanos()).ok()?,
        Err(error) => -i128::try_from(error.duration().as_nanos()).ok()?,
    };
    crate::time::split_nanoseconds(nanos / 1_000_000 * 1_000_000)
}

/// Unix metadata-change time from the same stat result. Cost: O(1), no syscall.
#[must_use]
pub fn changed_time(seconds: i64, nanos: i64) -> Option<(i64, u32)> {
    let total = i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
    crate::time::split_nanoseconds(total / 1_000_000 * 1_000_000)
}

/// Whether `error` reports a path that would leave the sandbox.
pub(crate) fn is_escape(error: &io::Error) -> bool {
    error.kind() == ErrorKind::PermissionDenied
        && error.raw_os_error().is_none()
        && error.to_string() == ESCAPE
}

fn escape() -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, ESCAPE)
}

/// The same error once more, for a place that fails every operation.
fn again(error: &io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(code) => io::Error::from_raw_os_error(code),
        None => io::Error::new(error.kind(), error.to_string()),
    }
}

impl Sandbox {
    /// Where an operation under `key` acts on `path`, the guest's path
    /// against the case's directory, or `None` when no entry covers it.
    /// `follow` says whether the operation follows a final symbolic link;
    /// `create` makes a missing granted directory and its parents, as
    /// `create_dir_all` does. A trait with no limit acts by name; a total
    /// deny never gets here, since the grant check refused it.
    pub fn place(
        &self,
        grants: &Grants,
        key: &str,
        path: &Path,
        follow: bool,
        create: bool,
    ) -> Option<Place> {
        // `..` after a missing name is NotFound on every OS: Windows path
        // APIs resolve `..` as text, so the check comes before any access.
        if !create && let Some(error) = before_dot_dot(path) {
            return Some(Place::Unreachable(error));
        }
        let Some(Limit::Entries(entries)) = grants.limit(key) else {
            return Some(Place::Ambient(path.to_owned()));
        };
        if path.as_os_str().is_empty() {
            // Fails as not found, as `std::fs` and Node do, touching nothing.
            return Some(Place::Ambient(PathBuf::new()));
        }
        // The path as the OS resolves it (`cli.cap.scope.path.access`): a
        // `..` after a symbolic link goes up from where the link leads,
        // except on Windows, which resolves every `..` by its text first.
        let path = if cfg!(windows) {
            hd_run::lexical_path(path)
        } else {
            path.to_owned()
        };
        let target = match (follow, path.parent(), path.file_name()) {
            (false, Some(parent), Some(name)) => hd_run::resolve_path(parent).join(name),
            _ => hd_run::resolve_path(&path),
        };
        let entry = entries
            .iter()
            .map(Path::new)
            .filter(|e| target.starts_with(e))
            .max_by_key(|e| e.components().count())?;
        let rel = target.strip_prefix(entry).ok()?.to_owned();
        let place = |dir: io::Result<Arc<Dir>>, rel: PathBuf, entry: bool| match dir {
            Ok(dir) => Place::Under {
                dir,
                rel,
                entry,
                target: target.clone(),
            },
            Err(error) => Place::Unreachable(error),
        };
        Some(
            match (
                rel.as_os_str().is_empty(),
                entry.parent(),
                entry.file_name(),
            ) {
                (true, Some(parent), Some(name)) => {
                    place(walk(parent, create).map(Arc::new), name.into(), true)
                }
                (true, ..) => place(self.granted(entry, create), ".".into(), false),
                (false, ..) => place(self.granted(entry, create), rel, false),
            },
        )
    }

    /// The handle of the granted directory `entry`, opened at its first
    /// use.
    fn granted(&self, entry: &Path, create: bool) -> io::Result<Arc<Dir>> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, dir)) = open.iter().find(|(path, _)| path == entry) {
            return Ok(Arc::clone(dir));
        }
        let dir = Arc::new(walk(entry, create)?);
        open.push((entry.to_owned(), Arc::clone(&dir)));
        Ok(dir)
    }

    /// Drops the handles of granted directories that a `remove` or a
    /// `rename` of `place` takes away, so that a directory made again at
    /// that path is opened afresh. A handle that is still needed is just
    /// opened again.
    pub(crate) fn forget(&self, place: &Place) {
        if let Place::Under { target, .. } = place {
            self.open
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(path, _)| !path.starts_with(target));
        }
    }
}

/// The error for `path` when a name before one of its `..` is not an
/// existing directory, as in `data/missing/../a.txt`: `NotFound`, or
/// `NotADirectory` for a file. Unix fails such a path itself, but Windows
/// resolves `..` as text and would skip the missing name, so every engine
/// and OS checks it here (#277, `cli.engine.same-behavior`).
fn before_dot_dot(path: &Path) -> Option<io::Error> {
    let mut prefix = PathBuf::new();
    for c in path.components() {
        if c == Component::ParentDir && !prefix.as_os_str().is_empty() {
            match std::fs::metadata(&prefix) {
                Err(error) => return Some(error),
                Ok(st) if !st.is_dir() => return Some(ErrorKind::NotADirectory.into()),
                Ok(_) => {}
            }
        }
        prefix.push(c);
    }
    None
}

/// Opens the directory at the resolved path `path` from the file system
/// root, one name at a time, following no symbolic link: a resolved path
/// has none, so a link found here was put there after the grant resolved.
/// With `create`, each missing directory on the way is made.
fn walk(path: &Path, create: bool) -> io::Result<Dir> {
    let mut root = PathBuf::new();
    let mut names = Vec::new();
    for c in path.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => root.push(c),
            Component::Normal(name) => names.push(name),
            Component::CurDir => {}
            Component::ParentDir => return Err(escape()),
        }
    }
    if root.as_os_str().is_empty() {
        root.push(".");
    }
    let mut dir = Dir::open_ambient_dir(&root, ambient_authority())?;
    for name in names {
        dir = match dir.open_dir_nofollow(name) {
            Ok(next) => next,
            Err(error) if create && error.kind() == ErrorKind::NotFound => {
                match dir.create_dir(name) {
                    Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
                    _ => {}
                }
                dir.open_dir_nofollow(name)
                    .map_err(|error| linked(&dir, name, error))?
            }
            Err(error) => return Err(linked(&dir, name, error)),
        };
    }
    Ok(dir)
}

/// `error`, or a refusal when `name` in `dir` is a symbolic link.
fn linked(dir: &Dir, name: &OsStr, error: io::Error) -> io::Error {
    if dir
        .symlink_metadata(name)
        .is_ok_and(|st| st.file_type().is_symlink())
    {
        escape()
    } else {
        error
    }
}

impl Place {
    /// Intersect two scopes for the same resolved pathname. Each scope is an
    /// ancestor of that target, so the narrower one enforces both grants.
    /// Cost: two linear component counts, only for a read/write open.
    pub(crate) fn intersect(self, other: Self) -> Self {
        if matches!(self, Self::Unreachable(_)) {
            return self;
        }
        if matches!(other, Self::Unreachable(_)) {
            return other;
        }
        if matches!(self, Self::Ambient(_)) {
            return other;
        }
        if matches!(other, Self::Ambient(_)) {
            return self;
        }
        if let (Self::Under { target: left, .. }, Self::Under { target: right, .. }) =
            (&self, &other)
            && left != right
        {
            return Self::Unreachable(escape());
        }
        let depth = |place: &Self| match place {
            Self::Under { entry: true, .. } => usize::MAX,
            Self::Under { target, rel, .. } => target.components().count().saturating_sub(
                rel.components()
                    .filter(|part| *part != std::path::Component::CurDir)
                    .count(),
            ),
            _ => 0,
        };
        if depth(&self) >= depth(&other) {
            self
        } else {
            other
        }
    }

    /// The file opened for reading, or for writing (created, and truncated
    /// unless `append`).
    pub(crate) fn open(&self, write: bool, append: bool) -> io::Result<std::fs::File> {
        self.open_options(write, append, true)
    }

    /// Open a copy destination without truncating a possible source alias.
    pub(crate) fn open_copy_target(&self) -> io::Result<std::fs::File> {
        self.open_options(true, false, false)
    }

    fn open_options(&self, write: bool, append: bool, truncate: bool) -> io::Result<std::fs::File> {
        self.open_configured(&crate::abi::OpenOptions {
            read_access: !write,
            write_access: write,
            append_access: append,
            truncate_file: write && truncate && !append,
            create_file: write,
            create_new_file: false,
        })
    }

    pub(crate) fn open_configured(
        &self,
        flags: &crate::abi::OpenOptions,
    ) -> io::Result<std::fs::File> {
        match self {
            Place::Ambient(path) => {
                let mut options = std::fs::OpenOptions::new();
                options
                    .read(flags.read_access)
                    .write(flags.write_access)
                    .append(flags.append_access)
                    .truncate(flags.truncate_file)
                    .create(flags.create_file)
                    .create_new(flags.create_new_file);
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
                    // libuv opens directories too; a read then returns
                    // EISDIR, rather than failing the open with Windows'
                    // ERROR_ACCESS_DENIED.
                    options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
                }
                options.open(path)
            }
            Place::Under {
                dir, rel, entry, ..
            } => {
                let mut options = cap_std::fs::OpenOptions::new();
                options
                    .read(flags.read_access)
                    .write(flags.write_access)
                    .append(flags.append_access)
                    .truncate(flags.truncate_file)
                    .create(flags.create_file)
                    .create_new(flags.create_new_file);
                #[cfg(windows)]
                {
                    use cap_std::fs::OpenOptionsExt;
                    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
                    options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
                }
                if *entry || flags.create_new_file {
                    options.follow(FollowSymlinks::No);
                }
                dir.open_with(rel, &options)
                    .map(cap_std::fs::File::into_std)
                    .map_err(|error| self.link_refused(error))
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// What is at the place, following a final symbolic link, but never
    /// the one at a granted entry's own name.
    pub(crate) fn metadata(&self) -> io::Result<Stat> {
        match self {
            #[cfg(not(windows))]
            Place::Ambient(path) => std::fs::metadata(path).map(Stat::from),
            #[cfg(windows)]
            Place::Ambient(path) => ambient_metadata(path, true),
            Place::Under {
                dir,
                rel,
                entry: true,
                ..
            } => dir.symlink_metadata(rel).map(Stat::from),
            Place::Under { dir, rel, .. } => dir.metadata(rel).map(Stat::from),
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// What is at the place, not following a final symbolic link.
    pub(crate) fn symlink_metadata(&self) -> io::Result<Stat> {
        match self {
            #[cfg(not(windows))]
            Place::Ambient(path) => std::fs::symlink_metadata(path).map(Stat::from),
            #[cfg(windows)]
            Place::Ambient(path) => ambient_metadata(path, false),
            Place::Under { dir, rel, .. } => dir.symlink_metadata(rel).map(Stat::from),
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// The directory's entry names, and the place of the directory, under
    /// which `child` names each entry.
    pub(crate) fn read_dir(&self) -> io::Result<(Place, Names)> {
        match self {
            Place::Ambient(path) => Ok((
                // cost: the running program's own listing, one per its call.
                Place::Ambient(path.clone()),
                Box::new(std::fs::read_dir(path)?.map(|item| item.map(|e| e.file_name()))),
            )),
            Place::Under {
                dir,
                rel,
                entry,
                target,
            } => {
                let opened = if *entry {
                    dir.open_dir_nofollow(rel)
                } else {
                    dir.open_dir(rel)
                }
                .map_err(|error| self.link_refused(error))?;
                let names = opened.entries()?.map(|item| item.map(|e| e.file_name()));
                Ok((
                    Place::Under {
                        dir: Arc::new(opened),
                        rel: PathBuf::new(),
                        entry: false,
                        target: target.clone(),
                    },
                    Box::new(names),
                ))
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// The entry `name` of this directory.
    pub(crate) fn child(&self, name: &OsStr) -> Place {
        match self {
            Place::Ambient(path) => Place::Ambient(path.join(name)),
            Place::Under {
                dir, rel, target, ..
            } => Place::Under {
                dir: Arc::clone(dir),
                rel: rel.join(name),
                entry: false,
                target: target.join(name),
            },
            Place::Unreachable(error) => Place::Unreachable(again(error)),
        }
    }

    /// The path this place acts on, as the grant check resolved it; `None`
    /// for an unreachable grant.
    pub(crate) fn resolved(&self) -> Option<&Path> {
        match self {
            Place::Ambient(path) => Some(path),
            Place::Under { target, .. } => Some(target),
            Place::Unreachable(_) => None,
        }
    }

    /// Syncs the directory that holds this place's entry, so that adding,
    /// removing or renaming the entry survives power loss; gives that
    /// directory's path. A place that names a granted entry itself is
    /// held by the handle's own directory. Windows opens no directory as
    /// a file without backup semantics, and NTFS journals its directory
    /// changes, so there it syncs nothing and gives `None`, as SQLite's
    /// `winSync` syncs no directory.
    pub(crate) fn sync_holder(&self) -> io::Result<Option<PathBuf>> {
        let holder = |path: &Path| {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_owned()
        };
        if cfg!(windows) {
            return match self {
                Place::Unreachable(error) => Err(again(error)),
                _ => Ok(None),
            };
        }
        match self {
            Place::Ambient(path) => {
                let dir = holder(path);
                std::fs::File::open(&dir)?.sync_all()?;
                Ok(Some(dir))
            }
            Place::Under {
                dir, rel, target, ..
            } => {
                let opened = match rel.parent().filter(|p| !p.as_os_str().is_empty()) {
                    Some(parent) => dir.open_dir(parent)?,
                    None => dir.try_clone()?,
                };
                opened.into_std_file().sync_all()?;
                Ok(Some(holder(target)))
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// The directory that holds this place, while it is under the same
    /// handle: what a recursive `create_dir_all` makes first.
    pub(crate) fn parent(&self) -> Option<Place> {
        match self {
            Place::Ambient(path) => path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| Place::Ambient(p.to_owned())),
            Place::Under {
                dir,
                rel,
                entry: false,
                target,
            } => rel
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| Place::Under {
                    dir: Arc::clone(dir),
                    rel: p.to_owned(),
                    entry: false,
                    target: target.parent().unwrap_or(target).to_owned(),
                }),
            Place::Under { .. } | Place::Unreachable(_) => None,
        }
    }

    pub(crate) fn create_dir(&self) -> io::Result<()> {
        match self {
            Place::Ambient(path) => std::fs::create_dir(path),
            Place::Under { dir, rel, .. } => dir.create_dir(rel),
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    pub(crate) fn create_private_dir(&self) -> io::Result<()> {
        match self {
            Place::Ambient(path) => {
                let builder = &mut std::fs::DirBuilder::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                builder.create(path)
            }
            Place::Under { dir, rel, .. } => {
                let builder = &mut cap_std::fs::DirBuilder::new();
                #[cfg(unix)]
                {
                    use cap_std::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                dir.create_dir_with(rel, builder)
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// Reads and changes permissions within this already-granted place.
    pub(crate) fn set_readonly(&self, readonly: bool) -> io::Result<()> {
        match self {
            Place::Ambient(path) => {
                let mut permissions = std::fs::metadata(path)?.permissions();
                permissions.set_readonly(readonly);
                std::fs::set_permissions(path, permissions)
            }
            Place::Under { dir, rel, .. } => {
                let mut permissions = dir.metadata(rel)?.permissions();
                permissions.set_readonly(readonly);
                dir.set_permissions(rel, permissions)
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// Sets the place's permission bits, following a final link, as
    /// `chmod` does. Windows has only the read-only attribute: `0o200`
    /// clears it, its absence sets it (`std-fs.write.set-permissions.windows`).
    pub(crate) fn set_permissions(&self, mode: u32) -> io::Result<()> {
        match self {
            Place::Ambient(path) => {
                #[cfg(unix)]
                let permissions =
                    <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode);
                #[cfg(not(unix))]
                let permissions = {
                    let mut current = std::fs::metadata(path)?.permissions();
                    current.set_readonly(mode & 0o200 == 0);
                    current
                };
                std::fs::set_permissions(path, permissions)
            }
            Place::Under { dir, rel, .. } => {
                #[cfg(unix)]
                let permissions =
                    <cap_std::fs::Permissions as cap_std::fs::PermissionsExt>::from_mode(mode);
                #[cfg(not(unix))]
                let permissions = {
                    let mut current = dir.metadata(rel)?.permissions();
                    current.set_readonly(mode & 0o200 == 0);
                    current
                };
                dir.set_permissions(rel, permissions)
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// The target text of the symbolic link at the place, which is never
    /// followed; an absolute target is returned as it is.
    pub(crate) fn read_link(&self) -> io::Result<PathBuf> {
        match self {
            Place::Ambient(path) => std::fs::read_link(path),
            Place::Under { dir, rel, .. } => dir.read_link_contents(rel),
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// Makes the place a symbolic link naming `target`, which is stored as
    /// it is and need not exist. Windows needs the target's kind: a link to
    /// a directory is a directory link, as Go's `os.Symlink` makes it.
    pub(crate) fn symlink(&self, target: &Path) -> io::Result<()> {
        match self {
            #[cfg(not(windows))]
            Place::Ambient(path) => std::os::unix::fs::symlink(target, path),
            #[cfg(not(windows))]
            Place::Under { dir, rel, .. } => dir.symlink_contents(target, rel),
            #[cfg(windows)]
            Place::Ambient(path) => {
                let base = path.parent().unwrap_or(Path::new("."));
                if base.join(target).is_dir() {
                    std::os::windows::fs::symlink_dir(target, path)
                } else {
                    std::os::windows::fs::symlink_file(target, path)
                }
            }
            #[cfg(windows)]
            Place::Under { dir, rel, .. } => {
                let base = rel.parent().unwrap_or(Path::new("."));
                if dir.is_dir(base.join(target)) {
                    dir.symlink_dir(target, rel)
                } else {
                    dir.symlink_file(target, rel)
                }
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// Removes a file or a link, which Windows removes as what it links to:
    /// a file, or a directory.
    pub(crate) fn remove_file(&self) -> io::Result<()> {
        match self {
            #[cfg(windows)]
            Place::Ambient(path) => {
                use std::os::windows::fs::FileTypeExt as _;
                if std::fs::symlink_metadata(path)?
                    .file_type()
                    .is_symlink_dir()
                {
                    std::fs::remove_dir(path)
                } else {
                    std::fs::remove_file(path)
                }
            }
            #[cfg(not(windows))]
            Place::Ambient(path) => std::fs::remove_file(path),
            Place::Under { dir, rel, .. } => dir.remove_file_or_symlink(rel),
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    pub(crate) fn remove_dir_all(&self) -> io::Result<()> {
        self.remove_tree(false)
    }

    pub(crate) fn remove_temp_dir(&self) -> io::Result<()> {
        self.remove_tree(true)
    }

    fn remove_tree(&self, owned: bool) -> io::Result<()> {
        match self.symlink_metadata() {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            result => {
                result?;
            }
        }
        match self {
            Place::Ambient(path) => (|| {
                // Preserve empty-path errors before making the path absolute.
                std::fs::symlink_metadata(path)?;
                let path = std::path::absolute(path)?;
                let parent = path.parent().unwrap_or(&path);
                let name = path.file_name().map_or(Path::new("."), Path::new);
                remove_tree_at(
                    Arc::new(Dir::open_ambient_dir(parent, ambient_authority())?),
                    name,
                    owned,
                )
                .map(|_| ())
            })(),
            Place::Under { dir, rel, .. } => {
                remove_tree_at(Arc::clone(dir), rel, owned).map(|_| ())
            }
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    pub(crate) fn remove_dir(&self) -> io::Result<()> {
        match self {
            Place::Ambient(path) => std::fs::remove_dir(path),
            Place::Under { dir, rel, .. } => dir.remove_dir(rel),
            Place::Unreachable(error) => Err(again(error)),
        }
    }

    /// Renames this place to `to`; both are under the `FsWrite` grant, so
    /// both act by name or both under handles.
    pub(crate) fn rename(&self, to: &Place) -> io::Result<()> {
        match (self, to) {
            (Place::Ambient(from), Place::Ambient(to)) => std::fs::rename(from, to),
            (
                Place::Under { dir, rel, .. },
                Place::Under {
                    dir: to_dir,
                    rel: to_rel,
                    ..
                },
            ) => dir.rename(rel, to_dir, to_rel),
            (Place::Unreachable(error), _) | (_, Place::Unreachable(error)) => Err(again(error)),
            _ => Err(escape()),
        }
    }

    /// Both paths stay under the same `FsWrite` authority, as for rename.
    pub(crate) fn hard_link(&self, to: &Place) -> io::Result<()> {
        match (self, to) {
            (Place::Ambient(from), Place::Ambient(to)) => std::fs::hard_link(from, to),
            (
                Place::Under { dir, rel, .. },
                Place::Under {
                    dir: to_dir,
                    rel: to_rel,
                    ..
                },
            ) => dir.hard_link(rel, to_dir, to_rel),
            (Place::Unreachable(error), _) | (_, Place::Unreachable(error)) => Err(again(error)),
            _ => Err(escape()),
        }
    }

    /// Whether opening the place can wait on another process: a FIFO, a
    /// device, a socket, or a Windows named pipe. A regular file, a
    /// directory, and a path that does not exist or cannot be inspected
    /// are not (the open reports the error at once).
    pub(crate) fn is_special(&self) -> bool {
        // std cannot tell a Windows pipe from a file, and inspecting a pipe
        // opens it, so this goes by the name.
        #[cfg(windows)]
        if let Place::Ambient(path) = self
            && super::io::device_path(&path.to_string_lossy())
        {
            return true;
        }
        self.metadata().is_ok_and(|st| st.special)
    }

    /// `error`, or a refusal when a granted entry's own name is now a
    /// symbolic link, which the open did not follow.
    fn link_refused(&self, error: io::Error) -> io::Error {
        match self {
            Place::Under {
                dir,
                rel,
                entry: true,
                ..
            } if dir
                .symlink_metadata(rel)
                .is_ok_and(|st| st.file_type().is_symlink()) =>
            {
                escape()
            }
            _ => error,
        }
    }
}

/// Windows reports a path below a file as "path not found", where Unix and
/// Node report `ENOTDIR` and the spec's `NotADirectory` (the rule
/// `std-fs.memory.error.not-directory`). When the open found nothing and
/// the nearest existing ancestor is not a directory, say so.
#[cfg(windows)]
pub(crate) fn below_a_file(place: &Place, error: io::Error) -> io::Error {
    let ancestor_not_dir = match place {
        _ if error.kind() != ErrorKind::NotFound => false,
        Place::Ambient(path) => path
            .ancestors()
            .skip(1)
            .find_map(|a| std::fs::metadata(a).ok())
            .is_some_and(|st| !st.is_dir()),
        Place::Under { dir, rel, .. } => rel
            .ancestors()
            .skip(1)
            .filter(|a| !a.as_os_str().is_empty())
            .find_map(|a| dir.metadata(a).ok())
            .is_some_and(|st| !st.is_dir()),
        Place::Unreachable(_) => false,
    };
    if ancestor_not_dir {
        ErrorKind::NotADirectory.into()
    } else {
        error
    }
}

#[cfg(not(windows))]
pub(crate) fn below_a_file(_: &Place, error: io::Error) -> io::Error {
    error
}

/// A directory's entry names as they are read.
pub(crate) type Names = Box<dyn Iterator<Item = io::Result<std::ffi::OsString>>>;

/// cap-primitives' `remove_dir_all_recursive` visits entries once, but recurses
/// natively. Keep its no-follow, postorder algorithm on an explicit heap stack.
/// Cost: O(entries) directory operations and O(depth) live directory handles.
fn remove_tree_at(parent: Arc<Dir>, name: &Path, owned: bool) -> io::Result<usize> {
    struct Frame {
        parent: Arc<Dir>,
        name: PathBuf,
        directory: Arc<Dir>,
        entries: cap_std::fs::ReadDir,
    }
    let kind = match parent.symlink_metadata(name) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        result => result?.file_type(),
    };
    if kind.is_symlink() {
        parent.remove_file_or_symlink(name)?;
        return Ok(1);
    }
    if !kind.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    let open = |parent: Arc<Dir>, name: PathBuf| -> io::Result<Frame> {
        if owned {
            restore_tree_permissions(&parent, &name, true)?;
        }
        let directory = Arc::new(parent.open_dir_nofollow(&name)?);
        // cost: each directory is enumerated once, and each entry visited once.
        let entries = directory.entries()?;
        Ok(Frame {
            parent,
            name,
            directory,
            entries,
        })
    };
    let mut stack = vec![open(parent, name.to_owned())?];
    let mut removed = 0;
    while let Some(frame) = stack.last_mut() {
        if let Some(entry) = frame.entries.next() {
            let entry = entry?;
            let name = entry.file_name();
            if entry.file_type()?.is_dir() {
                let next = open(Arc::clone(&frame.directory), name.into())?;
                stack.push(next);
            } else {
                #[cfg(windows)]
                if owned && !entry.file_type()?.is_symlink() {
                    restore_tree_permissions(&frame.directory, Path::new(&name), false)?;
                }
                frame.directory.remove_file_or_symlink(name)?;
                removed += 1;
            }
        } else {
            // ruled out: last_mut above establishes a nonempty stack.
            let frame = stack.pop().expect("nonempty traversal stack");
            let Frame {
                parent,
                name,
                directory,
                entries,
            } = frame;
            drop(entries);
            drop(directory); // Windows must close the child before removal.
            parent.remove_dir(name)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Change the entry itself, never a symlink target. Do this before opening a
/// directory: an owned mode-000 directory must be accessible for enumeration.
fn restore_tree_permissions(parent: &Dir, name: &Path, directory: bool) -> io::Result<()> {
    let metadata = parent.symlink_metadata(name)?;
    if metadata.file_type().is_symlink() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut permissions = metadata.permissions();
    #[cfg(unix)]
    {
        use cap_std::fs::PermissionsExt;
        let required = if directory { 0o700 } else { 0o200 };
        let mode = permissions.mode();
        if mode & required == required {
            return Ok(());
        }
        permissions.set_mode(mode | required);
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        if !permissions.readonly() {
            return Ok(());
        }
        permissions.set_readonly(false);
    }
    #[cfg(target_os = "linux")]
    {
        restore_linux_directory_permissions(parent, name)
    }
    #[cfg(not(target_os = "linux"))]
    parent.set_symlink_permissions(name, permissions)
}

/// Linux rejects chmod's `SYMLINK_NOFOLLOW` flag. Pin the directory instead.
/// `cap-primitives` uses the same `O_PATH`/proc-self-fd route when read access is
/// unavailable; a normal readable descriptor can use fchmod directly.
#[cfg(target_os = "linux")]
fn restore_linux_directory_permissions(parent: &Dir, name: &Path) -> io::Result<()> {
    use cap_std::fs::{OpenOptions, OpenOptionsExt, PermissionsExt};
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt as StdPermissionsExt};

    // cost: at most two no-follow opens and one chmod per directory. O_DIRECTORY
    // prevents a concurrently substituted FIFO/device from opening or blocking.
    let mut options = OpenOptions::new();
    options
        .read(true)
        .follow(FollowSymlinks::No)
        .custom_flags(rustix::fs::OFlags::DIRECTORY.bits().cast_signed());
    match parent.open_with(name, &options) {
        Ok(file) => {
            let mode = file.metadata()?.permissions().mode() | 0o700;
            file.set_permissions(cap_std::fs::Permissions::from_mode(mode))
        }
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            // cap-std opens directories with O_PATH on Linux, including mode
            // 000. fchmod rejects O_PATH; procfs's magic link names the pinned
            // inode and cannot be redirected by replacing the directory entry.
            let directory = parent.open_dir_nofollow(name)?;
            let mode = directory.dir_metadata()?.permissions().mode() | 0o700;
            let path = format!("/proc/self/fd/{}", directory.as_raw_fd());
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        }
        Err(error) => Err(error),
    }
}

#[cfg(feature = "testing")]
pub fn remove_tree_counted(parent: Dir, name: &Path, owned: bool) -> io::Result<usize> {
    remove_tree_at(Arc::new(parent), name, owned)
}

#[cfg(all(test, unix))]
mod entry_kind_tests {
    use super::entry_kind;
    use crate::abi::EntryKind;

    #[test]
    fn metadata_kind_classifies_regular_and_special_modes() {
        for (mode, expected) in [
            (0o100_000, EntryKind::File),
            (0o040_000, EntryKind::Directory),
            (0o120_000, EntryKind::Symlink),
            (0o010_000, EntryKind::Fifo),
            (0o140_000, EntryKind::Socket),
            (0o060_000, EntryKind::BlockDevice),
            (0o020_000, EntryKind::CharDevice),
            (0o170_000, EntryKind::Other),
        ] {
            assert_eq!(
                entry_kind(
                    expected == EntryKind::File,
                    expected == EntryKind::Directory,
                    expected == EntryKind::Symlink,
                    mode | 0o640,
                ),
                expected,
            );
        }
    }
}
