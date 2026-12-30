use crate::chart::{CPU, Chart, MEMORY};
use crate::monitor::{Monitor, Sample, Status, Timeline};
use crate::{
    input::Input,
    lab::{Host, Operation, PVE},
    shell::Shell,
};
#[path = "actions.rs"]
mod actions;
#[path = "chat.rs"]
mod chat;
#[path = "codex_panel.rs"]
mod codex_panel;
#[path = "connection_status.rs"]
mod connection_status;
#[path = "console.rs"]
mod console;
#[path = "deployment_page.rs"]
mod deployment_page;
#[path = "dns_page.rs"]
mod dns_page;
#[path = "dokploy_page.rs"]
mod dokploy_page;
#[path = "guest_deployments.rs"]
mod guest_deployments;
#[path = "guest_tools.rs"]
mod guest_tools;
#[path = "live_docker.rs"]
mod live_docker;
#[path = "live_projects.rs"]
mod live_projects;
#[path = "node_page.rs"]
mod node_page;
#[path = "pages.rs"]
mod pages;
#[path = "proxmox_page.rs"]
mod proxmox_page;
#[path = "ssh_pane.rs"]
mod ssh_pane;
#[path = "ssh_workspace.rs"]
mod ssh_workspace;
#[path = "storage_files.rs"]
mod storage_files;
#[path = "terminal_guide.rs"]
mod terminal_guide;
#[path = "tunnel_page.rs"]
mod tunnel_page;
#[path = "ubuntu_page.rs"]
mod ubuntu_page;
use crate::terminal_theme::{self, Palette};
use crate::{Command, run_command};
use actions::{Action, Dialog};
use gpui::{
    ClickEvent, Div, Entity, FocusHandle, FontWeight, Image, ImageFormat, KeyDownEvent,
    MouseMoveEvent, SharedString, Stateful, Svg, Window, div, img, prelude::*, px, relative, rgb,
    svg,
};
use std::sync::Arc;

const INK: u32 = 0x192338;
const MUTED: u32 = 0x66748b;
const LINE: u32 = 0xe2e7ef;
const GREEN: u32 = 0x10845c;
const ORANGE: u32 = 0xc16a14;
const BLUE_BG: u32 = 0xe9f0ff;

const AI_ICON: &str = concat!(
    "M10 4q1.2 7.8 8 9-6.8 1.2-8 9-1.2-7.8-8-9 6.8-1.2 8-9z ",
    "M19 2v6 M16 5h6 M20 16v4 M18 18h4"
);
const PULSE: &str = "M2 12h5l3-9 4 18 3-9h5";
const BOX: &str = "m12 2 9 5v10l-9 5-9-5V7z M3 7l9 5 9-5 M12 12v10 M7.5 4.5l9 5";
const DRIVE: &str = "M2 14l3-10h14l3 10v6H2z M2 14h20 M6 17h1 M10 17h1";
const TIMER: &str = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 7v5l3 2";
const CHIP: &str = "M5 5h14v14H5z M9 9h6v6H9z M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3";
const TEMP: &str = "M9 14V5a3 3 0 0 1 6 0v9a5 5 0 1 1-6 0 M12 8v10 M18 5h3 M18 9h2";
const MEMORY_ICON: &str = "M2 5h20v12H2z M6 9v4m4-4v4m4-4v4m4-4v4 M5 17v3m5-3v3m5-3v3m4-3v3";
const TRAFFIC: &str = "M7 3v18m-5-5 5 5 5-5M17 21V3m-5 5 5-5 5 5";

fn icon(path: &str, color: u32, width: f32) -> Svg {
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
    );
    svg()
        .data(data.as_bytes())
        .size(px(width))
        .text_color(rgb(color))
}

fn row() -> Div {
    div().flex().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn label(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.into())
}
fn bold(text: impl Into<SharedString>, size: f32) -> Div {
    label(text, size, INK).font_weight(FontWeight::SEMIBOLD)
}
fn dot(color: u32) -> Div {
    div().size(px(7.)).rounded_full().bg(rgb(color))
}
fn card() -> Div {
    col()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(LINE))
        .rounded(px(13.))
        .flex_shrink_0()
}
fn button(id: impl Into<gpui::ElementId>, text: &'static str, active: bool) -> Stateful<Div> {
    let base = if active { BLUE_BG } else { 0xffffff };
    row()
        .id(id)
        .h(px(30.))
        .px(px(11.))
        .rounded(px(7.))
        .gap(px(5.))
        .cursor_pointer()
        .bg(rgb(base))
        .hover(|s| s.bg(rgb(0xe2ebff)))
        .child(label(text, 12., if active { CPU } else { MUTED }).font_weight(FontWeight::MEDIUM))
}

// 검토를 연 버튼과 같은 자리에 실행 버튼이 나타나도 연속 클릭은 검토를 유지한다.
fn take_confirmed<T>(pending: &mut Option<T>, event: &ClickEvent) -> Option<T> {
    pending.take_if(|_| event.click_count() == 1)
}

const DOCKER_OVERVIEW_LIMIT: usize = 3;

#[derive(Clone, Copy, PartialEq)]
enum DockerMetric {
    Cpu,
    Memory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkStatus {
    Draft,
    Queued,
    Running,
    Check,
}

impl WorkStatus {
    // 요청 중에도 편집 양식과 업로드 대기열은 유지된다. 현재 조치가 가능한 상태를 먼저 보여준다.
    fn current(running: bool, check: bool, idle: Option<Self>) -> Option<Self> {
        if running {
            Some(Self::Running)
        } else if check {
            Some(Self::Check)
        } else {
            idle
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Draft => "작성 중",
            Self::Queued => "대기 중",
            Self::Running => "처리 중",
            Self::Check => "확인 필요",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Draft => "M4 17 16 5l3 3L7 20H4z M14 7l3 3 M11 20h9",
            Self::Queued => "M12 3v11m-5-5 5 5 5-5 M4 15v5h16v-5",
            Self::Running => TIMER,
            Self::Check => "M12 3 2 20h20z M12 9v4 M12 16v.2",
        }
    }

    fn color(self, palette: &Palette) -> u32 {
        if self == Self::Check {
            palette.warning
        } else {
            palette.accent
        }
    }

    fn background(self, palette: &Palette) -> u32 {
        if self == Self::Check && !palette.dark {
            0xfff3e6
        } else {
            palette.tint
        }
    }

