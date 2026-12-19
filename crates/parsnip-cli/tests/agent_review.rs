//! Tests for the corrections after the code reviews of the agent CLI changes (F1 to F10).
//!
//! As in `agent_usability.rs`, each test starts the real binary and examines the exit code
//! and the two streams. The plan is in `docs/19122026_agent_cli_defects_plan.md`.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

mod common;

use common::{finish, local, remote, start_daemon, stdout_of, FakeDaemon, Finished};

/// A token file in `dir`.
fn token_file(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

/// Set each proxy variable of the command to `proxy_url`.
fn with_proxy(cmd: &mut Command, proxy_url: &str) {
    for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        cmd.env(name, proxy_url);
    }
}

fn assert_exit(result: &Finished, code: i32) {
    assert_eq!(
        result.code,
        Some(code),
        "stdout: {}\nstderr: {}",
        result.stdout,
        result.stderr
    );
}

// ── F1: a token file is only for a loopback server ─────────────────────────────

const FILE_TOKEN: &str = "local-daemon-secret";
/// An address of the TEST-NET-1 range. No host has it. The client reaches the fake daemon
/// because the fake is its proxy.
const OTHER_HOST_URL: &str = "http://192.0.2.10:8787";

#[test]
fn f1_token_file_does_not_go_to_a_server_that_is_not_loopback() {
    let dir = TempDir::new().unwrap();
    let file = token_file(dir.path(), "token", FILE_TOKEN);
    let home = dir.path().join("config-home");
    std::fs::create_dir_all(home.join("parsnip")).unwrap();
    std::fs::write(
        home.join("parsnip").join("config.toml"),
        format!("auth_token_file = {:?}\n", file.display().to_string()),
    )
    .unwrap();

    for use_variable in [true, false] {
        let fake = FakeDaemon::start(
            &["storage/v1", "search/v1"],
            Some("its-own-token"),
            |_, _| serde_json::Value::Null,
        );
        let mut cmd = remote(OTHER_HOST_URL);
        with_proxy(&mut cmd, &fake.url);
        if use_variable {
            cmd.env("PARSNIP_AUTH_TOKEN_FILE", &file);
        } else {
            cmd.env("XDG_CONFIG_HOME", &home);
        }
        let result = finish(cmd.args(["entity", "list"]));

        let requests = fake.requests();
        assert!(
            requests.iter().any(|r| r.target.contains("192.0.2.10")),
            "the fake must get the requests for the other host: {requests:?}"
        );
        for request in &requests {
            assert_eq!(
                request.authorization, None,
                "no token must go to a server that is not loopback: {request:?}"
            );
        }

        assert_exit(&result, 1);
        assert!(
            result.stderr.contains("rejected the token"),
            "{}",
            result.stderr
        );
        assert!(
            result.stderr.contains("only for a loopback server"),
            "{}",
            result.stderr
        );
        assert!(
            result.stderr.contains("--auth-token") && result.stderr.contains("PARSNIP_AUTH_TOKEN"),
            "{}",
            result.stderr
        );
        assert!(!result.stderr.contains(FILE_TOKEN), "{}", result.stderr);
    }
}

#[test]
fn f1_flag_and_variable_tokens_go_to_a_server_that_is_not_loopback() {
    let dir = TempDir::new().unwrap();
    let file = token_file(dir.path(), "token", FILE_TOKEN);

    for use_flag in [true, false] {
        let fake = FakeDaemon::start(
            &["storage/v1", "search/v1"],
            Some("its-own-token"),
            |_, _| serde_json::Value::Null,
        );
        let mut cmd = remote(OTHER_HOST_URL);
        with_proxy(&mut cmd, &fake.url);
        cmd.env("PARSNIP_AUTH_TOKEN_FILE", &file);
        if use_flag {
            cmd.args(["--auth-token", "wrong-for-this-host"]);
        } else {
            cmd.env("PARSNIP_AUTH_TOKEN", "wrong-for-this-host");
        }
        let result = finish(cmd.args(["entity", "list"]));
        assert_exit(&result, 1);

        // The explicit token goes out one time. The file token never goes out: there is
        // no second try for this host.
        let sent: Vec<String> = fake
            .requests()
            .into_iter()
            .filter_map(|r| r.authorization)
            .collect();
        assert_eq!(sent, ["Bearer wrong-for-this-host"], "use_flag={use_flag}");
        assert_eq!(fake.refusals(), 1);
    }
}

#[test]
fn f1_loopback_daemon_is_reached_with_no_proxy() {
    let dir = TempDir::new().unwrap();
    let file = token_file(dir.path(), "token", "right-token");
    let daemon = start_daemon(dir.path(), Some("right-token"));
    let proxy = FakeDaemon::start_silent();

    let mut cmd = remote(&daemon.url);
    with_proxy(&mut cmd, &proxy.url);
    cmd.env("PARSNIP_AUTH_TOKEN_FILE", &file);
    let listed = stdout_of(cmd.args(["entity", "list"]));
    assert!(listed.contains("No entities found"), "{listed}");

    // A write, and the retry path with a stale token, also do not use the proxy.
    let mut cmd = remote(&daemon.url);
    with_proxy(&mut cmd, &proxy.url);
    cmd.env("PARSNIP_AUTH_TOKEN", "stale-token")
        .env("PARSNIP_AUTH_TOKEN_FILE", &file);
    stdout_of(cmd.args(["entity", "add", "x", "--type", "note"]));

    assert_eq!(
        proxy.connections(),
        0,
        "the proxy got a request for the loopback daemon: {:?}",
        proxy.requests()
    );
}

