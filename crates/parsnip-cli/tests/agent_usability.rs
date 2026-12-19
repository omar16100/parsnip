//! Tests for the CLI defects that the audit of agent calls found.
//!
//! A coding agent reads the exit code and the last lines of stdout, and it frequently hides
//! stderr. Each test starts the real binary and examines the exit code and the two streams.
//! The plan is in `docs/19122026_agent_cli_defects_plan.md`.

use std::path::Path;

use tempfile::TempDir;

mod common;

use common::{finish, local, remote, start_daemon, stdout_of, Finished};

/// Add an entity to a project of the local database.
fn add_local(dir: &Path, project: &str, name: &str) {
    stdout_of(local(dir).args(["-p", project, "entity", "add", name, "--type", "note"]));
}

/// A "not found" result: exit code 1, the message on stdout, and no `Error:` line.
fn assert_not_found(result: &Finished, message: &str) {
    assert_eq!(
        result.code,
        Some(1),
        "stdout: {}\nstderr: {}",
        result.stdout,
        result.stderr
    );
    assert!(
        result.stdout.contains(message),
        "stdout must have the message '{message}', got: {}",
        result.stdout
    );
    assert!(
        !result.stderr.contains("Error:"),
        "there must be no second error line, got: {}",
        result.stderr
    );
}

// ── C1: "not found" gives exit code 1 and a project hint ────────────────────────

#[test]
fn c1_entity_get_not_found_exits_1_and_keeps_the_message_on_stdout() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");

    let result = finish(local(dir.path()).args(["entity", "get", "x"]));
    assert_not_found(&result, "Entity 'x' not found in project 'default'");
    assert_eq!(
        result.stdout, "Entity 'x' not found in project 'default'\n",
        "there is no hint when no other project has the entity"
    );
}

#[test]
fn c1_hint_names_one_other_project() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");
    add_local(dir.path(), "work", "x");

    let result = finish(local(dir.path()).args(["entity", "get", "x"]));
    assert_not_found(&result, "Entity 'x' not found in project 'default'");
    assert_eq!(
        result.stdout.lines().last(),
        Some("Found in project: work (use -p work)"),
        "{}",
        result.stdout
    );
}

#[test]
fn c1_hint_names_all_other_projects_in_sorted_order() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");
    add_local(dir.path(), "work", "x");
    add_local(dir.path(), "home", "x");
    // A name that only contains the text is not an exact match.
    add_local(dir.path(), "other", "x_longer");

    let result = finish(local(dir.path()).args(["entity", "get", "x"]));
    assert_not_found(&result, "Entity 'x' not found in project 'default'");
    assert_eq!(
        result.stdout.lines().last(),
        Some("Found in projects: home, work (use -p NAME)"),
        "{}",
        result.stdout
    );
}

#[test]
fn c1_entity_write_commands_exit_1_when_the_entity_is_not_found() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");
    add_local(dir.path(), "work", "x");
    let message = "Entity 'x' not found in project 'default'";
    let hint = "Found in project: work (use -p work)";

    for args in [
        vec!["entity", "observe", "x", "a fact"],
        vec!["entity", "update", "x", "--add-tag", "t"],
        vec!["entity", "delete", "x"],
    ] {
        let result = finish(local(dir.path()).args(&args));
        assert_not_found(&result, message);
        assert!(result.stdout.contains(hint), "{args:?}: {}", result.stdout);
    }
}

#[test]
fn c1_relation_commands_exit_1_when_an_entity_is_not_found() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");
    add_local(dir.path(), "work", "x");

    let result = finish(local(dir.path()).args(["relation", "add", "x", "seed", "-t", "knows"]));
    assert_not_found(&result, "Source entity 'x' not found in project 'default'");
    assert!(
        result
            .stdout
            .contains("Found in project: work (use -p work)"),
        "{}",
        result.stdout
    );

    let result = finish(local(dir.path()).args(["relation", "add", "seed", "x", "-t", "knows"]));
    assert_not_found(&result, "Target entity 'x' not found in project 'default'");

    let listed = stdout_of(local(dir.path()).args(["relation", "list"]));
    assert!(
        listed.contains("No relations found"),
        "a refused relation must not be saved: {listed}"
    );

    for args in [
        vec!["relation", "traverse", "x"],
        vec!["relation", "find-path", "x", "seed"],
        vec!["relation", "find-path", "seed", "x"],
    ] {
        let result = finish(local(dir.path()).args(&args));
        assert_not_found(&result, "Entity 'x' not found in project 'default'");
    }
}

