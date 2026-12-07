//! Docker 정리: SSH로 서버의 컨테이너 · 이미지 · 볼륨을 읽어 보여 주고, 사용자가 고른 것을 지웁니다.
//!
//! 에이전트 버전과 관계없이 쓸 수 있도록(구버전 에이전트는 컨테이너 제어 API가 없습니다) SSH로 `docker` 명령을 실행합니다.
//! 안전 규칙은 터미널 · 전원 기능과 같습니다.
//! - 서버별로 사용자가 설정에서 직접 켠 경우(`dockerCleanup`)에만 동작합니다. 접속 대상(사용자 · 호스트 · 포트 · docker 명령)은 저장된 설정에서
//!   읽고 검증하며, 화면(webview)은 호스트나 명령을 보내지 못합니다.
//! - 읽기는 고정 스크립트 하나(`ssh::cleanup_inventory_args`), 지우기는 `docker rm` · `rmi` · `volume rm` 중 하나뿐이고,
//!   대상은 종류별 형식(컨테이너 · 이미지 ID는 16진수, 볼륨은 Docker 이름 규칙)을 통과한 ID만 인자로 들어갑니다.
//! - 비밀번호를 묻지 않는 BatchMode로 한 번 실행하고, 출력은 크기 · 줄 수를 제한해 엄격하게 해석합니다.
//! - 이미지는 `-f` 없이 지우므로 컨테이너가 쓰는 이미지는 Docker가 거절하고, 볼륨도 마찬가지입니다.

use std::{collections::HashSet, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::AppHandle;

use crate::{docker_ports, read_config, ssh};

const MAX_LINES: usize = 5000;
const MAX_LINE: usize = 8 * 1024;
const LIST_LIMIT: Duration = Duration::from_secs(45);
const REMOVE_LIMIT: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    /// running · exited · created · restarting · paused · dead
    pub state: String,
    /// `Up 3 hours`, `Exited (0) 2 days ago` 같은 Docker의 상태 문구
    pub status: String,
    pub running: bool,
    /// 이 컨테이너가 마운트한 볼륨 이름(바인드 마운트의 경로는 제외). 화면에는 보내지 않고, 볼륨을 누가 쓰는지 알아내는 데만 씁니다.
    #[serde(skip)]
    pub volumes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupImage {
    /// `sha256:…` 전체 ID(지울 때 이 값을 씁니다)
    pub id: String,
    pub short_id: String,
    pub repository: String,
    pub tag: String,
    /// `<none>`:`<none>` 이미지(이름이 없어진 옛 버전)
    pub dangling: bool,
    pub size: String,
    pub size_bytes: Option<u64>,
    pub created: String,
    /// 어떤 컨테이너(중지된 것 포함)가 쓰고 있는지
    pub used_by: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupVolume {
    pub name: String,
    pub driver: String,
    /// 컨테이너가 하나도 쓰지 않음(`dangling=true`)
    pub unused: bool,
    /// 이름이 64자리 16진수인 익명 볼륨
    pub anonymous: bool,
    pub size: Option<String>,
    pub size_bytes: Option<u64>,
    /// 이 볼륨을 마운트한 컨테이너 이름(중지된 컨테이너 포함)
    pub used_by: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub containers: Vec<CleanupContainer>,
    pub images: Vec<CleanupImage>,
    pub volumes: Vec<CleanupVolume>,
    /// 볼륨 크기(`docker system df -v`)를 읽었는지
    pub sizes_known: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanupKind { Container, Image, Volume }

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveRequest {
    pub kind: CleanupKind,
    pub ids: Vec<String>,
    /// (컨테이너) 실행 중이어도 멈추고 지웁니다.
    #[serde(default)]
    pub force: bool,
    /// (컨테이너) 컨테이너에 딸린 익명 볼륨도 지웁니다.
    #[serde(default)]
    pub with_volumes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveOutcome {
    pub id: String,
    pub ok: bool,
    pub message: String,
}

// ── 크기 해석 ───────────────────────────────────────────────────────────────

/// `187MB` · `1.12GB` · `52.4kB` · `0B` · `12.5KiB` 같은 Docker의 크기 문구를 바이트로 바꿉니다.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (number, unit) = text.split_at(split);
    let value: f64 = number.parse().ok()?;
    if !value.is_finite() || value < 0.0 { return None; }
    let factor: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "kb" => 1e3, "mb" => 1e6, "gb" => 1e9, "tb" => 1e12, "pb" => 1e15,
        "kib" => 1024.0, "mib" => 1024.0 * 1024.0, "gib" => 1024.0 * 1024.0 * 1024.0, "tib" => 1024.0_f64.powi(4),
        _ => return None,
    };
    Some((value * factor).round() as u64)
}

// ── 목록 해석 ───────────────────────────────────────────────────────────────

/// `#C` · `#I` · `#V` · `#U` · `#D` 표시로 나뉜 출력을 구역별 줄로 나눕니다.
fn sections(output: &str) -> [Vec<&str>; 5] {
    let mut result: [Vec<&str>; 5] = Default::default();
    let mut current: Option<usize> = None;
    for line in output.lines().take(MAX_LINES).filter(|line| line.len() <= MAX_LINE) {
        let line = line.trim_end_matches('\r');
        match line {
            "#C" => current = Some(0),
            "#I" => current = Some(1),
            "#V" => current = Some(2),
            "#U" => current = Some(3),
            "#D" => current = Some(4),
            _ => if let Some(index) = current { if !line.trim().is_empty() { result[index].push(line); } },
        }
    }
    result
}

fn state_from_status(status: &str) -> &'static str {
    let lower = status.trim().to_ascii_lowercase();
    if lower.starts_with("up") { if lower.contains("(paused)") { "paused" } else { "running" } }
    else if lower.starts_with("restarting") { "restarting" }
    else if lower.starts_with("exited") { "exited" }
    else if lower.starts_with("created") { "created" }
    else if lower.starts_with("dead") { "dead" }
    else if lower.starts_with("removal") { "removing" }
    else { "unknown" }
}

/// `docker ps`의 Mounts 칸(`pgdata,/etc/localtime`)에서 볼륨 이름만 골라냅니다. 바인드 마운트는 경로라서 이름 규칙에 맞지 않아 빠집니다.
fn parse_mounts(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|name| ssh::valid_volume_name(name)).map(str::to_string).collect()
}

