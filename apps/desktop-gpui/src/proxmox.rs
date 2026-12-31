//! 앱 수명 동안 한 세션만 유지한다. 창을 닫아도 작업을 중복 실행하지 않는다.
use crate::{
    lab::Result,
    monitor::Monitor,
    proxmox_keychain as keychain,
    proxmox_targets::{
        Guest,
        management::{Client, Item, Power, snapshots::Create},
    },
    ssh::node,
};
use gpui::{App, Context, Entity};
use std::{
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct State {
    pub active: bool,
    pub client: Option<Arc<Client>>,
    pub items: Vec<Item>,
    pub busy: Option<&'static str>,
    pub notice: Option<String>,
    pub snapshot_job: Option<Guest>,
    pub error: Option<&'static str>,
    pub updated: Option<String>,
    inventory_at: Option<Instant>,
    next: Option<Instant>,
    pub node: node::Overview,
    node_session: Arc<()>,
    node_request: Option<Weak<()>>,
}

impl State {
    pub fn name(&self) -> &str {
        self.client.as_ref().map_or("Proxmox", |c| c.host.as_str())
    }
    pub fn status(&self, paused: bool) -> &'static str {
        if paused {
            "일시 정지"
        } else if self.error.is_some() {
            "연결 실패"
        } else if self.resuming_inventory(paused) {
            "목록 재조회 중"
        } else if self.updated.is_some() {
            "연결됨"
        } else if self.busy.is_some() {
            "연결 중"
        } else {
            "미연결"
        }
    }
    pub fn current_inventory(&self, paused: bool) -> bool {
        // 정지 전 표시 시각은 남지만 이번 세션의 기준 시점은 목록을 새로 받아야 생긴다.
        !paused && self.error.is_none() && self.updated.is_some() && self.inventory_at.is_some()
    }

    pub fn previous_inventory(&self, paused: bool) -> bool {
        self.updated.is_some() && !self.current_inventory(paused)
    }

    pub fn resuming_inventory(&self, paused: bool) -> bool {
        !paused && self.error.is_none() && self.previous_inventory(paused)
    }

    pub(crate) fn inventory_at(&self) -> Option<Instant> {
        self.inventory_at
    }

    // 이전 목록을 남긴 채 정지·재개·실패한 경우와 첫 조회를 구분한다.
    pub fn inventory_notice(&self, paused: bool) -> Option<(&'static str, String)> {
        self.client.as_ref()?;
        if self.resuming_inventory(paused) {
            let stamp = self.updated.as_ref()?;
            return Some((
                self.status(paused),
                format!("마지막 성공 {stamp}  ·  새 목록 확인 중"),
            ));
        }
        if !paused && self.error.is_none() {
            return None;
        }
        let title = match (paused, self.updated.is_some()) {
            (true, true) => "목록 갱신 일시 정지",
            (true, false) => "첫 조회 일시 정지",
            (false, true) => "목록 갱신 실패",
            (false, false) => "서버 목록 조회 실패",
        };
        let note = if paused {
            "재개하면 다시 조회합니다."
        } else {
            "자동으로 다시 조회합니다."
        };
        let detail = match &self.updated {
            Some(stamp) => format!("{stamp} 기준  ·  {note}"),
            None => note.into(),
        };
        Some((title, detail))
    }

    pub fn node_status(&self, paused: bool) -> &'static str {
        if !self.current_inventory(paused) {
            self.status(paused)
        } else if self.node.error.is_some() {
            "SSH 조회 실패"
        } else if self.node.latest.is_none() {
            "측정 중"
        } else {
            "연결됨"
        }
    }

    pub fn stop_node(&mut self) {
        self.node = Default::default();
        self.inventory_at = None;
        for item in &mut self.items {
            item.receive_rate = None;
            item.send_rate = None;
        }
        // 이미 전송한 조회는 완료될 때까지 자리를 유지하고, 그 결과만 무효화한다.
        self.node_session = Arc::new(());
    }

    fn begin_node(&mut self) -> Option<Weak<()>> {
        if self.node_request.is_some() || !self.active || !self.current_inventory(false) {
            return None;
        }
        let session = Arc::downgrade(&self.node_session);
        self.node_request = Some(session.clone());
        Some(session)
    }

    fn finish_node(&mut self, session: &Weak<()>, result: Result<node::Snapshot>) -> bool {
        // 저장된 서버를 교체했다면 새 서버의 진행 중인 조회도 건드리지 않는다.
        if !self
            .node_request
            .as_ref()
            .is_some_and(|r| r.ptr_eq(session))
        {
            return false;
        }
        self.node_request = None;
        if session.upgrade().is_none() {
            return false;
        }
        match result {
            Ok(sample) => self.node.accept(sample),
            Err(error) => {
                self.node = Default::default();
                self.node.error = Some(error);
            }
        }
        true
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let vm = self.items.iter().filter(|x| x.guest.kind == "qemu").count();
        let running = self
            .items
            .iter()
            .filter(|x| x.guest.status == "running")
            .count();
        (vm, self.items.len() - vm, running)
    }
    pub fn summary(&self) -> String {
        let (vm, lxc, running) = self.counts();
        format!("VM {vm}대   ·   LXC {lxc}대   ·   실행 {running}대")
    }
    pub fn valid(&self, target: &Guest, power: Power) -> bool {
        self.snapshot_job
            .as_ref()
            .is_none_or(|g| g.vmid != target.vmid)
            && self.current_inventory(false)
            && self.active
            && self
                .items
                .iter()
                .any(|i| i.guest == *target && power.allowed(i))
    }
    fn accept_timed(&mut self, result: Result<(Vec<Item>, Instant)>) {
        let result = result.map(|(mut items, at)| {
            // 본체 속도와 같은 간격만 인정한다. 절전 복귀나 연속 클릭은 새 기준으로 삼는다.
            let seconds = self
                .inventory_at
                .replace(at)
                .and_then(|old| at.checked_duration_since(old))
                .map(|interval| interval.as_secs_f64())
                .filter(|s| (0.05..=20.).contains(s));
            for item in &mut items {
                (item.receive_rate, item.send_rate) = seconds
                    .and_then(|elapsed| guest_rates(&self.items, item, elapsed))
                    .unwrap_or_default();
            }
            items
        });
        self.accept(result);
    }

    fn accept(&mut self, result: Result<Vec<Item>>) {
        self.next = Some(Instant::now() + Duration::from_secs(5));
        match result {
            Ok(items) => {
                self.items = items;
                self.updated = Some(crate::ubuntu::clock(time::OffsetDateTime::now_utc()));
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e);
                self.stop_node();
            }
        }
    }
}

