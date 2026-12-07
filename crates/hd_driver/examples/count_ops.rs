//! Compile the named programs for the checked operation-count gate.
//! ```sh
//! cargo run -p hd_driver --example count_ops -- target/count-ops/modules bench/programs/closures/main.hd
//! ```
use hd_driver::{BuildProfile, Goal, OptLevel, Packages};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let directory = std::path::PathBuf::from(arguments.next().expect("output directory"));
    std::fs::create_dir_all(&directory).expect("create count modules directory");
    let store = hd_cache::MemoryStore::default();
    for (index, program) in arguments.enumerate() {
        let sources =
            hd_testkit::benchmark_sources(std::path::Path::new(&program)).unwrap_or_else(|error| {
                eprintln!("{program}: {error}");
                std::process::exit(1)
            });
        let host = hd_testkit::serial_host(&sources, &store);
        let out = hd_driver::build_packages(
            &host,
            "counts",
            &Packages {
                checked: true,
                level: OptLevel::Optimized,
                build_profile: BuildProfile::Release,
                verify_own: true,
                ..Packages::default()
            },
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{program}: {}", out.render());
        let path = directory.join(format!("{index}.wasm"));
        std::fs::write(&path, out.wasm.expect("checked benchmark module"))
            .expect("write count module");
        println!("{program}\t{}", path.display());
    }
}
