//! Cloudflare에서 받은 한 페이지에서만 검색한다. 쓰기 작업에는 원래 행을 넘긴다.
use super::*;
use crate::cloudflare::TYPES;

#[derive(Default)]
struct Filter {
    kind: Option<&'static str>,
    proxy: Option<bool>,
}

pub(super) struct Search {
    input: Entity<Input>,
    filter: Filter,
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
            && query.split_whitespace().all(|word| {
                if word == "@" {
                    return f.name.eq_ignore_ascii_case(&zone.name);
                }
                f.name
                    .to_ascii_lowercase()
                    .contains(&word.to_ascii_lowercase())
            })
    }
}

impl Search {
    pub(super) fn record(&self, zone: &Zone, r: &Record, cx: &Context<Dashboard>) -> bool {
        self.filter.matches(&self.input.read(cx).text, zone, r)
    }

    pub(super) fn zone(&self, zone: &Zone, cx: &Context<Dashboard>) -> bool {
        matches_zone(&self.input.read(cx).text, zone)
    }
}

impl Dashboard {
    fn open_dns_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.cloud.search.is_none() {
            let hint = if self.cloud.zone.is_some() {
                "레코드 이름 검색  ·  @ 루트 도메인"
            } else {
                "도메인, 계정 이름, 상태 검색"
            };
            let input = Input::new(cx, hint, "", false);
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            self.cloud.search = Some(Search {
                input,
                filter: Filter::default(),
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
        if self.page != Page::Dns
            || self.cloud.tunnels.zone.is_some()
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
            && k.key == "escape"
            && let Some(s) = &self.cloud.search
        {
            let input = s.input.read(cx);
            if !input.composing() && !e.is_held {
                let empty =
                    input.text.is_empty() && s.filter.kind.is_none() && s.filter.proxy.is_none();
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
        if self.cloud.zone.is_some() {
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
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(search) = &mut this.cloud.search {
                                        search.filter.kind = (!selected).then_some(kind);
                                        cx.notify();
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
                                move |this, _, _, cx| {
                                    if let Some(search) = &mut this.cloud.search {
                                        search.filter.proxy = (!selected).then_some(proxied);
                                        cx.notify();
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
                    .child(types)
                    .child(routes),
            );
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

    #[test]
    fn domain_matches_displayed_fields_across_terms() {
        let z = zone();
        assert!(matches_zone("  LAB    환경  활성 ", &z));
        assert!(matches_zone("active", &z));
        assert!(!matches_zone("개발 pending", &z));
        assert!(!matches_zone("internal-account-id", &z));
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