fn guest_rates(previous: &[Item], item: &Item, seconds: f64) -> Option<(Option<f64>, Option<f64>)> {
    // inventory는 VMID 중복을 거부하고 오름차순으로 정렬한다.
    let index = previous
        .binary_search_by_key(&item.guest.vmid, |i| i.guest.vmid)
        .ok()?;
    let old = &previous[index];
    let uptime = old.uptime?;
    if item.guest.status != "running"
        || item.guest != old.guest
        || uptime == 0
        || item.uptime? <= uptime
    {
        return None;
    }
    let rate =
        |now: Option<u64>, before: Option<u64>| Some(now?.checked_sub(before?)? as f64 / seconds);
    Some((rate(item.netin, old.netin), rate(item.netout, old.netout)))
}

fn task<T: Send + 'static>(
    m: &mut Monitor,
    cx: &mut Context<Monitor>,
    label: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut Monitor, T, &mut Context<Monitor>) + 'static,
) {
    if m.pve.busy.is_some() {
        return;
    }
    m.pve.busy = Some(label);
    cx.notify();
    cx.spawn(async move |this, cx| {
        let result = cx.background_executor().spawn(async move { work() }).await;
        let _ = this.update(cx, |m, cx| {
            m.pve.busy = None;
            done(m, result, cx);
            cx.notify();
        });
    })
    .detach();
}

