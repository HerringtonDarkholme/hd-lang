//! Compiles modules and says how long that took.
use hd_engine::{Config, Engine, Module};
fn main() {
    let mut config = Config::new();
    config.parallel_compilation(std::env::var("ONE").is_err());
    let engine = Engine::new(&config).unwrap();
    for path in std::env::args().skip(1) {
        let wasm = std::fs::read(&path).unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            match Module::new(&engine, &wasm) {
                Ok(m) => println!("{path}: {} Wasm bytes, {:?} {:?}", wasm.len(), m.image_range(), t.elapsed()),
                Err(e) => println!("{path}: {e}"),
            }
        }
    }
}
