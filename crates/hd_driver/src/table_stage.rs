//! What a program's emitter asks of the driver beside what its declarations say
//! (#3384): the bodies of the callees (`pkg.emit.asking`).
//!
//! Cost: one answer per distinct question.

use std::cell::RefCell;

use hd_base::wire::Reader;
use hd_types::Ty;
use hd_types::wire::Told;

use super::Env;
use super::collect_stage::Given;
use super::opt_answers::Question;
use super::opt_stage::Message;

/// What a callee's own body says to the emitter: whether it is a function's,
/// its parameters as its locals have them, which is what it counts by, and
/// what it does with those it may take by address ([`hd_tir::Body::taken`]).
pub(super) struct CalleeBody {
    pub(super) function: bool,
    pub(super) params: Vec<Ty>,
    pub(super) taken: Vec<u32>,
}

/// What a job about a link may ask of it.
pub(super) struct OfLink<'a> {
    /// What the body of an instance says to its callers, by its row, where
    /// the job makes units.
    pub(super) callee: Option<&'a dyn Fn(u32) -> Option<CalleeBody>>,
    pub(super) given: RefCell<Given>,
}

impl Env<'_> {
    /// The answer to `asked`, a question of a job about `link`: its
    /// tables, or its units (`pkg.emit.asking`).
    pub(super) fn link_answer(
        &self,
        asked: Question<'_>,
        told: &mut Told,
        link: &OfLink<'_>,
    ) -> Vec<u8> {
        let of_link = asked.kind.starts_with("t_") || asked.kind.starts_with("e_");
        if !of_link && !asked.kind.starts_with("c_") {
            return self.stated_answer(asked, told);
        }
        crate::work::stage_ask();
        // What it says of the link is no read: no kept result holds it.
        let answer = if of_link {
            self.table_answer(asked, told, link)
        } else {
            self.collect_answer(asked, told, &mut link.given.borrow_mut())
        };
        answer.unwrap_or_default()
    }

    /// The answer to `asked`, a question that only a job about a link asks;
    /// `None` for one that does not read.
    fn table_answer(
        &self,
        asked: Question<'_>,
        told: &mut Told,
        link: &OfLink<'_>,
    ) -> Option<Vec<u8>> {
        let r = &mut Reader::new(asked.bytes);
        self.read_told(r, told)?;
        let mut w = Message::new(told);
        match asked.kind {
            "e_callees" => {
                let of = link.callee?;
                let mut bodies = Vec::new();
                while !r.at_end() {
                    bodies.push(of(r.u32()));
                }
                self.rows(&mut w, |rows| {
                    for body in &bodies {
                        let Some(body) = body else {
                            rows.words.u8(0);
                            continue;
                        };
                        rows.words.u8(1 + u8::from(body.function));
                        rows.count(body.params.len());
                        body.params.iter().try_for_each(|&t| rows.ty(t))?;
                        rows.count(body.taken.len());
                        body.taken.iter().for_each(|&word| rows.words.u32(word));
                    }
                    Some(())
                })?;
            }
            _ => return None,
        }
        r.ok().then(|| w.stated())
    }
}
