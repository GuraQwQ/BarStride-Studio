//! 工作台设备偏好独立于工程。只保存驱动实际接受的配置。
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_char, c_void},
    fs,
    io::Write,
    path::PathBuf,
    ptr::NonNull,
};

use crate::project::{Result, ensure};
use libloading::Library;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TrackInput {
    pub track: u32,
    pub channel: u32,
    #[serde(default)]
    pub stereo: bool,
    #[serde(default)]
    pub armed: bool,
    #[serde(default)]
    pub monitor: Monitor,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all="snake_case")]
pub enum Monitor {
    #[default]
    Off,
    Auto,
    In,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeviceConfig {
    pub driver: String,
    #[serde(default)]
    pub input: String,
    pub output: String,
    #[serde(default)]
    pub input_channels: Vec<u32>,
    #[serde(default)]
    pub output_channels: Vec<u32>,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub buffer_size: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Driver {
    pub name: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub separate: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub input_names: Vec<String>,
    pub output_names: Vec<String>,
    pub sample_rates: Vec<u32>,
    pub buffer_sizes: Vec<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceReport {
    pub active: Option<DeviceConfig>,
    pub drivers: Vec<Driver>,
    pub capabilities: DeviceCapabilities,
    pub input_latency: u32,
    pub output_latency: u32,
    pub hosted: bool,
    pub error: String,
    pub saved: Option<DeviceConfig>,
}

type DeviceCall = unsafe extern "C" fn(*mut c_void, *const c_char, u32) -> *const c_char;
pub(super) struct DeviceApi(DeviceCall);

pub struct DeviceControl {
    handle: NonNull<c_void>,
    call: DeviceCall,
    path: PathBuf,
    hosted: bool,
    configured: Cell<bool>,
    cache: RefCell<Option<DeviceReport>>,
}

pub(super) fn preferences() -> PathBuf {
    if let Some(path) = std::env::var_os("BARSTRIDE_AUDIO_CONFIG") {
        return path.into();
    }
    super::agent_worker::installed_data_directory()
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .ancestors()
                .find(|path| path.file_name().is_some_and(|name| name == ".barstride"))
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(".barstride"))
        .join("audio-device.json")
}

impl DeviceApi {
    pub(super) fn open(self, handle: NonNull<c_void>, hosted: bool) -> DeviceControl {
        let devices = DeviceControl {
            handle,
            call: self.0,
            path: preferences(),
            hosted,
            configured: Cell::new(false),
            cache: RefCell::default(),
        };
        if !hosted && let Err(error) = devices.restore() {
            devices
                .cache
                .borrow_mut()
                .get_or_insert_with(DeviceReport::default)
                .error = error.to_string();
        }
        devices
    }
}

impl DeviceControl {
    pub(super) fn load(library: &Library) -> Result<DeviceApi> {
        Ok(DeviceApi(unsafe { *library.get(b"ma_audio_devices")? }))
    }

    pub fn status(&self) -> Option<DeviceReport> {
        self.cache.borrow().clone()
    }

    fn read_saved(&self) -> Result<Option<DeviceConfig>> {
        if self.hosted {
            return Ok(None);
        }
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).map_err(|error| format!("音频设备偏好无效：{error}"))?,
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("无法读取音频设备偏好：{error}").into()),
        }
    }

    fn request(&self, config: Option<&DeviceConfig>, operation: u32) -> Result<DeviceReport> {
        let body = CString::new(serde_json::to_vec(&config)?)?;
        // 适配层复用会话内的响应缓冲，在下一次调用前解析完整副本。
        let raw = unsafe { (self.call)(self.handle.as_ptr(), body.as_ptr(), operation) };
        ensure(!raw.is_null(), "无法查询音频设备")?;
        let mut report: DeviceReport = serde_json::from_slice(unsafe { CStr::from_ptr(raw) }.to_bytes())?;
        match self.read_saved() {
            Ok(saved) => report.saved = saved,
            Err(error) if operation == 0 && report.error.is_empty() => report.error = error.to_string(),
            Err(_) => {}
        }
        self.cache.replace(Some(report.clone()));
        Ok(report)
    }

    pub fn inspect(&self, probe: Option<&DeviceConfig>) -> Result<DeviceReport> {
        self.request(probe, 0)
    }

    pub fn restore(&self) -> Result<()> {
        if let Some(saved) = self.read_saved()? {
            let report = self.request(Some(&saved), 1)?;
            ensure(report.error.is_empty(), &report.error)?;
            self.configured.set(true);
        } else if self.cache.borrow().is_some() {
            self.inspect(None)?;
        }
        Ok(())
    }

    pub fn apply(&self, config: &DeviceConfig) -> Result<DeviceReport> {
        ensure(!self.hosted, "测试音频设备不支持硬件切换")?;
        let before = self.inspect(None)?;
        let parent = self.path.parent().ok_or("音频设备偏好路径无效")?;
        fs::create_dir_all(parent)?;
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        let mut report = self.request(Some(config), 1)?;
        ensure(report.error.is_empty(), &report.error)?;
        let active = report.active.as_ref().ok_or("音频设备未打开")?;
        let save = || -> Result<()> {
            serde_json::to_writer_pretty(&mut pending, &active)?;
            pending.flush()?;
            pending.as_file().sync_all()?;
            pending.persist(&self.path)?;
            Ok(())
        };
        if let Err(error) = save() {
            // 偏好文件不可读时仍需恢复本会话之前的录音输入策略。
            let explicit = self.configured.get() && before.active.is_some();
            let rollback = self.request(before.active.as_ref(), if explicit { 1 } else { 2 })?;
            let mut message = format!("无法保存音频设备偏好：{error}");
            if !rollback.error.is_empty() {
                message.push_str(&format!("；恢复原设备失败：{}", rollback.error));
            }
            if let Some(report) = self.cache.borrow_mut().as_mut() {
                report.error = message.clone();
            }
            return Err(message.into());
        }
        self.configured.set(true);
        report.saved = report.active.clone();
        self.cache.replace(Some(report.clone()));
        Ok(report)
    }
}
