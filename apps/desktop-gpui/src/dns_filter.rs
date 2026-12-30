//! Cloudflare에서 받은 한 페이지에서만 검색한다. 쓰기 작업에는 원래 행을 넘긴다.
use super::*;
use crate::cloudflare::TYPES;

#[derive(Default)]
struct Filter {
    exact: bool,
    kind: Option<&'static str>,
    proxy: Option<bool>,
}

pub(super) struct Search {
    input: Entity<Input>,
    filter: Filter,
    selected: Option<String>,
    reveal: std::cell::Cell<bool>,
}

pub(super) struct SelectedRow {
    pub(super) index: usize,
    ordinal: usize,
    title: String,
}

// 같은 행에 새 레코드가 들어오더라도 방금 보던 항목이 아니면 열지 않는다.
fn position(rows: &[(usize, &str)], selected: Option<&str>) -> Option<usize> {
    let id = selected.filter(|s| !s.trim().is_empty())?;
    let mut found = rows.iter().enumerate().filter(|(_, row)| row.1 == id);
    let (index, _) = found.next()?;
    found.next().is_none().then_some(index)
}

fn selected_result(state: &State, rows: &[(usize, &str)], id: &str) -> Option<SelectedRow> {
    let i = position(rows, Some(id))?;
    let index = rows[i].0;
    let title = if state.zone.is_some() {
        let fields = &state.records.as_ref()?.items.get(index)?.fields;
        format!("{}  {}", fields.kind, fields.name)
    } else {
        state.zones.as_ref()?.items.get(index)?.name.clone()
    };
    Some(SelectedRow {
        index,
        ordinal: i + 1,
        title,
    })
}

fn step(rows: &[(usize, &str)], selected: Option<&str>, up: bool) -> Option<String> {
    let current = position(rows, selected);
    let unique = |i: &usize| position(rows, Some(rows[*i].1)).is_some();
    let next = if up {
        (0..current.unwrap_or(rows.len())).rev().find(unique)
    } else {
        (current.map_or(0, |i| i + 1)..rows.len()).find(unique)
    };
    next.or(current).map(|i| rows[i].1.to_string())
}

fn matches_zone(query: &str, zone: &Zone) -> bool {
    let account = zone
        .account
        .as_ref()
        .and_then(|a| a.name.as_deref())
        .unwrap_or_default();
    let status = if zone.status == "active" {
        "active 활성"
    } else {
        &zone.status
    };
    let public = format!("{} {account} {status}", zone.name).to_lowercase();
    query
        .split_whitespace()
        .all(|word| public.contains(&word.to_lowercase()))
}

fn matches_exact_name(query: &str, zone: &Zone, name: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    if query.contains(char::is_whitespace) {
        return false;
    }
    let name = name.strip_suffix('.').unwrap_or(name);
    if query == "@" {
        return name.eq_ignore_ascii_case(&zone.name);
    }

    // 레코드 입력과 마찬가지로 끝에 점이 붙은 주소에는 현재 도메인을 덧붙이지 않는다.
    let query = query.to_ascii_lowercase();
    let host = query.strip_suffix('.').unwrap_or(&query);
    let suffix = format!(".{}", zone.name.to_ascii_lowercase());
    if host.eq_ignore_ascii_case(&zone.name) || host.ends_with(&suffix) {
        name.eq_ignore_ascii_case(host)
    } else {
        !query.ends_with('.') && name.eq_ignore_ascii_case(&format!("{query}{suffix}"))
    }
}

impl Filter {
    fn matches(&self, query: &str, zone: &Zone, record: &Record) -> bool {
        let f = &record.fields;
        let kind = if TYPES.contains(&f.kind.as_str()) {
            f.kind.as_str()
        } else {
            "기타"
        };
        self.kind.is_none_or(|k| k == kind)
            && self.proxy.is_none_or(|p| p == f.proxied.unwrap_or(false))
            && if self.exact {
                matches_exact_name(query, zone, &f.name)
            } else {
                query.split_whitespace().all(|word| {
                    if word == "@" {
                        return f.name.eq_ignore_ascii_case(&zone.name);
                    }
                    f.name
                        .to_ascii_lowercase()
                        .contains(&word.to_ascii_lowercase())
                })
            }
    }
}

