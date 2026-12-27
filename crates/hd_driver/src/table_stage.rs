//! What a program's emitter asks of the driver beside what its declarations say
//! (#3384): the bodies of the callees (`pkg.emit.asking`).
//!
//! Cost: one answer per distinct question.

use std::cell::RefCell;

use hd_base::wire::Reader;
use hd_types::wire::Told;

use super::Env;
use super::collect_stage::Given;
use super::opt_answers::Question;
use super::opt_stage::Message;

/// What a job about a link may ask of it.
pub(super) struct OfLink<'a> {
    /// The outline of an instance's body, by its row, where the job makes
    /// units.
    pub(super) callee: Option<&'a dyn Fn(u32) -> Option<&'a [u8]>>,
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
        if asked.kind != "e_callees" {
            return None;
        }
        let outline = link.callee?;
        let mut w = Message::new(told);
        while !r.at_end() {
            w.blob(outline(r.u32()).unwrap_or_default());
        }
        r.ok().then(|| w.stated())
    }
}
