//! Compiles a module and says how long that took and how much code it is.
use hd_engine::compile::{Options, compile, read};
fn main() {
    for path in std::env::args().skip(1) {
        let wasm = std::fs::read(&path).unwrap();
        let t = std::time::Instant::now();
        let (meta, layout) = read(&wasm).unwrap();
        match compile(&wasm, &meta, &layout, Options { epochs: false, parallel: std::env::var("ONE").is_err() }) {
            Ok(code) => println!("{path}: {} Wasm bytes, {} of code, {} locs, {:?}", wasm.len(), code.image.len(), code.locs.len(), t.elapsed()),
            Err(e) => println!("{path}: {e}"),
        }
    }
}
