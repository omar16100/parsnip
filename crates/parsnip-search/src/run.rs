//! One search function for the CLI, the daemon and the MCP server.
//!
//! The three callers had a copy of the mode switch each, and the copies were different.
//! Now each caller gets its entities and calls one function, so the results are the same.
//!
//! - [`run_search_blocking`] has the mode switch. It has no async part.
//! - [`run_search`] calls it on the current thread. The CLI uses it: its process does one
//!   search and has nothing else to do in that time.
//! - [`run_search_off_thread`] calls it on the blocking thread pool of tokio. The daemon
//!   uses it: an index build on an async thread stops the other requests for that time.

use std::sync::atomic::{AtomicUsize, Ordering};

use parsnip_core::{Entity, SearchMode, SearchQuery};

use crate::error::SearchResult;
use crate::exact::ExactSearchEngine;
use crate::query_text::limit_query_text;

/// Run a search on `entities` with the engine that `query.mode` selects.
///
/// The caller applies the project scope: `entities` has only the projects to search.
///
/// - `exact`: the text is a part of the name, the type, an observation or a tag.
/// - `fuzzy`: the nucleo matcher. Without the `fuzzy` feature, `exact` does the search.
/// - `fulltext`: the hits of the tantivy index, in rank order. The query text is plain
///   words; it is not a query language. `exact` does the search when the text has no
///   word.
/// - `hybrid`: the hits of the index first, in rank order, then each `exact` match that is
///   not in that list. Thus `hybrid` has all that `exact` finds (a part of a word, for
///   example), and the best matches are first.
/// - `vector`: no caller supplies embeddings, so `exact` does the search.
///
/// Without the `fulltext` feature, `exact` does the search for `fulltext` and `hybrid`.
pub async fn run_search(query: &SearchQuery, entities: &[Entity]) -> SearchResult<Vec<Entity>> {
    run_search_blocking(query, entities)
}

/// Run [`run_search_blocking`] on the blocking thread pool of tokio.
///
/// A server must use this function. The search has no await point: on an async thread it
/// holds that thread until the index is made and the query is done.
///
/// At most [`MAX_PARALLEL_INDEX_SEARCHES`] searches in an index mode (`fulltext`,
/// `hybrid`) run at the same time in one process. One more such search waits for its
/// turn; it does not fail. Without the limit, 30 parallel requests of a daemon started 30
/// index builds, each with a writer thread and a memory budget.
pub async fn run_search_off_thread(
    query: SearchQuery,
    entities: Vec<Entity>,
) -> SearchResult<Vec<Entity>> {
    let makes_index = matches!(query.mode, SearchMode::FullText | SearchMode::Hybrid);
    let _permit = if makes_index {
        let permit = INDEX_SEARCH_PERMITS.acquire().await.map_err(|e| {
            crate::error::SearchError::Internal(format!("search limit failed: {e}"))
        })?;
        Some(permit)
    } else {
        None
    };

    tokio::task::spawn_blocking(move || {
        let _count = makes_index.then(ParallelCount::start);
        run_search_blocking(&query, &entities)
    })
    .await
    .map_err(|e| crate::error::SearchError::Internal(format!("search task failed: {e}")))?
}

/// The largest number of off-thread searches in an index mode that run at the same time.
/// Each one makes an index: one writer thread and a memory budget of 15 MB.
pub const MAX_PARALLEL_INDEX_SEARCHES: usize = 4;

/// One permit for each off-thread index search that runs.
static INDEX_SEARCH_PERMITS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(MAX_PARALLEL_INDEX_SEARCHES);

/// The number of off-thread index searches that run now, and the largest number so far.
static RUNNING_OFF_THREAD: AtomicUsize = AtomicUsize::new(0);
static PEAK_OFF_THREAD: AtomicUsize = AtomicUsize::new(0);

/// Counts one off-thread index search from its start to its end.
struct ParallelCount;

impl ParallelCount {
    fn start() -> Self {
        let running = RUNNING_OFF_THREAD.fetch_add(1, Ordering::SeqCst) + 1;
        PEAK_OFF_THREAD.fetch_max(running, Ordering::SeqCst);
        Self
    }
}

