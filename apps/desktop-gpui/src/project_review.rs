//! 확인 화면에는 공개 설정과 변경한 변수의 이름만 표시한다. 저장된 값과의 비교는 불가능하다.
use super::*;

// 실패로 활성 설정이 없어도 같은 이름의 이력은 그대로 이어진다.
pub(super) fn name_notice(project: &Project, editing: bool) -> Option<&'static str> {
    if project.runtime == Some(Runtime::Conflict) {
        return Some(
            "같은 이름의 Docker 리소스가 관리 대상과 다릅니다. 실행 현황에서 먼저 확인하세요.",
        );
    }
    if project.config.is_some() {
        return (!editing).then_some(
            "이미 배포된 이름입니다. 다른 이름을 쓰거나 목록에서 기존 프로젝트를 선택하세요.",
        );
    }
    if project
        .history
        .first()
        .is_some_and(|e| e.status == "진행 중")
    {
        return Some(
            "이 이름으로 진행 중인 작업이 표시됩니다. 목록을 새로고침해 결과를 먼저 확인하세요.",
        );
    }
    Some(if editing {
        "활성 버전이 없습니다. 기존 이력은 이어지며 배포 설정과 환경 변수는 이번 입력만 사용합니다."
    } else {
        "같은 이름의 배포 이력이 있습니다. 이대로 배포하면 기존 이력에 추가됩니다. 별도 프로젝트에는 다른 이름을 쓰세요."
    })
}

pub(super) fn baseline<'a>(
    current: Option<&'a Spec>,
    generation: &str,
) -> Result<Option<&'a Spec>, &'static str> {
    match current {
        None if generation.is_empty() => Ok(None),
        Some(_) if generation.is_empty() => Err(
            "같은 이름으로 배포한 프로젝트가 있습니다. 이름을 바꾸거나 기존 프로젝트를 선택하세요.",
        ),
        Some(s) if s.generation == generation => Ok(Some(s)),
        _ => {
            Err("편집을 시작할 때의 설정과 현재 목록이 다릅니다. 목록을 다시 조회한 뒤 확인하세요.")
        }
    }
}

#[derive(Default, PartialEq, Debug)]
struct Variables {
    added: usize,
    entered: usize,
    kept: usize,
    removed: usize,
}

const NAMES_PER_PAGE: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Removed,
    Entered,
    Added,
}

fn changes<'a>(old: Option<&'a Spec>, next: &'a Spec) -> impl Iterator<Item = (Change, &'a str)> {
    // 삭제 예정인 항목부터 표시한다. 같은 종류의 이름은 Spec의 정렬 순서를 유지한다.
    let existing = old.into_iter().flat_map(|s| s.env.keys());
    let removed = existing
        .clone()
        .filter(|k| !next.env.contains_key(*k))
        .map(|k| (Change::Removed, k));
    let entered = existing
        .filter(|k| matches!(next.env.get(*k), Some(Some(_))))
        .map(|k| (Change::Entered, k));
    let added = next
        .env
        .keys()
        .filter(move |k| !old.is_some_and(|s| s.env.contains_key(*k)))
        .map(|k| (Change::Added, k));
    removed.chain(entered).chain(added).map(|(kind, key)| {
        // 편집기 밖에서 온 기존 설정도 KEY=VALUE 등의 문자열을 이름으로 노출하지 않는다.
        let valid = key.len() <= 128
            && key
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        (kind, if valid { key.as_str() } else { "" })
    })
}

fn variables(old: Option<&Spec>, next: &Spec) -> Variables {
    let mut counts = Variables::default();
    for (kind, _) in changes(old, next) {
        match kind {
            Change::Removed => counts.removed += 1,
            Change::Entered => counts.entered += 1,
            Change::Added => counts.added += 1,
        }
    }
    counts.kept = next.env.len() - counts.added - counts.entered;
    counts
}

fn name_button(title: &'static str, page: Option<usize>, cx: &Context<Dashboard>) -> Stateful<Div> {
    control(title, title, false).on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
        if event.click_count() == 1
            && let Some(origin) = &mut this.projects.review_origin
        {
            origin.variable_page = page;
            cx.notify();
        }
    }))
}

