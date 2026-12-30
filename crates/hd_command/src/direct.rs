//! Direct in-process execution fast path for prebuilt native `.cwasm`
//! artifacts (`hd FILE.cwasm [flags...] [-- ARGS...]`).
//!
//! Running a prebuilt `.cwasm` directly in Rust avoids booting the 11 MiB
//! self-hosted `hd.cwasm` CLI stage, spawning extra worker threads, or opening
//! stage/std manifests. Every capability, grant, export, import, engine, and
//! metadata check of `selfhost/src/command/{run,options,words,engine,denied,limits}.hd`
//! is enforced identically before guest start. Any unsupported flag, JSON
//! output mode, package host contract (which needs `hd.toml` discovery),
//! `HD_CACHE_MAX_SIZE` validation, or refusal/error condition returns `None`
//! and falls back to `launcher::command`, preserving 100% identical error
//! messages and exit codes by construction.
//!
//! cost: O(argv + module metadata) with zero extra threads and zero stage loads.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hd_run::artifact::Native;
use hd_run::{Grants, HostSetup, Limit, RunEnd};

use crate::engine::{EngineKind, ProgramLimits};

/// Built-in commands and internal flags that `hd.hd` dispatches before
/// falling through to `run.file!`.
const COMMANDS: &[&str] = &[
    "add",
    "build",
    "cache",
    "check",
    "clean",
    "doc",
    "fetch",
    "fix",
    "fmt",
    "help",
    "--help",
    "-h",
    "install",
    "lint",
    "lsp",
    "new",
    "release",
    "remove",
    "resume",
    "run",
    "test",
    "uninstall",
    "update",
    "--repl",
    "--terminal",
    "--worker",
    "--installed",
    "--stdin",
    "--process-job",
    "--launcher",
    "--stage-images",
    "--version",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum CapGrant {
    All,
    Deny,
    Scopes(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CapFlag {
    key: String,
    grant: CapGrant,
}

#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    file: String,
    args: Vec<String>,
    engine_named: bool,
    caps: Vec<CapFlag>,
    time_limit: Option<u64>,
    profile: Option<PathBuf>,
    jobs: Option<usize>,
}

/// Attempts to run a prebuilt native `.cwasm` command line directly without
/// starting the `hd.cwasm` CLI stage. Returns `None` whenever the full CLI
/// should handle the invocation instead.
pub(crate) fn try_run(raw_args: &[OsString]) -> Option<ExitCode> {
    // `hd.hd` validates `HD_CACHE_MAX_SIZE` before running `run.file!`.
    if std::env::var_os("HD_CACHE_MAX_SIZE").is_some() {
        return None;
    }
    let parsed = parse_args(raw_args)?;
    if !parsed.engine_named && !env_or_default_is_native() {
        return None;
    }
    let native = Native::open(Path::new(&parsed.file)).ok()?;
    let metadata = hd_host_abi::schema::module_metadata(&native.metadata).ok()?;
    // Package host traits require `hd.toml` discovery and consent resolution.
    if metadata
        .contract
        .as_ref()
        .is_some_and(|c| !c.interfaces.is_empty())
    {
        return None;
    }
    let exports = hd_run::module_exports(&native.metadata).ok()?;
    if !exports.iter().any(|e| e == "hd.init") || !exports.iter().any(|e| e == "hd.poll") {
        return None;
    }
    let imports = hd_run::module_imports(&native.metadata).ok()?;
    for (module, name) in &imports {
        if !hd_host::supported(module, name, hd_host::RuntimeProfile::Default) {
            return None;
        }
        // `cli.cap.total.refuse` / `cli.cap.order.deny`: if any `--cap KEY=false`
        // denies a capability the module imports, fall back to `hd.cwasm` so the
        // exact `denied-capability` diagnostic is emitted.
        if let Some(key) = module.strip_prefix("hd:")
            && hd_host::abi::CAPABILITIES.contains(&key)
            && parsed
                .caps
                .iter()
                .any(|c| c.key == key && c.grant == CapGrant::Deny)
        {
            return None;
        }
    }
    let grants = build_grants(&parsed.caps)?;
    if let Some(jobs) = parsed.jobs {
        crate::set_jobs(jobs);
    }
    let host = HostSetup {
        grants,
        limits: ProgramLimits {
            wall_ms: parsed.time_limit,
        }
        .into(),
        args: parsed.args,
        program: parsed.file,
    };
    let ended = crate::engine::run(
        EngineKind::Native,
        hd_run::artifact::Image::Native(&native),
        &host,
        None,
        &[],
        parsed.profile.as_deref(),
        None,
    );
    let ended = match ended {
        Ok(ended) => ended,
        Err(why) => return Some(crate::fail(&why)),
    };
    match ended.report(|text| eprint!("{text}")) {
        Ok(code) => {
            if let RunEnd::Panic { frames, .. } = ended {
                eprint!(
                    "{}",
                    crate::selfhost::frame_lines(&native.metadata, &frames)
                );
            }
            Some(ExitCode::from(code))
        }
        Err(why) => Some(crate::fail(&why)),
    }
}

fn env_or_default_is_native() -> bool {
    match std::env::var("HD_ENGINE") {
        Ok(v) if !v.is_empty() => matches!(v.as_str(), "native" | "wasmtime"),
        Ok(_) | Err(std::env::VarError::NotPresent) => EngineKind::default() == EngineKind::Native,
        Err(std::env::VarError::NotUnicode(_)) => false,
    }
}

/// Whether `key` is a known std capability key, and whether it accepts scope
/// entries (`CAPABILITY_KEYS` in `selfhost/src/project/problems.hd`).
fn capability_scoped(key: &str) -> Option<bool> {
    match key {
        "Console" | "ConsoleInput" | "Args" | "Clock" | "Random" | "Signals" | "Workers" => {
            Some(false)
        }
        "Env" | "FsRead" | "FsWrite" | "Process" | "Http" | "HttpServer" | "Net" | "Sys" => {
            Some(true)
        }
        _ => None,
    }
}

fn is_cwasm_file(word: &str) -> bool {
    Path::new(word)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cwasm"))
}

fn parse_args(raw_args: &[OsString]) -> Option<Parsed> {
    let first = raw_args.first()?.to_str()?;
    if COMMANDS.contains(&first) {
        return None;
    }
    let mut words = Vec::with_capacity(raw_args.len());
    for arg in raw_args {
        words.push(arg.to_str()?);
    }
    let mut file: Option<String> = None;
    let mut program_args = Vec::new();
    let mut engine_named = false;
    let mut caps = Vec::new();
    let mut time_limit = None;
    let mut profile: Option<PathBuf> = None;
    let mut jobs = None;

    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        i += 1;
        if word == "--" {
            program_args.extend(words[i..].iter().map(|s| (*s).to_owned()));
            break;
        }
        if word == "--help" || word == "-h" {
            return None;
        }
        if let Some(value) = flag_value(word, "--engine", &words, &mut i).ok()? {
            match value {
                "native" | "wasmtime" => engine_named = true,
                _ => return None,
            }
            continue;
        }
        if let Some(value) = flag_value(word, "--format", &words, &mut i).ok()? {
            if value != "text" {
                return None;
            }
            continue;
        }
        if let Some(value) = flag_value(word, "--cap", &words, &mut i).ok()? {
            caps.push(parse_cap(value)?);
            continue;
        }
        if let Some(value) = flag_value(word, "--time-limit", &words, &mut i).ok()? {
            time_limit = Some(parse_duration(value)?);
            continue;
        }
        if word == "--profile" {
            profile = Some(PathBuf::from("profile.json"));
            continue;
        }
        if let Some(rest) = word.strip_prefix("--profile=") {
            if rest.is_empty() {
                return None;
            }
            profile = Some(PathBuf::from(rest));
            continue;
        }
        if let Some(value) = flag_value(word, "--jobs", &words, &mut i).ok()? {
            let n = value.parse::<usize>().ok()?;
            if n < 1 {
                return None;
            }
            jobs = Some(n);
            continue;
        }
        if let Some(value) = flag_value(word, "--target", &words, &mut i).ok()? {
            if value != "wasm32" && value != "wasm64" {
                return None;
            }
            continue;
        }
        if word == "--release" || word == "--durable" || word.starts_with('-') {
            return None;
        }
        if file.is_some() || !is_cwasm_file(word) {
            return None;
        }
        file = Some(word.to_owned());
    }
    Some(Parsed {
        file: file?,
        args: program_args,
        engine_named,
        caps,
        time_limit,
        profile,
        jobs,
    })
}

/// Reads the value of `--name VALUE` or `--name=VALUE`.
/// Returns `Ok(None)` when `word` is not this flag, `Ok(Some(v))` when valid,
/// and `Err(())` when `--name` lacks a value.
fn flag_value<'a>(
    word: &'a str,
    name: &str,
    words: &[&'a str],
    i: &mut usize,
) -> Result<Option<&'a str>, ()> {
    if word == name {
        let value = *words.get(*i).ok_or(())?;
        *i += 1;
        return Ok(Some(value));
    }
    if let Some(rest) = word.strip_prefix(name)
        && let Some(value) = rest.strip_prefix('=')
    {
        return Ok(Some(value));
    }
    Ok(None)
}

