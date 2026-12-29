//! Which functions had called which when code stopped.
#![allow(unsafe_code)]

use crate::code::{Module, Return, module_at};
use crate::store::Core;
use crate::switch::Activation;

/// The functions that ran when code stopped, the innermost first.
#[derive(Clone, Debug)]
pub struct WasmBacktrace {
    frames: Vec<FrameInfo>,
}

#[derive(Clone, Debug)]
pub struct FrameInfo {
    module: Module,
    func: u32,
    offset: Option<u32>,
}

impl WasmBacktrace {
    #[must_use]
    pub fn frames(&self) -> &[FrameInfo] {
        &self.frames
    }
}

impl FrameInfo {
    #[must_use]
    pub fn module(&self) -> &Module {
        &self.module
    }

    #[must_use]
    pub fn func_index(&self) -> u32 {
        self.func
    }

    /// Where the instruction is in the Wasm.
    #[must_use]
    pub fn module_offset(&self) -> Option<usize> {
        self.offset.map(|offset| offset as usize)
    }
}

impl std::fmt::Display for WasmBacktrace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "error while executing at wasm backtrace:")?;
        for (k, frame) in self.frames.iter().enumerate() {
            write!(
                f,
                "\n  {k}: {:#x} - <wasm function {}>",
                frame.offset.unwrap_or(0),
                frame.func
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for WasmBacktrace {}

/// Where a frame is: its instruction, and the stack pointer there.
#[derive(Clone, Copy)]
struct At {
    pc: usize,
    stack: usize,
}

/// The stack of code that stopped, to read frames from.
struct Stack {
    low: usize,
    high: usize,
}

impl Stack {
    fn read(&self, at: usize) -> Option<usize> {
        let inside = self.low <= at && at + 8 <= self.high && at.is_multiple_of(8);
        // SAFETY: the word is on the stack of code that does not run now. The
        // guard below is never read: a frame in it did not come to write.
        inside.then(|| unsafe { (at as *const usize).read() })
    }
}

impl Core {
    /// The frames of the code that left to call the host.
    pub(crate) fn trace_call(&self) -> WasmBacktrace {
        // What `call_host` has pushed: r15 to rbx, rbp and its return address.
        let code = self.activation.code;
        let stack = self.readable();
        self.trace(stack.read(code + 48).map(|pc| At {
            pc: pc.wrapping_sub(1),
            stack: code + 56,
        }))
    }

    /// The frames of the code that trapped.
    pub(crate) fn trace_trap(&self) -> WasmBacktrace {
        let Activation { pc, stack, .. } = *self.activation;
        self.trace(Some(At { pc, stack }))
    }

    fn readable(&self) -> Stack {
        Stack {
            low: self.activation.low + crate::store::GUARD,
            high: self.activation.high,
        }
    }

    fn trace(&self, mut next: Option<At>) -> WasmBacktrace {
        let stack = self.readable();
        let most = self.engine.0.config.frames;
        let mut frames = Vec::new();
        let mut top = true;
        while let Some(at) = next
            && frames.len() < most
        {
            let module = module_at(at.pc);
            let place = module
                .as_ref()
                .and_then(|module| Some((module.clone(), module.0.place(at.pc)?)));
            next = match &module {
                Some(module) => caller(&stack, at, module),
                None if top => from_c(&stack, at),
                // What entered the code.
                None => None,
            };
            if let Some((module, place)) = place {
                let mut offset = place.offset;
                // The innermost body that is instead of a call, and out.
                while let Some((func, own, caller)) = offset.and_then(|at| module.0.inlined(at)) {
                    frames.push(FrameInfo {
                        module: module.clone(),
                        func,
                        offset: Some(own),
                    });
                    offset = Some(caller);
                }
                frames.push(FrameInfo {
                    module,
                    func: place.func,
                    offset,
                });
            }
            top = false;
        }
        frames.truncate(most);
        WasmBacktrace { frames }
    }
}

/// The caller of the code at `at`, whose return address is at `place`.
fn returned(stack: &Stack, place: usize) -> Option<At> {
    Some(At {
        pc: stack.read(place)?.wrapping_sub(1),
        stack: place + 8,
    })
}

/// The caller of a module's code.
fn caller(stack: &Stack, at: At, module: &Module) -> Option<At> {
    let mut code = match module.0.returns(at.pc)? {
        Return::Framed(size) => return returned(stack, at.stack + size as usize),
        Return::Unframed(from) => from,
    };
    // The stack may have ended while the function saved its registers: what
    // it has done of `push register` and `sub rsp, n` counts.
    let mut size = 0;
    while (code as usize) < at.pc {
        // SAFETY: code is mapped to read, and constants follow it.
        let next = unsafe { std::slice::from_raw_parts(code, 7) };
        let (length, more) = match *next {
            [0x53 | 0x55, ..] => (1, 8),
            [0x41, 0x54..=0x57, ..] => (2, 8),
            [0x48, 0x83, 0xEC, n, ..] => (4, usize::from(n)),
            [0x48, 0x81, 0xEC, a, b, c, d] => (7, u32::from_le_bytes([a, b, c, d]) as usize),
            _ => break,
        };
        // SAFETY: as above.
        code = unsafe { code.add(length) };
        size += more;
    }
    returned(stack, at.stack + size)
}

/// The caller of the C function that a builtin is, which has no frame of ours:
/// its return address is the first one of code on the stack.
fn from_c(stack: &Stack, at: At) -> Option<At> {
    (0..64).map(|k| at.stack + 8 * k).find_map(|place| {
        module_at(stack.read(place)?.wrapping_sub(1))?;
        returned(stack, place)
    })
}
