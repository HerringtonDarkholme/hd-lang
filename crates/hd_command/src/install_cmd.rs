//! Installed executables: immutable release Wasm, a versioned registry,
//! manifest grants and a launcher which selects hd from PATH (#823).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use hd_deps::{Cache, Remote, Source as _};
use hd_project::Grant;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::node::{self, CLibrary};
use crate::{Compiled, Pipeline, caps, disk, engine, fail, report::Reporter};

const FORMAT: u32 = 1;

fn io(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The SHA256 of the file at `path`, streamed through the digest.
fn file_hash(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let (mut file, mut digest) = (fs::File::open(path)?, Sha256::new());
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(format!("{:x}", digest.finalize())),
            n => digest.update(&buffer[..n]),
        }
    }
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value[name]
        .as_str()
        .ok_or_else(|| format!("invalid installation record: {name}"))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\<>:\"|?*".contains(c))
        && !name.ends_with('.')
        && !name.eq_ignore_ascii_case("hd")
        && !matches!(
            name.split('.')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

#[derive(Default)]
struct Options {
    root: Option<PathBuf>,
    engine: Option<engine::EngineKind>,
    portable: bool,
    operand: Option<String>,
    deny: Vec<String>,
    list: bool,
}

fn options(args: &[OsString], remove: bool) -> Result<Options, String> {
    let mut result = Options::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == "--" {
            if result.operand.is_some() {
                return Err("the command takes one operand".into());
            }
            result.operand = Some(
                words
                    .next()
                    .ok_or("missing operand after --")?
                    .to_string_lossy()
                    .into_owned(),
            );
            if words.next().is_some() {
                return Err("the command takes one operand".into());
            }
            break;
        }
        match word.to_str() {
            // `cli.target.flag.commands`.
            Some("--target") if !remove => {
                let name = words
                    .next()
                    .ok_or("`--target` needs a value: wasm32 or wasm64")?
                    .to_string_lossy();
                crate::set_target(crate::parse_target(&name)?);
            }
            Some(text) if !remove && text.starts_with("--target=") => {
                crate::set_target(crate::parse_target(&text["--target=".len()..])?);
            }
            Some("--engine") if !remove => {
                let name = words
                    .next()
                    .ok_or("`--engine` needs NAME")?
                    .to_string_lossy();
                result.engine = Some(engine::parse(&name)?);
            }
            Some(text) if !remove && text.starts_with("--engine=") => {
                result.engine = Some(engine::parse(&text["--engine=".len()..])?);
            }
            Some("--format") if !remove => {
                if words.next().is_none_or(|value| value != "wasm") {
                    return Err("`hd install --format` takes `wasm`".into());
                }
                result.portable = true;
            }
            Some("--format=wasm") if !remove => result.portable = true,
            Some("--root") => {
                if result.root.is_some() {
                    return Err("--root is repeated".into());
                }
                result.root = Some(words.next().ok_or("--root needs a directory")?.into());
            }
            Some("--deny") if !remove => {
                let key = words
                    .next()
                    .ok_or("--deny needs a capability")?
                    .to_string_lossy()
                    .into_owned();
                if let Some(error) = hd_project::grant_problem(&key, &Grant::Deny) {
                    return Err(error);
                }
                result.deny.push(key);
            }
            Some("--list") if !remove => result.list = true,
            Some(text) if !text.starts_with('-') && result.operand.is_none() => {
                result.operand = Some(text.into());
            }
            _ => {
                return Err(format!(
                    "unexpected install argument `{}`",
                    word.to_string_lossy()
                ));
            }
        }
    }
    if result.list {
        if result.operand.is_some() || !result.deny.is_empty() {
            return Err("--list takes no source or --deny".into());
        }
    } else if result.operand.is_none() {
        return Err(if remove {
            "hd uninstall needs one executable name"
        } else {
            "hd install needs one source"
        }
        .into());
    }
    Ok(result)
}

