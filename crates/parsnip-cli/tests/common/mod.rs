//! Helpers for the integration tests of the CLI.
//!
//! Each `parsnip` process that a test starts is isolated from the machine of the developer:
//!
//! - `PARSNIP_SERVER`, `PARSNIP_AUTH_TOKEN`, `PARSNIP_AUTH_TOKEN_FILE`, `RUST_LOG` and the
//!   proxy variables are removed from the environment.
//! - `XDG_CONFIG_HOME` points to an empty test directory, so `~/.parsnip/config.toml` is
//!   not read.
//! - `--data-dir` points to a test directory, so the real database is not opened.
//!
//! A test that needs one of these values sets it on the command that it gets from here.

// Each test binary compiles this module and uses a different part of it.
#![allow(dead_code)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// A `parsnip serve` child that is killed when the test ends, however it ends.
pub struct Daemon {
    pub child: Child,
    pub url: String,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The result of one finished `parsnip` process.
pub struct Finished {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// A directory below the cargo test directory. Each test binary has its own directory.
fn scratch_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("parsnip-{}", env!("CARGO_CRATE_NAME")));
        // Remove the files of an earlier run. A config file here would change the tests.
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).expect("create test config directory");
        root
    })
}

/// An empty configuration home. No test writes to it.
pub fn empty_config_home() -> PathBuf {
    scratch_root().join("config")
}

/// A data directory for remote clients. A remote client must not create it.
pub fn unused_data_dir() -> PathBuf {
    scratch_root().join("unused-data")
}

/// The environment variables from which the HTTP client reads a proxy.
pub const PROXY_VARIABLES: [&str; 8] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// The `parsnip` binary with the isolated environment and no arguments.
pub fn parsnip() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_parsnip"));
    cmd.env_remove("PARSNIP_SERVER")
        .env_remove("PARSNIP_AUTH_TOKEN")
        .env_remove("PARSNIP_AUTH_TOKEN_FILE")
        .env_remove("RUST_LOG")
        .env("XDG_CONFIG_HOME", empty_config_home());
    // A proxy of the developer machine must not get the requests of a test.
    for name in PROXY_VARIABLES {
        cmd.env_remove(name);
    }
    cmd
}

/// Run the CLI against the local database in `data_dir`.
pub fn local(data_dir: &Path) -> Command {
    let mut cmd = parsnip();
    cmd.arg("--data-dir").arg(data_dir).arg("--local");
    cmd
}

/// Run the CLI against a daemon.
pub fn remote(url: &str) -> Command {
    let mut cmd = parsnip();
    cmd.arg("--data-dir")
        .arg(unused_data_dir())
        .arg("--server")
        .arg(url);
    cmd
}

