//! Tests for the CLI defects that the audit of agent calls found: entities, relations and
//! projects (C1, C2, C3, C6, C7, C10).
//!
//! A coding agent reads the exit code and the last lines of stdout, and it frequently hides
//! stderr. Each test starts the real binary and examines the exit code and the two streams.
//! The plan is in `docs/19122026_agent_cli_defects_plan.md`. The other parts are in
//! `agent_usability_search.rs` (C4, C5, C9), `agent_usability_token.rs` (C8) and
//! `agent_review.rs` (the corrections after the code reviews).

use std::path::Path;

use tempfile::TempDir;

mod common;

use common::{
    add_local, assert_not_found, finish, json_of, local, remote, start_daemon, stdout_of,
};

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
    stdout_of(
        local(dir.path()).args(["entity", "add", "video", "--type", "note", "-o", "MP4 rows"]),
    );

    // The default mode and each named mode. The result must be the entity, not only
    // exit code 0: the index modes read `-MP3` as "not MP3" and found nothing.
    for query in ["-MP3", "CR -MP3"] {
        for mode in [None, Some("hybrid"), Some("fulltext"), Some("exact")] {
            // The exact engine looks for the full string. The observation has the two
            // words in the other order, so `CR -MP3` is not a part of it.
            let expected: &[&str] = if mode == Some("exact") && query == "CR -MP3" {
                &[]
            } else {
                &["audio"]
            };
            let mut args = vec!["--format", "json", "search", query];
            if let Some(mode) = mode {
                args.extend(["--mode", mode]);
            }
            let result = finish(local(dir.path()).args(&args));
            assert_eq!(result.code, Some(0), "{args:?}: {}", result.stderr);
            assert!(
                !result.stderr.contains("unexpected argument"),
                "{args:?}: {}",
                result.stderr
            );
            let view: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
            let names: Vec<&str> = view["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|hit| hit["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, expected, "query {query:?}, mode {mode:?}");
        }
    }

    // A known flag after the query is still a flag.
    let result = finish(local(dir.path()).args(["search", "-MP3", "--format", "json"]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert!(
        result.stdout.trim_start().starts_with('{'),
        "{}",
        result.stdout
    );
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

// ── C6: read commands do not create a project ──────────────────────────────────

const NO_PROJECT_NOTE: &str = "Project 'nope' does not exist.\n";

/// The commands that give an empty result for a project that does not exist.
fn empty_result_commands() -> Vec<(Vec<&'static str>, &'static str)> {
    vec![
        (
            vec!["-p", "nope", "search", "x"],
            "No results found in nope\n",
        ),
        (
            vec!["-p", "nope", "search", "--tag", "t"],
            "No results found in nope\n",
        ),
        (
            vec!["-p", "nope", "entity", "list"],
            "No entities found in project 'nope'\n",
        ),
        (
            vec!["-p", "nope", "relation", "list"],
            "No relations found in project 'nope'\n",
        ),
    ]
}

/// The commands that give "not found" for a project that does not exist.
fn not_found_commands() -> Vec<(Vec<&'static str>, &'static str)> {
    let entity = "Entity 'x' not found in project 'nope'";
    vec![
        (vec!["-p", "nope", "entity", "get", "x"], entity),
        (
            vec!["-p", "nope", "entity", "observe", "x", "a fact"],
            entity,
        ),
        (
            vec!["-p", "nope", "entity", "update", "x", "--add-tag", "t"],
            entity,
        ),
        (vec!["-p", "nope", "entity", "delete", "x"], entity),
        (
            vec!["-p", "nope", "entity", "delete", "x", "--force"],
            entity,
        ),
        (
            vec!["-p", "nope", "relation", "add", "x", "y", "-t", "knows"],
            "Source entity 'x' not found in project 'nope'",
        ),
        (
            vec!["-p", "nope", "relation", "delete", "x", "y", "-t", "knows"],
            "Relation 'x -[knows]-> y' not found in project 'nope'",
        ),
        (vec!["-p", "nope", "relation", "traverse", "x"], entity),
        (
            vec!["-p", "nope", "relation", "find-path", "x", "y"],
            entity,
        ),
        (vec!["project", "stats", "nope"], "Project 'nope' not found"),
        (
            vec!["-p", "nope", "project", "stats"],
            "Project 'nope' not found",
        ),
        (vec!["project", "use", "nope"], "Project 'nope' not found"),
        (
            vec!["project", "delete", "nope", "--force"],
            "Project 'nope' not found",
        ),
        (vec!["-p", "nope", "export"], "Project 'nope' not found"),
    ]
}

#[test]
fn c6_list_commands_on_a_missing_project_give_an_empty_result_and_create_nothing() {
    let dir = TempDir::new().unwrap();

    for (args, expected_stdout) in empty_result_commands() {
        let result = finish(local(dir.path()).args(&args));
        assert_eq!(result.code, Some(0), "{args:?}: {}", result.stderr);
        assert_eq!(result.stdout, expected_stdout, "{args:?}");
        assert_eq!(result.stderr, NO_PROJECT_NOTE, "{args:?}");
    }

    let projects = stdout_of(local(dir.path()).args(["project", "list"]));
    assert!(
        projects.starts_with("No projects found"),
        "a read command must not create a project: {projects}"
    );
}

#[test]
fn c6_other_commands_on_a_missing_project_give_not_found_and_create_nothing() {
    let dir = TempDir::new().unwrap();
    let config_home = TempDir::new().unwrap();

    for (args, message) in not_found_commands() {
        let result = finish(
            local(dir.path())
                .env("XDG_CONFIG_HOME", config_home.path())
                .args(&args),
        );
        assert_not_found(&result, message);
    }

    let projects = stdout_of(local(dir.path()).args(["project", "list"]));
    assert!(
        projects.starts_with("No projects found"),
        "these commands must not create a project: {projects}"
    );
}

#[test]
fn c6_entity_command_on_a_missing_project_names_the_project_and_gives_the_hint() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "work", "x");

    let result = finish(local(dir.path()).args(["-p", "nope", "entity", "get", "x"]));
    assert_not_found(&result, "Entity 'x' not found in project 'nope'");
    assert_eq!(
        result.stdout.lines().last(),
        Some("Found in project: work (use -p work)"),
        "{}",
        result.stdout
    );
    assert_eq!(result.stderr, NO_PROJECT_NOTE);
}

