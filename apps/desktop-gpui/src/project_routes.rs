//! SSH 배포 설정에 명시된 경로만 표시한다. 실행 상태와 외부 DNS의 도달 여부는 별개다.
use super::project_review::route_port;
use super::*;
use std::collections::{HashMap, HashSet};
use time::{Duration, OffsetDateTime, UtcOffset, format_description::well_known::Rfc2822};

#[derive(Default)]
pub(super) struct Overlaps {
    domains: HashSet<String>,
    ports: HashSet<u16>,
    count: usize,
}

impl Overlaps {
    pub(super) fn collect(all: &[Project]) -> Self {
        // 배포 검토의 Binding::owners와 같은 기준으로, 검색에 가려진 설정도 비교한다.
        let mut domains = HashMap::new();
        let mut ports = HashMap::new();
        let mut names = HashSet::new();
        let mut overlaps = Self::default();
        for project in all {
            let Some(spec) = &project.config else {
                continue;
            };
            let name = project.name.as_str();
            if !spec.domain.is_empty() {
                let domain = spec.domain.to_ascii_lowercase();
                if let Some(other) = domains.insert(domain.clone(), name)
                    && other != name
                {
                    overlaps.domains.insert(domain);
                    names.extend([other, name]);
                }
            }
            if let Some(port) = route_port(spec)
                && let Some(other) = ports.insert(port, name)
                && other != name
            {
                overlaps.ports.insert(port);
                names.extend([other, name]);
            }
        }
        overlaps.count = names.len();
        overlaps
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }

    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub(super) fn label(&self, project: &Project) -> Option<&'static str> {
        let spec = project.config.as_ref()?;
        let domain =
            !self.domains.is_empty() && self.domains.contains(&spec.domain.to_ascii_lowercase());
        let port = route_port(spec).is_some_and(|port| self.ports.contains(&port));
        match (domain, port) {
            (true, true) => Some("도메인·포트 겹침"),
            (true, false) => Some("도메인 겹침"),
            (false, true) => Some("포트 겹침"),
            (false, false) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Certificate {
    Unknown,
    Expired(OffsetDateTime),
    Soon(OffsetDateTime),
    Later(OffsetDateTime),
}

fn expiry(raw: &str) -> Option<OffsetDateTime> {
    // deploy_g10.py의 notAfter는 'Jan  2 03:04:05 2027 GMT'처럼 한 자리 일자 앞을 공백으로 채운다.
    let mut words = raw.strip_prefix("인증서 만료 ")?.split_ascii_whitespace();
    let (month, day, clock, year) = (words.next()?, words.next()?, words.next()?, words.next()?);
    if year.len() != 4 || clock.len() != 8 || words.next()? != "GMT" || words.next().is_some() {
        return None;
    }
    OffsetDateTime::parse(&format!("{day} {month} {year} {clock} +0000"), &Rfc2822)
        .ok()?
        .checked_to_offset(UtcOffset::from_hms(9, 0, 0).ok()?)
}

impl Certificate {
    pub(super) fn read(spec: &Spec, now: OffsetDateTime) -> Option<Self> {
        if !spec.https || spec.domain.is_empty() {
            return None;
        }
        let until = host(spec).and_then(|_| expiry(&spec.certificate));
        Some(match until {
            None => Self::Unknown,
            Some(t) if t <= now => Self::Expired(t),
            Some(t) if t - now <= Duration::days(30) => Self::Soon(t),
            Some(t) => Self::Later(t),
        })
    }

    pub(super) fn needs_review(self) -> bool {
        !matches!(self, Self::Later(_))
    }

    fn caption(self) -> String {
        let (title, local) = match self {
            Self::Unknown => return "인증서 미확인".into(),
            Self::Expired(t) => ("만료됨", t),
            Self::Soon(t) => ("만료 임박", t),
            Self::Later(t) => ("만료일", t),
        };
        format!(
            "{title}  {:04}.{:02}.{:02} {:02}:{:02} KST",
            local.year(),
            u8::from(local.month()),
            local.day(),
            local.hour(),
            local.minute()
        )
    }
}

pub(super) fn host(spec: &Spec) -> Option<&str> {
    let domain = spec.domain.as_str();
    (domain.contains('.') && !domain.contains('_') && crate::dns::domain(domain)).then_some(domain)
}

pub(super) fn matches(term: &str, public: &str, spec: Option<&Spec>) -> bool {
    if let Some(port) = term.strip_prefix("port:") {
        return spec.and_then(route_port).is_some_and(|configured| {
            port.bytes().all(|c| c.is_ascii_digit()) && port.parse::<u16>() == Ok(configured)
        });
    }
    if let Some(domain) = term.strip_prefix("domain:") {
        return spec.and_then(host).is_some_and(|name| {
            name.eq_ignore_ascii_case(domain.strip_suffix('.').unwrap_or(domain))
        });
    }
    if public.contains(term) {
        return true;
    }
    let Some(spec) = spec else { return false };
    let prefix = if spec.https { "https://" } else { "http://" };
    term.strip_prefix(prefix).is_some_and(|address| {
        host(spec).is_some_and(|name| name.eq_ignore_ascii_case(address.trim_end_matches('/')))
    })
}

fn url(spec: &Spec) -> Option<String> {
    let scheme = if spec.https { "https" } else { "http" };
    host(spec).map(|domain| format!("{scheme}://{domain}"))
}

fn port_target(spec: &Spec) -> String {
    if (1..1024).contains(&spec.port) {
        return "서버 로컬 포트 확인 필요 (1024~65535)".into();
    }
    if spec.kind.compose() {
        "게시 포트는 Compose 파일에서 확인하세요.".into()
    } else if spec.internal > 0 && spec.port > 0 {
        format!("→  컨테이너 {}", spec.internal)
    } else if spec.internal > 0 {
        format!("컨테이너 {}  ·  서버 포트 미지정", spec.internal)
    } else {
        "컨테이너 포트 미확인".into()
    }
}

// 클립보드에는 화면에서 확인한 URL 또는 숫자 포트가 있는 서버 주소 한 개만 전달한다.
fn copy_address(
    id: &'static str,
    title: &'static str,
    address: String,
    copied: Option<&'static str>,
    cx: &Context<Dashboard>,
) -> Stateful<Div> {
    let done = copied == Some(id);
    control(id, if done { "복사 완료" } else { title }, done)
        .h(px(26.))
        .min_w(px(79.))
        .justify_center()
        .flex_shrink_0()
        .aria_label(title)
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(address.clone()));
            this.projects.copied_endpoint = Some(id);
            cx.notify();
        }))
}

