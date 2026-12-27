//! 선택한 VM·LXC의 상태와 할당량은 SSH 접속 여부와 무관하게 표시한다.
use super::*;

fn stat(path: &str, title: &str, value: String, hint: String) -> Div {
    card()
        .p(px(14.))
        .gap(px(10.))
        .flex_1()
        .min_w_0()
        .child(row().gap(px(6.)).child(icon(path, CPU, 16.)).child(label(
            title.to_owned(),
            13.,
            MUTED,
        )))
        .child(bold(value, 20.).truncate())
        .child(label(hint, 12., MUTED).truncate())
}
fn amount(bytes: Option<u64>) -> String {
    bytes.map(memory).unwrap_or_else(|| "—".into())
}

fn vm_address_preview(text: &str, composing: bool) -> Result<Option<String>, &'static str> {
    let address = text.trim();
    if composing || address.is_empty() {
        return Ok(None);
    }
    // 실제 대상 지정과 동일한 파서가 허용한 주소만 미리 보기에 노출한다.
    match Vm::parse(address) {
        Ok(vm) => Ok(Some(vm.address())),
        Err(_) if address.starts_with("ssh ") => {
            Err("ssh 명령을 빼고 사용자@IPv4 또는 사용자@IPv4:포트만 입력하세요.")
        }
        Err(_) if !address.contains('@') => Err("사용자 이름과 IPv4 주소 사이에 @를 넣으세요."),
        Err(_) if address.matches(':').count() > 1 => {
            Err("이 연결에는 VM의 IPv4 주소를 사용하세요.")
        }
        Err(_)
            if address.split_once('@').is_some_and(|(_, host)| {
                host.split_once(':')
                    .is_some_and(|(_, port)| !matches!(port.parse::<u16>(), Ok(1..)))
            }) =>
        {
            Err("포트는 1에서 65535 사이로 입력하거나 콜론과 포트를 함께 빼세요.")
        }
        Err(_) => Err("VM의 사용자 이름과 IPv4 주소를 확인하세요. 예시  dev@192.0.2.10"),
    }
}

// 계정 이름이나 경유 노드가 길어도 실제 목적지인 IP와 포트는 항상 남긴다.
fn vm_address_line(value: String, size: f32, color: u32) -> Stateful<Div> {
    let (prefix, destination) = value.split_at(value.rfind('@').unwrap_or(0));
    row()
        .min_w_0()
        .child(label(prefix.to_owned(), size, color).min_w_0().truncate())
        .child(label(destination.to_owned(), size, color).flex_shrink_0())
        .id("vm-ssh-address")
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(value.clone().into())).into())
}

