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

    let child = local(dir.path())
        .args(["export", "-o"])
        .arg(&fifo)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn parsnip");
    // The open for read ends when the child opens the fifo for write. Then the reader
    // goes away with no read.
    drop(std::fs::File::open(&fifo).expect("open the fifo"));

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
fn f6_real_daemon_has_the_capability_search_v2() {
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
