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
/// The text is `None` when the command printed all that the user must see.
pub fn outcome(result: &anyhow::Result<()>) -> (i32, Option<String>) {
    match result {
        Ok(()) => (0, None),
        Err(error) => match error.downcast_ref::<SilentExit>() {
            Some(silent) => (silent.0, None),
            None => (1, Some(format!("Error: {error:?}"))),
        },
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
}
