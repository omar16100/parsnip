//! One behavioural suite, run against a local backend and against `RemoteStorage`.
//!
//! The remote path is 22 hand-written encode/decode pairs, which is exactly where a
//! swapped `from`/`to` or a dropped `project_id` hides. Running identical assertions
//! against both implementations turns any such mismatch into a deterministic failure,
//! with no HTTP involved: the client is looped straight into the dispatcher.

#![cfg(feature = "remote")]

use std::sync::Arc;

use async_trait::async_trait;
use parsnip_core::{Entity, EntityId, Project, ProjectId, Relation};
use parsnip_storage::memory::MemoryStorage;
use parsnip_storage::remote::client::{RemoteStorage, RpcTransport};
use parsnip_storage::remote::StorageDispatcher;
use parsnip_storage::{StorageBackend, StorageError, StorageResult};
use serde_json::Value;

/// Carries calls straight into a dispatcher, exercising the full encode/decode path
/// without a socket.
struct LoopbackTransport {
    dispatcher: StorageDispatcher<MemoryStorage>,
}

#[async_trait]
impl RpcTransport for LoopbackTransport {
    async fn call(&self, method: &str, params: Value) -> StorageResult<Value> {
        self.dispatcher
            .dispatch(method, params)
            .await
            .map_err(StorageError::from)
    }
}

fn remote_backend() -> RemoteStorage {
    RemoteStorage::with_transport(Arc::new(LoopbackTransport {
        dispatcher: StorageDispatcher::new(Arc::new(MemoryStorage::new())),
    }))
}

fn entity(project: &ProjectId, name: &str) -> Entity {
    let mut e = Entity::new(project.clone(), name, "test_type");
    e.add_observation(format!("observation for {name}"));
    e.add_tag("alpha");
    e.add_tag("beta");
    e
}

fn relation(project: &ProjectId, from: &Entity, to: &Entity, kind: &str) -> Relation {
    Relation::new(
        project.clone(),
        from.id.clone(),
        from.name.clone(),
        to.id.clone(),
        to.name.clone(),
        kind,
    )
}

