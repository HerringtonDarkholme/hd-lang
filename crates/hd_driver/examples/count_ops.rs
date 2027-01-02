//! Compile the named programs for the checked operation-count gate.
//! ```sh
//! cargo run -p hd_driver --example count_ops -- target/count-ops/modules bench/programs/closures/main.hd
//! ```
use hd_testkit::stages::{Wanted, module};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let directory = std::path::PathBuf::from(arguments.next().expect("output directory"));
    std::fs::create_dir_all(&directory).expect("create count modules directory");
    for (index, program) in arguments.enumerate() {
        let files = hd_testkit::benchmark_files(program.as_ref()).unwrap_or_else(|error| {
            eprintln!("{program}: {error}");
            std::process::exit(1)
        });
        let files: Vec<_> = files.iter().map(|(p, text)| (&p[..], &text[..])).collect();
        let module = module(&Wanted {
            files: &files,
            build: "release checked",
            ..Wanted::default()
        });
        let path = directory.join(format!("{index}.wasm"));
        std::fs::write(&path, module).expect("write count module");
        println!("{program}\t{}", path.display());
    }
}
