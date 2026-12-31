//! 앱의 배포 화면에서 기존 컨테이너와 Swarm 작업은 조회 전용으로 다룬다.
use super::*;
use crate::{
    proxmox_targets::Guest,
    ssh::Destination,
    ssh::inventory::{self, Catalog, Container, Task},
};

#[path = "runtime_details.rs"]
mod runtime_details;
#[path = "runtime_filter.rs"]
mod runtime_filter;
#[path = "runtime_tasks.rs"]
mod runtime_tasks;
use runtime_filter::{Filter, PAGE, Results, Scope, shortfall};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Projects,
    Runtime,
    Dokploy,
}

#[derive(Clone)]
struct LogOrigin {
    project: Option<String>,
    id: String,
    page: usize,
}

#[derive(Clone)]
enum LogReturn {
    Container(LogOrigin),
    Service { service: String, container: String },
}

impl LogReturn {
    fn target(&self, panel: &Panel, page: Page) -> Option<crate::ssh::Target> {
        let catalog = panel.catalog.as_ref()?;
        match self {
            Self::Container(origin)
                if page != Page::Docker || panel.selection.opened(&origin.id) =>
            {
                catalog.log_target(origin.project.as_deref(), &origin.id)
            }
            Self::Service { service, container }
                if page == Page::Terminal && panel.selection.opened(service) =>
            {
                catalog.service_log_target(service, container)
            }
            _ => None,
        }
    }
}

pub(super) struct Panel {
    tab: Tab,
    log_origin: Option<LogReturn>,
    search: Entity<Input>,
    filter: Filter,
    selection: runtime_details::Selection,
    pub(super) scroll: gpui::ScrollHandle,
    catalog: Option<Catalog>,
    // 조회 중이거나 실패한 서비스는 검색·페이지 변경 뒤에도 같은 ID로 찾는다.
    history_target: Option<String>,
    details: Option<(String, Vec<Task>)>,
    history: runtime_tasks::History,
    busy: bool,
    error: Option<&'static str>,
}

impl Panel {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "프로젝트, 서비스, 이미지, ID 검색", "", false);
        cx.observe(&search, |this, field, cx| {
            if this.delivery.search == field {
                let input = field.read(cx);
                if !input.composing() {
                    this.delivery.filter.apply_query(&input.text);
                }
                this.delivery.go_to(0, cx);
            }
        })
        .detach();
        Self {
            tab: Tab::Projects,
            log_origin: None,
            search,
            filter: Filter::default(),
            selection: Default::default(),
            scroll: gpui::ScrollHandle::new(),
            catalog: None,
            history_target: None,
            details: None,
            history: Default::default(),
            busy: false,
            error: None,
        }
    }

    pub(super) fn runtime(&self) -> bool {
        self.tab == Tab::Runtime
    }

    fn select_tab(&mut self, tab: Tab, cx: &mut Context<Dashboard>) -> bool {
        if self.tab == tab {
            return false;
        }
        if self.filter.group.is_some() {
            self.reset(cx);
        } else {
            self.go_to(0, cx);
        }
        self.tab = tab;
        true
    }

    fn go_to(&mut self, page: usize, cx: &mut Context<Dashboard>) {
        self.log_origin = None;
        self.selection.close();
        self.filter.page = page;
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    fn change_filter(&mut self, cx: &mut Context<Dashboard>, change: impl FnOnce(&mut Filter)) {
        let input = self.search.read(cx);
        if input.composing() {
            return;
        }
        change(&mut self.filter);
        if self.filter.conflicts_with_health(&input.text) {
            let text = runtime_filter::with_failures(&input.text, false);
            self.search.update(cx, |f, cx| f.set(text, cx));
        } else {
            self.go_to(0, cx);
        }
    }

    fn reset(&mut self, cx: &mut Context<Dashboard>) {
        self.filter = Filter::default();
        self.search.update(cx, |f, cx| f.set(String::new(), cx));
        self.go_to(0, cx);
    }

    fn search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Dashboard>,
    ) -> bool {
        if !self.runtime() {
            return false;
        }
        let Some(catalog) = &self.catalog else {
            return false;
        };
        let k = &e.keystroke;
        let m = k.modifiers;
        let input = self.search.read(cx);
        if m.platform && !m.alt && !m.shift && !m.control && k.key == "f" {
            let focus = input.focus.clone();
            self.selection.close();
            self.scroll.set_offset(Default::default());
            w.focus(&focus, cx);
            cx.notify();
            return true;
        }
        if !input.focus.is_focused(w) {
            return false;
        }
        if input.composing() {
            // 바깥 화면의 Esc 처리가 조합 중인 검색창의 포커스를 옮기지 않게 한다.
            return k.key == "escape";
        }
        if m.platform || m.alt || m.shift || m.control {
            return false;
        }
        if matches!(k.key.as_str(), "up" | "down" | "enter") {
            if k.key == "enter" && (e.is_held || self.selection.close()) {
                cx.notify();
                return true;
            }
            let page = self.filter.page;
            self.selection
                .step(&mut self.filter, catalog, &input.text, k.key == "up");
            if self.filter.page > page {
                self.scroll.set_offset(Default::default());
            }
            cx.notify();
            return true;
        }
        if k.key == "escape" {
            if e.is_held || self.selection.close() {
                cx.notify();
                return true;
            }
            if !input.text.is_empty() {
                self.search.update(cx, |f, cx| f.set(String::new(), cx));
                return true;
            }
            if self.filter.clear_project_attention() {
                self.go_to(0, cx);
                return true;
            }
            if self.filter.scope != Scope::All || self.filter.attention {
                self.reset(cx);
                return true;
            }
        }
        false
    }

    pub(super) fn api(&self) -> bool {
        self.tab == Tab::Dokploy
    }

    pub(super) fn reading_runtime(&self) -> bool {
        self.busy
    }

    pub(super) fn native(&self) -> bool {
        self.tab == Tab::Projects
    }
}

