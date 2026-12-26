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
    }
}
