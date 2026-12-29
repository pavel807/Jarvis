//! Local desktop file selections. A new list supersedes the old one; the
//! selection is never serialized, exposed to Telegram, or accepted as a tool.
use crate::{
    audio::speech::AudioMessage,
    llm::{self, ChatTurn},
    store::events::EventTx,
    tools,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
};
use std::{
    path::PathBuf,
    sync::Weak,
    time::{Duration, Instant},
};
mod reference;
use reference::{Entry, Kind, Pick, Request};
type History = Mutex<Vec<ChatTurn>>;
const PAGE: usize = 20;
const EXPIRED: &str =
    "Нет свежего списка файлов. Скажите «Перечисли папки в загрузках», затем «Открой шестую».";
#[derive(Clone)]
struct List {
    items: Vec<Option<Entry>>,
    shown: usize,
    selected: Option<usize>,
    at: Instant,
}
impl List {
    fn show(&mut self, more: bool) -> String {
        if more && self.shown >= self.items.len() {
            return "Это конец списка.".into();
        }
        let start = if more {
            self.shown
        } else {
            self.shown.saturating_sub(1) / PAGE * PAGE
        };
        self.shown = (start + PAGE).min(self.items.len());
        let mut reply = String::from("Из последнего списка");
        for (i, item) in self.items.iter().enumerate().take(self.shown).skip(start) {
            let label = match item {
                Some(e) => e.display_name(),
                None => "не удалось сопоставить".to_owned(),
            };
            reply.push_str(&format!("\n{}. {label}", i + 1));
        }
        if self.shown < self.items.len() {
            reply.push_str("\nДля продолжения скажите «Покажи ещё».");
        }
        reply
    }
    fn choose(&self, pick: &Pick) -> Result<usize, String> {
        let i = match pick {
            Pick::Number(n) => n
                .checked_sub(1)
                .filter(|i| *i < self.shown)
                .ok_or_else(|| {
                    format!(
                        "В показанном списке номера от 1 до {}. Какой открыть?",
                        self.shown
                    )
                })?,
            Pick::Last => self.shown.checked_sub(1).ok_or(EXPIRED)?,
            Pick::Same => self
                .selected
                .or_else(|| (self.shown == 1).then_some(0))
                .ok_or("Уточните номер или название из списка.")?,
            Pick::Named(q) => {
                let mut hits =
                    self.items
                        .iter()
                        .take(self.shown)
                        .enumerate()
                        .filter_map(|(i, e)| {
                            let e = e.as_ref()?;
                            e.matches_name(q).then_some(i)
                        });
                let i = hits
                    .next()
                    .ok_or("В этом списке нет такого имени. Назовите номер.")?;
                if hits.next().is_some() {
                    return Err("Совпало несколько имён. Укажите номер.".into());
                }
                i
            }
            Pick::Ambiguous => return Err("Уточните один номер из списка.".into()),
        };
        if self.items.get(i).and_then(Option::as_ref).is_none() {
            return Err(
                "Не удалось однозначно сопоставить этот пункт с реальным файлом. Обновите список."
                    .into(),
            );
        }
        Ok(i)
    }
}
// Desktop UI and voice have separate short histories and share a parent.
// Only the local dispatch entry point registers the parent for this turn.
struct Session {
    owner: Weak<History>,
    branch: Weak<History>,
    turn: u64,
    last: Option<List>,
}
static LOCAL: Mutex<Option<Session>> = Mutex::new(None);
fn state() -> std::sync::MutexGuard<'static, Option<Session>> {
    LOCAL.lock().unwrap_or_else(|e| e.into_inner())
}
fn save(turn: u64, list: Option<List>) {
    if let Some(s) = state().as_mut()
        && s.turn == turn
        && llm::is_current_request(turn)
    {
        s.last = list;
    }
}
pub(crate) fn branch(owner: &Arc<History>, child: &Arc<History>) {
    if let Some(s) = state().as_mut()
        && s.owner.ptr_eq(&Arc::downgrade(owner))
        && llm::is_current_request(s.turn)
    {
        s.branch = Arc::downgrade(child);
    }
}
pub(super) fn begin(owner: &Arc<History>, first: &str, turn: u64) -> bool {
    let mut slot = state();
    let key = Arc::downgrade(owner);
    let last = slot
        .take()
        .filter(|s| s.owner.ptr_eq(&key) && s.turn.wrapping_add(1) == turn)
        .and_then(|s| s.last)
        .filter(|l| l.at.elapsed() < Duration::from_secs(180));
    let req = reference::parse(first, last.is_some());
    *slot = Some(Session {
        owner: key,
        branch: Weak::new(),
        turn,
        last: if req.is_some() { last } else { None },
    });
    req.is_some()
}
/// The model may shorten, filter or reorder the tool result. Use only
/// unambiguous numbered rows of the actual final reply.
pub(crate) struct Catalog {
    turn: Option<u64>,
    entries: Vec<Entry>,
}
impl Catalog {
    pub(crate) fn new(h: &Arc<History>) -> Self {
        let key = Arc::downgrade(h);
        let turn = state()
            .as_ref()
            .filter(|s| s.owner.ptr_eq(&key) || s.branch.ptr_eq(&key))
            .map(|s| s.turn);
        Self {
            turn,
            entries: vec![],
        }
    }
    pub(crate) fn execute(
        &mut self,
        call: tools::ToolCall,
        audio: &Sender<AudioMessage>,
        events: &EventTx,
    ) -> tools::ToolOutcome {
        if self.turn.is_none()
            || !matches!(
                call,
                tools::ToolCall::FileList { .. }
                    | tools::ToolCall::FileGlob { .. }
                    | tools::ToolCall::FileSearch { .. }
            )
        {
            return tools::execute(call, audio, events);
        }
        let mut paths = vec![];
        let r = tools::execute_collect(call, audio, events, &mut paths);
        if r.ok {
            for path in paths {
                if self.entries.len() < 400 && !self.entries.iter().any(|e| e.matches_path(&path)) {
                    self.entries.push(Entry::new(path));
                }
            }
        }
        r
    }
    pub(crate) fn publish(&self, answer: &str) {
        let Some(turn) = self.turn else { return };
        if self.entries.is_empty() || !llm::is_current_request(turn) {
            return;
        }
        let items = reference::align(&self.entries, answer);
        if items.iter().any(Option::is_some) {
            save(
                turn,
                Some(List {
                    shown: items.len(),
                    items,
                    selected: None,
                    at: Instant::now(),
                }),
            );
        }
    }
}
fn perform(
    req: Request,
    mut previous: Option<List>,
    turn: u64,
    cancel: &AtomicBool,
    audio: &Sender<AudioMessage>,
    events: &EventTx,
) -> Result<String, String> {
    let active = || !cancel.load(Ordering::Acquire) && llm::is_current_request(turn);
    if !active() {
        return Err("Остановлено.".into());
    }
    if let Request::List(kind, mut path) = req {
        save(turn, None);
        if path == "@" {
            let list = previous
                .as_ref()
                .ok_or("Сначала укажите папку или выберите её из списка.")?;
            let i = list.choose(&Pick::Same)?;
            let selected = list.items[i]
                .as_ref()
                .ok_or(EXPIRED)?
                .checked(Kind::Folder)?;
            path = selected.to_str().ok_or(EXPIRED)?.to_owned();
        }
        let mut paths: Vec<PathBuf> = vec![];
        let outcome = tools::execute_collect(
            tools::ToolCall::FileList { path },
            audio,
            events,
            &mut paths,
        );
        if !outcome.ok {
            return Err(outcome.speech);
        }
        let items: Vec<_> = paths
            .into_iter()
            .map(Entry::new)
            .filter(|e| e.matches_kind(kind))
            .map(Some)
            .collect();
        if items.is_empty() {
            return Ok("В полученном списке нет подходящих элементов.".into());
        }
        let mut list = List {
            items,
            shown: 0,
            selected: None,
            at: Instant::now(),
        };
        let text = list.show(false);
        if active() {
            save(turn, Some(list));
        }
        return Ok(text);
    }
    let mut list = previous.take().ok_or(EXPIRED)?;
    let answer = match req {
        Request::List(..) => unreachable!(),
        Request::Again | Request::More => list.show(matches!(req, Request::More)),
        Request::Select(kind, pick) => {
            let i = list.choose(&pick)?;
            let entry = list.items[i].as_ref().ok_or(EXPIRED)?;
            let path = entry.checked(kind)?;
            if tools::policy::document(path).is_none() {
                return Err("Разрешено открывать обычные папки и документы. Этот тип элемента заблокирован.".into());
            }
            let path = path.to_str().ok_or(EXPIRED)?.to_owned();
            if !active() {
                return Err("Остановлено.".into());
            }
            let outcome = tools::execute(tools::ToolCall::OpenPath { path }, audio, events);
            if !outcome.ok {
                return Err(outcome.speech);
            }
            list.selected = Some(i);
            outcome.speech
        }
    };
    if active() {
        save(turn, Some(list));
    }
    Ok(answer)
}
pub(super) fn run(
    raw: &str,
    turn: u64,
    cancel: &AtomicBool,
    audio: &Sender<AudioMessage>,
    events: &EventTx,
) -> Option<String> {
    let last = state()
        .as_ref()
        .filter(|s| s.turn == turn)
        .and_then(|s| s.last.clone());
    let req = reference::parse(raw, last.is_some())?;
    if crate::commands::matches_user_command(raw) {
        return None;
    }
    Some(perform(req, last, turn, cancel, audio, events).unwrap_or_else(|e| e))
}
