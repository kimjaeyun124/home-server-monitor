//! 게스트별 내부 자원 조회. 같은 세션에서만 비동기 결과를 반영한다.
use super::*;
use crate::ssh::{
    Container, Destination, Health, Target,
    ops::{self, Action, Docker, Volume},
};
use std::time::{Duration, Instant};
use time::OffsetDateTime;

#[path = "guest_docker_groups.rs"]
mod guest_docker_groups;
use guest_docker_groups::{View, headroom_text};
#[path = "guest_docker_keys.rs"]
mod guest_docker_keys;
#[path = "guest_docker_list.rs"]
mod guest_docker_list;
#[path = "guest_volumes.rs"]
mod guest_volumes;
use guest_docker_list::{List, Order, Scope, ratio_text};

enum Reading {
    Containers(Docker),
    Storage(Vec<Volume>),
}

// 사용자가 요청한 시점의 값이다. Docker·저장 공간의 자동 갱신과 독립적으로 유지한다.
#[derive(Clone, Copy)]
pub(super) enum Memory {
    Idle,
    Loading,
    Ready(ops::memory::Reading, OffsetDateTime),
    Failed(&'static str),
}

fn docker_option_name(group: &str, title: &str, selected: bool) -> String {
    // macOS의 일반 버튼은 AXSelected를 전달하지 않으므로 이름에도 상태를 표시한다.
    let state = if selected { " · 선택됨" } else { "" };
    format!("Docker {group} {title}{state}")
}

fn headroom_label(bytes: f64) -> String {
    let title = if bytes < 0. { "한도" } else { "여유" };
    format!("{title} {}", headroom_text(bytes))
}

fn memory_hint(used: &str, limit: guest_docker_list::Limit<'_>) -> String {
    format!(
        "Docker 메모리  {used} / {}  ·  한도 대비 {}  ·  {}",
        limit.label,
        ratio_text(limit.percent),
        headroom_label(limit.headroom)
    )
}

pub(super) fn docker_read_error(title: &'static str, message: &'static str) -> Div {
    row()
        .gap(px(10.))
        .p(px(12.))
        .rounded(px(8.))
        .bg(rgb(0xfff6ea))
        .child(icon("M12 8v5 M12 16v.1 M12 2 1 21h22Z", ORANGE, 18.).flex_shrink_0())
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(bold(title, 13.))
                .child(label(message, 12., INK)),
        )
}

