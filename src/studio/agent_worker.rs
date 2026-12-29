use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
};

use crate::project::{Result, ensure};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
pub(super) struct WorkerMessage {
    pub(super) task_id: usize,
    #[serde(flatten)]
    pub(super) event: Event,
}

#[derive(Deserialize, serde::Serialize)]
pub(super) struct ListeningLevel {
    source: String,
    rms: f32,
    peak: f32,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(super) enum Event {
    Text {
        text: String,
    },
    Activity {
        text: String,
    },
    Listening {
        levels: Vec<ListeningLevel>,
    },
    ToolCall {
        call_id: String,
        name: String,
        args: Value,
        request_id: Option<String>,
    },
    LocalTool {
        call_id: String,
        name: String,
        request_id: Option<String>,
        ok: bool,
        elapsed_ms: u64,
    },
    Capabilities {
        connection: Option<String>,
        thinking: Option<String>,
        audio_listening: bool,
        #[serde(default)]
        audio_delivered: bool,
        #[serde(default)]
        delivered_calls: Vec<String>,
        #[serde(default)]
        profile: Value,
        #[serde(default)]
        precision: Value,
        #[serde(default)]
        transport_supported: bool,
        model: Option<String>,
        provider: Option<String>,
        protocol: Option<String>,
        effective: Option<super::agent_workflow::PerceptionAssist>,
        reason: Option<String>,
    },
    Usage {
        #[serde(flatten)]
        data: Value,
    },
    Context {
        state: Value,
        #[serde(default)]
        compactions: u32,
        prediction: Option<String>,
    },
    Connection {
        data: Value,
    },
    AuthPrompt {
        prompt_id: String,
        prompt: Value,
        url: Option<String>,
    },
    Done,
    Cancelled,
    Error {
        text: String,
    },
}

pub(super) struct Worker {
    child: Child,
    pub(super) input: Sender<String>,
    pub(super) events: Receiver<WorkerMessage>,
    diagnostics: Arc<Mutex<VecDeque<&'static str>>>,
    pub(super) audio_listening: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentConfig {
    node: Option<PathBuf>,
    #[serde(default)]
    audio_listening: bool,
    version:Option<u32>,
    default_connection:Option<String>,
    connections:Option<Vec<ConnectionAudio>>,
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct ConnectionAudio {
    id:String,
    #[serde(default)]
    audio_listening:bool,
}

impl AgentConfig {
    fn can_listen(&self)->bool {
        let Some(items)=&self.connections else {return self.audio_listening};
        let mut ids=std::collections::HashSet::new();
        self.version==Some(1) && items.iter().all(|item| !item.id.is_empty() && ids.insert(&item.id))
            && items.iter().find(|item|Some(&item.id)==self.default_connection.as_ref())
                .or_else(||items.first()).is_some_and(|item|item.audio_listening)
    }
}

fn installed_runtime() -> Option<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let version = exe.parent()?;
    let versions = version.parent()?;
    if versions.file_name()? != "versions" || !version.join("runtime-manifest.json").is_file() {
        return None;
    }
    Some((version.to_path_buf(), versions.parent()?.join("data")))
}

pub fn installed_data_directory() -> Option<PathBuf> {
    installed_runtime().map(|(_, data)| data)
}

impl Worker {
    pub(super) fn listening_enabled() -> Result<bool> {
        Ok(Self::configuration()?.2.can_listen())
    }

    fn configuration() -> Result<(PathBuf, PathBuf, AgentConfig)> {
        let installed = installed_runtime();
        let entry = std::env::var_os("BARSTRIDE_AGENT_ENTRY")
            .map(PathBuf::from)
            .or_else(|| {
                installed
                    .as_ref()
                    .map(|(folder, _)| folder.join("agent/worker.mjs"))
            })
            .or_else(|| {
                let exe = std::env::current_exe().ok()?;
                exe.ancestors()
                    .skip(1)
                    .map(|folder| folder.join("agent/worker.mjs"))
                    .find(|entry| entry.is_file())
            })
            .unwrap_or_else(|| PathBuf::from("agent/worker.mjs"));
        ensure(
            entry.is_file(),
            "找不到 Agent 运行入口，请检查 agent/worker.mjs 或 BARSTRIDE_AGENT_ENTRY",
        )?;
        let entry = std::path::absolute(entry)?;
        let root = entry
            .parent()
            .and_then(Path::parent)
            .ok_or("缺少 Agent 工作区目录")?;
        let config_path = std::env::var_os("BARSTRIDE_AGENT_CONFIG")
            .map(|path| root.join(path))
            .or_else(|| installed.as_ref().map(|(_, data)| data.join("agent.json")))
            .unwrap_or_else(|| root.join(".barstride/agent.json"));
        let config: AgentConfig = match fs::read(&config_path) {
            Ok(content) => {
                serde_json::from_slice(content.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&content))
                    .map_err(|_| "无法解析模型连接配置")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => AgentConfig::default(),
            Err(error) => return Err(format!("无法读取模型连接配置：{error}").into()),
        };
        Ok((entry, config_path, config))
    }

