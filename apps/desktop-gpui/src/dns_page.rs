//! 대시보드마다 DNS 세션을 만들며 서버 측정 주기나 SSH 세션을 공유하지 않는다.
use super::*;
use crate::cloudflare::{Change, Client, Listing, PageInfo, Record, Zone, keychain};
use crate::lab::Result;

const CLOUD: &str = "M5 18a4 4 0 1 1 .3-8 6.5 6.5 0 0 1 12.5-1 4.6 4.6 0 1 1 .6 9H5 M8 21h8";
const CF_CONSOLE: &str = "https://dash.cloudflare.com/?to=/:account/:zone/dns/records";

#[derive(Default)]
pub(super) struct State {
    pub client: Option<Arc<Client>>,
    zones: Option<Listing<Zone>>,
    zone: Option<Zone>,
    records: Option<Listing<Record>>,
    pub busy: Option<&'static str>,
    restore_failed: bool,
    error: Option<&'static str>,
    notice: Option<String>,
}

impl State {
    fn writable(&self) -> bool {
        self.client.as_ref().is_some_and(|c| c.writable)
    }

    pub fn can_edit(&self, zone: &Zone, old: Option<&Record>) -> bool {
        self.busy.is_none()
            && self.writable()
            && self
                .zone
                .as_ref()
                .is_some_and(|z| z.id == zone.id && z.name == zone.name)
            && self
                .records
                .as_ref()
                .is_some_and(|list| old.is_none_or(|r| r.editable() && list.items.contains(r)))
    }
}

