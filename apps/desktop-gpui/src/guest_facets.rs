//! 서버 목록과 같은 검색어를 사용한다. 별도 필터 사본을 두면 직접 입력과 선택 상태가 어긋난다.
use super::*;
use std::collections::{BTreeMap, HashSet};

const PAGE: usize = 8;

#[derive(Copy, Clone, Default, PartialEq)]
enum Kind {
    #[default]
    Tag,
    Node,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Tag => "tag:",
            Self::Node => "node:",
        }
    }
}

#[derive(Default)]
pub(super) struct Picker {
    kind: Kind,
    page: usize,
}

fn selector(term: &str) -> Option<(Kind, String)> {
    let lower = term.to_lowercase();
    [Kind::Tag, Kind::Node].into_iter().find_map(|kind| {
        lower
            .strip_prefix(kind.prefix())
            .map(|value| (kind, value.to_owned()))
    })
}

fn toggle(query: &str, target: Option<(Kind, &str)>) -> String {
    let mut selected = false;
    let mut terms = Vec::new();
    for term in query.split_whitespace() {
        if let Some((kind, value)) = selector(term) {
            let Some((field, key)) = target else { continue };
            if kind == field && value == key {
                selected = true;
                continue;
            }
            if kind == Kind::Node && field == kind {
                continue;
            }
        }
        terms.push(term.to_owned());
    }
    if let Some((kind, key)) = target
        && !selected
    {
        terms.push(format!("{}{key}", kind.prefix()));
    }
    terms.join(" ")
}

#[derive(Default)]
struct Choice {
    count: usize,
    selected: bool,
}

fn choices(items: &[Item], query: &str, kind: Kind) -> BTreeMap<String, Choice> {
    let mut all = BTreeMap::<String, Choice>::new();
    for item in items {
        let mut seen = HashSet::new();
        let values = match kind {
            Kind::Node => item.guest.node.as_str(),
            Kind::Tag => item.tags.as_deref().unwrap_or_default(),
        };
        for raw in values.split(';') {
            let key = raw.trim().to_lowercase();
            // 한 항목을 누르면 검색 조건도 한 개만 생겨야 한다.
            if !key.is_empty()
                && !key.contains(char::is_whitespace)
                && !key.contains(char::is_control)
                && seen.insert(key.clone())
            {
                all.entry(key).or_default().count += 1;
            }
        }
    }
    // 갱신 중 사라진 조건도 직접 해제할 수 있어야 한다.
    for (field, key) in query.split_whitespace().filter_map(selector) {
        if kind == field && !key.is_empty() {
            all.entry(key).or_default().selected = true;
        }
    }
    all
}

impl Dashboard {
    fn set_facet(&mut self, target: Option<(Kind, &str)>, cx: &mut Context<Self>) {
        self.pve.search.update(cx, |input, cx| {
            if !input.composing() {
                input.set(toggle(&input.text, target), cx);
            }
        });
    }

    pub(super) fn facet_toggle(&self, cx: &Context<Self>) -> Stateful<Div> {
        let open = self.pve.facets.is_some();
        button("guest-facets", "태그·노드", open)
            .px(px(7.))
            .child(icon(
                if open {
                    "M6 15l6-6 6 6"
                } else {
                    "M6 9l6 6 6-6"
                },
                if open { CPU } else { MUTED },
                13.,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pve.facets = (!open).then(Picker::default);
                cx.notify()
            }))
    }
}

impl Picker {
    pub(super) fn view(&self, items: &[Item], query: &str, cx: &Context<Dashboard>) -> Div {
        let kind = self.kind;
        let all = choices(items, query, kind);
        let pages = all.len().div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        let change = |id: &'static str, title, k, p, active| {
            button(id, title, active)
                .h(px(26.))
                .px(px(8.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pve.facets = Some(Picker { kind: k, page: p });
                    cx.notify()
                }))
        };
        let count = query.split_whitespace().filter_map(selector).count();
        let title = row()
            .gap(px(5.))
            .flex_wrap()
            .child(change("by-tags", "태그", Kind::Tag, 0, kind == Kind::Tag))
            .child(change(
                "by-nodes",
                "노드",
                Kind::Node,
                0,
                kind == Kind::Node,
            ))
            .child(label(
                if kind == Kind::Tag {
                    "여러 개 모두 일치  ·  전체 기준"
                } else {
                    "한 곳 선택  ·  전체 기준"
                },
                11.,
                MUTED,
            ))
            .when(count > 0, |r| {
                r.child(
                    button("facet-clear", "태그·노드 해제", false)
                        .h(px(26.))
                        .px(px(6.))
                        .child(label(count.to_string(), 11., CPU))
                        .on_click(cx.listener(|this, _, _, cx| this.set_facet(None, cx))),
                )
            })
            .child(div().ml_auto())
            .when(page > 0, |r| {
                r.child(change("facet-prev", "이전", kind, page - 1, false))
            })
            .when(pages > 1, |r| {
                r.child(label(format!("{} / {pages}", page + 1), 12., MUTED))
            })
            .when(page + 1 < pages, |r| {
                r.child(change("facet-next", "다음", kind, page + 1, false))
            });
        let mut pills = row().flex_wrap().gap(px(5.));
        if all.is_empty() {
            pills = pills.child(label(
                if kind == Kind::Tag {
                    "등록한 태그가 없습니다."
                } else {
                    "표시할 노드가 없습니다."
                },
                12.,
                MUTED,
            ));
        }
        for (value, choice) in all.into_iter().skip(page * PAGE).take(PAGE) {
            let active = choice.selected;
            let tip = format!("{}{}  ·  {}대", kind.prefix(), value, choice.count);
            pills = pills.child(
                row()
                    .id(SharedString::from(format!(
                        "choice-{}-{value}",
                        kind.prefix()
                    )))
                    .max_w(px(150.))
                    .h(px(27.))
                    .px(px(8.))
                    .gap(px(5.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .bg(rgb(if active { BLUE_BG } else { 0xffffff }))
                    .hover(|s| s.bg(rgb(0xe2ebff)))
                    .aria_label(tip.clone())
                    .child(
                        label(value.clone(), 12., if active { CPU } else { INK })
                            .min_w_0()
                            .truncate(),
                    )
                    .child(label(choice.count.to_string(), 11., MUTED).flex_shrink_0())
                    .when(active, |r| r.child(label("×", 12., CPU)))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_facet(Some((kind, &value)), cx)),
                    ),
            );
        }
        col()
            .gap(px(7.))
            .p(px(8.))
            .bg(rgb(0xf5f8fc))
            .rounded(px(8.))
            .child(title)
            .child(pills)
    }
}
