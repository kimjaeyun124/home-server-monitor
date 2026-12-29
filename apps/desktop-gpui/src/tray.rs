use crate::monitor::{METRIC_NAMES, Monitor, NODE_INDICATORS, NodeBar, Status};
use crate::ubuntu::{Live, value};
use async_channel::Sender;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, Rect, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

#[derive(Clone, Copy)]
pub enum Command {
    TogglePanel(Rect),
    Open,
    Close,
    Settings,
    PauseFromMenu,
    Pause,
    Quit,
}

#[derive(Default, PartialEq)]
struct TitleSettings {
    indicators: [bool; 6],
    show_names: bool,
    interval: u64,
    host: u32,
    disk: (u32, u32),
    docker: Option<(usize, usize)>,
}

impl TitleSettings {
    fn due(&self, now: u64, next: u64) -> bool {
        // 데모 초기화로 표본 시각이 직전 표시 시점보다 앞서면 즉시 갱신한다.
        now >= next || now < next.saturating_sub(self.interval)
    }
}

pub(crate) fn node_title(m: &Monitor) -> String {
    let p = &m.pve;
    let readings = if m.paused || p.error.is_some() || p.updated.is_none() || p.node.error.is_some()
    {
        None
    } else {
        p.node.metrics()
    };
    let (mut running, mut total) = (0, 0);
    if m.node_bar.visible[5]
        && readings.is_some()
        && let Some(sample) = p.node.latest.as_deref()
    {
        // 접속 주소는 별칭일 수 있어 본체가 보고한 노드 이름으로 게스트를 구분한다.
        for item in p.items.iter().filter(|item| item.guest.node == sample.node) {
            total += 1;
            running += usize::from(item.guest.status == "running");
        }
    }
    format_node_title(
        m.node_bar,
        p.name(),
        p.node_status(m.paused),
        readings,
        p.node.traffic,
        (running, total),
    )
}

pub(crate) fn transfer(rate: Option<f64>, arrow: &str) -> String {
    let Some(n) = rate else {
        return format!("{arrow}—");
    };
    let (amount, unit) = if n >= 1e9 {
        (n / 1e9, "GB")
    } else if n >= 1e6 {
        (n / 1e6, "MB")
    } else if n >= 1e3 {
        (n / 1e3, "KB")
    } else {
        return format!("{arrow}{n:.0} B/s");
    };
    format!("{arrow}{amount:.1} {unit}/s")
}

pub(crate) fn short_node_name(host: &str) -> &str {
    // IP 주소는 점 앞만 남기면 실제로 다른 서버처럼 보일 수 있다.
    if host.contains(':') || host.parse::<std::net::IpAddr>().is_ok() {
        return host;
    }
    host.split_once('.').map_or(host, |(name, _)| name)
}

fn format_node_title(
    bar: NodeBar,
    host: &str,
    status: &str,
    readings: Option<[Option<f32>; 3]>,
    traffic: Option<[f64; 2]>,
    guests: (usize, usize),
) -> String {
    let name = if bar.short_host {
        short_node_name(host)
    } else {
        host
    };
    let Some([cpu, temperature, ram]) = readings else {
        return format!("{name} · {status}");
    };
    let mut title = name.to_owned();
    for (i, label) in NODE_INDICATORS.iter().enumerate() {
        if !bar.visible[i] {
            continue;
        }
        title.push_str(" · ");
        if bar.show_names {
            title.push_str(label);
            title.push(' ');
        }
        // 낮은 부하에서도 0%로 보이지 않게 사용률은 소수 첫째 자리까지 표시한다.
        let item = match i {
            0 => value(cpu, "%"),
            1 => temperature.map_or_else(|| "—".to_owned(), |t| format!("{t:.0}°")),
            2 => value(ram, "%"),
            3 => transfer(traffic.map(|v| v[0]), "↓"),
            4 => transfer(traffic.map(|v| v[1]), "↑"),
            _ => format!("{}/{}", guests.0, guests.1),
        };
        title.push_str(&item);
    }
    title
}

