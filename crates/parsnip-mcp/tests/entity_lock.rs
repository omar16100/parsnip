//! Each write of an entity in the daemon is one step under one lock.
//!
//! `storage/mutate_entity` reads an entity, changes it and saves it under a lock of the
//! storage dispatcher. A different write of the same entity that does not take the lock
//! can go between the read and the save: a delete was undone by the save of a mutation,
//! and the MCP tool `add_observations` (its own read and save) lost observations when it
//! ran in parallel with mutations.
//!
//! The backend of these tests is slow after it reads an entity, so a read, change and save
//! with no lock always mixes with a parallel write. The requests go to the MCP server as
//! JSON-RPC, as the HTTP transport sends them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use parsnip_core::{Entity, Graph, Project, ProjectId, Relation};
use parsnip_mcp::transport::JsonRpcRequest;
use parsnip_mcp::McpServer;
use parsnip_storage::memory::MemoryStorage;
use parsnip_storage::{StorageBackend, StorageResult};
use serde_json::{json, Value};

/// The time that the backend waits after a read of an entity.
const READ_DELAY: Duration = Duration::from_millis(15);

/// MemoryStorage that waits after `get_entity`. The value that the caller gets is then
/// old when the caller saves it, unless a lock kept the other writers out.
struct SlowEntityRead(MemoryStorage);

#[async_trait]
impl StorageBackend for SlowEntityRead {
    async fn initialize(&self) -> StorageResult<()> {
        self.0.initialize().await
    }
    async fn close(&self) -> StorageResult<()> {
        self.0.close().await
    }
    async fn health_check(&self) -> StorageResult<bool> {
        self.0.health_check().await
    }
    async fn save_entity(&self, entity: &Entity) -> StorageResult<()> {
        self.0.save_entity(entity).await
    }
    async fn get_entity(
        &self,
        name: &str,
        project_id: &ProjectId,
    ) -> StorageResult<Option<Entity>> {
        let found = self.0.get_entity(name, project_id).await;
        tokio::time::sleep(READ_DELAY).await;
        found
    }
    async fn get_all_entities(&self, project_id: &ProjectId) -> StorageResult<Vec<Entity>> {
        self.0.get_all_entities(project_id).await
    }
    async fn get_all_entities_all_projects(&self) -> StorageResult<Vec<Entity>> {
        self.0.get_all_entities_all_projects().await
    }
    async fn delete_entity(&self, name: &str, project_id: &ProjectId) -> StorageResult<()> {
        self.0.delete_entity(name, project_id).await
    }
    async fn save_relation(&self, relation: &Relation) -> StorageResult<()> {
        self.0.save_relation(relation).await
    }
    async fn get_relations_for_entity(
        &self,
        entity_name: &str,
        project_id: &ProjectId,
    ) -> StorageResult<Vec<Relation>> {
        self.0
            .get_relations_for_entity(entity_name, project_id)
            .await
    }
    async fn get_all_relations(&self, project_id: &ProjectId) -> StorageResult<Vec<Relation>> {
        self.0.get_all_relations(project_id).await
    }
    async fn get_all_relations_all_projects(&self) -> StorageResult<Vec<Relation>> {
        self.0.get_all_relations_all_projects().await
    }
    async fn get_relations_for_entity_global(
        &self,
        entity_name: &str,
    ) -> StorageResult<Vec<Relation>> {
        self.0.get_relations_for_entity_global(entity_name).await
    }
    async fn delete_relation(
        &self,
        from: &str,
        to: &str,
        relation_type: &str,
        project_id: &ProjectId,
    ) -> StorageResult<()> {
        self.0
            .delete_relation(from, to, relation_type, project_id)
            .await
    }
    async fn delete_relations_for_entity(
        &self,
        entity_name: &str,
        project_id: &ProjectId,
    ) -> StorageResult<()> {
        self.0
            .delete_relations_for_entity(entity_name, project_id)
            .await
    }
    async fn save_project(&self, project: &Project) -> StorageResult<()> {
        self.0.save_project(project).await
    }
    async fn get_project(&self, name: &str) -> StorageResult<Option<Project>> {
        self.0.get_project(name).await
    }
    async fn get_project_by_id(&self, id: &ProjectId) -> StorageResult<Option<Project>> {
        self.0.get_project_by_id(id).await
    }
    async fn get_all_projects(&self) -> StorageResult<Vec<Project>> {
        self.0.get_all_projects().await
    }
    async fn delete_project(&self, name: &str) -> StorageResult<()> {
        self.0.delete_project(name).await
    }
    async fn save_graph(&self, graph: &Graph, project_id: &ProjectId) -> StorageResult<()> {
        self.0.save_graph(graph, project_id).await
    }
}

