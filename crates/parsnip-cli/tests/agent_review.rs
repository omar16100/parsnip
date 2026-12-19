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
        // The query has 3,006 characters. The only text on stderr is the note that the
        // query is cut to the limit.
        assert_eq!(
            result.stderr.lines().count(),
            1,
            "mode {mode}: {}",
            result.stderr
        );
        assert!(
            result
                .stderr
                .starts_with("The query is longer than the limit"),
            "mode {mode}: {}",
            result.stderr
        );
    }

    // The request with all 1,500 parentheses goes to the daemon directly, with no cut by
    // the CLI. The daemon does not stop.
    for mode in ["hybrid", "fulltext"] {
        let answer = common::rpc(
            &daemon.url,
            "search/query",
            serde_json::json!({"query": {"text": query, "mode": mode}}),
        );
        assert_eq!(
            answer["result"]["entities"][0]["name"], "lang",
            "mode {mode}: {answer}"
        );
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
    add_note(dir.path(), "learnwords_note", "a language app");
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
        ["learnwords_note", "relearning", "study", "study_more"]
    );

    // The default mode: the ranked hits of the index, then the other exact matches.
    let expected = ["study_more", "study", "learnwords_note", "relearning"];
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

// ── F5: closed pipe, exact rule ────────────────────────────────────────────────

/// The write end of a pipe that has no reader. Each write to it fails, as a write to
/// stdout fails in `parsnip ... | true`.
fn closed_pipe() -> std::process::Stdio {
    let (reader, writer) = std::io::pipe().expect("make a pipe");
    drop(reader);
    std::process::Stdio::from(writer)
}

/// A "not found" result is a failure of the command. A reader that does not read the
/// message does not change that: `parsnip entity get nosuch | true` gave exit code 0.
#[test]
fn f5_not_found_and_already_exists_keep_exit_code_1_when_stdout_is_closed() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "seed", "a fact");
    stdout_of(local(dir.path()).args(["relation", "add", "seed", "seed", "-t", "is"]));

    for args in [
        vec!["entity", "get", "nosuch"],
        vec!["entity", "observe", "nosuch", "a fact"],
        vec!["entity", "delete", "nosuch", "--force"],
        vec!["entity", "add", "seed", "--type", "note"],
        vec!["relation", "delete", "seed", "seed", "-t", "other"],
        vec!["relation", "traverse", "nosuch"],
        vec!["project", "stats", "nope"],
        vec!["-p", "nope", "export"],
    ] {
        let result = finish(local(dir.path()).args(&args).stdout(closed_pipe()));
        assert_eq!(result.code, Some(1), "{args:?}: {}", result.stderr);
        assert_eq!(result.stderr, "", "{args:?}");
    }
}

/// The result of C9 stays: a command that succeeds, and whose reader closed the pipe, has
/// exit code 0 and no error text.
#[test]
fn f5_successful_output_to_a_closed_stdout_keeps_exit_code_0() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "seed", "a fact");

    for args in [
        vec!["entity", "list"],
        vec!["entity", "get", "seed"],
        vec!["--format", "json", "search", "fact"],
        vec!["export"],
        vec!["project", "list"],
        vec!["completions", "zsh"],
        vec!["config", "list"],
    ] {
        let result = finish(local(dir.path()).args(&args).stdout(closed_pipe()));
        assert_eq!(result.code, Some(0), "{args:?}: {}", result.stderr);
        assert_eq!(result.stderr, "", "{args:?}");
    }
}

/// `export -o FILE` writes a file, not stdout. A write error of that file is a failure:
/// the export is not complete. It was exit code 0 when the error was a broken pipe.
#[cfg(unix)]
#[test]
fn f5_export_to_a_fifo_whose_reader_is_gone_is_an_error() {
    let dir = TempDir::new().unwrap();
    // The export is larger than a pipe buffer, so the write cannot end before the reader
    // goes away.
    let entities: Vec<serde_json::Value> = (0..300)
        .map(|i| {
            serde_json::json!({
                "name": format!("bulk_{i:03}"),
                "entityType": "note",
                "observations": [format!("observation {i} {}", "y".repeat(1000))],
            })
        })
        .collect();
    let import_file = dir.path().join("bulk.json");
    std::fs::write(
        &import_file,
        serde_json::json!({
            "version": "1.0",
            "projects": [{"name": "default", "entities": entities, "relations": []}]
        })
        .to_string(),
    )
    .unwrap();
    stdout_of(local(dir.path()).arg("import").arg(&import_file));

    let fifo = dir.path().join("export.fifo");
    let made = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(made.success());

    let mut child = local(dir.path())
        .args(["export", "-o"])
        .arg(&fifo)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn parsnip");
    // The open for read ends when the child opens the fifo for write. Then the reader
    // goes away with no read. The open is in a thread with a time limit: if the child
    // stops before it opens the fifo, the open has no end.
    let (opened_tx, opened_rx) = std::sync::mpsc::channel();
    let reader_path = fifo.clone();
    std::thread::spawn(move || {
        let _ = opened_tx.send(std::fs::File::open(&reader_path).map(drop));
    });
    match opened_rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(opened) => opened.expect("open the fifo"),
        Err(_) => {
            let _ = child.kill();
            let out = child.wait_with_output().unwrap();
            panic!(
                "the child did not open the fifo. stderr: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stderr.starts_with("Error:"), "{stderr}");
    assert!(
        !stdout.contains("Exported to"),
        "a failed export must not report success: {stdout}"
    );
}

/// `eprintln!` panics when stderr is a closed pipe, and the release build then ends with
/// SIGABRT: `parsnip -p nope entity list 2>&1 | head -0` gave exit code 134.
#[test]
fn f5_closed_stderr_does_not_stop_the_program() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "seed", "a fact");

    // The note about the project goes to the closed stderr. The result is on stdout.
    let result = finish(
        local(dir.path())
            .args(["-p", "nope", "entity", "list"])
            .stderr(closed_pipe()),
    );
    assert_eq!(result.code, Some(0), "{}", result.stdout);
    assert_eq!(result.stdout, "No entities found in project 'nope'\n");

    // stdout and stderr are one closed pipe, as in `2>&1 | head -0`.
    let result = finish(
        local(dir.path())
            .args(["-p", "nope", "entity", "list"])
            .stdout(closed_pipe())
            .stderr(closed_pipe()),
    );
    assert_eq!(result.code, Some(0));

    // A "not found" result with a closed stderr keeps its message and its exit code.
    let result = finish(
        local(dir.path())
            .args(["-p", "nope", "entity", "get", "x"])
            .stderr(closed_pipe()),
    );
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert_eq!(result.stdout, "Entity 'x' not found in project 'nope'\n");

    // An error line, a usage message and the log lines go to the closed stderr.
    let unreachable = format!("http://127.0.0.1:{}", common::free_port());
    for (mut cmd, code) in [
        (remote(&unreachable), 1),
        (local(dir.path()), 2),
        (local(dir.path()), 1),
        (local(dir.path()), 0),
    ]
    .into_iter()
    .zip([
        vec!["entity", "list"],
        vec!["--format", "csv", "entity", "get", "seed"],
        vec!["config", "get", "no_such_key"],
        vec!["-vvv", "entity", "list"],
    ])
    .map(|((mut cmd, code), args)| {
        cmd.args(&args);
        (cmd, code)
    }) {
        let result = finish(cmd.stderr(closed_pipe()));
        assert_eq!(
            result.code,
            Some(code),
            "{:?}: {}",
            cmd.get_args().collect::<Vec<_>>(),
            result.stdout
        );
    }
}

