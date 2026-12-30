//! 기존 서비스는 Docker가 공개한 실행 정보만 조회한다. 환경 변수와 전체 라벨은 전송하지 않는다.
use super::{Destination, INVALID, Result, guest::GuestRoute, read_docker, valid_id};
use std::collections::{BTreeMap, HashSet};

// Swarm이 꺼져 있거나 이 노드가 작업자여도 로컬 컨테이너는 볼 수 있어야 한다.
const INVENTORY: &str = r#"docker_read 8 ps -a --no-trunc --format '[{{json .ID}},{{json .Names}},{{json .Image}},{{json .State}},{{json .CreatedAt}},{{json (.Label "com.docker.compose.project")}},{{json (.Label "com.docker.swarm.service.id")}},{{json (.Label "com.docker.swarm.service.name")}},{{json .Status}}]' || exit $?
printf '\036'
case "$(docker_read 4 info --format '{{.Swarm.LocalNodeState}}/{{.Swarm.ControlAvailable}}' 2>/dev/null)" in
  active/true) printf 'manager\n'; docker_read 7 service ls --format '[{{json .ID}},{{json .Name}},{{json .Image}},{{json .Replicas}}]' || printf '\036partial' ;;
  inactive/*) printf 'inactive\n' ;;
  *) printf 'partial\n' ;;
esac"#;

pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub created: String,
}

pub struct ServiceContainer {
    pub container: Container,
    pub health: Option<super::Health>,
}

#[derive(Default)]
struct ServiceMembership {
    confirmed: Vec<ServiceContainer>,
    unconfirmed: usize,
}

pub struct Service {
    pub id: String,
    pub name: String,
    pub image: String,
    pub replicas: String,
}

pub struct Task {
    pub name: String,
    pub image: String,
    pub node: String,
    pub status: String,
}

#[derive(Default)]
pub struct Catalog {
    pub compose: BTreeMap<String, Vec<Container>>,
    pub services: Vec<Service>,
    pub local: Vec<Container>,
    pub partial: bool,
    health_by_id: BTreeMap<String, super::Health>,
    service_membership: BTreeMap<String, ServiceMembership>,
}

impl Catalog {
    pub fn health(&self, id: &str) -> Option<super::Health> {
        self.health_by_id.get(id).copied()
    }

    pub fn service_containers(&self, service: &str) -> &[ServiceContainer] {
        self.service_membership
            .get(service)
            .map_or(&[], |members| members.confirmed.as_slice())
    }

    pub fn unconfirmed_service_container_count(&self, service: &str) -> usize {
        self.service_membership
            .get(service)
            .map_or(0, |members| members.unconfirmed)
    }

    pub fn service_log_target(&self, service: &str, id: &str) -> Option<super::Target> {
        if !self.services.iter().any(|s| s.id == service) {
            return None;
        }
        let item = self
            .service_containers(service)
            .iter()
            .find(|item| item.container.id == id)?;
        item.container.logs(None, item.health)
    }

    // 로그는 같은 그룹에서 확인한 전체 ID로만 연다. 교체된 동명 컨테이너는 포함하지 않는다.
    pub fn log_target(&self, project: Option<&str>, id: &str) -> Option<super::Target> {
        let items = match project {
            Some(name) => self.compose.get(name)?,
            None => &self.local,
        };
        let c = items.iter().find(|item| item.id == id)?;
        c.logs(project, self.health(&c.id))
    }
}

impl Container {
    fn logs(&self, project: Option<&str>, health: Option<super::Health>) -> Option<super::Target> {
        if !valid_id(&self.id) {
            return None;
        }
        Some(super::Target::Logs(super::Container {
            id: self.id.clone(),
            name: self.name.clone(),
            state: self.state.clone(),
            health,
            project: project.map(str::to_owned),
            image: self.image.clone(),
        }))
    }
}

fn validated_fields(line: &str) -> Result<Vec<String>> {
    let values: Vec<String> = serde_json::from_str(line).map_err(|_| INVALID)?;
    if values
        .iter()
        .any(|s| s.len() > 1024 || s.chars().any(char::is_control))
    {
        return Err(INVALID);
    }
    Ok(values)
}

fn fields<const N: usize>(line: &str) -> Result<[String; N]> {
    validated_fields(line)?.try_into().map_err(|_| INVALID)
}

fn container_fields(line: &str) -> Result<[String; 9]> {
    let mut values = validated_fields(line)?;
    // 이전 8열 응답에는 Docker 검사 결과가 없다.
    if values.len() == 8 {
        values.push(String::new());
    }
    values.try_into().map_err(|_| INVALID)
}

fn swarm_id(id: &str) -> bool {
    matches!(id.len(), 12 | 25)
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn parse(data: &[u8]) -> Result<Catalog> {
    let raw = std::str::from_utf8(data).map_err(|_| INVALID)?;
    let (local, swarm) = raw.split_once('\x1e').ok_or(INVALID)?;
    let mut result = Catalog::default();
    let mut lines = swarm.lines();
    match lines.next() {
        Some("manager") if !swarm.contains('\x1e') => {
            for line in lines {
                let [id, name, image, replicas] = fields(line)?;
                if !swarm_id(&id) || name.is_empty() || result.services.len() >= 2048 {
                    return Err(INVALID);
                }
                result.services.push(Service {
                    id,
                    name,
                    image,
                    replicas,
                });
            }
            result.services.sort_by(|a, b| a.name.cmp(&b.name));
        }
        Some("inactive") => {}
        Some("partial" | "manager") => result.partial = true,
        _ => return Err(INVALID),
    }
    let mut groups = BTreeMap::new();
    for service in &result.services {
        if groups
            .insert(&service.id[..12], (service, Vec::new()))
            .is_some()
        {
            return Err(INVALID);
        }
    }
    let mut container_ids = HashSet::new();
    for (i, line) in local.lines().enumerate() {
        let [
            id,
            name,
            image,
            state,
            created,
            project,
            service,
            swarm_name,
            status,
        ] = container_fields(line)?;
        if !valid_id(&id)
            || name.is_empty()
            || i >= 2048
            || !container_ids.insert(id.to_ascii_lowercase())
        {
            return Err(INVALID);
        }
        let health = super::Health::from_status(&state, &status);
        let container = Container {
            id,
            name,
            image,
            state,
            created,
        };
        // 서비스 행과 중복 집계하지 않고, 같은 응답 안의 ID 충돌을 모두 확인한 뒤 연결한다.
        if swarm_id(&service)
            && let Some((_, rows)) = groups.get_mut(&service[..12])
        {
            rows.push((service, swarm_name, ServiceContainer { container, health }));
            continue;
        }
        if let Some(health) = health {
            result.health_by_id.insert(container.id.clone(), health);
        }
        if !service.is_empty() || !swarm_name.is_empty() {
            result.partial = true;
            result.local.push(container);
        } else if project.is_empty() {
            result.local.push(container);
        } else {
            result.compose.entry(project).or_default().push(container);
        }
    }
    for (service, rows) in groups.into_values() {
        if rows.is_empty() {
            continue;
        }
        // 12자리 ID는 해당 접두사에 서로 다른 전체 ID가 보이지 않을 때만 신뢰한다.
        let ambiguous = rows
            .iter()
            .map(|(id, ..)| id.as_str())
            .chain([service.id.as_str()])
            .filter(|id| id.len() == 25)
            .collect::<HashSet<_>>()
            .len()
            > 1;
        let mut members = ServiceMembership::default();
        for (id, name, item) in rows {
            let both_full = service.id.len() == 25 && id.len() == 25;
            if both_full && service.id != id {
                // 전체 ID가 다르면 접두사가 겹쳐도 이 서비스의 후보가 아니다.
                continue;
            }
            if (!both_full && ambiguous) || (!name.is_empty() && name != service.name) {
                // 미확인 후보는 로그 대상에 들어가지 않도록 개수만 보관한다.
                members.unconfirmed += 1;
            } else {
                members.confirmed.push(item);
            }
        }
        result
            .service_membership
            .insert(service.id.clone(), members);
    }
    Ok(result)
}

pub fn list(route: GuestRoute) -> Result<Catalog> {
    parse(&read_docker(&Destination::Guest(route), INVENTORY)?)
}

fn task_command(id: &str) -> Result<String> {
    if !swarm_id(id) {
        return Err(INVALID);
    }
    // service ls는 축약 ID를 반환한다. 이름으로 해석되거나 사라진 서비스는 제외한다.
    Ok(r#"full=$(docker_read 5 service inspect --format '{{.ID}}' SERVICE_ID) || {
    case $? in 80) exit 80 ;; 81) exit 81 ;; *) exit 77 ;; esac
}
case "$full" in SERVICE_ID*) ;; *) exit 77 ;; esac
case "$full" in *[!a-z0-9]*) exit 77 ;; esac
test "${#full}" -eq 25 || exit 77
docker_read 10 service ps --no-trunc --format '[{{json .Name}},{{json .Image}},{{json .Node}},{{json .CurrentState}}]' "$full""#.replace("SERVICE_ID", id))
}

fn parse_tasks(data: &[u8]) -> Result<Vec<Task>> {
    std::str::from_utf8(data)
        .map_err(|_| INVALID)?
        .lines()
        .take(20)
        .map(|line| {
            let [name, image, node, status] = fields(line)?;
            Ok(Task {
                name,
                image,
                node,
                status,
            })
        })
        .collect()
}

pub fn tasks(route: GuestRoute, id: &str) -> Result<Vec<Task>> {
    parse_tasks(&read_docker(
        &Destination::Guest(route),
        &task_command(id)?,
    )?)
}

#[cfg(test)]
mod tests {
    use super::super::{Health, Target};
    use super::*;

    impl Catalog {
        pub(crate) fn from_test_snapshot(data: &[u8]) -> Self {
            parse(data).unwrap()
        }
    }

    fn container(n: char, project: &str, swarm: &str) -> String {
        let id = n.to_string().repeat(64);
        format!(r#"["{id}","web-{n}","demo","running","now","{project}","{swarm}",""]"#)
    }

    fn with_status(row: String, status: &str) -> String {
        let mut fields: Vec<String> = serde_json::from_str(&row).unwrap();
        fields.push(status.into());
        serde_json::to_string(&fields).unwrap()
    }

    #[test]
    fn health_follows_the_full_id_into_logs_for_mixed_row_formats() {
        assert!(INVENTORY.contains("{{json .Status}}]"));
        let a = "a".repeat(64);
        let b = "a".repeat(63) + "b";
        let rows = [
            with_status(container('a', "web", ""), "Up 1 hour (healthy)"),
            with_status(
                container('a', "", "").replace(&a, &b),
                "Up 1 hour (unhealthy)",
            ),
            with_status(container('c', "", ""), "Up 5 seconds (health: starting)"),
            container('d', "", ""),
        ]
        .join("\n");
        let catalog = parse(format!("{rows}\n\x1einactive").as_bytes()).unwrap();
        assert_eq!(catalog.health(&a[..12]), None);
        for (project, id, expected) in [
            (Some("web"), a, Some(Health::Healthy)),
            (None, b, Some(Health::Unhealthy)),
            (None, "c".repeat(64), Some(Health::Starting)),
            (None, "d".repeat(64), None),
        ] {
            assert_eq!(catalog.health(&id), expected);
            let Some(Target::Logs(target)) = catalog.log_target(project, &id) else {
                panic!("로그 대상을 찾을 수 없습니다");
            };
            assert_eq!(target.id, id);
            assert_eq!(target.health, expected);
        }
    }

    #[test]
    fn excludes_stopped_ambiguous_and_deduplicated_swarm_health() {
        let sid = "s".repeat(25);
        let rows = [
            with_status(
                container('a', "", "").replace("running", "exited"),
                "Up 1 hour (healthy)",
            ),
            with_status(container('b', "", ""), "Up 1 hour (healthy) (unhealthy)"),
            with_status(container('c', "", &sid), "Up 1 hour (unhealthy)"),
        ]
        .join("\n");
        let data = format!(
            "{rows}\n\x1emanager\n[\"{}\",\"site\",\"demo\",\"1/1\"]",
            &sid[..12]
        );
        let catalog = parse(data.as_bytes()).unwrap();
        assert_eq!(catalog.local.len(), 2);
        for id in ["a", "b", "c"] {
            assert_eq!(catalog.health(&id.repeat(64)), None);
        }
    }

    #[test]
    fn service_prefixes_must_be_unambiguous_unless_both_ids_are_complete() {
        let full = "s".repeat(25);
        let short = &full[..12];
        let other = format!("{}x", &full[..24]);
        let rows = [
            container('a', "", &full),
            container('b', "", &other),
            container('c', "", short),
        ];
        let snapshot = |service: &str, rows: &[String]| {
            let newline = if rows.is_empty() { "" } else { "\n" };
            let data = format!(
                "{}{newline}\x1emanager\n[\"{service}\",\"web\",\"demo\",\"1/1\"]",
                rows.join("\n")
            );
            Catalog::from_test_snapshot(data.as_bytes())
        };
        let empty = snapshot(short, &[]);
        assert!(empty.service_containers(short).is_empty());
        assert_eq!(empty.unconfirmed_service_container_count(short), 0);
        for service in [short, full.as_str()] {
            // 8열 응답의 축약 라벨도 충돌이 없으면 같은 서비스의 컨테이너로 인정한다.
            let confirmed = snapshot(service, &rows[2..]);
            assert_eq!(confirmed.service_containers(service).len(), 1);
            assert_eq!(confirmed.unconfirmed_service_container_count(service), 0);
        }
        let ambiguous = snapshot(short, &rows);
        assert!(ambiguous.service_containers(short).is_empty());
        assert_eq!(ambiguous.unconfirmed_service_container_count(short), 3);
        assert!(ambiguous.local.is_empty() && !ambiguous.partial);
        for id in ["a", "b", "c"] {
            let id = id.repeat(64);
            assert!(ambiguous.service_log_target(short, &id).is_none());
            assert!(ambiguous.log_target(None, &id).is_none());
        }
        let foreign = snapshot(&full, &rows[1..2]);
        assert!(foreign.service_containers(&full).is_empty());
        assert_eq!(foreign.unconfirmed_service_container_count(&full), 0);
        let exact = snapshot(&full, &rows);
        assert_eq!(exact.service_containers(&full).len(), 1);
        assert_eq!(exact.unconfirmed_service_container_count(&full), 1);
        assert_eq!(
            exact.service_containers(&full)[0].container.id,
            "a".repeat(64)
        );
        assert!(exact.service_log_target(&full, &"a".repeat(64)).is_some());
        assert!(exact.service_log_target(&full, &"b".repeat(64)).is_none());
        assert!(exact.service_log_target(&full, &"c".repeat(64)).is_none());
        assert!(exact.service_log_target(short, &"a".repeat(64)).is_none());
        let duplicate = format!(
            "\x1emanager\n[\"{full}\",\"web\",\"demo\",\"1/1\"]\n[\"{other}\",\"db\",\"demo\",\"1/1\"]"
        );
        assert!(parse(duplicate.as_bytes()).is_err());
    }

    #[test]
    fn same_name_never_substitutes_for_current_service_and_full_container_ids() {
        let old = "a".repeat(64);
        let new = format!("{}b", &old[..63]);
        let snapshot = |id: &str, service: &str, name: &str| {
            let data = format!(
                "[\"{id}\",\"web.1\",\"demo\",\"running\",\"now\",\"\",\"{service}\",\"{name}\"]\n\
                 \x1emanager\n[\"aaaaaaaaaaaa\",\"web\",\"demo\",\"1/1\"]\n[\"bbbbbbbbbbbb\",\"db\",\"demo\",\"1/1\"]"
            );
            Catalog::from_test_snapshot(data.as_bytes())
        };
        let web = "aaaaaaaaaaaa";
        let db = "bbbbbbbbbbbb";
        let current = snapshot(&new, web, "web");
        assert!(current.service_log_target(web, &new).is_some());
        for id in [&old[..], &new[..12], "web.1"] {
            assert!(current.service_log_target(web, id).is_none());
        }
        assert!(current.service_log_target(db, &new).is_none());
        for (service, name, unconfirmed) in [
            (db, "db", 0),
            (web, "db", 1),
            ("", "web", 0),
            ("aaaaaaaaaaa!", "web", 0),
        ] {
            let catalog = snapshot(&old, service, name);
            assert!(catalog.service_containers(web).is_empty());
            assert_eq!(
                catalog.unconfirmed_service_container_count(web),
                unconfirmed
            );
            assert!(catalog.service_log_target(web, &old).is_none());
        }
    }

    #[test]
    fn service_logs_use_current_state_and_health_without_exposing_a_local_log_target() {
        let full = "s".repeat(25);
        let short = &full[..12];
        let rows = [
            with_status(container('a', "", &full), "Up 1 hour (unhealthy)"),
            with_status(
                container('b', "", &full).replace("running", "exited"),
                "Up 1 hour (healthy)",
            ),
        ]
        .join("\n");
        let data = format!("{rows}\n\x1emanager\n[\"{short}\",\"web\",\"demo\",\"4/4\"]");
        let catalog = Catalog::from_test_snapshot(data.as_bytes());
        let items = catalog.service_containers(short);
        assert_eq!(items.len(), 2);
        for (item, health, suffix) in [
            (&items[0], Some(Health::Unhealthy), "--tail 100 --follow"),
            (&items[1], None, "--tail 100"),
        ] {
            let id = &item.container.id;
            assert_eq!(item.health, health);
            assert!(catalog.log_target(None, id).is_none());
            let target = catalog.service_log_target(short, id).unwrap();
            assert!(target.read_only());
            assert!(
                target
                    .command()
                    .unwrap()
                    .ends_with(&format!("{suffix} {id}"))
            );
            assert!(matches!(target, Target::Logs(c) if c.health == health && c.project.is_none()));
        }
    }

    #[test]
    fn rejects_invalid_status_fields_and_duplicate_container_ids() {
        let row = with_status(container('a', "web", ""), "Up 1 hour (healthy)");
        for invalid in [
            with_status(row.clone(), "extra"),
            with_status(container('b', "", ""), "Up 1 hour\n(healthy)"),
            with_status(container('b', "", ""), &"x".repeat(1025)),
            format!("{row}\n{}", container('a', "", "")),
            format!("{row}\n{}", container('A', "", "")),
        ] {
            assert!(parse(format!("{invalid}\n\x1einactive").as_bytes()).is_err());
        }
    }

    #[test]
    fn keeps_compose_members_and_only_deduplicates_visible_swarm_tasks() {
        let sid = "a".repeat(25);
        let rows = [
            container('a', "one", ""),
            container('b', "one", ""),
            container('c', "", &sid),
            container('d', "", ""),
        ]
        .join("\n");
        let short = &sid[..12];
        let data = format!("{rows}\n\x1emanager\n[\"{short}\",\"site\",\"nginx\",\"1/2\"]\n");
        let c = parse(data.as_bytes()).unwrap();
        assert_eq!(c.compose["one"].len(), 2);
        assert_eq!(c.services[0].replicas, "1/2");
        assert_eq!(c.local.len(), 1);
        assert_eq!(c.local[0].name, "web-d");
        assert!(!c.partial);
        for status in ["partial\n", "manager\nmalformed\x1epartial"] {
            let c = parse(format!("{rows}\n\x1e{status}").as_bytes()).unwrap();
            assert!(c.partial);
            assert_eq!(c.local.len(), 2);
            assert!(c.services.is_empty());
        }
    }

    #[test]
    fn rejects_malformed_identity_and_distinguishes_empty_catalog() {
        let empty = parse(b"\x1einactive\n").unwrap();
        assert!(empty.local.is_empty() && empty.compose.is_empty() && !empty.partial);
        for invalid in [
            "",
            "[]\n\x1einactive",
            "\x1emanager\n[\"bad\", \"web\", \"img\", \"1/1\"]",
        ] {
            assert!(parse(invalid.as_bytes()).is_err());
        }
        let escaped = container('a', "x\\nnew", "");
        assert!(parse(format!("{escaped}\n\x1einactive").as_bytes()).is_err());
    }

    #[test]
    fn logs_keep_the_exact_group_and_identity_even_when_names_repeat() {
        let one = container('a', "web", "");
        let local = container('b', "", "")
            .replace("web-b", "web-a")
            .replace("running", "exited");
        let data = format!("{one}\n{local}\n\x1einactive\n");
        let mut list = parse(data.as_bytes()).unwrap();
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let running = list.log_target(Some("web"), &a).unwrap();
        assert!(running.read_only());
        assert!(
            running
                .command()
                .unwrap()
                .ends_with(&format!("--follow {a}"))
        );
        let stopped = list.log_target(None, &b).unwrap();
        assert!(stopped.read_only());
        assert!(
            stopped
                .command()
                .unwrap()
                .ends_with(&format!("--tail 100 {b}"))
        );
        assert!(list.log_target(None, &a).is_none());
        assert!(list.log_target(Some("web"), &b).is_none());
        assert!(list.log_target(Some("new"), &a).is_none());
        assert!(list.log_target(Some("web"), &a[..12]).is_none());
        list.compose.get_mut("web").unwrap()[0].id = "c".repeat(64);
        assert!(list.log_target(Some("web"), &a).is_none());
    }

    #[test]
    fn task_history_checks_swarm_id_and_limits_the_output() {
        for id in [
            "",
            "short",
            "aaaaaaaaaaaaaaaaaaaaaaaa;",
            "aaaaaaaaaaaaaaaaaaaaaaaaA",
        ] {
            assert!(task_command(id).is_err());
        }
        let valid = "a".repeat(25);
        assert!(task_command(&valid[..12]).is_ok());
        let cmd = task_command(&valid).unwrap();
        assert!(cmd.contains("service inspect"));
        assert!(cmd.contains("service ps"));
        assert!(!INVENTORY.contains("service ls --no-trunc"));
        assert!(!cmd.contains("SERVICE_ID"));
        let history = "[\"app.1\",\"image\",\"node\",\"Running 1 hour ago\"]\n".repeat(30);
        assert_eq!(parse_tasks(history.as_bytes()).unwrap().len(), 20);
        assert!(parse_tasks(b"[]").is_err());
    }
}
