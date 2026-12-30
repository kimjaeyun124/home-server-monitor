use super::*;
use crate::{
    proxmox_targets::Guest,
    ssh::dokploy::{Deployment, Environment, Service},
};
use std::collections::HashMap;
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

fn control(id: impl Into<gpui::ElementId>, title: &'static str, active: bool) -> Stateful<Div> {
    button(id, title, active)
        .border_1()
        .border_color(rgb(if active { 0xc7d9ff } else { LINE }))
}

fn matches_path(terms: &[&str], names: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let path = names.join(" ").to_lowercase();
    terms.iter().all(|term| path.contains(*term))
}

fn status(value: &str, history: bool) -> Div {
    let (_, name, color) = status_info(value, history);
    row()
        .gap(px(6.))
        .child(dot(color))
        .child(label(name, 12., color))
}

fn status_info(value: &str, history: bool) -> (HistoryStatus, &'static str, u32) {
    use HistoryStatus::*;
    match value {
        "done" if history => (Success, "성공", GREEN),
        "done" => (Success, "배포 완료", GREEN),
        "running" => (InProgress, "배포 중", CPU),
        "pending" | "queued" => (InProgress, "대기열", CPU),
        "error" => (Failed, "실패", ORANGE),
        "cancelled" | "canceled" => (Canceled, "취소", MUTED),
        "idle" => (Other, "대기", MUTED),
        _ => (Other, "확인 필요", MUTED),
    }
}

fn catalog_services<'a>(
    data: &Data,
    terms: &[&str],
    project: &str,
    env: &'a Environment,
    counts: &mut HashMap<HistoryStatus, usize>,
) -> Option<Vec<&'a Service>> {
    let env_match = matches_path(terms, &[project, &env.name]);
    if env.services.is_empty() {
        return (env_match && !data.filtering_services()).then(Vec::new);
    }
    let services: Vec<_> = env
        .services
        .iter()
        .filter(|s| {
            data.filter.is_none_or(|kind| s.kind == kind)
                && (env_match || matches_path(terms, &[project, &env.name, &s.name]))
        })
        .filter(|s| {
            // 다른 상태로 전환할 때 보일 건수도 검색어와 종류를 기준으로 집계한다.
            let status = status_info(&s.status, false).0;
            *counts.entry(status).or_default() += 1;
            data.service_status
                .is_none_or(|selected| selected == status)
        })
        .collect();
    (!services.is_empty()).then_some(services)
}

fn history_rows(
    history: &[Deployment],
    filter: Option<HistoryStatus>,
) -> impl Iterator<Item = &Deployment> {
    history
        .iter()
        .filter(move |job| filter.is_none_or(|kind| status_info(&job.status, true).0 == kind))
}

fn hidden_latest(history: &[Deployment], filter: Option<HistoryStatus>) -> Option<&Deployment> {
    let selected = filter?;
    history
        .first()
        .filter(|job| status_info(&job.status, true).0 != selected)
}

fn timestamp(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw, &Rfc3339).ok()
}

