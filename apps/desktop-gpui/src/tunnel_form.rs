//! 모든 원격 변경은 대상과 외부 노출 범위를 보여 준 후 별도 확인을 받는다.
use super::super::tunnel_page::{Change, Job, Origin, Prompt};
use super::*;
use crate::cloudflare::tunnel::{self, Mode, Route};

impl Prompt {
    pub(in crate::dashboard) fn button(&self) -> &'static str {
        match self {
            Self::Confirm(..) => "확인 후 적용",
            Self::Pve => "게스트 조회",
            _ => "변경 내용 확인",
        }
    }
}
impl Dashboard {
    pub(super) fn prepare_tunnel(&self, d: &mut Dialog, p: &Prompt, cx: &mut App) -> bool {
        let t = &self.cloud.tunnels;
        let Some(zone) = &t.zone else { return false };
        if !self.cloud.writable() || self.cloud.busy.is_some() || t.failed {
            return false;
        }
        d.note = format!("Cloudflare  ·  {}", zone.name);
        match p {
            Prompt::New => {
                d.title = "원격 관리 터널 만들기".into();
                d.field("터널 이름", "", cx);
            }
            Prompt::Pve => {
                d.title = "Proxmox 게스트 조회".into();
                d.note="신뢰할 수 있는 HTTPS 주소(포트 포함)와 읽기 전용 토큰을 입력하세요. VM·LXC 목록과 선택한 게스트의 주소만 조회하며 이 창을 닫으면 인증 정보가 지워집니다.".into();
                d.field("Proxmox 주소", "https://", cx);
                d.field("토큰 ID (user@realm!name)", "", cx);
                d.fields
                    .push(("비밀 값", Input::secret(cx, "Proxmox API 토큰 비밀 값")));
            }
            Prompt::Add(source) => {
                d.title = "서비스 연결".into();
                d.field("하위 도메인 또는 전체 호스트 이름", "", cx);
                match source {
                    Origin::Manual => d.field("내부 서비스 주소", "http://", cx),
                    Origin::Docker(_, port, name) => {
                        d.note
                            .push_str(&format!("\nG10  ·  {name}  ·  게시 포트 {port}"));
                        d.choice("프로토콜", &["HTTP", "HTTPS"], "HTTP");
                    }
                    Origin::Guest(g, ip) => {
                        d.note.push_str(&format!("\n{}  ·  {ip}", g.label()));
                        d.field("서비스 포트", "80", cx);
                        d.choice("프로토콜", &["HTTP", "HTTPS"], "HTTP");
                    }
                }
                d.choice(
                    "공개 범위",
                    &["Access 인증 필수", "인터넷 공개"],
                    "Access 인증 필수",
                );
                d.note.push_str(
                    "\n인증을 사용하려면 Access에서 해당 호스트의 이메일 정책을 먼저 등록하세요.",
                );
            }
            Prompt::Edit(host, service) => {
                d.title = "내부 서비스 변경".into();
                d.note = format!("{host}\n기존 주소  ·  {service}");
                d.field("새 서비스 주소", service, cx);
            }
            Prompt::Repair(host, service) => {
                d.title = "누락된 CNAME 복구".into();
                d.note = format!("{host}  →  {service}");
                d.choice(
                    "공개 범위",
                    &["Access 인증 필수", "인터넷 공개"],
                    "Access 인증 필수",
                );
            }
            Prompt::Protect => {
                d.title = "Access 로그인 보호".into();
                d.note.push_str("\n정확히 일치하는 호스트에 허용 정책을 만들고 적용합니다. Cloudflare Zero Trust에서 로그인 방법을 먼저 설정하세요.");
                d.field("하위 도메인 또는 전체 호스트 이름", "", cx);
                d.field("허용 이메일 (쉼표로 구분)", "", cx);
            }
            Prompt::Emails(before) => {
                d.title = "허용 이메일 변경".into();
                d.note = before.host.clone();
                d.field("허용 이메일 (쉼표로 구분)", &before.emails, cx);
            }
            Prompt::Confirm(change) => {
                d.title = "실제 설정 변경 확인".into();
                let name = t.detail.as_ref().map_or("", |d| d.tunnel.name.as_str());
                let detail = match change {
                    Change::Create(s) => format!(
                        "터널 생성  ·  {s}\n기본 응답은 404입니다. 커넥터 설치와 서비스 연결은 별도입니다."
                    ),
                    Change::Delete(id, n) => format!(
                        "터널 삭제  ·  {n}\n{id}\n삭제 후 복원할 수 없습니다. 다른 도메인과 사설 경로의 사용 여부도 확인하세요."
                    ),
                    Change::Connector(op, _) => {
                        let action = match *op {
                            "install" => {
                                "설치  ·  호스트 네트워크를 사용하는 전용 Docker 컨테이너를 실행합니다. 기존 터널의 모든 경로가 G10에도 전달될 수 있습니다. 터널 토큰은 G10의 사용자 전용 파일에 저장합니다."
                            }
                            "start" => "시작  ·  터널 경로에 G10이 연결됩니다.",
                            "restart" => "재시작  ·  연결된 서비스가 잠시 중단될 수 있습니다.",
                            "stop" => "중지  ·  연결된 서비스가 중단될 수 있습니다.",
                            "remove" => {
                                "제거  ·  중지된 전용 컨테이너와 G10의 해당 토큰 파일을 제거합니다. Cloudflare 터널은 유지됩니다."
                            }
                            _ => return false,
                        };
                        format!("{name}\nG10 cloudflared {action}")
                    }
                    Change::Route(r, source) => {
                        let action = match r.mode {
                            Mode::Publish {
                                require_access: true,
                            }
                            | Mode::Repair {
                                require_access: true,
                            } => "이메일 인증 정책을 확인한 뒤 프록시 CNAME을 추가합니다.",
                            Mode::Publish { .. } | Mode::Repair { .. } => {
                                "프록시 CNAME을 추가합니다. Access 보호를 확인하지 않으므로 인터넷에서 누구나 접근할 수 있습니다."
                            }
                            Mode::Remove => {
                                "일치하는 프록시 CNAME과 터널 경로를 제거합니다. 서비스 연결이 끊기며 Access 정책은 유지됩니다."
                            }
                            Mode::Edit => {
                                "연결 대상이 즉시 바뀝니다. DNS와 기존 공개 범위는 유지됩니다."
                            }
                        };
                        let target = match source {
                            Origin::Manual => String::new(),
                            Origin::Docker(_, _, name) => format!("\nG10 Docker  ·  {name}"),
                            Origin::Guest(g, _) => format!("\n{}", g.label()),
                        };
                        format!("{name}{target}\n{}  →  {}\n\n{action}", r.host, r.service)
                    }
                    Change::Protect(host, list) => format!(
                        "Access 보호 시작  ·  {host}\n허용  ·  {list}\n기존 사용자의 접속이 제한될 수 있습니다."
                    ),
                    Change::Policy(old, Some(list)) => {
                        format!("{}\n기존  ·  {}\n변경  ·  {list}", old.host, old.emails)
                    }
                    Change::Policy(old, None) => format!(
                        "{}의 Access 앱과 전용 정책을 삭제합니다. 와일드카드 등 다른 연결이 있다면 서비스가 공개될 수 있습니다.",
                        old.host
                    ),
                };
                d.note.push_str(&format!("\n\n{detail}"));
            }
        }
        true
    }
    pub(super) fn submit_tunnel(
        &mut self,
        d: &Dialog,
        p: &Prompt,
        cx: &mut Context<Self>,
    ) -> Result<Option<Prompt>> {
        let t = &self.cloud.tunnels;
        let zone = t.zone.as_ref().ok_or(tunnel::CHANGED)?;
        if self.page != Page::Dns || !self.cloud.writable() || self.cloud.busy.is_some() || t.failed
        {
            return Err(tunnel::CHANGED);
        }
        let v = |i: usize| d.fields[i].1.read(cx).text.trim();
        let change = match p {
            Prompt::New => {
                if !tunnel::valid_name(v(0)) {
                    return Err("터널 이름은 영문, 숫자, 점, 밑줄, 하이픈 1~64자로 입력하세요.");
                }
                Change::Create(v(0).into())
            }
            Prompt::Protect => Change::Protect(
                tunnel::hostname(zone, v(0))?,
                tunnel::addresses(v(1))?.join(", "),
            ),
            Prompt::Emails(old) => {
                Change::Policy(old.clone(), Some(tunnel::addresses(v(0))?.join(", ")))
            }
            Prompt::Add(source) => {
                let host = tunnel::hostname(zone, v(0))?;
                let (service, choice) = match source {
                    Origin::Manual => (tunnel::origin(v(1))?, 0),
                    Origin::Docker(_, port, _) => (
                        tunnel::origin(&format!(
                            "{}://127.0.0.1:{port}",
                            d.chosen(0).to_lowercase()
                        ))?,
                        1,
                    ),
                    Origin::Guest(_, ip) => {
                        let port = v(1)
                            .parse::<u16>()
                            .map_err(|_| "서비스 포트를 확인하세요.")?;
                        let socket = std::net::SocketAddr::new(*ip, port);
                        (
                            tunnel::origin(&format!("{}://{socket}", d.chosen(0).to_lowercase()))?,
                            1,
                        )
                    }
                };
                Change::Route(
                    Route {
                        host,
                        service,
                        mode: Mode::Publish {
                            require_access: d.chosen(choice) == "Access 인증 필수",
                        },
                    },
                    source.clone(),
                )
            }
            Prompt::Edit(host, _) => Change::Route(
                Route {
                    host: host.clone(),
                    service: tunnel::origin(v(0))?,
                    mode: Mode::Edit,
                },
                Origin::Manual,
            ),
            Prompt::Repair(host, service) => Change::Route(
                Route {
                    host: host.clone(),
                    service: service.clone(),
                    mode: Mode::Repair {
                        require_access: d.chosen(0) == "Access 인증 필수",
                    },
                },
                Origin::Manual,
            ),
            Prompt::Pve => {
                let session = crate::proxmox_targets::ReadOnly::new(v(0), v(1), v(2))?;
                d.fields[2].1.update(cx, |f, c| f.set(String::new(), c));
                self.tunnel_job(Job::Connect(Arc::new(session)), cx);
                return Ok(None);
            }
            Prompt::Confirm(c) => {
                self.tunnel_job(Job::Apply(c.clone()), cx);
                return Ok(None);
            }
        };
        Ok(Some(Prompt::Confirm(change)))
    }
}
