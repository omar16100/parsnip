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

// ── C4: search modes, filters and query text ───────────────────────────────────

/// Three entities with types and tags for the search tests.
fn search_fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    for args in [
        vec![
            "entity",
            "add",
            "alice",
            "--type",
            "Person",
            "-o",
            "engineer who likes the rust language",
            "--tag",
            "Dev",
        ],
        vec![
            "entity",
            "add",
            "bob",
            "--type",
            "person",
            "-o",
            "engineer who likes the go language",
            "--tag",
            "ops",
        ],
        vec![
            "entity",
            "add",
            "acme",
            "--type",
            "company",
            "-o",
            "sells language courses",
            "--tag",
            "dev",
        ],
        vec![
            "entity",
            "add",
            "propcashflow_note",
            "--type",
            "note",
            "-o",
            "rent table",
        ],
    ] {
        stdout_of(local(dir.path()).args(&args));
    }
    dir
}

/// The names of the search results, from the JSON output, in sorted order.
fn search_names(dir: &Path, args: &[&str]) -> Vec<String> {
    let mut full = vec!["--format", "json", "search"];
    full.extend_from_slice(args);
    let view = json_of(local(dir).args(&full));
    let mut names: Vec<String> = view["results"]
        .as_array()
        .expect("results array")
        .iter()
        .map(|hit| hit["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn c4_unknown_mode_is_a_usage_error() {
    let dir = search_fixture();
    let result = finish(local(dir.path()).args(["search", "rust", "--mode", "nonsense"]));
    assert_eq!(result.code, Some(2), "{}", result.stdout);
    assert!(
        result.stderr.contains("invalid value 'nonsense'"),
        "{}",
        result.stderr
    );
    for mode in ["exact", "fuzzy", "fulltext", "hybrid"] {
        assert!(result.stderr.contains(mode), "{}", result.stderr);
    }
}

#[test]
fn c4_each_mode_name_is_accepted() {
    let dir = search_fixture();
    for mode in ["exact", "fuzzy", "fulltext", "hybrid"] {
        let names = search_names(dir.path(), &["rust", "--mode", mode]);
        assert!(
            names.contains(&"alice".to_string()),
            "mode {mode}: {names:?}"
        );
    }
    let names = search_names(dir.path(), &["rust", "--fuzzy"]);
    assert!(names.contains(&"alice".to_string()), "--fuzzy: {names:?}");
}

#[test]
fn c4_default_mode_is_hybrid() {
    let dir = search_fixture();
    // The two words are not adjacent in an observation. The exact engine does not find
    // the text. The index finds each entity that has one of the words.
    assert_eq!(
        search_names(dir.path(), &["rust engineer"]),
        ["alice", "bob"]
    );
    assert_eq!(
        search_names(dir.path(), &["rust engineer", "--mode", "hybrid"]),
        ["alice", "bob"]
    );
    assert!(search_names(dir.path(), &["rust engineer", "--mode", "exact"]).is_empty());

    // The best match is first: alice has the two words, bob has one.
    let table = stdout_of(local(dir.path()).args(["search", "rust engineer"]));
    assert_eq!(
        table,
        "Search results for 'rust engineer' in default (2 found):\n  \
         alice (Person) [Dev]\n  bob (person) [ops]\n"
    );
}

#[test]
fn c4_default_mode_finds_a_part_of_a_word() {
    let dir = search_fixture();
    assert_eq!(
        search_names(dir.path(), &["propcash"]),
        ["propcashflow_note"]
    );
    // The full-text mode has no fallback for a valid query.
    assert!(search_names(dir.path(), &["propcash", "--mode", "fulltext"]).is_empty());
}

#[test]
fn c4_type_and_tag_filters_apply_in_hybrid_and_fulltext() {
    let dir = search_fixture();
    for mode in ["hybrid", "fulltext", "exact", "fuzzy"] {
        assert_eq!(
            search_names(dir.path(), &["language", "--mode", mode]),
            ["acme", "alice", "bob"],
            "mode {mode}, no filter"
        );
        assert_eq!(
            search_names(
                dir.path(),
                &["language", "--mode", mode, "--type", "PERSON"]
            ),
            ["alice", "bob"],
            "mode {mode}, type filter"
        );
        assert_eq!(
            search_names(dir.path(), &["language", "--mode", mode, "--tag", "dev"]),
            ["acme", "alice"],
            "mode {mode}, tag filter"
        );
        assert_eq!(
            search_names(
                dir.path(),
                &["language", "--mode", mode, "--type", "person", "--tag", "DEV"]
            ),
            ["alice"],
            "mode {mode}, type and tag filter"
        );
    }
}

#[test]
fn c4_tag_only_search_works_in_the_default_mode() {
    let dir = search_fixture();
    assert_eq!(
        search_names(dir.path(), &["--tag", "dev"]),
        ["acme", "alice"]
    );
    assert_eq!(
        search_names(dir.path(), &["--tag", "dev", "--mode", "fulltext"]),
        ["acme", "alice"]
    );

    let table = stdout_of(local(dir.path()).args(["search", "--tag", "ops"]));
    assert_eq!(
        table,
        "Search results for tags [\"ops\"] in default (1 found):\n  bob (person) [ops]\n"
    );
}

#[test]
fn c4_special_characters_in_the_query_do_not_give_an_error() {
    let dir = search_fixture();
    for query in ["foo:bar", "a (b", "x\"y", "c++ [x]", "kernel AND"] {
        for mode in ["hybrid", "fulltext"] {
            let result = finish(local(dir.path()).args(["search", query, "--mode", mode]));
            assert_eq!(
                result.code,
                Some(0),
                "query {query:?}, mode {mode}: {}",
                result.stderr
            );
            assert!(
                result.stderr.is_empty(),
                "query {query:?}: {}",
                result.stderr
            );
        }
        let result = finish(local(dir.path()).args(["search", query]));
        assert_eq!(result.code, Some(0), "query {query:?}: {}", result.stderr);
    }
}

#[test]
fn c4_remote_search_gives_the_same_output_as_local_search() {
    let dir = search_fixture();
    let cases: [&[&str]; 6] = [
        &["language"],
        &["rust engineer"],
        &["propcash"],
        &["language", "--type", "person", "--tag", "dev"],
        &["--tag", "dev"],
        &["foo:bar"],
    ];

    // The local results come first: the daemon locks the database.
    let local_outputs: Vec<String> = cases
        .iter()
        .map(|args| stdout_of(local(dir.path()).arg("search").args(*args)))
        .collect();

    let daemon = start_daemon(dir.path(), None);
    for (args, expected) in cases.iter().zip(&local_outputs) {
        let remote_output = stdout_of(remote(&daemon.url).arg("search").args(*args));
        assert_eq!(&remote_output, expected, "search {args:?}");
    }
}

// ── C5: the project of each search result ──────────────────────────────────────

/// One entity name in two projects, and a third entity in one of them.
fn two_project_fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    for (project, name, tag) in [
        ("home", "router", "net"),
        ("work", "router", "net"),
        ("work", "switch", "net"),
    ] {
        stdout_of(local(dir.path()).args([
            "-p",
            project,
            "entity",
            "add",
            name,
            "--type",
            "device",
            "-o",
            "network hardware",
            "--tag",
            tag,
        ]));
    }
    dir
}

#[test]
fn c5_all_projects_table_shows_the_project_of_each_result() {
    let dir = two_project_fixture();

    let table = stdout_of(local(dir.path()).args(["search", "router", "--all-projects"]));
    let mut lines: Vec<&str> = table.lines().collect();
    assert_eq!(
        lines.remove(0),
        "Search results for 'router' in all projects (2 found):"
    );
    lines.sort();
    assert_eq!(
        lines,
        [
            "  router (device) [net] @home",
            "  router (device) [net] @work"
        ]
    );

    // A search by tag only has the same suffix.
    let table = stdout_of(local(dir.path()).args(["search", "--tag", "net", "--all-projects"]));
    assert!(table.contains("  switch (device) [net] @work\n"), "{table}");
}

#[test]
fn c5_one_project_table_has_no_project_suffix() {
    let dir = two_project_fixture();
    let table = stdout_of(local(dir.path()).args(["-p", "work", "search", "router"]));
    assert_eq!(
        table,
        "Search results for 'router' in work (1 found):\n  router (device) [net]\n"
    );
}

#[test]
fn c5_json_search_output_has_the_project_of_each_result() {
    let dir = two_project_fixture();

    let view =
        json_of(local(dir.path()).args(["--format", "json", "search", "router", "--all-projects"]));
    let mut projects: Vec<&str> = view["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["project"].as_str().expect("project field"))
        .collect();
    projects.sort();
    assert_eq!(projects, ["home", "work"]);

    let view =
        json_of(local(dir.path()).args(["--format", "json", "-p", "work", "search", "switch"]));
    assert_eq!(view["results"][0]["name"], "switch");
    assert_eq!(view["results"][0]["project"], "work");
}

#[test]
fn c5_csv_search_output_has_a_project_column() {
    let dir = two_project_fixture();

    let csv = stdout_of(local(dir.path()).args([
        "--format",
        "csv",
        "search",
        "router",
        "--all-projects",
    ]));
    let mut lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.remove(0), "name,type,tags,project");
    lines.sort();
    assert_eq!(lines, ["router,device,net,home", "router,device,net,work"]);

    let csv =
        stdout_of(local(dir.path()).args(["--format", "csv", "-p", "home", "search", "router"]));
    assert_eq!(csv, "name,type,tags,project\nrouter,device,net,home\n");
}

#[test]
fn c5_remote_all_projects_search_shows_the_projects() {
    let dir = two_project_fixture();
    let local_table = stdout_of(local(dir.path()).args(["search", "router", "--all-projects"]));

    let daemon = start_daemon(dir.path(), None);
    let remote_table = stdout_of(remote(&daemon.url).args(["search", "router", "--all-projects"]));
    assert!(remote_table.contains(" @home\n"), "{remote_table}");
    assert!(remote_table.contains(" @work\n"), "{remote_table}");
    assert_eq!(remote_table, local_table);
}
