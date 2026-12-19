//! Contract tests: a real axum router, real HTTP, and the real `RemoteStorage` client.
//!
//! The loopback conformance suite in `parsnip-storage` proves the codec is symmetric, but
//! it never touches the HTTP envelope. The client redeclares that envelope (depending on
//! `parsnip-mcp` from `parsnip-storage` would be circular), so these tests are what catch
//! the two declarations drifting apart, along with auth, status-code and body-limit
//! behaviour that only exists over a socket.

#![cfg(feature = "sse")]

use std::sync::Arc;

use parsnip_core::{Entity, Project, ProjectId};
use parsnip_mcp::sse::create_sse_router;
use parsnip_mcp::McpServer;
use parsnip_storage::memory::MemoryStorage;
use parsnip_storage::remote::client::RemoteStorage;
use parsnip_storage::StorageBackend;

/// Boot a daemon on an ephemeral port and return its base URL.
///
/// Built over `Arc<dyn StorageBackend>` on purpose: that is the shape the CLI uses once
/// storage is chosen at runtime, and it is what the `?Sized` bounds exist for.
async fn spawn_daemon(auth_token: Option<String>) -> (String, Arc<dyn StorageBackend>) {
    let backend: Arc<dyn StorageBackend> = Arc::new(MemoryStorage::new());
    let server = Arc::new(McpServer::new(backend.clone()));
    let router = create_sse_router(server, auth_token);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");

    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    // Wait for the listener to start answering before handing the URL out.
    let base = format!("http://{addr}");
    let health = format!("{base}/health");
    for _ in 0..50 {
        if reqwest::get(&health).await.is_ok() {
            return (base, backend);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("daemon did not become healthy");
}

#[tokio::test]
async fn health_reports_capabilities_without_auth() {
    let (base, _) = spawn_daemon(Some("secret".into())).await;

    let body: serde_json::Value = reqwest::get(format!("{base}/health"))
        .await
        .expect("health is reachable without a token")
        .json()
        .await
        .expect("health returns JSON");

    assert_eq!(body["status"], "ok");
    let caps: Vec<&str> = body["capabilities"]
        .as_array()
        .expect("capabilities array")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(caps.contains(&"storage/v1"), "got {caps:?}");
}

#[tokio::test]
async fn round_trip_over_real_http() {
    let (base, _) = spawn_daemon(None).await;
    let remote = RemoteStorage::connect(&base, None)
        .await
        .expect("connect to daemon");

    assert!(remote.health_check().await.unwrap());

    let project = remote.get_or_create_project("contract").await.unwrap();
    let mut entity = Entity::new(project.id.clone(), "widget", "thing");
    entity.add_observation("made of atoms");
    entity.add_tag("physical");
    remote.save_entity(&entity).await.unwrap();

    let fetched = remote
        .get_entity("widget", &project.id)
        .await
        .unwrap()
        .expect("entity round-trips over HTTP");
    assert_eq!(fetched.name, "widget");
    assert_eq!(fetched.observations.len(), 1);
    assert_eq!(fetched.tags, vec!["physical".to_string()]);

    // A miss must decode as None rather than as an error.
    assert!(remote
        .get_entity("absent", &project.id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn wrong_token_is_rejected_with_a_useful_message() {
    let (base, _) = spawn_daemon(Some("correct-token".into())).await;

    let remote = RemoteStorage::connect(&base, Some("wrong-token".into()))
        .await
        .expect("connect succeeds: /health is deliberately unauthenticated");

    let err = remote
        .health_check()
        .await
        .expect_err("an authenticated call must fail with the wrong token");
    let msg = err.to_string();
    assert!(
        msg.contains("token"),
        "error should point at the token, got: {msg}"
    );
}

#[tokio::test]
async fn correct_token_is_accepted() {
    let (base, _) = spawn_daemon(Some("correct-token".into())).await;
    let remote = RemoteStorage::connect(&base, Some("correct-token".into()))
        .await
        .unwrap();
    assert!(remote.health_check().await.unwrap());
}

#[tokio::test]
async fn storage_errors_keep_their_kind_across_the_wire() {
    let (base, _) = spawn_daemon(None).await;

    // Posted raw so it bypasses the client's chunker and trips the server-side batch
    // limit, which is the point: the failure must come back with a structured kind, not
    // just prose, or the client cannot rebuild a real StorageError.
    let project = ProjectId::new();
    let entities: Vec<Entity> = (0..101)
        .map(|i| Entity::new(project.clone(), format!("e{i}"), "thing"))
        .collect();

    let response: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/message"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "storage/save_entities_batch",
            "params": { "entities": entities }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(response["error"]["data"]["kind"], "InvalidParams");
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("too many"),
        "message should say what was wrong, got {}",
        response["error"]["message"]
    );
}

#[tokio::test]
async fn missing_rows_decode_as_none_not_errors() {
    let (base, _) = spawn_daemon(None).await;
    let remote = RemoteStorage::connect(&base, None).await.unwrap();

    assert!(remote
        .get_project_by_id(&ProjectId::new())
        .await
        .expect("a lookup miss is not an error")
        .is_none());
    assert!(remote.get_project("nope").await.unwrap().is_none());
}

#[tokio::test]
async fn large_batch_passes_the_raised_body_limit() {
    let (base, _) = spawn_daemon(None).await;
    let remote = RemoteStorage::connect(&base, None).await.unwrap();

    let project = remote.get_or_create_project("bulk").await.unwrap();

    // ~5MB of entities: over the old 1MB limit and over axum's 2MB default, so this
    // fails unless both limits were raised. The client chunks, which is also exercised.
    let blob = "x".repeat(50 * 1024);
    let entities: Vec<Entity> = (0..100)
        .map(|i| {
            let mut e = Entity::new(project.id.clone(), format!("bulk_{i}"), "thing");
            e.add_observation(blob.clone());
            e
        })
        .collect();

    remote.save_entities_batch(&entities).await.unwrap();
    assert_eq!(
        remote.get_all_entities(&project.id).await.unwrap().len(),
        100
    );
}

#[tokio::test]
async fn mcp_tools_still_work_alongside_the_storage_rpc() {
    let (base, _) = spawn_daemon(None).await;

    // The storage RPC must not have displaced the MCP surface; both share /message.
    let response: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/message"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let tools = response["result"]["tools"]
        .as_array()
        .expect("tools/list still returns tools");
    assert!(!tools.is_empty());
}

#[tokio::test]
async fn unknown_storage_method_reports_a_version_skew_message() {
    let (base, _) = spawn_daemon(None).await;

    let response: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/message"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "storage/does_not_exist",
            "params": {}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(
        response["error"]["data"]["kind"], "MethodNotFound",
        "the structured kind is what lets the client explain version skew"
    );
}

#[tokio::test]
async fn local_and_remote_agree_on_the_same_backend() {
    // One backend, reached directly and through HTTP: the two views must not diverge.
    let (base, backend) = spawn_daemon(None).await;
    let remote = RemoteStorage::connect(&base, None).await.unwrap();

    let project = Project::new("shared");
    backend.save_project(&project).await.unwrap();

    let via_remote = remote
        .get_project("shared")
        .await
        .unwrap()
        .expect("a project written locally is visible remotely");
    assert_eq!(via_remote.id, project.id);

    let mut entity = Entity::new(project.id.clone(), "written_remotely", "thing");
    entity.add_observation("via HTTP");
    remote.save_entity(&entity).await.unwrap();

    let via_local = backend
        .get_entity("written_remotely", &project.id)
        .await
        .unwrap()
        .expect("an entity written remotely is visible locally");
    assert_eq!(via_local.observations.len(), 1);
}

/// A tokenless daemon is reachable by a web page through DNS rebinding, under the page's
/// own hostname. It must only answer loopback hostnames.
#[tokio::test]
async fn tokenless_daemon_rejects_foreign_host_headers() {
    let (base, _) = spawn_daemon(None).await;
    let ping = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let client = reqwest::Client::new();

    let foreign = client
        .post(format!("{base}/message"))
        .header(reqwest::header::HOST, "rebind.example:8787")
        .json(&ping)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), reqwest::StatusCode::FORBIDDEN);

    let loopback = client
        .post(format!("{base}/message"))
        .json(&ping)
        .send()
        .await
        .unwrap();
    assert!(loopback.status().is_success(), "{}", loopback.status());

    // With a token the Host check is not needed: a rebinding page does not have it.
    let (base, _) = spawn_daemon(Some("t0ken".into())).await;
    let with_token = client
        .post(format!("{base}/message"))
        .header(reqwest::header::HOST, "daemon.example:8787")
        .bearer_auth("t0ken")
        .json(&ping)
        .send()
        .await
        .unwrap();
    assert!(with_token.status().is_success(), "{}", with_token.status());
}

/// `search/query` with a multi-project scope must not widen to every project.
#[tokio::test]
async fn search_respects_a_multi_project_scope() {
    let (base, backend) = spawn_daemon(None).await;

    let mut ids = Vec::new();
    for name in ["alpha", "beta", "gamma"] {
        let project = Project::new(name);
        backend.save_project(&project).await.unwrap();
        let mut entity = Entity::new(project.id.clone(), format!("{name}_widget"), "thing");
        entity.add_observation("shared term");
        backend.save_entity(&entity).await.unwrap();
        ids.push(project.id);
    }

    let mut query = parsnip_core::SearchQuery::new("widget");
    query.projects = parsnip_core::ProjectScope::Multiple(vec![ids[0].clone(), ids[1].clone()]);

    let response: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/message"))
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "search/query",
            "params": { "query": query }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let mut names: Vec<&str> = response["result"]["entities"]
        .as_array()
        .expect("entities array")
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, vec!["alpha_widget", "beta_widget"]);
}

/// The `search/query` RPC and the `search_knowledge` tool call one search function, so
/// they give the same entities in the same order for each mode.
#[tokio::test]
async fn search_rpc_and_search_tool_give_the_same_entities() {
    let (base, backend) = spawn_daemon(None).await;
    let remote = RemoteStorage::connect(&base, None).await.unwrap();

    let project = backend.get_or_create_project("default").await.unwrap();
    for (name, observation, tag) in [
        ("alice", "engineer who likes the rust language", "Dev"),
        ("bob", "engineer who likes the go language", "ops"),
        ("acme", "sells language courses", "dev"),
        ("propcashflow_note", "rent table", "money"),
    ] {
        let mut entity = Entity::new(project.id.clone(), name, "note");
        entity.add_observation(observation);
        entity.add_tag(tag);
        backend.save_entity(&entity).await.unwrap();
    }
    let all = backend.get_all_entities(&project.id).await.unwrap();

    let cases: [(&str, Option<&str>, Option<&str>); 8] = [
        ("hybrid", Some("language"), None),
        ("hybrid", Some("language"), Some("DEV")),
        ("hybrid", Some("propcash"), None),
        ("hybrid", Some("foo:bar"), None),
        ("hybrid", None, Some("dev")),
        ("fulltext", Some("rust engineer"), None),
        ("fulltext", None, Some("dev")),
        ("fuzzy", Some("langage"), Some("dev")),
    ];

    for (mode, text, tag) in cases {
        let mut query = match text {
            Some(text) => parsnip_core::SearchQuery::new(text),
            None => parsnip_core::SearchQuery::empty(),
        };
        query = query
            .with_mode(match mode {
                "fuzzy" => parsnip_core::SearchMode::Fuzzy,
                "fulltext" => parsnip_core::SearchMode::FullText,
                _ => parsnip_core::SearchMode::Hybrid,
            })
            .in_project(project.id.clone());
        if let Some(tag) = tag {
            query = query.with_tag(tag);
        }

        let direct: Vec<String> = parsnip_search::run_search(&query, &all)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();

        let over_rpc: Vec<String> = remote
            .search(&query, None)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();

        let mut arguments = serde_json::json!({"projectId": "default", "searchMode": mode});
        if let Some(text) = text {
            arguments["query"] = text.into();
        }
        if let Some(tag) = tag {
            arguments["exactTags"] = serde_json::json!([tag]);
        }
        let response: serde_json::Value = reqwest::Client::new()
            .post(format!("{base}/message"))
            .json(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {"name": "search_knowledge", "arguments": arguments}
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let text_block = response["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("tool result has no text: {response}"));
        let tool_result: serde_json::Value = serde_json::from_str(text_block)
            .unwrap_or_else(|e| panic!("tool result is not JSON ({e}): {text_block}"));
        let over_tool: Vec<String> = tool_result["entities"]
            .as_array()
            .expect("entities array")
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_string())
            .collect();

        let case = format!("mode {mode}, text {text:?}, tag {tag:?}");
        assert_eq!(over_rpc, direct, "search/query differs: {case}");
        assert_eq!(over_tool, direct, "search_knowledge differs: {case}");
    }

    // The filters and the fallback give results, so the comparison is not of empty lists.
    let query = parsnip_core::SearchQuery::new("propcash")
        .with_mode(parsnip_core::SearchMode::Hybrid)
        .in_project(project.id.clone());
    let found = remote.search(&query, None).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "propcashflow_note");
}

/// MCP clients that send no mode get the exact engine, as before.
#[tokio::test]
async fn search_tool_default_mode_stays_exact() {
    let (base, backend) = spawn_daemon(None).await;
    let project = backend.get_or_create_project("default").await.unwrap();
    let mut entity = Entity::new(project.id.clone(), "alice", "note");
    entity.add_observation("engineer who likes the rust language");
    backend.save_entity(&entity).await.unwrap();

    let call = |arguments: serde_json::Value| {
        let base = base.clone();
        async move {
            let response: serde_json::Value = reqwest::Client::new()
                .post(format!("{base}/message"))
                .json(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": "search_knowledge", "arguments": arguments}
                }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let text = response["result"]["content"][0]["text"].as_str().unwrap();
            let result: serde_json::Value = serde_json::from_str(text).unwrap();
            result["entities"].as_array().unwrap().len()
        }
    };

    // The two words are not adjacent: the exact engine finds nothing, the index finds one.
    assert_eq!(call(serde_json::json!({"query": "rust engineer"})).await, 0);
    assert_eq!(
        call(serde_json::json!({"query": "rust engineer", "searchMode": "hybrid"})).await,
        1
    );
}

/// The MCP tools make a project through the storage dispatcher, so they get its name
/// check. An old project with an invalid name stays usable.
#[tokio::test]
async fn mcp_tools_do_not_create_a_project_with_an_invalid_name() {
    let (base, backend) = spawn_daemon(None).await;

    let call = |name: &'static str, arguments: serde_json::Value| {
        let base = base.clone();
        async move {
            let response: serde_json::Value = reqwest::Client::new()
                .post(format!("{base}/message"))
                .json(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": name, "arguments": arguments}
                }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            response["result"].clone()
        }
    };
    let entities = serde_json::json!([{"name": "e", "entityType": "note", "observations": []}]);

    for project in ["", " x", "x "] {
        let result = call(
            "create_entities",
            serde_json::json!({"projectId": project, "entities": entities}),
        )
        .await;
        assert_eq!(result["isError"], true, "{project:?}: {result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("Project name cannot"), "{project:?}: {text}");

        let result = call("read_graph", serde_json::json!({"projectId": project})).await;
        assert_eq!(result["isError"], true, "{project:?}: {result}");
    }
    assert!(
        backend.get_all_projects().await.unwrap().is_empty(),
        "no project was created"
    );

    // An old project with an invalid name: the tool still adds to it.
    let old = Project::new(" x");
    backend.save_project(&old).await.unwrap();
    let result = call(
        "create_entities",
        serde_json::json!({"projectId": " x", "entities": entities}),
    )
    .await;
    assert!(result.get("isError").is_none(), "{result}");
    assert!(backend.get_entity("e", &old.id).await.unwrap().is_some());
}

/// A stale first token and a correct fallback token: the client tries one time more and
/// keeps the fallback for all subsequent calls.
#[tokio::test]
async fn fallback_token_is_tried_once_after_a_rejection() {
    let (base, _) = spawn_daemon(Some("correct-token".into())).await;

    let remote = RemoteStorage::connect_with_fallback(
        &base,
        Some("stale-token".into()),
        Some("correct-token".into()),
    )
    .await
    .unwrap();

    assert!(remote.health_check().await.unwrap());
    // A write after the retry: the request body went out a second time, complete.
    let project = remote.get_or_create_project("after_retry").await.unwrap();
    let entity = Entity::new(project.id.clone(), "kept", "note");
    remote.save_entity(&entity).await.unwrap();
    assert!(remote
        .get_entity("kept", &project.id)
        .await
        .unwrap()
        .is_some());
}

/// The request that gets HTTP 401 goes out a second time with the fallback token. The
/// daemon did not run it the first time, so the change is applied one time.
///
/// The first call is a write that is not safe to repeat: a mutation that adds an
/// observation. If the daemon ran it two times, the entity has the observation two times.
#[tokio::test]
async fn first_call_with_a_stale_token_is_a_write_and_is_applied_one_time() {
    use parsnip_storage::{EntityMutation, EntityMutationOutcome};

    let (base, backend) = spawn_daemon(Some("correct-token".into())).await;
    let project = backend.get_or_create_project("default").await.unwrap();
    backend
        .save_entity(&Entity::new(project.id.clone(), "x", "note"))
        .await
        .unwrap();

    let remote = RemoteStorage::connect_with_fallback(
        &base,
        Some("stale-token".into()),
        Some("correct-token".into()),
    )
    .await
    .unwrap();
    assert!(remote.has_capability("storage/v2"));

    // The first authenticated call of this client: 401, then the retry.
    let mut add_once = EntityMutation::update(project.id.clone(), "x");
    add_once.add_observations = vec!["added one time".into()];
    assert_eq!(
        remote.mutate_entity(&add_once).await.unwrap(),
        EntityMutationOutcome::Updated {
            changes: vec!["added observation: added one time".into()],
            missing_tags: vec![],
        }
    );

    let stored = backend.get_entity("x", &project.id).await.unwrap().unwrap();
    let observations: Vec<&str> = stored
        .observations
        .iter()
        .map(|o| o.content.as_str())
        .collect();
    assert_eq!(observations, ["added one time"]);

    // A second mutation has no refusal and no retry: the client kept the token.
    let mut add_second = EntityMutation::update(project.id.clone(), "x");
    add_second.add_observations = vec!["second".into()];
    remote.mutate_entity(&add_second).await.unwrap();
    let stored = backend.get_entity("x", &project.id).await.unwrap().unwrap();
    assert_eq!(stored.observations.len(), 2);
}

#[tokio::test]
async fn wrong_fallback_token_gives_the_rejection_message() {
    let (base, _) = spawn_daemon(Some("correct-token".into())).await;
    let remote = RemoteStorage::connect_with_fallback(
        &base,
        Some("stale-token".into()),
        Some("also-wrong".into()),
    )
    .await
    .unwrap();

    let err = remote.health_check().await.expect_err("two wrong tokens");
    assert!(err.to_string().contains("rejected the token"), "{err}");
    // The second call does not loop: there is no token left to try.
    let err = remote.health_check().await.expect_err("still wrong");
    assert!(err.to_string().contains("rejected the token"), "{err}");
}

#[tokio::test]
async fn no_first_token_and_a_correct_fallback_is_accepted() {
    let (base, _) = spawn_daemon(Some("correct-token".into())).await;
    let remote = RemoteStorage::connect_with_fallback(&base, None, Some("correct-token".into()))
        .await
        .unwrap();
    assert!(remote.health_check().await.unwrap());
}

/// The index build and the search of the daemon run on a blocking thread. On the async
/// thread they stopped all other requests of the daemon for the time of the search.
#[tokio::test]
async fn daemon_search_does_not_block_the_async_thread() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let backend: Arc<dyn StorageBackend> = Arc::new(MemoryStorage::new());
    let project = backend.get_or_create_project("default").await.unwrap();
    for i in 0..3000 {
        let mut entity = Entity::new(project.id.clone(), format!("entity_{i:04}"), "note");
        entity.add_observation(format!(
            "kernel notes number {i} about scheduling and memory"
        ));
        backend.save_entity(&entity).await.unwrap();
    }
    let server = McpServer::new(backend);

    // This test has one async thread. A task that counts time can only run while the
    // search is not on that thread.
    let ticks = Arc::new(AtomicUsize::new(0));
    let ticker = {
        let ticks = ticks.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                ticks.fetch_add(1, Ordering::SeqCst);
            }
        })
    };

    let query = parsnip_core::SearchQuery::new("kernel")
        .with_mode(parsnip_core::SearchMode::Hybrid)
        .in_project(project.id.clone());
    let requests = [
        serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "search/query",
            "params": {"query": query}
        }),
        serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "search_knowledge", "arguments": {
                "projectId": "default", "query": "kernel", "searchMode": "hybrid"
            }}
        }),
    ];
    for request in requests {
        let method = request["method"].as_str().unwrap().to_string();
        let request: parsnip_mcp::transport::JsonRpcRequest =
            serde_json::from_value(request).unwrap();

        let before = ticks.load(Ordering::SeqCst);
        let response = server.handle_request_public(request).await;
        let during = ticks.load(Ordering::SeqCst) - before;

        let response = serde_json::to_value(&response).unwrap();
        assert!(
            response.get("error").is_none_or(|e| e.is_null()),
            "{response}"
        );
        assert!(
            during >= 2,
            "{method}: the time task ran {during} times during the search, so the search \
             was on the async thread"
        );
    }
    ticker.abort();
}