// ── F6: a daemon that is older than the client ─────────────────────────────────

const OLDER_DAEMON_NOTE: &str = "The daemon is older than this client";

/// A fake daemon with the given capabilities that answers each search with no result.
fn search_daemon(capabilities: &[&str]) -> FakeDaemon {
    FakeDaemon::start(capabilities, None, |method, _| match method {
        "search/query" => serde_json::json!({"entities": []}),
        _ => serde_json::Value::Null,
    })
}

/// The modes of the `search/query` requests that the fake daemon got.
fn requested_modes(daemon: &FakeDaemon) -> Vec<String> {
    daemon
        .requests()
        .iter()
        .filter(|r| r.rpc_method.as_deref() == Some("search/query"))
        .map(|r| {
            r.params["query"]["mode"]
                .as_str()
                .unwrap_or("?")
                .to_string()
        })
        .collect()
}

/// A daemon of 0.2.0 runs `hybrid` as its old full-text search: a part of a word gives
/// no result and some query texts are errors. Its users had `exact` as the default.
#[test]
fn f6_search_with_no_mode_uses_exact_on_an_older_daemon() {
    let old = search_daemon(&["storage/v1", "search/v1"]);

    let result = finish(remote(&old.url).args(["search", "learn", "--all-projects"]));
    assert_exit(&result, 0);
    assert_eq!(requested_modes(&old), ["exact"]);
    assert_eq!(
        result.stderr.matches(OLDER_DAEMON_NOTE).count(),
        1,
        "one note on stderr: {}",
        result.stderr
    );
    assert!(result.stderr.contains("--mode exact"), "{}", result.stderr);
    assert_eq!(result.stdout, "No results found in all projects\n");
}

#[test]
fn f6_explicit_mode_goes_to_an_older_daemon_with_no_note() {
    for (args, mode) in [
        (vec!["--mode", "hybrid"], "hybrid"),
        (vec!["--mode", "fulltext"], "fulltext"),
        (vec!["--mode", "exact"], "exact"),
        (vec!["--fuzzy"], "fuzzy"),
    ] {
        let old = search_daemon(&["storage/v1", "search/v1"]);
        let result = finish(
            remote(&old.url)
                .args(["search", "learn", "--all-projects"])
                .args(&args),
        );
        assert_exit(&result, 0);
        assert_eq!(requested_modes(&old), [mode], "{args:?}");
        assert!(
            !result.stderr.contains(OLDER_DAEMON_NOTE),
            "{args:?}: {}",
            result.stderr
        );
    }
}

#[test]
fn f6_search_with_no_mode_uses_hybrid_on_a_current_daemon() {
    let current = search_daemon(&["storage/v1", "search/v1", "search/v2"]);
    let result = finish(remote(&current.url).args(["search", "learn", "--all-projects"]));
    assert_exit(&result, 0);
    assert_eq!(requested_modes(&current), ["hybrid"]);
    assert_eq!(result.stderr, "");
}

#[test]
fn f6_real_daemon_has_the_new_capabilities() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "relearning", "notes about memory");
    let daemon = start_daemon(dir.path(), None);

    let health = Command::new("curl")
        .args(["-s", "-m", "5", "--noproxy", "*"])
        .arg(format!("{}/health", daemon.url))
        .output()
        .unwrap();
    let health: serde_json::Value = serde_json::from_slice(&health.stdout).unwrap();
    let capabilities: Vec<&str> = health["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(capabilities.contains(&"search/v2"), "{capabilities:?}");
    assert!(capabilities.contains(&"storage/v2"), "{capabilities:?}");
    assert!(capabilities.contains(&"search/v1"), "{capabilities:?}");
    assert!(capabilities.contains(&"storage/v1"), "{capabilities:?}");

    // The default mode against it is hybrid: a part of a word gives a result, no note.
    let result = finish(remote(&daemon.url).args(["search", "learn"]));
    assert_exit(&result, 0);
    assert!(result.stdout.contains("relearning"), "{}", result.stdout);
    assert_eq!(result.stderr, "");
}

// ── F7: output and exit codes ──────────────────────────────────────────────────

/// (a) A note about a tag was on stdout before the JSON, so the output was not JSON.
#[test]
fn f7_tag_not_found_note_goes_to_stderr() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "x", "a fact");

    let result = finish(local(dir.path()).args([
        "--format",
        "json",
        "entity",
        "update",
        "x",
        "--remove-tag",
        "absent",
        "--add-tag",
        "new",
    ]));
    assert_exit(&result, 0);
    let view: serde_json::Value = serde_json::from_str(&result.stdout)
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", result.stdout));
    assert_eq!(view["message"], "Updated entity 'x':");
    assert_eq!(result.stderr, "Tag 'absent' not found on entity\n");

    // The table output has the note on stderr also.
    let result =
        finish(local(dir.path()).args(["entity", "update", "x", "--remove-tag", "absent"]));
    assert_exit(&result, 0);
    assert_eq!(result.stdout, "No changes specified\n");
    assert_eq!(result.stderr, "Tag 'absent' not found on entity\n");
}

