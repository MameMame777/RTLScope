//! SystemVerilog front end: `sv-parser` syntax tree in, unresolved IR out.

// A `SyntaxTree` holds nothing a thread cannot own — no `Rc`, no cell, no raw
// pointer, in it or in the preprocessor's text — but proving so walks every
// production in the grammar, and the default limit gives out partway. Raised
// so the proof finishes, which is what lets `lower_files` parse on several
// threads without an `unsafe impl Send` asserting what the compiler can check.
#![recursion_limit = "1024"]

mod expr;
pub mod lower;
mod nav;
pub mod number;
pub mod parse;
pub mod session;
pub mod source_map;
mod stmt;

pub use lower::{Lowerer, lower_files};
pub use parse::{ParseError, ParseOptions, ParsedFile, parse_file};
pub use session::Session;
pub use source_map::{SourceMap, generated_position, original_position};