fn parse_containers(lines: &[&str]) -> Vec<CleanupContainer> {
    lines.iter().filter_map(|line| {
        // 마지막 칸(Mounts)은 구버전 출력에는 없을 수 있습니다.
        let mut columns = line.splitn(6, '|');
        let id = columns.next()?.trim();
        let name = columns.next()?.trim();
        let image = columns.next()?.trim();
        let state = columns.next()?.trim().to_ascii_lowercase();
        let status = columns.next()?.trim();
        let volumes = parse_mounts(columns.next().unwrap_or(""));
        if !ssh::valid_container_id(id) || name.is_empty() { return None; }
        let state = if state.is_empty() { state_from_status(status).to_string() } else { state };
        Some(CleanupContainer { id: id.to_string(), name: name.to_string(), image: image.to_string(), running: state == "running" || state == "restarting" || state == "paused", state, status: status.to_string(), volumes })
    }).collect()
}

/// 컨테이너가 만들 때 쓴 이미지 표기(`nginx`, `nginx:alpine`, 짧은 ID …)가 이 이미지를 가리키는지
fn container_uses(image_ref: &str, id: &str, repository: &str, tag: &str, dangling: bool) -> bool {
    let reference = image_ref.trim();
    if reference.is_empty() { return false; }
    let bare = id.strip_prefix("sha256:").unwrap_or(id);
    if reference == id || reference == bare || (reference.len() >= 12 && bare.starts_with(reference.strip_prefix("sha256:").unwrap_or(reference))) { return true; }
    if dangling { return false; }
    let named = format!("{repository}:{tag}");
    if reference == named { return true; }
    // 태그 없이 만든 컨테이너는 `nginx`로 보이지만 실제로는 `nginx:latest`입니다.
    let last = reference.rsplit('/').next().unwrap_or(reference);
    !last.contains(':') && !reference.contains('@') && format!("{reference}:latest") == named
}

fn parse_images(lines: &[&str], containers: &[CleanupContainer]) -> Vec<CleanupImage> {
    lines.iter().filter_map(|line| {
        let mut columns = line.splitn(5, '|');
        let id = columns.next()?.trim();
        let repository = columns.next()?.trim();
        let tag = columns.next()?.trim();
        let size = columns.next()?.trim();
        let created = columns.next()?.trim();
        if !ssh::valid_image_id(id) { return None; }
        let dangling = repository == "<none>";
        let bare = id.strip_prefix("sha256:").unwrap_or(id);
        let used_by = containers.iter().filter(|container| container_uses(&container.image, id, repository, tag, dangling)).map(|container| container.name.clone()).collect();
        Some(CleanupImage {
            id: id.to_string(), short_id: bare.chars().take(12).collect(), repository: repository.to_string(), tag: tag.to_string(), dangling,
            size: size.to_string(), size_bytes: parse_size(size), created: created.to_string(), used_by,
        })
    }).collect()
}

