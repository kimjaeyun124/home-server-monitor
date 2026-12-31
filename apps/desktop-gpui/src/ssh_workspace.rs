//! 실제 SSH 세션을 데모 셸·키체인 조회와 분리하고 대시보드 창의 수명에 묶는다.
use super::codex_panel::Prompt;
use super::console::ToolLabel;
use super::ssh_pane::Pane;
use super::*;
use crate::ssh::{self, Container, Target, guest::GuestRoute};
use gpui::{EventEmitter, ScrollHandle};
#[path = "ssh_log_focus.rs"]
mod log_focus;
#[path = "ssh_log_layout.rs"]
mod log_layout;
#[path = "log_tree.rs"]
mod log_tree;
#[path = "ssh_pair_search.rs"]
mod pair_search;
use log_layout::{Divider, LogLayout};

const TERM: &str = "M3 4h18v16H3z M7 9l3 3-3 3 M13 15h4";
const SHELL_TAB_LIMIT: usize = 8;

#[derive(Clone, Copy)]
struct ShellSplit {
    tabs: [usize; 2],
    stacked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogAction {
    Cancel,
    Pick,
    Hide,
    Show,
}

impl LogAction {
    fn for_state(picking: bool, has_logs: bool, collapsed: bool) -> Self {
        match (picking, has_logs, collapsed) {
            (true, _, _) => Self::Cancel,
            (_, false, _) => Self::Pick,
            (_, true, true) => Self::Show,
            (_, true, false) => Self::Hide,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Cancel => "선택 취소",
            Self::Pick => "로그 분할",
            Self::Hide => "로그 접기",
            Self::Show => "로그 열기",
        }
    }
}

fn same_log(target: &Target, container: &Container) -> bool {
    matches!(target, Target::Logs(current) if current.identifier() == container.identifier())
}

fn health_failed(c: &Container) -> bool {
    c.running() && c.health == Some(ssh::Health::Unhealthy)
}

fn container_status(c: &Container) -> &str {
    if health_failed(c) {
        "실행 중 · 상태 검사 실패"
    } else {
        c.label()
    }
}

fn health_warning(colors: &Palette) -> Div {
    label("검사 실패", 11., colors.danger)
        .font_weight(FontWeight::SEMIBOLD)
        .flex_shrink_0()
}

fn keep_log(target: &Target, container: &Container, active: bool) -> bool {
    // 실행 여부에 따라 docker logs의 --follow 옵션이 달라진다.
    active
        && same_log(target, container)
        && matches!(target, Target::Logs(current) if current.running() == container.running())
}

fn retry_log_target(original: &Container, items: &[Container]) -> Container {
    // 같은 이름으로 재생성된 컨테이너의 로그로 넘어가지 않도록 전체 ID만 대조한다.
    items
        .iter()
        .find(|item| item.identifier() == original.identifier())
        .unwrap_or(original)
        .clone()
}

fn current_log_container<'a>(
    original: &Container,
    items: &'a [Container],
) -> Option<&'a Container> {
    // 셸을 열 때는 이전 로그의 상태를 신뢰할 수 없다. 현재 목록의 한 항목만 허용한다.
    let mut matches = items
        .iter()
        .filter(|c| c.identifier() == original.identifier());
    let current = matches.next()?;
    matches.next().is_none().then_some(current)
}

struct DockerList {
    search: Entity<Input>,
    filter: log_tree::Filter,
    scroll: gpui::UniformListScrollHandle,
}

impl DockerList {
    fn new(cx: &mut Context<Workspace>) -> Self {
        let search = Input::new(cx, "이름·프로젝트·이미지·ID 앞 4자 이상", "", true);
        cx.observe(&search, |this, field, cx| {
            let input = field.read(cx);
            if !input.composing() && this.docker.change(&input.text, this.docker.filter.scope) {
                cx.notify();
            }
        })
        .detach();
        Self {
            search,
            filter: Default::default(),
            scroll: gpui::UniformListScrollHandle::new(),
        }
    }

    fn change(&mut self, query: &str, scope: log_tree::Scope) -> bool {
        if !self.filter.change(query, scope) {
            return false;
        }
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        true
    }

    fn reset(&mut self, cx: &mut Context<Workspace>) {
        self.search
            .update(cx, |input, cx| input.set(String::new(), cx));
        self.change("", log_tree::Scope::All);
        cx.notify();
    }
}

pub(super) struct Workspace {
    endpoint: ssh::Destination,
    guest_return: Page,
    focus: FocusHandle,
    exit_review: Option<ExitReview>,
    items: Vec<Container>,
    filter: Option<String>,
    busy: bool,
    error: Option<&'static str>,
    tabs: Vec<Entity<Pane>>,
    active: Option<usize>,
    split: Option<ShellSplit>,
    scroll: ScrollHandle,
    logs: [Option<Entity<Pane>>; 2],
    collapsed: bool,
    log_layout: LogLayout,
    expanded: bool,
    pair_query: Option<Entity<Input>>,
    tree: log_tree::Tree,
    docker: DockerList,
}

struct ExitReview {
    return_to: FocusHandle,
    summary: String,
    targets: Vec<ExitTarget>,
}

struct ExitTarget {
    position: String,
    name: String,
    short_id: Option<String>,
}

fn exit_targets<'a>(
    endpoint: &str,
    tabs: impl IntoIterator<Item = &'a Target>,
    logs: [Option<&Target>; 2],
) -> Vec<ExitTarget> {
    let entry = |position, target: &Target| {
        let (name, short_id) = match target {
            Target::Host => (endpoint.to_owned(), None),
            Target::Shell(c) | Target::Logs(c) => {
                (c.name.clone(), Some(format!("{:.12}", c.identifier())))
            }
        };
        ExitTarget {
            position,
            name,
            short_id,
        }
    };
    let mut targets = Vec::new();
    for (index, target) in tabs.into_iter().enumerate() {
        targets.push(entry(format!("셸 탭 {}", index + 1), target));
    }
    // 분할 방향이 바뀌거나 첫 로그를 닫아도 화면과 같은 번호를 표시한다.
    for (position, target) in ["로그 1", "로그 2"].into_iter().zip(logs) {
        if let Some(target) = target {
            targets.push(entry(position.to_owned(), target));
        }
    }
    targets
}

impl ExitTarget {
    fn row(&self, index: usize, colors: &'static Palette) -> Stateful<Div> {
        let detail: SharedString = match &self.short_id {
            Some(id) => format!("{} · {} · {id}", self.position, self.name),
            None => format!("{} · {}", self.position, self.name),
        }
        .into();
        row()
            .id(("ssh-exit-target", index))
            .role(gpui::Role::ListItem)
            .aria_label(detail.clone())
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(detail.clone())).into())
            .h(px(30.))
            .flex_shrink_0()
            .px(px(10.))
            .gap(px(8.))
            .child(
                label(self.position.clone(), 12., colors.accent)
                    .w(px(58.))
                    .flex_shrink_0(),
            )
            .child(
                label(self.name.clone(), 13., colors.text)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle(),
            )
            .when_some(self.short_id.as_ref(), |r, id| {
                r.child(label(id.clone(), 12., colors.muted).flex_shrink_0())
            })
    }
}

