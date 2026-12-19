//! One change of one entity, as one step.
//!
//! `entity add`, `entity observe` and `entity update` of the CLI read an entity, change it
//! and save it. As two storage calls from a client, two clients can each read the same
//! copy and each save their own: one change is lost. A proof with one daemon: 20 parallel
//! `entity observe` kept 4 observations, and 10 parallel `entity add` of one name said
//! "created" 6 times.
//!
//! [`EntityMutation`] describes the full change, so that one caller can do the read and
//! the save under one lock:
//!
//! - The daemon runs it in `storage/mutate_entity`, under a lock of the storage dispatcher.
//! - A local process runs [`read_modify_write`] directly. It is the only process that
//!   has the database open.
//!
//! The storage format does not change: the result is the same `save_entity` call.

use parsnip_core::{Entity, EntityType, ProjectId};
use serde::{Deserialize, Serialize};

use crate::error::StorageResult;
use crate::traits::StorageBackend;

/// The change of one entity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityMutation {
    pub project_id: ProjectId,
    /// The name of the entity.
    pub name: String,
    /// Set when the mutation makes the entity (`entity add`). Not set when the entity
    /// must be there (`entity observe`, `entity update`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create: Option<EntityCreate>,
    /// Observations to add.
    #[serde(default)]
    pub add_observations: Vec<String>,
    /// Observations to remove: each observation that has one of these contents. Not used
    /// when `create` is set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_observations: Vec<String>,
    /// Tags to add.
    #[serde(default)]
    pub add_tags: Vec<String>,
    /// Tags to remove. Not used when `create` is set.
    #[serde(default)]
    pub remove_tags: Vec<String>,
    /// A new entity type. Not used when `create` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_type: Option<String>,
}

/// The create part of an [`EntityMutation`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityCreate {
    /// The type of the new entity.
    pub entity_type: String,
    /// When an entity with the name is there: `true` replaces it, `false` changes nothing.
    #[serde(default)]
    pub replace: bool,
}

impl EntityMutation {
    /// A mutation that makes an entity.
    pub fn create(
        project_id: ProjectId,
        name: impl Into<String>,
        entity_type: impl Into<String>,
        replace: bool,
    ) -> Self {
        Self {
            create: Some(EntityCreate {
                entity_type: entity_type.into(),
                replace,
            }),
            ..Self::update(project_id, name)
        }
    }

    /// A mutation of an entity that must be there. Add the changes to the fields.
    pub fn update(project_id: ProjectId, name: impl Into<String>) -> Self {
        Self {
            project_id,
            name: name.into(),
            create: None,
            add_observations: Vec::new(),
            remove_observations: Vec::new(),
            add_tags: Vec::new(),
            remove_tags: Vec::new(),
            set_type: None,
        }
    }
}

/// The result of an [`EntityMutation`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum EntityMutationOutcome {
    /// The entity was made, or it replaced an entity with the same name.
    Created,
    /// The entity was there. `changes` has one text for each change that was made, in
    /// this sequence: added observations, removed observations, added tags, removed tags,
    /// type. With no change the entity was not saved.
    Updated {
        #[serde(default)]
        changes: Vec<String>,
        /// The tags to remove that the entity did not have.
        #[serde(default)]
        missing_tags: Vec<String>,
    },
    /// A create with no `replace`, and an entity with the name is there. Nothing changed.
    AlreadyExists,
    /// An update, and no entity with the name is there. Nothing changed.
    NotFound,
}