impl Dashboard {
    fn dns_request<T: Send + 'static>(
        &mut self,
        label: &'static str,
        fetch: impl FnOnce(&Client) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.cloud.client.clone() else {
            return;
        };
        self.cloud_task(label, move || fetch(&client), done, cx);
    }

    // 키체인과 API 요청도 한 번에 하나만 진행하고, 이전 세션의 응답은 버린다.
    fn cloud_task<T: Send + 'static>(
        &mut self,
        label: &'static str,
        fetch: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.cloud.busy.is_some() {
            return;
        }
        let session = self.cloud.client.clone();
        self.cloud.busy = Some(label);
        self.cloud.error = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move { fetch() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                if this.cloud.client.as_ref().map(Arc::as_ptr) != session.as_ref().map(Arc::as_ptr)
                {
                    return;
                }
                this.cloud.busy = None;
                done(this, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cloud_restore(&mut self, cx: &mut Context<Self>) {
        if !keychain::available() || self.cloud.client.is_some() {
            return;
        }
        self.cloud_task(
            "자동 연결 중",
            keychain::load,
            |this, result, cx| match result {
                Ok(None) => this.cloud = State::default(),
                Ok(Some(client)) => this.cloud_connect(client, false, cx),
                Err(msg) => {
                    this.cloud.restore_failed = true;
                    this.cloud.error = Some(msg);
                }
            },
            cx,
        );
    }

    pub(super) fn cloud_connect(&mut self, client: Client, save: bool, cx: &mut Context<Self>) {
        self.cloud.notice = None;
        self.cloud_task(
            "도메인 조회 중",
            move || client.zones(1).map(|zones| (client, zones)),
            move |this, result, cx| {
                let (client, zones) = match result {
                    Ok(pair) => pair,
                    Err(msg) => {
                        this.cloud.restore_failed |= !save;
                        this.cloud.error = Some(msg);
                        return;
                    }
                };
                let client = Arc::new(client);
                let connected = State {
                    client: Some(client.clone()),
                    zones: Some(zones),
                    ..Default::default()
                };
                if !save || !keychain::available() {
                    this.cloud = connected;
                    return;
                }
                // 유효한 새 토큰이고 요청한 창이 아직 열려 있을 때만 이전 항목을 교체한다.
                this.cloud_task(
                    "키체인에 저장 중",
                    move || keychain::save(&client),
                    move |this, result, _| match result {
                        Ok(()) => this.cloud = connected,
                        Err(msg) => this.cloud.error = Some(msg),
                    },
                    cx,
                );
            },
            cx,
        );
    }

    pub(super) fn cloud_disconnect(&mut self, cx: &mut Context<Self>) {
        if !keychain::available() {
            self.cloud = State::default();
            return;
        }
        self.cloud.notice = None;
        self.cloud_task(
            "연결 해제 중",
            keychain::forget,
            |this, result, _| match result {
                Ok(()) => this.cloud = State::default(),
                Err(msg) => this.cloud.error = Some(msg),
            },
            cx,
        );
    }

    fn cloud_zones(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.cloud.busy.is_some() {
            return;
        }
        self.cloud.notice = None;
        self.cloud.zone = None;
        self.cloud.records = None;
        self.dns_request(
            "도메인 조회 중",
            move |c| c.zones(page),
            |this, result, _| match result {
                Ok(zones) => this.cloud.zones = Some(zones),
                Err(msg) => this.cloud.error = Some(msg),
            },
            cx,
        );
    }

    fn cloud_records(&mut self, zone: Zone, page: u32, cx: &mut Context<Self>) {
        if self.cloud.busy.is_some() {
            return;
        }
        self.cloud.zone = Some(zone.clone());
        self.cloud.records = None;
        self.dns_request(
            "레코드 조회 중",
            move |c| c.records(&zone, page),
            |this, result, _| match result {
                Ok(records) => this.cloud.records = Some(records),
                Err(msg) => this.cloud.error = Some(msg),
            },
            cx,
        );
    }

    pub(super) fn cloud_apply(&mut self, change: Change, cx: &mut Context<Self>) -> Result<()> {
        if !self.cloud.can_edit(&change.zone, change.before.as_ref()) {
            return Err("대상이 바뀌었습니다. 도메인과 레코드를 다시 선택하세요.");
        }
        let zone = change.zone.clone();
        let name = change
            .after
            .as_ref()
            .map(|next| &next.name)
            .or_else(|| change.before.as_ref().map(|old| &old.fields.name))
            .ok_or("레코드를 다시 선택하세요.")?;
        let message = format!("{} · 레코드 {} 완료", name, change.verb());
        let page = self.cloud.records.as_ref().map_or(1, |list| {
            if change.after.is_none() && list.items.len() == 1 && list.info.page > 1 {
                list.info.page - 1
            } else {
                list.info.page
            }
        });
        self.cloud.notice = None;
        self.dns_request(
            "Cloudflare에 반영 중",
            move |c| c.apply(&change),
            move |this, result, cx| {
                match result {
                    Ok(()) => {
                        this.cloud.notice = Some(message);
                        this.cloud_records(zone, page, cx);
                    }
                    Err(msg) => {
                        // 결과가 불분명한 상태에서 같은 변경을 반복하지 않도록 재조회를 요구한다.
                        this.cloud.records = None;
                        this.cloud.error = Some(msg);
                    }
                }
            },
            cx,
        );
        Ok(())
    }

    pub(super) fn dns_page(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let state = &self.cloud;
        let connected = state.zones.is_some();
        let status = if let Some(busy) = state.busy {
            busy
        } else if state.restore_failed {
            "자동 연결 실패"
        } else if !connected {
            "API 토큰으로 도메인과 레코드를 관리합니다."
        } else if state.writable() {
            "실제 계정  ·  편집 허용"
        } else {
            "실제 계정  ·  조회 전용"
        };
        let provider = card()
            .p(px(16.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(12.))
                    .child(
                        row()
                            .justify_center()
                            .size(px(40.))
                            .rounded(px(10.))
                            .bg(rgb(0xfff3e6))
                            .child(icon(CLOUD, 0xe47716, 24.)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(bold("Cloudflare", 15.))
                            .child(label(status, 12., if connected { GREEN } else { MUTED }))
                            .when(connected && keychain::available(), |v| {
                                v.child(label("키체인에 저장됨", 11., MUTED))
                            }),
                    )
                    .child(
                        button("cf-console", "관리 콘솔 ↗", false)
                            .on_click(|_, _, cx| cx.open_url(CF_CONSOLE)),
                    )
                    .when(state.busy.is_none(), |r| {
                        let title = if connected {
                            "연결 설정"
                        } else if state.restore_failed {
                            "토큰 변경"
                        } else {
                            "Cloudflare 연결"
                        };
                        r.when(state.restore_failed, |r| {
                            r.child(
                                button("cf-retry", "다시 연결", true)
                                    .on_click(cx.listener(|this, _, _, cx| this.cloud_restore(cx))),
                            )
                        })
                        .child(
                            button("cf-connect", title, !connected && !state.restore_failed)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.prompt(Action::CloudConnect, w, cx)
                                })),
                        )
                        .when(connected || state.restore_failed, |r| {
                            r.child(self.act(
                                "cf-disconnect",
                                "연결 해제",
                                Action::CloudDisconnect,
                                cx,
                            ))
                        })
                    }),
            )
            .when_some(state.notice.as_ref(), |v, msg| {
                v.child(label(msg.clone(), 13., GREEN))
            })
            .when_some(state.error, |v, msg| v.child(label(msg, 13., 0xb22e36)));
        let mut page = col().flex_shrink_0().gap(px(14.)).child(provider);
        if state.client.is_none() {
            let route53 = row().gap(px(12.))
                .child(icon("M2 12h20 M12 2a10 10 0 1 1 0 20 10 10 0 0 1 0-20 M12 2c-6 5-6 15 0 20 6-5 6-15 0-20", MUTED, 21.))
                .child(bold("Amazon Route 53", 14.))
                .child(label("외부 관리", 12., MUTED))
                .child(button("route53", "AWS 콘솔 ↗", false).ml_auto()
                    .on_click(|_, _, cx| cx.open_url("https://console.aws.amazon.com/route53/")));
            return page
                .child(card().p(px(16.)).child(route53))
                .when(m.live.is_none(), |r| r.child(self.demo_dns_page(m, cx)));
        }
        let Some(zones) = &state.zones else {
            return page;
        };
        let idle = state.busy.is_none();
        if let Some(zone) = &state.zone {
            let list = state.records.as_ref();
            let current = list.map_or(1, |l| l.info.page);
            let zone_page = zones.info.page;
            let target = zone.clone();
            let target_zone = Arc::new(zone.clone());
            let mut box_view = card().p(px(16.)).gap(px(12.)).child(
                row()
                    .gap(px(7.))
                    .when(idle, |r| {
                        r.child(button("cf-back", "‹ 도메인", false).on_click(
                            cx.listener(move |this, _, _, cx| this.cloud_zones(zone_page, cx)),
                        ))
                    })
                    .child(bold(zone.name.clone(), 15.).flex_1().min_w_0().truncate())
                    .when(idle, |r| {
                        r.child(
                            button("cf-refresh", "새로고침", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.cloud.notice = None;
                                    this.cloud_records(target.clone(), current, cx);
                                },
                            )),
                        )
                    })
                    .when(state.can_edit(zone, None), |r| {
                        r.child(
                            self.act(
                                "cf-new",
                                "＋ 레코드 추가",
                                Action::CloudEdit(target_zone.clone(), None),
                                cx,
                            )
                            .bg(rgb(BLUE_BG)),
                        )
                    }),
            );
            if let Some(list) = list {
                box_view = box_view
                    .child(self.dns_pager(&list.info, Some(zone), cx))
                    .when(list.items.is_empty(), |r| {
                        r.child(label("등록된 레코드가 없습니다.", 13., MUTED))
                    })
                    .children(list.items.iter().enumerate().map(|(index, record)| {
                        let record = Arc::new(record.clone());
                        let fields = &record.fields;
                        row()
                            .gap(px(10.))
                            .pt(px(10.))
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .child(
                                label(fields.kind.clone(), 12., CPU)
                                    .w(px(55.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(bold(fields.name.clone(), 13.).truncate())
                                    .child(label(fields.content.clone(), 12., MUTED).truncate()),
                            )
                            .child(label(
                                fields.route(),
                                12.,
                                if fields.proxied == Some(true) {
                                    ORANGE
                                } else {
                                    MUTED
                                },
                            ))
                            .child(self.act(
                                ("cf-details", index),
                                "상세",
                                Action::CloudDetails(record.clone()),
                                cx,
                            ))
                            .when(state.can_edit(zone, None) && record.editable(), |r| {
                                r.child(self.act(
                                    ("cf-edit", index),
                                    "편집",
                                    Action::CloudEdit(target_zone.clone(), Some(record.clone())),
                                    cx,
                                ))
                                .child(self.act(
                                    ("cf-delete", index),
                                    "삭제",
                                    Action::CloudConfirm(Box::new(Change {
                                        zone: zone.clone(),
                                        before: Some(record.as_ref().clone()),
                                        after: None,
                                    })),
                                    cx,
                                ))
                            })
                    }));
            }
            page = page.child(box_view);
        } else {
            let current = zones.info.page;
            let zone_list = card().p(px(16.)).gap(px(12.))
                .child(row().child(bold("도메인", 15.)).when(idle, |r| r.child(
                    button("cf-refresh-zones", "새로고침", false).ml_auto()
                        .on_click(cx.listener(move |this, _, _, cx| this.cloud_zones(current, cx))))))
                .child(self.dns_pager(&zones.info, None, cx))
                .when(zones.items.is_empty(), |r| r.child(label(
                    "조회할 수 있는 도메인이 없습니다. 토큰의 영역 범위와 Zone 읽기 권한을 확인하세요.", 13., MUTED)))
                .children(zones.items.iter().enumerate().map(|(index, z)| {
                    let zone = z.clone();
                    row().gap(px(10.)).border_t_1().border_color(rgb(LINE)).pt(px(10.))
                        .child(col().flex_1().min_w_0().gap(px(3.))
                            .child(bold(z.name.clone(), 14.).truncate())
                            .when_some(z.account.as_ref().and_then(|a| a.name.clone()), |r, n| r.child(label(n, 12., MUTED).truncate())))
                        .child(label(if z.status == "active" { "활성".to_owned() } else { z.status.clone() }, 12., MUTED))
                        .when(idle, |r| r.child(button(("cf-zone", index), "레코드 보기 ›", true)
                            .on_click(cx.listener(move |this, _, _, cx| this.cloud_records(zone.clone(), 1, cx)))))
                }));
            page = page.child(zone_list);
        }
        page
    }

    fn dns_pager(&self, info: &PageInfo, zone: Option<&Zone>, cx: &Context<Self>) -> Div {
        let mut pages = row()
            .gap(px(6.))
            .child(label(format!("총 {}개", info.total_count), 12., MUTED).mr_auto());
        if info.total_pages > 1 && self.cloud.busy.is_none() {
            pages = pages.child(label(
                format!("{} / {}", info.page, info.total_pages),
                12.,
                MUTED,
            ));
            for (id, title, number) in [
                ("cf-prev", "이전", info.page.saturating_sub(1)),
                ("cf-next", "다음", info.page.saturating_add(1)),
            ] {
                if number == 0 || number > info.total_pages {
                    continue;
                }
                let zone = zone.cloned();
                pages = pages.child(button(id, title, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(zone) = &zone {
                            this.cloud.notice = None;
                            this.cloud_records(zone.clone(), number, cx);
                        } else {
                            this.cloud_zones(number, cx);
                        }
                    },
                )));
            }
        }
        pages
    }
}
