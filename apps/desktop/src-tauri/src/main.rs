#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{cell::RefCell, path::PathBuf};

use barstride_studio::studio::{
    session::{Action, OpeningSession, StudioSession, TransportView, installed_data_directory},
    song::{InstrumentMacro, Mix},
};
use serde_json::{Value, json};

mod live;
mod projects;
mod resources;
mod window_state;

struct Desktop {
    app: tauri::AppHandle,
    bridge: Option<live::Bridge>,
    data: PathBuf,
    project: PathBuf,
    opening: Option<OpeningSession>,
    opened: Option<StudioSession>,
    repair: std::sync::Weak<()>,
    recent: projects::RecentProjects,
    window: window_state::WindowState,
}

thread_local! {
    static SESSION: RefCell<Option<Desktop>> = const { RefCell::new(None) };
}

fn with_desktop<T>(action: impl FnOnce(&mut Desktop) -> Result<T, String>) -> Result<T, String> {
    SESSION.with(|session| {
        let mut session = session.try_borrow_mut().map_err(|_| "工作台正在处理另一操作")?;
        action(session.as_mut().ok_or("工作台尚未启动")?)
    })
}

fn with_session<T>(action: impl FnOnce(&mut StudioSession) -> Result<T, String>) -> Result<T, String> {
    with_desktop(|desktop| {
        action(desktop.opened.as_mut().ok_or("工程尚未完成加载")?)
    })
}

// 分步打开，等待采样时把消息循环交还给窗口。
#[tauri::command]
fn studio_startup(inspect: bool) -> Result<Value, String> {
    with_desktop(|desktop| {
        let name = desktop.project.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if !inspect && desktop.opened.is_none() {
            if desktop.opening.is_none() {
                desktop.opening = Some(OpeningSession::begin(desktop.project.clone()).map_err(|e| e.to_string())?);
            }
            if desktop.opening.as_ref().is_some_and(OpeningSession::ready) {
                let opened = desktop.opening.take().ok_or("工程尚未打开")?.finish().map_err(|e|e.to_string())?;
                let _ = desktop.recent.remember(opened.project_file());
                desktop.project = opened.project_file().to_path_buf();
                desktop.bridge = Some(live::Bridge::start(&desktop.app, &desktop.project));
                desktop.opened = Some(opened);
            }
        }
        Ok(json!({"name":name,"ready":desktop.opened.is_some()}))
    })
}

#[tauri::command]
fn studio_app_info() -> Result<Value, String> {
    with_desktop(|desktop| {
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "dataDirectory": desktop.data.to_string_lossy(),
        }))
    })
}

#[tauri::command]
fn studio_open_reference(page: &str) -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    let repo = "https://github.com/GuraQwQ/BarStride-Studio";
    let target = match page {
        "source" => PathBuf::from(format!("{repo}/tree/v{version}")),
        "releases" => PathBuf::from(format!("{repo}/releases")),
        "licenses" => {
            let dir = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("licenses");
            if dir.is_dir() { dir } else { PathBuf::from(format!("{repo}/blob/v{version}/packaging/windows/THIRD-PARTY-NOTICES.md")) }
        }
        _ => return Err("未知参考页面".into()),
    };
    std::process::Command::new("explorer.exe").arg(target).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn studio_notify(event: &str, english: bool) -> Result<(), String> {
    use windows::{Data::Xml::Dom::XmlDocument, UI::Notifications::{ToastNotification, ToastNotificationManager}, core::HSTRING};
    // 通知可能出现在锁屏，只允许固定事件，不传递用户或工程内容。
    let text = match (event, english) {
        ("question", true) => "The Agent has a question for you.",
        ("question", false) => "Agent 有问题等待你回答。",
        ("review", true) => "A proposal is ready for review.",
        ("review", false) => "候选方案已生成，等待审查。",
        ("done", true) => "The Agent finished your task.",
        ("done", false) => "Agent 任务已完成。",
        _ => return Err("未知通知类型".into()),
    };
    let show = || -> windows::core::Result<()> {
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("com.barstride.studio"))?;
        // 初次发送前系统可能尚未创建通知设置项。直接交给 Windows 按用户偏好决定是否展示。
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(format!(r#"<toast><visual><binding template="ToastGeneric"><text>BarStride Studio</text><text>{text}</text></binding></visual><audio silent="true"/></toast>"#)))?;
        notifier.Show(&ToastNotification::CreateToastNotification(&xml)?)
    };
    show().map_err(|e| e.to_string())
}

#[tauri::command]
fn studio_open_data_directory() -> Result<String, String> {
    let dir = with_desktop(|desktop| Ok(desktop.data.clone()))?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("无法准备数据目录：{error}"))?;
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer.exe")
        .arg(&dir)
        .spawn()
        .map_err(|error| format!("无法打开数据目录：{error}"))?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open")
        .arg(&dir)
        .spawn()
        .map_err(|error| format!("无法打开数据目录：{error}"))?;
    #[cfg(all(unix, not(target_os = "macos")))]
    std::process::Command::new("xdg-open")
        .arg(&dir)
        .spawn()
        .map_err(|error| format!("无法打开数据目录：{error}"))?;
    Ok(dir.to_string_lossy().into_owned())
}

