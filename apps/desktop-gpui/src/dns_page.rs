//! 대시보드마다 DNS 세션을 만들며 서버 측정 주기나 SSH 세션을 공유하지 않는다.
use super::*;
use crate::cloudflare::{Change, Client, Listing, PageInfo, Record, RequestError, Zone, keychain};
use crate::lab::Result;
use std::time::Duration;

#[path = "dns_filter.rs"]
mod filter;

const CHECK_INTERVAL: u64 = 60;
const FIRST_RETRY: u64 = 5;

enum DnsList {
    Zones(Listing<Zone>),
    Records(Listing<Record>),
}

const CLOUD: &str = "M5 18a4 4 0 1 1 .3-8 6.5 6.5 0 0 1 12.5-1 4.6 4.6 0 1 1 .6 9H5 M8 21h8";
const CF_CONSOLE: &str = "https://dash.cloudflare.com/?to=/:account/:zone/dns/records";

#[derive(Default)]
pub(super) struct State {
    pub client: Option<Arc<Client>>,
    pub(super) tunnels: tunnel_page::State,
    pub(super) scroll: gpui::ScrollHandle,
    search: Option<filter::Search>,
    zones: Option<Listing<Zone>>,
    zone: Option<Zone>,
    records: Option<Listing<Record>>,
    pub busy: Option<&'static str>,
    restore_failed: bool,
    check: Option<gpui::Task<()>>,
    retry: Option<(u32, u64)>,
    pub(super) last_check: Option<time::OffsetDateTime>,
    error: Option<&'static str>,
    pub(super) notice: Option<(String, u32)>,
}

impl State {
    fn checked(&mut self) {
        self.last_check = Some(time::OffsetDateTime::now_utc());
    }

    // 저장한 토큰을 읽은 시점에는 아직 도메인 조회가 성공하지 않았을 수 있다.
    pub(super) fn lookup_summary(&self) -> (&'static str, Option<u32>) {
        let status = if self.busy.is_some() {
            "처리 중"
        } else if self.retry.is_some() {
            "재연결 대기"
        } else if self.restore_failed {
            "자동 연결 실패"
        } else if self.error.is_some() {
            "요청 실패"
        } else if self.zones.is_some() {
            "조회 완료"
        } else {
            "미연결"
        };
        (status, self.zones.as_ref().map(|z| z.info.total_count))
    }

    pub(super) fn writable(&self) -> bool {
        self.client.as_ref().is_some_and(|c| c.writable)
    }