#[test]
fn c1_project_commands_exit_1_when_the_project_is_not_found() {
    let dir = TempDir::new().unwrap();
    let config_home = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");

    let result = finish(
        local(dir.path())
            .env("XDG_CONFIG_HOME", config_home.path())
            .args(["project", "use", "nope"]),
    );
    assert_not_found(
        &result,
        "Project 'nope' not found. Create it with 'parsnip project create nope'",
    );
    assert!(
        !config_home.path().join("parsnip").exists(),
        "a refused `project use` must not write the config file"
    );

    for args in [
        vec!["project", "delete", "nope", "--force"],
        vec!["project", "stats", "nope"],
        vec!["-p", "nope", "export"],
    ] {
        let result = finish(local(dir.path()).args(&args));
        assert_not_found(&result, "Project 'nope' not found");
    }
}

#[test]
fn c1_found_results_keep_exit_code_0() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");

    for args in [
        vec!["entity", "get", "seed"],
        vec!["entity", "observe", "seed", "a fact"],
        vec!["relation", "traverse", "seed"],
        vec!["project", "stats"],
        vec!["export"],
    ] {
        let result = finish(local(dir.path()).args(&args));
        assert_eq!(result.code, Some(0), "{args:?}: {}", result.stderr);
    }
}

#[test]
fn c1_remote_not_found_exits_1_with_the_project_hint() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    let url = &daemon.url;
    stdout_of(remote(url).args(["entity", "add", "seed", "--type", "note"]));
    stdout_of(remote(url).args(["-p", "work", "entity", "add", "x", "--type", "note"]));

    let result = finish(remote(url).args(["entity", "get", "x"]));
    assert_not_found(&result, "Entity 'x' not found in project 'default'");
    assert_eq!(
        result.stdout.lines().last(),
        Some("Found in project: work (use -p work)"),
        "{}",
        result.stdout
    );

    let result = finish(remote(url).args(["entity", "observe", "absent", "a fact"]));
    assert_not_found(&result, "Entity 'absent' not found in project 'default'");
    assert_eq!(
        result.stdout, "Entity 'absent' not found in project 'default'\n",
        "there is no hint when no project has the entity"
    );

    let result = finish(remote(url).args(["project", "stats", "nope"]));
    assert_not_found(&result, "Project 'nope' not found");
}

// ── C2: text that starts with a hyphen ─────────────────────────────────────────

/// `--format json` output of a command that must succeed.
fn json_of(cmd: &mut std::process::Command) -> serde_json::Value {
    let out = stdout_of(cmd);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
}