fn root(option: Option<PathBuf>) -> Result<PathBuf, String> {
    let root = option
        .or_else(|| std::env::var_os("HD_INSTALL_ROOT").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|h| PathBuf::from(h).join(".hd"))
        })
        .ok_or("cannot find an installation root; use --root DIR")?;
    std::path::absolute(root).map_err(io)
}

fn lock(root: &Path) -> Result<hd_cache::LockFile, String> {
    fs::create_dir_all(root.join("installed")).map_err(io)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("installed/.lock"))
        .map(hd_cache::LockFile::from)
        .map_err(io)?;
    file.lock().map_err(io)?;
    Ok(file)
}

fn registry(root: &Path) -> Result<Value, String> {
    let value: Value = match fs::read(root.join("installed/registry.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid installation registry: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            json!({"format":FORMAT,"commands":{}})
        }
        Err(e) => return Err(io(e)),
    };
    if value["format"] != FORMAT || !value["commands"].is_object() {
        return Err(
            "unsupported installation registry format; reinstall with a compatible hd".into(),
        );
    }
    for (name, record) in value["commands"].as_object().expect("checked registry") {
        if !valid_name(name) || record["name"].as_str() != Some(name.as_str()) {
            return Err("invalid installed command name in registry".into());
        }
        payload(root, record)?;
    }
    Ok(value)
}

fn save(root: &Path, value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    crate::publish(&root.join("installed/registry.json"), &bytes)
}

fn bin(root: &Path, name: &str) -> PathBuf {
    root.join("bin").join(if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.into()
    })
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn launcher(root: &Path, name: &str) -> Vec<u8> {
    if cfg!(windows) {
        let root = root.to_string_lossy().replace('%', "%%");
        let name = name.replace('%', "%%");
        format!("@echo off\r\nsetlocal DisableDelayedExpansion\r\nfor %%I in (hd.exe) do set \"HD_INSTALL_RUNTIME=%%~$PATH:I\"\r\nif not defined HD_INSTALL_RUNTIME exit /b 101\r\n\"%HD_INSTALL_RUNTIME%\" --installed \"{root}\" \"{name}\" -- %*\r\nexit /b %errorlevel%\r\n").into_bytes()
    } else {
        format!(
            "#!/bin/sh\nexec hd --installed {} {} -- \"$@\"\n",
            quote(&root.to_string_lossy()),
            quote(name)
        )
        .into_bytes()
    }
}

