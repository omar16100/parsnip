# Plan: CLI defects found in agent use (19 December 2026)

Status: C1 to C11 are done on branch `fix/agent-cli-defects` (11 local commits, 19 and 20 December 2026). The branch is not pushed. There is no pull request and no release.

## Context

An audit read 1,679 `parsnip` calls that coding agents made through shell tools. 226 calls failed (13.5%). Most failures came from CLI behaviour that is easy to get wrong for a program that reads only the exit code and the last lines of the output:

- "Not found" printed on stdout with exit code 0, so `a && b` chains continued.
- `entity add` replaced an entity with the same name, with no message.
- An observation that starts with a hyphen (`-o "--seat 12A"`) was read as a flag.
- `entity get`, `observe` and `update` look in one project, and `search --all-projects` did not show which project a result is in.
- The search default was `exact`, while agent instructions assumed `hybrid`. `--type` and `--tag` had no effect in `hybrid` and `fulltext`. A query with `:`, `(` or `"` failed.
- A read command with a new `-p` name created that project. The database had 22 empty projects.
- A client with no `PARSNIP_AUTH_TOKEN` in its environment could not use a daemon that needs a token.

## Approach

Each defect gets a test that fails first, then the change. The messages that agents and tools already match (`Entity 'x' not found in project 'y'`) keep their text. The changes are in the CLI and in the shared search code. The storage format and the RPC protocol do not change.

## Phases

| # | Change | State |
|---|--------|-------|
| C1 | "Not found" gives exit code 1, with a hint that names the projects that have the entity. The message stays on stdout (see Decisions) | done, `3e0b307` |
| C2 | `allow_hyphen_values` for `--obs`, `--add-obs`, the `observe` content and the `search` query | done, `0987142` |
| C3 | `entity add` fails when the entity exists; new flag `--replace` | done, `1ca6909` |
| C4 | `--mode` is a value list (unknown value is an error), default `hybrid`; filters apply in `hybrid` and `fulltext`; tolerant query parser with `exact` as fallback; rank order; one shared search function for the CLI, the daemon and the MCP tool | done, `89855dc` |
| C5 | `search --all-projects` shows the project of each result (table, JSON, CSV) | done, `686fa20` |
| C6 | Read commands do not create a project. `search`, `entity list` and `relation list` give an empty result and a note on stderr; the other commands give "not found" with exit code 1 | done, `2b32b47` |
| C7 | Project names: not empty, no whitespace at the start or end. The check runs only where a project is made | done, `dd31b82` |
| C8 | Token file: config key `auth_token_file` and `PARSNIP_AUTH_TOKEN_FILE`; one retry with the file token when the daemon refuses the token of the variable, only for a loopback URL | done, `fec2489` |
| C9 | A closed pipe gives exit code 0 and no error line | done, `10c55f8` |
| C10 | `entity delete --force` on an entity that does not exist, and `relation delete` on a relation that does not exist: "not found", exit code 1 | done, `30add88` |
| C11 | Version 0.3.0, CHANGELOG, README, `docs/llms.txt`, `docs/index.html`, `docs/c4model.md`; the `--no-default-features` build compiles | done, the commit that has this line |

Behaviour changes for users (reason for 0.3.0): exit codes for "not found", `entity add` on an existing name, the search default, and read commands on a project that does not exist.

## Verification

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- `cargo test --workspace --all-features`
- `cargo check -p parsnip-cli --no-default-features` (the feature-gated fallbacks must build)
- New integration tests in `crates/parsnip-cli/tests/agent_usability.rs`: one test for each defect, in local mode, and in remote mode with a real daemon for C1, C3, C6 and C8.
- Unit tests in `parsnip-search` (filters, special characters) and `parsnip-core` (project name).

## Decisions

- C1: the "not found" message stays on stdout. Agents frequently hide stderr
  (`2>/dev/null`), and tools match the text. The exit code is the signal for a shell chain.
- C1 and C10: the two rows name `relation delete`. The check is in the C10 commit. The C6
  commit has the "not found" result of `relation delete` for a project that does not exist.
- C1: the test helpers `Daemon`, `start_daemon` and `parsnip()` moved to
  `crates/parsnip-cli/tests/common/mod.rs` in the C1 commit, not in the C8 commit. The
  remote tests of C1, C3 and C6 need them.
- C4: `fulltext` has no hard parser failure with the tolerant parser. "Parser failure" is:
  the tolerant parser reports one or more errors.
- C4: the test `search_table_is_unchanged` changed. The rank order puts `bob` before
  `alice` for the query `likes` (BM25 gives the shorter text the higher score), so the
  requirement "keep the rank order" and the requirement "this test must pass with no
  change" cannot be true together. The test now pins the old text for `--mode exact` and
  the rank order for the default mode. The format of the lines is the same.
- C4: the in-memory index has one writer thread, and hits with an equal score keep the
  input order. Without this, the order of equal hits changes from run to run.
- C5: the CSV column `project` is the last column, so the first three columns stay where
  0.2.0 has them. A result whose project id has no project shows the id.
- C7: the MCP tool `create_entities` had its own call of `validate_project_name`. That call
  is removed, because the dispatcher makes the check when it makes the project, and an old
  project with an invalid name must stay usable.
- C8: an empty `PARSNIP_AUTH_TOKEN` is the same as no variable for a client. A leading `~/`
  in a token file path is expanded.
- C11: `cargo check -p parsnip-cli --no-default-features` did not compile on `origin/main`
  (96597e8): a build with no storage feature had no `storage` value. The C11 commit adds
  the fallback, because the gate must pass.
- C11: the CHANGELOG has no link definition for `[0.3.0]`. The tag `v0.3.0` does not
  exist. Add the link and the date at the release.

## Verification results (20 December 2026)

- Tests: 121 pass on `origin/main` and 245 pass after C11
  (`cargo test --workspace --all-features`, no failure, no ignored test).
- A release build (`panic = "abort"`) was made in the worktree and run on a temporary
  database: `export | head -1` and `search note --all-projects | head -1` give exit code 0
  and an empty stderr.
- Not tested: a daemon on a host that is not loopback (the retry rule for such a host has
  unit tests only), Linux, Windows, and the SQLite backend with the new integration tests.
- Not done: the installed binary and the daemon on port 8787 are not changed.

## Open items

- `search --limit` above 100 gives 100 results at most: the engines use the default page
  size. This was so before.
- The MCP tools still resolve a project with get-or-create, so a read tool
  (`read_graph`, `search_knowledge` with `projectId`) creates a project with a valid name.
- `entity delete` and `project delete` with no `--force` print a request for the flag and
  give exit code 0. `search` with no query and no tag prints a request and gives exit code 0.
- `search --bogus-flag` is now a search for the text `--bogus-flag` (a result of
  `allow_hyphen_values`), not a usage error.
- The HTTP client reads the proxy variables of the environment. The loopback rule of the
  token retry does not look at a proxy.

## Status

- 19 December 2026: plan written, branch made from `origin/main` (96597e8).
- 19 December 2026: C1 to C10 done, one commit for each row. Each commit passed
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  and `cargo test --workspace --all-features`.
- 20 December 2026: C11 done. The three gate commands and
  `cargo check -p parsnip-cli --no-default-features` pass.