#[tauri::command]
fn studio_list_recent_projects() -> Result<Vec<PathBuf>, String> {
    with_desktop(|desktop| Ok(desktop.recent.available()))
}

#[tauri::command]
fn studio_choose_project(window: tauri::WebviewWindow, create: bool) -> Result<Option<PathBuf>, String> {
    let directory = with_desktop(|desktop| Ok(desktop.project.parent().map(PathBuf::from)))?;
    projects::choose(&window, directory.as_deref(), create).map_err(|error| error.to_string())
}

#[tauri::command]
fn studio_switch_project(path: PathBuf, create: bool, save_changes: Option<bool>) -> Result<Value, String> {
    with_desktop(|desktop| {
        if desktop.repair.upgrade().is_some() { return Err("音频修复尚未完成".into()); }
        if desktop.opening.is_some() {return Err("请等待当前工程打开".into());}
        if let Some(opened) = &mut desktop.opened {
            if !create && std::fs::canonicalize(&path).is_ok_and(|target| target == opened.project_file()) {
                return Ok(opened.snapshot());
            }
            opened.prepare_project_switch(save_changes).map_err(|error| error.to_string())?;
        }
        let mut next = StudioSession::open_project(path, create).map_err(|error| error.to_string())?;
        if let Some(previous) = &mut desktop.opened {
            previous.finish_leave().map_err(|e|e.to_string())?;
            desktop.opened.take();
            next.restore_project_device();
        }
        desktop.project = next.project_file().to_path_buf();
        let _ = desktop.recent.remember(&desktop.project);
        let snapshot = next.snapshot();
        desktop.bridge = Some(live::Bridge::start(&desktop.app, &desktop.project));
        desktop.opened = Some(next);
        Ok(snapshot)
    })
}

// 同步命令在桌面主线程执行，Tracktion 的 Edit 和设备由同一线程管理。
#[tauri::command]
fn studio_presets(op: String, input: Value) -> Result<Value, String> {
    with_session(|s| {
        let result = match op.as_str() {
            "list" => s.list_personal_presets(serde_json::from_value(input).map_err(|e| e.to_string())?),
            "propose" => s.propose_personal_preset(serde_json::from_value(input).map_err(|e| e.to_string())?),
            "review" => s.review_personal_preset(input["preset_id"].as_str().ok_or("缺少音色")?, input["approve"].as_bool().ok_or("缺少确认")?),
            _ => return Err("未知个人音色操作".into()),
        };
        result.map_err(|e| e.to_string())
    })
}

#[tauri::command]
fn studio_matched_variants(review:String,first_bar:u32)->Result<tauri::ipc::Response,String>{
    with_session(|s|s.matched_variants(&review,first_bar).map(tauri::ipc::Response::new).map_err(|e|e.to_string()))
}

