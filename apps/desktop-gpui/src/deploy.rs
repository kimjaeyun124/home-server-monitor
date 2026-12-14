//! 배포는 현재 데모 호스트의 Docker 목록에만 반영한다. 저장소 조회나 셸 실행은 없다.
use crate::{
    lab::{Host, PVE, Result},
    monitor::{Container, Status},
};

pub const ENVIRONMENTS: [&str; 3] = ["운영", "스테이징", "개발"];
pub const DATABASES: [&str; 4] = ["postgres:16", "mysql:8.4", "redis:7-alpine", "mongo:7"];
const HISTORY: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Image,
    Git,
    Compose,
    Database,
}

impl Source {
    pub fn title(self) -> &'static str {
        match self {
            Self::Image => "Docker 이미지",
            Self::Git => "Git 저장소",
            Self::Compose => "Docker Compose",
            Self::Database => "데이터베이스",
        }
    }

    pub fn repository(self) -> bool {
        matches!(self, Self::Git | Self::Compose)
    }
}

#[derive(Clone)]
pub struct Config {
    pub source: Source,
    pub origin: String,
    pub branch: String,
    pub file: String,
    pub environment: &'static str,
    pub port: String,
    pub domain: String,
    pub https: bool,
    pub variables: String,
}

impl Config {
    pub fn example(source: Source) -> Self {
        let (origin, file, port) = match source {
            Source::Image => ("nginx:alpine", "", "8080"),
            Source::Git => (
                "https://git.example.test/team/web.git",
                "Dockerfile",
                "3000",
            ),
            Source::Compose => (
                "https://git.example.test/team/stack.git",
                "compose.yaml",
                "8088",
            ),
            Source::Database => (DATABASES[0], "", ""),
        };
        Self {
            source,
            origin: origin.into(),
            branch: if source.repository() { "main" } else { "" }.into(),
            file: file.into(),
            environment: ENVIRONMENTS[0],
            port: port.into(),
            domain: String::new(),
            https: false,
            variables: String::new(),
        }
    }

    pub fn route(&self) -> String {
        if self.domain.is_empty() {
            return "도메인 없음".into();
        }
        let scheme = if self.https { "https" } else { "http" };
        format!("{scheme}://{}", self.domain)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.variables
            .split(';')
            .filter_map(|s| s.trim().split_once('=').map(|(key, _)| key))
    }

