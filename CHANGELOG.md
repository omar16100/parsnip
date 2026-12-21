# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this
project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). All five
crates (`parsnip-core`, `parsnip-storage`, `parsnip-search`, `parsnip-mcp`, `parsnip-cli`)
share one version.

## [Unreleased]

## [0.3.0] - 2026-12-21

This version changes the results of the CLI for programs that read its exit code and its
output: scripts and coding agents. An audit of the `parsnip` calls that coding agents make
found the defects (C1 to C11), and code reviews of the changes found more (F1 to F10 and
G1 to G6).
The plan is in `docs/19122026_agent_cli_defects_plan.md`.

Behaviour changes. Read these before you upgrade a script or the instructions of an agent:

- Exit codes. A "not found" result gives exit code 1 (it was 0). The message stays on
  stdout with the same text, for example `Entity 'x' not found in project 'default'`. This
  applies to `entity get`, `entity observe`, `entity update`, `entity delete`,
  `relation add`, `relation delete`, `relation traverse`, `relation find-path`,
  `project use`, `project delete`, `project stats` and `export`.
- `entity add`. When an entity with the name is in the project, the command changes
  nothing and gives exit code 1 (it replaced the entity with no message). Use
  `entity observe` to add an observation, or `entity add --replace` to replace.
- `entity delete` and `project delete` with no `--force` give exit code 1 (it was 0). They
  delete nothing, as before.
- `project use NAME` has no effect, says so and gives exit code 1. It printed
  `Default project set to`, and no command read that value. Give `-p NAME` on each command.
- `project create NAME` for a project that exists gives exit code 1 (it was 0). Nothing is
  created or changed, as before.
- Search default. `search` uses `--mode hybrid` when there is no `--mode` (it was `exact`).
  `hybrid` gives the full-text hits in rank order, then each exact match that is not in
  that list. Against a daemon that is older than 0.3.0 the default stays `exact`.
- Search text. In `hybrid` and `fulltext` the query text is plain words. It is not a query
  language: `"a phrase"`, `field:word`, `AND`, `-word` and parentheses have no special
  function. In 0.2.0 `fulltext` used the query syntax of tantivy.
- `search` with no query, no `--tag` and no `--type` gives exit code 1 (it was 0). A query
  of only whitespace is no query.
- Search limits. Each mode reads 2,000 characters and 64 words of a query at most, and
  whitespace at the two ends of a query is not a part of it.
- Read commands on a project that does not exist. They do not create the project. `search`,
  `entity list` and `relation list` print their empty result, print
  `Project 'x' does not exist.` on stderr and give exit code 0. The other commands give the
  "not found" result with exit code 1. `export` of a project that does not exist gives
  exit code 1.

### Added

- `entity add --replace` replaces an entity that has the same name (C3).
- A "not found" result for an entity names the other projects that have an entity with
  that name, on a second stdout line: `Found in project: X (use -p X)` or
  `Found in projects: A, B (use -p NAME)` (C1).
- `search --all-projects` shows the project of each result in the table:
  `name (type) [tags] @project`. The JSON output of `search` has a `project` field in each
  result, and the CSV output has a new last column `project`. A search in one project keeps
  its table (C5).
- `search --type T` with no query and no tag gives the entities of that type. The heading
  is `Search results for type 'T' in ...` (F7).
- Token file for a client of a daemon on the same machine. The client token sources are, in
  this order: `--auth-token`, `PARSNIP_AUTH_TOKEN`, the file in `PARSNIP_AUTH_TOKEN_FILE`,
  the file in the new config key `auth_token_file`. The file content is trimmed. A token
  file that is empty or that cannot be read is an error when it is the selected source
  (C8).
- The token file is used only when the host of the server URL is loopback (`127.0.0.1`,
  `::1` or `localhost`). For a different host the file is not read and no file token is
  sent. When that daemon refuses the request, the message says that the token file is
  only for a loopback server and that `--auth-token` or `PARSNIP_AUTH_TOKEN` is
  necessary (F1).