pub(super) fn connections(
    spec: &Spec,
    copied: Option<&'static str>,
    cx: &Context<Dashboard>,
) -> Div {
    let mut body = col()
        .gap(px(6.))
        .border_t_1()
        .border_color(rgb(LINE))
        .pt(px(9.));
    if !spec.domain.is_empty() {
        let domain = row()
            .gap(px(10.))
            .child(label("도메인", 12., MUTED).w(px(63.)).flex_shrink_0());
        body = body.child(if let Some(address) = url(spec) {
            let tip = tooltip("도메인", spec);
            domain
                .child(
                    col()
                        .gap(px(3.))
                        .min_w_0()
                        .flex_1()
                        .child(
                            label(address.clone(), 13., INK)
                                .truncate()
                                .id("project-domain-label")
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ToolLabel(tip.clone().into())).into()
                                }),
                        )
                        .when_some(
                            Certificate::read(spec, OffsetDateTime::now_utc()),
                            |c, cert| {
                                c.child(label(
                                    cert.caption(),
                                    11.,
                                    if cert.needs_review() { 0xa5480c } else { MUTED },
                                ))
                            },
                        ),
                )
                .child(copy_address(
                    "copy-project-url",
                    "URL 복사",
                    address,
                    copied,
                    cx,
                ))
        } else {
            domain.child(label("도메인 형식 확인", 12., ORANGE))
        });
    }
    let target = port_target(spec);
    if spec.port < 1024 || route_port(spec).is_none() {
        return body.child(
            row()
                .gap(px(10.))
                .child(label("포트", 12., MUTED).w(px(63.)).flex_shrink_0())
                .child(label(target, 12., MUTED)),
        );
    }
    let local = local_port(spec);
    body.child(
        row()
            .gap(px(10.))
            .child(label("서버 로컬", 12., MUTED).w(px(63.)).flex_shrink_0())
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .flex_1()
                    .min_w_0()
                    .child(label(local.clone(), 13., INK))
                    .child(label(target, 12., MUTED)),
            )
            .child(copy_address(
                "copy-project-local",
                "주소 복사",
                local,
                copied,
                cx,
            )),
    )
}

pub(super) fn destination(spec: &Spec, now: OffsetDateTime) -> Div {
    let address = match url(spec) {
        Some(address) => label(address, 12., CPU).truncate(),
        None if spec.domain.is_empty() => label("도메인 미지정", 12., MUTED),
        None => label("도메인 형식 확인", 12., ORANGE),
    };
    row()
        .min_w_0()
        .gap(px(9.))
        .child(address.min_w_0())
        .when_some(Certificate::read(spec, now), |r, cert| {
            r.child(
                label(
                    cert.caption(),
                    11.,
                    if cert.needs_review() { 0xa5480c } else { MUTED },
                )
                .flex_shrink_0(),
            )
        })
}

fn local_port(spec: &Spec) -> String {
    match route_port(spec) {
        Some(port) => format!("127.0.0.1:{port}"),
        None if spec.kind.compose() => "Compose 파일 확인".into(),
        None => "포트 미지정".into(),
    }
}

pub(super) fn ports(spec: &Spec) -> Div {
    // Compose의 실제 컨테이너 포트는 서비스마다 다르므로 기본 입력값으로 추정하지 않는다.
    let detail = if spec.kind.compose() {
        "Compose".to_owned()
    } else if spec.internal > 0 {
        format!("→  컨테이너 {}", spec.internal)
    } else {
        "서버 로컬".to_owned()
    };
    col()
        .gap(px(4.))
        .items_end()
        .child(bold(local_port(spec), 12.))
        .child(label(detail, 11., MUTED))
}