    pub(super) fn spawn() -> Result<Self> {
        let installed = installed_runtime();
        let (entry, config_path, config) = Self::configuration()?;
        let root = entry.parent().and_then(Path::parent).ok_or("缺少 Agent 工作区目录")?;
        let audio_listening=config.can_listen();
        let node = std::env::var_os("BARSTRIDE_NODE")
            .or_else(|| config.node.map(|path| root.join(path).into_os_string()))
            .or_else(|| {
                installed
                    .as_ref()
                    .map(|(folder, _)| folder.join("agent/node.exe").into_os_string())
            })
            .unwrap_or_else(|| "node".into());
        let mut child = Command::new(node)
            .arg(&entry)
            .current_dir(root)
            .env("BARSTRIDE_AGENT_CONFIG", config_path)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "无法启动 Node，请检查已安装的 Node 版本")?;
        let mut stdin = child.stdin.take().expect("已配置 stdin");
        let stdout = child.stdout.take().expect("已配置 stdout");
        let stderr = child.stderr.take().expect("已配置 stderr");
        let diagnostics = Arc::new(Mutex::new(VecDeque::with_capacity(64)));
        let ring = Arc::clone(&diagnostics);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buffer = Vec::with_capacity(4096);
            while matches!(Read::take(&mut reader, 4096).read_until(b'\n', &mut buffer), Ok(n) if n != 0)
            {
                let line = String::from_utf8_lossy(&buffer);
                let diagnostic = if line.contains("ERR_MODULE_NOT_FOUND") {
                    "模型运行依赖缺失"
                } else if line.contains("ECONNRESET") || line.contains("ETIMEDOUT") {
                    "模型连接中断"
                } else if line.contains("SyntaxError") {
                    "模型运行脚本无法解析"
                } else if line.contains("401") || line.contains("403") {
                    "模型凭据或权限异常"
                } else {
                    "模型运行进程报告异常"
                };
                record_diagnostic(&ring, diagnostic);
                if buffer.len() == 4096
                    && buffer.last() != Some(&b'\n')
                    && reader.skip_until(b'\n').is_err()
                {
                    break;
                }
                buffer.clear();
            }
        });
        let (input, requests) = mpsc::channel::<String>();
        let (updates, events) = mpsc::channel();
        std::thread::spawn(move || {
            for line in requests {
                if writeln!(stdin, "{line}")
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        let ring = Arc::clone(&diagnostics);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(event) = serde_json::from_str(&line) else {
                    record_diagnostic(&ring, "无法解析模型运行进程的 JSONL 事件");
                    break;
                };
                if updates.send(event).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            events,
            diagnostics,
            audio_listening,
        })
    }

    pub(super) fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub(super) fn failure_hint(&self, file: &Path) -> String {
        let ring = self
            .diagnostics
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !ring.is_empty() {
            let details = ring.iter().copied().collect::<Vec<_>>().join("\n");
            let _ = fs::write(file.with_extension("agent-diagnostics.log"), details);
        }
        ring.back().map_or_else(
            || "Agent 进程已退出，请检查 Node 和项目依赖。".into(),
            |hint| format!("Agent 进程已退出 · {hint}。"),
        )
    }
}

fn record_diagnostic(ring: &Mutex<VecDeque<&'static str>>, diagnostic: &'static str) {
    let mut ring = ring.lock().unwrap_or_else(|error| error.into_inner());
    if ring.back() == Some(&diagnostic) {
        return;
    }
    if ring.len() == 64 {
        ring.pop_front();
    }
    ring.push_back(diagnostic);
}

impl Drop for Worker {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