pub fn restore(monitor: &Entity<Monitor>, cx: &mut App) {
    if !keychain::available() {
        return;
    }
    monitor.update(cx, |m, cx| {
        task(
            m,
            cx,
            "저장된 서버 확인 중",
            || keychain::load().and_then(|p| p.as_ref().map(Client::new).transpose()),
            |m, result, cx| match result {
                Ok(None) => (),
                Ok(Some(client)) => {
                    m.pve.active = true;
                    m.pve.client = Some(Arc::new(client));
                    m.pve_refresh(cx);
                }
                Err(e) => {
                    m.pve.active = true;
                    m.pve.error = Some(e)
                }
            },
        )
    });
}
impl Monitor {
    pub fn pve_tick(&mut self, cx: &mut Context<Self>) {
        if self.pve.node.expired() {
            self.pve.node = Default::default();
            cx.notify();
        }
        if self.pve.active
            && !self.paused
            && self.pve.busy.is_none()
            && self.pve.next.is_some_and(|d| Instant::now() >= d)
        {
            self.pve_refresh(cx)
        }
    }
    pub fn pve_refresh(&mut self, cx: &mut Context<Self>) {
        if self.paused || !self.pve.active {
            return;
        }
        let Some(client) = self.pve.client.clone() else {
            return;
        };
        let session = Arc::downgrade(&self.pve.node_session);
        task(
            self,
            cx,
            "목록 갱신 중",
            move || client.timed_list(),
            move |m, items, cx| {
                if session.upgrade().is_none() || m.paused || !m.pve.active {
                    // 정지 중 재개 요청이 기존 조회에 막혔다면 다음 틱에 다시 조회한다.
                    m.pve.next = Some(Instant::now());
                    return;
                }
                m.pve_inventory(items, cx);
            },
        );
    }

