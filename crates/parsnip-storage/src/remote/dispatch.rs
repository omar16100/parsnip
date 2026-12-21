//! Server side of the storage RPC: decode a method call and run it against a local backend.
//!
//! Transport-agnostic on purpose. The HTTP envelope lives in `parsnip-mcp`; this module
//! only turns `(method, params)` into a backend call and a JSON result, which lets the
//! whole protocol be tested by looping a client straight into a dispatcher with no
//! sockets involved.

use std::sync::Arc;

use parsnip_core::limits::{
    validate_batch_entities, validate_batch_relations, validate_project_name,
};
use parsnip_core::{Graph, Project, ProjectId};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::protocol::{method, GraphPayload, WireError};
use super::protocol::{
    DeleteEntityParams, DeleteRelationParams, DeleteRelationsForEntityParams, EntitiesParams,
    EntityNameParams, GetEntityParams, GetRelationsForEntityParams, NameParams,
    ProjectIdOnlyParams, ProjectIdParams, RelationsParams, SaveEntityParams, SaveGraphParams,
    SaveProjectParams, SaveRelationParams,
};
use crate::mutation::{EntityMutation, EntityMutationOutcome};
use crate::traits::StorageBackend;

/// Dispatches storage RPC methods against a local backend.
///
/// Owns a lock used only by `get_or_create_project`, which is the one operation that has
/// to be atomic across concurrent clients (see [`Self::get_or_create_project`]).
pub struct StorageDispatcher<S: StorageBackend + ?Sized> {
    backend: Arc<S>,
    project_create_lock: tokio::sync::Mutex<()>,
    /// Held for each write of an entity: the read and the save of a mutation, a save, a
    /// delete, a batch and a graph. Thus no write can go between the read and the save
    /// of a mutation. No method that holds it calls a method that takes it.
    entity_mutation_lock: tokio::sync::Mutex<()>,
}

