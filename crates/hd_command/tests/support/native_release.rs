//! Local release delivery fixtures. No external network or committed binaries.

use std::io::{BufRead as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::tree_sum::summary_hash;

pub struct Fixture {
    config: Value,
    bytes: Arc<[u8]>,
    checksum: String,
    changed_checksum: String,
    file: String,
    asset: String,
    url: String,
    base: String,
    requests: Arc<AtomicUsize>,
    stopped: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn word<'a>(config: &'a Value, key: &str) -> Result<&'a str, String> {
    config[key]
        .as_str()
        .ok_or_else(|| format!("native-release.json needs {key}"))
}

pub fn config(source: &Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(source.join("native-release.json")) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn filename(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.dll")
    } else if cfg!(target_vendor = "apple") {
        format!("lib{name}.dylib")
    } else {
        format!("lib{name}.so")
    }
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with(|c: char| c.is_ascii_digit())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn probe(config: &Value) -> Result<Arc<[u8]>, String> {
    static BUILT: OnceLock<Mutex<hd_base::HashMap<String, Arc<[u8]>>>> = OnceLock::new();
    let (library, name, method) = (
        word(config, "library")?,
        word(config, "trait")?,
        word(config, "method")?,
    );
    if ![library, name, method].into_iter().all(identifier) {
        return Err("native probe names must be C identifiers".to_owned());
    }
    let value = config["value"]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or("native probe value must be i32")?;
    let table = hd_host_abi::c::Table {
        module: String::new(),
        trait_name: name.to_owned(),
        handle: false,
        methods: vec![hd_host_abi::c::Method {
            name: method.to_owned(),
            params: vec![],
            result: hd_host_abi::c::Ret::Num(hd_host_abi::c::Num::I32),
            suspends: false,
        }],
    };
    let hash = format!("{:?}", table.hash());
    let abi = hd_host_abi::c::ABI_VERSION;
    let source = format!(
        r#"
use std::ffi::c_void;
#[repr(C)]
pub struct Probe {{
    abi_version: u32, contract_hash: [u8; 16],
    create: unsafe extern "C" fn() -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    read: unsafe extern "C" fn(*mut c_void) -> i32,
}}
unsafe extern "C" fn create() -> *mut c_void {{ Box::into_raw(Box::new({value}i32)).cast() }}
unsafe extern "C" fn destroy(p: *mut c_void) {{ drop(unsafe {{ Box::from_raw(p.cast::<i32>()) }}); }}
unsafe extern "C" fn read(p: *mut c_void) -> i32 {{ unsafe {{ *p.cast::<i32>() }} }}
static TABLE: Probe = Probe {{ abi_version: {abi}, contract_hash: {hash}, create, destroy, read }};
#[unsafe(export_name = "{library}_{name}")]
pub extern "C" fn entry() -> *const Probe {{ &TABLE }}
"#
    );
    let mut built = BUILT
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|e| e.to_string())?;
    if let Some(bytes) = built.get(&source) {
        return Ok(Arc::clone(bytes));
    }
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "native-release-probe");
    let file = scratch.path().join("probe.rs");
    std::fs::write(&file, &source).map_err(|e| e.to_string())?;
    let library = scratch.path().join(filename(library));
    // cost: one bounded local Rust build per distinct probe, shared by all cases.
    hd_testkit::cdylib::build(&file, &library);
    let bytes: Arc<[u8]> = std::fs::read(library).map_err(|e| e.to_string())?.into();
    built.insert(source, Arc::clone(&bytes));
    Ok(bytes)
}

