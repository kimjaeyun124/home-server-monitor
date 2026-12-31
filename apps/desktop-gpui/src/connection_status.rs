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
            "연결 중" | "처리 중" | "측정 중" | "목록 재조회 중" => CPU,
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

/// 설정의 요약을 첫 창의 기존 측정 알림에서만 출력한다. 별도 조회는 만들지 않는다.
pub(super) struct Startup {
    start: std::time::Instant,
    measured: Vec<String>,
    failure_shown: bool,
}

impl Startup {
    pub(super) fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
            measured: Vec::new(),
            failure_shown: false,
        }
    }

    pub(super) fn finished_after_update(
        &mut self,
        m: &Monitor,
        cloud: &dns_page::State,
        mut output: impl std::io::Write,
    ) -> bool {
        if self.start.elapsed().as_secs() >= 60 || self.measured.len() >= 3 {
            return true;
        }
        if m.paused || cloud.busy.is_some() {
            return false;
        }
        let p = &m.pve;
        let stamp = if p.active {
            if p.error.is_some() || p.node.error.is_some() {
                None
            } else if p.updated.is_none() || p.node.latest.is_none() || p.node.expired() {
                return false;
            } else {
                p.node.updated.clone()
            }
        } else if let Some(live) = &m.live {
            if p.busy.is_some() {
                return false;
            }
            if live.error.is_some() {
                None
            } else if let Some(sample) = &live.latest {
                Some(clock(sample.collected_at))
            } else {
                return false;
            }
        } else {
            return false;
        };

        // 목록과 본체가 차례로 도착해도 같은 본체 측정값은 한 번만 센다.
        let title = if let Some(at) = stamp {
            if self.measured.contains(&at) {
                return false;
            }
            self.measured.push(at);
            format!("측정 {}/3", self.measured.len())
        } else if !self.failure_shown {
            self.failure_shown = true;
            "서버 조회 확인 필요".into()
        } else {
            return false;
        };
        let body = summary(&checks(m, cloud));
        // 호출자가 파이프를 먼저 닫아도 대시보드와 측정은 계속 유지한다.
        writeln!(output, "[연결 상태 · {title} · KST]\n{body}").is_err() || self.measured.len() >= 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_or_failed_measurement_shares_only_its_previous_time() {
        for status in ["일시 정지", "측정 지연", "SSH 조회 실패", "재시도 중"] {
            let check = Check::measurement(
                "본체 SSH",
                status,
                Some("03:14:15"),
                Some([Some(91.), None, Some(72.)]),
            );
            assert_eq!(check.detail, "이전 측정 03:14:15");
        }
    }

    #[test]
    fn a_missing_temperature_does_not_hide_cpu_or_appear_as_zero() {
        let check = Check::measurement(
            "본체 SSH",
            "연결됨",
            Some("12:00:25"),
            Some([Some(0.), None, Some(31.5)]),
        );
        assert_eq!(check.detail, "12:00:25  ·  CPU 0.0%  ·  램 31.5%");
    }

    #[test]
    fn a_failed_inventory_never_reports_cached_counts_or_error_contents() {
        let mut m = Monitor::demo();
        m.pve.active = true;
        m.pve.set_test_inventory_time("02:22:03");
        m.pve.error = Some("private.example:8006");
        let report = summary(&checks(&m, &dns_page::State::default()));
        assert!(report.contains("연결 실패  ·  이전 목록 02:22:03"));
        assert!(report.contains("본체 SSH  ·  조회 보류"));
        for private in ["private.example", "VM ", "LXC ", "앱 권한"] {
            assert!(!report.contains(private));
        }
    }

    fn reading(second: u8) -> Monitor {
        let mut m = Monitor::demo();
        let mut live = crate::ubuntu::Live::default();
        live.latest = Some(
            serde_json::from_value(serde_json::json!({
                "collectedAt":format!("2026-01-01T15:00:{second:02}Z"),
                "system":{"hostname":"private.example","operatingSystem":"Ubuntu",
                          "cpu":{"usagePercent":14},"memory":{"usagePercent":31}}
            }))
            .unwrap(),
        );
        m.live = Some(live);
        m
    }

    #[test]
    fn report_counts_three_different_measurements_even_if_all_values_repeat() {
        let cloud = dns_page::State::default();
        let mut status = Startup::new();
        let mut out = Vec::new();
        for second in [1, 1, 2, 1, 3, 4] {
            let done = status.finished_after_update(&reading(second), &cloud, &mut out);
            assert_eq!(done, second >= 3);
        }
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.matches("Ubuntu 측정").count(), 3);
        assert!(out.contains("00:00:03"));
        assert!(!out.contains("00:00:04") && !out.contains("private.example"));
    }

    #[test]
    fn startup_ignores_demo_pause_and_loading_then_expires() {
        let mut cloud = dns_page::State::default();
        let mut status = Startup::new();
        let mut out = Vec::new();
        assert!(!status.finished_after_update(&Monitor::demo(), &cloud, &mut out));
        let mut m = reading(1);
        m.paused = true;
        assert!(!status.finished_after_update(&m, &cloud, &mut out));
        m.paused = false;
        cloud.busy = Some("자동 연결 중");
        assert!(!status.finished_after_update(&m, &cloud, &mut out));
        cloud.busy = None;
        status.start -= std::time::Duration::from_secs(61);
        assert!(status.finished_after_update(&m, &cloud, &mut out));
        assert!(out.is_empty());
    }

    #[test]
    fn one_warning_does_not_consume_a_sample_after_recovery() {
        let mut m = reading(1);
        let cloud = dns_page::State::default();
        let mut status = Startup::new();
        let mut out = Vec::new();
        m.live.as_mut().unwrap().error = Some(crate::ubuntu::Failure::Interrupted);
        for _ in 0..3 {
            assert!(!status.finished_after_update(&m, &cloud, &mut out));
        }
        assert!(!status.finished_after_update(&reading(2), &cloud, &mut out));
        let out = String::from_utf8(out).unwrap();
        assert_eq!(out.matches("서버 조회 확인 필요").count(), 1);
        assert!(out.contains("측정 1/3"));
    }

    #[test]
    fn a_closed_output_stops_only_the_report() {
        let mut out = [0u8; 0];
        assert!(Startup::new().finished_after_update(
            &reading(1),
            &dns_page::State::default(),
            &mut out[..]
        ));
    }
}