impl Search {
    pub(super) fn for_page(mut self, w: &mut Window, cx: &mut Context<Dashboard>) -> Self {
        self.selected = None;
        self.reveal.set(false);
        w.focus(&self.input.read(cx).focus.clone(), cx);
        self
    }

    fn rows<'a>(&self, state: &'a State, cx: &Context<Dashboard>) -> Vec<(usize, &'a str)> {
        if let Some(zone) = &state.zone {
            state
                .records
                .iter()
                .flat_map(|l| l.items.iter().enumerate())
                .filter(|(_, r)| self.record(zone, r, cx))
                .map(|(i, r)| (i, r.id.as_str()))
                .collect()
        } else {
            state
                .zones
                .iter()
                .flat_map(|l| l.items.iter().enumerate())
                .filter(|(_, z)| self.zone(z, cx))
                .map(|(i, z)| (i, z.id.as_str()))
                .collect()
        }
    }

    pub(super) fn selected_row(
        &self,
        state: &State,
        cx: &Context<Dashboard>,
    ) -> Option<SelectedRow> {
        let id = self.selected.as_deref()?;
        selected_result(state, &self.rows(state, cx), id)
    }

    pub(super) fn record(&self, zone: &Zone, r: &Record, cx: &Context<Dashboard>) -> bool {
        self.filter.matches(&self.input.read(cx).text, zone, r)
    }

    pub(super) fn zone(&self, zone: &Zone, cx: &Context<Dashboard>) -> bool {
        matches_zone(&self.input.read(cx).text, zone)
    }
}

