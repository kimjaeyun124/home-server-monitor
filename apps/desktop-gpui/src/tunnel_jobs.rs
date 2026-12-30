//! 기존 DNS 작업 큐를 사용한다. 자동 갱신은 현재 목록 또는 상세 조회만 반복한다.
use super::*;
use crate::{cloudflare::Client, lab::Result, ubuntu::Profile};
use serde_json::json;

#[derive(Clone)]
pub(in crate::dashboard) enum Origin {
    Manual,
    Docker(String, u16, String),
    Guest(Guest, IpAddr),
}
#[derive(Clone)]
pub(in crate::dashboard) enum Change {
    Create(String),
    Delete(String, String),
    Route(Route, Origin),
    Connector(&'static str, String),
    Protect(String, String),
    Policy(Protection, Option<String>),
}
pub(in crate::dashboard) enum Job {
    List,
    Detail(String),
    Access,
    Policy(String),
    Connect(Arc<ReadOnly>),
    Addresses(Guest),
    Status,
    Apply(Change),
}
enum Output {
    List(Vec<Tunnel>),
    Detail(Detail),
    Access(Vec<Value>),
    Policy(PolicyRead),
    Guests(Arc<ReadOnly>, Vec<Guest>),
    Addresses(Guest, Vec<IpAddr>),
    Connector(crate::ssh::ConnectorStatus),
    Saved(&'static str, Job),
}
struct Target {
    zone: Zone,
    detail: Option<Arc<Detail>>,
    profile: Option<Profile>,
    pve: Option<Arc<ReadOnly>>,
}
impl Target {
    fn current(&self) -> Result<&Detail> {
        self.detail.as_deref().ok_or(CHANGED)
    }
    fn pve(&self) -> Result<&ReadOnly> {
        self.pve.as_deref().ok_or("Proxmox에 먼저 연결하세요.")
    }
    fn ssh(&self, body: Value) -> Result<crate::ssh::ConnectorStatus> {
        crate::ssh::connector(
            self.profile
                .as_ref()
                .ok_or("연결된 G10 프로필이 필요합니다.")?,
            body,
        )
    }
    fn execute(self, c: &Client, job: Job) -> Result<Output> {
        let z = &self.zone;
        Ok(match job {
            Job::List => Output::List(c.tunnels(z)?),
            Job::Detail(id) => Output::Detail(c.tunnel_info(z, &id)?),
            Job::Access => Output::Access(c.access_apps(z)?),
            // 허용 목록 조회 실패는 전체 목록과 분리해 요청한 호스트에만 표시한다.
            Job::Policy(host) => Output::Policy(match c.protection(z, &host) {
                Ok(policy) => PolicyRead::Ready(policy),
                Err(error) => PolicyRead::Failed(host, error),
            }),
            Job::Connect(session) => {
                let list = session.guests()?;
                Output::Guests(session, list)
            }
            Job::Addresses(g) => {
                let ips = self.pve()?.addresses(&g)?;
                Output::Addresses(g, ips)
            }
            Job::Status => {
                Output::Connector(self.ssh(json!({"op":"check","id":self.current()?.tunnel.id}))?)
            }
            Job::Apply(change) => {
                if !c.writable {
                    return Err("조회 전용 연결입니다.");
                }
                match change {
                    Change::Create(name) => {
                        let id = c.tunnel_create(z, &name)?;
                        Output::Saved("터널을 만들었습니다. 커넥터를 연결하세요.", Job::Detail(id))
                    }
                    Change::Delete(id, name) => {
                        if self.current()?.tunnel.id != id {
                            return Err(CHANGED);
                        }
                        c.tunnel_delete(z, &id, &name)?;
                        Output::Saved("터널을 삭제했습니다.", Job::List)
                    }
                    Change::Connector(op, expected) => {
                        let id = &self.current()?.tunnel.id;
                        let mut request = json!({"op":op,"id":id,"expected":expected});
                        if op == "install" {
                            let fresh = c.tunnel_info(z, id)?;
                            if !fresh.tunnel.remote()
                                || fresh.config != self.current()?.config
                                || fresh.tunnel.name != self.current()?.tunnel.name
                            {
                                return Err(CHANGED);
                            }
                            request["token"] = c.connector_token(z, id)?.into();
                        }
                        Output::Connector(self.ssh(request)?)
                    }
                    Change::Route(route, origin) => {
                        let detail = self.current()?;
                        let id = &detail.tunnel.id;
                        match origin {
                            Origin::Manual => (),
                            Origin::Docker(cid, port, _) => {
                                let fresh = c.tunnel_info(z, id)?;
                                if fresh.tunnel.status != "healthy" || fresh.connectors.len() != 1 {
                                    return Err("G10 전용 커넥터 하나만 연결된 터널을 사용하세요.");
                                }
                                self.ssh(
                                    json!({"op":"verify","id":id,"connector":fresh.connectors[0].id,"container":cid,"port":port}),
                                )?;
                            }
                            Origin::Guest(g, ip) => {
                                if !self.pve()?.addresses(&g)?.contains(&ip) {
                                    return Err(CHANGED);
                                }
                            }
                        }
                        c.change_route(z, id, detail.config.as_ref().ok_or(CHANGED)?, &route)?;
                        Output::Saved(
                            "서비스 경로와 DNS 설정을 반영했습니다.",
                            Job::Detail(id.clone()),
                        )
                    }
                    Change::Protect(host, allowed) => {
                        c.protect(z, &host, &allowed)?;
                        Output::Saved("이메일 허용 정책을 연결했습니다.", Job::Access)
                    }
                    Change::Policy(before, next) => {
                        c.access_update(z, &before, next.as_deref())?;
                        Output::Saved("Access 설정을 반영했습니다.", Job::Access)
                    }
                }
            }
        })
    }
}
impl Dashboard {
    pub(in crate::dashboard) fn tunnel_open(&mut self, z: Zone, cx: &mut Context<Self>) {
        if self.cloud.busy.is_some() || account(&z).is_err() {
            return;
        }
        let docker = self.cloud.tunnels.docker.take();
        self.cloud.tunnels = State {
            zone: Some(z),
            docker,
            ..Default::default()
        };
        self.tunnel_job(Job::List, cx);
    }
    pub(in crate::dashboard) fn tunnel_refresh(&mut self, cx: &mut Context<Self>) {
        let t = &self.cloud.tunnels;
        self.tunnel_job(
            if t.access {
                Job::Access
            } else if let Some(id) = &t.selected {
                Job::Detail(id.clone())
            } else {
                Job::List
            },
            cx,
        )
    }
    pub(in crate::dashboard) fn tunnel_job(&mut self, job: Job, cx: &mut Context<Self>) {
        self.run_tunnel_job(job, None, cx)
    }
    fn run_tunnel_job(&mut self, job: Job, notice: Option<&'static str>, cx: &mut Context<Self>) {
        if self.cloud.busy.is_some() || self.cloud.client.is_none() {
            return;
        }
        let state = &mut self.cloud.tunnels;
        let Some(zone) = state.zone.clone() else {
            return;
        };
        let view = matches!(job, Job::List | Job::Detail(_) | Job::Access);
        if view {
            let access = matches!(job, Job::Access);
            let selected = match &job {
                Job::Detail(id) => Some(id.clone()),
                _ => None,
            };
            if access != state.access || selected != state.selected {
                state.search = None;
                self.cloud.scroll.set_offset(Default::default());
            }
            state.access = access;
            if selected != state.selected {
                state.detail = None;
                state.connector = None;
                state.picker = Picker::Off;
                state.selected = selected;
            }
            state.policy = None;
        } else if let Job::Policy(host) = &job {
            state.policy = Some(PolicyRead::Loading(host.clone()));
        }
        let write = matches!(job, Job::Apply(_));
        let target = Target {
            zone,
            detail: state.detail.clone(),
            profile: cx.global::<crate::Session>().ubuntu.clone(),
            pve: state.pve.clone(),
        };
        self.cloud.notice = notice.map(|s| (s.to_owned(), GREEN));
        let label = if write {
            "설정 적용 중"
        } else {
            "설정 조회 중"
        };
        self.dns_request(
            label,
            move |c| target.execute(c, job),
            move |this, result, cx| this.finish_tunnel_job(view, write, notice, result, cx),
            cx,
        );
    }
    fn finish_tunnel_job(
        &mut self,
        view: bool,
        write: bool,
        notice: Option<&'static str>,
        result: Result<Output>,
        cx: &mut Context<Self>,
    ) {
        let this = self;
        let t = &mut this.cloud.tunnels;
        if view {
            t.failed = result.is_err();
            if !t.failed {
                t.checked = crate::ubuntu::clock(time::OffsetDateTime::now_utc());
            }
        }
        match result {
            Ok(Output::Saved(message, next)) => {
                t.picker = Picker::Off;
                t.docker = None;
                this.run_tunnel_job(next, Some(message), cx);
                return;
            }
            Ok(Output::List(list)) => t.list = list,
            Ok(Output::Detail(d)) => t.detail = Some(Arc::new(d)),
            Ok(Output::Access(list)) => t.apps = list,
            Ok(Output::Policy(policy)) => t.policy = Some(policy),
            Ok(Output::Guests(s, list)) => {
                t.pve = Some(s);
                t.guests = list;
                t.picker = Picker::Proxmox;
                t.ips = None;
            }
            Ok(Output::Addresses(g, ips)) => t.ips = Some((g, ips)),
            Ok(Output::Connector(status)) => {
                t.connector = Some(status);
                if write {
                    let next = t.selected.clone().map_or(Job::List, Job::Detail);
                    this.run_tunnel_job(
                        next,
                        Some("G10 작업을 마쳤습니다. 터널 상태 반영에는 시간이 걸릴 수 있습니다."),
                        cx,
                    );
                    return;
                }
            }
            Err(err) => {
                if write {
                    t.failed = true;
                }
                let msg = if let Some(done) = notice {
                    format!("{done}  ·  후속 조회 실패  ·  {err}")
                } else {
                    err.to_string()
                };
                this.cloud.notice = Some((msg, ORANGE));
            }
        }
        this.schedule_cloud_read(1, None, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_account_error_stays_with_the_requested_policy_host() {
        let target = || Target {
            zone: Zone {
                id: "a".repeat(32),
                name: "example.test".into(),
                status: "active".into(),
                account: None,
            },
            detail: None,
            profile: None,
            pve: None,
        };
        for writable in [false, true] {
            let client = Client::new("fixture", writable).unwrap();
            let Err(account_error) = target().execute(&client, Job::Access) else {
                panic!("계정이 없는 도메인은 Access 목록을 조회할 수 없습니다.");
            };
            for host in ["shop.example.test", "files.example.test"] {
                let Ok(Output::Policy(PolicyRead::Failed(requested, error))) =
                    target().execute(&client, Job::Policy(host.into()))
                else {
                    panic!("허용 목록 오류는 해당 호스트에만 표시해야 합니다.");
                };
                assert_eq!(requested, host);
                assert_eq!(error, account_error);
            }
        }
    }
}