fn name_list(
    old: Option<&Spec>,
    next: &Spec,
    page: usize,
    total: usize,
    cx: &Context<Dashboard>,
) -> Div {
    let pages = total.div_ceil(NAMES_PER_PAGE);
    let page = page.min(pages.saturating_sub(1));
    let start = page * NAMES_PER_PAGE;
    let mut list = col()
        .gap(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(LINE))
        .p(px(10.));
    if pages > 1 {
        list = list.child(
            row()
                .gap(px(8.))
                .child(
                    label(
                        format!(
                            "변경 {}–{} / {total}개",
                            start + 1,
                            total.min(start + NAMES_PER_PAGE)
                        ),
                        12.,
                        MUTED,
                    )
                    .flex_1(),
                )
                .child(if page > 0 {
                    name_button("이전", Some(page - 1), cx)
                } else {
                    control("first-variable-page", "이전", false)
                        .opacity(0.38)
                        .cursor_default()
                })
                .child(if page + 1 < pages {
                    name_button("다음", Some(page + 1), cx)
                } else {
                    control("last-variable-page", "다음", false)
                        .opacity(0.38)
                        .cursor_default()
                }),
        );
    }
    for (i, (kind, name)) in changes(old, next)
        .skip(start)
        .take(NAMES_PER_PAGE)
        .enumerate()
    {
        let (verb, color) = match kind {
            Change::Removed => ("삭제 예정", ORANGE),
            Change::Entered => ("값 재입력", CPU),
            Change::Added => ("추가", GREEN),
        };
        let key = if name.is_empty() {
            "이름 숨김"
        } else {
            name
        };
        list = list.child(
            row()
                .min_h(px(31.))
                .gap(px(8.))
                .child(
                    label(verb, 12., color)
                        .font_weight(FontWeight::SEMIBOLD)
                        .w(px(66.))
                        .flex_shrink_0(),
                )
                .child(label(key.to_owned(), 13., INK).min_w_0().flex_1())
                .when(kind != Change::Removed && !name.is_empty(), |v| {
                    let key = name.to_owned();
                    v.child(
                        control(("review-variable", start + i), "수정", false)
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                                if e.click_count() == 1 {
                                    this.return_to_variable(&key, w, cx);
                                }
                            })),
                    )
                }),
        );
    }
    list
}

pub(super) fn source(spec: &Spec) -> String {
    if spec.kind == Kind::Yaml {
        return if spec.yaml.is_some() {
            "입력한 YAML"
        } else {
            "저장된 YAML"
        }
        .into();
    }
    // 입력 직후에는 서버에서 주소 형식을 검증하기 전이다.
    let path = spec
        .source
        .strip_prefix("git@github.com:")
        .unwrap_or(&spec.source);
    if path.contains(['?', '#'])
        || path
            .split_once('@')
            .is_some_and(|(_, tail)| !tail.starts_with("sha256:"))
    {
        return "주소 형식을 확인하세요".into();
    }
    spec.source.clone()
}

// 도메인 없는 Compose는 양식의 포트와 무관하게 파일에서 게시 포트를 정한다.
pub(super) fn route_port(spec: &Spec) -> Option<u16> {
    (spec.port != 0 && (!spec.kind.compose() || !spec.domain.is_empty())).then_some(spec.port)
}

