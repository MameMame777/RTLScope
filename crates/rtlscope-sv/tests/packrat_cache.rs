//! A bug in sv-parser's packrat cache, fixed by the copy under `vendor/`.
//!
//! `sv-parser-parser` memoises rule results in a table that was capped at 1024
//! entries (`nom_packrat::storage!(AnyNode, bool, 1024)`), keyed by rule,
//! position and "in a directive" only. The left-recursion guard's state is also
//! an input to those results but is not in the key, so evicting an entry changes
//! what a later lookup produces. Four comparisons around a parenthesised
//! arithmetic operand in a constant expression is enough to hit it.
//!
//! The cap is a constant inside that crate, so the workspace patches the crate
//! with `vendor/sv-parser-parser` (see its `VENDORED.md`), which raises it. This
//! test fails if that patch is dropped while upstream still has the bug.

use rtlscope_ir::{DiagCode, Severity};
use rtlscope_sv::ParseOptions;

#[test]
fn a_long_comparison_chain_in_a_localparam_parses() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/packrat_cache_comparisons.sv");
    let (_, diags) = rtlscope_sv::lower_files(&[path], &ParseOptions::default());
    let errors: Vec<_> = diags.iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(
        errors.iter().all(|d| d.code != DiagCode::ParseFailed),
        "valid SystemVerilog was rejected: {errors:?}"
    );
}