impl Dashboard {
    pub(super) fn guest_storage(&self, item: &Item) -> Div {
        let g = &item.guest;
        // QEMU의 cluster/resources는 파일시스템을 측정하지 못할 때도 0을 반환한다.
        let used = item
            .disk
            .filter(|_| g.kind == "lxc" && g.status == "running");
        let mut disk = card()
            .p(px(16.))
            .gap(px(14.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(DRIVE, CPU, 18.))
                    .child(bold(g.label(), 14.).truncate()),
            )
            .child(
                row()
                    .child(label("할당된 디스크", 13., MUTED))
                    .child(bold(amount(item.maxdisk), 14.).ml_auto()),
            );
        if let Some((used, max)) = used.zip(item.maxdisk).filter(|(_, v)| *v > 0) {
            let ratio = used as f32 / max as f32;
            disk = disk.child(
                row()
                    .gap(px(14.))
                    .child(bold("/", 14.))
                    .child(
                        div().flex_1().h(px(6.)).rounded_full().bg(rgb(LINE)).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(ratio.min(1.)))
                                .bg(rgb(if ratio >= 0.85 { ORANGE } else { CPU })),
                        ),
                    )
                    .child(label(
                        format!("{:.1}%   ·   {} 사용", ratio * 100., memory(used)),
                        13.,
                        INK,
                    )),
            );
        }
        disk
    }

    pub(super) fn guest_overview(&self, m: &Monitor, item: &Item, cx: &Context<Self>) -> Div {
        let g = &item.guest;
        let running = g.status == "running";
        let state = match g.status.as_str() {
            "running" => "실행 중",
            "stopped" => "정지",
            other => other,
        };
        let uptime = item.uptime.filter(|_| running).map_or("—".into(), |s| {
            format!("{}일 {}시간 {}분", s / 86400, s / 3600 % 24, s / 60 % 60)
        });
        let cpu = item
            .cpu
            .filter(|_| running)
            .map_or("—".into(), |v| format!("{:.1}%", v * 100.));
        let mem = item.mem.filter(|_| running);
        let ram = mem
            .zip(item.maxmem)
            .filter(|(_, max)| *max > 0)
            .map_or("—".into(), |(used, max)| {
                format!("{:.1}%", used as f64 * 100. / max as f64)
            });
        col()
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                card()
                    .p(px(16.))
                    .gap(px(12.))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(icon(if g.kind == "lxc" { BOX } else { DRIVE }, CPU, 21.))
                            .child(
                                bold(
                                    if g.name.is_empty() {
                                        format!("게스트 {}", g.vmid)
                                    } else {
                                        g.name.clone()
                                    },
                                    18.,
                                )
                                .truncate()
                                .min_w_0(),
                            )
                            .child(dot(if running { GREEN } else { MUTED }))
                            .child(label(
                                state.to_owned(),
                                12.,
                                if running { GREEN } else { MUTED },
                            ))
                            .child(button("guest-list", "서버 목록", false).ml_auto().on_click(
                                cx.listener(|this, _, _, cx| this.navigate(Page::Hosts, cx)),
                            )),
                    )
                    .child(
                        row()
                            .gap(px(12.))
                            .child(label(
                                format!(
                                    "{} {}   ·   {}",
                                    if g.kind == "lxc" { "LXC" } else { "VM" },
                                    g.vmid,
                                    g.node
                                ),
                                13.,
                                MUTED,
                            ))
                            .child(label(format!("가동 시간   {uptime}"), 12., MUTED).ml_auto()),
                    ),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(stat(
                        CHIP,
                        "CPU",
                        cpu,
                        item.maxcpu
                            .map_or("—".into(), |n| format!("가상 CPU {n}개")),
                    ))
                    .child(stat(
                        MEMORY_ICON,
                        "메모리",
                        ram,
                        format!("{} / {}", amount(mem), amount(item.maxmem)),
                    ))
                    .child(stat(
                        DRIVE,
                        "디스크",
                        amount(item.maxdisk),
                        "할당 용량".into(),
                    ))
                    .child(stat(
                        TRAFFIC,
                        "네트워크",
                        format!("↓ {}", amount(item.netin.filter(|_| running))),
                        format!("↑ {}  ·  누적", amount(item.netout.filter(|_| running))),
                    )),
            )
            .child(self.pve_detail(m, item, cx))
            .child(self.recovery_card(m, item, cx))
    }
}

pub(super) fn inside_allowed(m: &Monitor, g: &Guest) -> bool {
    !m.paused
        && m.pve.active
        && m.pve.error.is_none()
        && g.status == "running"
        && m.pve
            .items
            .iter()
            .any(|i| i.guest == *g && i.lock.is_none())
}

impl Panel {
    // 전원 상태가 바뀌어도 개요는 유지하되 내부 명령과 대기 중인 파일 전송의 수명은 끝낸다.
    pub(in crate::dashboard) fn sync_guest(&mut self, m: &Monitor) -> bool {
        if self.selected.is_none() {
            return false;
        }
        let Some(i) = self.current(m) else {
            self.selected = None;
            return true;
        };
        let active = inside_allowed(m, &i.guest);
        let selected = self.selected.as_mut().unwrap();
        selected
            .recovery
            .sync(m, i, selected.guest.status != i.guest.status);
        selected.guest.status.clone_from(&i.guest.status);
        if selected.enabled == active {
            return false;
        }
        selected.enabled = active;
        selected.session = Arc::new(());
        !active
    }
    pub(in crate::dashboard) fn route(&self, m: &Monitor) -> Option<GuestRoute> {
        let i = self.current(m)?;
        let selected = self.selected.as_ref()?;
        if !selected.enabled
            || !inside_allowed(m, &i.guest)
            || (i.guest.kind == "qemu" && selected.vm.is_none())
        {
            return None;
        }
        Some(GuestRoute {
            client: selected.client.clone(),
            guest: i.guest.clone(),
            vm: selected.vm.clone(),
            session: Arc::downgrade(&selected.session),
        })
    }
}