fn parse_cap(text: &str) -> Option<CapFlag> {
    let (key, value) = text.split_once('=')?;
    let scoped = capability_scoped(key)?;
    let grant = match value {
        "true" => CapGrant::All,
        "false" => CapGrant::Deny,
        _ => {
            if !scoped {
                return None;
            }
            let entries = value
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            CapGrant::Scopes(entries)
        }
    };
    Some(CapFlag {
        key: key.to_owned(),
        grant,
    })
}

/// Whole milliseconds, seconds, minutes or hours (`cli.limit.forms`), matching
/// `duration` in `selfhost/src/command/words.hd`.
fn parse_duration(text: &str) -> Option<u64> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let factor: u64 = match &text[digits..] {
        "ms" => 1,
        "s" => 1_000,
        "min" => 60_000,
        "h" => 3_600_000,
        _ => return None,
    };
    text[..digits].parse::<u64>().ok()?.checked_mul(factor)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ResolvedLimit {
    Any,
    Deny,
    Only(Vec<String>),
}

/// Matches `std.host.temp_dir()` (`lib/std/host.hd`) so `--cap FsRead=temp`
/// resolves identically on every platform.
fn hd_temp_dir() -> PathBuf {
    let names: &[&str] = if cfg!(windows) {
        &["TMP", "TEMP", "USERPROFILE"]
    } else {
        &["TMPDIR"]
    };
    for name in names {
        if let Some(value) = std::env::var_os(name).filter(|v| !v.is_empty()) {
            return PathBuf::from(value);
        }
    }
    PathBuf::from(if cfg!(windows) { "C:\\Windows" } else { "/tmp" })
}