    // 목록 조회 성공 주기에만 본체를 측정한다. 느린 SSH가 API 작업을 점유하지 않는다.
    fn pve_inventory(&mut self, items: Result<(Vec<Item>, Instant)>, cx: &mut Context<Self>) {
        self.pve.accept_timed(items);
        if self.paused {
            return;
        }
        let Some(host) = self.pve.client.as_ref().map(|c| c.host.clone()) else {
            return;
        };
        let Some(session) = self.pve.begin_node() else {
            return;
        };
        let first = self.pve.node.latest.is_none() || self.pve.node.expired();
        let guard = session.clone();
        let work = cx.background_executor().spawn(async move {
            if guard.upgrade().is_none() {
                return Err("본체 조회를 중단했습니다.");
            }
            node::read(&host, first)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |m, cx| {
                if m.pve.finish_node(&session, result) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn pve_save(&mut self, profile: keychain::Profile, cx: &mut Context<Self>) {
        if !self.pve.active || self.pve.busy.is_some() || self.pve.snapshot_job.is_some() {
            return;
        }
        self.pve.notice = None;
        let session = (!self.paused).then(|| Arc::downgrade(&self.pve.node_session));
        task(
            self,
            cx,
            "서버 확인 중",
            move || {
                let client = Client::new(&profile)?;
                let items = client.timed_list()?;
                keychain::save(&profile)?;
                Ok::<_, &'static str>((client, items))
            },
            move |m, result, cx| match result {
                Ok((client, items)) => {
                    let current = !m.paused && session.and_then(|s| s.upgrade()).is_some();
                    m.pve = State {
                        active: true,
                        client: Some(Arc::new(client)),
                        ..Default::default()
                    };
                    if current {
                        m.pve_inventory(Ok(items), cx);
                    } else {
                        m.pve.next = Some(Instant::now());
                    }
                    m.pve.notice = Some("기본 서버로 저장했습니다.".into());
                }
                Err(e) => m.pve.notice = Some(format!("저장 실패 · {e}")),
            },
        )
    }
    pub fn pve_forget(&mut self, cx: &mut Context<Self>) {
        if !self.pve.active || self.pve.snapshot_job.is_some() {
            return;
        }
        task(
            self,
            cx,
            "저장 정보 삭제 중",
            keychain::forget,
            |m, result, _| match result {
                Ok(()) => {
                    m.pve = State {
                        active: true,
                        ..Default::default()
                    }
                }
                Err(e) => m.pve.notice = Some(e.into()),
            },
        );
    }
    // 백그라운드 확인이 길어져도 본체와 인벤토리를 계속 갱신한다.
    pub fn pve_snapshot(
        &mut self,
        target: Guest,
        create: Create,
        selected: Weak<()>,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.pve.client.clone() else {
            return;
        };
        if !self.pve.active
            || !self.pve.current_inventory(self.paused)
            || self.pve.busy.is_some()
            || self.pve.snapshot_job.is_some()
            || !self
                .pve
                .items
                .iter()
                .any(|i| i.guest == target && i.snapshot_allowed())
        {
            return;
        }
        self.pve.snapshot_job = Some(target.clone());
        self.pve.notice = None;
        cx.notify();
        let title = format!("{} · 스냅샷 {}", target.vmid, create.name);
        let work = cx
            .background_executor()
            .spawn(async move { client.snapshot(&target, &create, &selected) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |m, cx| {
                m.pve.snapshot_job = None;
                m.pve.notice = Some(format!("{title} · {}", result.err().unwrap_or("생성 완료")));
                m.pve_refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }
    pub fn pve_power(
        &mut self,
        client: Arc<Client>,
        target: Guest,
        power: Power,
        cx: &mut Context<Self>,
    ) {
        if self.paused
            || self.pve.busy.is_some()
            || !self.pve.valid(&target, power)
            || !self
                .pve
                .client
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &client))
        {
            return;
        }
        let title = format!("{} · {}", target.vmid, power.title());
        self.pve.notice = None;
        task(
            self,
            cx,
            "전원 작업 확인 중",
            move || client.power(&target, power),
            move |m, result, cx| {
                m.pve.notice = Some(format!("{title} · {}", result.err().unwrap_or("완료")));
                m.pve_refresh(cx);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    impl State {
        pub(crate) fn accept_test_inventory(&mut self, items: Vec<Item>, at: Instant) {
            self.accept_timed(Ok((items, at)));
        }

        pub(crate) fn set_test_inventory_time(&mut self, stamp: &str) {
            self.updated = Some(stamp.into());
            self.inventory_at = Some(Instant::now());
        }
    }

    fn connected() -> State {
        let mut p = State {
            active: true,
            ..Default::default()
        };
        p.accept_test_inventory(Vec::new(), Instant::now());
        p
    }

    fn demo_client() -> Arc<Client> {
        Arc::new(
            Client::new(&keychain::Profile::new(
                "https://lab.invalid:8006",
                "viewer@pve!sample",
                "00000000-0000-0000-0000-000000000000",
            ))
            .unwrap(),
        )
    }

    fn traffic_item(uptime: u64, bytes: u64) -> Item {
        serde_json::from_value(json!({
            "node":"lab", "vmid":12, "type":"qemu", "name":"api", "status":"running",
            "uptime":uptime, "netin":bytes, "netout":bytes
        }))
        .unwrap()
    }

    fn observe(p: &mut State, at: Instant, item: Item) -> (Option<f64>, Option<f64>) {
        p.accept_timed(Ok((vec![item], at)));
        (p.items[0].receive_rate, p.items[0].send_rate)
    }

    #[test]
    fn traffic_uses_elapsed_seconds_and_recovers_each_counter_independently() {
        let mut p = connected();
        let start = Instant::now();
        for (ms, rx, tx, expected) in [
            (0, Some(u64::MAX - 5), Some(100), (None, None)),
            (2500, Some(u64::MAX), Some(100), (Some(2.), Some(0.))),
            (3500, Some(5), Some(110), (None, Some(10.))),
            (4500, Some(8), Some(10), (Some(3.), None)),
            (5500, None, Some(11), (None, Some(1.))),
            (6500, Some(12), Some(13), (None, Some(2.))),
            (7500, Some(13), None, (Some(1.), None)),
            (8500, Some(13), Some(15), (Some(0.), None)),
        ] {
            let mut item = traffic_item(10 + ms / 1000, 0);
            item.netin = rx;
            item.netout = tx;
            assert_eq!(
                observe(&mut p, start + Duration::from_millis(ms), item),
                expected,
                "{ms} ms"
            );
        }
    }

    #[test]
    fn traffic_rebases_after_an_invalid_interval() {
        let start = Instant::now();
        for (ms, expected) in [
            (0, None),
            (49, None),
            (50, Some(400.)),
            (20_000, Some(1.)),
            (20_001, None),
        ] {
            let mut p = connected();
            observe(&mut p, start, traffic_item(100, 10));
            let at = start + Duration::from_millis(ms);
            assert_eq!(
                observe(&mut p, at, traffic_item(101, 30)),
                (expected, expected),
                "{ms} ms"
            );
            assert_eq!(
                observe(&mut p, at + Duration::from_secs(1), traffic_item(102, 32)),
                (Some(2.), Some(2.))
            );
        }
    }

    #[test]
    fn traffic_requires_the_same_running_guest_and_advancing_uptime() {
        let previous = [traffic_item(100, 10)];
        let changes: &[fn(&mut Item)] = &[
            |i| i.guest.node = "other".into(),
            |i| i.guest.name = "replacement".into(),
            |i| i.guest.kind = "lxc".into(),
            |i| i.guest.vmid += 1,
            |i| i.guest.status = "stopped".into(),
            |i| i.uptime = None,
            |i| i.uptime = Some(100),
            |i| i.uptime = Some(1),
        ];
        for change in changes {
            let mut item = traffic_item(105, 20);
            change(&mut item);
            assert!(guest_rates(&previous, &item, 5.).is_none());
        }
        for uptime in [None, Some(0)] {
            let mut old = traffic_item(100, 10);
            old.uptime = uptime;
            assert!(guest_rates(&[old], &traffic_item(105, 20), 5.).is_none());
        }
        let mut stopped = traffic_item(100, 10);
        stopped.guest.status = "stopped".into();
        let mut later = stopped.clone();
        later.uptime = Some(105);
        assert!(guest_rates(&[stopped], &later, 5.).is_none());
    }

    #[test]
    fn traffic_survives_ssh_failure_but_resets_on_pause_api_failure_or_replacement() {
        let start = Instant::now();
        let poll = |p: &mut State, n| {
            observe(
                p,
                start + Duration::from_secs(n),
                traffic_item(100 + n, 10 * n),
            )
        };
        let resets: &[fn(&mut State)] = &[
            State::stop_node,
            |p| p.accept_timed(Err("목록 조회 실패")),
            |p| *p = connected(),
        ];
        for reset in resets {
            let mut p = connected();
            poll(&mut p, 0);
            let pending = p.begin_node().unwrap();
            assert!(p.finish_node(&pending, Err("SSH 실패")));
            assert_eq!(poll(&mut p, 1), (Some(10.), Some(10.)));
            reset(&mut p);
            assert!(pending.upgrade().is_none());
            assert!(
                p.items
                    .iter()
                    .all(|i| i.receive_rate.is_none() && i.send_rate.is_none())
            );
            assert_eq!(poll(&mut p, 2), (None, None));
            assert_eq!(poll(&mut p, 3), (Some(10.), Some(10.)));
        }
    }

    #[test]
    fn inventory_notice_tracks_failures_after_and_before_the_first_success() {
        let mut p = State {
            active: true,
            ..Default::default()
        };
        p.error = Some("저장 정보 확인 실패");
        assert!(p.inventory_notice(false).is_none());
        p.client = Some(demo_client());
        p.accept(Err("첫 조회 실패"));
        assert!(!p.previous_inventory(false));
        assert_eq!(p.inventory_notice(false).unwrap().0, "서버 목록 조회 실패");
        p.accept_test_inventory(vec![], Instant::now());
        assert!(p.inventory_notice(false).is_none());
        p.set_test_inventory_time("12:00:42");
        p.accept(Err("통신 실패"));
        let (title, hint) = p.inventory_notice(false).unwrap();
        assert!(p.previous_inventory(false));
        assert_eq!(title, "목록 갱신 실패");
        assert!(hint.contains("12:00:42") && hint.contains("자동"));
        assert!(!p.inventory_notice(true).unwrap().1.contains("자동"));
        p.accept_test_inventory(vec![], Instant::now());
        assert!(p.inventory_notice(false).is_none());
        assert!(!p.previous_inventory(false));
        assert!(p.previous_inventory(true));
        assert!(p.inventory_notice(true).unwrap().1.contains("재개"));
    }

    #[test]
    fn node_failure_keeps_fresh_guest_readings_and_does_not_claim_api_outage() {
        let mut p = connected();
        p.client = Some(demo_client());
        let task = p.begin_node().unwrap();
        p.finish_node(&task, Err("조회 실패"));
        assert_eq!(p.node_status(false), "SSH 조회 실패");
        assert_eq!(p.status(false), "연결됨");
        assert!(!p.previous_inventory(false));
        assert!(p.inventory_notice(false).is_none());
        let task = p.begin_node().unwrap();
        p.finish_node(&task, Ok(sample(Some(66.3))));
        assert_eq!(p.node_status(false), "연결됨");
        assert!(p.inventory_notice(false).is_none());
    }

    fn sample(temp: Option<f32>) -> node::Snapshot {
        serde_json::from_value(json!({
            "node":"pve", "uptime":120, "cores":4, "load":[1,2,1],
            "ram":1024, "available":768, "swap":0, "swap_free":0, "temperature":temp,
            "initial":{"at":1.0,"ticks":50,"idle":40,"network":{}},
            "counters":{"at":2.0,"ticks":150,"idle":130,"network":{}},
            "disks":[8000], "filesystems":[], "stores":[]
        }))
        .unwrap()
    }

    #[test]
    fn tray_guest_indicator_follows_measured_node_instead_of_connection_alias() {
        use crate::tray::node_title;
        let mut m = Monitor::demo();
        m.node_bar.visible = [false, false, false, false, false, true];
        m.node_bar.show_names = true;
        m.pve = connected();
        m.pve.client = Some(demo_client());
        m.pve.items = serde_json::from_value(json!([
            {"node":"pve","name":"app","vmid":1,"type":"qemu","status":"running"},
            {"node":"pve","name":"cache","vmid":2,"type":"lxc","status":"stopped"},
            {"node":"pve-2","name":"db","vmid":3,"type":"lxc","status":"running"},
            {"node":"lab.invalid","name":"web","vmid":4,"type":"qemu","status":"running"}
        ]))
        .unwrap();
        assert_eq!(node_title(&m), "lab.invalid · 측정 중");
        m.pve.node.accept(sample(None));
        assert_eq!(node_title(&m), "lab.invalid · 게스트 1/2");
        assert_eq!(m.pve.counts(), (2, 2, 3));
        m.pve.items[0].guest.node = "pve-2".into();
        assert_eq!(node_title(&m), "lab.invalid · 게스트 0/1");
        m.pve.items[1].guest.node = "pve-2".into();
        assert_eq!(node_title(&m), "lab.invalid · 게스트 0/0");
        m.node_bar.visible.fill(false);
        assert_eq!(node_title(&m), "lab.invalid");
        m.node_bar.visible[5] = true;
        m.paused = true;
        assert_eq!(node_title(&m), "lab.invalid · 일시 정지");
        m.paused = false;
        m.pve.node.error = Some("측정 불가");
        assert_eq!(node_title(&m), "lab.invalid · SSH 조회 실패");
        m.pve.error = Some("목록 실패");
        assert_eq!(node_title(&m), "lab.invalid · 연결 실패");
    }

    #[test]
    fn dashboard_and_menu_share_measurements_and_clear_missing_sensors() {
        let mut p = connected();
        assert_eq!(p.node_status(false), "측정 중");
        let first = p.begin_node().unwrap();
        assert!(p.begin_node().is_none());
        assert!(p.finish_node(&first, Ok(sample(Some(53.)))));
        assert_eq!(p.node.metrics(), Some([Some(10.), Some(53.), Some(25.)]));
        assert!(p.node.updated.is_some());
        let second = p.begin_node().unwrap();
        assert!(p.finish_node(&second, Ok(sample(None))));
        assert_eq!(p.node.metrics(), Some([Some(10.), None, Some(25.)]));
        assert_eq!(p.node.series.each_ref().map(|v| v.len()), [2, 0, 2]);
    }

    #[test]
    fn resume_waits_for_a_new_inventory_without_flickering_on_routine_polls() {
        let mut p = connected();
        p.client = Some(demo_client());
        let mut item = traffic_item(60, 20);
        item.power = true;
        let guest = item.guest.clone();
        p.accept_test_inventory(vec![item.clone()], Instant::now());
        p.set_test_inventory_time("23:59:58");
        p.busy = Some("목록 갱신 중");
        assert_eq!(p.status(false), "연결됨");
        assert!(p.valid(&guest, Power::Shutdown));
        assert!(p.inventory_notice(false).is_none());
        p.stop_node();
        assert_eq!(p.status(true), "일시 정지");
        assert_eq!(p.status(false), "목록 재조회 중");
        assert_eq!(p.node_status(false), "목록 재조회 중");
        assert!(p.previous_inventory(false));
        assert!(p.inventory_notice(false).unwrap().1.contains("23:59:58"));
        assert!(!p.valid(&guest, Power::Shutdown));
        assert!(p.begin_node().is_none());
        p.accept(Err("모의 통신 실패"));
        assert_eq!(p.status(false), "연결 실패");
        assert!(!p.resuming_inventory(false));
        assert!(!p.valid(&guest, Power::Shutdown));
        p.accept_test_inventory(vec![item], Instant::now());
        assert!(p.current_inventory(false));
        assert!(p.valid(&guest, Power::Shutdown));
        assert_eq!(p.node_status(false), "측정 중");
    }

    #[test]
    fn pause_discards_pending_read_and_replacement_preserves_new_request() {
        let mut p = connected();
        let old = p.begin_node().unwrap();
        p.stop_node();
        assert_eq!(p.node_status(true), "일시 정지");
        assert!(p.begin_node().is_none());
        assert!(!p.finish_node(&old, Ok(sample(Some(81.)))));
        assert!(p.node.metrics().is_none());
        assert!(p.begin_node().is_none());
        p.accept_test_inventory(vec![], Instant::now());
        let previous = p.begin_node().unwrap();
        p = connected();
        let current = p.begin_node().unwrap();
        assert!(!p.finish_node(&previous, Err("이전 서버")));
        assert!(p.finish_node(&current, Ok(sample(Some(42.)))));
        assert_eq!(p.node_status(false), "연결됨");
    }

    #[test]
    fn recovered_inventory_waits_for_a_late_node_reply_without_adopting_it() {
        for paused in [true, false] {
            for reply in [Ok(sample(Some(81.))), Err("이전 조회 실패")] {
                let mut p = connected();
                let pending = p.begin_node().unwrap();
                if paused {
                    p.stop_node();
                } else {
                    p.accept(Err("목록 조회 실패"));
                }

                // 새 목록이 SSH보다 먼저 도착해도 중단 전 측정이 끝날 때까지 기다린다.
                let at = Instant::now();
                observe(&mut p, at, traffic_item(60, 20));
                assert!(p.current_inventory(false));
                assert!(p.begin_node().is_none());
                assert!(!p.finish_node(&pending, reply));
                assert_eq!(p.node_status(false), "측정 중");
                assert!(p.node.metrics().is_none() && p.node.updated.is_none());
                assert_eq!(p.counts(), (1, 0, 1));

                let rates = observe(&mut p, at + Duration::from_secs(5), traffic_item(65, 70));
                assert_eq!(rates, (Some(10.), Some(10.)));
                let current = p.begin_node().unwrap();
                assert!(p.finish_node(&current, Ok(sample(Some(54.)))));
                assert_eq!(p.node_status(false), "연결됨");
                assert_eq!(p.node.metrics(), Some([Some(10.), Some(54.), Some(25.)]));
            }
        }
    }

    #[test]
    fn ssh_failure_keeps_inventory_and_api_failure_invalidates_pending_measurement() {
        let mut p = connected();
        let first = p.begin_node().unwrap();
        p.finish_node(&first, Ok(sample(Some(55.))));
        let failed = p.begin_node().unwrap();
        p.finish_node(&failed, Err("시간 초과"));
        assert_eq!(p.node_status(false), "SSH 조회 실패");
        assert_eq!(p.status(false), "연결됨");
        assert!(p.node.metrics().is_none() && p.node.updated.is_none());
        let pending = p.begin_node().unwrap();
        p.accept(Err("연결 끊김"));
        assert!(!p.finish_node(&pending, Ok(sample(Some(55.)))));
        assert_eq!(p.node_status(false), "연결 실패");
        assert!(p.begin_node().is_none());
        p.accept_test_inventory(Vec::new(), Instant::now());
        let recovered = p.begin_node().unwrap();
        p.finish_node(&recovered, Ok(sample(Some(60.))));
        assert_eq!(p.node.metrics(), Some([Some(10.), Some(60.), Some(25.)]));
        p.active = false;
        p.stop_node();
        assert!(p.begin_node().is_none() && p.node.metrics().is_none());
    }
}