    fn can_page(&self, zone: Option<&Zone>) -> bool {
        if self.busy.is_some() || self.tunnels.zone.is_some() || self.zones.is_none() {
            return false;
        }
        match (&self.zone, zone) {
            (None, None) => true,
            (Some(current), Some(target)) => {
                self.records.is_some() && current.id == target.id && current.name == target.name
            }
            _ => false,
        }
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
    pub(super) fn dns_request<T: Send + 'static>(
        &mut self,
        label: &'static str,
        fetch: impl FnOnce(&Client) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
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
        fetch: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.cloud.busy.is_some() {
            return;
        }
        // 새 요청이 예약된 정기 조회나 재시도보다 우선한다. Task를 버리면 대기도 취소된다.
        self.cloud.check = None;
        self.cloud.retry = None;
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
                Ok(Some(client)) => {
                    // 저장한 세션은 한 번만 복원한다. 재시도는 같은 권한으로 목록만 요청한다.
                    this.cloud = State {
                        client: Some(Arc::new(client)),
                        ..Default::default()
                    };
                    this.cloud_zones(1, cx);
                }
                Err(msg) => {
                    this.cloud.restore_failed = true;
                    this.cloud.error = Some(msg);
                }
            },
            cx,
        );
    }

    pub(super) fn cloud_connect(&mut self, client: Client, cx: &mut Context<Self>) {
        self.cloud.notice = None;
        self.cloud_task(
            "도메인 조회 중",
            move || client.zones(1).map(|zones| (client, zones)),
            move |this, result, cx| {
                let (client, zones) = match result {
                    Ok(pair) => pair,
                    Err(msg) => {
                        this.cloud.error = Some(msg.message());
                        return;
                    }
                };
                let client = Arc::new(client);
                let connected = client.clone();
                if !keychain::available() {
                    this.cloud_connected(connected, zones, cx);
                    return;
                }
                // 유효한 새 토큰이고 요청한 창이 아직 열려 있을 때만 이전 항목을 교체한다.
                this.cloud_task(
                    "키체인에 저장 중",
                    move || keychain::save(&client),
                    move |this, result, cx| match result {
                        Ok(()) => this.cloud_connected(connected, zones, cx),
                        Err(msg) => this.cloud.error = Some(msg),
                    },
                    cx,
                );
            },
            cx,
        );
    }

    fn cloud_connected(
        &mut self,
        client: Arc<Client>,
        zones: Listing<Zone>,
        cx: &mut Context<Self>,
    ) {
        self.cloud = State {
            client: Some(client),
            zones: Some(zones),
            ..Default::default()
        };
        self.cloud.checked();
        self.schedule_cloud_read(1, None, cx);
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

    pub(super) fn cloud_docker_target(&mut self, id: String, cx: &mut Context<Self>) {
        self.cloud_zones(1, cx);
        self.cloud.tunnels.set_docker(id);
        self.cloud.notice = Some((
            "Docker 연결  ·  도메인 옆 Tunnel을 누른 뒤 사용할 터널을 선택하세요.".into(),
            CPU,
        ));
    }

    fn cloud_zones(&mut self, page: u32, cx: &mut Context<Self>) {
        if self.cloud.busy.is_some() {
            return;
        }
        self.cloud.notice = None;
        self.cloud.search = None;
        self.cloud.scroll.set_offset(Default::default());
        self.cloud.tunnels = Default::default();
        self.cloud.zone = None;
        self.cloud.records = None;
        self.cloud_read(page, None, None, cx);
    }

    fn cloud_records(&mut self, zone: Zone, page: u32, cx: &mut Context<Self>) {
        if self.cloud.busy.is_some() {
            return;
        }
        self.cloud.search = None;
        self.cloud.scroll.set_offset(Default::default());
        self.cloud.zone = Some(zone);
        self.cloud.records = None;
        self.cloud_read(page, None, None, cx);
    }

    fn cloud_read(
        &mut self,
        page: u32,
        previous_delay: Option<u64>,
        record_counts: Option<(u32, u32)>,
        cx: &mut Context<Self>,
    ) {
        let zone = self.cloud.zone.clone();
        let label = if previous_delay.is_some() {
            "다시 연결 중"
        } else if zone.is_some() {
            "레코드 조회 중"
        } else {
            "도메인 조회 중"
        };
        self.dns_request(
            label,
            move |client| match zone {
                Some(zone) => client.records(&zone, page).map(DnsList::Records),
                None => client.zones(page).map(DnsList::Zones),
            },
            move |this, result, cx| {
                match result {
                    Ok(DnsList::Zones(list)) => this.cloud.zones = Some(list),
                    Ok(DnsList::Records(mut list)) => {
                        if let Some(counts) = record_counts {
                            list.info.apply_record_counts(counts);
                        }
                        this.cloud.records = Some(list);
                    }
                    Err(error) => {
                        // 실패한 조회의 이전 값으로 레코드를 편집하지 못하게 한다.
                        this.cloud.records = None;
                        match error {
                            RequestError::Temporary(_) => {
                                let delay = previous_delay
                                    .map_or(FIRST_RETRY, |d| (d * 2).min(CHECK_INTERVAL));
                                this.schedule_cloud_read(page, Some(delay), cx);
                            }
                            RequestError::Stopped(message) => {
                                if this.cloud.zones.is_none() {
                                    this.cloud.client = None;
                                    this.cloud.restore_failed = true;
                                }
                                this.cloud.error = Some(message);
                            }
                        }
                        return;
                    }
                }
                this.cloud.checked();
                this.schedule_cloud_read(page, None, cx);
            },
            cx,
        );
    }

    pub(super) fn schedule_cloud_read(
        &mut self,
        page: u32,
        retry: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        self.cloud.retry = retry.map(|seconds| (page, seconds));
        self.cloud.check = Some(cx.spawn(async move |view, cx| {
            let mut delay = retry.unwrap_or(CHECK_INTERVAL);
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(delay))
                    .await;
                let wait = view.update_in(cx, |this, window, cx| {
                    // 정상 연결의 정기 조회는 화면이 보일 때만 한다. 최초 연결 실패도 복구한다.
                    if retry.is_none() && (this.page != Page::Dns || !window.is_visible()) {
                        return true;
                    }
                    if this.page == Page::Dns && this.form.is_some() {
                        return true;
                    }
                    if this.cloud.tunnels.zone.is_some() {
                        this.tunnel_refresh(cx);
                    } else {
                        this.cloud_read(page, retry, None, cx);
                    }
                    false
                });
                if !matches!(wait, Ok(true)) {
                    break;
                }
                // 조회 시각을 넘겼을 때는 네트워크 요청 없이 창 상태만 다시 확인한다.
                delay = FIRST_RETRY;
            }
        }));
    }

    pub(super) fn cloud_apply(&mut self, change: Change, cx: &mut Context<Self>) -> Result<()> {
        if !self.cloud.can_edit(&change.zone, change.before.as_ref()) {
            return Err("대상이 바뀌었습니다. 도메인과 레코드를 다시 선택하세요.");
        }
        let list = self
            .cloud
            .records
            .as_ref()
            .ok_or("레코드를 다시 선택하세요.")?;
        let record_counts = change.record_counts(list.info.total_count);
        let name = change
            .after
            .as_ref()
            .map(|next| &next.name)
            .or_else(|| change.before.as_ref().map(|old| &old.fields.name))
            .ok_or("레코드를 다시 선택하세요.")?;
        let message = format!("{} · 레코드 {} 완료", name, change.verb());
        let page = if change.after.is_none() && list.items.len() == 1 && list.info.page > 1 {
            list.info.page - 1
        } else {
            list.info.page
        };
        self.cloud.notice = None;
        self.dns_request(
            "Cloudflare에 반영 중",
            move |c| c.apply(&change),
            move |this, result, cx| {
                match result {
                    Ok(()) => {
                        this.cloud.notice = Some((message, GREEN));
                        if let (Some(counts), Some(list)) = (record_counts, &mut this.cloud.records)
                        {
                            list.items.clear();
                            list.info.page = page;
                            list.info.apply_record_counts(counts);
                        } else {
                            this.cloud.records = None;
                        }
                        this.cloud_read(page, None, record_counts, cx);
                    }
                    Err(error) => {
                        // 응답이 끊겨도 이미 반영됐을 수 있다. 변경은 반복하지 않고 목록만 확인한다.
                        this.cloud.records = None;
                        match error {
                            RequestError::Temporary(message) => {
                                this.cloud.notice = Some((message.to_owned(), ORANGE));
                                this.schedule_cloud_read(page, Some(FIRST_RETRY), cx);
                            }
                            RequestError::Stopped(message) => this.cloud.error = Some(message),
                        }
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
        let saved_session = state.client.is_some() || state.restore_failed;
        let status = if let Some(busy) = state.busy {
            busy
        } else if state.retry.is_some() {
            "연결 끊김"
        } else if state.restore_failed {
            "자동 연결 실패"
        } else if state.error.is_some() {
            "요청 실패"
        } else if !connected {
            "API 토큰으로 도메인과 레코드를 관리합니다."
        } else if state.writable() {
            "실제 계정  ·  편집 허용"
        } else {
            "실제 계정  ·  조회 전용"
        };
        let color = if state.retry.is_some() || state.error.is_some() {
            ORANGE
        } else if connected {
            GREEN
        } else {
            MUTED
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
                            .child(label(status, 12., color))
                            .when_some(state.last_check, |v, at| {
                                let storage = if keychain::available() {
                                    "키체인에 저장됨  ·  "
                                } else {
                                    ""
                                };
                                let time = crate::ubuntu::clock(at);
                                v.child(label(format!("{storage}마지막 조회 {time}"), 11., MUTED))
                            }),
                    )
                    .child(
                        button("cf-console", "관리 콘솔 ↗", false)
                            .on_click(|_, _, cx| cx.open_url(CF_CONSOLE)),
                    )
                    .when(state.busy.is_none(), |r| {
                        let title = if state.client.is_some() {
                            "연결 설정"
                        } else if state.restore_failed {
                            "토큰 변경"
                        } else {
                            "Cloudflare 연결"
                        };
                        r.when(
                            state.retry.is_some() || (!connected && saved_session),
                            |r| {
                                r.child(button("cf-retry", "다시 연결", true).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if this.cloud.client.is_none() {
                                            this.cloud_restore(cx);
                                        } else {
                                            let page = this.cloud.retry.map_or(1, |(page, _)| page);
                                            this.cloud_read(page, None, None, cx);
                                        }
                                    }),
                                ))
                            },
                        )
                        .child(
                            button("cf-connect", title, !saved_session)
                                .when(!self.dashboard_covered(), |el| {
                                    el.role(gpui::Role::Button).aria_label(title)
                                })
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.prompt(Action::CloudConnect, w, cx)
                                })),
                        )
                        .when(saved_session, |r| {
                            r.child(self.act(
                                "cf-disconnect",
                                "연결 해제",
                                Action::CloudDisconnect,
                                cx,
                            ))
                        })
                    }),
            )
            .when_some(state.retry, |v, (_, seconds)| {
                v.child(label(
                    format!("자동 재연결 대기 중  ·  재시도 간격 {seconds}초"),
                    13.,
                    ORANGE,
                ))
            })
            .when_some(state.notice.as_ref(), |v, (msg, color)| {
                v.child(label(msg.clone(), 13., *color))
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
                .when(m.live.is_none() && !m.pve.active, |r| {
                    r.child(self.demo_dns_page(m, cx))
                });
        }
        let Some(zones) = &state.zones else {
            return page;
        };
        let idle = state.busy.is_none();
        if let Some(zone) = &state.tunnels.zone {
            return page
                .child(
                    row()
                        .gap(px(8.))
                        .child(
                            button("back-zones", "‹ 도메인", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    let page = this.cloud.zones.as_ref().map_or(1, |l| l.info.page);
                                    this.cloud_zones(page, cx)
                                },
                            )),
                        )
                        .child(bold(zone.name.clone(), 14.).truncate())
                        .child(self.tunnel_tabs(cx).ml_auto()),
                )
                .child(self.tunnel_content(zone, m, cx));
        }
        let selection = state
            .search
            .as_ref()
            .and_then(|s| s.selected_row(state, cx));
        let selected = selection.as_ref().map(|row| row.index);
        if let Some(zone) = &state.zone {
            let list = state.records.as_ref();
            let current = state
                .retry
                .map_or_else(|| list.map_or(1, |l| l.info.page), |(page, _)| page);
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
                let rows: Vec<_> = list
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| state.search.as_ref().is_none_or(|s| s.record(zone, r, cx)))
                    .collect();
                box_view = box_view
                    .child(self.dns_pager(&list.info, Some(zone), cx))
                    .when_some(state.search.as_ref(), |v, s| {
                        v.child(self.dns_search_controls(
                            s,
                            list.items.len(),
                            rows.len(),
                            selection.as_ref(),
                            cx,
                        ))
                    })
                    .when(idle && list.items.is_empty(), |r| {
                        r.child(label("등록된 레코드가 없습니다.", 13., MUTED))
                    })
                    .children(rows.into_iter().map(|(index, record)| {
                        let record = Arc::new(record.clone());
                        let fields = &record.fields;
                        state
                            .result_row(selected == Some(index))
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
            let current = state.retry.map_or(zones.info.page, |(page, _)| page);
            let rows: Vec<_> = zones
                .items
                .iter()
                .enumerate()
                .filter(|(_, z)| state.search.as_ref().is_none_or(|s| s.zone(z, cx)))
                .collect();
            let zone_list = card().p(px(16.)).gap(px(12.))
                .child(row().child(bold("도메인", 15.)).when(idle, |r| r.child(
                    button("cf-refresh-zones", "새로고침", false).ml_auto()
                        .on_click(cx.listener(move |this, _, _, cx| this.cloud_zones(current, cx))))))
                .child(self.dns_pager(&zones.info, None, cx))
                .when_some(state.search.as_ref(),|v,s|v.child(self.dns_search_controls(s,zones.items.len(),rows.len(),selection.as_ref(),cx)))
                .when(zones.items.is_empty(), |r| r.child(label(
                    "조회할 수 있는 도메인이 없습니다. 토큰의 영역 범위와 Zone 읽기 권한을 확인하세요.", 13., MUTED)))
                .children(rows.into_iter().map(|(index, z)| {
                    let zone = z.clone();
                    state.result_row(selected==Some(index)).gap(px(10.)).border_t_1().border_color(rgb(LINE)).pt(px(10.))
                        .child(col().flex_1().min_w_0().gap(px(3.))
                            .child(bold(z.name.clone(), 14.).truncate())
                            .when_some(z.account.as_ref().and_then(|a| a.name.clone()), |r, n| r.child(label(n, 12., MUTED).truncate())))
                        .child(label(if z.status == "active" { "활성".to_owned() } else { z.status.clone() }, 12., MUTED))
                        .when(idle && crate::cloudflare::tunnel::account(z).is_ok(), |r| {
                            let z=z.clone();
                            r.child(button(("cf-tunnel",index),"Tunnel",false)
                                .on_click(cx.listener(move |this,_,_,cx|this.tunnel_open(z.clone(),cx))))
                        })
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
            .child(label(format!("총 {}개", info.total_count), 12., MUTED))
            .child(self.dns_search_button(cx).mr_auto());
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
                    move |this, _, w, cx| {
                        if !this.cloud.can_page(zone.as_ref()) {
                            return;
                        }
                        // 일반 조회는 검색을 닫지만 같은 목록의 페이지 이동은 입력과 필터를 이어 쓴다.
                        let search = this.cloud.search.take();
                        if let Some(zone) = &zone {
                            this.cloud.notice = None;
                            this.cloud_records(zone.clone(), number, cx);
                        } else {
                            this.cloud_zones(number, cx);
                        }
                        this.cloud.search = search.map(|s| s.for_page(w, cx));
                    },
                )));
            }
        }
        pages
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn loading_a_client_does_not_claim_a_successful_lookup() {
        let mut state = State {
            client: Some(Arc::new(Client::new("local-placeholder", true).unwrap())),
            busy: Some("도메인 조회 중"),
            ..Default::default()
        };
        assert_eq!(state.lookup_summary(), ("처리 중", None));
        state.busy = None;
        state.restore_failed = true;
        assert_eq!(state.lookup_summary(), ("자동 연결 실패", None));
    }

    #[test]
    fn a_successful_empty_list_and_an_outage_are_distinct() {
        let mut state = State {
            zones: Some(Listing {
                items: vec![],
                info: PageInfo {
                    page: 1,
                    total_pages: 1,
                    total_count: 0,
                },
            }),
            ..Default::default()
        };
        assert_eq!(state.lookup_summary(), ("조회 완료", Some(0)));
        state.retry = Some((1, 5));
        assert_eq!(state.lookup_summary(), ("재연결 대기", Some(0)));
        state.retry = None;
        state.error = Some("private.example");
        assert_eq!(state.lookup_summary(), ("요청 실패", Some(0)));
    }

    #[test]
    fn page_navigation_requires_the_current_list_and_domain() {
        let zone = Zone {
            id: "current".into(),
            name: "example.test".into(),
            status: "active".into(),
            account: None,
        };
        let info = || PageInfo {
            page: 1,
            total_pages: 2,
            total_count: 21,
        };
        let mut state = State::default();
        assert!(!state.can_page(None));
        state.zones = Some(Listing {
            items: vec![zone.clone()],
            info: info(),
        });
        assert!(state.can_page(None));
        assert!(!state.can_page(Some(&zone)));
        state.busy = Some("조회 중");
        assert!(!state.can_page(None));
        state.busy = None;
        state.tunnels.zone = Some(zone.clone());
        assert!(!state.can_page(None));
        state.tunnels.zone = None;
        state.zone = Some(zone.clone());
        assert!(!state.can_page(None));
        assert!(!state.can_page(Some(&zone)));
        state.records = Some(Listing {
            items: Vec::new(),
            info: info(),
        });
        assert!(state.can_page(Some(&zone)));
        let other = Zone {
            id: "other".into(),
            ..zone.clone()
        };
        assert!(!state.can_page(Some(&other)));
        let renamed = Zone {
            name: "renamed.test".into(),
            ..zone.clone()
        };
        assert!(!state.can_page(Some(&renamed)));
        state.busy = Some("조회 중");
        assert!(!state.can_page(Some(&zone)));
    }
}
