//! What `hd doc` shows for a declaration, from the documentation's stage
//! (`selfhost/src/doc/entry.hd`), an hd program which this crate cannot
//! run: its client gives the function that does.

use hd_stages::fields::{Answer, Job};

/// Gives the stage's answer to a job, or why it failed.
pub type Stage = Box<dyn FnMut(Vec<u8>) -> Result<Vec<u8>, String> + Send>;

/// An item's signature as written and its documentation's Markdown.
#[derive(Debug, PartialEq, Eq)]
pub struct ItemEntry {
    pub signature: String,
    pub doc: String,
}

/// The entry of the declaration at byte `offset` of a module's `text`: a
/// member's own line and doc comment, or a top-level item's, its members
/// included; private declarations count. None when no declaration holds
/// the offset.
///
/// cost: one parse of `text` and a walk of its top level.
///
/// # Errors
/// The stage failed.
pub fn entry_at(stage: &mut Stage, text: &str, offset: usize) -> Result<Option<ItemEntry>, String> {
    let mut job = Job::new("entry");
    job.text(text);
    job.number(offset);
    let answer = stage(job.finish())?;
    let mut texts = Answer::new(&answer).texts()?.into_iter();
    Ok(texts
        .next()
        .zip(texts.next())
        .map(|(signature, doc)| ItemEntry { signature, doc }))
}

/// A module's own lifecycle marks as Markdown, empty for none.
///
/// cost: one parse of `text`.
///
/// # Errors
/// The stage failed.
pub fn module_notices(stage: &mut Stage, text: &str) -> Result<String, String> {
    let mut job = Job::new("notices");
    job.text(text);
    let answer = stage(job.finish())?;
    Answer::new(&answer).text().map(str::to_owned)
}