/// (b) A delete with no `--force` deletes nothing. Exit code 0 told a script that the
/// delete was done.
#[test]
fn f7_delete_with_no_force_gives_exit_code_1() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "x", "a fact");

    let result = finish(local(dir.path()).args(["entity", "delete", "x"]));
    assert_exit(&result, 1);
    assert_eq!(
        result.stdout,
        "Use --force to confirm deletion of entity 'x'\n"
    );
    assert!(!result.stderr.contains("Error:"), "{}", result.stderr);
    stdout_of(local(dir.path()).args(["entity", "get", "x"]));

    let result = finish(local(dir.path()).args(["project", "delete", "default"]));
    assert_exit(&result, 1);
    assert_eq!(
        result.stdout,
        "Project 'default' has 1 entities and 0 relations\nUse --force to confirm deletion\n"
    );
    assert!(!result.stderr.contains("Error:"), "{}", result.stderr);
    stdout_of(local(dir.path()).args(["project", "stats", "default"]));

    // With --force the two commands delete and give exit code 0.
    stdout_of(local(dir.path()).args(["entity", "delete", "x", "--force"]));
    stdout_of(local(dir.path()).args(["project", "delete", "default", "--force"]));
}

/// (c) A search with only `--type` printed a request for a query and did no search.
#[test]
fn f7_search_by_type_only_gives_the_entities_of_that_type() {
    let dir = TempDir::new().unwrap();
    for (name, entity_type) in [("alice", "Person"), ("bob", "person"), ("acme", "company")] {
        stdout_of(local(dir.path()).args(["entity", "add", name, "--type", entity_type]));
    }

    for mode in [
        None,
        Some("exact"),
        Some("fuzzy"),
        Some("fulltext"),
        Some("hybrid"),
    ] {
        let mut args = vec!["--type", "person"];
        if let Some(mode) = mode {
            args.extend(["--mode", mode]);
        }
        let mut names = search_order(&mut local(dir.path()), &args);
        names.sort();
        assert_eq!(names, ["alice", "bob"], "mode {mode:?}");
    }

    let table = stdout_of(local(dir.path()).args(["search", "--type", "company"]));
    assert_eq!(
        table,
        "Search results for type 'company' in default (1 found):\n  acme (company)\n"
    );

    // The daemon gives the same output.
    let daemon = start_daemon(dir.path(), None);
    let remote_table = stdout_of(remote(&daemon.url).args(["search", "--type", "company"]));
    assert_eq!(remote_table, table);
}

#[test]
fn f7_search_with_no_query_no_tag_and_no_type_gives_exit_code_1() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "x", "a fact");

    for args in [
        vec!["search"],
        vec!["search", "--all-projects", "--limit", "5"],
    ] {
        let result = finish(local(dir.path()).args(&args));
        assert_exit(&result, 1);
        assert_eq!(
            result.stdout, "Please provide a search query, --tag or --type\n",
            "{args:?}"
        );
        assert!(!result.stderr.contains("Error:"), "{}", result.stderr);
    }
}

/// (d) `project use` printed "Default project set to" and no command read that value.
#[test]
fn f7_project_use_says_that_it_has_no_effect() {
    let dir = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    stdout_of(local(dir.path()).args(["project", "create", "work"]));

    let result = finish(
        local(dir.path())
            .env("XDG_CONFIG_HOME", home.path())
            .args(["project", "use", "work"]),
    );
    assert_exit(&result, 1);
    assert!(result.stdout.contains("has no effect"), "{}", result.stdout);
    assert!(result.stdout.contains("-p work"), "{}", result.stdout);
    assert!(
        !result.stdout.contains("Default project set to"),
        "{}",
        result.stdout
    );
    assert!(!result.stderr.contains("Error:"), "{}", result.stderr);
    assert!(
        !home.path().join("parsnip").exists(),
        "the command must not write the config file"
    );
}

/// (e) A key that is known and not set is not an unknown key.
#[test]
fn f7_config_get_of_a_key_that_is_not_set_prints_not_set() {
    let dir = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let config = |args: &[&str]| {
        let mut cmd = local(dir.path());
        cmd.env("XDG_CONFIG_HOME", home.path())
            .arg("config")
            .args(args);
        finish(&mut cmd)
    };

    for key in ["auth_token_file", "server_url", "data_dir"] {
        let result = config(&["get", key]);
        assert_exit(&result, 0);
        assert_eq!(result.stdout, "(not set)\n", "{key}");
        assert_eq!(result.stderr, "", "{key}");
    }

    let result = config(&["get", "no_such_key"]);
    assert_exit(&result, 1);
    assert!(result.stderr.contains("Unknown config key: no_such_key"));

    let result = config(&["get", "default_project"]);
    assert_eq!(result.stdout, "default\n");
}

// ── F8: --limit ────────────────────────────────────────────────────────────────

/// The number in the heading of the search table: `(N found)`.
fn found_count(table: &str) -> usize {
    let heading = table.lines().next().unwrap_or_default();
    let start = heading
        .rfind('(')
        .unwrap_or_else(|| panic!("no count in: {heading}"));
    heading[start + 1..]
        .split_whitespace()
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no count in: {heading}"))
}

