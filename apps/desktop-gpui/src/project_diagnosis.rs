//! 배포 도구가 쓰는 단계 제목과 종료 문구를 짝지어 원문 위치를 안내한다.
//! 빌드 출력도 같은 표현을 포함할 수 있으므로 실제 상태나 복구 성공을 판단하지 않는다.
use super::*;

const RECOVERY: [(&str, &str); 3] = [
    (
        "컨테이너 복구 실패 · 서버에서 상태를 확인하세요.",
        "컨테이너",
    ),
    ("프록시 복구 실패 · Caddy를 확인하세요.", "프록시"),
    (
        "자동 배포 설정 복구 실패 · 사용자 타이머를 확인하세요.",
        "자동 배포",
    ),
];

struct Check {
    line: usize,
    title: &'static str,
    detail: &'static str,
    timeout: bool,
}

#[derive(Default)]
struct Findings {
    check: Option<Check>,
    recovery: [Option<usize>; RECOVERY.len()],
}

fn advice(step: &str) -> Option<(&'static str, &'static str)> {
    Some(match step {
        "GitHub 소스 다운로드" => (
            "GitHub 소스",
            "저장소 주소와 브랜치, 대상 서버의 읽기 권한을 확인하세요.",
        ),
        "Compose 구성 확인" => (
            "Compose 구성",
            "Compose 파일의 경로와 문법, 필수 환경 변수를 확인하세요.",
        ),
        "Docker 이미지 빌드" => (
            "Docker 빌드",
            "빌드 파일과 작업 경로, 오류 앞에 나온 빌드 출력을 확인하세요.",
        ),
        s if s
            .strip_prefix("이미지 가져오기 · ")
            .is_some_and(|name| !name.trim().is_empty()) =>
        {
            (
                "이미지 가져오기",
                "이미지 이름과 태그, 레지스트리 접근 권한을 확인하세요.",
            )
        }
        "컨테이너 교체 및 상태 확인" | "컨테이너 시작" | "컨테이너 중지" => {
            (
                "컨테이너 상태",
                "Docker에서 현재 실행 상태와 해당 컨테이너의 로그를 확인하세요.",
            )
        }
        "첫 배포 정리" | "이전 정지 상태 복구" => (
            "컨테이너 정리",
            "실행 현황에서 남은 컨테이너와 실행 상태를 확인하세요.",
        ),
        "Caddy 프록시 시작" | "Caddy 시작" | "전용 프록시 종료" | "도메인 및 인증서 설정 반영" => {
            (
                "프록시·도메인",
                "Caddy 로그와 도메인, 포트 사용 상태를 확인하세요.",
            )
        }
        "자동 배포 중지" | "사용자 systemd 설정 로드" | "브랜치 자동 배포 시작" => {
            (
                "자동 배포",
                "대상 서버에서 사용자 타이머의 상태와 자동 배포 설정을 확인하세요.",
            )
        }
        _ => return None,
    })
}

// 프록시 사전 점검은 명령의 단계 제목을 쓰지 않는다. 빌드 본문의 비슷한 문구는 제외한다.
pub(super) fn proxy_advice(text: &str) -> Option<(&'static str, &'static str)> {
    Some(match text {
        "전용 프록시 설정이 다릅니다. 다른 도메인과 Caddy 설정을 확인하세요." => {
            (
                "프록시 설정 확인",
                "Caddyfile의 도메인·포트를 저장된 설정과 비교하세요.",
            )
        }
        "재배포 중 프록시가 변경됐습니다. Caddy 설정을 확인하세요." => (
            "재배포 대상 확인",
            "Docker에서 전용 프록시의 ID와 실행 상태를 확인하세요.",
        ),
        "서버의 80·443 포트를 사용할 수 없습니다. 기존 프록시를 유지합니다." => {
            (
                "도메인 포트 확인",
                "80·443 포트를 사용 중인 서비스와 기존 프록시를 확인하세요.",
            )
        }
        "같은 이름의 외부 프록시가 있습니다. 기존 프록시를 유지합니다." => {
            (
                "전용 프록시 확인",
                "같은 이름의 컨테이너와 설정 파일을 이 앱이 관리하는지 확인하세요.",
            )
        }
        "도메인 프록시 확인 실패" | "도메인 프록시 확인 시간 초과" => (
            "프록시 조회",
            "대상 서버의 Docker 연결과 컨테이너 조회 권한을 확인하세요.",
        ),
        "Caddy 기동 확인 실패" | "Caddy 기동 확인 시간 초과" => (
            "Caddy 기동 확인",
            "Docker에서 전용 프록시의 실행 상태와 기동 로그를 확인하세요.",
        ),
        _ => return None,
    })
}

