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
            if kind == field && (kind == Kind::Node || value.is_empty()) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inventory() -> Vec<Item> {
        serde_json::from_value(json!([
          {"type":"lxc","vmid":10,"node":"lab","name":"제품","tags":" DEMO;demo;test;;;two terms;","status":"running"},
          {"type":"qemu","vmid":20,"node":"west","name":"웹","tags":"demo;한글","status":"running"},
          {"type":"qemu","vmid":21,"node":"WEST","name":"worker","status":"stopped"}
        ])).unwrap()
    }

    #[test]
    fn counts_once_per_guest_across_case_variants_and_ignores_invalid_terms() {
        let all = inventory();
        let tags = choices(&all, "TAG:Demo", Kind::Tag);
        assert_eq!(tags.len(), 3);
        assert!(tags["demo"].selected);
        assert_eq!(tags["demo"].count, 2);
        assert_eq!(tags["한글"].count, 1);
        let nodes = choices(&all, "node:West", Kind::Node);
        assert_eq!(nodes["west"].count, 2);
        assert!(nodes["west"].selected);
    }

    #[test]
    fn choosing_a_tag_completes_only_incomplete_terms_of_that_kind() {
        let all = inventory();
        let list = GuestList::default();
        assert!(list.select(&all, "tag:").is_empty());
        let q = toggle("tag:", Some((Kind::Tag, "demo")));
        assert_eq!(q, "tag:demo");
        assert_eq!(list.select(&all, &q).len(), 2);
        let q = toggle(
            "웹 TAG:Demo tag: NODE:west Tag: #20",
            Some((Kind::Tag, "한글")),
        );
        assert_eq!(q, "웹 TAG:Demo NODE:west #20 tag:한글");
        assert_eq!(list.select(&all, &q)[0].guest.vmid, 20);
        assert_eq!(toggle("tag:demo Tag:", Some((Kind::Tag, "demo"))), "");
        assert_eq!(
            toggle("tag: node: tag:test", Some((Kind::Node, "lab"))),
            "tag: tag:test node:lab"
        );
        assert_eq!(
            toggle("node: tag:", Some((Kind::Tag, "demo"))),
            "node: tag:demo"
        );
    }

    #[test]
    fn multiple_tags_intersect_and_preserve_other_terms() {
        let set = inventory();
        let list = GuestList::default();
        let query = toggle("  TAG:demo ", Some((Kind::Tag, "한글")));
        assert_eq!(query, "TAG:demo tag:한글");
        let selected = list.select(&set, &query);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].guest.vmid, 20);
        assert_eq!(
            toggle(
                "웹  TAG:Demo  tag:한글 tag:demo #20",
                Some((Kind::Tag, "demo"))
            ),
            "웹 tag:한글 #20"
        );
    }

    #[test]
    fn changing_nodes_removes_old_constraints_without_dropping_tags() {
        let next = toggle("tag:test node:ne node:west #10", Some((Kind::Node, "lab")));
        assert_eq!(next, "tag:test #10 node:lab");
        assert_eq!(
            GuestList::default().select(&inventory(), &next)[0]
                .guest
                .vmid,
            10
        );
        assert_eq!(toggle(&next, Some((Kind::Node, "lab"))), "tag:test #10");
        assert_eq!(toggle(&next, None), "#10");
    }

    #[test]
    fn missing_selectors_are_still_removable_and_never_choose_a_replacement() {
        let query = "웹 TAG:removed NODE:gone";
        let tags = choices(&[], query, Kind::Tag);
        assert_eq!(tags["removed"].count, 0);
        assert!(tags["removed"].selected);
        let set = inventory();
        assert!(GuestList::default().select(&set, query).is_empty());
        assert_eq!(toggle(query, None), "웹");
        assert_eq!(toggle("node: tag: web:static #21", None), "web:static #21");
    }
}
