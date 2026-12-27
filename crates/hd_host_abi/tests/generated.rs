//! What the hd generators write (`selfhost/src/host_abi`), given to the
//! programs that read it: the C header to the system C compiler, and the
//! JavaScript glue to Node. The generators' own tests compare their text.

use std::io::Write as _;
use std::process::Stdio;

use hd_host_abi::c::{Method as CMethod, Num, Param, Ret, Table, encode};
use hd_host_abi::schema::{Contract, Field, Identity, Interface, Method, Value, Variant};
use sample::sample;

#[path = "support/sample.rs"]
mod sample;

fn disk() -> Table {
    Table {
        module: "hd:pkg:00".into(),
        trait_name: "Disk".into(),
        handle: false,
        methods: vec![
            CMethod {
                name: "write".into(),
                params: vec![
                    ("path".into(), Param::Str),
                    (
                        "data".into(),
                        Param::List {
                            num: Num::U8,
                            mutable: false,
                        },
                    ),
                    (
                        "at".into(),
                        Param::Ref {
                            num: Num::U64,
                            mutable: true,
                        },
                    ),
                ],
                result: Ret::Num(Num::I32),
                suspends: false,
            },
            CMethod {
                name: "read".into(),
                params: vec![
                    ("ms".into(), Param::Num(Num::F64)),
                    ("on".into(), Param::Bool),
                ],
                result: Ret::Result(Box::new(Ret::Bytes)),
                suspends: true,
            },
            CMethod {
                name: "close".into(),
                params: Vec::new(),
                result: Ret::Void,
                suspends: false,
            },
        ],
    }
}

/// A table whose names are C keywords, clash with the table's own
/// fields or slot parameters, or are not ASCII.
fn awkward() -> Table {
    Table {
        module: "hd:pkg:01".into(),
        trait_name: "Dätä".into(),
        handle: false,
        methods: vec![
            CMethod {
                name: "default".into(),
                params: vec![
                    (
                        "int".into(),
                        Param::List {
                            num: Num::I16,
                            mutable: true,
                        },
                    ),
                    ("int_len".into(), Param::Num(Num::Usize)),
                    ("self".into(), Param::Bool),
                    ("ünï".into(), Param::Num(Num::I8)),
                ],
                result: Ret::Bool,
                suspends: false,
            },
            CMethod {
                name: "create".into(),
                params: vec![("token".into(), Param::Num(Num::U16))],
                result: Ret::Num(Num::F32),
                suspends: true,
            },
            CMethod {
                name: "create_abort".into(),
                params: Vec::new(),
                result: Ret::Void,
                suspends: false,
            },
        ],
    }
}

