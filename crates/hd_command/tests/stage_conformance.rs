//! The specification's conformance suite with ported stages in place of the
//! Rust ones (#3384): the judge of a stage is that programs behave as the
//! specification says, not that its output equals the Rust stage's.
//!
//! ```sh
//! HD_SELFHOST=opt HD_CONFORMANCE_ONLY=ref. HD_CONFORMANCE_ENGINE=wasmtime-only \
//!     cargo test -p hd_command --features stage-conformance --test stage_conformance
//! ```
//!
//! The selection, engine, pipeline and checked-mode variables are the
//! suite's own (`hd_driver/tests/conformance.rs`). It prints how many jobs
//! the stage took and why it declined others: a pass says nothing of a body
//! that the Rust passes took. Without `HD_SELFHOST` it does nothing.
use hd_base::work::{Counter, start, totals};

#[allow(dead_code, unused_imports)]
#[path = "../../hd_driver/tests/conformance.rs"]
mod conformance;

fn main() {
    // The process cases run this executable with `--help` as their child.
    // Without an answer of its own, each child would judge the suite again.
    if std::env::args().skip(1).any(|arg| arg == "--help") {
        println!("Judges the ported stages named by HD_SELFHOST with the conformance suite.");
        return;
    }
    if std::env::var_os("HD_SELFHOST").is_none_or(|stages| stages.is_empty()) {
        println!("no HD_SELFHOST: nothing to judge");
        return;
    }
    hd_command::install_stages().expect("the ported stages");
    start();
    let judged = std::panic::catch_unwind(conformance::judge_the_suite);
    let of = |counter: Counter| {
        (totals().into_iter())
            .find(|(name, _)| *name == counter.name())
            .map_or(0, |(_, n)| n)
    };
    println!(
        "stages: {} calls, {} declined",
        of(Counter::StageCalls),
        of(Counter::StageDeclined)
    );
    for (why, n) in hd_driver::opt_stage::declined() {
        println!("  {n} declined: {why}");
    }
    if let Err(why) = judged {
        std::panic::resume_unwind(why);
    }
}