/// `search bulk --limit 150` with 130 matches printed `(100 found)`: the engines used the
/// default page size of 100 and did not know the limit of the command.
#[test]
fn f8_limit_above_100_gives_more_than_100_results() {
    let dir = TempDir::new().unwrap();
    let entities: Vec<serde_json::Value> = (0..130)
        .map(|i| {
            serde_json::json!({
                "name": format!("bulk_{i:03}"),
                "entityType": "note",
                "observations": ["bulk data"],
            })
        })
        .collect();
    let file = dir.path().join("bulk.json");
    std::fs::write(
        &file,
        serde_json::json!({
            "version": "1.0",
            "projects": [{"name": "default", "entities": entities, "relations": []}]
        })
        .to_string(),
    )
    .unwrap();
    stdout_of(local(dir.path()).arg("import").arg(&file));

    let count = |cmd: &mut Command, args: &[&str]| -> usize {
        let table = stdout_of(cmd.arg("search").args(args));
        let count = found_count(&table);
        assert_eq!(table.lines().count(), count + 1, "one line for each result");
        count
    };

    for mode in ["hybrid", "exact", "fulltext", "fuzzy"] {
        let with = |limit: &str| {
            count(
                &mut local(dir.path()),
                &["bulk", "--mode", mode, "--limit", limit],
            )
        };
        assert_eq!(with("150"), 130, "mode {mode}");
        assert_eq!(with("120"), 120, "mode {mode}");
        assert_eq!(with("7"), 7, "mode {mode}");
        assert_eq!(
            count(&mut local(dir.path()), &["bulk", "--mode", mode]),
            100,
            "mode {mode}: the default limit is 100"
        );
    }
    assert_eq!(
        count(
            &mut local(dir.path()),
            &["--type", "note", "--limit", "150"]
        ),
        130
    );
    assert_eq!(
        count(
            &mut local(dir.path()),
            &["bulk", "--all-projects", "--limit", "150"]
        ),
        130
    );

    // A limit above the maximum page size is cut to it, with a note on stderr.
    let result = finish(local(dir.path()).args(["search", "bulk", "--limit", "5000"]));
    assert_exit(&result, 0);
    assert_eq!(found_count(&result.stdout), 130);
    assert!(
        result.stderr.contains("1000"),
        "the note must name the maximum: {}",
        result.stderr
    );
    let result = finish(local(dir.path()).args(["search", "bulk", "--limit", "1000"]));
    assert_eq!(result.stderr, "", "no note for a limit that is permitted");

    // The daemon gives the same numbers.
    let daemon = start_daemon(dir.path(), None);
    for mode in ["hybrid", "exact", "fulltext", "fuzzy"] {
        assert_eq!(
            count(
                &mut remote(&daemon.url),
                &["bulk", "--mode", mode, "--limit", "150"]
            ),
            130,
            "remote, mode {mode}"
        );
        assert_eq!(
            count(
                &mut remote(&daemon.url),
                &["bulk", "--mode", mode, "--limit", "7"]
            ),
            7,
            "remote, mode {mode}"
        );
    }
}

// ── F9: atomic entity changes ──────────────────────────────────────────────────

/// Run one command for each argument list at the same time. Give the results in the
/// order of the input.
fn run_in_parallel(url: &str, commands: Vec<Vec<String>>) -> Vec<Finished> {
    let handles: Vec<_> = commands
        .into_iter()
        .map(|args| {
            let url = url.to_string();
            std::thread::spawn(move || finish(remote(&url).args(&args)))
        })
        .collect();
    handles.into_iter().map(|h| h.join().unwrap()).collect()
}

fn entity_json(cmd: &mut Command, name: &str) -> serde_json::Value {
    let out = stdout_of(cmd.args(["--format", "json", "entity", "get", name]));
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
}

fn strings(value: &serde_json::Value, field: Option<&str>) -> Vec<String> {
    let mut list: Vec<String> = value
        .as_array()
        .expect("array")
        .iter()
        .map(|item| match field {
            Some(field) => item[field].as_str().unwrap().to_string(),
            None => item.as_str().unwrap().to_string(),
        })
        .collect();
    list.sort();
    list
}

/// The CLI read the entity and saved it in two requests. Two clients that did this at the
/// same time each saved their copy, and one observation was lost: 20 parallel
/// `entity observe` kept 4 observations.
#[test]
fn f9_parallel_entity_observe_keeps_each_observation() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    stdout_of(remote(&daemon.url).args(["entity", "add", "target", "--type", "note"]));

    let commands = (0..20)
        .map(|i| {
            ["entity", "observe", "target"]
                .iter()
                .map(|s| s.to_string())
                .chain([format!("obs {i:02}")])
                .collect()
        })
        .collect();
    for result in run_in_parallel(&daemon.url, commands) {
        assert_exit(&result, 0);
    }

    let detail = entity_json(&mut remote(&daemon.url), "target");
    let expected: Vec<String> = (0..20).map(|i| format!("obs {i:02}")).collect();
    assert_eq!(strings(&detail["observations"], Some("content")), expected);
}

#[test]
fn f9_parallel_entity_update_keeps_each_change() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    stdout_of(remote(&daemon.url).args(["entity", "add", "target", "--type", "note"]));

    let commands = (0..12)
        .map(|i| {
            vec![
                "entity".to_string(),
                "update".to_string(),
                "target".to_string(),
                "--add-tag".to_string(),
                format!("tag{i:02}"),
                "--add-obs".to_string(),
                format!("fact {i:02}"),
            ]
        })
        .collect();
    for result in run_in_parallel(&daemon.url, commands) {
        assert_exit(&result, 0);
    }

    let detail = entity_json(&mut remote(&daemon.url), "target");
    let tags: Vec<String> = (0..12).map(|i| format!("tag{i:02}")).collect();
    let facts: Vec<String> = (0..12).map(|i| format!("fact {i:02}")).collect();
    assert_eq!(strings(&detail["tags"], None), tags);
    assert_eq!(strings(&detail["observations"], Some("content")), facts);
}

/// 10 parallel `entity add dup` printed `Created entity` 6 times: each client saw no
/// entity and then saved its own.
#[test]
fn f9_parallel_entity_add_creates_the_entity_one_time() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    // The project exists, so the test is of the entity and not of the project.
    stdout_of(remote(&daemon.url).args(["entity", "add", "seed", "--type", "note"]));

    let commands = (0..10)
        .map(|i| {
            vec![
                "entity".to_string(),
                "add".to_string(),
                "dup".to_string(),
                "--type".to_string(),
                "note".to_string(),
                "-o".to_string(),
                format!("from client {i}"),
            ]
        })
        .collect();
    let results = run_in_parallel(&daemon.url, commands);

    let created: Vec<&Finished> = results.iter().filter(|r| r.code == Some(0)).collect();
    let refused: Vec<&Finished> = results.iter().filter(|r| r.code == Some(1)).collect();
    assert_eq!(created.len(), 1, "exactly one client creates the entity");
    assert_eq!(refused.len(), 9, "the other clients get \"already exists\"");
    assert!(created[0]
        .stdout
        .starts_with("Created entity: dup (type: note)"));
    for result in &refused {
        assert!(
            result
                .stdout
                .starts_with("Entity 'dup' already exists in project 'default'."),
            "{}",
            result.stdout
        );
        assert!(!result.stderr.contains("Error:"), "{}", result.stderr);
    }

    // The entity has the observation of the one client that created it.
    let detail = entity_json(&mut remote(&daemon.url), "dup");
    let observations = strings(&detail["observations"], Some("content"));
    assert_eq!(observations.len(), 1, "{observations:?}");
    assert!(created[0].stdout.contains(&observations[0]));
}

