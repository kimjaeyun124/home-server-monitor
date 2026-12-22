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

#[path = "ssh_grid.rs"]
mod grid;
#[cfg(test)]
#[path = "ssh_tests.rs"]
mod tests;

const OUTPUT_INTERVAL: Duration = Duration::from_millis(16);
const MAX_BATCH_EVENTS: usize = 8;
const BULK_OUTPUT_BYTES: usize = 4096;

pub(super) struct Pane {
    pub target: Target,
    pub focus: FocusHandle,
    engine: RefCell<TerminalEngine>,
    dark: bool,
    pty: Option<Transport>,
    ready: bool,
    pub no_shell: bool,
    status: &'static str,
    warning: Option<&'static str>,
    marked: String,
    origin: Cell<Point<Pixels>>,
    anchor: Option<TerminalPoint>,
    offset: Cell<usize>,
    wheel: f32,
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
    pub fn open(target: Target, cx: &mut App) -> Entity<Self> {
        cx.new(|cx: &mut Context<Self>| {
            let mut pane = Self {
                engine: RefCell::new(new_engine(target.read_only())),
                dark: false,
                focus: cx.focus_handle(),
                target: target.clone(),
                pty: None,
                ready: false,
                no_shell: false,
                status: "연결 중",
                warning: None,
                marked: String::new(),
                origin: Cell::default(),
                anchor: None,
                offset: Cell::new(0),
                wheel: 0.,
                pump: None,
            };
            let task = cx.background_executor().spawn(async move {
                Transport::open(
                    &target,
                    PtySize {
                        cols: 80,
                        rows: 24,
                        ..Default::default()
                    },
                )
            });
            pane.pump = Some(cx.spawn(async move |view, cx| {
                let (pty, events) = match task.await {
                    Ok(pair) => pair,
                    Err(err) => {
                        let _ = view.update(cx, |this, cx| {
                            this.status = err;
                            cx.notify()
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
                            if let Event::Data(data) = &event {
                                byte_count += data.len();
                            }
                            this.consume(event);
                        }
                        cx.notify();
                        this.target.read_only()
                    }) else {
                        return;
                    };
                    if log || event_count >= MAX_BATCH_EVENTS || byte_count >= BULK_OUTPUT_BYTES {
                        cx.background_executor().timer(OUTPUT_INTERVAL).await;
                    }
                }
                let Ok(Some(pty)) = view.update(cx, |this, _| this.pty.take()) else {
                    return;
                };
                let code = cx
                    .background_executor()
                    .spawn(async move { pty.finish() })
                    .await;
                let _ = view.update(cx, |this, cx| {
                    this.no_shell = this.target.missing_shell(this.ready, code);
                    this.ready = false;
                    this.status = match code {
                        _ if this.no_shell => "셸 미지원",
                        0 if this.target.read_only() => "기록 끝",
                        0 => "셸 종료",
                        79 => "G10 호스트 불일치",
                        255 => "SSH 연결 실패 · 키와 네트워크 확인",
                        _ if this.target.read_only() => "로그 조회 실패",
                        _ => "셸 종료 · 상태와 sh 설치 여부 확인",
                    };
                    cx.emit(Closed);
                    cx.notify();
                });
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

    pub fn active(&self) -> bool {
        self.ready || self.status == "연결 중"
    }
    fn consume(&mut self, event: Event) {
        match event {
            Event::Ready => {
                self.ready = true;
                self.status = match &self.target {
                    Target::Logs(c) if !c.running() => "이전 기록",
                    Target::Logs(_) => "실시간 로그",
                    _ => "SSH 연결됨",
                };
            }
            Event::Data(data) => {
                let output = self.engine.get_mut().process_output(&data);
                // OSC 클립보드, 알림, 제목은 호스트로 전달하지 않는다.
                if !self.target.read_only() {
                    for reply in output.pty_writes {
                        self.send(reply);
                    }
                }
            }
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

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        if !self.marked.is_empty() {
            return;
        }
        if m.platform {
            match k.key.as_str() {
                "c" => {
                    if let Some(text) = self.engine.borrow().selected_text() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    }
                }
                "a" => self.engine.get_mut().select_all(),
                "k" => self.engine.get_mut().clear_history(),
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
        let (cw, ch, _) = grid::metrics(self.target.read_only());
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
                    .my(px(10.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, w, cx| {
                            w.focus(&this.focus, cx);
                            this.anchor = Some(this.at(e.position));
                            this.engine.get_mut().set_selection(None);
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left)
                            && let Some(start) = this.anchor
                        {
                            let end = this.at(e.position);
                            this.engine.get_mut().set_selection(Some(TerminalSelection {
                                start,
                                end,
                                kind: TerminalSelectionKind::Character,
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
                            |_, _, _| (),
                            move |bounds, _, w, cx| {
                                let pane = entity.read(cx);
                                if !log && pane.ready {
                                    w.handle_input(
                                        &pane.focus,
                                        ElementInputHandler::new(bounds, entity.clone()),
                                        cx,
                                    );
                                }
                                entity.update(cx, |pane, cx| pane.paint(bounds, w, cx));
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(
                row()
                    .h(px(29.))
                    .px(px(12.))
                    .gap(px(7.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(colors.rule))
                    .child(dot(if self.ready {
                        colors.success
                    } else {
                        colors.muted
                    }))
                    .child(label(self.warning.unwrap_or(self.status), 11., colors.muted).truncate())
                    .when(!log, |r| {
                        r.child(
                            label("Kerminal  ·  G10", 11., colors.muted)
                                .ml_auto()
                                .flex_shrink_0(),
                        )
                    }),
            )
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
        let (cw, ch, _) = grid::metrics(false);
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
