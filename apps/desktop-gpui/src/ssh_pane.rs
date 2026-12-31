//! 한 개의 실제 SSH 탭 또는 로그 패널. UI가 사라지면 수신 작업과 PTY도 함께 해제된다.
use super::*;
use crate::ssh::{Event, Target, Transport};
use gpui::{
    App, Bounds, ElementInputHandler, EntityInputHandler, MouseButton, MouseDownEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, UTF16Selection, canvas, point, size,
};
use kerminal_domain::{identity::SessionId, sessions::TerminalSize};
use kerminal_terminal::{
    RenderSnapshotRequest, TerminalEngine, TerminalLimits, TerminalRgb, TerminalSelection,
    input::{
        InputModifiers, KeyPhase, TerminalInputEvent as InputEvent, TerminalKey as Key,
        TerminalKeyEvent, encode_input,
    },
    snapshot::{TerminalPoint, TerminalSelectionKind},
};
use portable_pty::PtySize;
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    time::{Duration, Instant},
};

#[path = "ssh_find.rs"]
mod find;
#[path = "ssh_grid.rs"]
mod grid;
#[path = "ssh_selection.rs"]
mod selection;
#[cfg(test)]
#[path = "ssh_tests.rs"]
mod tests;

const OUTPUT_INTERVAL: Duration = Duration::from_millis(16);
const MAX_BATCH_EVENTS: usize = 8;
const BULK_OUTPUT_BYTES: usize = 4096;
const LOG_PAUSE_LIMIT: usize = 256 * 1024;

#[derive(Default)]
struct LogPause {
    pending: Option<Vec<u8>>,
    auto_resume_reason: Option<&'static str>,
}

impl LogPause {
    fn start(&mut self) {
        self.pending = Some(Vec::with_capacity(LOG_PAUSE_LIMIT));
        self.auto_resume_reason = None;
    }

    fn hold(&mut self, data: &[u8]) -> bool {
        let Some(pending) = &mut self.pending else {
            return false;
        };
        // 한도에 닿은 묶음은 쪼개지 않고 보류분을 먼저 반영한 뒤 평소처럼 처리한다.
        if data.len() >= LOG_PAUSE_LIMIT - pending.len() {
            return false;
        }
        pending.extend_from_slice(data);
        true
    }

    fn resume(&mut self, engine: &mut TerminalEngine, reason: Option<&'static str>) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        self.auto_resume_reason = reason;
        // 정지 직전에 시작된 UTF-8 문자나 ANSI 명령을 같은 엔진에서 이어서 해석한다.
        engine.process_output(&pending);
        LogMove::Latest.apply(engine);
        true
    }
}

#[derive(Clone, Copy)]
enum Retry {
    Waiting(u64),
    Connecting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogMove {
    Oldest,
    Latest,
    Lines(i32),
}

impl LogMove {
    fn for_key(k: &gpui::Keystroke, rows: u16) -> Option<Self> {
        let m = k.modifiers;
        if m.alt || m.shift || m.control {
            return None;
        }
        // 페이지 경계에 한 줄을 남겨 앞뒤 출력을 이어 읽을 수 있게 한다.
        let page = (i32::from(rows) - 1).max(1);
        match (m.platform, k.key.as_str()) {
            (true, "up") | (false, "home") => Some(Self::Oldest),
            (true, "down") | (false, "end") => Some(Self::Latest),
            (false, "pageup") => Some(Self::Lines(page)),
            (false, "pagedown") => Some(Self::Lines(-page)),
            (false, "up") => Some(Self::Lines(1)),
            (false, "down") => Some(Self::Lines(-1)),
            _ => None,
        }
    }

