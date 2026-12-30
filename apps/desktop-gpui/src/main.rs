mod chart;
mod chat_api;
mod cloudflare;
mod codex;
mod dashboard;
mod deploy;
mod deploy_client;
mod dns;
mod input;
mod lab;
mod monitor;
mod proxmox;
mod proxmox_keychain;
mod proxmox_targets;
mod shell;
mod ssh;
mod tailscale;
mod terminal_theme;
mod tray;
mod tray_panel;
mod ubuntu;

use dashboard::Dashboard;
use gpui::{
    App, Bounds, Entity, Global, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions,
    WindowBounds, WindowOptions, actions, prelude::*, px, size,
};
use monitor::Monitor;
use std::time::{Duration, Instant};
use tray::{Command, StatusBar};

actions!(home_server, [Show, ShowPanel, Settings, Close, Quit]);

struct Session {
    ubuntu: Option<ubuntu::Profile>,
    terminal_theme: terminal_theme::Theme,
    monitor: Entity<Monitor>,
    opening: bool,
    panel_opening: bool,
    connection_report: bool,
}
impl Global for Session {}

fn dashboard_window(cx: &App) -> Option<gpui::WindowHandle<Dashboard>> {
    cx.windows()
        .into_iter()
        .find_map(|w| w.downcast::<Dashboard>())
}

enum DashboardTarget {
    Open,
    Settings,
    FindGuest(tray_panel::GuestTarget),
}

impl DashboardTarget {
    fn apply(
        self,
        view: &mut Dashboard,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Dashboard>,
    ) -> Result<(), &'static str> {
        match self {
            Self::Open => (),
            Self::Settings => view.settings(cx),
            Self::FindGuest(target) => view.find_tray_guest(&target, window, cx)?,
        }
        Ok(())
    }
}

fn open_dashboard(cx: &mut App) {
    let _ = show_dashboard(DashboardTarget::Open, cx);
}
fn open_settings(cx: &mut App) {
    let _ = show_dashboard(DashboardTarget::Settings, cx);
}
fn show_dashboard(target: DashboardTarget, cx: &mut App) -> Result<(), &'static str> {
    if let Some(handle) = dashboard_window(cx) {
        return handle
            .update(cx, |this, window, cx| {
                target.apply(this, window, cx)?;
                cx.activate(true);
                window.activate_window();
                Ok(())
            })
            .unwrap_or(Err("창을 다시 열어 주세요."));
    }
    if let DashboardTarget::FindGuest(guest) = &target {
        guest.validate(cx.global::<Session>().monitor.read(cx))?;
    }
    cx.activate(true);
    let session = cx.global_mut::<Session>();
    if session.opening {
        return Err("대시보드를 여는 중입니다.");
    }
    session.opening = true;
    let monitor = session.monitor.clone();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1160.), px(790.)),
            cx,
        ))),
        window_min_size: Some(size(px(700.), px(515.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Home Server · 미리보기".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let mut view = Dashboard::new(monitor, window, cx);
            // 창이 열리는 동안 연결이나 게스트가 바뀌었으면 기본 화면을 유지한다.
            let _ = target.apply(&mut view, window, cx);
            view
        })
    });
    cx.spawn(async move |cx| {
        let result = opening.await;
        cx.update(|cx| {
            cx.global_mut::<Session>().opening = false;
            if let Err(err) = result {
                eprintln!("대시보드를 열 수 없습니다. {err}");
                cx.quit();
            }
        });
    })
    .detach();
    Ok(())
}