    fn validate(&mut self) -> Result<()> {
        if !ENVIRONMENTS.contains(&self.environment) {
            return Err("배포 환경을 선택하세요.");
        }
        if self.source.repository() {
            let valid = url::Url::parse(&self.origin).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && !url.path().trim_matches('/').is_empty()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none()
                    && url.query().is_none()
            });
            if !valid || self.origin.chars().any(char::is_whitespace) {
                return Err("인증 정보가 없는 HTTPS 저장소 주소를 입력하세요.");
            }
            for path in [&self.branch, &self.file] {
                if path.len() > 128
                    || path.split('/').any(|part| matches!(part, "" | "." | ".."))
                    || !path
                        .chars()
                        .all(|c| c.is_alphanumeric() || "-_./".contains(c))
                {
                    return Err("브랜치와 저장소 내 파일의 상대 경로를 확인하세요.");
                }
            }
        } else if self.source == Source::Database {
            if !DATABASES.contains(&self.origin.as_str()) || !self.domain.is_empty() {
                return Err("데이터베이스 종류를 확인하세요. 웹 도메인은 사용할 수 없습니다.");
            }
        } else if self.origin.is_empty()
            || self.origin.len() > 200
            || !self.origin.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !self
                .origin
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:/".contains(&b))
            || self.origin.contains("//")
            || self.origin.ends_with([':', '/'])
        {
            return Err("이미지 이름과 태그를 확인하세요. 예) nginx:alpine");
        }
        if !self.port.is_empty() {
            let mut ports = Vec::new();
            for raw in self.port.split(',') {
                let port = raw
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or("게시 포트는 1~65535의 숫자로 입력하세요.")?
                    .to_string();
                if ports.len() >= 2 || ports.contains(&port) {
                    return Err("서로 다른 포트를 최대 두 개까지 입력하세요.");
                }
                ports.push(port);
            }
            self.port = ports.join(", ");
        }
        self.domain.make_ascii_lowercase();
        if !self.domain.is_empty()
            && (self.port.is_empty()
                || self.domain.len() > 253
                || !self.domain.contains('.')
                || self.domain.split('.').any(|part| {
                    part.is_empty()
                        || part.len() > 63
                        || part.starts_with('-')
                        || part.ends_with('-')
                        || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return Err("도메인을 연결하려면 호스트 이름과 게시 포트를 확인하세요.");
        }
        if self.https && self.domain.is_empty() {
            return Err("HTTPS에 사용할 도메인을 입력하세요.");
        }
        let mut keys = Vec::new();
        for pair in self
            .variables
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let Some((key, _)) = pair.split_once('=') else {
                return Err("환경 변수는 KEY=value 형식으로 입력하세요.");
            };
            if key.is_empty()
                || key.starts_with(|c: char| c.is_ascii_digit())
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || keys.contains(&key)
            {
                return Err("환경 변수 이름이 잘못되었거나 중복됩니다.");
            }
            keys.push(key);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Revision {
    pub number: u32,
    pub created: std::time::Instant,
    pub config: Config,
    pub rollback: Option<u32>,
}

#[derive(Clone)]
pub struct Deployment {
    pub project: String,
    pub history: Vec<Revision>,
}

impl Deployment {
    fn existing(project: &str, c: &Container) -> Self {
        let source = if DATABASES.contains(&c.image.as_ref()) {
            Source::Database
        } else {
            Source::Image
        };
        let mut config = Config::example(source);
        config.origin = c.image.to_string();
        config.port = if c.port == "—" {
            String::new()
        } else {
            c.port.to_string()
        };
        Self {
            project: project.into(),
            history: vec![Revision {
                number: 1,
                created: std::time::Instant::now(),
                config,
                rollback: None,
            }],
        }
    }

    pub fn current(&self) -> &Revision {
        &self.history[0]
    }
}

fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
}

impl Host {
    pub fn can_deploy(&self) -> bool {
        self.kind != PVE && self.running && self.docker
    }

    fn check_target(&self) -> Result<()> {
        self.can_deploy()
            .then_some(())
            .ok_or("Docker가 설치된 실행 중인 게스트나 일반 서버를 선택하세요.")
    }

    pub fn project(&mut self, old: Option<&str>, name: &str) -> Result<()> {
        self.check_target()?;
        if name.is_empty()
            || name.chars().count() > 32
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || " -_.".contains(c))
        {
            return Err(
                "프로젝트 이름은 문자, 숫자, 공백, 점, 하이픈, 밑줄로 1~32자까지 입력하세요.",
            );
        }
        if self
            .projects
            .iter()
            .any(|p| Some(p.as_str()) != old && p.eq_ignore_ascii_case(name))
        {
            return Err("같은 이름의 프로젝트가 있습니다.");
        }
        if let Some(old) = old {
            let project = self
                .projects
                .iter_mut()
                .find(|p| **p == old)
                .ok_or("프로젝트가 없습니다.")?;
            *project = name.into();
            for d in self
                .containers
                .iter_mut()
                .filter_map(|c| c.deployment.as_mut())
            {
                if d.project == old {
                    d.project = name.into();
                }
            }
        } else {
            if self.projects.len() >= 32 {
                return Err("서버당 프로젝트는 최대 32개입니다.");
            }
            self.projects.push(name.into());
        }
        Ok(())
    }

    pub fn remove_project(&mut self, name: &str) -> Result<()> {
        self.check_target()?;
        if self
            .containers
            .iter()
            .any(|c| c.deployment.as_ref().is_some_and(|d| d.project == name))
        {
            return Err("서비스가 있는 프로젝트입니다. 먼저 서비스를 삭제하세요.");
        }
        let i = self
            .projects
            .iter()
            .position(|p| p == name)
            .ok_or("프로젝트가 없습니다.")?;
        self.projects.remove(i);
        Ok(())
    }

    pub fn service(&self, name: &str) -> Result<&Deployment> {
        self.containers
            .iter()
            .find(|c| c.name == name)
            .and_then(|c| c.deployment.as_deref())
            .ok_or("서비스가 없습니다.")
    }

    pub fn publish(&mut self, project: &str, name: &str, request: Release) -> Result<u32> {
        self.check_target()?;
        if !self.projects.iter().any(|p| p == project) {
            return Err("프로젝트를 다시 선택하세요.");
        }
        let index = self.containers.iter().position(|c| c.name == name);
        let (mut config, number, rollback) = match request {
            Release::New(cfg) => {
                if !valid_name(name) {
                    return Err(
                        "서비스 이름은 영문 소문자나 숫자로 시작하고 하이픈과 밑줄을 포함해 32자까지 가능합니다.",
                    );
                }
                if index.is_some() {
                    return Err("이 대상에 같은 이름의 컨테이너가 있습니다.");
                }
                if self.containers.len() >= 64 {
                    return Err("대상당 컨테이너는 최대 64개입니다.");
                }
                (cfg, 1, None)
            }
            other => {
                let d = self.service(name)?;
                if d.project != project {
                    return Err("서비스가 속한 프로젝트를 확인하세요.");
                }
                let next = d.current().number + 1;
                match other {
                    Release::Edit(cfg) => (cfg, next, None),
                    Release::Redeploy => (d.current().config.clone(), next, None),
                    Release::Rollback(n) => {
                        let revision = d
                            .history
                            .iter()
                            .skip(1)
                            .find(|r| r.number == n)
                            .ok_or("되돌릴 버전을 다시 선택하세요.")?;
                        (revision.config.clone(), next, Some(n))
                    }
                    Release::New(_) => unreachable!(),
                }
            }
        };
        config.validate()?;
        // 롤백도 새 배포와 같은 검사를 통과해야 현재 서비스가 유지된다.
        for other in self.containers.iter().filter(|c| c.name != name) {
            if !config.port.is_empty()
                && other
                    .port
                    .split(',')
                    .any(|p| config.port.split(',').any(|new| p.trim() == new.trim()))
            {
                return Err("같은 서버에서 이미 사용하는 게시 포트입니다.");
            }
            if !config.domain.is_empty()
                && other
                    .deployment
                    .as_ref()
                    .is_some_and(|d| d.current().config.domain == config.domain)
            {
                return Err("같은 서버에서 이미 사용하는 도메인입니다.");
            }
        }
        let image = if config.source.repository() {
            format!("local/{name}:v{number}")
        } else {
            config.origin.clone()
        };
        let port = if config.port.is_empty() {
            "—".to_owned()
        } else {
            config.port.clone()
        };
        let revision = Revision {
            created: std::time::Instant::now(),
            number,
            config,
            rollback,
        };
        if let Some(i) = index {
            let c = &mut self.containers[i];
            let d = c.deployment.as_mut().ok_or("서비스가 없습니다.")?;
            d.history.insert(0, revision);
            d.history.truncate(HISTORY);
            c.image = image.into();
            c.port = port.into();
            c.status = Status::Running;
        } else {
            self.containers.push(Container {
                name: name.to_owned().into(),
                image: image.into(),
                port: port.into(),
                deployment: Some(Box::new(Deployment {
                    project: project.into(),
                    history: vec![revision],
                })),
                status: Status::Running,
                memory_mib: 96,
                share: 0.7,
            });
        }
        Ok(number)
    }

    pub(super) fn seed_services(&mut self) {
        let project = match self.id {
            101 => "home",
            102 => "immich",
            103 => "media",
            _ => return,
        };
        self.projects.push(project.into());
        for c in &mut self.containers {
            let mut d = Deployment::existing(project, c);
            if c.name == "immich-server" {
                let cfg = &mut d.history[0].config;
                cfg.domain = "photos.example.test".into();
                cfg.https = true;
                cfg.variables = "TZ=Asia/Seoul".into();
            }
            c.deployment = Some(Box::new(d));
        }
    }

    pub fn attach(&mut self, project: &str, name: &str) -> Result<()> {
        self.check_target()?;
        if !self.projects.iter().any(|p| p == project) {
            return Err("프로젝트를 다시 선택하세요.");
        }
        let c = self
            .containers
            .iter_mut()
            .find(|c| c.name == name)
            .ok_or("컨테이너가 없습니다.")?;
        if c.deployment.is_some() {
            return Err("이미 연결된 서비스입니다.");
        }
        c.deployment = Some(Box::new(Deployment::existing(project, c)));
        Ok(())
    }
}