impl Dashboard {
    pub(in crate::dashboard) fn reset_inside(&mut self, cx: &mut Context<Self>) {
        self.ssh = None;
        self.guest_tools = guest_tools::Tools::new(cx);
        self.delivery = guest_deployments::Panel::new(cx);
        self.projects = live_projects::State::new(cx);
        self.dokploy.disconnect(cx);
        self.files = storage_files::State::new(cx);
    }

    pub(in crate::dashboard) fn guest_navigate(
        &mut self,
        page: Page,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if page == Page::Terminal
            && let Some(route) = self.pve.route(self.monitor.read(cx))
        {
            self.start_workspace(Destination::Guest(route), None, w, cx);
            return;
        }
        self.navigate(page, cx);
        if page == Page::Deployments {
            self.open_guest_deployments(cx);
        }
        self.refresh_guest_tools(true, cx);
        w.focus(&self.focus, cx);
    }

    pub(super) fn guest_access(&self, m: &Monitor, item: &Item, cx: &Context<Self>) -> Div {
        let g = &item.guest;
        let mut card = card().p(px(16.)).gap(px(10.)).child(
            row()
                .gap(px(8.))
                .child(icon("M4 5l7 7-7 7 M13 18h7", CPU, 18.))
                .child(bold("게스트 연결", 15.))
                .child(label(g.label(), 12., MUTED).min_w_0().truncate().ml_auto()),
        );
        if !inside_allowed(m, g) {
            return card.child(label(
                if g.status != "running" {
                    "게스트가 실행 중일 때 배포 관리, Docker, 터미널과 파일 관리를 사용할 수 있습니다."
                } else if item.lock.is_some() {
                    "진행 중인 작업이 끝나면 다시 선택하세요."
                } else {
                    "서버 연결과 실시간 갱신을 확인하세요."
                },
                13.,
                MUTED,
            ));
        }
        if g.kind == "qemu" {
            if self.page == Page::Deployments {
                card = card.child(label(
                    "이 VM에 SSH로 연결하면 Dokploy API 키 없이 프로젝트를 배포할 수 있습니다.",
                    13.,
                    INK,
                ));
            }
            let vm = self.pve.selected.as_ref().and_then(|s| s.vm.as_ref());
            if let Some(vm) = vm {
                card = card.child(
                    row()
                        .gap(px(8.))
                        .child(vm_address_line(
                            format!("{} 경유   →   {}", g.node, vm.address()),
                            13.,
                            INK,
                        ))
                        .child(
                            button("vm-unbind", "SSH 대상 변경", false)
                                .flex_shrink_0()
                                .ml_auto()
                                .on_click(cx.listener(|this, event: &ClickEvent, w, cx| {
                                    if event.click_count() == 1 {
                                        this.review_vm_change(w, cx);
                                    }
                                })),
                        ),
                );
            } else {
                return card.child(self.vm_address_form(g, cx));
            }
        } else {
            card = card.child(label(
                format!(
                    "{} SSH 경유   →   LXC {}   ·   컨테이너 내부 관리자 권한",
                    g.node, g.vmid
                ),
                12.,
                MUTED,
            ));
        }
        card.child(
            row().gap(px(8.)).children(
                [
                    (Page::Deployments, "배포 관리"),
                    (Page::Docker, "Docker"),
                    (Page::Terminal, "터미널 열기"),
                    (Page::Storage, "저장 공간"),
                ]
                .into_iter()
                .filter(|(page, _)| *page != self.page)
                .map(|(page, title)| {
                    button(title, title, page == Page::Terminal).on_click(
                        cx.listener(move |this, _, w, cx| this.guest_navigate(page, w, cx)),
                    )
                }),
            ),
        )
    }
    fn vm_address_form(&self, guest: &Guest, cx: &Context<Self>) -> Div {
        let input = self.pve.vm_input.read(cx);
        let preview = vm_address_preview(&input.text, input.composing());
        let bind = if let Ok(Some(expected)) = &preview {
            let expected = expected.clone();
            let target = guest.clone();
            button("vm-bind", "대상 지정", true)
                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                    let input = this.pve.vm_input.read(cx);
                    if e.click_count() != 1
                        || input.composing()
                        || !inside_allowed(this.monitor.read(cx), &target)
                    {
                        return;
                    }
                    if let Ok(vm) = Vm::parse(&input.text)
                        && vm.address() == expected
                        && let Some(selected) = &mut this.pve.selected
                        && selected.guest == target
                        && selected.vm.is_none()
                    {
                        selected.vm = Some(vm);
                        this.guest_navigate(this.page, w, cx);
                    }
                }))
                .into_any_element()
        } else {
            row()
                .h(px(30.))
                .px(px(11.))
                .rounded(px(7.))
                .bg(rgb(0xf2f5f9))
                .child(label("대상 지정", 12., MUTED))
                .into_any_element()
        };
        let hint = match preview {
            Ok(Some(address)) => {
                vm_address_line(format!("지정할 주소  ·  {address}"), 12., CPU).into_any_element()
            }
            Ok(None) => label(
                "예시  dev@192.0.2.10:2222   ·   포트를 생략하면 22를 사용합니다.",
                12.,
                MUTED,
            )
            .into_any_element(),
            Err(message) => label(message, 12., 0xa5480c).into_any_element(),
        };
        let short = guest.name.split('.').next().unwrap_or_default();
        let route = format!(
            "{} 경유   →   VM {}   ·   hostname -s   {short}",
            guest.node, guest.vmid
        );
        col()
            .gap(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .p(px(10.))
                    .bg(rgb(0xf5f8fc))
                    .rounded(px(7.))
                    .child(label("경유 노드", 12., MUTED).flex_shrink_0())
                    .child(bold(guest.node.clone(), 13.).min_w_0().truncate())
                    .child(label("→   VM 호스트 이름 (hostname -s)", 12., MUTED).flex_shrink_0())
                    .child(bold(short.to_owned(), 13.).min_w_0().truncate())
                    .id("vm-preview-route")
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(route.clone().into())).into()),
            )
            .child(
                row()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.pve.vm_input.clone()))
                    .child(bind),
            )
            .child(hint)
            .child(label(
                "이 Mac에서 두 호스트의 SSH 키를 먼저 확인하세요. 주소는 현재 선택에만 유지됩니다.",
                12.,
                MUTED,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_shows_only_the_address_of_an_applicable_vm() {
        assert_eq!(vm_address_preview(" ", false), Ok(None));
        assert_eq!(vm_address_preview("dev@192.0.2.23", true), Ok(None));
        for entry in [
            " dev@192.0.2.23 ",
            "dev@192.0.2.23:2222",
            "dev@192.0.2.23:65535",
        ] {
            let expected = Vm::parse(entry).unwrap().address();
            assert_eq!(vm_address_preview(entry, false), Ok(Some(expected)));
        }
        assert_eq!(
            vm_address_preview("dev@192.0.2.23", false)
                .unwrap()
                .as_deref(),
            Some("dev@192.0.2.23:22")
        );
    }

    #[test]
    fn invalid_input_is_never_echoed_as_a_target_or_an_error() {
        for entry in [
            "ssh dev@192.0.2.10",
            "dev:secret@192.0.2.10",
            "dev@127.0.0.1",
            "dev@192.0.2.10:0",
            "dev@192.0.2.10:65536",
            "dev@2001:db8::1",
            "dev@192.0.2.10;pwd",
        ] {
            let error = vm_address_preview(entry, false).unwrap_err();
            assert!(!error.contains(entry) && !error.contains("secret"));
        }
    }
}
