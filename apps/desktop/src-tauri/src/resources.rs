//! 下载进程与音频线程隔离，前端只传资源包 ID。
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{ChildStdin, Command, Stdio},
    sync::Mutex,
};
use tauri::ipc::Channel;

static ACTIVE: Mutex<Option<ChildStdin>> = Mutex::new(None);

fn run(pack: Option<String>, remove: bool, limit: u32, progress: Channel<Value>) -> Result<Value, String> {
    let (folder, data, node) = if let Some(data) = super::installed_data_directory() {
        let agent = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("agent");
        let node = agent.join("node.exe");
        (agent, data, node)
    } else {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .ok_or("缺少资源目录")?;
        let node = std::env::var_os("BARSTRIDE_NODE")
            .map(PathBuf::from)
            .unwrap_or_else(|| "node".into());
        (base.join("agent"), base.join(".barstride"), node)
    };
    let mut command = Command::new(node);
    command
        .arg(folder.join("resources.mjs"))
        .arg(if remove { "remove" } else if pack.is_some() { "install" } else { "list" })
        .arg(&data)
        .current_dir(folder)
        .env("TEMP", &data)
        .env("TMP", &data)
        .stdout(Stdio::piped())
        .creation_flags(0x08000000);
    let spawn = |cmd: &mut Command| cmd.spawn().map_err(|e| format!("启动资源管理器失败，{e}"));
    let mut child = if let Some(id) = &pack {
        let mut active = ACTIVE.lock().map_err(|_| "资源管理器不可用")?;
        if active.is_some() {
            return Err("请等待当前下载结束".into());
        }
        let mut c = spawn(command.arg(id).arg(limit.to_string()).arg("--desktop").stdin(Stdio::piped()))?;
        *active = c.stdin.take();
        c
    } else {
        spawn(&mut command)?
    };
    let mut result = Err("未收到资源清单".to_owned());
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(message) = value["error"].as_str() {
            result = Err(message.to_owned());
        } else if value["items"].is_array() || value["progress"].as_f64() == Some(1.) {
            result = Ok(value);
        } else {
            let _ = progress.send(value);
        }
    }
    let status = child.wait();
    if pack.is_some() {
        ACTIVE.lock().map_err(|_| "资源管理器不可用")?.take();
    }
    let answer = result?;
    if status.is_ok_and(|s| s.success()) {
        Ok(answer)
    } else {
        Err("资源任务异常终止，请重试".into())
    }
}

#[tauri::command]
pub async fn studio_resources(
    app: tauri::AppHandle,
    pack: Option<String>,
    remove: bool,
    limit: u32,
    progress: Channel<Value>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if remove {
            let id = pack.clone().ok_or("请选择卸载的资源")?;
            let (tx, rx) = std::sync::mpsc::channel();
            app.run_on_main_thread(move || {
                let _ = tx.send(super::with_session(|s| Ok(s.uses_resource(&id))));
            }).map_err(|e| e.to_string())?;
            if rx.recv().map_err(|e| e.to_string())?? {
                return Err("当前工程或候选正在使用该资源，请先切换工程".into());
            }
        }
        run(pack, remove, limit, progress)
    })
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn studio_cancel_download() -> Result<(), String> {
    if let Some(stream) = ACTIVE.lock().map_err(|_| "资源管理器不可用")?.as_mut() {
        stream.write_all(b"cancel\n").map_err(|e| e.to_string())?;
    }
    Ok(())
}
