//! The token that a client sends to the daemon.
//!
//! The sources, in their order of use:
//!
//! 1. the flag `--auth-token`
//! 2. the variable `PARSNIP_AUTH_TOKEN`
//! 3. the file whose path is in the variable `PARSNIP_AUTH_TOKEN_FILE`
//! 4. the file whose path is in the config key `auth_token_file`
//!
//! A process that a coding agent starts frequently has no `PARSNIP_AUTH_TOKEN`, or has a
//! stale one. The file sources let such a client use a daemon that needs a token.
//!
//! The file sources are only for a daemon on this machine (a loopback URL). The file has
//! the secret of the local daemon. A client with `--server http://other-host:8787` must
//! not send that secret to the other host, so for such a URL the file is not read at all.
//!
//! The server role (`serve --transport sse`) does not use this module. It takes its token
//! only from the flag or from the variable.

#[cfg(feature = "remote")]
use std::path::Path;
use std::path::PathBuf;

/// The inputs for the client token.
// No `Debug`: a value of this type holds the token.
#[derive(Default)]
#[cfg_attr(not(feature = "remote"), allow(dead_code))]
pub struct TokenSources {
    /// The value of `--auth-token` or of `PARSNIP_AUTH_TOKEN`. clap gives one value for
    /// the two.
    pub explicit: Option<String>,
    /// True when `explicit` came from the variable and not from the flag.
    pub explicit_from_env: bool,
    /// The path in `PARSNIP_AUTH_TOKEN_FILE`.
    pub env_file: Option<PathBuf>,
    /// The path in the config key `auth_token_file`.
    pub config_file: Option<PathBuf>,
}

/// The tokens for one connection to a daemon.
// No `Debug`: a value of this type holds the token.
#[derive(Default)]
#[cfg_attr(not(feature = "remote"), allow(dead_code))]
pub struct ClientToken {
    /// The token for the requests. `None` sends no token.
    pub token: Option<String>,
    /// A second token for one retry after the daemon refuses `token`.
    pub fallback: Option<String>,
    /// More text for the message when the daemon refuses the token: the reason that a
    /// configured token file was not used.
    pub rejected_token_note: Option<String>,
}

#[cfg(feature = "remote")]
impl TokenSources {
    /// Select the token for a connection to the daemon at `server_url`.
    ///
    /// A token file is used only when the host of `server_url` is this machine
    /// (`127.0.0.1`, `::1` or `localhost`). For a different host the file is not read, no
    /// file token is sent, and the result has a note for the message that the user gets
    /// when the daemon refuses the request.
    ///
    /// A token file that is empty or that cannot be read is an error only when the file
    /// is the selected source.
    ///
    /// The fallback is set only when all of these conditions are true:
    /// - the token came from `PARSNIP_AUTH_TOKEN` (a token from the flag is the explicit
    ///   decision of the user, so there is no second try)
    /// - the host of `server_url` is this machine
    /// - a token file source gives a different token
    pub fn resolve(&self, server_url: &str) -> anyhow::Result<ClientToken> {
        let loopback = parsnip_storage::remote::client::is_loopback_url(server_url);
        let file = self.file_source();
        // The text for a refusal, when a token file is configured and is not used.
        let file_not_used = || {
            file.filter(|_| !loopback).map(|(_, source)| {
                format!(
                    "The token file ({source}) is used only for a loopback server \
                     (127.0.0.1, ::1 or localhost). For this server, give --auth-token or \
                     PARSNIP_AUTH_TOKEN."
                )
            })
        };

        if let Some(explicit) = &self.explicit {
            if !self.explicit_from_env {
                tracing::debug!("client token source: --auth-token");
                return Ok(ClientToken {
                    token: Some(explicit.clone()),
                    fallback: None,
                    rejected_token_note: None,
                });
            }
            if !explicit.trim().is_empty() {
                let fallback = if loopback {
                    self.fallback_for(explicit, file)
                } else {
                    None
                };
                tracing::debug!(
                    has_fallback = fallback.is_some(),
                    loopback,
                    "client token source: PARSNIP_AUTH_TOKEN"
                );
                return Ok(ClientToken {
                    token: Some(explicit.clone()),
                    fallback,
                    rejected_token_note: file_not_used(),
                });
            }
            // An empty variable cannot be a token (the daemon refuses an empty token), so
            // it is the same as no variable.
            tracing::debug!("PARSNIP_AUTH_TOKEN is empty; the token file sources are next");
        }

        match file {
            Some((path, source)) if loopback => {
                let token = read_token_file(path, source)?;
                tracing::debug!(source, "client token source: token file");
                Ok(ClientToken {
                    token: Some(token),
                    fallback: None,
                    rejected_token_note: None,
                })
            }
            Some((_, source)) => {
                tracing::debug!(
                    source,
                    "client token source: none. The token file is not used: the daemon is \
                     not on a loopback address"
                );
                Ok(ClientToken {
                    token: None,
                    fallback: None,
                    rejected_token_note: file_not_used(),
                })
            }
            None => {
                tracing::debug!("client token source: none");
                Ok(ClientToken::default())
            }
        }
    }