#[test]
fn f9_replace_and_the_other_results_are_as_before() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    let url = &daemon.url;
    stdout_of(remote(url).args([
        "entity", "add", "x", "--type", "note", "-o", "first", "--tag", "old",
    ]));

    // --replace still replaces.
    let replaced = stdout_of(remote(url).args([
        "entity",
        "add",
        "x",
        "--type",
        "other",
        "-o",
        "second",
        "--replace",
    ]));
    assert_eq!(replaced, "Created entity: x (type: other)\n  - second\n");
    let detail = entity_json(&mut remote(url), "x");
    assert_eq!(detail["entityType"], "other");
    assert_eq!(
        strings(&detail["observations"], Some("content")),
        ["second"]
    );
    assert_eq!(strings(&detail["tags"], None), Vec::<String>::new());

    // observe and update print what they printed before.
    let observed = stdout_of(remote(url).args(["entity", "observe", "x", "third"]));
    assert_eq!(observed, "Added observation to x: third\n");
    let updated = finish(remote(url).args([
        "entity",
        "update",
        "x",
        "--add-obs",
        "fourth",
        "--add-tag",
        "new",
        "--remove-tag",
        "absent",
        "--set-type",
        "final",
    ]));
    assert_exit(&updated, 0);
    assert_eq!(
        updated.stdout,
        "Updated entity 'x':\n  - added observation: fourth\n  - added tag: new\n  - set type: final\n"
    );
    assert_eq!(updated.stderr, "Tag 'absent' not found on entity\n");
    let removed = stdout_of(remote(url).args(["entity", "update", "x", "--remove-tag", "new"]));
    assert_eq!(removed, "Updated entity 'x':\n  - removed tag: new\n");

    let detail = entity_json(&mut remote(url), "x");
    assert_eq!(detail["entityType"], "final");
    assert_eq!(
        strings(&detail["observations"], Some("content")),
        ["fourth", "second", "third"]
    );

    // "not found" and "no changes" are as before.
    let result = finish(remote(url).args(["entity", "observe", "absent", "a fact"]));
    assert_exit(&result, 1);
    assert_eq!(
        result.stdout,
        "Entity 'absent' not found in project 'default'\n"
    );
    let result = finish(remote(url).args(["entity", "update", "x"]));
    assert_exit(&result, 0);
    assert_eq!(result.stdout, "No changes specified\n");
}

/// The local database has the same results: one function has the logic.
#[test]
fn f9_local_mode_has_the_same_results() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "x", "first");

    let result = finish(local(dir.path()).args(["entity", "add", "x", "--type", "note"]));
    assert_exit(&result, 1);
    assert!(
        result.stdout.contains("already exists"),
        "{}",
        result.stdout
    );

    stdout_of(local(dir.path()).args(["entity", "observe", "x", "second"]));
    stdout_of(local(dir.path()).args([
        "entity",
        "update",
        "x",
        "--add-tag",
        "t",
        "--add-obs",
        "third",
    ]));
    let detail = entity_json(&mut local(dir.path()), "x");
    assert_eq!(
        strings(&detail["observations"], Some("content")),
        ["first", "second", "third"]
    );
    assert_eq!(strings(&detail["tags"], None), ["t"]);
}

/// The requests of `entity observe` to a daemon: one `storage/mutate_entity` when the
/// daemon has `storage/v2`, and the old read and save requests when it is older.
#[test]
fn f9_client_uses_the_new_method_only_when_the_daemon_has_it() {
    use parsnip_core::{Entity, Project};

    let project = Project::new("default");
    let entity = Entity::new(project.id.clone(), "x", "note");
    let handler = move |method: &str, _: &serde_json::Value| match method {
        "storage/get_project" | "storage/get_or_create_project" => {
            serde_json::to_value(&project).unwrap()
        }
        "storage/get_entity" => serde_json::to_value(&entity).unwrap(),
        "storage/mutate_entity" => {
            serde_json::json!({"outcome": "updated", "changes": ["added observation: a fact"]})
        }
        _ => serde_json::Value::Null,
    };

    let old = FakeDaemon::start(&["storage/v1", "search/v1"], None, handler.clone());
    let result = finish(remote(&old.url).args(["entity", "observe", "x", "a fact"]));
    assert_exit(&result, 0);
    assert_eq!(result.stdout, "Added observation to x: a fact\n");
    assert_eq!(
        old.accepted_methods(),
        [
            "storage/get_project",
            "storage/get_entity",
            "storage/save_entity"
        ]
    );

    let current = FakeDaemon::start(
        &["storage/v1", "search/v1", "search/v2", "storage/v2"],
        None,
        handler,
    );
    let result = finish(remote(&current.url).args(["entity", "observe", "x", "a fact"]));
    assert_exit(&result, 0);
    assert_eq!(result.stdout, "Added observation to x: a fact\n");
    assert_eq!(
        current.accepted_methods(),
        ["storage/get_project", "storage/mutate_entity"]
    );
    let request = current
        .requests()
        .into_iter()
        .find(|r| r.rpc_method.as_deref() == Some("storage/mutate_entity"))
        .unwrap();
    assert_eq!(request.params["name"], "x");
    assert_eq!(
        request.params["add_observations"],
        serde_json::json!(["a fact"])
    );
}

// ── F10: storage/save_project checks the name of a new project ─────────────────

#[test]
fn f10_daemon_refuses_save_project_for_a_new_project_with_an_invalid_name() {
    use parsnip_core::Project;

    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);

    for name in ["", " raw rpc ", "trailing "] {
        let answer = common::rpc(
            &daemon.url,
            "storage/save_project",
            serde_json::json!({ "project": Project::new(name) }),
        );
        assert_eq!(
            answer["error"]["data"]["kind"], "InvalidParams",
            "{name:?}: {answer}"
        );
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(message.starts_with("Project name"), "{name:?}: {answer}");
    }
    let projects = stdout_of(remote(&daemon.url).args(["project", "list"]));
    assert!(projects.starts_with("No projects found"), "{projects}");

    // A valid name is saved, and the CLI commands that save a project still work.
    let answer = common::rpc(
        &daemon.url,
        "storage/save_project",
        serde_json::json!({ "project": Project::new("by rpc") }),
    );
    assert!(answer["error"].is_null(), "{answer}");
    stdout_of(remote(&daemon.url).args(["project", "create", "by_cli", "--description", "text"]));
    let projects = stdout_of(remote(&daemon.url).args(["project", "list"]));
    assert!(projects.contains("by rpc"), "{projects}");
    assert!(projects.contains("by_cli - text"), "{projects}");
}