#[test]
fn c6_only_add_create_and_import_create_a_project() {
    let dir = TempDir::new().unwrap();
    let project_names = |dir: &Path| -> Vec<String> {
        let view = json_of(local(dir).args(["--format", "json", "project", "list"]));
        let mut names: Vec<String> = view["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    };

    add_local(dir.path(), "by_add", "x");
    stdout_of(local(dir.path()).args(["project", "create", "by_create"]));
    assert_eq!(project_names(dir.path()), ["by_add", "by_create"]);

    let export_path = dir.path().join("export.json");
    stdout_of(
        local(dir.path())
            .args(["-p", "by_add", "export", "-o"])
            .arg(&export_path),
    );
    stdout_of(
        local(dir.path())
            .arg("import")
            .arg(&export_path)
            .args(["--target-project", "by_import"]),
    );
    assert_eq!(
        project_names(dir.path()),
        ["by_add", "by_create", "by_import"]
    );

    // A project that exists gives results with no note on stderr.
    let result = finish(local(dir.path()).args(["-p", "by_import", "entity", "list"]));
    assert_eq!(result.code, Some(0));
    assert!(result.stdout.contains("x (note)"), "{}", result.stdout);
    assert!(result.stderr.is_empty(), "{}", result.stderr);
}

#[test]
fn c6_remote_read_commands_do_not_create_a_project() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    let url = &daemon.url;

    for (args, expected_stdout) in empty_result_commands() {
        let result = finish(remote(url).args(&args));
        assert_eq!(result.code, Some(0), "{args:?}: {}", result.stderr);
        assert_eq!(result.stdout, expected_stdout, "{args:?}");
        assert_eq!(result.stderr, NO_PROJECT_NOTE, "{args:?}");
    }

    let config_home = TempDir::new().unwrap();
    for (args, message) in not_found_commands() {
        let result = finish(
            remote(url)
                .env("XDG_CONFIG_HOME", config_home.path())
                .args(&args),
        );
        assert_not_found(&result, message);
    }

    let projects = stdout_of(remote(url).args(["project", "list"]));
    assert!(
        projects.starts_with("No projects found"),
        "a read command must not create a project on the daemon: {projects}"
    );

    // `entity add` still creates the project.
    stdout_of(remote(url).args(["-p", "made", "entity", "add", "x", "--type", "note"]));
    let projects = stdout_of(remote(url).args(["project", "list"]));
    assert!(projects.contains("made"), "{projects}");
}

// ── C7: project names ──────────────────────────────────────────────────────────

/// The project names of the local database, in sorted order.
fn local_project_names(dir: &Path) -> Vec<String> {
    let view = json_of(local(dir).args(["--format", "json", "project", "list"]));
    let mut names: Vec<String> = view["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn c7_project_create_refuses_an_invalid_name() {
    let dir = TempDir::new().unwrap();
    let long_name = "x".repeat(65);

    for (name, reason) in [
        ("", "Project name cannot be empty"),
        (" x", "Project name cannot start or end with whitespace"),
        ("x ", "Project name cannot start or end with whitespace"),
        (long_name.as_str(), "Project name too long"),
    ] {
        let result = finish(local(dir.path()).args(["project", "create", name]));
        assert_eq!(result.code, Some(1), "{name:?}: {}", result.stdout);
        assert!(
            result.stderr.contains(reason),
            "{name:?}: {}",
            result.stderr
        );
    }
    assert!(local_project_names(dir.path()).is_empty());

    // A space in the middle of a name is permitted.
    stdout_of(local(dir.path()).args(["project", "create", "my notes"]));
    assert_eq!(local_project_names(dir.path()), ["my notes"]);
}

#[test]
fn c7_entity_add_and_import_refuse_to_create_an_invalid_project() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "good", "x");

    for name in ["", " x", "x "] {
        let result =
            finish(local(dir.path()).args(["-p", name, "entity", "add", "e", "--type", "note"]));
        assert_eq!(result.code, Some(1), "{name:?}: {}", result.stdout);
        assert!(
            result.stderr.contains("Project name cannot"),
            "{name:?}: {}",
            result.stderr
        );
    }

    let export_path = dir.path().join("export.json");
    stdout_of(
        local(dir.path())
            .args(["-p", "good", "export", "-o"])
            .arg(&export_path),
    );
    let result = finish(
        local(dir.path())
            .arg("import")
            .arg(&export_path)
            .args(["--target-project", " x"]),
    );
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(
        result
            .stderr
            .contains("Project name cannot start or end with whitespace"),
        "{}",
        result.stderr
    );

    // The project name in an import file gets the same check.
    let bad_file = dir.path().join("bad.json");
    std::fs::write(
        &bad_file,
        r#"{"version":"1.0","projects":[{"name":"","entities":[],"relations":[]}]}"#,
    )
    .unwrap();
    let result = finish(local(dir.path()).arg("import").arg(&bad_file));
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(
        result.stderr.contains("Project name cannot be empty"),
        "{}",
        result.stderr
    );

    assert_eq!(local_project_names(dir.path()), ["good"]);
}