fn check_launcher(root: &Path, name: &str, managed: bool) -> Result<(), String> {
    let path = bin(root, name);
    match fs::symlink_metadata(&path) {
        Ok(metadata)
            if managed
                && metadata.is_file()
                && fs::read(&path).map_err(io)? == launcher(root, name) =>
        {
            Ok(())
        }
        Ok(_) => Err(format!(
            "refusing to replace unrelated or modified command {}",
            path.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write_launcher(root: &Path, name: &str) -> Result<(), String> {
    use std::io::Write as _;
    let path = bin(root, name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io)?;
    let result = (|| -> Result<(), String> {
        file.write_all(&launcher(root, name)).map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(io)?;
        }
        Ok(())
    })();
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result
}

fn remove_launcher(root: &Path, name: &str) -> Result<(), String> {
    match fs::remove_file(bin(root, name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(e)),
    }
}

struct Source {
    directory: PathBuf,
    owner: String,
    revision: String,
    reinstall: String,
    selection: Option<(hd_deps::Selection, usize)>,
}

fn source(word: &str) -> Result<Source, String> {
    let target = hd_deps::target::parse_target(word)?;
    match target.form {
        hd_deps::target::TargetForm::Path(path) => {
            let directory = hd_run::canonicalize(path).map_err(io)?;
            Ok(Source {
                owner: format!("path:{}", directory.display()),
                directory: directory.clone(),
                revision: "local".into(),
                reinstall: directory.to_string_lossy().into_owned(),
                selection: None,
            })
        }
        hd_deps::target::TargetForm::Host(host) => {
            let mut progress = |key: &str| eprintln!("hd: fetching {key}");
            let cache = Cache::new(crate::cache_root());
            let mut remote = Remote::new(cache.clone(), &mut progress);
            let query = hd_deps::query::parse_query(target.query.as_deref())?;
            let selected = remote.resolve(&host, &query).map_err(|(_, e)| e)?;
            let entry = remote.entry(&host, &selected.version).map_err(|(_, e)| e)?;
            let scratch = cache.scratch()?;
            fs::write(
                scratch.path.join("hd.toml"),
                format!(
                    "[package]\nname=\"install_selector\"\n[dependencies]\napp={}\n",
                    hd_project::edit::string_value(&format!("{}@{}", host.path, selected.version))
                ),
            )
            .map_err(io)?;
            let sum = disk::read_sum(&entry.dir)
                .map_err(|(line, error)| format!("hd.sum:{line}: {error}"))?;
            let selection = hd_deps::select_executable_entry(
                &scratch.path,
                "app",
                &sum,
                hd_deps::Mode::Record,
                &mut remote,
                disk::TOOLCHAIN,
            );
            if let Some(problem) = selection.problems.first() {
                return Err(problem.message.clone());
            }
            let identity = format!(
                "{}@{}",
                host.path,
                hd_project::compatibility_line(&selected.version)
            );
            let first = selection
                .packages
                .iter()
                .position(|p| p.identity == identity)
                .ok_or("installation source was not selected")?;
            let package = &selection.packages[first];
            let fetched = package
                .fetched
                .as_ref()
                .ok_or("installation source is not a fetched package")?;
            Ok(Source {
                directory: package.dir.clone(),
                owner: format!("host:{}", host.path),
                revision: fetched
                    .rsplit_once('@')
                    .ok_or("invalid selected version")?
                    .1
                    .to_owned(),
                reinstall: fetched.clone(),
                selection: Some((selection, first)),
            })
        }
    }
}

fn grants(table: &[(String, Grant)], directory: &Path) -> Value {
    let resolved = caps::grants(table, directory, &[]);
    let mut result = serde_json::Map::new();
    for (key, grant) in table {
        let value = match grant {
            Grant::All => json!(true),
            Grant::Deny => json!(false),
            Grant::Scopes(entries) => {
                let entries = match resolved.limit(key) {
                    Some(hd_run::Limit::Entries(paths)) => paths,
                    _ => entries,
                };
                json!(entries)
            }
        };
        result.insert(key.clone(), value);
    }
    Value::Object(result)
}

fn table(record: &Value) -> Result<Vec<(String, Grant)>, String> {
    let values = record["capabilities"]
        .as_object()
        .ok_or("invalid installation capabilities")?;
    values
        .iter()
        .map(|(key, value)| {
            let grant = match value {
                Value::Bool(true) => Grant::All,
                Value::Bool(false) => Grant::Deny,
                Value::Array(entries) => Grant::Scopes(
                    entries
                        .iter()
                        .map(|e| {
                            e.as_str()
                                .map(str::to_owned)
                                .ok_or("invalid installation scope".into())
                        })
                        .collect::<Result<_, String>>()?,
                ),
                _ => return Err("invalid installation grant".into()),
            };
            if let Some(e) = hd_project::grant_problem(key, &grant) {
                return Err(e);
            }
            Ok((key.clone(), grant))
        })
        .collect()
}

fn artifact_format(record: &Value) -> Result<&str, String> {
    match record.get("format") {
        None => Ok("wasm"),
        Some(Value::String(format)) if format == "wasm" => Ok("wasm"),
        Some(Value::String(format)) if format == "cwasm" => Ok("cwasm"),
        Some(_) => Err("invalid installed artifact format".into()),
    }
}

fn payload(root: &Path, record: &Value) -> Result<PathBuf, String> {
    let generation = field(record, "generation")?;
    let name = field(record, "name")?;
    if !valid_name(name)
        || generation.is_empty()
        || !generation.bytes().all(|b| b.is_ascii_digit() || b == b'-')
    {
        return Err("invalid installation payload path".into());
    }
    Ok(root
        .join("installed")
        .join(generation)
        .join(format!("{name}.{}", artifact_format(record)?)))
}

/// Where an installation keeps a C library: in its generation, under the
/// library's SHA256, so the executables of one installation share a copy.
fn library_path(generation: &Path, sha256: &str, library: &str) -> PathBuf {
    generation
        .join("native")
        .join(sha256)
        .join(node::c_file(library))
}

/// The C libraries a record binds (`cli.install.c-provider-copy`), each with
/// its SHA256. A record written before C providers installed has none.
fn libraries<'a>(root: &Path, record: &'a Value) -> Result<Vec<(CLibrary, &'a str)>, String> {
    let Some(entries) = record.get("c") else {
        return Ok(Vec::new());
    };
    let path = payload(root, record)?;
    let generation = path.parent().ok_or("invalid installation payload path")?;
    let entries = entries.as_array().ok_or("invalid installation record: c")?;
    entries
        .iter()
        .map(|entry| {
            let (library, sha256) = (field(entry, "library")?, field(entry, "sha256")?);
            // Only checked names are ever joined; never follow a record's path.
            if library.is_empty()
                || !library
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || sha256.len() != 64
                || !sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err("invalid installed C provider path".into());
            }
            let library = CLibrary {
                module: field(entry, "module")?.to_owned(),
                path: library_path(generation, sha256, library),
                name: library.to_owned(),
                package: field(entry, "package")?.to_owned(),
                triple: field(entry, "triple")?.to_owned(),
            };
            Ok((library, sha256))
        })
        .collect()
}

/// The files of a record: its artifact and its C libraries.
fn files(root: &Path, record: &Value) -> Vec<PathBuf> {
    let libraries = libraries(root, record).unwrap_or_default();
    payload(root, record)
        .into_iter()
        .chain(libraries.into_iter().map(|(library, _)| library.path))
        .collect()
}

fn collect_old(root: &Path, before: &Value, after: &Value) {
    let live: BTreeSet<PathBuf> = after["commands"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, record)| files(root, record))
        .collect();
    let mut reclaimed = BTreeSet::new();
    for (_, record) in before["commands"].as_object().into_iter().flatten() {
        for path in files(root, record) {
            if live.contains(&path) || !reclaimed.insert(path.clone()) {
                continue;
            }
            if let Err(e) = fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!(
                    "hd: cannot reclaim old installation payload {}: {e}",
                    path.display()
                );
            } else if let Some(folder) = path.parent()
                && folder.parent().and_then(Path::file_name) == Some("native".as_ref())
            {
                // A library's folder, `native/SHA256`, holds that library alone.
                let _ = fs::remove_dir(folder);
            }
        }
    }
    let generations = |registry: &Value| -> BTreeSet<String> {
        registry["commands"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, r)| r["generation"].as_str().map(str::to_owned))
            .collect()
    };
    for generation in generations(before).difference(&generations(after)) {
        // Only generated names are ever eligible; never follow a record's path.
        if !generation.is_empty()
            && generation.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            && let Err(e) = fs::remove_dir_all(root.join("installed").join(generation))
        {
            eprintln!("hd: cannot reclaim old installation payload {generation}: {e}");
        }
    }
}

