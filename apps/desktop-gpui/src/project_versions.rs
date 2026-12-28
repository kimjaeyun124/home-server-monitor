//! 동작 이력의 ID와 해당 동작이 가리키는 배포 버전의 ID를 구분한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::deploy_client::Event;

#[derive(Clone, Copy, Default, PartialEq)]
enum Scope {
    #[default]
    All,
    Current,
    Failed,
    Previous,
    ByRelease,
}

#[derive(Default)]
pub(super) struct Versions {
    scope: Scope,
    expanded: Option<usize>,
    selected: Option<String>,
    page: usize,
}

fn current(project: &Project) -> Option<&str> {
    project
        .config
        .as_ref()
        .map(|s| s.release.as_str())
        .filter(|id| !id.is_empty())
}

pub(super) fn original(event: &Event) -> bool {
    event.status == "성공" && !event.id.is_empty() && event.id == event.release
}

pub(super) fn previous(project: &Project, event: &Event) -> bool {
    original(event) && current(project).is_some_and(|id| id != event.release)
}

impl Scope {
    fn matches(self, project: &Project, event: &Event) -> bool {
        match self {
            Self::All => true,
            Self::ByRelease => !event.release.trim().is_empty(),
            Self::Failed => event.status == "실패",
            Self::Current => current(project) == Some(event.release.as_str()),
            Self::Previous => previous(project, event),
        }
    }
}

fn version_caption(project: &Project, zone: Zone) -> String {
    let Some(release) = current(project) else {
        return "현재 설정에 연결된 버전 없음".into();
    };
    let source = project
        .history
        .iter()
        .find(|e| original(e) && e.id == release);
    match source {
        Some(e) => format!("{}   ·   {}", e.version, zone.display(&e.time)),
        None => format!("{release}   ·   조회한 이력에 원본 없음"),
    }
}

// 서버가 보낸 최신 순서를 따른다. 같은 분에 기록한 작업이나 동일한 태그를
// 별도 버전으로 배포한 경우에도 ID만으로 묶어야 한다.
struct Release<'a> {
    id: &'a str,
    latest: &'a Event,
    source: Option<&'a Event>,
    count: usize,
    failed: usize,
}

fn releases(project: &Project) -> Vec<Release<'_>> {
    let mut groups: Vec<Release<'_>> = Vec::new();
    for e in project
        .history
        .iter()
        .filter(|e| !e.release.trim().is_empty())
    {
        let source = (e.id == e.release).then_some(e);
        let failed = usize::from(e.status == "실패");
        if let Some(group) = groups.iter_mut().find(|r| r.id == e.release) {
            group.count += 1;
            group.failed += failed;
            group.source = group.source.or(source);
        } else {
            groups.push(Release {
                id: &e.release,
                latest: e,
                source,
                count: 1,
                failed,
            });
        }
    }
    groups
}

impl Release<'_> {
    fn caption(&self) -> String {
        match self.source {
            Some(e) if original(e) && !e.version.is_empty() => e.version.clone(),
            Some(e) if !original(e) => format!("원본 {}", e.status),
            None => "원본 미확인".into(),
            _ => "원본 배포".into(),
        }
    }
    fn last_action(&self, zone: Zone) -> String {
        format!(
            "{} {}  ·  {}",
            self.latest.action,
            self.latest.status,
            zone.display(&self.latest.time)
        )
    }
}

pub(super) fn rollback_activity(
    project: &Project,
    id: &str,
    zone: Zone,
) -> (String, Option<String>) {
    let Some(group) = releases(project).into_iter().find(|r| r.id == id) else {
        return (
            "조회한 이력에 복원 대상의 작업 기록이 없습니다.".into(),
            None,
        );
    };
    let summary = format!(
        "복원 대상 작업 {}건  ·  마지막 작업  {}",
        group.count,
        group.last_action(zone)
    );
    let failure = project
        .history
        .iter()
        .find(|e| e.release == id && e.status == "실패")
        .map(|e| {
            format!(
                "이 버전의 실패 기록 {}건  ·  최근 실패  {}  ·  {}",
                group.failed,
                e.action,
                zone.display(&e.time)
            )
        });
    (summary, failure)
}