fn settings(s: &Spec) -> [(&'static str, String); 8] {
    let domain = if s.domain.is_empty() {
        String::new()
    } else {
        format!("{}://{}", if s.https { "https" } else { "http" }, s.domain)
    };
    [
        ("배포 방식", s.kind.title().into()),
        ("소스", source(s)),
        ("브랜치", s.branch.clone()),
        ("빌드·구성 파일", s.file.clone()),
        (
            "컨테이너 포트",
            if s.kind.compose() {
                "Compose에서 지정".into()
            } else {
                s.internal.to_string()
            },
        ),
        (
            "서버 포트",
            match route_port(s) {
                Some(port) => port.to_string(),
                None if s.kind.compose() => "Compose 파일 확인".into(),
                None => String::new(),
            },
        ),
        ("도메인", domain),
        ("자동 배포", if s.auto { "켜짐" } else { "꺼짐" }.into()),
    ]
}

fn field_row(title: &'static str, before: Option<&str>, after: &str, header: bool) -> Div {
    let changed = !header && before.is_some_and(|v| v != after);
    let cell = |text: &str, color| {
        label(
            if text.is_empty() {
                "—".to_string()
            } else {
                text.to_owned()
            },
            12.,
            color,
        )
        .flex_1()
        .min_w_0()
    };
    let next = if changed && after.is_empty() {
        "해제"
    } else {
        after
    };
    row()
        .gap(px(10.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(5.))
        .when(header, |v| v.bg(rgb(0xf5f8fd)))
        .child(label(title, 12., MUTED).w(px(92.)).flex_shrink_0())
        .when_some(before, |row, prev| row.child(cell(prev, MUTED)))
        .child(
            cell(
                next,
                if changed {
                    if after.is_empty() { ORANGE } else { CPU }
                } else {
                    INK
                },
            )
            .when(changed || header, |v| v.font_weight(FontWeight::SEMIBOLD)),
        )
}

#[derive(Clone, Copy)]
pub(super) enum Binding {
    Domain,
    Port,
}

impl Binding {
    fn owners<'a>(self, projects: &'a [Project], editing: &str, next: &Spec) -> Vec<&'a Project> {
        let port = route_port(next);
        projects
            .iter()
            .filter(|p| {
                p.name != editing
                    && p.config.as_ref().is_some_and(|spec| match self {
                        Self::Domain => {
                            !next.domain.is_empty()
                                && spec.domain.eq_ignore_ascii_case(&next.domain)
                        }
                        Self::Port => port.is_some() && route_port(spec) == port,
                    })
            })
            .collect()
    }
}

pub(super) fn port_candidate(projects: &[Project], editing: &str, next: &Spec) -> Option<u16> {
    // Compose의 실제 게시 포트는 파일에 있으므로 양식의 숫자만 바꾸면 불일치한다.
    if next.kind.compose()
        || next.port < 1024
        || Binding::Port.owners(projects, editing, next).is_empty()
    {
        return None;
    }
    let reserved: std::collections::BTreeSet<_> = projects
        .iter()
        .filter_map(|p| p.config.as_ref().and_then(route_port))
        .collect();
    // 같은 거리라면 큰 번호를 먼저 고른다. 범위 양 끝에서 반대편으로 넘어가지 않는다.
    (1..=u16::MAX - 1024)
        .flat_map(|delta| [next.port.checked_add(delta), next.port.checked_sub(delta)])
        .flatten()
        .find(|n| *n >= 1024 && !reserved.contains(n))
}