/// Resolves `--cap` flags for a prebuilt `.cwasm` (whose manifest table is
/// empty), matching `limits!` in `selfhost/src/command/limits.hd`.
fn build_grants(caps: &[CapFlag]) -> Option<Grants> {
    if caps.is_empty() {
        return Some(Grants::default());
    }
    let mut cwd: Option<PathBuf> = None;
    let mut temp: Option<PathBuf> = None;
    let mut map: BTreeMap<String, ResolvedLimit> = BTreeMap::new();
    for cap in caps {
        let next = match &cap.grant {
            CapGrant::All => ResolvedLimit::Any,
            CapGrant::Deny => ResolvedLimit::Deny,
            CapGrant::Scopes(scopes) if cap.key == "FsRead" || cap.key == "FsWrite" => {
                let mut resolved = Vec::with_capacity(scopes.len());
                for scope in scopes {
                    let path = if scope == "temp" {
                        temp.get_or_insert_with(hd_temp_dir).clone()
                    } else {
                        let here = match &cwd {
                            Some(here) => here,
                            None => cwd.insert(std::env::current_dir().ok()?),
                        };
                        here.join(scope)
                    };
                    resolved.push(hd_run::resolve_path(&path).to_string_lossy().into_owned());
                }
                ResolvedLimit::Only(resolved)
            }
            CapGrant::Scopes(scopes) => ResolvedLimit::Only(scopes.clone()),
        };
        let combined = match (map.get(&cap.key), next) {
            (Some(ResolvedLimit::Deny), _) | (_, ResolvedLimit::Deny) => ResolvedLimit::Deny,
            (Some(ResolvedLimit::Any), _) => ResolvedLimit::Any,
            (Some(ResolvedLimit::Only(old)), ResolvedLimit::Only(more)) => {
                let mut merged = old.clone();
                merged.extend(more);
                ResolvedLimit::Only(merged)
            }
            (_, new) => new,
        };
        map.insert(cap.key.clone(), combined);
    }
    let limits = map.into_iter().filter_map(|(k, v)| match v {
        ResolvedLimit::Any => None,
        ResolvedLimit::Deny => Some((k, Limit::Deny)),
        ResolvedLimit::Only(entries) => Some((k, Limit::Entries(entries))),
    });
    Some(Grants::with_limits(limits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_bench_and_plain_cwasm_invocations() {
        let p = parse_args(&os(&[
            "build/release/app.cwasm",
            "--engine",
            "native",
            "--cap",
            "FsRead=false",
            "--",
            "arg1",
            "--flag",
        ]))
        .expect("bench invocation");
        assert_eq!(p.file, "build/release/app.cwasm");
        assert!(p.engine_named);
        assert_eq!(p.args, ["arg1", "--flag"]);
        assert_eq!(
            p.caps,
            [CapFlag {
                key: "FsRead".into(),
                grant: CapGrant::Deny,
            }]
        );

        let p2 = parse_args(&os(&[
            "--engine=wasmtime",
            "--time-limit=5s",
            "--profile=p.json",
            "APP.CWASM",
        ]))
        .expect("flags before file");
        assert_eq!(p2.file, "APP.CWASM");
        assert!(p2.engine_named);
        assert_eq!(p2.time_limit, Some(5_000));
        assert_eq!(p2.profile, Some(PathBuf::from("p.json")));
    }

    #[test]
    fn falls_back_on_non_cwasm_errors_and_special_modes() {
        for case in [
            &[][..],
            &["run"],
            &["check", "a.cwasm"],
            &["a.hd", "--engine", "native"],
            &["a.wasm", "--engine", "native"],
            &["a.cwasm", "--engine", "node"],
            &["a.cwasm", "--format", "json"],
            &["a.cwasm", "--release"],
            &["a.cwasm", "--durable"],
            &["a.cwasm", "--help"],
            &["a.cwasm", "b.cwasm"],
            &["a.cwasm", "--cap", "Clock=foo"],
            &["a.cwasm", "--cap", "Unknown=true"],
            &["a.cwasm", "--cap", "pkg.a.T=true"],
            &["a.cwasm", "--time-limit", "30"],
            &["a.cwasm", "--profile="],
            &["a.cwasm", "--unknown"],
        ] {
            assert_eq!(parse_args(&os(case)), None, "case: {case:?}");
        }
    }

    #[test]
    fn duration_matches_spec() {
        assert_eq!(parse_duration("5ms"), Some(5));
        assert_eq!(parse_duration("30s"), Some(30_000));
        assert_eq!(parse_duration("2min"), Some(120_000));
        assert_eq!(parse_duration("1h"), Some(3_600_000));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("30"), None);
        assert_eq!(parse_duration("99999999999999999h"), None);
        assert_eq!(parse_duration("-1s"), None);
    }

    #[test]
    fn grant_precedence_matches_limits_hd() {
        let grants = build_grants(&[
            CapFlag {
                key: "Http".into(),
                grant: CapGrant::Scopes(vec!["a.test".into()]),
            },
            CapFlag {
                key: "Http".into(),
                grant: CapGrant::Scopes(vec!["b.test".into()]),
            },
            CapFlag {
                key: "Net".into(),
                grant: CapGrant::All,
            },
            CapFlag {
                key: "Net".into(),
                grant: CapGrant::Deny,
            },
            CapFlag {
                key: "Net".into(),
                grant: CapGrant::All,
            },
            CapFlag {
                key: "Env".into(),
                grant: CapGrant::All,
            },
            CapFlag {
                key: "Env".into(),
                grant: CapGrant::Scopes(vec!["FOO".into()]),
            },
        ])
        .expect("grants");
        assert_eq!(
            grants.limit("Http"),
            Some(&Limit::Entries(vec!["a.test".into(), "b.test".into()]))
        );
        assert_eq!(grants.limit("Net"), Some(&Limit::Deny));
        assert_eq!(grants.limit("Env"), None);
    }
}
