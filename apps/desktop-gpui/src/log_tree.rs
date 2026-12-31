//! Compose 라벨은 표시용이다. 로그 연결에는 목록에서 선택한 전체 컨테이너 ID를 사용한다.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

const LAYERS: &str = "M2 7l10-5 10 5-10 5z M2 12l10 5 10-5 M2 17l10 5 10-5";
const STORE: &str =
    "M4 5a8 3 0 1 0 16 0 8 3 0 1 0-16 0 M4 5v14a8 3 0 1 0 16 0V5 M4 12a8 3 0 1 0 16 0";
const WEB: &str =
    "M2 12h20 M12 2a10 10 0 1 1 0 20 10 10 0 0 1 0-20 M12 2c-6 5-6 15 0 20 6-5 6-15 0-20";

#[derive(Clone, Eq, Hash, PartialEq, Ord, PartialOrd)]
enum Group {
    Compose(String),
    Running,
    Inactive,
}

impl Group {
    fn of(c: &Container) -> Self {
        if let Some(name) = &c.project {
            Self::Compose(name.clone())
        } else if c.running() {
            Self::Running
        } else {
            Self::Inactive
        }
    }
    fn name(&self) -> &str {
        match self {
            Self::Compose(name) => name,
            Self::Running => "실행 중인 컨테이너",
            Self::Inactive => "정지 및 기타",
        }
    }
}

#[derive(Clone, Copy, Default, Eq, Hash, PartialEq)]
pub(super) enum Scope {
    #[default]
    All,
    Running,
    Other,
    Unhealthy,
}

impl Scope {
    pub(super) const OPTIONS: [Self; 4] = [Self::All, Self::Running, Self::Other, Self::Unhealthy];

    pub(super) fn button(
        self,
        colors: &'static Palette,
        id: impl Into<gpui::ElementId>,
        selected: Self,
    ) -> Stateful<Div> {
        let (title, hint) = match self {
            Self::All => ("전체", "모든 컨테이너"),
            Self::Running => ("실행", "실행 중인 컨테이너"),
            Self::Other => ("그 외", "실행 중이 아닌 컨테이너"),
            Self::Unhealthy => ("검사 실패", "실행 중이지만 상태 검사에 실패한 컨테이너"),
        };
        let active = self == selected;
        action(colors, id, title, active)
            .aria_label(format!(
                "{title}, {hint}{}",
                if active { ", 선택됨" } else { "" }
            ))
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.into())).into())
    }
}

#[derive(Default)]
pub(super) struct Filter {
    pub(super) scope: Scope,
    words: Vec<String>,
    folded: BTreeSet<Group>,
    result_folds: BTreeSet<Group>,
    single_id: Option<String>,
}

#[derive(Eq, Hash, PartialEq)]
struct GroupToggle {
    scope: Scope,
    words: Vec<String>,
    groups: Vec<Group>,
    collapse: bool,
}

// 조건이나 대상이 바뀌면 누르고 있던 버튼의 클릭 상태를 이어받지 않는다.
fn group_key(target: impl Hash) -> usize {
    let mut hasher = DefaultHasher::new();
    target.hash(&mut hasher);
    hasher.finish() as usize
}

impl Filter {
    pub(super) fn active(&self) -> bool {
        self.scope != Scope::All || !self.words.is_empty()
    }

    pub(super) fn change(&mut self, query: &str, scope: Scope) -> bool {
        let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        if self.words == words && self.scope == scope {
            return false;
        }
        self.words = words;
        self.scope = scope;
        self.result_folds.clear();
        self.single_id = None;
        true
    }

    fn change_search(&mut self, query: &str, scope: Scope, items: &[Container]) -> bool {
        if !self.change(query, scope) {
            return false;
        }
        // 목록 갱신으로 한 건만 남거나 같은 이름의 컨테이너가 생겨도 자동 선택하지 않는다.
        self.single_id = self
            .single_visible(items)
            .map(|c| c.identifier().to_owned());
        true
    }

    // 검색 결과에서 접거나 펼친 그룹은 원래 목록의 배치에 영향을 주지 않는다.
    fn folds(&mut self) -> &mut BTreeSet<Group> {
        if self.active() {
            &mut self.result_folds
        } else {
            &mut self.folded
        }
    }

    pub(super) fn matches(&self, c: &Container) -> bool {
        let in_scope = match self.scope {
            Scope::All => true,
            Scope::Running => c.running(),
            Scope::Other => !c.running(),
            Scope::Unhealthy => health_failed(c),
        };
        if !in_scope {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let fields = [
            c.name.as_str(),
            c.project.as_deref().unwrap_or_default(),
            c.image.as_str(),
        ]
        .map(str::to_lowercase);
        self.words.iter().all(|word| {
            fields.iter().any(|field| field.contains(word))
                || (word.len() >= 4
                    && c.identifier()
                        .get(..word.len())
                        .is_some_and(|id| id.eq_ignore_ascii_case(word)))
        })
    }

    fn groups<'a>(&self, items: &'a [Container]) -> BTreeMap<Group, Vec<&'a Container>> {
        let mut groups = BTreeMap::<Group, Vec<_>>::new();
        for c in items.iter().filter(|c| self.matches(c)) {
            groups.entry(Group::of(c)).or_default().push(c);
        }
        groups
    }

    fn closed(&self) -> &BTreeSet<Group> {
        if self.active() {
            &self.result_folds
        } else {
            &self.folded
        }
    }

    fn group_toggle(&self, groups: &BTreeMap<Group, Vec<&Container>>) -> Option<GroupToggle> {
        (groups.len() > 1).then(|| GroupToggle {
            scope: self.scope,
            words: self.words.clone(),
            groups: groups.keys().cloned().collect(),
            collapse: groups.keys().any(|group| !self.closed().contains(group)),
        })
    }

    fn toggle_groups(&mut self, items: &[Container], expected: Option<&GroupToggle>) -> bool {
        let Some(toggle) = self.group_toggle(&self.groups(items)) else {
            return false;
        };
        if expected.is_some_and(|shown| shown != &toggle) {
            return false;
        }
        // 갱신 중 잠시 사라진 그룹의 수동 접힘 상태는 보존한다.
        let folds = self.folds();
        for group in toggle.groups {
            if toggle.collapse {
                folds.insert(group);
            } else {
                folds.remove(&group);
            }
        }
        self.single_id = None;
        true
    }

    fn step<'a>(
        &self,
        items: &'a [Container],
        id: Option<&str>,
        up: bool,
    ) -> Option<&'a Container> {
        let visible = self
            .groups(items)
            .into_iter()
            .filter(|(group, _)| !self.closed().contains(group))
            .flat_map(|(_, members)| members)
            .collect::<Vec<_>>();
        let last = visible.len().checked_sub(1)?;
        let index = match id.and_then(|id| visible.iter().position(|item| item.identifier() == id))
        {
            Some(current) if up => current.saturating_sub(1),
            Some(current) => (current + 1).min(last),
            None if up => last,
            None => 0,
        };
        Some(visible[index])
    }

    fn chosen<'a>(&self, items: &'a [Container], id: Option<&str>) -> Option<&'a Container> {
        // 선택한 대상이 목록에서 사라졌다면 남은 검색 결과를 대신 열지 않는다.
        match id {
            Some(id) => items.iter().find(|c| {
                c.identifier() == id && self.matches(c) && !self.closed().contains(&Group::of(c))
            }),
            None => self.single_visible(items),
        }
    }

    fn enter_target<'a>(
        &self,
        items: &'a [Container],
        cursor: Option<&str>,
    ) -> Option<&'a Container> {
        if cursor.is_some() {
            return self.chosen(items, cursor);
        }
        let id = self.single_id.as_deref()?;
        self.chosen(items, None).filter(|c| c.identifier() == id)
    }

    fn single_visible<'a>(&self, items: &'a [Container]) -> Option<&'a Container> {
        if self.words.is_empty() {
            return None;
        }
        let mut hits = items.iter().filter(|c| self.matches(c));
        let hit = hits.next()?;
        (hits.next().is_none() && !self.result_folds.contains(&Group::of(hit))).then_some(hit)
    }
}

