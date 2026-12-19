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
