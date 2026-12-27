use super::{controls::Settings, *};
use std::{
    cell::RefCell,
    collections::HashSet,
    ops::{Deref, DerefMut},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

const DEFAULT_ID: &str = "default";
const DEFAULT_TITLE: &str = "默认制作对话";
const NEW_TITLE: &str = "新制作对话";

pub(super) type SharedStore = Rc<RefCell<ConversationStore>>;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct ThreadState(Rc<Transcript>);

impl Deref for ThreadState {
    type Target = Transcript;

    fn deref(&self) -> &Transcript {
        &self.0
    }
}

impl DerefMut for ThreadState {
    fn deref_mut(&mut self) -> &mut Transcript {
        Rc::make_mut(&mut self.0)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ConversationStore {
    version: u32,
    #[serde(default)]
    pub(super) memory_disabled: bool,
    #[serde(default)]
    pub(super) quota: Quota,
    #[serde(default)]
    memory_sources: std::collections::BTreeMap<String, String>,
    active_id: String,
    threads: Vec<ConversationThread>,
    #[serde(default)]
    next_id: u64,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(super) struct Quota {
    pub tasks: Option<u64>,
    pub tokens: Option<u64>,
    pub tasks_used: u64,
    pub tokens_used: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct ConversationThread {
    id: String,
    title: String,
    #[serde(default)]
    auto_title: bool,
    pinned: bool,
    created_at: u64,
    updated_at: u64,
    state: ThreadState,
}

impl ConversationThread {
    fn new(id: String, title: Option<String>, state: ThreadState, timestamp: u64) -> Self {
        let first_title = first_title(&state);
        Self {
            id,
            auto_title: title.is_none() && first_title.is_none(),
            title: title.or(first_title).unwrap_or_else(|| NEW_TITLE.into()),
            pinned: false,
            created_at: timestamp,
            updated_at: timestamp,
            state,
        }
    }
}

fn first_title(state: &Transcript) -> Option<String> {
    state.entries.iter().find_map(|entry| {
        let text = entry.text.trim();
        (entry.role == Role::User && !text.is_empty()).then(|| text.chars().take(20).collect())
    })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl ConversationStore {
    fn single(state: ThreadState, timestamp: u64) -> Self {
        let mut thread = ConversationThread::new(DEFAULT_ID.into(), None, state, timestamp);
        if thread.auto_title {
            thread.title = DEFAULT_TITLE.into();
        }
        Self {
            version: 2,
            memory_disabled: false,
            quota:Quota::default(),
            memory_sources: Default::default(),
            active_id: thread.id.clone(),
            threads: vec![thread],
            next_id: 0,
        }
    }

    fn from_value(mut value: Value, timestamp: u64) -> Result<Self> {
        fn migrate(value: &mut Value) -> Result<()> {
            if value.get("schema").is_some() && value.get("tracks").is_some() && value.get("patterns").is_some() {
                crate::studio::song::migrate_snapshot_fields(value)?;
            } else {
                crate::studio::song::migrate_timing_fields(value)?;
            }
            match value {
                Value::Object(items) => for item in items.values_mut() { migrate(item)?; },
                Value::Array(items) => for item in items { migrate(item)?; },
                _ => (),
            }
            Ok(())
        }
        migrate(&mut value)?;
        if value.get("version").is_none() && value.get("threads").is_none() {
            return Ok(Self::single(serde_json::from_value(value)?, timestamp));
        }
        let mut store: Self = serde_json::from_value(value)?;
        ensure(store.version == 2, "此版本无法读取会话文件")?;
        let mut ids = HashSet::new();
        ensure(
            store
                .threads
                .iter()
                .all(|thread| !thread.id.is_empty() && ids.insert(&thread.id)),
            "制作对话标识无效或重复",
        )?;
        ensure(ids.contains(&store.active_id), "当前制作对话不存在")?;
        store.next_id = store.next_id.max(
            store
                .threads
                .iter()
                .filter_map(|thread| thread.id.strip_prefix("thread-")?.parse().ok())
                .max()
                .unwrap_or_default(),
        );
        Ok(store)
    }

    fn add(&mut self, title: Option<String>) -> Result<()> {
        self.next_id = self.next_id.checked_add(1).ok_or("会话标识已用尽")?;
        self.active_id = format!("thread-{}", self.next_id);
        self.threads.push(ConversationThread::new(
            self.active_id.clone(),
            title,
            ThreadState::default(),
            now(),
        ));
        Ok(())
    }

    fn position(&self, id: &str) -> Result<usize> {
        self.threads
            .iter()
            .position(|thread| thread.id == id)
            .ok_or("未找到制作对话".into())
    }

    fn ordered(&self) -> Vec<&ConversationThread> {
        let mut threads: Vec<_> = self.threads.iter().rev().collect();
        threads.sort_by_key(|thread| std::cmp::Reverse((thread.pinned, thread.updated_at)));
        threads
    }

    fn write(&self, path: &Path) -> Result<()> {
        write_file(path, |file| {
            use std::io::{BufWriter, Write};
            let mut buffer = BufWriter::new(file);
            serde_json::to_writer(&mut buffer, self)?;
            buffer.flush()?;
            Ok(())
        })
    }
}

pub(super) fn save_thread(
    store: &SharedStore,
    path: &Path,
    id: &str,
    state: &ThreadState,
) -> Result<()> {
    let mut store = store.borrow_mut();
    let index = store.position(id)?;
    let mut next = store.threads[index].clone();
    next.state = state.clone();
    next.updated_at = next.updated_at.max(now());
    if next.auto_title
        && let Some(title) = first_title(state)
    {
        next.title = title;
        next.auto_title = false;
    }
    let previous = std::mem::replace(&mut store.threads[index], next);
    if let Err(error) = store.write(path) {
        store.threads[index] = previous;
        return Err(error);
    }
    Ok(())
}

impl Conversation {
    pub fn update_memory_sources(&self, memory: &[String], additions: impl Iterator<Item = (String, String)>) {
        let mut store = self.store.borrow_mut();
        store.memory_sources.retain(|text, _| memory.contains(text));
        store.memory_sources.extend(additions);
    }
}

pub(in crate::studio) struct Conversations {
    file: PathBuf,
    store: SharedStore,
    sessions: Vec<Conversation>,
    load_failed: bool,
    settings: Settings,
}

impl Conversations {
    pub fn memory_enabled(&self) -> bool {
        !self.store.borrow().memory_disabled
    }

    pub fn set_memory_enabled(&mut self, enabled: bool) -> Result<()> {
        ensure(!self.load_failed, "会话文件无法读取")?;
        ensure(!self.busy(), "请先结束当前制作任务")?;
        let mut next = self.store.borrow().clone();
        next.memory_disabled = !enabled;
        next.write(&self.file)?;
        *self.store.borrow_mut() = next;
        Ok(())
    }

    pub(in crate::studio) fn check_package(path:&Path,refs:&mut std::collections::BTreeSet<String>,profiles:&mut std::collections::BTreeSet<String>)->Result<usize>{
        let bytes=fs::read(path)?;
        let data=serde_json::from_slice(bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(&bytes))?;
        crate::studio::project_assets::gather_audio_files(&data,refs);
        let store=ConversationStore::from_value(data,now())?;
        for thread in &store.threads{
            if let Some(team)=&thread.state.team {team.package_profiles(profiles)?;}
            if let Some(d)=&thread.state.draft {
                ensure(d.selected<d.variants.len(),"会话草稿选择的候选不存在")?;
                for (_,candidate) in &d.variants{candidate.collect_instruments(profiles);}
            }
            for goal in thread.state.goal.iter().chain(&thread.state.past_goals) {
                for checkpoint in &goal.checkpoints{checkpoint.candidate.collect_instruments(profiles);}
            }
            if let Some(goal)=&thread.state.goal && let Some(id)=goal.active {
                ensure(goal.checkpoint(id).is_some(),"会话目标引用的存档不存在")?;
            }
        }
        Ok(store.threads.len())
    }

    pub fn memory_sources(&self, memory: &[String]) -> Vec<Option<String>> {
        let store = self.store.borrow();
        memory.iter().map(|text| store.memory_sources.get(text).cloned()).collect()
    }

    pub fn open(project_path: &Path) -> Self {
        let file = project_path.with_extension("agent.json");
        let loaded = (|| match fs::read(&file) {
            Ok(bytes) => {
                let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
                let created = fs::metadata(&file)
                    .and_then(|metadata| metadata.modified())
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or_else(now, |duration| duration.as_secs());
                ConversationStore::from_value(serde_json::from_slice(bytes)?, created)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(ConversationStore::single(ThreadState::default(), now()))
            }
            Err(error) => Err(error.into()),
        })();
        let load_failed = loaded.is_err();
        let store = Rc::new(RefCell::new(loaded.unwrap_or_else(|_| {
            ConversationStore::single(ThreadState::default(), now())
        })));
        let sessions = store
            .borrow()
            .threads
            .iter()
            .map(|thread| {
                Conversation::from_thread(
                    file.clone(),
                    store.clone(),
                    thread.id.clone(),
                    thread.state.clone(),
                    load_failed,
                )
            })
            .collect();
        Self {
            file,
            store,
            sessions,
            load_failed,
            settings: Settings::default(),
        }
    }

    pub fn active(&self) -> &Conversation {
        &self.sessions[self.active_index()]
    }

    pub fn active_mut(&mut self) -> &mut Conversation {
        let index = self.active_index();
        &mut self.sessions[index]
    }

    fn active_index(&self) -> usize {
        let store = self.store.borrow();
        self.sessions
            .iter()
            .position(|thread| thread.id == store.active_id)
            .expect("存在当前制作对话")
    }

    #[cfg(barstride_local_verify)]
    pub(super) fn into_active(mut self) -> Conversation {
        let index = self.active_index();
        self.sessions.swap_remove(index)
    }

    pub fn perception(&self, id: &str) -> Result<Value> {
        Ok(self.sessions[self.store.borrow().position(id)?].perception())
    }

    pub fn active_id(&self) -> &str {
        &self.active().id
    }

    pub fn busy(&self) -> bool {
        self.sessions
            .iter()
            .any(|thread| thread.is_running() || thread.goal_running())
    }

    pub fn goal_busy(&self) -> bool {
        self.sessions
            .iter()
            .any(|thread| thread.goal_running() || thread.goal_review_open())
    }

    pub fn require_task_slot(&self) -> Result<()> {
        let active = self.active_id();
        ensure(
            self.sessions.iter().all(|thread| {
                thread.stopping.is_empty() && (thread.id == active || !(thread.is_running() || thread.goal_running()))
            }),
            "另一个制作对话正在运行，请等待或切回该对话",
        )
    }

    pub fn cancel_goals(&mut self) {
        for thread in self
            .sessions
            .iter_mut()
            .filter(|thread| thread.goal_running())
        {
            thread.cancel();
        }
    }

    pub fn reconcile_goals(&mut self, workbench: &Workbench) {
        for thread in &mut self.sessions {
            thread.reconcile_goal(workbench);
            // 工程和会话分别落盘。中途退出时以工程的采纳记录为准，避免重复应用。
            if thread.draft_label().is_some_and(|label| workbench.has_history_label(&label)) {
                thread.finish_candidate("已从工程历史确认候选已提交".into());
            }
        }
    }

    pub fn poll(&mut self, workbench: &mut Workbench) {
        self.settings.poll();
        let before = workbench.candidate_thread.clone();
        let active = self.active_index();
        for (index, thread) in self.sessions.iter_mut().enumerate() {
            thread.poll(workbench);
            if index != active {
                thread.idle = None;
            }
        }
        if before != workbench.candidate_thread
            && let Some(id) = before
        {
            if let Some(thread) = self.sessions.iter_mut().find(|thread| thread.id == id) {
                thread.detach_candidate();
            }
        }
    }

    pub fn approved_delivery(&self, wb: &Workbench) -> Option<Value> {
        let label = wb.undo_label()?;
        self.sessions.iter().find_map(|thread| {
            thread.transcript.goal.iter().chain(&thread.transcript.past_goals).find_map(|goal| {
                let receipt = goal.delivery.as_ref()?;
                (goal.status == GoalStatus::Accepted && goal.accepted_saved
                    && goal.accept_label.as_deref() == Some(label)
                    && receipt["revision"] == wb.project.revision).then(|| receipt.clone())
            })
        })
    }

    pub fn candidate_owner_mut(&mut self, workbench: &Workbench) -> &mut Conversation {
        let index = workbench
            .candidate_thread
            .as_ref()
            .and_then(|id| self.sessions.iter().position(|thread| thread.id == *id))
            .unwrap_or_else(|| self.active_index());
        &mut self.sessions[index]
    }

    pub fn claim_candidate(&mut self, workbench: &mut Workbench, previous: Option<String>) -> Result<()> {
        if let Some(id) = previous
            && let Some(thread) = self.sessions.iter_mut().find(|thread| thread.id == id)
        {
            thread.detach_candidate();
        }
        workbench.candidate_thread = Some(self.active_id().into());
        self.active_mut().save_draft(workbench)
    }

    pub fn view(&self, workbench: &Workbench) -> Value {
        let store = self.store.borrow();
        let items: Vec<_> = store.ordered().into_iter().map(|meta| {
            let thread = self.sessions.iter().find(|thread| thread.id == meta.id).expect("会话已载入");
            let candidate = workbench.candidate.as_ref().filter(|_| workbench.candidate_thread.as_deref() == Some(&meta.id));
            let target = thread.entries().iter().rev().filter(|entry| entry.role == Role::User).find_map(|entry| entry.target.as_ref());
            let scope = candidate.map(|candidate| workbench.project.bar_span(candidate.range())).or_else(|| {
                let target = target?;
                if let Some(id) = target.section && let Ok(section) = workbench.project.section(id) {
                    return Some(format!("{} · 第 {}–{} 小节", section.name, section.start_bar, section.start_bar + section.bars - 1));
                }
                if let Some((first, last)) = target.first_bar.zip(target.last_bar) {
                    return Some(if first == last { format!("第 {first} 小节") } else { format!("第 {first}–{last} 小节") });
                }
                (target.length > 0).then(|| workbench.project.bar_span(target.start..target.start.saturating_add(target.length)))
            });
            let mut item = json!({
                "id": meta.id, "title": meta.title, "autoTitle": meta.auto_title, "pinned": meta.pinned, "updatedAt": meta.updated_at,
                "turnCount": thread.entries().iter().filter(|entry| entry.role == Role::User).count(),
                "running": thread.is_running() || thread.goal_running(),
                "questionId": thread.question.as_ref().map(|question| &question.id),
                "hasPendingCandidate": candidate.is_some(),
            });
            if let Some(scope) = scope { item["scopeHint"] = json!(scope); }
            if let Some(candidate) = candidate { item["pendingCandidateGroups"] = json!(candidate.groups.len()); }
            item
        }).collect();
        json!({"activeId": store.active_id, "items": items})
    }

    pub fn workflow_view(&self) -> Value {
        let mut view = self.active().workflow_view();
        view["settings"] = self.settings.view();
        view["project_quota"] = json!(self.store.borrow().quota);
        view
    }

    pub fn control(&mut self, workbench: &mut Workbench, operation: Control) -> Result<()> {
        match operation {
            Control::ProjectQuota{tasks,tokens,reset}=>{
                ensure(!self.load_failed && !self.busy() && self.sessions.iter().all(|t| t.stopping.is_empty()),"请等当前任务结束并确认会话可保存")?;
                ensure(tasks != Some(0) && tokens != Some(0),"请输入正整数配额或留空")?;
                let mut next = self.store.borrow().clone();
                if reset { next.quota=Quota::default(); }
                next.quota.tasks=tasks;
                next.quota.tokens=tokens;
                next.write(&self.file)?;
                *self.store.borrow_mut()=next;
                Ok(())
            }
            Control::SetPerceptionAssist { thread_id, value } => {
                let index = self.store.borrow().position(&thread_id)?;
                let thread = &mut self.sessions[index];
                let prior = thread.transcript.perception_assist;
                if prior != value {
                    thread.transcript.perception_assist = value;
                    if let Err(error) = thread.save() {
                        thread.transcript.perception_assist = prior;
                        return Err(error);
                    }
                }
                Ok(())
            }
            Control::Connection { .. }
            | Control::ConnectionCancel
            | Control::AuthReply { .. }
            | Control::AuthOpen { .. } => self.settings.control(operation),
            Control::ThreadCreate { .. }
            | Control::ThreadSelect { .. }
            | Control::ThreadRename { .. }
            | Control::ThreadPin { .. }
            | Control::ThreadDelete { .. } => {
                if let Some(id) = self.edit_threads(operation)? {
                    workbench.remove_thread_candidate(&id);
                }
                Ok(())
            }
            _ => {
                if matches!(
                    operation,
                    Control::Compact
                        | Control::PlanRevise { .. }
                        | Control::PlanExecute { .. }
                        | Control::TeamPin { .. } | Control::TeamMerge { .. } | Control::TeamLock { .. } | Control::TeamStart { .. } | Control::TeamResume { .. } | Control::TeamStage { .. } | Control::TeamGoal { .. } | Control::TeamRestore { .. } | Control::TeamRebase { .. }
                        | Control::GoalStart { .. }
                        | Control::GoalResume { .. }
                        | Control::GoalRedoPart { .. }
                        | Control::GoalReview { .. }
                ) {
                    self.require_task_slot()?;
                }
                let active = self.active_id().to_owned();
                let result = self.active_mut().agent_control(workbench, operation);
                if workbench.candidate.is_none() {
                    workbench.candidate_thread = None;
                } else if workbench.candidate_thread.is_none() {
                    workbench.candidate_thread = Some(active);
                }
                result
            }
        }
    }

    fn edit_threads(&mut self, operation: Control) -> Result<Option<String>> {
        ensure(!self.load_failed, "会话文件无法读取")?;
        let mut next = self.store.borrow().clone();
        let mut removed = None;
        let count = next.threads.len();
        match operation {
            Control::ThreadCreate { title } => {
                next.add(title.map(|title| checked_title(&title)).transpose()?)?
            }
            Control::ThreadSelect { id } => {
                next.position(&id)?;
                if id == next.active_id {
                    return Ok(None);
                }
                next.active_id = id;
            }
            Control::ThreadRename { id, title } => {
                let index = next.position(&id)?;
                next.threads[index].title = checked_title(&title)?;
                next.threads[index].auto_title = false;
                next.threads[index].updated_at = next.threads[index].updated_at.max(now());
            }
            Control::ThreadPin { id, pinned } => {
                let index = next.position(&id)?;
                next.threads[index].pinned = pinned;
            }
            Control::ThreadDelete { id } => {
                let index = next.position(&id)?;
                let thread = &self.sessions[index];
                ensure(
                    !thread.is_running() && !thread.goal_running() && thread.stopping.is_empty(),
                    "请先停止这个对话中的制作任务",
                )?;
                if next.active_id == id {
                    let list = next.ordered();
                    let pos = list
                        .iter()
                        .position(|thread| thread.id == id)
                        .expect("会话存在");
                    if let Some(adjacent) = list
                        .get(pos + 1)
                        .or_else(|| pos.checked_sub(1).and_then(|i| list.get(i)))
                    {
                        next.active_id = adjacent.id.clone();
                    }
                }
                next.threads.remove(index);
                removed = Some((index, id));
                if next.threads.is_empty() {
                    next.add(None)?;
                }
            }
            _ => unreachable!("会话动作由制作会话管理器处理"),
        }
        next.write(&self.file)?;
        let added = (next.threads.len() + usize::from(removed.is_some()) > count).then(|| {
            let last = next.threads.last().expect("已创建会话");
            Conversation::from_thread(
                self.file.clone(),
                self.store.clone(),
                last.id.clone(),
                last.state.clone(),
                false,
            )
        });
        *self.store.borrow_mut() = next;
        let deleted = removed.map(|(index, id)| {
            self.sessions.remove(index);
            id
        });
        self.sessions.extend(added);
        Ok(deleted)
    }
}

fn checked_title(title: &str) -> Result<String> {
    let title = title.trim();
    ensure(valid_text(title, 64), "会话标题须为 1–64 个字符")?;
    Ok(title.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_and_reopen_threads() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let project = folder.path().join("song.json");
        let file = project.with_extension("agent.json");
        let original = json!({
            "entries": [{"role": "user", "text": "保留原始旋律的前两小节，调整第二句的弱起节奏和句尾收音"}],
            "in_progress": false, "last_clip": 21, "summary": ["保留主旋律"],
            "usage": [{"input": 42}], "context": {"turns": [{"revision": 3}]}
        });
        let bytes = serde_json::to_vec(&original)?;
        fs::write(&file, &bytes)?;
        for _ in 0..2 {
            let legacy = Conversations::open(&project);
            assert_eq!(legacy.active_id(), "default");
            assert_eq!(legacy.active().last_clip(), Some(21));
            assert_eq!(fs::read(&file)?, bytes);
            assert_eq!(
                legacy.store.borrow().threads[0].title,
                original["entries"][0]["text"]
                    .as_str()
                    .unwrap()
                    .chars()
                    .take(20)
                    .collect::<String>()
            );
        }
        let mut chats = Conversations::open(&project);
        chats.edit_threads(Control::ThreadCreate { title: None })?;
        let second = chats.active_id().to_owned();
        assert!(chats.active().entries().is_empty());
        chats
            .active_mut()
            .record(Role::User, "只看副歌结构".into(), None);
        chats.active().save()?;
        assert_eq!(chats.store.borrow().threads[1].title, "只看副歌结构");
        chats.edit_threads(Control::ThreadRename {
            id: second.clone(),
            title: "  副歌研究  ".into(),
        })?;
        chats.edit_threads(Control::ThreadPin {
            id: "default".into(),
            pinned: true,
        })?;
        let mut reopened = Conversations::open(&project);
        assert_eq!(reopened.active_id(), second);
        assert_eq!(reopened.active().entries()[0].text, "只看副歌结构");
        {
            let store = reopened.store.borrow();
            assert_eq!(store.version, 2);
            assert_eq!(store.ordered()[0].id, "default");
            assert_eq!(store.threads[1].title, "副歌研究");
            let legacy = &store.threads[0].state;
            assert_eq!(legacy.summary, ["保留主旋律"]);
            assert_eq!(legacy.usage[0]["input"], 42);
            assert_eq!(legacy.context, original["context"]);
        }
        assert_eq!(
            reopened.edit_threads(Control::ThreadDelete { id: second.clone() })?,
            Some(second)
        );
        assert_eq!(reopened.active_id(), "default");
        reopened.edit_threads(Control::ThreadDelete {
            id: "default".into(),
        })?;
        let fresh_id = reopened.active_id().to_owned();
        assert_eq!(fresh_id, "thread-2");
        assert_eq!(Conversations::open(&project).active_id(), fresh_id);
        assert!(reopened.active().entries().is_empty());
        Ok(())
    }

    #[test]
    fn invalid_store_cannot_replace_existing_file() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let project = folder.path().join("song.json");
        let file = project.with_extension("agent.json");
        let bytes = br#"{"version":2,"active_id":"missing","threads":[]}"#;
        fs::write(&file, bytes)?;
        let mut chats = Conversations::open(&project);
        assert!(chats.active().error.is_some());
        assert!(
            chats
                .edit_threads(Control::ThreadCreate { title: None })
                .is_err()
        );
        assert_eq!(fs::read(&file)?, bytes);
        Ok(())
    }
}
