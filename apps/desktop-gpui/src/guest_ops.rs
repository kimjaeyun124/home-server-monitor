//! 게스트에서만 실행할 수 있는 고정 작업. Docker가 지정한 전체 ID로만 제어한다.
use super::{
    Container, Destination, INVALID, LIST, Result, guest::GuestRoute, parse_list, run_query,
    valid_id,
};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "시작",
            Self::Stop => "중지",
            Self::Restart => "재시작",
        }
    }
    pub fn allowed(self, c: &Container) -> bool {
        match self {
            Self::Start => matches!(c.state.as_str(), "exited" | "created"),
            _ => c.running(),
        }
    }
    fn command(self, c: &Container) -> Result<String> {
        if !self.allowed(c)
            || !valid_id(&c.id)
            || c.name.is_empty()
            || !c
                .name
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || b"-_.".contains(&v))
        {
            return Err(INVALID);
        }
        let op = match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        };
        let id = &c.id;
        let expected = format!("{id}|{}|/{}", c.state, c.name);
        Ok(format!(
            r#"test "$(timeout 4 docker inspect --type container --format '{{{{.Id}}}}|{{{{.State.Status}}}}|{{{{.Name}}}}' {id})" = '{expected}' || exit 77; exec timeout 16 docker {op} {id}"#
        ))
    }
}

pub fn control(route: GuestRoute, c: &Container, action: Action) -> Result<()> {
    run_query(&Destination::Guest(route), &action.command(c)?).map(|_| ())
}

#[derive(Default)]
pub struct Docker {
    pub items: Vec<Container>,
    pub usage: HashMap<String, (String, String)>,
}

pub fn containers(route: GuestRoute) -> Result<Docker> {
    // 일부 환경은 stats 권한만 제한한다. 이 경우에도 목록과 로그 접근은 유지한다.
    let command = format!(
        r#"{LIST} || exit 1
printf '\036'
timeout 5 docker stats --no-stream --no-trunc --format '{{{{.ID}}}}|{{{{.CPUPerc}}}}|{{{{.MemUsage}}}}' 2>/dev/null || :"#,
    );
    let data = run_query(&Destination::Guest(route), &command)?;
    parse_docker(&data)
}
fn parse_docker(data: &[u8]) -> Result<Docker> {
    let mut pieces = data.splitn(2, |b| *b == 0x1e);
    let items = parse_list(pieces.next().ok_or(INVALID)?)?;
    let mut usage = HashMap::new();
    for line in std::str::from_utf8(pieces.next().ok_or(INVALID)?)
        .map_err(|_| INVALID)?
        .lines()
    {
        let mut fields = line.split('|');
        if let (Some(id), Some(cpu), Some(mem)) = (fields.next(), fields.next(), fields.next())
            && valid_id(id)
            && line.len() < 220
            && !line.chars().any(char::is_control)
        {
            usage.insert(
                id.into(),
                (
                    cpu.to_owned(),
                    mem.split('/').next().unwrap_or("").trim().into(),
                ),
            );
        }
    }
    Ok(Docker { items, usage })
}

pub struct Volume {
    pub mount: String,
    pub used: u64,
    pub total: u64,
}
fn volumes(bytes: &[u8]) -> Result<Vec<Volume>> {
    let mut rows = vec![];
    for line in std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .lines()
        .skip(1)
    {
        let mut parts = line.split_ascii_whitespace();
        let Some(fs) = parts.next() else { continue };
        let mut size = || parts.next()?.parse::<u64>().ok()?.checked_mul(1024);
        let (Some(total), Some(used)) = (size(), size()) else {
            continue;
        };
        let mount = parts.skip(2).collect::<Vec<_>>().join(" ");
        if total == 0
            || !mount.starts_with('/')
            || mount.chars().any(char::is_control)
            || (mount != "/" && !fs.starts_with("/dev/"))
        {
            continue;
        }
        rows.push(Volume { mount, used, total });
        if rows.len() == 64 {
            break;
        }
    }
    if rows.is_empty() {
        return Err("조회할 수 있는 파일시스템이 없습니다.");
    }
    Ok(rows)
}
pub fn storage(route: GuestRoute) -> Result<Vec<Volume>> {
    volumes(&run_query(
        &Destination::Guest(route),
        "LC_ALL=C timeout 8 df -Pk -l || exit 76",
    )?)
}
