# Architecture (C4)

Source of truth for parsnip's containers, components and data flows. Read this before
making architecture changes, and update it as part of them.

## Context

Parsnip is a knowledge graph for AI assistants. Two kinds of consumer use it:

- **People**, through the `parsnip` CLI.
- **LLM clients** (Claude Code and similar), through an MCP server.

Both may run on several machines (for example on one private network such as a Tailscale
tailnet) against a single graph, through remote mode. Without remote mode everything runs
on one machine against a local database file.

## The constraint that shapes everything

The default storage backend is redb, which takes an **exclusive process-wide lock**: exactly
one process may open the database. Any long-lived `parsnip serve` therefore locks every
other process out of the file. This is why the architecture has a daemon at its centre
rather than letting each invocation open the database.

## Containers

```
                    ┌───────────────────────────────────────────────┐
                    │  parsnip daemon (example: deploy/*.plist)      │
                    │  `parsnip serve --transport sse`               │
                    │                                                │
                    │  SOLE owner of parsnip.redb                    │
                    │                                                │
                    │  axum router, 127.0.0.1:<port> by default      │
                    │    GET  /health   (no auth; capabilities)      │
                    │    GET  /sse      (MCP event stream)           │
                    │    POST /message  (JSON-RPC, bearer auth)      │
                    │       ├── tools/*     → MCP tool surface       │
                    │       ├── storage/*   → StorageDispatcher      │
                    │       └── search/query→ search engines         │
                    └───▲───────────────▲───────────────▲────────────┘
                        │               │               │
              storage/* │      tools/*  │      storage/*│
                        │               │               │
        ┌───────────────┴──┐  ┌─────────┴────────┐  ┌───┴─────────────────┐
        │ parsnip CLI      │  │ MCP client       │  │ MCP proxy           │
        │ --server URL     │  │ (Claude Code)    │  │ `serve --transport  │
        │ RemoteStorage    │  │                  │  │  stdio` +           │
        │                  │  │                  │  │ PARSNIP_SERVER      │
        └──────────────────┘  └──────────────────┘  └─────────────────────┘
                                                     e.g. spawned over SSH
                                                     from another machine
```

A CLI invocation with no server configured opens the database directly instead. That is
the single-machine, no-daemon mode, and it is still the default when nothing is set.

| Container | Technology | Responsibility |
|---|---|---|
| CLI (`parsnip <command>`) | Rust binary, clap, current-thread tokio runtime | Command surface; opens the database or uses `RemoteStorage` |
| MCP server, stdio (`parsnip serve`) | Same binary | MCP tools for one LLM client; local database or proxy via `PARSNIP_SERVER` |
| Daemon (`parsnip serve --transport sse`) | Same binary, axum, multi-thread tokio runtime | Sole database owner; serves `tools/*`, `storage/*`, `search/query` |
| Database | redb file `parsnip.redb` (or `parsnip.sqlite` with the `sqlite` feature) in the data directory | Entities, relations, projects |
| Search | In-process library (`parsnip-search`): exact, nucleo fuzzy, tantivy full-text built in memory per query | Runs wherever the data is: in the CLI locally, in the daemon remotely (there on a blocking thread) |
| Config | `~/.parsnip/config.toml` (or `$XDG_CONFIG_HOME/parsnip/`) | `server_url` and `auth_token_file` are read at runtime, the second one only by a remote client |

## Components

| Crate | Responsibility |
|---|---|
| `parsnip-core` | Domain types (Entity, Relation, Project, SearchQuery), traversal, validation limits |
| `parsnip-storage` | `StorageBackend` trait and its implementations: redb, sqlite, memory, and remote |
| `parsnip-storage::remote` | The storage RPC. `protocol` (wire format), `dispatch` (server side), `client` (`RemoteStorage`) |
| `parsnip-storage::mutation` | `EntityMutation`: the change of one entity as one step (`StorageBackend::mutate_entity`, RPC `storage/mutate_entity`) |
| `parsnip-search` | Exact, fuzzy and full-text (tantivy) search engines; `run_search` (the one mode switch) and `matches_type_and_tags` (the one type and tag filter) |
| `parsnip-mcp` | MCP server: tool surface, JSON-RPC transport, SSE/HTTP router; hosts the storage dispatcher |
| `parsnip-cli` | Command surface, output, config; chooses local or remote storage at runtime; selects the client token (`auth`); gives the exit code (`exit`) |

### Why remoting happens at the storage trait