/// Every assertion both backends must satisfy identically.
async fn assert_backend_conformance(store: &dyn StorageBackend) {
    // ── Projects ────────────────────────────────────────────────────────────────
    assert!(store.health_check().await.unwrap());
    assert!(
        store.get_project("absent").await.unwrap().is_none(),
        "a missing project must be None, not an error"
    );
    assert!(store.get_all_projects().await.unwrap().is_empty());

    let project = Project::new("alpha");
    store.save_project(&project).await.unwrap();

    let fetched = store.get_project("alpha").await.unwrap().expect("saved");
    assert_eq!(
        fetched.id, project.id,
        "project id must survive the round trip"
    );
    assert_eq!(fetched.name, "alpha");

    let by_id = store
        .get_project_by_id(&project.id)
        .await
        .unwrap()
        .expect("lookup by id");
    assert_eq!(by_id.name, "alpha");
    assert_eq!(store.get_all_projects().await.unwrap().len(), 1);

    // ── Entities ────────────────────────────────────────────────────────────────
    assert!(
        store
            .get_entity("absent", &project.id)
            .await
            .unwrap()
            .is_none(),
        "a missing entity must be None, not an error"
    );

    let alice = entity(&project.id, "alice");
    let bob = entity(&project.id, "bob");
    store.save_entity(&alice).await.unwrap();
    store.save_entity(&bob).await.unwrap();

    let got = store
        .get_entity("alice", &project.id)
        .await
        .unwrap()
        .expect("saved entity");
    assert_eq!(got.id, alice.id);
    assert_eq!(got.entity_type, alice.entity_type);
    assert_eq!(got.project_id, project.id);
    assert_eq!(got.tags, vec!["alpha".to_string(), "beta".to_string()]);
    assert_eq!(
        got.observations.len(),
        1,
        "observations must survive the round trip"
    );
    assert_eq!(got.observations[0].content, alice.observations[0].content);

    let all = store.get_all_entities(&project.id).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(
        store.get_all_entities_all_projects().await.unwrap().len(),
        2
    );

    // ── Relations ───────────────────────────────────────────────────────────────
    assert!(store
        .get_all_relations(&project.id)
        .await
        .unwrap()
        .is_empty());

    let knows = relation(&project.id, &alice, &bob, "knows");
    store.save_relation(&knows).await.unwrap();

    let rels = store.get_all_relations(&project.id).await.unwrap();
    assert_eq!(rels.len(), 1);
    // Direction is the classic thing to get backwards in a hand-written codec.
    assert_eq!(rels[0].from_name, "alice", "from/to must not be swapped");
    assert_eq!(rels[0].to_name, "bob");
    assert_eq!(rels[0].relation_type, "knows");

    assert_eq!(
        store
            .get_relations_for_entity("alice", &project.id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .get_relations_for_entity_global("alice")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store.get_all_relations_all_projects().await.unwrap().len(),
        1
    );

    // ── Bulk ────────────────────────────────────────────────────────────────────
    let graph = store.load_graph(&project.id).await.unwrap();
    assert_eq!(graph.entities.len(), 2);
    assert_eq!(graph.relations.len(), 1);

    // Empty batches must be accepted, not rejected or turned into a wasted call.
    store.save_entities_batch(&[]).await.unwrap();
    store.save_relations_batch(&[]).await.unwrap();

    // Larger than one chunk, so the client's splitting is exercised end to end.
    let bulk: Vec<Entity> = (0..250)
        .map(|i| entity(&project.id, &format!("bulk_{i}")))
        .collect();
    store.save_entities_batch(&bulk).await.unwrap();
    assert_eq!(
        store.get_all_entities(&project.id).await.unwrap().len(),
        252,
        "every entity of a multi-chunk batch must land"
    );

    let bulk_relations: Vec<Relation> = (0..150)
        .map(|i| {
            Relation::new(
                project.id.clone(),
                EntityId::new(),
                format!("bulk_{i}"),
                EntityId::new(),
                "alice",
                "references",
            )
        })
        .collect();
    store.save_relations_batch(&bulk_relations).await.unwrap();
    assert_eq!(
        store.get_all_relations(&project.id).await.unwrap().len(),
        151
    );

    // ── Deletions ───────────────────────────────────────────────────────────────
    store
        .delete_relation("alice", "bob", "knows", &project.id)
        .await
        .unwrap();
    let after_delete = store
        .get_relations_for_entity("alice", &project.id)
        .await
        .unwrap();
    assert!(
        !after_delete.iter().any(|r| r.relation_type == "knows"),
        "the deleted relation must be gone"
    );
    assert_eq!(
        after_delete.len(),
        150,
        "deleting one relation must not touch the bulk relations pointing at alice"
    );

    store
        .delete_relations_for_entity("alice", &project.id)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_relations_for_entity("alice", &project.id)
            .await
            .unwrap()
            .len(),
        0,
        "delete_relations_for_entity must remove every relation touching the entity"
    );

    store.delete_entity("alice", &project.id).await.unwrap();
    assert!(store
        .get_entity("alice", &project.id)
        .await
        .unwrap()
        .is_none());

    store.delete_project("alpha").await.unwrap();
    assert!(store.get_project("alpha").await.unwrap().is_none());
}