pub(super) struct Tree {
    pub(super) open: bool,
    pub(super) slot: usize,
    pub(super) incoming: Option<Container>,
    // 셸 옆의 선택기는 기존 두 로그와 분할 배치를 바꾸지 않고 대상을 고른다.
    pub(super) picking: Option<usize>,
    search: Entity<Input>,
    filter: Filter,
    scroll: ScrollHandle,
    cursor: Option<String>,
    reveal: std::cell::Cell<bool>,
}

impl Tree {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let search = Input::new(cx, "이름·프로젝트·이미지·ID", "", true);
        cx.observe(&search, |this, field, cx| {
            let tree = &mut this.tree;
            if tree
                .filter
                .change_search(&field.read(cx).text, tree.filter.scope, &this.items)
            {
                tree.clear_cursor();
                tree.scroll.set_offset(Default::default());
                cx.notify();
            }
        })
        .detach();
        Self {
            open: false,
            slot: 0,
            incoming: None,
            picking: None,
            search,
            filter: Filter::default(),
            scroll: ScrollHandle::new(),
            cursor: None,
            reveal: Default::default(),
        }
    }

    pub(super) fn clear_cursor(&mut self) {
        self.cursor = None;
        self.reveal.set(false);
    }

    fn toggle_groups(
        &mut self,
        items: &[Container],
        expected: Option<&GroupToggle>,
        cx: &mut Context<Workspace>,
    ) {
        if self.filter.toggle_groups(items, expected) {
            self.clear_cursor();
            self.scroll.set_offset(Default::default());
            cx.notify();
        }
    }

    fn reset(&mut self, cx: &mut Context<Workspace>) {
        self.clear_cursor();
        self.search
            .update(cx, |field, cx| field.set(String::new(), cx));
        self.filter.change("", Scope::All);
        self.scroll.set_offset(Default::default());
        cx.notify();
    }
}