    fn apply(self, engine: &mut TerminalEngine) {
        match self {
            Self::Oldest => engine.scroll_to_offset(usize::MAX),
            Self::Latest => engine.scroll_to_offset(0),
            Self::Lines(lines) => engine.scroll(lines),
        }
    }
}

fn latest_log_key(k: &gpui::Keystroke) -> bool {
    let m = k.modifiers;
    k.key == "enter" && m.alt && !m.shift && !m.platform && !m.control
}

fn pane_find_key(k: &gpui::Keystroke) -> bool {
    let m = k.modifiers;
    k.key == "f" && m.platform && !m.shift && !m.alt && !m.control
}

pub(super) struct Pane {
    pub target: Target,
    pub focus: FocusHandle,
    engine: RefCell<TerminalEngine>,
    dark: bool,
    pty: Option<Transport>,
    ready: bool,
    retry: Option<Retry>,
    pub no_shell: bool,
    status: &'static str,
    warning: Option<&'static str>,
    marked: String,
    origin: Cell<Point<Pixels>>,
    anchor: Option<(TerminalPoint, TerminalSelectionKind)>,
    selection: Option<selection::Selection>,
    find: Option<find::Find>,
    font_size: u8,
    offset: Cell<usize>,
    wheel: f32,
    log_grip: Option<f32>,
    log_pause: LogPause,
    pump: Option<gpui::Task<()>>,
}

pub(super) struct Closed;
impl gpui::EventEmitter<Closed> for Pane {}

pub(super) fn new_engine(log: bool) -> TerminalEngine {
    let limits = TerminalLimits {
        max_scrollback_lines: if log { 600 } else { 2000 },
        ..Default::default()
    };
    let mut engine = TerminalEngine::new(
        SessionId::new(),
        TerminalSize::new(80, 24, 0, 0).unwrap(),
        limits,
    )
    .expect("기본 터미널 크기");
    engine.set_palette(terminal_theme::LIGHT.terminal(log));
    engine
}

impl Pane {
    pub fn open(endpoint: crate::ssh::Destination, target: Target, cx: &mut App) -> Entity<Self> {
        cx.new(|cx: &mut Context<Self>| {
            let mut pane = Self {
                engine: RefCell::new(new_engine(target.read_only())),
                dark: false,
                focus: cx.focus_handle(),
                target: target.clone(),
                pty: None,
                ready: false,
                retry: None,
                no_shell: false,
                status: "연결 중",
                warning: None,
                marked: String::new(),
                origin: Cell::default(),
                anchor: None,
                selection: None,
                find: None,
                font_size: if target.read_only() { 12 } else { 14 },
                offset: Cell::new(0),
                wheel: 0.,
                log_grip: None,
                log_pause: LogPause::default(),
                pump: None,
            };
            pane.pump = Some(cx.spawn(async move |view, cx| {
                let mut delay = 0u64;
                // 같은 탭에서 이전 PTY가 완전히 끝난 뒤에만 다음 연결을 연다.
                loop {
                    if delay != 0 {
                        cx.background_executor()
                            .timer(Duration::from_secs(delay))
                            .await;
                    }
                    let Ok(size) = view.update(cx, |this, cx| {
                        if delay != 0 {
                            this.retry = Some(Retry::Connecting);
                            cx.notify();
                        }
                        let sz = this.engine.borrow().size();
                        PtySize {
                            cols: sz.columns(),
                            rows: sz.rows(),
                            ..Default::default()
                        }
                    }) else {
                        return;
                    };
                    let destination = target.clone();
                    let server = endpoint.clone();
                    let task = cx
                        .background_executor()
                        .spawn(async move { Transport::open_on(&server, &destination, size) });
                    let (pty, events) = match task.await {
                        Ok(pair) => pair,
                        Err(err) => {
                            let _ = view.update(cx, |this, cx| {
                                this.stop(err, cx);
                            });
                            return;
                        }
                    };
                    if view
                        .update(cx, |this, cx| {
                            let sz = this.engine.borrow().size();
                            pty.resize(PtySize {
                                cols: sz.columns(),
                                rows: sz.rows(),
                                ..Default::default()
                            });
                            this.pty = Some(pty);
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                    let mut network_lost = false;
                    let mut burst_start = Instant::now();
                    let mut event_count = 0;
                    let mut byte_count = 0;
                    while let Ok(first) = events.recv().await {
                        // 짧은 셸 응답은 즉시 처리하되 잘게 나뉜 연속 출력도 같은 구간에 합산한다.
                        if burst_start.elapsed() >= OUTPUT_INTERVAL {
                            burst_start = Instant::now();
                            event_count = 0;
                            byte_count = 0;
                        }
                        let Ok(log) = view.update(cx, |this, cx| {
                            for event in std::iter::once(first)
                                .chain(std::iter::from_fn(|| events.try_recv().ok()))
                                .take(MAX_BATCH_EVENTS)
                            {
                                event_count += 1;
                                match event {
                                    Event::Ready => this.connected(),
                                    Event::Data(data) => {
                                        byte_count += data.len();
                                        this.consume(&data);
                                    }
                                    Event::NetworkLost => network_lost = true,
                                }
                            }
                            cx.notify();
                            this.target.read_only()
                        }) else {
                            return;
                        };
                        if log || event_count >= MAX_BATCH_EVENTS || byte_count >= BULK_OUTPUT_BYTES
                        {
                            cx.background_executor().timer(OUTPUT_INTERVAL).await;
                        }
                    }
                    let Ok(Some((pty, was_ready))) = view.update(cx, |this, cx| {
                        let pty = this.pty.take()?;
                        if this.live_log() {
                            this.resume_log(Some("수신 종료"));
                            this.status = "수신 종료";
                        }
                        let was_ready = std::mem::take(&mut this.ready);
                        this.marked.clear();
                        this.warning = None;
                        cx.notify();
                        Some((pty, was_ready))
                    }) else {
                        return;
                    };
                    let code = cx
                        .background_executor()
                        .spawn(async move { pty.finish() })
                        .await;
                    if code == 255 && network_lost && matches!(target, Target::Host) {
                        delay = if was_ready || delay == 0 {
                            2
                        } else {
                            (delay * 2).min(30)
                        };
                        if view
                            .update(cx, |this, cx| {
                                this.retry = Some(Retry::Waiting(delay));
                                cx.notify();
                            })
                            .is_err()
                        {
                            return;
                        }
                        continue;
                    }
                    let _ = view.update(cx, |this, cx| {
                        this.no_shell = this.target.missing_shell(was_ready, code);
                        let status = match code {
                            _ if this.no_shell => "셸 미지원",
                            0 if this.target.read_only() => "기록 끝",
                            0 => "셸 종료",
                            79 => "선택한 호스트와 이름 불일치",
                            255 => "SSH 연결 실패 · 키와 네트워크 확인",
                            _ if this.target.read_only() => "로그 조회 실패",
                            _ => "셸 종료 · 상태와 sh 설치 여부 확인",
                        };
                        this.stop(status, cx);
                    });
                    break;
                }
            }));
            cx.on_app_quit(|pane, _| {
                pane.pump.take();
                pane.pty.take();
                async {}
            })
            .detach();
            pane
        })
    }

    // 분석은 이미 그려진 텍스트만 읽는다. PTY 입력과 스크롤 위치는 바꾸지 않는다.
    pub(super) fn analysis_text(&self) -> (&'static str, String) {
        let mut engine = self.engine.borrow_mut();
        if let Some(text) = engine
            .selected_text()
            .filter(|text| !text.trim().is_empty())
        {
            return ("선택 영역", text);
        }
        let snapshot = engine.render_snapshot(RenderSnapshotRequest::default());
        let mut text = String::new();
        for row in snapshot.rows.iter() {
            for run in row.runs.iter() {
                text.push_str(&run.text);
            }
            if !row.wrapped {
                text.truncate(text.trim_end_matches(' ').len());
                text.push('\n');
            }
        }
        ("화면 출력", text)
    }

    pub fn active(&self) -> bool {
        self.ready || self.retry.is_some() || self.status == "연결 중"
    }

    fn stop(&mut self, status: &'static str, cx: &mut Context<Self>) {
        self.retry = None;
        self.status = status;
        cx.emit(Closed);
        cx.notify();
    }

    fn connected(&mut self) {
        let reconnected = self.retry.take().is_some();
        if reconnected {
            // 새 셸에 이전 화면의 편집 모드나 조합 중이던 키를 넘기지 않는다.
            self.marked.clear();
            self.warning = None;
            self.clear_selection();
            self.offset.set(0);
            self.wheel = 0.;
            if self.engine.get_mut().reset_for_reconnect().is_err() {
                *self.engine.get_mut() = new_engine(false);
                self.dark = false;
            }
            if let Some(find) = &mut self.find {
                find.reset_results();
            }
        }
        self.ready = true;
        self.status = match &self.target {
            Target::Logs(c) if !c.running() => "이전 기록",
            Target::Logs(_) => "실시간 로그",
            Target::Host if reconnected => "SSH 재연결됨 · 새 셸",
            _ => "SSH 연결됨",
        };
    }

    fn live_log(&self) -> bool {
        self.ready && matches!(&self.target, Target::Logs(c) if c.running())
    }

    fn set_log_paused(&mut self, paused: bool, w: &mut Window, cx: &mut Context<Self>) {
        // 재개 버튼을 누르는 사이 한도를 넘었다면 표시를 다시 정지하지 않는다.
        if !self.live_log() || paused == self.log_pause.pending.is_some() {
            return;
        }
        if paused {
            self.log_pause.start();
        } else {
            self.resume_log(None);
        }
        w.focus(&self.input_focus(cx), cx);
        cx.notify();
    }

    fn resume_log(&mut self, reason: Option<&'static str>) {
        if !self.log_pause.resume(self.engine.get_mut(), reason) {
            return;
        }
        self.clear_selection();
        self.log_grip = None;
        self.wheel = 0.;
        self.offset.set(0);
        if let Some(find) = &mut self.find {
            find.clear_matches();
        }
    }

    fn consume(&mut self, data: &[u8]) {
        if self.log_pause.pending.is_some() {
            if self.log_pause.hold(data) {
                return;
            }
            self.resume_log(Some("보관 한도"));
        }
        let output = self.engine.get_mut().process_output(data);
        // OSC 클립보드, 알림, 제목은 호스트로 전달하지 않는다.
        if !self.target.read_only() {
            for reply in output.pty_writes {
                self.send(reply);
            }
        } else if !data.is_empty()
            && let Some(find) = &mut self.find
        {
            find.received_log_output();
        }
    }
    fn send(&mut self, bytes: Vec<u8>) {
        if self.ready
            && !self.target.read_only()
            && self.pty.as_ref().is_some_and(|p| !p.send(bytes))
        {
            self.warning = Some("입력이 전달되지 않았습니다. 연결과 입력 길이를 확인하세요.");
        }
    }
    fn input(&mut self, event: InputEvent, cx: &mut Context<Self>) {
        if !self.ready || self.target.read_only() {
            return;
        }
        let previous_warning = self.warning;
        if self.selection.is_some() || self.anchor.is_some() {
            self.clear_selection();
            cx.notify();
        }
        let engine = self.engine.get_mut();
        engine.scroll_to_offset(0);
        if let Some(bytes) = encode_input(&event, engine.input_modes()) {
            self.warning = None;
            self.send(bytes);
        }
        // 일반 키는 셸이 돌려준 결과로 그린다. 전송 직후에는 로컬 상태가 바뀔 때만 다시 그린다.
        if self.offset.get() != 0 || self.warning != previous_warning {
            cx.notify();
        }
    }

    fn zoom(&mut self, delta: i8, w: &mut Window, cx: &mut Context<Self>) {
        self.font_size = if delta == 0 {
            if self.target.read_only() { 12 } else { 14 }
        } else {
            self.font_size.saturating_add_signed(delta).clamp(9, 28)
        };
        self.clear_selection();
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn move_log(&mut self, step: LogMove, w: &mut Window, cx: &mut Context<Self>) {
        self.wheel = 0.;
        step.apply(self.engine.get_mut());
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        if !self.marked.is_empty() {
            return;
        }
        let key = k.key.as_str();
        if self.target.read_only() && m.platform && m.shift && !m.alt && !m.control && key == "e" {
            if !e.is_held {
                self.next_log_mark(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        // 함께 찾기를 쓸 수 없는 배치에서도 ⇧⌘F가 현재 오류·경고 선택을 지우지 않게 한다.
        if pane_find_key(k) {
            self.open_find(w, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(find) = &self.find {
            if find.field.read(cx).composing() {
                return;
            }
            if key == "escape" {
                self.close_find(w, cx);
                cx.stop_propagation();
                return;
            }
            if self.target.read_only() && latest_log_key(k) {
                if !e.is_held {
                    self.latest_log_match(w, cx);
                }
                cx.stop_propagation();
                return;
            }
            if key == "enter" || (m.platform && key == "g") {
                self.find_match(m.shift, cx);
                cx.stop_propagation();
            }
            // 검색창에서 처리되지 않은 키도 원격 셸로 흘러가지 않게 한다.
            return;
        }
        if self.target.read_only()
            && let Some(step) = LogMove::for_key(k, self.engine.get_mut().size().rows())
        {
            self.move_log(step, w, cx);
            cx.stop_propagation();
            return;
        }
        if m.platform && matches!(key, "+" | "=" | "-" | "0") {
            self.zoom(
                match key {
                    "-" => -1,
                    "0" => 0,
                    _ => 1,
                },
                w,
                cx,
            );
            cx.stop_propagation();
            return;
        }
        let shell = !self.engine.get_mut().input_modes().alternate_screen;
        if shell && m.shift && !m.control && matches!(key, "left" | "right" | "up" | "down") {
            self.extend_selection(k);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if shell && !self.target.read_only() && !m.shift && !m.control {
            // 매핑은 기본 셸에서만 사용한다. 전체 화면 편집기의 키 처리는 보존한다.
            let mapped = match (m.platform, m.alt, key) {
                (true, false, "backspace") => Some(('u', false)),
                (false, true, "backspace") => Some(('w', false)),
                (true, false, "left") => Some(('a', false)),
                (true, false, "right") => Some(('e', false)),
                (false, true, "left") => Some(('b', true)),
                (false, true, "right") => Some(('f', true)),
                _ => None,
            };
            if let Some((ch, alt)) = mapped {
                self.input(
                    InputEvent::Key(TerminalKeyEvent {
                        key: Key::Character(ch),
                        phase: if e.is_held {
                            KeyPhase::Repeat
                        } else {
                            KeyPhase::Press
                        },
                        modifiers: InputModifiers {
                            control: !alt,
                            alt,
                            ..Default::default()
                        },
                    }),
                    cx,
                );
                cx.stop_propagation();
                return;
            }
        }
        if m.platform {
            match k.key.as_str() {
                "c" => {
                    if let Some(text) = self.engine.borrow().selected_text() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    }
                }
                "a" => {
                    self.clear_selection();
                    self.engine.get_mut().select_all();
                }
                "k" => {
                    self.clear_selection();
                    self.engine.get_mut().clear_history();
                }
                "v" if !self.target.read_only() => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        if text.len() > 65500 || text.chars().any(|c| c.is_control() && c != '\t') {
                            self.warning = Some(
                                "한 줄씩 붙여넣으세요. 제어 문자와 64KB 이상의 입력은 차단합니다.",
                            );
                        } else {
                            self.input(InputEvent::Paste(text), cx);
                        }
                    }
                }
                _ => return,
            }
            cx.notify();
        } else if !self.target.read_only() {
            if m.control && k.key == "tab" {
                return;
            }
            let key = match k.key.as_str() {
                "enter" => Key::Enter,
                "backspace" => Key::Backspace,
                "escape" => Key::Escape,
                "tab" if m.shift => Key::BackTab,
                "tab" => Key::Tab,
                "up" => Key::Up,
                "down" => Key::Down,
                "left" => Key::Left,
                "right" => Key::Right,
                "home" => Key::Home,
                "end" => Key::End,
                "delete" => Key::Delete,
                "pageup" => Key::PageUp,
                "pagedown" => Key::PageDown,
                "space" if m.control => Key::Character(' '),
                s if (m.control || m.alt) && s.chars().count() == 1 => {
                    Key::Character(s.chars().next().unwrap())
                }
                s if s.starts_with('f') && s.len() > 1 => {
                    let Ok(n) = s[1..].parse::<u8>() else { return };
                    Key::Function(n)
                }
                // 일반 문자와 한글 조합은 AppKit의 commit 경로에서 한 번만 전송한다.
                _ => return,
            };
            self.input(
                InputEvent::Key(TerminalKeyEvent {
                    key,
                    phase: if e.is_held {
                        KeyPhase::Repeat
                    } else {
                        KeyPhase::Press
                    },
                    modifiers: InputModifiers {
                        control: m.control,
                        alt: m.alt,
                        shift: m.shift,
                        super_key: false,
                    },
                }),
                cx,
            );
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn at(&self, p: Point<Pixels>) -> TerminalPoint {
        let sz = self.engine.borrow().size();
        let (cw, ch, _) = grid::metrics(self.font_size);
        let rel = p - self.origin.get();
        let row = ((f32::from(rel.y) / ch).max(0.) as u16).min(sz.rows() - 1);
        TerminalPoint {
            line: row as i64 - self.offset.get() as i64,
            column: ((f32::from(rel.x) / cw).max(0.) as u16).min(sz.columns() - 1),
        }
    }
}

impl Render for Pane {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let log = self.target.read_only();
        let colors = terminal_theme::colors(w, cx);
        if self.dark != colors.dark {
            self.engine.get_mut().set_palette(colors.terminal(log));
            self.dark = colors.dark;
        }
        col()
            .size_full()
            .min_w_0()
            .bg(rgb(if log { colors.panel } else { colors.surface }))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .when(self.no_shell, |r| {
                r.child(
                    col()
                        .p(px(24.))
                        .gap(px(10.))
                        .child(label(
                            "이 컨테이너에서 sh를 찾을 수 없습니다.",
                            15.,
                            colors.warning,
                        ))
                        .child(label(
                            "Docker 목록에서 위 로그 또는 아래 로그를 선택해 출력을 확인하세요.",
                            13.,
                            colors.muted,
                        )),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .cursor_text()
                    .mx(px(13.))
                    .when(log, |v| v.mr(px(5.)).pr(px(8.)))
                    .my(px(10.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, w, cx| {
                            this.find = None;
                            w.focus(&this.focus, cx);
                            this.clear_selection();
                            let start = this.at(e.position);
                            let kind = match e.click_count {
                                2 => TerminalSelectionKind::Word,
                                3.. => TerminalSelectionKind::Line,
                                _ => TerminalSelectionKind::Character,
                            };
                            this.anchor = Some((start, kind));
                            if kind != TerminalSelectionKind::Character {
                                this.engine.get_mut().set_selection(Some(TerminalSelection {
                                    start,
                                    end: start,
                                    kind,
                                }));
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left)
                            && let Some((start, kind)) = this.anchor
                        {
                            let end = this.at(e.position);
                            this.engine.get_mut().set_selection(Some(TerminalSelection {
                                start,
                                end,
                                kind,
                            }));
                            cx.notify();
                        }
                    }))
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                        this.wheel += match e.delta {
                            ScrollDelta::Pixels(p) => f32::from(p.y) / 16.,
                            ScrollDelta::Lines(p) => p.y,
                        };
                        let lines = this.wheel.trunc() as i32;
                        this.wheel -= lines as f32;
                        if lines != 0 {
                            this.engine.get_mut().scroll(lines);
                            cx.notify();
                        }
                    }))
                    .child(
                        canvas(
                            move |bounds, w, _| log.then(|| grid::rail_area(bounds, w)),
                            move |bounds, rail, w, cx| {
                                let pane = entity.read(cx);
                                if !log
                                    && pane.ready
                                    && pane.focus.is_focused(w)
                                    && pane.find.is_none()
                                {
                                    w.handle_input(
                                        &pane.focus,
                                        ElementInputHandler::new(bounds, entity.clone()),
                                        cx,
                                    );
                                }
                                entity.update(cx, |pane, cx| pane.paint(bounds, rail, w, cx));
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(self.status_bar(colors, cx))
    }
}

impl EntityInputHandler for Pane {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let u: Vec<_> = self.marked.encode_utf16().collect();
        let slice = u.get(r.clone())?;
        *actual = Some(r);
        Some(String::from_utf16_lossy(slice))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let i = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: i..i,
            reversed: false,
        })
    }
    fn set_selected_text_range(&mut self, _: Range<usize>, _: &mut Window, _: &mut Context<Self>) {}
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let s = std::mem::take(&mut self.marked);
        if !s.is_empty() {
            self.input(InputEvent::Text(s), cx);
            cx.notify();
        }
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.marked.is_empty() {
            self.marked.clear();
            cx.notify();
        }
        if !text.is_empty() && !text.chars().any(char::is_control) {
            self.input(InputEvent::Text(text.into()), cx);
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.to_owned();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (cw, ch, _) = grid::metrics(self.font_size);
        let (row, column) = self.engine.get_mut().diagnostic_cursor_position();
        Some(Bounds::new(
            self.origin.get() + point(px(cw * column as f32), px(ch * row as f32)),
            size(px(cw), px(ch)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
