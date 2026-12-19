# parsnip

**A local-first memory graph for AI assistants and knowledge workers.**

[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](#license)
[![Rust](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org/)

[Website](https://omar16100.github.io/parsnip/) · [Documentation](#cli-reference) · [Issues](https://github.com/omar16100/parsnip/issues)

---

## What is parsnip?

Parsnip is a single-binary graph database designed to store durable facts as **entities** and **relations**, enabling fast, reliable retrieval through integrated search and graph traversal.

**The problem:** Memory is scattered across chat logs, notes, and one-off files. AI assistants forget everything between sessions.

**The solution:** A unified, local-first knowledge graph that captures facts once and retrieves them quickly, even with typos, across projects, and offline.

```
┌─────────────────────────────────────────────────────────────┐
│                        PROJECT                              │
│  ┌─────────────┐                      ┌─────────────┐       │
│  │   Entity    │      works_at        │   Entity    │       │
│  │ John_Smith  │ ──────────────────▶  │  Acme_Corp  │       │
│  │ type:person │                      │type:company │       │
│  └─────────────┘                      └─────────────┘       │
│        │                                                    │
│        │ observations:                                      │
│        │  - "Works on distributed systems"                  │
│        │  - "Based in earth".                               │
│        │ tags: [engineer, senior]                           │
└─────────────────────────────────────────────────────────────┘
```

## Features

- **Local-first**: works offline, and by default your data stays on your machine. [Remote mode](#remote-mode) is opt-in.
- **Graph-native**: store knowledge as entities, relations, and observations.
- **Search modes**: exact, fuzzy (typo-tolerant), full-text (BM25) and hybrid. From 0.3.0 `hybrid` is the default: the full-text hits in rank order, then each exact match that is not in that list. In 0.2.0 the default was `exact` and `hybrid` ran full-text.
- **Cross-project search**: query across all projects without mixing namespaces.
- **MCP integration**: 13 tools for AI assistants via the Model Context Protocol.
- **Graph traversal**: BFS traversal, Dijkstra shortest path, filters by entity and relation type.
- **Multiple backends**: ReDB (default) or SQLite; an in-memory backend is used in tests.
- **Remote mode**: one `parsnip serve` daemon owns the database and other CLI and MCP processes reach it over HTTP (0.2.0 and later).
- **Small and fast by design**: see the [performance targets](#performance-targets). They are design goals from `docs/spec.md`, not measured benchmarks.

## Installation

The binary is called `parsnip`; the crate is `parsnip-cli`. Note that `cargo install parsnip` installs an unrelated crate with the same name.

### From crates.io

```bash
cargo install parsnip-cli
```

Installs the latest release (0.2.0, which includes remote mode). Add `--locked` to build with the dependency versions in the release's `Cargo.lock`. Changes per version are in [CHANGELOG.md](https://github.com/omar16100/parsnip/blob/main/CHANGELOG.md).

### Homebrew (macOS, Linux x86_64)

```bash
brew install omar16100/tap/parsnip
```

Installs the release binary from the [omar16100/homebrew-tap](https://github.com/omar16100/homebrew-tap) formula.

### Prebuilt binary

```bash
curl -fsSL https://raw.githubusercontent.com/omar16100/parsnip/main/install.sh | sh
```

Downloads the latest [GitHub release](https://github.com/omar16100/parsnip/releases) for Linux x86_64 or macOS (x86_64, arm64) into `~/.local/bin` and, when `sha256sum` or `shasum` is available and the release has a `checksums.sha256`, checks it against that file (otherwise it warns and skips the check).

### From source

```bash
cargo install --git https://github.com/omar16100/parsnip parsnip-cli
```

Or from a clone:

```bash
git clone https://github.com/omar16100/parsnip.git
cd parsnip
cargo build --release -p parsnip-cli   # binary at target/release/parsnip
```

### Feature Flags

Default features: `redb`, `fulltext`, `sse`, `remote`. (0.1.0 defaulted to `redb`, `fulltext`.)

| Feature | What it adds |
|---------|--------------|
| `redb` | ReDB storage (default backend) |
| `sqlite` | SQLite storage. Only used when `redb` is off, so disable default features |
| `fulltext` | Tantivy full-text search (also used by `--mode hybrid`) |
| `sse` | HTTP/SSE transport for `parsnip serve` |
| `remote` | HTTP client for [remote mode](#remote-mode) |
| `remote-tls` | `https://` daemon URLs (rustls) |

```bash
# SQLite instead of ReDB
cargo install parsnip-cli --no-default-features --features sqlite,fulltext,sse,remote
```

## Quick Start

```bash
# Create a project
parsnip project create work --description "Work knowledge"

# Add entities
parsnip -p work entity add John_Smith -t person -o "Senior engineer at Acme" --tag engineer
parsnip -p work entity add Acme_Corp -t company -o "Tech company in Singapore"

# Create a relation
parsnip -p work relation add John_Smith Acme_Corp -t works_at

# Search
parsnip -p work search John
parsnip -p work search "engineer" --mode fuzzy
parsnip -p work search "distributed systems" --mode fulltext

# Traverse the graph
parsnip -p work relation traverse John_Smith --depth 2

# Export for backup
parsnip -p work export -o backup.json
```

## CLI Reference

### Global Options

| Option | Description |
|--------|-------------|
| `-p, --project <NAME>` | Project namespace (default: "default") |
| `-d, --data-dir <PATH>` | Custom data directory |
| `-f, --format <FMT>` | Output format: table, json, csv (graphml is export only) |
| `-v, --verbose` | Increase verbosity (-v, -vv, -vvv) |
| `-q, --quiet` | Only log errors (command output is unchanged) |
| `--server <URL>` | Use a parsnip daemon instead of the local database (env `PARSNIP_SERVER`) |
| `--local` | Use the local database for this command, overriding any server setting |
| `--auth-token <TOKEN>` | Bearer token for the daemon (env `PARSNIP_AUTH_TOKEN`). From 0.3.0 a client of a daemon on the same machine with no token here reads it from a [token file](#remote-mode) |

### Entity Commands

```bash
# Create entity with observations and tags
parsnip entity add <NAME> -t <TYPE> -o "observation" --tag tag1 --tag tag2

# Replace an entity that has the same name (0.3.0 and later)
parsnip entity add <NAME> -t <TYPE> -o "observation" --replace

# List entities with filters
parsnip entity list [--type <TYPE>] [--tag <TAG>] [--limit <N>]

# Get entity details
parsnip entity get <NAME>

# Add observation to existing entity
parsnip entity observe <NAME> "new fact"

# Add observations and tags, remove tags, set the type
parsnip entity update <NAME> [--add-obs "fact"] [--add-tag <TAG>] [--remove-tag <TAG>] [--set-type <TYPE>]

# Delete entity
parsnip entity delete <NAME> [--force]
```

From 0.3.0, `entity add` does not replace an entity. When the name is in the project, the command prints `Entity 'x' already exists in project 'p'. ...`, changes nothing and gives exit code 1. Use `entity observe` to add an observation, or `--replace` to replace the entity. In 0.2.0, `entity add` replaced the entity with no message.

From 0.3.0, the text of `-o`, of `--add-obs` and of `entity observe` can start with a hyphen, for example `-o "--seat 12A is taken"`.

### Relation Commands

```bash
# Create relation
parsnip relation add <FROM> <TO> -t <TYPE> [-w <WEIGHT>]

# List relations
parsnip relation list [--from <NAME>] [--to <NAME>] [--type <TYPE>]

# Delete relation
parsnip relation delete <FROM> <TO> -t <TYPE>

# Traverse graph (BFS, default depth 2)
parsnip relation traverse <START> [--depth <DEPTH>] [--direction outgoing|incoming|both]
parsnip relation traverse <START> --entity-types person --relation-types works_at

# Find shortest path (--weighted uses Dijkstra)
parsnip relation find-path <FROM> <TO> [--weighted] [--relation-types <TYPES>] [--max-depth <N>]
```

### Search Commands

```bash
# Basic search
parsnip search <QUERY>

# Search modes
parsnip search <QUERY> --mode exact      # Substring match
parsnip search <QUERY> --mode fuzzy      # Typo-tolerant
parsnip search <QUERY> --mode fulltext   # BM25 ranking
parsnip search <QUERY> --mode hybrid     # Full-text hits, then exact matches (default from 0.3.0)

# Filter by tags and by type (0.3.0 and later: --type with no query also works)
parsnip search --tag engineer --tag senior
parsnip search <QUERY> --type person --tag engineer
parsnip search --type person

# Cross-project search (0.3.0 and later: each result shows its project)
parsnip search <QUERY> --all-projects

# Limit results (default 100; 0.3.0 and later: maximum 1000)
parsnip search <QUERY> --limit 20
```

### Project Commands

```bash
# List all projects
parsnip project list

# Create project
parsnip project create <NAME> [--description "description"]

# Has no effect: no command reads a default project. Pass -p <NAME> on each command.
# (0.3.0 and later: prints that and gives exit code 1. 0.2.0 wrote the config file.)
parsnip project use <NAME>

# Get project stats
parsnip project stats

# Delete project
parsnip project delete <NAME> [--force]
```

From 0.3.0, only `entity add`, `project create` and `import` create a project. A new project name cannot be empty and cannot have whitespace at its start or end.

### Exit Codes (0.3.0 and later)

The CLI is frequently called by scripts and coding agents, which read the exit code and stdout.

| Result | Exit code | Output |
|--------|-----------|--------|
| Success | 0 | The result on stdout |
| Entity, relation or project not found | 1 | The message on stdout, for example `Entity 'x' not found in project 'default'`. No `Error:` line |
| `entity add` on a name that is in the project | 1 | `Entity 'x' already exists in project 'p'. ...` on stdout |
| `entity delete` or `project delete` with no `--force` | 1 | `Use --force to confirm deletion ...` on stdout. Nothing is deleted |
| `project create` of a project that exists | 1 | `Project 'x' already exists` on stdout. Nothing is changed |
| `search` with no query, no `--tag` and no `--type`; `project use` | 1 | The message on stdout |
| Other failure (daemon not reachable, token refused, invalid project name) | 1 | `Error: ...` on stderr |
| Usage error (unknown option, unknown `--mode`, format not supported) | 2 | The message on stderr |
| A command that succeeds, and the reader of stdout closed the pipe (`parsnip export \| head -1`) | 0 | No error text |

- When an entity is not found and other projects have an entity with that name, a second stdout line names them: `Found in project: X (use -p X)` or `Found in projects: A, B (use -p NAME)`.
- `search`, `entity list` and `relation list` on a project that does not exist print their empty result, print `Project 'x' does not exist.` on stderr and give exit code 0. They do not create the project. The other commands give the "not found" result with exit code 1.
- `entity delete <NAME> --force` and `relation delete` give the "not found" result when there is nothing to delete.
- A closed pipe does not change a failure into a success: `parsnip entity get nosuch | true` gives exit code 1. A closed stderr does not stop a command.
- Notes that are not the result go to stderr, for example `Tag 'T' not found on entity` and `Project 'x' does not exist.`, so `--format json` output on stdout stays JSON.

In 0.2.0 the "not found" results gave exit code 0, and a read command with a new `-p` name created that project.

### Import/Export Commands

```bash
# Export single project
parsnip export -o backup.json

# Export all projects
parsnip export --all-projects -o full-backup.json

# Import (projects keep the names recorded in the file)
parsnip import data.json

# Import everything into one project
parsnip import data.json --target-project newproject

# Merge with existing data
parsnip import data.json --merge
```

### Server Commands

```bash
# Start MCP server (stdio)
parsnip serve

# Start MCP server over HTTP/SSE on 127.0.0.1:3000 (needs the `sse` feature,
# on by default)
parsnip serve -t sse --port 3000

# Listening on a non-localhost address needs --allow-remote and a token
parsnip --auth-token "$TOKEN" serve -t sse --host 0.0.0.0 --allow-remote
```

## Remote Mode

The default ReDB backend lets exactly one process open the database, so a long-running `parsnip serve` locks every other `parsnip` command out. Remote mode fixes that: one daemon owns the database, and CLI commands and MCP servers reach it over HTTP. It is available from 0.2.0 and needs the `sse` and `remote` features, both on by default.

**1. Start the daemon** (the only process that opens the database):

```bash
mkdir -p ~/.parsnip && (umask 077 && openssl rand -hex 32 > ~/.parsnip/daemon-token)
export PARSNIP_AUTH_TOKEN="$(cat ~/.parsnip/daemon-token)"
parsnip --local serve --transport sse --host 127.0.0.1 --port 8787
```

`--local` keeps the daemon on the local database even if `PARSNIP_SERVER` is set in its environment. Otherwise it would try to proxy to itself.

**2. Point clients at it**, in order of precedence:

```bash
parsnip --server http://127.0.0.1:8787 entity list   # per command
export PARSNIP_SERVER=http://127.0.0.1:8787          # per shell
parsnip config set server_url http://127.0.0.1:8787  # persistent, lowest precedence
```

Clients send `PARSNIP_AUTH_TOKEN` (or `--auth-token`) as a bearer token. `parsnip --local <command>` bypasses the daemon for one command, which only works while the daemon is stopped.

From 0.3.0 a client of a daemon on the same machine can read the token from a file, so that a process with no `PARSNIP_AUTH_TOKEN` in its environment can use the daemon. The token sources are, in this order: `--auth-token`, `PARSNIP_AUTH_TOKEN`, the file in `PARSNIP_AUTH_TOKEN_FILE`, the file in the config key `auth_token_file`:

```bash
export PARSNIP_AUTH_TOKEN_FILE=~/.parsnip/daemon-token          # per shell
parsnip config set auth_token_file ~/.parsnip/daemon-token      # persistent
```

- The token file is used only when the host of the server URL is `127.0.0.1`, `::1` or `localhost`. For a different host the file is not read and its token is not sent: give `--auth-token` or `PARSNIP_AUTH_TOKEN` for that server.
- A token file that is empty or that cannot be read is an error when it is the selected source.
- When a loopback daemon refuses the token of `PARSNIP_AUTH_TOKEN` (HTTP 401) and a token file gives a different token, the client tries one time more with the file token. There is no second try for a token from `--auth-token`.
- A client does not use a proxy (`HTTP_PROXY` and related variables) for a daemon on a loopback address.
- The daemon (`serve --transport sse`) takes its token only from `--auth-token` or `PARSNIP_AUTH_TOKEN`, not from the file.

**3. MCP clients** can run the stdio server as a proxy that never opens the database:

```json
{
  "mcpServers": {
    "parsnip": {
      "command": "parsnip",
      "args": ["serve"],
      "env": {
        "PARSNIP_SERVER": "http://127.0.0.1:8787",
        "PARSNIP_AUTH_TOKEN": "<token>"
      }
    }
  }
}
```

Security notes:

- `serve` binds `127.0.0.1` by default. Without a token, any local process that can reach the port can read and write the whole graph, so set one even on localhost. A tokenless daemon also rejects requests whose `Host` header is not a loopback name, which blocks DNS-rebinding attacks from web pages.
- A `--host` that does not resolve only to loopback addresses requires both `--allow-remote` and a token, and an empty token is refused. Traffic is plain HTTP: only expose the port over an encrypted network (for example a VPN) or behind an HTTPS proxy, using the `remote-tls` feature for `https://` URLs. Clients do not follow redirects.
- `GET /health` is unauthenticated and reports the version and capabilities. Everything else needs the token when one is set.

Every CLI command works remotely, and `config` and `completions` never touch the database. Known limits:

- `relation traverse`, `relation find-path` and `search --include-relations` fetch whole projects to the client.
- A large `import` is sent in several requests, so an interrupted import can leave partial data.
- From 0.3.0, `entity add`, `entity observe` and `entity update`, and the MCP tools that change an entity, are one step on a daemon of 0.3.0, so two writers do not lose a change. A client older than 0.3.0, and a client of 0.3.0 with a daemon older than 0.3.0, read the entity and save it in two requests: if two such writers change the same entity at the same moment, the last write wins. A client of 0.3.0 prints a note on stderr when the daemon is older.
- Deleting a project while another client is writing to it can leave that client's new entities under the deleted project.

New projects are created atomically on the daemon, so concurrent clients never split one project name across two ids. See [docs/c4model.md](https://github.com/omar16100/parsnip/blob/main/docs/c4model.md) for the design and [deploy/com.omar.parsnip.plist](https://github.com/omar16100/parsnip/blob/main/deploy/com.omar.parsnip.plist) for an example macOS launchd job.

## MCP Integration

Parsnip includes a Model Context Protocol (MCP) server that gives AI assistants persistent memory.

### Claude Desktop Setup

Add to your `claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "parsnip": {
      "command": "parsnip",
      "args": ["serve"]
    }
  }
}
```

### Available MCP Tools

| Tool | Description |
|------|-------------|
| `search_knowledge` | Search entities (exact, fuzzy, full-text or hybrid; the default is exact) |
| `create_entities` | Batch create entities with observations and tags. Replaces an entity that has the same name |
| `add_observations` | Add facts to existing entities |
| `create_relations` | Create typed relations between entities |
| `delete_entities` | Remove entities (cascades relations) |
| `delete_observations` | Remove specific observations |
| `delete_relations` | Remove relations |
| `read_graph` | Get complete project graph |
| `open_nodes` | Retrieve specific entities by name |
| `add_tags` | Add tags to entities |
| `remove_tags` | Remove tags from entities |
| `traverse_graph` | BFS/Dijkstra traversal with filters |
| `list_projects` | List projects with entity and relation counts |

## Search Modes

| Mode | Description | Use Case |
|------|-------------|----------|
| **Exact** | Substring matching | Precise queries, known names |
| **Fuzzy** | Nucleo-based, typo-tolerant | Misspellings, partial recall |
| **Full-text** | Tantivy BM25 ranking | Natural language queries |
| **Hybrid** | The full-text hits in rank order, then each exact match that is not in that list | General use. The CLI default from 0.3.0 |

`search --fuzzy` is shorthand for `--mode fuzzy`. `--threshold` is accepted but not yet applied by the fuzzy engine.

From 0.3.0:

- `--mode` accepts only these four values. A different value is a usage error. In 0.2.0 it gave exact results.
- `--type` and `--tag` filter in all modes and ignore case. In 0.2.0 they had no effect in `hybrid` and `fulltext`.
- `fulltext` results are in rank order, best match first. `hybrid` has those hits first, then the exact matches, so it has all that `exact` finds (a part of a word, for example).
- In `fulltext` and `hybrid` the query text is plain words, not a query language. `"a phrase"`, `field:word`, `AND`, `-word` and parentheses have no special function, and a query with `:`, `(`, `"` or `[` does not give an error. In 0.2.0 `fulltext` used the query syntax of tantivy.
- Each mode reads 2,000 characters and 64 words of a query at most. The CLI prints a note on stderr when it cuts a query. Whitespace at the two ends of a query is removed, and a query of only whitespace is no query.
- The query can start with a hyphen, for example `parsnip search "-MP3"`.
- JSON and CSV output of `search` have the project of each result (`project`).
- The MCP tool `search_knowledge` keeps `exact` as its default mode.
- Against a daemon older than 0.3.0, a search with no `--mode` uses `exact`, with a note on stderr.

## Storage Backends

### ReDB (Default)

Embedded key-value store with ACID transactions. Zero external dependencies.

```bash
# Data stored at:
# macOS: ~/Library/Application Support/parsnip/parsnip.redb
# Linux: ~/.local/share/parsnip/parsnip.redb
```

### SQLite

Relational backend compatible with SQL tools. Stored as `parsnip.sqlite` in the data directory.

```bash
cargo install parsnip-cli --no-default-features --features sqlite,fulltext,sse,remote
```

### Memory

In-memory storage for testing. No persistence.

```bash
# Used automatically in tests
```

## Configuration

### Environment Variables

| Variable | Description | Default |
|----------|-------------|---------|
| `PARSNIP_SERVER` | Daemon URL for [remote mode](#remote-mode) (same as `--server`) | unset (local database) |
| `PARSNIP_AUTH_TOKEN` | Bearer token for the daemon (same as `--auth-token`) | unset |
| `PARSNIP_AUTH_TOKEN_FILE` | Path of a file with the token for a daemon on the same machine. Clients read it when there is no `--auth-token` and no `PARSNIP_AUTH_TOKEN`, and only for a loopback server URL (0.3.0 and later) | unset |
| `RUST_LOG` | Log filter, overrides `-v`/`-q` (e.g. `debug`, `parsnip=trace`) | `warn` |
| `XDG_CONFIG_HOME` | If set, the config file is `$XDG_CONFIG_HOME/parsnip/config.toml` | unset |

Logs go to stderr.

### Config File

`~/.parsnip/config.toml` (see `parsnip config path`). Manage it with `parsnip config list|get|set|init`. Keys: `default_project`, `data_dir`, `log_level`, `output_format`, `server_url`, `auth_token_file` (0.3.0 and later). Only `server_url` and `auth_token_file` are currently applied to commands; the others are stored but not yet read.

### Data Directory Locations

| Platform | Path |
|----------|------|
| macOS | `~/Library/Application Support/parsnip/` |
| Linux | `~/.local/share/parsnip/` |
| Windows | `%APPDATA%\parsnip\` |

## Performance Targets

Design targets from [docs/spec.md](https://github.com/omar16100/parsnip/blob/main/docs/spec.md). They have not been benchmarked in this repository.

| Operation | Target |
|-----------|--------|
| Cold start | <10ms |
| Entity create | <1ms |
| Batch create (100) | <10ms |
| Exact search (10k entities) | <5ms |
| Fuzzy search (10k entities) | <20ms |
| Full-text search (10k entities) | <10ms |
| Cross-project search (100k) | <100ms |
| Graph traversal (depth 3) | <50ms |
| Binary size (stripped) | <15MB |
| Idle memory | <20MB |

## Architecture

```
parsnip/
├── crates/
│   ├── parsnip-core/       # Core types: Entity, Relation, Observation, Project
│   ├── parsnip-storage/    # Storage backends: ReDB, SQLite, Memory, Remote (storage RPC)
│   ├── parsnip-search/     # Search engines: Exact, Fuzzy, FullText
│   ├── parsnip-cli/        # CLI binary with all commands
│   └── parsnip-mcp/        # MCP server (13 tools) and the HTTP/SSE daemon
├── deploy/                 # Example launchd job for the daemon
└── docs/
    ├── index.md            # Documentation index
    ├── c4model.md          # Architecture (source of truth)
    ├── spec.md             # Original specification
    └── index.html          # Website
```

Integration tests live in `crates/<crate>/tests/`.

### Crate Dependencies

```
parsnip-cli
    ├── parsnip-core
    ├── parsnip-storage
    │   └── parsnip-core
    ├── parsnip-search
    │   └── parsnip-core
    └── parsnip-mcp
        ├── parsnip-core
        ├── parsnip-storage
        └── parsnip-search
```

## Contributing

Contributions are welcome! Please:

1. Fork the repository
2. Create a feature branch (`git checkout -b feature/amazing-feature`)
3. Make your changes
4. Run tests (`cargo test --workspace`)
5. Submit a pull request

### Development Setup

```bash
git clone https://github.com/omar16100/parsnip.git
cd parsnip
cargo build
cargo test
```

### Code Style

- Format with `cargo fmt`
- Lint with `cargo clippy --workspace --all-targets -- -D warnings`
- Test coverage target (from the spec): >80%

## License

Dual-licensed under [MIT](https://github.com/omar16100/parsnip/blob/main/LICENSE-MIT) or [Apache-2.0](https://github.com/omar16100/parsnip/blob/main/LICENSE-APACHE) at your option.

---

**Built with Rust** · [Website](https://omar16100.github.io/parsnip/) · [GitHub](https://github.com/omar16100/parsnip)
