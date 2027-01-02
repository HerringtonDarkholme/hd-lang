//! A test case's side of `hd test`, apart from the engine's stores: what one run
//! of its body tells and asks the program `hd` (`body.rs`), and the `TestRunner`
//! and `TestExecution` imports over it (`provider.rs`). The program has every
//! other state of the cases, and `test_engine` the instances.

mod body;
pub(crate) mod provider;
pub mod serving;

pub(crate) use body::{Cases, Next, Outcome};
pub use body::{State, Talk, TestCase};
