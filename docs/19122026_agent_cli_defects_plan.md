# Plan: CLI defects found in agent use (19 December 2026)

Status: C1 to C11, the review corrections F1 to F12 and the second review corrections G1 to G7 are done (pull request 15, 19 to 21 December 2026). The release of version 0.3.0 is dated 21 December 2026 (tag `v0.3.0`).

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
- C4: the first version used the tolerant query parser of tantivy, with the exact engine
  as the fallback. The review correction F2 replaced the parser with plain words, and F3
  replaced the fallback rule. See "Review corrections".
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
  in a token file path is expanded. The first version sent the file token to each host
  when no token variable was set; F1 corrected that.
- C11: `cargo check -p parsnip-cli --no-default-features` did not compile on `origin/main`
  (96597e8): a build with no storage feature had no `storage` value. The C11 commit adds
  the fallback, because the gate must pass.
- C11: the CHANGELOG got its date (21 December 2026) and the link definition for
  `[0.3.0]` in the last commit before the merge.

## Review corrections

Two independent code reviews of the 11 commits found defects in the changes, and the
coordinator confirmed them with the release build. Each row is one commit.

| # | Correction | State |
|---|------------|-------|
| F1 | A token file (first token and retry token) is used only for a loopback server URL. For a different host no file token goes out, and the message for a refusal says that `--auth-token` or `PARSNIP_AUTH_TOKEN` is necessary. `HttpTransport` uses no proxy for a loopback URL | done, `2da715b` |
| F2 | The query text is plain words: the tokenizer of each field, and one optional term query for each word. No query parser. 2,000 characters and 64 words at most. A text with no word uses the exact engine | done, `10ee1e7` |
| F3 | `hybrid` is the ranked full-text hits, then the exact matches that are not in the list (key: project id and name). `fulltext` is the ranked hits only | done, `2afa043` |
| F4 | No index when the filtered set is empty; one writer thread with the minimum budget (15 MB); the daemon paths run the search in `spawn_blocking` | done, `d5e94a3` |
| F5 | Only a stdout write of the output helpers counts as a closed pipe (marker `StdoutClosed`). "Not found" keeps exit code 1. No `println!` and no `eprintln!` in the CLI crate; a failed stderr write is ignored | done, `78d55c5` |
| F6 | Capability `search/v2`. A search with no `--mode` against a daemon with no `search/v2` uses `exact`, with one note on stderr | done, `b512758` |
| F7 | The tag note goes to stderr; delete with no `--force` gives exit code 1; `search --type` with no query works; `search` with nothing gives exit code 1; `project use` says that it has no effect; `config get` of a key that is not set prints `(not set)` | done, `735704b` |
| F8 | `--limit` sets the page size of the query (1,000 maximum, with a note on stderr); the fuzzy engine stops at the page size | done, `3625178` |
| F9 | One new RPC method `storage/mutate_entity` under a dispatcher lock, the trait method `StorageBackend::mutate_entity`, the capability `storage/v2`. `entity add`, `observe` and `update` use it; an older daemon gets the read and save requests | done, `7175b6d` |
| F10 | `storage/save_project` checks the name when the project is new. An old project with a bad name stays usable | done, `6d02e4c` |
| F11 | Stronger tests: the daemon name check through a direct RPC; the 401 answers of the retry are counted; the default search mode with `-MP3` and `CR -MP3`; a mode test in which each mode has a result of its own; the output of the special character queries. `agent_usability.rs` is three files | done, `e3afb24` |
| F12 | CHANGELOG, README, `docs/llms.txt`, `docs/index.html`, `docs/c4model.md`, this plan and `todo.md` | done, the commit that has this line |

Decisions in the corrections:

- F1: the note about the token file is also in the message when a token from
  `PARSNIP_AUTH_TOKEN` is refused by a server that is not loopback and a token file is
  configured.
- F2: the limit of 64 words is for each field (name and content), so a query has 128 term
  queries at most. Phrase queries and field queries of 0.2.0 `fulltext` are gone; the
  CHANGELOG says so.
- F3: when the union is larger than the page size, the ranked hits stay and the exact
  matches fill the rest.
- F5: a write error of a "not found" or "already exists" message is ignored (a debug log),
  and the exit code stays 1.
- F6: `--fuzzy` is an explicit mode, so it gives no note.
- F7: `project use` still gives "not found" first for a project that does not exist. It
  writes no config file.
- F9: the mutation is a provided method of `StorageBackend`, so the CLI has one call for
  local and remote mode. `RemoteStorage` selects the RPC or the old requests from the
  capability. The lock is one lock for all entity mutations of a daemon.
- F9: `storage/v2` is in `/health` from the F9 commit, not from the F6 commit, because the
  method did not exist before.

## Second review corrections

Two reviews of the commits F1 to F12 confirmed: no deadlock, the token retry applies a
change one time, no file token goes to a host that is not loopback, and 50 parallel
observes keep all observations. They found the items below. Each row is one commit.

