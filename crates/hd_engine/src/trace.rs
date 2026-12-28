//! Which functions had called which when code stopped.
#![allow(unsafe_code)]

use crate::code::{Module, module_at};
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

/// Where a frame is: its instruction, and the stack and frame registers.
#[derive(Clone, Copy)]
struct At {
    pc: usize,
    frame: usize,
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
        self.trace(
            stack
                .read(code + 48)
                .zip(stack.read(code + 40))
                .map(|(pc, frame)| At {
                    pc: pc.wrapping_sub(1),
                    frame,
                    stack: code + 56,
                }),
        )
    }

    /// The frames of the code that trapped.
    pub(crate) fn trace_trap(&self) -> WasmBacktrace {
        let Activation {
            pc, frame, stack, ..
        } = *self.activation;
        self.trace(Some(At { pc, frame, stack }))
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
            next = match (&place, top) {
                (Some((_, place)), true) if !place.framed => {
                    outside(&stack, at, place.start as usize)
                }
                (None, true) if module.is_none() => from_c(&stack, at),
                _ => framed(&stack, at),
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

/// The caller of a function that has made its frame.
fn framed(stack: &Stack, at: At) -> Option<At> {
    // `enter` starts the chain with no frame.
    let pc = stack.read(at.frame.checked_add(8)?)?;
    Some(At {
        pc: pc.wrapping_sub(1),
        frame: stack.read(at.frame)?,
        stack: at.frame + 16,
    })
}

/// The caller of the C function that a builtin is, which has no frame of ours:
/// its return address is the first one of code on the stack.
fn from_c(stack: &Stack, at: At) -> Option<At> {
    (0..64).map(|k| at.stack + 8 * k).find_map(|place| {
        let pc = stack.read(place)?.wrapping_sub(1);
        module_at(pc)?;
        Some(At {
            pc,
            frame: at.frame,
            stack: place + 8,
        })
    })
}

/// The caller of the innermost function, which may have no frame, or not yet:
/// QBE makes none for a function that calls nothing, or for a path through one
/// that ends before it calls (`QBE_FRAMED` in `vendor/qbe/qbe.h`).
fn outside(stack: &Stack, at: At, start: usize) -> Option<At> {
    let mut code = start as *const u8;
    let mut take = |bytes: &[u8]| {
        // SAFETY: a function's code is mapped to read, and is longer than
        // its first instructions if they match.
        let same = unsafe { std::slice::from_raw_parts(code, bytes.len()) } == bytes;
        if same {
            // SAFETY: as above.
            code = unsafe { code.add(bytes.len()) };
        }
        same && (code as usize) <= at.pc
    };
    let returned = |stack_now: usize| {
        let pc = stack.read(stack_now)?;
        Some(At {
            pc: pc.wrapping_sub(1),
            frame: at.frame,
            stack: stack_now + 8,
        })
    };
    // push rbp; mov rbp, rsp
    if take(&[0x55]) {
        if at.pc >= start + 4 {
            return framed(stack, at);
        }
        return returned(at.stack + 8);
    }
    // sub rsp, n; then a push of each register that the function saves.
    let mut size = 0;
    // SAFETY: as above; the bytes of a function are followed by constants.
    let first = unsafe { std::slice::from_raw_parts(start as *const u8, 7) };
    match *first {
        [0x48, 0x83, 0xEC, n, ..] if take(&[0x48, 0x83, 0xEC, n]) => size += usize::from(n),
        [0x48, 0x81, 0xEC, a, b, c, d] if take(&[0x48, 0x81, 0xEC, a, b, c, d]) => {
            size += u32::from_le_bytes([a, b, c, d]) as usize;
        }
        _ => {}
    }
    loop {
        let pushed = take(&[0x53]) || (0x54..0x58).any(|register| take(&[0x41, register]));
        if !pushed {
            return returned(at.stack + size);
        }
        size += 8;
    }
}