// ── F2: the query text is plain words ──────────────────────────────────────────

/// Add an entity with one observation to the default project of a local database.
fn add_note(dir: &Path, name: &str, observation: &str) {
    stdout_of(local(dir).args(["entity", "add", name, "--type", "note", "-o", observation]));
}

/// The names of the search results in the order of the output (JSON format).
fn search_order(cmd: &mut Command, args: &[&str]) -> Vec<String> {
    let out = stdout_of(cmd.args(["--format", "json", "search"]).args(args));
    let view: serde_json::Value =
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
    view["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|hit| hit["name"].as_str().unwrap().to_string())
        .collect()
}

fn plain_query_fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "status_note", "git status");
    add_note(dir.path(), "commit_note", "git commit -m fix");
    add_note(dir.path(), "alice", "an engineer");
    add_note(dir.path(), "audio", "-MP3 CR rows");
    add_note(dir.path(), "lang", "the kernel has c++ code in file x");
    dir
}

#[test]
fn f2_hyphen_before_a_word_is_not_a_negation() {
    let dir = plain_query_fixture();
    for mode in [None, Some("hybrid"), Some("fulltext")] {
        let mut args = vec!["git commit -m"];
        if let Some(mode) = mode {
            args.extend(["--mode", mode]);
        }
        assert_eq!(
            search_order(&mut local(dir.path()), &args),
            ["commit_note", "status_note"],
            "mode {mode:?}"
        );
    }
}

#[test]
fn f2_query_syntax_characters_are_plain_text() {
    let dir = plain_query_fixture();
    for (query, expected) in [
        ("name:alice", "alice"),
        ("-MP3", "audio"),
        ("CR -MP3", "audio"),
        ("c++ [x]", "lang"),
    ] {
        for mode in [None, Some("hybrid"), Some("fulltext")] {
            let mut args = vec![query];
            if let Some(mode) = mode {
                args.extend(["--mode", mode]);
            }
            assert_eq!(
                search_order(&mut local(dir.path()), &args),
                [expected],
                "query {query:?}, mode {mode:?}"
            );
        }
    }
}

/// The query with 1,500 parentheses stopped the daemon with a stack overflow.
#[test]
fn f2_deep_parentheses_do_not_stop_the_daemon() {
    let dir = plain_query_fixture();
    let daemon = start_daemon(dir.path(), None);
    let query = format!("{}kernel{}", "(".repeat(1500), ")".repeat(1500));

    for mode in ["hybrid", "fulltext", "exact", "fuzzy"] {
        let result = finish(remote(&daemon.url).args(["search", &query, "--mode", mode]));
        assert_exit(&result, 0);
        assert!(result.stderr.is_empty(), "mode {mode}: {}", result.stderr);
    }
    assert_eq!(
        search_order(&mut remote(&daemon.url), &[&query]),
        ["lang"],
        "the index finds the word between the parentheses"
    );

    // The daemon answers the next request.
    let listed = stdout_of(remote(&daemon.url).args(["entity", "list"]));
    assert!(listed.contains("5 found"), "{listed}");
}

// ── F3: hybrid does not lose what exact finds ──────────────────────────────────

#[test]
fn f3_hybrid_has_each_exact_result() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "learnmalay_note", "a language app");
    add_note(dir.path(), "relearning", "notes about memory");
    add_note(dir.path(), "study", "we learn rust");
    add_note(dir.path(), "study_more", "learn learn learn");
    add_note(dir.path(), "other", "no match");
    stdout_of(local(dir.path()).args([
        "-p", "work", "entity", "add", "learner", "--type", "note", "-o", "a person",
    ]));

    let exact = search_order(&mut local(dir.path()), &["learn", "--mode", "exact"]);
    assert_eq!(
        exact,
        ["learnmalay_note", "relearning", "study", "study_more"]
    );

    // The default mode: the ranked hits of the index, then the other exact matches.
    let expected = ["study_more", "study", "learnmalay_note", "relearning"];
    assert_eq!(search_order(&mut local(dir.path()), &["learn"]), expected);
    assert_eq!(
        search_order(&mut local(dir.path()), &["learn", "--mode", "hybrid"]),
        expected
    );

    // `fulltext` gives only the ranked hits.
    assert_eq!(
        search_order(&mut local(dir.path()), &["learn", "--mode", "fulltext"]),
        ["study_more", "study"]
    );

    // In all projects, the part-word match of the other project is also there.
    let all = search_order(&mut local(dir.path()), &["learn", "--all-projects"]);
    assert_eq!(all.len(), 5, "{all:?}");
    assert!(all.contains(&"learner".to_string()), "{all:?}");

    // The daemon gives the same list.
    let daemon = start_daemon(dir.path(), None);
    assert_eq!(search_order(&mut remote(&daemon.url), &["learn"]), expected);
}