`AppContext.storage` is `Arc<dyn StorageBackend>`. Every command handler calls through that
trait, so pointing the CLI at a daemon requires no changes in the handlers, and no command
loses capability. The alternative considered was routing the CLI through the MCP tool
surface; that surface has no equivalent for relation weights, entity timestamps, filtered
listing, project create/delete, import or export, and its mutation tools return prose
rather than data.

The cost is that the trait is a fine-grained RPC boundary, so remote mode is chatty.
`search/query` exists because search is the hot path: it would otherwise pull the entire
entity set across the network per query, and full-text could not work at all, since the
index belongs to whoever owns the data. `traverse`, `find-path` and `--include-relations`
still fetch whole projects client-side.

## Data flows

**Local CLI command** (no server configured)
```
parsnip entity add → AppContext::new opens redb → handler → ctx.storage.save_entity
```

**Remote CLI command**
```
parsnip entity add → RemoteStorage → POST /message {"method":"storage/save_entity"}
   → StorageDispatcher → redb (in the daemon)
```

**LLM tool call on the daemon**
```
MCP client → POST /message {"method":"tools/call"} → McpServer tool handler
   → project resolved via StorageDispatcher::get_or_create_project (same lock as storage/*)
   → redb
```

**LLM tool call through the SSH proxy**
```
Claude on another Mac → ssh → `parsnip serve --transport stdio` with PARSNIP_SERVER set
   → McpServer<RemoteStorage> → POST /message → daemon → redb
```
The proxy never opens the database, which is what stops it from taking the lock.

**Search**
```
remote CLI: RemoteStorage::search → search/query → daemon fetches entities → run_search_off_thread
local CLI:  fetch entities → run_search
MCP tool:   search_knowledge → fetch entities → run_search_off_thread
```
`parsnip_search::run_search_blocking` has the mode switch, so the three callers cannot give
different results. `run_search` calls it on the current thread (the CLI does one search and
then stops). `run_search_off_thread` calls it with `tokio::task::spawn_blocking`: the daemon
must not hold an async thread for the time of an index build. A semaphore lets 4 searches
in an index mode run at the same time; one more waits for its turn. The caller applies the
project scope.

The search first applies the limits of `limit_query_text` to the query text, in each mode:
whitespace at the two ends is removed, a text of only whitespace is no text, and the text
is cut to 2,000 characters and 64 words. The CLI applies the same function before a
request and prints a note when it cuts a query.

For `fulltext` and `hybrid`, the search applies the type and tag filters, and returns at
once when no entity passes them. Then it makes a tantivy index in memory from the filtered
entities (one writer thread, the minimum memory budget of 15 MB). The query text is plain
words: the tokenizer of each field splits it, and each word is one optional term query. The
query parser of tantivy is not used. It read `-m` as "not m", and a text with 1,500
parentheses used all of the stack of a daemon thread. An index query has 64 different
words for each field at most. The hits have the key (project id, entity name) and are in
rank order; hits with an equal score keep the input order.

- `fulltext`: the ranked hits.
- `hybrid`: the ranked hits, then each exact match that is not in the list. Thus `hybrid`
  has all that `exact` finds.
- A text with no word has no term; then the exact engine does the search.

The CLI default mode is `hybrid`; `SearchMode::default()` stays `exact` for MCP clients.
`--limit` sets the page size of the query (1,000 maximum), and each engine stops there. A
page number above 0 has an effect only in the exact engine.

The local and the remote CLI path render through the same function, so their output is identical.

**Version difference** (client newer than the daemon)
```
GET /health → capabilities → RemoteStorage::has_capability
no search/v2  → a search with no --mode uses exact, with one note on stderr
no storage/v2 → entity changes use get_entity + save_entity, as before 0.3.0
```

**Entity change** (`entity add`, `entity observe`, `entity update`, and the MCP tools)
```
CLI handler → EntityMutation → ctx.storage.mutate_entity
   local:  default trait method: get_entity → change → save_entity (one process has the database)
   remote: storage/mutate_entity → StorageDispatcher (entity_mutation_lock) → the same default method
MCP tool (add_observations, delete_observations, add_tags, remove_tags, create_entities)
   → StorageDispatcher::mutate_entity (the same lock)
MCP tool delete_entities → StorageDispatcher::delete_entity (the same lock)
```
One request carries the full change, so the read and the save are one step under a lock of
the daemon. As two requests from a client, two clients lost a change (20 parallel
`entity observe` kept 4 observations).

The lock covers each write of an entity in the daemon: `storage/mutate_entity`,
`storage/save_entity`, `storage/delete_entity`, `storage/save_entities_batch`,
`storage/save_graph` and `storage/delete_project`. Without that, a delete went between the
read and the save of a mutation, and the entity was there again after the delete. No method
that holds the lock calls a method that takes it. An MCP tool that changes an entity goes
through the dispatcher and does not do its own read and save.