| # | Correction | State |
|---|------------|-------|
| G1 | A semaphore of 4 permits for the off-thread searches in an index mode. A search that waits does not fail | done, `b31fa2b` |
| G2 | `project delete` with no `--force` writes its two lines as one refusal, so its exit code is 1 also with a closed pipe. Each refusal path has a test with a reader and with no reader | done, `f919087` |
| G3 | The entity lock is taken in `storage/delete_entity`, `storage/save_entity`, `storage/save_entities_batch`, `storage/save_graph` and `storage/delete_project`. The MCP tools that change an entity use `mutate_entity` (or the delete) through the dispatcher, under the same lock. One note on stderr for an entity change through a daemon with no `storage/v2` | done, `bfa5dda` |
| G4 | `No changes specified` and `Project 'x' already exists` go through the view layer (JSON with `--format json`). `project create` of a project that exists gives exit code 1 | done, `55abfad` |
| G5 | `limit_query_text`: trim, "only whitespace is no text", 2,000 characters, 64 words. It applies in each mode, in the RPC and in the MCP tool. The CLI prints one note for a cut. One lower-case query and one fuzzy pattern for a search | done, `d25131b` |
| G6 | The stale token test uses a mutation that adds an observation, and asserts that it is there one time | done, `348dd11` |
| G7 | CHANGELOG, README, `docs/llms.txt`, `docs/c4model.md`, this plan and `todo.md` | done, the commit that has this line |

Decisions in the second corrections:

- G1: only the index modes (`fulltext`, `hybrid`) take a permit. The exact and the fuzzy
  mode make no index.
- G3: `storage/delete_project` also takes the entity lock, because it deletes entities.
- G3: `EntityMutation` has the new field `remove_observations` for the MCP tool
  `delete_observations`. The field is not in a request when it is empty.
- G3: the MCP tools count the requested items in their answer, as before. A tool call
  that changes nothing does not save the entity.
- G3: the note for a daemon with no `storage/v2` is in the CLI (stderr, one for each
  process). The stdio proxy logs one warning at its start.
- G5: the trim applies in each mode, also in `exact`. A query with a space at its start
  no longer looks for that space.
- G5: the heading of a search result shows the query text after the limits.
- G5: the test of F2 changed. Its query has 3,006 characters, so the CLI prints the note
  about the cut. The test sends the full text to the daemon in a direct request.

## Verification results (20 December 2026)

- Tests (`cargo test --workspace --all-features`): 121 pass on `origin/main`, 245 pass
  after C11, 316 pass after F11, 343 pass after G6. No failure and no ignored test.
- A release build (`panic = "abort"`) was made in the worktree after F11 and run on a
  temporary database and a temporary daemon:
  - `entity get nosuch | true` gives exit code 1.
  - `-p nope entity list 2>&1 | ghead -n 0` gives exit code 0 (no signal), also with `-vvv`.
  - `export | head -1` gives exit code 0; `export -o <fifo>` with no reader gives exit
    code 1 and `Error: Broken pipe`.
  - `search "git commit -m"` gives the two entities, the one with `-m` first.
  - `search learn` gives the full-word match and then the part-word match.
  - `search bulk --limit 150` with 130 matches prints `(130 found)`.
  - The query with 1,500 parentheses through the daemon gives exit code 0, and the daemon
    answers the subsequent request.
  - 20 parallel `entity observe` give 20 observations; 10 parallel `entity add` of one
    name give one `Created entity` and nine "already exists".
- The release binary was built again after G6 (G7 changes only documents) and run on a
  temporary database of 6,301 entities and a temporary daemon:
  - `project delete pp | true` gives exit code 1.
  - `-f json project create pp` for a project that exists prints JSON and gives exit
    code 1; `-f json entity update a --remove-tag absent` prints JSON.
  - `search " cashfl "` finds `cashflow_note`; `search "   "` gives exit code 1.
  - `--mode fuzzy` with 300 words took 0.07 s, and with a query of 840 kB 0.08 s.
  - 40 parallel `hybrid` searches all gave exit code 0 and the same output.
  - 20 `entity observe` in parallel with 20 MCP `add_observations` kept 40 observations.
- Not tested: a daemon on a host that is not loopback (the tests use a fake daemon as the
  HTTP proxy for a TEST-NET address), Linux, Windows, and the SQLite backend with the new
  integration tests. A real daemon of 0.2.0 was not run: the tests for an older daemon use
  a fake daemon with the `/health` answer of 0.2.0.
- Not done: the installed binary and the daemon on port 8787 are not changed.

## Open items

- A page number above 0 has no effect in `fulltext`, `hybrid` and `fuzzy`: the result is
  the first page. Only the MCP tool `search_knowledge` has a page number.
- The SQLite backend has no atomic entity change: two processes can open one SQLite file,
  and an entity change in local mode is a read and then a save in the process.
- A client older than 0.3.0 that writes through a daemon of 0.3.0 still reads and then
  saves in two requests. A parallel change can be lost.
- A query is cut at 64 words; for the full-text index at 64 different words for each
  field.
- `import --merge` replaces an entity of the same name, and `import` ignores `-p` (it
  uses `--target-project` or the project names of the file).
