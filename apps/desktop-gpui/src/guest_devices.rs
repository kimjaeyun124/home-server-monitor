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
    search: Option<Entity<Input>>,
    expanded: Option<String>,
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

fn matches((key, value): (&str, &str), flags: &[&str], query: &str) -> bool {
    let visible = format!("{key} {value} {}", flags.join(" ")).to_lowercase();
    query.split_whitespace().all(|word| visible.contains(word))
}

impl Devices {
    fn first_page(&mut self) {
        self.page = 0;
        self.expanded = None;
    }

    fn toggle(&mut self, key: &str) {
        self.expanded = (self.expanded.as_deref() != Some(key)).then(|| key.to_owned());
    }

    fn search_box(
        search: &Entity<Input>,
        items: &[&(String, String)],
        cx: &Context<Dashboard>,
    ) -> Div {
        let count = items.len();
        let unique = (count == 1).then(|| items[0].0.clone());
        row()
            .gap(px(7.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(search.clone())
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                        let key = e.keystroke.key.as_str();
                        if !matches!(key, "escape" | "enter") {
                            return;
                        }
                        cx.stop_propagation();
                        let Some(s) = &mut this.pve.selected else {
                            return;
                        };
                        let devices = &mut s.recovery.devices;
                        let Some(field) = &devices.search else { return };
                        if e.is_held
                            || field.read(cx).composing()
                            || e.keystroke.modifiers != Default::default()
                        {
                            return;
                        }
                        if key == "enter" {
                            if let Some(name) = &unique {
                                devices.toggle(name);
                                cx.notify();
                            }
                        } else if field.read(cx).text.is_empty() {
                            devices.search = None;
                            w.focus(&this.focus, cx);
                            cx.notify();
                        } else {
                            field.update(cx, |i, c| i.set(String::new(), c));
                        }
                    })),
            )
            .child(label(format!("{count}개 일치"), 12., MUTED).flex_shrink_0())
            .when(!search.read(cx).text.is_empty(), |r| {
                r.child(button("cfg-clear", "지우기", false).on_click(cx.listener(
                    |this, _, w, cx| {
                        if let Some(s) = &this.pve.selected
                            && let Some(search) = &s.recovery.devices.search
                        {
                            search.update(cx, |i, c| i.set(String::new(), c));
                            w.focus(&search.read(cx).focus.clone(), cx);
                        }
                    },
                )))
            })
    }

    pub(super) fn render(&self, cfg: &Configuration, cx: &Context<Dashboard>) -> Div {
        let total = cfg.disks.len() + cfg.networks.len();
        if total == 0 {
            return label(
                "조회된 디스크·마운트와 네트워크 장치가 없습니다.",
                12.,
                MUTED,
            );
        }
        let mut items = self.scope.rows(cfg);
        if let Some(field) = &self.search {
            let query = field.read(cx).text.trim().to_lowercase();
            if !query.is_empty() {
                items.retain(|(k, v)| {
                    matches(
                        (k, v),
                        cfg.options.get(k).map_or(&[], Vec::as_slice),
                        &query,
                    )
                });
            }
        }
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
                            s.recovery.devices.scope = scope;
                            s.recovery.devices.first_page();
                            cx.notify();
                        }
                    })),
            );
        }
        tabs = tabs.child(
            button(
                "cfg-search",
                if self.search.is_some() {
                    "검색 닫기"
                } else {
                    "장치 검색"
                },
                self.search.is_some(),
            )
            .on_click(cx.listener(|this, _, w, cx| {
                if let Some(s) = &mut this.pve.selected {
                    let d = &mut s.recovery.devices;
                    if d.search.take().is_none() {
                        let search =
                            Input::new(cx, "장치명, 경로, 브리지, IP 또는 설정", "", false);
                        cx.observe(&search, |this, input, cx| {
                            if let Some(s) = &mut this.pve.selected
                                && s.recovery.devices.search.as_ref() == Some(&input)
                            {
                                s.recovery.devices.first_page();
                                cx.notify();
                            }
                        })
                        .detach();
                        w.focus(&search.read(cx).focus.clone(), cx);
                        d.search = Some(search);
                    }
                    d.first_page();
                    cx.notify();
                }
            })),
        );
        let mut search = self
            .search
            .as_ref()
            .map(|field| Self::search_box(field, &items, cx));
        if pages > 1 {
            let turn = |id, title, index| {
                button(id, title, false).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(s) = &mut this.pve.selected {
                        s.recovery.devices.page = index;
                        s.recovery.devices.expanded = None;
                        cx.notify();
                    }
                }))
            };
            let pager = row()
                .ml_auto()
                .gap(px(4.))
                .when(page > 0, |r| {
                    r.child(turn("cfg-prev", "이전", page.saturating_sub(1)))
                })
                .child(label(format!("{} / {pages}쪽", page + 1), 12., MUTED))
                .when(page + 1 < pages, |r| {
                    r.child(turn("cfg-next", "다음", page + 1))
                });
            if let Some(field) = search {
                search = Some(field.child(pager));
            } else {
                tabs = tabs.child(pager);
            }
        }
        let mut list = col().gap(px(6.)).child(tabs).children(search);
        if items.is_empty() {
            return list.child(label(
                "이 분류에서 일치하는 장치가 없습니다. 분류나 검색어를 바꿔 보세요.",
                12.,
                MUTED,
            ));
        }
        if self.scope == Scope::Marked {
            list = list.child(label(
                "읽기 전용·백업 제외·연결 해제가 설정된 장치입니다. 실제 백업 결과와 연결 상태는 별도로 확인하세요.",
                12.,
                MUTED,
            ));
        }
        for (k, v) in items.into_iter().skip(PAGE * page).take(PAGE) {
            let open = self.expanded.as_ref() == Some(k);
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(!open, |d| d.child(label(v.clone(), 13., INK).truncate())),
                );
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
            let key = k.clone();
            list = list.child(
                col()
                    .id(format!("cfg-device-{k}"))
                    .cursor_pointer()
                    .rounded(px(6.))
                    .hover(|s| s.bg(rgb(0xf4f7fb)))
                    .child(line.child(icon(
                        if open { "M6 9l6 6 6-6" } else { "M9 6l6 6-6 6" },
                        MUTED,
                        14.,
                    )))
                    .when(open, |d| {
                        d.bg(rgb(0xf4f7fb))
                            .child(label(v.clone(), 13., INK).px(px(24.)).pb(px(8.)))
                    })
                    .when(!open, |d| {
                        d.tooltip(move |_, cx| cx.new(|_| ToolLabel(full.clone().into())).into())
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            s.recovery.devices.toggle(&key);
                            cx.notify();
                        }
                    })),
            );
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_can_match_different_parts_of_one_visible_device() {
        let disk = ("mp2", "DataStore  ·  /srv/문서  ·  20G");
        let flags = ["읽기 전용", "백업 제외"];
        assert!(matches(
            disk,
            &flags,
            "  문서   mp2 datastore 전용 제외 20g "
        ));
        assert!(!matches(disk, &flags, "문서 백업 허용"));
        assert!(!matches(disk, &[], "백업 제외"));
        assert!(matches(disk, &[], "  "));
    }

    #[test]
    fn address_and_network_flags_stay_scoped_to_the_matching_adapter() {
        let net = ("net1", "vmbr0  ·  VLAN 101  ·  2001:DB8::1/64");
        assert!(matches(net, &["연결 해제"], "2001:db8 vlan 101 해제"));
        assert!(!matches(net, &["연결 해제"], "net2 해제"));
        assert!(!matches(net, &[], "vmbr0 102"));
    }

    #[test]
    fn only_one_summary_stays_expanded_and_filter_changes_reset_the_page() {
        let mut d = Devices {
            scope: Scope::Networks,
            page: 1,
            ..Default::default()
        };
        d.toggle("net1");
        d.toggle("net2");
        assert_eq!(d.expanded.as_deref(), Some("net2"));
        d.toggle("net2");
        assert!(d.expanded.is_none());
        d.toggle("net9");
        d.first_page();
        assert!(d.expanded.is_none());
        assert_eq!(d.page, 0);
        assert!(d.scope == Scope::Networks);
    }
}
