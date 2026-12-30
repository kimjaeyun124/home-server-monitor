//! 도메인별 Tunnel · Access 화면. 다른 계정으로 전환하면 DNS 세션과 함께 비운다.
use super::*;
use crate::{
    cloudflare::{Zone, tunnel::*},
    proxmox_targets::{Guest, ReadOnly},
};
use serde_json::Value;
use std::net::IpAddr;
#[path = "tunnel_filter.rs"]
mod finder;
#[path = "tunnel_jobs.rs"]
mod jobs;
pub(super) use jobs::{Change, Job, Origin};
#[path = "tunnel_targets.rs"]
mod targets;

#[derive(Clone)]
pub(super) enum Prompt {
    New,
    Pve,
    Add(Origin),
    Edit(String, String),
    Repair(String, String),
    Protect,
    Emails(Protection),
    Confirm(Change),
}
#[derive(Default, PartialEq)]
enum Picker {
    #[default]
    Off,
    Docker,
    Proxmox,
}
enum PolicyRead {
    Loading(String),
    Failed(String, &'static str),
    Ready(Protection),
}
impl PolicyRead {
    fn host(&self) -> &str {
        match self {
            Self::Loading(host) | Self::Failed(host, _) => host,
            Self::Ready(policy) => &policy.host,
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    pub zone: Option<Zone>,
    selected: Option<String>,
    list: Vec<Tunnel>,
    pub(super) detail: Option<Arc<Detail>>,
    checked: String,
    search: Option<Entity<Input>>,
    pub(super) failed: bool,
    access: bool,
    apps: Vec<Value>,
    policy: Option<PolicyRead>,
    connector: Option<crate::ssh::ConnectorStatus>,
    picker: Picker,
    docker: Option<String>,
    pve: Option<Arc<ReadOnly>>,
    guests: Vec<Guest>,
    ips: Option<(Guest, Vec<IpAddr>)>,
}
impl State {
    pub(super) fn set_docker(&mut self, id: String) {
        self.docker = Some(id);
    }
}
fn prompt(p: Prompt) -> Action {
    Action::Tunnel(Box::new(p))
}
fn confirm(c: Change) -> Action {
    prompt(Prompt::Confirm(c))
}
fn status(t: &Tunnel) -> Div {
    let color = match t.status.as_str() {
        "healthy" => GREEN,
        "down" | "degraded" => ORANGE,
        _ => MUTED,
    };
    row()
        .gap(px(6.))
        .child(dot(color))
        .child(label(t.state(), 12., color))
}
fn item() -> Div {
    row()
        .gap(px(10.))
        .pt(px(10.))
        .border_t_1()
        .border_color(rgb(LINE))
}
impl Dashboard {
    fn tunnel_editable(&self) -> bool {
        self.cloud.writable() && self.cloud.busy.is_none() && !self.cloud.tunnels.failed
    }
    pub(super) fn tunnel_tabs(&self, cx: &Context<Self>) -> Div {
        let t = &self.cloud.tunnels;
        row()
            .gap(px(5.))
            .child(
                button("tunnels", "Tunnel", !t.access)
                    .on_click(cx.listener(|this, _, _, cx| this.tunnel_job(Job::List, cx))),
            )
            .child(
                button("tunnel-access", "Access", t.access)
                    .on_click(cx.listener(|this, _, _, cx| this.tunnel_job(Job::Access, cx))),
            )
            .child(
                button("tunnel-refresh", "새로고침", false)
                    .on_click(cx.listener(|this, _, _, cx| this.tunnel_refresh(cx))),
            )
    }
    pub(super) fn tunnel_content(&self, z: &Zone, m: &Monitor, cx: &Context<Self>) -> Div {
        let t = &self.cloud.tunnels;
        let write = self.tunnel_editable();
        let mut panel = col().gap(px(12.)).flex_shrink_0().child(t.search_bar(cx));
        if t.failed {
            return panel.child(card().p(px(16.)).child(label(
                "설정을 다시 조회한 뒤 작업을 계속하세요.",
                13.,
                ORANGE,
            )));
        }
        if t.access {
            return panel.child(self.access_card(z, cx));
        }
        let query = t.query(cx);
        if t.selected.is_some() {
            let Some(d) = &t.detail else { return panel };
            let tunnel = &d.tunnel;
            let mut detail = card()
                .p(px(16.))
                .gap(px(12.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(
                            button("all-tunnels", "‹ 전체", false).on_click(
                                cx.listener(|this, _, _, cx| this.tunnel_job(Job::List, cx)),
                            ),
                        )
                        .child(bold(tunnel.name.clone(), 16.).truncate().flex_1())
                        .child(status(tunnel))
                        .when(
                            write
                                && d.config.as_ref().is_some_and(empty_config)
                                && d.connectors.is_empty()
                                && matches!(tunnel.status.as_str(), "inactive" | "down"),
                            |r| {
                                r.child(self.act(
                                    "tunnel-delete",
                                    "터널 삭제",
                                    confirm(Change::Delete(tunnel.id.clone(), tunnel.name.clone())),
                                    cx,
                                ))
                            },
                        ),
                )
                .child(label(
                    format!("{}  ·  커넥터 {}개", tunnel.id, d.connectors.len()),
                    12.,
                    MUTED,
                ))
                .children(d.connectors.iter().map(|con| {
                    item()
                        .child(label(con.id.clone(), 12., INK).truncate().flex_1())
                        .child(label(
                            format!("cloudflared  {}", con.version.as_deref().unwrap_or("—")),
                            12.,
                            MUTED,
                        ))
                }));
            if d.config.is_none() {
                return panel.child(detail.child(label(
                    if tunnel.remote() {
                        "서비스 경로 설정을 확인할 수 없습니다."
                    } else {
                        "로컬 관리 터널입니다. 경로는 서버의 config.yml에서 관리하세요."
                    },
                    13.,
                    MUTED,
                )));
            }
            if m.live.is_some() {
                detail = detail.child(self.connector_controls(cx))
            }
            panel = panel.child(detail);
            if write {
                panel = panel.child(self.target_actions(m, cx));
            }
            let rows = d
                .config
                .as_ref()
                .and_then(|v| v["config"]["ingress"].as_array());
            let hostless = rows
                .map(|rules| finder::hostless_rules(rules))
                .unwrap_or_default();
            let mut total = 0;
            let mut entries = Vec::new();
            for (i, r) in rows.into_iter().flatten().enumerate() {
                let Some(host) = r["hostname"].as_str() else {
                    continue;
                };
                total += 1;
                let service = r["service"].as_str().unwrap_or("");
                let origin = finder::visible_origin(service);
                let address = format!("{host}{}", r["path"].as_str().unwrap_or(""));
                if !finder::matches(&query, &[&address, origin]) {
                    continue;
                }
                let editable = write && editable(z, r);
                entries.push(
                    item()
                        .items_start()
                        .flex_shrink_0()
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .child(bold(address, 13.).line_height(px(19.)))
                                .child(label(origin.to_owned(), 12., MUTED).line_height(px(18.))),
                        )
                        .when(editable, |v| {
                            v.child(self.act(
                                ("route-edit", i),
                                "편집",
                                prompt(Prompt::Edit(host.into(), service.into())),
                                cx,
                            ))
                            .child(self.act(
                                ("route-repair", i),
                                "DNS 복구",
                                prompt(Prompt::Repair(host.into(), service.into())),
                                cx,
                            ))
                            .child(self.act(
                                ("route-del", i),
                                "연결 해제",
                                confirm(Change::Route(
                                    Route {
                                        host: host.into(),
                                        service: service.into(),
                                        mode: Mode::Remove,
                                    },
                                    Origin::Manual,
                                )),
                                cx,
                            ))
                        })
                        .when(!editable, |v| v.child(label("조회만", 12., MUTED))),
                );
            }
            let routes = card()
                .p(px(16.))
                .gap(px(11.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(bold("서비스 경로", 15.))
                        .child(finder::count(entries.len(), total)),
                )
                .when(entries.is_empty(), |v| {
                    v.child(label(
                        if rows.is_none() {
                            "서비스 경로 설정을 확인할 수 없습니다."
                        } else if total == 0 {
                            "표시할 호스트 경로가 없습니다."
                        } else {
                            "검색 조건에 맞는 서비스 경로가 없습니다."
                        },
                        13.,
                        MUTED,
                    ))
                })
                .children(entries)
                .when(!hostless.is_empty(), |v| {
                    v.child(
                        item().flex_shrink_0().child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .child(bold("호스트 없는 규칙  ·  조회만", 13.))
                                .children(
                                    hostless
                                        .into_iter()
                                        .map(|line| label(line, 12., MUTED).line_height(px(18.))),
                                ),
                        ),
                    )
                });
            return panel.child(routes);
        }
        let list = t
            .list
            .iter()
            .enumerate()
            .filter(|(_, tunnel)| {
                finder::matches(
                    &query,
                    &[&tunnel.name, tunnel.state(), finder::management(tunnel)],
                )
            })
            .collect::<Vec<_>>();
        panel.child(card().p(px(16.)).gap(px(12.))
            .child(row().gap(px(8.)).child(bold("Cloudflare Tunnel",16.))
                .child(finder::count(list.len(),t.list.len()))
                .when(write,|v|v.child(self.act("tunnel-new","＋ 터널 만들기",prompt(Prompt::New),cx).ml_auto().bg(rgb(BLUE_BG)))))
            .child(label("이 도메인이 속한 계정의 터널입니다. 터널을 선택하면 커넥터와 서비스 경로가 열립니다.",12.,MUTED))
            .when(list.is_empty() && self.cloud.busy.is_none(),|v|v.child(label(if t.list.is_empty() {"등록된 터널이 없습니다."} else {"검색 조건에 맞는 터널이 없습니다."},13.,MUTED)))
            .children(list.into_iter().map(|(i,tunnel)|{
                let id=tunnel.id.clone();
                item().child(col().flex_1().min_w_0().gap(px(3.))
                    .child(bold(tunnel.name.clone(),14.).truncate())
                    .child(label(finder::management(tunnel),12.,MUTED)))
                    .child(status(tunnel))
                    .child(button(("open-tunnel",i),"상세 보기 ›",true)
                        .on_click(cx.listener(move |this,_,_,cx|this.tunnel_job(Job::Detail(id.clone()),cx))))
            })))
    }
    fn access_card(&self, z: &Zone, cx: &Context<Self>) -> Div {
        let t = &self.cloud.tunnels;
        let write = self.tunnel_editable();
        let query = t.query(cx);
        let mut total = 0;
        let apps = t
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, app)| {
                let app = finder::access_row(&z.name, app)?;
                total += 1;
                app.matches(&query).then_some((i, app))
            })
            .collect::<Vec<_>>();
        let count = apps.len();
        let mut v=card().p(px(16.)).gap(px(12.))
            .child(row().gap(px(8.)).child(bold("Access 로그인 보호",15.)).child(finder::count(count,total))
                .when(write,|r|r.child(self.act("protect","＋ 이메일 인증",prompt(Prompt::Protect),cx).ml_auto().bg(rgb(BLUE_BG)))))
            .child(label("서비스를 연결하기 전에 호스트별 허용 이메일을 등록하세요. 다른 앱이나 공유 정책은 콘솔에서 관리하세요.",12.,MUTED));
        for (i, app) in apps {
            let target = app.policy_target(z);
            let policy = t.policy.as_ref().filter(|p| Some(p.host()) == target);
            v = v.child(
                item()
                    .items_start()
                    .flex_shrink_0()
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .children(
                                app.addresses
                                    .into_iter()
                                    .map(|address| bold(address, 13.).truncate()),
                            )
                            .child(label(app.name.to_owned(), 12., MUTED).truncate()),
                    )
                    .when_some(target, |r, host| {
                        let title = match policy {
                            Some(PolicyRead::Loading(_)) => {
                                return r
                                    .child(label("허용 목록 조회 중", 12., CPU).flex_shrink_0());
                            }
                            Some(PolicyRead::Failed(..)) => "다시 조회",
                            _ => "허용 목록",
                        };
                        let host = host.to_owned();
                        r.child(button(("policy", i), title, true).flex_shrink_0().on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.tunnel_job(Job::Policy(host.clone()), cx)
                            }),
                        ))
                    })
                    .when(target.is_none(), |r| r.child(label("조회만", 12., MUTED))),
            );
            if let Some(PolicyRead::Failed(_, error)) = policy {
                v = v.child(
                    label(format!("허용 목록 조회 실패  ·  {error}"), 12., ORANGE)
                        .line_height(px(18.))
                        .flex_shrink_0(),
                );
            }
            if let Some(PolicyRead::Ready(p)) = policy {
                v = v.child(
                    row()
                        .gap(px(6.))
                        .child(label(p.emails.clone(), 13., INK).flex_1().min_w_0())
                        .when(write, |r| {
                            r.child(self.act(
                                "acl-edit",
                                "편집",
                                prompt(Prompt::Emails(p.clone())),
                                cx,
                            ))
                            .child(self.act(
                                "acl-del",
                                "보호 삭제",
                                confirm(Change::Policy(p.clone(), None)),
                                cx,
                            ))
                        }),
                );
            }
        }
        v.when(count == 0 && self.cloud.busy.is_none(), |v| {
            v.child(label(
                if total == 0 {
                    "표시할 Access 앱이 없습니다."
                } else {
                    "검색 조건에 맞는 Access 앱이 없습니다."
                },
                13.,
                MUTED,
            ))
        })
    }
}
