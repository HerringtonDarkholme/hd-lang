//! The code stage's instances that share a link's work.

use hd_driver::selfhost::{Front, Given, StageRunner, UnitColumns};
use hd_driver::testing::crew_answers;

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
    fn code(&self) -> Result<Box<dyn Front>, String> {
        Ok(Box::new(Instance(Vec::new())))
    }
    fn front(&self) -> Result<Box<dyn Front>, String> {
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
    let holed: Vec<_> = of.iter().map(|job| (*job, &[][..])).collect();
    jobs_with_holes(&holed)
}

/// Each job with its holes: where it is, from where on in the request, and
/// how long.
fn jobs_with_holes(of: &[(&[u8], &[[u32; 3]])]) -> Vec<u8> {
    let mut w = hd_base::wire::Writer::default();
    w.len_of(of);
    for (job, holes) in of {
        w.blob(job);
        w.len_of(holes);
        for word in holes.iter().flatten() {
            w.u32(*word);
        }
    }
    w.bytes
}

/// Each job goes to the member of its place, which keeps what the jobs
/// before gave it, and the answers come in that order.
#[test]
fn a_crew_answers_in_order_and_each_member_keeps_its_part() {
    let lists = [jobs(&[b"a", b"bb", b"c"]), jobs(&[b"1", b"2"])];
    assert_eq!(
        crew_answers(&Echo, 3, b"", &lists),
        [Ok(b"abbc".to_vec()), Ok(b"a1bb2".to_vec())]
    );
}

#[test]
fn a_job_is_filled_from_the_request_before_its_member_has_it() {
    let lists = [
        jobs_with_holes(&[(b"ad", &[[1, 1, 2], [2, 4, 1]]), (b"x-", &[[0, 0, 0]])]),
        jobs_with_holes(&[(b"ad", &[[1, 4, 2]])]),
        jobs_with_holes(&[(b"ad", &[[3, 0, 1]])]),
        jobs_with_holes(&[(b"ad", &[[2, 0, 1], [1, 0, 1]])]),
    ];
    let mut answers = crew_answers(&Echo, 2, b"_bc_e", &lists).into_iter();
    assert_eq!(answers.next(), Some(Ok(b"abcdex-".to_vec())));
    for answer in answers {
        let why = answer.expect_err("a hole past the end, or before the last");
        assert!(why.contains("in another form"), "{why}");
    }
}

#[test]
fn a_crew_refuses_other_forms_and_another_column() {
    let lists = [
        jobs(&[b"a", b"b"]),
        jobs(&[b"abc"])[..5].to_vec(),
        jobs(&[b"x"]),
    ];
    let answers = crew_answers(&Echo, 1, b"", &lists);
    for (answer, part) in answers.iter().zip([
        "in another form",
        "in another form",
        "a column that is not its answer",
    ]) {
        let why = answer.as_ref().expect_err("no answer");
        assert!(why.contains(part), "{why}");
    }
}