fn exit_summary(shells: usize, logs: usize) -> Option<String> {
    match (shells, logs) {
        (0, 0) => None,
        (0, n) => Some(format!("로그 {n}개")),
        (n, 0) => Some(format!("셸 탭 {n}개")),
        (n, m) => Some(format!("셸 탭 {n}개  ·  로그 {m}개")),
    }
}

struct Exit;
impl EventEmitter<Exit> for Workspace {}
impl EventEmitter<Prompt> for Workspace {}

fn adjacent_shell_tab(active: Option<usize>, count: usize, reverse: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (active, reverse) {
        (None, false) => 0,
        (None, true) => last,
        (Some(i), false) => (i + 1) % count,
        (Some(i), true) => (i + last) % count,
    })
}

fn guest_return_page(from: Page, previous: Page) -> Page {
    match from {
        Page::Docker | Page::Deployments | Page::Storage => from,
        // 열린 터미널 메뉴를 다시 눌러도 처음 들어온 화면을 잃지 않는다.
        Page::Terminal => previous,
        _ => Page::Overview,
    }
}

fn same_guest_session(a: &GuestRoute, b: &GuestRoute) -> bool {
    a.session.ptr_eq(&b.session) && a.guest == b.guest
}

impl Dashboard {
    pub(super) fn live_ssh(
        &mut self,
        target: Option<Target>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.monitor.read(cx).pve.active || self.monitor.read(cx).live.is_none() {
            return;
        }
        if cx.global::<crate::Session>().ubuntu.is_none() {
            self.navigate(Page::Hosts, cx);
            return;
        }
        self.start_workspace(ssh::Destination::Ubuntu, target, w, cx)
    }

    pub(super) fn start_workspace(
        &mut self,
        endpoint: ssh::Destination,
        target: Option<Target>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.page;
        self.navigate(Page::Terminal, cx);
        if self
            .ssh
            .as_ref()
            .is_some_and(|space| match (&space.read(cx).endpoint, &endpoint) {
                (ssh::Destination::Ubuntu, ssh::Destination::Ubuntu) => false,
                (ssh::Destination::Guest(a), ssh::Destination::Guest(b)) => {
                    !same_guest_session(a, b)
                }
                _ => true,
            })
        {
            self.ssh = None;
        }
        if self.ssh.is_none() {
            self.create_workspace(endpoint, None, w, cx);
        }
        if let Some(space) = &self.ssh {
            space.update(cx, |workspace, cx| {
                if matches!(workspace.endpoint, ssh::Destination::Guest(_)) {
                    workspace.guest_return = guest_return_page(from, workspace.guest_return);
                }
                match target {
                    Some(Target::Logs(container)) => workspace.open_external_log(container, w, cx),
                    Some(target) => workspace.shell(target, w, cx),
                    None if workspace.tabs.is_empty()
                        && workspace.logs.iter().all(Option::is_none) =>
                    {
                        workspace.shell(Target::Host, w, cx)
                    }
                    None => workspace.select(workspace.active, w, cx),
                }
            });
        }
    }

