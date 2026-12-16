//! 실제 G10의 프로젝트만 다룬다. 데모용 배포 데이터나 자격 증명은 전송하지 않는다.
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
}

impl Request {
    pub fn change(&self) -> Option<(&str, &'static str)> {
        Some(match self {
            Self::Publish { name, .. } => (name, "배포"),
            Self::Update { name, .. } => (name, "업데이트"),
            Self::Rollback { name, .. } => (name, "롤백"),
            Self::Pause { name, .. } => (name, "자동 배포 중지"),
            _ => return None,
        })
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Response {
    pub error: String,
    pub message: String,
    pub projects: Option<Vec<Project>>,
    pub branches: Option<Vec<String>>,
    pub log: String,
}

pub fn send(profile: &Profile, req: Request) -> Result<Response, &'static str> {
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