/// `docker system df -v`의 "Local Volumes space usage" 구역에서 볼륨별 크기를 읽습니다.
fn parse_volume_sizes(lines: &[&str]) -> Vec<(String, String)> {
    let mut sizes = Vec::new();
    let mut in_section = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with("Local Volumes space usage") { in_section = true; continue; }
        if !in_section { continue; }
        if trimmed.is_empty() { continue; }
        if trimmed.starts_with("VOLUME NAME") { continue; }
        // 다음 구역(Build cache usage …)을 만나면 끝
        if trimmed.ends_with(':') || trimmed.starts_with("Build cache") || trimmed.starts_with("Images space") || trimmed.starts_with("Containers space") { if !sizes.is_empty() || trimmed.starts_with("Build cache") { break; } continue; }
        let columns: Vec<&str> = trimmed.split("  ").map(str::trim).filter(|column| !column.is_empty()).collect();
        if let [name, _links, size] = columns.as_slice() { sizes.push(((*name).to_string(), (*size).to_string())); }
    }
    sizes
}

fn parse_volumes(listing: &[&str], unused: &[&str], df: &[&str], containers: &[CleanupContainer]) -> (Vec<CleanupVolume>, bool) {
    let unused: HashSet<&str> = unused.iter().map(|name| name.trim()).collect();
    let sizes = parse_volume_sizes(df);
    let volumes = listing.iter().filter_map(|line| {
        let (name, driver) = line.split_once('|')?;
        let (name, driver) = (name.trim(), driver.trim());
        if !ssh::valid_volume_name(name) { return None; }
        let size = sizes.iter().find(|(known, _)| known == name).map(|(_, size)| size.clone());
        let anonymous = name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        let used_by = containers.iter().filter(|container| container.volumes.iter().any(|volume| volume == name)).map(|container| container.name.clone()).collect();
        Some(CleanupVolume { name: name.to_string(), driver: driver.to_string(), unused: unused.contains(name), anonymous, size_bytes: size.as_deref().and_then(parse_size), size, used_by })
    }).collect();
    (volumes, !sizes.is_empty())
}

/// ssh가 돌려준 출력(구역 표시가 붙은 목록)을 컨테이너 · 이미지 · 볼륨으로 해석합니다. 형식이 맞지 않는 줄은 건너뜁니다.
pub fn parse_inventory(output: &str) -> Inventory {
    let [container_lines, image_lines, volume_lines, unused_lines, df_lines] = sections(output);
    let containers = parse_containers(&container_lines);
    let images = parse_images(&image_lines, &containers);
    let (volumes, sizes_known) = parse_volumes(&volume_lines, &unused_lines, &df_lines, &containers);
    Inventory { containers, images, volumes, sizes_known }
}

/// 지우기 스크립트가 한 줄씩 출력한 `OK|<id>` · `ERR|<id>|<메시지>`를 요청한 순서의 결과로 맞춥니다.
pub fn parse_outcomes(output: &str, ids: &[String]) -> Vec<RemoveOutcome> {
    ids.iter().map(|id| {
        let mut outcome = RemoveOutcome { id: id.clone(), ok: false, message: "서버에서 결과를 받지 못했습니다.".to_string() };
        for line in output.lines().take(MAX_LINES).filter(|line| line.len() <= MAX_LINE) {
            let mut columns = line.trim_end_matches('\r').splitn(3, '|');
            match (columns.next(), columns.next(), columns.next()) {
                (Some("OK"), Some(found), _) if found == id.as_str() => { outcome = RemoveOutcome { id: id.clone(), ok: true, message: String::new() }; }
                (Some("ERR"), Some(found), message) if found == id.as_str() => {
                    let text = message.unwrap_or("").trim();
                    outcome = RemoveOutcome { id: id.clone(), ok: false, message: friendly_error(text) };
                }
                _ => {}
            }
        }
        outcome
    }).collect()
}