    fn badge(self, palette: &Palette) -> Div {
        label(self.label(), 11., self.color(palette))
            .font_weight(FontWeight::MEDIUM)
            .bg(rgb(self.background(palette)))
            .rounded(px(5.))
            .px(px(5.))
            .py(px(2.))
            .flex_shrink_0()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Overview,
    Docker,
    Storage,
    Hosts,
    Proxmox,
    Deployments,
    Terminal,
    Dns,
    Activity,
    Settings,
    Chat,
}

impl Page {
    fn available_for(self, host: &Host) -> bool {
        // VM과 LXC에서는 상위 Proxmox 노드로 돌아갈 수 있어야 한다.
        self != Self::Proxmox || host.kind == PVE || host.parent.is_some()
    }
}

pub struct Dashboard {
    monitor: Entity<Monitor>,
    app_icon: Arc<Image>,
    focus: FocusHandle,
    page: Page,
    range: usize,
    chart: Chart,
    selected: Option<usize>,
    live_selected: Option<String>,
    pending_action: Option<crate::ubuntu::ControlRequest>,
    overview_metric: DockerMetric,
    filter: usize,
    sort: usize,
    search: Entity<Input>,
    form: Option<Dialog>,
    node: u32,
    guest: Option<u32>,
    clean_selection: Vec<&'static str>,
    shells: Vec<Shell>,
    tabs_scroll: gpui::ScrollHandle,
    command: Entity<Input>,
    quick_menu: Option<usize>,
    settings_scroll: gpui::ScrollHandle,
    status_copied_at: Option<String>,
    shortcuts: Option<terminal_guide::Guide>,
    terminal_logs: console::LogPanels,
    ssh: Option<Entity<ssh_workspace::Workspace>>,
    tab: usize,
    fullscreen: bool,
    notice: String,
    chat: chat::Chat,
    codex: Entity<codex_panel::Panel>,
    codex_open: bool,
    codex_return: Option<FocusHandle>,
    pve: proxmox_page::Panel,
    node_guests: node_page::Ranking,
    node_trend: node_page::Trend,
    node_scroll: gpui::ScrollHandle,
    node_capacity: Option<Entity<Input>>,
    node_usage_goal: u8,
    node_goal_only: bool,
    guest_tools: guest_tools::Tools,
    delivery: guest_deployments::Panel,
    dokploy: dokploy_page::Panel,
    cloud: dns_page::State,
    deployment: deployment_page::Selection,
    projects: live_projects::State,
    files: storage_files::State,
}

impl Dashboard {
    pub fn new(monitor: Entity<Monitor>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_appearance(window, |_, _, cx| {
            if cx.global::<crate::Session>().terminal_theme == terminal_theme::Theme::System {
                cx.notify();
            }
        })
        .detach();
        // 같은 앱에서 대시보드를 다시 열어도 시작 보고를 반복하지 않는다.
        let mut report = std::mem::take(&mut cx.global_mut::<crate::Session>().connection_report)
            .then(connection_status::Startup::new);
        cx.observe(&monitor, move |this, model, cx| {
            this.clear_stale_vm_input(cx);
            let state = model.read(cx);
            if let Some(active) = report.as_mut()
                && active.finished_after_update(state, &this.cloud, std::io::stdout())
            {
                report = None;
            }
            this.pve.check_pending(state);
            this.pve.sync_list_pages(state, cx);
            this.node_guests.sync_allocation(state);
            if this.pve.sync_guest(state) {
                this.reset_inside(cx);
                if matches!(
                    this.page,
                    Page::Terminal
                        | Page::Docker
                        | Page::Storage
                        | Page::Overview
                        | Page::Deployments
                ) {
                    this.navigate(
                        if this.pve.current(model.read(cx)).is_some() {
                            Page::Overview
                        } else {
                            Page::Hosts
                        },
                        cx,
                    );
                }
                cx.notify();
                return;
            }
            if state.pve.active {
                this.refresh_finished_snapshot(cx);
                this.follow_dokploy(cx);
                this.refresh_guest_tools(false, cx);
                cx.notify();
                return;
            }
            if let Some(live) = &state.live {
                if state.paused
                    || this.pending_action.as_ref().is_some_and(|request| {
                        !live
                            .latest
                            .as_ref()
                            .is_some_and(|snapshot| request.matches(snapshot))
                    })
                {
                    this.pending_action = None;
                }
                let session = Arc::downgrade(&live.session);
                this.files.check_session(&session, cx);
                cx.notify();
                return;
            }
            let timeline = Timeline::new(this.range, model.read(cx).current().second);
            if this
                .chart
                .pinned
                .is_some_and(|slot| timeline.last.saturating_sub(slot) >= timeline.count as u64)
            {
                this.chart.reset();
            }
            cx.notify();
        })
        .detach();
        let search = Input::new(cx, "이름 또는 이미지 검색", "", false);
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let active = monitor.read(cx).lab.current();
        let node = active
            .parent
            .unwrap_or(if active.kind == PVE { active.id } else { 3 });
        let guest = active.parent.map(|_| active.id);
        let mut dashboard = Self {
            monitor,
            app_icon: Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../icons/sidebar.svg").to_vec(),
            )),
            focus,
            page: Page::Hosts,
            status_copied_at: None,
            pve: proxmox_page::Panel::new(cx),
            node_guests: Default::default(),
            node_trend: Default::default(),
            node_scroll: gpui::ScrollHandle::new(),
            node_capacity: None,
            node_usage_goal: 85,
            node_goal_only: false,
            guest_tools: guest_tools::Tools::new(cx),
            delivery: guest_deployments::Panel::new(cx),
            dokploy: dokploy_page::Panel::new(cx),
            range: 60,
            chart: Chart::default(),
            selected: None,
            live_selected: None,
            pending_action: None,
            overview_metric: DockerMetric::Cpu,
            filter: 0,
            sort: 0,
            search,
            form: None,
            node,
            guest,
            clean_selection: vec![],
            shells: vec![],
            tabs_scroll: gpui::ScrollHandle::new(),
            command: Input::new(cx, "", "", true),
            quick_menu: None,
            settings_scroll: gpui::ScrollHandle::new(),
            shortcuts: None,
            terminal_logs: Default::default(),
            ssh: None,
            tab: 0,
            fullscreen: false,
            notice: String::new(),
            chat: chat::Chat::default(),
            codex: Self::codex_panel(window, cx),
            codex_open: false,
            codex_return: None,
            cloud: Default::default(),
            deployment: Default::default(),
            projects: live_projects::State::new(cx),
            files: storage_files::State::new(cx),
        };
        dashboard.cloud_restore(cx);
        dashboard
    }

    fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == Page::Terminal
            && let Some(ssh) = &self.ssh
        {
            ssh.update(cx, |space, _| space.dismiss_exit());
        }
        self.pve.dismiss(cx);
        self.dokploy.dismiss(cx);
        self.guest_tools.cancel();
        self.projects.cancel_confirmation();
        self.codex_open = false;
        self.codex_return = None;
        self.status_copied_at = None;
        self.page = page;
        self.shortcuts = None;
        self.settings_scroll.set_offset(Default::default());
        self.node_trend = Default::default();
        self.node_capacity = None;
        self.node_scroll.set_offset(Default::default());
        self.deployment.targets = false;
        self.form = None;
        self.fullscreen = false;
        self.quick_menu = None;
        self.terminal_logs.dismiss();
        self.notice.clear();
        self.selected = None;
        self.live_selected = None;
        self.pending_action = None;
        self.chart.reset();
        cx.notify();
    }

    pub fn settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(Page::Settings, cx);
    }
    fn switch_to(&mut self, id: u32, cx: &mut Context<Self>) {
        let result = self.monitor.update(cx, |m, c| {
            m.select(id)?;
            let h = m.lab.current();
            if h.kind == PVE {
                self.node = id;
                self.guest = None;
            }
            if let Some(node) = h.parent {
                self.node = node;
                self.guest = Some(id);
            }
            m.lab.log(h.name.clone(), "서버 전환", None);
            c.notify();
            Ok::<_, &'static str>(())
        });
        if let Err(msg) = result {
            self.notice = msg.into();
            cx.notify();
            return;
        }
        self.filter = 0;
        self.deployment = Default::default();
        self.clean_selection.clear();
        self.search.update(cx, |s, c| s.set(String::new(), c));
        self.command.update(cx, |s, c| s.set(String::new(), c));
        self.shells.clear();
        self.tab = 0;
        self.navigate(Page::Overview, cx);
    }

    // GPUI는 기본 접근성 클릭을 버튼 중앙의 마우스 클릭으로 변환한다.
    // 가려진 버튼의 요청이 위에 열린 창의 확인이나 취소로 이어지지 않게 한다.
    fn dashboard_covered(&self) -> bool {
        self.form.is_some()
            || self.selected.is_some()
            || self.live_selected.is_some()
            || self.pve.has_overlay()
    }

    fn hide_background(group: Stateful<Div>) -> Stateful<Div> {
        group
            .role(gpui::Role::Group)
            .a11y_synthetic_children(|tree| tree.parent_node().set_hidden())
    }

    fn open_menu(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard_covered() {
            return;
        }
        if self.monitor.read(cx).pve.active {
            self.guest_navigate(page, w, cx);
        } else if self.monitor.read(cx).live.is_some() {
            self.live_navigate(page, w, cx);
        } else if page == Page::Terminal && self.shells.is_empty() {
            self.prompt(Action::Console(None), w, cx);
        } else {
            self.navigate(page, cx);
            if page == Page::Chat {
                self.focus_chat(w, cx);
            } else if page == Page::Terminal {
                w.focus(&self.command.read(cx).focus.clone(), cx);
            } else {
                w.focus(&self.focus, cx);
            }
        }
    }

    fn project_status_button(
        &self,
        state: WorkStatus,
        narrow: bool,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let button = if narrow {
            row()
                .p(px(4.))
                .rounded(px(5.))
                .child(icon(state.symbol(), state.color(palette), 15.))
        } else {
            state.badge(palette).ml_auto()
        };
        let description = format!("프로젝트 탭 열기  ·  {}", state.label());
        button
            .id("guest-project-status")
            .when(!self.dashboard_covered(), |el| {
                el.role(gpui::Role::Button).aria_label(description.clone())
            })
            .tooltip(move |_, cx| {
                cx.new(|_| console::ToolLabel(description.clone().into()))
                    .into()
            })
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.hover)))
            .on_click(cx.listener(|this, _, w, cx| {
                cx.stop_propagation();
                this.open_guest_project_status(w, cx);
            }))
    }

    fn navigation(&self, narrow: bool, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let is_pve = self.monitor.read(cx).pve.active;
        let mut links = [
            (
                Page::Hosts,
                if is_pve { "서버" } else { "서버 관리" },
                "M12 3 2 8l10 5 10-5z M2 12l10 5 10-5 M2 16l10 5 10-5",
            ),
            (
                Page::Overview,
                if is_pve { "게스트 개요" } else { "개요" },
                PULSE,
            ),
            (
                Page::Proxmox,
                if is_pve { "전체 개요" } else { "서버" },
                "M3 4h18v6H3z M3 14h18v6H3z M6 7h1M6 17h1",
            ),
            (Page::Deployments, "배포 관리", deployment_page::CLOUD),
            (Page::Docker, "Docker", BOX),
            (Page::Terminal, "터미널", "M4 5l7 7-7 7 M13 18h7"),
            (Page::Storage, "저장 공간", DRIVE),
            (
                Page::Dns,
                "DNS",
                "M2 12h20 M12 2a10 10 0 1 1 0 20 10 10 0 0 1 0-20 M12 2c-6 5-6 15 0 20 6-5 6-15 0-20",
            ),
            (Page::Activity, "활동", TIMER),
            (Page::Chat, "AI", AI_ICON),
            (
                Page::Settings,
                "설정",
                "M3 7h6 M13 7h8 M3 17h10 M17 17h4 M9 5h4v4H9z M13 15h4v4h-4z",
            ),
        ];
        let model = self.monitor.read(cx);
        let host = model.lab.current();
        let live = model.live.as_ref();
        let count = if is_pve {
            self.guest_tools.count()
        } else {
            match live {
                Some(session) => session
                    .latest
                    .as_ref()
                    .and_then(|s| s.docker())
                    .map(|d| d.total_containers),
                None => host.docker.then_some(host.containers.len()),
            }
        };
        if is_pve {
            links[..3].rotate_right(1);
        }
        let links = links.into_iter().filter(|(page, _, _)| {
            // 사이드바가 숨겨진 창에서만 상단 서버 카드를 메뉴로 대체한다.
            if is_pve {
                return matches!(page, Page::Hosts | Page::Dns | Page::Settings)
                    || (*page == Page::Proxmox && model.pve.client.is_some())
                    || (self.pve.current(model).is_some()
                        && matches!(
                            page,
                            Page::Overview
                                | Page::Storage
                                | Page::Terminal
                                | Page::Docker
                                | Page::Deployments
                        ));
            }
            if *page == Page::Hosts {
                return narrow;
            }
            if live.is_some() {
                *page != Page::Proxmox
            } else {
                page.available_for(host)
            }
        });
        let group = if narrow { row() } else { col() };
        let dark = self.page == Page::Terminal && colors.dark;
        let highlight = if dark { colors.tint } else { 0xe2ebff };
        let hover = if dark { colors.hover } else { 0xeceff4 };
        group
            .flex_shrink_0()
            .when(narrow, |el| el.flex_wrap())
            .gap(px(3.))
            .children(links.map(|(page, title, path)| {
                let active = self.page == page;
                let status = match page {
                    _ if active || (!is_pve && live.is_none()) => None,
                    Page::Deployments => self.projects.work_status(),
                    Page::Storage => self.files.work_status(),
                    _ => None,
                };
                let project_shortcut = is_pve && page == Page::Deployments;
                let palette = if dark { colors } else { &terminal_theme::LIGHT };
                let color = match (dark, active) {
                    (true, true) => colors.accent,
                    (true, false) => colors.output,
                    (false, true) => CPU,
                    (false, false) => 0x4b586c,
                };
                let description = match status {
                    Some(_) if project_shortcut => "배포 관리 마지막 탭 열기".to_owned(),
                    Some(state) => format!("{title}  ·  {}", state.label()),
                    // macOS는 일반 버튼의 선택 상태를 AXSelected로 전달하지 않는다.
                    None if active => format!("{title}  ·  선택됨"),
                    None => title.to_owned(),
                };
                // 행 전체는 마우스 입력을 받고, 이름과 보조 버튼은 접근성 트리에서 형제로 둔다.
                let target = label(title, if narrow { 12. } else { 13. }, color)
                    .font_weight(FontWeight::SEMIBOLD)
                    .id("menu-label")
                    .when(!self.dashboard_covered(), |el| {
                        let open =
                            cx.listener(move |this, _: &(), w, cx| this.open_menu(page, w, cx));
                        el.role(gpui::Role::Button)
                            .aria_label(description.clone())
                            .aria_selected(active)
                            .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                                open(&(), w, cx)
                            })
                    });
                row()
                    .id(title)
                    .gap(px(if narrow { 3. } else { 10. }))
                    .px(px(if narrow { 3. } else { 12. }))
                    .h(px(34.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(active, |el| el.bg(rgb(highlight)))
                    .when(!active, |el| el.hover(|s| s.bg(rgb(hover))))
                    .on_click(cx.listener(move |this, _, w, cx| this.open_menu(page, w, cx)))
                    .child(match status.filter(|_| narrow) {
                        Some(state) if project_shortcut => self
                            .project_status_button(state, true, palette, cx)
                            .into_any_element(),
                        Some(state) => {
                            icon(state.symbol(), state.color(palette), 15.).into_any_element()
                        }
                        None => {
                            icon(path, color, if narrow { 15. } else { 17. }).into_any_element()
                        }
                    })
                    .child(target)
                    .when(
                        page == Page::Hosts && !narrow && is_pve && self.can_find_guest(model),
                        |el| el.child(self.guest_jump_button(cx).ml_auto()),
                    )
                    .when_some(status, |el, state| {
                        if project_shortcut {
                            return el.when(!narrow, |el| {
                                el.child(self.project_status_button(state, false, palette, cx))
                            });
                        }
                        el.tooltip(move |_, cx| {
                            cx.new(|_| console::ToolLabel(description.clone().into()))
                                .into()
                        })
                        .when(!narrow, |el| el.child(state.badge(palette).ml_auto()))
                    })
                    .when_some(
                        count.filter(|_| !narrow && page == Page::Docker),
                        |el, count| {
                            el.child(
                                label(
                                    count.to_string(),
                                    12.,
                                    if dark { colors.muted } else { MUTED },
                                )
                                .ml_auto(),
                            )
                        },
                    )
            }))
    }

    fn sidebar(&self, colors: &'static Palette, cx: &Context<Self>) -> Stateful<Div> {
        let model = self.monitor.read(cx);
        let h = model.lab.current();
        let live = model.live.as_ref();
        let (name, kind, status, footer, detail) = if model.pve.active {
            (
                model.pve.name(),
                PVE,
                model.pve.status(model.paused),
                "Proxmox VE",
                if model.paused {
                    "갱신 일시 정지"
                } else if model.pve.updated.is_some() && model.pve.error.is_none() {
                    "5초마다 실시간 갱신"
                } else {
                    model.pve.status(false)
                },
            )
        } else {
            match live {
                Some(l) => (
                    "G10",
                    "Ubuntu Server",
                    l.status(model.paused),
                    "G10 · Ubuntu",
                    if model.paused {
                        "갱신 일시 정지"
                    } else if l.latest.is_some() {
                        "5초마다 실시간 갱신"
                    } else {
                        l.status(false)
                    },
                ),
                None => (
                    h.name.as_str(),
                    h.kind,
                    "데모",
                    "로컬 미리보기",
                    "모의 데이터 사용 중",
                ),
            }
        };
        let display_name = if model.pve.active {
            crate::tray::short_node_name(name)
        } else {
            name
        };
        let dark = self.page == Page::Terminal && colors.dark;
        let muted = if dark { colors.muted } else { MUTED };
        let accent = if dark { colors.accent } else { CPU };
        let title = |text: SharedString, size| {
            label(text, size, if dark { colors.text } else { INK })
                .font_weight(FontWeight::SEMIBOLD)
        };
        col()
            .id("sidebar")
            .when(self.dashboard_covered(), Self::hide_background)
            .overflow_y_scroll()
            .w(px(197.))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(if dark { colors.bar } else { 0xf4f6fa }))
            .border_r_1()
            .border_color(rgb(if dark { colors.rule } else { LINE }))
            .p(px(15.))
            .gap(px(16.))
            .child(
                row()
                    .gap(px(9.))
                    .mt(px(6.))
                    .ml(px(4.))
                    .child(img(self.app_icon.clone()).size(px(28.)).flex_shrink_0())
                    .child(title("Home Server".into(), 17.)),
            )
            .child(
                col()
                    .gap(px(8.))
                    .child(label("서버", 11., muted).ml(px(9.)))
                    .child(
                        card()
                            .id((gpui::ElementId::from("server-picker"), name.to_owned()))
                            .when(!self.dashboard_covered(), |r| {
                                let selected = !model.pve.active && self.page == Page::Hosts;
                                let action = if model.pve.active {
                                    "Proxmox 연결 설정"
                                } else if selected {
                                    "서버 관리  ·  선택됨"
                                } else {
                                    "서버 관리"
                                };
                                r.role(gpui::Role::Button)
                                    .aria_label(format!("{display_name}  ·  {status}  ·  {action}"))
                                    .when(!model.pve.active, |r| r.aria_selected(selected))
                            })
                            .when(model.pve.active, |r| {
                                let tip = proxmox_page::target_hint(name, None);
                                r.tooltip(move |_, cx| {
                                    cx.new(|_| console::ToolLabel(tip.clone().into())).into()
                                })
                            })
                            .when(dark, |r| {
                                r.bg(rgb(colors.button)).border_color(rgb(colors.rule))
                            })
                            .when(self.page == Page::Hosts, |r| r.border_color(rgb(accent)))
                            .cursor_pointer()
                            .hover(|s| s.border_color(rgb(accent)))
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.navigate(
                                    if this.monitor.read(cx).pve.active {
                                        Page::Settings
                                    } else {
                                        Page::Hosts
                                    },
                                    cx,
                                );
                                w.focus(&this.focus, cx);
                            }))
                            .p(px(12.))
                            .gap(px(4.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(dot(if model.pve.active {
                                        match status {
                                            "연결됨" => GREEN,
                                            "연결 중" => CPU,
                                            _ => ORANGE,
                                        }
                                    } else if live
                                        .is_some_and(|l| model.paused || l.error.is_some())
                                    {
                                        ORANGE
                                    } else if live.is_some_and(|l| l.latest.is_none()) {
                                        CPU
                                    } else if dark {
                                        colors.success
                                    } else {
                                        GREEN
                                    }))
                                    .child(
                                        title(display_name.to_owned().into(), 15.)
                                            .truncate()
                                            .min_w_0()
                                            .flex_1(),
                                    )
                                    .child(
                                        label(status, 11., accent)
                                            .ml_auto()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .bg(rgb(if dark { colors.tint } else { BLUE_BG }))
                                            .rounded(px(4.)),
                                    ),
                            )
                            .child(label(format!("{}  ›", kind), 12., muted)),
                    ),
            )
            .when_some(self.pve.current(model), |bar, item| {
                let g = &item.guest;
                let tip = proxmox_page::target_hint(name, Some(g));
                bar.child(
                    col()
                        .id((gpui::ElementId::from("sidebar-guest"), tip.clone()))
                        .tooltip(move |_, cx| {
                            cx.new(|_| console::ToolLabel(tip.clone().into())).into()
                        })
                        .px(px(10.))
                        .gap(px(4.))
                        .child(label(
                            format!(
                                "선택한 {}  {}",
                                if g.kind == "qemu" { "VM" } else { "LXC" },
                                g.vmid
                            ),
                            11.,
                            muted,
                        ))
                        .child(
                            title(proxmox_page::guest_name(g).to_owned().into(), 13.).truncate(),
                        ),
                )
            })
            .child(self.navigation(false, colors, cx))
            .child(
                col()
                    .mt_auto()
                    .p(px(7.))
                    .gap(px(5.))
                    .child(title(footer.into(), 12.))
                    .child(label(detail, 12., muted)),
            )
    }

    fn metrics(&self, s: Sample, h: &Host) -> Div {
        let cards = [
            (
                "CPU",
                CHIP,
                CPU,
                format!("{:.1}%", s.cpu),
                format!("{}코어", h.cores),
            ),
            (
                "CPU 온도",
                TEMP,
                ORANGE,
                format!("{:.0}°C", s.temperature),
                "패키지 센서".into(),
            ),
            (
                "메모리",
                MEMORY_ICON,
                MEMORY,
                format!("{:.0}%", s.ram_percent()),
                format!(
                    "{:.1} / {} GiB",
                    s.ram_percent() * h.ram as f32 / 100.,
                    h.ram
                ),
            ),
            (
                "네트워크",
                TRAFFIC,
                GREEN,
                format!("↓ {:.1}", s.rx),
                format!("↑ {:.1}   MB/s", s.tx),
            ),
        ];
        row().gap(px(12.)).w_full().children(cards.into_iter().map(
            |(name, path, color, value, caption)| {
                card()
                    .flex_1()
                    .px(px(16.))
                    .py(px(13.))
                    .gap(px(4.))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(path, color, 16.))
                            .child(label(name, 13., MUTED)),
                    )
                    .child(bold(value, 25.))
                    .child(label(caption, 12., MUTED))
            },
        ))
    }

    fn graph(&self, model: &Monitor, cx: &Context<Self>) -> Div {
        let ranges = [
            (60, "1분"),
            (300, "5분"),
            (3600, "1시간"),
            (21600, "6시간"),
            (86400, "24시간"),
        ];
        let timeline = Timeline::new(self.range, model.current().second);
        let pinned = self.chart.pinned.is_some();
        card()
            .p(px(17.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(bold("리소스 사용 추이", 15.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(dot(CPU))
                            .child(label("CPU", 12., MUTED)),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .child(dot(MEMORY))
                            .child(label("메모리", 12., MUTED)),
                    )
                    .child(
                        row()
                            .ml_auto()
                            .gap(px(3.))
                            .when(pinned, |el| {
                                el.child(button("unpin", "고정 해제", false).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.chart.reset();
                                        cx.notify();
                                    },
                                )))
                            })
                            .children(ranges.into_iter().map(|(len, text)| {
                                button(text, text, self.range == len).px(px(8.)).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.range = len;
                                        this.chart.reset();
                                        cx.notify();
                                    }),
                                )
                            })),
                    ),
            )
            .child(
                row()
                    .gap(px(10.))
                    .h(px(128.))
                    .child(
                        col()
                            .h_full()
                            .justify_between()
                            .w(px(36.))
                            .text_right()
                            .children(
                                ["100%", "75%", "50%", "25%", "0%"].map(|v| label(v, 11., MUTED)),
                            ),
                    )
                    .child(
                        div()
                            .id("plot")
                            .flex_1()
                            .h_full()
                            .cursor(gpui::CursorStyle::Crosshair)
                            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                                if this.chart.move_to(e.position.x, timeline.count) {
                                    cx.notify();
                                }
                            }))
                            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                                if !over {
                                    this.chart.leave();
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                this.chart.toggle_pin(
                                    e.position().x,
                                    timeline.count,
                                    timeline.last,
                                );
                                cx.notify();
                            }))
                            .child(self.chart.draw(model, timeline)),
                    ),
            )
            .child(
                row()
                    .ml(px(46.))
                    .justify_between()
                    .child(label(
                        if self.range >= 3600 {
                            format!("{}시간 전", self.range / 3600)
                        } else {
                            format!("{}분 전", self.range / 60)
                        },
                        11.,
                        MUTED,
                    ))
                    .child(label(
                        if pinned {
                            "클릭하여 고정 해제"
                        } else {
                            "그래프를 클릭해 시점 고정"
                        },
                        11.,
                        MUTED,
                    ))
                    .child(label(
                        if timeline.step == 1 {
                            "현재".into()
                        } else {
                            format!("{}초 간격 · 모의 표본", timeline.step)
                        },
                        11.,
                        MUTED,
                    )),
            )
    }

    fn storage(&self, m: &Monitor) -> Div {
        card()
            .p(px(17.))
            .gap(px(13.))
            .child(bold("저장 공간", 15.))
            .child(row().gap(px(28.)).children(m.disks().iter().map(|disk| {
                let percent = disk.used as f32 / disk.total as f32;
                let color = if percent >= m.disk_alert as f32 / 100. {
                    ORANGE
                } else {
                    CPU
                };
                col()
                    .flex_1()
                    .gap(px(7.))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(bold(disk.name, 13.))
                            .child(label(disk.mount, 12., MUTED))
                            .child(label(format!("{:.0}%", percent * 100.), 13., color).ml_auto()),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(0xedf0f5))
                            .child(
                                div()
                                    .rounded_full()
                                    .h_full()
                                    .w(relative(percent))
                                    .bg(rgb(color)),
                            ),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(label(
                                format!("{} / {} GB", disk.used, disk.total),
                                12.,
                                MUTED,
                            ))
                            .child(label(
                                format!("{} GB 남음", disk.total - disk.used),
                                12.,
                                MUTED,
                            )),
                    )
            })))
    }

    fn docker_ranking(&self, cx: &Context<Self>) -> Div {
        let choices = [(DockerMetric::Cpu, "CPU"), (DockerMetric::Memory, "메모리")];
        row()
            .ml_auto()
            .gap(px(8.))
            .child(label(format!("상위 {DOCKER_OVERVIEW_LIMIT}개"), 12., MUTED))
            .child(
                row()
                    .p(px(2.))
                    .rounded(px(8.))
                    .bg(rgb(0xf1f4f9))
                    .children(choices.map(|(metric, title)| {
                        let selected = self.overview_metric == metric;
                        row()
                            .id(title)
                            .role(gpui::Role::Button)
                            .aria_label(format!("{title} 사용량 순으로 보기"))
                            .cursor_pointer()
                            .h(px(26.))
                            .px(px(11.))
                            .rounded(px(6.))
                            .when(selected, |r| r.bg(rgb(0xffffff)).shadow_sm())
                            .when(!selected, |r| r.hover(|s| s.bg(rgb(BLUE_BG))))
                            .child(
                                label(title, 12., if selected { CPU } else { MUTED })
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.overview_metric = metric;
                                cx.notify();
                            }))
                    })),
            )
    }

    fn docker_value(&self, text: String, metric: DockerMetric) -> Div {
        label(text, 13., INK).text_right().when(
            self.page == Page::Overview && self.overview_metric == metric,
            |v| v.text_color(rgb(CPU)).font_weight(FontWeight::SEMIBOLD),
        )
    }

    fn docker(&self, sample: Sample, cx: &Context<Self>) -> Div {
        let host = self.monitor.read(cx).lab.current();
        let overview = self.page == Page::Overview;
        if !host.docker {
            return card().p(px(18.)).child(label("이 대상에는 Docker가 설치되어 있지 않습니다. 서버 또는 게스트 편집에서 변경하세요.",13.,MUTED));
        }
        let count = host.containers.len();
        let query = self.search.read(cx).text.to_lowercase();
        let mut rows: Vec<_> = host
            .containers
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                if overview {
                    return c.status == Status::Running;
                }
                (match self.filter {
                    1 => c.status == Status::Running,
                    2 => c.status == Status::Stopped,
                    3 => c.status == Status::Restarting,
                    _ => true,
                }) && (query.is_empty()
                    || c.name.contains(&query)
                    || c.image.to_lowercase().contains(&query))
            })
            .collect();
        if overview {
            rows.sort_by(|(_, a), (_, b)| {
                let cpu = b.cpu(sample).total_cmp(&a.cpu(sample));
                let memory = b.memory_mib.cmp(&a.memory_mib);
                match self.overview_metric {
                    DockerMetric::Cpu => cpu.then(memory),
                    DockerMetric::Memory => memory.then(cpu),
                }
                .then_with(|| a.name.cmp(&b.name))
            });
            rows.truncate(DOCKER_OVERVIEW_LIMIT);
        } else {
            match self.sort {
                1 => rows.sort_by(|a, b| b.1.cpu(sample).total_cmp(&a.1.cpu(sample))),
                2 => rows.sort_by_key(|(_, c)| {
                    std::cmp::Reverse(if c.status == Status::Running {
                        c.memory_mib
                    } else {
                        0
                    })
                }),
                3 => rows.sort_by(|a, b| a.1.name.cmp(&b.1.name)),
                _ => {}
            }
        }
        let empty = rows.is_empty();
        card()
            .px(px(17.))
            .pt(px(11.))
            .pb(px(7.))
            .child(
                row()
                    .gap(px(10.))
                    .mb(px(10.))
                    .child(bold("Docker 컨테이너", 15.))
                    .child(label(
                        format!("{}개 중 {}개 실행 중", count, host.running_count()),
                        12.,
                        MUTED,
                    ))
                    .when(overview, |el| {
                        el.child(self.docker_ranking(cx)).child(
                            button("docker-filter", "전체 보기", true).on_click(
                                cx.listener(|this, _, _, cx| this.navigate(Page::Docker, cx)),
                            ),
                        )
                    })
                    .when(!overview, |el| {
                        el.child(div().ml_auto().w(px(230.)).child(self.search.clone()))
                    }),
            )
            .when(!overview, |el| {
                el.child(
                    row()
                        .mb(px(9.))
                        .gap(px(3.))
                        .flex_wrap()
                        .children(
                            ["전체", "실행 중", "정지", "재시작 중"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, t)| {
                                    button(("filter", i), t, self.filter == i).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.filter = i;
                                            cx.notify();
                                        }),
                                    )
                                }),
                        )
                        .child(label("정렬", 12., MUTED).ml_auto())
                        .children(
                            ["기본", "CPU", "메모리", "이름"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, t)| {
                                    button(("sort", i), t, self.sort == i).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.sort = i;
                                            cx.notify();
                                        },
                                    ))
                                }),
                        ),
                )
            })
            .child(
                row()
                    .h(px(30.))
                    .px(px(10.))
                    .bg(rgb(0xf6f8fb))
                    .rounded(px(5.))
                    .child(label("이름", 12., MUTED).flex_1())
                    .child(label("상태", 12., MUTED).w(px(114.)))
                    .child(label("포트", 12., MUTED).w(px(85.)))
                    .child(label("CPU", 12., MUTED).text_right().w(px(80.)))
                    .child(
                        label("메모리", 12., MUTED)
                            .text_right()
                            .w(px(110.))
                            .mr(px(26.)),
                    ),
            )
            .when(empty, |el| {
                el.child(label("표시할 컨테이너가 없습니다.", 13., MUTED).my(px(18.)))
            })
            .children(rows.into_iter().map(|(i, c)| {
                let color = match c.status {
                    Status::Restarting => ORANGE,
                    Status::Running => GREEN,
                    Status::Stopped => MUTED,
                };
                let (cpu, ram) = usage(c, sample);
                row()
                    .id(("container", i))
                    .h(px(46.))
                    .gap(px(0.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xf4f7fd)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        w.focus(&this.focus, cx);
                        this.selected = Some(i);
                        cx.notify();
                    }))
                    .child(
                        row()
                            .flex_1()
                            .gap(px(9.))
                            .child(icon(BOX, MUTED, 16.))
                            .child(bold(c.name.to_string(), 13.).truncate()),
                    )
                    .child(row().w(px(114.)).gap(px(6.)).child(dot(color)).child(label(
                        c.status.label(),
                        12.,
                        color,
                    )))
                    .child(label(c.port.to_string(), 12., MUTED).w(px(85.)).truncate())
                    .child(self.docker_value(cpu, DockerMetric::Cpu).w(px(80.)))
                    .child(self.docker_value(ram, DockerMetric::Memory).w(px(110.)))
                    .child(icon("m9 5 7 7-7 7", MUTED, 14.).ml(px(12.)))
            }))
    }

    fn drawer(&self, index: usize, sample: Sample, cx: &Context<Self>) -> Div {
        let h = self.monitor.read(cx).lab.current();
        let Some(c) = h.containers.get(index) else {
            return div();
        };
        let (cpu, ram) = usage(c, sample);
        let fields = [
            ("상태", c.status.label().to_string()),
            ("이미지", c.image.to_string()),
            ("게시 포트", c.port.to_string()),
            ("CPU", cpu),
            ("메모리", ram),
        ];
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x182642).alpha(0.30))
            .child(div().id("backdrop").h_full().flex_1().on_click(cx.listener(
                |this, _, _, cx| {
                    this.selected = None;
                    cx.notify();
                },
            )))
            .child(
                col()
                    .id("details")
                    .overflow_y_scroll()
                    .w(px(390.))
                    .h_full()
                    .bg(rgb(0xffffff))
                    .p(px(22.))
                    .gap(px(14.))
                    .child(
                        row().child(bold("Docker 컨테이너", 15.)).child(
                            row()
                                .id("close")
                                .ml_auto()
                                .size(px(30.))
                                .justify_center()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(0xecf0f6)))
                                .child(icon("M5 5l14 14M5 19 19 5", MUTED, 18.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected = None;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        row()
                            .gap(px(10.))
                            .mt(px(15.))
                            .child(icon(BOX, CPU, 22.))
                            .child(bold(c.name.to_string(), 21.).truncate()),
                    )
                    .child(label(format!("{} · {}", h.name, h.address), 12., MUTED).truncate())
                    .children(fields.into_iter().map(|(name, value)| {
                        row()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .h(px(39.))
                            .justify_between()
                            .child(label(name, 13., MUTED))
                            .child(label(value, 13., INK).max_w(px(250.)).truncate())
                    }))
                    .child(
                        row()
                            .gap(px(6.))
                            .flex_wrap()
                            .children(
                                [
                                    Operation::Start,
                                    Operation::Stop,
                                    Operation::Restart,
                                    Operation::Delete,
                                ]
                                .into_iter()
                                .filter(|op| {
                                    op.available(c.status)
                                        && (*op != Operation::Delete || h.cleanup)
                                })
                                .map(|op| {
                                    self.act(
                                        op.title(),
                                        op.title(),
                                        Action::Container(c.name.to_string(), op),
                                        cx,
                                    )
                                }),
                            )
                            .when(c.status == Status::Running, |r| {
                                r.child(self.act(
                                    "open-shell",
                                    "터미널",
                                    Action::Console(Some(c.name.to_string())),
                                    cx,
                                ))
                            }),
                    )
                    .child(label(
                        if h.cleanup {
                            "정지된 컨테이너만 삭제할 수 있습니다."
                        } else {
                            "삭제하려면 설정에서 이 대상의 Docker 정리를 허용하세요."
                        },
                        12.,
                        MUTED,
                    ))
                    .when_some(
                        c.deployment
                            .as_ref()
                            .filter(|_| self.page != Page::Deployments && h.can_deploy()),
                        |r, d| {
                            let project = d.project.clone();
                            let name = c.name.to_string();
                            r.child(button("manage-service", "배포 관리", true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.deployment.select_project(&project);
                                    this.deployment.service = Some(name.clone());
                                    this.navigate(Page::Deployments, cx);
                                }),
                            ))
                        },
                    )
                    .child(bold("최근 상태", 13.))
                    .child(label(
                        format!("{} · {}", c.name, c.status.label()),
                        12.,
                        MUTED,
                    ))
                    .children(
                        self.monitor
                            .read(cx)
                            .lab
                            .logs(&c.name)
                            .take(5)
                            .map(|e| label(format!("{} · {}", e.age(), e.detail), 12., MUTED)),
                    ),
            )
    }
}

