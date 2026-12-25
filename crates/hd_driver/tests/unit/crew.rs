//! The code stage's instances that share a link's work.

use std::sync::Arc;

use hd_driver::selfhost::{Front, Given, StageRunner, UnitColumns};
use hd_driver::testing::crew_answers;
use hd_syntax::columns::Syntax;

/// A code stage whose instances each answer a job with the bytes of it and
/// of the jobs before it, and gives one of `x` in the wrong column.
struct Echo;

struct Instance(Vec<u8>);

impl Front for Instance {
    fn run(
        &mut self,
        mut job: Vec<u8>,
        _: Given,
        _: &mut dyn FnMut(&[u8]) -> Vec<u8>,
    ) -> Result<Given, String> {
        let mut columns = Box::<UnitColumns>::default();
        assert_eq!(job.pop(), Some(3));
        self.0.extend(&job);
        columns[usize::from(job == b"x")] = Some(self.0.clone());
        Ok(Given::Unit(columns))
    }
}

impl StageRunner for Echo {
    fn syntax(&self, _: &Arc<str>) -> Result<Option<Syntax>, String> {
        Err("no parser".to_owned())
    }
    fn code(&self) -> Result<Box<dyn Front>, String> {
        Ok(Box::new(Instance(Vec::new())))
    }
    fn front(&self) -> Result<Box<dyn Front>, String> {
        self.code()
    }
    fn check(&self) -> Result<Box<dyn Front>, String> {
        self.code()
    }
    fn opt(&self, _: Vec<u8>) -> Result<Box<dyn Front>, String> {
        self.code()
    }
    fn tool(&self, _: hd_stages::Program) -> Result<Box<dyn Front>, String> {
        self.code()
    }
}

fn jobs(of: &[&[u8]]) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    w.len_of(of);
    for job in of {
        w.blob(job);
    }
    w.bytes
}

/// Each job goes to the member of its place, which keeps what the jobs
/// before gave it, and the answers come in that order.
#[test]
fn a_crew_answers_in_order_and_each_member_keeps_its_part() {
    let lists = [jobs(&[b"a", b"bb", b"c"]), jobs(&[b"1", b"2"])];
    assert_eq!(
        crew_answers(&Echo, 3, &lists),
        [Ok(b"abbc".to_vec()), Ok(b"a1bb2".to_vec())]
    );
}

#[test]
fn a_crew_refuses_other_forms_and_another_column() {
    let lists = [
        jobs(&[b"a", b"b"]),
        jobs(&[b"abc"])[..5].to_vec(),
        jobs(&[b"x"]),
    ];
    let answers = crew_answers(&Echo, 1, &lists);
    for (answer, part) in answers.iter().zip([
        "in another form",
        "in another form",
        "a column that is not its answer",
    ]) {
        let why = answer.as_ref().expect_err("no answer");
        assert!(why.contains(part), "{why}");
    }
}
