//! Programs that tests write and start. The tests in `tests/` include this file too.

use std::path::Path;

const STAND_IN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/stand-in.sh");

/// Makes `program` run `script`, which needs a `#!` line. The script isn't started
/// itself, for the reason in `stand-in.sh`.
pub fn write(program: &Path, script: &str) {
    std::fs::write(program.with_added_extension("script"), script).unwrap();
    if !program.exists() {
        std::os::unix::fs::symlink(STAND_IN, program).unwrap();
    }
}
