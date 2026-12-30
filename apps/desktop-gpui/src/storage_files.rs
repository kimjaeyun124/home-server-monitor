//! 파일 목록과 업로드 대기열은 이 창과 현재 서버 세션에만 속한다.
use super::*;
use crate::ssh::files::{Connection, Entry, Folder, Kind, Listing, LocalFile, Request, valid_name};
use gpui::{ExternalPaths, PathPromptOptions};
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Weak,
        atomic::{AtomicU64, Ordering},
    },
};

#[path = "storage_list.rs"]
mod list;
#[path = "storage_path.rs"]
mod storage_path;
#[path = "storage_sort.rs"]
mod storage_sort;
#[path = "storage_usage.rs"]
mod usage;
use storage_sort::{Column, Scope, View};

enum Mode {
    Open,
    Browse,
    Name(Option<Entry>),
    Move {
        source: Folder,
        item: Entry,
    },
    Upload {
        files: VecDeque<LocalFile>,
        done: usize,
    },
}

impl Mode {
    fn can_dismiss_upload(&self, busy: Option<&str>, error: &str) -> bool {
        // 첫 파일의 확인 응답을 잃은 경우에도 완료 수는 0이다. 오류는 명시적으로 닫는다.
        matches!(self, Self::Upload { done: 0, .. }) && busy.is_none() && error.is_empty()
    }
}

pub(super) struct State {
    pub(super) scroll: gpui::ScrollHandle,
    owner: Arc<()>,
    session: Option<Weak<()>>,
    listing: Option<Listing>,
    mode: Mode,
    root: Entity<Input>,
    name: Entity<Input>,
    search: Entity<Input>,
    view: View,
    usage: Option<usage::Panel>,
    path_anchor: gpui::ScrollAnchor,
    path_expanded: bool,
    page: usize,
    page_jump: Option<list::PageJump>,
    child_folder: Option<String>,
    busy: Option<&'static str>,
    progress: Arc<AtomicU64>,
    error: String,
    notice: String,
}

