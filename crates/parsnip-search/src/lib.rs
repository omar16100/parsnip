//! Parsnip Search - Search engines for knowledge graph
//!
//! Provides exact search, fuzzy search (nucleo), full-text search (tantivy), vector search.

pub mod error;
pub mod exact;
pub mod filter;
pub mod query_text;
pub mod run;
pub mod traits;

#[cfg(feature = "fuzzy")]
pub mod fuzzy;

#[cfg(feature = "fulltext")]
pub mod fulltext;

#[cfg(feature = "fulltext")]
pub mod hybrid;

#[cfg(feature = "vector")]
pub mod vector;

pub use error::{SearchError, SearchResult};
pub use exact::{ExactMatcher, ExactSearchEngine};
pub use filter::matches_type_and_tags;
pub use query_text::{limit_query_text, LimitedQuery, MAX_QUERY_CHARS, MAX_QUERY_TERMS};
pub use run::{
    peak_parallel_index_searches, run_search, run_search_blocking, run_search_off_thread,
    MAX_PARALLEL_INDEX_SEARCHES,
};
pub use traits::{SearchEngine, SearchHit};

#[cfg(feature = "fuzzy")]
pub use fuzzy::FuzzySearchEngine;

#[cfg(feature = "fulltext")]
pub use fulltext::FullTextSearchEngine;

#[cfg(feature = "fulltext")]
pub use hybrid::HybridSearchEngine;

#[cfg(feature = "vector")]
pub use vector::VectorSearchEngine;
