//! A call whose results a function returns at once leaves as a jump, where its
//! arguments have room, and gives what a call would have given everywhere.

#![cfg(engine_supported)]

use wasm_encoder::{
    CodeSection, ConstExpr, ElementSection, Elements, ExportKind, ExportSection, Function,
    FunctionSection, Ieee32, Ieee64, Instruction as I, Module, RefType, TableSection, TableType,
    TypeSection, ValType,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Body = Vec<I<'static>>;

/// A module of functions, each with its own type and in the table at its own
/// index, whose last is `run`.
fn module(functions: &[(Vec<ValType>, Vec<ValType>, Body)]) -> Vec<u8> {
    let count = u32::try_from(functions.len()).expect("a small module");
    let mut types = TypeSection::new();
    let mut declared = FunctionSection::new();
    let mut code = CodeSection::new();
    for (index, (params, results, body)) in functions.iter().enumerate() {
        types
            .ty()
            .function(params.iter().copied(), results.iter().copied());
        declared.function(u32::try_from(index).expect("a small module"));
        let mut function = Function::new([(1, ValType::I64)]);
        for instruction in body {
            function.instruction(instruction);
        }
        function.instruction(&I::End);
        code.function(&function);
    }
    let mut tables = TableSection::new();
    tables.table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: u64::from(count),
        maximum: None,
        shared: false,
    });
    let mut elements = ElementSection::new();
    let all: Vec<u32> = (0..count).collect();
    elements.active(
        None,
        &ConstExpr::i32_const(0),
        Elements::Functions(all.into()),
    );
    let mut exports = ExportSection::new();
    exports.export("run", ExportKind::Func, count - 1);
    let mut module = Module::new();
    module.section(&types).section(&declared).section(&tables);
    module.section(&exports).section(&elements).section(&code);
    module.finish()
}

fn run(wasm: &[u8], argument: i64) -> Result<i64> {
    let engine = hd_engine::Engine::default();
    let compiled = hd_engine::Module::new(&engine, wasm)?;
    let mut store = hd_engine::Store::new(&engine, ());
    let instance = hd_engine::Linker::new(&engine).instantiate(&mut store, &compiled)?;
    let run = instance.get_typed_func::<i64, i64>(&mut store, "run")?;
    Ok(run.call(&mut store, argument)?)
}

/// Two functions that call each other as often as the first argument says,
/// directly or through the table, with `more` arguments that they turn round.
/// A stack holds a small part of so many calls.
#[test]
fn functions_that_leave_by_calls_take_no_stack() -> Result<()> {
    for more in [0u32, 3, 12] {
        for indirect in [false, true] {
            let params = vec![ValType::I64; more as usize + 2];
            let results = vec![ValType::I64];
            let each = |other: u32| {
                let mut body = vec![I::LocalGet(0), I::I64Eqz];
                body.push(I::If(wasm_encoder::BlockType::Result(ValType::I64)));
                body.push(I::LocalGet(1));
                for k in 0..more {
                    body.extend([I::I64Const(3), I::I64Mul, I::LocalGet(k + 2), I::I64Add]);
                }
                body.extend([I::Else, I::LocalGet(0), I::I64Const(1), I::I64Sub]);
                body.extend([I::LocalGet(1), I::I64Const(i64::from(other) + 1), I::I64Add]);
                for k in 0..more {
                    body.push(I::LocalGet((k + 1) % more + 2));
                }
                if indirect {
                    body.push(I::I32Const(i32::try_from(other).expect("a small index")));
                    body.push(I::ReturnCallIndirect {
                        type_index: other,
                        table_index: 0,
                    });
                } else {
                    body.push(I::ReturnCall(other));
                }
                body.push(I::End);
                body
            };
            let mut start = vec![I::LocalGet(0), I::I64Const(0)];
            for k in 0..more {
                start.push(I::I64Const(i64::from(k) * 7 + 1));
            }
            start.push(I::Call(0));
            let wasm = module(&[
                (params.clone(), results.clone(), each(1)),
                (params, results.clone(), each(0)),
                (vec![ValType::I64], results, start),
            ]);
            let calls = 3_000_001;
            let mut expected = (calls + 1) / 2 * 2 + calls / 2;
            for k in 0..i64::from(more) {
                expected = expected * 3 + (k + calls) % i64::from(more) * 7 + 1;
            }
            assert_eq!(run(&wasm, calls)?, expected, "{more} {indirect}");
        }
    }
    Ok(())
}

/// The next of some numbers that look random.
fn next(state: &mut u64) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    usize::try_from(*state >> 40).expect("24 bits")
}

fn constant(ty: ValType, value: i64) -> I<'static> {
    let small = i32::try_from(value).expect("a small number");
    match ty {
        ValType::I32 => I::I32Const(small),
        ValType::I64 => I::I64Const(value),
        ValType::F32 => I::F32Const(Ieee32::from(f32::from(
            i16::try_from(small).expect("a small number"),
        ))),
        ValType::F64 => I::F64Const(Ieee64::from(f64::from(small))),
        _ => I::V128Const(i128::from(value)),
    }
}

