//! Tests for the CLI defects that the audit of agent calls found: the token of a remote
//! client (C8). See `agent_usability.rs` for the other parts.

use std::path::Path;

use tempfile::TempDir;

mod common;

use common::{finish, local, remote, start_daemon, stdout_of, FakeDaemon, Finished};

// ── C8: token file ─────────────────────────────────────────────────────────────

const DAEMON_TOKEN: &str = "right-token";
const REJECTED: &str = "rejected the token";

/// A daemon that needs `DAEMON_TOKEN`, and a directory with token files.
struct TokenFixture {
    dir: TempDir,
    daemon: common::Daemon,
}

impl TokenFixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let daemon = start_daemon(dir.path(), Some(DAEMON_TOKEN));
        Self { dir, daemon }
    }

    /// Write a token file and give its path.
    fn token_file(&self, name: &str, content: &str) -> std::path::PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    /// A configuration home with a `config.toml` that has the key `auth_token_file`.
    fn config_home_with_token_file(&self, name: &str, token_file: &Path) -> std::path::PathBuf {
        let home = self.dir.path().join(name);
        std::fs::create_dir_all(home.join("parsnip")).unwrap();
        std::fs::write(
            home.join("parsnip").join("config.toml"),
            format!("auth_token_file = {:?}\n", token_file.display().to_string()),
        )
        .unwrap();
        home
    }

    /// `entity list` against the daemon.
    fn client(&self) -> std::process::Command {
        let mut cmd = remote(&self.daemon.url);
        cmd.args(["entity", "list"]);
        cmd
    }
}

fn assert_accepted(result: &Finished) {
    assert_eq!(
        result.code,
        Some(0),
        "stdout: {}\nstderr: {}",
        result.stdout,
        result.stderr
    );
    assert!(
        result.stdout.contains("No entities found"),
        "{}",
        result.stdout
    );
}

fn assert_rejected(result: &Finished) {
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(result.stderr.contains(REJECTED), "{}", result.stderr);
}

#[test]
fn c8_no_token_is_rejected_by_a_daemon_that_needs_one() {
    let fixture = TokenFixture::new();
    assert_rejected(&finish(&mut fixture.client()));
}

#[test]
fn c8_token_file_from_the_variable_is_used_when_there_is_no_token_variable() {
    let fixture = TokenFixture::new();
    // The content has a line end, as a file from `openssl rand -hex 32 > file` has.
    let file = fixture.token_file("token", &format!("{DAEMON_TOKEN}\n"));

    let result = finish(fixture.client().env("PARSNIP_AUTH_TOKEN_FILE", &file));
    assert_accepted(&result);
}

#[test]
fn c8_token_file_from_the_config_key_is_used_when_there_is_no_token_variable() {
    let fixture = TokenFixture::new();
    let file = fixture.token_file("token", &format!("  {DAEMON_TOKEN}\n\n"));
    let home = fixture.config_home_with_token_file("config-home", &file);

    let result = finish(fixture.client().env("XDG_CONFIG_HOME", &home));
    assert_accepted(&result);
}

#[test]
fn c8_token_sources_have_the_documented_order() {
    let fixture = TokenFixture::new();
    let right_file = fixture.token_file("right", DAEMON_TOKEN);
    let wrong_file = fixture.token_file("wrong", "wrong-token");
    let home_with_wrong = fixture.config_home_with_token_file("home-wrong", &wrong_file);

    // The flag is before the variable.
    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", "wrong-token")
            .args(["--auth-token", DAEMON_TOKEN]),
    );
    assert_accepted(&result);

    // The variable is before the two file sources.
    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", DAEMON_TOKEN)
            .env("PARSNIP_AUTH_TOKEN_FILE", &wrong_file)
            .env("XDG_CONFIG_HOME", &home_with_wrong),
    );
    assert_accepted(&result);

    // The file variable is before the config key.
    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN_FILE", &right_file)
            .env("XDG_CONFIG_HOME", &home_with_wrong),
    );
    assert_accepted(&result);

    // The config key alone, with the wrong token, is rejected.
    let result = finish(fixture.client().env("XDG_CONFIG_HOME", &home_with_wrong));
    assert_rejected(&result);
}

