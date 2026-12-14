use super::*;
use crate::chat_api::{Connection, Exchange};
use crate::lab::Result;
use gpui::{App, ScrollHandle};
use std::rc::Rc;

struct Conversation {
    name: String,
    api: Option<Arc<Connection>>,
    input: Entity<Input>,
    history: Vec<Exchange>,
    pending: Option<(Rc<()>, String)>,
    error: Option<(&'static str, String)>,
    scroll: ScrollHandle,
}

impl Conversation {
    fn new(name: &str, cx: &mut App) -> Self {
        Self {
            name: name.into(),
            api: None,
            input: Input::new(cx, "메시지 입력 후 Enter", "", false),
            history: vec![],
            pending: None,
            error: None,
            scroll: ScrollHandle::new(),
        }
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

pub(super) struct Chat {
    bots: Vec<Conversation>,
    selected: usize,
}

impl Chat {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            bots: ["Grok Bot", "Dots", "Maru", "Duet", "Muze", "Pickle", "Vooy"]
                .into_iter()
                .map(|name| Conversation::new(name, cx))
                .collect(),
            selected: 0,
        }
    }
    fn current(&self) -> &Conversation {
        &self.bots[self.selected]
    }
    pub(super) fn name(&self) -> &str {
        &self.current().name
    }
    pub(super) fn ready(&self, w: &Window, cx: &App) -> bool {
        let f = self.current().input.read(cx);
        f.focus.is_focused(w) && !f.composing()
    }
    pub(super) fn focus(&self, w: &mut Window, cx: &mut App) {
        w.focus(&self.current().input.read(cx).focus.clone(), cx);
    }
    pub(super) fn defaults(&self) -> (&str, &str, &'static str) {
        if let Some(c) = &self.current().api {
            return (c.endpoint(), &c.model, c.format);
        }
        match self.name() {
            "Grok Bot" => ("https://api.x.ai/v1/responses", "", "Responses"),
            "Dots" => ("https://api.openai.com/v1/responses", "", "Responses"),
            "Duet" => (
                "https://api.anthropic.com/v1/messages",
                "",
                "Claude Messages",
            ),
            _ => ("", "", "JSON 봇"),
        }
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
            if self.bots.len() >= 16 {
                return Err("최대 16개입니다. 사용하지 않는 연결을 해제하세요.");
            }
            self.selected = self.bots.len();
            self.bots.push(Conversation::new(name, cx));
        } else {
            self.clear(cx);
        }
        self.bots[self.selected].api = Some(Arc::new(conn));
        Ok(())
    }
    pub(super) fn clear(&mut self, cx: &mut App) {
        let bot = &mut self.bots[self.selected];
        bot.history.clear();
        bot.pending = None;
        bot.error = None;
        bot.input.update(cx, |f, c| f.set(String::new(), c));
    }
    pub(super) fn disconnect(&mut self, cx: &mut App) {
        self.clear(cx);
        if self.selected >= 7 {
            self.bots.remove(self.selected);
            self.selected -= 1;
        } else {
            self.bots[self.selected].api = None;
        }
    }
}

impl Dashboard {
    pub(super) fn send_message(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let bot = &mut self.chat.bots[self.chat.selected];
        let Some(api) = bot.api.clone() else {
            return;
        };
        let field = bot.input.read(cx);
        let question = field.text.trim().to_owned();
        if field.composing() || question.is_empty() || bot.pending.is_some() {
            return;
        }
        let ticket = Rc::new(());
        bot.pending = Some((ticket.clone(), question.clone()));
        bot.error = None;
        let history = bot
            .history
            .iter()
            .skip(bot.history.len().saturating_sub(6))
            .cloned()
            .collect::<Vec<_>>();
        bot.input.update(cx, |f, c| f.set(String::new(), c));
        bot.scroll.scroll_to_bottom();
        self.chat.focus(w, cx);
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

    pub(super) fn chat_panel(&self, cx: &Context<Self>) -> Div {
        let bot = self.chat.current();
        let mut panel = col().flex_1().min_h_0().gap(px(10.)).child(
            row()
                .id("bots")
                .overflow_x_scroll()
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
                        .when(b.api.is_some(), |r| {
                            r.child(dot(if b.pending.is_some() { ORANGE } else { CPU }))
                        })
                        .child(
                            label(b.name.clone(), 13., if on { CPU } else { INK })
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.chat.selected = i;
                            this.chat.focus(w, cx);
                            cx.notify();
                        }))
                }))
                .child(
                    self.act("add-bot", "＋ 추가", Action::ConfigureBot(true), cx)
                        .flex_shrink_0(),
                ),
        );
        let mut content = card().flex_1().min_h_0().overflow_hidden().flex_shrink(1.);
        let Some(api) = &bot.api else {
            let text = match self.chat.name() {
                "Grok Bot" => {
                    "xAI의 Grok 모델 API 주소가 예시로 제공됩니다. Grok Bot의 개인 계정과 대화 내역은 별도입니다."
                }
                "Dots" => {
                    "OpenAI 모델 API 주소가 예시로 제공됩니다. ChatGPT의 개인 Dot과 대화 내역은 별도입니다."
                }
                "Duet" => {
                    "Claude 모델 API 주소가 예시로 제공됩니다. Claude Duet의 개인 계정과 대화 내역은 별도입니다."
                }
                _ => {
                    "이 이름에 지정된 기본 주소가 없습니다. 서비스에서 제공하는 호환 API 또는 본인의 봇 연결 주소가 필요합니다."
                }
            };
            return panel.child(
                content
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .gap(px(12.))
                    .child(icon("M5 4h14v14H9l-5 4V4z M8 9h8 M8 13h5", CPU, 30.))
                    .child(bold(format!("{} 연결 설정", bot.name), 18.))
                    .child(
                        label(text, 13., MUTED)
                            .max_w(px(450.))
                            .text_center()
                            .line_height(px(21.)),
                    )
                    .child(
                        self.act("connect", "API 설정", Action::ConfigureBot(false), cx)
                            .bg(rgb(BLUE_BG)),
                    )
                    .child(label(
                        "설정한 뒤 전송을 눌러야 API가 호출됩니다.",
                        12.,
                        MUTED,
                    )),
            );
        };
        content = content.child(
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
                .child(self.act("edit-bot", "연결 설정", Action::ConfigureBot(false), cx))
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
                                let b = &mut this.chat.bots[this.chat.selected];
                                if b.input.read(cx).text.is_empty()
                                    && let Some((_, q)) = b.error.take()
                                {
                                    b.input.update(cx, |f, c| f.set(q, c));
                                }
                                this.chat.focus(w, cx);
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
        panel=panel.child(content.child(messages).child(col().flex_shrink_0().gap(px(7.)).p(px(12.))
            .border_t_1().border_color(rgb(LINE))
            .child(label(format!("{}로 입력 내용과 최근 6회 대화를 전송합니다. 사용료가 발생할 수 있습니다.",api.host()),12.,MUTED))
            .child(row().gap(px(8.))
                .child(div().flex_1().min_w_0().child(bot.input.clone()))
                .when(bot.pending.is_some(),|r|r.child(label("전송 중",13.,MUTED)))
                .when(bot.pending.is_none(),|r|r.child(button("send","전송",true).on_click(cx.listener(|this,_,w,cx|this.send_message(w,cx))))))));
        panel
    }
}
