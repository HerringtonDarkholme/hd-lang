//! A profiler of the system finds each function of a module by its address,
//! with its name if the module has one for it.
#![cfg(target_os = "linux")]

use wasm_encoder::{
    CodeSection, Function, FunctionSection, Instruction as I, Module, NameMap, NameSection,
    TypeSection, ValType,
};

/// Two functions, of which the first is `shop.price`.
fn module() -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let mut functions = FunctionSection::new();
    let mut bodies = CodeSection::new();
    for _ in 0..2 {
        functions.function(0);
        let mut body = Function::new([]);
        body.instruction(&I::LocalGet(0)).instruction(&I::End);
        bodies.function(&body);
    }
    let mut price = NameMap::new();
    price.append(0, "shop.price");
    let mut names = NameSection::new();
    names.functions(&price);
    let mut module = Module::new();
    module.section(&types).section(&functions);
    module.section(&bodies).section(&names);
    module.finish()
}

/// The image keeps the names, so that one that is loaded has them too.
#[test]
fn a_perf_map_names_the_functions_of_a_loaded_image() {
    let engine = |profiler| {
        let mut config = hd_engine::Config::new();
        config.profiler(profiler);
        hd_engine::Engine::new(&config).expect("an engine")
    };
    let image = engine(None).precompile_module(&module()).expect("an image");
    let engine = engine(Some(hd_engine::Profiler::PerfMap));
    // SAFETY: the image was made above.
    #[allow(unsafe_code)]
    let module = unsafe { hd_engine::Module::deserialize(&engine, image) }.expect("a module");
    let path = format!("/tmp/perf-{}.map", std::process::id());
    let map = std::fs::read_to_string(&path).expect("the map");
    std::fs::remove_file(&path).expect("the map is this process's");
    let code = module.image_range();
    let code = code.start as usize..code.end as usize;
    let mut names = Vec::new();
    for line in map.lines() {
        let mut parts = line.splitn(3, ' ');
        let mut number = || usize::from_str_radix(parts.next().expect("a number"), 16);
        let (at, size) = (number().expect("hex"), number().expect("hex"));
        assert!(
            size > 0 && code.contains(&at) && at + size <= code.end,
            "{line}"
        );
        names.push(parts.next().expect("a name"));
    }
    for name in ["wasm[0]::function[0]::shop.price", "wasm[0]::function[1]"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
}