    /// The token file to use, with the name of its source for messages.
    fn file_source(&self) -> Option<(&Path, &'static str)> {
        if let Some(path) = &self.env_file {
            return Some((path, "PARSNIP_AUTH_TOKEN_FILE"));
        }
        self.config_file
            .as_deref()
            .map(|path| (path, "config key auth_token_file"))
    }

    /// The token of the file, when it can be a second try for `explicit`. The caller
    /// calls this only for a loopback server.
    fn fallback_for(&self, explicit: &str, file: Option<(&Path, &'static str)>) -> Option<String> {
        let (path, source) = file?;
        match read_token_file(path, source) {
            Ok(token) if token != explicit => Some(token),
            Ok(_) => None,
            // The file is not the selected source here, so its failure is not an error.
            Err(error) => {
                tracing::debug!("no fallback token: {error}");
                None
            }
        }
    }
}

/// Read a token file. Remove whitespace at the two ends of the content.
#[cfg(feature = "remote")]
fn read_token_file(path: &Path, source: &str) -> anyhow::Result<String> {
    let path = expand_home(path);
    let content = std::fs::read_to_string(&path).map_err(|error| {
        anyhow::anyhow!(
            "Cannot read the token file {} ({}): {}",
            path.display(),
            source,
            error
        )
    })?;
    let token = content.trim();
    if token.is_empty() {
        anyhow::bail!("The token file {} ({}) is empty.", path.display(), source);
    }
    Ok(token.to_string())
}

/// Change a `~/` at the start of a path into the home directory. A config file that a
/// person writes has such paths, and no shell expands them there.
#[cfg(feature = "remote")]
fn expand_home(path: &Path) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("~") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    path.to_path_buf()
}

#[cfg(all(test, feature = "remote"))]
mod tests {
    use super::*;

    const LOOPBACK: &str = "http://127.0.0.1:8787";
    const OTHER_HOST: &str = "http://100.64.0.1:8787";

    fn token_file(dir: &tempfile::TempDir, name: &str, content: &str) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    fn from_flag(token: &str) -> TokenSources {
        TokenSources {
            explicit: Some(token.to_string()),
            explicit_from_env: false,
            ..Default::default()
        }
    }

    fn from_env(token: &str) -> TokenSources {
        TokenSources {
            explicit: Some(token.to_string()),
            explicit_from_env: true,
            ..Default::default()
        }
    }

