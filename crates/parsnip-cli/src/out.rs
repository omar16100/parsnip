//! Writes to stdout that return the error.
//!
//! `println!` panics when stdout is a pipe that the reader closed (`parsnip export |
//! head -1`). The release profile has `panic = "abort"`, so that panic stops the process
//! with a signal. The command handlers use `outln!` in place of `println!`: the write
//! error goes back to `main`, and `main` ends a closed pipe with exit code 0 and no text.
//!
//! The process does not set `SIGPIPE` to its default action. That is the usual method for
//! a CLI, but it can stop the daemon when a client closes its connection.

use std::io::Write;

/// Write one line to stdout. Return the write error, for example a closed pipe.
pub fn line(args: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_fmt(args)?;
    out.write_all(b"\n")
}

/// Write bytes to stdout. Return the write error.
pub fn bytes(content: &[u8]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(content)?;
    out.flush()
}

/// `println!` that returns the write error. Use it with `?`.
macro_rules! outln {
    () => {
        $crate::out::line(format_args!(""))
    };
    ($($arg:tt)*) => {
        $crate::out::line(format_args!($($arg)*))
    };
}
pub(crate) use outln;
