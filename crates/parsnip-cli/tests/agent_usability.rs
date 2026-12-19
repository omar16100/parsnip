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

    let projects = stdout_of(remote(url).args(["project", "list"]));
    assert!(projects.starts_with("No projects found"), "{projects}");
}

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

// ── C9: closed pipe ────────────────────────────────────────────────────────────

/// A database whose export and whose search table are much larger than a pipe buffer
/// (64 KiB), so the process is in a write to stdout when the reader goes away.
fn large_fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    // 45 tags of 60 characters: each line of the search table is more than 2.7 kB.
    let tags: Vec<String> = (0..45)
        .map(|t| format!("tag{t:02}{}", "x".repeat(55)))
        .collect();
    let entities: Vec<serde_json::Value> = (0..150)
        .map(|i| {
            serde_json::json!({
                "name": format!("bulk_entity_{i:03}"),
                "entityType": "note",
                "observations": [format!("bulk observation {i} {}", "y".repeat(400))],
                "tags": tags,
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
    dir
}

/// Start the command with a pipe on stdout, read one line, then close the pipe. This is
/// what `parsnip ... | head -1` does.
fn read_one_line_then_close(cmd: &mut std::process::Command) -> (String, Finished) {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;

    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn parsnip");

    let mut first_line = String::new();
    {
        let mut reader = BufReader::with_capacity(512, child.stdout.take().unwrap());
        reader.read_line(&mut first_line).unwrap();
        // The reader goes out of scope here. That closes the read end of the pipe.
    }

    let status = child.wait().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    (
        first_line,
        Finished {
            code: status.code(),
            stdout: String::new(),
            stderr,
        },
    )
}

#[test]
fn c9_fixture_output_is_larger_than_a_pipe_buffer() {
    let dir = large_fixture();
    let export = stdout_of(local(dir.path()).arg("export"));
    assert!(
        export.len() > 256 * 1024,
        "export is {} bytes",
        export.len()
    );
    let table = stdout_of(local(dir.path()).args(["search", "note", "--all-projects"]));
    assert!(table.len() > 256 * 1024, "table is {} bytes", table.len());
}

#[test]
fn c9_export_to_a_closed_pipe_exits_0_with_no_error_text() {
    let dir = large_fixture();
    let (first_line, result) = read_one_line_then_close(local(dir.path()).arg("export"));
    assert_eq!(first_line, "{\n");
    assert_eq!(result.code, Some(0), "stderr: {}", result.stderr);
    assert_eq!(result.stderr, "");
}

#[test]
fn c9_search_to_a_closed_pipe_exits_0_with_no_error_text() {
    let dir = large_fixture();
    // The fixture has 150 entities of the type `note`. With `--limit 150` the heading has
    // all of them (the default limit is 100).
    let (first_line, result) = read_one_line_then_close(local(dir.path()).args([
        "search",
        "note",
        "--all-projects",
        "--limit",
        "150",
    ]));
    assert_eq!(
        first_line,
        "Search results for 'note' in all projects (150 found):\n"
    );
    assert_eq!(result.code, Some(0), "stderr: {}", result.stderr);
    assert_eq!(result.stderr, "");

    // With no `--limit`, the heading has the default limit.
    let (first_line, result) =
        read_one_line_then_close(local(dir.path()).args(["search", "note", "--all-projects"]));
    assert_eq!(
        first_line,
        "Search results for 'note' in all projects (100 found):\n"
    );
    assert_eq!(result.code, Some(0), "stderr: {}", result.stderr);
}

#[test]
fn c9_other_formats_to_a_closed_pipe_exit_0_with_no_error_text() {
    let dir = large_fixture();
    for args in [
        vec!["--format", "json", "search", "note", "--all-projects"],
        vec!["--format", "csv", "search", "note", "--all-projects"],
        vec!["--format", "csv", "export"],
        vec!["--format", "graphml", "export"],
        vec!["entity", "list"],
        vec!["--format", "json", "entity", "list"],
    ] {
        let (_, result) = read_one_line_then_close(local(dir.path()).args(&args));
        assert_eq!(result.code, Some(0), "{args:?} stderr: {}", result.stderr);
        assert_eq!(result.stderr, "", "{args:?}");
    }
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
