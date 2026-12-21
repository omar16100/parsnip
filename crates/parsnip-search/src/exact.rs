//! Exact search engine - simple substring matching

use async_trait::async_trait;

use crate::filter::matches_type_and_tags;
use crate::traits::{Result, SearchEngine};
use parsnip_core::{Entity, SearchQuery};

/// Simple exact substring search engine (stateless)
pub struct ExactSearchEngine;

impl ExactSearchEngine {
    pub fn new() -> Self {
        Self
    }

    fn create_searchable(entity: &Entity) -> String {
        let mut parts = vec![
            entity.name.to_lowercase(),
            entity.entity_type.0.to_lowercase(),
        ];
        parts.extend(entity.observations.iter().map(|o| o.content.to_lowercase()));
        parts.extend(entity.tags.iter().map(|t| t.to_lowercase()));
        parts.join(" ")
    }

    /// True when the entity passes the filters of the query and has the query text.
    ///
    /// This is the test of one entity, with no page limit. For many entities make one
    /// [`ExactMatcher`]: it prepares the query text one time.
    pub fn matches(entity: &Entity, query: &SearchQuery) -> bool {
        ExactMatcher::new(query).matches(entity)
    }
}

/// The test of the exact engine for one query.
///
/// It keeps the lower-case form of the query text. Before, the engine made that form for
/// each entity, which is slow for a long text and many entities.
pub struct ExactMatcher<'a> {
    query: &'a SearchQuery,
    /// The query text in lower case. `None` for a query with no text.
    needle: Option<String>,
}

impl<'a> ExactMatcher<'a> {
    pub fn new(query: &'a SearchQuery) -> Self {
        let needle = query
            .text
            .as_deref()
            .filter(|text| !text.is_empty())
            .map(str::to_lowercase);
        Self { query, needle }
    }

    /// True when the entity passes the type and tag filters and has the query text in its
    /// name, its type, one of its observations or one of its tags.
    pub fn matches(&self, entity: &Entity) -> bool {
        // The type and tag filters are the same for all engines.
        if !matches_type_and_tags(entity, self.query) {
            return false;
        }
        match &self.needle {
            Some(needle) => ExactSearchEngine::create_searchable(entity).contains(needle),
            None => true,
        }
    }
}

impl Default for ExactSearchEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ExactSearchEngine {
    /// The search with no async part. The async trait method calls it.
    pub fn search_blocking(&self, query: &SearchQuery, entities: &[Entity]) -> Vec<Entity> {
        let matcher = ExactMatcher::new(query);
        let mut results: Vec<Entity> = entities
            .iter()
            .filter(|entity| matcher.matches(entity))
            .cloned()
            .collect();

        // Apply pagination
        let offset = query.pagination.offset();
        let limit = query.pagination.limit();

        if offset < results.len() {
            results = results.into_iter().skip(offset).take(limit).collect();
        } else {
            results = Vec::new();
        }

        results
    }
}

#[async_trait]
impl SearchEngine for ExactSearchEngine {
    async fn search(&self, query: &SearchQuery, entities: &[Entity]) -> Result<Vec<Entity>> {
        Ok(self.search_blocking(query, entities))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parsnip_core::ProjectId;

    fn create_test_entity(name: &str, entity_type: &str, project_id: &ProjectId) -> Entity {
        let mut entity = Entity::new(project_id.clone(), name, entity_type);
        entity.add_observation("Test observation");
        entity.add_tag("test-tag");
        entity
    }

    #[tokio::test]
    async fn test_exact_search_by_name() {
        let search = ExactSearchEngine::new();
        let project_id = ProjectId::new();
        let entities = vec![
            create_test_entity("John_Smith", "person", &project_id),
            create_test_entity("Jane_Doe", "person", &project_id),
            create_test_entity("Google", "company", &project_id),
        ];

        let query = SearchQuery::text("John").in_all_projects();
        let results = search.search(&query, &entities).await.unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "John_Smith");
    }

    #[tokio::test]
    async fn test_exact_search_by_type() {
        let search = ExactSearchEngine::new();
        let project_id = ProjectId::new();
        let entities = vec![
            create_test_entity("John_Smith", "person", &project_id),
            create_test_entity("Google", "company", &project_id),
        ];

        let query = SearchQuery::empty()
            .with_entity_type("person")
            .in_all_projects();
        let results = search.search(&query, &entities).await.unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "John_Smith");
    }

    #[tokio::test]
    async fn test_exact_search_by_tag() {
        let search = ExactSearchEngine::new();
        let project_id = ProjectId::new();
        let mut entity1 = create_test_entity("John_Smith", "person", &project_id);
        entity1.add_tag("urgent");
        let entity2 = create_test_entity("Jane_Doe", "person", &project_id);
        let entities = vec![entity1, entity2];

        let query = SearchQuery::empty().with_tag("urgent").in_all_projects();
        let results = search.search(&query, &entities).await.unwrap();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "John_Smith");
    }

    #[tokio::test]
    async fn test_empty_search() {
        let search = ExactSearchEngine::new();
        let entities = vec![];

        let query = SearchQuery::text("anything").in_all_projects();
        let results = search.search(&query, &entities).await.unwrap();
        assert!(results.is_empty());
    }
}