/// Old databases can have a project with a name that is not valid now. The name check is
/// only for new projects, so the user can still see, use and delete such a project.
#[cfg(feature = "redb")]
#[test]
fn c7_old_invalid_project_names_stay_usable_and_deletable() {
    use parsnip_core::{Entity, Project};
    use parsnip_storage::{RedbStorage, StorageBackend};

    let dir = TempDir::new().unwrap();

    // The CLI refuses these names, so the storage API makes the projects.
    {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let storage = RedbStorage::open(dir.path().join("parsnip.redb")).unwrap();
            for name in ["", " x"] {
                let project = Project::new(name);
                storage.save_project(&project).await.unwrap();
                let entity = Entity::new(project.id.clone(), "old_entity", "note");
                storage.save_entity(&entity).await.unwrap();
            }
        });
    }
    assert_eq!(local_project_names(dir.path()), ["", " x"]);

    // Lookup works: the read commands and `entity add` to the project that exists.
    let listed = stdout_of(local(dir.path()).args(["-p", " x", "entity", "list"]));
    assert!(listed.contains("old_entity"), "{listed}");
    stdout_of(local(dir.path()).args([
        "-p",
        " x",
        "entity",
        "add",
        "new_entity",
        "--type",
        "note",
    ]));
    let stats = stdout_of(local(dir.path()).args(["project", "stats", ""]));
    assert!(stats.contains("Entities: 1"), "{stats}");

    // Delete works.
    let deleted = stdout_of(local(dir.path()).args(["project", "delete", "", "--force"]));
    assert!(
        deleted.contains("Deleted project:  (1 entities"),
        "{deleted}"
    );
    assert_eq!(local_project_names(dir.path()), [" x"]);

    let deleted = stdout_of(local(dir.path()).args(["project", "delete", " x", "--force"]));
    assert!(
        deleted.contains("Deleted project:  x (2 entities"),
        "{deleted}"
    );
    assert!(local_project_names(dir.path()).is_empty());
}