impl State {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "현재 폴더 검색", "", false);
        cx.observe(&search, |this, _, cx| {
            this.files.reset_page();
            if let Some(panel) = &mut this.files.usage {
                panel.page = 0;
            }
            cx.notify();
        })
        .detach();
        let scroll = gpui::ScrollHandle::new();
        Self {
            path_anchor: gpui::ScrollAnchor::for_handle(scroll.clone()),
            path_expanded: false,
            scroll,
            view: View::default(),
            usage: None,
            owner: Arc::new(()),
            session: None,
            listing: None,
            mode: Mode::Open,
            root: Input::new(cx, "~/Documents 또는 /mnt/data", "", false),
            name: Input::new(cx, "이름 입력", "", false),
            search,
            page: 0,
            page_jump: None,
            child_folder: None,
            busy: None,
            progress: Default::default(),
            error: String::new(),
            notice: String::new(),
        }
    }

    pub(super) fn work_status(&self) -> Option<WorkStatus> {
        let idle = match &self.mode {
            Mode::Upload { files, .. } if !files.is_empty() => Some(WorkStatus::Queued),
            Mode::Name(_) | Mode::Move { .. } => Some(WorkStatus::Draft),
            _ => None,
        };
        WorkStatus::current(self.busy.is_some(), !self.error.is_empty(), idle)
    }

    pub(super) fn switch_warning(&self) -> Option<&'static str> {
        match self.mode {
            Mode::Upload { .. } => Some("업로드 대기열과 전송 진행 표시가 사라집니다."),
            Mode::Name(_) | Mode::Move { .. } => {
                Some("작성 중인 파일 이름이나 이동 대상 선택이 사라집니다.")
            }
            _ if self.busy.is_some() => {
                Some("이 창에서 파일 작업의 진행 상황을 볼 수 없게 됩니다.")
            }
            _ => None,
        }
    }

    pub(super) fn check_session(&mut self, current: &Weak<()>, cx: &mut Context<Dashboard>) {
        if self
            .session
            .as_ref()
            .is_some_and(|old| !old.ptr_eq(current))
        {
            *self = Self::new(cx);
        }
    }

    pub(super) fn browser_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Dashboard>,
    ) -> bool {
        let k = &e.keystroke;
        let m = k.modifiers;
        if self.listing.is_none()
            || self.busy.is_some()
            || !matches!(self.mode, Mode::Browse | Mode::Move { .. })
        {
            return false;
        }
        if k.key == "escape" && !e.is_held {
            let field = self.search.read(cx);
            if field.focus.is_focused(w) && field.composing() {
                return true;
            }
            if !field.text.is_empty()
                && (matches!(self.mode, Mode::Browse) || field.focus.is_focused(w))
            {
                self.search.update(cx, |i, cx| i.set(String::new(), cx));
                return true;
            }
            if matches!(self.mode, Mode::Browse)
                && let Some(panel) = &mut self.usage
            {
                if panel.selected.take().is_none() {
                    self.usage = None;
                }
                self.reset_page();
                cx.notify();
                return true;
            }
            if matches!(self.mode, Mode::Browse) && self.view != View::default() {
                self.reset_view(cx);
                return true;
            }
            return false;
        }
        if !m.platform || m.alt || m.control || m.shift || k.key != "f" {
            return false;
        }
        self.page_jump = None;
        self.path_anchor.scroll_to(w, cx);
        w.focus(&self.search.read(cx).focus.clone(), cx);
        cx.notify();
        true
    }

    fn reset_view(&mut self, cx: &mut Context<Dashboard>) {
        self.view = View::default();
        self.usage = None;
        self.reset_page();
        self.search.update(cx, |i, cx| i.set(String::new(), cx));
        cx.notify();
    }

    fn folder(&self) -> Option<&Folder> {
        self.listing.as_ref().map(|l| &l.folder)
    }

    fn clear_messages(&mut self) {
        self.child_folder = None;
        self.error.clear();
        self.notice.clear();
    }

    fn reset_page(&mut self) {
        self.page_jump = None;
        self.page = 0;
    }

    fn first_page(&mut self) {
        self.path_expanded = false;
        self.usage = None;
        self.reset_page();
        self.scroll.set_offset(Default::default());
    }

    fn conflicts(&self, name: &str) -> bool {
        self.listing
            .as_ref()
            .is_some_and(|l| l.entries.iter().any(|item| item.name == name))
    }

    fn upload_conflicts(&self) -> HashSet<&str> {
        let mut duplicates = HashSet::new();
        if let Mode::Upload { files, .. } = &self.mode {
            let mut seen = HashSet::new();
            if let Some(list) = &self.listing {
                seen.extend(list.entries.iter().map(|i| i.name.as_str()));
            }
            for file in files {
                if !seen.insert(file.name.as_str()) {
                    duplicates.insert(file.name.as_str());
                }
            }
        }
        duplicates
    }
}

impl Dashboard {
    fn file_connection(&self, cx: &Context<Self>) -> Option<Connection> {
        let m = self.monitor.read(cx);
        if m.pve.active {
            let route = self.pve.route(m)?;
            return Some(Connection {
                profile: None,
                session: route.session.clone(),
                destination: crate::ssh::Destination::Guest(route),
                owner: Arc::downgrade(&self.files.owner),
            });
        }
        let live = m.live.as_ref()?;
        if m.paused || live.error.is_some() || live.latest.as_ref()?.system.hostname != "g10-server"
        {
            return None;
        }
        Some(Connection {
            profile: Some(cx.global::<crate::Session>().ubuntu.clone()?),
            destination: crate::ssh::Destination::Ubuntu,
            session: Arc::downgrade(&live.session),
            owner: Arc::downgrade(&self.files.owner),
        })
    }