#[test]
fn c8_wrong_token_variable_with_a_correct_file_succeeds_on_loopback() {
    let fixture = TokenFixture::new();
    let file = fixture.token_file("token", DAEMON_TOKEN);

    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("PARSNIP_AUTH_TOKEN_FILE", &file),
    );
    assert_accepted(&result);

    // The file of the config key gives the same result.
    let home = fixture.config_home_with_token_file("config-home", &file);
    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("XDG_CONFIG_HOME", &home),
    );
    assert_accepted(&result);

    // A command that makes many requests keeps the file token after the one retry.
    let mut cmd = remote(&fixture.daemon.url);
    cmd.env("PARSNIP_AUTH_TOKEN", "stale-token")
        .env("PARSNIP_AUTH_TOKEN_FILE", &file)
        .args(["entity", "add", "x", "--type", "note"]);
    stdout_of(&mut cmd);
    let mut cmd = remote(&fixture.daemon.url);
    cmd.env("PARSNIP_AUTH_TOKEN", "stale-token")
        .env("PARSNIP_AUTH_TOKEN_FILE", &file)
        .args(["entity", "get", "x"]);
    assert!(stdout_of(&mut cmd).contains("Entity: x"));
}

#[test]
fn c8_wrong_token_flag_with_a_correct_file_is_rejected() {
    let fixture = TokenFixture::new();
    let file = fixture.token_file("token", DAEMON_TOKEN);
    let home = fixture.config_home_with_token_file("config-home", &file);

    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .env("XDG_CONFIG_HOME", &home)
            .args(["--auth-token", "wrong-token"]),
    );
    assert_rejected(&result);

    // The flag is before the subcommand in this call. The result is the same.
    let mut cmd = remote(&fixture.daemon.url);
    cmd.env("PARSNIP_AUTH_TOKEN", "stale-token")
        .env("PARSNIP_AUTH_TOKEN_FILE", &file)
        .args(["--auth-token", "wrong-token", "entity", "list"]);
    assert_rejected(&finish(&mut cmd));

    // The flag is the source also when the variable is set.
    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .args(["--auth-token", "wrong-token"]),
    );
    assert_rejected(&result);
}

#[test]
fn c8_wrong_token_variable_with_a_wrong_file_is_rejected() {
    let fixture = TokenFixture::new();
    let file = fixture.token_file("token", "also-wrong");

    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("PARSNIP_AUTH_TOKEN_FILE", &file),
    );
    assert_rejected(&result);
}

#[test]
fn c8_bad_token_file_is_an_error_only_when_it_is_the_selected_source() {
    let fixture = TokenFixture::new();
    let empty = fixture.token_file("empty", " \n");
    let missing = fixture.dir.path().join("no-such-file");

    // Selected source: a clear error that names the file.
    let result = finish(fixture.client().env("PARSNIP_AUTH_TOKEN_FILE", &empty));
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(result.stderr.contains("is empty"), "{}", result.stderr);
    assert!(
        result.stderr.contains(&empty.display().to_string()),
        "{}",
        result.stderr
    );
    assert!(
        result.stderr.contains("PARSNIP_AUTH_TOKEN_FILE"),
        "{}",
        result.stderr
    );

    let result = finish(fixture.client().env("PARSNIP_AUTH_TOKEN_FILE", &missing));
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(result.stderr.contains("Cannot read"), "{}", result.stderr);
    assert!(
        result.stderr.contains(&missing.display().to_string()),
        "{}",
        result.stderr
    );

    let home = fixture.config_home_with_token_file("config-home", &missing);
    let result = finish(fixture.client().env("XDG_CONFIG_HOME", &home));
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(
        result.stderr.contains("auth_token_file"),
        "{}",
        result.stderr
    );

    // Not the selected source: the token of the flag or of the variable is used, and the
    // bad file is not an error.
    for bad in [&empty, &missing] {
        let result = finish(
            fixture
                .client()
                .env("PARSNIP_AUTH_TOKEN_FILE", bad)
                .args(["--auth-token", DAEMON_TOKEN]),
        );
        assert_accepted(&result);

        let result = finish(
            fixture
                .client()
                .env("PARSNIP_AUTH_TOKEN", DAEMON_TOKEN)
                .env("PARSNIP_AUTH_TOKEN_FILE", bad),
        );
        assert_accepted(&result);
    }

    // A wrong variable token with a bad file: the rejection, not a file error.
    let result = finish(
        fixture
            .client()
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("PARSNIP_AUTH_TOKEN_FILE", &missing),
    );
    assert_rejected(&result);
}

