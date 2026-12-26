#![forbid(unsafe_code)]

pub mod columns;
pub mod format_spec;
mod green;
pub mod highlight;
mod names;
mod parse;
mod skim;
mod texts;
mod tokens;
pub mod work;

pub use green::*;
pub use names::{function_names, top_level_names, top_level_names_from_tokens};
pub use parse::{Parse, Parser, UseInsertion, install_parser, parse};
pub use skim::{EntryFacts, FileSkim, UseShape};
pub use texts::{Ask, Lexer, install_lexer, lex, modules};
pub use tokens::{CommentKind, Lexed, LineFlags, TokenBuf, TokenKind, keyword};