#[test]
fn c7_remote_daemon_refuses_to_create_an_invalid_project() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    let url = &daemon.url;

    // The CLI checks the name before it sends a request, so these two commands do not
    // prove the check of the daemon.
    let result = finish(remote(url).args(["-p", " x", "entity", "add", "e", "--type", "note"]));
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(
        result
            .stderr
            .contains("Project name cannot start or end with whitespace"),
        "{}",
        result.stderr
    );
    let result = finish(remote(url).args(["project", "create", ""]));
    assert_eq!(result.code, Some(1), "{}", result.stdout);
    assert!(
        result.stderr.contains("Project name cannot be empty"),
        "{}",
        result.stderr
    );

    // The RPC goes to the daemon directly, as an old client or a different program
    // sends it. This is the check of the daemon.
    let long_name = "x".repeat(65);
    for (name, reason) in [
        ("", "Project name cannot be empty"),
        (" x", "Project name cannot start or end with whitespace"),
        ("x\t", "Project name cannot start or end with whitespace"),
        (long_name.as_str(), "Project name too long"),
    ] {
        let answer = common::rpc(
            url,
            "storage/get_or_create_project",
            serde_json::json!({ "name": name }),
        );
        assert_eq!(
            answer["error"]["data"]["kind"], "InvalidParams",
            "{name:?}: {answer}"
        );
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        assert!(message.starts_with(reason), "{name:?}: {answer}");
        assert!(answer["result"].is_null(), "{name:?}: {answer}");
    }

    let projects = stdout_of(remote(url).args(["project", "list"]));
    assert!(projects.starts_with("No projects found"), "{projects}");

    // A valid name through the same RPC makes the project.
    let answer = common::rpc(
        url,
        "storage/get_or_create_project",
        serde_json::json!({ "name": "valid" }),
    );
    assert_eq!(answer["result"]["name"], "valid", "{answer}");
}

// ── C10: delete of things that do not exist ────────────────────────────────────

