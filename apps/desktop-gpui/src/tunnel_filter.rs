//! 화면에 이미 표시하는 항목만 검색한다. 원래 배열의 순서와 항목 번호는 그대로 둔다.
use super::*;

pub(super) fn matches(query: &str, fields: &[&str]) -> bool {
    query.is_empty() || {
        let visible = fields.join(" ").to_lowercase();
        query.split_whitespace().all(|word| visible.contains(word))
    }
}

pub(super) fn management(t: &Tunnel) -> &'static str {
    if t.remote() {
        "원격 관리"
    } else {
        "로컬 관리"
    }
}

pub(super) fn visible_origin(service: &str) -> &str {
    if service.contains(['@', '?', '#']) {
        "주소 숨김"
    } else {
        service
    }
}

pub(super) fn hostless_rules(rows: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut others = 0;
    for (index, rule) in rows.iter().enumerate() {
        if !rule["hostname"].is_null() {
            continue;
        }
        let Some(service) = rule["service"].as_str().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        // 검색 전 원본의 마지막 규칙만 기본값이 될 수 있다. 알 수 없는 조건은 따로 센다.
        if index + 1 == rows.len()
            && rule["path"].is_null()
            && rule.as_object().is_some_and(|fields| {
                fields.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        "hostname" | "path" | "service" | "originRequest"
                    )
                })
            })
        {
            lines.push(if service == "http_status:404" {
                "기본 응답  ·  HTTP 404".to_owned()
            } else {
                "기본 규칙  ·  서비스 정보 숨김".to_owned()
            });
        } else {
            others += 1;
        }
    }
    if others > 0 {
        lines.push(format!("기타 규칙 {others}개"));
    }
    lines
}

pub(super) struct AccessRow<'a> {
    pub(super) addresses: Vec<String>,
    pub(super) name: &'a str,
    primary: Option<&'a str>,
}

impl<'a> AccessRow<'a> {
    pub(super) fn matches(&self, query: &str) -> bool {
        query.is_empty() || matches(query, &[self.name, &self.addresses.join(" ")])
    }

    // 보조 주소나 표시용으로 정규화한 주소를 관리 대상으로 승격하지 않는다.
    pub(super) fn policy_target(&self, zone: &Zone) -> Option<&'a str> {
        let host = self.primary?;
        (hostname(zone, host).as_deref() == Ok(host)
            && self.name == format!("Home Server · {host}"))
        .then_some(host)
    }
}

fn access_address(zone: &str, raw: &str) -> Option<String> {
    if raw.contains(['\\', '@', '?', '#'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    // 경로는 대소문자를 구분하므로 호스트만 정규화한다.
    let (host, path) = raw.split_at(raw.find('/').unwrap_or(raw.len()));
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    let domain = host.strip_prefix("*.").unwrap_or(&host);
    if host.len() > 253
        || domain.contains('_')
        || !crate::dns::domain(domain)
        || !(domain == zone || domain.strip_suffix(zone).is_some_and(|p| p.ends_with('.')))
    {
        return None;
    }
    Some(format!("{host}{path}"))
}

pub(super) fn access_row<'a>(zone: &str, app: &'a Value) -> Option<AccessRow<'a>> {
    let zone = zone.strip_suffix('.').unwrap_or(zone).to_ascii_lowercase();
    let domain = app["domain"].as_str();
    let primary_address = domain.and_then(|raw| access_address(&zone, raw));
    let primary = domain.filter(|_| primary_address.is_some());
    let mut addresses: Vec<_> = primary_address.into_iter().collect();
    let hosted = app["self_hosted_domains"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let destinations = app["destinations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["uri"].as_str());
    for raw in hosted.chain(destinations) {
        if let Some(address) = access_address(&zone, raw)
            && !addresses.contains(&address)
        {
            addresses.push(address);
        }
    }
    if addresses.is_empty() {
        return None;
    }
    let mut name = app["name"].as_str().unwrap_or("");
    if primary.is_none() && domain.is_some() && name.strip_prefix("Home Server · ") == domain {
        name = "Home Server";
    }
    Some(AccessRow {
        addresses,
        name,
        primary,
    })
}

pub(super) fn count(shown: usize, total: usize) -> Div {
    if shown < total {
        label(format!("{total}개 중 {shown}개 일치"), 12., CPU)
    } else {
        label(format!("{shown}개"), 12., MUTED)
    }
}

impl State {
    pub(super) fn query(&self, cx: &Context<Dashboard>) -> String {
        self.search
            .as_ref()
            .map(|input| input.read(cx).text.trim().to_lowercase())
            .unwrap_or_default()
    }

    fn hint(&self) -> Option<&'static str> {
        if self.failed {
            None
        } else if self.access {
            Some("Access 앱 이름, 호스트")
        } else if self.selected.is_none() {
            Some("터널 이름, 상태, 원격·로컬")
        } else {
            self.detail.as_ref()?.config.as_ref()?;
            Some("서비스 경로의 호스트, 경로, 주소 또는 포트")
        }
    }

    pub(super) fn search_bar(&self, cx: &Context<Dashboard>) -> Div {
        let mut bar = row().gap(px(8.)).when(!self.checked.is_empty(), |v| {
            v.child(
                label(
                    format!(
                        "마지막 조회 {}  ·  화면을 보는 동안 1분마다 갱신",
                        self.checked
                    ),
                    12.,
                    MUTED,
                )
                .min_w_0()
                .flex_1()
                .truncate(),
            )
        });
        if self.hint().is_some() {
            let open = self.search.is_some();
            bar = bar.child(
                button(
                    "tunnel-find",
                    if open {
                        "검색 닫기"
                    } else {
                        "검색  ⌘F"
                    },
                    open,
                )
                .ml_auto()
                .flex_shrink_0()
                .on_click(cx.listener(move |this, _, w, cx| {
                    if open {
                        this.cloud.tunnels.search = None;
                        w.focus(&this.focus, cx);
                        cx.notify();
                    } else {
                        this.find_tunnel(w, cx);
                    }
                })),
            );
        }
        col().gap(px(6.)).child(bar).when_some(
            self.search.as_ref().filter(|_| self.hint().is_some()),
            |v, input| {
                v.child(
                    row()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().child(input.clone()))
                        .when(!input.read(cx).text.is_empty(), |r| {
                            r.child(button("clear-tunnel-find", "지우기", false).on_click(
                                cx.listener(|this, _, w, cx| this.reset_tunnel_search(w, cx)),
                            ))
                        }),
                )
            },
        )
    }
}