- One retry with the file token. When a loopback daemon answers HTTP 401, and the token
  came from `PARSNIP_AUTH_TOKEN`, and a token file gives a different token, the client
  sends the request a second time with the file token and keeps that token. There is no
  retry for a token from `--auth-token` (C8).
- `parsnip config get`, `set` and `list` have the key `auth_token_file` (C8).
- MCP tool `search_knowledge`: the `searchMode` list has `fulltext` and `hybrid`. The
  server accepted these values before; the schema did not list them (C4).
- Storage RPC: one new method, `storage/mutate_entity`. It reads an entity, changes it and
  saves it under a lock of the daemon. Its input is the project id, the entity name, an
  optional create part (type, replace), observations and tags to add, tags to remove and an
  optional new type. Its result is `created`, `updated` (with the list of changes),
  `already_exists` or `not_found`. The existing methods and the storage format do not
  change (F9).
- `/health` has two new capabilities: `search/v2` (the search of this version) and
  `storage/v2` (the method `storage/mutate_entity`) (F6, F9).
- A client that changes an entity through a daemon with no `storage/v2` prints one note
  on stderr: the change is a read and then a save in two requests, and a parallel change
  of the same entity can be lost. The stdio proxy logs one warning at its start (G3).
- A long query is cut to the limits, and the CLI prints one note on stderr when it cuts
  a query (G5).
- Library API. `parsnip-search`: `run_search`, `run_search_blocking`,
  `run_search_off_thread`, `MAX_PARALLEL_INDEX_SEARCHES`, `peak_parallel_index_searches`,
  `limit_query_text`, `LimitedQuery`, `matches_type_and_tags`, `ExactMatcher`,
  `ExactSearchEngine::matches`, `search_blocking` on the exact and the fuzzy engine,
  `FullTextSearchEngine::index_all`, `FullTextSearchEngine::query_ranked`,
  `FullTextOutcome`, `MAX_QUERY_CHARS`, `MAX_QUERY_TERMS` and
  `IN_MEMORY_WRITER_BUDGET_BYTES`. `parsnip-storage`: `StorageBackend::mutate_entity`
  (with a default implementation), `EntityMutation`, `EntityCreate`,
  `EntityMutationOutcome`, `StorageDispatcher::mutate_entity` and `delete_entity`,
  `RemoteStorage::connect_with_options`, `connect_with_fallback`, `has_capability` and
  `with_transport_and_capabilities`, `ConnectOptions`,
  `HttpTransport::with_fallback_token` and `with_rejected_token_note`, and
  `remote::client::is_loopback_url`. `parsnip-core`: `Entity::remove_observation`,
  `ValidationError::EmptyProjectName` and `ValidationError::ProjectNameWhitespace`.

### Changed

- "Not found" results give exit code 1, and `export` of a project that does not exist
  gives exit code 1. There is no second `Error:` line (C1).
- `entity add` does not replace an entity. It prints `Entity 'x' already exists in
  project 'p'. Use 'parsnip entity observe' to add an observation, or --replace to replace
  it.` on stdout and gives exit code 1. The MCP tool `create_entities` does not change: it
  replaces an entity that has the same name, as before (C3).
- `search --mode` accepts only `exact`, `fuzzy`, `fulltext` and `hybrid`. A different value
  is a usage error with exit code 2 (it gave `exact` results). The default is `hybrid`.
  `SearchMode::default()` in `parsnip-core` stays `exact`, so an MCP client that sends no
  `searchMode` gets the same results as before (C4).
- `hybrid` gives the hits of the full-text index first, in rank order, then each exact
  match that is not in that list. Thus `hybrid` has all that `exact` finds, for example a
  part of a word (`cashfl` for `cashflow_note`). `fulltext` gives the ranked hits
  only. Results with an equal score keep the order of the storage. In 0.2.0 `hybrid` ran
  the full-text search, and its results had the order of the storage (C4, F3).
- In `hybrid` and `fulltext` the query text is plain words. The tokenizer of the index
  splits the text, and each word is one optional term. The query syntax of tantivy is not
  read: `-m` is the word `m` and not "not m", and `name:alice` is two words. A text with
  no word uses the exact engine (C4, F2).