    fn file_request(&mut self, request: Request, cx: &mut Context<Self>) {
        if self.files.busy.is_some() {
            return;
        }
        let Some(connection) = self.file_connection(cx) else {
            self.files.error = "서버 연결과 갱신 상태를 확인하세요.".into();
            cx.notify();
            return;
        };
        let session = connection.session.clone();
        self.files.session = Some(session.clone());
        self.files.error.clear();
        let (busy, success) = match &request {
            Request::Open { .. } | Request::Browse { .. } => ("폴더를 읽고 있습니다", ""),
            Request::Mkdir { .. } => ("폴더 생성 중", "폴더를 만들었습니다."),
            Request::Move { source, folder, .. } if source == folder => {
                ("이름 변경 중", "이름을 변경했습니다.")
            }
            Request::Move { .. } => ("이동 중", "이동했습니다."),
            Request::Upload { .. } => ("업로드 중", ""),
        };
        let upload = matches!(request, Request::Upload { .. });
        let opening = matches!(request, Request::Open { .. });
        self.files.busy = Some(busy);
        self.files.progress = Default::default();
        let progress = self.files.progress.clone();
        if upload {
            self.show_upload_progress(Arc::downgrade(&progress), cx);
        }
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { connection.send(request, &progress) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none()
                    || this
                        .files
                        .session
                        .as_ref()
                        .is_none_or(|active| !active.ptr_eq(&session))
                {
                    return;
                }
                let files = &mut this.files;
                files.busy = None;
                cx.notify();
                match result {
                    Err(error) => files.error = error,
                    Ok(Some(listing)) => {
                        files.child_folder = None;
                        if opening {
                            files.mode = Mode::Browse;
                        }
                        files.listing = Some(listing);
                        files.first_page();
                        files
                            .search
                            .update(cx, |input, cx| input.set(String::new(), cx));
                    }
                    Ok(None) => {
                        if upload {
                            let Mode::Upload { files: queue, done } = &mut files.mode else {
                                return;
                            };
                            queue.pop_front();
                            *done += 1;
                            if !queue.is_empty() {
                                this.upload_next(cx);
                                return;
                            }
                            files.notice = format!("파일 {done}개를 업로드했습니다.");
                        } else {
                            files.notice = success.into();
                        }
                        files.mode = Mode::Browse;
                        this.refresh_folder(cx);
                    }
                }
            });
        })
        .detach();
    }

    // 서버 지표 갱신과 독립적으로 현재 전송의 진행률만 표시한다.
    fn show_upload_progress(&self, progress: Weak<AtomicU64>, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            let mut previous = 0;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let Some(current) = progress.upgrade() else {
                    break;
                };
                let running = view.update(cx, |this, cx| {
                    if this.files.busy.is_none() || !Arc::ptr_eq(&this.files.progress, &current) {
                        return false;
                    }
                    let bytes = current.load(Ordering::Relaxed);
                    if this.page == Page::Storage && bytes != previous {
                        previous = bytes;
                        cx.notify();
                    }
                    true
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn open_child_folder(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.files.busy.is_some() || !matches!(self.files.mode, Mode::Browse | Mode::Move { .. })
        {
            return;
        }
        let Some(folder) = self.files.folder() else {
            return;
        };
        let mut path = folder.path.clone();
        path.push(name.to_owned());
        self.files.clear_messages();
        // 새로고침과 이동 취소도 Browse를 사용하므로 목록에서 고른 폴더만 따로 기억한다.
        self.files.child_folder = Some(name.to_owned());
        self.browse_folder(path, cx);
    }

    fn browse_folder(&mut self, path: Vec<String>, cx: &mut Context<Self>) {
        let Some(folder) = self.files.folder().cloned() else {
            return;
        };
        self.file_request(Request::Browse { folder, path }, cx);
    }

    fn refresh_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(folder) = self.files.folder() {
            self.browse_folder(folder.path.clone(), cx);
        }
    }

    fn edit_file(&mut self, item: Option<Entry>, w: &mut Window, cx: &mut Context<Self>) {
        if self.files.busy.is_some() {
            return;
        }
        self.files.clear_messages();
        self.files.first_page();
        let name = item.as_ref().map_or(String::new(), |i| i.name.clone());
        self.files.name.update(cx, |input, cx| input.set(name, cx));
        self.files.mode = Mode::Name(item);
        w.focus(&self.files.name.read(cx).focus.clone(), cx);
        cx.notify();
    }

    pub(super) fn storage_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if e.keystroke.key == "escape"
            && !e.is_held
            && e.keystroke.modifiers == Default::default()
            && self.focus.is_focused(w)
            && self
                .files
                .mode
                .can_dismiss_upload(self.files.busy, &self.files.error)
            && self.files.listing.is_some()
        {
            self.cancel_files(w, cx);
            return true;
        }
        self.files.browser_key(e, w, cx)
    }

    fn cancel_files(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.files.busy.is_some() || self.files.listing.is_none() {
            return;
        }
        let mode = std::mem::replace(&mut self.files.mode, Mode::Browse);
        self.files.clear_messages();
        w.focus(&self.focus, cx);
        match mode {
            Mode::Move { source, .. } => self.browse_folder(source.path, cx),
            Mode::Upload { done, .. } if done > 0 => {
                self.files.notice =
                    format!("파일 {done}개 업로드 완료 · 남은 항목을 대기열에서 제외했습니다.");
                self.refresh_folder(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn submit_files(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.files.busy.is_some() || self.page != Page::Storage {
            return;
        }
        self.files.clear_messages();
        cx.notify();
        let files = &self.files;
        let request = match &files.mode {
            Mode::Open => {
                let root = files.root.read(cx).text.clone();
                if !(root == "~" || root.starts_with("~/") || root.starts_with('/')) {
                    self.files.error =
                        "서버의 기존 폴더를 ~/ 또는 /로 시작하는 경로로 입력하세요.".into();
                    return;
                }
                Request::Open { root }
            }
            Mode::Name(item) => {
                let Some(folder) = files.folder().cloned() else {
                    return;
                };
                let name = files.name.read(cx).text.clone();
                if !valid_name(&name) || name.trim().is_empty() {
                    self.files.error = "경로 구분자(/) 없이 올바른 이름을 입력하세요.".into();
                    return;
                }
                if files.conflicts(&name) {
                    self.files.error = "같은 이름이 있습니다. 다른 이름을 입력하세요.".into();
                    return;
                }
                match item {
                    Some(item) => Request::Move {
                        source: folder.clone(),
                        folder,
                        item: item.clone(),
                        name,
                    },
                    None => Request::Mkdir { folder, name },
                }
            }
            Mode::Move { source, item } => {
                let Some(folder) = files.folder().cloned() else {
                    return;
                };
                if &folder == source || files.conflicts(&item.name) {
                    self.files.error = "원본과 다른 폴더에 같은 이름이 없는지 확인하세요.".into();
                    return;
                }
                Request::Move {
                    folder,
                    source: source.clone(),
                    item: item.clone(),
                    name: item.name.clone(),
                }
            }
            Mode::Browse | Mode::Upload { .. } => return,
        };
        w.focus(&self.focus, cx);
        self.file_request(request, cx);
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        if self.files.busy.is_some() || !matches!(self.files.mode, Mode::Browse) {
            return;
        }
        let Some(session) = self.files.session.clone() else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("선택".into()),
        });
        self.files.clear_messages();
        self.files.busy = Some("파일 선택 중");
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = paths.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none()
                    || this
                        .files
                        .session
                        .as_ref()
                        .is_none_or(|active| !active.ptr_eq(&session))
                {
                    return;
                }
                this.files.busy = None;
                match result {
                    Ok(Ok(Some(paths))) => this.prepare_files(&paths, cx),
                    Ok(Ok(None)) => {}
                    _ => this.files.error = "파일 선택 창을 열지 못했습니다.".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prepare_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if paths.is_empty()
            || self.page != Page::Storage
            || self.files.busy.is_some()
            || !matches!(self.files.mode, Mode::Browse)
        {
            return;
        }
        let Some(session) = self.files.session.clone() else {
            return;
        };
        self.files.clear_messages();
        self.files.first_page();
        self.files.busy = Some("파일 정보 확인 중");
        cx.notify();
        let paths = paths.to_vec();
        let task = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .map(LocalFile::prepare)
                .collect::<Result<VecDeque<_>, _>>()
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none()
                    || this
                        .files
                        .session
                        .as_ref()
                        .is_none_or(|active| !active.ptr_eq(&session))
                {
                    return;
                }
                this.files.busy = None;
                match result {
                    Ok(files) => this.files.mode = Mode::Upload { files, done: 0 },
                    Err(reason) => this.files.error = reason,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn upload_next(&mut self, cx: &mut Context<Self>) {
        if self.files.busy.is_some() {
            return;
        }
        let Some(folder) = self.files.folder().cloned() else {
            return;
        };
        let Mode::Upload { files, .. } = &self.files.mode else {
            return;
        };
        if let Some(file) = files.front() {
            self.file_request(
                Request::Upload {
                    folder,
                    file: file.clone(),
                },
                cx,
            );
        }
    }
}
