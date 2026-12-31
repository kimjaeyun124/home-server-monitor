//! Ubuntu와 Proxmox 게스트에서 사용하는 프로젝트 요청과 응답. 데모 데이터는 전송하지 않는다.
use crate::{ssh, ubuntu::Profile};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Git,
    Image,
    Compose,
    Yaml,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Git => "GitHub",
            Self::Image => "Docker 이미지",
            Self::Compose => "GitHub Compose",
            Self::Yaml => "Compose YAML",
        }
    }

    pub fn repository(self) -> bool {
        matches!(self, Self::Git | Self::Compose)
    }

    pub fn compose(self) -> bool {
        matches!(self, Self::Compose | Self::Yaml)
    }
}

#[derive(Default, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Spec {
    pub kind: Kind,
    pub source: String,
    pub branch: String,
    pub file: String,
    pub internal: u16,
    pub port: u16,
    pub domain: String,
    pub https: bool,
    pub auto: bool,
    pub env: BTreeMap<String, Option<String>>,
    pub yaml: Option<String>,
    #[serde(skip_serializing)]
    pub certificate: String,
    #[serde(skip_serializing)]
    pub generation: String,
    #[serde(skip_serializing)]
    pub release: String,
    #[serde(skip_serializing)]
    pub commit: String,
}

#[derive(Deserialize)]
pub struct Project {
    pub name: String,
    pub config: Option<Spec>,
    pub history: Vec<Event>,
    pub runtime: Option<Runtime>,
}

impl Project {
    // 실패한 배포는 활성 설정의 generation을 바꾸지 않으므로 최신 작업도 함께 확인한다.
    pub fn deletion_ids(&self) -> Option<(&str, &str)> {
        let last = self.history.first()?;
        if matches!(self.runtime, None | Some(Runtime::Conflict))
            || last.id.is_empty()
            || !matches!(last.status.as_str(), "성공" | "실패")
        {
            return None;
        }
        let generation = match &self.config {
            Some(s) if !s.auto && !s.generation.is_empty() => s.generation.as_str(),
            None if self.runtime == Some(Runtime::Missing)
                && self.history.iter().all(|event| event.status == "실패") =>
            {
                ""
            }
            _ => return None,
        };
        Some((generation, &last.id))
    }

    // 추가 삭제 범위는 한 번의 확인에만 적용한다. 같은 프로젝트를 다시 열어도 모두 보존한다.
    pub fn delete_request(&self) -> Option<Request> {
        let (generation, last_event) = self.deletion_ids()?;
        Some(Request::Delete {
            name: self.name.clone(),
            generation: generation.into(),
            last_event: last_event.into(),
            delete_volumes: false,
            delete_images: false,
        })
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    Running,
    Partial,
    Stopped,
    Missing,
    Conflict,
}

#[derive(Deserialize)]
pub struct Event {
    pub id: String,
    pub release: String,
    pub time: String,
    pub version: String,
    pub action: String,
    pub status: String,
}

#[derive(Serialize, Clone)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Request {
    List,
    Branches {
        source: String,
    },
    Inspect {
        id: String,
        image: String,
    },
    Check {
        name: String,
    },
    Log {
        name: String,
        target: String,
    },
    Publish {
        name: String,
        generation: String,
        spec: Box<Spec>,
    },
    Update {
        name: String,
        generation: String,
    },
    Rollback {
        name: String,
        generation: String,
        target: String,
    },
    Pause {
        name: String,
        generation: String,
    },
    Start {
        name: String,
        generation: String,
    },
    Stop {
        name: String,
        generation: String,
    },
    Redeploy {
        name: String,
        generation: String,
    },
    DeletePreview {
        name: String,
        generation: String,
        last_event: String,
    },
    Delete {
        name: String,
        generation: String,
        last_event: String,
        delete_volumes: bool,
        delete_images: bool,
    },
}