/// The C libraries of `wasm`'s package host traits, selected for this
/// target as `hd run` selects them, with their bytes
/// (`cli.install.c-provider-copy`). A trait with no C provider refuses the
/// installation (`cli.install.provider-unavailable`). Nothing is loaded.
/// Cost: one selection per package host trait, and one read per library.
fn c_libraries(
    wasm: &[u8],
    program: &disk::Program,
    directory: &Path,
) -> Result<Vec<(CLibrary, Vec<u8>)>, node::Refusal> {
    let contract = crate::host_contract(wasm)?;
    let (tables, c) = crate::host_c_tables(wasm)?;
    let roots = contract.iter().flat_map(|c| &c.interfaces);
    if let Some(provider) = roots.filter(|i| !i.handle).find(|i| !c.contains(&i.module)) {
        return Err(format!(
            "installation of package-owned JavaScript providers is not supported: {}.{} has no C provider",
            provider.identity.package, provider.identity.trait_path
        )
        .into());
    }
    let grants = caps::grants(&program.capabilities, directory, &[]);
    node::manifest_c_libraries(contract.as_ref(), &tables, Some(program), &grants)?
        .into_iter()
        .map(|library| match fs::read(&library.path) {
            Ok(bytes) => Ok((library, bytes)),
            Err(e) => Err(format!("{}: {e}", library.path.display()).into()),
        })
        .collect()
}