pub(super) fn tooltip(name: &str, spec: &Spec) -> String {
    let mut tip = format!("{name}  ·  {}", local_port(spec));
    if let Some(address) = url(spec) {
        // 검증된 도메인에는 ASCII만 있다. 긴 주소를 작은 창에서도 끝까지 볼 수 있게 한다.
        for part in address.as_bytes().chunks(60) {
            tip.push('\n');
            tip.push_str(std::str::from_utf8(part).unwrap_or_default());
        }
    }
    tip
}

#[cfg(test)]
mod tests {
    use super::*;

    fn https() -> Spec {
        Spec {
            domain: "api.example.test".into(),
            https: true,
            certificate: "인증서 만료 Dec 31 22:05:06 2026 GMT".into(),
            ..Default::default()
        }
    }

    #[test]
    fn separates_verified_urls_from_loopback_and_rejects_invalid_domains() {
        let mut spec = Spec {
            port: 65535,
            domain: "api.example.test".into(),
            https: true,
            ..Default::default()
        };
        assert_eq!(url(&spec).as_deref(), Some("https://api.example.test"));
        assert_eq!(local_port(&spec), "127.0.0.1:65535");
        spec.https = false;
        assert_eq!(url(&spec).as_deref(), Some("http://api.example.test"));
        for invalid in [
            "",
            "invalid",
            "bad_domain.test",
            "http://app.test",
            "app.test/path",
            "user:pass@app.test",
            "app.test?key=x",
            "app.test\n",
        ] {
            spec.domain = invalid.into();
            assert!(url(&spec).is_none());
        }
    }

    #[test]
    fn compose_form_port_alone_is_not_a_loopback_endpoint() {
        for kind in [Kind::Compose, Kind::Yaml] {
            let mut spec = Spec {
                kind,
                port: 4040,
                ..Default::default()
            };
            assert!(!tooltip("app", &spec).contains("127.0.0.1:4040"));
            assert!(!matches("port:4040", "app", Some(&spec)));
            spec.domain = "app.example.test".into();
            assert!(tooltip("app", &spec).contains("127.0.0.1:4040"));
            assert!(matches("port:4040", "app", Some(&spec)));
        }
    }

    #[test]
    fn never_infers_compose_routing_from_single_container_fields() {
        let mut spec = Spec {
            port: 4096,
            internal: 3000,
            ..Default::default()
        };
        assert!(port_target(&spec).contains("3000"));
        spec.port = 0;
        assert!(port_target(&spec).contains("미지정"));
        for kind in [Kind::Compose, Kind::Yaml] {
            spec.kind = kind;
            for port in [0, 4096] {
                spec.port = port;
                assert!(port_target(&spec).contains("Compose"));
                assert!(!port_target(&spec).contains("3000"));
            }
        }
        spec.port = 1023;
        assert!(port_target(&spec).contains("확인 필요"));
    }

    #[test]
    fn expiry_uses_exact_utc_boundaries_and_displays_the_korean_date() {
        let spec = https();
        let end = OffsetDateTime::parse(
            "2026-12-31T22:05:06Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        let state = |before| Certificate::read(&spec, end - before).unwrap();
        let month = Duration::days(30);
        assert!(!state(month + Duration::SECOND).needs_review());
        assert!(matches!(state(month), Certificate::Soon(_)));
        assert_eq!(
            state(Duration::SECOND).caption(),
            "만료 임박  2027.01.01 07:05 KST"
        );
        assert!(matches!(state(Duration::ZERO), Certificate::Expired(_)));
        assert!(state(-Duration::DAY).needs_review());
    }

    #[test]
    fn missing_results_and_invalid_dates_do_not_imply_expiry() {
        let mut spec = https();
        for result in [
            "",
            "인증서 발급 대기 또는 연결 확인 필요",
            "인증서 만료 Feb 29 20:35:01 2026 GMT",
            "인증서 만료 Dec 31 23:59:59 9999 GMT",
            "인증서 만료 Feb 29 20:35:01 2028 KST",
            "인증서 만료 Mar 13 03:01:09 2029 GMT extra",
        ] {
            spec.certificate = result.into();
            assert_eq!(
                Certificate::read(&spec, OffsetDateTime::UNIX_EPOCH),
                Some(Certificate::Unknown),
                "{result}"
            );
        }
        assert!(expiry("인증서 만료 Feb 29 20:35:01 2028 GMT").is_some());
        assert!(expiry("인증서 만료 Mar  2 03:01:09 2029 GMT").is_some());
    }

    #[test]
    fn certificate_review_excludes_http_and_local_only_projects() {
        let mut spec = https();
        spec.https = false;
        assert_eq!(Certificate::read(&spec, OffsetDateTime::UNIX_EPOCH), None);
        spec.domain.clear();
        spec.https = true;
        assert_eq!(Certificate::read(&spec, OffsetDateTime::UNIX_EPOCH), None);
    }
}
