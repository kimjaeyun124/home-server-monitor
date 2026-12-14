use crate::monitor::{CONTAINERS, DISKS, Monitor, RAM_GIB, Status, running_count};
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
    Pause,
    Quit,
}

pub struct StatusBar {
    tray: TrayIcon,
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
        menu.append(&label("G10   ·   데모"))?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&cpu)?;
        menu.append(&memory)?;
        menu.append(&traffic)?;
        for disk in DISKS {
            menu.append(&label(&format!(
                "{}   {:.0}%",
                disk.name,
                disk.used as f32 * 100.0 / disk.total as f32
            )))?;
        }
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&label(&format!(
            "Docker   {}개 중 {}개 실행 중",
            CONTAINERS.len(),
            running_count()
        )))?;
        for item in CONTAINERS.iter().filter(|c| c.status != Status::Running) {
            menu.append(&label(&format!(
                "   {}    {}",
                item.name,
                item.status.label()
            )))?;
        }
        menu.append(&PredefinedMenuItem::separator())?;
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
            .with_tooltip("G10 데모 · 클릭하여 사용량 보기 · 우클릭으로 메뉴 열기")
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
                "close" => Command::Close,
                "pause" => Command::Pause,
                "quit" => Command::Quit,
                _ => return,
            };
            let _ = sender.try_send(command);
        }));
        Ok(Self {
            tray,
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

    pub fn refresh(&mut self, monitor: &Monitor) {
        let s = monitor.current();
        // AppKit의 상태 막대 제목 변경이 비싸다. 메뉴 안의 수치는 매 표본마다 유지한다.
        if self.paused != monitor.paused || s.second >= self.next_title {
            let prefix = if monitor.paused { "Ⅱ " } else { "" };
            let title = format!(
                "데모 {prefix}{:.0}% · {:.0}° · {:.0}%",
                s.cpu,
                s.temperature,
                s.ram_percent()
            );
            if title != self.last_title {
                self.tray.set_title(Some(&title));
                self.last_title = title;
            }
            self.next_title = s.second + 5;
        }
        if self.paused != monitor.paused {
            self.paused = monitor.paused;
            self.pause.set_text(if monitor.paused {
                "갱신 재개"
            } else {
                "갱신 일시 정지"
            });
        }
        self.cpu.set_text(format!(
            "CPU   {:.1}%     온도   {:.0}°C",
            s.cpu, s.temperature
        ));
        self.memory
            .set_text(format!("메모리   {:.1} / {RAM_GIB:.0} GB", s.ram));
        self.traffic
            .set_text(format!("네트워크   ↓ {:.1}   ↑ {:.1} MB/s", s.rx, s.tx));
    }
}
