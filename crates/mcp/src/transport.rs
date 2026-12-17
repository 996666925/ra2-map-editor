//! Authenticated loopback transport. Credentials stay in the current user's discovery directory.
use crate::{Call, MAX_MESSAGE, PROTOCOL, failure, identity};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub instance_id: String,
    pub address: SocketAddr,
    pub protocol: u32,
    pub version: String,
    pub title: String,
    token: String,
}
impl Endpoint {
    pub fn public(&self) -> Value {
        serde_json::json!({"instance_id":self.instance_id,"protocol":self.protocol,"compatible":self.protocol==PROTOCOL,"version":self.version,"title":self.title})
    }
}
#[derive(Serialize, Deserialize)]
struct Envelope {
    protocol: u32,
    token: String,
    call: Call,
}

pub struct Pending {
    pub call: Call,
    pub reply: mpsc::SyncSender<Value>,
}

pub struct Server {
    pub endpoint: Endpoint,
    pub requests: mpsc::Receiver<Pending>,
    path: PathBuf,
    stop: Arc<AtomicBool>,
}

pub fn discovery_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(".local/share")
        })
        .join("ra2-map-editor/agent")
}

pub fn read_message(reader: impl Read) -> Result<Value> {
    let mut line = String::new();
    let bytes = BufReader::new(reader.take(MAX_MESSAGE + 1)).read_line(&mut line)?;
    ensure!(
        bytes > 0 && bytes as u64 <= MAX_MESSAGE,
        "empty or oversized RPC message"
    );
    Ok(serde_json::from_str(&line)?)
}
pub fn write_message(mut writer: impl Write, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(
        bytes.len() as u64 <= MAX_MESSAGE,
        "RPC response exceeds message limit"
    );
    writer.write_all(&bytes)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

impl Server {
    pub fn start(root: &Path, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        fs::create_dir_all(root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        }
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let endpoint = Endpoint {
            instance_id: identity("editor"),
            address: listener.local_addr()?,
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").into(),
            title: String::new(),
            token: identity("secret"),
        };
        let path = root.join(format!("{}.json", endpoint.instance_id));
        fs::write(&path, serde_json::to_vec(&endpoint)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
        let (tx, requests) = mpsc::sync_channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let token = endpoint.token.clone();
        let instance_id = endpoint.instance_id.clone();
        let wake = Arc::new(wake);
        let active = Arc::new(AtomicUsize::new(0));
        thread::Builder::new()
            .name("agent-local-rpc".into())
            .spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            if active.fetch_add(1, Ordering::Relaxed) >= 16 {
                                active.fetch_sub(1, Ordering::Relaxed);
                                continue;
                            }
                            let active = active.clone();
                            let tx = tx.clone();
                            let token = token.clone();
                            let instance_id = instance_id.clone();
                            let wake = wake.clone();
                            thread::spawn(move || {
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                                let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                                let result = (|| -> Result<Value> {
                                    let envelope: Envelope =
                                        serde_json::from_value(read_message(&mut stream)?)?;
                                    ensure!(
                                        envelope.token == token,
                                        "authentication mismatch"
                                    );
                                    if envelope.call.tool == "__probe" {
                                        return Ok(serde_json::json!({"instance_id":instance_id,"protocol":PROTOCOL}));
                                    }
                                    ensure!(envelope.protocol == PROTOCOL, "protocol mismatch");
                                    let (reply, result) = mpsc::sync_channel(1);
                                    if tx
                                        .try_send(Pending {
                                            call: envelope.call,
                                            reply,
                                        })
                                        .is_err()
                                    {
                                        return Ok(failure(
                                            "editor_busy",
                                            "Editor request queue is full; retry shortly",
                                        ));
                                    }
                                    wake();
                                    Ok(result.recv_timeout(Duration::from_secs(20)).unwrap_or_else(
                                    |_| {
                                        failure(
                                            "response_timeout",
                                            "Query the original request_id before retrying an edit",
                                        )
                                    },
                                ))
                                })();
                                let value =
                                    result.unwrap_or_else(|e| failure("connection_error", e));
                                let _ = write_message(&mut stream, &value);
                                active.fetch_sub(1, Ordering::Relaxed);
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(15))
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            endpoint,
            requests,
            path,
            stop,
        })
    }
    pub fn set_title(&mut self, title: &str) {
        if self.endpoint.title != title {
            self.endpoint.title = title.into();
            let _ = fs::write(
                &self.path,
                serde_json::to_vec(&self.endpoint).unwrap_or_default(),
            );
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = fs::remove_file(&self.path);
    }
}

pub fn sessions(root: &Path) -> Vec<Endpoint> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() || metadata.len() > 8192 || entry.path().extension()? != "json" {
                return None;
            }
            let endpoint: Endpoint = serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
            if !endpoint.address.ip().is_loopback() {
                return None;
            }
            let mut stream =
                TcpStream::connect_timeout(&endpoint.address, Duration::from_millis(100)).ok()?;
            stream
                .set_read_timeout(Some(Duration::from_millis(300)))
                .ok()?;
            stream
                .set_write_timeout(Some(Duration::from_millis(300)))
                .ok()?;
            write_message(
                &mut stream,
                &serde_json::to_value(Envelope {
                    protocol: endpoint.protocol,
                    token: endpoint.token.clone(),
                    call: Call {
                        client: "discovery".into(),
                        tool: "__probe".into(),
                        arguments: Value::Null,
                    },
                })
                .ok()?,
            )
            .ok()?;
            if read_message(stream).ok()?["instance_id"] != endpoint.instance_id {
                return None;
            }
            Some(endpoint)
        })
        .collect();
    out.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
    out
}