- Query limits in each mode (`exact`, `fuzzy`, `fulltext`, `hybrid`), and in the
  `search/query` RPC and the MCP tool `search_knowledge`: whitespace at the two ends of the
  query text is removed, and the text is cut to 2,000 characters and 64 words. For the
  full-text index the limit is 64 different words for each field. The fuzzy mode read all
  of a long query before: 8.5 s for 300 words on 6,300 entities (F2, G5).
- A query of only whitespace is no query: with no `--tag` and no `--type` the CLI gives
  the "no query" message and exit code 1. `search " cashfl "` finds
  `cashflow_note` (G5).
- The daemon makes 4 indexes at the same time at most. One more `hybrid` or `fulltext`
  search waits for its turn (G1).
- The CLI, the daemon RPC `search/query` and the MCP tool `search_knowledge` call one
  function of `parsnip-search`, so they give the same results (C4).
- The type filter and the tag filter ignore case in all search modes. In `fuzzy` they were
  case-sensitive (C4).
- A search with no `--mode` against a daemon that has no `search/v2` (a daemon older than
  0.3.0) uses `exact`, and one note on stderr says that the daemon is older. An explicit
  `--mode` goes to the daemon as it is (F6).
- `search --limit N` sets the page size of the search, so a limit above 100 gives more
  than 100 results. The maximum is 1,000; a larger limit is cut to it, with a note on
  stderr. The fuzzy engine stops at the page size, as the other engines do (F8).
- Only `entity add`, `project create` and `import` create a project. `search`,
  `entity list/get/observe/update/delete`, `relation add/delete/list/traverse/find-path`,
  `project stats/use/delete` and `export` look for the project and do not create it (C6).
- Project names. A new project cannot have an empty name or a name with whitespace at the
  start or the end. The check runs where a project is made: `project create`,
  `entity add` to a new project, `import`, and the storage RPC methods
  `storage/get_or_create_project` and `storage/save_project` of the daemon (thus also the
  MCP tools). Lookup and delete have no check, so `project delete "" --force` removes such
  a project from an old database. `import` checks all project names before it writes
  (C7, F10).
- The MCP tool `create_entities` gets the project name check from the storage dispatcher.
  Its message for a name that is too long now starts with `Project error:` (C7).
- `entity add`, `entity observe` and `entity update` change the entity with one storage
  call (`mutate_entity`). Through a daemon of 0.3.0 that is one request, and the daemon
  does the read and the save under a lock. Their output does not change (F9).
- The daemon takes that lock for each write of an entity: `storage/mutate_entity`,
  `storage/save_entity`, `storage/delete_entity`, `storage/save_entities_batch`,
  `storage/save_graph` and `storage/delete_project`. The MCP tools `add_observations`,
  `delete_observations`, `add_tags`, `remove_tags`, `delete_entities` and `create_entities`
  change an entity under the same lock. `create_entities` still replaces an entity that
  has the same name (G3).
- `project create NAME` for a project that exists is a refusal with exit code 1. Its
  message, and the message `No changes specified` of `entity update`, are JSON with
  `--format json` (G4).
- `entity delete` and `project delete` with no `--force` keep their message and give exit
  code 1 (F7).
- `project use NAME` writes no config file. It prints that it has no effect in this
  version and gives exit code 1 (F7).
- `search` with no query, no tag and no type prints
  `Please provide a search query, --tag or --type` and gives exit code 1 (F7).
- `entity update --remove-tag T` for a tag that the entity does not have: the note
  `Tag 'T' not found on entity` goes to stderr. On stdout it was before the JSON of
  `--format json` (F7).
- `config get KEY` for a key that is known and not set prints `(not set)` with exit code 0.
  It said `Unknown config key` (F7).
- The message for a token that the daemon refuses also names `PARSNIP_AUTH_TOKEN_FILE` and
  `auth_token_file`. An empty `PARSNIP_AUTH_TOKEN` is the same as no variable for a
  client (C8).
- A client does not use a proxy (`HTTP_PROXY` and related variables) for a daemon on a
  loopback address (F1).
