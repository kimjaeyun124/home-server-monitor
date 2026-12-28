//! 설정에서 보여 준 항목만 공유한다. 원본 응답, 주소, 오류 본문은 요약에 넣지 않는다.
use super::*;
use crate::ubuntu::clock;

struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
}

impl Check {
    fn measurement(
        name: &'static str,
        status: &'static str,
        stamp: Option<&str>,
        metrics: Option<[Option<f32>; 3]>,
    ) -> Self {
        let detail = match (status, stamp, metrics) {
            ("연결됨", Some(t), Some([cpu, temp, ram])) => {
                let mut fields = vec![t.to_owned()];
                for (name, reading, unit) in
                    [("CPU", cpu, "%"), ("온도", temp, "°C"), ("램", ram, "%")]
                {
                    if let Some(value) = reading.filter(|v| v.is_finite()) {
                        fields.push(format!("{name} {value:.1}{unit}"));
                    }
                }
                if fields.len() == 1 {
                    fields.push("상세 수치 없음".into());
                }
                fields.join("  ·  ")
            }
            (_, Some(t), _) => format!("이전 측정 {t}"),
            _ => "측정값 없음".into(),
        };
        Self {
            name,
            status,
            detail,
        }
    }

    fn view(&self) -> Div {
        let color = match self.status {
            "연결됨" | "조회 완료" => GREEN,
            "연결 중" | "처리 중" | "측정 중" => CPU,
            "미연결" | "일시 정지" => MUTED,
            _ => ORANGE,
        };
        row()
            .w_full()
            .flex_wrap()
            .gap_x(px(10.))
            .gap_y(px(4.))
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(9.))
            .child(
                row()
                    .gap(px(7.))
                    .flex_shrink_0()
                    .child(bold(self.name, 13.).w(px(102.)))
                    .child(dot(color))
                    .child(label(self.status, 12., color)),
            )
            .child(label(self.detail.clone(), 12., MUTED).ml_auto())
    }
}

fn checks(m: &Monitor, cloud: &dns_page::State) -> Vec<Check> {
    let mut checks = Vec::new();
    let p = &m.pve;
    if p.active {
        let status = p.status(m.paused);
        let detail = match p.updated.as_deref() {
            Some(t) if p.previous_inventory(m.paused) => format!("이전 목록 {t}"),
            Some(t) => format!("{t}  ·  {}", p.summary()),
            None => "목록 없음".into(),
        };
        checks.push(Check {
            name: "Proxmox 목록",
            status,
            detail,
        });
        let node = &p.node;
        checks.push(Check::measurement(
            "본체 SSH",
            if !m.paused && p.error.is_some() {
                "조회 보류"
            } else if !m.paused && node.expired() {
                "측정 지연"
            } else {
                p.node_status(m.paused)
            },
            node.updated.as_deref(),
            node.metrics(),
        ));
    } else if let Some(live) = &m.live {
        let sample = live.latest.as_ref();
        checks.push(Check::measurement(
            "Ubuntu 측정",
            live.status(m.paused),
            sample.map(|s| clock(s.collected_at)).as_deref(),
            sample.map(|s| s.metrics()),
        ));
    }
    let (status, count) = cloud.lookup_summary();
    let detail = match count {
        Some(n) if status == "조회 완료" => {
            let mode = if cloud.writable() {
                "편집 허용"
            } else {
                "조회만"
            };
            format!("도메인 {n}개  ·  앱 권한 {mode}")
        }
        Some(n) => format!("이전 목록 {n}개"),
        None => "도메인 목록 없음".into(),
    };
    let detail = if let Some(at) = cloud.last_check {
        format!("{}  ·  {detail}", clock(at))
    } else {
        detail
    };
    checks.push(Check {
        name: "Cloudflare",
        status,
        detail,
    });
    checks
}

fn summary(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| format!("{}  ·  {}  ·  {}", c.name, c.status, c.detail))
        .collect::<Vec<_>>()
        .join("\n")
}

impl Dashboard {
    pub(super) fn connection_card(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let items = checks(m, &self.cloud);
        let text = summary(&items);
        card()
            .p(px(16.))
            .gap(px(9.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(bold("연결 상태", 15.))
                    .child(label("최근 조회 기준  ·  한국 시간", 12., MUTED))
                    .child(
                        button("copy-connections", "요약 복사", true)
                            .ml_auto()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    text.clone(),
                                ));
                                this.status_copied_at =
                                    Some(clock(time::OffsetDateTime::now_utc()));
                                cx.notify();
                            })),
                    ),
            )
            .children(items.iter().map(Check::view))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(label(
                        "복사할 때 서버 주소와 도메인 이름은 제외합니다.",
                        11.,
                        MUTED,
                    ))
                    .when_some(self.status_copied_at.as_ref(), |r, time| {
                        r.child(label(format!("마지막 복사 {time}"), 11., GREEN).ml_auto())
                    }),
            )
    }
}