What the lock cannot do: a client older than 0.3.0 reads with `storage/get_entity` and
saves with `storage/save_entity` in two requests. Each request is under the lock, but a
change between the two is lost. The SQLite backend in local mode can have two processes on
one file; their entity changes are not one step.

**Client token** (remote CLI command and MCP stdio proxy)
```
--auth-token → PARSNIP_AUTH_TOKEN → file in PARSNIP_AUTH_TOKEN_FILE → file in config key auth_token_file
   → RemoteStorage::connect_with_options(url, token, fallback, note) → HttpTransport
HTTP 401 → one retry with the fallback token → that token stays for the process
```
The two file sources are only for a loopback URL (`127.0.0.1`, `::1`, `localhost`). The file
has the secret of the local daemon: for a different host it is not read, no file token is
sent, and the message for a refusal says that `--auth-token` or `PARSNIP_AUTH_TOKEN` is
necessary. The fallback is the file token. It is set only when the first token came from
`PARSNIP_AUTH_TOKEN` and the file gives a different token. `HttpTransport` uses no proxy for
a loopback URL, so the token does not go to an `HTTP_PROXY`. The server role
(`serve --transport sse`) does not read a token file.

## Cross-cutting decisions

- **Errors over the wire.** `StorageError` wraps io, serde and six redb types and cannot be
  serialized, so it travels as `WireError {kind, detail}` in the JSON-RPC error `data`, and
  the client rebuilds the variant. `detail` is the variant payload, not its `Display`
  output, or the prefix is applied twice.
- **Project resolution is server-side and single-path.** `StorageBackend::get_or_create_project`
  is a provided trait method (plain get-then-create). `StorageDispatcher` calls it under a
  lock, and the MCP tool surface resolves projects through the dispatcher, so tool calls and
  storage RPC clients in one daemon share that lock. `RemoteStorage` overrides the method
  with the atomic `storage/get_or_create_project` call, so CLI clients and MCP proxies never
  do get-then-create over the wire. Doing it client-side loses data: entity keys embed the
  project UUID, so the loser of a race leaves rows under an id no name resolves to.
  `project create` and `import` resolve through the same method. The dispatcher's
  `storage/save_project` refuses to bind an existing name to a different id. SQLite, which
  several processes may open at once, overrides the method with `INSERT OR IGNORE` plus a
  read-back so it is atomic across processes too.
- **Validation.** The dispatcher enforces batch-size limits, which bound per-request memory
  on a shared daemon. It deliberately does not enforce entity name and observation lengths,
  because the local path does not either, and diverging would make remote mode reject data
  local mode accepts. Project names are different: `validate_project_name` (not empty, no
  whitespace at the start or the end, 64 characters maximum) runs where a project is made.
  That is `StorageDispatcher::get_or_create_project` and `storage/save_project` (for a
  project that is new) on the daemon, and `AppContext::project_for_create` in the CLI, so
  local and remote mode agree. Lookup and delete have no name check, so a project with an
  old invalid name stays usable.
- **Read commands do not create a project.** Only `entity add`, `project create` and
  `import` resolve a project through `get_or_create_project`. All other CLI commands use
  `StorageBackend::get_project` (`AppContext::find_project_id`). The MCP tool surface is
  not changed: its tools still resolve a project through the dispatcher.
- **Exit codes and output.** A handler that printed a "not found", "already exists" or
  "use --force" message returns `SilentExit(1)`. `main` changes it into the exit code and
  prints no `Error:` line. These messages are on stdout, because agents frequently hide
  stderr. A refusal is one write through the refusal helper, and the helper ignores a write
  error, so the exit code is the same with a reader and with a closed pipe. Notes that are
  not the result (`Project 'x' does not exist.`, `Tag 'T' not found on entity`) are on
  stderr, so the JSON on stdout stays JSON.
- **Closed pipes.** The CLI crate has no `println!` and no `eprintln!`: the two panic on a
  closed pipe, and the release profile has `panic = "abort"`. `outln!` returns the write
  error. A stdout write that fails with a broken pipe gets the marker `StdoutClosed`, and
  only an error with that marker ends the process with exit code 0 and no text. A broken
  pipe from a file (`export -o <fifo>`) or a socket is a failure. A "not found" result
  keeps exit code 1 when its message cannot be written. `errln!` ignores a failed write to
  stderr, and the log layer does not report its own write errors. `SIGPIPE` keeps the
  action of the Rust runtime (ignore): the default action can stop the daemon.