pub struct StatusBar {
    tray: TrayIcon,
    server: MenuItem,
    docker: MenuItem,
    issue: MenuItem,
    disks: MenuItem,
    last_settings: TitleSettings,
    cpu: MenuItem,
    memory: MenuItem,
    traffic: MenuItem,
    pause: MenuItem,
    last_title: String,
    next_title: u64,
    paused: bool,
}

impl StatusBar {
    pub fn new(sender: Sender<Command>) -> Result<Self, Box<dyn std::error::Error>> {
        let menu = Menu::new();
        let label = |s: &str| MenuItem::new(s, false, None);
        let cpu = label("CPU");
        let memory = label("메모리");
        let traffic = label("네트워크");
        let pause = MenuItem::with_id("pause", "갱신 일시 정지", true, None);
        let server = label("서버 · 데모");
        let docker = label("Docker");
        let issue = label("상태");
        let disks = label("디스크");
        menu.append(&server)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&cpu)?;
        menu.append(&memory)?;
        menu.append(&traffic)?;
        menu.append(&disks)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&docker)?;
        menu.append(&issue)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&MenuItem::with_id("settings", "설정…", true, None))?;
        menu.append(&MenuItem::with_id("open", "대시보드 열기", true, None))?;
        menu.append(&MenuItem::with_id("close", "대시보드 닫기", true, None))?;
        menu.append(&pause)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&MenuItem::with_id(
            "quit",
            "Home Server 미리보기 종료",
            true,
            None,
        ))?;

        let icon = Icon::from_rgba(include_bytes!("../icons/server.rgba").to_vec(), 72, 72)?;
        let tray = TrayIconBuilder::new()
            .with_icon(icon)
            .with_icon_as_template(true)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_menu_on_right_click(true)
            .with_tooltip("홈서버 · 클릭하여 사용량 보기 · 우클릭으로 메뉴 열기")
            .build()?;
        // AppKit의 메뉴 콜백에서 창을 직접 변경하지 않고 GPUI 이벤트 루프에 전달한다.
        let panel_sender = sender.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = panel_sender.try_send(Command::TogglePanel(rect));
            }
        }));
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let command = match event.id().as_ref() {
                "open" => Command::Open,
                "settings" => Command::Settings,
                "close" => Command::Close,
                "pause" => Command::PauseFromMenu,
                "quit" => Command::Quit,
                _ => return,
            };
            let _ = sender.try_send(command);
        }));
        Ok(Self {
            tray,
            server,
            docker,
            issue,
            disks,
            last_settings: Default::default(),
            cpu,
            memory,
            traffic,
            pause,
            last_title: String::new(),
            next_title: 0,
            paused: false,
        })
    }

    pub fn panel_anchor(&self) -> impl Fn() -> Rect + use<> {
        let tray = self.tray.clone();
        move || tray.rect().unwrap_or_default()
    }

    fn refresh_live(&mut self, monitor: &Monitor, live: &Live) {
        let status = live.status(monitor.paused);
        self.server
            .set_text(format!("G10   ·   {status}   ·   Ubuntu"));
        let Some(s) = &live.latest else {
            self.tray.set_title(Some(format!("G10 · {status}")));
            for item in [
                &self.cpu,
                &self.memory,
                &self.traffic,
                &self.disks,
                &self.docker,
            ] {
                item.set_text("—");
            }
            self.issue
                .set_text(live.error.map_or(status, |e| e.message()));
            return;
        };
        let [cpu, temp, ram] = s.metrics();
        let [rx, tx] = s.traffic();
        let disk = s
            .disks()
            .iter()
            .filter_map(|d| d.usage.usage_percent)
            .reduce(f32::max);
        let short =
            |n: Option<f32>, unit: &str| n.map_or_else(|| "—".into(), |n| format!("{n:.0}{unit}"));
        let items = [
            short(cpu, "%"),
            short(temp, "°"),
            short(ram, "%"),
            format!("↓{rx}"),
            short(disk, "%"),
            s.docker().map_or_else(
                || "—".into(),
                |d| format!("{}/{}", d.running_containers, d.total_containers),
            ),
        ];
        let mut title = if monitor.paused {
            "G10 Ⅱ".to_owned()
        } else {
            "G10".to_owned()
        };
        for (i, item) in items.into_iter().enumerate() {
            if monitor.indicators[i] {
                title.push_str(" · ");
                if monitor.show_names {
                    title.push_str(METRIC_NAMES[i]);
                    title.push(' ');
                }
                title.push_str(&item);
            }
        }
        self.tray.set_title(Some(&title));
        self.cpu.set_text(format!(
            "CPU   {}     온도   {}",
            value(cpu, "%"),
            value(temp, "°C")
        ));
        self.memory
            .set_text(format!("메모리   {}", s.system.memory.size()));
        self.traffic
            .set_text(format!("네트워크   ↓ {rx}    ↑ {tx}"));
        self.disks
            .set_text(format!("디스크 최대 사용률   {}", value(disk, "%")));
        self.docker
            .set_text(format!("Docker   {}", s.docker_label()));
        let issues = s
            .containers()
            .iter()
            .filter(|c| c.state != "running")
            .take(2)
            .map(|c| format!("{} {}", c.name, c.state_label()))
            .collect::<Vec<_>>();
        self.issue.set_text(if issues.is_empty() {
            "—".into()
        } else {
            issues.join(" · ")
        });
    }

    pub fn refresh(&mut self, monitor: &Monitor) {
        if self.paused != monitor.paused {
            self.pause.set_text(if monitor.paused {
                "갱신 재개"
            } else {
                "갱신 일시 정지"
            });
        }
        let pve = &monitor.pve;
        if pve.active {
            let status = pve.node_status(monitor.paused);
            let name = pve.name();
            let metrics = pve.node.metrics();
            self.paused = monitor.paused;
            self.next_title = 0;
            let title = node_title(monitor);
            if self.last_title != title {
                self.tray.set_title(Some(&title));
                self.last_title = title;
            }
            self.server.set_text(format!("{name} · Proxmox VE"));
            let [cpu, temp, ram] = metrics.unwrap_or([None; 3]);
            self.cpu.set_text(format!(
                "CPU   {}     온도   {}",
                value(cpu, "%"),
                value(temp, "°C")
            ));
            self.memory
                .set_text(format!("메모리   {}", value(ram, "%")));
            self.traffic
                .set_text(if pve.updated.is_some() && pve.error.is_none() {
                    format!("전체 노드   ·   {}", pve.summary())
                } else {
                    "게스트 · —".into()
                });
            self.disks.set_text(format!("상태 · {status}"));
            self.docker.set_text(format!(
                "마지막 측정 · {}",
                pve.node.updated.as_deref().unwrap_or("—")
            ));
            self.issue.set_text(
                pve.error
                    .or(pve.node.error)
                    .unwrap_or("대시보드에서 게스트 관리"),
            );
            return;
        }
        if let Some(live) = &monitor.live {
            self.paused = monitor.paused;
            self.next_title = 0;
            self.last_title.clear();
            self.refresh_live(monitor, live);
            return;
        }
        let s = monitor.current();
        // AppKit의 상태 막대 제목 변경이 비싸다. 메뉴 안의 수치는 매 표본마다 유지한다.
        let h = monitor.lab.current();
        let settings = TitleSettings {
            indicators: monitor.indicators,
            show_names: monitor.show_names,
            interval: monitor.interval,
            host: h.id,
            disk: (h.used, h.capacity),
            docker: h.docker.then(|| (h.running_count(), h.containers.len())),
        };
        if self.paused != monitor.paused
            || settings.due(s.second, self.next_title)
            || settings != self.last_settings
        {
            self.last_settings = settings;
            let title = monitor.menu_title();
            if title != self.last_title {
                self.tray.set_title(Some(&title));
                self.last_title = title;
            }
            self.next_title = s.second + monitor.interval;
        }
        self.paused = monitor.paused;
        self.server.set_text(format!("{}   ·   데모", h.name));
        self.disks
            .set_text(format!("{}   {} / {} GB", h.storage, h.used, h.capacity));
        self.docker.set_text(if h.docker {
            format!(
                "Docker   {}개 중 {}개 실행 중",
                h.containers.len(),
                h.running_count()
            )
        } else {
            "Docker 미설치".into()
        });
        let issues: Vec<_> = h
            .containers
            .iter()
            .filter(|c| c.status != Status::Running)
            .map(|c| format!("{} {}", c.name, c.status.label()))
            .take(2)
            .collect();
        self.issue.set_text(if !h.docker {
            "—".into()
        } else if issues.is_empty() {
            "문제 없음".into()
        } else {
            issues.join(" · ")
        });
        self.cpu.set_text(format!(
            "CPU   {:.1}%     온도   {:.0}°C",
            s.cpu, s.temperature
        ));
        self.memory.set_text(format!(
            "메모리   {:.1} / {} GiB",
            s.ram_percent() * h.ram as f32 / 100.,
            h.ram
        ));
        self.traffic
            .set_text(format!("네트워크   ↓ {:.1}   ↑ {:.1} MB/s", s.rx, s.tx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_title_keeps_low_cpu_visible_and_distinguishes_absent_readings() {
        let node_title = |host: &str, status: &str, metrics| {
            format_node_title(NodeBar::default(), host, status, metrics, None, (0, 0))
        };
        let readings = Some([Some(0.6), Some(54.6), Some(7.3)]);
        assert_eq!(
            node_title("pve", "연결됨", readings),
            "pve · 0.6% · 55° · 7.3%"
        );
        assert_eq!(
            node_title("pve", "연결됨", Some([Some(0.), None, Some(25.)])),
            "pve · 0.0% · — · 25.0%"
        );
        for state in ["일시 정지", "연결 실패", "측정 중", "SSH 조회 실패"] {
            assert_eq!(node_title("pve", state, None), format!("pve · {state}"));
        }
    }

    #[test]
    fn selected_indicators_distinguish_missing_traffic_and_stopped_guests() {
        let mut bar = NodeBar {
            visible: [false, false, false, true, true, true],
            short_host: true,
            show_names: true,
        };
        let title = |options, network| {
            format_node_title(
                options,
                "pve.lab.invalid",
                "연결됨",
                Some([None; 3]),
                network,
                (0, 7),
            )
        };
        assert_eq!(title(bar, None), "pve · 수신 ↓— · 송신 ↑— · 게스트 0/7");
        assert_eq!(
            title(bar, Some([0., 2_100_000.])),
            "pve · 수신 ↓0 B/s · 송신 ↑2.1 MB/s · 게스트 0/7"
        );
        bar.show_names = false;
        assert_eq!(
            title(bar, Some([1_500., 1e9])),
            "pve · ↓1.5 KB/s · ↑1.0 GB/s · 0/7"
        );
        bar.visible.fill(false);
        assert_eq!(title(bar, None), "pve");
        assert_eq!(
            format_node_title(bar, "pve.lab.invalid", "측정 중", None, None, (0, 0)),
            "pve · 측정 중"
        );
    }

    #[test]
    fn short_host_preserves_addresses_and_ubuntu_selections() {
        for name in ["pve", "192.0.2.14", "::1", "[::ffff:192.0.2.14]"] {
            assert_eq!(short_node_name(name), name);
        }
        let mut m = Monitor::demo();
        let original = (m.indicators, m.show_names);
        m.node_bar.visible.fill(false);
        m.node_bar.show_names = true;
        m.paused = true;
        assert_eq!(node_title(&m), "Proxmox · 일시 정지");
        assert_eq!((m.indicators, m.show_names), original);
    }

    #[test]
    fn reset_clock_refreshes_immediately_without_changing_normal_intervals() {
        for interval in [1, 5, 10] {
            let settings = TitleSettings {
                interval,
                ..Default::default()
            };
            let next = 500 + interval;
            assert!(!settings.due(500, next));
            assert!(!settings.due(next - 1, next));
            assert!(settings.due(next, next));
            assert!(settings.due(299, next));
        }
    }
}