    #[test]
    fn no_source_gives_no_token() {
        let resolved = TokenSources::default().resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token, None);
        assert_eq!(resolved.fallback, None);
    }

    #[test]
    fn flag_token_is_used_and_never_has_a_fallback() {
        let dir = tempfile::TempDir::new().unwrap();
        let sources = TokenSources {
            env_file: Some(token_file(&dir, "env", "file-token")),
            config_file: Some(token_file(&dir, "config", "config-token")),
            ..from_flag("flag-token")
        };
        let resolved = sources.resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("flag-token"));
        assert_eq!(resolved.fallback, None);
    }

    #[test]
    fn variable_token_gets_the_file_token_as_fallback_on_loopback() {
        let dir = tempfile::TempDir::new().unwrap();
        let sources = TokenSources {
            env_file: Some(token_file(&dir, "env", "file-token\n")),
            ..from_env("env-token")
        };
        let resolved = sources.resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("env-token"));
        assert_eq!(resolved.fallback.as_deref(), Some("file-token"));

        let resolved = sources.resolve("http://localhost:8787").unwrap();
        assert_eq!(resolved.fallback.as_deref(), Some("file-token"));
    }

    /// The file has the secret of the local daemon. It must not go to a different host.
    #[test]
    fn variable_token_gets_no_fallback_for_a_different_host() {
        let dir = tempfile::TempDir::new().unwrap();
        let sources = TokenSources {
            env_file: Some(token_file(&dir, "env", "file-token")),
            config_file: Some(token_file(&dir, "config", "config-token")),
            ..from_env("env-token")
        };
        let resolved = sources.resolve(OTHER_HOST).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("env-token"));
        assert_eq!(resolved.fallback, None);
        assert!(resolved.rejected_token_note.is_some());
    }

    /// With no flag and no variable, the file token was the first token for each host.
    #[test]
    fn file_token_is_not_the_first_token_for_a_different_host() {
        let dir = tempfile::TempDir::new().unwrap();
        for sources in [
            TokenSources {
                env_file: Some(token_file(&dir, "env", "file-token")),
                ..Default::default()
            },
            TokenSources {
                config_file: Some(token_file(&dir, "config", "config-token")),
                ..Default::default()
            },
            TokenSources {
                env_file: Some(token_file(&dir, "env2", "file-token")),
                ..from_env("")
            },
        ] {
            for url in [
                OTHER_HOST,
                "http://example.com",
                "https://daemon.example.com:443",
            ] {
                let resolved = sources.resolve(url).unwrap();
                assert_eq!(resolved.token, None, "{url}");
                assert_eq!(resolved.fallback, None, "{url}");
                let note = resolved
                    .rejected_token_note
                    .expect("a note for the refusal");
                assert!(note.contains("only for a loopback server"), "{note}");
                assert!(note.contains("--auth-token"), "{note}");
                assert!(note.contains("PARSNIP_AUTH_TOKEN"), "{note}");
                assert!(!note.contains("file-token"), "{note}");
            }
        }
    }

    /// The file is not read for a different host, so a bad file is not an error there.
    #[test]
    fn bad_file_is_not_an_error_for_a_different_host() {
        let dir = tempfile::TempDir::new().unwrap();
        let sources = TokenSources {
            env_file: Some(dir.path().join("no-such-file")),
            ..Default::default()
        };
        let resolved = sources.resolve(OTHER_HOST).unwrap();
        assert_eq!(resolved.token, None);
        assert!(sources.resolve(LOOPBACK).is_err());
    }

    #[test]
    fn flag_token_goes_to_each_host_with_no_note() {
        let resolved = from_flag("flag-token").resolve(OTHER_HOST).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("flag-token"));
        assert_eq!(resolved.rejected_token_note, None);
    }

    #[test]
    fn fallback_needs_a_different_token_and_a_good_file() {
        let dir = tempfile::TempDir::new().unwrap();

        let same = TokenSources {
            env_file: Some(token_file(&dir, "same", "env-token\n")),
            ..from_env("env-token")
        };
        assert_eq!(same.resolve(LOOPBACK).unwrap().fallback, None);

        // A bad file is not an error when the variable is the selected source.
        let empty = TokenSources {
            env_file: Some(token_file(&dir, "empty", "\n")),
            ..from_env("env-token")
        };
        assert_eq!(empty.resolve(LOOPBACK).unwrap().fallback, None);

        let missing = TokenSources {
            config_file: Some(dir.path().join("no-such-file")),
            ..from_env("env-token")
        };
        let resolved = missing.resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("env-token"));
        assert_eq!(resolved.fallback, None);
    }

    #[test]
    fn file_of_the_variable_is_before_the_file_of_the_config_key() {
        let dir = tempfile::TempDir::new().unwrap();
        let sources = TokenSources {
            env_file: Some(token_file(&dir, "env", "  env-file-token \n")),
            config_file: Some(token_file(&dir, "config", "config-file-token")),
            ..Default::default()
        };
        let resolved = sources.resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("env-file-token"));
        assert_eq!(resolved.fallback, None);
        assert_eq!(resolved.rejected_token_note, None);

        let config_only = TokenSources {
            config_file: Some(token_file(&dir, "config2", "config-file-token\n")),
            ..Default::default()
        };
        let resolved = config_only.resolve("http://localhost:8787").unwrap();
        assert_eq!(resolved.token.as_deref(), Some("config-file-token"));
    }

    #[test]
    fn empty_variable_is_the_same_as_no_variable() {
        let dir = tempfile::TempDir::new().unwrap();
        let sources = TokenSources {
            env_file: Some(token_file(&dir, "env", "file-token")),
            ..from_env("  ")
        };
        let resolved = sources.resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token.as_deref(), Some("file-token"));

        let resolved = from_env("").resolve(LOOPBACK).unwrap();
        assert_eq!(resolved.token, None);
    }

    #[test]
    fn selected_file_that_is_empty_or_missing_is_an_error() {
        let dir = tempfile::TempDir::new().unwrap();

        let empty = token_file(&dir, "empty", " \n\t");
        let error = TokenSources {
            env_file: Some(empty.clone()),
            ..Default::default()
        }
        .resolve(LOOPBACK)
        .err()
        .expect("an empty token file is an error");
        let text = error.to_string();
        assert!(text.contains("is empty"), "{text}");
        assert!(text.contains(&empty.display().to_string()), "{text}");
        assert!(text.contains("PARSNIP_AUTH_TOKEN_FILE"), "{text}");

        let missing = dir.path().join("no-such-file");
        let error = TokenSources {
            config_file: Some(missing.clone()),
            ..Default::default()
        }
        .resolve(LOOPBACK)
        .err()
        .expect("a missing token file is an error");
        let text = error.to_string();
        assert!(text.contains("Cannot read the token file"), "{text}");
        assert!(text.contains(&missing.display().to_string()), "{text}");
        assert!(text.contains("auth_token_file"), "{text}");
    }

    #[test]
    fn home_prefix_is_expanded() {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        assert_eq!(
            expand_home(Path::new("~/.parsnip/daemon-token")),
            home.join(".parsnip/daemon-token")
        );
        assert_eq!(
            expand_home(Path::new("/abs/token")),
            Path::new("/abs/token")
        );
        assert_eq!(
            expand_home(Path::new("rel/~/token")),
            Path::new("rel/~/token")
        );
    }
}