fn timing(item: &Deployment) -> String {
    let Some(t) = timestamp(&item.created) else {
        return "시각 정보 없음".into();
    };
    let t = t.to_offset(UtcOffset::from_hms(9, 0, 0).unwrap());
    let mut text = format!(
        "{:04}.{:02}.{:02}  {:02}:{:02}:{:02} KST",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    if let Some(start) = item.started.as_deref().and_then(timestamp)
        && let Some(end) = item.finished.as_deref().and_then(timestamp)
        && end >= start
    {
        let seconds = (end - start).whole_seconds();
        text.push_str(&format!("   ·   {}분 {}초", seconds / 60, seconds % 60));
    }
    text
}

impl Dashboard {
    pub(in crate::dashboard) fn dokploy_page(&self, g: &Guest, cx: &Context<Self>) -> Div {
        let panel = &self.dokploy;
        let data = &panel.data;
        let mut body = col().gap(px(12.)).flex_shrink_0();
        let mut heading = row()
            .gap(px(8.))
            .child(icon(deployment_page::CLOUD, CPU, 20.))
            .child(bold(g.label(), 15.).truncate().min_w_0())
            .child(div().ml_auto());
        if let Some(session) = &panel.session {
            heading = heading
                .child(label(format!("SSH  ·  포트 {}", session.port), 12., MUTED))
                .child(
                    control("dk-disconnect", "연결 해제", false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.dokploy.disconnect(cx);
                            w.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )),
                );
        }
        let mut top = card().p(px(16.)).gap(px(12.)).child(heading);
        if panel.session.is_none() {
            let port = col()
                .gap(px(4.))
                .w(px(90.))
                .child(label("포트", 12., MUTED))
                .child(panel.port.clone());
            let key = col()
                .gap(px(4.))
                .min_w_0()
                .flex_1()
                .child(label("Dokploy API 키", 12., MUTED))
                .child(panel.key.clone());
            let connect = control("dk-connect", "프로젝트 조회", true).on_click(cx.listener(
                |this, _, w, cx| {
                    w.focus(&this.focus, cx);
                    this.connect_dokploy(cx);
                },
            ));
            top = top
                .child(bold("Dokploy 연결", 17.))
                .child(label(
                    "Dokploy의 프로젝트와 배포 이력을 보려면 게스트 내부의 Dokploy 포트와 API 키를 입력하세요.",
                    13., MUTED,
                ))
                .child(row().gap(px(10.)).items_end().child(port).child(key).child(connect))
                .child(label(
                    "탭을 바꾸면 입력 중인 키가 지워집니다. 연결한 키는 이 창에서 현재 게스트에만 사용합니다.",
                    12., MUTED,
                ));
        }
        if let Some(busy) = data.busy {
            top = top.child(label(busy, 13., CPU));
        }
        if let Some(msg) = &data.notice {
            top = top.child(label(msg.clone(), 13., INK));
        }
        if let Some(error) = data.error {
            top = top.child(label(error, 13., ORANGE));
        }
        body = body.child(top);
        if panel.session.is_none() || data.updated.is_none() {
            return body;
        }
        if let Some(target) = &data.selected {
            body.child(self.dokploy_service(g, target, cx))
        } else {
            body.child(self.dokploy_catalog(cx))
        }
    }

    fn dokploy_catalog(&self, cx: &Context<Self>) -> Div {
        let data = &self.dokploy.data;
        let query = self.dokploy.search.read(cx).text.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let previous = data.showing_previous_catalog();
        if previous && data.projects.is_empty() {
            return card()
                .p(px(16.))
                .gap(px(8.))
                .child(bold("프로젝트", 16.))
                .when_some(data.updated.as_ref(), |r, time| {
                    r.child(label(format!("마지막 성공  {time}"), 12., MUTED))
                })
                .child(label(
                    if data.error.is_some() {
                        "현재 목록을 확인할 수 없습니다. 새로고침으로 다시 시도하세요."
                    } else {
                        "새 목록을 기다리고 있습니다."
                    },
                    13.,
                    MUTED,
                ));
        }
        let mut counts = HashMap::new();
        let mut has_services = false;
        let mut count = 0usize;
        let mut results = col().gap(px(12.)).flex_shrink_0();
        let mut shown = 0;
        for p in &data.projects {
            let mut project = card()
                .p(px(16.))
                .gap(px(8.))
                .child(bold(p.name.clone(), 15.).truncate());
            let mut matched = false;
            for e in &p.environments {
                has_services |= !e.services.is_empty();
                let Some(services) = catalog_services(data, &terms, &p.name, e, &mut counts) else {
                    continue;
                };
                matched = true;
                project = project.child(
                    row()
                        .gap(px(8.))
                        .pt(px(6.))
                        .child(label(e.name.clone(), 13., MUTED).truncate())
                        .child(label(format!("{}개", services.len()), 12., MUTED)),
                );
                if services.is_empty() {
                    project = project.child(label(
                        "이 환경에 조회할 앱 또는 Compose가 없습니다.",
                        12.,
                        MUTED,
                    ));
                }
                for s in services {
                    let target = Target::new(p, e, s);
                    let mut r = row()
                        .id(("dk-service", count))
                        .h(px(46.))
                        .px(px(10.))
                        .gap(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(0xf6f8fc))
                        .child(label(s.kind.label(), 12., CPU).w(px(72.)))
                        .child(bold(s.name.clone(), 14.).flex_1().min_w_0().truncate())
                        .child(status(&s.status, false))
                        .child(label("배포 이력  ›", 12., CPU).ml(px(16.)));
                    if data.busy.is_none() {
                        r = r
                            .cursor_pointer()
                            .hover(|r| r.bg(rgb(BLUE_BG)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                w.focus(&this.focus, cx);
                                this.request_dokploy(
                                    Request::Read {
                                        target: target.clone(),
                                    },
                                    cx,
                                );
                            }));
                    }
                    count += 1;
                    project = project.child(r);
                }
            }
            if p.environments.is_empty()
                && !data.filtering_services()
                && matches_path(&terms, &[&p.name])
            {
                matched = true;
                project = project.child(label("조회 가능한 환경이 없습니다.", 12., MUTED));
            }
            if matched {
                shown += 1;
                results = results.child(project);
            }
        }
        let kinds = [
            (None, "전체"),
            (Some(Kind::Application), "앱"),
            (Some(Kind::Compose), "Compose"),
        ];
        let title = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold("프로젝트", 16.))
            .when(previous, |r| r.child(label("이전 결과", 12., ORANGE)))
            .child(label(
                format!("{shown}개   ·   서비스 {count}개"),
                12.,
                MUTED,
            ))
            .when_some(data.updated.as_ref(), |r, v| {
                let when = if previous {
                    "마지막 성공"
                } else {
                    "마지막 조회"
                };
                r.child(label(format!("{when}  {v}"), 12., MUTED).ml_auto())
            });
        let filters = row()
            .gap(px(6.))
            .flex_wrap()
            .children(kinds.into_iter().map(|(kind, title)| {
                button(title, title, data.filter == kind).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.dokploy.data.filter = kind;
                        cx.notify();
                    },
                ))
            }))
            .child(
                div()
                    .ml_auto()
                    .w(px(255.))
                    .child(self.dokploy.search.clone()),
            );
        let filtering = data.filtering_services() || !terms.is_empty();
        let hint = row()
            .min_h(px(30.))
            .gap(px(8.))
            .flex_wrap()
            .child(label(
                "프로젝트·환경·서비스 이름을 띄어 쓰면 함께 찾습니다.",
                12.,
                MUTED,
            ))
            .when(filtering, |r| {
                r.child(
                    control("dk-reset", "검색·필터 초기화", false)
                        .ml_auto()
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.dokploy.data.filter = None;
                            this.dokploy.data.service_status = None;
                            let search = &this.dokploy.search;
                            search.update(cx, |f, cx| f.set(String::new(), cx));
                            w.focus(&search.read(cx).focus.clone(), cx);
                            cx.notify();
                        })),
                )
            });
        col()
            .gap(px(12.))
            .child(
                card()
                    .p(px(16.))
                    .gap(px(10.))
                    .child(title)
                    .child(filters)
                    .when(has_services || data.service_status.is_some(), |v| {
                        v.child(self.dokploy_service_filters(&counts, cx))
                    })
                    .when(filtering || !data.projects.is_empty(), |v| v.child(hint)),
            )
            .child(results)
            .when(shown == 0, |v| {
                v.child(card().p(px(16.)).child(label(
                    if data.projects.is_empty() {
                        "이 키로 조회할 수 있는 프로젝트가 없습니다."
                    } else if previous {
                        "이전 목록에 조건에 맞는 항목이 없습니다."
                    } else if data.service_status.is_some() && !counts.is_empty() {
                        "선택한 상태의 서비스가 없습니다."
                    } else if data.filtering_services() {
                        "조건에 맞는 서비스가 없습니다."
                    } else {
                        "조건에 맞는 프로젝트가 없습니다."
                    },
                    13.,
                    MUTED,
                )))
            })
    }

    fn dokploy_service_filters(
        &self,
        counts: &HashMap<HistoryStatus, usize>,
        cx: &Context<Self>,
    ) -> Div {
        let mut filters = row()
            .flex_wrap()
            .gap(px(5.))
            .child(label("서비스 상태", 12., MUTED).flex_shrink_0());
        for (i, (filter, title)) in [
            (None, "전체"),
            (Some(HistoryStatus::Failed), "실패"),
            (Some(HistoryStatus::InProgress), "진행 중"),
            (Some(HistoryStatus::Success), "배포 완료"),
            (Some(HistoryStatus::Canceled), "취소"),
            (Some(HistoryStatus::Other), "기타"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.dokploy.data.service_status == filter;
            let count = match filter {
                Some(status) => counts.get(&status).copied().unwrap_or_default(),
                None => counts.values().sum(),
            };
            filters = filters.child(
                button(("dk-service-status", i), title, active)
                    .flex_shrink_0()
                    .child(label(
                        count.to_string(),
                        12.,
                        if active { CPU } else { MUTED },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dokploy.data.service_status = filter;
                        cx.notify();
                    })),
            );
        }
        filters
    }

    fn dokploy_service(&self, g: &Guest, target: &Target, cx: &Context<Self>) -> Div {
        let data = &self.dokploy.data;
        let mut head = row().gap(px(8.));
        if data.busy.is_none() && data.pending.is_none() {
            head = head.child(
                control("dk-list", "‹ 프로젝트", false).on_click(cx.listener(|this, _, _, cx| {
                    this.request_dokploy(Request::List, cx);
                })),
            );
        }
        let mut content = card().p(px(16.)).gap(px(12.)).child(
            head.child(bold(target.label(), 14.).truncate().min_w_0())
                .child(label(target.kind.label(), 12., CPU).ml_auto()),
        );
        let Some(detail) = &data.details else {
            return content.child(label(
                if data.error.is_some() {
                    "새로고침하거나 프로젝트 목록에서 다시 선택하세요."
                } else {
                    "서비스 상태를 조회하고 있습니다."
                },
                12.,
                MUTED,
            ));
        };
        let rev = &detail.revision;
        let mut actions = row()
            .gap(px(8.))
            .child(status(&rev.status, false))
            .child(label(rev.app_name.clone(), 12., MUTED).min_w_0().truncate())
            .child(div().ml_auto());
        if !rev.local {
            content = content.child(label(
                "실행 또는 빌드 대상이 이 게스트로 확인되지 않아 조회만 가능합니다.",
                12.,
                ORANGE,
            ));
        } else if rev.in_progress || rev.status == "running" {
            content = content.child(label(
                "기존 배포가 끝나면 서비스 작업을 할 수 있습니다.",
                12.,
                MUTED,
            ));
        }
        if let Some(op) = data.pending {
            let warning = match op {
                Operation::Start => "서비스가 시작되고 요청을 받을 수 있습니다.",
                Operation::Stop => "서비스와 연결된 사용자의 접속이 끊길 수 있습니다.",
                Operation::Redeploy => {
                    "기존 배포 설정으로 다시 빌드합니다. 서비스가 일시 중단될 수 있습니다."
                }
            };
            let confirmation = col()
                .p(px(12.))
                .gap(px(8.))
                .bg(rgb(0xfff4e7))
                .rounded(px(8.))
                .child(bold(format!("{}  ·  {} 확인", g.label(), op.title()), 14.))
                .child(label(
                    format!(
                        "{}  ·  {}  ·  {}",
                        target.label(),
                        target.kind.label(),
                        rev.app_name
                    ),
                    13.,
                    INK,
                ))
                .child(label(format!("서비스 ID   {}", target.id), 12., MUTED))
                .child(label(warning, 12., ORANGE))
                .child(
                    row()
                        .justify_end()
                        .gap(px(6.))
                        .child(control("dk-cancel", "취소", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.dokploy.data.pending = None;
                                cx.notify();
                            },
                        )))
                        .child(
                            control("dk-confirm", "실행 확인", true).on_click(cx.listener(
                                |this, event: &ClickEvent, _, cx| {
                                    if event.click_count() == 1
                                        && let Some(req) = this.dokploy.data.confirmed()
                                    {
                                        this.request_dokploy(req, cx);
                                    }
                                },
                            )),
                        ),
                );
            content = content.child(confirmation);
        } else {
            for op in [Operation::Start, Operation::Stop, Operation::Redeploy] {
                if data.can_review(op) {
                    let reviewed = target.clone();
                    let version = rev.clone();
                    actions = actions.child(
                        control(op.title(), op.title(), op == Operation::Redeploy).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let d = &mut this.dokploy.data;
                                if d.selected.as_ref() == Some(&reviewed)
                                    && d.details.as_ref().is_some_and(|v| v.revision == version)
                                    && d.can_review(op)
                                {
                                    d.pending = Some(op);
                                    cx.notify();
                                }
                            }),
                        ),
                    );
                }
            }
            content = content.child(actions);
        }
        content = content.child(
            row()
                .flex_wrap()
                .gap(px(9.))
                .border_t_1()
                .border_color(rgb(LINE))
                .pt(px(12.))
                .child(bold("배포 이력", 15.))
                .child(label(
                    if detail.total > detail.history.len() {
                        format!("전체 {}건 중 최근 {}건", detail.total, detail.history.len())
                    } else {
                        format!("전체 {}건", detail.history.len())
                    },
                    12.,
                    MUTED,
                ))
                .when_some(data.updated.as_ref(), |r, t| {
                    r.child(label(format!("{t} 조회"), 12., MUTED).ml_auto())
                }),
        );
        if detail.history.is_empty() {
            return content.child(label("아직 배포 이력이 없습니다.", 13., MUTED));
        }
        let mut filters = row().flex_wrap().gap(px(5.));
        for (i, (filter, title)) in [
            (None, "전체"),
            (Some(HistoryStatus::Success), "성공"),
            (Some(HistoryStatus::Failed), "실패"),
            (Some(HistoryStatus::InProgress), "진행 중"),
            (Some(HistoryStatus::Canceled), "취소"),
            (Some(HistoryStatus::Other), "기타"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = data.history_filter == filter;
            let count = history_rows(&detail.history, filter).count();
            filters = filters.child(
                button(("dk-history", i), title, active)
                    .flex_shrink_0()
                    .child(label(
                        count.to_string(),
                        12.,
                        if active { CPU } else { MUTED },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dokploy.data.history_filter = filter;
                        cx.notify();
                    })),
            );
        }
        content = content.child(filters);
        if let Some(latest) = hidden_latest(&detail.history, data.history_filter) {
            content = content.child(self.dokploy_latest_hint(target, rev, latest, cx));
        }
        let mut jobs = history_rows(&detail.history, data.history_filter).peekable();
        if jobs.peek().is_none() {
            let message = "최근 조회한 이력에 해당 상태의 배포가 없습니다.";
            return content.child(label(message, 13., MUTED));
        }
        for job in jobs {
            let title = if job.title.is_empty() {
                "제목 없음".to_owned()
            } else {
                job.title.clone()
            };
            content = content.child(
                row()
                    .py(px(5.))
                    .gap(px(12.))
                    .child(
                        col()
                            .gap(px(4.))
                            .flex_1()
                            .min_w_0()
                            .child(bold(title, 13.).truncate())
                            .child(
                                label(format!("{}   ·   {}", timing(job), job.id), 12., MUTED)
                                    .truncate(),
                            ),
                    )
                    .child(status(&job.status, true)),
            );
        }
        content
    }

    fn dokploy_latest_hint(
        &self,
        target: &Target,
        rev: &Revision,
        latest: &Deployment,
        cx: &Context<Self>,
    ) -> Div {
        let filter = self.dokploy.data.history_filter;
        // 누른 채로 조회 결과가 바뀌면 새 버튼이 이전 클릭을 이어받지 않도록 한다.
        let key = format!(
            "{:?} {:?} {:?} {:?} {:?} {:?}",
            (&target.project_id, &target.environment_id),
            (target.kind.label(), &target.id),
            (&target.project, &target.environment, &target.name),
            (&rev.app_name, &rev.created, &rev.status),
            (rev.local, &rev.latest, rev.in_progress),
            (&latest.id, &latest.status, filter),
        );
        let target = target.clone();
        let version = rev.clone();
        let id = latest.id.clone();
        let state = latest.status.clone();
        let reveal = control(
            (gpui::ElementId::from("dk-history-latest"), key),
            "최신 이력 보기",
            false,
        )
        .role(gpui::Role::Button)
        .aria_label("최신 이력 보기")
        .flex_shrink_0()
        .ml_auto()
        .on_click(cx.listener(move |this, _, _, cx| {
            let data = &mut this.dokploy.data;
            if this.page == Page::Deployments
                && this.delivery.api()
                && data.selected.as_ref() == Some(&target)
                && data.history_filter == filter
                && let Some(detail) = &data.details
                && detail.revision == version
                && detail
                    .history
                    .first()
                    .is_some_and(|job| job.id == id && job.status == state)
            {
                data.history_filter = None;
                cx.notify();
            }
        }));
        row()
            .flex_wrap()
            .gap(px(8.))
            .child(label("필터로 숨긴 최신 배포", 12., MUTED).flex_shrink_0())
            .child(status(&latest.status, true).flex_shrink_0())
            .child(reveal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(name: &str, rows: &[(Kind, &str, &str)]) -> Environment {
        Environment {
            id: name.into(),
            name: name.into(),
            services: rows
                .iter()
                .map(|&(kind, name, status)| Service {
                    kind,
                    id: name.into(),
                    name: name.into(),
                    status: status.into(),
                })
                .collect(),
        }
    }

    #[test]
    fn catalog_counts_follow_search_and_kind_across_environments() {
        use HistoryStatus::*;
        use Kind::*;
        let prod = environment(
            "Prod",
            &[
                (Application, "Web API", "error"),
                (Compose, "Web Stack", "running"),
                (Application, "Worker", "error"),
                (Application, "Web UI", "queued"),
            ],
        );
        let east = environment("Prod East", &[(Application, "Web", "pending")]);
        let terms = ["web", "portal", "prod"];
        let mut data = Data {
            filter: Some(Application),
            service_status: Some(Failed),
            ..Default::default()
        };
        let mut counts = HashMap::new();
        let rows = catalog_services(&data, &terms, "Portal", &prod, &mut counts).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Web API");
        assert!(catalog_services(&data, &terms, "Portal", &east, &mut counts).is_none());
        assert!(catalog_services(&data, &terms, "Other", &prod, &mut counts).is_none());
        assert_eq!(counts, HashMap::from([(Failed, 1), (InProgress, 2)]));

        data.filter = Some(Compose);
        counts.clear();
        assert!(catalog_services(&data, &terms, "Portal", &prod, &mut counts).is_none());
        assert_eq!(counts, HashMap::from([(InProgress, 1)]));
        data.service_status = None;
        counts.clear();
        let rows = catalog_services(&data, &terms, "Portal", &prod, &mut counts).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Web Stack");
    }

    #[test]
    fn catalog_status_filters_keep_all_counts_and_server_order() {
        use HistoryStatus::*;
        let states = [
            "queued",
            "error",
            "idle",
            "done",
            "pending",
            "cancelled",
            "running",
            "canceled",
            "unknown",
        ];
        let env = environment("Prod", &states.map(|s| (Kind::Compose, s, s)));
        let selected = |service_status| {
            let data = Data {
                service_status,
                history_filter: Some(Success),
                ..Default::default()
            };
            let mut counts = HashMap::new();
            let rows = catalog_services(&data, &[], "Portal", &env, &mut counts).unwrap();
            assert_eq!(
                counts,
                HashMap::from([
                    (Failed, 1),
                    (InProgress, 3),
                    (Success, 1),
                    (Canceled, 2),
                    (Other, 2),
                ])
            );
            rows.into_iter()
                .map(|s| s.status.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(selected(None), states);
        assert_eq!(selected(Some(Failed)), ["error"]);
        assert_eq!(selected(Some(InProgress)), ["queued", "pending", "running"]);
        assert_eq!(selected(Some(Success)), ["done"]);
        assert_eq!(selected(Some(Canceled)), ["cancelled", "canceled"]);
        assert_eq!(selected(Some(Other)), ["idle", "unknown"]);
    }

    #[test]
    fn empty_catalog_groups_require_a_matching_name_and_no_service_filter() {
        let env = environment("QA", &[]);
        let mut counts = HashMap::new();
        let mut data = Data::default();
        assert!(!data.filtering_services());
        assert!(
            catalog_services(&data, &["qa"], "Portal", &env, &mut counts)
                .unwrap()
                .is_empty()
        );
        assert!(catalog_services(&data, &["prod"], "Portal", &env, &mut counts).is_none());
        data.service_status = Some(HistoryStatus::Failed);
        assert!(data.filtering_services());
        assert!(catalog_services(&data, &[], "Portal", &env, &mut counts).is_none());
        data.service_status = None;
        data.filter = Some(Kind::Compose);
        assert!(data.filtering_services());
        assert!(catalog_services(&data, &[], "Portal", &env, &mut counts).is_none());
        assert!(counts.is_empty());
    }

    #[test]
    fn path_matches_all_words_in_any_order_across_names() {
        let path = ["Team Portal", "Production", "Billing API"];
        let terms: Vec<_> = "  api\tteam   prod  ".split_whitespace().collect();
        assert!(matches_path(&terms, &path));
        assert!(matches_path(&["prod", "portal", "billing", "api"], &path));
        assert!(!matches_path(&["team", "prod", "worker"], &path));
        assert!(!matches_path(&["portalprod"], &path));
    }

    #[test]
    fn path_keeps_sibling_services_and_environments_separate() {
        let api = ["Portal", "Production", "API"];
        let worker = ["Portal", "Production", "Worker"];
        let staging_api = ["Portal", "Staging", "API"];
        assert!(matches_path(&["prod", "api"], &api));
        assert!(!matches_path(&["prod", "api"], &worker));
        assert!(!matches_path(&["prod", "api"], &staging_api));
        for path in [api, worker, staging_api] {
            assert!(!matches_path(&["api", "worker"], &path));
            assert!(!matches_path(&["prod", "staging"], &path));
        }
    }

    #[test]
    fn empty_projects_and_environments_match_only_their_own_names() {
        let project = ["Team Portal"];
        let environment = ["Team Portal", "QA"];
        assert!(matches_path(&[], &project));
        assert!(matches_path(&[], &environment));
        assert!(matches_path(&["portal", "team"], &project));
        assert!(!matches_path(&["qa", "team"], &project));
        assert!(matches_path(&["qa", "team"], &environment));
        assert!(!matches_path(&["qa", "api"], &environment));
    }

    #[test]
    fn history_display_handles_day_boundaries_and_incomplete_durations() {
        let mut item = Deployment {
            id: "test".into(),
            title: String::new(),
            status: "done".into(),
            created: "2026-02-03T21:56:00.010Z".into(),
            started: Some("2026-02-03T21:56:08.001Z".into()),
            finished: Some("2026-02-03T21:57:18.020Z".into()),
        };
        let stamp = timing(&item);
        assert!(stamp.starts_with("2026.02.04  06:56:00 KST"));
        assert!(stamp.ends_with("1분 10초"));
        item.finished = Some(item.created.clone());
        assert!(!timing(&item).contains("초"));
        item.finished = None;
        assert!(!timing(&item).contains("초"));
        item.created.clear();
        assert_eq!(timing(&item), "시각 정보 없음");
    }

    #[test]
    fn recent_history_groups_keep_server_order_and_unfamiliar_states() {
        use HistoryStatus::*;
        let rows = [
            "queued",
            "error",
            "idle",
            "done",
            "pending",
            "cancelled",
            "running",
            "canceled",
            "unknown",
            "error",
        ]
        .into_iter()
        .map(|status| Deployment {
            id: String::new(),
            title: String::new(),
            status: status.into(),
            created: String::new(),
            started: None,
            finished: None,
        })
        .collect::<Vec<_>>();
        let selected = |filter| {
            history_rows(&rows, filter)
                .map(|item| item.status.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(selected(None).len(), rows.len());
        assert_eq!(selected(Some(Success)), ["done"]);
        assert_eq!(selected(Some(Failed)), ["error", "error"]);
        assert_eq!(selected(Some(InProgress)), ["queued", "pending", "running"]);
        assert_eq!(selected(Some(Canceled)), ["cancelled", "canceled"]);
        assert_eq!(selected(Some(Other)), ["idle", "unknown"]);
        assert_eq!(history_rows(&rows[..1], Some(Failed)).count(), 0);
        assert_eq!(history_rows(&[], None).count(), 0);
        assert_eq!(status_info("done", true).1, "성공");
        assert_eq!(status_info("done", false).1, "배포 완료");
    }

    fn deployment(id: &str, status: &str) -> Deployment {
        Deployment {
            id: id.into(),
            title: String::new(),
            status: status.into(),
            created: String::new(),
            started: None,
            finished: None,
        }
    }

    #[test]
    fn latest_deployment_hint_uses_the_first_job_even_when_no_rows_match() {
        use HistoryStatus::*;
        let rows = [
            deployment("latest", "error"),
            deployment("previous", "done"),
            deployment("oldest", "queued"),
        ];
        assert!(hidden_latest(&[], Some(Success)).is_none());
        assert!(hidden_latest(&rows, None).is_none());
        assert!(hidden_latest(&rows, Some(Failed)).is_none());
        for (filter, count) in [(Success, 1), (Canceled, 0)] {
            assert_eq!(history_rows(&rows, Some(filter)).count(), count);
            let job = hidden_latest(&rows, Some(filter)).unwrap();
            assert_eq!(job.id, "latest");
            assert_eq!(job.status, "error");
        }
    }

    #[test]
    fn latest_deployment_hint_tracks_status_changes_within_the_same_job() {
        use HistoryStatus::*;
        let mut rows = [deployment("one", "queued")];
        for (state, group, label) in [
            ("queued", InProgress, "대기열"),
            ("running", InProgress, "배포 중"),
            ("cancelled", Canceled, "취소"),
            ("canceled", Canceled, "취소"),
            ("unknown", Other, "확인 필요"),
            ("done", Success, "성공"),
        ] {
            rows[0].status = state.into();
            assert!(hidden_latest(&rows, Some(group)).is_none());
            let job = hidden_latest(&rows, Some(Failed)).unwrap();
            assert_eq!(status_info(&job.status, true).1, label);
        }
    }
}
