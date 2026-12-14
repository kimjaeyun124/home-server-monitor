//! 명령을 운영체제에 넘기지 않는 로컬 데모 셸.
use crate::{
    lab::{Host, Lab, Operation},
    monitor::Status,
};
use gpui::ScrollHandle;
use std::collections::VecDeque;

// 출력에 프롬프트와 같은 문자열이 포함돼도 입력한 명령과 구별한다.
pub enum Line {
    Welcome,
    Command(String),
    Output(String),
    DockerHeader,
    Container {
        name: String,
        status: Status,
        port: String,
    },
}

pub struct Shell {
    pub host: u32,
    pub container: Option<String>,
    pub lines: VecDeque<Line>,
    pub history: VecDeque<String>,
    pub cursor: usize,
    pub draft: String,
    pub scroll: ScrollHandle,
}

impl Shell {
    pub fn new(host: u32, container: Option<&str>) -> Self {
        Self {
            host,
            container: container.map(str::to_owned),
            lines: VecDeque::from([Line::Welcome]),
            history: VecDeque::new(),
            cursor: 0,
            draft: String::new(),
            scroll: ScrollHandle::new(),
        }
    }
    pub fn live(&self, h: &Host) -> bool {
        self.host == h.id
            && h.running
            && self.container.as_deref().is_none_or(|n| {
                h.docker
                    && h.containers
                        .iter()
                        .any(|c| c.name == n && c.status == Status::Running)
            })
    }
    pub fn recall(&mut self, older: bool) -> String {
        self.cursor = if older {
            (self.cursor + 1).min(self.history.len())
        } else {
            self.cursor.saturating_sub(1)
        };
        self.history
            .get(self.cursor.wrapping_sub(1))
            .cloned()
            .unwrap_or_default()
    }
    pub fn write(&mut self, text: impl Into<String>) {
        self.append(text.into().lines().map(|line| Line::Output(line.into())));
    }
    fn append(&mut self, lines: impl IntoIterator<Item = Line>) {
        if matches!(self.lines.front(), Some(Line::Welcome)) {
            self.lines.pop_front();
        }
        self.lines.extend(lines);
        while self.lines.len() > 160 {
            self.lines.pop_front();
        }
        self.scroll.scroll_to_bottom();
    }
    pub fn complete(&self, h: &Host, command: &str) -> Option<String> {
        if !self.live(h) || self.container.is_some() || !h.docker {
            return None;
        }
        let (prefix, partial) = command.rsplit_once(' ')?;
        if !matches!(
            prefix,
            "docker start" | "docker stop" | "docker restart" | "docker logs"
        ) {
            return None;
        }
        let mut names = h.containers.iter().filter(|c| c.name.starts_with(partial));
        let found = names.next()?;
        if names.next().is_some() {
            return None;
        }
        Some(format!("{prefix} {}", found.name))
    }
    pub fn run<'a>(&mut self, lab: &'a Lab, command: &str) -> Option<(&'a str, Operation)> {
        let h = lab.current();
        if !self.live(h) {
            self.write("세션이 종료되었습니다.");
            return None;
        }
        let command = command.trim();
        if command.is_empty() {
            return None;
        }
        self.history.push_front(command.into());
        self.history.truncate(50);
        self.cursor = 0;
        self.append([Line::Command(command.into())]);
        let target = self.container.as_deref().unwrap_or(&h.name);
        let words: Vec<_> = command.split_whitespace().collect();
        let inside = self.container.is_some();
        let output = match words.as_slice() {
            ["clear"] => {
                self.lines.clear();
                return None;
            }
            ["help"] => {
                let mut text = "help  clear  hostname  pwd  whoami  ls  uname -a  echo  env  date  history  exit".to_string();
                if !inside {
                    text.push_str("\nuptime  free -h  df -h");
                    if h.docker {
                        text.push_str("\ndocker ps [-a]  ·  docker logs 이름  ·  docker start/stop/restart 이름");
                        text.push_str("\nTab으로 컨테이너 이름 완성 · 상태 변경 전 확인");
                    }
                }
                text
            }
            ["hostname"] => target.into(),
            ["pwd"] => if inside { "/app" } else { "/home/demo" }.into(),
            ["ls"] | ["ls", "-la"] => if inside {
                "bin    config    data    logs"
            } else {
                "backup    compose.yaml    services"
            }
            .into(),
            ["whoami"] => "demo".into(),
            ["env"] => format!("HOME=/home/demo\nHOSTNAME={target}\nHSM_DEMO=1"),
            ["date"] => {
                let t = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                format!("{:02}:{:02}:{:02} UTC", t / 3600 % 24, t / 60 % 60, t % 60)
            }
            ["uname"] | ["uname", "-a"] => format!("Linux {target} 6.8.0 x86_64 GNU/Linux"),
            ["uptime"] if !inside => "up 12 days, 2:21, 1 user".into(),
            ["free", "-h"] if !inside => format!("Mem: {} GiB total", h.ram),
            ["df", "-h"] if !inside => format!(
                "{:<20} {:>8}  {:>8}   {}\n{:<20} {:>7}G  {:>7}G   /mnt/data",
                "VOLUME",
                "USED",
                "AVAIL",
                "MOUNTED",
                h.storage,
                h.used,
                h.capacity - h.used
            ),
            ["echo", rest @ ..] => rest.join(" "),
            ["history"] => self
                .history
                .iter()
                .rev()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n"),
            ["docker", ..] if inside || !h.docker => "현재 대상에 Docker가 없습니다.".into(),
            ["docker", "ps"] | ["docker", "ps", "-a"] => {
                let rows = h
                    .containers
                    .iter()
                    .filter(|c| words.len() == 3 || c.status == Status::Running)
                    .map(|c| Line::Container {
                        name: c.name.to_string(),
                        status: c.status,
                        port: c.port.to_string(),
                    });
                self.append(std::iter::once(Line::DockerHeader).chain(rows));
                return None;
            }
            ["docker", verb, name] => match h.containers.iter().find(|c| c.name == *name) {
                Some(c) => match *verb {
                    "logs" => {
                        let mut entries = lab
                            .logs(&c.name)
                            .take(20)
                            .map(|e| format!("[{}] {}", e.age(), e.detail))
                            .collect::<Vec<_>>();
                        entries.reverse();
                        entries.push(format!(
                            "[demo] {} · {} · {}",
                            c.name,
                            c.image,
                            c.status.label()
                        ));
                        entries.join("\n")
                    }
                    "start" | "stop" | "restart" => {
                        let op = match *verb {
                            "start" => Operation::Start,
                            "stop" => Operation::Stop,
                            _ => Operation::Restart,
                        };
                        if op.available(c.status) {
                            return Some((&c.name, op));
                        }
                        "현재 상태에서 이 작업을 수행할 수 없습니다.".into()
                    }
                    _ => "지원하지 않는 Docker 명령입니다.".into(),
                },
                None => "해당 컨테이너가 없습니다.".into(),
            },
            _ => "데모에서 지원하지 않는 명령입니다. help를 입력하세요.".into(),
        };
        self.write(output);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_like_output_stays_plain_text() {
        let lab = Lab::demo();
        let mut shell = Shell::new(1, None);
        let text = format!("{} ~ % uptime", lab.current().name);
        let command = format!("echo {text}");
        shell.run(&lab, &command);
        assert_eq!(shell.lines.len(), 2);
        assert!(matches!(&shell.lines[0], Line::Command(cmd) if cmd == &command));
        assert!(matches!(&shell.lines[1], Line::Output(out) if out == &text));
    }

    #[test]
    fn docker_rows_keep_the_status_at_command_time() {
        let mut lab = Lab::demo();
        let mut shell = Shell::new(1, None);
        shell.run(&lab, "docker ps");
        assert_eq!(shell.lines.len(), lab.current().running_count() + 2);
        assert!(matches!(shell.lines[1], Line::DockerHeader));
        lab.current_mut()
            .control("postgres", Operation::Stop)
            .unwrap();
        shell.run(&lab, "docker ps -a");
        let statuses: Vec<_> = shell
            .lines
            .iter()
            .filter_map(|line| match line {
                Line::Container { name, status, port } if name == "postgres" && port == "5432" => {
                    Some(status.label())
                }
                _ => None,
            })
            .collect();
        assert_eq!(statuses, ["실행 중", "정지"]);
    }

    #[test]
    fn change_requests_require_confirmation_and_never_cross_targets() {
        let mut lab = Lab::demo();
        let mut server = Shell::new(1, None);
        let mut inside = Shell::new(1, Some("postgres"));
        let stop = "docker stop postgres";
        assert_eq!(server.run(&lab, stop), Some(("postgres", Operation::Stop)));
        assert_eq!(lab.current().running_count(), 6);
        assert_eq!(inside.run(&lab, stop), None);
        assert_eq!(server.run(&lab, "docker stop postgres ; echo stop"), None);
        lab.current_mut()
            .control("postgres", Operation::Stop)
            .unwrap();
        assert!(!inside.live(lab.current()));
        assert_eq!(server.run(&lab, stop), None);
        lab.active = 2;
        assert_eq!(server.run(&lab, stop), None);
        assert_eq!(lab.current().running_count(), 2);
    }

    #[test]
    fn completion_only_expands_one_known_target_on_a_live_host() {
        let lab = Lab::demo();
        let host = lab.current();
        let shell = Shell::new(1, None);
        assert_eq!(
            shell.complete(host, "docker logs post").as_deref(),
            Some("docker logs postgres")
        );
        assert_eq!(shell.complete(host, "docker logs p"), None);
        assert_eq!(shell.complete(host, "docker rm post"), None);
        assert_eq!(
            shell.complete(lab.host(2).unwrap(), "docker logs post"),
            None
        );
    }

    #[test]
    fn scrollback_and_history_are_bounded_across_commands() {
        let lab = Lab::demo();
        let mut s = Shell::new(1, None);
        for i in 0..100 {
            s.run(&lab, &format!("echo {i}"));
        }
        assert_eq!(s.lines.len(), 160);
        assert_eq!(s.history.len(), 50);
        assert_eq!(s.recall(true), "echo 99");
        assert_eq!(s.recall(true), "echo 98");
        assert_eq!(s.recall(false), "echo 99");
        assert_eq!(s.recall(false), "");
        s.run(&lab, "clear");
        assert!(s.lines.is_empty());
        assert_eq!(s.recall(true), "clear");
    }
}