/// Docker의 영어 오류를 사용자가 할 수 있는 조치가 담긴 한국어로 바꿉니다(모르는 오류는 원문을 그대로 보여 줍니다).
fn friendly_error(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);
    if has("is being used") && has("stopped container") { return format!("중지된 컨테이너가 쓰고 있는 이미지입니다. 그 컨테이너를 먼저 지워야 합니다. ({})", short(text)); }
    if has("is being used") || has("must be forced") || has("image is referenced in multiple repositories") && has("conflict") { return format!("컨테이너가 쓰고 있어 지울 수 없습니다. ({})", short(text)); }
    if has("volume is in use") { return format!("컨테이너가 쓰고 있는 볼륨입니다. 그 컨테이너를 먼저 지워야 합니다. ({})", short(text)); }
    if has("cannot remove a running container") { return "실행 중인 컨테이너입니다. 중지한 뒤 지우거나 ‘강제로 삭제’를 선택하세요.".to_string(); }
    if has("no such container") || has("no such image") || has("no such volume") { return "이미 없는 항목입니다(다른 곳에서 지워졌습니다).".to_string(); }
    if has("permission denied") { return "docker를 실행할 권한이 없습니다. SSH 사용자를 docker 그룹에 추가하거나 설정 → 서버의 Docker 명령을 `sudo -n docker`로 바꿔 주세요.".to_string(); }
    if has("a password is required") || has("a terminal is required") { return "비밀번호 없는 sudo 규칙이 필요합니다. 설정 → 서버의 Docker 명령을 `sudo -n docker`로 바꾸고 sudoers에서 허용해 주세요.".to_string(); }
    if text.is_empty() { "지우지 못했습니다.".to_string() } else { text.to_string() }
}

fn short(text: &str) -> String { text.chars().take(160).collect() }

// ── 실행 ───────────────────────────────────────────────────────────────────