impl Request {
    pub fn change(&self) -> Option<(&str, &'static str)> {
        Some(match self {
            Self::Publish { name, .. } => (name, "배포"),
            Self::Update { name, .. } => (name, "업데이트"),
            Self::Rollback { name, .. } => (name, "롤백"),
            Self::Pause { name, .. } => (name, "자동 배포 중지"),
            Self::Start { name, .. } => (name, "시작"),
            Self::Stop { name, .. } => (name, "중지"),
            Self::Redeploy { name, .. } => (name, "재배포"),
            Self::Delete { name, .. } => (name, "프로젝트 삭제"),
            _ => return None,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceNames {
    pub total: usize,
    pub names: Vec<String>,
}

impl ResourceNames {
    fn valid(&self, volume_prefix: Option<&str>) -> bool {
        // 구버전에서 잘라 보낸 첫 12개나 누락된 응답을 전체 목록으로 취급하지 않는다.
        self.total <= 4096
            && self.names.len() == self.total
            && self.names.windows(2).all(|pair| pair[0] < pair[1])
            && self.names.iter().all(|name| {
                (1..=255).contains(&name.len())
                    && name.bytes().all(|b| {
                        b.is_ascii_alphanumeric()
                            || b"._-".contains(&b)
                            || (volume_prefix.is_none() && b"/:".contains(&b))
                    })
                    && match volume_prefix {
                        Some(prefix) => name.starts_with(prefix) && name.len() > prefix.len(),
                        None => {
                            name.as_bytes()[0].is_ascii_alphanumeric()
                                && name.rsplit('/').next().is_some_and(|s| s.contains(':'))
                        }
                    }
            })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyImpact {
    Remove,
    Detach,
    Reapply,
    Absent,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeletePreview {
    pub name: String,
    pub generation: String,
    pub last_event: String,
    pub containers: usize,
    pub networks: usize,
    pub tags: usize,
    pub proxy: Option<ProxyImpact>,
    // null은 조회할 수 없는 옵션이다. 해당 자원이 0개라는 의미로 표시하지 않는다.
    pub volumes: Option<ResourceNames>,
    pub images: Option<ResourceNames>,
}

impl DeletePreview {
    pub fn valid_for(&self, name: &str, generation: &str, last_event: &str) -> bool {
        self.name == name
            && self.generation == generation
            && self.last_event == last_event
            && self
                .volumes
                .as_ref()
                .is_none_or(|v| v.valid(Some(&format!("hsp-{name}_"))))
            && self.images.as_ref().is_none_or(|i| i.valid(None))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Response {
    pub error: String,
    pub message: String,
    pub delete_preview: Option<DeletePreview>,
    pub projects: Option<Vec<Project>>,
    pub docker_sudo: bool,
    pub branches: Option<Vec<String>>,
    pub log: String,
    // 선택 정보의 형식이 잘못돼도 로그 본문은 읽을 수 있어야 한다.
    pub log_event: serde_json::Value,
}

impl Response {
    pub fn log_status(&self, target: &str) -> Option<&str> {
        if !self.error.is_empty() || self.log_event.get("id")?.as_str()? != target {
            return None;
        }
        self.log_event
            .get("status")?
            .as_str()
            .filter(|status| matches!(*status, "성공" | "실패"))
    }
}

pub fn send(profile: &Profile, req: Request) -> Result<Response, &'static str> {
    if matches!(
        req,
        Request::Start { .. }
            | Request::Stop { .. }
            | Request::Redeploy { .. }
            | Request::DeletePreview { .. }
            | Request::Delete { .. }
    ) {
        return Err("게스트 전용 작업입니다. 배포 대상을 다시 선택하세요.");
    }
    if Profile::load().as_ref() != Some(profile) {
        return Err("G10 등록 정보가 변경되었습니다. 다시 연결하세요.");
    }
    let mut payload = serde_json::to_value(&req).map_err(|_| "요청을 구성할 수 없습니다.")?;
    if req.change().is_some() {
        payload["engine"] = include_str!("deploy_g10.py").into();
    }
    let data = serde_json::to_vec(&payload).map_err(|_| "배포 설정을 확인하세요.")?;
    let reply = ssh::deployment(data)?;
    serde_json::from_slice(&reply)
        .map_err(|_| "G10 응답을 읽지 못했습니다. 배포 이력을 확인하세요.")
}
