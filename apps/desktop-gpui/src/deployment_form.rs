use super::*;
use crate::deploy::{Config, DATABASES, ENVIRONMENTS, Release, Source};

#[derive(Clone)]
pub(crate) enum Request {
    Project(Option<String>),
    Remove(String),
    Attach {
        project: String,
        name: String,
    },
    Configure {
        project: String,
        name: Option<String>,
        source: Source,
    },
    Publish {
        name: String,
        rollback: Option<u32>,
    },
}

impl Request {
    pub(super) fn form(&self, d: &mut Dialog, model: &Entity<Monitor>, cx: &mut App) -> Result<()> {
        let h = model.read(cx).lab.current();
        match self {
            Self::Project(old) => {
                d.title = if old.is_some() {
                    "프로젝트 이름 변경"
                } else {
                    "프로젝트 추가"
                }
                .into();
                d.field("프로젝트 이름", old.as_deref().unwrap_or(""), cx);
            }
            Self::Attach { project, name } => {
                d.title = format!("{name} 연결");
                d.note = format!(
                    "{} / {project} 프로젝트에서 관리합니다. 현재 이미지와 포트를 첫 버전으로 사용하며 실행 상태는 유지합니다.",
                    h.name
                );
            }
            Self::Remove(project) => {
                d.title = format!("{project} 프로젝트 삭제");
                d.note = format!("{}에서 빈 프로젝트를 삭제합니다.", h.name);
            }
            Self::Configure {
                project,
                name,
                source,
            } => {
                let host = h.name.clone();
                let config = if let Some(name) = name {
                    d.title = format!("{name} 설정 변경 및 배포");
                    h.service(name)?.current().config.clone()
                } else {
                    d.title = format!("{} 배포", source.title());
                    d.field("서비스 이름", "", cx);
                    Config::example(*source)
                };
                d.note = format!(
                    "{}  /  {}  ·  로컬 데모입니다. 실제 비밀번호나 키를 입력하지 마세요.",
                    host, project
                );
                if *source == Source::Compose {
                    d.note
                        .push_str(" Compose는 대표 컨테이너 한 개로 표시됩니다.");
                }
                if source.repository() {
                    d.field("저장소 주소", &config.origin, cx);
                    d.field("브랜치", config.branch, cx);
                    d.field("파일 경로", config.file, cx);
                } else if *source == Source::Image {
                    d.field("이미지", &config.origin, cx);
                }
                d.fields.push((
                    "게시 포트",
                    Input::new(cx, "선택 · 비우면 내부 통신만 허용", &config.port, false),
                ));
                if *source != Source::Database {
                    d.fields.push((
                        "도메인",
                        Input::new(cx, "선택 · app.example.test", &config.domain, false),
                    ));
                }
                d.fields.push((
                    "환경 변수",
                    Input::new(
                        cx,
                        "선택 · TZ=Asia/Seoul; LANG=ko",
                        &config.variables,
                        false,
                    ),
                ));
                d.choice("배포 환경", &ENVIRONMENTS, config.environment);
                if *source == Source::Database {
                    d.choice("DB 이미지", &DATABASES, &config.origin);
                } else {
                    d.choice(
                        "프로토콜",
                        &["HTTP", "HTTPS"],
                        if config.https { "HTTPS" } else { "HTTP" },
                    );
                }
            }
            Self::Publish { name, rollback } => {
                let service = h.service(name)?;
                d.title = if let Some(n) = rollback {
                    format!("{name} · v{n}로 롤백")
                } else {
                    format!("{name} 재배포")
                };
                d.note = format!(
                    "{}  /  {}  ·  선택한 설정으로 새 버전을 실행하고 해당 컨테이너의 터미널을 닫습니다.",
                    h.name, service.project
                );
            }
        }
        Ok(())
    }

    pub(super) fn apply(
        self,
        d: &Dialog,
        values: &[String],
        h: &mut Host,
        ui: &mut deployment_page::Selection,
    ) -> Result<(String, Option<String>)> {
        let (project, name, request) = match self {
            Self::Project(old) => {
                h.project(old.as_deref(), &values[0])?;
                ui.select_project(&values[0]);
                return Ok((format!("{} · {}", d.title, values[0]), None));
            }
            Self::Attach { project, name } => {
                h.attach(&project, &name)?;
                ui.select_project(&project);
                ui.service = Some(name.clone());
                return Ok((
                    format!("{project} / {name} · 기존 컨테이너 연결"),
                    Some(name),
                ));
            }
            Self::Remove(project) => {
                h.remove_project(&project)?;
                *ui = Default::default();
                return Ok((d.title.clone(), None));
            }
            Self::Configure {
                project,
                name,
                source,
            } => {
                let mut fields = values.iter().cloned();
                let mut next = || fields.next().ok_or("배포 항목을 다시 확인하세요.");
                let new = name.is_none();
                let name = match name {
                    Some(name) => name,
                    None => next()?,
                };
                let mut cfg = Config::example(source);
                if source == Source::Database {
                    cfg.origin = d.chosen(1).into();
                } else {
                    cfg.origin = next()?;
                }
                if source.repository() {
                    cfg.branch = next()?;
                    cfg.file = next()?;
                }
                cfg.port = next()?;
                if source != Source::Database {
                    cfg.domain = next()?;
                    cfg.https = d.chosen(1) == "HTTPS";
                }
                cfg.variables = next()?;
                cfg.environment = d.chosen(0);
                let request = if new {
                    Release::New(cfg)
                } else {
                    Release::Edit(cfg)
                };
                (project, name, request)
            }
            Self::Publish { name, rollback } => {
                let project = h.service(&name)?.project.clone();
                (
                    project,
                    name,
                    rollback.map_or(Release::Redeploy, Release::Rollback),
                )
            }
        };
        let rollback = if let Release::Rollback(n) = &request {
            Some(*n)
        } else {
            None
        };
        let number = h.publish(&project, &name, request)?;
        ui.select_project(&project);
        ui.service = Some(name.clone());
        let detail = match rollback {
            Some(from) => format!("{project} / {name} · v{from} 설정으로 복구 · v{number}"),
            None => format!("{project} / {name} · v{number} 배포"),
        };
        Ok((detail, Some(name)))
    }
}