/// A server on the slow backend, the backend with no delay for the checks, and the
/// project `default`.
struct Fixture {
    server: Arc<McpServer<dyn StorageBackend>>,
    backend: Arc<SlowEntityRead>,
    project: Project,
}

impl Fixture {
    async fn new() -> Self {
        let backend = Arc::new(SlowEntityRead(MemoryStorage::new()));
        let project = Project::new("default");
        backend.save_project(&project).await.unwrap();
        let storage: Arc<dyn StorageBackend> = backend.clone();
        Self {
            server: Arc::new(McpServer::new(storage)),
            backend,
            project,
        }
    }

    /// Save an entity with no delay.
    async fn seed(&self, name: &str, observations: &[&str], tags: &[&str]) {
        let mut entity = Entity::new(self.project.id.clone(), name, "note");
        for observation in observations {
            entity.add_observation(*observation);
        }
        for tag in tags {
            entity.add_tag(*tag);
        }
        self.backend.0.save_entity(&entity).await.unwrap();
    }

    /// Read an entity with no delay.
    async fn stored(&self, name: &str) -> Option<Entity> {
        self.backend
            .0
            .get_entity(name, &self.project.id)
            .await
            .unwrap()
    }

    async fn observations(&self, name: &str) -> Vec<String> {
        let mut list: Vec<String> = self
            .stored(name)
            .await
            .expect("the entity is there")
            .observations
            .iter()
            .map(|o| o.content.clone())
            .collect();
        list.sort();
        list
    }

    /// Send one JSON-RPC request. Give the result, or panic for a JSON-RPC error.
    async fn call(&self, method: &str, params: Value) -> Value {
        call(&self.server, method, params).await
    }

    /// A request in a task, so that it runs at the same time as other requests.
    fn spawn(&self, method: &'static str, params: Value) -> tokio::task::JoinHandle<Value> {
        let server = self.server.clone();
        tokio::spawn(async move { call(&server, method, params).await })
    }

    fn mutation(&self, name: &str, fields: Value) -> Value {
        let mut params = json!({"project_id": self.project.id, "name": name});
        for (key, value) in fields.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    }
}

async fn call(server: &McpServer<dyn StorageBackend>, method: &str, params: Value) -> Value {
    let request: JsonRpcRequest = serde_json::from_value(json!({
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }))
    .unwrap();
    let response = serde_json::to_value(server.handle_request_public(request).await).unwrap();
    assert!(
        response.get("error").is_none_or(|e| e.is_null()),
        "{method} failed: {response}"
    );
    response["result"].clone()
}

/// The parameters of an MCP tool call.
fn tool(name: &str, arguments: Value) -> Value {
    json!({"name": name, "arguments": arguments})
}