/// Run a command to its end and collect the exit code and the two output streams.
pub fn finish(cmd: &mut Command) -> Finished {
    let out = cmd.output().expect("run parsnip");
    Finished {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Run a command that must succeed and give its stdout.
pub fn stdout_of(cmd: &mut Command) -> String {
    let out = cmd.output().expect("run parsnip");
    assert!(
        out.status.success(),
        "command failed: {}\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Reserve a port by binding and immediately releasing it.
///
/// Racy: another process can take the port before the daemon binds it. `start_daemon`
/// detects that (the child exits with "Address already in use") and retries on a fresh
/// port, which is simpler than `--port 0` plus scraping the log.
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

pub fn start_daemon(data_dir: &Path, token: Option<&str>) -> Daemon {
    let log_path = data_dir.join("daemon.stderr");
    let mut last_log = String::new();

    for _attempt in 0..5 {
        let port = free_port();
        let mut cmd = local(data_dir);
        if let Some(t) = token {
            cmd.arg("--auth-token").arg(t);
        }
        cmd.arg("serve")
            .arg("--transport")
            .arg("sse")
            .arg("--port")
            .arg(port.to_string())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log_path).expect("daemon log"));

        // Wrapped in `Daemon` straight away so its Drop kills and reaps the child on every
        // path, including the panic below when the daemon never becomes healthy.
        let mut daemon = Daemon {
            child: cmd.spawn().expect("spawn parsnip serve"),
            url: format!("http://127.0.0.1:{port}"),
        };

        // Poll /health until our daemon answers. Checking that the child is still alive
        // matters: if it lost the port race, whoever holds the port may answer instead.
        let deadline = Instant::now() + Duration::from_secs(20);
        let health = format!("{}/health", daemon.url);
        while Instant::now() < deadline {
            if daemon.child.try_wait().expect("poll daemon").is_some() {
                break;
            }
            let probe = Command::new("curl")
                .args(["-sf", "-m", "1", &health])
                .output();
            if matches!(probe, Ok(o) if o.status.success())
                && daemon.child.try_wait().expect("poll daemon").is_none()
            {
                return daemon;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        last_log = std::fs::read_to_string(&log_path).unwrap_or_default();
        if !last_log.contains("Address already in use") {
            panic!(
                "daemon at {} never became healthy. stderr:\n{last_log}",
                daemon.url
            );
        }
    }
    panic!("daemon kept losing the port race. Last stderr:\n{last_log}");
}

// ── Helpers that more than one test file uses ───────────────────────────────────

/// Add an entity to a project of the local database.
pub fn add_local(dir: &Path, project: &str, name: &str) {
    stdout_of(local(dir).args(["-p", project, "entity", "add", name, "--type", "note"]));
}

/// A "not found" result: exit code 1, the message on stdout, and no `Error:` line.
pub fn assert_not_found(result: &Finished, message: &str) {
    assert_eq!(
        result.code,
        Some(1),
        "stdout: {}\nstderr: {}",
        result.stdout,
        result.stderr
    );
    assert!(
        result.stdout.contains(message),
        "stdout must have the message '{message}', got: {}",
        result.stdout
    );
    assert!(
        !result.stderr.contains("Error:"),
        "there must be no second error line, got: {}",
        result.stderr
    );
}

/// `--format json` output of a command that must succeed.
pub fn json_of(cmd: &mut Command) -> serde_json::Value {
    let out = stdout_of(cmd);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
}

// ── A fake daemon ───────────────────────────────────────────────────────────────

/// One HTTP request that the fake daemon got.
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    /// The request target: a path, or a full URL when the client uses the fake as a proxy.
    pub target: String,
    /// The value of the `Authorization` header.
    pub authorization: Option<String>,
    /// The JSON-RPC method of a `/message` request.
    pub rpc_method: Option<String>,
    /// The JSON-RPC parameters of a `/message` request.
    pub params: serde_json::Value,
    /// The HTTP status of the answer.
    pub status: u16,
}

type RpcHandler = Box<dyn Fn(&str, &serde_json::Value) -> serde_json::Value + Send>;

/// A small HTTP server on a loopback port that answers as a daemon does. It records each
/// request, so a test can examine the token, the JSON-RPC methods and the number of
/// refusals. It can also be the `HTTP_PROXY` of a client: then the request target is a full
/// URL and the fake answers for that host.
pub struct FakeDaemon {
    pub url: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<RecordedRequest>>>,
    connections: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeDaemon {
    /// Start a fake daemon.
    ///
    /// - `capabilities`: the list in the `/health` answer.
    /// - `required_token`: when set, a `/message` request with a different token gets
    ///   HTTP 401.
    /// - `handler`: gives the JSON-RPC result for a method and its parameters.
    pub fn start(
        capabilities: &[&str],
        required_token: Option<&str>,
        handler: impl Fn(&str, &serde_json::Value) -> serde_json::Value + Send + 'static,
    ) -> Self {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake daemon");
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let health = serde_json::json!({
            "status": "ok",
            "version": "fake",
            "capabilities": capabilities,
        })
        .to_string();
        let required = required_token.map(|t| format!("Bearer {t}"));
        let handler: RpcHandler = Box::new(handler);

        let thread = {
            let (requests, connections, stop) =
                (requests.clone(), connections.clone(), stop.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    connections.fetch_add(1, Ordering::SeqCst);
                    answer(stream, &health, required.as_deref(), &handler, &requests);
                }
            })
        };

        Self {
            url,
            requests,
            connections,
            stop,
            thread: Some(thread),
        }
    }

    /// A listener that accepts a connection, counts it and closes it with no answer.
    pub fn start_silent() -> Self {
        Self::start(&[], None, |_, _| serde_json::Value::Null)
    }

    /// All requests so far.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// The JSON-RPC methods of the `/message` requests that the fake accepted.
    pub fn accepted_methods(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .filter(|r| r.status == 200)
            .filter_map(|r| r.rpc_method)
            .collect()
    }

    /// The number of answers with HTTP 401.
    pub fn refusals(&self) -> usize {
        self.requests().iter().filter(|r| r.status == 401).count()
    }

    /// The number of TCP connections that the fake accepted.
    pub fn connections(&self) -> usize {
        self.connections.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for FakeDaemon {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        // One connection wakes the accept loop, so that it sees the stop flag.
        let _ = std::net::TcpStream::connect(self.url.trim_start_matches("http://"));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Read one HTTP request from the stream and write the answer.
fn answer(
    mut stream: std::net::TcpStream,
    health: &str,
    required_authorization: Option<&str>,
    handler: &RpcHandler,
    requests: &std::sync::Mutex<Vec<RecordedRequest>>,
) -> Option<()> {
    use std::io::{BufRead, BufReader, Read, Write};

    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?);

    let mut request_line = String::new();
    reader.read_line(&mut request_line).ok()?;
    let target = request_line.split_whitespace().nth(1)?.to_string();

    let mut authorization = None;
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "authorization" => authorization = Some(value.trim().to_string()),
                "content-length" => content_length = value.trim().parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body).ok()?;
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();

    let rpc_method = body["method"].as_str().map(str::to_string);
    let params = body["params"].clone();
    let path = target.split('?').next().unwrap_or("");

    let (status, text) = if path.ends_with("/health") {
        (200, health.to_string())
    } else if required_authorization.is_some() && authorization.as_deref() != required_authorization
    {
        (401, "Invalid token".to_string())
    } else {
        let result = handler(rpc_method.as_deref().unwrap_or(""), &params);
        (
            200,
            serde_json::json!({"jsonrpc": "2.0", "id": body["id"], "result": result}).to_string(),
        )
    };

    // Record the request BEFORE the answer goes out. The client can end as soon as it has
    // the answer, and the test then reads the list at once. A record that is made after
    // the answer is a race (seen on Linux: the last request was not in the list).
    requests.lock().unwrap().push(RecordedRequest {
        target,
        authorization,
        rpc_method,
        params,
        status,
    });

    let reason = if status == 200 { "OK" } else { "Unauthorized" };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = stream.flush();
    Some(())
}

/// Send one JSON-RPC request to a daemon with `curl`, with no CLI in between. Give the
/// full JSON-RPC answer.
pub fn rpc(url: &str, method: &str, params: serde_json::Value) -> serde_json::Value {
    let body = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    // The body goes through stdin. Linux refuses one argument that is longer than 128 KiB,
    // and a test sends a body of about 1 MB.
    use std::io::Write as _;
    let mut child = Command::new("curl")
        .args(["-s", "-m", "10", "--noproxy", "*", "-X", "POST"])
        .args([
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
        ])
        .arg(format!("{url}/message"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start curl");
    child
        .stdin
        .take()
        .expect("stdin of curl")
        .write_all(body.to_string().as_bytes())
        .expect("send the body to curl");
    let out = child.wait_with_output().expect("run curl");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "no JSON-RPC answer for {method} ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}