- The index for a `hybrid` or `fulltext` query has one writer thread with a memory budget
  of 15 MB (it was 50 MB). No index is made when no entity passes the filters. The daemon
  runs the index build and the search on a blocking thread (F4).
- `FullTextSearchEngine::search` with no query text gives the entities that pass the type
  and tag filters (it gave no entity). It reads the text as plain words and does not
  return `SearchError::Query` for text such as `foo:bar`. `HybridSearchEngine` and the
  full-text engine identify a result by project and name, not by name only (C4, F2).
- Breaking for library users: `ValidationError` has two new variants, and
  `validate_project_name` refuses an empty name and whitespace at the start or the end.

### Fixed

- Text that starts with a hyphen gave a usage error. `entity add --obs/-o`,
  `entity update --add-obs`, the content of `entity observe` and the query of `search`
  accept such text, for example `-o "--seat 12A is taken"` (C2).
- `--type` and `--tag` had no effect with `--mode hybrid` and `--mode fulltext`. The
  filters apply before the index is made (C4).
- `search --tag x` with no query text gave no result with `--mode hybrid` and
  `--mode fulltext` (C4).
- A query with `:`, `(`, `"` or `[` failed with a parser error in `hybrid` and `fulltext`,
  for example `foo:bar`, `a (b` and `c++ [x]` (C4, F2).
- The full-text engine identified a hit by its name only. An entity with the same name in
  a different project was a result also when its text did not match. A hit now has the
  key (project, name). A search in all projects showed such entities with no project
  (C4, C5).
- A read command with a new `-p` name created that project. A typing error in the name
  left an empty project in the database (C6).
- `search` looked for its project two times (C6).
- `parsnip export | head -1` stopped with a panic (the release build ends with an abort
  signal), and `parsnip search x --all-projects | head -1` printed `Error: Broken pipe`
  with exit code 1. When the reader of stdout closes the pipe, a command that succeeds
  ends with exit code 0 and no error text (C9).
- A closed stderr stopped the program with a panic: `parsnip -p nope entity list 2>&1 |
  head -0` ended with SIGABRT in the release build. A failed write to stderr is ignored
  (F5).
- `entity delete NAME --force` printed `Deleted entity` for an entity that does not exist.
  It gives the "not found" result with exit code 1 (C10).
- `relation delete` printed `Deleted relation` for a relation that does not exist. It
  prints `Relation 'a -[t]-> b' not found in project 'p'` and gives exit code 1 (C10).
- Two clients of one daemon that changed one entity at the same time lost a change: the
  CLI read the entity and saved it in two requests. With a daemon and a client of 0.3.0,
  `entity add`, `entity observe` and `entity update` are one step on the daemon (F9).
- A delete of an entity in parallel with a change of it: the entity was there again after
  the delete. A change of an entity through an MCP tool in parallel with a change through
  the CLI lost one of the two (G3).
- A refusal gave exit code 0 when the reader of stdout closed the pipe:
  `parsnip project delete pp | true`. The exit code of a refusal is 1 with a reader and
  with no reader (G2).
- 30 parallel `hybrid` searches of a daemon started 30 index builds at the same time
  (G1).
- `cargo check -p parsnip-cli --no-default-features` did not compile (no storage feature).
  Such a build compiles now, and a command that needs the local database gives an error
  that names the `redb` and `sqlite` features.

### Known limitations

- A client older than 0.3.0 that writes through a daemon of 0.3.0 still reads an entity and
  then saves it in two requests. A change by a different client between the two can be
  lost. A client of 0.3.0 with a daemon older than 0.3.0 does the same, and prints a note.
- The SQLite backend can be opened by more than one process. An entity change in local
  mode is a read and then a save in the process, so two processes on one SQLite file can
  lose a change. Use a daemon for parallel writers.
- A page number above 0 has no effect in `fulltext`, `hybrid` and `fuzzy`: the result is
  the first page. Only the MCP tool `search_knowledge` has a page number.
- A query is cut at 64 words. For the full-text index that is 64 different words for each
  field.
- `import --merge` replaces an entity that has the same name, and `import` ignores `-p`
  (use `--target-project`).
