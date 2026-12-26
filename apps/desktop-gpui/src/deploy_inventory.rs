//! 기존 서비스는 Docker가 공개한 실행 정보만 조회한다. 환경 변수와 전체 라벨은 전송하지 않는다.
use super::{Destination, INVALID, Result, guest::GuestRoute, run_query, valid_id};
use std::collections::{BTreeMap, HashSet};

// Swarm이 꺼져 있거나 이 노드가 작업자여도 로컬 컨테이너는 볼 수 있어야 한다.
const INVENTORY: &str = r#"command -v docker >/dev/null 2>&1 || exit 78
timeout 8 docker ps -a --no-trunc --format '[{{json .ID}},{{json .Names}},{{json .Image}},{{json .State}},{{json .CreatedAt}},{{json (.Label "com.docker.compose.project")}},{{json (.Label "com.docker.swarm.service.id")}},{{json (.Label "com.docker.swarm.service.name")}}]' || exit 1
printf '\036'
case "$(timeout 4 docker info --format '{{.Swarm.LocalNodeState}}/{{.Swarm.ControlAvailable}}' 2>/dev/null)" in
  active/true) printf 'manager\n'; timeout 7 docker service ls --format '[{{json .ID}},{{json .Name}},{{json .Image}},{{json .Replicas}}]' || printf '\036partial' ;;
  inactive/*) printf 'inactive\n' ;;
  *) printf 'partial\n' ;;
esac"#;

pub struct Container {
    pub name: String,
    pub image: String,
    pub state: String,
    pub created: String,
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
}

fn fields<const N: usize>(line: &str) -> Result<[String; N]> {
    let values: Vec<String> = serde_json::from_str(line).map_err(|_| INVALID)?;
    if values
        .iter()
        .any(|s| s.len() > 1024 || s.chars().any(char::is_control))
    {
        return Err(INVALID);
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
    let mut ids = HashSet::new();
    let mut lines = swarm.lines();
    match lines.next() {
        Some("manager") if !swarm.contains('\x1e') => {
            for line in lines {
                let [id, name, image, replicas] = fields(line)?;
                if !swarm_id(&id)
                    || !ids.insert(id[..12].to_owned())
                    || name.is_empty()
                    || ids.len() > 2048
                {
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
        ] = fields(line)?;
        if !valid_id(&id) || name.is_empty() || i >= 2048 {
            return Err(INVALID);
        }
        // 관리 노드의 목록에 실제로 있는 서비스만 중복 제거한다.
        if swarm_id(&service) && ids.contains(&service[..12]) {
            continue;
        }
        let container = Container {
            name,
            image,
            state,
            created,
        };
        if !service.is_empty() || !swarm_name.is_empty() {
            result.partial = true;
            result.local.push(container);
        } else if project.is_empty() {
            result.local.push(container);
        } else {
            result.compose.entry(project).or_default().push(container);
        }
    }
    Ok(result)
}

pub fn list(route: GuestRoute) -> Result<Catalog> {
    parse(&run_query(&Destination::Guest(route), INVENTORY)?)
}

fn task_command(id: &str) -> Result<String> {
    if !swarm_id(id) {
        return Err(INVALID);
    }
    // service ls는 축약 ID를 반환한다. 이름으로 해석되거나 사라진 서비스는 제외한다.
    Ok(r#"full=$(timeout 5 docker service inspect --format '{{.ID}}' SERVICE_ID) || exit 77
case "$full" in SERVICE_ID*) ;; *) exit 77 ;; esac
test "${#full}" -eq 25 || exit 77
exec timeout 10 docker service ps --no-trunc --format '[{{json .Name}},{{json .Image}},{{json .Node}},{{json .CurrentState}}]' "$full""#.replace("SERVICE_ID", id))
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
    parse_tasks(&run_query(&Destination::Guest(route), &task_command(id)?)?)
}
