//! Tests for the CLI defects that the audit of agent calls found: search and output
//! (C4, C5, C9). See `agent_usability.rs` for the other parts.

use std::path::Path;

use tempfile::TempDir;

mod common;

use common::{finish, json_of, local, remote, start_daemon, stdout_of, Finished};

// ── C4: search modes, filters and query text ───────────────────────────────────

/// Entities with types and tags for the search tests. `syntax_note` has the texts that
/// were errors for the query parser.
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
        vec![
            "entity",
            "add",
            "syntax_note",
            "--type",
            "note",
            "-o",
            "use foo:bar and a (b and x\"y and c++ [x] and kernel AND more",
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

/// Each mode has a result that only that mode gives. If two mode names selected one
/// engine, a line of this table fails.
#[test]
fn c4_each_mode_name_selects_its_engine() {
    let dir = search_fixture();
    let alice = vec!["alice".to_string()];
    let alice_and_bob = vec!["alice".to_string(), "bob".to_string()];
    let part_of_a_word = vec!["propcashflow_note".to_string()];
    let none: Vec<String> = Vec::new();

    // (query, exact, fuzzy, fulltext, hybrid)
    // - "propcash" is a part of a word: the index does not have it.
    // - "rust engineer" is two words that are not adjacent: no text has that string. The
    //   index finds each entity that has one of the words. The fuzzy matcher needs the
    //   two words.
    // - "engneer" has a typing error: only the fuzzy matcher accepts it.
    for (query, exact, fuzzy, fulltext, hybrid) in [
        (
            "propcash",
            &part_of_a_word,
            &part_of_a_word,
            &none,
            &part_of_a_word,
        ),
        (
            "rust engineer",
            &none,
            &alice,
            &alice_and_bob,
            &alice_and_bob,
        ),
        ("engneer", &none, &alice_and_bob, &none, &none),
    ] {
        for (mode, expected) in [
            ("exact", exact),
            ("fuzzy", fuzzy),
            ("fulltext", fulltext),
            ("hybrid", hybrid),
        ] {
            assert_eq!(
                &search_names(dir.path(), &[query, "--mode", mode]),
                expected,
                "query {query:?}, mode {mode}"
            );
        }
        // `--fuzzy` is the fuzzy mode, and no flag is the hybrid mode.
        assert_eq!(&search_names(dir.path(), &[query, "--fuzzy"]), fuzzy);
        assert_eq!(&search_names(dir.path(), &[query]), hybrid);
    }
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

/// The texts that were errors for the query parser. Each one must give the entity that
/// has the text, not only exit code 0.
#[test]
fn c4_special_characters_in_the_query_find_the_text() {
    let dir = search_fixture();
    for query in ["foo:bar", "a (b", "x\"y", "c++ [x]", "kernel AND"] {
        for mode in [None, Some("hybrid"), Some("fulltext"), Some("exact")] {
            let mut args = vec!["search", query];
            if let Some(mode) = mode {
                args.extend(["--mode", mode]);
            }
            let result = finish(local(dir.path()).args(&args));
            assert_eq!(
                result.code,
                Some(0),
                "query {query:?}, mode {mode:?}: {}",
                result.stderr
            );
            assert_eq!(result.stderr, "", "query {query:?}, mode {mode:?}");
            assert_eq!(
                result.stdout,
                format!(
                    "Search results for '{query}' in default (1 found):\n  syntax_note (note)\n"
                ),
                "query {query:?}, mode {mode:?}"
            );
        }
    }

    // A text with no word and no match gives an empty result, not an error.
    for query in ["(((", "::", "[ ]"] {
        let result = finish(local(dir.path()).args(["search", query]));
        assert_eq!(result.code, Some(0), "query {query:?}: {}", result.stderr);
        assert_eq!(
            result.stdout, "No results found in default\n",
            "query {query:?}"
        );
        assert_eq!(result.stderr, "", "query {query:?}");
    }

    // A text with no word has no term for the index. The exact engine finds the string.
    let result = finish(local(dir.path()).args(["search", "\""]));
    assert_eq!(result.code, Some(0), "{}", result.stderr);
    assert_eq!(
        result.stdout,
        "Search results for '\"' in default (1 found):\n  syntax_note (note)\n"
    );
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
