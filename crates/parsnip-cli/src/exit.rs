//! Exit codes for results that are not failures of the program.

/// An error value that carries only a process exit code.
///
/// A command handler prints its message, then returns this value. `main` changes it into
/// the exit code and prints nothing more. Thus a "not found" result gives exit code 1 with
/// no second `Error:` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SilentExit(pub i32);

impl std::fmt::Display for SilentExit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "exit code {}", self.0)
    }
}

impl std::error::Error for SilentExit {}

/// The exit code for a "not found" result and for a change that a command refuses.
pub const EXIT_REFUSED: i32 = 1;

/// Find the exit code and the text to print for the result of a command.
///
/// The text is `None` when the command printed all that the user must see, and when the
/// reader of stdout closed the pipe.
pub fn outcome(result: &anyhow::Result<()>) -> (i32, Option<String>) {
    match result {
        Ok(()) => (0, None),
        Err(error) => {
            // The reader of `parsnip export | head -1` closes the pipe after one line.
            // That is not a failure of the command, so the exit code is 0 and there is no
            // error text. Only a stdout write of the output helpers counts: a broken pipe
            // from a file or from a socket is a failure.
            if crate::out::is_stdout_closed(error) {
                return (0, None);
            }
            match error.downcast_ref::<SilentExit>() {
                Some(silent) => (silent.0, None),
                None => (1, Some(format!("Error: {error:?}"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_is_exit_code_0_with_no_text() {
        assert_eq!(outcome(&Ok(())), (0, None));
    }

    #[test]
    fn silent_exit_gives_its_code_and_no_text() {
        let result: anyhow::Result<()> = Err(SilentExit(EXIT_REFUSED).into());
        assert_eq!(outcome(&result), (1, None));
    }

    #[test]
    fn other_errors_give_exit_code_1_and_an_error_line() {
        let result: anyhow::Result<()> = Err(anyhow::anyhow!("the database is locked"));
        let (code, text) = outcome(&result);
        assert_eq!(code, 1);
        assert!(text.unwrap().starts_with("Error: the database is locked"));
    }

    fn closed_stdout() -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::BrokenPipe, crate::out::StdoutClosed)
    }

    #[test]
    fn closed_stdout_gives_exit_code_0_and_no_text() {
        let result: anyhow::Result<()> = Err(closed_stdout().into());
        assert_eq!(outcome(&result), (0, None));

        // The pipe error can be below a context message.
        let result: anyhow::Result<()> =
            Err(anyhow::Error::from(closed_stdout()).context("could not print the list"));
        assert_eq!(outcome(&result), (0, None));
    }

    /// `export -o <fifo>` with no reader: the export is not complete, so it is a failure.
    #[test]
    fn broken_pipe_of_a_file_write_is_a_failure() {
        let pipe = std::io::Error::from(std::io::ErrorKind::BrokenPipe);
        let result: anyhow::Result<()> = Err(pipe.into());
        let (code, text) = outcome(&result);
        assert_eq!(code, 1);
        assert!(text.unwrap().starts_with("Error:"));
    }

    #[test]
    fn other_io_errors_are_failures() {
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let result: anyhow::Result<()> = Err(denied.into());
        let (code, text) = outcome(&result);
        assert_eq!(code, 1);
        assert!(text.is_some());
    }
}