impl<S: StorageBackend + ?Sized> StorageDispatcher<S> {
    pub fn new(backend: Arc<S>) -> Self {
        Self {
            backend,
            project_create_lock: tokio::sync::Mutex::new(()),
            entity_mutation_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// True if this method belongs to the storage RPC surface.
    pub fn handles(method: &str) -> bool {
        method.starts_with("storage/")
    }

    /// Resolve a project by name, creating it if absent, without racing.
    ///
    /// Run concurrently by two clients against one daemon, a plain get-then-create lets
    /// both observe `None`, both mint a different `ProjectId`, and both save. The last
    /// write wins the name while the loser's entities stay keyed under an id no name
    /// resolves to, so they silently disappear. Holding a lock across the pair closes
    /// that window.
    ///
    /// Public so the MCP tool surface in the same process resolves projects through the
    /// same lock as storage RPC clients; a second, unlocked path would reopen the race.
    /// When the backend is itself remote (an MCP proxy), its override delegates to the
    /// daemon's atomic call, so the lock here only has to cover this process.
    ///
    /// The name check is only for a project that this call makes. An old project with a
    /// name that is not valid now is found and returned, so that it stays usable.
    pub async fn get_or_create_project(&self, name: &str) -> Result<Project, WireError> {
        let _guard = self.project_create_lock.lock().await;
        if let Err(invalid) = validate_project_name(name) {
            return match self.backend.get_project(name).await.map_err(wire)? {
                Some(existing) => Ok(existing),
                None => {
                    tracing::debug!(project = name, %invalid, "refused to create a project");
                    Err(WireError::new("InvalidParams", invalid.to_string()))
                }
            };
        }
        self.backend.get_or_create_project(name).await.map_err(wire)
    }

    /// Change one entity as one step, under the entity lock.
    ///
    /// Public so that the MCP tools in the same process change an entity under the same
    /// lock as the storage RPC clients. A tool that did its own read and save lost
    /// changes when it ran in parallel with `storage/mutate_entity`.
    pub async fn mutate_entity(
        &self,
        mutation: &EntityMutation,
    ) -> Result<EntityMutationOutcome, WireError> {
        let _guard = self.entity_mutation_lock.lock().await;
        self.backend.mutate_entity(mutation).await.map_err(wire)
    }

    /// Delete one entity under the entity lock. Without the lock, the save of a mutation
    /// that read the entity before the delete put the entity back.
    pub async fn delete_entity(&self, name: &str, project_id: &ProjectId) -> Result<(), WireError> {
        let _guard = self.entity_mutation_lock.lock().await;
        self.backend
            .delete_entity(name, project_id)
            .await
            .map_err(wire)
    }

    /// Run one storage RPC call.
    pub async fn dispatch(&self, method: &str, params: Value) -> Result<Value, WireError> {
        let b = &self.backend;

        match method {
            method::HEALTH_CHECK => ok(b.health_check().await.map_err(wire)?),

            // ── Entities ────────────────────────────────────────────────────────────
            method::SAVE_ENTITY => {
                let p: SaveEntityParams = parse(params)?;
                // Under the entity lock: the save cannot go between the read and the save
                // of a mutation. A client that reads an entity and then sends this save
                // (a client older than 0.3.0) can still lose a change of a different
                // client, because its read is a separate request.
                let _guard = self.entity_mutation_lock.lock().await;
                b.save_entity(&p.entity).await.map_err(wire)?;
                ok(())
            }
            method::GET_ENTITY => {
                let p: GetEntityParams = parse(params)?;
                ok(b.get_entity(&p.name, &p.project_id).await.map_err(wire)?)
            }
            method::GET_ALL_ENTITIES => {
                let p: ProjectIdParams = parse(params)?;
                ok(b.get_all_entities(&p.project_id).await.map_err(wire)?)
            }
            method::GET_ALL_ENTITIES_ALL_PROJECTS => {
                ok(b.get_all_entities_all_projects().await.map_err(wire)?)
            }
            method::DELETE_ENTITY => {
                let p: DeleteEntityParams = parse(params)?;
                self.delete_entity(&p.name, &p.project_id).await?;
                ok(())
            }

            method::MUTATE_ENTITY => {
                let mutation: EntityMutation = parse(params)?;
                // One lock for all entity writes of this daemon. Without it two clients
                // each read the same entity and each save their copy, and one change is
                // lost.
                ok(self.mutate_entity(&mutation).await?)
            }

            // ── Relations ───────────────────────────────────────────────────────────
            method::SAVE_RELATION => {
                let p: SaveRelationParams = parse(params)?;
                b.save_relation(&p.relation).await.map_err(wire)?;
                ok(())
            }
            method::GET_RELATIONS_FOR_ENTITY => {
                let p: GetRelationsForEntityParams = parse(params)?;
                ok(b.get_relations_for_entity(&p.entity_name, &p.project_id)
                    .await
                    .map_err(wire)?)
            }
            method::GET_ALL_RELATIONS => {
                let p: ProjectIdParams = parse(params)?;
                ok(b.get_all_relations(&p.project_id).await.map_err(wire)?)
            }
            method::GET_ALL_RELATIONS_ALL_PROJECTS => {
                ok(b.get_all_relations_all_projects().await.map_err(wire)?)
            }
            method::GET_RELATIONS_FOR_ENTITY_GLOBAL => {
                let p: EntityNameParams = parse(params)?;
                ok(b.get_relations_for_entity_global(&p.entity_name)
                    .await
                    .map_err(wire)?)
            }
            method::DELETE_RELATION => {
                let p: DeleteRelationParams = parse(params)?;
                b.delete_relation(&p.from, &p.to, &p.relation_type, &p.project_id)
                    .await
                    .map_err(wire)?;
                ok(())
            }
            method::DELETE_RELATIONS_FOR_ENTITY => {
                let p: DeleteRelationsForEntityParams = parse(params)?;
                b.delete_relations_for_entity(&p.entity_name, &p.project_id)
                    .await
                    .map_err(wire)?;
                ok(())
            }

            // ── Projects ────────────────────────────────────────────────────────────
            method::SAVE_PROJECT => {
                let p: SaveProjectParams = parse(params)?;
                // Under the creation lock, and never rebinding a name to a different id:
                // entity keys embed the id, so rebinding would orphan every entity saved
                // under the old one. Saving the same id again (e.g. a new description) is fine.
                let _guard = self.project_create_lock.lock().await;
                match b.get_project(&p.project.name).await.map_err(wire)? {
                    Some(existing) => {
                        if existing.id != p.project.id {
                            return Err(wire(crate::error::StorageError::DuplicateProject(
                                format!("{} already exists with a different id", p.project.name),
                            )));
                        }
                    }
                    // This save makes the project, so the name gets the check of
                    // `get_or_create_project`. A project that is there has no check: an
                    // old project with an invalid name stays usable.
                    None => {
                        if let Err(invalid) = validate_project_name(&p.project.name) {
                            tracing::debug!(
                                project = %p.project.name,
                                %invalid,
                                "refused to save a new project"
                            );
                            return Err(WireError::new("InvalidParams", invalid.to_string()));
                        }
                    }
                }
                b.save_project(&p.project).await.map_err(wire)?;
                ok(())
            }
            method::GET_PROJECT => {
                let p: NameParams = parse(params)?;
                ok(b.get_project(&p.name).await.map_err(wire)?)
            }
            method::GET_PROJECT_BY_ID => {
                let p: ProjectIdOnlyParams = parse(params)?;
                ok(b.get_project_by_id(&p.id).await.map_err(wire)?)
            }
            method::GET_ALL_PROJECTS => ok(b.get_all_projects().await.map_err(wire)?),
            method::DELETE_PROJECT => {
                let p: NameParams = parse(params)?;
                // The delete of a project deletes its entities, so it is an entity write.
                let _guard = self.entity_mutation_lock.lock().await;
                b.delete_project(&p.name).await.map_err(wire)?;
                ok(())
            }
            method::GET_OR_CREATE_PROJECT => {
                let p: NameParams = parse(params)?;
                ok(self.get_or_create_project(&p.name).await?)
            }

            // ── Bulk ────────────────────────────────────────────────────────────────
            method::LOAD_GRAPH => {
                let p: ProjectIdParams = parse(params)?;
                let graph = b.load_graph(&p.project_id).await.map_err(wire)?;
                ok(GraphPayload {
                    entities: graph.entities,
                    relations: graph.relations,
                })
            }
            method::SAVE_GRAPH => {
                let p: SaveGraphParams = parse(params)?;
                // Bound per-call work; see the note on batch limits below.
                validate_batch(p.graph.entities.len(), p.graph.relations.len())?;
                let graph = Graph {
                    entities: p.graph.entities,
                    relations: p.graph.relations,
                };
                let _guard = self.entity_mutation_lock.lock().await;
                b.save_graph(&graph, &p.project_id).await.map_err(wire)?;
                ok(())
            }
            method::SAVE_ENTITIES_BATCH => {
                let p: EntitiesParams = parse(params)?;
                validate_batch(p.entities.len(), 0)?;
                let _guard = self.entity_mutation_lock.lock().await;
                b.save_entities_batch(&p.entities).await.map_err(wire)?;
                ok(())
            }
            method::SAVE_RELATIONS_BATCH => {
                let p: RelationsParams = parse(params)?;
                validate_batch(0, p.relations.len())?;
                b.save_relations_batch(&p.relations).await.map_err(wire)?;
                ok(())
            }

            // `initialize` and `close` are deliberately not exposed: forwarding `close`
            // would let any client drop the daemon's database handle, and neither has a
            // caller. Clients treat both as local no-ops.
            other => Err(WireError::new(
                "MethodNotFound",
                format!("Unknown storage method: {}", other),
            )),
        }
    }
}

/// Enforce the batch-size limits.
///
/// Deliberately narrower than the MCP tool layer, which also checks entity-name,
/// observation and tag lengths. Those are content rules the local CLI path does not
/// apply either (`ctx.storage.save_entity` is called directly), so enforcing them only
/// here would make remote mode reject data local mode accepts, and split the two
/// behaviours. Batch sizes are different: they bound per-request memory on a shared
/// daemon, so they belong on the server regardless.
fn validate_batch(entities: usize, relations: usize) -> Result<(), WireError> {
    if entities > 0 {
        validate_batch_entities(entities)
            .map_err(|e| WireError::new("InvalidParams", e.to_string()))?;
    }
    if relations > 0 {
        validate_batch_relations(relations)
            .map_err(|e| WireError::new("InvalidParams", e.to_string()))?;
    }
    Ok(())
}

fn parse<T: DeserializeOwned>(params: Value) -> Result<T, WireError> {
    serde_json::from_value(params)
        .map_err(|e| WireError::new("InvalidParams", format!("Invalid parameters: {}", e)))
}

fn ok<T: serde::Serialize>(value: T) -> Result<Value, WireError> {
    serde_json::to_value(value)
        .map_err(|e| WireError::new("Serialization", format!("Failed to encode result: {}", e)))
}

fn wire(e: crate::error::StorageError) -> WireError {
    WireError::from(&e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStorage;

    fn dispatcher() -> StorageDispatcher<MemoryStorage> {
        StorageDispatcher::new(Arc::new(MemoryStorage::new()))
    }

    #[test]
    fn handles_only_storage_methods() {
        assert!(StorageDispatcher::<MemoryStorage>::handles(
            method::GET_ENTITY
        ));
        assert!(!StorageDispatcher::<MemoryStorage>::handles("tools/call"));
        assert!(!StorageDispatcher::<MemoryStorage>::handles("initialize"));
    }

    #[tokio::test]
    async fn unknown_method_is_reported_not_panicked() {
        let d = dispatcher();
        let err = d
            .dispatch("storage/nope", Value::Null)
            .await
            .expect_err("unknown method must error");
        assert_eq!(err.kind, "MethodNotFound");
    }

    #[tokio::test]
    async fn missing_entity_is_null_not_an_error() {
        let d = dispatcher();
        let project = d.get_or_create_project("default").await.unwrap();
        let result = d
            .dispatch(
                method::GET_ENTITY,
                serde_json::json!({"name": "absent", "project_id": project.id}),
            )
            .await
            .expect("get_entity of a missing entity should succeed");
        assert!(result.is_null(), "expected null, got {result}");
    }

    #[tokio::test]
    async fn save_project_refuses_to_rebind_a_name_to_a_new_id() {
        let d = dispatcher();
        let existing = d.get_or_create_project("taken").await.unwrap();

        let impostor = Project::new("taken");
        let err = d
            .dispatch(
                method::SAVE_PROJECT,
                serde_json::json!({ "project": impostor }),
            )
            .await
            .expect_err("a second id for an existing name must be refused");
        assert_eq!(err.kind, "DuplicateProject");

        // Re-saving the same id, e.g. to set a description, still works.
        let described = existing.clone().with_description("now described");
        d.dispatch(
            method::SAVE_PROJECT,
            serde_json::json!({ "project": described }),
        )
        .await
        .expect("same id may be saved again");
    }

    #[tokio::test]
    async fn get_or_create_project_is_idempotent() {
        let d = dispatcher();
        let first = d.get_or_create_project("shared").await.unwrap();
        let second = d.get_or_create_project("shared").await.unwrap();
        assert_eq!(
            first.id, second.id,
            "second call must reuse the existing project id"
        );
    }

    #[tokio::test]
    async fn concurrent_get_or_create_yields_one_project_id() {
        let d = Arc::new(dispatcher());

        let mut handles = Vec::new();
        for _ in 0..8 {
            let d = d.clone();
            handles.push(tokio::spawn(async move {
                d.get_or_create_project("racy").await.unwrap().id
            }));
        }

        let mut ids = Vec::new();
        for h in handles {
            ids.push(h.await.unwrap());
        }

        let first = &ids[0];
        assert!(
            ids.iter().all(|id| id == first),
            "concurrent callers minted different project ids: {ids:?}"
        );
    }

    #[tokio::test]
    async fn oversized_batch_is_rejected() {
        let d = dispatcher();
        let entities: Vec<parsnip_core::Entity> = (0..500)
            .map(|i| {
                parsnip_core::Entity::new(
                    parsnip_core::ProjectId::new(),
                    format!("e{i}"),
                    "test".to_string(),
                )
            })
            .collect();

        let err = d
            .dispatch(
                method::SAVE_ENTITIES_BATCH,
                serde_json::json!({ "entities": entities }),
            )
            .await
            .expect_err("batch over the limit must be rejected");
        assert_eq!(err.kind, "InvalidParams");
    }

    #[tokio::test]
    async fn bad_params_report_invalid_params() {
        let d = dispatcher();
        let err = d
            .dispatch(method::GET_ENTITY, serde_json::json!({"name": "x"}))
            .await
            .expect_err("missing project_id must error");
        assert_eq!(err.kind, "InvalidParams");
    }

    #[tokio::test]
    async fn get_or_create_project_refuses_to_create_an_invalid_name() {
        let d = dispatcher();
        let long_name = "x".repeat(parsnip_core::MAX_PROJECT_NAME_LEN + 1);
        for name in ["", " x", "x ", "\tx", long_name.as_str()] {
            let err = d
                .dispatch(
                    method::GET_OR_CREATE_PROJECT,
                    serde_json::json!({ "name": name }),
                )
                .await
                .expect_err("an invalid project name must not be created");
            assert_eq!(err.kind, "InvalidParams", "{name:?}");
            assert!(
                err.detail.starts_with("Project name"),
                "{name:?}: {}",
                err.detail
            );
        }

        let projects = d
            .dispatch(method::GET_ALL_PROJECTS, Value::Null)
            .await
            .unwrap();
        assert_eq!(projects, serde_json::json!([]), "nothing was created");
    }

    #[tokio::test]
    async fn get_or_create_project_still_finds_an_old_invalid_name() {
        let backend = Arc::new(MemoryStorage::new());
        let old = Project::new(" x");
        backend.save_project(&old).await.unwrap();
        let d = StorageDispatcher::new(backend);

        // The name check is for new projects only. An old project stays usable.
        let found = d.get_or_create_project(" x").await.unwrap();
        assert_eq!(found.id, old.id);

        // Lookup and delete have no name check.
        let looked_up = d
            .dispatch(method::GET_PROJECT, serde_json::json!({ "name": " x" }))
            .await
            .unwrap();
        assert_eq!(looked_up["name"], " x");
        d.dispatch(method::DELETE_PROJECT, serde_json::json!({ "name": " x" }))
            .await
            .unwrap();
        let after = d
            .dispatch(method::GET_PROJECT, serde_json::json!({ "name": " x" }))
            .await
            .unwrap();
        assert!(after.is_null());
    }

    #[tokio::test]
    async fn mutate_entity_gives_its_outcome_as_tagged_json() {
        let d = dispatcher();
        let project = d.get_or_create_project("default").await.unwrap();

        let created = d
            .dispatch(
                method::MUTATE_ENTITY,
                serde_json::json!({
                    "project_id": project.id,
                    "name": "x",
                    "create": {"entity_type": "note"},
                    "add_observations": ["first"],
                }),
            )
            .await
            .unwrap();
        assert_eq!(created, serde_json::json!({"outcome": "created"}));

        let exists = d
            .dispatch(
                method::MUTATE_ENTITY,
                serde_json::json!({
                    "project_id": project.id,
                    "name": "x",
                    "create": {"entity_type": "note"},
                }),
            )
            .await
            .unwrap();
        assert_eq!(exists, serde_json::json!({"outcome": "already_exists"}));

        let updated = d
            .dispatch(
                method::MUTATE_ENTITY,
                serde_json::json!({
                    "project_id": project.id,
                    "name": "x",
                    "add_tags": ["t"],
                    "remove_tags": ["absent"],
                }),
            )
            .await
            .unwrap();
        assert_eq!(
            updated,
            serde_json::json!({
                "outcome": "updated",
                "changes": ["added tag: t"],
                "missing_tags": ["absent"],
            })
        );

        let missing = d
            .dispatch(
                method::MUTATE_ENTITY,
                serde_json::json!({"project_id": project.id, "name": "absent"}),
            )
            .await
            .unwrap();
        assert_eq!(missing, serde_json::json!({"outcome": "not_found"}));

        let err = d
            .dispatch(method::MUTATE_ENTITY, serde_json::json!({"name": "x"}))
            .await
            .expect_err("a mutation with no project id must be refused");
        assert_eq!(err.kind, "InvalidParams");
    }

    /// `storage/save_project` made a project with any name: a client that sends the RPC
    /// directly got `" raw rpc "` into the database.
    #[tokio::test]
    async fn save_project_refuses_a_new_project_with_an_invalid_name() {
        let d = dispatcher();
        let long_name = "x".repeat(parsnip_core::MAX_PROJECT_NAME_LEN + 1);
        for name in ["", " raw rpc ", "x ", "\tx", long_name.as_str()] {
            let err = d
                .dispatch(
                    method::SAVE_PROJECT,
                    serde_json::json!({ "project": Project::new(name) }),
                )
                .await
                .expect_err("a new project with an invalid name must be refused");
            assert_eq!(err.kind, "InvalidParams", "{name:?}");
            assert!(
                err.detail.starts_with("Project name"),
                "{name:?}: {}",
                err.detail
            );
        }
        let projects = d
            .dispatch(method::GET_ALL_PROJECTS, Value::Null)
            .await
            .unwrap();
        assert_eq!(projects, serde_json::json!([]), "nothing was created");

        // A valid name is saved as before.
        d.dispatch(
            method::SAVE_PROJECT,
            serde_json::json!({ "project": Project::new("valid name") }),
        )
        .await
        .expect("a valid new project is saved");
    }

    #[tokio::test]
    async fn save_project_still_saves_an_old_project_with_an_invalid_name() {
        let backend = Arc::new(MemoryStorage::new());
        let old = Project::new(" x");
        backend.save_project(&old).await.unwrap();
        let d = StorageDispatcher::new(backend.clone());

        // The same id with a new description: the project is not new, so no name check.
        let described = old.clone().with_description("an old project");
        d.dispatch(
            method::SAVE_PROJECT,
            serde_json::json!({ "project": described }),
        )
        .await
        .expect("an old project with an invalid name stays usable");
        let stored = backend.get_project(" x").await.unwrap().unwrap();
        assert_eq!(stored.description.as_deref(), Some("an old project"));
    }
}
