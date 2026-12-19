//! Storage backend trait definitions

use crate::error::StorageResult;
use crate::mutation::{EntityMutation, EntityMutationOutcome};
use async_trait::async_trait;
use parsnip_core::{Entity, Graph, Project, ProjectId, Relation};

/// Trait for storage backend implementations
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Initialize the storage (create tables, etc.)
    async fn initialize(&self) -> StorageResult<()>;

    /// Close the storage connection
    async fn close(&self) -> StorageResult<()>;

    /// Health check
    async fn health_check(&self) -> StorageResult<bool>;

    // ─────────────────────────────────────────────────────────────────────────
    // Entity Operations
    // ─────────────────────────────────────────────────────────────────────────

    /// Save an entity
    async fn save_entity(&self, entity: &Entity) -> StorageResult<()>;

    /// Get an entity by name and project
    async fn get_entity(&self, name: &str, project_id: &ProjectId)
        -> StorageResult<Option<Entity>>;

    /// Get all entities for a project
    async fn get_all_entities(&self, project_id: &ProjectId) -> StorageResult<Vec<Entity>>;

    /// Get all entities across all projects
    async fn get_all_entities_all_projects(&self) -> StorageResult<Vec<Entity>>;

    /// Delete an entity
    async fn delete_entity(&self, name: &str, project_id: &ProjectId) -> StorageResult<()>;

    /// Change one entity in one step: read it, apply the mutation, save it.
    ///
    /// Use this in place of `get_entity` followed by `save_entity`. Through a daemon the
    /// two calls of two clients can mix, and one change is lost.
    ///
    /// The default is a plain read, change and save with no lock. That is correct for a
    /// process that is the only user of its database. The storage RPC dispatcher calls it
    /// under a lock, and `RemoteStorage` sends it to the daemon as one request
    /// (`storage/mutate_entity`) when the daemon has that method.
    async fn mutate_entity(
        &self,
        mutation: &EntityMutation,
    ) -> StorageResult<EntityMutationOutcome> {
        crate::mutation::read_modify_write(self, mutation).await
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Relation Operations
    // ─────────────────────────────────────────────────────────────────────────

    /// Save a relation
    async fn save_relation(&self, relation: &Relation) -> StorageResult<()>;

    /// Get relations for an entity
    async fn get_relations_for_entity(
        &self,
        entity_name: &str,
        project_id: &ProjectId,
    ) -> StorageResult<Vec<Relation>>;

    /// Get all relations for a project
    async fn get_all_relations(&self, project_id: &ProjectId) -> StorageResult<Vec<Relation>>;

    /// Get all relations across all projects
    async fn get_all_relations_all_projects(&self) -> StorageResult<Vec<Relation>>;

    /// Get relations for an entity regardless of which project it's in
    /// Searches all relations where from_name or to_name matches
    async fn get_relations_for_entity_global(
        &self,
        entity_name: &str,
    ) -> StorageResult<Vec<Relation>>;

    /// Delete a relation
    async fn delete_relation(
        &self,
        from: &str,
        to: &str,
        relation_type: &str,
        project_id: &ProjectId,
    ) -> StorageResult<()>;

    /// Delete all relations involving an entity
    async fn delete_relations_for_entity(
        &self,
        entity_name: &str,
        project_id: &ProjectId,
    ) -> StorageResult<()>;

    // ─────────────────────────────────────────────────────────────────────────
    // Project Operations
    // ─────────────────────────────────────────────────────────────────────────

    /// Save a project
    async fn save_project(&self, project: &Project) -> StorageResult<()>;

    /// Get a project by name
    async fn get_project(&self, name: &str) -> StorageResult<Option<Project>>;

    /// Get a project by ID
    async fn get_project_by_id(&self, id: &ProjectId) -> StorageResult<Option<Project>>;

    /// Get all projects
    async fn get_all_projects(&self) -> StorageResult<Vec<Project>>;

    /// Delete a project and all its data
    async fn delete_project(&self, name: &str) -> StorageResult<()>;

    /// Resolve a project by name, creating it if absent.
    ///
    /// The default is a plain get-then-create. That is only safe for a single caller:
    /// two concurrent callers can both see no project and each mint a different
    /// `ProjectId`, and since entity keys embed that id, the loser's entities become
    /// unreachable. Shared callers must serialize it (the storage RPC dispatcher holds a
    /// lock around it) or delegate it to whoever does (`RemoteStorage` makes one atomic
    /// server-side call).
    async fn get_or_create_project(&self, name: &str) -> StorageResult<Project> {
        if let Some(existing) = self.get_project(name).await? {
            return Ok(existing);
        }
        let project = Project::new(name);
        self.save_project(&project).await?;
        tracing::debug!(project = name, id = %project.id, "created project");
        Ok(project)
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Bulk Operations
    // ─────────────────────────────────────────────────────────────────────────

    /// Load entire graph for a project
    async fn load_graph(&self, project_id: &ProjectId) -> StorageResult<Graph> {
        let entities = self.get_all_entities(project_id).await?;
        let relations = self.get_all_relations(project_id).await?;
        Ok(Graph {
            entities,
            relations,
        })
    }

    /// Save entire graph for a project (replaces existing)
    async fn save_graph(&self, graph: &Graph, project_id: &ProjectId) -> StorageResult<()>;

    /// Batch save entities (should use transaction for efficiency)
    /// Default implementation calls save_entity for each
    async fn save_entities_batch(&self, entities: &[Entity]) -> StorageResult<()> {
        for entity in entities {
            self.save_entity(entity).await?;
        }
        Ok(())
    }

    /// Batch save relations (should use transaction for efficiency)
    /// Default implementation calls save_relation for each
    async fn save_relations_batch(&self, relations: &[Relation]) -> StorageResult<()> {
        for relation in relations {
            self.save_relation(relation).await?;
        }
        Ok(())
    }
}
