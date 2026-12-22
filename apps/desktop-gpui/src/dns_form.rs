//! 실제 Cloudflare 변경은 입력과 최종 확인을 분리하고 데모 저장 경로를 거치지 않는다.
use super::*;

impl Dialog {
    pub(super) fn cloud_button(&self) -> Option<&'static str> {
        Some(match &self.action {
            Action::CloudConnect => "연결",
            Action::CloudDisconnect => "연결 해제",
            Action::CloudDetails(_) => "닫기",
            Action::CloudEdit(..) => "변경 내용 확인",
            Action::CloudConfirm(c) if c.after.is_none() => "실제 레코드 삭제",
            Action::CloudConfirm(_) => "Cloudflare에 적용",
            _ => return None,
        })
    }

    pub(super) fn dns_proxy_available(&self) -> bool {
        matches!(self.chosen(0), "A" | "AAAA" | "CNAME")
    }

    pub(super) fn show_dns_field(&self, i: usize) -> bool {
        if !matches!(self.action, Action::CloudEdit(..)) {
            return true;
        }
        match i {
            2 => !self.dns_proxy_available() || self.chosen(1) != "프록시",
            3 => self.chosen(0) == "MX",
            _ => true,
        }
    }
}

impl Dashboard {
    pub(super) fn prepare_cloud_form(&self, d: &mut Dialog, action: Action, cx: &mut App) -> bool {
        match action {
            Action::CloudConnect => {
                if self.cloud.client.is_some() {
                    return false;
                }
                d.title = "실제 Cloudflare 계정 연결".into();
                d.note = "관리할 도메인에만 Zone 읽기와 DNS 읽기 또는 편집 권한을 부여하세요. 토큰은 이 창에서만 사용합니다.".into();
                d.fields
                    .push(("API 토큰", Input::secret(cx, "Cloudflare API 토큰")));
                d.choice("앱에서 허용할 작업", &["조회만", "편집 허용"], "조회만");
            }
            Action::CloudDisconnect => {
                if self.cloud.busy.is_some() {
                    return false;
                }
                d.title = "Cloudflare 연결을 해제할까요?".into();
                d.note = "이 창에서 토큰과 조회 결과를 지웁니다. Cloudflare의 토큰과 DNS 레코드는 유지됩니다.".into();
            }
            Action::CloudDetails(record) => {
                d.title = "DNS 레코드 상세".into();
                d.note = record.fields.summary();
                if !record.editable() {
                    d.note
                        .push_str("\n\n이 레코드는 Cloudflare 관리 콘솔에서 편집하세요.");
                }
            }
            Action::CloudEdit(zone, old) => {
                if !self.cloud.can_edit(&zone, old.as_deref()) {
                    return false;
                }
                let data = old.as_ref().map(|r| &r.fields);
                d.title = if old.is_some() {
                    "DNS 레코드 편집"
                } else {
                    "DNS 레코드 추가"
                }
                .into();
                d.note = format!(
                    "Cloudflare  ·  {}\n루트는 @, 하위 도메인은 이름만 입력하세요. TTL은 1로 입력하면 자동입니다.",
                    zone.name
                );
                d.field("이름", data.map_or("", |f| f.name.as_str()), cx);
                d.field("값", data.map_or("", |f| f.content.as_str()), cx);
                d.field("TTL (초)", data.map_or(1, |f| f.ttl), cx);
                d.field(
                    "MX 우선순위",
                    data.and_then(|f| f.priority).unwrap_or(10),
                    cx,
                );
                d.choice("유형", &cf::TYPES, data.map_or("A", |f| f.kind.as_str()));
                d.choice(
                    "라우팅",
                    &["DNS 전용", "프록시"],
                    if data.is_some_and(|f| f.proxied == Some(true)) {
                        "프록시"
                    } else {
                        "DNS 전용"
                    },
                );
            }
            Action::CloudConfirm(change) => {
                if !self.cloud.can_edit(&change.zone, change.before.as_ref()) {
                    return false;
                }
                d.title = format!("실제 DNS 레코드 {} 확인", change.verb());
                d.note = format!(
                    "Cloudflare  ·  {}\n실제 서비스의 연결에 영향을 줄 수 있습니다.",
                    change.zone.name
                );
                if let Some(old) = &change.before {
                    d.note
                        .push_str(&format!("\n\n현재 레코드\n{}", old.fields.summary()));
                }
                if let Some(next) = &change.after {
                    d.note
                        .push_str(&format!("\n\n적용할 레코드\n{}", next.summary()));
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn submit_cloud_form(
        &mut self,
        d: &Dialog,
        cx: &mut Context<Self>,
    ) -> Result<Option<cf::Change>> {
        if self.page != Page::Dns || self.cloud.busy.is_some() {
            return Err("DNS 화면에서 요청 상태를 확인하세요.");
        }
        let value = |i: usize| d.fields[i].1.read(cx).text.as_str();
        match &d.action {
            Action::CloudConnect if self.cloud.client.is_none() => {
                let client = cf::Client::new(value(0).trim(), d.chosen(0) == "편집 허용")?;
                d.fields[0].1.update(cx, |f, c| f.set(String::new(), c));
                self.cloud_connect(client, cx);
            }
            Action::CloudDisconnect => self.cloud = Default::default(),
            Action::CloudEdit(zone, old) => {
                if !self.cloud.can_edit(zone, old.as_deref()) {
                    return Err("도메인과 레코드를 다시 선택하세요.");
                }
                let proxy = d.dns_proxy_available() && d.chosen(1) == "프록시";
                let draft = cf::Fields {
                    name: value(0).into(),
                    content: value(1).into(),
                    kind: d.chosen(0).into(),
                    ttl: if proxy {
                        1
                    } else {
                        value(2)
                            .trim()
                            .parse()
                            .map_err(|_| "TTL을 초 단위로 입력하세요.")?
                    },
                    proxied: d.dns_proxy_available().then_some(proxy),
                    priority: if d.chosen(0) == "MX" {
                        Some(
                            value(3)
                                .trim()
                                .parse()
                                .map_err(|_| "MX 우선순위는 0~65535 사이의 정수입니다.")?,
                        )
                    } else {
                        None
                    },
                }
                .prepare(zone)?;
                if old.as_ref().is_some_and(|r| r.fields == draft) {
                    return Err("변경된 값이 없습니다.");
                }
                return Ok(Some(cf::Change {
                    zone: zone.as_ref().clone(),
                    before: old.as_deref().cloned(),
                    after: Some(draft),
                }));
            }
            Action::CloudConfirm(change) => self.cloud_apply(*change.clone(), cx)?,
            _ => return Err("Cloudflare 연결을 다시 확인하세요."),
        }
        Ok(None)
    }
}
