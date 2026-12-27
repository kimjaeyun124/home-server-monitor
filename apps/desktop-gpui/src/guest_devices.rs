//! 표시가 허용된 장치 정보만 묶는다. 구성의 옵션은 게스트 내부의 측정 결과와 구분한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::proxmox_targets::management::snapshots::Configuration;

const PAGE: usize = 6;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Disks,
    Networks,
    Marked,
}

#[derive(Default)]
pub(super) struct Devices {
    scope: Scope,
    page: usize,
}

impl Scope {
    fn rows(self, cfg: &Configuration) -> Vec<&(String, String)> {
        let disks = cfg.disks.iter();
        let networks = cfg.networks.iter();
        match self {
            Self::All => disks.chain(networks).collect(),
            Self::Disks => disks.collect(),
            Self::Networks => networks.collect(),
            Self::Marked => disks
                .chain(networks)
                .filter(|(key, _)| cfg.options.contains_key(key))
                .collect(),
        }
    }
}

impl Devices {
    pub(super) fn render(&self, cfg: &Configuration, cx: &Context<Dashboard>) -> Div {
        let total = cfg.disks.len() + cfg.networks.len();
        if total == 0 {
            return label(
                "조회된 디스크·마운트와 네트워크 장치가 없습니다.",
                12.,
                MUTED,
            );
        }
        let items = self.scope.rows(cfg);
        let pages = items.len().div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        let mut tabs = row().flex_wrap().gap(px(4.));
        for (scope, id, title, count) in [
            (Scope::All, "cfg-all", "전체", total),
            (Scope::Disks, "cfg-disk", "디스크·마운트", cfg.disks.len()),
            (Scope::Networks, "cfg-net", "네트워크", cfg.networks.len()),
            (Scope::Marked, "cfg-marked", "별도 설정", cfg.options.len()),
        ] {
            if count == 0 {
                continue;
            }
            let color = if self.scope == scope {
                CPU
            } else if scope == Scope::Marked {
                ORANGE
            } else {
                MUTED
            };
            tabs = tabs.child(
                button(id, title, self.scope == scope)
                    .child(label(count.to_string(), 12., color))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            s.recovery.devices = Devices { scope, page: 0 };
                            cx.notify();
                        }
                    })),
            );
        }
        if pages > 1 {
            let turn = |id, title, index| {
                button(id, title, false).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(s) = &mut this.pve.selected {
                        s.recovery.devices.page = index;
                        cx.notify();
                    }
                }))
            };
            tabs = tabs.child(
                row()
                    .ml_auto()
                    .gap(px(4.))
                    .when(page > 0, |r| {
                        r.child(turn("cfg-prev", "이전", page.saturating_sub(1)))
                    })
                    .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                    .when(page + 1 < pages, |r| {
                        r.child(turn("cfg-next", "다음", page + 1))
                    }),
            );
        }
        let mut list = col().gap(px(6.)).child(tabs);
        if self.scope == Scope::Marked {
            list = list.child(label(
                "읽기 전용·백업 제외·연결 해제가 설정된 장치입니다. 실제 백업 결과와 연결 상태는 별도로 확인하세요.",
                12.,
                MUTED,
            ));
        }
        for (k, v) in items.into_iter().skip(PAGE * page).take(PAGE) {
            let full = format!("{k}  ·  {v}");
            let icon_path = if k.starts_with("net") {
                "M4 10h16v10H4z M12 2v8 M8 2h8 M8 15v1 M12 15v1 M16 15v1"
            } else {
                DRIVE
            };
            let mut line = row()
                .gap(px(9.))
                .min_h(px(30.))
                .child(icon(icon_path, MUTED, 15.))
                .child(
                    label(k.clone(), 12., INK)
                        .font_weight(FontWeight::SEMIBOLD)
                        .w(px(67.))
                        .flex_shrink_0()
                        .truncate(),
                )
                .child(label(v.clone(), 13., INK).flex_1().min_w_0().truncate());
            if let Some(options) = cfg.options.get(k) {
                for flag in options {
                    let (color, bg) = if *flag == "읽기 전용" {
                        (CPU, BLUE_BG)
                    } else {
                        (ORANGE, 0xfff3e6)
                    };
                    line = line.child(
                        label(*flag, 11., color)
                            .bg(rgb(bg))
                            .rounded(px(5.))
                            .flex_shrink_0()
                            .px(px(7.))
                            .py(px(3.)),
                    );
                }
            }
            list = list.child(
                line.id(format!("cfg-device-{k}"))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(full.clone().into())).into()),
            );
        }
        list
    }
}
