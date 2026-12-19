//! Helpers for the integration tests of the CLI.
//!
//! Each `parsnip` process that a test starts is isolated from the machine of the developer:
//!
//! - `PARSNIP_SERVER`, `PARSNIP_AUTH_TOKEN`, `PARSNIP_AUTH_TOKEN_FILE` and `RUST_LOG` are
//!   removed from the environment.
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

/// The `parsnip` binary with the isolated environment and no arguments.
pub fn parsnip() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_parsnip"));
    cmd.env_remove("PARSNIP_SERVER")
        .env_remove("PARSNIP_AUTH_TOKEN")
        .env_remove("PARSNIP_AUTH_TOKEN_FILE")
        .env_remove("RUST_LOG")
        .env("XDG_CONFIG_HOME", empty_config_home());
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
