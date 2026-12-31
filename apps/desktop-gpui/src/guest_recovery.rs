//! 구성과 복구 시점은 선택한 게스트에만 귀속된다. 개요에서 펼칠 때만 요청한다.
use super::*;
use crate::proxmox_targets::management::snapshots::{Create, Details, Point, Tree};

#[path = "guest_devices.rs"]
mod guest_devices;
#[path = "snapshot_browser.rs"]
mod snapshot_browser;

fn recovery_status(
    id: &'static str,
    text: impl Into<SharedString>,
    size: f32,
    color: u32,
) -> Stateful<Div> {
    let text = text.into();
    label(text.clone(), size, color)
        .id(id)
        .role(gpui::Role::Status)
        .aria_label(text)
}

pub(super) struct Recovery {
    pub(super) scroll: gpui::ScrollHandle,
    reveal_form: std::cell::Cell<bool>,
    name: Entity<Input>,
    description: Entity<Input>,
    lifetime: Arc<()>,
    loading: bool,
    follow_job: bool,
    details: Option<Details>,
    measured: Option<String>,
    error: Option<&'static str>,
    browser: snapshot_browser::Browser,
    devices: guest_devices::Devices,
    editing: bool,
    confirm: Option<Create>,
}

impl Recovery {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        Self {
            scroll: gpui::ScrollHandle::new(),
            reveal_form: std::cell::Cell::new(false),
            name: Input::new(cx, "예) before-update", "", false),
            description: Input::new(cx, "선택 사항 · 최대 200자", "", false),
            lifetime: Arc::new(()),
            loading: false,
            follow_job: false,
            details: None,
            measured: None,
            error: None,
            browser: snapshot_browser::Browser::new(cx),
            devices: Default::default(),
            editing: false,
            confirm: None,
        }
    }

    fn clear(&mut self) {
        self.lifetime = Arc::new(());
        self.loading = false;
        self.details = None;
        self.measured = None;
        self.error = None;
        self.browser.first_page();
        self.devices = Default::default();
        self.editing = false;
        self.confirm = None;
    }

    pub(super) fn sync(&mut self, m: &Monitor, item: &Item, changed: bool) {
        if m.pve
            .snapshot_job
            .as_ref()
            .is_some_and(|g| g.vmid == item.guest.vmid)
        {
            self.follow_job = true;
        }
        if changed || !m.pve.current_inventory(m.paused) {
            self.clear();
        } else if !item.snapshot_allowed() {
            if self.follow_job {
                // POST 직전까지 권한이 유지된 경우에만 현재 선택을 유효하게 본다.
                self.lifetime = Arc::new(());
            }
            self.confirm = None;
            self.editing = false;
        }
    }
}

impl Panel {
    pub(super) fn editing_snapshot(&self) -> bool {
        self.selected.as_ref().is_some_and(|s| s.recovery.editing)
    }

    pub(super) fn cancel_snapshot(&mut self) {
        if let Some(selected) = &mut self.selected {
            selected.recovery.confirm = None;
            selected.recovery.editing = false;
        }
    }
}