fn scan(lines: &[Line]) -> Findings {
    let mut findings = Findings::default();
    let mut stage = None;
    for (line, item) in lines.iter().enumerate() {
        let text = item.text.as_ref();
        if item.kind == Marker::Step {
            stage = text.strip_prefix("› ");
            continue;
        }
        if item.kind != Marker::Error {
            continue;
        }
        if let Some(i) = RECOVERY.iter().position(|(code, _)| *code == text) {
            findings.recovery[i] = Some(line);
            continue;
        }
        if findings.check.is_some() {
            continue;
        }
        let hint = proxy_advice(text).or_else(|| {
            // 단계별 실패는 제목이 잘린 로그나 다른 단계의 같은 문구와 연결하지 않는다.
            let step = stage?;
            match text.strip_prefix(step)? {
                " 실패" | " 시간 초과" => advice(step),
                _ => None,
            }
        });
        findings.check = hint.map(|(title, detail)| Check {
            line,
            title,
            detail,
            timeout: text.ends_with(" 시간 초과"),
        });
    }
    findings
}

fn location(title: &'static str, line: usize, cx: &Context<Dashboard>) -> impl IntoElement {
    control(("diagnostic-line", line), title, false)
        .role(gpui::Role::Button)
        .aria_label(format!("{title} · {}번째 줄 원문 보기", line + 1))
        .flex_shrink_0()
        .child(label(format!("{}번째 줄 ›", line + 1), 12., CPU))
        .on_click(cx.listener(move |this, _, w, cx| {
            if let Some(v) = &mut this.projects.log
                && v.show_findings(cx)
                && v.lines.get(line).is_some_and(|l| l.kind == Marker::Error)
            {
                v.scope = Some(Marker::Error);
                v.apply("");
                v.reveal(line);
                w.focus(&this.focus, cx);
                cx.notify();
            }
        }))
}

impl Viewer {
    fn show_findings(&self, cx: &Context<Dashboard>) -> bool {
        self.context.is_none()
            && self.stage.is_none()
            && self.scope.is_none()
            && self.repeats.is_none()
            && self.search.read(cx).text.trim().is_empty()
    }

