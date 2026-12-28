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
}

#[derive(Default)]
pub(super) struct Versions {
    scope: Scope,
    expanded: Option<usize>,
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

impl Versions {
    pub(super) fn show(&self, project: &Project, e: &Event) -> bool {
        self.scope.matches(project, e)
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
        let mut filters = row().gap(px(4.)).flex_wrap();
        for (scope, id, title) in [
            (Scope::All, "events-all", "전체"),
            (Scope::Current, "events-live", "현재 버전 관련"),
            (Scope::Failed, "events-failed", "실패"),
            (Scope::Previous, "events-earlier", "이전 버전"),
        ] {
            if current(project).is_none() && matches!(scope, Scope::Current | Scope::Previous) {
                continue;
            }
            let count = project
                .history
                .iter()
                .filter(|e| scope.matches(project, e))
                .count();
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
                            expanded: None,
                        };
                        cx.notify();
                    })),
            );
        }
        header = header.child(filters);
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
    fn malformed_success_with_empty_target_cannot_be_an_original() {
        let mut p = project();
        let e = &mut p.history[4];
        e.id.clear();
        e.release.clear();
        assert!(!original(e));
        assert!(ids(&p, Scope::Previous).is_empty());
    }
}