fn enabled_target(app: &AppHandle, server_id: &str) -> Result<ssh::SshTarget, String> {
    let config = read_config(app)?;
    let profile = config.servers.iter().find(|server| server.id == server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    if profile.extra.get("dockerCleanup") != Some(&Value::Bool(true)) { return Err("이 서버의 Docker 정리가 꺼져 있습니다. 설정 → 서버에서 켜 주세요.".to_string()); }
    ssh::target_for(profile)
}

pub fn fetch_inventory(target: &ssh::SshTarget, program: &str, limit: Duration) -> Result<Inventory, String> {
    let (code, stdout, stderr) = docker_ports::run(program, &ssh::cleanup_inventory_args(target), limit)?;
    docker_ports::classify_with(code, &stderr, &target.user, "docker 목록 조회")?;
    Ok(parse_inventory(&stdout))
}

pub fn remove_items(target: &ssh::SshTarget, program: &str, limit: Duration, request: &RemoveRequest) -> Result<Vec<RemoveOutcome>, String> {
    let verb = match request.kind {
        CleanupKind::Container => ssh::RemoveVerb::Container { force: request.force, volumes: request.with_volumes },
        CleanupKind::Image => ssh::RemoveVerb::Image,
        CleanupKind::Volume => ssh::RemoveVerb::Volume,
    };
    let mut outcomes = Vec::with_capacity(request.ids.len());
    // 한 번에 보낼 수 있는 수를 넘으면 나눠서 보냅니다(화면은 여러 개를 한꺼번에 고를 수 있습니다).
    for chunk in request.ids.chunks(ssh::MAX_REMOVE_IDS) {
        let args = ssh::cleanup_remove_args(target, verb, chunk)?;
        let (code, stdout, stderr) = docker_ports::run(program, &args, limit)?;
        docker_ports::classify_with(code, &stderr, &target.user, "docker 삭제")?;
        outcomes.extend(parse_outcomes(&stdout, chunk));
    }
    Ok(outcomes)
}

/// 서버에 SSH로 접속해 컨테이너 · 이미지 · 볼륨 목록을 읽어 옵니다(읽기 전용).
#[tauri::command(async)]
pub fn docker_cleanup_inventory(app: AppHandle, server_id: String) -> Result<Inventory, String> {
    let target = enabled_target(&app, &server_id)?;
    fetch_inventory(&target, ssh::SSH_PROGRAM, LIST_LIMIT)
}

/// 사용자가 고른 컨테이너 · 이미지 · 볼륨을 지웁니다. 항목마다 성공 여부를 돌려줍니다.
#[tauri::command(async)]
pub fn docker_cleanup_remove(app: AppHandle, server_id: String, request: RemoveRequest) -> Result<Vec<RemoveOutcome>, String> {
    let target = enabled_target(&app, &server_id)?;
    remove_items(&target, ssh::SSH_PROGRAM, REMOVE_LIMIT, &request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    fn sample_output() -> String {
        format!(
"#C
{A}|vaultwarden|vaultwarden/server:latest|restarting|Restarting (1) 3 seconds ago|pgdata,/var/run/docker.sock
{B}|backup-cron|alpine:3.20|exited|Exited (0) 40 minutes ago|
0123456789ab|nginx|nginx|running|Up 12 days
garbage line
#I
sha256:1111111111111111111111111111111111111111111111111111111111111111|vaultwarden/server|latest|215MB|2 weeks ago
sha256:2222222222222222222222222222222222222222222222222222222222222222|alpine|3.20|8.83MB|3 months ago
sha256:3333333333333333333333333333333333333333333333333333333333333333|nginx|latest|192MB|5 days ago
sha256:4444444444444444444444444444444444444444444444444444444444444444|<none>|<none>|1.12GB|2 months ago
sha256:5555555555555555555555555555555555555555555555555555555555555555|redis|7-alpine|41.2MB|6 weeks ago
not-an-id|x|y|1MB|now
#V
pgdata|local
{C}|local
unused_vol|local
#U
{C}
unused_vol
#D
Images space usage:

REPOSITORY   TAG   IMAGE ID   CREATED   SIZE   SHARED SIZE   UNIQUE SIZE   CONTAINERS
nginx        latest   333333333333   5 days ago   192MB   0B   192MB   1

Containers space usage:

CONTAINER ID   IMAGE   COMMAND   LOCAL VOLUMES   SIZE   CREATED   STATUS   NAMES

Local Volumes space usage:

VOLUME NAME                                                          LINKS     SIZE
pgdata                                                               1         52.4MB
{C}   0         4.096kB
unused_vol                                                           0         1.5GB

Build cache usage: 0B

CACHE ID   CACHE TYPE   SIZE   CREATED   LAST USED   USAGE   SHARED
"
        )
    }

    #[test]
    fn sizes_are_converted_from_docker_text() {
        for (text, bytes) in [("0B", 0), ("187MB", 187_000_000), ("1.12GB", 1_120_000_000), ("52.4kB", 52_400), ("4.096kB", 4_096), ("12.5KiB", 12_800), ("3TB", 3_000_000_000_000), (" 8.83MB ", 8_830_000)] {
            assert_eq!(parse_size(text), Some(bytes), "{text}");
        }
        for bad in ["", "MB", "12", "12 parsecs", "-5MB", "1.2.3MB", "n/a"] { assert_eq!(parse_size(bad), None, "{bad}"); }
    }

    #[test]
    fn inventory_is_parsed_into_containers_images_and_volumes() {
        let inventory = parse_inventory(&sample_output());
        assert_eq!(inventory.containers.len(), 3, "형식이 맞지 않는 줄은 건너뜁니다");
        assert_eq!(inventory.containers[0].name, "vaultwarden");
        assert!(inventory.containers[0].running && inventory.containers[0].state == "restarting", "재시작 중도 실행 중으로 봅니다(그냥 지우려면 먼저 멈춰야 합니다)");
        assert!(!inventory.containers[1].running && inventory.containers[1].state == "exited");
        assert!(inventory.containers[2].running);
        assert_eq!(inventory.images.len(), 5, "ID 형식이 맞지 않는 이미지는 건너뜁니다");
        assert_eq!(inventory.images[0].short_id, "111111111111");
        assert_eq!(inventory.images[0].size_bytes, Some(215_000_000));
        assert!(inventory.images[3].dangling && !inventory.images[0].dangling);
        assert_eq!(inventory.volumes.len(), 3);
        assert!(inventory.sizes_known);
    }

    #[test]
    fn image_usage_follows_how_containers_name_their_image() {
        let inventory = parse_inventory(&sample_output());
        let used = |index: usize| inventory.images[index].used_by.clone();
        assert_eq!(used(0), ["vaultwarden"], "이름:태그 그대로");
        assert_eq!(used(1), ["backup-cron"], "중지된 컨테이너가 쓰는 이미지도 사용 중");
        assert_eq!(used(2), ["nginx"], "태그 없이 만든 `nginx`는 nginx:latest");
        assert!(used(3).is_empty() && used(4).is_empty(), "아무도 쓰지 않으면 비어 있음");
        // ID 앞부분으로 만든 컨테이너
        let containers = vec![CleanupContainer { id: "0123456789ab".into(), name: "x".into(), image: "444444444444".into(), state: "exited".into(), status: "Exited".into(), running: false, volumes: vec![] }];
        let images = parse_images(&["sha256:4444444444444444444444444444444444444444444444444444444444444444|<none>|<none>|1MB|now"], &containers);
        assert_eq!(images[0].used_by, ["x"]);
        // 다른 저장소의 비슷한 이름은 쓰는 것으로 보지 않습니다.
        assert!(!container_uses("nginx-extra", "sha256:3333333333333333", "nginx", "latest", false));
        assert!(!container_uses("nginx:alpine", "sha256:3333333333333333", "nginx", "latest", false));
        assert!(!container_uses("", "sha256:3333333333333333", "nginx", "latest", false));
    }

    #[test]
    fn volumes_know_which_are_unused_anonymous_and_how_big() {
        let inventory = parse_inventory(&sample_output());
        let pgdata = &inventory.volumes[0];
        assert_eq!((pgdata.name.as_str(), pgdata.unused, pgdata.anonymous), ("pgdata", false, false));
        assert_eq!(pgdata.size.as_deref(), Some("52.4MB"));
        assert_eq!(pgdata.used_by, ["vaultwarden"], "컨테이너의 Mounts 칸에서 사용처를 알아냅니다");
        let anonymous = &inventory.volumes[1];
        assert!(anonymous.anonymous && anonymous.unused);
        assert_eq!(anonymous.size_bytes, Some(4_096));
        let unused = &inventory.volumes[2];
        assert!(unused.unused && !unused.anonymous);
        assert_eq!(unused.size_bytes, Some(1_500_000_000));
        assert!(anonymous.used_by.is_empty() && unused.used_by.is_empty());
    }

    #[test]
    fn mounts_column_yields_volume_names_only() {
        assert_eq!(parse_mounts("pgdata,/etc/localtime,my_vol-1.x"), ["pgdata", "my_vol-1.x"], "바인드 마운트(경로)는 볼륨이 아닙니다");
        assert_eq!(parse_mounts(&format!("{C}, redis-data ")), [C, "redis-data"]);
        assert!(parse_mounts("").is_empty() && parse_mounts("/srv/a,/srv/b").is_empty());
        assert!(parse_mounts("a b,c;d,$(id)").is_empty(), "이름 규칙에 맞지 않으면 버립니다");
        // Mounts 칸이 없는 옛 출력도 읽힙니다.
        let containers = parse_containers(&["0123456789ab|a|img|running|Up 1 hour"]);
        assert_eq!(containers.len(), 1);
        assert!(containers[0].volumes.is_empty());
        // `|`가 들어 있는 바인드 경로가 있어도 앞 칸은 흐트러지지 않습니다.
        let containers = parse_containers(&["0123456789ab|a|img|running|Up 1 hour|/weird|path,pgdata"]);
        assert_eq!((containers[0].name.as_str(), containers[0].status.as_str()), ("a", "Up 1 hour"));
        assert_eq!(containers[0].volumes, ["pgdata"]);
    }

    #[test]
    fn missing_sizes_do_not_break_the_listing() {
        let output = "#C\n#I\n#V\npgdata|local\n#U\n#D\n";
        let inventory = parse_inventory(output);
        assert_eq!(inventory.volumes.len(), 1);
        assert!(!inventory.sizes_known && inventory.volumes[0].size.is_none());
        assert_eq!(parse_inventory(""), Inventory::default());
        assert_eq!(parse_inventory("garbage\nonly|two"), Inventory::default());
    }

    #[test]
    fn container_state_falls_back_to_the_status_text() {
        let lines = ["0123456789ab|a|img||Up 2 hours", "0123456789ac|b|img||Exited (137) 1 minute ago", "0123456789ad|c|img||Up 1 hour (Paused)", "0123456789ae|d|img||Created"];
        let containers = parse_containers(&lines);
        assert_eq!(containers.iter().map(|c| (c.state.as_str(), c.running)).collect::<Vec<_>>(), [("running", true), ("exited", false), ("paused", true), ("created", false)]);
    }

    #[test]
    fn removal_results_are_matched_to_the_requested_ids() {
        let ids: Vec<String> = vec![A.into(), B.into(), C.into(), "0123456789ab".into()];
        let output = format!("OK|{A}\nERR|{B}|Error response from daemon: cannot remove a running container {B}. Stop the container before attempting removal or force remove\nnoise\nERR|{C}|Error response from daemon: No such container: {C}\n");
        let outcomes = parse_outcomes(&output, &ids);
        assert!(outcomes[0].ok && outcomes[0].message.is_empty());
        assert!(!outcomes[1].ok && outcomes[1].message.contains("실행 중인 컨테이너"));
        assert!(!outcomes[2].ok && outcomes[2].message.contains("이미 없는 항목"));
        assert!(!outcomes[3].ok && outcomes[3].message.contains("결과를 받지 못했습니다"), "한 줄도 없으면 실패로 봅니다");
    }

    #[test]
    fn docker_errors_become_actionable_korean() {
        assert!(friendly_error("Error response from daemon: conflict: unable to delete 3333 (must be forced) - image is being used by stopped container abc").contains("중지된 컨테이너가 쓰고 있는"));
        assert!(friendly_error("Error response from daemon: remove pgdata: volume is in use - [abc]").contains("먼저 지워야"));
        assert!(friendly_error("permission denied while trying to connect to the Docker daemon socket").contains("docker 그룹"));
        assert!(friendly_error("sudo: a password is required").contains("sudo -n docker"));
        assert_eq!(friendly_error("something new"), "something new");
        assert_eq!(friendly_error(""), "지우지 못했습니다.");
    }

    // ── 가짜 ssh + 가짜 docker로 실제 스크립트를 돌려 보는 시험(진짜 서버에는 접속하지 않습니다) ──

    struct Fake { directory: std::path::PathBuf, ssh: std::path::PathBuf }

    impl Fake {
        fn new(name: &str) -> Fake {
            let directory = std::env::temp_dir().join(format!("hsm-cleanup-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(directory.join("bin")).unwrap();
            let write = |path: std::path::PathBuf, text: &str| { std::fs::write(&path, text).unwrap(); std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap(); };
            std::fs::write(directory.join("list.txt"), sample_output().replace("#D\n", "#D\n")).unwrap();
            // 가짜 ssh: 마지막 인자(원격 명령)를 이 Mac의 sh로 실행하되 PATH 앞에 가짜 docker를 둡니다. 받은 인자는 args.log에 남깁니다.
            let ssh = directory.join("ssh");
            write(ssh.clone(), &format!("#!/bin/sh\nfor last; do :; done\nprintf '%s\\n' \"$*\" >> '{dir}/args.log'\nPATH='{dir}/bin':\"$PATH\" FAKE_DIR='{dir}' exec /bin/sh -c \"$last\"\n", dir = directory.display()));
            // 가짜 docker: 목록 명령은 list.txt의 구역을 돌려주고, rm · rmi · volume rm은 동작을 docker.log에 남기며 FAIL 목록에 든 것만 실패합니다.
            write(directory.join("bin/docker"), r#"#!/bin/sh
echo "$*" >> "$FAKE_DIR/docker.log"
section() { awk -v want="$1" '/^#[A-Z]$/ { on = ($0 == want); next } on { print }' "$FAKE_DIR/list.txt"; }
fail() { grep -qx "$1" "$FAKE_DIR/fail.txt" 2>/dev/null; }
case "$1" in
  ps) section '#C' ;;
  images) section '#I' ;;
  volume)
    case "$2" in
      ls) if [ "$3" = "-f" ]; then section '#U'; else section '#V'; fi ;;
      rm) if fail "$3"; then echo "Error response from daemon: remove $3: volume is in use - [abc]" >&2; exit 1; fi; echo "$3" ;;
    esac ;;
  system) section '#D' ;;
  rm) for last; do :; done; if fail "$last"; then echo "Error response from daemon: cannot remove a running container $last. Stop the container before attempting removal or force remove" >&2; exit 1; fi; echo "$last" ;;
  rmi) for last; do :; done; if fail "$last"; then echo "Error response from daemon: conflict: unable to delete $last (must be forced) - image is being used by stopped container abc" >&2; exit 1; fi; echo "Untagged: $last" ;;
  *) echo "unexpected: $*" >&2; exit 9 ;;