// ── G1: a limit for parallel index builds ──────────────────────────────────────

/// Import `count` entities with the observation `text` into the default project.
fn import_bulk(dir: &Path, count: usize, text: &str) {
    let entities: Vec<serde_json::Value> = (0..count)
        .map(|i| {
            serde_json::json!({
                "name": format!("bulk_{i:04}"),
                "entityType": "note",
                "observations": [format!("{text} number {i}")],
            })
        })
        .collect();
    let file = dir.join("bulk-import.json");
    std::fs::write(
        &file,
        serde_json::json!({
            "version": "1.0",
            "projects": [{"name": "default", "entities": entities, "relations": []}]
        })
        .to_string(),
    )
    .unwrap();
    stdout_of(local(dir).arg("import").arg(&file));
}

/// The daemon makes 4 indexes at the same time at most. A search that waits for its turn
/// gives its result; it does not fail.
#[test]
fn g1_forty_parallel_searches_all_give_the_correct_result() {
    let dir = TempDir::new().unwrap();
    import_bulk(dir.path(), 600, "kernel notes about scheduling");
    add_note(
        dir.path(),
        "target_note",
        "the only text with the word zebra",
    );
    let daemon = start_daemon(dir.path(), None);

    let expected_zebra = "Search results for 'zebra' in default (1 found):\n  target_note (note)\n";
    let single_kernel = stdout_of(remote(&daemon.url).args(["search", "kernel", "--limit", "5"]));
    assert_eq!(found_count(&single_kernel), 5);

    let commands = (0..40)
        .map(|i| {
            let (query, mode) = match i % 4 {
                0 => ("zebra", "hybrid"),
                1 => ("zebra", "fulltext"),
                2 => ("kernel", "hybrid"),
                _ => ("kernel", "fulltext"),
            };
            ["search", query, "--mode", mode, "--limit", "5"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        })
        .collect();
    for (i, result) in run_in_parallel(&daemon.url, commands).iter().enumerate() {
        assert_exit(result, 0);
        assert_eq!(result.stderr, "", "search {i}");
        if i % 4 < 2 {
            assert_eq!(result.stdout, expected_zebra, "search {i}");
        } else {
            assert_eq!(result.stdout, single_kernel, "search {i}");
        }
    }

    // The daemon answers after the load.
    let listed = stdout_of(remote(&daemon.url).args(["entity", "list", "--limit", "1"]));
    assert!(listed.contains("1 found"), "{listed}");
}

// ── G2: a refusal into a closed pipe ───────────────────────────────────────────

/// `parsnip project delete pp | true` gave exit code 0: the first line of the message was
/// a write that returned the closed-pipe result before the refusal. The exit code of a
/// refusal must be the same with a reader and with no reader.
#[test]
fn g2_refusals_keep_exit_code_1_when_stdout_is_closed() {
    let dir = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    stdout_of(local(dir.path()).args(["-p", "pp", "entity", "add", "x", "--type", "note"]));

    for args in [
        vec!["project", "delete", "pp"],
        vec!["-p", "pp", "entity", "delete", "x"],
        vec!["project", "use", "pp"],
        vec!["search"],
        vec!["-p", "pp", "search", "--limit", "3"],
    ] {
        let mut with_reader = local(dir.path());
        with_reader.env("XDG_CONFIG_HOME", home.path()).args(&args);
        let open = finish(&mut with_reader);
        assert_eq!(
            open.code,
            Some(1),
            "{args:?} with a reader: {}",
            open.stdout
        );
        assert!(
            !open.stdout.is_empty(),
            "{args:?}: the refusal has a message"
        );

        let mut no_reader = local(dir.path());
        no_reader
            .env("XDG_CONFIG_HOME", home.path())
            .args(&args)
            .stdout(closed_pipe());
        let closed = finish(&mut no_reader);
        assert_eq!(
            closed.code,
            Some(1),
            "{args:?} with no reader: {}",
            closed.stderr
        );
        assert_eq!(closed.stderr, "", "{args:?}");
    }

    // Nothing was deleted.
    stdout_of(local(dir.path()).args(["-p", "pp", "entity", "get", "x"]));
}

// ── G3: the entity lock covers each write of an entity in the daemon ───────────

/// One MCP tool call to a daemon. Give the text of the tool result.
fn mcp_tool(url: &str, name: &str, arguments: serde_json::Value) -> String {
    let answer = common::rpc(
        url,
        "tools/call",
        serde_json::json!({"name": name, "arguments": arguments}),
    );
    assert!(answer["error"].is_null(), "{name}: {answer}");
    assert!(
        answer["result"].get("isError").is_none(),
        "{name}: {answer}"
    );
    answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The MCP tool `add_observations` did its own read and save. In parallel with the
/// `entity observe` of the CLI, observations were lost.
#[test]
fn g3_cli_observe_and_mcp_add_observations_in_parallel_keep_each_observation() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    stdout_of(remote(&daemon.url).args(["entity", "add", "target", "--type", "note"]));

    let mut handles = Vec::new();
    for i in 0..15 {
        let url = daemon.url.clone();
        handles.push(std::thread::spawn(move || {
            let result = finish(
                remote(&url)
                    .args(["entity", "observe", "target"])
                    .arg(format!("cli {i:02}")),
            );
            assert_exit(&result, 0);
        }));
        let url = daemon.url.clone();
        handles.push(std::thread::spawn(move || {
            let text = mcp_tool(
                &url,
                "add_observations",
                serde_json::json!({"observations": [
                    {"entityName": "target", "observations": [format!("mcp {i:02}")]}
                ]}),
            );
            assert!(text.contains("Added 1 observations"), "{text}");
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let detail = entity_json(&mut remote(&daemon.url), "target");
    let mut expected: Vec<String> = (0..15)
        .flat_map(|i| [format!("cli {i:02}"), format!("mcp {i:02}")])
        .collect();
    expected.sort();
    assert_eq!(strings(&detail["observations"], Some("content")), expected);
}

/// A delete in parallel with observes. After a successful delete the entity is absent:
/// an observe that read the entity before the delete does not put it back, and an observe
/// after the delete gives "not found".
#[test]
fn g3_entity_is_absent_after_a_delete_that_ran_in_parallel_with_observes() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    stdout_of(remote(&daemon.url).args(["entity", "add", "seed", "--type", "note"]));

    for round in 0..12 {
        let name = format!("victim_{round:02}");
        stdout_of(remote(&daemon.url).args(["entity", "add", &name, "--type", "note"]));

        let mut commands: Vec<Vec<String>> = (0..6)
            .map(|i| {
                vec![
                    "entity".to_string(),
                    "observe".to_string(),
                    name.clone(),
                    format!("obs {i}"),
                ]
            })
            .collect();
        commands.insert(
            3,
            vec![
                "entity".to_string(),
                "delete".to_string(),
                name.clone(),
                "--force".to_string(),
            ],
        );
        let results = run_in_parallel(&daemon.url, commands);

        // The delete is successful: the entity was there.
        assert_exit(&results[3], 0);
        for (i, result) in results.iter().enumerate() {
            if i == 3 {
                continue;
            }
            // Before the delete: success. After the delete: "not found".
            match result.code {
                Some(0) => assert!(result.stdout.starts_with("Added observation to")),
                Some(1) => assert_eq!(
                    result.stdout,
                    format!("Entity '{name}' not found in project 'default'\n")
                ),
                other => panic!("round {round}: exit code {other:?}: {}", result.stderr),
            }
        }

        let after = finish(remote(&daemon.url).args(["entity", "get", &name]));
        assert_eq!(
            after.code,
            Some(1),
            "round {round}: the entity is there after its delete: {}",
            after.stdout
        );
    }
}

const OLDER_DAEMON_WRITE_NOTE: &str = "it has no storage/v2";

/// Against a daemon with no `storage/v2` the client reads and then saves, and a parallel
/// change can be lost (30 parallel observes against a daemon of 0.2.0 kept 3). The user
/// gets one note about that for each process.
#[test]
fn g3_entity_change_on_an_older_daemon_prints_one_note() {
    use parsnip_core::{Entity, Project};

    let project = Project::new("default");
    let entity = Entity::new(project.id.clone(), "x", "note");
    let handler = move |method: &str, params: &serde_json::Value| match method {
        "storage/get_project" | "storage/get_or_create_project" => {
            serde_json::to_value(&project).unwrap()
        }
        "storage/get_entity" => serde_json::to_value(&entity).unwrap(),
        "storage/mutate_entity" if params["create"].is_object() => {
            serde_json::json!({"outcome": "created"})
        }
        "storage/mutate_entity" => {
            serde_json::json!({"outcome": "updated", "changes": ["added tag: t"]})
        }
        _ => serde_json::Value::Null,
    };

    for args in [
        vec!["entity", "observe", "x", "a fact"],
        vec![
            "entity",
            "update",
            "x",
            "--add-tag",
            "t",
            "--add-obs",
            "a fact",
        ],
        vec!["entity", "add", "x", "--type", "note", "--replace"],
    ] {
        let old = FakeDaemon::start(&["storage/v1", "search/v1"], None, handler.clone());
        let result = finish(remote(&old.url).args(&args));
        assert_exit(&result, 0);
        assert_eq!(
            result.stderr.matches(OLDER_DAEMON_WRITE_NOTE).count(),
            1,
            "{args:?}: one note on stderr: {}",
            result.stderr
        );
        assert!(result.stderr.contains("can be lost"), "{}", result.stderr);
        assert!(old
            .accepted_methods()
            .contains(&"storage/save_entity".to_string()));

        let current = FakeDaemon::start(
            &["storage/v1", "search/v1", "search/v2", "storage/v2"],
            None,
            handler.clone(),
        );
        let result = finish(remote(&current.url).args(&args));
        assert_eq!(result.stderr, "", "{args:?}: no note for a current daemon");
    }

    // A command that changes no entity has no note.
    let old = FakeDaemon::start(&["storage/v1", "search/v1"], None, handler);
    let result = finish(remote(&old.url).args(["entity", "get", "x"]));
    assert!(
        !result.stderr.contains(OLDER_DAEMON_WRITE_NOTE),
        "{}",
        result.stderr
    );
}

// ── G4: messages in JSON mode ──────────────────────────────────────────────────

fn parse_json(result: &Finished) -> serde_json::Value {
    serde_json::from_str(&result.stdout)
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", result.stdout))
}

/// With `--format json` these two messages were plain text, so the output was not JSON.
#[test]
fn g4_no_changes_message_is_json_in_json_mode() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "a", "a fact");

    let result = finish(local(dir.path()).args([
        "--format",
        "json",
        "entity",
        "update",
        "a",
        "--remove-tag",
        "absent",
    ]));
    assert_exit(&result, 0);
    assert_eq!(
        parse_json(&result),
        serde_json::json!({"message": "No changes specified"})
    );
    assert_eq!(result.stderr, "Tag 'absent' not found on entity\n");

    let result = finish(local(dir.path()).args(["--format", "json", "entity", "update", "a"]));
    assert_exit(&result, 0);
    assert_eq!(parse_json(&result)["message"], "No changes specified");

    // The table output has the same text as before.
    let result = finish(local(dir.path()).args(["entity", "update", "a"]));
    assert_exit(&result, 0);
    assert_eq!(result.stdout, "No changes specified\n");
}

/// `project create` of a project that exists changes nothing. That is a refusal: exit
/// code 1, as for `entity add` of an entity that exists.
#[test]
fn g4_project_create_of_a_project_that_exists_is_a_refusal() {
    let dir = TempDir::new().unwrap();
    stdout_of(local(dir.path()).args(["project", "create", "pp", "--description", "first"]));

    let result =
        finish(local(dir.path()).args(["project", "create", "pp", "--description", "second"]));
    assert_exit(&result, 1);
    assert_eq!(result.stdout, "Project 'pp' already exists\n");
    assert!(!result.stderr.contains("Error:"), "{}", result.stderr);

    let result = finish(local(dir.path()).args(["--format", "json", "project", "create", "pp"]));
    assert_exit(&result, 1);
    assert_eq!(
        parse_json(&result),
        serde_json::json!({"message": "Project 'pp' already exists"})
    );

    // The exit code does not depend on the reader of stdout.
    let result = finish(
        local(dir.path())
            .args(["project", "create", "pp"])
            .stdout(closed_pipe()),
    );
    assert_exit(&result, 1);
    assert_eq!(result.stderr, "");

    // Nothing changed.
    let projects = stdout_of(local(dir.path()).args(["project", "list"]));
    assert!(projects.contains("pp - first"), "{projects}");

    // A new project is created with exit code 0, in the two formats.
    stdout_of(local(dir.path()).args(["project", "create", "new_one"]));
    let created =
        finish(local(dir.path()).args(["--format", "json", "project", "create", "new_two"]));
    assert_exit(&created, 0);
    assert_eq!(parse_json(&created)["message"], "Created project: new_two");

    // The daemon gives the same results.
    let daemon = start_daemon(dir.path(), None);
    let result = finish(remote(&daemon.url).args(["--format", "json", "project", "create", "pp"]));
    assert_exit(&result, 1);
    assert_eq!(
        parse_json(&result)["message"],
        "Project 'pp' already exists"
    );
}

// ── G5: query limits in each mode ──────────────────────────────────────────────

const QUERY_CUT_NOTE: &str = "The query is longer than the limit";

#[test]
fn g5_whitespace_at_the_ends_of_the_query_is_removed() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "cashflow_note", "rent table");
    add_note(dir.path(), "other", "no match");

    for mode in [None, Some("hybrid"), Some("exact"), Some("fuzzy")] {
        let mut args = vec![" cashfl "];
        if let Some(mode) = mode {
            args.extend(["--mode", mode]);
        }
        assert_eq!(
            search_order(&mut local(dir.path()), &args),
            ["cashflow_note"],
            "mode {mode:?}"
        );
    }
    let table = stdout_of(local(dir.path()).args(["search", " cashfl "]));
    assert!(
        table.starts_with("Search results for 'cashfl' in default (1 found):"),
        "{table}"
    );
}