fn do_install(options: Options, rep: &mut Reporter) -> Result<(), ExitCode> {
    let root = root(options.root).map_err(|e| rep.fail(&e))?;
    if options.list {
        if !root.join("installed/registry.json").exists() {
            return Ok(());
        }
        let _lock = lock(&root).map_err(|e| rep.fail(&e))?;
        let registry = registry(&root).map_err(|e| rep.fail(&e))?;
        for (name, record) in registry["commands"].as_object().expect("checked registry") {
            println!(
                "{name}\t{}\t{}",
                field(record, "source")
                    .map_err(|e| rep.fail(&e))?
                    .split_once(':')
                    .map_or("", |(_, location)| location),
                field(record, "revision").map_err(|e| rep.fail(&e))?
            );
        }
        return Ok(());
    }
    let kind = match options.engine {
        Some(kind) => kind,
        None => engine::from_env().map_err(|e| rep.fail(&e))?,
    };
    let native = kind == engine::EngineKind::Wasmtime && !options.portable;
    let extension = if native { "cwasm" } else { "wasm" };
    let word = options.operand.expect("source was checked");
    let selected = source(&word).map_err(|e| rep.fail(&e))?;
    if !disk::declares_package(&selected.directory).map_err(|e| rep.fail(&e))? {
        return Err(rep.fail("installation source needs an hd.toml declaring a package"));
    }
    let package = disk::package_name(&selected.directory).map_err(|e| rep.fail(&e))?;
    let executables = disk::executables(&selected.directory, &package);
    if executables.is_empty() {
        return Err(rep.fail("the installation source has no executables"));
    }
    let mut built = Vec::new();
    let mut names = BTreeSet::new();
    for executable in executables {
        if !valid_name(&executable.name) || !names.insert(executable.name.to_ascii_lowercase()) {
            return Err(rep.fail(&format!(
                "invalid or duplicate installed executable name `{}`",
                executable.name
            )));
        }
        let mut program = match &selected.selection {
            Some((selection, first)) => disk::load_selected_package(
                &selected.directory,
                &executable.file,
                selection,
                *first,
            ),
            None => disk::load_package(&selected.directory, &executable.file),
        }
        .map_err(|e| rep.fail(&e))?;
        for denied in &options.deny {
            if program
                .capabilities
                .iter()
                .any(|(key, value)| key == denied && *value != Grant::Deny)
            {
                return Err(rep.fail(&format!(
                    "installation denied: package grants capability `{denied}`"
                )));
            }
        }
        program.only_program(&executable.file);
        let (wasm, _) = crate::compile_standalone(
            &program,
            (hd_driver::BuildProfile::Release, Pipeline::of(kind, true)),
            rep,
        )?;
        let libraries = c_libraries(&wasm, &program, &selected.directory).map_err(|refusal| {
            rep.diag(&refusal.diag());
            rep.finish(crate::HD_FAILURE)
        })?;
        let bytes = if native {
            engine::precompile(&wasm)
                .and_then(|image| hd_run::artifact::encode(image, &wasm, hd_base::Hash128(0)))
                .map_err(|e| rep.fail(&e))?
        } else {
            wasm
        };
        built.push((
            executable.name,
            bytes,
            grants(&program.capabilities, &selected.directory),
            libraries,
        ));
    }
    let _lock = lock(&root).map_err(|e| rep.fail(&e))?;
    let root = hd_run::canonicalize(&root).map_err(|e| rep.fail(&io(e)))?;
    let before = registry(&root).map_err(|e| rep.fail(&e))?;
    let mut next = before.clone();
    let commands = next["commands"].as_object_mut().expect("checked registry");
    let removed: Vec<String> = commands
        .iter()
        .filter(|(name, r)| {
            r["source"] == selected.owner && !built.iter().any(|(n, ..)| n == *name)
        })
        .map(|(n, _)| n.clone())
        .collect();
    for name in &removed {
        check_launcher(&root, name, true).map_err(|e| rep.fail(&e))?;
    }
    for (name, ..) in &built {
        if commands.iter().any(|(n, r)| {
            n.eq_ignore_ascii_case(name) && (n != name || r["source"] != selected.owner)
        }) {
            return Err(rep.fail(&format!(
                "installed executable `{name}` belongs to another source"
            )));
        }
        check_launcher(&root, name, commands.contains_key(name)).map_err(|e| rep.fail(&e))?;
    }
    let generation = format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let directory = root.join("installed").join(&generation);
    fs::create_dir(&directory).map_err(|e| rep.fail(&io(e)))?;
    fs::create_dir_all(root.join("bin")).map_err(|e| rep.fail(&io(e)))?;
    let mut created = Vec::new();
    let prepare = (|| -> Result<(), String> {
        let commands = next["commands"].as_object_mut().expect("checked registry");
        for (name, wasm, capabilities, libraries) in &built {
            fs::write(directory.join(format!("{name}.{extension}")), wasm).map_err(io)?;
            if !bin(&root, name).exists() {
                write_launcher(&root, name)?;
                created.push(name.clone());
            }
            let mut c = Vec::new();
            for (library, bytes) in libraries {
                let sha256 = hash(bytes);
                let path = library_path(&directory, &sha256, &library.name);
                if !path.exists() {
                    fs::create_dir_all(directory.join("native").join(&sha256)).map_err(io)?;
                    fs::write(&path, bytes).map_err(io)?;
                }
                c.push(json!({"module":library.module,"library":library.name,"package":library.package,"triple":library.triple,"sha256":sha256}));
            }
            commands.insert(name.clone(),json!({"name":name,"source":selected.owner,"reinstall":selected.reinstall,"revision":selected.revision,"generation":generation,"abi":hd_host_abi::RUNTIME_ABI_REVISION,"sha256":hash(wasm),"format":extension,"capabilities":capabilities,"c":c}));
        }
        for name in &removed {
            commands.remove(name);
        }
        save(&root, &next)
    })();
    if let Err(error) = prepare {
        for name in created {
            let _ = fs::remove_file(bin(&root, &name));
        }
        let _ = fs::remove_dir_all(directory);
        return Err(rep.fail(&error));
    }
    for name in removed {
        remove_launcher(&root, &name).map_err(|e| rep.fail(&e))?;
    }
    collect_old(&root, &before, &next);
    for (name, _, capabilities, _) in built {
        println!("installed {name}; capabilities {capabilities}");
    }
    eprintln!("hd: add {} to PATH", root.join("bin").display());
    Ok(())
}