- The MCP read tools (`read_graph`, `open_nodes`, `search_knowledge` with `projectId`)
  create a project that does not exist.
- The MCP tool `search_knowledge` ignores `pageSize` when there is no `page`.

## [0.2.0] - 2026-09-27

Install with `cargo install parsnip-cli` (the binary is `parsnip`; the crates.io crate
named `parsnip` is an unrelated project) or from the binaries on the GitHub release.

### Added

- Remote mode. The ReDB backend lets only one process open the database, so a running
  `parsnip serve` used to lock every other `parsnip` command out. Now one
  `parsnip serve --transport sse` daemon owns the database and other CLI and MCP processes
  reach it over HTTP through a JSON-RPC storage API (`storage/*` and `search/query`).
  - Clients pick the daemon with `--server`, `PARSNIP_SERVER` or the `server_url` config
    key, in that order of precedence. `--local` uses the local database instead.
  - `parsnip serve` (stdio) with `PARSNIP_SERVER` set runs as an MCP proxy that never
    opens the database.
  - `GET /health` reports the version, capabilities and maximum request size, and clients
    check it when they connect.
  - New `parsnip-cli` features: `remote` (on by default) and `remote-tls` (rustls, for
    `https://` daemon URLs). `sse` is now on by default as well.
- HTTP/SSE server authentication: a bearer token from `--auth-token` or
  `PARSNIP_AUTH_TOKEN`, and binding a non-loopback address requires `--allow-remote` plus
  a token.
- Input checks on MCP writes: `create_entities` checks the batch size and the project name,
  entity name, observation and tag lengths, and `create_relations` checks the batch size
  and entity name lengths (limits in `crates/parsnip-core/src/limits.rs`).
  `traverse_graph` caps depth at 50.
- Library API: `Relation` has optional `from_project_id` and `to_project_id` fields for
  relations between projects, and `StorageBackend` has `get_all_relations_all_projects`,
  `get_relations_for_entity_global`, `get_or_create_project`, `save_entities_batch` and
  `save_relations_batch`.

### Changed

- `--format json` and `--format csv` now take effect for `entity`, `relation`, `project`
  and `search` (they were parsed and ignored). With `--format json` their results are
  JSON, but some messages are still plain text on stdout: `project use`, "not found" and
  "already exists" notices, delete confirmations, and warnings such as a tag that is not on
  the entity. CSV works for `entity list`, `relation list`, `project list` and `search`;
  the other subcommands in those groups exit with status 2 before doing anything.
  `--format` is one global option, and `export` reads it (`json`, `csv` or `graphml`).
- Breaking: short options that collided with global ones are gone. Use `--force` for
  `entity delete` and `project delete`, `--description` for `project create`, `--depth` for
  `relation traverse` and `--target-project` for `import`; `-f`, `-d` and `-p` now always
  mean `--format`, `--data-dir` and `--project`.
- Breaking for library users: `StorageBackend` implementations must provide
  `get_all_relations_all_projects` and `get_relations_for_entity_global` (the other new
  methods have default implementations); `Relation` struct literals need the two new
  fields; `StorageError` has a new `Remote` variant; in `parsnip-mcp`, the unused
  `handlers::ToolHandler` is gone, `JsonRpcResponse.jsonrpc` is a `String`, `JsonRpcError`
  has a `data` field, and `StdioTransport::read_request` takes `&mut self` on an instance
  from `StdioTransport::new()`.
- `project stats` breakdowns and `relation traverse` entity lists print in a stable,
  sorted order.
- Full-text search builds its Tantivy index in memory per query instead of keeping one
  under `index/` in the data directory.
- `parsnip import` (including `--from-knowledgegraph`) writes entities and relations in
  batches.
- CLI commands run on a single-threaded Tokio runtime; `serve` keeps a multi-threaded one.
- Logs go to stderr.
- HTTP/SSE server: CORS allows only `localhost` and `127.0.0.1` origins on ports 3000 and
  8080 (it allowed any origin), and request bodies are limited to 32 MiB.
- The data directory is created with mode 0700 on Unix.
- CSV output prefixes cells that start with `=`, `+`, `-` or `@` with `'`, so spreadsheets
  do not evaluate them as formulas.
