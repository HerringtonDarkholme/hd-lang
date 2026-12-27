#![forbid(unsafe_code)]

pub mod columns;
mod skim;
mod texts;
pub mod work;

pub use skim::{FileSkim, UseShape};
pub use texts::{Ask, Lexer, Names, install_lexer, modules, names, reports};
