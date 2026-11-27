//! rtl2sch の CLI。中身はライブラリの `cli`（Decision Hub の本体の `decision-hub rtl sch` と同じもの）。

use std::process::ExitCode;

fn main() -> ExitCode {
    rtl2sch::cli::main_from(std::env::args_os())
}