fn run_command(command: Command, cx: &mut App) {
    match command {
        Command::TogglePanel(rect) => tray_panel::toggle(rect, cx),
        Command::Open => open_dashboard(cx),
        Command::Settings => open_settings(cx),
        Command::Close => {
            if let Some(handle) = dashboard_window(cx) {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        Command::PauseFromMenu => {
            // 메뉴 막대에서 누른 경우에도 대시보드에 남아 있는 게스트 작업을 먼저 확인한다.
            if cx.global::<Session>().monitor.read(cx).pve.active
                && let Some(handle) = dashboard_window(cx)
            {
                let _ = handle.update(cx, |this, window, cx| {
                    if this.request_pve_pause(window, cx) {
                        cx.activate(true);
                        window.activate_window();
                    }
                });
            } else {
                run_command(Command::Pause, cx);
            }
        }
        Command::Pause => {
            let monitor = cx.global::<Session>().monitor.clone();
            monitor.update(cx, |model, cx| {
                model.paused = !model.paused;
                if model.pve.active {
                    if model.paused {
                        model.pve.stop_node();
                    } else {
                        model.pve_refresh(cx);
                    }
                }
                if model.paused
                    && let Some(live) = &mut model.live
                {
                    live.tailscale_recovery = Default::default();
                }
                cx.notify();
            });
        }
        Command::Quit => cx.quit(),
    }
}

fn notify_resources(cx: &App, model: &Monitor, body: String, test: bool) {
    let (tag, title) = if test {
        ("resource-test".to_string(), "테스트 알림")
    } else {
        (format!("resources-{}", model.lab.active), "자원 경고")
    };
    cx.show_system_notification(gpui::SystemNotification {
        tag: tag.into(),
        title: format!("{} · {title} (데모)", model.lab.current().name).into(),
        body: body.into(),
        actions: Vec::new(),
    });
}

fn start_tailscale(owner: std::sync::Weak<()>) -> Option<tailscale::Startup> {
    // 상태 확인 도중 일시 정지하거나 활성 프로필이 바뀌면 시작 명령을 보내지 않는다.
    let result =
        tailscale::start(|| ubuntu::Profile::load().is_some() && owner.upgrade().is_some());
    owner.upgrade().map(|_| result)
}

// 한 세션의 주기 조회는 직렬로 수행한다. 세션을 교체하면 이전 조회 결과를 폐기한다.
fn connect_ubuntu(cx: &mut App) {
    let session = cx.global::<Session>();
    let monitor = session.monitor.clone();
    if monitor
        .read(cx)
        .live
        .as_ref()
        .is_some_and(|l| l.control_running)
    {
        return;
    }
    let Some(profile) = session.ubuntu.clone() else {
        // 개인용 빌드에서 프로필이 달라져도 데모 G10을 실제 서버처럼 노출하지 않는다.
        monitor.update(cx, |m, cx| {
            let mut live = ubuntu::Live::default();
            live.accept(Err(ubuntu::Failure::Profile));
            m.live = Some(live);
            cx.notify();
        });
        return;
    };
    let personal = ubuntu::Profile::auto_connect();
    let live = ubuntu::Live::default();
    let startup = if personal && monitor.read(cx).live.is_none() {
        live.tailscale_recovery.due(Instant::now())
    } else {
        None
    };
    let active = std::sync::Arc::downgrade(&live.session);
    monitor.update(cx, |m, cx| {
        m.paused = false;
        m.live = Some(live);
        cx.notify();
    });
    cx.spawn(async move |cx| {
        let opened = cx
            .background_executor()
            .spawn(async move {
                ubuntu::Client::open(profile)
                    .map(|client| (client, startup.and_then(start_tailscale)))
            })
            .await;
        if active.upgrade().is_none() {
            return;
        }
        let (client, vpn) = match opened {
            Ok(opened) => opened,
            Err(err) => {
                monitor.update(cx, |m, cx| {
                    if let Some(live) = &mut m.live {
                        live.accept(Err(err));
                        cx.notify();
                    }
                });
                return;
            }
        };
        let mut client = std::sync::Arc::new(client);
        monitor.update(cx, |m, cx| {
            if let Some(live) = &mut m.live {
                live.client = std::sync::Arc::downgrade(&client);
                if let Some(vpn) = vpn {
                    live.note_tailscale(vpn, true);
                    cx.notify();
                }
            }
        });
        let mut wait = 0;
        while active.upgrade().is_some() {
            let paused = cx.update(|cx| monitor.read(cx).paused);
            if !paused && wait == 0 {
                let guard = active.clone();
                let (returned, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = guard.upgrade().map(|_| client.snapshot());
                        (client, result)
                    })
                    .await;
                client = returned;
                let Some(result) = result else { break };
                if active.upgrade().is_none() {
                    break;
                }
                if cx.update(|cx| monitor.read(cx).paused) {
                    continue;
                }
                let fatal = matches!(&result, Err(err) if !err.retry());
                let recovery = monitor.update(cx, |m, cx| {
                    let live = m.live.as_mut()?;
                    live.accept(result);
                    cx.notify();
                    live.recovery_due(personal, Instant::now())
                });
                if fatal {
                    break;
                }
                wait = ubuntu::INTERVAL;
                // 같은 조회 루프에서 복구가 끝날 때까지 기다려 중복 시작과 요청 경합을 막는다.
                if let Some(owner) = recovery {
                    let vpn = cx
                        .background_executor()
                        .spawn(async move { start_tailscale(owner) })
                        .await;
                    if let Some(vpn) = vpn
                        && active.upgrade().is_some()
                        && !cx.update(|cx| monitor.read(cx).paused)
                    {
                        if matches!(
                            vpn,
                            tailscale::Startup::Started | tailscale::Startup::Starting
                        ) {
                            wait = 1;
                        }
                        monitor.update(cx, |m, cx| {
                            if let Some(live) = &mut m.live {
                                live.note_tailscale(vpn, false);
                                cx.notify();
                            }
                        });
                    }
                }
            }
            cx.background_executor().timer(Duration::from_secs(1)).await;
            wait = wait.saturating_sub(1);
        }
    })
    .detach();
}

// 제어는 갱신 루프와 독립적으로 한 건만 실행한다. 창을 다시 열어도 진행 상태가 유지된다.
fn control_ubuntu(request: ubuntu::ControlRequest, cx: &mut App) {
    let monitor = cx.global::<Session>().monitor.clone();
    let connection = monitor.update(cx, |m, cx| {
        let live = m.live.as_mut()?;
        if m.paused || live.control_blocker().is_some() {
            return None;
        }
        if !live.latest.as_ref().is_some_and(|s| request.matches(s)) {
            live.control_notice = Some("대상 상태가 변경되었습니다. 다시 선택하세요.".into());
            cx.notify();
            return None;
        }
        let client = live.client.upgrade()?;
        live.control_running = true;
        live.control_notice = Some(format!(
            "G10 · {} · {} 요청 중",
            request.name,
            request.action.label()
        ));
        cx.notify();
        Some((client, std::sync::Arc::downgrade(&live.session)))
    });
    let Some((client, active)) = connection else {
        return;
    };
    cx.spawn(async move |cx| {
        let guard = active.clone();
        let (request, result) = cx
            .background_executor()
            .spawn(async move {
                let result = client.control(&request, &guard);
                (request, result)
            })
            .await;
        if active.upgrade().is_none() {
            return;
        }
        monitor.update(cx, |m, cx| {
            if let Some(live) = &mut m.live {
                live.finish_control(&request, result);
                cx.notify();
            }
        });
    })
    .detach();
}

fn main() {
    let app = gpui_platform::application().with_quit_mode(QuitMode::Explicit);
    app.on_reopen(|cx| {
        if cx.has_global::<Session>() {
            open_dashboard(cx);
        }
    });
    app.run(|cx| {
        let monitor = cx.new(|_| Monitor::demo());
        let profile = ubuntu::Profile::load();
        let auto_connect = ubuntu::Profile::auto_connect();
        cx.set_global(Session {
            ubuntu: profile,
            terminal_theme: terminal_theme::Theme::default(),
            monitor: monitor.clone(),
            opening: false,
            panel_opening: false,
            connection_report: std::env::args_os()
                .skip(1)
                .any(|arg| arg == "--connection-report"),
        });
        if auto_connect {
            connect_ubuntu(cx);
        }
        proxmox::restore(&monitor, cx);
        let (sender, commands) = async_channel::unbounded();
        match StatusBar::new(sender) {
            Ok(mut bar) => {
                bar.refresh(monitor.read(cx));
                let anchor = bar.panel_anchor();
                cx.on_action(move |_: &ShowPanel, cx| {
                    let rect = anchor();
                    cx.defer(move |cx| tray_panel::toggle(rect, cx));
                });
                cx.observe(&monitor, move |model, cx| bar.refresh(model.read(cx)))
                    .detach();
            }
            Err(error) => {
                eprintln!("메뉴 막대를 표시할 수 없습니다. {error}");
                cx.set_quit_mode(QuitMode::LastWindowClosed);
            }
        }

        cx.bind_keys([
            KeyBinding::new("cmd-w", Close, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-,", Settings, None),
            KeyBinding::new("cmd-1", Show, None),
            KeyBinding::new("cmd-2", ShowPanel, None),
            // SSH 작업 공간에 포커스가 있을 때는 숫자 키를 셸 탭 전환에 사용한다.
            KeyBinding::new("cmd-1", gpui::NoAction {}, Some("SshWorkspace")),
            KeyBinding::new("cmd-2", gpui::NoAction {}, Some("SshWorkspace")),
        ]);
        // 단축키 전달 중에는 GPUI가 현재 창을 빌리고 있어 같은 창을 다시 갱신할 수 없다.
        cx.on_action(|_: &Show, cx| cx.defer(open_dashboard));
        cx.on_action(|_: &Settings, cx| cx.defer(open_settings));
        cx.on_action(|_: &Close, cx| cx.defer(|cx| run_command(Command::Close, cx)));
        cx.on_action(|_: &Quit, cx| run_command(Command::Quit, cx));
        cx.set_menus([Menu::new("Home Server").items([
            MenuItem::action("대시보드 열기", Show),
            MenuItem::action("메뉴 막대 패널 열기/닫기", ShowPanel),
            MenuItem::action("설정…", Settings),
            MenuItem::action("대시보드 닫기", Close),
            MenuItem::separator(),
            MenuItem::action("Home Server 미리보기 종료", Quit),
        ])]);

        cx.spawn(async move |cx| {
            while let Ok(command) = commands.recv().await {
                cx.update(|cx| run_command(command, cx));
            }
        })
        .detach();

        // 실측 중에는 데모 수치와 모의 알림을 갱신하지 않는다.
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                monitor.update(cx, |model, cx| {
                    model.pve_tick(cx);
                    if model.live.is_none() && !model.pve.active && !model.paused {
                        model.advance();
                        if let Some(body) = model.check_alerts() {
                            notify_resources(cx, model, body, false);
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        open_dashboard(cx);
    });
}