/// `cli.host.c.header`: the same tables give the same bytes, and the
/// header compiles with the system C compiler under `-Werror`, beside a
/// library that fills each table and exports its entry symbol.
#[test]
fn a_generated_header_compiles_and_a_library_fills_its_tables() {
    let traits = [("main.Disk", "hd_disk"), ("main.Dätä", "hd_disk")];
    let tables = encode(&[disk(), awkward()]);
    let mut stage = hd_stages::testing::host_abi();
    let mut header = || {
        stage
            .c_header("disk-sdk", &traits, &tables)
            .expect("a header")
    };
    let text = header();
    assert_eq!(text, header());
    assert!(text.contains("const hd_Disk *hd_disk_Disk(void);"));
    assert!(text.contains("    int32_t (*write)(void *self, const uint8_t *path, size_t path_len, const uint8_t *data, size_t data_len, uint64_t *at);"));
    assert!(text.contains("    void (*read)(void *self, hd_token token, double ms, bool on);"));
    assert!(text.contains("    void (*read_abort)(void *self, hd_token token, bool completed);"));
    let library = r#"
#include "disk-sdk.h"

static int state;

static void *create(void) { return &state; }
static void destroy(void *self) { (void)self; }

static int32_t disk_write(void *self, const uint8_t *path, size_t path_len,
                      const uint8_t *data, size_t data_len, uint64_t *at) {
(void)self; (void)path; (void)data;
*at += 1;
return (int32_t)(path_len + data_len);
}
static void disk_read(void *self, hd_token token, double ms, bool on) {
(void)self; (void)ms;
static const uint8_t bytes[1] = {7};
if (on) { hd_complete_bytes(token, bytes, 1); } else { hd_complete_error(token, -1); }
}
static void disk_read_abort(void *self, hd_token token, bool completed) {
(void)self; (void)token; (void)completed;
}
static void disk_close(void *self) { (void)self; }

static const hd_Disk disk = {
HD_HOST_ABI_VERSION, HD_CONTRACT_HASH_hd_disk_Disk, create, destroy,
disk_write, disk_read, disk_read_abort, disk_close,
};
const hd_Disk *hd_disk_Disk(void) { return &disk; }

static bool odd_default(void *self, int16_t *int_, size_t int_len, size_t int_len_,
                    bool self_, int8_t ünï) {
(void)self; (void)self_; (void)ünï;
if (int_len > 0) { int_[0] = (int16_t)int_len_; }
return true;
}
static void odd_create(void *self, hd_token token, uint16_t token_) {
(void)self;
hd_complete_f64(token, token_);
}
static void odd_create_abort(void *self, hd_token token, bool completed) {
(void)self; (void)token; (void)completed;
}
static void odd_create_abort_(void *self) { (void)self; }

static const hd_Dätä odd = {
HD_HOST_ABI_VERSION, HD_CONTRACT_HASH_hd_disk_Dätä, create, destroy,
odd_default, odd_create, odd_create_abort, odd_create_abort_,
};
const hd_Dätä *hd_disk_Dätä(void) { return &odd; }
"#;
    let dir = std::env::temp_dir().join(format!("hd-c-header-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("disk-sdk.h"), &text).unwrap();
    std::fs::write(dir.join("disk.c"), library).unwrap();
    // cost: one C compiler process for this test's one source file.
    let mut command =
        std::process::Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()));
    command
        .current_dir(&dir)
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-pedantic",
            "-c",
            "disk.c",
            "-o",
            "disk.o",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // cost: one C compiler start; output draining occurs outside the lock.
    let out = hd_base::process::synchronized(|| command.spawn())
        .and_then(std::process::Child::wait_with_output)
        .expect("the system C compiler, `cc` or $CC");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}\n{text}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn generated_module_is_executable_data_safe_and_signature_specific() {
    let mut c = sample();
    // Raw names cannot inject module code, alter prototypes, or break strings.
    c.interfaces[0].methods[0].name = "__proto__\"\\\n\u{2028}".into();
    let glue = hd_stages::testing::host_abi()
        .javascript(&c.encode(), &encode(&[]))
        .expect("glue");
    let script = format!(
        r"
const exports = await import('data:text/javascript,' + encodeURIComponent({:?}));
const {{ bind, contract, abiVersion, interfaces }} = exports;
if ('defineProvider' in exports) throw Error('provider selector API remains');
const implementation = {{ echo() {{}} }};
const implementations = new Map([[interfaces[0].module, implementation]]);
contract.fill(0);
for (const bad of [[], new Map(), new Map([['missing', implementation]])]) {{
  let refused = false;
  try {{ bind({{}}, bad); }} catch {{ refused = true; }}
  if (!refused) throw Error('invalid implementation map accepted');
}}
let called = 0;
const runtime = new Proxy({{
  bind(bytes, interfaces, providers) {{
if (abiVersion !== 2 || bytes.length !== contract.length) throw Error('wrong ABI');
if (interfaces[0].methods[0].name !== {:?}) throw Error('name changed');
if (interfaces[0].methods[0].wait !== 'may' || interfaces[1].methods[0].wait !== 'never') throw Error('wait changed');
if (interfaces[0].methods[0].params.length !== 14) throw Error('parameters changed');
if (interfaces[0].methods[0].params[2] !== 'int:64,true') throw Error('integer type changed');
if (interfaces[0].methods[0].params[11] !== 'record:text,str') throw Error('record fields lost');
if (bytes[0] !== 2 || providers.length !== 1) throw Error('contract or provider count changed');
const provider = providers[0];
if (provider.implementation !== implementation || provider.identity !== exports.interfaces[0].identity) throw Error('plain provider identity lost');
if (!Object.isFrozen(provider) || !Object.isFrozen(provider.identity)) throw Error('mutable identity');
if (provider.contract[0] !== 2) throw Error('exported bytes altered registration');
called++;
return interfaces;
  }}
}}, {{ get(o, k) {{ return k in o ? o[k] : ['unit','bool','char','f32','f64','str','bytes','json'].includes(k) ? k : (...xs) => k + ':' + xs.flat(Infinity).join(','); }} }});
bind(runtime, implementations);
if (called !== 1) throw Error('binding missing');
console.log('generated glue ok');
",
        glue, c.interfaces[0].methods[0].name
    );
    let mut command = std::process::Command::new("node");
    command
        .args(["--input-type=module"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // cost: one Node process for the fixed adapter test.
    let mut child =
        hd_base::process::synchronized(|| command.spawn()).expect("Node for JS adapter tests");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"generated glue ok\n");
}