impl Versions {
    fn release_list(
        &self,
        project: &Project,
        versions: &[Release<'_>],
        zone: Zone,
        cx: &Context<Dashboard>,
    ) -> Div {
        const PER_PAGE: usize = 4;
        let mut area = col().gap(px(6.));
        if versions.is_empty() {
            return area.child(label(
                "대상 버전이 기록된 작업이 없습니다. 전체에서 확인하세요.",
                12.,
                MUTED,
            ));
        }
        if let Some(id) = &self.selected {
            return area
                .child(
                    row()
                        .gap(px(8.))
                        .child(button("release-picker", "‹ 버전 목록", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                let view = &mut this.projects.versions;
                                view.selected = None;
                                view.expanded = None;
                                cx.notify();
                            }),
                        ))
                        .child(bold(format!("대상 버전  {id}"), 13.).flex_1().min_w_0()),
                )
                .when_some(versions.iter().find(|r| r.id == id), |v, r| {
                    v.child(label(
                        format!(
                            "{}  ·  작업 {}건  ·  실패 {}건",
                            r.caption(),
                            r.count,
                            r.failed
                        ),
                        12.,
                        if r.failed == 0 { MUTED } else { ORANGE },
                    ))
                });
        }
        let pages = versions.len().div_ceil(PER_PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        let mut bar = row().gap(px(6.)).child(
            label("최근 작업 순  ·  버전을 선택해 관련 이력 보기", 12., MUTED)
                .flex_1()
                .min_w_0(),
        );
        if pages > 1 {
            bar = bar.child(label(format!("{} / {pages}", page + 1), 12., MUTED));
            for (i, (title, target)) in [
                ("이전", page.checked_sub(1)),
                ("다음", (page + 1 < pages).then_some(page + 1)),
            ]
            .into_iter()
            .enumerate()
            {
                let control = button(("release-page", i), title, false);
                bar = bar.child(if let Some(n) = target {
                    control.on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.versions.page = n;
                        cx.notify();
                    }))
                } else {
                    control.opacity(0.38).cursor_default()
                });
            }
        }
        area = area.child(bar);
        if project.history.iter().any(|e| e.release.trim().is_empty()) {
            area = area.child(label(
                "대상 버전이 없는 작업은 전체에서 확인하세요.",
                12.,
                MUTED,
            ));
        }
        for (i, r) in versions
            .iter()
            .enumerate()
            .skip(page * PER_PAGE)
            .take(PER_PAGE)
        {
            let id = r.id.to_owned();
            let caption = r.caption();
            let last = r.last_action(zone);
            let hint = format!("{caption}  ·  {id}  ·  {last}");
            area = area.child(
                row()
                    .id(("release-group", i))
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(7.))
                    .bg(rgb(0xf6f8fc))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{hint}  관련 작업 {}건 보기", r.count))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone().into())).into())
                    .hover(|v| v.bg(rgb(BLUE_BG)))
                    .cursor_pointer()
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(bold(caption, 13.).min_w_0().truncate())
                                    .child(label(id.clone(), 11., MUTED).flex_shrink_0()),
                            )
                            .child(label(last, 12., MUTED).truncate()),
                    )
                    .when(current(project) == Some(r.id), |v| {
                        v.child(label("현재", 12., CPU))
                    })
                    .child(label(format!("작업 {}건", r.count), 12., INK).flex_shrink_0())
                    .when(r.failed > 0, |v| {
                        v.child(label(format!("실패 {}건", r.failed), 12., ORANGE).flex_shrink_0())
                    })
                    .child(icon("M9 6l6 6-6 6", MUTED, 14.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.versions.selected = Some(id.clone());
                        cx.notify();
                    })),
            );
        }
        area
    }

    pub(super) fn show(&self, project: &Project, e: &Event) -> bool {
        self.scope.matches(project, e)
            && (self.scope != Scope::ByRelease
                || self.selected.as_deref() == Some(e.release.as_str()))
    }

    pub(super) fn summary(&self, project: &Project, zone: Zone, cx: &Context<Dashboard>) -> Div {
        let caption = version_caption(project, zone);
        let mut header = col()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(12.))
            .child(row().gap(px(10.)).child(bold("최근 작업", 14.)).when_some(
                project.history.first(),
                |r, e| {
                    let state = format!("{} {}  ·  {}", e.action, e.status, zone.display(&e.time));
                    r.child(
                        label(state, 12., if e.status == "실패" { ORANGE } else { MUTED })
                            .truncate(),
                    )
                },
            ))
            .child(
                row()
                    .gap(px(10.))
                    .bg(rgb(0xf5f8ff))
                    .rounded(px(7.))
                    .px(px(10.))
                    .py(px(8.))
                    .child(
                        label("현재 버전", 12., CPU)
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        label(caption.clone(), 13., INK)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .id("release-caption")
                            .tooltip(move |_, cx| {
                                cx.new(|_| ToolLabel(caption.clone().into())).into()
                            }),
                    ),
            );
        if project.history.is_empty() {
            return header.child(label("조회된 작업 이력이 없습니다.", 12., MUTED));
        }
        let versions = releases(project);
        let mut filters = row().gap(px(4.)).flex_wrap();
        for (scope, id, title) in [
            (Scope::All, "events-all", "전체"),
            (Scope::Current, "events-live", "현재 버전 관련"),
            (Scope::Failed, "events-failed", "실패"),
            (Scope::Previous, "events-earlier", "이전 버전"),
            (Scope::ByRelease, "events-versions", "버전별"),
        ] {
            if current(project).is_none() && matches!(scope, Scope::Current | Scope::Previous) {
                continue;
            }
            let count = if scope == Scope::ByRelease {
                versions.len()
            } else {
                project
                    .history
                    .iter()
                    .filter(|e| scope.matches(project, e))
                    .count()
            };
            filters = filters.child(
                button(id, title, self.scope == scope)
                    .child(label(
                        count.to_string(),
                        11.,
                        if scope == Scope::Failed && count > 0 {
                            ORANGE
                        } else {
                            MUTED
                        },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.versions = Self {
                            scope,
                            ..Self::default()
                        };
                        cx.notify();
                    })),
            );
        }
        header = header.child(filters);
        if self.scope == Scope::ByRelease {
            return header.child(self.release_list(project, &versions, zone, cx));
        }
        if !project.history.iter().any(|e| self.show(project, e)) {
            return header.child(label(
                "조회한 이력에 이 조건과 일치하는 작업이 없습니다.",
                12.,
                MUTED,
            ));
        }
        match self.scope {
            Scope::Current => header.child(label(
                "현재 버전을 대상으로 한 배포·롤백·시작·중지 등의 기록입니다.",
                12.,
                MUTED,
            )),
            Scope::Previous => header.child(label(
                "현재 버전과 다른 배포 중 성공한 원본만 표시합니다.",
                12.,
                MUTED,
            )),
            _ => header,
        }
    }

    pub(super) fn line(
        &self,
        index: usize,
        e: &Event,
        zone: Zone,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let expanded = self.expanded == Some(index);
        let title = if e.id != e.release && e.version == e.release {
            e.action.clone()
        } else {
            format!("{}  ·  {}", e.action, e.version)
        };
        let mut content = col()
            .gap(px(4.))
            .flex_1()
            .min_w_0()
            .child(bold(title, 13.).when(!expanded, |t| t.truncate()))
            .child(label(zone.display(&e.time), 12., MUTED));
        if expanded {
            content = content
                .child(label(format!("작업 ID  {}", e.id), 12., MUTED))
                .child(label(format!("대상 버전  {}", e.release), 12., INK));
        }
        row()
            .id(("release-event", index))
            .gap(px(6.))
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(format!(
                "{} 작업 ID 및 버전 {}",
                e.action,
                if expanded { "접기" } else { "열기" }
            ))
            .rounded(px(6.))
            .p(px(5.))
            .hover(|s| s.bg(rgb(0xf5f8ff)))
            .child(icon(
                if expanded {
                    "M6 9l6 6 6-6"
                } else {
                    "M9 6l6 6-6 6"
                },
                MUTED,
                14.,
            ))
            .child(content)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.projects.versions.expanded = (!expanded).then_some(index);
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn project() -> Project {
        let rows = [
            ("e6", "e6", "실패", "자동 배포", "실패한 소스"),
            ("e5", "e1", "실패", "중지", "e1"),
            ("e4", "e1", "성공", "롤백", "복원 시도"),
            ("e3", "e2", "성공", "재배포", "e2"),
            ("e2", "e2", "성공", "업데이트", "v2"),
            ("e1", "e1", "성공", "배포", "v1"),
        ];
        let history=rows.into_iter().map(|(id,release,status,action,version)|json!({"id":id,"release":release,"version":version,"status":status,"action":action,"time":"01:00 UTC"})).collect::<Vec<_>>();
        serde_json::from_value(json!({"name":"demo","config":{"kind":"image","source":"test:1","release":"e1"},"history":history})).unwrap()
    }

    fn ids(p: &Project, scope: Scope) -> Vec<&str> {
        p.history
            .iter()
            .filter(|e| scope.matches(p, e))
            .map(|e| e.id.as_str())
            .collect()
    }

    #[test]
    fn rolled_back_version_uses_its_origin_and_keeps_failed_actions_separate() {
        let p = project();
        assert_eq!(version_caption(&p, Zone::Utc), "v1   ·   01:00 UTC");
        assert_eq!(ids(&p, Scope::Current), ["e5", "e4", "e1"]);
        assert_eq!(ids(&p, Scope::Previous), ["e2"]);
        assert_eq!(ids(&p, Scope::Failed), ["e6", "e5"]);
    }

    #[test]
    fn local_caption_uses_the_original_release_time_after_rollback() {
        let mut p = project();
        p.history.last_mut().unwrap().time = "2026-12-31 15:01 UTC".into();
        assert_eq!(
            version_caption(&p, Zone::Kst),
            "v1   ·   2027-01-01 00:01 KST"
        );
    }

    #[test]
    fn unknown_origins_never_infer_success_from_the_latest_attempt() {
        let mut p = project();
        p.history.pop();
        assert!(version_caption(&p, Zone::Utc).contains("e1"));
        assert!(version_caption(&p, Zone::Utc).contains("원본 없음"));
        p.config.as_mut().unwrap().release.clear();
        assert!(ids(&p, Scope::Previous).is_empty());
        p.config = None;
        assert!(ids(&p, Scope::Current).is_empty());
        assert!(ids(&p, Scope::Previous).is_empty());
        assert_eq!(ids(&p, Scope::All).len(), 5);
    }

    #[test]
    fn groups_follow_latest_actions_even_with_duplicate_versions_and_times() {
        let mut p = project();
        p.history[4].version = "v1".into();
        let groups = releases(&p);
        let summaries = groups
            .iter()
            .map(|g| (g.id, g.latest.id.as_str(), g.count, g.failed))
            .collect::<Vec<_>>();
        assert_eq!(
            summaries,
            [("e6", "e6", 1, 1), ("e1", "e5", 3, 1), ("e2", "e3", 2, 0)]
        );
        assert_eq!(groups[0].caption(), "원본 실패");
        assert_eq!(groups[1].caption(), "v1");
        assert_eq!(groups[2].caption(), "v1");
        let mut picker = Versions {
            scope: Scope::ByRelease,
            ..Default::default()
        };
        assert!(p.history.iter().all(|e| !picker.show(&p, e)));
        picker.selected = Some("e2".into());
        assert_eq!(
            p.history
                .iter()
                .filter(|e| picker.show(&p, e))
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["e3", "e2"]
        );
    }

    #[test]
    fn missing_references_are_not_combined_or_treated_as_success() {
        let mut p = project();
        p.history.pop();
        p.history[0].release.clear();
        p.history[3].release = "   ".into();
        p.config = None;
        let groups = releases(&p);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].caption(), "원본 미확인");
        assert_eq!(groups[0].count, 2);
        assert!(
            rollback_activity(&p, "e9", Zone::Utc)
                .0
                .contains("없습니다")
        );
        assert!(rollback_activity(&p, "", Zone::Utc).1.is_none());
    }

    #[test]
    fn rollback_summary_uses_failures_only_for_the_selected_release() {
        let mut p = project();
        p.history[1].time = "2026-12-31 15:03 UTC".into();
        p.history[2].status = "실패".into();
        p.history[3].status = "진행 중".into();
        let (summary, failure) = rollback_activity(&p, "e1", Zone::Kst);
        assert!(summary.contains("작업 3건"));
        let warning = failure.unwrap();
        assert!(warning.contains("실패 기록 2건"));
        assert!(warning.contains("중지  ·  2027-01-01 00:03 KST"));
        let (other, failure) = rollback_activity(&p, "e2", Zone::Kst);
        assert!(other.contains("재배포 진행 중"));
        assert!(failure.is_none());
    }

    #[test]
    fn malformed_success_with_empty_target_cannot_be_an_original() {
        let mut p = project();
        let e = &mut p.history[4];
        e.id.clear();
        e.release.clear();
        assert!(!original(e));
        assert!(ids(&p, Scope::Previous).is_empty());
    }
}