enum Reading {
    Catalog(Catalog),
    Tasks(String, Vec<Task>),
}

// 단축키와 안내 모두 현재 검색 페이지에서 이름 상세를 연 서비스에만 적용한다.
fn selected_service<'a>(
    rows: &Results<'a>,
    selection: &runtime_details::Selection,
) -> Option<&'a str> {
    rows.services
        .iter()
        .find_map(|(_, service)| selection.opened(&service.id).then_some(service.id.as_str()))
}

fn container_line(
    p: &Panel,
    c: &Container,
    project: Option<&str>,
    session: Option<&std::sync::Weak<()>>,
    cx: &Context<Dashboard>,
) -> Div {
    let origin = LogReturn::Container(LogOrigin {
        project: project.map(str::to_owned),
        id: c.id.clone(),
        page: p.filter.page,
    });
    let health = p.catalog.as_ref().and_then(|catalog| catalog.health(&c.id));
    runtime_container(p, c, origin, health, session, cx)
}

fn runtime_container(
    p: &Panel,
    c: &Container,
    origin: LogReturn,
    health: Option<crate::ssh::Health>,
    session: Option<&std::sync::Weak<()>>,
    cx: &Context<Dashboard>,
) -> Div {
    use crate::ssh::Health;
    let (status, color) = match c.state.as_str() {
        "running" => match health {
            Some(Health::Unhealthy) => ("실행 · 검사 실패", ORANGE),
            Some(Health::Starting) => ("실행 · 검사 중", MUTED),
            Some(Health::Healthy) => ("실행 · 검사 정상", GREEN),
            None => ("실행 중", GREEN),
        },
        "paused" => ("일시 정지", ORANGE),
        "exited" | "dead" | "stopped" => ("정지", MUTED),
        "removing" => ("제거 중", MUTED),
        "created" => ("생성됨", MUTED),
        "restarting" => ("재시작 중", ORANGE),
        _ => (c.state.as_str(), MUTED),
    };
    let nested = matches!(origin, LogReturn::Service { .. });
    let name = if nested {
        // 서비스가 선택된 상태를 유지하면서 긴 작업명과 전체 컨테이너 ID를 확인할 수 있게 한다.
        let tip = format!("{}  ·  {}", c.name, c.id);
        bold(c.name.clone(), 13.)
            .truncate()
            .id(SharedString::from(format!(
                "runtime-service-container-{}",
                c.id
            )))
            .tooltip(move |_, cx| cx.new(|_| console::ToolLabel(tip.clone().into())).into())
    } else {
        p.selection.name(&c.id, &c.name, 13., cx)
    };
    let line = row()
        .gap(px(9.))
        .border_t_1()
        .border_color(rgb(LINE))
        .pt(px(10.))
        .child(icon(BOX, CPU, 16.))
        .child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(name)
                .child(label(c.image.clone(), 12., MUTED).truncate())
                .child(
                    label(
                        format!("{}  ·  생성  {}", &c.id[..12], c.created),
                        11.,
                        MUTED,
                    )
                    .truncate(),
                ),
        )
        .child(dot(color))
        .child(label(status.to_owned(), 12., color));
    let content = |line| {
        if nested {
            line
        } else {
            p.inspected(line, &c.id, &c.name, &c.image, cx)
        }
    };
    let Some(session) = session else {
        return content(line);
    };
    let open = |page: Page| {
        let session = session.clone();
        let id = c.id.clone();
        let origin = origin.clone();
        cx.listener(move |this, event: &ClickEvent, w, cx| {
            if event.click_count() == 1
                && this.page == Page::Deployments
                && this.delivery.runtime()
                && let Some(route) = this.pve.route(this.monitor.read(cx))
                && session.ptr_eq(&route.session)
                && let Some(target) = origin.target(&this.delivery, page)
            {
                this.delivery.log_origin = Some(origin.clone());
                if page == Page::Docker {
                    this.guest_tools.filter_by_container_id(&id, cx);
                    this.guest_navigate(Page::Docker, w, cx);
                } else {
                    this.start_workspace(Destination::Guest(route), Some(target), w, cx);
                }
            }
        })
    };
    let title = if c.state == "running" {
        "실시간 로그"
    } else {
        "최근 로그"
    };
    content(
        line.child(
            button(
                SharedString::from(format!("runtime-log-{}", c.id)),
                title,
                false,
            )
            .border_1()
            .border_color(rgb(LINE))
            .role(gpui::Role::Button)
            .aria_label(format!("{} {title}", c.name))
            .on_click(open(Page::Terminal)),
        ),
    )
    .when(!nested && p.selection.opened(&c.id), |detail| {
        detail.child(
            row().justify_end().child(
                button("runtime-docker", "Docker에서 보기", false)
                    .border_1()
                    .border_color(rgb(LINE))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{} Docker에서 보기", c.name))
                    .on_click(open(Page::Docker)),
            ),
        )
    })
}