- The MCP read tools (`read_graph`, `open_nodes`, `search_knowledge` with `projectId`) still
  resolve a project with get-or-create, so they create a project with a valid name.
- The MCP tool `search_knowledge` ignores `pageSize` when there is no `page`.
- `search --bogus-flag` is a search for the text `--bogus-flag` (a result of
  `allow_hyphen_values`), not a usage error.
- For a daemon that is not on a loopback address, the HTTP client still reads the proxy
  variables of the environment. The token of `--auth-token` or `PARSNIP_AUTH_TOKEN` then
  goes through that proxy, as in 0.2.0.
- The entity lock is one lock for all entities of a daemon. It was not measured under
  load.

## Status

- 19 December 2026: plan written, branch made from `origin/main` (96597e8).
- 19 December 2026: C1 to C10 done, one commit for each row. Each commit passed
  `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`
  and `cargo test --workspace --all-features`.
- 20 December 2026: C11 done. The three gate commands and
  `cargo check -p parsnip-cli --no-default-features` pass.
- 20 December 2026: review corrections F1 to F12 done, one commit for each row. Each
  commit passed the three gate commands. After F12,
  `cargo check -p parsnip-cli --no-default-features` passes.
- 20 December 2026: second review corrections G1 to G7 done, one commit for each row.
  Each commit passed the three gate commands. After G7,
  `cargo check -p parsnip-cli --no-default-features` passes and
  `cargo build --release -p parsnip-cli` succeeds.
- 20 December 2026: the branch was pushed and pull request 15 was opened. Three commits
  corrected tests for the Linux CI job: a command argument above the 128 KiB limit of
  Linux, a test that did not show the output of a failed client, and a fake daemon that
  recorded a request after it sent the answer. One failure of
  `concurrent_remote_clients_all_succeed` on Linux has no known cause; it did not come
  back in four later runs, and the test now prints the output of a failed client.
- 21 December 2026: CHANGELOG date and link set for the release of 0.3.0.
- 21 December 2026: the maintainer merged pull request 15 with a squash merge (`a9e576b`).
  The tree of the merge commit is identical to the tree of the reviewed branch head
  `b82773d`. CI on `main` passed. The commit ids in the tables of this document are in
  `refs/pull/15/head`. `main` has only the squash commit `a9e576b`.
- 21 December 2026: release 0.3.0, run 50747578994 of the release workflow.
  - The tag `v0.3.0` started the run. The `verify` job and the three `binaries` jobs passed.
  - The `publish` job failed at the first crate and uploaded nothing. The error was
    `the remote server responded with an error (status 403 Forbidden): authentication failed`.
    The release of 0.2.0 had the same error.
  - The maintainer published the five crates from a clean checkout of `a9e576b`. The order
    was parsnip-core, parsnip-storage, parsnip-search, parsnip-mcp, parsnip-cli.
  - The maintainer ran `gh run rerun 50747578994 --failed` (attempt 2). `publish` skipped
    the five versions. `release` made the GitHub release with three archives and
    `checksums.sha256`.
  - `homebrew` failed at the step `Checkout homebrew-tap` with `Bad credentials`. Before
    that step it compared the three archives with `checksums.sha256` and ran the Linux
    binary of the release (`parsnip 0.3.0`). The conclusion of the run stays `failure`
    because of this job.
  - The maintainer changed the formula by hand in omar16100/homebrew-tap#3.
- 21 December 2026: release checks.
  - The crates.io index has 0.3.0 for the five crates. Each checksum is equal to the
    checksum of the package made from `a9e576b`.
  - `cargo install parsnip-cli --version 0.3.0 --locked` gives `parsnip 0.3.0`.
  - The archives agree with `checksums.sha256`.
  - `install.sh` from `main` installs `v0.3.0` and verifies the checksum.
  - The `sha256` values of the formula are equal to the checksums of the archives.
  - The workflow ran `--version` on the Linux build, on the Linux archive of the release
    and on the arm64 macOS build.
  - Not tested: `brew install` of the formula.
  - Not tested: the x86_64 macOS binary. No test ran it. The workflow checked only its
    architecture.
- Open after the release:
  - The two repository secrets have the date 14 December 2025 and are not valid. crates.io
    refuses `CARGO_REGISTRY_TOKEN` (403). GitHub refuses `HOMEBREW_TAP_TOKEN`
    (`Bad credentials`). At the release of 0.2.0 that token read the tap but had no push
    permission.
  - Replace the two secrets before the next release. The new tap token must have write
    access to `omar16100/homebrew-tap`. Run the workflow `Update Homebrew` with `dry_run`
    before the next tag. That run checks the push access and pushes nothing.
  - `Cargo.lock` has `pin-project-lite 0.2.16`, which is yanked on crates.io. Run
    `cargo update -p pin-project-lite` (0.2.19 is not yanked).
  - Each job shows the warning `Node.js 20 is deprecated`. Update `actions/checkout@v4`,
    `actions/upload-artifact@v4`, `actions/download-artifact@v4` and
    `softprops/action-gh-release@v2` before the next release.