impl Dashboard {
    fn find_tunnel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let t = &mut self.cloud.tunnels;
        let Some(hint) = t.hint() else { return };
        let field = t.search.get_or_insert_with(|| {
            let input = Input::new(cx, hint, "", false);
            cx.observe(&input, |this, input, cx| {
                if this.cloud.tunnels.search.as_ref() == Some(&input) {
                    this.cloud.scroll.set_offset(Default::default());
                    cx.notify();
                }
            })
            .detach();
            input
        });
        self.cloud.scroll.set_offset(Default::default());
        w.focus(&field.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn reset_tunnel_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.cloud.tunnels.search {
            input.update(cx, |s, cx| s.set(String::new(), cx));
            w.focus(&input.read(cx).focus.clone(), cx);
        }
    }

    pub(in crate::dashboard) fn tunnel_search_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        let m = k.modifiers;
        if m.alt || m.control || m.shift || self.cloud.tunnels.hint().is_none() {
            return false;
        }
        if m.platform && k.key == "f" {
            self.find_tunnel(w, cx);
        } else if !m.platform
            && k.key == "escape"
            && let Some(input) = &self.cloud.tunnels.search
            && input.read(cx).focus.is_focused(w)
        {
            if !e.is_held && !input.read(cx).composing() {
                if input.read(cx).text.is_empty() {
                    self.cloud.tunnels.search = None;
                    w.focus(&self.focus, cx);
                    cx.notify();
                } else {
                    self.reset_tunnel_search(w, cx);
                }
            }
        } else {
            return false;
        }
        cx.stop_propagation();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hostless_rules_uses_the_last_unfiltered_rule() {
        let rows = [
            json!({"service":"http_status:404"}),
            json!({"hostname":"app.example.test","service":"https://app.example.test"}),
            json!({"path":"/private","service":"http_status:404"}),
            json!({"hostname":null,"path":null,"service":"http_status:404","originRequest":{}}),
        ];
        assert_eq!(hostless_rules(&rows[..2]), ["기타 규칙 1개"]);
        assert_eq!(hostless_rules(&rows[..3]), ["기타 규칙 2개"]);
        assert_eq!(
            hostless_rules(&rows),
            ["기본 응답  ·  HTTP 404", "기타 규칙 2개"]
        );
    }

    #[test]
    fn hostless_rules_does_not_infer_a_missing_service_or_hostname() {
        assert!(hostless_rules(&[]).is_empty());
        assert!(
            hostless_rules(&[
                Value::Null,
                json!({}),
                json!({"service":" "}),
                json!({"service":false}),
                json!({"hostname":false,"service":"http_status:404"}),
                json!({"hostname":"*","service":"http_status:404"}),
            ])
            .is_empty()
        );
    }

    #[test]
    fn hostless_rules_rejects_ambiguous_conditions() {
        for rule in [
            json!({"path":"","service":"http_status:404"}),
            json!({"path":false,"service":"http_status:404"}),
            json!({"condition":"private","service":"http_status:404"}),
        ] {
            assert_eq!(hostless_rules(&[rule]), ["기타 규칙 1개"]);
        }
    }

