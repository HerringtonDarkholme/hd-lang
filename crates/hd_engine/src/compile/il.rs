//! QBE's input, written as text.
//!
//! Every function of the emitter (`func.rs`) goes through the few methods of
//! [`Il`]: an instruction, a store, a call, a label, a jump. So a form that
//! needs no printing and parsing replaces this file alone.

use std::fmt::Write as _;

use crate::layout::Request;

/// The class of a temporary: 32 and 64 bits of an integer or a float. A
/// 128-bit vector is of class `D`, as hd's changes to QBE have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    W,
    L,
    S,
    D,
}

impl Class {
    pub fn letter(self) -> char {
        match self {
            Class::W => 'w',
            Class::L => 'l',
            Class::S => 's',
            Class::D => 'd',
        }
    }
}

/// An operand. A constant of a float's class is its bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    /// A temporary.
    Tmp(u32),
    Const(i64),
    /// The address of a function of the object file.
    Name(Name),
}

pub type Label = u32;

/// What a function is called in the object file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
    /// A function of the module, by its index in it: an import's is its stub.
    Func(u32),
    /// The code that calls a function of a type from the host, by the type's
    /// index.
    Entry(u32),
    /// The code that makes a [`Request`] of the engine.
    Request(Request),
}

/// The text of some functions.
#[derive(Default)]
pub struct Il {
    pub text: String,
}

impl Il {
    /// The start of a file.
    pub fn new() -> Il {
        Il {
            text: "dbgfile \"wasm\"\n".to_owned(),
        }
    }

    fn arg(&mut self, arg: Arg) {
        let _ = match arg {
            Arg::Tmp(t) => write!(self.text, "%t{t}"),
            Arg::Const(k) => write!(self.text, "{k}"),
            Arg::Name(name) => return self.name(name),
        };
    }

    /// A call of `f` and a digit returns a clean 32-bit value (`insclean` of
    /// vendor/qbe/hd.c).
    fn name(&mut self, name: Name) {
        let _ = match name {
            Name::Func(f) => write!(self.text, "$f{f}"),
            Name::Entry(t) => write!(self.text, "$e{t}"),
            Name::Request(request) => write!(self.text, "$r{}", request as u8),
        };
    }

    /// Opens a function, whose first block follows.
    pub fn begin(&mut self, name: Name, result: Option<Class>, params: &[(u32, Class)]) {
        self.text.push_str("export function ");
        if let Some(class) = result {
            self.text.push(class.letter());
            self.text.push(' ');
        }
        self.name(name);
        self.text.push('(');
        for (tmp, class) in params {
            let _ = write!(self.text, "{} %t{tmp}, ", class.letter());
        }
        self.text.push_str(") {\n@start\n");
    }

    pub fn end(&mut self) {
        self.text.push_str("}\n");
    }

    /// `to`, of `class`, is `op` of `args`.
    pub fn op(&mut self, to: u32, class: Class, op: &str, args: &[Arg]) {
        let _ = write!(self.text, "\t%t{to} ={} {op}", class.letter());
        for (i, arg) in args.iter().enumerate() {
            self.text.push_str(if i == 0 { " " } else { ", " });
            self.arg(*arg);
        }
        self.text.push('\n');
    }

    /// `op` stores `value` at `address`.
    pub fn store(&mut self, op: &str, value: Arg, address: Arg) {
        let _ = write!(self.text, "\t{op} ");
        self.arg(value);
        self.text.push_str(", ");
        self.arg(address);
        self.text.push('\n');
    }

    fn call_of(&mut self, callee: Arg, args: &[(Class, Arg)]) {
        self.text.push_str("call ");
        self.arg(callee);
        self.text.push('(');
        for (class, arg) in args {
            self.text.push(class.letter());
            self.text.push(' ');
            self.arg(*arg);
            self.text.push_str(", ");
        }
        self.text.push_str(")\n");
    }

    pub fn call(&mut self, to: Option<(u32, Class)>, callee: Arg, args: &[(Class, Arg)]) {
        self.text.push('\t');
        if let Some((to, class)) = to {
            let _ = write!(self.text, "%t{to} ={} ", class.letter());
        }
        self.call_of(callee, args);
    }

    /// `to` is `a` when control comes from the block `from_a`, or `b`.
    pub fn phi(&mut self, to: u32, class: Class, (from_a, a): (Label, Arg), (from_b, b): (Label, Arg)) {
        let _ = write!(self.text, "\t%t{to} ={} phi @b{from_a} ", class.letter());
        self.arg(a);
        let _ = write!(self.text, ", @b{from_b} ");
        self.arg(b);
        self.text.push('\n');
    }

    pub fn label(&mut self, label: Label) {
        let _ = writeln!(self.text, "@b{label}");
    }

    pub fn jmp(&mut self, to: Label) {
        let _ = writeln!(self.text, "\tjmp @b{to}");
    }

    pub fn jnz(&mut self, condition: Arg, yes: Label, no: Label) {
        self.text.push_str("\tjnz ");
        self.arg(condition);
        let _ = writeln!(self.text, ", @b{yes}, @b{no}");
    }

    pub fn ret(&mut self, value: Option<Arg>) {
        self.text.push_str("\tret");
        if let Some(value) = value {
            self.text.push(' ');
            self.arg(value);
        }
        self.text.push('\n');
    }

    /// Stops with the trap of an `unreachable`.
    pub fn hlt(&mut self) {
        self.text.push_str("\thlt\n");
    }

    /// The code that follows is of the instruction at `offset` of the module.
    pub fn at(&mut self, offset: u32) {
        let _ = writeln!(self.text, "\tdbgloc {offset}");
    }
}