    pub(super) fn open_ssh(
        &mut self,
        filter: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.monitor.read(cx).pve.active {
            return;
        }
        self.create_workspace(ssh::Destination::Ubuntu, filter, w, cx);
    }
    fn create_workspace(
        &mut self,
        endpoint: ssh::Destination,
        filter: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let space = cx.new(|cx| {
            let mut space = Workspace {
                endpoint,
                guest_return: Page::Overview,
                focus,
                exit_review: None,
                items: vec![],
                filter,
                busy: false,
                error: None,
                tabs: vec![],
                active: None,
                split: None,
                scroll: ScrollHandle::new(),
                logs: [None, None],
                collapsed: false,
                log_layout: LogLayout::default(),
                expanded: false,
                pair_query: None,
                tree: log_tree::Tree::new(cx),
                docker: DockerList::new(cx),
            };
            space.refresh(cx);
            space
        });
        cx.subscribe_in(&space, w, |this, space, _: &Exit, w, cx| {
            if this.ssh.as_ref() != Some(space) {
                return;
            }
            let workspace = space.read(cx);
            let monitor = this.monitor.read(cx);
            if let ssh::Destination::Guest(route) = &workspace.endpoint {
                if this.page != Page::Terminal
                    || !this
                        .pve
                        .route(monitor)
                        .is_some_and(|current| same_guest_session(route, &current))
                {
                    return;
                }
                let page = workspace.guest_return;
                this.ssh = None;
                this.guest_navigate(page, w, cx);
                return;
            }
            if monitor.pve.active {
                return;
            }
            this.ssh = None;
            if monitor.live.is_some() {
                this.navigate(Page::Docker, cx);
            }
            let focus = if this.page == Page::Terminal
                && !this.shells.is_empty()
                && this.monitor.read(cx).live.is_none()
            {
                this.command.read(cx).focus.clone()
            } else {
                this.focus.clone()
            };
            w.focus(&focus, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&space, w, |this, _, prompt: &Prompt, w, cx| {
            this.open_codex(Some(prompt.clone()), w, cx);
        })
        .detach();
        self.ssh = Some(space);
        cx.notify();
    }
}

fn action(
    colors: &'static Palette,
    id: impl Into<gpui::ElementId>,
    title: &'static str,
    accent: bool,
) -> Stateful<Div> {
    row()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(title)
        .cursor_pointer()
        .flex_shrink_0()
        .rounded(px(6.))
        .gap(px(5.))
        .px(px(9.))
        .h(px(29.))
        .bg(rgb(if accent { colors.tint } else { colors.button }))
        .hover(move |s| s.bg(rgb(colors.hover)))
        .child(label(
            title,
            12.,
            if accent { colors.accent } else { colors.text },
        ))
}

// 탭 한도에 막힌 클릭이 입력 포커스를 빼앗지 않도록 실제 이동은 select에 맡긴다.
fn keep_shell_focus(_: &gpui::MouseDownEvent, w: &mut Window, _: &mut gpui::App) {
    w.prevent_default();
}

impl Workspace {
    fn tab_name(&self, target: &Target) -> String {
        if matches!(target, Target::Host) {
            self.endpoint.label()
        } else {
            target.name().to_string()
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let endpoint = self.endpoint.clone();
        let server = cx
            .background_executor()
            .spawn(async move { ssh::inventory_on(&endpoint) });
        cx.spawn(async move |view, cx| {
            let result = server.await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(items) => this.items = items,
                    Err(err) => {
                        this.items.clear();
                        this.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn select(&mut self, tab: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        self.log_layout.cancel();
        self.expanded = false;
        self.pair_query = None;
        self.dismiss_exit();
        self.tree.incoming = None;
        self.tree.clear_cursor();
        self.tree.picking = None;
        self.active = tab;
        if let Some(i) = tab {
            self.split = self.split.filter(|split| split.tabs.contains(&i));
            self.tree.open = false;
            self.scroll.scroll_to_item(i);
            w.focus(&self.tabs[i].read(cx).input_focus(cx), cx);
        } else {
            self.split = None;
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    fn shell(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .tabs
            .iter()
            .position(|p| p.read(cx).target == target && p.read(cx).active())
            .or_else(|| self.tabs.iter().position(|p| p.read(cx).target == target));
        self.open_tab(target, found, w, cx);
    }
    fn open_tab(
        &mut self,
        target: Target,
        found: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = found.unwrap_or(self.tabs.len());
        if index >= SHELL_TAB_LIMIT {
            return;
        }
        if found.is_none() || !self.tabs[index].read(cx).active() {
            let pane = Pane::open(self.endpoint.clone(), target, cx);
            cx.subscribe(&pane, |_, _, _: &ssh_pane::Closed, cx| cx.notify())
                .detach();
            if found.is_none() {
                self.tabs.push(pane);
            } else {
                self.tabs[index] = pane;
            }
        }
        self.select(Some(index), w, cx);
    }

    fn split_shell(&mut self, stacked: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active else { return };
        if let Some(split) = self.split {
            // 방향 전환과 분할 해제는 탭의 연결 수명에 영향을 주지 않는다.
            self.split = (split.stacked != stacked).then_some(ShellSplit { stacked, ..split });
            self.select(Some(active), w, cx);
            return;
        }
        let target = self.tabs[active].read(cx).target.clone();
        self.open_tab(target, None, w, cx);
        if let Some(second) = self.active
            && second != active
        {
            self.split = Some(ShellSplit {
                tabs: [active, second],
                stacked,
            });
            self.collapsed = true;
            cx.notify();
        }
    }

    fn close(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        let mut neighbor = None;
        if let Some(mut split) = self.split {
            if split.tabs.contains(&i) {
                neighbor = split.tabs.into_iter().find(|&other| other != i);
                self.split = None;
            } else {
                split.tabs = split.tabs.map(|t| t - usize::from(t > i));
                self.split = Some(split);
            }
        }
        self.tabs.remove(i);
        let next = self.active.and_then(|index| {
            if index == i {
                if let Some(other) = neighbor {
                    return Some(other - usize::from(other > i));
                }
                (!self.tabs.is_empty()).then(|| i.min(self.tabs.len() - 1))
            } else {
                Some(index - usize::from(index > i))
            }
        });
        self.select(next, w, cx);
    }

    pub(super) fn dismiss_exit(&mut self) {
        self.exit_review = None;
    }

    pub(super) fn open_summary(&self) -> Option<String> {
        // Docker 목록이나 접힌 패널 뒤에 남은 기록도 연결 종료나 게스트 전환 시 사라진다.
        exit_summary(self.tabs.len(), self.logs.iter().flatten().count())
    }

    fn request_exit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(summary) = self.open_summary() else {
            cx.emit(Exit);
            return;
        };
        self.log_layout.cancel();
        self.expanded = false;
        self.dismiss_pair_query(w, cx);
        self.exit_review = Some(ExitReview {
            return_to: w
                .focused(cx)
                .filter(|_| self.focus.contains_focused(w, cx))
                .unwrap_or_else(|| self.focus.clone()),
            summary,
            targets: exit_targets(
                &self.endpoint.label(),
                self.tabs.iter().map(|pane| &pane.read(cx).target),
                self.logs
                    .each_ref()
                    .map(|slot| slot.as_ref().map(|pane| &pane.read(cx).target)),
            ),
        });
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn keep_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self.exit_review.take() {
            w.focus(&review.return_to, cx);
            cx.notify();
        }
    }

    fn exit_panel(&self, review: &ExitReview, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let title = "SSH 연결을 모두 닫을까요?";
        let cancel = || cx.listener(|this, _: &ClickEvent, w, cx| this.keep_open(w, cx));
        let close_all = row()
            .id("ssh-confirm-exit")
            .role(gpui::Role::Button)
            .aria_label("모두 닫기")
            .cursor_pointer()
            .h(px(29.))
            .rounded(px(6.))
            .px(px(10.))
            .bg(rgb(colors.button))
            .hover(move |s| s.bg(rgb(colors.hover)))
            .child(label("모두 닫기", 12., colors.danger))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 1 && this.exit_review.take().is_some() {
                    cx.emit(Exit);
                }
            }));
        let panel = col()
            .id("ssh-exit-review")
            .role(gpui::Role::Dialog)
            .aria_label(title)
            .occlude()
            .w(px(414.))
            .max_w(relative(0.92))
            .max_h(relative(0.92))
            .overflow_hidden()
            .rounded(px(13.))
            .bg(rgb(colors.panel))
            .border_1()
            .border_color(rgb(colors.rule))
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .child(icon(TERM, colors.accent, 18.))
                    .child(label(title, 16., colors.text).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .h(px(36.))
                    .rounded(px(7.))
                    .px(px(10.))
                    .bg(rgb(colors.bar))
                    .child(
                        label(self.endpoint.label(), 13., colors.text)
                            .min_w_0()
                            .truncate()
                            .flex_1(),
                    )
                    .child(label(review.summary.clone(), 13., colors.accent).flex_shrink_0()),
            )
            .child(
                col()
                    .id("ssh-exit-targets")
                    .role(gpui::Role::List)
                    .aria_label("닫을 셸 탭과 로그")
                    .min_h_0()
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .children(
                        review.targets.iter().enumerate().map(|(index, target)| target.row(index, colors)),
                    ),
            )
            .child(
                label(
                    "보이지 않는 탭과 접어 둔 로그도 닫힙니다.\n입력 중인 내용과 이 창의 출력 기록이 사라집니다.",
                    13.,
                    colors.muted,
                ).flex_shrink_0(),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .justify_end()
                    .gap(px(8.))
                    .child(action(colors, "ssh-keep", "계속 사용  Esc", true).on_click(cancel()))
                    .child(close_all),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x101726).alpha(0.42))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("ssh-dismiss-exit")
                    .absolute()
                    .inset_0()
                    .on_click(cancel()),
            )
            .child(panel)
    }

    fn ask_shell(&self, command: bool, cx: &mut Context<Self>) {
        if matches!(self.endpoint, ssh::Destination::Ubuntu)
            && !self.tree.open
            && let Some(tab) = self.active.and_then(|i| self.tabs.get(i))
        {
            cx.emit(Prompt::terminal(tab.read(cx), command));
        }
    }

    fn shortcuts(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if self.exit_review.is_some() {
            if k.key == "escape" {
                self.keep_open(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && self.tree.incoming.take().is_some() {
            w.focus(&self.focus, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let m = k.modifiers;
        let showing_docker =
            self.active.is_none() && !self.tree.open && self.tree.picking.is_none();
        if showing_docker && k.key == "escape" && self.docker.search.read(cx).focus.is_focused(w) {
            if self.docker.search.read(cx).composing() {
                return;
            }
            if self.docker.filter.active() || !self.docker.search.read(cx).text.is_empty() {
                self.docker.reset(cx);
            } else {
                w.focus(&self.focus, cx);
            }
        } else if self.log_list_key(e, w, cx) {
            w.prevent_default();
        } else if m.control
            && k.key == "tab"
            && let Some(next) = adjacent_shell_tab(self.active, self.tabs.len(), m.shift)
        {
            self.select(Some(next), w, cx);
        } else if m.platform && !m.alt && !m.control {
            match k.key.as_str() {
                "enter" if !m.shift && !e.is_held => {
                    let Some(slot) = self
                        .logs
                        .iter()
                        .position(|p| p.as_ref().is_some_and(|p| p.read(cx).focus.is_focused(w)))
                    else {
                        return;
                    };
                    self.expand_log(slot, w, cx);
                }
                "f" if showing_docker && !m.shift => {
                    w.focus(&self.docker.search.read(cx).focus.clone(), cx)
                }
                "i" if !e.is_held => self.ask_shell(!m.shift, cx),
                "l" if m.shift && !e.is_held && !self.tree.open => self.toggle_logs(w, cx),
                "t" if !m.shift && !e.is_held => self.open_tab(Target::Host, None, w, cx),
                "d" if !e.is_held => self.split_shell(m.shift, w, cx),
                digit if !m.shift && matches!(digit.as_bytes(), [b'1'..=b'8']) => {
                    let index = usize::from(digit.as_bytes()[0] - b'1');
                    if index < self.tabs.len() {
                        self.select(Some(index), w, cx);
                    }
                }
                _ => return,
            }
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn shells(&self, active: usize, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let Some(split) = self.split.filter(|_| self.tree.picking.is_none()) else {
            return div().size_full().child(self.tabs[active].clone());
        };
        div()
            .flex()
            .size_full()
            .when(split.stacked, |v| v.flex_col())
            .children(split.tabs.map(|i| {
                let pane = &self.tabs[i];
                col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(if i == active {
                        colors.accent
                    } else {
                        colors.rule
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, w, cx| {
                            this.active = Some(i);
                            let pane = this.tabs[i].read(cx);
                            if !pane.focus.contains_focused(w, cx) {
                                w.focus(&pane.input_focus(cx), cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        row()
                            .h(px(25.))
                            .px(px(10.))
                            .flex_shrink_0()
                            .bg(rgb(colors.bar))
                            .child(
                                label(
                                    format!(
                                        "{}  ·  {}",
                                        i + 1,
                                        self.tab_name(&pane.read(cx).target)
                                    ),
                                    12.,
                                    if i == active {
                                        colors.accent
                                    } else {
                                        colors.muted
                                    },
                                )
                                .truncate(),
                            ),
                    )
                    .child(div().min_h_0().flex_1().child(pane.clone()))
            }))
    }
    fn watch(&mut self, c: Container, slot: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_pair_query(w, cx);
        self.tree.incoming = None;
        self.tree.slot = slot;
        let other = 1 - slot;
        if self.log_slot(&c, cx) == Some(other) {
            self.logs.swap(slot, other);
        }
        if let Some(pane) = &self.logs[slot]
            && keep_log(&pane.read(cx).target, &c, pane.read(cx).active())
        {
            // 같은 로그에서 이름만 변경돼도 검색, 선택 영역과 이전 출력을 잃지 않는다.
            pane.update(cx, |pane, _| pane.target = Target::Logs(c));
        } else {
            let pane = Pane::open(self.endpoint.clone(), Target::Logs(c), cx);
            cx.subscribe(&pane, |_, _, _: &ssh_pane::Closed, cx| cx.notify())
                .detach();
            self.logs[slot] = Some(pane);
        }
        self.collapsed = false;
        cx.notify();
    }

    fn retry_log(
        &mut self,
        slot: usize,
        expected: gpui::EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = &self.logs[slot] else { return };
        if pane.entity_id() != expected || pane.read(cx).active() {
            return;
        }
        let pane = pane.read(cx);
        let Target::Logs(original) = &pane.target else {
            return;
        };
        let focused = pane.focus.contains_focused(w, cx);
        let target = retry_log_target(original, &self.items);
        self.watch(target, slot, w, cx);
        if focused && let Some(reopened) = &self.logs[slot] {
            w.focus(&reopened.read(cx).input_focus(cx), cx);
        }
    }

    fn no_shell(&self, c: &Container, cx: &Context<Self>) -> bool {
        self.tabs.iter().any(|p| {
            let pane = p.read(cx);
            pane.no_shell
                && matches!(&pane.target,Target::Shell(item) if item.identifier()==c.identifier())
        })
    }

    fn log_shell_target(
        &self,
        slot: usize,
        expected: gpui::EntityId,
        cx: &Context<Self>,
    ) -> Option<&Container> {
        let pane = self.logs[slot].as_ref()?;
        if pane.entity_id() != expected || self.busy {
            return None;
        }
        let Target::Logs(original) = &pane.read(cx).target else {
            return None;
        };
        current_log_container(original, &self.items)
            .filter(|c| c.running() && !self.no_shell(c, cx))
    }

    fn log_action(&self) -> LogAction {
        LogAction::for_state(
            self.tree.picking.is_some(),
            self.logs.iter().any(Option::is_some),
            self.collapsed,
        )
    }

    fn toggle_logs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.log_action() {
            LogAction::Cancel => {}
            LogAction::Pick => return self.pick_log(0, w, cx),
            LogAction::Hide => self.collapsed = true,
            LogAction::Show => {
                self.collapsed = false;
                self.split = None;
            }
        }
        self.select(self.active, w, cx);
    }

    fn close_log(&mut self, slot: usize, w: &mut Window, cx: &mut Context<Self>) {
        let log_focused = self
            .logs
            .iter()
            .flatten()
            .any(|pane| pane.read(cx).focus.contains_focused(w, cx));
        self.logs[slot] = None;
        self.tree.slot = self.logs.iter().position(Option::is_some).unwrap_or(0);
        self.select(self.active, w, cx);
        // 로그에서 연달아 ⌘W를 눌러도 셸보다 남은 로그를 먼저 닫는다.
        if log_focused && let Some(pane) = &self.logs[self.tree.slot] {
            w.focus(&pane.read(cx).input_focus(cx), cx);
        }
    }

    fn docker_toolbar(&self, compact: bool, colors: &'static Palette, cx: &Context<Self>) -> Div {
        use log_tree::Scope;
        let search = row()
            .h(px(32.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(colors.rule))
            .bg(rgb(colors.surface))
            .child(
                icon(
                    "M16 16l5 5 M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
                    colors.muted,
                    15.,
                )
                .flex_shrink_0(),
            )
            .child(div().flex_1().min_w_0().child(self.docker.search.clone()))
            .child(label("⌘F", 11., colors.muted).flex_shrink_0());
        let scopes = row()
            .gap(px(5.))
            .flex_wrap()
            .flex_shrink_0()
            .children(Scope::OPTIONS.into_iter().enumerate().map(|(i, scope)| {
                scope
                    .button(colors, ("docker-scope", i), self.docker.filter.scope)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let field = this.docker.search.read(cx);
                        let focus = field.focus.clone();
                        if !field.composing() && this.docker.change(&field.text, scope) {
                            cx.notify();
                        }
                        w.focus(&focus, cx);
                    }))
            }))
            .child(
                action(colors, "docker-clear", "초기화", false)
                    .when(!self.docker.filter.active(), |r| r.invisible())
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.docker.reset(cx);
                        w.focus(&this.docker.search.read(cx).focus.clone(), cx);
                    })),
            );
        let bar = if compact {
            col().child(search)
        } else {
            row().child(search.flex_1().min_w_0())
        };
        bar.px(px(16.))
            .pb(px(9.))
            .gap(px(8.))
            .flex_shrink_0()
            .child(scopes)
    }

    fn docker_row(
        &self,
        c: &Container,
        compact: bool,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Div {
        let id = &c.identifier()[..12];
        let source = match (&c.project, c.image.is_empty()) {
            (Some(project), false) => format!("{project}  ·  {}", c.image),
            (Some(project), true) => project.clone(),
            (None, _) => c.image.clone(),
        };
        let details: SharedString =
            format!("{}  ·  {}  ·  {id}  {source}", c.name, container_status(c)).into();
        let title = row()
            .id(SharedString::from(format!(
                "ssh-container-{}",
                c.identifier()
            )))
            .role(gpui::Role::ListItem)
            .aria_label(details.clone())
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(details.clone())).into())
            .gap(px(9.))
            .min_w_0()
            .when(!compact, |r| r.flex_1())
            .child(
                dot(if c.running() {
                    colors.success
                } else {
                    colors.muted
                })
                .flex_shrink_0(),
            )
            .child(
                col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        label(c.name.clone(), 13., colors.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .min_w_0()
                            .child(label(id.to_string(), 11., colors.muted).flex_shrink_0())
                            .child(label(source, 11., colors.muted).truncate().min_w_0()),
                    ),
            )
            .child(
                label(
                    c.label(),
                    11.,
                    if c.running() {
                        colors.success
                    } else {
                        colors.muted
                    },
                )
                .flex_shrink_0(),
            )
            .when(health_failed(c), |r| r.child(health_warning(colors)));
        let mut actions = row().gap(px(5.)).flex_shrink_0();
        if self.no_shell(c, cx) {
            actions = actions.child(label("셸 미지원", 12., colors.muted).mr(px(6.)));
        } else if c.running() {
            let shell = c.clone();
            actions = actions.child(
                action(
                    colors,
                    SharedString::from(format!("real-shell-{}", c.identifier())),
                    "셸 열기",
                    true,
                )
                .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.items.contains(&shell) {
                        this.shell(Target::Shell(shell.clone()), w, cx)
                    }
                })),
            );
        }
        let watched = self.log_slot(c, cx);
        for slot in 0..self.logs.len() {
            let c = c.clone();
            let watching = watched == Some(slot);
            actions = actions.child(
                action(
                    colors,
                    SharedString::from(format!("log-slot-{slot}-{}", c.identifier())),
                    if slot == 0 {
                        "위 로그"
                    } else {
                        "아래 로그"
                    },
                    watching,
                )
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.items.contains(&c) {
                        this.watch(c.clone(), slot, w, cx)
                    }
                })),
            );
        }
        let line = if compact {
            col().gap(px(5.)).h(px(88.)).justify_center()
        } else {
            row().gap(px(16.)).h(px(58.))
        };

        line.w_full()
            .border_b_1()
            .border_color(rgb(colors.rule))
            .child(title)
            .child(actions)
    }

    fn table(&self, compact: bool, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let matches: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                (self.filter.as_ref().is_none_or(|f| f == &c.name) && self.docker.filter.matches(c))
                    .then_some(i)
            })
            .collect();
        let count = matches.len();
        let title = if self.docker.filter.active() || self.filter.is_some() {
            format!("컨테이너  {count} / {}개", self.items.len())
        } else {
            format!("컨테이너  {count}개")
        };
        col()
            .size_full()
            .min_w_0()
            .child(
                row()
                    .px(px(16.))
                    .py(px(9.))
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(icon(BOX, colors.accent, 16.))
                    .child(label(title, 14., colors.text).font_weight(FontWeight::SEMIBOLD))
                    .when(self.filter.is_some(), |r| {
                        r.child(action(colors, "reset-filter", "전체", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.filter = None;
                                cx.notify();
                            }),
                        ))
                    })
                    .child(
                        action(
                            colors,
                            "refresh-ssh",
                            if self.busy {
                                "조회 중…"
                            } else {
                                "새로고침"
                            },
                            false,
                        )
                        .ml_auto()
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .child(self.docker_toolbar(compact, colors, cx))
            .when_some(self.error, |r, e| {
                r.child(label(e, 12., colors.warning).px(px(16.)).py(px(10.)))
            })
            .when(count == 0 && !self.busy && self.error.is_none(), |r| {
                let notice = if self.docker.filter.active() {
                    "조건에 맞는 컨테이너가 없습니다."
                } else {
                    "조회된 컨테이너가 없습니다."
                };
                r.child(label(notice, 13., colors.muted).px(px(16.)).py(px(12.)))
            })
            .when(count > 0, |r| {
                r.child(
                    div().flex_1().min_h_0().px(px(16.)).child(
                        gpui::uniform_list(
                            "real-containers",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .filter_map(|i| this.items.get(*matches.get(i)?))
                                    .map(|c| this.docker_row(c, compact, colors, cx))
                                    .collect()
                            }),
                        )
                        .size_full()
                        .track_scroll(&self.docker.scroll),
                    ),
                )
            })
    }

    fn swap_logs(&mut self, cx: &mut Context<Self>) {
        if self.tree.incoming.is_some() || self.logs.iter().any(Option::is_none) {
            return;
        }
        self.log_layout.cancel();
        self.logs.swap(0, 1);
        self.tree.slot = 1 - self.tree.slot;
        cx.notify();
    }

    fn logs(&self, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let mut area = col().h_full().min_w_0().when(self.tree.open, |r| {
            r.flex_1().border_l_1().border_color(rgb(colors.rule))
        });
        let count = self.logs.iter().flatten().count();
        if count == 0 {
            return area
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(icon(BOX, colors.muted, 26.))
                .child(label(
                    "왼쪽에서 로그를 볼 컨테이너를 선택하세요.",
                    13.,
                    colors.muted,
                ));
        }
        if !self.tree.open
            && let Some(field) = &self.pair_query
        {
            area = area.child(self.pair_bar(field, colors, cx));
        } else if !self.tree.open {
            let compare = self.logs.iter().position(Option::is_none);
            area = area.child(
                row()
                    .h(px(39.))
                    .px(px(10.))
                    .gap(px(6.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(colors.rule))
                    .child(icon("M3 5h18M3 12h14M3 19h10", colors.muted, 15.).flex_shrink_0())
                    .child(
                        label(format!("로그  {count}개"), 12., colors.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(div().flex_1().min_w_0())
                    .when(self.can_search_pair(), |r| {
                        r.child(self.pair_button(colors, cx))
                    })
                    .child(
                        action(
                            colors,
                            "compare-logs",
                            if compare.is_some() {
                                "＋ 비교"
                            } else {
                                "순서 변경"
                            },
                            compare.is_some(),
                        )
                        .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(slot) = compare {
                                this.pick_log(slot, w, cx);
                            } else {
                                this.swap_logs(cx);
                            }
                        })),
                    )
                    .child(action(colors, "all-logs", "목록", false).on_click(
                        cx.listener(|this, _, w, cx| this.show_tree(this.tree.slot, w, cx)),
                    )),
            );
        } else if self.logs[self.tree.slot].is_none() {
            area = area.child(
                row()
                    .h(px(32.))
                    .flex_shrink_0()
                    .px(px(12.))
                    .bg(rgb(colors.tint))
                    .child(label(
                        "목록에서 비교할 컨테이너를 선택하세요.",
                        12.,
                        colors.accent,
                    )),
            );
        }
        let mut first_panel = None;
        for (slot, pane) in self.logs.iter().enumerate() {
            let Some(p) = pane else { continue };
            let panel = col().min_h_0().overflow_hidden();
            let target = &p.read(cx).target;
            let Target::Logs(c) = target else {
                unreachable!()
            };
            let c = current_log_container(c, &self.items).unwrap_or(c);
            let title = format!("{}  ·  {}", c.name, &c.identifier()[..12]);
            let detail: SharedString = title.clone().into();
            let expected = p.entity_id();
            let panel = panel
                .child(
                    row()
                        .px(px(8.))
                        .gap(px(4.))
                        .h(px(39.))
                        .flex_shrink_0()
                        .bg(rgb(colors.bar))
                        .child(
                            row()
                                .id(("log-target", slot))
                                .role(gpui::Role::Button)
                                .aria_label(format!("{title} · 로그 {} 선택", slot + 1))
                                .tooltip(move |_, cx| cx.new(|_| ToolLabel(detail.clone())).into())
                                .min_w_0()
                                .flex_1()
                                .gap(px(5.))
                                .h(px(35.))
                                .rounded(px(5.))
                                .px(px(4.))
                                .cursor_pointer()
                                .hover(move |r| r.bg(rgb(colors.hover)))
                                .child(
                                    label((slot + 1).to_string(), 11., colors.accent)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex_shrink_0(),
                                )
                                .child(
                                    col()
                                        .min_w_0()
                                        .child(
                                            label(
                                                c.name.clone(),
                                                12.,
                                                if self.tree.open && self.tree.slot == slot {
                                                    colors.accent
                                                } else {
                                                    colors.text
                                                },
                                            )
                                            .line_height(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .min_w_0(),
                                        )
                                        .child(
                                            label(
                                                c.identifier()[..12].to_string(),
                                                10.,
                                                colors.muted,
                                            )
                                            .line_height(px(13.))
                                            .truncate()
                                            .min_w_0(),
                                        ),
                                )
                                .when(!self.tree.open, |r| {
                                    r.child(icon("m6 9 6 6 6-6", colors.muted, 13.).flex_shrink_0())
                                })
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if this.tree.open {
                                        this.show_tree(slot, w, cx);
                                    } else {
                                        this.pick_log(slot, w, cx);
                                    }
                                })),
                        )
                        .when(matches!(self.endpoint, ssh::Destination::Ubuntu), |r| {
                            r.child(
                                action(
                                    colors,
                                    ("log-analysis", slot),
                                    if self.tree.open {
                                        "로그 분석"
                                    } else {
                                        "분석"
                                    },
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(pane) = &this.logs[slot] {
                                            cx.emit(Prompt::terminal(pane.read(cx), false));
                                        }
                                    },
                                )),
                            )
                        })
                        .when(self.log_shell_target(slot, expected, cx).is_some(), |r| {
                            r.child(
                                action(
                                    colors,
                                    ("shell-from-log", expected),
                                    if self.tree.open { "셸 열기" } else { "셸" },
                                    true,
                                )
                                .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                                .on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        if let Some(current) =
                                            this.log_shell_target(slot, expected, cx)
                                        {
                                            this.shell(Target::Shell(current.clone()), w, cx);
                                        }
                                    },
                                )),
                            )
                        })
                        .when(!p.read(cx).active(), |r| {
                            let previous = p.entity_id();
                            r.child(
                                action(colors, ("logs-retry", previous), "다시", false)
                                    .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.retry_log(slot, previous, w, cx)
                                    })),
                            )
                        })
                        .when(self.tree.incoming.is_none(), |r| {
                            r.child(self.expand_button(slot, colors, cx))
                        })
                        .child(
                            action(colors, ("log-end", slot), "×", false)
                                .aria_label(format!("{} 로그 닫기", c.name))
                                .on_mouse_down(gpui::MouseButton::Left, |_, w, _| {
                                    w.prevent_default()
                                })
                                .on_click(
                                    cx.listener(move |this, _, w, cx| this.close_log(slot, w, cx)),
                                ),
                        ),
                )
                .child(div().flex_1().min_h_0().child(p.clone()));
            if let Some(first) = first_panel {
                let divider = self.log_layout.log_divider(self.tree.open);
                if self.tree.open {
                    // 사이드바와 컨테이너 목록을 제외한 두 로그의 실제 표시 폭을 사용한다.
                    area = area.overflow_hidden().on_children_prepainted(cx.processor(
                        |this, children: Vec<gpui::Bounds<gpui::Pixels>>, w, _| {
                            if let Some(pair) = children.last()
                                && this.log_layout.measure_width(pair.size.width)
                            {
                                w.request_animation_frame();
                            }
                        },
                    ));
                }
                return area.child(self.log_layout.pair(divider, first, panel, colors, cx));
            }
            first_panel = Some(panel);
        }
        area.children(first_panel.map(|p| p.flex_1()))
    }
}

