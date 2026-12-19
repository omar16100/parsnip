//! Parsnip MCP - Model Context Protocol server
//!
//! Provides MCP server implementation for AI assistant integration.

pub mod handlers;
pub mod server;
pub mod tools;
pub mod transport;

#[cfg(feature = "sse")]
pub mod sse;

/// JSON-RPC method prefix for the storage RPC surface used by remote CLI clients.
/// Distinct from the MCP `tools/*` surface, which is for LLM clients.
pub const STORAGE_METHOD_PREFIX: &str = "storage/";

/// JSON-RPC method for server-side search, used by remote CLI clients.
pub const SEARCH_METHOD: &str = "search/query";

/// Capabilities advertised on `/health` so clients can detect version skew before
/// issuing calls the daemon does not implement.
///
/// - `storage/v1`, `search/v1`: the storage RPC and `search/query` of 0.2.0.
/// - `search/v2` (0.3.0): `hybrid` has all exact matches, the query text is plain words,
///   and the type and tag filters apply in each mode. A client with no `--mode` uses
///   `hybrid` only against a daemon that has this capability.
/// - `storage/v2` (0.3.0): the method `storage/mutate_entity`, which changes one entity
///   under a lock of the daemon. A client uses it only against a daemon that has this
///   capability.
pub const CAPABILITIES: &[&str] = &["storage/v1", "search/v1", "search/v2", "storage/v2"];

pub use server::McpServer;

#[cfg(feature = "sse")]
pub use sse::run_sse_server;