    #[test]
    fn hostless_rules_never_echoes_private_rule_fields() {
        for service in ["https://hidden.test/private", "http_status:404?secret"] {
            let rows = [
                json!({"path":"/private","service":service}),
                json!({"service":service,"originRequest":{"httpHostHeader":"hidden.test"}}),
            ];
            assert_eq!(
                hostless_rules(&rows),
                ["기본 규칙  ·  서비스 정보 숨김", "기타 규칙 1개"]
            );
        }
    }

    #[test]
    fn multiple_terms_can_match_different_visible_fields() {
        let tunnel = ["Studio-Stage", "일부 장애", "원격 관리"];
        assert!(matches("studio   원격 장애", &tunnel));
        assert!(!matches("stage 로컬", &tunnel));
        assert!(matches(" ", &tunnel));
        assert!(matches(
            "files 8021 archive",
            &["files.example.com/ARCHIVE", "http://192.0.2.3:8021"]
        ));
    }

    #[test]
    fn hidden_services_are_not_searchable_even_by_the_host_or_port() {
        for raw in [
            "http://user@hidden.test:9123",
            "http://hidden.test:9123/?value=private",
            "http://hidden.test:9123#opaque",
        ] {
            let visible = visible_origin(raw);
            assert_eq!(visible, "주소 숨김");
            assert!(!matches("hidden", &[visible]));
            assert!(!matches("9123", &[visible]));
        }
    }

    #[test]
    fn access_lists_addresses_once_within_the_selected_zone() {
        let app = json!({
            "name": "매장",
            "domain": "Shop.Example.com.",
            "self_hosted_domains": [
                "shop.example.com", "Shop.Example.com./Cart", "*.example.com", "other.test", null
            ],
            "destinations": [
                {"uri":"shop.example.com/Cart"}, {"uri":"shop.example.com/cart"},
                {"uri":"pos.example.com"}, {"uri":"example.com.other.test"}, {"uri":"badexample.com"},
                {"uri":"hidden.example.com/test?key=private"}, {"uri":"user@secret.example.com"},
                {"uri":"hidden.example.com#private"}, {"uri":"hidden.example.com/ctrl\nline"},
                {"uri":"hidden.example.com\\wrong"}, {"uri":"https://hidden.example.com"},
                {"address":"hidden.example.com"}
            ],
            "policies": [{"name":"secret-policy"}]
        });
        let row = access_row("EXAMPLE.com.", &app).unwrap();
        assert_eq!(
            row.addresses,
            [
                "shop.example.com",
                "shop.example.com/Cart",
                "*.example.com",
                "shop.example.com/cart",
                "pos.example.com"
            ]
        );
        assert!(row.matches("매장 pos.example.com"));
        for q in [
            "other.test",
            "badexample.com",
            "hidden",
            "private",
            "secret",
            "user@",
        ] {
            assert!(!row.matches(q), "{q}");
        }
    }

    #[test]
    fn only_an_exact_original_primary_keeps_the_policy_action() {
        let zone = Zone {
            id: "z".into(),
            name: "example.com".into(),
            status: "active".into(),
            account: None,
        };
        let primary = "shop.example.com";
        for domain in [
            None,
            Some("outside.test"),
            Some("SHOP.example.com"),
            Some("shop.example.com."),
            Some("shop.example.com/Cart"),
            Some("*.example.com"),
        ] {
            let app = json!({"domain":domain, "name": format!("Home Server · {primary}"),
                "destinations":[{"uri":primary}]});
            let row = access_row(&zone.name, &app).unwrap();
            assert!(row.matches(primary));
            assert!(row.policy_target(&zone).is_none(), "{domain:?}");
        }
        let app = json!({"domain":primary, "name":format!("Home Server · {primary}"),
            "self_hosted_domains":[primary]});
        assert_eq!(
            access_row(&zone.name, &app).unwrap().policy_target(&zone),
            Some(primary)
        );

        let app = json!({"domain":"outside.test","name":"Home Server · outside.test",
            "self_hosted_domains":[primary]});
        let row = access_row(&zone.name, &app).unwrap();
        assert_eq!(row.addresses, [primary]);
        assert!(!row.matches("outside"));
        assert!(row.policy_target(&zone).is_none());
    }

    #[test]
    fn access_uses_the_domain_boundary_before_showing_or_counting_results() {
        for host in [
            "example.com",
            "shop.example.com",
            "*.example.com",
            "example.com/path",
        ] {
            let app =
                json!({"domain":host,"name":"영업","policy":{"email":"internal@example.com"}});
            let row = access_row("example.com", &app).unwrap();
            assert_eq!(row.addresses, [host]);
            assert!(row.matches("영업"));
            assert!(!row.matches("internal"));
        }
        for host in [
            "notexample.com",
            "example.com.invalid",
            "other.test/example.com",
            "",
        ] {
            assert!(access_row("example.com", &json!({"domain":host})).is_none());
        }
        assert!(access_row("example.com", &json!({})).is_none());
    }
}