#[test]
fn c10_entity_delete_force_on_a_missing_entity_is_not_found() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "seed");
    add_local(dir.path(), "work", "x");

    let result = finish(local(dir.path()).args(["entity", "delete", "x", "--force"]));
    assert_not_found(&result, "Entity 'x' not found in project 'default'");
    assert!(
        !result.stdout.contains("Deleted entity"),
        "{}",
        result.stdout
    );
    assert!(
        result
            .stdout
            .contains("Found in project: work (use -p work)"),
        "{}",
        result.stdout
    );

    // The entity with this name in the other project is not deleted.
    stdout_of(local(dir.path()).args(["-p", "work", "entity", "get", "x"]));
}

#[test]
fn c10_entity_delete_force_deletes_one_time() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "x");

    // Without --force the command asks for the flag, deletes nothing and gives exit
    // code 1.
    let result = finish(local(dir.path()).args(["entity", "delete", "x"]));
    assert_eq!(result.code, Some(1), "{}", result.stderr);
    assert!(result.stdout.contains("Use --force"), "{}", result.stdout);
    stdout_of(local(dir.path()).args(["entity", "get", "x"]));

    let result = finish(local(dir.path()).args(["entity", "delete", "x", "--force"]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(result.stdout, "Deleted entity: x\n");

    let result = finish(local(dir.path()).args(["entity", "delete", "x", "--force"]));
    assert_not_found(&result, "Entity 'x' not found in project 'default'");
}

#[test]
fn c10_relation_delete_on_a_missing_relation_is_not_found() {
    let dir = TempDir::new().unwrap();
    add_local(dir.path(), "default", "a");
    add_local(dir.path(), "default", "b");
    stdout_of(local(dir.path()).args(["relation", "add", "a", "b", "-t", "knows"]));

    for args in [
        // A different type, the reverse direction, and entities that do not exist.
        vec!["relation", "delete", "a", "b", "-t", "owns"],
        vec!["relation", "delete", "b", "a", "-t", "knows"],
        vec!["relation", "delete", "a", "nobody", "-t", "knows"],
        vec!["relation", "delete", "nobody", "b", "-t", "knows"],
    ] {
        let result = finish(local(dir.path()).args(&args));
        let message = format!(
            "Relation '{} -[{}]-> {}' not found in project 'default'",
            args[2], args[5], args[3]
        );
        assert_not_found(&result, &message);
        assert!(
            !result.stdout.contains("Deleted relation"),
            "{}",
            result.stdout
        );
    }

    let listed = stdout_of(local(dir.path()).args(["relation", "list"]));
    assert!(listed.contains("a -[knows]-> b"), "{listed}");

    let result = finish(local(dir.path()).args(["relation", "delete", "a", "b", "-t", "knows"]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(result.stdout, "Deleted relation: a -[knows]-> b\n");

    let result = finish(local(dir.path()).args(["relation", "delete", "a", "b", "-t", "knows"]));
    assert_not_found(
        &result,
        "Relation 'a -[knows]-> b' not found in project 'default'",
    );
}

#[test]
fn c10_remote_delete_of_missing_things_is_not_found() {
    let dir = TempDir::new().unwrap();
    let daemon = start_daemon(dir.path(), None);
    let url = &daemon.url;
    for name in ["a", "b"] {
        stdout_of(remote(url).args(["entity", "add", name, "--type", "note"]));
    }
    stdout_of(remote(url).args(["relation", "add", "a", "b", "-t", "knows"]));

    let result = finish(remote(url).args(["entity", "delete", "absent", "--force"]));
    assert_not_found(&result, "Entity 'absent' not found in project 'default'");

    let result = finish(remote(url).args(["relation", "delete", "a", "b", "-t", "owns"]));
    assert_not_found(
        &result,
        "Relation 'a -[owns]-> b' not found in project 'default'",
    );

    stdout_of(remote(url).args(["relation", "delete", "a", "b", "-t", "knows"]));
    stdout_of(remote(url).args(["entity", "delete", "a", "--force"]));
    let listed = stdout_of(remote(url).args(["entity", "list"]));
    assert!(!listed.contains("  a (note)"), "{listed}");
}