impl Dashboard {
    pub(super) fn open_guest_project_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pve.current(self.monitor.read(cx)).is_none()
            || self.projects.work_status().is_none()
        {
            return;
        }
        // 메뉴 진입 시 선택된 탭을 조회하므로 실행 현황을 먼저 읽지 않게 한다.
        self.delivery.select_tab(Tab::Projects, cx);
        self.guest_navigate(Page::Deployments, w, cx);
    }

    pub(super) fn show_guest_runtime(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Deployments || !self.delivery.native() || self.delivery.busy {
            return;
        }
        self.delivery.reset(cx);
        self.delivery.tab = Tab::Runtime;
        self.open_guest_deployments(cx);
        w.focus(&self.focus, cx);
    }

    pub(super) fn view_project_containers(
        &mut self,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.delivery.native() || self.delivery.busy {
            return;
        }
        self.delivery.tab = Tab::Runtime;
        self.delivery.filter = Filter::for_project(name);
        self.delivery
            .search
            .update(cx, |input, cx| input.set(String::new(), cx));
        self.open_guest_deployments(cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn open_guest_deployments(&mut self, cx: &mut Context<Self>) {
        match self.delivery.tab {
            Tab::Projects => self.load_guest_projects(false, cx),
            Tab::Runtime => self.read_runtime(None, cx),
            Tab::Dokploy => {}
        }
    }

    pub(super) fn refresh_guest_deployments(&mut self, cx: &mut Context<Self>) {
        match self.delivery.tab {
            Tab::Projects => self.load_guest_projects(true, cx),
            Tab::Runtime => self.read_runtime(None, cx),
            Tab::Dokploy => self.reload_dokploy(cx),
        }
    }

    pub(super) fn runtime_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &mut self.delivery;
        let k = &e.keystroke;
        let toggle = k.key == "enter" && k.modifiers == gpui::Modifiers::command();
        let navigate =
            matches!(k.key.as_str(), "up" | "down") && k.modifiers == gpui::Modifiers::alt();
        if !toggle && !navigate {
            return p.search_key(e, w, cx);
        }
        if !p.runtime() || p.busy || e.is_held {
            return false;
        }
        let input = p.search.read(cx);
        let Some(catalog) = &p.catalog else {
            return false;
        };
        if !input.focus.is_focused(w) || input.composing() {
            return false;
        }
        let rows = p.filter.select(catalog, &input.text);
        let Some(service) = selected_service(&rows, &p.selection) else {
            return false;
        };
        if toggle {
            let id = service.to_owned();
            self.read_runtime(Some(id), cx);
            return true;
        }
        if let Some((id, tasks)) = &p.details
            && id == service
            && p.history.step(tasks, k.key == "up")
        {
            cx.notify();
            return true;
        }
        false
    }

    fn read_runtime(&mut self, service: Option<String>, cx: &mut Context<Self>) {
        if self.page != Page::Deployments || self.delivery.tab != Tab::Runtime || self.delivery.busy
        {
            return;
        }
        let Some(route) = self.pve.route(self.monitor.read(cx)) else {
            return;
        };
        let session = route.session.clone();
        let p = &mut self.delivery;
        if let Some(id) = &service {
            if !p
                .catalog
                .as_ref()
                .is_some_and(|c| c.services.iter().any(|s| s.id == *id))
            {
                return;
            }
            if p.details.as_ref().is_some_and(|d| d.0 == *id) {
                p.details = None;
                p.history = Default::default();
                cx.notify();
                return;
            }
        } else {
            if let Some(catalog) = p.catalog.take() {
                p.selection.begin_refresh(&catalog);
            }
            p.scroll.set_offset(Default::default());
        }
        p.details = None;
        p.history = Default::default();
        p.history_target = service.clone();
        p.busy = true;
        p.error = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            match service {
                Some(id) => inventory::tasks(route, &id).map(|tasks| Reading::Tasks(id, tasks)),
                None => inventory::list(route).map(Reading::Catalog),
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none() {
                    return;
                }
                let loaded_catalog = matches!(&result, Ok(Reading::Catalog(_)));
                let p = &mut this.delivery;
                // 실행 기록 조회 중 로그나 Docker에서 복귀하면 busy 때문에 목록 조회가 보류된다.
                // 성공 응답이 history_target을 지우기 전에 요청 종류를 판별한다.
                let resume_catalog = p.history_target.is_some() && p.log_origin.is_some();
                p.busy = false;
                match result {
                    Ok(Reading::Catalog(c)) => p.catalog = Some(c),
                    Ok(Reading::Tasks(id, rows)) => {
                        p.history_target = None;
                        p.details = Some((id, rows));
                    }
                    Err(error) => p.error = Some(error),
                }
                if resume_catalog && this.page == Page::Deployments && p.runtime() {
                    this.read_runtime(None, cx);
                } else if loaded_catalog
                    && this.page == Page::Deployments
                    && p.runtime()
                    && let Some(catalog) = &p.catalog
                {
                    let query = &p.search.read(cx).text;
                    match p.log_origin.take() {
                        Some(LogReturn::Container(origin)) => {
                            p.selection
                                .restore_log(&mut p.filter, catalog, query, origin);
                        }
                        Some(LogReturn::Service { service, container }) => {
                            p.selection.restore_service_log(
                                &mut p.filter,
                                catalog,
                                query,
                                service,
                                &container,
                            );
                        }
                        None => p.selection.restore(&mut p.filter, catalog, query),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn guest_deployments(&self, guest: &Guest, w: &Window, cx: &Context<Self>) -> Div {
        let p = &self.delivery;
        let status = self
            .projects
            .work_status()
            .filter(|_| p.tab != Tab::Projects);
        let open_tab = |tab| {
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                if !this.delivery.select_tab(tab, cx) {
                    return;
                }
                this.dokploy.dismiss(cx);
                this.projects.cancel_confirmation();
                this.open_guest_deployments(cx);
                w.focus(&this.focus, cx);
                cx.notify();
            })
        };
        let tabs = row()
            .gap(px(6.))
            .flex_wrap()
            .children(
                [
                    (Tab::Projects, "프로젝트"),
                    (Tab::Runtime, "실행 현황"),
                    (Tab::Dokploy, "Dokploy 연동"),
                ]
                .into_iter()
                .map(|(tab, title)| {
                    button(title, title, p.tab == tab)
                        .when_some(status.filter(|_| tab == Tab::Projects), |el, status| {
                            let colors = &terminal_theme::LIGHT;
                            let tip = format!("프로젝트  ·  {}", status.label());
                            el.relative()
                                .role(gpui::Role::Button)
                                .aria_label(tip.clone())
                                .tooltip(move |_, cx| {
                                    cx.new(|_| console::ToolLabel(tip.clone().into())).into()
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .right(px(-4.))
                                        .top(px(-5.))
                                        .rounded_full()
                                        .bg(rgb(status.background(colors)))
                                        .p(px(2.))
                                        .child(icon(status.symbol(), status.color(colors), 13.)),
                                )
                        })
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(open_tab(tab))
                }),
            )
            .child(
                label(guest.label(), 12., MUTED)
                    .ml_auto()
                    .min_w_0()
                    .truncate(),
            );
        col()
            .gap(px(12.))
            .flex_shrink_0()
            .child(tabs)
            .when(p.api() && !self.dokploy.connected(), |body| {
                let shortcut = |id: &'static str, title, tab| {
                    button(id, title, true)
                        .role(gpui::Role::Button)
                        .aria_label(title)
                        .flex_shrink_0()
                        .on_click(open_tab(tab))
                };
                body.child(
                    card()
                        .p(px(16.))
                        .gap(px(8.))
                        .child(bold("Dokploy API 키 없이 사용", 15.))
                        .child(label(
                            "SSH로 직접 배포할 프로젝트를 열거나 기존 컨테이너와 Swarm 서비스를 확인하세요.",
                            13.,
                            MUTED,
                        ))
                        .child(
                            row().gap(px(8.)).flex_wrap()
                                .child(shortcut("dk-ssh-projects", "SSH 직접 배포", Tab::Projects))
                                .child(shortcut("dk-ssh-runtime", "실행 현황", Tab::Runtime)),
                        ),
                )
            })
            .child(match p.tab {
                Tab::Projects => self.live_projects(None, w, cx),
                Tab::Runtime => self.runtime_catalog(cx),
                Tab::Dokploy => self.dokploy_page(guest, cx),
            })
    }

    fn runtime_pages(&self, count: usize, cx: &Context<Self>) -> Div {
        let page = self.delivery.filter.page;
        let pages = count.div_ceil(PAGE);
        let turn = |id, title, n| {
            button(id, title, false)
                .on_click(cx.listener(move |this, _, _, cx| this.delivery.go_to(n, cx)))
        };
        row()
            .gap(px(5.))
            .when(count > 0, |r| {
                r.child(label(format!("{count}개 항목"), 12., MUTED))
            })
            .when(pages > 1, |r| {
                r.when(page > 0, |v| {
                    v.child(turn("runtime-prev", "이전", page - 1))
                })
                .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                .when(page + 1 < pages, |v| {
                    v.child(turn("runtime-next", "다음", page + 1))
                })
            })
    }

    fn runtime_filters(&self, results: &Results<'_>, cx: &Context<Self>) -> Div {
        let p = &self.delivery;
        let query = &p.search.read(cx).text;
        let failed = runtime_filter::filters_failures(query);
        let attention = p.catalog.as_ref().map_or(results.attention, |catalog| {
            p.filter.attention_count(catalog, query, results)
        });
        let mut line = row().gap(px(5.)).flex_wrap();
        if let Some(group) = &p.filter.group {
            line = line
                .child(label("Compose", 12., CPU))
                .child(bold(group.clone(), 13.).min_w_0().truncate());
        } else {
            for (index, (value, title)) in [
                (Scope::All, "전체"),
                (Scope::Compose, "Compose"),
                (Scope::Swarm, "Swarm"),
                (Scope::Local, "기타"),
            ]
            .into_iter()
            .enumerate()
            {
                line = line.child(
                    button(("runtime-scope", index), title, p.filter.scope == value).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.delivery
                                .change_filter(cx, |filter| filter.scope = value);
                        }),
                    ),
                );
            }
        }
        let changed = p.filter.scope != Scope::All
            || p.filter.attention
            || !p.search.read(cx).text.is_empty();
        col()
            .gap(px(8.))
            .child(
                line.child(
                    button("runtime-attention", "미실행 · 부족", p.filter.attention)
                        .child(label(
                            attention.to_string(),
                            12.,
                            if attention > 0 { ORANGE } else { MUTED },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.delivery
                                .change_filter(cx, |filter| filter.attention = !filter.attention);
                        })),
                )
                .child(
                    button("runtime-health", "검사 실패", failed)
                        .role(gpui::Role::Button)
                        .aria_label(if failed {
                            "검사 실패 조건 해제"
                        } else {
                            "검사 실패 컨테이너만 표시"
                        })
                        .tooltip(|_, cx| {
                            cx.new(|_| {
                                console::ToolLabel(
                                    "검색 조건  ·  검사:실패  검사:정상  검사:진행".into(),
                                )
                            })
                            .into()
                        })
                        .on_click(cx.listener(|this, _, w, cx| {
                            let search = &this.delivery.search;
                            let input = search.read(cx);
                            if input.composing() {
                                return;
                            }
                            let enabled = !runtime_filter::filters_failures(&input.text);
                            let text = runtime_filter::with_failures(&input.text, enabled);
                            let focus = input.focus.clone();
                            search.update(cx, |f, c| f.set(text, c));
                            w.focus(&focus, cx);
                        })),
                )
                .child(div().ml_auto())
                .when(changed, |v| {
                    v.child(
                        button(
                            "runtime-reset",
                            if p.filter.group.is_some() {
                                "전체 현황"
                            } else {
                                "초기화"
                            },
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.delivery.reset(cx))),
                    )
                }),
            )
            .child(
                row()
                    .gap(px(9.))
                    .flex_wrap()
                    .child(div().min_w(px(170.)).flex_1().child(p.search.clone()))
                    .child(label("⌘F  ↑↓ 상세", 11., MUTED))
                    .child(self.runtime_pages(results.count, cx)),
            )
    }

    fn runtime_catalog(&self, cx: &Context<Self>) -> Div {
        let p = &self.delivery;
        let mut area = col().gap(px(12.)).flex_shrink_0();
        let overview = p.catalog.as_ref().map_or_else(
            || "빌드 이력은 각 배포 도구에서 확인하세요.".to_owned(),
            |c| {
                if p.filter.group.is_some() {
                    "Compose 이름으로 찾은 결과입니다. 이 목록에서는 소유자와 배포 버전을 확인하지 않습니다.".to_owned()
                } else if p.filter.attention {
                    "실행 중이 아닌 컨테이너와 복제본 수가 목표보다 적은 서비스를 표시합니다."
                        .to_owned()
                } else if c.partial {
                    format!(
                        "Compose 프로젝트 {}개   ·   Swarm 서비스 미확인   ·   기타 컨테이너 {}개",
                        c.compose.len(),
                        c.local.len()
                    )
                } else {
                    format!(
                        "Compose 프로젝트 {}개   ·   Swarm 서비스 {}개   ·   기타 컨테이너 {}개",
                        c.compose.len(),
                        c.services.len(),
                        c.local.len()
                    )
                }
            },
        );
        let mut header =
            card()
                .p(px(16.))
                .gap(px(10.))
                .child(
                    row()
                        .gap(px(9.))
                        .child(icon(BOX, CPU, 19.))
                        .child(bold("Docker 실행 현황", 16.))
                        .child(label("SSH  ·  조회 전용", 12., MUTED).ml_auto())
                        .when(!p.busy && p.error.is_some() && p.catalog.is_none(), |r| {
                            r.child(button("retry-runtime", "다시 조회", true).on_click(
                                cx.listener(|this, _, _, cx| this.read_runtime(None, cx)),
                            ))
                        }),
                )
                .child(label(overview, 12., MUTED));
        let Some(c) = &p.catalog else {
            if let Some(error) = p.error {
                header = header.child(guest_tools::docker_read_error(
                    "Docker 실행 현황을 불러오지 못했습니다",
                    error,
                ));
            }
            if p.busy {
                header = header.child(label("실행 정보를 조회하고 있습니다.", 13., CPU));
            }
            return area.child(header);
        };
        let results = p.filter.select(c, &p.search.read(cx).text);
        let history_error =
            |error| guest_tools::docker_read_error("서비스 실행 기록을 불러오지 못했습니다", error);
        if let Some(id) = &p.history_target
            && !results.services.iter().any(|(_, svc)| svc.id == *id)
        {
            if let Some(svc) = c.services.iter().find(|svc| svc.id == *id) {
                header =
                    header.child(label(format!("Swarm  ·  {}", svc.name), 12., CPU).truncate());
            }
            if let Some(error) = p.error {
                header = header.child(history_error(error));
            } else if p.busy {
                header = header.child(label("서비스 실행 기록을 조회하고 있습니다.", 13., CPU));
            }
        }
        header = header.child(self.runtime_filters(&results, cx));
        if c.partial {
            header = header.child(label(
                "Swarm 전체 목록을 확인할 수 없어 이 게스트에서 확인된 컨테이너를 표시합니다.",
                12.,
                ORANGE,
            ));
        }
        area = area.child(header);
        let session = self.pve.route(self.monitor.read(cx)).map(|r| r.session);
        let selected = selected_service(&results, &p.selection);
        for (name, items) in results.compose {
            let all = &c.compose[name];
            let running = all.iter().filter(|v| v.state == "running").count();
            let shown = if all.len() == items.len() {
                String::new()
            } else {
                format!("{}개 표시  ·  ", items.len())
            };
            area = area.child(
                card()
                    .p(px(15.))
                    .gap(px(10.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(label("Compose", 12., CPU))
                            .child(bold(name.to_owned(), 15.).min_w_0().truncate().flex_1())
                            .child(label(
                                format!("{shown}{running} / {} 실행 중", all.len()),
                                12.,
                                MUTED,
                            )),
                    )
                    .children(
                        items
                            .into_iter()
                            .map(|i| container_line(p, i, Some(name), session.as_ref(), cx)),
                    ),
            );
        }
        for (index, svc) in results.services {
            let controls = runtime_tasks::Controls {
                service: &svc.id,
                session: session.as_ref(),
                cx,
            };
            let id = svc.id.clone();
            let tasks = p.details.as_ref().filter(|d| d.0 == id);
            let target = p.history_target.as_ref() == Some(&id);
            let error = p.error.filter(|_| target);
            let title = if target && p.busy {
                "조회 중"
            } else if error.is_some() {
                "다시 조회"
            } else if tasks.is_some() {
                "접기"
            } else {
                "실행 기록"
            };
            let action = button(("task-history", index), title, !p.busy || target)
                .flex_shrink_0()
                .role(gpui::Role::Button)
                .aria_label(format!("{} {title}", svc.name));
            let action = if p.busy {
                action
                    .cursor_default()
                    .opacity(if target { 0.8 } else { 0.45 })
                    .aria_description("실행 기록 조회가 끝나면 사용할 수 있습니다.")
            } else {
                p.history.bind(
                    action.aria_expanded(tasks.is_some()),
                    &controls,
                    |this, id, cx| this.read_runtime(Some(id.to_owned()), cx),
                )
            };
            let summary = col()
                .gap(px(9.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(label("Swarm", 12., CPU))
                        .child(p.selection.name(&svc.id, &svc.name, 15., cx).flex_1())
                        .child(
                            label(
                                format!("전체 복제본 {}", svc.replicas),
                                12.,
                                if shortfall(&svc.replicas) {
                                    ORANGE
                                } else {
                                    MUTED
                                },
                            )
                            .max_w(px(180.))
                            .truncate(),
                        )
                        .child(action),
                )
                .child(label(svc.image.clone(), 12., MUTED).truncate())
                .when(!p.busy && selected == Some(svc.id.as_str()), |summary| {
                    let hint = match tasks {
                        None => "⌘↩ 실행 기록 열기",
                        Some((_, rows)) if p.history.has_rows(rows) => {
                            "⌘↩ 실행 기록 접기  ·  ⌥↑↓ 기록 이동"
                        }
                        Some(_) => "⌘↩ 실행 기록 접기",
                    };
                    summary.child(label(hint, 11., MUTED))
                });
            let mut service = card()
                .p(px(15.))
                .gap(px(9.))
                .child(p.inspected(summary, &svc.id, &svc.name, &svc.image, cx));
            if selected == Some(svc.id.as_str()) {
                service = service.child(p.service_containers(&svc.id, c, session.as_ref(), cx));
            }
            if let Some(error) = error {
                service = service.child(history_error(error));
            }
            if let Some((_, tasks)) = tasks {
                service = service.child(p.history.view(tasks, &p.scroll, &controls));
            }
            area = area.child(service);
        }
        if !results.local.is_empty() {
            area = area.child(
                card()
                    .p(px(15.))
                    .gap(px(10.))
                    .child(bold("기타 컨테이너", 15.))
                    .children(
                        results
                            .local
                            .into_iter()
                            .map(|i| container_line(p, i, None, session.as_ref(), cx)),
                    ),
            );
        }
        if results.count == 0 {
            area = area.child(card().p(px(18.)).child(label(
                if p.filter.group.as_ref().is_some_and(|name| !c.compose.contains_key(name)) {
                    "이름이 일치하는 Compose 컨테이너가 없습니다. 전체 현황에서 다른 서비스를 확인하세요."
                } else if c.partial {
                    "확인된 컨테이너 중 현재 조건에 맞는 항목이 없습니다."
                } else if c.compose.is_empty() && c.services.is_empty() && c.local.is_empty() {
                    "등록된 Docker 서비스가 없습니다."
                } else {
                    "현재 조건에 맞는 항목이 없습니다."
                },
                13.,
                MUTED,
            )));
        }
        area.when(results.count > PAGE, |v| {
            v.child(
                row()
                    .id("runtime-footer")
                    .justify_end()
                    .gap(px(12.))
                    .child(self.runtime_pages(results.count, cx))
                    .child(
                        button("runtime-top", "처음으로", false)
                            .on_click(cx.listener(|this, _, _, cx| this.delivery.go_to(0, cx))),
                    ),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::inventory::Service;

    #[test]
    fn local_tasks_do_not_change_service_totals_filters_or_keyboard_history_targets() {
        let rows = format!(
            "[\"{}\",\"web.1\",\"demo\",\"running\",\"now\",\"\",\"aaaaaaaaaaaa\",\"web\",\"Up 1 hour (unhealthy)\"]\n\
             [\"{}\",\"web.2\",\"demo\",\"exited\",\"now\",\"\",\"aaaaaaaaaaaa\",\"web\"]\n\
             [\"{}\",\"worker\",\"demo\",\"running\",\"now\",\"site\",\"\",\"\"]\n\
             [\"{}\",\"cache\",\"demo\",\"running\",\"now\",\"\",\"\",\"\"]\n\
             \x1emanager\n[\"aaaaaaaaaaaa\",\"web\",\"demo\",\"4/4\"]\n[\"bbbbbbbbbbbb\",\"db\",\"demo\",\"1/2\"]",
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64),
            "d".repeat(64)
        );
        let catalog = Catalog::from_test_snapshot(rows.as_bytes());
        let mut filter = Filter::default();
        let results = filter.select(&catalog, "");
        assert_eq!((results.count, results.attention), (4, 1));
        assert_eq!(results.compose["site"].len(), 1);
        assert_eq!(results.local.len(), 1);
        assert_eq!(filter.select(&catalog, "검사:실패").count, 0);
        assert_eq!(filter.select(&catalog, "web.1").count, 0);
        filter.scope = Scope::Swarm;
        let swarm = filter.select(&catalog, "");
        assert_eq!(swarm.count, 2);
        let mut selection = runtime_details::Selection::default();
        for (index, id, replicas, local) in
            [(0, "bbbbbbbbbbbb", "1/2", 0), (1, "aaaaaaaaaaaa", "4/4", 2)]
        {
            selection.step(&mut filter, &catalog, "", false);
            assert_eq!(selected_service(&swarm, &selection), Some(id));
            assert_eq!(catalog.service_containers(id).len(), local);
            assert_eq!(swarm.services[index].1.replicas, replicas);
        }
    }

    #[test]
    fn history_requires_the_selected_service_id_on_the_visible_page() {
        let mut catalog = Catalog::default();
        for i in 0..=PAGE {
            catalog.services.push(Service {
                id: format!("{i:012x}"),
                name: format!("worker-{i}"),
                image: "worker".into(),
                replicas: "1/1".into(),
            });
        }
        catalog.local.push(Container {
            id: "a".repeat(64),
            name: "worker-0".into(),
            image: "worker".into(),
            state: "running".into(),
            created: String::new(),
        });
        let mut filter = Filter::default();
        let mut selection = runtime_details::Selection::default();
        let rows = filter.select(&catalog, "worker-0");
        assert!(selected_service(&rows, &selection).is_none());
        selection.step(&mut filter, &catalog, "worker-0", true);
        assert!(selection.opened(&catalog.local[0].id));
        assert!(selected_service(&rows, &selection).is_none());
        selection.step(&mut filter, &catalog, "worker-0", true);
        assert_eq!(
            selected_service(&rows, &selection),
            Some(catalog.services[0].id.as_str())
        );
        assert!(selected_service(&filter.select(&catalog, "worker-1"), &selection).is_none());
        filter.page = 1;
        assert!(selected_service(&filter.select(&catalog, ""), &selection).is_none());
        filter.page = 0;
        catalog.services[0].id = "b".repeat(12);
        assert!(selected_service(&filter.select(&catalog, "worker-0"), &selection).is_none());
    }
}