#[test]
fn c8_local_mode_does_not_read_the_token_file() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("no-such-file");

    let result = finish(
        local(dir.path())
            .env("PARSNIP_AUTH_TOKEN_FILE", &missing)
            .args(["entity", "add", "x", "--type", "note"]),
    );
    assert_eq!(result.code, Some(0), "{}", result.stderr);
}

#[test]
fn c8_config_has_the_key_auth_token_file() {
    let dir = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let config = |args: &[&str]| {
        let mut cmd = local(dir.path());
        cmd.env("XDG_CONFIG_HOME", home.path())
            .arg("config")
            .args(args);
        finish(&mut cmd)
    };

    let listed = config(&["list"]);
    assert!(
        listed.stdout.contains("auth_token_file = (not set)"),
        "{}",
        listed.stdout
    );

    let set = config(&["set", "auth_token_file", "/tmp/parsnip-test-token"]);
    assert_eq!(set.code, Some(0), "{}", set.stderr);
    let got = config(&["get", "auth_token_file"]);
    assert_eq!(got.stdout, "/tmp/parsnip-test-token\n");

    // An empty value removes the key.
    let cleared = config(&["set", "auth_token_file", ""]);
    assert_eq!(cleared.code, Some(0), "{}", cleared.stderr);
    let listed = config(&["list"]);
    assert!(
        listed.stdout.contains("auth_token_file = (not set)"),
        "{}",
        listed.stdout
    );
}

/// The server role takes its token from the flag or from the variable, not from a file.
#[test]
fn c8_serve_sse_does_not_take_its_token_from_the_file() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, DAEMON_TOKEN).unwrap();

    let result = finish(
        local(dir.path())
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .args([
                "serve",
                "--transport",
                "sse",
                "--port",
                "0",
                "--host",
                "0.0.0.0",
                "--allow-remote",
            ]),
    );
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(
        result
            .stderr
            .contains("requires --auth-token or PARSNIP_AUTH_TOKEN"),
        "{}",
        result.stderr
    );
}

/// `serve` on stdio with a server URL is a client of the daemon, so it can use the file.
#[test]
fn c8_stdio_proxy_uses_the_token_file() {
    use std::io::Write;
    use std::process::Stdio;

    let fixture = TokenFixture::new();
    let file = fixture.token_file("token", DAEMON_TOKEN);

    let mut cmd = remote(&fixture.daemon.url);
    cmd.env("PARSNIP_AUTH_TOKEN_FILE", &file)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn the stdio proxy");
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"list_projects","arguments":{{}}}}}}"#
        )
        .unwrap();
        // Dropping stdin closes it, and the proxy stops at the end of its input.
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);

    let response: serde_json::Value = serde_json::from_str(stdout.lines().next().unwrap_or(""))
        .unwrap_or_else(|e| {
            panic!("no JSON-RPC response ({e}). stdout: {stdout} stderr: {stderr}")
        });
    let result = &response["result"];
    assert!(result.get("isError").is_none(), "{response}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"projects\""), "{text}");
    assert!(!stdout.contains(REJECTED) && !stderr.contains(REJECTED));
}