impl Drop for ParallelCount {
    fn drop(&mut self) {
        RUNNING_OFF_THREAD.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The largest number of off-thread index searches that ran at the same time in this
/// process. It is never more than [`MAX_PARALLEL_INDEX_SEARCHES`].
pub fn peak_parallel_index_searches() -> usize {
    PEAK_OFF_THREAD.load(Ordering::SeqCst)
}

/// The search of [`run_search`], with no async part. See there for the modes.
///
/// The query text gets the limits of [`limit_query_text`] first, for each mode: whitespace
/// at its two ends is removed, a text of only whitespace is no text, and a long text is
/// cut. Thus the CLI, the `search/query` RPC and the MCP tool have the same limits.
pub fn run_search_blocking(query: &SearchQuery, entities: &[Entity]) -> SearchResult<Vec<Entity>> {
    let limited;
    let query = match query.text.as_deref() {
        Some(text) => {
            let text_limit = limit_query_text(text);
            if text_limit.was_cut() {
                tracing::debug!(
                    cut_chars = text_limit.cut_chars,
                    cut_words = text_limit.cut_words,
                    "the query text is longer than the limits; the rest is cut"
                );
            }
            if text_limit.text.as_deref() == Some(text) {
                query
            } else {
                limited = SearchQuery {
                    text: text_limit.text,
                    ..query.clone()
                };
                &limited
            }
        }
        None => query,
    };

    tracing::debug!(
        mode = ?query.mode,
        entities = entities.len(),
        has_text = query.text.as_deref().is_some_and(|t| !t.trim().is_empty()),
        type_filters = query.entity_types.len(),
        tag_filters = query.tags.len(),
        "search"
    );

    let results = match query.mode {
        SearchMode::Fuzzy => run_fuzzy(query, entities),
        SearchMode::FullText | SearchMode::Hybrid => run_full_text(query, entities)?,
        SearchMode::Exact | SearchMode::Vector => {
            ExactSearchEngine::new().search_blocking(query, entities)
        }
    };

    tracing::debug!(mode = ?query.mode, results = results.len(), "search done");
    Ok(results)
}

#[cfg(feature = "fuzzy")]
fn run_fuzzy(query: &SearchQuery, entities: &[Entity]) -> Vec<Entity> {
    crate::fuzzy::FuzzySearchEngine::new().search_blocking(query, entities)
}

#[cfg(not(feature = "fuzzy"))]
fn run_fuzzy(query: &SearchQuery, entities: &[Entity]) -> Vec<Entity> {
    tracing::warn!("Fuzzy search is not in this build. The exact engine does the search.");
    ExactSearchEngine::new().search_blocking(query, entities)
}

#[cfg(feature = "fulltext")]
fn run_full_text(query: &SearchQuery, entities: &[Entity]) -> SearchResult<Vec<Entity>> {
    use std::borrow::Cow;
    use std::collections::HashSet;

    use parsnip_core::ProjectId;

    use crate::exact::ExactMatcher;
    use crate::filter::matches_type_and_tags;
    use crate::fulltext::FullTextSearchEngine;

    // The filters come first. Then the index has only the entities that can be a result,
    // and the limit of the index query counts only those entities.
    let filtered: Cow<[Entity]> = if query.entity_types.is_empty() && query.tags.is_empty() {
        Cow::Borrowed(entities)
    } else {
        Cow::Owned(
            entities
                .iter()
                .filter(|e| matches_type_and_tags(e, query))
                .cloned()
                .collect(),
        )
    };
    let exact = ExactSearchEngine::new();

    // No entity passes the filters: there is no result, and no index is made. An index
    // costs a writer thread and its memory budget.
    if filtered.is_empty() {
        return Ok(Vec::new());
    }

    // No text (a search by tag only): the result is the filtered entities.
    let text = match query.text.as_deref().map(str::trim) {
        Some(text) if !text.is_empty() => text,
        _ => {
            let mut no_text = query.clone();
            no_text.text = None;
            return Ok(exact.search_blocking(&no_text, &filtered));
        }
    };

    // The index is made for each query, in memory. An index on disk takes a writer lock
    // in each process, and in remote mode the client must not have an index at all.
    let outcome = FullTextSearchEngine::in_memory().and_then(|engine| {
        engine.index_all(&filtered)?;
        engine.query_ranked(text, &filtered, query.pagination.limit())
    });
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!("Full-text search failed ({error}). The exact engine does the search.");
            return Ok(exact.search_blocking(query, &filtered));
        }
    };