/// The text of an MCP tool result that is not an error.
fn tool_text(result: &Value) -> String {
    assert!(result.get("isError").is_none(), "tool error: {result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

async fn join_all(handles: Vec<tokio::task::JoinHandle<Value>>) -> Vec<Value> {
    let mut results = Vec::new();
    for handle in handles {
        results.push(handle.await.unwrap());
    }
    results
}

/// 40 `storage/mutate_entity` calls in parallel with 40 MCP `add_observations` calls kept
/// 38 of 40 and 20 of 40 observations: the tool did its own read and save with no lock.
#[tokio::test]
async fn mutations_and_mcp_add_observations_keep_each_observation() {
    let fixture = Fixture::new().await;
    fixture.seed("target", &[], &[]).await;

    let mut handles = Vec::new();
    for i in 0..12 {
        handles.push(fixture.spawn(
            "storage/mutate_entity",
            fixture.mutation(
                "target",
                json!({"add_observations": [format!("rpc {i:02}")]}),
            ),
        ));
        handles.push(fixture.spawn(
            "tools/call",
            tool(
                "add_observations",
                json!({"observations": [
                    {"entityName": "target", "observations": [format!("mcp {i:02}")]}
                ]}),
            ),
        ));
    }
    for result in join_all(handles).await {
        if result.get("content").is_some() {
            tool_text(&result);
        } else {
            assert_eq!(result["outcome"], "updated", "{result}");
        }
    }

    let mut expected: Vec<String> = (0..12)
        .flat_map(|i| [format!("mcp {i:02}"), format!("rpc {i:02}")])
        .collect();
    expected.sort();
    assert_eq!(fixture.observations("target").await, expected);
}

#[tokio::test]
async fn mcp_tools_that_change_an_entity_keep_each_change() {
    let fixture = Fixture::new().await;
    let old_tags: Vec<String> = (0..6).map(|i| format!("old{i}")).collect();
    let old_observations: Vec<String> = (0..6).map(|i| format!("old fact {i}")).collect();
    fixture
        .seed(
            "target",
            &old_observations
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            &old_tags.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .await;

    // At the same time: add 6 tags, remove 6 tags, add 6 observations, delete 6
    // observations. Each tool call is one change of the same entity.
    let mut handles = Vec::new();
    for i in 0..6 {
        handles.push(fixture.spawn(
            "tools/call",
            tool(
                "add_tags",
                json!({"updates": [{"entityName": "target", "tags": [format!("new{i}")]}]}),
            ),
        ));
        handles.push(fixture.spawn(
            "tools/call",
            tool(
                "remove_tags",
                json!({"updates": [{"entityName": "target", "tags": [format!("old{i}")]}]}),
            ),
        ));
        handles.push(fixture.spawn(
            "tools/call",
            tool(
                "add_observations",
                json!({"observations": [
                    {"entityName": "target", "observations": [format!("new fact {i}")]}
                ]}),
            ),
        ));
        handles.push(fixture.spawn(
            "tools/call",
            tool(
                "delete_observations",
                json!({"deletions": [
                    {"entityName": "target", "observations": [format!("old fact {i}")]}
                ]}),
            ),
        ));
    }
    for result in join_all(handles).await {
        tool_text(&result);
    }

    let entity = fixture.stored("target").await.unwrap();
    let mut tags = entity.tags.clone();
    tags.sort();
    let expected_tags: Vec<String> = (0..6).map(|i| format!("new{i}")).collect();
    assert_eq!(tags, expected_tags);
    let expected_observations: Vec<String> = (0..6).map(|i| format!("new fact {i}")).collect();
    assert_eq!(fixture.observations("target").await, expected_observations);
}

/// A mutation read the entity, a delete removed it, and the save of the mutation put it
/// back: the entity was there after a successful delete.
#[tokio::test]
async fn delete_during_a_mutation_does_not_bring_the_entity_back() {
    for delete_with_the_tool in [false, true] {
        let fixture = Fixture::new().await;
        fixture.seed("victim", &["first"], &[]).await;

        let mutation = fixture.spawn(
            "storage/mutate_entity",
            fixture.mutation("victim", json!({"add_observations": ["late"]})),
        );
        // The mutation is in its read now.
        tokio::time::sleep(READ_DELAY / 3).await;
        if delete_with_the_tool {
            let result = fixture
                .call(
                    "tools/call",
                    tool("delete_entities", json!({"entityNames": ["victim"]})),
                )
                .await;
            tool_text(&result);
        } else {
            fixture
                .call(
                    "storage/delete_entity",
                    json!({"name": "victim", "project_id": fixture.project.id}),
                )
                .await;
        }
        assert_eq!(mutation.await.unwrap()["outcome"], "updated");

        assert!(
            fixture.stored("victim").await.is_none(),
            "the entity is there after its delete (tool: {delete_with_the_tool})"
        );

        // A change of the deleted entity is "not found". It does not make the entity.
        let later = fixture
            .call(
                "storage/mutate_entity",
                fixture.mutation("victim", json!({"add_observations": ["after"]})),
            )
            .await;
        assert_eq!(later["outcome"], "not_found");
        assert!(fixture.stored("victim").await.is_none());
    }
}

/// Each storage method that writes an entity waits for a mutation that runs.
#[tokio::test]
async fn each_entity_write_waits_for_a_running_mutation() {
    let fixture = Fixture::new().await;
    fixture.seed("busy", &[], &[]).await;
    let other = Entity::new(fixture.project.id.clone(), "other", "note");

    let writes: Vec<(&'static str, Value)> = vec![
        ("storage/save_entity", json!({ "entity": other })),
        (
            "storage/save_entities_batch",
            json!({ "entities": [other] }),
        ),
        (
            "storage/save_graph",
            json!({"project_id": fixture.project.id, "entities": [other], "relations": []}),
        ),
        (
            "storage/delete_entity",
            json!({"name": "other", "project_id": fixture.project.id}),
        ),
        ("storage/delete_project", json!({"name": "no_such_project"})),
    ];

    for (method, params) in writes {
        let mutation_done = Arc::new(AtomicBool::new(false));
        let mutation = {
            let server = fixture.server.clone();
            let params = fixture.mutation("busy", json!({"add_tags": [method]}));
            let done = mutation_done.clone();
            tokio::spawn(async move {
                call(&server, "storage/mutate_entity", params).await;
                done.store(true, Ordering::SeqCst);
            })
        };
        // The mutation holds the lock and is in its read now.
        tokio::time::sleep(READ_DELAY / 3).await;
        assert!(!mutation_done.load(Ordering::SeqCst));

        fixture.call(method, params).await;
        assert!(
            mutation_done.load(Ordering::SeqCst),
            "{method} did not wait for the mutation that ran"
        );
        mutation.await.unwrap();
    }
}

/// The MCP tool `create_entities` replaces an entity that has the same name, as before.
/// It takes the lock, so a mutation that runs cannot put the old entity back.
#[tokio::test]
async fn mcp_create_entities_replaces_under_the_lock() {
    let fixture = Fixture::new().await;
    fixture.seed("x", &["old fact"], &["old"]).await;

    let mutation = fixture.spawn(
        "storage/mutate_entity",
        fixture.mutation("x", json!({"add_observations": ["from the mutation"]})),
    );
    tokio::time::sleep(READ_DELAY / 3).await;
    let created = fixture
        .call(
            "tools/call",
            tool(
                "create_entities",
                json!({"entities": [{
                    "name": "x", "entityType": "fresh", "observations": ["new fact"],
                    "tags": ["new"]
                }]}),
            ),
        )
        .await;
    assert!(tool_text(&created).contains("Created 1 entities"));
    assert_eq!(mutation.await.unwrap()["outcome"], "updated");

    // The create ran after the mutation and replaced all of the entity.
    let entity = fixture.stored("x").await.unwrap();
    assert_eq!(entity.entity_type.0, "fresh");
    assert_eq!(entity.tags, ["new"]);
    assert_eq!(fixture.observations("x").await, ["new fact"]);
}

/// The results of the MCP tools for an entity that is not there do not change.
#[tokio::test]
async fn mcp_tools_report_an_entity_that_is_not_there() {
    let fixture = Fixture::new().await;
    for (name, arguments) in [
        (
            "add_observations",
            json!({"observations": [{"entityName": "absent", "observations": ["a"]}]}),
        ),
        (
            "add_tags",
            json!({"updates": [{"entityName": "absent", "tags": ["t"]}]}),
        ),
        (
            "remove_tags",
            json!({"updates": [{"entityName": "absent", "tags": ["t"]}]}),
        ),
        (
            "delete_observations",
            json!({"deletions": [{"entityName": "absent", "observations": ["a"]}]}),
        ),
    ] {
        let result = fixture.call("tools/call", tool(name, arguments)).await;
        assert_eq!(result["isError"], true, "{name}: {result}");
        assert_eq!(
            result["content"][0]["text"], "Entity not found: absent",
            "{name}"
        );
        assert!(fixture.stored("absent").await.is_none(), "{name}");
    }
}