// 그룹마다 행 수가 다르므로 키로 이동한 한 행의 실제 위치만 확인한다.
fn reveal_cursor(scroll: ScrollHandle) -> impl IntoElement {
    gpui::canvas(
        move |bounds, w, _| {
            let view = scroll.bounds();
            let gap = px(2.);
            let delta = if bounds.top() < view.top() + gap || bounds.size.height > view.size.height
            {
                view.top() + gap - bounds.top()
            } else {
                (view.bottom() - gap - bounds.bottom()).min(px(0.))
            };
            if delta != px(0.) {
                scroll.set_offset(scroll.offset() + gpui::point(px(0.), delta));
                w.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

fn service_icon(c: &Container, colors: &Palette) -> Svg {
    let image = c
        .image
        .rsplit('/')
        .next()
        .unwrap_or("")
        .split([':', '@'])
        .next()
        .unwrap_or("");
    let (shape, color) = match image {
        "postgres" | "mysql" | "mariadb" | "mongo" => (STORE, colors.accent),
        "redis" | "valkey" => (LAYERS, colors.danger),
        "nginx" | "caddy" | "traefik" | "cloudflared" => (WEB, colors.success),
        _ => (BOX, colors.muted),
    };
    icon(shape, color, 16.)
}

// 화면 밖에서 온 요청에는 교체 위치가 없다. 일치하는 전체 ID를 빈 자리보다 먼저 찾는다.
fn external_slot(ids: [Option<&str>; 2], requested: &str) -> Option<usize> {
    ids.iter()
        .position(|&id| id == Some(requested))
        .or_else(|| ids.iter().position(Option::is_none))
}

impl Workspace {
    pub(super) fn open_external_log(
        &mut self,
        target: Container,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.logs.each_ref().map(|pane| {
            pane.as_ref().and_then(|p| match &p.read(cx).target {
                Target::Logs(current) => Some(current.identifier()),
                _ => None,
            })
        });
        if let Some(slot) = external_slot(ids, target.identifier()) {
            self.open_external_log_at(target, slot, w, cx);
        } else {
            self.show_tree(self.tree.slot, w, cx);
            self.tree.incoming = Some(target);
        }
    }

    fn open_external_log_at(
        &mut self,
        target: Container,
        slot: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.watch(target, slot, w, cx);
        self.show_tree(slot, w, cx);
        // 목록을 직접 열 때와 달리 외부에서 지정한 로그가 첫 ⌘F를 받는다.
        if let Some(pane) = &self.logs[slot] {
            w.focus(&pane.read(cx).input_focus(cx), cx);
        }
    }

    fn log_replacement(
        &self,
        target: &Container,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Div {
        let description = |c: &Container| -> SharedString {
            format!("{} · {}\n{}", c.name, container_status(c), c.identifier()).into()
        };
        let identity = |c: &Container| {
            let name: SharedString = c.name.clone().into();
            row()
                .gap(px(7.))
                .child(service_icon(c, colors).flex_shrink_0())
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(label(name, 13., colors.text).truncate())
                        .child(label(
                            format!("{}  ·  {}", &c.identifier()[..12], c.label()),
                            11.,
                            colors.muted,
                        ))
                        .when(health_failed(c), |r| r.child(health_warning(colors))),
                )
        };
        let incoming = description(target);
        let mut list = col()
            .id("log-replacement")
            .overflow_y_scroll()
            .p(px(12.))
            .gap(px(10.))
            .h_full()
            .child(
                row()
                    .justify_between()
                    .child(label("새 로그", 14., colors.text).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        action(colors, "keep-log-pair", "취소  Esc", false)
                            .on_click(cx.listener(|this, _, w, cx| this.select(None, w, cx))),
                    ),
            )
            .child(
                col()
                    .id("incoming-log")
                    .role(gpui::Role::ListItem)
                    .aria_label(incoming.clone())
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(incoming.clone())).into())
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(colors.tint))
                    .child(identity(target)),
            )
            .child(
                label("어느 로그를 교체할까요?", 13., colors.text)
                    .mt(px(6.))
                    .font_weight(FontWeight::SEMIBOLD),
            );
        for (slot, pane) in self.logs.iter().enumerate() {
            let Some(pane) = pane else { continue };
            let Target::Logs(old) = &pane.read(cx).target else {
                continue;
            };
            let title = if slot == 0 {
                "로그 1 교체"
            } else {
                "로그 2 교체"
            };
            let previous = pane.entity_id();
            let next = target.identifier().to_owned();
            // 열린 로그의 접속 당시 상태보다 같은 전체 ID의 최근 조회 결과를 우선한다.
            let old = self
                .items
                .iter()
                .find(|c| c.identifier() == old.identifier())
                .unwrap_or(old);
            let name = description(old);
            list = list.child(
                col()
                    .id(("replace-log", slot))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{title} · {name}"))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(name.clone())).into())
                    .cursor_pointer()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(colors.rule))
                    .bg(rgb(colors.bar))
                    .hover(move |r| r.bg(rgb(colors.hover)))
                    .p(px(10.))
                    .gap(px(7.))
                    .child(label(title, 12., colors.accent).font_weight(FontWeight::SEMIBOLD))
                    .child(identity(old))
                    .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                        if event.click_count() == 1
                            && this.logs[slot]
                                .as_ref()
                                .is_some_and(|p| p.entity_id() == previous)
                            && this
                                .tree
                                .incoming
                                .as_ref()
                                .is_some_and(|c| c.identifier() == next)
                            && let Some(c) = this.tree.incoming.take()
                        {
                            this.open_external_log_at(c, slot, w, cx);
                        }
                    })),
            );
        }
        col()
            .w(px(242.))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(colors.panel))
            .child(list.child(label("선택한 로그 하나만 교체합니다.", 12., colors.muted)))
    }

    pub(super) fn pick_log(&mut self, slot: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            return self.show_tree(slot, w, cx);
        }
        self.pair_query = None;
        self.tree.clear_cursor();
        self.tree.picking = Some(slot);
        w.focus(&self.tree.search.read(cx).focus.clone(), cx);
        cx.notify();
    }

    pub(super) fn log_list_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        if self.tree.incoming.is_some() || (!self.tree.open && self.tree.picking.is_none()) {
            return false;
        }
        let field = self.tree.search.read(cx);
        if self.tree.open
            && self.focus.is_focused(w)
            && k.key == "f"
            && k.modifiers
                == (gpui::Modifiers {
                    platform: true,
                    ..Default::default()
                })
        {
            w.focus(&field.focus.clone(), cx);
            cx.notify();
            return true;
        }
        if !field.focus.is_focused(w) || field.composing() {
            return false;
        }
        let m = k.modifiers;
        if k.key == "g" && m.platform && m.alt && !m.shift && !m.control {
            if !e.is_held {
                self.tree.toggle_groups(&self.items, None, cx);
            }
            return true;
        }
        if m != gpui::Modifiers::default() {
            return false;
        }
        match k.key.as_str() {
            "up" | "down" => {
                let target =
                    self.tree
                        .filter
                        .step(&self.items, self.tree.cursor.as_deref(), k.key == "up");
                self.tree.cursor = target.map(|c| c.identifier().to_owned());
                self.tree.reveal.set(target.is_some());
            }
            "enter" => {
                if !e.is_held
                    && let Some(target) = self
                        .tree
                        .filter
                        .enter_target(&self.items, self.tree.cursor.as_deref())
                {
                    self.choose_log(target.clone(), w, cx);
                }
            }
            "escape" if self.tree.picking.is_some() => self.select(self.active, w, cx),
            "escape" => {
                if self.tree.cursor.is_some() {
                    self.tree.clear_cursor();
                } else if self.tree.filter.active() || !field.text.is_empty() {
                    self.tree.reset(cx);
                } else {
                    w.focus(&self.focus, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn log_slot(&self, c: &Container, cx: &Context<Self>) -> Option<usize> {
        self.logs.iter().position(|pane| {
            pane.as_ref()
                .is_some_and(|p| same_log(&p.read(cx).target, c))
        })
    }

    fn choose_log(&mut self, c: Container, w: &mut Window, cx: &mut Context<Self>) {
        self.tree.clear_cursor();
        let picker = self.tree.picking.take();
        let slot = self.log_slot(&c, cx).or(picker).unwrap_or(self.tree.slot);
        self.watch(c, slot, w, cx);
        if picker.is_some() {
            // 두 셸을 보던 경우에도 탭은 보존하고 현재 셸 옆에 로그를 표시한다.
            self.split = None;
            self.select(self.active, w, cx);
            // select가 셸로 옮긴 포커스를 되돌려 첫 ⌘F와 ⌘W가 선택한 로그에 적용되게 한다.
            if let Some(pane) = &self.logs[slot] {
                w.focus(&pane.read(cx).input_focus(cx), cx);
            }
        } else {
            w.focus(&self.focus, cx);
        }
    }

    pub(super) fn show_tree(&mut self, slot: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.tree.open = true;
        self.tree.slot = slot;
        self.collapsed = false;
        if let Some(target) = &self.logs[slot]
            && let Target::Logs(c) = &target.read(cx).target
            && let Some(found) = self.items.iter().find(|i| i.identifier() == c.identifier())
        {
            self.tree.filter.folds().remove(&Group::of(found));
        }
        self.select(None, w, cx);
    }

    fn log_group_bar(
        &self,
        toggle: GroupToggle,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Div {
        let picker = self.tree.picking;
        let title = if toggle.collapse {
            "모두 접기"
        } else {
            "모두 펼치기"
        };
        let total = toggle.groups.len();
        let hint: SharedString = format!("표시된 그룹 {total}개 {title} · 검색창에서 ⌥⌘G").into();
        let id = ("log-groups", group_key((picker, &toggle)));
        row()
            .flex_shrink_0()
            .px(px(10.))
            .gap(px(6.))
            .child(
                label(format!("그룹 {total}개"), 12., colors.muted)
                    .min_w_0()
                    .truncate(),
            )
            .child(
                action(colors, id, title, false)
                    .ml_auto()
                    .aria_label(hint.clone())
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone())).into())
                    .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.tree.picking == picker
                            && (this.tree.open || picker.is_some())
                            && this.tree.incoming.is_none()
                        {
                            this.tree.toggle_groups(&this.items, Some(&toggle), cx);
                        }
                    })),
            )
    }

    pub(super) fn log_tree(&self, colors: &'static Palette, w: &Window, cx: &Context<Self>) -> Div {
        if let Some(target) = &self.tree.incoming {
            return self.log_replacement(target, colors, cx);
        }
        let picker = self.tree.picking;
        let filter = &self.tree.filter;
        let filtering = filter.active();
        let context = group_key((picker, filter.scope, &filter.words));
        let groups = filter.groups(&self.items);
        let toggle = filter.group_toggle(&groups);
        let count: usize = groups.values().map(Vec::len).sum();
        let folds = filter.closed();
        let field = self.tree.search.read(cx);
        let focused = field.focus.is_focused(w);
        let reveal = self.tree.reveal.take();
        let mut list = col()
            .id("compose-log-tree")
            .track_scroll(&self.tree.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(12.))
            .gap(px(2.));
        for (group, items) in groups {
            let folded = folds.contains(&group);
            let title = group.name().to_owned();
            let name: SharedString = title.clone().into();
            let shape = if matches!(group, Group::Compose(_)) {
                LAYERS
            } else {
                BOX
            };
            list = list.child(
                row()
                    .id(("log-project", group_key((context, &group, folded))))
                    .role(gpui::Role::Button)
                    .aria_label(format!(
                        "{title} 그룹, 컨테이너 {}개, {}",
                        items.len(),
                        if folded { "펼치기" } else { "접기" }
                    ))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(name.clone())).into())
                    .on_mouse_down(gpui::MouseButton::Left, keep_shell_focus)
                    .cursor_pointer()
                    .h(px(33.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .mt(px(4.))
                    .px(px(5.))
                    .gap(px(6.))
                    .hover(move |r| r.bg(rgb(colors.hover)))
                    .child(
                        icon(
                            if folded {
                                "m9 5 7 7-7 7"
                            } else {
                                "m5 9 7 7 7-7"
                            },
                            colors.muted,
                            13.,
                        )
                        .flex_shrink_0(),
                    )
                    .child(icon(shape, colors.muted, 15.).flex_shrink_0())
                    .child(
                        label(title, 13., colors.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .min_w_0(),
                    )
                    .child(label(items.len().to_string(), 12., colors.muted).flex_shrink_0())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let folds = this.tree.filter.folds();
                        if !folds.remove(&group) {
                            folds.insert(group.clone());
                        }
                        cx.notify();
                    })),
            );
            if folded {
                continue;
            }
            let mut branch = col()
                .ml(px(11.))
                .pl(px(6.))
                .gap(px(1.))
                .flex_shrink_0()
                .border_l_1()
                .border_color(rgb(colors.rule));
            for c in items {
                let selected = self.log_slot(c, cx);
                let active = selected == Some(picker.unwrap_or(self.tree.slot));
                let cursor = focused && self.tree.cursor.as_deref() == Some(c.identifier());
                let color = if c.running() {
                    colors.success
                } else if c.state == "restarting" {
                    colors.warning
                } else {
                    colors.muted
                };
                let target = c.identifier().to_owned();
                let detail: SharedString = format!(
                    "{}  ·  {}  ·  {}",
                    c.name,
                    container_status(c),
                    &c.identifier()[..8]
                )
                .into();
                branch = branch.child(
                    row()
                        .id(SharedString::from(format!("tree-{}", c.identifier())))
                        .role(gpui::Role::Button)
                        .aria_label(format!(
                            "{detail} 로그 보기{}",
                            if cursor { ", 키보드 선택" } else { "" }
                        ))
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(detail.clone())).into())
                        .h(px(31.))
                        .rounded(px(6.))
                        .px(px(7.))
                        .gap(px(8.))
                        .cursor_pointer()
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .when(cursor, |r| r.border_color(rgb(colors.accent)))
                        .when(cursor && reveal, |r| {
                            r.relative().child(reveal_cursor(self.tree.scroll.clone()))
                        })
                        .when(active, |r| r.bg(rgb(colors.tint)))
                        .when(!active, |r| r.hover(move |s| s.bg(rgb(colors.hover))))
                        .child(
                            div()
                                .relative()
                                .size(px(17.))
                                .flex_shrink_0()
                                .child(service_icon(c, colors))
                                .child(
                                    dot(color)
                                        .absolute()
                                        .bottom(px(-1.))
                                        .right(px(-2.))
                                        .border_1()
                                        .border_color(rgb(colors.panel)),
                                ),
                        )
                        .child(
                            label(
                                c.name.clone(),
                                12.5,
                                if active { colors.accent } else { colors.output },
                            )
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                        )
                        .when(health_failed(c), |r| r.child(health_warning(colors)))
                        .when_some(selected, |r, slot| {
                            r.child(label((slot + 1).to_string(), 11., colors.accent))
                        })
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(current) =
                                this.tree.filter.chosen(&this.items, Some(&target))
                            {
                                this.choose_log(current.clone(), w, cx);
                            }
                        })),
                );
            }
            list = list.child(branch);
        }
        let hint = if !focused {
            if picker.is_none() && self.focus.is_focused(w) {
                "목록 검색  ⌘F".to_owned()
            } else {
                "검색창에서 ↑↓ 이동".to_owned()
            }
        } else if field.composing() {
            "검색어 입력 중".to_owned()
        } else if toggle.as_ref().is_some_and(|action| !action.collapse) {
            "⌥⌘G  모두 펼치기".to_owned()
        } else if let Some(target) = filter.enter_target(&self.items, self.tree.cursor.as_deref()) {
            if self.tree.cursor.is_some() {
                format!("↑↓  Enter 열기   ·   {:.12}", target.identifier())
            } else {
                "Enter로 열기".to_owned()
            }
        } else if self.tree.cursor.is_some() {
            "↑↓ 다시 선택".to_owned()
        } else if count == 0 {
            "검색 조건 변경".to_owned()
        } else {
            "↑↓ 컨테이너 선택".to_owned()
        };
        col()
            .when(picker.is_none(), |v| v.w(px(242.)))
            .when(picker.is_some(), |v| {
                v.w(relative(0.42))
                    .border_l_1()
                    .border_color(rgb(colors.rule))
            })
            .flex_shrink_0()
            .h_full()
            .bg(rgb(colors.panel))
            .child(
                row()
                    .h(px(42.))
                    .flex_shrink_0()
                    .gap(px(8.))
                    .px(px(11.))
                    .bg(rgb(colors.bar))
                    .child(
                        label(
                            match picker {
                                Some(slot) if self.logs[slot].is_some() => {
                                    format!("로그 {} 교체", slot + 1)
                                }
                                Some(_) if self.logs.iter().any(Option::is_some) => {
                                    "비교할 로그".into()
                                }
                                Some(_) => "로그 선택".into(),
                                None => self.endpoint.label(),
                            },
                            14.,
                            colors.text,
                        )
                        .font_weight(FontWeight::BOLD)
                        .min_w_0()
                        .truncate(),
                    )
                    .child(
                        label(
                            if filtering {
                                format!("{count} / {}개", self.items.len())
                            } else {
                                format!("{count}개")
                            },
                            12.,
                            colors.muted,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        action(
                            colors,
                            "log-refresh",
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
            .child(
                row()
                    .mx(px(10.))
                    .mt(px(10.))
                    .px(px(8.))
                    .gap(px(6.))
                    .h(px(32.))
                    .flex_shrink_0()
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
                    .child(div().flex_1().min_w_0().child(self.tree.search.clone())),
            )
            .child(
                row()
                    .px(px(10.))
                    .mt(px(7.))
                    .gap(px(3.))
                    .flex_wrap()
                    .flex_shrink_0()
                    .children(
                        // 242px 목록에 초기화까지 담고 더 좁은 선택기에서는 줄바꿈한다.
                        Scope::OPTIONS.into_iter().enumerate().map(|(i, scope)| {
                            scope
                                .button(colors, ("log-scope", i), filter.scope)
                                .px(px(4.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let tree = &mut this.tree;
                                    if tree.filter.change_search(
                                        &tree.search.read(cx).text,
                                        scope,
                                        &this.items,
                                    ) {
                                        tree.clear_cursor();
                                        tree.scroll.set_offset(Default::default());
                                        cx.notify();
                                    }
                                }))
                        }),
                    )
                    .when(filtering, |r| {
                        r.child(
                            action(colors, "clear-log-filter", "초기화", false)
                                .px(px(4.))
                                .ml_auto()
                                .on_click(cx.listener(|this, _, _, cx| this.tree.reset(cx))),
                        )
                    }),
            )
            .when(picker.is_none(), |v| {
                if let Some(field) = &self.pair_query {
                    return v.child(self.pair_bar(field, colors, cx));
                }
                v.child(
                    row()
                        .gap(px(6.))
                        .px(px(10.))
                        .py(px(9.))
                        .flex_shrink_0()
                        .children(
                            [
                                (
                                    0,
                                    if self.logs[0].is_none() && self.logs[1].is_some() {
                                        "＋ 비교"
                                    } else {
                                        "로그 1"
                                    },
                                ),
                                (
                                    1,
                                    if self.logs[1].is_some() {
                                        "로그 2"
                                    } else {
                                        "＋ 비교"
                                    },
                                ),
                            ]
                            .into_iter()
                            .map(|(i, title)| {
                                action(colors, ("choose-log-slot", i), title, self.tree.slot == i)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.tree.clear_cursor();
                                        this.tree.slot = i;
                                        w.focus(&this.focus, cx);
                                        cx.notify();
                                    }))
                            }),
                        )
                        .when(self.can_search_pair(), |r| {
                            r.child(self.pair_button(colors, cx).ml_auto())
                        }),
                )
            })
            .when(
                picker.is_none() && self.logs.iter().all(Option::is_some),
                |v| v.child(self.log_layout.comparison_controls(colors, cx)),
            )
            .when(picker.is_some(), |v| {
                v.child(div().h(px(8.)).flex_shrink_0())
            })
            .when_some(toggle, |v, toggle| {
                v.child(self.log_group_bar(toggle, colors, cx))
            })
            .when_some(self.error, |r, error| {
                r.child(label(error, 12., colors.warning).p(px(10.)))
            })
            .when(
                self.error.is_none() && !self.busy && self.items.is_empty(),
                |r| r.child(label("표시할 컨테이너가 없습니다.", 12., colors.muted).p(px(10.))),
            )
            .when(
                self.error.is_none() && !self.busy && !self.items.is_empty() && count == 0,
                |r| {
                    r.child(label("조건에 맞는 컨테이너가 없습니다.", 12., colors.muted).p(px(10.)))
                },
            )
            .child(list)
            .when(picker.is_none(), |v| {
                v.child(
                    row()
                        .h(px(28.))
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(rgb(colors.rule))
                        .px(px(12.))
                        .child(label(hint.clone(), 11.5, colors.muted).truncate()),
                )
            })
            .when(picker.is_some(), |v| {
                v.child(
                    row()
                        .h(px(43.))
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(rgb(colors.rule))
                        .px(px(10.))
                        .gap(px(6.))
                        .child(label(hint, 12., colors.muted).min_w_0().truncate())
                        .child(
                            action(colors, "cancel-log-pick", "취소  Esc", false)
                                .ml_auto()
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.select(this.active, w, cx)),
                                ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returning_to_an_open_log_takes_priority_over_a_free_panel() {
        assert_eq!(external_slot([None, Some("web")], "web"), Some(1));
        assert_eq!(external_slot([Some("api"), None], "worker"), Some(1));
        assert_eq!(external_slot([None, None], "api"), Some(0));
    }

    #[test]
    fn a_shared_id_prefix_does_not_authorize_replacing_an_open_log() {
        let first = "a".repeat(64);
        let other = "b".repeat(64);
        let replacement = format!("{}c", &first[..63]);
        let panels = [Some(first.as_str()), Some(other.as_str())];
        assert_eq!(external_slot(panels, &first), Some(0));
        assert_eq!(external_slot(panels, &other), Some(1));
        assert_eq!(external_slot(panels, &replacement), None);
    }

    fn container(name: &str, project: Option<&str>, image: &str, state: &str) -> Container {
        let snapshot = serde_json::from_value(serde_json::json!({
            "id": "a".repeat(64), "name": name, "image": image, "state": state,
        }))
        .unwrap();
        let mut c = Container::from_snapshot(&snapshot).unwrap();
        c.project = project.map(str::to_owned);
        c
    }

    #[test]
    fn renaming_keeps_the_active_log_but_changing_follow_mode_reopens_it() {
        let current = Target::Logs(container("api", None, "", "running"));
        let mut renamed = container("api-new", Some("shop"), "api:1", "running");
        assert!(same_log(&current, &renamed));
        assert!(keep_log(&current, &renamed, true));
        assert!(!keep_log(&current, &renamed, false));

        renamed.state = "exited".into();
        assert!(same_log(&current, &renamed));
        assert!(!keep_log(&current, &renamed, true));
        let history = Target::Logs(renamed.clone());
        renamed.state = "running".into();
        assert!(!keep_log(&history, &renamed, true));
    }

    #[test]
    fn neither_a_recreated_container_nor_a_shell_can_reuse_the_log() {
        let original = container("api", None, "api:1", "running");
        let snap = serde_json::from_value(serde_json::json!({
            "id": format!("{}b", "a".repeat(63)), "name":"api","image":"api:1","state":"running"
        }))
        .unwrap();
        let replacement = Container::from_snapshot(&snap).unwrap();
        let log = Target::Logs(original.clone());
        assert!(!same_log(&log, &replacement));
        assert!(!keep_log(&log, &replacement, true));
        assert!(!same_log(&Target::Shell(original.clone()), &original));
        assert!(!keep_log(&Target::Host, &original, true));
    }

    fn row_with_id(id: u32, name: &str, project: Option<&str>, state: &str) -> Container {
        let snapshot = serde_json::from_value(serde_json::json!({
            "id": format!("{id:064x}"), "name":name,"image":"redis","state":state
        }))
        .unwrap();
        let mut c = Container::from_snapshot(&snapshot).unwrap();
        c.project = project.map(str::to_owned);
        c
    }

    #[test]
    fn keyboard_follows_the_visible_group_order_and_stops_at_either_end() {
        let mut filter = Filter::default();
        let items = [
            row_with_id(1, "db", None, "running"),
            row_with_id(2, "jobs", Some("beta"), "running"),
            row_with_id(3, "api", Some("alpha"), "running"),
            row_with_id(4, "old", None, "exited"),
        ];
        let step = |f: &Filter, from: Option<usize>, up: bool| {
            f.step(&items, from.map(|i| items[i].identifier()), up)
                .map(|c| c.name.as_str())
        };
        assert_eq!(step(&filter, None, false), Some("api"));
        assert_eq!(step(&filter, Some(2), true), Some("api"));
        assert_eq!(step(&filter, Some(2), false), Some("jobs"));
        assert_eq!(step(&filter, None, true), Some("old"));
        assert_eq!(step(&filter, Some(3), false), Some("old"));
        filter.folds().insert(Group::of(&items[1]));
        assert_eq!(step(&filter, Some(2), false), Some("db"));
        assert_eq!(step(&filter, Some(0), true), Some("api"));
        assert!(filter.chosen(&items, Some(items[1].identifier())).is_none());
        filter.change("not-found", Scope::All);
        assert_eq!(step(&filter, None, false), None);
        assert_eq!(step(&filter, None, true), None);
    }

    #[test]
    fn enter_keeps_the_only_result_bound_to_the_full_id_seen_at_input() {
        let mut filter = Filter::default();
        let original = [row_with_id(1, "web", Some("shop"), "running")];
        let replacement = [row_with_id(2, "web", Some("shop"), "running")];
        let id = replacement[0].identifier();
        let both = [original[0].clone(), replacement[0].clone()];

        assert!(filter.change_search("web", Scope::All, &original));
        assert!(filter.enter_target(&original, None).is_some());
        assert!(filter.enter_target(&both, None).is_none());
        assert!(!filter.change_search(" WEB ", Scope::All, &replacement));
        assert!(filter.enter_target(&replacement, None).is_none());
        assert!(filter.enter_target(&replacement, Some(id)).is_some());

        assert!(filter.change_search("web", Scope::Running, &replacement));
        assert!(filter.enter_target(&replacement, None).is_some());
        filter.folds().insert(Group::of(&replacement[0]));
        assert!(filter.enter_target(&replacement, None).is_none());
        assert!(filter.enter_target(&replacement, Some(id)).is_none());
        assert!(filter.change("", Scope::All));
        assert!(filter.enter_target(&replacement, None).is_none());
    }

    #[test]
    fn refresh_cannot_auto_select_a_log_that_was_not_the_only_match() {
        let items = [
            row_with_id(1, "web", Some("shop"), "running"),
            row_with_id(2, "web2", Some("shop"), "running"),
        ];
        for before in [&items[..0], &items[..]] {
            let mut filter = Filter::default();
            filter.change_search("web", Scope::All, before);
            let current = &items[1..];
            assert!(filter.enter_target(current, None).is_none());
            let chosen = filter.step(current, None, false).unwrap();
            assert_eq!(
                filter
                    .enter_target(current, Some(chosen.identifier()))
                    .unwrap()
                    .identifier(),
                items[1].identifier()
            );
            filter.change_search("web2", Scope::All, current);
            assert!(filter.enter_target(current, None).is_some());
        }
    }

    #[test]
    fn explicit_choice_does_not_fall_back_to_a_sole_replacement_or_a_hidden_match() {
        let mut filter = Filter::default();
        filter.change("web", Scope::Running);
        let before = row_with_id(1, "web", Some("shop"), "running");
        let items = [row_with_id(2, "web", Some("shop"), "running")];
        assert!(filter.chosen(&items, None).is_some());
        assert!(filter.chosen(&items, Some(before.identifier())).is_none());
        assert!(filter.chosen(&items, Some(items[0].identifier())).is_some());
        filter.folds().insert(Group::of(&items[0]));
        assert!(filter.chosen(&items, Some(items[0].identifier())).is_none());
        assert!(filter.step(&items, None, true).is_none());
        filter.change("web", Scope::Other);
        assert!(filter.chosen(&items, Some(items[0].identifier())).is_none());
    }

    #[test]
    fn id_search_requires_four_leading_digits_and_combines_with_the_other_fields() {
        let mut filter = Filter::default();
        let snap = serde_json::from_value(serde_json::json!({
            "id": format!("aBcd5678{}", "0".repeat(56)),
            "name":"api-1","image":"nginx:1","state":"running",
        }))
        .unwrap();
        let mut item = Container::from_snapshot(&snap).unwrap();
        item.project = Some("store".into());
        for word in [
            "abc",
            "5678",
            "abcd567899",
            "abcd store php",
            "not-a-prefix",
        ] {
            filter.change(word, Scope::All);
            assert!(!filter.matches(&item), "{word}");
        }
        filter.change("ABCD56  Api   STORE  Nginx", Scope::Running);
        assert!(filter.matches(&item));
        item.state = "exited".into();
        assert!(!filter.matches(&item));
        filter.change(item.identifier(), Scope::Other);
        assert!(filter.matches(&item));
    }

    #[test]
    fn shared_id_prefix_or_name_cannot_select_a_container_implicitly() {
        let one = container("aabb-worker", None, "app:1", "running");
        let snap = serde_json::from_value(serde_json::json!({
            "id":format!("aabb{}", "1".repeat(60)),
            "name":"worker","image":"app:1","state":"running"
        }))
        .unwrap();
        let two = Container::from_snapshot(&snap).unwrap();
        let items = [one, two];
        let mut filter = Filter::default();
        filter.change("aabb", Scope::All);
        assert!(filter.single_visible(&items).is_none());
        filter.change("aabb1", Scope::All);
        assert_eq!(
            filter.single_visible(&items).unwrap().identifier(),
            items[1].identifier()
        );
        filter.change("aab", Scope::All);
        assert_eq!(
            filter.single_visible(&items).unwrap().identifier(),
            items[0].identifier()
        );
    }

    #[test]
    fn picker_enter_requires_one_visible_search_hit() {
        let items = [
            container("worker", Some("shop"), "api:1", "running"),
            container("worker-old", Some("shop"), "api:1", "exited"),
        ];
        let mut filter = Filter::default();
        assert!(filter.single_visible(&items[..1]).is_none());
        filter.change("  ", Scope::Running);
        assert!(filter.single_visible(&items).is_none());
        filter.change("worker", Scope::All);
        assert!(filter.single_visible(&items).is_none());
        filter.change("api:2", Scope::All);
        assert!(filter.single_visible(&items).is_none());
        filter.change("SHOP  Worker", Scope::Running);
        assert_eq!(filter.single_visible(&items).unwrap().name, "worker");
        filter.folds().insert(Group::of(&items[0]));
        assert!(filter.single_visible(&items).is_none());
        filter.change("worker", Scope::Other);
        assert_eq!(filter.single_visible(&items).unwrap().name, "worker-old");
    }

    #[test]
    fn folding_one_match_never_makes_a_different_log_the_only_choice() {
        let items = [
            container("api", Some("shop"), "api:1", "running"),
            container("api", Some("staging"), "api:1", "running"),
        ];
        let mut filter = Filter::default();
        filter.change("api", Scope::All);
        filter.folds().insert(Group::of(&items[0]));
        assert!(filter.single_visible(&items).is_none());
    }

    #[test]
    fn all_search_terms_must_match_the_same_container_across_fields() {
        let items = [
            container("Cache-1", Some("SHOP"), "redis:7", "running"),
            container("Cache-2", Some("shop"), "valkey:8", "running"),
            container("Cache-3", None, "redis:7", "running"),
        ];
        let mut filter = Filter::default();
        filter.change("  shop  REDIS:7\tcaChe ", Scope::All);
        let groups = filter.groups(&items);
        assert_eq!(groups.len(), 1);
        let hits = &groups[&Group::Compose("SHOP".into())];
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Cache-1");
        filter.change("redis cache-2", Scope::All);
        assert!(filter.groups(&items).is_empty());
    }

    #[test]
    fn status_filter_preserves_the_query_and_counts_only_visible_members() {
        let items = [
            container("api", Some("web"), "app", "running"),
            container("old-api", Some("web"), "app", "exited"),
            container("api-worker", None, "app", "restarting"),
            container("api-batch", None, "app", "paused"),
            container("other", None, "app", "running"),
        ];
        let mut filter = Filter::default();
        let project = Group::Compose("web".into());
        filter.change("api", Scope::Running);
        let groups = filter.groups(&items);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[&project][0].name, "api");
        filter.change("api", Scope::Other);
        let groups = filter.groups(&items);
        assert_eq!(groups[&project].len(), 1);
        assert_eq!(groups[&project][0].name, "old-api");
        assert_eq!(groups[&Group::Inactive].len(), 2);
        filter.change("api", Scope::All);
        let groups = filter.groups(&items);
        assert_eq!(groups[&project].len(), 2);
        assert!(!groups.contains_key(&Group::Running));
        filter.change("   ", Scope::Running);
        assert_eq!(filter.groups(&items)[&Group::Running][0].name, "other");
    }

    #[test]
    fn health_failure_is_a_subset_of_running_and_never_changes_log_follow_mode() {
        use ssh::Health;
        let mut failed = container("api", Some("shop"), "demo", "running");
        failed.health = Some(Health::Unhealthy);
        let target = Target::Logs(failed.clone());
        let mut filter = Filter::default();
        for (state, health, expected) in [
            ("running", Some(Health::Unhealthy), true),
            ("running", Some(Health::Starting), false),
            ("running", Some(Health::Healthy), false),
            ("running", None, false),
            ("restarting", Some(Health::Unhealthy), false),
            ("exited", Some(Health::Unhealthy), false),
            ("paused", Some(Health::Unhealthy), false),
        ] {
            let mut next = failed.clone();
            next.state = state.into();
            next.health = health;
            filter.change("", Scope::Unhealthy);
            assert_eq!(filter.matches(&next), expected);
            assert_eq!(container_status(&next).contains("검사 실패"), expected);
            filter.change("", Scope::Running);
            assert_eq!(filter.matches(&next), next.running());
            filter.change("", Scope::Other);
            assert_eq!(filter.matches(&next), !next.running());
            assert_eq!(keep_log(&target, &next, true), next.running());
        }
    }

    #[test]
    fn health_filter_combines_project_and_image_without_retargeting_a_recovered_row() {
        let item = |id: &str, name: &str, project: &str| {
            let snapshot = serde_json::from_value(serde_json::json!({
                "id":id.repeat(64),"name":name,"image":"registry/demo:1",
                "state":"running", "health":"unhealthy"
            }))
            .unwrap();
            let mut c = Container::from_snapshot(&snapshot).unwrap();
            c.project = Some(project.into());
            c
        };
        let mut items = [
            item("a", "api", "shop"),
            item("b", "worker", "shop"),
            item("c", "api-dev", "dev"),
        ];
        let mut filter = Filter::default();
        filter.change("SHOP demo:1", Scope::Unhealthy);
        let group = Group::Compose("shop".into());
        assert_eq!(filter.groups(&items)[&group].len(), 2);
        let cursor = filter
            .step(&items, None, false)
            .unwrap()
            .identifier()
            .to_owned();
        assert_eq!(cursor, "a".repeat(64));
        items[0].health = Some(ssh::Health::Healthy);
        assert_eq!(filter.groups(&items)[&group][0].name, "worker");
        assert!(filter.chosen(&items, Some(&cursor)).is_none());
        filter.folds().insert(group);
        assert!(filter.step(&items, None, false).is_none());
        filter.change("", Scope::All);
        assert_eq!(filter.groups(&items).len(), 2);
        assert!(filter.closed().is_empty());
    }

    #[test]
    fn filtering_temporarily_expands_groups_and_restores_manual_folds() {
        let mut filter = Filter::default();
        filter.folds().insert(Group::Running);
        assert!(filter.change("cache", Scope::All));
        assert!(filter.folds().is_empty());
        filter.folds().insert(Group::Inactive);
        assert!(!filter.change(" CACHE ", Scope::All));
        assert!(filter.folds().contains(&Group::Inactive));
        assert!(filter.change("cache", Scope::Other));
        assert!(filter.folds().is_empty());
        filter.change("", Scope::All);
        assert!(!filter.active());
        assert_eq!(filter.folds().len(), 1);
        assert!(filter.folds().contains(&Group::Running));
    }

    #[test]
    fn expanding_search_results_preserves_missing_groups_and_the_unfiltered_layout() {
        let items = [
            row_with_id(1, "api", Some("shop"), "running"),
            row_with_id(2, "api-dev", Some("dev"), "running"),
            row_with_id(3, "api-local", None, "running"),
            row_with_id(4, "api-old", None, "exited"),
            row_with_id(5, "worker", Some("batch"), "running"),
        ];
        let mut filter = Filter::default();
        filter.folds().insert(Group::of(&items[0]));
        filter.change_search("api", Scope::Running, &items);
        assert!(filter.toggle_groups(&items, None));
        assert_eq!(filter.closed().len(), 3);
        assert!(filter.step(&items, None, false).is_none());

        assert!(filter.toggle_groups(&items[..2], None));
        assert_eq!(filter.closed().len(), 1);
        assert!(filter.closed().contains(&Group::Running));
        assert!(filter.chosen(&items, Some(items[2].identifier())).is_none());
        filter.change("", Scope::All);
        assert_eq!(filter.closed().len(), 1);
        assert!(filter.closed().contains(&Group::of(&items[0])));
    }

    #[test]
    fn group_action_requires_the_same_filter_and_at_least_two_matching_groups() {
        let items = [
            row_with_id(1, "api", Some("shop"), "running"),
            row_with_id(2, "api-web", Some("shop"), "running"),
            row_with_id(3, "api-dev", Some("dev"), "running"),
            row_with_id(4, "api-test", Some("test"), "running"),
        ];
        let mut filter = Filter::default();
        assert!(!filter.toggle_groups(&[], None));
        assert!(!filter.toggle_groups(&items[..2], None));
        let shown = filter.group_toggle(&filter.groups(&items[..3])).unwrap();
        assert!(!filter.toggle_groups(&items[2..], Some(&shown)));
        filter.change("api", Scope::All);
        assert!(!filter.toggle_groups(&items[..3], Some(&shown)));
        filter.change("", Scope::Running);
        assert!(!filter.toggle_groups(&items[..3], Some(&shown)));
        assert!(filter.closed().is_empty());

        filter.change("", Scope::All);
        filter.folds().insert(Group::of(&items[0]));
        assert!(filter.toggle_groups(&items[..3], Some(&shown)));
        assert!(!filter.toggle_groups(&items[..3], Some(&shown)));
        assert!(filter.step(&items[..3], None, true).is_none());
    }

    #[test]
    fn folding_a_refreshed_search_retires_the_original_enter_target() {
        let items = [
            row_with_id(1, "api", Some("shop"), "running"),
            row_with_id(2, "api-dev", Some("dev"), "running"),
        ];
        let mut filter = Filter::default();
        let original = &items[..1];
        filter.change_search("api", Scope::All, original);
        assert!(filter.enter_target(original, None).is_some());
        assert!(filter.toggle_groups(&items, None));
        let id = items[0].identifier();
        assert!(filter.enter_target(&items, Some(id)).is_none());
        assert!(filter.toggle_groups(&items, None));
        assert!(filter.enter_target(original, None).is_none());
        assert!(filter.enter_target(original, Some(id)).is_some());
    }
}