pub fn request(endpoint: &Endpoint, call: Call) -> Result<Value> {
    ensure!(
        endpoint.protocol == PROTOCOL,
        "Incompatible bridge protocol; update the complete editor package and restart your Agent"
    );
    ensure!(
        endpoint.address.ip().is_loopback(),
        "Editor endpoint must be local"
    );
    let mut stream = TcpStream::connect_timeout(&endpoint.address, Duration::from_secs(2))
        .context("Editor is not running; open the editor and retry")?;
    stream.set_read_timeout(Some(Duration::from_secs(25)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    write_message(
        &mut stream,
        &serde_json::to_value(Envelope {
            protocol: PROTOCOL,
            token: endpoint.token.clone(),
            call,
        })?,
    )?;
    read_message(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport_discovers_routes_and_removes_only_its_descriptor() {
        let root = tempfile::tempdir().unwrap();
        let server = Server::start(root.path(), || {}).unwrap();
        let endpoint = server.endpoint.clone();
        assert_eq!(sessions(root.path()).len(), 1);
        // A stale descriptor pointing to a reused, live port must not be discovered.
        let mut stale = endpoint.clone();
        stale.instance_id = "old-editor".into();
        stale.token = "old-secret".into();
        fs::write(
            root.path().join("old-editor.json"),
            serde_json::to_vec(&stale).unwrap(),
        )
        .unwrap();
        assert_eq!(sessions(root.path()).len(), 1);
        let worker = thread::spawn(move || {
            request(
                &endpoint,
                Call {
                    client: "test".into(),
                    tool: "context".into(),
                    arguments: Value::Null,
                },
            )
            .unwrap()
        });
        let pending = server
            .requests
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert_eq!(pending.call.tool, "context");
        // Discovery and receipt queries can connect while an earlier image is pending.
        assert_eq!(sessions(root.path()).len(), 1);
        let second = server.endpoint.clone();
        let query = thread::spawn(move || {
            request(
                &second,
                Call {
                    client: "test".into(),
                    tool: "job_get".into(),
                    arguments: serde_json::json!({"ref":"pending"}),
                },
            )
            .unwrap()
        });
        let recovery = server
            .requests
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert_eq!(recovery.call.tool, "job_get");
        recovery
            .reply
            .send(serde_json::json!({"applied":true}))
            .unwrap();
        assert_eq!(query.join().unwrap()["applied"], true);
        pending.reply.send(serde_json::json!({"ok":true})).unwrap();
        assert_eq!(worker.join().unwrap()["ok"], true);
        let path = server.path.clone();
        drop(server);
        assert!(!path.exists());
    }
    #[test]
    fn wrong_token_never_reaches_editor_queue() {
        let root = tempfile::tempdir().unwrap();
        let server = Server::start(root.path(), || {}).unwrap();
        let mut endpoint = server.endpoint.clone();
        endpoint.token = "wrong".into();
        let result = request(
            &endpoint,
            Call {
                client: "x".into(),
                tool: "x".into(),
                arguments: Value::Null,
            },
        )
        .unwrap();
        assert_eq!(result["error"]["code"], "connection_error");
        assert!(server.requests.try_recv().is_err());
    }

    #[test]
    fn incompatible_instance_remains_discoverable_but_cannot_execute() {
        let root = tempfile::tempdir().unwrap();
        let server = Server::start(root.path(), || {}).unwrap();
        let mut incompatible = server.endpoint.clone();
        incompatible.protocol = PROTOCOL + 1;
        fs::write(&server.path, serde_json::to_vec(&incompatible).unwrap()).unwrap();
        let found = sessions(root.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].public()["compatible"], false);
        assert!(
            request(
                &found[0],
                Call {
                    client: "test".into(),
                    tool: "plan_apply".into(),
                    arguments: Value::Null,
                }
            )
            .is_err()
        );
        // An authenticated older/newer peer may probe, but cannot admit commands.
        let mut stream = TcpStream::connect(incompatible.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write_message(
            &mut stream,
            &serde_json::to_value(Envelope {
                protocol: incompatible.protocol,
                token: incompatible.token,
                call: Call {
                    client: "test".into(),
                    tool: "plan_apply".into(),
                    arguments: Value::Null,
                },
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            read_message(stream).unwrap()["error"]["code"],
            "connection_error"
        );
        assert!(server.requests.try_recv().is_err());
    }
}