/// Read the entity, apply the mutation and save the entity.
///
/// The function has no lock. The caller makes sure that no other writer changes the
/// entity between the read and the save: the storage dispatcher holds a lock, and a local
/// process is the only user of its database.
pub async fn read_modify_write<S: StorageBackend + ?Sized>(
    backend: &S,
    mutation: &EntityMutation,
) -> StorageResult<EntityMutationOutcome> {
    let existing = backend
        .get_entity(&mutation.name, &mutation.project_id)
        .await?;

    if let Some(create) = &mutation.create {
        if existing.is_some() && !create.replace {
            tracing::debug!(entity = %mutation.name, "mutation: the entity is there, no replace");
            return Ok(EntityMutationOutcome::AlreadyExists);
        }
        let mut entity = Entity::new(
            mutation.project_id.clone(),
            &mutation.name,
            create.entity_type.as_str(),
        );
        for observation in &mutation.add_observations {
            entity.add_observation(observation);
        }
        for tag in &mutation.add_tags {
            entity.add_tag(tag);
        }
        backend.save_entity(&entity).await?;
        tracing::debug!(
            entity = %mutation.name,
            replaced = existing.is_some(),
            "mutation: created the entity"
        );
        return Ok(EntityMutationOutcome::Created);
    }

    let Some(mut entity) = existing else {
        tracing::debug!(entity = %mutation.name, "mutation: the entity is not there");
        return Ok(EntityMutationOutcome::NotFound);
    };

    let mut changes = Vec::new();
    let mut missing_tags = Vec::new();
    for observation in &mutation.add_observations {
        entity.add_observation(observation);
        changes.push(format!("added observation: {observation}"));
    }
    for content in &mutation.remove_observations {
        if entity.remove_observation(content) > 0 {
            changes.push(format!("removed observation: {content}"));
        }
    }
    for tag in &mutation.add_tags {
        entity.add_tag(tag);
        changes.push(format!("added tag: {tag}"));
    }
    for tag in &mutation.remove_tags {
        if entity.remove_tag(tag) {
            changes.push(format!("removed tag: {tag}"));
        } else {
            missing_tags.push(tag.clone());
        }
    }
    if let Some(new_type) = &mutation.set_type {
        entity.entity_type = EntityType::new(new_type);
        changes.push(format!("set type: {new_type}"));
    }

    if !changes.is_empty() {
        backend.save_entity(&entity).await?;
    }
    tracing::debug!(
        entity = %mutation.name,
        changes = changes.len(),
        missing_tags = missing_tags.len(),
        "mutation: updated the entity"
    );
    Ok(EntityMutationOutcome::Updated {
        changes,
        missing_tags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStorage;

    async fn observations(store: &MemoryStorage, project: &ProjectId, name: &str) -> Vec<String> {
        store
            .get_entity(name, project)
            .await
            .unwrap()
            .expect("the entity is there")
            .observations
            .iter()
            .map(|o| o.content.clone())
            .collect()
    }

    #[tokio::test]
    async fn create_makes_the_entity_one_time() {
        let store = MemoryStorage::new();
        let project = ProjectId::new();

        let mut first = EntityMutation::create(project.clone(), "x", "note", false);
        first.add_observations = vec!["first".into()];
        first.add_tags = vec!["t".into()];
        assert_eq!(
            read_modify_write(&store, &first).await.unwrap(),
            EntityMutationOutcome::Created
        );

        let mut second = EntityMutation::create(project.clone(), "x", "other", false);
        second.add_observations = vec!["second".into()];
        assert_eq!(
            read_modify_write(&store, &second).await.unwrap(),
            EntityMutationOutcome::AlreadyExists
        );

        // Nothing changed.
        let entity = store.get_entity("x", &project).await.unwrap().unwrap();
        assert_eq!(entity.entity_type.0, "note");
        assert_eq!(entity.tags, ["t"]);
        assert_eq!(observations(&store, &project, "x").await, ["first"]);
    }

    #[tokio::test]
    async fn create_with_replace_replaces_the_entity() {
        let store = MemoryStorage::new();
        let project = ProjectId::new();
        let mut first = EntityMutation::create(project.clone(), "x", "note", false);
        first.add_observations = vec!["first".into()];
        first.add_tags = vec!["old".into()];
        read_modify_write(&store, &first).await.unwrap();

        let mut replace = EntityMutation::create(project.clone(), "x", "other", true);
        replace.add_observations = vec!["second".into()];
        assert_eq!(
            read_modify_write(&store, &replace).await.unwrap(),
            EntityMutationOutcome::Created
        );
        let entity = store.get_entity("x", &project).await.unwrap().unwrap();
        assert_eq!(entity.entity_type.0, "other");
        assert!(entity.tags.is_empty());
        assert_eq!(observations(&store, &project, "x").await, ["second"]);
    }

    #[tokio::test]
    async fn update_of_a_missing_entity_is_not_found() {
        let store = MemoryStorage::new();
        let project = ProjectId::new();
        let mut update = EntityMutation::update(project.clone(), "absent");
        update.add_observations = vec!["a fact".into()];
        assert_eq!(
            read_modify_write(&store, &update).await.unwrap(),
            EntityMutationOutcome::NotFound
        );
        assert!(store
            .get_entity("absent", &project)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn update_applies_each_change_and_lists_it() {
        let store = MemoryStorage::new();
        let project = ProjectId::new();
        let mut create = EntityMutation::create(project.clone(), "x", "note", false);
        create.add_tags = vec!["keep".into(), "drop".into()];
        read_modify_write(&store, &create).await.unwrap();

        let update = EntityMutation {
            add_observations: vec!["one".into(), "two".into()],
            add_tags: vec!["new".into()],
            remove_tags: vec!["drop".into(), "absent".into()],
            set_type: Some("final".into()),
            ..EntityMutation::update(project.clone(), "x")
        };
        assert_eq!(
            read_modify_write(&store, &update).await.unwrap(),
            EntityMutationOutcome::Updated {
                changes: vec![
                    "added observation: one".into(),
                    "added observation: two".into(),
                    "added tag: new".into(),
                    "removed tag: drop".into(),
                    "set type: final".into(),
                ],
                missing_tags: vec!["absent".into()],
            }
        );

        let entity = store.get_entity("x", &project).await.unwrap().unwrap();
        assert_eq!(entity.entity_type.0, "final");
        assert_eq!(entity.tags, ["keep", "new"]);
        assert_eq!(observations(&store, &project, "x").await, ["one", "two"]);
    }

    #[tokio::test]
    async fn update_removes_observations_by_their_content() {
        let store = MemoryStorage::new();
        let project = ProjectId::new();
        let mut create = EntityMutation::create(project.clone(), "x", "note", false);
        create.add_observations = vec!["keep".into(), "drop".into(), "drop".into()];
        read_modify_write(&store, &create).await.unwrap();

        let update = EntityMutation {
            remove_observations: vec!["drop".into(), "absent".into()],
            ..EntityMutation::update(project.clone(), "x")
        };
        assert_eq!(
            read_modify_write(&store, &update).await.unwrap(),
            EntityMutationOutcome::Updated {
                changes: vec!["removed observation: drop".into()],
                missing_tags: vec![],
            }
        );
        assert_eq!(observations(&store, &project, "x").await, ["keep"]);

        // A request from a client that does not know the field has no such key.
        let json = serde_json::to_value(EntityMutation::update(project, "x")).unwrap();
        assert!(json.get("remove_observations").is_none());
    }

    #[tokio::test]
    async fn update_with_no_change_does_not_save() {
        let store = MemoryStorage::new();
        let project = ProjectId::new();
        read_modify_write(
            &store,
            &EntityMutation::create(project.clone(), "x", "note", false),
        )
        .await
        .unwrap();
        let before = store.get_entity("x", &project).await.unwrap().unwrap();

        let update = EntityMutation {
            remove_tags: vec!["absent".into()],
            ..EntityMutation::update(project.clone(), "x")
        };
        assert_eq!(
            read_modify_write(&store, &update).await.unwrap(),
            EntityMutationOutcome::Updated {
                changes: vec![],
                missing_tags: vec!["absent".into()],
            }
        );
        let after = store.get_entity("x", &project).await.unwrap().unwrap();
        assert_eq!(after.updated_at, before.updated_at);
    }

    /// The JSON of the RPC. A client and a daemon of different versions read it.
    #[test]
    fn wire_format_is_stable() {
        let mutation = EntityMutation::create(ProjectId::new(), "x", "note", true);
        let json = serde_json::to_value(&mutation).unwrap();
        assert_eq!(json["name"], "x");
        assert_eq!(json["create"]["entity_type"], "note");
        assert_eq!(json["create"]["replace"], true);
        assert!(json.get("set_type").is_none());

        // A request with only the necessary fields.
        let minimal: EntityMutation = serde_json::from_value(serde_json::json!({
            "project_id": mutation.project_id,
            "name": "x"
        }))
        .unwrap();
        assert!(minimal.create.is_none());
        assert!(minimal.add_observations.is_empty());

        for (outcome, text) in [
            (EntityMutationOutcome::Created, r#"{"outcome":"created"}"#),
            (
                EntityMutationOutcome::AlreadyExists,
                r#"{"outcome":"already_exists"}"#,
            ),
            (
                EntityMutationOutcome::NotFound,
                r#"{"outcome":"not_found"}"#,
            ),
            (
                EntityMutationOutcome::Updated {
                    changes: vec!["added tag: t".into()],
                    missing_tags: vec![],
                },
                r#"{"outcome":"updated","changes":["added tag: t"],"missing_tags":[]}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&outcome).unwrap(), text);
            let back: EntityMutationOutcome = serde_json::from_str(text).unwrap();
            assert_eq!(back, outcome);
        }
        let short: EntityMutationOutcome =
            serde_json::from_str(r#"{"outcome":"updated"}"#).unwrap();
        assert_eq!(
            short,
            EntityMutationOutcome::Updated {
                changes: vec![],
                missing_tags: vec![]
            }
        );
    }
}