/// `value` of type `ty` as an i64.
fn as_i64(ty: ValType) -> Body {
    match ty {
        ValType::I32 => vec![I::I64ExtendI32S],
        ValType::I64 => vec![],
        ValType::F32 => vec![I::I64TruncF32S],
        ValType::F64 => vec![I::I64TruncF64S],
        _ => vec![I::I64x2ExtractLane(0)],
    }
}

/// Chains of functions of any types, each with some of the arguments of the
/// one before in other places, and results in registers and beyond them. Half
/// of them call another function first, so that they keep values across it.
#[test]
fn a_chain_of_calls_gives_every_argument_and_result() -> Result<()> {
    const TYPES: [ValType; 5] = [
        ValType::I32,
        ValType::I64,
        ValType::F32,
        ValType::F64,
        ValType::V128,
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d;
    for round in 0..200 {
        let results: Vec<ValType> = (0..=next(&mut seed) % 7)
            .map(|_| TYPES[next(&mut seed) % 5])
            .collect();
        let mut functions = Vec::new();
        // The last of the chain is first in the module: it folds its arguments
        // into one number, and returns that and constants.
        let count = 6;
        let types: Vec<Vec<ValType>> = (0..count)
            .map(|_| {
                (0..=next(&mut seed) % 24)
                    .map(|_| TYPES[next(&mut seed) % 5])
                    .collect()
            })
            .collect();
        let local = |k: usize| I::LocalGet(u32::try_from(k).expect("a small index"));
        let mut body = vec![I::I64Const(0)];
        for (k, ty) in types[0].iter().enumerate() {
            body.extend([I::I64Const(31), I::I64Mul, local(k)]);
            body.extend(as_i64(*ty));
            body.push(I::I64Add);
        }
        body.push(I::LocalSet(u32::try_from(types[0].len())?));
        let mut first = results.clone();
        first.insert(0, ValType::I64);
        body.push(local(types[0].len()));
        for (k, ty) in results.iter().enumerate() {
            body.push(constant(*ty, i64::try_from(k)? + 5));
        }
        functions.push((types[0].clone(), first.clone(), body));
        // The values that the start gives, then what each function makes of
        // them: an argument of its own of the same type, or a constant.
        let start: Vec<i64> = types[count - 1]
            .iter()
            .map(|_| i64::try_from(next(&mut seed) % 9000).expect("a small number"))
            .collect();
        let mut given: Vec<Vec<I<'static>>> = Vec::new();
        let mut from: Vec<Vec<std::result::Result<usize, i64>>> = Vec::new();
        for at in 1..count {
            let choices: Vec<_> = types[at - 1]
                .iter()
                .map(|ty| {
                    let same: Vec<usize> = (0..types[at].len())
                        .filter(|k| types[at][*k] == *ty)
                        .collect();
                    if same.is_empty() || next(&mut seed).is_multiple_of(8) {
                        Err(i64::try_from(next(&mut seed) % 9000).expect("a small number"))
                    } else {
                        Ok(same[next(&mut seed) % same.len()])
                    }
                })
                .collect();
            given.push(
                choices
                    .iter()
                    .zip(&types[at - 1])
                    .map(|(choice, ty)| match choice {
                        Ok(k) => local(*k),
                        Err(value) => constant(*ty, *value),
                    })
                    .collect(),
            );
            from.push(choices);
        }
        for at in 1..count {
            let mut body = Vec::new();
            if next(&mut seed).is_multiple_of(2) {
                // The fold of constants, of which nothing is used.
                body.extend(types[0].iter().map(|ty| constant(*ty, 1)));
                body.push(I::Call(0));
                body.extend(first.iter().map(|_| I::Drop));
            }
            body.extend(given[at - 1].clone());
            let callee = u32::try_from(at - 1)?;
            if next(&mut seed).is_multiple_of(2) {
                body.push(I::I32Const(i32::try_from(at)? - 1));
                body.push(I::ReturnCallIndirect {
                    type_index: callee,
                    table_index: 0,
                });
            } else {
                body.push(I::ReturnCall(callee));
            }
            functions.push((types[at].clone(), first.clone(), body));
        }
        let mut body: Body = types[count - 1]
            .iter()
            .zip(&start)
            .map(|(ty, value)| constant(*ty, *value))
            .collect();
        body.push(I::Call(u32::try_from(count)? - 1));
        body.extend([I::I64Const(0), I::LocalSet(1)]);
        for ty in results.iter().rev() {
            body.extend(as_i64(*ty));
            body.extend([I::LocalGet(1), I::I64Const(7), I::I64Mul, I::I64Add]);
            body.push(I::LocalSet(1));
        }
        body.extend([I::LocalGet(1), I::I64Add]);
        functions.push((vec![ValType::I64], vec![ValType::I64], body));

        let mut values = start;
        for choices in from.iter().rev() {
            values = choices
                .iter()
                .map(|choice| choice.map_or_else(|value| value, |k| values[k]))
                .collect();
        }
        let folded = values
            .iter()
            .fold(0i64, |all, value| all.wrapping_mul(31).wrapping_add(*value));
        let rest = (0..results.len())
            .rev()
            .try_fold(0i64, |all, k| i64::try_from(k).map(|k| all * 7 + k + 5))?;
        assert_eq!(
            run(&module(&functions), 0)?,
            folded.wrapping_add(rest),
            "round {round}: {types:?} {results:?}"
        );
    }
    Ok(())
}