impl Render for Workspace {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = terminal_theme::colors(w, cx);
        if self.expanded
            && let Some(pane) = &self.logs[self.tree.slot]
        {
            return self.expanded_log(pane, colors, cx);
        }
        let logs = self.logs.iter().any(Option::is_some);
        let picking = self.tree.picking.is_some();
        let split = logs && !self.collapsed && !self.tree.open && !picking;
        let compact = split || (picking && w.viewport_size().width < px(1190.));
        let mut tabs = row()
            .id("remote-tabs")
            .track_scroll(&self.scroll)
            .overflow_x_scroll()
            .flex_1()
            .min_w_0()
            .h_full();
        for (i, p) in self.tabs.iter().enumerate() {
            let pane = p.read(cx);
            let name = self.tab_name(&pane.target);
            tabs = tabs.child(
                row()
                    .h_full()
                    .flex_shrink_0()
                    .border_r_1()
                    .border_color(rgb(colors.rule))
                    .when(self.active == Some(i), |r| {
                        r.bg(rgb(colors.surface))
                            .border_t_2()
                            .border_color(rgb(colors.accent))
                    })
                    .child(
                        row()
                            .id(("shell-tab", i))
                            .px(px(10.))
                            .gap(px(8.))
                            .h_full()
                            .cursor_pointer()
                            .child(icon(
                                TERM,
                                if pane.active() {
                                    colors.accent
                                } else {
                                    colors.muted
                                },
                                15.,
                            ))
                            .child(
                                label(format!("{}  {}", i + 1, name), 13., colors.text)
                                    .truncate()
                                    .max_w(px(220.)),
                            )
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.select(Some(i), w, cx)),
                            ),
                    )
                    .child(
                        action(colors, ("shell-end", i), "×", false)
                            .mr(px(5.))
                            .on_click(cx.listener(move |this, _, w, cx| this.close(i, w, cx))),
                    ),
            );
        }
        let new_tab = if self.tabs.len() >= SHELL_TAB_LIMIT {
            let hint: SharedString =
                format!("셸 탭은 최대 {SHELL_TAB_LIMIT}개입니다. 탭을 하나 닫고 다시 시도하세요.")
                    .into();
            row()
                .id("new-host-tab")
                .role(gpui::Role::Status)
                .aria_label(hint.clone())
                .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone())).into())
                .flex_shrink_0()
                .h(px(29.))
                .px(px(9.))
                .child(label(
                    format!("셸 {}/{SHELL_TAB_LIMIT}", self.tabs.len()),
                    12.,
                    colors.warning,
                ))
        } else {
            action(colors, "new-host-tab", "＋  ⌘T", false)
                .on_click(cx.listener(|this, _, w, cx| this.open_tab(Target::Host, None, w, cx)))
        };
        let header = row()
            .h(px(49.))
            .flex_shrink_0()
            .px(px(13.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(colors.rule))
            .child(icon(TERM, colors.accent, 18.).flex_shrink_0())
            .child(
                label(self.endpoint.label(), 15., colors.text)
                    .font_weight(FontWeight::BOLD)
                    .min_w_0()
                    .truncate(),
            )
            .child(label("실제 SSH", 12., colors.warning).flex_shrink_0())
            .child(div().flex_1().min_w_0())
            .when(self.active.is_some(), |v| {
                let stacked = self.split.map(|s| s.stacked);
                v.child(
                    action(
                        colors,
                        "split-side",
                        if stacked == Some(false) {
                            "분할 해제"
                        } else {
                            "좌우 ⌘D"
                        },
                        stacked == Some(false),
                    )
                    .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                    .on_click(cx.listener(|this, _, w, cx| this.split_shell(false, w, cx))),
                )
                .child(
                    action(
                        colors,
                        "split-stack",
                        if stacked == Some(true) {
                            "분할 해제"
                        } else {
                            "상하 ⇧⌘D"
                        },
                        stacked == Some(true),
                    )
                    .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                    .on_click(cx.listener(|this, _, w, cx| this.split_shell(true, w, cx))),
                )
            })
            .child(
                action(colors, "host-ssh", "서버 셸", true)
                    .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                    .on_click(cx.listener(|this, _, w, cx| this.shell(Target::Host, w, cx))),
            )
            .when(!self.tree.open && (self.active.is_some() || logs), |r| {
                r.child(
                    action(
                        colors,
                        "toggle-real-logs",
                        self.log_action().title(),
                        split || picking,
                    )
                    .aria_label(format!("{} ⇧⌘L", self.log_action().title()))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_logs(w, cx))),
                )
            })
            .child(
                action(colors, "exit-ssh", "연결 닫기", false)
                    .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(|this, _, w, cx| this.request_exit(w, cx))),
            );
        col()
            .relative()
            .size_full()
            .bg(rgb(colors.surface))
            .text_size(px(13.))
            .text_color(rgb(colors.text))
            .track_focus(&self.focus)
            .key_context("SshWorkspace")
            .on_action(cx.listener(|this, _: &crate::Close, w, cx| {
                if this.exit_review.is_some() {
                    this.keep_open(w, cx);
                    return;
                }
                if this.pair_query.is_some() {
                    this.cancel_pair_search(w, cx);
                    return;
                }
                if this.tree.incoming.is_some() || this.tree.picking.is_some() {
                    this.select(this.active, w, cx);
                    return;
                }
                let focused_log = this.logs.iter().position(|p| {
                    p.as_ref()
                        .is_some_and(|log| log.read(cx).focus.contains_focused(w, cx))
                });
                if this.tree.open || focused_log.is_some() {
                    let slot = focused_log.unwrap_or(this.tree.slot);
                    if this.logs.iter().all(Option::is_none) {
                        this.tree.open = false;
                    }
                    this.close_log(slot, w, cx);
                } else if let Some(i) = this.active {
                    this.close(i, w, cx);
                } else {
                    this.request_exit(w, cx);
                }
            }))
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" && this.log_layout.cancel()
                    || this.pair_search_keys(e, w, cx)
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::shortcuts))
            .child(header)
            .child(
                row()
                    .h(px(41.))
                    .flex_shrink_0()
                    .bg(rgb(colors.bar))
                    .border_b_1()
                    .border_color(rgb(colors.rule))
                    .child(
                        action(
                            colors,
                            "show-docker",
                            "Docker",
                            self.active.is_none() && !self.tree.open,
                        )
                        .ml(px(10.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.tree.open = false;
                            this.filter = None;
                            this.select(None, w, cx);
                        })),
                    )
                    .child(
                        action(colors, "show-logs", "로그", self.tree.open)
                            .ml(px(4.))
                            .mr(px(10.))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.show_tree(this.tree.slot, w, cx)),
                            ),
                    )
                    .child(tabs)
                    .when(
                        self.active.is_some()
                            && !self.tree.open
                            && matches!(self.endpoint, ssh::Destination::Ubuntu),
                        |r| {
                            r.child(
                                action(colors, "suggest-command", "명령어 제안", false).on_click(
                                    cx.listener(|this, _, _, cx| this.ask_shell(true, cx)),
                                ),
                            )
                            .child(
                                action(colors, "explain-error", "오류 설명", false)
                                    .ml(px(4.))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.ask_shell(false, cx)),
                                    ),
                            )
                        },
                    )
                    .child(
                        new_tab
                            .mx(px(8.))
                            .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus),
                    ),
            )
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .when(self.tree.open, |r| {
                        r.child(self.log_tree(colors, w, cx))
                            .child(self.logs(colors, cx))
                    })
                    .when(!self.tree.open, |r| {
                        let main = div().min_w_0().h_full().child(match self.active {
                            Some(i) => self.shells(i, colors, cx),
                            None => self.table(compact, colors, cx),
                        });
                        if split {
                            r.child(self.log_layout.pair(
                                Divider::Side,
                                main,
                                self.logs(colors, cx),
                                colors,
                                cx,
                            ))
                        } else {
                            r.child(main.flex_1())
                                .when(picking, |r| r.child(self.log_tree(colors, w, cx)))
                        }
                    }),
            )
            .children(self.log_layout.drag_layer(cx))
            .when_some(self.exit_review.as_ref(), |view, review| {
                view.child(self.exit_panel(review, colors, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Container, GuestRoute, LogAction, Page, Target, adjacent_shell_tab, current_log_container,
        exit_summary, exit_targets, guest_return_page, retry_log_target, same_guest_session,
    };
    use crate::ssh::guest::Vm;
    use std::sync::{Arc, Weak};

    #[test]
    fn shell_cycle_enters_from_the_requested_end_and_wraps() {
        for (active, next, previous) in [
            (None, 0, 2),
            (Some(0), 1, 2),
            (Some(1), 2, 0),
            (Some(2), 0, 1),
        ] {
            assert_eq!(adjacent_shell_tab(active, 3, false), Some(next));
            assert_eq!(adjacent_shell_tab(active, 3, true), Some(previous));
        }
        for reverse in [false, true] {
            assert_eq!(adjacent_shell_tab(None, 0, reverse), None);
            assert_eq!(adjacent_shell_tab(None, 1, reverse), Some(0));
            assert_eq!(adjacent_shell_tab(Some(0), 1, reverse), Some(0));
        }
    }

    #[test]
    fn reselecting_guest_terminal_keeps_the_latest_entry_menu() {
        let mut previous = Page::Overview;
        for menu in [
            Page::Docker,
            Page::Deployments,
            Page::Storage,
            Page::Overview,
        ] {
            previous = guest_return_page(menu, previous);
            assert!(previous == menu);
            assert!(guest_return_page(Page::Terminal, previous) == menu);
        }
        assert!(guest_return_page(Page::Hosts, Page::Docker) == Page::Overview);
    }

    #[test]
    fn guest_exit_rejects_a_reconnected_session_or_reused_guest_number() {
        let active = Arc::new(());
        let replacement = Arc::new(());
        for (kind, vm) in [
            ("qemu", Some(Vm::parse("user@192.0.2.1").unwrap())),
            ("lxc", None),
        ] {
            let opened = GuestRoute {
                client: Weak::new(),
                guest: serde_json::from_value(serde_json::json!({
                    "type": kind, "node": "lab", "vmid": 701, "name": "worker", "status": "running"
                }))
                .unwrap(),
                session: Arc::downgrade(&active),
                vm,
            };
            let mut current = opened.clone();
            assert!(same_guest_session(&opened, &current));
            current.session = Arc::downgrade(&replacement);
            assert!(!same_guest_session(&opened, &current));
            current.session = Arc::downgrade(&active);
            current.guest.name = "other".into();
            assert!(!same_guest_session(&opened, &current));
        }
    }

    fn named_container(id: char) -> Container {
        Container::from_snapshot(
            &serde_json::from_value(serde_json::json!({
                "id": id.to_string().repeat(64), "name": "worker", "state": "running",
                "image": "worker:current"
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn log_shell_requires_one_exact_container_even_after_a_rename() {
        let original = named_container('a');
        let mut renamed = original.clone();
        renamed.name = "worker-v2".into();
        let mut stopped = original.clone();
        stopped.state = "exited".into();
        let list = [named_container('b'), renamed.clone()];
        let current = current_log_container(&original, &list).unwrap();
        assert_eq!(current.name, renamed.name);
        assert!(current_log_container(&original, &list[..1]).is_none());
        assert!(current_log_container(&original, &[]).is_none());
        assert!(current_log_container(&original, &[renamed, stopped]).is_none());
    }

    #[test]
    fn retry_log_uses_the_latest_name_and_follow_mode_for_the_same_id() {
        let mut stopped = named_container('a');
        stopped.state = "exited".into();
        let mut running = named_container('a');
        running.name = "renamed".into();
        for (original, latest) in [(&stopped, &running), (&running, &stopped)] {
            let target = retry_log_target(original, std::slice::from_ref(latest));
            assert_eq!(target.identifier(), original.identifier());
            assert_eq!(target.name, latest.name);
            assert_eq!(target.running(), latest.running());
        }
    }

    #[test]
    fn retry_log_keeps_original_when_missing_or_only_name_and_short_id_match() {
        let mut original = named_container('a');
        original.state = "exited".into();
        let replacement = Container::from_snapshot(
            &serde_json::from_value(serde_json::json!({
                "id": format!("{}b", "a".repeat(63)), "name": original.name,
                "state": "running", "image": "worker:current"
            }))
            .unwrap(),
        )
        .unwrap();
        for items in [&[][..], std::slice::from_ref(&replacement)] {
            assert!(current_log_container(&original, items).is_none());
            let target = retry_log_target(&original, items);
            assert_eq!(target.identifier(), original.identifier());
            assert_eq!(target.name, original.name);
            assert_eq!(target.state, original.state);
        }
    }

    #[test]
    fn exit_lists_every_tab_once_and_keeps_guest_and_log_identities() {
        let tabs = [
            Target::Host,
            Target::Shell(named_container('a')),
            Target::Host,
        ];
        let first = Target::Logs(named_container('b'));
        let second = Target::Logs(named_container('c'));
        let entries = exit_targets("VM 110", &tabs, [Some(&first), Some(&second)]);
        let labels = entries
            .iter()
            .map(|t| (t.position.as_str(), t.name.as_str(), t.short_id.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("셸 탭 1", "VM 110", None),
                ("셸 탭 2", "worker", Some("aaaaaaaaaaaa")),
                ("셸 탭 3", "VM 110", None),
                ("로그 1", "worker", Some("bbbbbbbbbbbb")),
                ("로그 2", "worker", Some("cccccccccccc")),
            ]
        );
    }

    #[test]
    fn exit_keeps_the_second_log_number_when_the_first_is_closed() {
        let second = Target::Logs(named_container('d'));
        let entries = exit_targets("LXC 201", [], [None, Some(&second)]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].position, "로그 2");
        assert_eq!(entries[0].short_id.as_deref(), Some("dddddddddddd"));
        assert!(exit_targets("G10", [], [None, None]).is_empty());
    }

    #[test]
    fn only_an_empty_workspace_can_exit_without_review() {
        assert!(exit_summary(0, 0).is_none());
        assert_eq!(exit_summary(0, 1).as_deref(), Some("로그 1개"));
        assert_eq!(exit_summary(1, 0).as_deref(), Some("셸 탭 1개"));
        assert_eq!(
            exit_summary(8, 2).as_deref(),
            Some("셸 탭 8개  ·  로그 2개")
        );
    }

    #[test]
    fn log_toggle_cancels_selection_before_changing_existing_panes() {
        for collapsed in [false, true] {
            for logs in [false, true] {
                assert_eq!(
                    LogAction::for_state(true, logs, collapsed),
                    LogAction::Cancel
                );
            }
            assert_eq!(
                LogAction::for_state(false, false, collapsed),
                LogAction::Pick
            );
        }
        assert_eq!(LogAction::for_state(false, true, false), LogAction::Hide);
        assert_eq!(LogAction::for_state(false, true, true), LogAction::Show);
    }
}
