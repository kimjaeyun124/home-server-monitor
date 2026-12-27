//! SSH 배포 설정에 명시된 경로만 표시한다. 실행 상태와 외부 DNS의 도달 여부는 별개다.
use super::*;

pub(super) fn host(spec: &Spec) -> Option<&str> {
    let domain = spec.domain.as_str();
    (domain.contains('.') && !domain.contains('_') && crate::dns::domain(domain)).then_some(domain)
}

pub(super) fn matches(term: &str, public: &str, spec: Option<&Spec>) -> bool {
    if let Some(port) = term.strip_prefix("port:") {
        return spec.is_some_and(|s| {
            s.port > 0
                && port.bytes().all(|c| c.is_ascii_digit())
                && port.parse::<u16>() == Ok(s.port)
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

pub(super) fn destination(spec: &Spec) -> Div {
    match url(spec) {
        Some(address) => label(address, 12., CPU).truncate(),
        None if spec.domain.is_empty() => label("도메인 미지정", 12., MUTED),
        None => label("도메인 형식 확인", 12., ORANGE),
    }
}

fn local_port(spec: &Spec) -> String {
    if spec.port == 0 {
        "포트 미지정".into()
    } else {
        format!("127.0.0.1:{}", spec.port)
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