pub(super) struct Tools {
    pub(super) memory: Memory,
    docker: Docker,
    docker_read_at: Option<OffsetDateTime>,
    list: List,
    view: View,
    cursor: guest_docker_keys::Cursor,
    group_offset: gpui::Point<gpui::Pixels>,
    search: Entity<Input>,
    expanded: Option<String>,
    pub scroll: gpui::ScrollHandle,
    volumes: Vec<Volume>,
    volumes_read_at: Option<OffsetDateTime>,
    mounts: guest_volumes::View,
    busy: Option<Page>,
    // 실패도 재시도 간격에 포함하므로 목록별 성공 시각과 분리한다.
    last: Option<(Page, Instant)>,
    error: Option<(Page, &'static str)>,
    pending: Option<(Container, Action)>,
    notice: Option<String>,
}

impl Tools {
    pub fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "이름, 이미지, 프로젝트, ID 검색", "", false);
        cx.observe(&search, |this, _, cx| {
            this.guest_tools.search_changed(cx);
            cx.notify();
        })
        .detach();
        Self {
            memory: Memory::Idle,
            docker: Docker::default(),
            docker_read_at: None,
            list: List::default(),
            view: View::default(),
            cursor: Default::default(),
            group_offset: Default::default(),
            search,
            expanded: None,
            scroll: gpui::ScrollHandle::new(),
            volumes: vec![],
            volumes_read_at: None,
            mounts: guest_volumes::View::default(),
            busy: None,
            last: None,
            error: None,
            pending: None,
            notice: None,
        }
    }

    fn change_view(&mut self, view: View) {
        let enter = self.view == View::Groups && matches!(view, View::Members(_));
        let back = matches!(self.view, View::Members(_)) && view == View::Groups;
        let offset = self.scroll.offset();
        let previous = self.group_offset;
        let old = std::mem::replace(&mut self.view, view);
        self.list_changed();
        if enter {
            self.group_offset = offset;
        } else if back {
            if let View::Members(project) = old {
                self.cursor.back_to(project);
            }
            self.scroll.set_offset(previous);
        }
    }

    fn list_changed(&mut self) {
        self.cursor = Default::default();
        self.group_offset = Default::default();
        self.cancel();
        self.expanded = None;
        self.scroll.set_offset(Default::default());
    }

    fn resume_search(&self, w: &mut Window, cx: &mut Context<Dashboard>) {
        let field = self.search.read(cx);
        if !field.text.trim().is_empty() {
            w.focus(&field.focus.clone(), cx);
        }
    }

    pub fn search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Dashboard>,
    ) -> bool {
        if self.docker_read_at.is_none() {
            return false;
        }
        let search = self.search.read(cx);
        let k = &e.keystroke;
        if k.modifiers.platform
            && k.key == "f"
            && !k.modifiers.shift
            && !k.modifiers.alt
            && !k.modifiers.control
        {
            self.scroll.set_offset(Default::default());
            w.focus(&search.focus.clone(), cx);
            if self.pending.is_none() {
                self.mark_only_result(cx);
            }
            cx.notify();
            return true;
        }
        if matches!(k.key.as_str(), "up" | "down" | "enter")
            && !k.modifiers.alt
            && !k.modifiers.platform
            && !k.modifiers.control
            && !k.modifiers.shift
            && search.focus.is_focused(w)
            && !search.composing()
        {
            self.navigate_results(e, cx);
            return true;
        }
        if k.key != "escape" {
            return false;
        }
        if search.composing() || e.is_held {
            return true;
        }
        if self.pending.is_some() {
            self.cancel();
        } else if self.expanded.is_some() {
            self.expanded = None;
        } else if search.focus.is_focused(w) && !search.text.is_empty() {
            self.search
                .update(cx, |input, cx| input.set(String::new(), cx));
        } else if matches!(self.view, View::Members(_)) {
            self.change_view(View::Groups);
        } else if self.view == View::Groups {
            self.change_view(View::Containers);
        } else {
            self.cursor = Default::default();
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn reviewing_control(&self) -> bool {
        self.pending.is_some()
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    // 정상 응답이면 컨테이너가 0개여도 조회 시각이 있다.
    fn set_docker(&mut self, docker: Option<Docker>) {
        self.docker_read_at = docker.as_ref().map(|_| OffsetDateTime::now_utc());
        self.docker = docker.unwrap_or_default();
    }

    pub fn count(&self) -> Option<usize> {
        self.docker_read_at.map(|_| self.docker.items.len())
    }

    pub(super) fn filter_by_container_id(&mut self, id: &str, cx: &mut Context<Dashboard>) {
        self.list = List::default();
        self.view = View::Containers;
        self.notice = None;
        self.list_changed();
        self.search
            .update(cx, |input, cx| input.set(format!("id:{id}"), cx));
    }
}

impl Dashboard {
    pub(super) fn read_guest_memory(&mut self, cx: &mut Context<Self>) {
        if matches!(self.guest_tools.memory, Memory::Loading) {
            return;
        }
        let Some(route) = self.pve.new_ssh_route(self.monitor.read(cx)) else {
            return;
        };
        let session = route.session.clone();
        self.guest_tools.memory = Memory::Loading;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { ops::memory::read(route) });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |this, cx| {
                // 같은 VM을 다시 선택해도 이전 SSH 대상에서 시작한 응답은 폐기한다.
                if !this
                    .pve
                    .route(this.monitor.read(cx))
                    .is_some_and(|current| current.session.ptr_eq(&session))
                {
                    return;
                }
                this.guest_tools.memory = match result {
                    Ok(reading) => Memory::Ready(reading, OffsetDateTime::now_utc()),
                    Err(error) => Memory::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_guest_tools(&mut self, force: bool, cx: &mut Context<Self>) {
        let page = self.page;
        let tools = &mut self.guest_tools;
        if !matches!(page, Page::Storage | Page::Docker)
            || tools.busy.is_some()
            || tools.pending.is_some()
            || (!force
                && tools
                    .last
                    .is_some_and(|(p, t)| p == page && t.elapsed() < Duration::from_secs(10)))
        {
            return;
        }
        let Some(route) = self.pve.new_ssh_route(self.monitor.read(cx)) else {
            return;
        };
        let session = route.session.clone();
        tools.busy = Some(page);
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            if page == Page::Docker {
                ops::containers(route).map(Reading::Containers)
            } else {
                ops::storage(route).map(Reading::Storage)
            }
        });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none() {
                    return;
                }
                let tools = &mut this.guest_tools;
                tools.busy = None;
                tools.last = Some((page, Instant::now()));
                tools.error = None;
                match result {
                    Ok(Reading::Containers(docker)) => tools.set_docker(Some(docker)),
                    Ok(Reading::Storage(volumes)) => {
                        tools.volumes = volumes;
                        tools.volumes_read_at = Some(OffsetDateTime::now_utc());
                    }
                    Err(e) => {
                        if page == Page::Docker {
                            tools.set_docker(None)
                        } else {
                            tools.volumes.clear();
                            tools.volumes_read_at = None;
                        }
                        tools.error = Some((page, e))
                    }
                }
                cx.notify();
                if this.page != page {
                    this.refresh_guest_tools(false, cx)
                }
            });
        })
        .detach();
    }

    fn confirm_guest_control(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        let Some((container, action)) = take_confirmed(&mut self.guest_tools.pending, event) else {
            return;
        };
        if self.page != Page::Docker
            || self.guest_tools.busy.is_some()
            || !self.guest_tools.docker.items.contains(&container)
            || !action.allowed(&container)
        {
            return;
        }
        let Some(route) = self.pve.new_ssh_route(self.monitor.read(cx)) else {
            return;
        };
        let session = route.session.clone();
        self.guest_tools.busy = Some(Page::Docker);
        self.guest_tools.notice =
            Some(format!("{}  ·  {} 요청 중", container.name, action.label()));
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { ops::control(route, &container, action) });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none() {
                    return;
                }
                let tools = &mut this.guest_tools;
                tools.busy = None;
                tools.set_docker(None);
                tools.notice = Some(result.err().unwrap_or("작업을 완료했습니다.").into());
                this.refresh_guest_tools(true, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn guest_tool_button(
        &self,
        button: Stateful<Div>,
        name: impl Into<SharedString>,
        selected: Option<bool>,
        route: &crate::ssh::guest::GuestRoute,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<Div> {
        if self.dashboard_covered() {
            return button;
        }
        let page = self.page;
        let session = route.session.clone();
        // 접근성 클릭을 화면 좌표로 재생하면 스크롤이나 창 전환 뒤 다른 버튼을 누를 수 있다.
        let activate = move |this: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
            if this.page == page
                && !this.dashboard_covered()
                && let Some(current) = this.pve.new_ssh_route(this.monitor.read(cx))
                && session.ptr_eq(&current.session)
            {
                action(this, w, cx);
            }
        };
        let click = activate.clone();
        let press = cx.listener(move |this, _: &(), w, cx| activate(this, w, cx));
        button
            .role(gpui::Role::Button)
            .aria_label(name)
            .when_some(selected, |b, selected| b.aria_selected(selected))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                press(&(), w, cx)
            })
            .on_click(cx.listener(move |this, _, w, cx| click(this, w, cx)))
    }

    fn tools_card(&self, title: &'static str, path: &str, cx: &Context<Self>) -> Div {
        let t = &self.guest_tools;
        let read_at = match self.page {
            Page::Docker => t.docker_read_at,
            Page::Storage => t.volumes_read_at,
            _ => None,
        };
        let mut panel =
            card().p(px(16.)).gap(px(12.)).child(
                row()
                    .gap(px(8.))
                    .min_h(px(30.))
                    .child(icon(path, CPU, 18.).flex_shrink_0())
                    .child(col().flex_shrink_0().child(bold(title, 15.)).when_some(
                        read_at,
                        |c, at| {
                            c.child(label(
                                format!("SSH 조회  {}", crate::ubuntu::clock(at)),
                                11.,
                                MUTED,
                            ))
                        },
                    ))
                    .when(self.page == Page::Docker, |r| {
                        r.when_some(self.pve.current(self.monitor.read(cx)), |r, item| {
                            r.child(label(item.guest.label(), 12., MUTED).min_w_0().truncate())
                                .child(
                                    button("guest-docker-overview", "게스트 개요", false)
                                        .flex_shrink_0()
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.guest_navigate(Page::Overview, w, cx)
                                        })),
                                )
                        })
                    })
                    .when(t.busy.is_some(), |r| {
                        r.child(
                            label("조회 및 작업 중…", 12., MUTED)
                                .flex_shrink_0()
                                .ml_auto(),
                        )
                    })
                    .when(t.busy.is_none() && t.pending.is_none(), |r| {
                        let Some(route) = self.pve.route(self.monitor.read(cx)) else {
                            return r;
                        };
                        r.child(
                            self.guest_tool_button(
                                button("inside-refresh", "다시 조회", false)
                                    .flex_shrink_0()
                                    .ml_auto(),
                                format!("{title} 다시 조회"),
                                None,
                                &route,
                                cx,
                                |this, _, cx| this.refresh_guest_tools(true, cx),
                            ),
                        )
                    }),
            );
        if let Some((page, error)) = t.error
            && page == self.page
            && t.busy.is_none()
        {
            panel = panel.child(if page == Page::Docker {
                docker_read_error("컨테이너 목록을 불러오지 못했습니다", error)
            } else {
                label(error, 13., ORANGE)
            });
        }
        panel
    }

    fn guest_docker_filters(
        &self,
        count: usize,
        narrow: bool,
        route: &crate::ssh::guest::GuestRoute,
        cx: &Context<Self>,
    ) -> Div {
        let t = &self.guest_tools;
        let total = t.docker.items.len();
        let running = t.docker.items.iter().filter(|c| c.running()).count();
        let failed = t
            .docker
            .items
            .iter()
            .filter(|c| c.running() && c.health == Some(Health::Unhealthy))
            .count();
        let filtering = matches!(t.view, View::Members(_))
            || t.list.scope != Scope::All
            || !t.search.read(cx).text.trim().is_empty();
        let active = filtering || t.list.order != Order::Default;
        let search = row()
            .flex_1()
            .min_w_0()
            .gap(px(7.))
            .h(px(34.))
            .child(div().flex_1().min_w_0().child(t.search.clone()))
            .child(label("⌘F   ↑↓   ↵", 11., MUTED).flex_shrink_0());
        col()
            .gap(px(9.))
            .child(
                row()
                    .gap(px(12.))
                    .child(self.docker_view_switch(cx))
                    .child(search)
                    .child(label(
                        if filtering {
                            format!("검색 결과 {count} / {total}개")
                        } else {
                            format!("전체 {total}개")
                        },
                        12.,
                        INK,
                    ))
                    .when(!filtering && (!narrow || !active), |r| {
                        r.child(row().gap(px(5.)).child(dot(GREEN)).child(label(
                            format!("실행 중 {running}개"),
                            12.,
                            GREEN,
                        )))
                    })
                    .when(active, |r| {
                        r.child(self.guest_tool_button(
                            button("inside-reset", "초기화", false),
                            "Docker 검색 조건과 정렬 초기화",
                            None,
                            route,
                            cx,
                            |this, _, cx| {
                                let t = &mut this.guest_tools;
                                t.list = List::default();
                                if matches!(t.view, View::Members(_)) {
                                    t.view = View::Groups;
                                }
                                t.search.update(cx, |f, cx| f.set(String::new(), cx));
                                t.list_changed();
                                cx.notify();
                            },
                        ))
                    }),
            )
            .child(
                row()
                    .gap(px(4.))
                    .flex_wrap()
                    .children(
                        Scope::OPTIONS
                            .into_iter()
                            .enumerate()
                            .map(|(i, (scope, title))| {
                                let selected = t.list.scope == scope;
                                let option = button(("inside-scope", i), title, selected)
                                    .when(
                                        scope == Scope::Unhealthy && failed > 0 && !filtering,
                                        |b| {
                                            b.child(
                                                bold(failed.to_string(), 12.)
                                                    .text_color(rgb(ORANGE)),
                                            )
                                        },
                                    )
                                    .when(narrow, |b| b.px(px(8.)));
                                self.guest_tool_button(
                                    option,
                                    docker_option_name("상태 필터", title, selected),
                                    Some(selected),
                                    route,
                                    cx,
                                    move |this, w, cx| {
                                        let t = &mut this.guest_tools;
                                        t.list.scope = scope;
                                        t.search_changed(cx);
                                        t.resume_search(w, cx);
                                        cx.notify();
                                    },
                                )
                            }),
                    )
                    .child(
                        row()
                            .gap(px(3.))
                            .ml_auto()
                            .child(label("정렬", 12., MUTED))
                            .children(Order::OPTIONS.into_iter().enumerate().map(
                                |(i, (order, title))| {
                                    let selected = t.list.order == order;
                                    self.guest_tool_button(
                                        button(("inside-order", i), title, selected),
                                        docker_option_name("정렬", title, selected),
                                        Some(selected),
                                        route,
                                        cx,
                                        move |this, w, cx| {
                                            let t = &mut this.guest_tools;
                                            t.list.order = order;
                                            t.search_changed(cx);
                                            t.resume_search(w, cx);
                                            cx.notify();
                                        },
                                    )
                                },
                            )),
                    ),
            )
    }

    fn docker_memory_summary(
        &self,
        counts: guest_docker_list::MemoryCounts,
        route: &crate::ssh::guest::GuestRoute,
        cx: &Context<Self>,
    ) -> Div {
        let unknown = self.guest_tools.list.scope == Scope::MemoryUnknown;
        let (title, next) = if unknown {
            ("‹ 경고 목록", Scope::MemoryPressure)
        } else {
            ("미확인만 보기", Scope::MemoryUnknown)
        };
        let summary = format!(
            "메모리 85% 이상 {}개  ·  85% 미만 {}개  ·  비율 미확인 {}개",
            counts.high, counts.below, counts.unknown
        );
        row()
            .gap(px(9.))
            .flex_wrap()
            .child(
                label(summary.clone(), 12., INK)
                    .id("inside-memory-summary")
                    // 미확인은 상단 필터에 없으므로 돌아가기 버튼과 현재 조건을 구분한다.
                    .when(unknown && !self.dashboard_covered(), |line| {
                        let selected = docker_option_name("상태 필터", "메모리 비율 미확인", true);
                        line.role(gpui::Role::Status)
                            .aria_label(format!("{selected} · {summary}"))
                    }),
            )
            .child(
                self.guest_tool_button(
                    button("inside-memory-switch", title, false)
                        .border_1()
                        .border_color(rgb(LINE))
                        .flex_shrink_0(),
                    title,
                    None,
                    route,
                    cx,
                    move |this, w, cx| {
                        let tools = &mut this.guest_tools;
                        tools.list.scope = next;
                        tools.search_changed(cx);
                        tools.resume_search(w, cx);
                        cx.notify();
                    },
                ),
            )
    }

    fn guest_docker_detail(
        &self,
        entry: &guest_docker_list::Row<'_>,
        route: &crate::ssh::guest::GuestRoute,
        cx: &Context<Self>,
    ) -> Div {
        let t = &self.guest_tools;
        let c = entry.item;
        let id = c.identifier().to_string();
        let image = if c.image.is_empty() {
            "—"
        } else {
            c.image.as_str()
        };
        let mut detail =
            col()
                .p(px(12.))
                .gap(px(8.))
                .rounded(px(8.))
                .bg(rgb(0xf6f8fc))
                .child(
                    row()
                        .gap(px(8.))
                        .child(bold(c.name.clone(), 13.).flex_1().min_w_0())
                        .child(label(format!("ID  {}", &id[..12]), 12., MUTED))
                        .child(button("inside-copy-id", "전체 ID 복사", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.clone()));
                                this.guest_tools.notice =
                                    Some("컨테이너 ID를 복사했습니다.".into());
                                cx.notify();
                            }),
                        )),
                )
                .child(label(format!("이미지    {image}"), 12., INK))
                .when(c.running(), |r| {
                    let (health, color) = match c.health {
                        Some(Health::Healthy) => ("정상", GREEN),
                        Some(Health::Starting) => {
                            ("시작 중 · 아직 정상 여부가 정해지지 않았습니다.", MUTED)
                        }
                        Some(Health::Unhealthy) => (
                            "실패 · 컨테이너는 실행 중입니다. 로그에서 원인을 확인하세요.",
                            ORANGE,
                        ),
                        None => ("결과 없음", MUTED),
                    };
                    r.child(label(format!("Docker 상태 검사    {health}"), 12., color))
                })
                .when_some(c.project.clone(), |r, p| {
                    r.child(label(format!("Compose    {p}"), 12., MUTED))
                });
        if let Some((used, _)) = entry.memory
            && (entry.limit.is_some()
                || t.list.scope == Scope::MemoryUnknown
                || matches!(t.list.order, Order::Limit | Order::Headroom))
        {
            let limit_text = entry.limit.map_or_else(
                || format!("메모리  {used}  ·  한도 미확인"),
                |limit| memory_hint(used, limit),
            );
            detail = detail.child(label(limit_text, 12., INK));
        } else if t.list.scope == Scope::MemoryUnknown {
            detail = detail.child(label("메모리 사용량 미확인", 12., MUTED));
        }
        if let Some((item, action)) = &t.pending
            && item == c
        {
            return detail.child(
                col()
                    .rounded(px(7.))
                    .bg(rgb(0xfff6ea))
                    .p(px(10.))
                    .gap(px(6.))
                    .child(bold(
                        format!(
                            "{}  /  {}  ·  {}",
                            route.guest.label(),
                            item.name,
                            action.label()
                        ),
                        13.,
                    ))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                label("실행하면 서비스에 영향을 줄 수 있습니다.", 12., ORANGE)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(button("cancel-guest-docker", "취소", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.guest_tools.cancel();
                                    cx.notify()
                                }),
                            ))
                            .child(button("confirm-guest-docker", "실행 확인", true).on_click(
                                cx.listener(|this, event, _, cx| {
                                    this.confirm_guest_control(event, cx)
                                }),
                            )),
                    ),
            );
        }
        if t.busy.is_some() {
            return detail.child(label("작업이 끝나면 제어할 수 있습니다.", 12., MUTED).h(px(30.)));
        }
        if t.pending.is_none() {
            let mut actions = row().gap(px(8.));
            let mut allowed = false;
            for op in [Action::Start, Action::Stop, Action::Restart]
                .into_iter()
                .filter(|a| a.allowed(c))
            {
                allowed = true;
                let item = c.clone();
                let session = route.session.clone();
                actions = actions.child(button(op.label(), op.label(), false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let tools = &mut this.guest_tools;
                        if session.upgrade().is_some()
                            && tools.expanded.as_deref() == Some(item.identifier())
                            && tools.busy.is_none()
                            && tools.pending.is_none()
                            && tools.docker.items.contains(&item)
                        {
                            tools.pending = Some((item.clone(), op));
                            tools.notice = None;
                            cx.notify();
                        }
                    }),
                ));
            }
            if allowed {
                detail = detail.child(actions);
            }
        }
        detail
    }

    pub(super) fn guest_docker(&self, m: &Monitor, narrow: bool, cx: &Context<Self>) -> Div {
        let t = &self.guest_tools;
        let Some(route) = self.pve.route(m) else {
            return div();
        };
        let mut panel = self.tools_card("Docker 컨테이너", BOX, cx);
        if let Some(note) = &t.notice {
            panel = panel.child(label(note.clone(), 12., INK));
        }
        if t.docker_read_at.is_none() {
            return panel;
        }
        let (rows, counts) = t
            .list
            .select_with_counts(&t.docker, &t.search.read(cx).text, |c| t.view.matches(c));
        panel = panel.child(self.guest_docker_filters(rows.len(), narrow, &route, cx));
        if let View::Members(project) = &t.view {
            panel = panel.child(self.member_bar(project.as_deref(), cx));
        }
        let pressure = t.list.scope == Scope::MemoryPressure;
        let unknown = t.list.scope == Scope::MemoryUnknown;
        if pressure || unknown {
            panel = panel.child(self.docker_memory_summary(counts, &route, cx));
        }
        if rows.is_empty() {
            if t.busy.is_some() && !t.docker.items.is_empty() {
                return panel;
            }
            let hint = if pressure && !t.docker.items.is_empty() {
                "메모리 사용률이 85.0% 이상인 실행 중 컨테이너가 없습니다."
            } else if unknown && !t.docker.items.is_empty() {
                "메모리 비율 미확인 항목이 없습니다."
            } else if matches!(t.view, View::Members(_)) {
                "이 그룹에는 조건에 맞는 컨테이너가 없습니다. 그룹 목록에서 다른 대상을 선택하세요."
            } else if t.docker.items.is_empty() {
                "등록된 컨테이너가 없습니다."
            } else {
                "일치하는 컨테이너가 없습니다. 검색어나 상태를 변경해 보세요."
            };
            return panel.child(label(hint, 13., MUTED).py(px(16.)).text_center());
        }
        let by_headroom = t.list.order == Order::Headroom;
        if by_headroom && !unknown {
            panel = panel.child(label(
                "여유는 Docker가 표시한 메모리 한도에서 사용량을 뺀 추정치로, 호스트의 여유 메모리와 다를 수 있습니다.",
                12.,
                MUTED,
            ));
        }
        if t.view == View::Groups {
            return panel.child(self.docker_groups(&rows, cx));
        }
        let by_limit = t.list.order == Order::Limit;
        let memory_width = px(if by_headroom { 108. } else { 92. });
        if unknown {
            panel = panel.child(label(
                "메모리 사용량이나 한도를 확인할 수 없는 실행 중 컨테이너만 표시합니다.",
                12.,
                MUTED,
            ));
        } else if pressure {
            panel = panel.child(label(
                "Docker 메모리 한도의 85.0% 이상을 쓰는 실행 중 컨테이너만 표시합니다.",
                12.,
                MUTED,
            ));
        } else if by_limit {
            panel = panel.child(label(
                "Docker가 표시한 메모리 한도 기준입니다. 한도를 알 수 없으면 —로 표시합니다.",
                12.,
                MUTED,
            ));
        }
        let mut table = col();
        if !narrow {
            table = table.child(
                row()
                    .gap(px(9.))
                    .h(px(32.))
                    .px(px(10.))
                    .bg(rgb(0xf5f7fb))
                    .rounded(px(6.))
                    .child(label("컨테이너", 12., MUTED).flex_1())
                    .child(label("상태", 12., MUTED).w(px(80.)))
                    .child(label("CPU", 12., MUTED).w(px(70.)).text_right())
                    .child(
                        label(
                            match t.list.order {
                                Order::Headroom => "메모리 여유",
                                Order::Limit => "한도 대비",
                                _ => "메모리",
                            },
                            12.,
                            MUTED,
                        )
                        .w(memory_width)
                        .text_right(),
                    )
                    .child(label("작업", 12., MUTED).w(px(186.)).text_center()),
            );
        }
        for (i, entry) in rows.into_iter().enumerate() {
            let c = entry.item;
            let id = c.identifier();
            let expanded = t.expanded.as_deref() == Some(id);
            let pointed = t.cursor.container(id);
            let color = match c.state.as_str() {
                "running" if c.health == Some(Health::Unhealthy) => ORANGE,
                "running" => GREEN,
                "restarting" | "dead" => ORANGE,
                _ => MUTED,
            };
            let cpu = entry.cpu.map_or("—", |v| v.0);
            let memory = entry.memory.map_or("—", |v| v.0);
            let ratio = entry.limit.map(|value| ratio_text(value.percent));
            let ratio = ratio.as_deref().unwrap_or("—");
            let name = match &c.project {
                Some(project) => format!("{project}  ·  {}", c.image),
                None if c.image.is_empty() => format!("ID  {}", &id[..12]),
                None => c.image.clone(),
            };
            let info = col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(bold(c.name.clone(), 13.).truncate())
                .child(label(name, 12., MUTED).truncate())
                .when(narrow, |r| {
                    if by_headroom || by_limit || pressure {
                        r.child(
                            row()
                                .flex_wrap()
                                .gap(px(5.))
                                .when(!by_limit, |r| {
                                    let usage = if by_headroom {
                                        entry.limit.map_or_else(
                                            || "여유  —".into(),
                                            |limit| headroom_label(limit.headroom),
                                        )
                                    } else {
                                        format!("메모리  {memory}")
                                    };
                                    r.child(label(usage, 12., INK).max_w_full().truncate())
                                })
                                .child(
                                    label(format!("한도 대비  {ratio}"), 12., INK).flex_shrink_0(),
                                )
                                .child(label(format!("CPU  {cpu}"), 12., MUTED)),
                        )
                    } else {
                        r.child(
                            label(format!("CPU  {cpu}     메모리  {memory}"), 12., INK).truncate(),
                        )
                    }
                });
            let mut actions = row().w(px(186.)).flex_shrink_0().justify_end().gap(px(5.));
            for (title, target) in [
                ("터미널", Target::Shell(c.clone())),
                ("로그", Target::Logs(c.clone())),
            ] {
                if !c.running() && !target.read_only() {
                    continue;
                }
                let session = route.session.clone();
                actions = actions.child(
                    button(
                        SharedString::from(format!("inside-{id}-{title}")),
                        title,
                        false,
                    )
                    .border_1()
                    .border_color(rgb(LINE))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{} {title}", c.name))
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, w, cx| {
                            // 그룹을 펼친 두 번째 클릭이 그 자리에 생긴 셸이나 로그를 열지 않게 한다.
                            if event.click_count() == 1
                                && let Some(route) = this.pve.new_ssh_route(this.monitor.read(cx))
                                && session.ptr_eq(&route.session)
                            {
                                this.start_workspace(
                                    Destination::Guest(route),
                                    Some(target.clone()),
                                    w,
                                    cx,
                                );
                            }
                        },
                    )),
                );
            }
            // 펼치기 전 행의 위치를 써야 첫 클릭에도 올바른 위치로 이동한다.
            let anchor = gpui::ScrollAnchor::for_handle(t.scroll.clone());
            let target = anchor.clone();
            let key = id.to_string();
            let toggle = move |this: &mut Self,
                               event: &ClickEvent,
                               w: &mut Window,
                               cx: &mut Context<Self>| {
                let tools = &mut this.guest_tools;
                tools.cancel();
                tools.cursor = Default::default();
                tools.expanded = (tools.expanded.as_deref() != Some(&key)).then(|| key.clone());
                if tools.expanded.is_some()
                    && tools.scroll.bounds().bottom() - event.position().y < px(225.)
                {
                    target.scroll_to(w, cx);
                }
                tools.notice = None;
                cx.notify()
            };
            let row_name = row()
                .id(SharedString::from(format!("inside-name-{id}")))
                .cursor_pointer()
                .gap(px(9.))
                .flex_1()
                .min_w_0()
                .on_click(cx.listener(toggle.clone()))
                .child(icon(BOX, CPU, 16.).flex_shrink_0())
                .child(info);
            actions = actions.child(
                button(
                    SharedString::from(format!("inside-info-{id}")),
                    if expanded { "접기" } else { "상세" },
                    expanded,
                )
                .role(gpui::Role::Button)
                .aria_label(format!("{} 상세 정보", c.name))
                .on_click(cx.listener(toggle)),
            );
            let line = row()
                .id(SharedString::from(format!("inside-row-{id}")))
                .gap(px(9.))
                .px(px(10.))
                .py(px(11.))
                .flex_shrink_0()
                .when(i > 0, |r| r.border_t_1().border_color(rgb(LINE)))
                .anchor_scroll(Some(anchor))
                .when(expanded, |r| r.bg(rgb(0xf6f8fc)))
                .when(pointed, |r| r.bg(rgb(BLUE_BG)))
                .hover(|r| r.bg(rgb(0xf5f8fd)))
                .child(row_name)
                .child(
                    row()
                        .w(px(80.))
                        .gap(px(5.))
                        .flex_shrink_0()
                        .child(dot(color))
                        .child(
                            col()
                                .gap(px(2.))
                                .child(label(c.label(), 12., color))
                                .when_some(c.health, |v, health| {
                                    let (text, tone) = match health {
                                        Health::Healthy => ("검사 정상", MUTED),
                                        Health::Starting => ("검사 중", MUTED),
                                        Health::Unhealthy => ("검사 실패", ORANGE),
                                    };
                                    v.child(label(text, 11., tone))
                                }),
                        ),
                )
                .when(!narrow, |r| {
                    let display = match t.list.order {
                        Order::Headroom => entry
                            .limit
                            .map_or_else(|| "—".into(), |limit| headroom_text(limit.headroom)),
                        Order::Limit => ratio.to_owned(),
                        _ => memory.to_owned(),
                    };
                    r.child(
                        label(cpu.to_owned(), 13., INK)
                            .w(px(70.))
                            .text_right()
                            .truncate(),
                    )
                    .child(
                        col()
                            .id(SharedString::from(format!("inside-mem-{id}")))
                            .w(memory_width)
                            .items_end()
                            .gap(px(4.))
                            .flex_shrink_0()
                            .child(label(display, 13., INK).max_w_full().truncate())
                            .when(pressure && !by_limit, |r| {
                                r.child(label(ratio.to_owned(), 12., MUTED).max_w_full().truncate())
                            })
                            .when_some(entry.limit, |r, limit| {
                                let hint = memory_hint(memory, limit);
                                r.tooltip(move |_, cx| {
                                    cx.new(|_| console::ToolLabel(hint.clone().into())).into()
                                })
                                .child(
                                    div().w_full().h(px(3.)).rounded_full().bg(rgb(LINE)).child(
                                        div().h_full().rounded_full().bg(rgb(MEMORY)).w(
                                            gpui::relative(
                                                (limit.percent / 100.).clamp(0., 1.) as f32
                                            ),
                                        ),
                                    ),
                                )
                            }),
                    )
                })
                .child(actions);
            let reveal = pointed && t.cursor.reveal();
            if expanded || reveal {
                let entry = col()
                    .relative()
                    .flex_shrink_0()
                    .child(line)
                    .when(expanded, |r| {
                        r.child(self.guest_docker_detail(&entry, &route, cx))
                    });
                table = table.child(entry.when(reveal, |r| {
                    r.child(guest_docker_keys::reveal(t.scroll.clone()))
                }));
            } else {
                table = table.child(line);
            }
        }
        panel.child(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_option_names_distinguish_groups_and_selection_without_ax_selected() {
        let mut names = std::collections::HashSet::new();
        let scopes = Scope::OPTIONS.map(|(_, title)| ("상태 필터", title));
        let orders = Order::OPTIONS.map(|(_, title)| ("정렬", title));
        for (group, title) in scopes.into_iter().chain(orders) {
            let idle = docker_option_name(group, title, false);
            let selected = docker_option_name(group, title, true);
            assert!(idle.contains(group) && idle.contains(title));
            assert!(!idle.contains("선택됨"));
            assert_eq!(selected.strip_suffix(" · 선택됨"), Some(idle.as_str()));
            assert!(names.insert(idle));
            assert!(names.insert(selected));
        }
    }
}