pub enum Release {
    New(Config),
    Edit(Config),
    Redeploy,
    Rollback(u32),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab::{Lab, Operation};
    use crate::shell::Shell;

    #[test]
    fn proxmox_nodes_and_unavailable_guests_reject_deployment() {
        let mut lab = Lab::demo();
        let node = lab.get_mut(3).unwrap();
        node.docker = true;
        assert!(node.project(None, "oops").is_err());
        lab.change_state(101, Operation::Stop).unwrap();
        let vm = lab.get_mut(101).unwrap();
        assert!(
            vm.publish("home", "homeassistant", Release::Redeploy)
                .is_err()
        );
        vm.running = true;
        vm.docker = false;
        assert!(
            vm.publish("home", "homeassistant", Release::Redeploy)
                .is_err()
        );
        assert_eq!(vm.service("homeassistant").unwrap().history.len(), 1);
    }

    #[test]
    fn same_name_and_port_on_different_guests_are_independent() {
        let mut lab = Lab::demo();
        for (id, project) in [(101, "home"), (103, "media")] {
            let host = lab.get_mut(id).unwrap();
            host.publish(project, "web", Release::New(Config::example(Source::Image)))
                .unwrap();
        }
        let shell = Shell::new(101, Some("web"));
        assert!(shell.live(lab.host(101).unwrap()));
        assert!(!shell.live(lab.host(103).unwrap()));
        lab.get_mut(103)
            .unwrap()
            .control("web", Operation::Stop)
            .unwrap();
        assert!(shell.live(lab.host(101).unwrap()));
        assert!(
            lab.get_mut(101)
                .unwrap()
                .publish("media", "web", Release::Redeploy)
                .is_err()
        );
        assert_eq!(
            lab.host(101).unwrap().service("web").unwrap().history.len(),
            1
        );
    }

