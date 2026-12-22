use super::*;
use crate::chat_api::{Connection, Exchange};
use crate::lab::Result;
use gpui::{App, ScrollHandle};
use std::rc::Rc;

pub(super) struct Conversation {
    name: String,
    api: Arc<Connection>,
    input: Entity<Input>,
    pub(super) history: Vec<Exchange>,
    pub(super) pending: Option<(Rc<()>, String)>,
    pub(super) error: Option<(&'static str, String)>,
    scroll: ScrollHandle,
}

impl Conversation {
    fn new(name: &str, api: Connection, cx: &mut App) -> Self {
        Self {
            name: name.into(),
            api: Arc::new(api),
            input: Input::new(cx, "메시지 입력 후 Enter", "", false),
            history: vec![],
            pending: None,
            error: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn clear(&mut self, cx: &mut App) {
        self.history.clear();
        self.pending = None;
        self.error = None;
        self.input.update(cx, |f, c| f.set(String::new(), c));
    }

    fn finish(&mut self, ticket: &Rc<()>, reply: Result<String>) {
        let Some((id, _)) = &self.pending else {
            return;
        };
        if !Rc::ptr_eq(ticket, id) {
            return;
        }
        let (_, question) = self.pending.take().unwrap();
        match reply {
            Ok(answer) => {
                self.history.push((question, answer));
                if self.history.len() > 24 {
                    self.history.remove(0);
                }
            }
            Err(message) => self.error = Some((message, question)),
        }
        self.scroll.scroll_to_bottom();
    }
}

#[derive(Default)]
pub(super) struct Chat {
    bots: Vec<Conversation>,
    selected: usize,
    tabs: ScrollHandle,
}

impl Chat {
    pub(super) fn codex(&self) -> Option<&Conversation> {
        self.bots.iter().find(|b| b.api.is_codex())
    }

    pub(super) fn clear_codex(&mut self) {
        if let Some(bot) = self.bots.iter_mut().find(|b| b.api.is_codex()) {
            bot.history.clear();
            bot.error = None;
        }
    }

    fn current(&self) -> Option<&Conversation> {
        self.bots.get(self.selected)
    }

    pub(super) fn connection(&self) -> Option<(&str, &Connection)> {
        self.current().map(|b| (b.name.as_str(), b.api.as_ref()))
    }

    pub(super) fn ready(&self, w: &Window, cx: &App) -> bool {
        self.current().is_some_and(|bot| {
            let input = bot.input.read(cx);
            input.focus.is_focused(w) && !input.composing()
        })
    }

    pub(super) fn configure(
        &mut self,
        name: &str,
        conn: Connection,
        new: bool,
        cx: &mut App,
    ) -> Result<()> {
        if new {
            if name.is_empty()
                || name.chars().count() > 24
                || self.bots.iter().any(|b| b.name.eq_ignore_ascii_case(name))
            {
                return Err("중복되지 않는 이름을 1~24자로 입력하세요.");
            }
            if self.bots.iter().filter(|b| !b.api.is_codex()).count() >= 16 {
                return Err("최대 16개입니다. 사용하지 않는 연결을 해제하세요.");
            }
            self.selected = self.bots.len();
            self.bots.push(Conversation::new(name, conn, cx));
            self.tabs.scroll_to_item(self.selected);
        } else {
            let Some(bot) = self.bots.get_mut(self.selected) else {
                return Err("설정할 AI를 선택하세요.");
            };
            bot.clear(cx);
            bot.api = Arc::new(conn);
        }
        Ok(())
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        if let Some(bot) = self.bots.get_mut(self.selected) {
            bot.clear(cx);
        }
    }

    pub(super) fn disconnect(&mut self) {
        if self.current().is_some() {
            self.bots.remove(self.selected);
            self.selected = self.selected.saturating_sub(1);
            if !self.bots.is_empty() {
                self.tabs.scroll_to_item(self.selected);
            }
        }
    }
}

impl Dashboard {
    pub(super) fn focus_chat(&self, w: &mut Window, cx: &mut App) {
        if let Some(bot) = self.chat.current() {
            w.focus(&bot.input.read(cx).focus.clone(), cx);
        } else {
            w.focus(&self.focus, cx);
        }
    }

    pub(super) fn send_codex(
        &mut self,
        question: &str,
        include_history: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let index = self
            .chat
            .bots
            .iter()
            .position(|b| b.api.is_codex())
            .unwrap_or_else(|| {
                let mut name = "Codex".to_owned();
                let mut suffix = 1;
                while self
                    .chat
                    .bots
                    .iter()
                    .any(|b| b.name.eq_ignore_ascii_case(&name))
                {
                    suffix += 1;
                    name = format!("Codex · CLI {suffix}");
                }
                self.chat
                    .bots
                    .push(Conversation::new(&name, Connection::codex(), cx));
                self.chat.bots.len() - 1
            });
        let bot = &self.chat.bots[index];
        if bot.pending.is_some() || bot.input.read(cx).composing() {
            return false;
        }
        // 기존 AI 화면에서 작성 중이던 초안과 선택한 봇은 그대로 둔다.
        self.send_question(index, Some((question.to_owned(), include_history)), w, cx);
        true
    }

    pub(super) fn send_message(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.send_question(self.chat.selected, None, w, cx);
    }

    fn send_question(
        &mut self,
        index: usize,
        prepared: Option<(String, bool)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.chat.bots.get_mut(index) else {
            return;
        };
        let api = bot.api.clone();
        let field = bot.input.read(cx);
        let from_panel = prepared.is_some();
        let (question, include_history) =
            prepared.unwrap_or_else(|| (field.text.trim().to_owned(), true));
        if field.composing() || question.is_empty() || bot.pending.is_some() {
            return;
        }
        let ticket = Rc::new(());
        bot.pending = Some((ticket.clone(), question.clone()));
        bot.error = None;
        let history = bot
            .history
            .iter()
            .skip(
                bot.history
                    .len()
                    .saturating_sub(if include_history { 6 } else { 0 }),
            )
            .cloned()
            .collect::<Vec<_>>();
        bot.scroll.scroll_to_bottom();
        if !from_panel {
            bot.input.update(cx, |f, c| f.set(String::new(), c));
            self.focus_chat(w, cx);
        }
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { api.send(&history, &question) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                // 상대 전환, 대화 지우기, 연결 변경 후 도착한 응답은 원래 요청에만 귀속한다.
                if let Some(bot) = this.chat.bots.iter_mut().find(|b| {
                    b.pending
                        .as_ref()
                        .is_some_and(|(id, _)| Rc::ptr_eq(id, &ticket))
                }) {
                    bot.finish(&ticket, result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn add_ai_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        row()
            .id("add-bot")
            .role(gpui::Role::Button)
            .aria_label("AI 추가")
            .cursor_pointer()
            .flex_shrink_0()
            .h(px(34.))
            .px(px(14.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(rgb(CPU))
            .hover(|s| s.bg(rgb(0x244fc5)))
            .child(icon("M12 4v16 M4 12h16", 0xffffff, 15.))
            .child(label("AI 추가", 13., 0xffffff).font_weight(FontWeight::SEMIBOLD))
            .on_click(cx.listener(|this, _, w, cx| this.prompt(Action::PickBot, w, cx)))
    }

    pub(super) fn chat_panel(&self, cx: &Context<Self>) -> Div {
        let Some(bot) = self.chat.current() else {
            return col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .pb(px(36.))
                .child(
                    row()
                        .size(px(56.))
                        .rounded(px(17.))
                        .justify_center()
                        .bg(rgb(BLUE_BG))
                        .child(icon(AI_ICON, CPU, 28.)),
                )
                .child(bold("AI를 추가해 보세요", 20.).mt(px(6.)))
                .child(label(
                    "사용할 모델이나 봇의 API를 연결하면 여기서 대화할 수 있어요.",
                    13.,
                    MUTED,
                ))
                .child(self.add_ai_button(cx).mt(px(10.)).h(px(38.)).px(px(18.)))
                .child(
                    label("연결 정보와 대화는 이 창을 닫으면 사라집니다.", 12., MUTED).mt(px(4.)),
                );
        };
        let api = &bot.api;
        let mut panel = col().flex_1().min_h_0().gap(px(10.));
        if self.chat.bots.len() > 1 {
            panel = panel.child(
                row()
                    .id("bots")
                    .overflow_x_scroll()
                    .track_scroll(&self.chat.tabs)
                    .flex_shrink_0()
                    .gap(px(4.))
                    .children(self.chat.bots.iter().enumerate().map(|(i, b)| {
                        let on = i == self.chat.selected;
                        row()
                            .id(("bot", i))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .gap(px(6.))
                            .rounded(px(8.))
                            .px(px(10.))
                            .h(px(33.))
                            .bg(rgb(if on { BLUE_BG } else { 0xffffff }))
                            .border_1()
                            .border_color(rgb(if on { 0xc3d6fc } else { LINE }))
                            .hover(|s| s.bg(rgb(0xedf3ff)))
                            .when(b.pending.is_some(), |r| r.child(dot(ORANGE)))
                            .child(
                                label(b.name.clone(), 13., if on { CPU } else { INK })
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.chat.selected = i;
                                this.chat.tabs.scroll_to_item(i);
                                this.focus_chat(w, cx);
                                cx.notify();
                            }))
                    })),
            );
        }
        let content = card()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex_shrink(1.)
            .child(
                row()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                bold(
                                    format!(
                                        "{}   /   {}",
                                        bot.name,
                                        if api.model.is_empty() {
                                            api.format
                                        } else {
                                            &api.model
                                        }
                                    ),
                                    14.,
                                )
                                .truncate(),
                            )
                            .child(
                                label(format!("{}  ·  {}", api.host(), api.format), 12., MUTED)
                                    .truncate(),
                            ),
                    )
                    .when(
                        !bot.history.is_empty()
                            || bot.pending.is_some()
                            || bot.error.is_some()
                            || !bot.input.read(cx).text.is_empty(),
                        |r| r.child(self.act("reset-chat", "대화 지우기", Action::ClearChat, cx)),
                    )
                    .when(!api.is_codex(), |r| {
                        r.child(self.act("edit-bot", "연결 설정", Action::ConfigureBot(None), cx))
                    })
                    .child(self.act("disconnect", "연결 해제", Action::DisconnectBot, cx)),
            );
        let bubble = |user: bool, text: &str| {
            row().flex_shrink_0().when(user, |r| r.justify_end()).child(
                label(text.to_owned(), 14., if user { 0xffffff } else { INK })
                    .bg(rgb(if user { CPU } else { 0xf0f3f9 }))
                    .line_height(px(21.))
                    .max_w(relative(0.85))
                    .rounded(px(11.))
                    .px(px(13.))
                    .py(px(10.)),
            )
        };
        let mut messages = col()
            .id(("chat-history", self.chat.selected))
            .overflow_y_scroll()
            .track_scroll(&bot.scroll)
            .flex_1()
            .min_h_0()
            .p(px(16.))
            .gap(px(12.));
        for (q, a) in &bot.history {
            messages = messages.child(bubble(true, q)).child(bubble(false, a));
        }
        if let Some((_, q)) = &bot.pending {
            messages =
                messages
                    .child(bubble(true, q))
                    .child(label("응답을 기다리는 중…", 13., MUTED));
        } else if let Some((err, q)) = &bot.error {
            messages =
                messages.child(bubble(true, q)).child(
                    row()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(label(*err, 13., 0xad3636))
                        .child(button("restore-message", "다시 작성", false).on_click(
                            cx.listener(|this, _, w, cx| {
                                let Some(b) = this.chat.bots.get_mut(this.chat.selected) else {
                                    return;
                                };
                                if b.input.read(cx).text.is_empty()
                                    && let Some((_, q)) = b.error.take()
                                {
                                    b.input.update(cx, |f, c| f.set(q, c));
                                }
                                this.focus_chat(w, cx);
                                cx.notify();
                            }),
                        )),
                );
        } else if bot.history.is_empty() {
            messages = messages.child(
                label(
                    "첫 메시지를 보내면 설정한 API의 응답을 확인할 수 있습니다.",
                    13.,
                    MUTED,
                )
                .text_center()
                .mt(px(20.)),
            );
        }
        panel.child(content.child(messages).child(col().flex_shrink_0().gap(px(7.)).p(px(12.))
            .border_t_1().border_color(rgb(LINE))
            .child(label(format!("{}로 입력 내용과 최근 6회 대화를 전송합니다. 사용료가 발생할 수 있습니다.",api.host()),12.,MUTED))
            .child(row().gap(px(8.))
                .child(div().flex_1().min_w_0().child(bot.input.clone()))
                .when(bot.pending.is_some(),|r|r.child(label("전송 중",13.,MUTED)))
                .when(bot.pending.is_none(),|r|r.child(button("send","전송",true).on_click(cx.listener(|this,_,w,cx|this.send_message(w,cx))))))))
    }
}
