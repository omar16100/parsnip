//! All writes of the CLI to stdout and to stderr.
//!
//! `println!` and `eprintln!` panic when the stream is a pipe that the reader closed
//! (`parsnip export | head -1`, `parsnip ... 2>&1 | head -0`). The release profile has
//! `panic = "abort"`, so that panic ends the process with SIGABRT. The CLI crate uses
//! these helpers and macros in place of the two macros of the standard library:
//!
//! - `outln!` writes one line to stdout and returns the error. A write that fails because
//!   the reader closed the pipe gives an error with the marker [`StdoutClosed`]. `main`
//!   ends such a command with exit code 0 and no text.
//! - `errln!` writes one line to stderr. A failed write is ignored: there is no place
//!   left for a message about it, and it must not stop the command.
//!
//! Only these helpers make the marker. A broken pipe from a different write (a file of
//! `export -o`, a socket) is a usual error with exit code 1.
//!
//! The process does not set `SIGPIPE` to its default action. That is the usual method for
//! a CLI, but it can stop the daemon when a client closes its connection.

use std::io::{self, Write};

/// The marker of a write to stdout that failed because the reader closed the pipe.
#[derive(Debug)]
pub struct StdoutClosed;

impl std::fmt::Display for StdoutClosed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the reader of stdout closed the pipe")
    }
}

impl std::error::Error for StdoutClosed {}

/// Put the marker on a broken pipe error of a stdout write. Other errors do not change.
fn mark_closed(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::BrokenPipe {
        io::Error::new(io::ErrorKind::BrokenPipe, StdoutClosed)
    } else {
        error
    }
}

/// True when the error, or one of its causes, is a stdout write of these helpers that
/// failed because the reader closed the pipe.
pub fn is_stdout_closed(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .and_then(|io_error| io_error.get_ref())
            .is_some_and(|inner| inner.is::<StdoutClosed>())
    })
}

/// stdout for the views. Its write errors have the marker for a closed pipe.
pub struct Stdout(io::StdoutLock<'static>);

/// Lock stdout for a sequence of writes.
pub fn stdout() -> Stdout {
    Stdout(io::stdout().lock())
}

impl Write for Stdout {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf).map_err(mark_closed)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush().map_err(mark_closed)
    }
}

/// Write one line to stdout. Return the write error.
pub fn line(args: std::fmt::Arguments<'_>) -> io::Result<()> {
    let mut out = stdout();
    out.write_fmt(args)?;
    out.write_all(b"\n")
}

/// Write bytes to stdout. Return the write error.
pub fn bytes(content: &[u8]) -> io::Result<()> {
    let mut out = stdout();
    out.write_all(content)?;
    out.flush()
}

/// Write one line to stderr. A failed write is ignored.
pub fn err_line(args: std::fmt::Arguments<'_>) {
    let mut err = io::stderr().lock();
    let _ = err.write_fmt(args);
    let _ = err.write_all(b"\n");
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

/// `eprintln!` that does not panic. A failed write to stderr is ignored.
macro_rules! errln {
    ($($arg:tt)*) => {
        $crate::out::err_line(format_args!($($arg)*))
    };
}
pub(crate) use errln;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_pipe_of_a_stdout_write_gets_the_marker() {
        let marked = mark_closed(io::Error::from(io::ErrorKind::BrokenPipe));
        assert_eq!(marked.kind(), io::ErrorKind::BrokenPipe);
        assert!(is_stdout_closed(&anyhow::Error::from(marked)));

        let marked = mark_closed(io::Error::from(io::ErrorKind::BrokenPipe));
        let with_context = anyhow::Error::from(marked).context("could not print the list");
        assert!(is_stdout_closed(&with_context));
    }

    #[test]
    fn other_stdout_errors_get_no_marker() {
        let other = mark_closed(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(!is_stdout_closed(&anyhow::Error::from(other)));
    }

    /// A broken pipe that is not from these helpers: the file of `export -o`, a socket.
    #[test]
    fn broken_pipe_of_a_different_write_is_not_a_closed_stdout() {
        let plain = io::Error::from(io::ErrorKind::BrokenPipe);
        assert!(!is_stdout_closed(&anyhow::Error::from(plain)));

        let custom = io::Error::new(io::ErrorKind::BrokenPipe, "the fifo has no reader");
        assert!(!is_stdout_closed(&anyhow::Error::from(custom)));
    }
}