    #[test]
    fn attach_preserves_state_and_obeys_cleanup_policy() {
        let mut lab = Lab::demo();
        let h = lab.current_mut();
        h.project(None, "local").unwrap();
        h.attach("local", "nginx").unwrap();
        h.attach("local", "backup-cron").unwrap();
        assert_eq!(h.containers.len(), 8);
        assert_eq!(h.running_count(), 6);
        assert!(h.attach("local", "nginx").is_err());
        h.project(Some("local"), "new").unwrap();
        assert!(h.remove_project("new").is_err());
        h.publish("new", "nginx", Release::Redeploy).unwrap();
        assert_eq!(h.service("nginx").unwrap().current().config.port, "80, 443");
        assert!(h.control("backup-cron", Operation::Delete).is_err());
        h.cleanup = true;
        h.control("backup-cron", Operation::Delete).unwrap();
        assert!(h.service("backup-cron").is_err());
    }

    #[test]
    fn rejected_settings_leave_docker_and_history_unchanged() {
        let mut lab = Lab::demo();
        let vm = lab.get_mut(102).unwrap();
        let mut git = Config::example(Source::Git);
        git.origin = "https://user:demo@git.example.test/org/app".into();
        let mut compose = Config::example(Source::Compose);
        compose.file = "../stack.yml".into();
        let mut vars = Config::example(Source::Image);
        vars.variables = "TZ=demo; TZ=other".into();
        let mut ports = Config::example(Source::Image);
        ports.port = "3333, 05432".into();
        let mut domain = Config::example(Source::Image);
        domain.domain = "PHOTOS.EXAMPLE.TEST".into();
        for cfg in [git, compose, vars, ports, domain] {
            assert!(vm.publish("immich", "extra", Release::New(cfg)).is_err());
        }
        assert_eq!(vm.containers.len(), 3);
        assert_eq!(vm.service("immich-server").unwrap().history.len(), 1);
    }

    #[test]
    fn rollback_rechecks_ports_before_creating_a_new_revision() {
        let mut lab = Lab::demo();
        let vm = lab.get_mut(102).unwrap();
        let mut config = Config::example(Source::Git);
        config.domain = "app.example.test".into();
        config.https = true;
        config.variables = "A=1; TZ=Asia/Seoul".into();
        vm.publish("immich", "site", Release::New(config.clone()))
            .unwrap();
        config.port = "3001".into();
        config.branch = "dev".into();
        config.variables.clear();
        vm.publish("immich", "site", Release::Edit(config)).unwrap();
        let mut other = Config::example(Source::Database);
        other.port = "3000".into();
        vm.publish("immich", "store", Release::New(other)).unwrap();
        assert!(vm.publish("immich", "site", Release::Rollback(1)).is_err());
        assert_eq!(vm.service("site").unwrap().current().number, 2);
        vm.publish(
            "immich",
            "store",
            Release::Edit(Config::example(Source::Database)),
        )
        .unwrap();
        assert_eq!(vm.publish("immich", "site", Release::Rollback(1)), Ok(3));
        let current = vm.service("site").unwrap().current();
        assert_eq!(current.rollback, Some(1));
        assert_eq!(current.config.branch, "main");
        assert_eq!(current.config.keys().collect::<Vec<_>>(), ["A", "TZ"]);
        assert_eq!(current.config.route(), "https://app.example.test");
        let c = vm.containers.iter().find(|c| c.name == "site").unwrap();
        assert_eq!(c.port, "3000");
        assert_eq!(c.image, "local/site:v3");
    }

    #[test]
    fn deployment_history_is_bounded_and_does_not_create_vm_snapshots() {
        let mut lab = Lab::demo();
        let snapshots = lab.copies.len();
        let host = lab.get_mut(103).unwrap();
        for _ in 0..12 {
            host.publish("media", "jellyfin", Release::Redeploy)
                .unwrap();
        }
        assert_eq!(host.service("jellyfin").unwrap().history.len(), 10);
        assert!(
            host.publish("media", "jellyfin", Release::Rollback(1))
                .is_err()
        );
        assert_eq!(lab.copies.len(), snapshots);
    }
}