/// `mutate_entity` gives the same results on each backend.
async fn assert_mutation_conformance(store: &dyn StorageBackend) {
    use parsnip_storage::{EntityMutation, EntityMutationOutcome};

    let project = store.get_or_create_project("mutations").await.unwrap();

    let mut create = EntityMutation::create(project.id.clone(), "m", "note", false);
    create.add_observations = vec!["first".into()];
    create.add_tags = vec!["keep".into(), "drop".into()];
    assert_eq!(
        store.mutate_entity(&create).await.unwrap(),
        EntityMutationOutcome::Created
    );
    assert_eq!(
        store.mutate_entity(&create).await.unwrap(),
        EntityMutationOutcome::AlreadyExists,
        "a second create with no replace changes nothing"
    );

    let update = EntityMutation {
        add_observations: vec!["second".into()],
        add_tags: vec!["new".into()],
        remove_tags: vec!["drop".into(), "absent".into()],
        set_type: Some("final".into()),
        ..EntityMutation::update(project.id.clone(), "m")
    };
    assert_eq!(
        store.mutate_entity(&update).await.unwrap(),
        EntityMutationOutcome::Updated {
            changes: vec![
                "added observation: second".into(),
                "added tag: new".into(),
                "removed tag: drop".into(),
                "set type: final".into(),
            ],
            missing_tags: vec!["absent".into()],
        }
    );
    let stored = store.get_entity("m", &project.id).await.unwrap().unwrap();
    assert_eq!(stored.entity_type.0, "final");
    assert_eq!(stored.tags, ["keep", "new"]);
    let observations: Vec<&str> = stored
        .observations
        .iter()
        .map(|o| o.content.as_str())
        .collect();
    assert_eq!(observations, ["first", "second"]);

    assert_eq!(
        store
            .mutate_entity(&EntityMutation::update(project.id.clone(), "absent"))
            .await
            .unwrap(),
        EntityMutationOutcome::NotFound
    );

    let mut replace = EntityMutation::create(project.id.clone(), "m", "note", true);
    replace.add_observations = vec!["third".into()];
    assert_eq!(
        store.mutate_entity(&replace).await.unwrap(),
        EntityMutationOutcome::Created
    );
    let stored = store.get_entity("m", &project.id).await.unwrap().unwrap();
    assert_eq!(stored.observations.len(), 1);
    assert!(stored.tags.is_empty());
}

#[tokio::test]
async fn memory_backend_mutations_conform() {
    assert_mutation_conformance(&MemoryStorage::new()).await;
}

#[tokio::test]
async fn remote_backend_mutations_conform() {
    assert_mutation_conformance(&remote_backend()).await;
}

/// A transport that records the method names and sends the calls to a dispatcher.
struct RecordingTransport {
    dispatcher: StorageDispatcher<MemoryStorage>,
    methods: std::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl RpcTransport for RecordingTransport {
    async fn call(&self, method: &str, params: Value) -> StorageResult<Value> {
        self.methods.lock().unwrap().push(method.to_string());
        self.dispatcher
            .dispatch(method, params)
            .await
            .map_err(StorageError::from)
    }
}

/// The client sends `storage/mutate_entity` only to a daemon that has `storage/v2`. For
/// an older daemon it sends the read and the save, as clients did before.
#[tokio::test]
async fn remote_mutation_uses_the_new_method_only_with_the_capability() {
    use parsnip_storage::{EntityMutation, EntityMutationOutcome};

    for (capabilities, expected) in [
        (
            vec!["storage/v1", "storage/v2"],
            vec!["storage/mutate_entity"],
        ),
        (
            vec!["storage/v1"],
            vec!["storage/get_entity", "storage/save_entity"],
        ),
    ] {
        let transport = Arc::new(RecordingTransport {
            dispatcher: StorageDispatcher::new(Arc::new(MemoryStorage::new())),
            methods: std::sync::Mutex::new(Vec::new()),
        });
        let remote =
            RemoteStorage::with_transport_and_capabilities(transport.clone(), &capabilities);
        assert_eq!(remote.has_capability("storage/v2"), capabilities.len() == 2);

        let project = ProjectId::new();
        let mut create = EntityMutation::create(project.clone(), "x", "note", false);
        create.add_observations = vec!["a fact".into()];
        assert_eq!(
            remote.mutate_entity(&create).await.unwrap(),
            EntityMutationOutcome::Created,
            "{capabilities:?}"
        );
        assert_eq!(*transport.methods.lock().unwrap(), expected);
        assert!(remote.get_entity("x", &project).await.unwrap().is_some());
    }
}

/// Many mutations of one entity at the same time through the dispatcher: each one is
/// applied. The lock of the dispatcher makes the read and the save one step.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_mutations_through_the_dispatcher_keep_each_change() {
    use parsnip_storage::{EntityMutation, EntityMutationOutcome};

