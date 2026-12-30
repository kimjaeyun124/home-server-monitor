use super::*;

impl State {
    fn docker_picker_open(&self) -> bool {
        match self.picker {
            Picker::Off => self.docker.is_some(),
            Picker::Docker => true,
            Picker::Proxmox => false,
        }
    }

    fn toggle_docker_picker(&mut self) {
        self.picker = if self.docker_picker_open() {
            Picker::Off
        } else {
            Picker::Docker
        };
        self.docker = None;
    }
}

impl Dashboard {
    pub(in crate::dashboard) fn docker_tunnel(
        &mut self,
        id: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cloud.busy.is_some() {
            return;
        }
        self.live_navigate(Page::Dns, w, cx);
        self.cloud_docker_target(id, cx);
    }
    pub(super) fn connector_controls(&self, cx: &Context<Self>) -> Div {
        let t = &self.cloud.tunnels;
        let mut view = col().gap(px(8.)).child(
            item().child(bold("G10 전용 커넥터", 13.)).child(
                button("connector-check", "상태 조회", false)
                    .ml_auto()
                    .on_click(cx.listener(|this, _, _, cx| this.tunnel_job(Job::Status, cx))),
            ),
        );
        if let Some(connector) = &t.connector {
            let (state, buttons): (&str, &[(&str, &str)]) = match connector.state.as_str() {
                "absent" => ("미설치", &[("install", "설치")]),
                "running" => ("실행 중", &[("restart", "재시작"), ("stop", "중지")]),
                "exited" | "created" => ("중지됨", &[("start", "시작"), ("remove", "제거")]),
                _ => ("상태 확인 필요", &[("stop", "중지")]),
            };
            let mut actions = row().gap(px(6.)).child(label(state, 13., MUTED).mr_auto());
            if self.tunnel_editable() {
                for &(op, title) in buttons {
                    actions = actions.child(self.act(
                        op,
                        title,
                        confirm(Change::Connector(op, connector.id.clone())),
                        cx,
                    ));
                }
            }
            view = view.child(actions);
        }
        view
    }
    pub(super) fn target_actions(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let t = &self.cloud.tunnels;
        let picker = &t.picker;
        let header = row()
            .gap(px(7.))
            .child(bold("서비스 연결", 15.).mr_auto())
            .child(self.act(
                "target-form",
                "직접 입력",
                prompt(Prompt::Add(Origin::Manual)),
                cx,
            ))
            .when(m.live.is_some(), |r| {
                r.child(
                    button("target-docker", "Docker", t.docker_picker_open()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.cloud.tunnels.toggle_docker_picker();
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(t.pve.is_none(), |r| {
                r.child(self.act("target-pve", "Proxmox 연결", prompt(Prompt::Pve), cx))
            })
            .when(t.pve.is_some(), |r| {
                r.child(
                    button("pve-picker", "Proxmox", *picker == Picker::Proxmox).on_click(
                        cx.listener(|this, _, _, cx| {
                            let t = &mut this.cloud.tunnels;
                            t.docker = None;
                            t.picker = if t.picker == Picker::Proxmox {
                                Picker::Off
                            } else {
                                Picker::Proxmox
                            };
                            cx.notify();
                        }),
                    ),
                )
            });
        let mut v = card().p(px(16.)).gap(px(12.)).child(header);
        if *picker == Picker::Proxmox
            && let Some(session) = t.pve.clone()
        {
            v = v.child(
                row()
                    .gap(px(7.))
                    .child(label("VM · LXC", 13., MUTED).mr_auto())
                    .child(
                        button("pve-reload", "다시 조회", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.tunnel_job(Job::Connect(session.clone()), cx)
                            },
                        )),
                    )
                    .child(
                        button("pve-forget", "연결 해제", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                let t = &mut this.cloud.tunnels;
                                t.pve = None;
                                t.guests.clear();
                                t.ips = None;
                                t.picker = Picker::Off;
                                cx.notify();
                            },
                        )),
                    ),
            );
            if t.guests.is_empty() {
                v = v.child(label("조회 가능한 게스트가 없습니다.", 13., MUTED))
            }
            for (i, g) in t.guests.iter().enumerate() {
                let guest = g.clone();
                v = v.child(
                    item()
                        .child(bold(g.label(), 13.).truncate().flex_1())
                        .child(label(g.status.clone(), 12., MUTED))
                        .when(g.status == "running", |r| {
                            r.child(button(("addresses", i), "주소 조회", true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.tunnel_job(Job::Addresses(guest.clone()), cx)
                                }),
                            ))
                        }),
                );
                if let Some((_, ips)) = t.ips.as_ref().filter(|(selected, _)| selected == g) {
                    for (j, ip) in ips.iter().enumerate() {
                        v = v.child(
                            row()
                                .gap(px(10.))
                                .child(label(ip.to_string(), 13., INK).ml_auto())
                                .child(self.act(
                                    ("ip", j),
                                    "연결",
                                    prompt(Prompt::Add(Origin::Guest(g.clone(), *ip))),
                                    cx,
                                )),
                        );
                    }
                }
            }
        } else if t.docker_picker_open() {
            v = v.child(label(
                "G10 전용 커넥터에서 접근할 TCP 게시 포트를 선택하세요.",
                12.,
                MUTED,
            ));
            let mut count = 0;
            let live = m
                .live
                .as_ref()
                .filter(|l| l.error.is_none())
                .and_then(|l| l.latest.as_ref());
            for c in live
                .into_iter()
                .flat_map(|s| s.containers())
                .filter(|c| c.state == "running" && t.docker.as_ref().is_none_or(|id| id == &c.id))
            {
                for port in c
                    .ports
                    .iter()
                    .flatten()
                    .filter(|p| p.protocol.eq_ignore_ascii_case("tcp") && p.host_port > 0)
                {
                    let src = Origin::Docker(c.id.clone(), port.host_port, c.name.clone());
                    v = v.child(
                        item()
                            .child(bold(c.name.clone(), 13.).truncate().flex_1())
                            .child(label(
                                format!("G10 {}  →  {}", port.host_port, port.container_port),
                                12.,
                                MUTED,
                            ))
                            .child(self.act(("port", count), "연결", prompt(Prompt::Add(src)), cx)),
                    );
                    count += 1usize;
                }
            }
            if count == 0 {
                v=v.child(label("실행 중인 컨테이너의 게시 포트가 없습니다. 같은 네트워크의 기존 커넥터는 직접 입력으로 연결하세요.",13.,MUTED))
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_scoped_picker_closes_before_showing_all_ports() {
        let mut state = State::default();
        assert!(!state.docker_picker_open());
        state.set_docker("container".into());
        assert!(state.docker_picker_open());
        state.toggle_docker_picker();
        assert!(state.picker == Picker::Off && state.docker.is_none());
        assert!(!state.docker_picker_open());
        state.toggle_docker_picker();
        assert!(state.docker_picker_open() && state.docker.is_none());
        state.toggle_docker_picker();
        assert!(!state.docker_picker_open());
    }

    #[test]
    fn switching_from_proxmox_opens_the_unfiltered_docker_picker() {
        let mut state = State {
            picker: Picker::Proxmox,
            docker: Some("old".into()),
            ..Default::default()
        };
        assert!(!state.docker_picker_open());
        state.toggle_docker_picker();
        assert!(state.docker_picker_open() && state.docker.is_none());
    }
}
