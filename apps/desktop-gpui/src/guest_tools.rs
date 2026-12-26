//! 전체 개요와 게스트별 Docker 및 파일시스템 조회. 같은 세션에서만 비동기 결과를 반영한다.
use super::*;
use crate::ssh::{
    Container, Destination, Target,
    ops::{self, Action, Docker, Volume},
};
use std::time::{Duration, Instant};

enum Reading {
    Containers(Docker),
    Storage(Vec<Volume>),
    Node(Box<crate::ssh::node::Snapshot>),
}

#[derive(Default)]
pub(super) struct Tools {
    pub(super) node: node_page::Overview,
    docker: Docker,
    volumes: Vec<Volume>,
    busy: Option<Page>,
    last: Option<(Page, Instant)>,
    error: Option<(Page, &'static str)>,
    pending: Option<(Container, Action)>,
    notice: Option<String>,
}

impl Tools {
    pub(super) fn check_node(&mut self, m: &Monitor) {
        if !self.node.belongs_to(m) {
            self.node = Default::default();
            if self.busy == Some(Page::Proxmox) {
                self.busy = None;
            }
            if self.last.is_some_and(|(p, _)| p == Page::Proxmox) {
                self.last = None;
            }
        }
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn count(&self) -> Option<usize> {
        if self.docker.items.is_empty() {
            None
        } else {
            Some(self.docker.items.len())
        }
    }
}

impl Dashboard {
    pub(super) fn refresh_guest_tools(&mut self, force: bool, cx: &mut Context<Self>) {
        let page = self.page;
        let tools = &mut self.guest_tools;
        let node = page == Page::Proxmox;
        let interval = if node { crate::ubuntu::INTERVAL } else { 10 };
        if !matches!(page, Page::Storage | Page::Docker | Page::Proxmox)
            || tools.busy.is_some()
            || tools.pending.is_some()
            || (!force
                && tools
                    .last
                    .is_some_and(|(p, t)| p == page && t.elapsed() < Duration::from_secs(interval)))
        {
            return;
        }
        let model = self.monitor.read(cx);
        let started = Instant::now();
        let session;
        let query: Box<dyn FnOnce() -> crate::lab::Result<Reading> + Send> = if node {
            let Some(client) = model.pve.client.as_ref().filter(|_| {
                model.pve.active
                    && !model.paused
                    && model.pve.error.is_none()
                    && model.pve.updated.is_some()
            }) else {
                return;
            };
            let host = client.host.clone();
            let initial = tools.node.begin(client);
            session = Arc::downgrade(&tools.node.session);
            Box::new(move || {
                crate::ssh::node::read(&host, initial)
                    .map(Box::new)
                    .map(Reading::Node)
            })
        } else {
            let Some(route) = self.pve.route(model) else {
                return;
            };
            session = route.session.clone();
            Box::new(move || {
                if page == Page::Docker {
                    ops::containers(route).map(Reading::Containers)
                } else {
                    ops::storage(route).map(Reading::Storage)
                }
            })
        };
        tools.busy = Some(page);
        cx.notify();
        let work = cx.background_executor().spawn(async move { query() });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none() {
                    return;
                }
                let tools = &mut this.guest_tools;
                tools.busy = None;
                if page == Page::Proxmox
                    && (this.page != page
                        || this.monitor.read(cx).paused
                        || this.monitor.read(cx).pve.error.is_some())
                {
                    tools.last = None;
                    cx.notify();
                    this.refresh_guest_tools(false, cx);
                    return;
                }
                // 본체는 기존 목록 갱신 주기에 맞춰 조회한다. SSH 왕복 시간으로 한 주기를 건너뛰지 않는다.
                tools.last = Some((page, if node { started } else { Instant::now() }));
                tools.error = None;
                match result {
                    Ok(Reading::Containers(docker)) => tools.docker = docker,
                    Ok(Reading::Storage(volumes)) => tools.volumes = volumes,
                    Ok(Reading::Node(sample)) => tools.node.accept(sample),
                    Err(e) if page == Page::Proxmox => tools.node.error = Some(e),
                    Err(e) => {
                        if page == Page::Docker {
                            tools.docker = Docker::default()
                        } else {
                            tools.volumes.clear()
                        }
                        tools.error = Some((page, e))
                    }
                }
                cx.notify();
                if this.page != page {
                    this.refresh_guest_tools(false, cx)
                }
            });
        })
        .detach();
    }

    fn confirm_guest_control(&mut self, cx: &mut Context<Self>) {
        let Some((container, action)) = self.guest_tools.pending.take() else {
            return;
        };
        if self.page != Page::Docker
            || self.guest_tools.busy.is_some()
            || !self.guest_tools.docker.items.contains(&container)
            || !action.allowed(&container)
        {
            return;
        }
        let Some(route) = self.pve.route(self.monitor.read(cx)) else {
            return;
        };
        let session = route.session.clone();
        self.guest_tools.busy = Some(Page::Docker);
        self.guest_tools.notice =
            Some(format!("{}  ·  {} 요청 중", container.name, action.label()));
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { ops::control(route, &container, action) });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |this, cx| {
                if session.upgrade().is_none() {
                    return;
                }
                let tools = &mut this.guest_tools;
                tools.busy = None;
                tools.docker = Docker::default();
                tools.notice = Some(result.err().unwrap_or("작업을 완료했습니다.").into());
                this.refresh_guest_tools(true, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn tools_card(&self, title: &'static str, path: &str, cx: &Context<Self>) -> Div {
        let t = &self.guest_tools;
        let mut panel = card().p(px(16.)).gap(px(12.)).child(
            row()
                .gap(px(8.))
                .child(icon(path, CPU, 18.))
                .child(bold(title, 15.))
                .when(t.busy.is_some(), |r| {
                    r.child(label("조회 및 작업 중…", 12., MUTED).ml_auto())
                })
                .when(t.busy.is_none() && t.pending.is_none(), |r| {
                    r.child(
                        button("inside-refresh", "다시 조회", false)
                            .ml_auto()
                            .on_click(
                                cx.listener(|this, _, _, cx| this.refresh_guest_tools(true, cx)),
                            ),
                    )
                }),
        );
        if let Some((page, error)) = t.error
            && page == self.page
        {
            panel = panel.child(label(error, 13., ORANGE));
        }
        panel
    }

    pub(super) fn guest_volumes(&self, cx: &Context<Self>) -> Div {
        let mut panel = self.tools_card("파일시스템", DRIVE, cx);
        for v in &self.guest_tools.volumes {
            let ratio = v.used as f32 / v.total as f32;
            let color = if ratio >= 0.85 { ORANGE } else { CPU };
            panel = panel.child(
                row()
                    .gap(px(12.))
                    .child(bold(v.mount.clone(), 13.).w(px(144.)).truncate())
                    .child(
                        div().h(px(6.)).rounded_full().flex_1().bg(rgb(LINE)).child(
                            div()
                                .h_full()
                                .w(relative(ratio.min(1.)))
                                .rounded_full()
                                .bg(rgb(color)),
                        ),
                    )
                    .child(label(format!("{:.1}%", ratio * 100.), 13., color))
                    .child(label(
                        format!(
                            "{:.1} / {:.1} GiB",
                            v.used as f64 / 1073741824.,
                            v.total as f64 / 1073741824.
                        ),
                        12.,
                        MUTED,
                    )),
            );
        }
        panel
    }

    pub(super) fn guest_docker(&self, m: &Monitor, narrow: bool, cx: &Context<Self>) -> Div {
        let t = &self.guest_tools;
        let mut panel = self.tools_card("Docker 컨테이너", BOX, cx);
        let Some(route) = self.pve.route(m) else {
            return div();
        };
        if let Some(note) = &t.notice {
            panel = panel.child(label(note.clone(), 12., INK));
        }
        if let Some((c, action)) = &t.pending {
            panel = panel.child(
                col()
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(rgb(0xfff6ea))
                    .gap(px(6.))
                    .child(bold(
                        format!("{}   /   {}", route.guest.label(), c.name),
                        13.,
                    ))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                label(
                                    format!(
                                        "{} 작업을 실행할까요? 서비스에 영향을 줄 수 있습니다.",
                                        action.label()
                                    ),
                                    12.,
                                    ORANGE,
                                )
                                .flex_1(),
                            )
                            .child(button("cancel-guest-docker", "취소", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.guest_tools.cancel();
                                    cx.notify()
                                }),
                            ))
                            .child(button("confirm-guest-docker", "실행 확인", true).on_click(
                                cx.listener(|this, _, _, cx| this.confirm_guest_control(cx)),
                            )),
                    ),
            );
        }
        if t.docker.items.is_empty() && t.error.is_none() && t.busy.is_none() {
            return panel.child(label("등록된 컨테이너가 없습니다.", 13., MUTED));
        }
        for (index, c) in t.docker.items.iter().enumerate() {
            let mut line = row()
                .id(("inside-docker", index))
                .gap(px(9.))
                .py(px(10.))
                .border_t_1()
                .border_color(rgb(LINE))
                .child(icon(BOX, CPU, 17.))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(bold(c.name.clone(), 13.).truncate())
                        .child(label(c.image.clone(), 12., MUTED).truncate()),
                )
                .child(label(
                    c.label(),
                    12.,
                    if c.running() { GREEN } else { MUTED },
                ));
            if !narrow && let Some((cpu, mem)) = t.docker.usage.get(c.identifier()) {
                line = line.child(
                    col()
                        .w(px(95.))
                        .child(label(format!("CPU  {cpu}"), 12., INK).truncate())
                        .child(label(mem.clone(), 12., MUTED).truncate()),
                );
            }
            for (title, target) in [
                ("터미널", Target::Shell(c.clone())),
                ("로그", Target::Logs(c.clone())),
            ] {
                if !c.running() && !target.read_only() {
                    continue;
                }
                let session = route.session.clone();
                line = line.child(button((title, index), title, false).on_click(cx.listener(
                    move |this, _, w, cx| {
                        if let Some(route) = this.pve.route(this.monitor.read(cx))
                            && session.ptr_eq(&route.session)
                        {
                            this.start_workspace(
                                Destination::Guest(route),
                                Some(target.clone()),
                                w,
                                cx,
                            );
                        }
                    },
                )));
            }
            if t.busy.is_none() && t.pending.is_none() {
                for op in [Action::Start, Action::Stop, Action::Restart]
                    .into_iter()
                    .filter(|a| a.allowed(c))
                {
                    let item = c.clone();
                    let session = route.session.clone();
                    line = line.child(button((op.label(), index), op.label(), true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if session.upgrade().is_some()
                                && this.guest_tools.busy.is_none()
                                && this.guest_tools.docker.items.contains(&item)
                            {
                                this.guest_tools.pending = Some((item.clone(), op));
                                this.guest_tools.notice = None;
                                cx.notify();
                            }
                        }),
                    ));
                }
            }
            panel = panel.child(line);
        }
        panel
    }
}