pub(super) fn overlaps(
    projects: &[Project],
    editing: &str,
    next: &Spec,
    cx: &Context<Dashboard>,
) -> Option<Div> {
    if route_port(next).is_none() && next.domain.is_empty() {
        return None;
    }
    let mut rows = Vec::new();
    for binding in [Binding::Domain, Binding::Port] {
        let owners = binding.owners(projects, editing, next);
        if owners.is_empty() {
            continue;
        }
        let (field, title, id) = match binding {
            Binding::Domain => ("도메인".to_owned(), "도메인 수정", "correct-domain"),
            Binding::Port => (format!("포트 {}", next.port), "포트 수정", "correct-port"),
        };
        // 중지된 앱도 다시 시작할 때 같은 포트를 요구할 수 있다.
        let mut names = owners
            .iter()
            .take(3)
            .map(|p| {
                let state = match p.runtime {
                    Some(Runtime::Running) => "실행 중",
                    Some(Runtime::Partial) => "일부 실행 또는 상태 확인 필요",
                    Some(Runtime::Stopped) => "정지",
                    Some(Runtime::Missing) => "컨테이너 없음",
                    Some(Runtime::Conflict) => "관리 대상 불일치",
                    None => "상태 미확인",
                };
                format!("{} ({state})", p.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        if owners.len() > 3 {
            names.push_str(&format!(" 외 {}개", owners.len() - 3));
        }
        rows.push(
            row()
                .gap(px(9.))
                .child(bold(field, 13.).w(px(88.)).flex_shrink_0())
                .child(label(names, 13., INK).flex_1().min_w_0())
                .child(control(id, title, false).flex_shrink_0().on_click(
                    cx.listener(move |this, _, w, cx| this.return_to_binding(binding, w, cx)),
                )),
        );
    }
    if rows.is_empty() {
        let uses_compose = projects
            .iter()
            .any(|p| p.name != editing && p.config.as_ref().is_some_and(|s| s.kind.compose()));
        return (uses_compose && route_port(next).is_some()).then(|| {
            label(
                "다른 프로젝트의 Compose 파일에서 같은 포트를 게시하는지 확인하세요.",
                12.,
                MUTED,
            )
        });
    }
    if let Some(port) = port_candidate(projects, editing, next) {
        rows.push(
            row()
                .gap(px(9.))
                .flex_wrap()
                .child(bold(format!("후보 {port}"), 13.).w(px(88.)).flex_shrink_0())
                .child(
                    label(
                        "설정에 없는 번호입니다. 선택하면 양식으로 돌아갑니다.",
                        12.,
                        0x784f30,
                    )
                    .flex_1()
                    .min_w_0(),
                )
                .child(
                    control("suggested-port", "후보 입력", false)
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                            if e.click_count() == 1 {
                                this.apply_port_candidate(port, w, cx);
                            }
                        })),
                ),
        );
    }
    Some(col().gap(px(5.)).rounded(px(9.)).p(px(12.)).bg(rgb(0xfff5e9))
        .child(label("다른 프로젝트와 겹치는 설정", 13., 0x88420f).font_weight(FontWeight::SEMIBOLD))
        .children(rows)
        .child(label("중지된 프로젝트를 포함해 같은 서버의 설정을 비교했습니다. Compose 파일의 게시 포트와 실제 사용 여부는 따로 확인하세요.", 12., 0x784f30)))
}

pub(super) fn publish(
    old: Option<&Spec>,
    next: &Spec,
    page: Option<usize>,
    cx: &Context<Dashboard>,
) -> Div {
    let previous = old.map(settings);
    let mut fields = col().child(field_row(
        "항목",
        old.map(|_| "현재 설정"),
        if old.is_some() {
            "적용 예정"
        } else {
            "새 배포 설정"
        },
        true,
    ));
    for (i, (title, after)) in settings(next).iter().enumerate() {
        let before = previous.as_ref().map(|rows| rows[i].1.as_str());
        if !after.is_empty() || before.is_some_and(|s| !s.is_empty()) {
            fields = fields.child(field_row(title, before, after, false));
        }
    }
    let count = variables(old, next);
    let total = count.added + count.entered + count.removed;
    let mut summary = col().gap(px(8.)).child(fields).child(
        row()
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(9.))
            .gap(px(10.))
            .flex_wrap()
            .child(bold(
                match old {
                    Some(before) if before.env.len() != next.env.len() => {
                        format!("환경 변수 {}개 → {}개", before.env.len(), next.env.len())
                    }
                    _ => format!("환경 변수 {}개", next.env.len()),
                },
                13.,
            ))
            .child(label(
                format!(
                    "유지 {}  ·  추가 {}  ·  값 재입력 {}",
                    count.kept, count.added, count.entered
                ),
                12.,
                MUTED,
            ))
            .when(count.removed > 0, |v| {
                v.child(
                    label(format!("삭제 {}개", count.removed), 12., ORANGE)
                        .font_weight(FontWeight::SEMIBOLD),
                )
            })
            .when(total > 0, |v| {
                v.child(if page.is_some() {
                    name_button("이름 접기", None, cx)
                } else {
                    name_button("변수 이름 보기", Some(0), cx)
                })
            }),
    );
    if let Some(page) = page
        && total > 0
    {
        summary = summary.child(name_list(old, next, page, total, cx));
    }
    if next.kind.compose() {
        summary = summary.child(label(
            "포트 공개는 Compose 설정을 따릅니다. 환경 변수는 파일 내 치환에 사용됩니다.",
            12.,
            MUTED,
        ));
    }
    if !next.domain.is_empty() {
        summary = summary.child(label(
            "도메인 연결에 사용하는 전용 Caddy가 서버의 80·443 포트를 사용합니다.",
            12.,
            ORANGE,
        ));
    } else if old.is_some_and(|s| !s.domain.is_empty()) {
        summary = summary.child(label(
            "기존 도메인 연결을 해제합니다. DNS 레코드는 유지됩니다.",
            12.,
            ORANGE,
        ));
    }
    if next.auto {
        summary = summary.child(label(
            "서버의 사용자 타이머가 이 브랜치의 새 코드를 추가 확인 없이 배포합니다.",
            12.,
            ORANGE,
        ));
    } else if old.is_some_and(|s| s.auto) {
        summary = summary.child(label("이 프로젝트의 자동 배포가 중지됩니다.", 12., ORANGE));
    }
    summary
}

