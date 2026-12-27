//! 外部连接只传请求和回执。工程、工具工作副本和原生引擎始终留在桌面线程。
use barstride_studio::studio::{protocol::{self, Client}, tool_contract::MAX_LINE};
use std::{io, path::Path, sync::atomic::{AtomicU64, Ordering}};
use tauri::Emitter;
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::windows::named_pipe::{NamedPipeServer, ServerOptions}};

pub struct Bridge {
    generation: u64,
    clients: Vec<Option<Client>>,
    tasks: Vec<tauri::async_runtime::JoinHandle<()>>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        for task in &self.tasks { task.abort(); }
    }
}

impl Bridge {
    pub fn start(app: &tauri::AppHandle, path: &Path) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = protocol::pipe_name(path);
        let mut tasks = Vec::new();
        for slot in 0..4 {
            let (app, name) = (app.clone(), name.clone());
            tasks.push(tauri::async_runtime::spawn(async move {
                let pipe = ServerOptions::new().reject_remote_clients(true).max_instances(4).create(name);
                let mut pipe = match pipe {
                    Ok(pipe) => pipe,
                    Err(e) => { eprintln!("桌面连接未启动：{e}"); return; }
                };
                while pipe.connect().await.is_ok() {
                    if let Err(e) = serve(&app, &mut pipe, generation, slot).await
                        && !matches!(e.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof) {
                        eprintln!("桌面连接中断：{e}");
                    }
                    let _ = app.run_on_main_thread(move || {
                        let _ = super::with_desktop(|d| {
                            if let Some(b) = &mut d.bridge && b.generation == generation {
                                b.clients[slot] = None;
                            }
                            Ok(())
                        });
                    });
                    if pipe.disconnect().is_err() { break; }
                }
            }));
        }
        Self { generation, clients: (0..tasks.len()).map(|_| None).collect(), tasks }
    }
}

async fn serve(app: &tauri::AppHandle, pipe: &mut NamedPipeServer, generation: u64, slot: usize) -> io::Result<()> {
    loop {
        let len = pipe.read_u64_le().await? as usize;
        let mut bytes = vec![0; if len <= MAX_LINE { len } else { 0 }];
        pipe.read_exact(&mut bytes).await?;
        let mut input = Some((bytes, len));
        let (reply, quit) = loop {
            let line = input.take();
            let (tx, rx) = tokio::sync::oneshot::channel();
            app.run_on_main_thread(move || {
                let reply = super::with_desktop(|d| {
                    let link = d.bridge.as_mut().filter(|b| b.generation == generation).ok_or("工程已切换")?;
                    let session = d.opened.as_mut().ok_or("工程已关闭")?;
                    let client = link.clients[slot].get_or_insert_with(Client::attached);
                    let reply = match line {
                        Some(line) => client.handle(session, line),
                        None => client.poll_pending(session),
                    };
                    if client.take_changed() {
                        let _ = d.app.emit("studio-changed", ());
                    }
                    Ok(reply)
                });
                let _ = tx.send(reply);
            }).map_err(io::Error::other)?;
            if let Some(done) = rx.await.map_err(io::Error::other)?.map_err(io::Error::other)? {
                break done;
            }
            tokio::time::sleep(std::time::Duration::from_millis(16)).await;
        };
        let data = serde_json::to_vec(&reply)?;
        pipe.write_u8(quit as u8).await?;
        pipe.write_u64_le(data.len() as u64).await?;
        pipe.write_all(&data).await?;
        if quit {
            // 等客户端读完最后一条回执再断开，避免 Windows 丢弃尚未读取的数据。
            let _ = pipe.read_u8().await;
            return Ok(());
        }
    }
}
