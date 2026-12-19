//! The filter for entity types and tags. All search engines use this one function.

use parsnip_core::{Entity, SearchQuery, TagMatchMode};

/// True when the entity passes the type filter and the tag filter of the query.
///
/// The comparison ignores case. A filter that is empty passes all entities.
pub fn matches_type_and_tags(entity: &Entity, query: &SearchQuery) -> bool {
    if !query.entity_types.is_empty() {
        let entity_type = entity.entity_type.0.to_lowercase();
        let type_match = query
            .entity_types
            .iter()
            .any(|t| t.to_lowercase() == entity_type);
        if !type_match {
            return false;
        }
    }

    if !query.tags.is_empty() {
        let entity_tags: Vec<String> = entity.tags.iter().map(|t| t.to_lowercase()).collect();
        let has_tag = |tag: &String| entity_tags.contains(&tag.to_lowercase());
        let tag_match = match query.tag_match_mode {
            TagMatchMode::Any => query.tags.iter().any(has_tag),
            TagMatchMode::All => query.tags.iter().all(has_tag),
        };
        if !tag_match {
            return false;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use parsnip_core::ProjectId;

    fn entity(entity_type: &str, tags: &[&str]) -> Entity {
        let mut entity = Entity::new(ProjectId::new(), "name", entity_type);
        for tag in tags {
            entity.add_tag(*tag);
        }
        entity
    }

    #[test]
    fn empty_filters_pass_all_entities() {
        assert!(matches_type_and_tags(
            &entity("Person", &["Dev"]),
            &SearchQuery::new("text")
        ));
    }

    #[test]
    fn type_filter_ignores_case() {
        let query = SearchQuery::empty().with_entity_type("PERSON");
        assert!(matches_type_and_tags(&entity("person", &[]), &query));
        assert!(matches_type_and_tags(&entity("Person", &[]), &query));
        assert!(!matches_type_and_tags(&entity("company", &[]), &query));
    }

    #[test]
    fn type_filter_passes_one_of_many_types() {
        let query = SearchQuery::empty()
            .with_entity_type("person")
            .with_entity_type("company");
        assert!(matches_type_and_tags(&entity("Company", &[]), &query));
        assert!(!matches_type_and_tags(&entity("event", &[]), &query));
    }

    #[test]
    fn tag_filter_ignores_case() {
        let query = SearchQuery::empty().with_tag("URGENT");
        assert!(matches_type_and_tags(&entity("t", &["urgent"]), &query));
        assert!(matches_type_and_tags(
            &entity("t", &["Urgent", "x"]),
            &query
        ));
        assert!(!matches_type_and_tags(&entity("t", &["later"]), &query));
        assert!(!matches_type_and_tags(&entity("t", &[]), &query));
    }

    #[test]
    fn tag_match_mode_any_and_all() {
        let any = SearchQuery::empty().with_tag("a").with_tag("b");
        assert!(matches_type_and_tags(&entity("t", &["A"]), &any));

        let all = any.clone().with_tag_match_mode(TagMatchMode::All);
        assert!(!matches_type_and_tags(&entity("t", &["A"]), &all));
        assert!(matches_type_and_tags(&entity("t", &["B", "a"]), &all));
    }

    #[test]
    fn type_and_tag_filters_must_both_pass() {
        let query = SearchQuery::empty()
            .with_entity_type("person")
            .with_tag("dev");
        assert!(matches_type_and_tags(&entity("person", &["dev"]), &query));
        assert!(!matches_type_and_tags(&entity("person", &["ops"]), &query));
        assert!(!matches_type_and_tags(&entity("company", &["dev"]), &query));
    }
}