    // Text with no word (for example `(((`) has no term for the index.
    if outcome.terms == 0 {
        tracing::debug!("The query text has no word. The exact engine does the search.");
        return Ok(exact.search_blocking(query, &filtered));
    }
    if query.mode != SearchMode::Hybrid {
        return Ok(outcome.hits);
    }

    // hybrid: the ranked hits, then the exact matches that are not in the list. The key
    // is the project together with the name, because one name can be in two projects.
    let limit = query.pagination.limit();
    let mut results = outcome.hits;
    let ranked = results.len();
    let mut seen: HashSet<(ProjectId, String)> = results
        .iter()
        .map(|e| (e.project_id.clone(), e.name.clone()))
        .collect();
    let exact_matcher = ExactMatcher::new(query);
    for entity in filtered.iter() {
        if results.len() >= limit {
            break;
        }
        if exact_matcher.matches(entity)
            && seen.insert((entity.project_id.clone(), entity.name.clone()))
        {
            results.push(entity.clone());
        }
    }
    tracing::debug!(
        ranked,
        exact_only = results.len() - ranked,
        "hybrid: index hits and the exact matches after them"
    );
    Ok(results)
}

#[cfg(not(feature = "fulltext"))]
fn run_full_text(query: &SearchQuery, entities: &[Entity]) -> SearchResult<Vec<Entity>> {
    tracing::warn!("Full-text search is not in this build. The exact engine does the search.");
    Ok(ExactSearchEngine::new().search_blocking(query, entities))
}

#[cfg(test)]
mod tests {
    use super::*;
    use parsnip_core::{ProjectId, SearchMode};

    fn entity(project: &ProjectId, name: &str, entity_type: &str, obs: &[&str]) -> Entity {
        let mut entity = Entity::new(project.clone(), name, entity_type);
        for o in obs {
            entity.add_observation(*o);
        }
        entity
    }

    fn tagged(mut entity: Entity, tags: &[&str]) -> Entity {
        for tag in tags {
            entity.add_tag(*tag);
        }
        entity
    }

    fn names(results: &[Entity]) -> Vec<&str> {
        results.iter().map(|e| e.name.as_str()).collect()
    }

    /// The modes that use the full-text index.
    const INDEX_MODES: [SearchMode; 2] = [SearchMode::FullText, SearchMode::Hybrid];
    const ALL_MODES: [SearchMode; 4] = [
        SearchMode::Exact,
        SearchMode::Fuzzy,
        SearchMode::FullText,
        SearchMode::Hybrid,
    ];

    fn corpus() -> Vec<Entity> {
        let p = ProjectId::new();
        vec![
            tagged(
                entity(&p, "alice", "Person", &["likes the rust language"]),
                &["Dev", "core"],
            ),
            tagged(
                entity(&p, "bob", "person", &["likes the go language"]),
                &["dev"],
            ),
            tagged(
                entity(&p, "acme", "company", &["sells language courses"]),
                &["customer"],
            ),
        ]
    }

    #[tokio::test]
    async fn each_mode_finds_a_word_of_an_observation() {
        for mode in ALL_MODES {
            let query = SearchQuery::new("rust").with_mode(mode);
            let results = run_search(&query, &corpus()).await.unwrap();
            if mode == SearchMode::Fuzzy {
                // The fuzzy matcher also accepts texts that have the letters in sequence.
                assert_eq!(results[0].name, "alice", "{:?}", names(&results));
            } else {
                assert_eq!(names(&results), ["alice"], "mode {mode:?}");
            }
        }
    }