esac
"#);
            Fake { directory, ssh }
        }
        fn log(&self, name: &str) -> String { std::fs::read_to_string(self.directory.join(name)).unwrap_or_default() }
        fn fail_on(&self, ids: &[&str]) { std::fs::write(self.directory.join("fail.txt"), ids.join("\n")).unwrap(); }
    }

    impl Drop for Fake { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.directory); } }

    fn target() -> ssh::SshTarget { ssh::SshTarget { host: "192.168.0.10".into(), port: 22, user: "host".into(), docker_command: "docker".into() } }

    #[test]
    fn the_real_inventory_script_runs_and_is_parsed() {
        let fake = Fake::new("inventory");
        let inventory = fetch_inventory(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20)).unwrap();
        assert_eq!((inventory.containers.len(), inventory.images.len(), inventory.volumes.len()), (3, 5, 3));
        assert!(inventory.sizes_known);
        // 읽기 명령만 실행했습니다.
        let log = fake.log("docker.log");
        assert_eq!(log.lines().collect::<Vec<_>>(), [
            "ps -a --no-trunc --format {{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.Mounts}}",
            "images --no-trunc --format {{.ID}}|{{.Repository}}|{{.Tag}}|{{.Size}}|{{.CreatedSince}}",
            "volume ls --format {{.Name}}|{{.Driver}}",
            "volume ls -f dangling=true --format {{.Name}}",
            "system df -v",
        ]);
        assert!(fake.log("args.log").contains("BatchMode=yes"));
    }

    #[test]
    fn removal_runs_one_docker_command_per_item_and_reports_each() {
        let fake = Fake::new("remove");
        fake.fail_on(&[B]);
        let request = RemoveRequest { kind: CleanupKind::Container, ids: vec![A.into(), B.into(), "0123456789ab".into()], force: false, with_volumes: false };
        let outcomes = remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &request).unwrap();
        assert_eq!(outcomes.iter().map(|outcome| outcome.ok).collect::<Vec<_>>(), [true, false, true]);
        assert!(outcomes[1].message.contains("실행 중인 컨테이너"), "{}", outcomes[1].message);
        assert_eq!(fake.log("docker.log").lines().collect::<Vec<_>>(), [format!("rm {A}"), format!("rm {B}"), "rm 0123456789ab".to_string()]);
    }

    #[test]
    fn force_and_volume_options_reach_docker_exactly_as_chosen() {
        let fake = Fake::new("options");
        let request = RemoveRequest { kind: CleanupKind::Container, ids: vec![A.into()], force: true, with_volumes: true };
        remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &request).unwrap();
        let images = RemoveRequest { kind: CleanupKind::Image, ids: vec!["sha256:4444444444444444444444444444444444444444444444444444444444444444".into()], force: true, with_volumes: true };
        remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &images).unwrap();
        let volumes = RemoveRequest { kind: CleanupKind::Volume, ids: vec!["unused_vol".into()], force: true, with_volumes: true };
        remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &volumes).unwrap();
        assert_eq!(fake.log("docker.log").lines().collect::<Vec<_>>(), [
            format!("rm -f -v {A}"),
            "rmi sha256:4444444444444444444444444444444444444444444444444444444444444444".to_string(),
            "volume rm unused_vol".to_string(),
        ], "이미지와 볼륨에는 force가 전달되지 않습니다");
    }

    #[test]
    fn image_and_volume_conflicts_are_reported_not_forced() {
        let fake = Fake::new("conflicts");
        let image = "sha256:3333333333333333333333333333333333333333333333333333333333333333";
        fake.fail_on(&[image, "pgdata"]);
        let images = RemoveRequest { kind: CleanupKind::Image, ids: vec![image.into()], force: false, with_volumes: false };
        let outcome = &remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &images).unwrap()[0];
        assert!(!outcome.ok && outcome.message.contains("중지된 컨테이너가 쓰고 있는"), "{}", outcome.message);
        let volumes = RemoveRequest { kind: CleanupKind::Volume, ids: vec!["pgdata".into()], force: false, with_volumes: false };
        let outcome = &remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &volumes).unwrap()[0];
        assert!(!outcome.ok && outcome.message.contains("컨테이너가 쓰고 있는 볼륨"), "{}", outcome.message);
    }

    #[test]
    fn invalid_ids_never_reach_the_server() {
        let fake = Fake::new("invalid");
        let request = RemoveRequest { kind: CleanupKind::Container, ids: vec![A.into(), "abc; reboot".into()], force: false, with_volumes: false };
        assert!(remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(20), &request).is_err());
        assert!(fake.log("docker.log").is_empty() && fake.log("args.log").is_empty(), "ssh를 실행하지도 않습니다");
    }

    #[test]
    fn a_hundred_and_one_items_are_sent_in_two_batches() {
        let fake = Fake::new("batches");
        let ids: Vec<String> = (0..101).map(|index| format!("{index:012x}")).collect();
        let request = RemoveRequest { kind: CleanupKind::Container, ids: ids.clone(), force: false, with_volumes: false };
        let outcomes = remove_items(&target(), fake.ssh.to_str().unwrap(), Duration::from_secs(60), &request).unwrap();
        assert_eq!(outcomes.len(), 101);
        assert!(outcomes.iter().all(|outcome| outcome.ok));
        assert_eq!(fake.log("args.log").lines().count(), 2);
    }

    #[test]
    fn ssh_failures_become_actionable_errors() {
        let directory = std::env::temp_dir().join(format!("hsm-cleanup-ssherr-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let program = directory.join("ssh");
        std::fs::write(&program, "#!/bin/sh\necho 'host@192.168.0.10: Permission denied (publickey,password).' >&2\nexit 255\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = fetch_inventory(&target(), program.to_str().unwrap(), Duration::from_secs(10)).unwrap_err();
        assert!(error.contains("SSH 인증에 실패"), "{error}");
        let request = RemoveRequest { kind: CleanupKind::Container, ids: vec![A.into()], force: false, with_volumes: false };
        assert!(remove_items(&target(), program.to_str().unwrap(), Duration::from_secs(10), &request).unwrap_err().contains("SSH 인증에 실패"));
        let _ = std::fs::remove_dir_all(&directory);
    }
}