- Minimum supported Rust version is 1.88 (was 1.75).
- Each crate's package now includes the README and both license files, plus keywords,
  categories and a homepage link.
- Releases include a `checksums.sha256` file, which `install.sh` checks.
- Documentation: install instructions name the `parsnip-cli` crate, a Remote Mode section
  was added, performance figures are labelled as design targets, and the README and site
  no longer list a `vector` search mode, which the CLI and MCP server never offered (the
  `parsnip-search` crate has an optional `vector` engine that neither of them uses).

### Fixed

- `parsnip completions <shell>` panicked for every shell (conflicting short options).
- `parsnip export` panicked while parsing its arguments (two `--format` options shared one
  argument id).
- Two clients creating the same project at the same moment could end up with two project
  ids for one name, orphaning entities. Project creation is now atomic for the CLI, MCP
  tools, MCP proxies, `project create` and `import`, including SQLite across processes.
- A zero page size in a search request could abort the daemon. Page sizes are now clamped
  to 1..=1000.
- The MCP stdio server created a new buffered reader for every request; it now keeps one
  for the whole session.
- CLI search fetched relations once per matching entity; it now reads them once per
  project. Traversal looks up neighbours through an adjacency map.

### Security

- Dependency updates for published advisories: lz4_flex 0.11.6 (GHSA-vvp9-7p8x-rfvv),
  oneshot 0.1.13 (GHSA-rvr2-r3pv-5m4p), time 0.3.55 (GHSA-r6v5-fh4h-64xc), bytes 1.12.1
  (GHSA-434x-w66g-qw3r), rand 0.8.8 and 0.9.5 (GHSA-cq8v-f236-94qc). These pins come from
  `Cargo.lock`, so they apply to the release binaries and to `cargo install --locked`.
- Daemon hardening: the token is compared in constant time, an empty token is refused,
  and its value is not shown in `--help`. A daemon without a token rejects requests whose
  `Host` header names something other than a loopback address (`/health` excepted), which
  blocks DNS rebinding from web pages. The bind address is resolved and checked before
  the database opens. Clients do not follow redirects. Storage and search RPC responses
  are not broadcast to SSE subscribers.

### Known limitations

- Concurrent updates to one entity from different clients are last-write-wins.
- Deleting a project while another client writes to it can leave that client's new
  entities under the deleted project.
- On the HTTP/SSE transport, MCP responses are broadcast to every authenticated `/sse`
  subscriber.
- The `create_relations` MCP tool schema lists `fromProjectId` and `toProjectId`, but the
  server ignores them: relations are created in the `projectId` project.
- `add_observations` and `add_tags` do not apply the length checks that
  `create_entities` does.
- In remote mode, `relation traverse`, `relation find-path` and
  `search --include-relations` fetch whole projects to the client.
- The `lru` advisory (GHSA-rhfx-m35p-ff5j) reaches the build through tantivy 0.22 and needs
  tantivy 0.26 to clear. Tantivy keeps its cache private and does not call the affected
  `IterMut`.

## [0.1.0] - 2025-12-14

First release: the five crates on crates.io and binaries for Linux x86_64 and macOS
(x86_64, arm64).

### Added

- Knowledge graph of projects, entities (with observations and tags) and typed relations.
- ReDB (default) and SQLite storage backends, and an in-memory backend for tests.
- Exact, fuzzy and full-text (Tantivy BM25) search, within one project or across all.
- Graph traversal: breadth-first, Dijkstra shortest path, filters by entity and relation
  type.
- `parsnip` CLI with `entity`, `relation`, `search`, `project`, `import` (JSON, or
  `--from-knowledgegraph` for a knowledgegraph-mcp SQLite database), `export`, `serve`,
  `config` and `completions` commands.
- MCP server with 13 tools over stdio, and an HTTP/SSE transport behind the `sse` feature.
- `install.sh` shell installer for the release binaries.

[Unreleased]: https://github.com/omar16100/parsnip/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/omar16100/parsnip/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/omar16100/parsnip/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/omar16100/parsnip/releases/tag/v0.1.0