impl State {
    pub(super) fn result_row(&self, selected: bool) -> Div {
        let reveal = selected && self.search.as_ref().is_some_and(|s| s.reveal.take());
        row()
            .when(self.search.is_some(), |r| r.px(px(8.)).pb(px(8.)))
            .when(selected, |r| r.rounded(px(7.)).bg(rgb(BLUE_BG)))
            .when(reveal, |r| {
                let scroll = self.scroll.clone();
                r.relative().child(
                    gpui::canvas(
                        move |bounds, w, _| {
                            let view = scroll.bounds();
                            let shift = (view.top() - bounds.top()).max(px(0.))
                                + (view.bottom() - bounds.bottom()).min(px(0.));
                            if shift != px(0.) {
                                scroll.set_offset(scroll.offset() + gpui::point(px(0.), shift));
                                w.refresh();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
    }
}

impl Dashboard {
    fn dns_query_changed(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.cloud.search.as_ref() else {
            return;
        };
        self.cloud.scroll.set_offset(Default::default());
        let input = s.input.read(cx);
        let rows = s.rows(&self.cloud, cx);
        let only = match rows.as_slice() {
            [(_, id)]
                if !id.trim().is_empty()
                    && !input.composing()
                    && (!input.text.trim().is_empty()
                        || s.filter.kind.is_some()
                        || s.filter.proxy.is_some()) =>
            {
                Some(id.to_string())
            }
            _ => None,
        };
        if let Some(search) = self.cloud.search.as_mut() {
            search.selected = only;
            search.reveal.set(false);
        }
        cx.notify();
    }

    pub(in crate::dashboard) fn return_to_dns_search(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.page != Page::Dns
            || self.cloud.records.is_none()
            || self.cloud.tunnels.zone.is_some()
        {
            return false;
        }
        let Some(search) = self.cloud.search.as_mut() else {
            return false;
        };
        search.selected = Some(id.to_string());
        search.reveal.set(true);
        w.focus(&search.input.read(cx).focus.clone(), cx);
        true
    }

    fn open_dns_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.cloud.search.is_none() {
            let hint = if self.cloud.zone.is_some() {
                "레코드 이름 검색  ·  @ 루트 도메인"
            } else {
                "도메인, 계정 이름, 상태 검색"
            };
            let input = Input::new(cx, hint, "", false);
            cx.observe(&input, |this, input, cx| {
                if this.cloud.search.as_ref().is_some_and(|s| s.input == input) {
                    this.dns_query_changed(cx);
                }
            })
            .detach();
            self.cloud.search = Some(Search {
                input,
                filter: Filter::default(),
                selected: None,
                reveal: Default::default(),
            });
        }
        self.cloud.scroll.set_offset(Default::default());
        if let Some(search) = &self.cloud.search {
            w.focus(&search.input.read(cx).focus.clone(), cx);
        }
        cx.notify();
    }

    fn reset_dns_search(&mut self, close: bool, w: &mut Window, cx: &mut Context<Self>) {
        if close {
            self.cloud.search = None;
            w.focus(&self.focus, cx);
        } else if let Some(search) = &mut self.cloud.search {
            search.input.update(cx, |s, cx| s.set(String::new(), cx));
            search.filter = Filter::default();
            w.focus(&search.input.read(cx).focus.clone(), cx);
        }
        cx.notify();
    }

    pub(in crate::dashboard) fn dns_search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.page == Page::Dns && self.cloud.tunnels.zone.is_some() {
            return self.tunnel_search_key(e, w, cx);
        }
        if self.page != Page::Dns
            || self.cloud.zones.is_none()
            || (self.cloud.zone.is_some() && self.cloud.records.is_none())
        {
            return false;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        if m.alt || m.control || m.shift {
            return false;
        }
        if m.platform && k.key == "f" {
            self.open_dns_search(w, cx);
        } else if !m.platform
            && matches!(k.key.as_str(), "up" | "down" | "enter")
            && let Some(search) = &self.cloud.search
            && search.input.read(cx).focus.is_focused(w)
        {
            if !search.input.read(cx).composing() && self.cloud.busy.is_none() {
                let rows = search.rows(&self.cloud, cx);
                if k.key == "enter" {
                    if !e.is_held
                        && let Some(i) = position(&rows, search.selected.as_deref())
                    {
                        let index = rows[i].0;
                        if self.cloud.zone.is_some() {
                            if let Some(record) =
                                self.cloud.records.as_ref().and_then(|r| r.items.get(index))
                            {
                                self.prompt(Action::CloudDetails(Arc::new(record.clone())), w, cx);
                            }
                        } else if let Some(zone) =
                            self.cloud.zones.as_ref().and_then(|z| z.items.get(index))
                        {
                            let zone = zone.clone();
                            w.focus(&self.focus, cx);
                            self.cloud_records(zone, 1, cx);
                        }
                    }
                } else {
                    let selected = step(&rows, search.selected.as_deref(), k.key == "up");
                    if let Some(s) = &mut self.cloud.search {
                        s.selected = selected;
                        s.reveal.set(true);
                        cx.notify();
                    }
                }
            }
        } else if !m.platform
            && k.key == "escape"
            && let Some(s) = &self.cloud.search
        {
            let input = s.input.read(cx);
            if !input.composing() && !e.is_held {
                let empty = input.text.is_empty()
                    && !s.filter.exact
                    && s.filter.kind.is_none()
                    && s.filter.proxy.is_none();
                self.reset_dns_search(empty, w, cx);
            }
        } else {
            return false;
        }
        cx.stop_propagation();
        true
    }

    pub(super) fn dns_search_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.cloud.search.is_some();
        button(
            "cf-search",
            if active {
                "검색 닫기"
            } else {
                "검색  ⌘F"
            },
            active,
        )
        .on_click(cx.listener(move |this, _, w, cx| {
            if active {
                this.reset_dns_search(true, w, cx);
            } else {
                this.open_dns_search(w, cx);
            }
        }))
    }

    pub(super) fn dns_search_controls(
        &self,
        s: &Search,
        total: usize,
        shown: usize,
        selection: Option<&SelectedRow>,
        cx: &Context<Self>,
    ) -> Div {
        let search = row()
            .gap(px(8.))
            .h(px(34.))
            .child(div().flex_1().min_w_0().child(s.input.clone()))
            .child(label(format!("이 페이지  {shown} / {total}개"), 12., CPU))
            .child(
                button("cf-reset", "초기화", false)
                    .on_click(cx.listener(|this, _, w, cx| this.reset_dns_search(false, w, cx))),
            );
        let mut panel = col().gap(px(8.)).child(search);
        if let Some(selected) = selection {
            let mut summary = row()
                .h(px(30.))
                .gap(px(8.))
                .child(
                    label(format!("선택  {} / {shown}", selected.ordinal), 12., CPU)
                        .flex_shrink_0(),
                )
                .child(
                    bold(selected.title.clone(), 13.)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                );
            if self.cloud.busy.is_none() && !s.input.read(cx).composing() {
                let id = s.selected.clone();
                let input = s.input.clone();
                let locate = button("cf-locate", "선택 위치", true).flex_shrink_0();
                summary = summary.child(locate.on_click(cx.listener(move |this, _, w, cx| {
                    let Some(search) = &this.cloud.search else {
                        return;
                    };
                    if this.cloud.busy.is_some()
                        || search.input != input
                        || search.selected != id
                        || input.read(cx).composing()
                        || search.selected_row(&this.cloud, cx).is_none()
                    {
                        return;
                    }
                    search.reveal.set(true);
                    w.focus(&input.read(cx).focus.clone(), cx);
                    cx.notify();
                })));
            }
            panel = panel.child(summary);
        }
        panel = panel.when(shown > 0, |v| {
            v.child(label(
                if self.cloud.zone.is_some() {
                    "↑ ↓ 선택   ·   Enter 상세 보기"
                } else {
                    "↑ ↓ 선택   ·   Enter 레코드 보기"
                },
                12.,
                MUTED,
            ))
        });
        if self.cloud.zone.is_some() {
            let exact = button("cf-exact", "이름 일치", s.filter.exact).on_click(cx.listener(
                |this, _, w, cx| {
                    if let Some(search) = &mut this.cloud.search {
                        search.filter.exact = !search.filter.exact;
                        w.focus(&search.input.read(cx).focus.clone(), cx);
                        this.dns_query_changed(cx);
                    }
                },
            ));
            let types = row()
                .gap(px(3.))
                .child(
                    label("유형", 12., INK)
                        .font_weight(FontWeight::SEMIBOLD)
                        .mr(px(5.)),
                )
                .children(
                    TYPES
                        .into_iter()
                        .chain(["기타"])
                        .enumerate()
                        .map(|(i, kind)| {
                            let selected = s.filter.kind == Some(kind);
                            button(("cf-type", i), kind, selected)
                                .px(px(8.))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    if let Some(search) = &mut this.cloud.search {
                                        search.filter.kind = (!selected).then_some(kind);
                                        w.focus(&search.input.read(cx).focus.clone(), cx);
                                        this.dns_query_changed(cx);
                                    }
                                }))
                        }),
                );
            let routes = row()
                .gap(px(3.))
                .child(
                    label("경로", 12., INK)
                        .font_weight(FontWeight::SEMIBOLD)
                        .mr(px(5.)),
                )
                .children(
                    ["DNS 전용", "프록시"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, title)| {
                            let proxied = i == 1;
                            let selected = s.filter.proxy == Some(proxied);
                            button(("cf-route", i), title, selected).on_click(cx.listener(
                                move |this, _, w, cx| {
                                    if let Some(search) = &mut this.cloud.search {
                                        search.filter.proxy = (!selected).then_some(proxied);
                                        w.focus(&search.input.read(cx).focus.clone(), cx);
                                        this.dns_query_changed(cx);
                                    }
                                },
                            ))
                        }),
                );
            panel = panel.child(
                row()
                    .flex_wrap()
                    .gap_x(px(24.))
                    .gap_y(px(6.))
                    .child(exact)
                    .child(types)
                    .child(routes),
            );
            if s.filter.exact {
                panel = panel.child(label(
                    "짧은 이름 또는 전체 주소 한 개를 입력하세요. *는 와일드카드 레코드만 찾습니다.",
                    12.,
                    MUTED,
                ));
            }
        }
        panel.when(shown == 0 && total > 0, |v| {
            v.child(label(
                "이 페이지에 일치하는 항목이 없습니다. 조건을 바꾸거나 다른 페이지를 확인하세요.",
                12.,
                MUTED,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_follows_the_id_after_reordering_or_narrowing_results() {
        let initial = [(1, "api"), (7, "worker"), (10, "mail")];
        let id = step(&initial, None, false);
        let next = step(&initial, id.as_deref(), false);
        assert_eq!(next.as_deref(), Some("worker"));
        let changed = [(2, "worker"), (7, "api")];
        assert_eq!(position(&changed, next.as_deref()), Some(0));
        assert_eq!(position(&[(7, "api")], next.as_deref()), None);
        assert_eq!(position(&changed, None), None);
    }

    #[test]
    fn dns_navigation_skips_ambiguous_ids_and_stops_at_edges() {
        let rows = [
            (0, ""),
            (1, "a"),
            (2, "dup"),
            (3, "dup"),
            (4, "b"),
            (5, " "),
        ];
        assert_eq!(step(&[], None, true), None);
        assert_eq!(position(&rows, Some("dup")), None);
        assert_eq!(position(&rows, Some("")), None);
        for from in [None, Some("missing"), Some("dup")] {
            assert_eq!(step(&rows, from, false).as_deref(), Some("a"));
            assert_eq!(step(&rows, from, true).as_deref(), Some("b"));
        }
        for current in [Some("a"), Some("b")] {
            assert_eq!(step(&rows, current, false).as_deref(), Some("b"));
            assert_eq!(step(&rows, current, true).as_deref(), Some("a"));
        }
    }

    fn zone() -> Zone {
        serde_json::from_value(serde_json::json!({
            "id":"zone", "name":"lab.test","status":"active",
            "account":{"id":"internal-account-id","name":"개발 환경"}
        }))
        .unwrap()
    }

    fn record(kind: &str, name: &str, proxied: Option<bool>) -> Record {
        serde_json::from_value(serde_json::json!({
            "id":"private-id", "type":kind,"name":name,"proxied":proxied,"ttl":1,
            "content":"private-content"
        }))
        .unwrap()
    }

    fn listing<T>(items: Vec<T>) -> Listing<T> {
        Listing {
            info: PageInfo {
                page: 1,
                total_pages: 1,
                total_count: items.len() as u32,
            },
            items,
        }
    }

    #[test]
    fn selected_domain_uses_the_visible_ordinal_after_reordering() {
        let other = |id: &str| Zone {
            id: id.into(),
            name: format!("{id}.test"),
            ..zone()
        };
        let mut state = State {
            zones: Some(listing(vec![other("hidden"), other("next"), zone()])),
            ..Default::default()
        };
        let selected = selected_result(&state, &[(1, "next"), (2, "zone")], "zone").unwrap();
        assert_eq!((selected.index, selected.ordinal), (2, 2));
        assert_eq!(selected.title, "lab.test");

        state.zones.as_mut().unwrap().items.swap(1, 2);
        let moved = selected_result(&state, &[(1, "zone"), (2, "next")], "zone").unwrap();
        assert_eq!((moved.index, moved.ordinal), (1, 1));
        assert_eq!(moved.title, "lab.test");
    }

    #[test]
    fn selected_record_shows_only_the_type_and_name_for_the_matching_id() {
        let mut address = record("A", "api.lab.test", Some(false));
        address.id = "address".into();
        let state = State {
            zone: Some(zone()),
            records: Some(listing(vec![address, record("TXT", "api.lab.test", None)])),
            ..Default::default()
        };
        let selected = selected_result(&state, &[(1, "private-id")], "private-id").unwrap();
        assert_eq!((selected.index, selected.ordinal), (1, 1));
        assert_eq!(selected.title, "TXT  api.lab.test");
    }

    #[test]
    fn hidden_replaced_or_ambiguous_ids_have_no_selection_summary() {
        let state = State {
            zone: Some(zone()),
            records: Some(listing(vec![
                record("TXT", "api.lab.test", None),
                record("TXT", "mail.lab.test", None),
            ])),
            ..Default::default()
        };
        let duplicates = [(0, "private-id"), (1, "private-id")];
        assert!(selected_result(&state, &duplicates, "private-id").is_none());
        assert!(selected_result(&state, &[], "private-id").is_none());
        assert!(selected_result(&state, &[(0, "private-id")], "previous-id").is_none());
        assert!(selected_result(&state, &[(0, "")], "").is_none());
    }

    #[test]
    fn domain_matches_displayed_fields_across_terms() {
        let z = zone();
        assert!(matches_zone("  LAB    환경  활성 ", &z));
        assert!(matches_zone("active", &z));
        assert!(!matches_zone("개발 pending", &z));
        assert!(!matches_zone("internal-account-id", &z));
    }

    #[test]
    fn exact_search_normalizes_relative_names_and_zone_boundaries() {
        let z = zone();
        let f = Filter {
            exact: true,
            ..Filter::default()
        };
        let api = record("A", "api.lab.test", Some(false));
        for query in ["api", "API", "api.lab.test", " Api.LAB.Test. ", ""] {
            assert!(f.matches(query, &z, &api), "{query}");
        }
        for query in [
            "api.",
            "api.dev",
            "api dev",
            "api lab",
            "*.lab.test",
            "api.example.",
            "lab.test",
            "@",
            "private",
            "private-id",
            "api.lab.test..",
        ] {
            assert!(!f.matches(query, &z, &api), "{query}");
        }
        for (host, term) in [
            ("api-dev.lab.test", "api"),
            ("v2.api.lab.test", "api"),
            ("xlab.test", "x"),
            ("notlab.test", "lab.test"),
            ("api.lab.test.lab.test", "api.lab.test"),
        ] {
            assert!(
                !f.matches(term, &z, &record("AAAA", host, Some(false))),
                "{host}"
            );
        }
        let root = record("TXT", "lab.test", None);
        for query in ["@", "LAB.TEST", "lab.test."] {
            assert!(f.matches(query, &z, &root));
        }
        for (host, q) in [
            ("v2.api.lab.test", "v2.Api"),
            ("_svc._tcp.lab.test", "_svc._tcp"),
            ("*.lab.test", "*"),
            ("*.dev.lab.test", "*.dev"),
        ] {
            assert!(f.matches(q, &z, &record("TXT", host, None)), "{q}");
        }
        assert!(!f.matches("*", &z, &record("A", "x.lab.test", Some(false))));
    }

    #[test]
    fn exact_names_combined_with_type_and_proxy_preserve_original_ids() {
        let z = zone();
        let rows = [
            ("api-dev.lab.test", "AAAA", true),
            ("api.lab.test", "A", true),
            ("api.lab.test", "AAAA", false),
            ("api.lab.test", "AAAA", true),
        ]
        .map(|(name, kind, proxy)| record(kind, name, Some(proxy)));
        let selected = |f: &Filter| {
            rows.iter()
                .enumerate()
                .filter_map(|(i, r)| f.matches("api", &z, r).then_some(i))
                .collect::<Vec<_>>()
        };
        let mut f = Filter::default();
        assert_eq!(selected(&f), [0, 1, 2, 3]);
        f.exact = true;
        assert_eq!(selected(&f), [1, 2, 3]);
        f.kind = Some("AAAA");
        assert_eq!(selected(&f), [2, 3]);
        f.proxy = Some(true);
        assert_eq!(selected(&f), [3]);
        f.exact = false;
        assert_eq!(selected(&f), [0, 3]);
    }

    #[test]
    fn same_hostname_requires_both_type_and_proxy_and_keeps_the_source_row() {
        let z = zone();
        let entries = [
            record("A", "www.lab.test", Some(true)),
            record("AAAA", "www.lab.test", Some(false)),
            record("AAAA", "www.lab.test", Some(true)),
        ];
        let f = Filter {
            exact: false,
            kind: Some("AAAA"),
            proxy: Some(true),
        };
        let (i, r) = entries
            .iter()
            .enumerate()
            .find(|(_, r)| f.matches("WWW   Lab", &z, r))
            .unwrap();
        assert_eq!(i, 2);
        assert!(std::ptr::eq(r, &entries[2]));
        assert!(!f.matches("missing", &z, r));
    }

    #[test]
    fn apex_and_unsupported_type_do_not_search_payloads_or_internal_ids() {
        let z = zone();
        let root = record("CAA", "lab.test", None);
        let child = record("CAA", "dev.lab.test", None);
        let f = Filter {
            exact: false,
            kind: Some("기타"),
            proxy: Some(false),
        };
        assert!(f.matches(" @ lab ", &z, &root));
        assert!(!f.matches("@", &z, &child));
        assert!(f.matches("", &z, &child));
        assert!(!f.matches("", &z, &record("TXT", "lab.test", None)));
        assert!(!Filter::default().matches("private", &z, &root));
    }
}