impl Dashboard {
    pub(in crate::dashboard) fn refresh_finished_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.pve.selected else {
            return;
        };
        if !s.recovery.follow_job || self.monitor.read(cx).pve.snapshot_job.is_some() {
            return;
        }
        s.recovery.follow_job = false;
        s.recovery.clear();
        if self.page == Page::Overview {
            self.load_guest_details(cx)
        }
    }

    fn load_guest_details(&mut self, cx: &mut Context<Self>) {
        let m = self.monitor.read(cx);
        let Some(item) = self.pve.current(m) else {
            return;
        };
        let Some(client) = m.pve.client.clone() else {
            return;
        };
        if self.page != Page::Overview || !m.pve.current_inventory(m.paused) {
            return;
        }
        let Some(s) = &mut self.pve.selected else {
            return;
        };
        let r = &mut s.recovery;
        if r.loading || r.follow_job {
            return;
        }
        let guest = item.guest.clone();
        r.clear();
        r.loading = true;
        let session = Arc::downgrade(&r.lifetime);
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { client.guest_details(&guest) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(s) = &mut this.pve.selected else {
                    return;
                };
                let r = &mut s.recovery;
                if !session.ptr_eq(&Arc::downgrade(&r.lifetime)) {
                    return;
                }
                r.loading = false;
                match result {
                    Ok(details) => {
                        r.measured = Some(crate::ubuntu::clock(time::OffsetDateTime::now_utc()));
                        r.details = Some(details);
                    }
                    Err(e) => r.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn review_snapshot(&mut self, cx: &mut Context<Self>) {
        let m = self.monitor.read(cx);
        let Some(item) = self.pve.current(m) else {
            return;
        };
        let Some(s) = &mut self.pve.selected else {
            return;
        };
        let r = &mut s.recovery;
        let Some(details) = &r.details else { return };
        if !r.editing || !m.pve.current_inventory(m.paused) || self.page != Page::Overview {
            return;
        }
        self.pve.pending = None;
        r.error = None;
        r.reveal_form.set(true);
        match details.prepare(item, &r.name.read(cx).text, &r.description.read(cx).text) {
            Ok(req) => r.confirm = Some(req),
            Err(e) => r.error = Some(e),
        }
        cx.notify();
    }

    fn revise_snapshot(&mut self, event: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.pve.selected else {
            return;
        };
        let r = &mut s.recovery;
        if r.editing && take_confirmed(&mut r.confirm, event).is_some() {
            r.reveal_form.set(true);
            // 검토에 사용한 요청만 버리고 원래 입력란에서 다시 검토하도록 한다.
            w.focus(&r.name.read(cx).focus.clone(), cx);
            cx.notify();
        }
    }

    fn submit_snapshot(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        let m = self.monitor.read(cx);
        let Some(item) = self.pve.current(m) else {
            return;
        };
        if self.page != Page::Overview
            || !m.pve.current_inventory(m.paused)
            || m.pve.busy.is_some()
            || m.pve.snapshot_job.is_some()
            || !item.snapshot_allowed()
        {
            return;
        }
        let target = item.guest.clone();
        let Some(s) = &mut self.pve.selected else {
            return;
        };
        let r = &mut s.recovery;
        let Some(create) = take_confirmed(&mut r.confirm, event) else {
            return;
        };
        r.name.update(cx, |i, c| i.set(String::new(), c));
        r.description.update(cx, |i, c| i.set(String::new(), c));
        r.clear();
        let session = Arc::downgrade(&r.lifetime);
        self.monitor
            .update(cx, |m, c| m.pve_snapshot(target, create, session, c));
        cx.notify();
    }

    pub(super) fn recovery_card(&self, m: &Monitor, item: &Item, cx: &Context<Self>) -> Div {
        let Some(s) = &self.pve.selected else {
            return div();
        };
        let r = &s.recovery;
        let mut card = card().p(px(16.)).gap(px(12.)).child(
            row()
                .gap(px(8.))
                .child(icon("M3 4h18v6H3z M3 14h18v6H3z M6 7h1 M6 17h1", CPU, 17.))
                .child(bold("구성 및 스냅샷", 15.))
                .when_some(r.measured.as_ref(), |v, t| {
                    v.child(label(format!("{t} 조회"), 12., MUTED))
                })
                .child(div().ml_auto())
                .when(
                    m.pve.current_inventory(m.paused) && !r.loading && !r.follow_job && !r.editing,
                    |v| {
                        v.child(
                            button(
                                "read-config",
                                if r.details.is_some() {
                                    "다시 조회"
                                } else {
                                    "조회"
                                },
                                true,
                            )
                            .role(gpui::Role::Button)
                            .aria_label(if r.details.is_some() {
                                "게스트 구성 및 스냅샷 다시 조회"
                            } else {
                                "게스트 구성 및 스냅샷 조회"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.load_guest_details(cx))),
                        )
                        .when(r.details.is_some(), |v| {
                            v.child(
                                button("hide-config", "접기", false)
                                    .role(gpui::Role::Button)
                                    .aria_label("게스트 구성 및 스냅샷 접기")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(s) = &mut this.pve.selected {
                                            s.recovery.clear();
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                    },
                ),
        );
        if r.loading {
            return card.child(recovery_status(
                "guest-recovery-loading",
                "게스트 구성과 스냅샷을 확인하고 있습니다.",
                13.,
                MUTED,
            ));
        }
        if r.follow_job {
            return card.child(recovery_status(
                "guest-recovery-pending",
                "작업이 끝나면 스냅샷 목록을 다시 조회합니다.",
                13.,
                CPU,
            ));
        }
        let Some(details) = &r.details else {
            if let Some(error) = r.error {
                return card.child(recovery_status("guest-recovery-error", error, 12., ORANGE));
            }
            return card.child(label(
                "자동 시작, 디스크, 네트워크 구성과 저장된 복구 시점을 확인합니다.",
                12.,
                MUTED,
            ));
        };
        match &details.config {
            Ok(cfg) => {
                card = card.child(detail_row("부팅", &cfg.startup));
                card = card.child(r.devices.render(cfg, cx));
            }
            Err(e) => {
                card = card.child(recovery_status(
                    "guest-config-error",
                    format!("구성 · {e}"),
                    13.,
                    ORANGE,
                ))
            }
        }
        let snapshots = match &details.snapshots {
            Ok(tree) => tree,
            Err(e) => {
                return card.child(recovery_status(
                    "guest-snapshots-error",
                    format!("스냅샷 · {e}"),
                    13.,
                    ORANGE,
                ));
            }
        };
        let count = snapshots.points.len();
        card =
            card.child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(12.))
                    .gap(px(8.))
                    .child(bold("스냅샷", 14.))
                    .child(
                        label(format!("{count}개"), 12., MUTED)
                            .id("guest-snapshot-count")
                            .when(count > 0, |v| {
                                v.role(gpui::Role::Status)
                                    .aria_label(format!("저장된 스냅샷 {count}개"))
                            }),
                    )
                    .child(div().ml_auto())
                    .when(!item.snapshot, |v| {
                        v.child(label(
                            "조회 전용 · 생성하려면 VM.Snapshot 권한이 필요합니다.",
                            12.,
                            MUTED,
                        ))
                    })
                    .when(
                        item.snapshot_allowed()
                            && !r.editing
                            && m.pve.snapshot_job.is_none()
                            && details.config.is_ok(),
                        |v| {
                            v.child(button("new-snapshot", "＋ 스냅샷", true).on_click(
                                cx.listener(|this, event: &ClickEvent, w, cx| {
                                    if event.click_count() != 1 {
                                        return;
                                    }
                                    this.pve.pending = None;
                                    if let Some(s) = &mut this.pve.selected {
                                        s.recovery.editing = true;
                                        s.recovery.reveal_form.set(true);
                                        s.recovery.error = None;
                                        w.focus(&s.recovery.name.read(cx).focus.clone(), cx);
                                    }
                                    cx.notify();
                                }),
                            ))
                        },
                    ),
            );
        if r.editing {
            let form = self.snapshot_form(item, r, m, cx);
            card = card.child(form.when(r.reveal_form.take(), |form| {
                form.relative().child(reveal_row(r.scroll.clone()))
            }));
        }
        card.child(r.browser.render(snapshots, cx))
    }

    fn fill_snapshot_name(&mut self, event: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        if event.click_count() != 1 || self.page != Page::Overview {
            return;
        }
        let Some(s) = &self.pve.selected else { return };
        let r = &s.recovery;
        let Some(tree) = r.details.as_ref().and_then(|d| d.snapshots.as_ref().ok()) else {
            return;
        };
        let name = r.name.read(cx);
        if !r.editing
            || r.confirm.is_some()
            || !name.text.trim().is_empty()
            || name.composing()
            || r.description.read(cx).composing()
        {
            return;
        }
        let suggested = timestamp_name(time::OffsetDateTime::now_utc(), &tree.points);
        r.name.update(cx, |i, c| i.set(suggested, c));
        w.focus(&r.description.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn snapshot_form(&self, item: &Item, r: &Recovery, m: &Monitor, cx: &Context<Self>) -> Div {
        let cancel =
            button("cancel-snapshot", "취소", false).on_click(cx.listener(|this, _, w, cx| {
                this.pve.cancel_snapshot();
                if let Some(s) = &mut this.pve.selected {
                    s.recovery.error = None;
                }
                w.focus(&this.focus, cx);
                cx.notify();
            }));
        let form = col()
            .p(px(12.))
            .gap(px(9.))
            .bg(rgb(0xf5f8fd))
            .rounded(px(8.));
        if let Some(request) = &r.confirm {
            let warning = "디스크 상태를 저장합니다. 추가 공간과 일시적인 잠금이 필요할 수 있습니다. 메모리는 포함하지 않습니다.";
            let actions = row()
                .justify_end()
                .gap(px(6.))
                .child(cancel)
                .child(
                    button("revise-snapshot", "내용 수정", false)
                        .on_click(cx.listener(Self::revise_snapshot)),
                )
                .when(m.pve.busy.is_none() && m.pve.snapshot_job.is_none(), |v| {
                    v.child(button("confirm-snapshot", "생성 확인", true).on_click(
                        cx.listener(|this, event, _, cx| this.submit_snapshot(event, cx)),
                    ))
                });
            return form
                .child(bold(item.guest.label(), 14.))
                .child(detail_row("스냅샷 이름", &request.name))
                .when(!request.description.is_empty(), |v| {
                    v.child(detail_row("설명", &request.description))
                })
                .child(label(warning, 12., ORANGE))
                .child(actions);
        }
        let name = r.name.read(cx);
        let desc = r.description.read(cx);
        let empty = name.text.trim().is_empty();
        let composing = name.composing() || desc.composing();
        let length = desc.text.trim().chars().count();
        // 검토 버튼과 같은 로컬 검사만 사용한다. 조합이 끝나기 전에는 오류를 표시하지 않는다.
        let issue = r
            .details
            .as_ref()
            .filter(|_| !composing && (!empty || r.error.is_some()))
            .and_then(|details| details.prepare(item, &name.text, &desc.text).err());
        let name_field = r.name.clone();
        let description_field = r.description.clone();
        form.child(
            row()
                .id("snapshot-fields")
                .gap(px(8.))
                .child(field("스냅샷 이름", &r.name))
                .child(field("설명", &r.description))
                .on_key_down(move |event: &KeyDownEvent, w, cx| {
                    let key = &event.keystroke;
                    let mods = key.modifiers;
                    if key.key == "escape"
                        && (name_field.read(cx).composing()
                            || description_field.read(cx).composing())
                    {
                        cx.stop_propagation();
                        return;
                    }
                    if key.key != "tab"
                        || event.is_held
                        || mods.platform
                        || mods.alt
                        || mods.control
                    {
                        return;
                    }
                    let name = name_field.read(cx);
                    let desc = description_field.read(cx);
                    if name.composing() || desc.composing() {
                        return;
                    }
                    let other = if name.focus.is_focused(w) {
                        desc.focus.clone()
                    } else {
                        name.focus.clone()
                    };
                    w.focus(&other, cx);
                    cx.stop_propagation();
                }),
        )
        .child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .min_h(px(30.))
                .when(empty && !composing, |v| {
                    v.child(
                        button("snapshot-timestamp", "한국 시각으로 입력", false)
                            .on_click(cx.listener(Self::fill_snapshot_name)),
                    )
                })
                .child(if empty {
                    label("영문으로 시작 · 2~40자", 12., MUTED)
                } else {
                    let count = name.text.trim().chars().count();
                    label(
                        format!("이름  {count} / 40자"),
                        12.,
                        if count > 40 { ORANGE } else { MUTED },
                    )
                })
                .child(
                    label(
                        format!("설명  {length} / 200자"),
                        12.,
                        if length > 200 { ORANGE } else { MUTED },
                    )
                    .ml_auto(),
                ),
        )
        .child(
            row()
                .min_h(px(36.))
                .gap(px(8.))
                .when_some(issue, |v, e| {
                    v.child(label(e, 12., ORANGE).flex_1().min_w_0())
                })
                .child(cancel.ml_auto().flex_shrink_0())
                .child(
                    button("review-snapshot", "생성 검토", true)
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                            if event.click_count() == 1 && !composing {
                                this.review_snapshot(cx);
                                w.focus(&this.focus, cx);
                            }
                        })),
                ),
        )
    }
}

fn timestamp_name(now: time::OffsetDateTime, points: &[Point]) -> String {
    let t = now.to_offset(time::UtcOffset::from_hms(9, 0, 0).unwrap());
    let base = format!(
        "snap-{:04}{:02}{:02}-{:02}{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    );
    let used = points
        .iter()
        .map(|p| p.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut name = base.clone();
    let mut suffix = 2;
    while used.contains(name.as_str()) {
        name = format!("{base}-{suffix}");
        suffix += 1;
    }
    name
}

fn detail_row(key: &str, value: &str) -> Div {
    row()
        .gap(px(10.))
        .child(label(key.to_owned(), 12., MUTED).w(px(84.)).flex_shrink_0())
        .child(label(value.to_owned(), 13., INK).flex_1().min_w_0())
}
fn time_text(point: &Point) -> String {
    let Some(t) = point
        .time
        .and_then(|v| time::OffsetDateTime::from_unix_timestamp(v).ok())
    else {
        return "시간 미상".into();
    };
    let t = t.to_offset(time::UtcOffset::from_hms(9, 0, 0).unwrap());
    format!(
        "{:04}.{:02}.{:02}  {:02}:{:02} KST",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

#[cfg(test)]
mod tests {
    use super::{Point, timestamp_name};
    use time::{Duration, OffsetDateTime};

    #[test]
    fn timestamp_uses_the_korean_calendar_day_at_midnight() {
        let midnight = OffsetDateTime::from_unix_timestamp(1_798_470_000).unwrap();
        assert_eq!(
            timestamp_name(midnight - Duration::SECOND, &[]),
            "snap-20261228-2359"
        );
        assert_eq!(timestamp_name(midnight, &[]), "snap-20261229-0000");
    }

    #[test]
    fn suggested_name_skips_existing_suffixes_regardless_of_tree_order() {
        let time = OffsetDateTime::from_unix_timestamp(1_798_470_000).unwrap();
        let base = timestamp_name(time, &[]);
        let existing = [format!("{base}-4"), format!("{base}-2"), base.clone()].map(|name| Point {
            name,
            time: None,
            description: String::new(),
            parent: None,
            ram: false,
            state: None,
        });
        assert_eq!(timestamp_name(time, &existing[..2]), base);
        assert_eq!(
            timestamp_name(time + Duration::seconds(59), &existing),
            "snap-20261229-0000-3"
        );
        assert_eq!(
            timestamp_name(time + Duration::MINUTE, &existing),
            "snap-20261229-0001"
        );
    }
}