impl Fixture {
    pub fn new(config: Value, dir: &Path) -> Result<Self, String> {
        let bytes = probe(&config)?;
        let checksum = format!("{:x}", Sha256::digest(&bytes));
        let library = word(&config, "library")?;
        let file = filename(library);
        let asset = format!("{}-{file}", env!("HD_TARGET_TRIPLE"));
        let repository = word(&config, "repository")?;
        let tag = word(&config, "tag")?.replace('/', "%2F");
        let url = format!("https://{repository}/releases/download/{tag}/{asset}");
        let route = format!(
            "/{}/releases/download/{tag}/{asset}",
            repository.strip_prefix("github.com/").unwrap_or(repository)
        );
        let sums_route = route
            .rsplit_once('/')
            .map(|(base, _)| format!("{base}/SHA256SUMS"))
            .ok_or("release route has no filename")?;
        let sums = if config["response"] == "hash-missing" {
            String::new()
        } else {
            format!("{checksum}  {asset}\n")
        } + &format!("{}  other-vendor-target-libprobe.so\n", "0".repeat(64));
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let base = format!("http://{address}");
        let requests = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let count = Arc::clone(&requests);
        let stop = Arc::clone(&stopped);
        let mut body = bytes.to_vec();
        let response = word(&config, "response")?.to_owned();
        if response == "mismatch"
            && let Some(byte) = body.first_mut()
        {
            *byte ^= 1;
        }
        let mut changed = bytes.to_vec();
        if let Some(byte) = changed.first_mut() {
            *byte ^= 1;
        }
        let changed_checksum = format!("{:x}", Sha256::digest(&changed));
        let changed_sums = format!("{changed_checksum}  {asset}\n");
        // cost: one case-owned server; each request reads its headers and writes
        // one response. Shutdown wakes accept; socket operations have deadlines.
        let thread = std::thread::spawn(move || {
            while let Ok((mut stream, _)) = listener.accept() {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut reader = std::io::BufReader::new(&stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
                let request = count.fetch_add(1, Ordering::Relaxed);
                loop {
                    line.clear();
                    if !matches!(reader.read_line(&mut line), Ok(n) if n > 0)
                        || line == "\r\n"
                        || line == "\n"
                    {
                        break;
                    }
                }
                drop(reader);
                let changed_release = response == "changed" && request >= 2;
                let (status, payload) = if path == sums_route && response != "no-checksums" {
                    (
                        "200 OK",
                        if changed_release {
                            changed_sums.as_bytes()
                        } else {
                            sums.as_bytes()
                        },
                    )
                } else if path == route && response != "missing" {
                    (
                        "200 OK",
                        if changed_release {
                            changed.as_slice()
                        } else {
                            body.as_slice()
                        },
                    )
                } else {
                    ("404 Not Found", &[][..])
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream
                    .write_all(head.as_bytes())
                    .and_then(|()| stream.write_all(payload));
            }
        });
        let fixture = Self {
            config,
            bytes,
            checksum,
            changed_checksum,
            file,
            asset,
            url,
            base,
            requests,
            stopped,
            thread: Some(thread),
        };
        fixture.expand_copied(dir)?;
        if let Some(local) = fixture.config["committed_path"].as_str() {
            let local = Path::new(local);
            if local
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err("committed_path must stay inside the case".to_owned());
            }
            let file = dir
                .join(local)
                .join("native")
                .join(env!("HD_TARGET_TRIPLE"))
                .join(&fixture.file);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(file, &fixture.bytes).map_err(|e| e.to_string())?;
        }
        Ok(fixture)
    }

    fn source(&self) -> Result<String, String> {
        let repo = word(&self.config, "repository")?;
        let tag = word(&self.config, "tag")?;
        let (prefix, tag) = tag
            .rsplit_once('/')
            .map_or(("", tag), |(prefix, tag)| (prefix, tag));
        let version = tag
            .strip_prefix('v')
            .ok_or("release fixture tag needs vVERSION")?;
        Ok(if prefix.is_empty() {
            format!("{repo}@{version}")
        } else {
            format!("{repo}/{prefix}@{version}")
        })
    }

    pub fn seed_source(&self, remotes: &Path, dir: &Path) -> Result<(), String> {
        if self.config["pin_source"] != true {
            return Ok(());
        }
        let source = self.source()?;
        let path = source
            .rsplit_once('@')
            .ok_or("fixture source has no version")?
            .0;
        // As `github.com/OWNER/REPO[/DIRECTORY]`.
        let parts: Vec<&str> = path.splitn(4, '/').collect();
        let (repository, directory) = match parts.as_slice() {
            [host, owner, name] => ([*host, owner, name].join("/"), ""),
            [host, owner, name, directory] => ([*host, owner, name].join("/"), *directory),
            _ => return Err(format!("fixture source `{path}` names no repository")),
        };
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(remotes.join(&repository))
                .args(args)
                .output()
                .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).into_owned());
            }
            Ok(output.stdout)
        };
        let root = format!("{}:{directory}", word(&self.config, "tag")?);
        let listed = git(&["ls-tree", "-r", "--name-only", "-z", &root])?;
        let listed = String::from_utf8(listed).map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        for path in listed.split_terminator('\0') {
            let at = format!("{}/{path}", root.trim_end_matches('/')).replace(":/", ":");
            files.push((path.to_owned(), git(&["show", &at])?));
        }
        let manifest = files.iter().find(|(path, _)| path == "hd.toml");
        let manifest = manifest.ok_or("fixture source tree is absent")?.clone();
        let text = format!(
            "{source} {}\n{source}/hd.toml {}\n",
            summary_hash(&files),
            summary_hash(&[manifest])
        );
        std::fs::write(dir.join("hd.sum"), text).map_err(|e| e.to_string())
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn expand(&self, text: &str) -> String {
        text.replace("@TARGET_TRIPLE@", env!("HD_TARGET_TRIPLE"))
            .replace("@C_LIBRARY@", &self.file)
            .replace("@NATIVE_SHA256@", &self.checksum)
    }

    fn expand_copied(&self, dir: &Path) -> Result<(), String> {
        let mut pending = vec![dir.to_owned()];
        // cost: one iterative pass over this small case's input files/bytes.
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                    pending.push(entry.path());
                } else {
                    let text = std::fs::read_to_string(entry.path()).map_err(|e| e.to_string())?;
                    let expanded = self.expand(&text);
                    if expanded != text {
                        std::fs::write(entry.path(), expanded).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn stream(&self, file: &Path) -> Result<Vec<u8>, String> {
        let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        let mut lines = text.split_inclusive('\n');
        let mut out = Vec::new();
        // cost: one pass over the fixture stream plus the substituted blob bytes.
        while let Some(line) = lines.next() {
            if let Some(marker) = line.trim_end().strip_prefix("data <<") {
                let mut data = String::new();
                let mut closed = false;
                for part in lines.by_ref() {
                    if part.trim_end() == marker {
                        closed = true;
                        break;
                    }
                    data.push_str(part);
                }
                if !closed {
                    return Err("unclosed fast-import data".to_owned());
                }
                let expanded = self.expand(&data);
                let body = if expanded.trim() == "@NATIVE_LIBRARY@" {
                    self.bytes.as_ref()
                } else {
                    expanded.as_bytes()
                };
                out.extend_from_slice(format!("data {}\n", body.len()).as_bytes());
                out.extend_from_slice(body);
                out.push(b'\n');
            } else {
                out.extend_from_slice(self.expand(line).as_bytes());
            }
        }
        Ok(out)
    }

    pub fn judge(
        &self,
        step: usize,
        dir: &Path,
        success: bool,
        stdout: &[u8],
        stderr: &[u8],
    ) -> Result<(), String> {
        let want = self.config["requests"]
            .get(step)
            .and_then(Value::as_u64)
            .ok_or("missing request-count expectation")?;
        let actual = self.requests.load(Ordering::Relaxed);
        if u64::try_from(actual).ok() != Some(want) {
            return Err(format!(
                "release HTTP requests: expected {want}, got {actual}"
            ));
        }
        if let Some(pinned) = self.config["pins"].get(step).and_then(Value::as_bool) {
            let text = match std::fs::read_to_string(dir.join("hd.sum")) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error.to_string()),
            };
            let pins: std::collections::BTreeMap<&str, &str> =
                text.lines().filter_map(|l| l.split_once(' ')).collect();
            let key = format!("{}/native/{}", self.source()?, self.asset);
            let expected = format!("sha256:{}", self.checksum);
            if pinned && pins.get(key.as_str()) != Some(&expected.as_str()) {
                return Err(format!(
                    "consumer hd.sum omitted original asset pin {key} {expected}"
                ));
            }
            if !pinned && pins.contains_key(key.as_str()) {
                return Err(format!("consumer hd.sum unexpectedly pinned {key}"));
            }
        }
        if !success {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(stdout),
                String::from_utf8_lossy(stderr)
            );
            if self.config["error_url"] == true && !text.contains(&self.url) {
                return Err(format!("diagnostic omitted {}", self.url));
            }
            if self.config["error_asset"] == true && !text.contains(&self.asset) {
                return Err(format!("diagnostic omitted {}", self.asset));
            }
            if self.config["error_hashes"] == true {
                for hash in [&self.checksum, &self.changed_checksum] {
                    if !text.contains(&format!("sha256:{hash}")) {
                        return Err(format!("diagnostic omitted sha256:{hash}"));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
        let address = self
            .base
            .strip_prefix("http://")
            .and_then(|s| s.parse().ok());
        if let Some(address) = address {
            let _ = TcpStream::connect_timeout(&address, Duration::from_secs(1));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
