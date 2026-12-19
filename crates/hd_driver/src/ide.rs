//! Queries an editor asks of a checked run (`hd_lsp`, issue #3265): what a
//! name at a source offset refers to, which names are in scope there, and
//! which members a receiver has. They read the check entries a run keeps
//! with `CheckOutput::DiagnosticsAndPositions`, never the disk, and run no
//! checker again.
#![allow(unused_variables, reason = "#3265 skeleton: bodies are todo!()")]

use crate::Output;

/// What a name at a source offset refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The item or module it names.
    pub named: hd_resolve::Named,
    /// The span of the name itself, in the queried file.
    pub span: (u32, u32),
    /// Where the item is declared: the output file and its name's span;
    /// `None` for a built-in with no source.
    pub declaration: Option<(usize, u32, u32)>,
}

/// A member a receiver's type offers after `.`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    /// Its signature as `hd doc` prints it.
    pub signature: String,
    pub kind: MemberKind,
}

/// What kind of member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Field,
    Method,
}

impl Output {
    /// The reference at byte `offset` of output file `file`, if a name
    /// there resolves. Cost: a search of the file's checked module for the
    /// innermost span holding `offset`, logarithmic in its references.
    #[must_use]
    pub fn reference_at(&self, file: usize, offset: u32) -> Option<Reference> {
        // gap: #3265, the reference query's stage fills this in.
        todo!()
    }

    /// The names in scope at byte `offset` of output file `file`: the
    /// module's scope, then the locals of the enclosing bodies.
    #[must_use]
    pub fn names_at(&self, file: usize, offset: u32) -> Vec<(String, hd_resolve::Named)> {
        // gap: #3265, the reference query's stage fills this in.
        todo!()
    }

    /// The members of the receiver before the `.` at byte `offset` of
    /// output file `file`, from its checked type.
    #[must_use]
    pub fn members_at(&self, file: usize, offset: u32) -> Vec<Member> {
        // gap: #3265, the reference query's stage fills this in.
        todo!()
    }
}