fn usage(c: &crate::monitor::Container, sample: Sample) -> (String, String) {
    if c.status == Status::Running {
        (
            format!("{:.1}%", c.cpu(sample)),
            format!("{} MiB", c.memory_mib),
        )
    } else {
        ("—".into(), "—".into())
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.dashboard_body(window, cx);
        let body = if let Some(status) = self.child_folder_status(cx) {
            col()
                .size_full()
                .child(div().flex_1().min_h_0().child(body))
                .child(status)
        } else {
            body
        };
        let width = window.viewport_size().width;
        let dock = width >= px(1440.);
        row()
            .size_full()
            .relative()
            .child(div().flex_1().h_full().min_w_0().child(body))
            .when(self.codex_open, |r| {
                r.child(
                    div()
                        .h_full()
                        .w(px(388.).min(width))
                        .flex_shrink_0()
                        .when(!dock, |d| d.absolute().right_0().top_0().shadow_lg())
                        .occlude()
                        .child(self.codex.clone()),
                )
            })
            .when_some(self.pve.pause_dialog(self.page, window, cx), |r, dialog| {
                r.child(dialog)
            })
    }
}

impl Dashboard {
    fn dashboard_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let m = self.monitor.read(cx);
        if m.pve.active {
            return self.pve_dashboard(m, window, cx);
        }
        if let Some(live) = &m.live {
            return self.live_dashboard(m, live, window, cx);
        }
        if let Some(workspace) = &self.ssh {
            return div().size_full().child(workspace.clone());
        }
        let h = m.lab.current();
        if !self.page.available_for(h) {
            self.page = Page::Overview;
        }
        let s = m.current();
        let narrow = window.viewport_size().width < px(970.);
        let title = match self.page {
            Page::Overview => "개요",
            Page::Hosts => "서버",
            Page::Docker => "Docker",
            Page::Storage => "저장 공간",
            Page::Terminal => "터미널",
            Page::Proxmox => "Proxmox",
            Page::Deployments => "배포 관리",
            Page::Dns => "도메인 · DNS",
            Page::Activity => "활동과 알림",
            Page::Settings => "설정",
            Page::Chat => "AI",
        };
        let header = row()
            .gap(px(10.))
            .h(px(39.))
            .flex_shrink_0()
            .child(bold(title, 21.))
            .child(
                label(
                    format!(
                        "{}  ·  데모",
                        if self.page == Page::Proxmox {
                            "home-cluster"
                        } else {
                            &h.name
                        }
                    ),
                    12.,
                    MUTED,
                )
                .truncate()
                .max_w(px(175.)),
            )
            .child(
                row()
                    .ml_auto()
                    .gap(px(6.))
                    .child(icon(TIMER, MUTED, 15.))
                    .child(label(
                        if m.paused {
                            "정지됨"
                        } else {
                            "1초마다 갱신"
                        },
                        12.,
                        MUTED,
                    )),
            )
            .when(self.page == Page::Overview, |r| {
                r.child(self.analysis_button(cx))
            })
            .when(self.page == Page::Overview && h.id == 1, |r| {
                r.child(
                    button("g10-ssh", "G10 SSH", true)
                        .on_click(cx.listener(|this, _, w, cx| this.open_ssh(None, w, cx))),
                )
            })
            .child(
                button(
                    "toggle-pause",
                    if m.paused {
                        "갱신 재개"
                    } else {
                        "일시 정지"
                    },
                    m.paused,
                )
                .border_1()
                .border_color(rgb(LINE))
                .on_click(|_, _, cx| run_command(Command::Pause, cx)),
            )
            .when(
                !matches!(self.page, Page::Terminal | Page::Proxmox | Page::Chat),
                |r| r.child(self.act("ssh", "터미널", Action::Console(None), cx)),
            );
        let terminal = self.page == Page::Terminal;
        let colors = terminal_theme::colors(window, cx);
        let mut body = col()
            .size_full()
            .when(!terminal, |r| r.p(px(18.)).gap(px(12.)));
        if !self.fullscreen {
            if narrow {
                body = body.child(self.navigation(true, colors, cx).when(terminal, |r| {
                    r.px(px(16.))
                        .py(px(8.))
                        .bg(rgb(colors.bar))
                        .border_b_1()
                        .border_color(rgb(colors.rule))
                }));
            }
            if self.page == Page::Chat {
                body = body.child(
                    row()
                        .gap(px(10.))
                        .flex_shrink_0()
                        .child(bold(title, 21.))
                        .child(self.codex_button(cx))
                        .when(self.chat.connection().is_some(), |r| {
                            r.child(label(
                                "추가한 봇의 대화는 이 창에서만 유지됩니다.",
                                12.,
                                MUTED,
                            ))
                            .child(self.add_ai_button(cx).ml_auto())
                        }),
                );
            } else if self.page == Page::Dns {
                body = body.child(bold(title, 21.));
            } else if self.page != Page::Terminal {
                body = body.child(header);
            }
            if !self.notice.is_empty() {
                let dismiss = if terminal {
                    row()
                        .id("clear-msg")
                        .cursor_pointer()
                        .px(px(10.))
                        .h(px(30.))
                        .rounded(px(7.))
                        .hover(move |s| s.bg(rgb(colors.hover)))
                        .child(label("닫기", 12., colors.accent))
                } else {
                    button("clear-msg", "닫기", true)
                };
                body = body.child(
                    row()
                        .when(terminal, |r| r.mx(px(14.)).mt(px(8.)))
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(rgb(if terminal { colors.bar } else { BLUE_BG }))
                        .flex_shrink_0()
                        .child(
                            label(
                                self.notice.clone(),
                                12.,
                                if terminal { colors.output } else { CPU },
                            )
                            .truncate(),
                        )
                        .child(dismiss.ml_auto().on_click(cx.listener(|this, _, _, cx| {
                            this.notice.clear();
                            cx.notify();
                        }))),
                );
            }
        }
        if self.page == Page::Chat {
            body = body.child(self.chat_panel(cx));
        } else if self.page == Page::Terminal {
            self.terminal_logs.sync(h);
            body = body.child(self.terminal(h, colors, cx));
        } else {
            let mut scroll = col()
                .id(("body", self.page as usize))
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .gap(px(14.))
                .pb(px(5.));
            scroll = match self.page {
                Page::Overview => scroll
                    .child(self.metrics(s, h))
                    .child(self.graph(m, cx))
                    .child(self.storage(m))
                    .child(self.docker(s, cx)),
                Page::Hosts => scroll
                    .child(self.pve_entry(cx))
                    .child(self.ubuntu_connection(cx))
                    .child(self.hosts(m, cx)),
                Page::Proxmox => scroll.child(self.proxmox(m, cx)),
                Page::Deployments => scroll.child(self.deployments(m, cx)),
                Page::Docker => scroll
                    .child(self.docker(s, cx))
                    .when(h.docker, |r| r.child(self.cleanup_page(h, cx))),
                Page::Storage => scroll
                    .child(self.storage(m))
                    .when(h.docker, |r| r.child(self.cleanup_page(h, cx))),
                Page::Dns => scroll
                    .track_scroll(&self.cloud.scroll)
                    .child(self.dns_page(m, cx)),
                Page::Activity => scroll.child(self.activity(m)),
                Page::Settings => scroll
                    .track_scroll(&self.settings_scroll)
                    .child(self.preferences(m, cx)),
                Page::Terminal | Page::Chat => unreachable!(),
            };
            body = body.child(scroll);
        }
        row()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(if terminal { colors.surface } else { 0xfafbfd }))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .on_key_down(cx.listener(Self::handle_key))
            .on_action(cx.listener(|this, _: &crate::Close, w, cx| {
                if this.form.is_some() {
                    this.cancel_dialog(w, cx);
                } else if this.selected.take().is_some() {
                    cx.notify();
                } else if this.page == Page::Terminal && !this.shells.is_empty() {
                    this.close_tab(w, cx);
                } else {
                    cx.propagate();
                }
            }))
            .when(!narrow && !self.fullscreen, |r| {
                r.child(self.sidebar(colors, cx))
            })
            .child(div().flex_1().min_w_0().h_full().child(body))
            .when_some(self.selected, |r, i| r.child(self.drawer(i, s, cx)))
            .when_some(self.form.as_ref(), |r, d| r.child(self.dialog(d, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_prioritizes_processing_and_unknown_results_over_retained_inputs() {
        use WorkStatus::*;
        for idle in [Some(Draft), Some(Queued), None] {
            assert_eq!(WorkStatus::current(true, false, idle), Some(Running));
            assert_eq!(WorkStatus::current(true, true, idle), Some(Running));
            assert_eq!(WorkStatus::current(false, true, idle), Some(Check));
            assert_eq!(WorkStatus::current(false, false, idle), idle);
        }
    }

    #[test]
    fn repeated_clicks_keep_the_review_until_a_separate_confirmation() {
        let click = |click_count| {
            ClickEvent::Mouse(gpui::MouseClickEvent {
                up: gpui::MouseUpEvent {
                    click_count,
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let mut pending = Some(("vm", 711, "reboot"));
        for count in [2, 3] {
            assert_eq!(take_confirmed(&mut pending, &click(count)), None);
            assert_eq!(pending, Some(("vm", 711, "reboot")));
        }
        assert_eq!(
            take_confirmed(&mut pending, &click(1)),
            Some(("vm", 711, "reboot"))
        );
        assert_eq!(take_confirmed(&mut pending, &click(1)), None);
    }

    #[test]
    fn proxmox_navigation_requires_a_node_or_its_guest() {
        let mut m = Monitor::demo();
        for (id, show) in [
            (1, false),
            (2, false),
            (3, true),
            (101, true),
            (103, true),
            (4, true),
            (1, false),
        ] {
            m.select(id).unwrap();
            let host = m.lab.current();
            assert_eq!(Page::Proxmox.available_for(host), show, "{}", host.name);
            assert!(Page::Hosts.available_for(host));
            assert!(Page::Deployments.available_for(host));
        }
    }
}