    pub(super) fn diagnosis(&self, cx: &Context<Dashboard>) -> Option<(Div, Pixels)> {
        if !self.show_findings(cx) {
            return None;
        }
        let result = scan(&self.lines);
        let recovery = result.recovery.iter().any(Option::is_some);
        if !recovery && result.check.is_none() {
            return None;
        }
        let mut box_height = px(26.);
        let mut area = col()
            .p(px(10.))
            .gap(px(7.))
            .rounded(px(8.))
            .bg(rgb(0xfff7ed));
        if let Some(check) = result.check {
            let status = if check.timeout {
                "시간 초과"
            } else {
                "실패"
            };
            area = area
                .child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(
                            label(
                                format!("점검 단서  ·  {} {status}", check.title),
                                13.,
                                0x914014,
                            )
                            .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(div().ml_auto().child(location("오류 후보", check.line, cx))),
                )
                .child(label(check.detail, 12., INK));
            box_height += px(56.);
        }
        if recovery {
            let mut links = row().gap(px(5.)).flex_wrap().justify_end().child(
                label("복구 실패 문구", 13., 0xa4392f)
                    .font_weight(FontWeight::SEMIBOLD)
                    .mr_auto(),
            );
            for ((_, title), line) in RECOVERY.into_iter().zip(result.recovery) {
                if let Some(n) = line {
                    links = links.child(location(title, n, cx));
                }
            }
            area = area.child(links);
            box_height += px(37.);
        }
        Some((area, box_height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_preflight_is_searchable_without_a_step_and_keeps_the_original_line() {
        for (text, title) in [
            (
                "전용 프록시 설정이 다릅니다. 다른 도메인과 Caddy 설정을 확인하세요.",
                "프록시 설정 확인",
            ),
            (
                "재배포 중 프록시가 변경됐습니다. Caddy 설정을 확인하세요.",
                "재배포 대상 확인",
            ),
            (
                "서버의 80·443 포트를 사용할 수 없습니다. 기존 프록시를 유지합니다.",
                "도메인 포트 확인",
            ),
            (
                "같은 이름의 외부 프록시가 있습니다. 기존 프록시를 유지합니다.",
                "전용 프록시 확인",
            ),
            ("도메인 프록시 확인 실패", "프록시 조회"),
            ("도메인 프록시 확인 시간 초과", "프록시 조회"),
            ("Caddy 기동 확인 실패", "Caddy 기동 확인"),
            ("Caddy 기동 확인 시간 초과", "Caddy 기동 확인"),
        ] {
            let log = [
                "시작",
                text,
                "› 첫 배포 정리",
                "첫 배포 정리 실패",
                RECOVERY[1].0,
            ];
            let lines = Line::read(&log.join("\r\n"));
            let result = scan(&lines);
            let hint = result.check.expect(text);
            assert_eq!(hint.title, title);
            assert_eq!(hint.line, 1);
            assert_eq!(lines[hint.line].text.as_ref(), text);
            assert_eq!(hint.timeout, text.ends_with(" 시간 초과"));
            assert_eq!(Line::select(&lines, Some(Marker::Error), ""), [1, 3, 4]);
            assert_eq!(result.recovery, [None, Some(4), None]);
            for sample in [format!("예시 {text}"), format!("{text} (참고)")] {
                assert!(scan(&Line::read(&sample)).check.is_none(), "{sample}");
            }
        }
    }

    #[test]
    fn proxy_notes_neither_replace_an_earlier_failure_nor_match_fragments() {
        let conflict = "재배포 중 프록시가 변경됐습니다. Caddy 설정을 확인하세요.";
        let log = format!("› Docker 이미지 빌드\nDocker 이미지 빌드 실패\n{conflict}");
        assert_eq!(scan(&Line::read(&log)).check.unwrap().title, "Docker 빌드");
        let examples = format!("예시 {conflict}\n{conflict} (참고)\nCaddy 설정을 확인하세요.");
        let lines = Line::read(&examples);
        assert!(Line::select(&lines, Some(Marker::Error), "").is_empty());
        assert!(scan(&lines).check.is_none());
    }

    #[test]
    fn stage_and_its_exact_termination_share_a_source_position() {
        for (stage, expected) in [
            ("GitHub 소스 다운로드", "GitHub 소스"),
            ("Compose 구성 확인", "Compose 구성"),
            ("이미지 가져오기 · api-1", "이미지 가져오기"),
            ("Docker 이미지 빌드", "Docker 빌드"),
            ("컨테이너 교체 및 상태 확인", "컨테이너 상태"),
            ("컨테이너 시작", "컨테이너 상태"),
            ("컨테이너 중지", "컨테이너 상태"),
            ("첫 배포 정리", "컨테이너 정리"),
            ("이전 정지 상태 복구", "컨테이너 정리"),
            ("도메인 및 인증서 설정 반영", "프록시·도메인"),
            ("브랜치 자동 배포 시작", "자동 배포"),
        ] {
            for reason in ["실패", "시간 초과"] {
                let lines = Line::read(&format!(
                    "› {stage}\r\n[보호된 로그]\nerror: 503\n{stage} {reason}"
                ));
                let hint = scan(&lines).check.unwrap();
                assert_eq!(
                    (hint.title, hint.line, hint.timeout),
                    (expected, 3, reason == "시간 초과")
                );
                assert!(!hint.detail.contains("api-1"));
            }
        }
    }

    #[test]
    fn missing_or_different_stage_does_not_infer_which_task_failed() {
        for log in [
            "Docker 이미지 빌드 실패",
            "› Docker 이미지 빌드\n› 다른 단계\nDocker 이미지 빌드 실패",
            "› Docker 이미지 빌드\nFailed to build\nDocker 이미지 빌드 실패 후 성공",
            "› 이미지 가져오기 · api\n이미지 가져오기 · api-v2 실패",
            "› 이미지 가져오기 · \n이미지 가져오기 ·  실패",
            "› 배포\n배포 실패",
            "› Compose 구성 확인\n[보호된 로그]",
            "프록시 복구 실패 · Caddy를 확인하세요. 예시",
        ] {
            let result = scan(&Line::read(log));
            assert!(result.check.is_none(), "{log}");
            assert_eq!(result.recovery, [None; 3]);
        }
    }

    #[test]
    fn recovery_markers_do_not_overwrite_the_first_matching_failure() {
        let log = [
            "› 컨테이너 교체 및 상태 확인",
            "컨테이너 교체 및 상태 확인 실패",
            "› 첫 배포 정리",
            "첫 배포 정리 시간 초과",
            RECOVERY[0].0,
            RECOVERY[1].0,
            RECOVERY[2].0,
            RECOVERY[1].0,
        ];
        let findings = scan(&Line::read(&log.join("\n")));
        let hint = findings.check.unwrap();
        assert_eq!(hint.line, 1);
        assert!(!hint.timeout);
        assert_eq!(findings.recovery, [Some(4), Some(7), Some(6)]);
        let tail = scan(&Line::read(RECOVERY[2].0));
        assert!(tail.check.is_none());
        assert_eq!(tail.recovery, [None, None, Some(0)]);
    }
}