pub(crate) fn install(args: &[OsString]) -> ExitCode {
    let options = match options(args, false) {
        Ok(o) => o,
        Err(e) => return fail(&e),
    };
    let mut rep = Reporter::stdout(false);
    match do_install(options, &mut rep) {
        Ok(()) => rep.finish(0),
        Err(code) => code,
    }
}

pub(crate) fn uninstall(args: &[OsString]) -> ExitCode {
    let result = (|| -> Result<(), String> {
        let options = options(args, true)?;
        let root = root(options.root)?;
        let name = options.operand.expect("name was checked");
        if !valid_name(&name) {
            return Err(format!("invalid installed executable name `{name}`"));
        }
        let _lock = lock(&root)?;
        let root = hd_run::canonicalize(root).map_err(io)?;
        let before = registry(&root)?;
        if before["commands"].get(&name).is_none() {
            return Err(format!("`{name}` is not installed"));
        }
        check_launcher(&root, &name, true)?;
        let mut next = before.clone();
        next["commands"]
            .as_object_mut()
            .expect("checked registry")
            .remove(&name);
        let had_launcher = bin(&root, &name).exists();
        remove_launcher(&root, &name)?;
        if let Err(error) = save(&root, &next) {
            if had_launcher {
                let _ = write_launcher(&root, &name);
            }
            return Err(error);
        }
        collect_old(&root, &before, &next);
        println!("uninstalled {name}");
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e),
    }
}

