//! 앱 수명 동안 한 세션만 유지한다. 창을 닫아도 작업을 중복 실행하지 않는다.
use crate::{
    lab::Result,
    monitor::Monitor,
    proxmox_keychain as keychain,
    proxmox_targets::{
        Guest,
        management::{Client, Item, Power},
    },
};
use gpui::{App, Context, Entity};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct State {
    pub active: bool,
    pub client: Option<Arc<Client>>,
    pub items: Vec<Item>,
    pub busy: Option<&'static str>,
    pub notice: Option<String>,
    pub error: Option<&'static str>,
    pub updated: Option<String>,
    next: Option<Instant>,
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
        } else if self.updated.is_some() {
            "연결됨"
        } else if self.busy.is_some() {
            "연결 중"
        } else {
            "미연결"
        }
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
        self.error.is_none()
            && self.active
            && self
                .items
                .iter()
                .any(|i| i.guest == *target && power.allowed(i))
    }
    fn accept(&mut self, result: Result<Vec<Item>>) {
        self.next = Some(Instant::now() + Duration::from_secs(5));
        match result {
            Ok(items) => {
                self.items = items;
                self.updated = Some(crate::ubuntu::clock(time::OffsetDateTime::now_utc()));
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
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
        task(
            self,
            cx,
            "목록 갱신 중",
            move || client.list(),
            |m, items, _| m.pve.accept(items),
        );
    }
    pub fn pve_save(&mut self, profile: keychain::Profile, cx: &mut Context<Self>) {
        if !self.pve.active || self.pve.busy.is_some() {
            return;
        }
        self.pve.notice = None;
        task(
            self,
            cx,
            "서버 확인 중",
            move || {
                let client = Client::new(&profile)?;
                let items = client.list()?;
                keychain::save(&profile)?;
                Ok::<_, &'static str>((client, items))
            },
            |m, result, _| match result {
                Ok((client, items)) => {
                    m.pve = State {
                        active: true,
                        client: Some(Arc::new(client)),
                        ..Default::default()
                    };
                    m.pve.accept(Ok(items));
                    m.pve.notice = Some("기본 서버로 저장했습니다.".into());
                }
                Err(e) => m.pve.notice = Some(format!("저장 실패 · {e}")),
            },
        )
    }
    pub fn pve_forget(&mut self, cx: &mut Context<Self>) {
        if !self.pve.active {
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