/// A fake daemon that needs `DAEMON_TOKEN` and has one project with one entity. It
/// records each request, so a test can count the refusals (HTTP 401).
fn counting_daemon() -> FakeDaemon {
    use parsnip_core::{Entity, Project};

    let project = Project::new("default");
    let entity = Entity::new(project.id.clone(), "x", "note");
    FakeDaemon::start(
        &["storage/v1", "search/v1", "search/v2", "storage/v2"],
        Some(DAEMON_TOKEN),
        move |method, _| match method {
            "storage/get_project" => serde_json::to_value(&project).unwrap(),
            "storage/get_entity" => serde_json::to_value(&entity).unwrap(),
            _ => serde_json::Value::Null,
        },
    )
}

/// The tokens of the `/message` requests, in the order of the requests.
fn sent_tokens(daemon: &FakeDaemon) -> Vec<String> {
    daemon
        .requests()
        .into_iter()
        .filter(|r| r.rpc_method.is_some())
        .map(|r| r.authorization.unwrap_or_else(|| "(none)".to_string()))
        .collect()
}

/// The tests with the real daemon show that the command succeeds. This test counts the
/// refusals: one retry for the process, and the file token for all requests after it.
#[test]
fn c8_stale_variable_token_gets_exactly_one_retry() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, DAEMON_TOKEN).unwrap();
    let daemon = counting_daemon();

    // `entity get` makes two requests: the project, then the entity.
    let got = stdout_of(
        remote(&daemon.url)
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .args(["entity", "get", "x"]),
    );
    assert!(got.contains("Entity: x"), "{got}");

    assert_eq!(daemon.refusals(), 1, "{:?}", daemon.requests());
    assert_eq!(
        sent_tokens(&daemon),
        [
            "Bearer stale-token",
            "Bearer right-token",
            "Bearer right-token"
        ]
    );
    assert_eq!(
        daemon.accepted_methods(),
        ["storage/get_project", "storage/get_entity"]
    );
}

#[test]
fn c8_flag_token_gets_no_retry() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, DAEMON_TOKEN).unwrap();
    let daemon = counting_daemon();

    let result = finish(
        remote(&daemon.url)
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .args(["--auth-token", "wrong-token", "entity", "get", "x"]),
    );
    assert_rejected(&result);

    // One request, one refusal. The file token did not go out.
    assert_eq!(sent_tokens(&daemon), ["Bearer wrong-token"]);
    assert_eq!(daemon.refusals(), 1);
}

#[test]
fn c8_wrong_file_token_is_tried_one_time_only() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, "also-wrong").unwrap();
    let daemon = counting_daemon();

    let result = finish(
        remote(&daemon.url)
            .env("PARSNIP_AUTH_TOKEN", "stale-token")
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .args(["entity", "get", "x"]),
    );
    assert_rejected(&result);

    // The first try and one retry. There is no third request.
    assert_eq!(
        sent_tokens(&daemon),
        ["Bearer stale-token", "Bearer also-wrong"]
    );
    assert_eq!(daemon.refusals(), 2);
}

/// The file token as the first token: no refusal and no second request.
#[test]
fn c8_file_token_as_the_first_token_has_no_refusal() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, format!("{DAEMON_TOKEN}\n")).unwrap();
    let daemon = counting_daemon();

    stdout_of(
        remote(&daemon.url)
            .env("PARSNIP_AUTH_TOKEN_FILE", &file)
            .args(["entity", "get", "x"]),
    );
    assert_eq!(daemon.refusals(), 0);
    assert_eq!(
        sent_tokens(&daemon),
        ["Bearer right-token", "Bearer right-token"]
    );
}