fn version(project: &Project, release: &str, zone: Zone) -> String {
    project
        .history
        .iter()
        .find(|e| e.id == release && e.release == release && e.status == "성공")
        .map_or_else(
            || release.to_string(),
            |e| {
                format!(
                    "{}  ·  {}  ·  {}",
                    e.version,
                    zone.display(&e.time),
                    release
                )
            },
        )
}

pub(super) fn rollback(project: &Project, target: &str, zone: Zone) -> Div {
    let (summary, failure) = project_versions::rollback_activity(project, target, zone);
    let current = project
        .config
        .as_ref()
        .map(|s| version(project, &s.release, zone));
    col()
        .gap(px(6.))
        .when_some(current, |v, now| {
            v.child(field_row("현재 버전", None, &now, false))
        })
        .child(field_row(
            "복원할 버전",
            None,
            &version(project, target, zone),
            true,
        ))
        .child(label(summary, 12., MUTED).px(px(10.)))
        .when_some(failure, |v, message| {
            v.child(label(message, 12., ORANGE).px(px(10.)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(name: &str, port: u16, domain: &str) -> Project {
        Project {
            name: name.into(),
            config: Some(Spec {
                port,
                domain: domain.into(),
                internal: 8080,
                ..Default::default()
            }),
            history: vec![],
            runtime: Some(Runtime::Stopped),
        }
    }

    #[test]
    fn active_names_only_need_a_warning_when_used_as_new() {
        let existing = listed("api", 8080, "demo.test");
        assert!(name_notice(&existing, true).is_none());
        assert!(name_notice(&existing, false).unwrap().contains("이미 배포"));
    }

    #[test]
    fn inactive_project_history_is_distinct_from_conflicting_container_ownership() {
        let mut old = listed("api", 0, "");
        old.config = None;
        old.runtime = Some(Runtime::Missing);
        old.history.push(crate::deploy_client::Event {
            id: "event".into(),
            time: String::new(),
            release: "event".into(),
            version: "a".into(),
            action: "배포".into(),
            status: "실패".into(),
        });
        assert!(name_notice(&old, true).unwrap().contains("이번 입력"));
        assert!(
            name_notice(&old, false)
                .unwrap()
                .contains("기존 이력에 추가")
        );
        old.history[0].status = "진행 중".into();
        assert!(name_notice(&old, false).unwrap().contains("진행 중"));
        old.runtime = Some(Runtime::Conflict);
        assert!(name_notice(&old, false).unwrap().contains("관리 대상"));
    }

    #[test]
    fn port_conflicts_suggest_nearest_unlisted_number_even_when_neighbors_are_stopped() {
        let mut list = vec![listed("other", 8080, "")];
        let mut next = Spec {
            port: 8080,
            ..Default::default()
        };
        assert_eq!(port_candidate(&list, "other", &next), None);
        assert_eq!(port_candidate(&list, "app", &next), Some(8081));
        list.push(listed("other-1", 8081, ""));
        assert_eq!(port_candidate(&list, "app", &next), Some(8079));
        list.push(listed("other-2", 8079, ""));
        next.kind = Kind::Image;
        assert_eq!(port_candidate(&list, "app", &next), Some(8082));
        for kind in [Kind::Compose, Kind::Yaml] {
            next.kind = kind;
            assert_eq!(port_candidate(&list, "app", &next), None);
        }
    }

    #[test]
    fn port_candidates_stay_inside_the_publish_range() {
        let list = [
            listed("small", 1024, ""),
            listed("large", 65535, ""),
            listed("private", 0, ""),
        ];
        for (port, want) in [
            (0, None),
            (8080, None),
            (1024, Some(1025)),
            (65535, Some(65534)),
        ] {
            let next = Spec {
                port,
                ..Default::default()
            };
            assert_eq!(port_candidate(&list, "service", &next), want);
        }
    }

    #[test]
    fn compose_form_ports_need_a_domain_to_reserve_candidates() {
        for kind in [Kind::Compose, Kind::Yaml] {
            let mut compose = listed("db", 8081, "");
            compose.config.as_mut().unwrap().kind = kind;
            let mut projects = [listed("app", 8080, ""), compose];
            let next = Spec {
                port: 8080,
                ..Default::default()
            };
            let file = Spec {
                kind,
                port: 8080,
                ..Default::default()
            };
            assert!(
                !settings(&file)
                    .iter()
                    .any(|(name, value)| *name == "서버 포트" && value == "8080")
            );
            assert!(Binding::Port.owners(&projects, "new", &file).is_empty());
            assert_eq!(port_candidate(&projects, "new", &next), Some(8081));
            projects[1].config.as_mut().unwrap().domain = "db.example.test".into();
            assert_eq!(port_candidate(&projects, "new", &next), Some(8079));
            let with_domain = Spec {
                domain: "api.example.test".into(),
                ..file
            };
            assert_eq!(
                Binding::Port.owners(&projects, "new", &with_domain).len(),
                1
            );
        }
    }

    #[test]
    fn overlaps_match_only_other_published_ports_and_exact_domains_ignoring_case() {
        let projects = [
            listed("app", 8080, "api.example.org"),
            listed("worker", 8080, ""),
            listed("test", 9090, "API.example.org"),
            listed("child", 9000, "eu.api.example.org"),
        ];
        let next = projects[0].config.as_ref().unwrap();
        let names = |binding: Binding| {
            binding
                .owners(&projects, "app", next)
                .into_iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Binding::Port), ["worker"]);
        assert_eq!(names(Binding::Domain), ["test"]);
        assert_eq!(Binding::Port.owners(&projects, "new", next).len(), 2);
    }

    #[test]
    fn unassigned_fields_and_absent_configs_do_not_reserve_a_binding() {
        let mut empty = listed("missing", 8080, "old.example.org");
        empty.config = None;
        let projects = [empty, listed("private", 0, "")];
        for spec in [
            Spec::default(),
            Spec {
                port: 8080,
                domain: "old.example.org".into(),
                ..Default::default()
            },
        ] {
            for binding in [Binding::Port, Binding::Domain] {
                assert!(binding.owners(&projects, "new", &spec).is_empty());
            }
        }
    }

    #[test]
    fn only_compare_an_edit_with_its_own_revision() {
        let spec = Spec {
            generation: "rev3".into(),
            ..Default::default()
        };
        assert!(baseline(None, "").unwrap().is_none());
        assert!(baseline(Some(&spec), "").is_err());
        assert!(baseline(None, "rev3").is_err());
        assert!(baseline(Some(&spec), "rev2").is_err());
        assert!(baseline(Some(&spec), "rev3").unwrap().is_some());
    }

    #[test]
    fn secrets_are_counted_by_intent_without_reading_saved_values() {
        let mut old = Spec::default();
        for key in ["A", "B", "C"] {
            old.env.insert(key.into(), None);
        }
        let mut next = old.clone();
        next.env.remove("B");
        next.env.insert("C".into(), Some("private-value".into()));
        next.env.insert("D".into(), Some(String::new()));
        assert_eq!(
            variables(Some(&old), &next),
            Variables {
                added: 1,
                entered: 1,
                removed: 1,
                kept: 1
            }
        );
        assert_eq!(variables(Some(&old), &Spec::default()).removed, 3);
        let mut yaml = Spec {
            kind: Kind::Yaml,
            yaml: Some("private-yaml".into()),
            ..next
        };
        let columns = settings(&yaml);
        assert!(columns.iter().all(|(_, s)| !s.contains("private-")));
        assert_eq!(source(&yaml), "입력한 YAML");
        yaml.yaml = None;
        assert_eq!(source(&yaml), "저장된 YAML");
    }

    #[test]
    fn names_prioritize_removals_and_distinguish_case_and_empty_values() {
        let mut old = Spec::default();
        for k in ["B", "C", "a", "A", "KEEP"] {
            old.env.insert(k.into(), None);
        }
        let mut next = Spec::default();
        for k in ["B", "A", "NEW"] {
            next.env.insert(k.into(), Some(String::new()));
        }
        next.env.insert("KEEP".into(), None);
        assert_eq!(
            changes(Some(&old), &next).collect::<Vec<_>>(),
            [
                (Change::Removed, "C"),
                (Change::Removed, "a"),
                (Change::Entered, "A"),
                (Change::Entered, "B"),
                (Change::Added, "NEW"),
            ]
        );
        assert_eq!(changes(Some(&old), &old).count(), 0);
        assert!(changes(None, &next).all(|(kind, _)| kind == Change::Added));
    }

    #[test]
    fn broken_names_count_without_echoing_content_or_values() {
        let mut old = Spec::default();
        old.env.insert("KEY=private".into(), None);
        let mut next = Spec::default();
        let limit = "_".repeat(128);
        for name in [
            "",
            "1BAD",
            "KEY=private",
            "A\nB",
            "B C",
            &"Y".repeat(129),
            &limit,
        ] {
            next.env.insert(name.into(), Some("never-display".into()));
        }
        let names = changes(Some(&old), &next).collect::<Vec<_>>();
        assert_eq!(names.len(), 7);
        assert_eq!(
            names
                .iter()
                .filter(|(_, key)| !key.is_empty())
                .copied()
                .collect::<Vec<_>>(),
            [(Change::Added, limit.as_str())]
        );
        assert_eq!(
            changes(Some(&old), &Spec::default()).next(),
            Some((Change::Removed, ""))
        );
    }

    #[test]
    fn review_keeps_image_digests_but_hides_credentials_in_unvalidated_sources() {
        let mut spec = Spec {
            kind: Kind::Image,
            source: format!("image@sha256:{}", "8".repeat(64)),
            ..Default::default()
        };
        assert_eq!(source(&spec), spec.source);
        spec.source = "git@github.com:team/repo".into();
        assert_eq!(source(&spec), spec.source);
        for address in [
            "https://user:private@host/thing",
            "https://github.com/owner/repo?key=private",
        ] {
            spec.source = address.into();
            assert!(!source(&spec).contains("private"));
        }
    }

    #[test]
    fn rollback_displays_the_original_success_not_later_operations_with_the_same_release() {
        let mut p:Project=serde_json::from_value(serde_json::json!({
            "name":"web",
            "history":[
              {"id":"new","release":"old","time":"today","version":"later","status":"성공","action":"롤백"},
              {"id":"old","release":"old","time":"yesterday","version":"first","status":"성공","action":"배포"},
              {"id":"failed","release":"failed","time":"past","version":"invalid","status":"실패","action":"배포"}
            ]
        })).unwrap();
        assert_eq!(version(&p, "old", Zone::Utc), "first  ·  yesterday  ·  old");
        assert_eq!(version(&p, "failed", Zone::Utc), "failed");
        assert_eq!(version(&p, "archived", Zone::Utc), "archived");
        p.history[1].time = "2026-12-30 19:20 UTC".into();
        assert_eq!(
            version(&p, "old", Zone::Kst),
            "first  ·  2026-12-31 04:20 KST  ·  old"
        );
    }
}