pub(crate) fn run(args: &[OsString]) -> ExitCode {
    let result = (|| -> Result<_, String> {
        let [root, name, separator, words @ ..] = args else {
            return Err("invalid installed launcher arguments".into());
        };
        if separator != "--" {
            return Err("invalid installed launcher separator".into());
        }
        let name = name
            .to_str()
            .filter(|n| valid_name(n))
            .ok_or("invalid installed command name")?;
        let root = Path::new(root);
        let _lock = lock(root)?;
        let registry = registry(root)?;
        let record = &registry["commands"][name];
        if record.is_null() {
            return Err(format!("`{name}` is not installed"));
        }
        let reinstall = format!(
            "reinstall with hd install {}",
            quote(field(record, "reinstall")?)
        );
        if record["abi"] != hd_host_abi::RUNTIME_ABI_REVISION {
            return Err(format!(
                "incompatible installed Wasm/runtime ABI; {reinstall}"
            ));
        }
        let path = payload(root, record)?;
        let native = if artifact_format(record)? == "cwasm" {
            Some(hd_run::artifact::Native::open(&path)?)
        } else {
            None
        };
        let bytes = fs::read(&path).map_err(io)?;
        if hash(&bytes) != field(record, "sha256")? {
            return Err(format!("installed artifact hash mismatch; {reinstall}"));
        }
        let wasm = native
            .as_ref()
            .map_or(bytes, |native| native.metadata.clone());
        // Each C library as installed, before the guest starts
        // (`cli.install.hash`).
        let libraries = libraries(root, record)?;
        for (library, sha256) in &libraries {
            if library.triple != node::TARGET_TRIPLE {
                return Err(format!(
                    "installed C provider `{}` targets {}, not {}; {reinstall}",
                    library.name,
                    library.triple,
                    node::TARGET_TRIPLE
                ));
            }
            if file_hash(&library.path).ok().as_deref() != Some(*sha256) {
                return Err(format!(
                    "installed C provider `{}` hash mismatch; {reinstall}",
                    library.name
                ));
            }
        }
        let libraries: Vec<CLibrary> = libraries.into_iter().map(|(library, _)| library).collect();
        Ok((
            wasm,
            native,
            table(record)?,
            name.to_owned(),
            words,
            libraries,
        ))
    })();
    let (wasm, native, table, name, words, libraries) = match result {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let engine = if native.is_some() {
        engine::Choice::named(engine::EngineKind::Wasmtime)
    } else {
        match engine::Choice::from_env() {
            Ok(e) => e,
            Err(e) => return fail(&e),
        }
    };
    let mut rep = Reporter::stderr(false);
    crate::execute(
        &Compiled {
            wasm,
            native,
            frames: None,
            stored: None,
        },
        &name,
        &table,
        None,
        &[],
        node::ProviderSource::Installed(&libraries),
        words,
        (
            engine,
            hd_driver::OptLevel::Optimized,
            engine::ProgramLimits::default(),
            None,
            None,
        ),
        &mut rep,
    )
}
