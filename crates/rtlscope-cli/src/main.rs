//! The `rtlscope` binary. The work is in the library (`rtlscope_cli::app`), so
//! Decision Hub can run the same commands as `decision-hub rtl …`.

use std::process::ExitCode;

fn main() -> ExitCode {
    rtlscope_cli::app::main_from(std::env::args_os())
}
