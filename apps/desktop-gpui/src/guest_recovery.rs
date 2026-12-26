//! 구성과 복구 시점은 선택한 게스트에만 귀속된다. 개요에서 펼칠 때만 요청한다.
use super::*;
use crate::proxmox_targets::management::snapshots::{Create, Details, Point, Tree};

pub(super) struct Recovery {
    name: Entity<Input>,
    description: Entity<Input>,
    lifetime: Arc<()>,
    loading: bool,
    follow_job: bool,
    details: Option<Details>,
    measured: Option<String>,
    error: Option<&'static str>,
    page: usize,
    editing: bool,
    confirm: Option<Create>,
}

impl Recovery {
    pub(super) fn new(cx: &mut gpui::App) -> Self {
        Self {
            name: Input::new(cx, "예) before-update", "", false),
            description: Input::new(cx, "선택 사항 · 최대 200자", "", false),
            lifetime: Arc::new(()),
            loading: false,
            follow_job: false,
            details: None,
            measured: None,
            error: None,
            page: 0,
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
        self.page = 0;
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
        if changed || m.paused || m.pve.error.is_some() {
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
        if self.page != Page::Overview || m.paused || m.pve.error.is_some() {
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
        if !r.editing || m.paused || m.pve.error.is_some() || self.page != Page::Overview {
            return;
        }
        self.pve.pending = None;
        r.error = None;
        match details.prepare(item, &r.name.read(cx).text, &r.description.read(cx).text) {
            Ok(req) => r.confirm = Some(req),
            Err(e) => r.error = Some(e),
        }
        cx.notify();
    }

    fn submit_snapshot(&mut self, cx: &mut Context<Self>) {
        let m = self.monitor.read(cx);
        let Some(item) = self.pve.current(m) else {
            return;
        };
        if self.page != Page::Overview
            || m.paused
            || m.pve.busy.is_some()
            || m.pve.snapshot_job.is_some()
            || m.pve.error.is_some()
            || !item.snapshot_allowed()
        {
            return;
        }
        let target = item.guest.clone();
        let Some(s) = &mut self.pve.selected else {
            return;
        };
        let r = &mut s.recovery;
        let Some(create) = r.confirm.take() else {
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
                    !m.paused && m.pve.error.is_none() && !r.loading && !r.follow_job && !r.editing,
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
                            .on_click(cx.listener(|this, _, _, cx| this.load_guest_details(cx))),
                        )
                        .when(r.details.is_some(), |v| {
                            v.child(button("hide-config", "접기", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if let Some(s) = &mut this.pve.selected {
                                        s.recovery.clear();
                                    }
                                    cx.notify();
                                },
                            )))
                        })
                    },
                ),
        );
        if r.loading {
            return card.child(label(
                "게스트 구성과 스냅샷을 확인하고 있습니다.",
                13.,
                MUTED,
            ));
        }
        if r.follow_job {
            return card.child(label(
                "작업이 끝나면 스냅샷 목록을 다시 조회합니다.",
                13.,
                CPU,
            ));
        }
        let Some(details) = &r.details else {
            return card.child(label(
                r.error
                    .unwrap_or("자동 시작, 디스크, 네트워크 구성과 저장된 복구 시점을 확인합니다."),
                12.,
                if r.error.is_some() { ORANGE } else { MUTED },
            ));
        };
        match &details.config {
            Ok(cfg) => {
                card = card.child(detail_row("부팅", &cfg.startup));
                for (k, v) in cfg.disks.iter().chain(&cfg.networks) {
                    card = card.child(detail_row(k, v));
                }
            }
            Err(e) => card = card.child(label(format!("구성 · {e}"), 13., ORANGE)),
        }
        let snapshots = match &details.snapshots {
            Ok(tree) => tree,
            Err(e) => return card.child(label(format!("스냅샷 · {e}"), 13., ORANGE)),
        };
        card =
            card.child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(12.))
                    .gap(px(8.))
                    .child(bold("스냅샷", 14.))
                    .child(label(format!("{}개", snapshots.points.len()), 12., MUTED))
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
                                cx.listener(|this, _, _, cx| {
                                    this.pve.pending = None;
                                    if let Some(s) = &mut this.pve.selected {
                                        s.recovery.editing = true;
                                    }
                                    cx.notify();
                                }),
                            ))
                        },
                    ),
            );
        if r.editing {
            card = card.child(self.snapshot_form(item, r, m, cx));
        }
        card.child(snapshot_rows(snapshots, r.page, cx))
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
            let actions = row().justify_end().gap(px(6.)).child(cancel).when(
                m.pve.busy.is_none() && m.pve.snapshot_job.is_none(),
                |v| {
                    v.child(
                        button("confirm-snapshot", "생성 확인", true)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_snapshot(cx))),
                    )
                },
            );
            return form
                .child(bold(item.guest.label(), 14.))
                .child(detail_row("스냅샷 이름", &request.name))
                .when(!request.description.is_empty(), |v| {
                    v.child(detail_row("설명", &request.description))
                })
                .child(label(warning, 12., ORANGE))
                .child(actions);
        }
        form.child(
            row()
                .gap(px(8.))
                .child(field("스냅샷 이름", &r.name))
                .child(field("설명", &r.description)),
        )
        .when_some(r.error, |v, e| v.child(label(e, 12., ORANGE)))
        .child(row().justify_end().gap(px(6.)).child(cancel).child(
            button("review-snapshot", "생성 검토", true).on_click(cx.listener(|this, _, w, cx| {
                this.review_snapshot(cx);
                w.focus(&this.focus, cx);
            })),
        ))
    }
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
fn snapshot_rows(tree: &Tree, page: usize, cx: &Context<Dashboard>) -> Div {
    const SIZE: usize = 6;
    if tree.points.is_empty() {
        return label("저장된 스냅샷이 없습니다.", 13., MUTED);
    }
    let mut rows = col().gap(px(9.));
    for p in tree.points.iter().skip(page * SIZE).take(SIZE) {
        let mut info = time_text(p);
        if let Some(parent) = &p.parent {
            info.push_str(&format!("  ·  부모 {parent}"));
        }
        if p.ram {
            info.push_str("  ·  메모리 포함");
        }
        rows = rows.child(
            col()
                .gap(px(3.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(bold(p.name.clone(), 13.).truncate())
                        .when(tree.parent.as_ref() == Some(&p.name), |v| {
                            v.child(label("현재 기준", 11., CPU))
                        })
                        .when_some(p.state.as_ref(), |v, state| {
                            v.child(label(state.clone(), 12., ORANGE))
                        })
                        .child(label(info, 12., MUTED).ml_auto().truncate()),
                )
                .when(!p.description.is_empty(), |v| {
                    v.child(label(p.description.clone(), 12., MUTED).truncate())
                }),
        );
    }
    let pages = tree.points.len().div_ceil(SIZE);
    if pages > 1 {
        let turn = |id, title, index| {
            button(id, title, false).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(s) = &mut this.pve.selected {
                    s.recovery.page = index;
                }
                cx.notify();
            }))
        };
        rows = rows.child(
            row()
                .gap(px(5.))
                .justify_end()
                .when(page > 0, |v| v.child(turn("snap-prev", "이전", page - 1)))
                .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                .when(page + 1 < pages, |v| {
                    v.child(turn("snap-next", "다음", page + 1))
                }),
        );
    }
    rows
}
