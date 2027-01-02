//! Which functions had called which when code stopped.
#![allow(unsafe_code)]

use crate::code::{Module, module_at};
use crate::store::{Core, StoreContextMut};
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

/// Where a frame is: its instruction, stack pointer, and architecture unwind
/// state (`fp`/`lr` on ARM64; zero on x86-64).
#[derive(Clone, Copy)]
#[allow(dead_code)] // `fp` and `lr` are read by ARM64 unwinding; x86-64 unwinds via `stack`.
pub(crate) struct At {
    pub pc: usize,
    pub stack: usize,
    pub fp: usize,
    pub lr: usize,
}

/// The stack of code that stopped, to read frames from.
pub(crate) struct Stack {
    low: usize,
    high: usize,
}

impl Stack {
    pub(crate) fn read(&self, at: usize) -> Option<usize> {
        let inside = self.low <= at && at + 8 <= self.high && at.is_multiple_of(8);
        // SAFETY: the word is on the stack of code that does not run now. The
        // guard below is never read: a frame in it did not come to write.
        inside.then(|| unsafe { (at as *const usize).read() })
    }
}

impl<T: 'static> StoreContextMut<'_, T> {
    /// The functions that run now, whose code left to call the host.
    #[must_use]
    pub fn trace(&self) -> WasmBacktrace {
        self.0.core.trace_call()
    }
}

impl Core {
    /// The frames of the code that left to call the host.
    pub(crate) fn trace_call(&self) -> WasmBacktrace {
        let code = self.activation.code;
        let stack = self.readable();
        self.trace(crate::arch::trace_call_at(code, &stack))
    }

    /// The frames of the code that trapped.
    pub(crate) fn trace_trap(&self) -> WasmBacktrace {
        let Activation {
            pc, stack, fp, lr, ..
        } = *self.activation;
        self.trace(Some(At { pc, stack, fp, lr }))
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
        // A body that is instead of a call takes no frame of the stack.
        let mut taken = 0;
        while let Some(at) = next
            && taken < most
        {
            taken += 1;
            let module = module_at(at.pc);
            let place = module
                .as_ref()
                .and_then(|module| Some((module.clone(), module.0.place(at.pc)?)));
            next = match &module {
                Some(module) => crate::arch::caller(&stack, at, module),
                None if top => crate::arch::from_c(&stack, at),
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
        WasmBacktrace { frames }
    }
}