    #[tokio::test]
    async fn type_filter_applies_in_each_mode_and_ignores_case() {
        for mode in ALL_MODES {
            let query = SearchQuery::new("language")
                .with_mode(mode)
                .with_entity_type("PERSON");
            let mut found = names(&run_search(&query, &corpus()).await.unwrap())
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>();
            found.sort();
            assert_eq!(found, ["alice", "bob"], "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn tag_filter_applies_in_each_mode_and_ignores_case() {
        for mode in ALL_MODES {
            let query = SearchQuery::new("language")
                .with_mode(mode)
                .with_tag("CORE");
            let results = run_search(&query, &corpus()).await.unwrap();
            assert_eq!(names(&results), ["alice"], "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn tag_only_search_gives_the_filtered_entities_in_each_mode() {
        for mode in ALL_MODES {
            let query = SearchQuery::empty().with_mode(mode).with_tag("dev");
            let mut found = names(&run_search(&query, &corpus()).await.unwrap())
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>();
            found.sort();
            assert_eq!(found, ["alice", "bob"], "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn text_of_only_spaces_is_a_search_with_no_text() {
        for mode in INDEX_MODES {
            let query = SearchQuery::new("   ").with_mode(mode).with_tag("customer");
            let results = run_search(&query, &corpus()).await.unwrap();
            assert_eq!(names(&results), ["acme"], "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn special_characters_do_not_give_an_error() {
        let queries = [
            "foo:bar",
            "a (b",
            "x\"y",
            "c++ [x]",
            "kernel AND",
            "name:",
            "(",
            ")",
            "\"",
            "[a TO",
            "a^",
            "~",
            "-",
            "+",
            "*",
            "\\",
            "AND OR NOT",
        ];
        for mode in ALL_MODES {
            for text in queries {
                let query = SearchQuery::new(text).with_mode(mode);
                let result = run_search(&query, &corpus()).await;
                assert!(result.is_ok(), "mode {mode:?}, query {text:?}: {result:?}");
            }
        }
    }

    #[tokio::test]
    async fn text_with_a_colon_finds_its_words() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "ratio", "note", &["the scale is foo:bar here"]),
            entity(&p, "other", "note", &["no match"]),
        ];
        for mode in INDEX_MODES {
            let query = SearchQuery::new("foo:bar").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(names(&results), ["ratio"], "mode {mode:?}");
        }
    }

    /// The query parser read `-m` as "not m" and removed the entity that has it.
    #[tokio::test]
    async fn hyphen_before_a_word_keeps_the_entity_that_has_it() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "status_note", "note", &["git status"]),
            entity(&p, "commit_note", "note", &["git commit -m fix"]),
        ];
        for mode in INDEX_MODES {
            let query = SearchQuery::new("git commit -m").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(
                names(&results),
                ["commit_note", "status_note"],
                "mode {mode:?}"
            );
        }
    }

    #[tokio::test]
    async fn query_syntax_characters_are_plain_text_in_the_index_modes() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "alice", "person", &["an engineer"]),
            entity(&p, "audio", "note", &["-MP3 CR rows"]),
            entity(&p, "lang", "note", &["the kernel has c++ code in file x"]),
        ];
        for mode in INDEX_MODES {
            for (text, expected) in [
                ("name:alice", "alice"),
                ("-MP3", "audio"),
                ("CR -MP3", "audio"),
                ("c++ [x]", "lang"),
            ] {
                let query = SearchQuery::new(text).with_mode(mode);
                let results = run_search(&query, &entities).await.unwrap();
                assert_eq!(names(&results), [expected], "mode {mode:?}, query {text:?}");
            }
        }
    }

    #[tokio::test]
    async fn deep_parentheses_give_a_result_in_each_mode() {
        let p = ProjectId::new();
        let entities = vec![entity(&p, "kernel_note", "note", &["the kernel"])];
        let text = format!("{}kernel{}", "(".repeat(1500), ")".repeat(1500));
        for mode in INDEX_MODES {
            let query = SearchQuery::new(&text).with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(names(&results), ["kernel_note"], "mode {mode:?}");
        }
    }

    /// Text with no word has no term for the index. The exact engine does the search.
    #[tokio::test]
    async fn text_with_no_word_uses_the_exact_engine() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "brackets", "note", &["the list is ((( here"]),
            entity(&p, "other", "note", &["no match"]),
        ];
        for mode in INDEX_MODES {
            let query = SearchQuery::new("(((").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(names(&results), ["brackets"], "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn hybrid_falls_back_to_exact_for_a_part_of_a_word() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "propcashflow_note", "note", &["rent table"]),
            entity(&p, "other", "note", &["no match"]),
        ];

        let hybrid = SearchQuery::new("propcash").with_mode(SearchMode::Hybrid);
        let results = run_search(&hybrid, &entities).await.unwrap();
        assert_eq!(names(&results), ["propcashflow_note"]);

        // Full-text has no fallback for a valid query with no hit.
        let fulltext = SearchQuery::new("propcash").with_mode(SearchMode::FullText);
        let results = run_search(&fulltext, &entities).await.unwrap();
        assert!(results.is_empty(), "{:?}", names(&results));
    }

    /// `hybrid` gave only the index hits when there was one or more of them. The entities
    /// that have the text as a part of a word were lost.
    #[tokio::test]
    async fn hybrid_has_the_ranked_hits_first_and_then_each_exact_match() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "learnmalay_note", "note", &["a language app"]),
            entity(&p, "other", "note", &["no match"]),
            entity(&p, "relearning", "note", &["notes about memory"]),
            entity(&p, "study", "note", &["we learn rust"]),
            entity(&p, "study_more", "note", &["learn learn learn"]),
        ];

        let exact = SearchQuery::new("learn").with_mode(SearchMode::Exact);
        let exact_names: Vec<String> = run_search(&exact, &entities)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(
            exact_names,
            ["learnmalay_note", "relearning", "study", "study_more"]
        );

        // The index knows only the full word. Its two hits are first, in rank order. The
        // exact matches that are not in that list come after them, in the input order.
        let hybrid = SearchQuery::new("learn").with_mode(SearchMode::Hybrid);
        let results = run_search(&hybrid, &entities).await.unwrap();
        assert_eq!(
            names(&results),
            ["study_more", "study", "learnmalay_note", "relearning"]
        );
        for name in &exact_names {
            assert!(
                results.iter().any(|e| &e.name == name),
                "hybrid lost the exact match {name}"
            );
        }

        // `fulltext` gives the ranked hits only.
        let fulltext = SearchQuery::new("learn").with_mode(SearchMode::FullText);
        let results = run_search(&fulltext, &entities).await.unwrap();
        assert_eq!(names(&results), ["study_more", "study"]);
    }

    #[tokio::test]
    async fn hybrid_does_not_repeat_an_entity_and_keeps_one_name_in_two_projects() {
        let first = ProjectId::new();
        let second = ProjectId::new();
        let entities = vec![
            entity(&first, "shared", "note", &["we learn rust"]),
            entity(&second, "shared", "note", &["relearning notes"]),
        ];
        let query = SearchQuery::new("learn").with_mode(SearchMode::Hybrid);
        let results = run_search(&query, &entities).await.unwrap();
        assert_eq!(results.len(), 2, "{:?}", names(&results));
        assert_eq!(results[0].project_id, first, "the index hit is first");
        assert_eq!(results[1].project_id, second, "the exact match is second");
    }

    #[tokio::test]
    async fn hybrid_result_is_cut_to_the_page_size() {
        let p = ProjectId::new();
        let mut entities: Vec<Entity> = (0..5)
            .map(|i| entity(&p, &format!("full{i}"), "note", &["we learn rust"]))
            .collect();
        entities.extend((0..5).map(|i| entity(&p, &format!("relearn{i}"), "note", &["memory"])));

        let query = SearchQuery::new("learn")
            .with_mode(SearchMode::Hybrid)
            .with_pagination(0, 7);
        let results = run_search(&query, &entities).await.unwrap();
        assert_eq!(
            names(&results),
            ["full0", "full1", "full2", "full3", "full4", "relearn0", "relearn1"]
        );
    }

    /// The page size is the largest number of results. `fuzzy` gave all matches.
    #[tokio::test]
    async fn each_mode_respects_the_page_size() {
        let p = ProjectId::new();
        let entities: Vec<Entity> = (0..130)
            .map(|i| entity(&p, &format!("bulk_{i:03}"), "note", &["bulk data"]))
            .collect();

        for mode in ALL_MODES {
            for (page_size, expected) in [(7, 7), (100, 100), (120, 120), (150, 130)] {
                let query = SearchQuery::new("bulk")
                    .with_mode(mode)
                    .with_pagination(0, page_size);
                let results = run_search(&query, &entities).await.unwrap();
                assert_eq!(
                    results.len(),
                    expected,
                    "mode {mode:?}, page size {page_size}"
                );
            }

            // A search with no text has the same limit.
            let by_type = SearchQuery::empty()
                .with_mode(mode)
                .with_entity_type("note")
                .with_pagination(0, 7);
            let results = run_search(&by_type, &entities).await.unwrap();
            assert_eq!(results.len(), 7, "mode {mode:?}, no text");
        }
    }

    /// `search " propcash "` gave no result in `hybrid`: the index found the word of no
    /// entity, and the exact part looked for the text with its spaces.
    #[tokio::test]
    async fn whitespace_at_the_ends_of_the_text_is_not_a_part_of_the_query() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "propcashflow_note", "note", &["rent table"]),
            entity(&p, "other", "note", &["no match"]),
        ];
        for mode in [SearchMode::Exact, SearchMode::Fuzzy, SearchMode::Hybrid] {
            let query = SearchQuery::new("  propcash \n").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(names(&results), ["propcashflow_note"], "mode {mode:?}");
        }
    }

    /// A text of only whitespace is a search with no text in each mode.
    #[tokio::test]
    async fn text_of_only_whitespace_is_no_text_in_each_mode() {
        for mode in ALL_MODES {
            let with_tag = SearchQuery::new(" \t ")
                .with_mode(mode)
                .with_tag("customer");
            let results = run_search(&with_tag, &corpus()).await.unwrap();
            assert_eq!(names(&results), ["acme"], "mode {mode:?}");
        }
    }

    /// Each mode reads the same part of a long query. The fuzzy mode read all of it:
    /// 8.5 s for 300 words on 6,300 entities, and 32 s for a text of 1 MB.
    #[tokio::test]
    async fn long_query_is_cut_in_each_mode() {
        let p = ProjectId::new();
        let entities = vec![
            entity(&p, "first", "note", &["alpha notes"]),
            entity(&p, "late", "note", &["omega notes"]),
        ];

        // The word "omega" is after the word limit, and after the character limit.
        let filler: Vec<String> = (0..crate::MAX_QUERY_TERMS)
            .map(|i| format!("q{i}"))
            .collect();
        let many_words = format!("alpha {} omega", filler.join(" "));
        let many_chars = format!("alpha {} omega", "q".repeat(crate::MAX_QUERY_CHARS));
        let megabyte = format!("alpha {} omega", "filler ".repeat(160_000));

        for mode in [SearchMode::FullText, SearchMode::Hybrid] {
            for text in [&many_words, &many_chars, &megabyte] {
                let query = SearchQuery::new(text.as_str()).with_mode(mode);
                let results = run_search(&query, &entities).await.unwrap();
                assert_eq!(
                    names(&results),
                    ["first"],
                    "mode {mode:?}, {} characters",
                    text.len()
                );
            }
        }

        // The exact and the fuzzy mode look for the text that stays after the cut. A
        // query of one word that is longer than the limit finds the entity that has the
        // first part of it.
        let long_word = "z".repeat(crate::MAX_QUERY_CHARS + 300);
        let has_prefix = vec![entity(
            &p,
            "prefix",
            "note",
            &["z".repeat(crate::MAX_QUERY_CHARS).as_str()],
        )];
        for mode in [SearchMode::Exact, SearchMode::Fuzzy, SearchMode::Hybrid] {
            let query = SearchQuery::new(long_word.as_str()).with_mode(mode);
            let results = run_search(&query, &has_prefix).await.unwrap();
            assert_eq!(names(&results), ["prefix"], "mode {mode:?}");
        }

        // A text of 1 MB in the fuzzy mode ends (it is cut to 64 words).
        let query = SearchQuery::new(megabyte.as_str()).with_mode(SearchMode::Fuzzy);
        run_search(&query, &entities).await.unwrap();
    }

    /// 30 parallel searches of the daemon started 30 index builds: 30 writer threads and
    /// 30 memory budgets at the same time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn off_thread_searches_have_a_limit_and_each_one_ends() {
        let p = ProjectId::new();
        let entities: Vec<Entity> = (0..1500)
            .map(|i| {
                entity(
                    &p,
                    &format!("item_{i:04}"),
                    "note",
                    &["kernel notes about scheduling and memory"],
                )
            })
            .collect();

        let mut handles = Vec::new();
        for i in 0..30 {
            let mode = INDEX_MODES[i % 2];
            let query = SearchQuery::new("kernel")
                .with_mode(mode)
                .with_pagination(0, 10);
            handles.push(tokio::spawn(run_search_off_thread(query, entities.clone())));
        }
        for handle in handles {
            // A search that waits for its turn does not fail.
            let results = handle.await.unwrap().unwrap();
            assert_eq!(results.len(), 10);
        }

        // The modes with no index have no limit and no wait.
        let exact = SearchQuery::new("kernel").with_pagination(0, 10);
        let results = run_search_off_thread(exact, entities.clone())
            .await
            .unwrap();
        assert_eq!(results.len(), 10);

        assert!(
            peak_parallel_index_searches() <= MAX_PARALLEL_INDEX_SEARCHES,
            "{} searches ran at the same time, the limit is {}",
            peak_parallel_index_searches(),
            MAX_PARALLEL_INDEX_SEARCHES
        );
    }

    /// The number of in-memory indexes that this test thread made.
    fn indexes_made() -> usize {
        crate::fulltext::IN_MEMORY_INDEXES.with(|count| count.get())
    }

    /// An index costs a writer thread and its memory. A search that can have no result
    /// must not make one.
    #[tokio::test]
    async fn no_index_is_made_when_no_entity_passes_the_filters() {
        for mode in INDEX_MODES {
            let before = indexes_made();

            let no_tag = SearchQuery::new("language")
                .with_mode(mode)
                .with_tag("no_such_tag");
            assert!(run_search(&no_tag, &corpus()).await.unwrap().is_empty());
            let no_type = SearchQuery::new("language")
                .with_mode(mode)
                .with_entity_type("no_such_type");
            assert!(run_search(&no_type, &corpus()).await.unwrap().is_empty());
            let no_entities = SearchQuery::new("language").with_mode(mode);
            assert!(run_search(&no_entities, &[]).await.unwrap().is_empty());
            // A search with no text needs no index.
            let tag_only = SearchQuery::empty().with_mode(mode).with_tag("dev");
            assert_eq!(run_search(&tag_only, &corpus()).await.unwrap().len(), 2);

            assert_eq!(indexes_made(), before, "mode {mode:?}");

            // A search that can have a result makes one index.
            let found = SearchQuery::new("language").with_mode(mode);
            assert_eq!(run_search(&found, &corpus()).await.unwrap().len(), 3);
            assert_eq!(indexes_made(), before + 1, "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn blocking_function_and_off_thread_function_give_the_same_results() {
        for mode in ALL_MODES {
            let query = SearchQuery::new("language").with_mode(mode);
            let inline = run_search(&query, &corpus_fixed()).await.unwrap();
            let blocking = run_search_blocking(&query, &corpus_fixed()).unwrap();
            assert_eq!(names(&blocking), names(&inline), "mode {mode:?}");
        }
    }

    /// The same three entities for each call (the project id is fixed).
    fn corpus_fixed() -> Vec<Entity> {
        let mut entities = corpus();
        let project = entities[0].project_id.clone();
        for entity in &mut entities {
            entity.project_id = project.clone();
        }
        entities
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn off_thread_function_runs_the_search_on_a_blocking_thread() {
        for mode in ALL_MODES {
            let query = SearchQuery::new("language").with_mode(mode);
            let expected = run_search_blocking(&query, &corpus_fixed()).unwrap();
            let off_thread = run_search_off_thread(query, corpus_fixed()).await.unwrap();
            assert_eq!(off_thread.len(), expected.len(), "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn hybrid_fallback_keeps_the_filters() {
        let p = ProjectId::new();
        let entities = vec![
            tagged(entity(&p, "propcashflow_note", "note", &[]), &["keep"]),
            tagged(entity(&p, "propcash_other", "note", &[]), &["drop"]),
        ];
        let query = SearchQuery::new("propcash")
            .with_mode(SearchMode::Hybrid)
            .with_tag("keep");
        let results = run_search(&query, &entities).await.unwrap();
        assert_eq!(names(&results), ["propcashflow_note"]);
    }

    #[tokio::test]
    async fn one_name_in_two_projects_gives_two_results() {
        let first = ProjectId::new();
        let second = ProjectId::new();
        let entities = vec![
            entity(&first, "shared", "note", &["kernel notes of the first"]),
            entity(&second, "shared", "note", &["kernel notes of the second"]),
            entity(&second, "other", "note", &["no match"]),
        ];
        for mode in ALL_MODES {
            let query = SearchQuery::new("kernel").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(results.len(), 2, "mode {mode:?}: {:?}", names(&results));
            let mut projects: Vec<String> =
                results.iter().map(|e| e.project_id.to_string()).collect();
            projects.sort();
            projects.dedup();
            assert_eq!(
                projects.len(),
                2,
                "mode {mode:?}: one result for each project"
            );
        }
    }

    /// The old full-text path kept only the names of the hits, so the entity with the
    /// same name in a different project was a result also when its text did not match.
    #[tokio::test]
    async fn same_name_in_a_different_project_is_not_a_result_when_its_text_does_not_match() {
        let first = ProjectId::new();
        let second = ProjectId::new();
        let entities = vec![
            entity(&first, "shared", "note", &["kernel notes"]),
            entity(&second, "shared", "note", &["garden notes"]),
        ];
        for mode in INDEX_MODES {
            let query = SearchQuery::new("kernel").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(results.len(), 1, "mode {mode:?}");
            assert_eq!(results[0].project_id, first, "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn filter_selects_the_project_copy_that_has_the_tag() {
        let first = ProjectId::new();
        let second = ProjectId::new();
        let entities = vec![
            tagged(entity(&first, "shared", "note", &["kernel"]), &["a"]),
            tagged(entity(&second, "shared", "note", &["kernel"]), &["b"]),
        ];
        for mode in INDEX_MODES {
            let query = SearchQuery::new("kernel").with_mode(mode).with_tag("b");
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(results.len(), 1, "mode {mode:?}");
            assert_eq!(results[0].project_id, second, "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn index_modes_keep_the_rank_order() {
        let p = ProjectId::new();
        // The input order is the reverse of the rank order.
        let entities = vec![
            entity(
                &p,
                "weak",
                "note",
                &["kernel is one word in a long text about many other things here"],
            ),
            entity(&p, "strong", "note", &["kernel kernel kernel"]),
        ];
        for mode in INDEX_MODES {
            let query = SearchQuery::new("kernel").with_mode(mode);
            let results = run_search(&query, &entities).await.unwrap();
            assert_eq!(names(&results), ["strong", "weak"], "mode {mode:?}");
        }
    }

    #[tokio::test]
    async fn equal_ranks_keep_the_input_order() {
        let p = ProjectId::new();
        let entities: Vec<Entity> = (0..40)
            .map(|i| entity(&p, &format!("item{i:02}"), "note", &["kernel"]))
            .collect();
        let expected: Vec<String> = entities.iter().map(|e| e.name.clone()).collect();
        for mode in INDEX_MODES {
            let query = SearchQuery::new("kernel").with_mode(mode);
            for _ in 0..3 {
                let results = run_search(&query, &entities).await.unwrap();
                assert_eq!(names(&results), expected, "mode {mode:?}");
            }
        }
    }
}
