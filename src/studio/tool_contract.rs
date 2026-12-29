//! CLI 和制作工具共享的修复入口。保留领域原文与批次定位，调用者按 code 决定下一步。
use serde_json::{Value, json};

use super::candidate::CandidateGroup;
use crate::project::{Result, ensure};

pub const BATCH_LEVELS: [usize;4] = [24,32,40,48];
pub const CANDIDATE_LEVELS: [usize;4] = [128,152,176,200];
pub const MAX_BATCH: usize = BATCH_LEVELS[3];
pub const MAX_GROUPS: usize = CANDIDATE_LEVELS[3];
pub const TOOL_CALLS: u32 = 24;
pub const AUDIO_EXCERPTS: usize = 4;
#[derive(Clone, Copy, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupLimits {
    pub batch: usize,
    pub candidate: usize,
}

impl Default for GroupLimits {
    fn default() -> Self {
        Self {
            batch: BATCH_LEVELS[0],
            candidate: CANDIDATE_LEVELS[0],
        }
    }
}
impl GroupLimits {
    fn path() -> std::path::PathBuf {
        super::devices::preferences().with_extension("groups.json")
    }
    fn validate(self) -> Result<()> {
        ensure(
            BATCH_LEVELS.contains(&self.batch)
                && CANDIDATE_LEVELS.contains(&self.candidate),
            "单批可选 24、32、40、48 组，单候选可选 128、152、176、200 组",
        )
    }
    pub(super) fn load() -> Self {
        let path = Self::path();
        if !path.exists() {
            return Self::default();
        }
        match std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(|v| {
                // 旧档与新档的候选上限不重叠，按整对偏好一次性迁移，重试不会再次翻倍。
                if matches!(v.batch, 12|16|20|24) && matches!(v.candidate, 64|76|88|100) {
                    let next = Self { batch:v.batch*2, candidate:v.candidate*2 };
                    if let Err(e) = next.save() { eprintln!("操作组上限迁移未落盘，下次重试：{e}"); }
                    return next;
                }
                v
            })
            .filter(|v| v.validate().is_ok())
        {
            Some(v) => v,
            None => {
                eprintln!("无法读取操作组上限，已使用默认值");
                Self::default()
            }
        }
    }
    pub(super) fn save(self) -> Result<()> {
        self.validate()?;
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::project::write_file(&path, |file| Ok(serde_json::to_writer(file, &self)?))
    }
    pub(super) fn check(
        self,
        groups: &[CandidateGroup],
        count: usize,
        extra: [usize; 2],
    ) -> Result<()> {
        budget("candidate_groups", groups.len(), count, self.candidate)?;
        let [items, bytes] = usage(groups);
        budget("batch_items", items, extra[0], MAX_BATCH_ITEMS)?;
        budget("batch_bytes", bytes, extra[1], MAX_BATCH_BYTES)
    }
}

pub(super) fn usage(groups: &[CandidateGroup]) -> [usize; 2] {
    groups.iter().fold([0, 0], |[items, bytes], g| {
        let cost = g.cost();
        [items.saturating_add(cost[0]), bytes.saturating_add(cost[1])]
    })
}

pub(super) fn cost(name: &str, args: &Value, deps: usize) -> [usize; 2] {
    fn items(v: &Value) -> usize {
        match v {
            Value::Array(a) => a.len() + a.iter().map(items).sum::<usize>(),
            Value::Object(o) => o.values().map(items).sum(),
            _ => 0,
        }
    }
    [
        items(args) + deps,
        name.len() + args.to_string().len() + deps * 4,
    ]
}
pub const MAX_LINE: usize = 4 * 1024 * 1024;
pub const MAX_BATCH_BYTES: usize = 1024 * 1024;
pub const MAX_BATCH_ITEMS: usize = 32768;

#[derive(Debug)]
pub struct Fault {
    info: Value,
    message: String,
}
impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Fault {}

pub fn fault(code: &str, recovery: &str, message: &str) -> Box<dyn std::error::Error> {
    Box::new(Fault {
        info: json!({"code":code,"recovery":recovery}),
        message: message.into(),
    })
}

pub fn budget(
    kind: &str,
    used: usize,
    requested: usize,
    limit: usize,
) -> crate::project::Result<()> {
    let remaining = limit.saturating_sub(used);
    if used <= limit && requested <= remaining {
        return Ok(());
    }
    Err(Box::new(Fault {
        message: format!("超过预算 {kind}，已用 {used}，请求 {requested}，上限 {limit}"),
        info: json!({"code":"BUDGET_EXHAUSTED","recovery":"reduce_scope","resource":kind,
            "used":used,"requested":requested,"remaining":remaining,"limit":limit}),
    }))
}

pub fn version_id(kind: &str, hash: &[u8]) -> String {
    use std::fmt::Write;
    let mut id = format!("{kind}-1-");
    for byte in hash {
        write!(id, "{byte:02x}").expect("写入字符串");
    }
    id
}

pub(super) fn at_step(step:usize,error:Box<dyn std::error::Error>)->Box<dyn std::error::Error>{
    let mut info=error_info(error.as_ref());
    info["step"]=json!(step);
    Box::new(Fault{info,message:format!("音乐脚本第 {step} 步：{error}")})
}

pub fn error_info(error: &(dyn std::error::Error + 'static)) -> Value {
    if let Some(fault) = error.downcast_ref::<Fault>() {
        return fault.info.clone();
    }
    let text = error.to_string();
    let has = |parts: &[&str]| parts.iter().any(|part| text.contains(part));
    let (code, recovery) = if error.is::<serde_json::Error>() {
        ("INVALID_ARGUMENT", "capabilities")
    } else if has(&["参数已不可用"]) {
        ("MISSING_OBJECT", "inspect_plugin_parameters")
    } else if has(&["OUT_OF_SCOPE", "超出授权", "超出选区"]) {
        ("OUT_OF_SCOPE", "request_scope")
    } else if has(&[
        "已变化",
        "已过期",
        "版本不一致",
        "修订不一致",
        "重新生成候选",
    ]) {
        ("STALE_CONTEXT", "snapshot")
    } else if has(&["锁定", "已冻结", "请先解冻"]) {
        ("LOCKED_OBJECT", "inspect_song")
    } else if has(&["预算", "累计上限", "每批最多", "最多 30 秒"]) {
        ("BUDGET_EXHAUSTED", "reduce_scope")
    } else if has(&["未知命令", "未知提案工具", "不支持", "未知工具"]) {
        ("UNSUPPORTED_CAPABILITY", "capabilities")
    } else if has(&["请先选择", "请先载入", "请确认", "需要确认", "请先结束"]) {
        ("NEEDS_USER_INPUT", "ask_user")
    } else if has(&["未找到", "不存在", "找不到", "没有候选", "没有可试听的候选"])
    {
        ("MISSING_OBJECT", "inspect_song")
    } else if error.is::<std::io::Error>() {
        ("IO_FAILURE", "check_storage")
    } else if has(&[
        "渲染失败",
        "音频设备",
        "播放同步失败",
        "无法加载",
        "Tracktion",
    ]) {
        ("ENGINE_FAILURE", "inspect_engine")
    } else {
        ("INVALID_ARGUMENT", "capabilities")
    };
    json!({"code":code, "recovery":recovery})
}