/// The observation texts of an entity in the default project.
fn observations(dir: &Path, name: &str) -> Vec<String> {
    let detail = json_of(local(dir).args(["--format", "json", "entity", "get", name]));
    detail["observations"]
        .as_array()
        .expect("observations array")
        .iter()
        .map(|o| o["content"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn c2_entity_add_takes_observations_that_start_with_a_hyphen() {
    let dir = TempDir::new().unwrap();

    let result = finish(local(dir.path()).args([
        "entity",
        "add",
        "--type",
        "t",
        "-o",
        "--seat 12A is taken",
        "-o",
        "-MP3 CR rows",
        "--tag",
        "x",
        "name",
    ]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);

    assert_eq!(
        observations(dir.path(), "name"),
        ["--seat 12A is taken", "-MP3 CR rows"]
    );
    let detail = json_of(local(dir.path()).args(["--format", "json", "entity", "get", "name"]));
    assert_eq!(detail["tags"], serde_json::json!(["x"]));
    assert_eq!(detail["entityType"], "t");
}

#[test]
fn c2_entity_observe_takes_content_that_starts_with_a_hyphen() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "name");

    let result = finish(local(dir.path()).args([
        "entity",
        "observe",
        "name",
        "--continue is not sufficient",
    ]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(
        observations(dir.path(), "name"),
        ["--continue is not sufficient"]
    );

    // A global flag after the content is still a flag.
    let result = finish(local(dir.path()).args([
        "entity",
        "observe",
        "name",
        "-x is a short flag of a tool",
        "--format",
        "json",
    ]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert!(
        result.stdout.trim_start().starts_with('{'),
        "{}",
        result.stdout
    );
}

#[test]
fn c2_entity_update_takes_an_observation_that_starts_with_a_hyphen() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "name");

    let result = finish(local(dir.path()).args([
        "entity",
        "update",
        "name",
        "--add-obs",
        "--dry-run changes nothing",
        "--add-tag",
        "cli",
    ]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(
        observations(dir.path(), "name"),
        ["--dry-run changes nothing"]
    );
}

#[test]
fn c2_search_takes_a_query_that_starts_with_a_hyphen() {
    let dir = TempDir::new().unwrap();
    stdout_of(local(dir.path()).args([
        "entity",
        "add",
        "audio",
        "--type",
        "note",
        "-o",
        "-MP3 CR rows",
    ]));

    let result = finish(local(dir.path()).args(["search", "-MP3", "--mode", "exact"]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert!(
        !result.stderr.contains("unexpected argument"),
        "{}",
        result.stderr
    );
    assert!(result.stdout.contains("audio"), "{}", result.stdout);
}

// ── C3: `entity add` does not replace ──────────────────────────────────────────

const ALREADY_EXISTS: &str = "Entity 'x' already exists in project 'default'. \
     Use 'parsnip entity observe' to add an observation, or --replace to replace it.";

#[test]
fn c3_entity_add_refuses_a_name_that_exists() {
    let dir = TempDir::new().unwrap();
    stdout_of(local(dir.path()).args([
        "entity",
        "add",
        "x",
        "--type",
        "note",
        "-o",
        "first fact",
        "--tag",
        "keep",
    ]));

    let result = finish(local(dir.path()).args([
        "entity",
        "add",
        "x",
        "--type",
        "other",
        "-o",
        "second fact",
    ]));
    assert_eq!(result.code, Some(1), "{}", result.stderr);
    assert_eq!(result.stdout.trim_end(), ALREADY_EXISTS);
    assert!(!result.stderr.contains("Error:"), "{}", result.stderr);

    // Nothing changed.
    assert_eq!(observations(dir.path(), "x"), ["first fact"]);
    let detail = json_of(local(dir.path()).args(["--format", "json", "entity", "get", "x"]));
    assert_eq!(detail["entityType"], "note");
    assert_eq!(detail["tags"], serde_json::json!(["keep"]));
}

#[test]
fn c3_entity_add_with_replace_replaces_the_entity() {
    let dir = TempDir::new().unwrap();
    stdout_of(local(dir.path()).args(["entity", "add", "x", "--type", "note", "-o", "first fact"]));

    let result = finish(local(dir.path()).args([
        "entity",
        "add",
        "x",
        "--type",
        "other",
        "-o",
        "second fact",
        "--replace",
    ]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert!(
        result.stdout.contains("Created entity: x (type: other)"),
        "{}",
        result.stdout
    );
    assert_eq!(observations(dir.path(), "x"), ["second fact"]);

    // --replace on a new name adds the entity.
    let result =
        finish(local(dir.path()).args(["entity", "add", "fresh", "--type", "note", "--replace"]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
}

#[test]
fn c3_one_name_in_two_projects_is_not_a_conflict() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "x");

    let result =
        finish(local(dir.path()).args(["-p", "work", "entity", "add", "x", "--type", "note"]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
}

#[test]
fn c3_remote_entity_add_refuses_a_name_that_exists() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    let url = &daemon.url;
    stdout_of(remote(url).args(["entity", "add", "x", "--type", "note", "-o", "first fact"]));

    let result =
        finish(remote(url).args(["entity", "add", "x", "--type", "note", "-o", "second fact"]));
    assert_eq!(result.code, Some(1), "{}", result.stderr);
    assert_eq!(result.stdout.trim_end(), ALREADY_EXISTS);

    let got = stdout_of(remote(url).args(["entity", "get", "x"]));
    assert!(got.contains("first fact"), "{got}");
    assert!(!got.contains("second fact"), "{got}");

    stdout_of(remote(url).args([
        "entity",
        "add",
        "x",
        "--type",
        "note",
        "-o",
        "second fact",
        "--replace",
    ]));
    let got = stdout_of(remote(url).args(["entity", "get", "x"]));
    assert!(got.contains("second fact"), "{got}");
    assert!(!got.contains("first fact"), "{got}");
}