/// `search "   "` gave all entities in the default mode. A query of only whitespace is no
/// query.
#[test]
fn g5_query_of_only_whitespace_is_no_query() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "x", "a fact");
    stdout_of(local(dir.path()).args(["entity", "add", "tagged", "--type", "note", "--tag", "t"]));

    for query in ["   ", "", "\t \n"] {
        for mode in [None, Some("exact"), Some("fuzzy"), Some("fulltext")] {
            let mut args = vec!["search", query];
            if let Some(mode) = mode {
                args.extend(["--mode", mode]);
            }
            let result = finish(local(dir.path()).args(&args));
            assert_exit(&result, 1);
            assert_eq!(
                result.stdout, "Please provide a search query, --tag or --type\n",
                "query {query:?}, mode {mode:?}"
            );
        }
    }

    // With a filter, a query of only whitespace is a search by that filter.
    assert_eq!(
        search_order(&mut local(dir.path()), &["  ", "--tag", "t"]),
        ["tagged"]
    );
}

/// The fuzzy mode read all of a long query: 8.5 s for 300 words on 6,300 entities, and
/// 32 s for a text of 1 MB. Each mode cuts a long query, and the CLI says so.
#[test]
fn g5_long_query_is_cut_with_one_note() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "first", "alpha notes");
    add_note(dir.path(), "late", "omega notes");

    let filler: Vec<String> = (0..80).map(|i| format!("q{i}")).collect();
    let many_words = format!("alpha {} omega", filler.join(" "));
    let many_chars = format!("alpha {} omega", "q".repeat(2500));
    // About 100 kB: far above the limit, and below the 128 KiB that Linux permits for one
    // argument of a command. The daemon test below sends 1 MB in a request body.
    let large = format!("alpha {} omega", "filler ".repeat(15_000));

    for text in [&many_words, &many_chars, &large] {
        for mode in ["hybrid", "fulltext", "fuzzy", "exact"] {
            let result = finish(local(dir.path()).args(["search", text.as_str(), "--mode", mode]));
            assert_exit(&result, 0);
            assert_eq!(
                result.stderr.matches(QUERY_CUT_NOTE).count(),
                1,
                "mode {mode}, {} characters: one note: {}",
                text.len(),
                result.stderr
            );
            assert!(
                result.stdout.len() < 5000,
                "the output must not have the full query: {} bytes",
                result.stdout.len()
            );
            // The index modes find the word before the cut and not the word after it.
            if mode == "hybrid" || mode == "fulltext" {
                assert!(
                    result.stdout.contains("  first (note)"),
                    "mode {mode}: {}",
                    result.stdout
                );
                assert!(
                    !result.stdout.contains("  late (note)"),
                    "mode {mode}: {}",
                    result.stdout
                );
            }
        }
    }

    // A query at the limits has no note.
    let at_the_limit: Vec<String> = (0..64).map(|i| format!("w{i}")).collect();
    let result = finish(local(dir.path()).args(["search", &at_the_limit.join(" ")]));
    assert_exit(&result, 0);
    assert_eq!(result.stderr, "");
}

