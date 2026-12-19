//! Full-text search using Tantivy

use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::RwLock;
use tantivy::{
    collector::TopDocs,
    directory::MmapDirectory,
    query::{BooleanQuery, Occur, Query, TermQuery},
    schema::{Field, IndexRecordOption, Schema, Value, STORED, STRING, TEXT},
    Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term,
};

use crate::filter::matches_type_and_tags;
use crate::traits::{Result, SearchEngine, SearchError};
use parsnip_core::{Entity, ProjectId, SearchQuery};

/// The memory budget of the writer of the in-memory index, in bytes. This is the minimum
/// that tantivy accepts. The index is made for one query and holds the entities of one
/// search, so a larger budget (it was 50 MB for each query) only costs memory.
pub const IN_MEMORY_WRITER_BUDGET_BYTES: usize = 15_000_000;

#[cfg(test)]
thread_local! {
    /// The number of in-memory indexes that this thread made. Tests use it to prove that
    /// a search made no index.
    pub(crate) static IN_MEMORY_INDEXES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The largest part of a query text that the index reads, in characters. The rest is cut.
pub const MAX_QUERY_CHARS: usize = 2_000;

/// The largest number of different words of a query text. The rest is cut.
pub const MAX_QUERY_TERMS: usize = 64;

/// The result of one full-text query.
#[derive(Debug)]
pub struct FullTextOutcome {
    /// The entities that match. The best match is first.
    pub hits: Vec<Entity>,
    /// The number of different words that the query has. With 0 the index can match
    /// nothing.
    pub terms: usize,
    /// True when the query text was longer than the limits and a part of it was cut.
    pub truncated: bool,
}

/// Full-text search engine using Tantivy
pub struct FullTextSearchEngine {
    index: Index,
    reader: IndexReader,
    writer: RwLock<IndexWriter>,
    #[allow(dead_code)]
    schema: Schema,
    // Fields
    entity_id_field: Field,
    project_id_field: Field,
    name_field: Field,
    content_field: Field,
}

impl FullTextSearchEngine {
    pub fn new(index_path: &Path) -> Result<Self> {
        let mut schema_builder = Schema::builder();

        let entity_id_field = schema_builder.add_text_field("entity_id", STRING | STORED);
        let project_id_field = schema_builder.add_text_field("project_id", STRING | STORED);
        let name_field = schema_builder.add_text_field("name", TEXT | STORED);
        let content_field = schema_builder.add_text_field("content", TEXT);

        let schema = schema_builder.build();

        let dir = MmapDirectory::open(index_path).map_err(|e| SearchError::Index(e.to_string()))?;

        let index = Index::open_or_create(dir, schema.clone())
            .map_err(|e| SearchError::Index(e.to_string()))?;

        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        let writer = index
            .writer(50_000_000) // 50MB buffer
            .map_err(|e| SearchError::Index(e.to_string()))?;

        Ok(Self {
            index,
            reader,
            writer: RwLock::new(writer),
            schema,
            entity_id_field,
            project_id_field,
            name_field,
            content_field,
        })
    }

    /// Create in-memory index for testing
    pub fn in_memory() -> Result<Self> {
        let mut schema_builder = Schema::builder();

        let entity_id_field = schema_builder.add_text_field("entity_id", STRING | STORED);
        let project_id_field = schema_builder.add_text_field("project_id", STRING | STORED);
        let name_field = schema_builder.add_text_field("name", TEXT | STORED);
        let content_field = schema_builder.add_text_field("content", TEXT);

        let schema = schema_builder.build();
        let index = Index::create_in_ram(schema.clone());

        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        // One writer thread: the documents go into the index in the order of the input.
        // With more threads the segment of a document changes from run to run, and with
        // it the order of the hits that have an equal score.
        let writer = index
            .writer_with_num_threads(1, IN_MEMORY_WRITER_BUDGET_BYTES)
            .map_err(|e| SearchError::Index(e.to_string()))?;

        #[cfg(test)]
        IN_MEMORY_INDEXES.with(|count| count.set(count.get() + 1));

        Ok(Self {
            index,
            reader,
            writer: RwLock::new(writer),
            schema,
            entity_id_field,
            project_id_field,
            name_field,
            content_field,
        })
    }

    /// Replace the content of the index with these entities.
    pub fn index_all(&self, entities: &[Entity]) -> Result<()> {
        let mut writer = self
            .writer
            .write()
            .map_err(|e| SearchError::Internal(format!("Lock error: {}", e)))?;

        writer
            .delete_all_documents()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        for entity in entities {
            let doc = self.create_document(entity);
            writer
                .add_document(doc)
                .map_err(|e| SearchError::Index(e.to_string()))?;
        }

        writer
            .commit()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        self.reader
            .reload()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        Ok(())
    }

    /// Make the index query from the plain words of the text.
    ///
    /// The text is not a query language. The tokenizer of each field splits it into words,
    /// and each word is one optional term. Thus `-m` is the word `m` (the query parser of
    /// tantivy read it as "not m"), `name:alice` is the two words `name` and `alice`, and
    /// parentheses are only separators (the parser used the stack for each of them, and
    /// 1,500 of them stopped the daemon).
    ///
    /// Gives the query, the number of different words, and `true` when the text was cut
    /// to [`MAX_QUERY_CHARS`] or to [`MAX_QUERY_TERMS`].
    fn plain_terms_query(&self, text: &str) -> Result<(BooleanQuery, usize, bool)> {
        let mut truncated = false;
        let text = match text.char_indices().nth(MAX_QUERY_CHARS) {
            Some((cut, _)) => {
                truncated = true;
                &text[..cut]
            }
            None => text,
        };

        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        let mut terms = 0;
        for field in [self.name_field, self.content_field] {
            let mut analyzer = self
                .index
                .tokenizer_for_field(field)
                .map_err(|e| SearchError::Query(e.to_string()))?;
            let mut stream = analyzer.token_stream(text);

            let mut words: Vec<String> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            while stream.advance() {
                let word = &stream.token().text;
                if seen.contains(word) {
                    continue;
                }
                if words.len() == MAX_QUERY_TERMS {
                    truncated = true;
                    break;
                }
                seen.insert(word.clone());
                words.push(word.clone());
            }

            terms = terms.max(words.len());
            for word in words {
                let term = Term::from_field_text(field, &word);
                clauses.push((
                    Occur::Should,
                    Box::new(TermQuery::new(term, IndexRecordOption::WithFreqs)),
                ));
            }
        }

        if truncated {
            tracing::debug!(
                max_chars = MAX_QUERY_CHARS,
                max_terms = MAX_QUERY_TERMS,
                "the query text is longer than the limits; the rest is cut"
            );
        }
        Ok((BooleanQuery::new(clauses), terms, truncated))
    }

    /// Run the query text against the index and give the hits in rank order.
    ///
    /// The text is plain words, see [`Self::plain_terms_query`]. A text with no word gives
    /// no hit and `terms == 0`; the caller decides what to do then.
    ///
    /// `entities` supplies the entity of each hit. The key of a hit is the project id
    /// together with the entity name, because one name can be in two projects. A hit with
    /// no entity in `entities` is ignored. Hits with an equal score keep the order that
    /// they have in `entities`.
    pub fn query_ranked(
        &self,
        text: &str,
        entities: &[Entity],
        limit: usize,
    ) -> Result<FullTextOutcome> {
        let (query, terms, truncated) = self.plain_terms_query(text)?;
        if terms == 0 {
            return Ok(FullTextOutcome {
                hits: Vec::new(),
                terms,
                truncated,
            });
        }
        let searcher = self.reader.searcher();

        // Clamped: TopDocs::with_limit panics on 0, and the query may come off the network.
        let top_docs = searcher
            .search(&query, &TopDocs::with_limit(limit.max(1)))
            .map_err(|e| SearchError::Query(e.to_string()))?;

        let mut position_by_key: HashMap<(String, &str), usize> =
            HashMap::with_capacity(entities.len());
        for (position, entity) in entities.iter().enumerate() {
            position_by_key
                .entry((entity.project_id.to_string(), entity.name.as_str()))
                .or_insert(position);
        }

        let mut ranked: Vec<(f32, usize)> = Vec::with_capacity(top_docs.len());
        let mut seen: HashSet<usize> = HashSet::new();
        for (score, doc_address) in top_docs {
            let doc: TantivyDocument = searcher
                .doc(doc_address)
                .map_err(|e| SearchError::Internal(e.to_string()))?;

            let name = doc.get_first(self.name_field).and_then(|v| v.as_str());
            let project_id = doc
                .get_first(self.project_id_field)
                .and_then(|v| v.as_str());
            let (Some(name), Some(project_id)) = (name, project_id) else {
                continue;
            };
            if let Some(&position) = position_by_key.get(&(project_id.to_string(), name)) {
                if seen.insert(position) {
                    ranked.push((score, position));
                }
            }
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

        tracing::debug!(hits = ranked.len(), terms, truncated, "full-text query");

        Ok(FullTextOutcome {
            hits: ranked
                .into_iter()
                .map(|(_, position)| entities[position].clone())
                .collect(),
            terms,
            truncated,
        })
    }

    fn create_document(&self, entity: &Entity) -> TantivyDocument {
        let mut doc = TantivyDocument::new();
        doc.add_text(self.entity_id_field, entity.id.to_string());
        doc.add_text(self.project_id_field, entity.project_id.to_string());
        doc.add_text(self.name_field, &entity.name);

        // Combine all searchable content
        let content: String = std::iter::once(entity.name.as_str())
            .chain(std::iter::once(entity.entity_type.0.as_str()))
            .chain(entity.observations.iter().map(|o| o.content.as_str()))
            .chain(entity.tags.iter().map(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join(" ");

        doc.add_text(self.content_field, content);
        doc
    }
}

#[async_trait]
impl SearchEngine for FullTextSearchEngine {
    async fn search(&self, query: &SearchQuery, entities: &[Entity]) -> Result<Vec<Entity>> {
        let text = match query.text.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() => t,
            // No text: the result is the entities that pass the type and tag filters.
            _ => {
                return Ok(entities
                    .iter()
                    .filter(|e| matches_type_and_tags(e, query))
                    .cloned()
                    .collect())
            }
        };

        // Ensure index is up to date if empty (first search or after clear)
        // For subsequent searches, rely on incremental updates via index_entity
        let searcher = self.reader.searcher();
        if searcher.num_docs() == 0 && !entities.is_empty() {
            // Index is empty but we have entities - do initial indexing
            self.rebuild_index(entities).await?;
        }

        // This index can have entities that do not pass the filters of this query, so
        // the filters apply to the hits. `run_search` filters before it makes the index.
        let outcome = self.query_ranked(text, entities, query.pagination.limit())?;
        Ok(outcome
            .hits
            .into_iter()
            .filter(|e| matches_type_and_tags(e, query))
            .collect())
    }

    async fn index_entity(&self, entity: &Entity, _project_id: &ProjectId) -> Result<()> {
        let doc = self.create_document(entity);

        let mut writer = self
            .writer
            .write()
            .map_err(|e| SearchError::Internal(format!("Lock error: {}", e)))?;

        // Delete existing document with same entity_id
        let term = tantivy::Term::from_field_text(self.entity_id_field, &entity.id.to_string());
        writer.delete_term(term);

        writer
            .add_document(doc)
            .map_err(|e| SearchError::Index(e.to_string()))?;

        writer
            .commit()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        self.reader
            .reload()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        Ok(())
    }

    async fn remove_entity(&self, entity_name: &str, _project_id: &ProjectId) -> Result<()> {
        let mut writer = self
            .writer
            .write()
            .map_err(|e| SearchError::Internal(format!("Lock error: {}", e)))?;

        let term = tantivy::Term::from_field_text(self.name_field, entity_name);
        writer.delete_term(term);

        writer
            .commit()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        self.reader
            .reload()
            .map_err(|e| SearchError::Index(e.to_string()))?;

        Ok(())
    }

    async fn rebuild_index(&self, entities: &[Entity]) -> Result<()> {
        self.index_all(entities)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_fulltext_search() {
        let engine = FullTextSearchEngine::in_memory().unwrap();
        let project_id = ProjectId::new();

        let mut entity = parsnip_core::Entity::new(project_id.clone(), "John_Smith", "person");
        entity.add_observation("Senior engineer at Google working on distributed systems");

        let entities = vec![entity];
        let query = SearchQuery::new("distributed systems");
        let results = engine.search(&query, &entities).await.unwrap();

        assert!(!results.is_empty());
        assert_eq!(results[0].name, "John_Smith");
    }

    /// A zero page size arrives only off the network (`new` clamps it), and used to reach
    /// `TopDocs::with_limit(0)`, which panics.
    #[tokio::test]
    async fn zero_page_size_from_the_wire_does_not_panic() {
        let engine = FullTextSearchEngine::in_memory().unwrap();
        let mut entity = parsnip_core::Entity::new(ProjectId::new(), "Alpha", "thing");
        entity.add_observation("zero page size");

        let query: SearchQuery = serde_json::from_value(serde_json::json!({
            "text": "zero",
            "mode": "fulltext",
            "pagination": {"page": 0, "page_size": 0}
        }))
        .unwrap();
        let results = engine.search(&query, &[entity]).await.unwrap();
        assert_eq!(results.len(), 1);
    }

    /// The in-memory index uses the smallest memory budget that tantivy accepts. A
    /// budget below it is an error, so this test fails if a new tantivy has a new minimum.
    #[test]
    fn in_memory_writer_has_the_minimum_memory_budget() {
        assert_eq!(IN_MEMORY_WRITER_BUDGET_BYTES, 15_000_000);

        let mut schema_builder = Schema::builder();
        schema_builder.add_text_field("name", TEXT);
        let index = Index::create_in_ram(schema_builder.build());
        let below: tantivy::Result<IndexWriter> =
            index.writer_with_num_threads(1, IN_MEMORY_WRITER_BUDGET_BYTES - 1);
        assert!(
            below.is_err(),
            "tantivy accepted a budget below the constant"
        );

        FullTextSearchEngine::in_memory().expect("the minimum budget is accepted");
    }

    fn indexed(entities: &[Entity]) -> FullTextSearchEngine {
        let engine = FullTextSearchEngine::in_memory().unwrap();
        engine.index_all(entities).unwrap();
        engine
    }

    fn note(project_id: &ProjectId, name: &str, observation: &str) -> Entity {
        let mut entity = Entity::new(project_id.clone(), name, "note");
        entity.add_observation(observation);
        entity
    }

    fn hit_names(outcome: &FullTextOutcome) -> Vec<&str> {
        outcome.hits.iter().map(|e| e.name.as_str()).collect()
    }

    /// The query parser read `-m` as "not m": the entity that has `-m` was not a result.
    #[test]
    fn hyphen_before_a_word_is_not_a_negation() {
        let project = ProjectId::new();
        let entities = vec![
            note(&project, "status_note", "git status"),
            note(&project, "commit_note", "git commit -m fix"),
        ];
        let engine = indexed(&entities);

        let outcome = engine.query_ranked("git commit -m", &entities, 10).unwrap();
        assert_eq!(hit_names(&outcome), ["commit_note", "status_note"]);
        assert_eq!(outcome.terms, 3);
        assert!(!outcome.truncated);
    }

    /// The query text is plain words. It has no fields, no operators and no groups.
    #[test]
    fn query_syntax_characters_are_plain_text() {
        let project = ProjectId::new();
        let entities = vec![
            note(&project, "alice", "an engineer"),
            note(&project, "audio", "-MP3 CR rows"),
            note(&project, "lang", "the kernel has c++ code in file x"),
        ];
        let engine = indexed(&entities);

        for (text, expected) in [
            ("name:alice", vec!["alice"]),
            ("-MP3", vec!["audio"]),
            ("CR -MP3", vec!["audio"]),
            ("c++ [x]", vec!["lang"]),
            ("kernel AND", vec!["lang"]),
            ("\"kernel", vec!["lang"]),
            ("kernel~2 ^4", vec!["lang"]),
            ("NOT kernel", vec!["lang"]),
        ] {
            let outcome = engine.query_ranked(text, &entities, 10).unwrap();
            assert_eq!(hit_names(&outcome), expected, "query {text:?}");
        }
    }

    /// The query parser used the stack for each parenthesis. 1,500 of them stopped the
    /// daemon with a stack overflow.
    #[test]
    fn deep_parentheses_do_not_use_the_stack() {
        let entities = vec![note(&ProjectId::new(), "kernel_note", "the kernel")];
        let engine = indexed(&entities);

        let text = format!("{}kernel{}", "(".repeat(1500), ")".repeat(1500));
        let outcome = engine.query_ranked(&text, &entities, 10).unwrap();
        assert_eq!(hit_names(&outcome), ["kernel_note"]);
    }

    #[test]
    fn text_with_no_word_gives_no_terms() {
        let entities = vec![note(&ProjectId::new(), "kernel_note", "the kernel")];
        let engine = indexed(&entities);

        for text in ["", "  ", "(", "\"", "\\", "~", "((( )))", "-", "+", ":"] {
            let outcome = engine.query_ranked(text, &entities, 10).unwrap();
            assert_eq!(outcome.terms, 0, "{text:?}");
            assert!(outcome.hits.is_empty(), "{text:?}");
        }
    }

    #[test]
    fn long_query_is_cut_to_a_safe_size() {
        let entities = vec![
            note(&ProjectId::new(), "first", "word0000"),
            note(&ProjectId::new(), "late", "tail"),
        ];
        let engine = indexed(&entities);

        // More words than the limit: the first words stay, the rest is cut.
        let many: Vec<String> = (0..MAX_QUERY_TERMS + 20)
            .map(|i| format!("word{i:04}"))
            .collect();
        let text = format!("{} tail", many.join(" "));
        let outcome = engine.query_ranked(&text, &entities, 10).unwrap();
        assert_eq!(outcome.terms, MAX_QUERY_TERMS);
        assert!(outcome.truncated);
        assert_eq!(hit_names(&outcome), ["first"]);

        // More characters than the limit: a word after the limit is not in the query.
        let text = format!("{} tail", "x ".repeat(MAX_QUERY_CHARS));
        let outcome = engine.query_ranked(&text, &entities, 10).unwrap();
        assert!(outcome.truncated);
        assert!(outcome.hits.is_empty(), "{:?}", hit_names(&outcome));

        // The cut is on a character boundary.
        let text = "é".repeat(MAX_QUERY_CHARS + 5);
        engine.query_ranked(&text, &entities, 10).unwrap();
    }

    #[test]
    fn hits_are_keyed_by_project_and_name() {
        let first = ProjectId::new();
        let second = ProjectId::new();
        let entities = vec![
            note(&first, "shared", "kernel notes"),
            note(&second, "shared", "kernel notes"),
        ];
        let engine = indexed(&entities);

        let outcome = engine.query_ranked("kernel", &entities, 10).unwrap();
        assert_eq!(outcome.hits.len(), 2);
        assert_eq!(outcome.hits[0].project_id, first);
        assert_eq!(outcome.hits[1].project_id, second);

        // A hit whose entity is not in the supplied list is ignored.
        let outcome = engine.query_ranked("kernel", &entities[1..], 10).unwrap();
        assert_eq!(outcome.hits.len(), 1);
        assert_eq!(outcome.hits[0].project_id, second);
    }

    #[tokio::test]
    async fn search_with_no_text_gives_the_filtered_entities() {
        let project_id = ProjectId::new();
        let mut tagged = note(&project_id, "tagged", "one");
        tagged.add_tag("Keep");
        let entities = vec![tagged, note(&project_id, "plain", "two")];
        let engine = FullTextSearchEngine::in_memory().unwrap();

        let query = SearchQuery::empty().with_tag("keep");
        let results = engine.search(&query, &entities).await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "tagged");
    }

    #[tokio::test]
    async fn search_applies_the_filters_to_the_hits() {
        let project_id = ProjectId::new();
        let mut tagged = note(&project_id, "tagged", "kernel");
        tagged.add_tag("keep");
        let entities = vec![tagged, note(&project_id, "plain", "kernel")];
        let engine = FullTextSearchEngine::in_memory().unwrap();

        let query = SearchQuery::new("kernel").with_tag("KEEP");
        let results = engine.search(&query, &entities).await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "tagged");
    }
}