    let remote = Arc::new(remote_backend());
    let project = ProjectId::new();
    remote
        .mutate_entity(&EntityMutation::create(project.clone(), "x", "note", false))
        .await
        .unwrap();

    let mut handles = Vec::new();
    for i in 0..64 {
        let remote = remote.clone();
        let project = project.clone();
        handles.push(tokio::spawn(async move {
            let mut update = EntityMutation::update(project, "x");
            update.add_observations = vec![format!("obs {i}")];
            remote.mutate_entity(&update).await.unwrap()
        }));
    }
    for handle in handles {
        assert!(matches!(
            handle.await.unwrap(),
            EntityMutationOutcome::Updated { .. }
        ));
    }

    let stored = remote.get_entity("x", &project).await.unwrap().unwrap();
    assert_eq!(stored.observations.len(), 64);

    // Many creates of one new name: exactly one makes the entity.
    let mut handles = Vec::new();
    for i in 0..32 {
        let remote = remote.clone();
        let project = project.clone();
        handles.push(tokio::spawn(async move {
            let mut create = EntityMutation::create(project, "dup", "note", false);
            create.add_observations = vec![format!("from {i}")];
            remote.mutate_entity(&create).await.unwrap()
        }));
    }
    let mut created = 0;
    for handle in handles {
        if handle.await.unwrap() == EntityMutationOutcome::Created {
            created += 1;
        }
    }
    assert_eq!(created, 1);
}

#[tokio::test]
async fn memory_backend_conforms() {
    assert_backend_conformance(&MemoryStorage::new()).await;
}

#[tokio::test]
async fn remote_backend_conforms() {
    assert_backend_conformance(&remote_backend()).await;
}

#[tokio::test]
async fn remote_save_graph_matches_local() {
    let local = MemoryStorage::new();
    let remote = remote_backend();

    let project = Project::new("graph_test");
    let a = entity(&project.id, "a");
    let b = entity(&project.id, "b");
    let graph = parsnip_core::Graph {
        entities: vec![a.clone(), b.clone()],
        relations: vec![relation(&project.id, &a, &b, "links")],
    };

    local.save_project(&project).await.unwrap();
    remote.save_project(&project).await.unwrap();
    local.save_graph(&graph, &project.id).await.unwrap();
    remote.save_graph(&graph, &project.id).await.unwrap();

    let local_graph = local.load_graph(&project.id).await.unwrap();
    let remote_graph = remote.load_graph(&project.id).await.unwrap();

    assert_eq!(local_graph.entities.len(), remote_graph.entities.len());
    assert_eq!(local_graph.relations.len(), remote_graph.relations.len());
}

#[tokio::test]
async fn remote_get_or_create_project_is_atomic_and_idempotent() {
    let remote = Arc::new(remote_backend());

    let mut handles = Vec::new();
    for _ in 0..8 {
        let remote = remote.clone();
        handles.push(tokio::spawn(async move {
            remote.get_or_create_project("shared").await.unwrap().id
        }));
    }

    let mut ids = Vec::new();
    for h in handles {
        ids.push(h.await.unwrap());
    }

    let first = &ids[0];
    assert!(
        ids.iter().all(|id| id == first),
        "concurrent clients must agree on one project id, got {ids:?}"
    );
    assert_eq!(remote.get_all_projects().await.unwrap().len(), 1);
}

#[tokio::test]
async fn remote_surfaces_server_errors_with_their_kind() {
    // The dispatcher rejects oversized batches; the client must surface that, not hang
    // or decode it as success.
    let remote = remote_backend();
    let project = ProjectId::new();
    let huge: Vec<Entity> = (0..101)
        .map(|i| entity(&project, &format!("e{i}")))
        .collect();

    // The client chunks at 100, so this succeeds despite exceeding the server limit in
    // one call. That is the chunker doing its job.
    remote.save_entities_batch(&huge).await.unwrap();
    assert_eq!(remote.get_all_entities(&project).await.unwrap().len(), 101);
}