- **Two body limits.** `RequestBodyLimitLayer` and axum's `DefaultBodyLimit` are enforced
  independently; both are set to 32MB. Clients also chunk batches.
- **The SSE broadcast** is filtered to MCP methods. It is the only delivery path to `/sse`
  subscribers, so it cannot simply be removed, but storage RPC responses must not be pushed
  at every subscriber.
- **Binding.** `serve` binds 127.0.0.1 by default. Any other host needs `--allow-remote` and a
  token. Binding directly to a Tailscale address on macOS was observed to accept the
  connection and never answer; `tailscale serve` in front of the port is the tested way to
  expose it across machines.
- **Auth.** Optional bearer token (`--auth-token` / `PARSNIP_AUTH_TOKEN`), compared without
  an early exit, never shown in `--help`, and refused if empty. `/health` is
  unauthenticated. Without a token the daemon logs a warning and accepts only loopback
  `Host` headers (DNS-rebinding guard). The bind host is resolved first and must be
  loopback-only unless `--allow-remote` and a token are given. Transport is plain HTTP
  unless fronted by TLS (`remote-tls` on clients); clients never follow redirects.
  A client of a loopback daemon can also read its token from a file
  (`PARSNIP_AUTH_TOKEN_FILE`, config key `auth_token_file`). After HTTP 401 the client tries
  the file token one time, only for a token from `PARSNIP_AUTH_TOKEN`. The file is not read
  for a URL that is not loopback, `HttpTransport` makes the loopback check again for the
  fallback, and it uses no proxy for a loopback URL, so the local secret does not go to a
  different host. A 401 means that the daemon did not run the request, so the second try
  cannot apply a change two times.
- **Untrusted query input.** `search/query` deserializes a `SearchQuery` from the network,
  so engines use `Pagination::limit()`/`offset()` (clamped, saturating) rather than the raw
  fields; a zero page size used to panic tantivy and, with `panic = "abort"`, kill the daemon.
  A multi-project scope is applied before searching.
- **Output formats** are checked before a command runs, so an unsupported `--format` never
  follows a completed mutation.
- **SSE broadcast** carries only MCP responses; `storage/*` and `search/query` responses stay
  point-to-point.
- **Logs** go to stderr, so stdout carries only command output or the stdio JSON-RPC stream.

## Change log

| Date | Change |
|---|---|
| 28 Jul 2026 | Remote client mode: storage RPC (`storage/*`, `search/query`), `RemoteStorage`, runtime storage selection, daemon as sole database owner. |
| 27 Sep 2026 | MCP tool surface, MCP proxies, `project create` and `import` resolve projects through the same atomic path as the storage RPC; `save_project` cannot rebind a name. Constant-time token check, hidden in help, empty token refused, no-token warning and loopback `Host` guard; bind host resolved and vetted before storage opens; no client redirects. Pagination clamped for network input; multi-project search scope honoured; `search/query` not broadcast. Format checked before mutations. SQLite project creation atomic across processes. Logs to stderr (no ANSI codes when not a terminal); `--local` overrides an exported `PARSNIP_SERVER`. MSRV 1.85. |
| 20 Dec 2026 | Agent CLI defects (0.3.0): one search function (`run_search`) for the CLI, `search/query` and `search_knowledge`, with one type and tag filter; CLI default mode `hybrid`. Read commands do not create a project. Project name check where a project is made (CLI and dispatcher). Client token file sources and one retry after HTTP 401 on loopback. Exit code 1 for "not found" through `SilentExit`; a closed stdout pipe gives exit code 0. |
| 20 Dec 2026 | Review corrections (0.3.0): the query text is plain words (no query parser); `hybrid` is the index hits and then the exact matches; the daemon runs a search on a blocking thread. New RPC method `storage/mutate_entity` under a dispatcher lock, and `StorageBackend::mutate_entity`. Capabilities `search/v2` and `storage/v2`, with the client rules for an older daemon. The token file is only for a loopback URL, and a loopback daemon is reached with no proxy. The marker `StdoutClosed` for a closed pipe; no `println!` and no `eprintln!` in the CLI crate. `storage/save_project` checks the name of a new project. |
| 20 Dec 2026 | Second review corrections (0.3.0): a semaphore of 4 for index searches in the daemon; the entity lock covers each entity write of the dispatcher, and the MCP tools change an entity through the dispatcher; the query limits (`limit_query_text`) apply in each mode and in each caller; a refusal is one write, so its exit code does not depend on the pipe. |