#[tauri::command]
fn studio_preset_audio(id:String)->Result<tauri::ipc::Response,String>{
    with_session(|s|{
        let path=s.preview_personal_preset(&id).map_err(|e|e.to_string())?;
        std::fs::read(path).map(tauri::ipc::Response::new).map_err(|e|e.to_string())
    })
}

#[tauri::command]
fn studio_snapshot(pattern_base: Option<u64>) -> Result<Value, String> {
    with_session(|session| {
        session.refresh_instruments();
        Ok(session.desktop_snapshot(pattern_base))
    })
}

#[tauri::command]
fn studio_isolated_status()->Result<Vec<Value>,String>{
    with_session(|s|Ok(s.isolated_status()))
}

#[tauri::command]
fn studio_activity() -> Result<Value, String> {
    with_session(|session| {
        session.poll();
        Ok(session.activity())
    })
}

#[tauri::command]
fn studio_transport() -> Result<TransportView, String> {
    with_session(|session| {
        session.poll();
        Ok(session.transport())
    })
}

#[tauri::command]
fn studio_analyze_section_harmony(section: u32) -> Result<Value, String> {
    with_session(|session| {
        session
            .analyze_section_harmony(section)
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
fn studio_sample_slices(track: u32, key: u8, count: u8, transient: bool) -> Result<Value, String> {
    with_session(|session| session.sample_slices(track, key, count, transient).map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_library(remove:Option<String>) -> Result<Option<String>,String> {
    let folder=if remove.is_none() {
        with_session(|s|s.choose_media("stems").map_err(|e|e.to_string()))?.map(PathBuf::from)
    } else {None};
    barstride_studio::studio::media_library::register(folder,remove).map_err(|e|e.to_string())
}

#[tauri::command]
async fn studio_media_library(app:tauri::AppHandle, request:barstride_studio::studio::media_library::Query) -> Result<Value,String> {
    let (tx,rx)=std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _=tx.send(with_session(|s|s.prepare_library(request,true).map_err(|e|e.to_string())));
    }).map_err(|e|e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let browse=rx.recv().map_err(|_|"工作台已关闭".to_string())??;
        browse.read().map_err(|e|e.to_string())
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
fn studio_choose_video() -> Result<Option<String>,String> {
    with_session(|session| session.choose_media("video").map_err(|e|e.to_string()))
}

#[tauri::command]
fn studio_video_timeline(project: std::path::PathBuf, timeline: Option<barstride_studio::studio::video::Timeline>) -> Result<Value,String> {
    with_session(|s| s.video_timeline(&project, timeline).map_err(|e| e.to_string()))
}

#[tauri::command]
async fn studio_video_index(video:std::path::PathBuf) -> Result<Value,String> {
    tauri::async_runtime::spawn_blocking(move || barstride_studio::studio::video::index(&video)
        .map_err(|e|e.to_string())).await.map_err(|e|e.to_string())?
}

async fn soundtrack(app:tauri::AppHandle,audio:std::path::PathBuf,start:u32)
    ->Result<barstride_studio::studio::video::Soundtrack,String> {
    let (tx,rx)=std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _=tx.send(with_session(|s|s.video_audio(start,audio).map_err(|e|e.to_string())));
    }).map_err(|e|e.to_string())?;
    tauri::async_runtime::spawn_blocking(move ||rx.recv()).await.map_err(|e|e.to_string())?
        .map_err(|_|"工作台已关闭".to_string())?
}

#[tauri::command]
async fn studio_video_audio(app:tauri::AppHandle,audio:std::path::PathBuf,start:u32,duration_us:u64)->Result<Value,String> {
    let source=soundtrack(app,audio,start).await?;
    tauri::async_runtime::spawn_blocking(move ||source.inspect(duration_us).map_err(|e|e.to_string()))
        .await.map_err(|e|e.to_string())?
}

#[tauri::command]
async fn studio_mux_video(app:tauri::AppHandle,video:std::path::PathBuf,audio:std::path::PathBuf,start:u32,fingerprint:String,cuts:Option<Vec<barstride_studio::studio::video::Cut>>,audio_check:Value) -> Result<Value,String> {
    let path=audio.with_extension("mp4");
    let source=soundtrack(app,audio,start).await?;
    tauri::async_runtime::spawn_blocking(move || barstride_studio::studio::video::mux(&video,source,&path,Some(&audio_check),Some(&fingerprint),cuts.as_deref())
        .map_err(|e|e.to_string())).await.map_err(|e|e.to_string())?
}

#[tauri::command]
fn studio_time_map(input:barstride_studio::studio::time_map::TimeQuery) -> Result<Value,String> {
    with_session(|session| session.time_map(input).map_err(|e|e.to_string()))
}

#[tauri::command]
fn studio_voice_guides(clip:Option<u32>,offset:Option<usize>) -> Result<Value,String> {
    with_session(|s|s.voice_guides(clip,offset.unwrap_or_default()).map_err(|e|e.to_string()))
}

#[tauri::command]
async fn studio_voice_guide(app:tauri::AppHandle, clip:Option<u32>, pad:Option<(u32,u8)>, from:u64, to:u64, rendered:bool, phrase:Option<Vec<barstride_studio::studio::audio_index::PhraseNote>>) -> Result<Value,String> {
    let (tx,rx) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(with_session(|session| session.voice_source(clip,pad,from,to,rendered).map_err(|e|e.to_string())));
    }).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let source=rx.recv().map_err(|_| "工作台已关闭".to_string())??;
        source.analyze(phrase).map_err(|e|e.to_string())
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
async fn studio_repair_audio(app: tauri::AppHandle, query: barstride_studio::studio::repair_clip::RepairQuery) -> Result<Value,String> {
    let (tx,rx) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(with_session(|session| session.repair_source(query).map_err(|e| e.to_string())));
    }).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        rx.recv().map_err(|_| "工作台已关闭".to_string())??.preview().map_err(|e| e.to_string())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn studio_commit_repair(app: tauri::AppHandle, action: Action, review_id: Option<String>, pattern_base: Option<u64>, sent_ms: Option<u64>) -> Result<Value, String> {
    let (tx,rx) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(with_desktop(|desktop| {
            if desktop.repair.upgrade().is_some() { return Err("音频修复尚未完成".into()); }
            let session = desktop.opened.as_ref().ok_or("工程尚未完成加载")?;
            let source = session.repair_edit_source(action).map_err(|e| e.to_string())?;
            let guard = std::sync::Arc::new(());
            desktop.repair = std::sync::Arc::downgrade(&guard);
            Ok((source, guard))
        }));
    }).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let (source, guard) = rx.recv().map_err(|_| "工作台已关闭".to_string())??;
        let prepared = source.prepare_edit().map_err(|e| e.to_string())?;
        let (tx,rx) = std::sync::mpsc::sync_channel(1);
        app.run_on_main_thread(move || {
            let reply = studio_dispatch(prepared, review_id, pattern_base, sent_ms);
            drop(guard);
            let _ = tx.send(reply);
        }).map_err(|e| e.to_string())?;
        rx.recv().map_err(|_| "工作台已关闭".to_string())?
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn studio_audio_waveform(clip: u32) -> Result<Value, String> {
    with_session(|session| {
        session
            .audio_waveform(clip)
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
fn studio_effect_parameters(track: u32) -> Result<Value, String> {
    with_session(|session| {
        session
            .effect_parameters(track)
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
fn studio_dispatch(action: Action, review_id: Option<String>, pattern_base: Option<u64>, sent_ms: Option<u64>) -> Result<Value, String> {
    if matches!(action, Action::RepairAudio { prepared: None, .. }) {
        return Err("音频修复请使用 studio_commit_repair".into());
    }
    let received=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|v|v.as_millis() as u64);
    let queued_ms=received.zip(sent_ms).and_then(|(now,sent)|now.checked_sub(sent));
    with_session(|session| {
        let began=std::time::Instant::now();
        let created = session
            .checked_dispatch(action, review_id.as_deref())
            .map_err(|error| error.to_string())?;
        let command_us=began.elapsed().as_micros() as u64;
        let snapshot=std::time::Instant::now();
        let mut reply = json!({ "created": created });
        reply["snapshot"] = session.desktop_snapshot(pattern_base);
        reply["timings"]=json!({"queue_ms":queued_ms,"command_us":command_us,"snapshot_us":snapshot.elapsed().as_micros() as u64});
        Ok(reply)
    })
}

#[tauri::command]
fn studio_drop_drum_pad(request: tauri::ipc::Request<'_>) -> Result<Value, String> {
    let field = |field: &str| request.headers().get(field).and_then(|value| value.to_str().ok()).ok_or("鼓垫缺少录入参数");
    let track = field("x-barstride-track")?.parse().map_err(|_| "轨道 ID 无效")?;
    let key = field("x-barstride-key")?.parse().map_err(|_| "鼓垫音高无效")?;
    let name: String = serde_json::from_str(field("x-barstride-name")?).map_err(|_| "采样文件名无效")?;
    let tauri::ipc::InvokeBody::Raw(wav) = request.body() else { return Err("需要 WAV 文件内容".into()); };
    with_session(|session| {
        session.set_drum_pad_bytes(track, key, &name, wav).map_err(|error| error.to_string())?;
        Ok(session.snapshot())
    })
}

#[tauri::command]
fn studio_preview_note(track: u32, pitch: u32, velocity: u32) -> Result<(), String> {
    with_session(|session| session.dispatch(Action::PreviewNote { track, pitch, velocity })
        .map(|_| ())
        .map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_computer_midi_note(track: u32, pitch: u32, velocity: u32) -> Result<(), String> {
    with_session(|session| session.computer_midi_note(track, pitch, velocity).map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_vst3() -> Result<Option<String>, String> {
    with_session(|session| session.choose_vst3().map_err(|error| error.to_string()))
}

#[tauri::command]
async fn studio_vst3_presence(paths: Vec<String>) -> Result<Vec<&'static str>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .iter()
            .map(|value| {
                let path = std::path::Path::new(value);
                if !path.is_absolute()
                    || !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("vst3"))
                {
                    return "unreadable";
                }
                match path.metadata() {
                    Ok(meta) if meta.is_file() || meta.is_dir() => "present",
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => "missing",
                    _ => "unreadable",
                }
            })
            .collect()
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn studio_import_midi(path: std::path::PathBuf, start: u32) -> Result<serde_json::Value, String> {
    with_session(|session| session.import_midi(&path, start).map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_midi() -> Result<Option<String>, String> {
    with_session(|session| session.choose_media("midi").map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_audio() -> Result<Option<String>, String> {
    with_session(|session| session.choose_media("audio").map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_stems_directory() -> Result<Option<String>, String> {
    with_session(|session| session.choose_media("stems").map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_sfz() -> Result<Option<String>, String> {
    with_session(|session| session.choose_media("sfz").map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_choose_wav() -> Result<Option<String>, String> {
    with_session(|session| session.choose_wav().map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_automation_sample(action: Action) -> Result<(), String> {
    if !matches!(action, Action::WriteAutomation {release:false,..}) {
        return Err("只接受自动化采样".into());
    }
    with_session(|s| s.dispatch(action).map(|_| ()).map_err(|e|e.to_string()))
}

#[tauri::command]
fn studio_preview_mix(track: u32, mix: Mix) -> Result<(), String> {
    with_session(|session| {
        session
            .preview_mix(track, mix)
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
fn studio_preview_master(db: Option<i32>) -> Result<(), String> {
    with_session(|session| {
        session
            .preview_master(db)
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
fn studio_preview_plugin_parameter(
    track: u32,
    instrument: bool,
    effect_id: Option<u32>,
    parameter: u32,
    value: Option<f32>,
) -> Result<(), String> {
    with_session(|session| {
        session
            .preview_plugin_parameter(track, instrument, effect_id, parameter, value)
            .map_err(|error| error.to_string())
    })
}

#[tauri::command]
fn studio_surge_patches(search: String, offset: usize) -> Result<Value, String> {
    use barstride_studio::studio::surge;
    surge::list(surge::Query { search: Some(search), offset: Some(offset), limit: Some(32) })
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn studio_instrument_preview(profile_id: Option<String>, vst3_path: Option<String>) -> Result<(), String> {
    with_session(|session| session.play_instrument_preview(profile_id.as_deref(), vst3_path.as_deref()).map_err(|error| error.to_string()))
}

#[tauri::command]
fn studio_stop_instrument_preview() -> Result<(), String> {
    with_session(|session| { session.stop_instrument_preview(); Ok(()) })
}

#[tauri::command]
fn studio_preview_instrument_macro(track: u32, macro_id: InstrumentMacro, value: Option<u8>) -> Result<(), String> {
    with_session(|session| session.preview_instrument_macro(track, macro_id, value).map_err(|error| error.to_string()))
}

fn confirm_close(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_YESNOCANCEL, MB_DEFBUTTON3, MB_ICONWARNING, MB_ICONERROR, IDYES, IDNO};
    let owner=app.get_webview_window(&app.config().app.windows[0].label)
        .and_then(|w|w.hwnd().ok()).map_or(std::ptr::null_mut(), |h| h.0);
    let ask=|message:&str,flags| {
        let text:Vec<_>=message.encode_utf16().chain([0]).collect();
        // 所有字符串和窗口句柄在同步对话框返回前有效。
        let title:Vec<_>="BarStride Studio".encode_utf16().chain([0]).collect();
        unsafe {MessageBoxW(owner,text.as_ptr(),title.as_ptr(),flags)}
    };
    SESSION.with(|slot| {
        // 原生对话框有自己的消息循环，重复关闭不能再弹第二个。
        let Ok(mut state)=slot.try_borrow_mut() else {return false};
        let Some(desktop)=state.as_mut() else {return true};
        if desktop.repair.upgrade().is_some() { return false; }
        let Some(session)=desktop.opened.as_mut() else {return true};
        match session.request_close(|| match ask(
            "工程有未保存的修改。关闭前要保存吗？\n\n是：保存并关闭\n否：放弃未保存修改并关闭\n取消：继续编辑",
            MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON3) {
                IDYES=>Some(true), IDNO=>Some(false), _=>None
            }) {
            Ok(true)=>{desktop.bridge.take(); desktop.opened.take(); true},
            Ok(false)=>false,
            Err(e)=>{ask(&format!("工程仍保持打开。\n{e}"), MB_ICONERROR); false}
        }
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref().is_some_and(|arg| arg == "--barstride-offline") {
        return barstride_studio::studio::render::run_export_worker();
    }
    if first.as_deref().is_some_and(|arg| arg == "--barstride-difference") {
        return barstride_studio::studio::workbench::run_difference_worker();
    }
    if first.as_deref().is_some_and(|arg| arg == "--barstride-vst3-probe") {
        let path = PathBuf::from(args.next().ok_or("请指定 VST3 文件")?);
        let result = barstride_studio::studio::engine::Engine::probe_vst3(&path)?;
        println!("{}", serde_json::to_string(&result)?);
        return Ok(());
    }
    let data = std::path::absolute(installed_data_directory().unwrap_or_else(|| PathBuf::from(".barstride")))?;
    let recent = projects::RecentProjects::new(&data);
    let saved_window = window_state::WindowState::load(&data);
    let first = if first.as_deref().is_some_and(|a| a == "--safe-plugins") { args.next() } else { first };
    let project = first.map(PathBuf::from).or_else(|| recent.available().into_iter().next())
        .unwrap_or_else(|| data.join("studio/project.bar"));
    let project = std::path::absolute(project)?;
    let profile = std::path::absolute(data.join("webview-data"))?;
    let app = tauri::Builder::default()
        .setup(move |app| {
            SESSION.with(|slot| *slot.borrow_mut() = Some(Desktop {
                app: app.handle().clone(), bridge: None,
                data, project, opening: None, opened: None, repair: Default::default(), recent, window: saved_window,
            }));
            let config = &app.config().app.windows[0];
            let min_logical = (config.min_width.unwrap_or(800.0), config.min_height.unwrap_or(560.0));
            let window = tauri::WebviewWindowBuilder::from_config(app, config)?
                .visible(false)
                .data_directory(profile.clone())
                .build()?;
            let _ = with_desktop(|desktop| {
                desktop.window.apply(&window, min_logical);
                Ok(())
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            studio_startup,
            studio_app_info,
            studio_open_reference,
            studio_notify,
            resources::studio_resources,
            resources::studio_cancel_download,
            studio_open_data_directory,
            studio_snapshot,
            studio_presets,
            studio_preset_audio,
            studio_matched_variants,
            studio_list_recent_projects,
            studio_choose_project,
            studio_switch_project,
            studio_activity,
            studio_isolated_status,
            studio_transport,
            studio_analyze_section_harmony,
            studio_audio_waveform,
            studio_repair_audio,
            studio_commit_repair,
            studio_choose_video,
            studio_choose_library,
            studio_media_library,
            studio_video_index,
            studio_video_timeline,
            studio_video_audio,
            studio_mux_video,
            studio_time_map,
            studio_voice_guide,
            studio_voice_guides,
            studio_effect_parameters,
            studio_sample_slices,
            studio_dispatch,
            studio_drop_drum_pad,
            studio_preview_note,
            studio_computer_midi_note,
            studio_choose_vst3,
            studio_vst3_presence,
            studio_choose_wav,
            studio_choose_sfz,
            studio_choose_midi,
            studio_import_midi,
            studio_choose_audio,
            studio_choose_stems_directory,
            studio_automation_sample,
            studio_preview_mix,
            studio_preview_master,
            studio_preview_plugin_parameter,
            studio_surge_patches,
            studio_instrument_preview,
            studio_stop_instrument_preview,
            studio_preview_instrument_macro,
        ])
        .build(tauri::generate_context!())?;
    app.run(|app, event| {
        use tauri::Manager;
        let main_label = &app.config().app.windows[0].label;
        match event {
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_),
                ..
            } if &label == main_label => {
                if let Some(window) = app.get_webview_window(&label) {
                    let _ = with_desktop(|desktop| {
                        desktop.window.capture(&window);
                        Ok(())
                    });
                }
            }
            tauri::RunEvent::WindowEvent {label,event:tauri::WindowEvent::CloseRequested {api,..},..}
                if &label == main_label => {
                if let Some(window) = app.get_webview_window(&label) {
                    let _ = with_desktop(|desktop| {
                        desktop.window.capture(&window);
                        Ok(())
                    });
                }
                if !confirm_close(app) {
                    api.prevent_close();
                } else {
                    let _ = with_desktop(|desktop| {
                        desktop.window.save();
                        Ok(())
                    });
                }
            }
            tauri::RunEvent::ExitRequested {api,..} => {
                if !confirm_close(app) {
                    api.prevent_exit();
                } else {
                    let _ = with_desktop(|desktop| {
                        desktop.window.save();
                        Ok(())
                    });
                }
            }
            tauri::RunEvent::Exit => {
                SESSION.with(|slot| {
                    if let Some(mut desktop) = slot.borrow_mut().take() {
                        desktop.window.save();
                        if let Some(mut session) = desktop.opened.take() {
                            session.close();
                        }
                    }
                });
            }
            _ => {}
        }
    });
    Ok(())
}