/// The daemon cuts a long query of a request that did not come from this CLI.
#[test]
fn g5_daemon_cuts_a_long_query_of_the_rpc_and_of_the_mcp_tool() {
    let dir = TempDir::new().unwrap();
    add_note(dir.path(), "first", "alpha notes");
    add_note(dir.path(), "late", "omega notes");
    let daemon = start_daemon(dir.path(), None);
    let megabyte = format!("alpha {} omega", "filler ".repeat(100_000));

    for mode in ["hybrid", "fulltext", "fuzzy", "exact"] {
        let answer = common::rpc(
            &daemon.url,
            "search/query",
            serde_json::json!({"query": {"text": megabyte, "mode": mode}}),
        );
        assert!(answer["error"].is_null(), "mode {mode}: {answer}");
        let names: Vec<&str> = answer["result"]["entities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        if mode == "hybrid" || mode == "fulltext" {
            assert_eq!(names, ["first"], "mode {mode}");
        }

        let text = mcp_tool(
            &daemon.url,
            "search_knowledge",
            serde_json::json!({"query": megabyte, "searchMode": mode}),
        );
        let result: serde_json::Value = serde_json::from_str(&text).unwrap();
        let tool_names: Vec<&str> = result["entities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(tool_names, names, "mode {mode}: the tool and the RPC agree");
    }

    // A query with whitespace at its ends through the RPC.
    let answer = common::rpc(
        &daemon.url,
        "search/query",
        serde_json::json!({"query": {"text": "  alph  ", "mode": "hybrid"}}),
    );
    assert_eq!(answer["result"]["entities"][0]["name"], "first", "{answer}");
}
