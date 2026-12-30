use super::*;
use crate::cloudflare as cf;
use crate::lab::{Operation, Result, SYSTEMS};
use gpui::App;
#[path = "deployment_form.rs"]
mod deployment_form;
#[path = "dns_details.rs"]
mod dns_details;
#[path = "dns_form.rs"]
mod dns_form;
#[path = "dns_review.rs"]
mod dns_review;
#[path = "tunnel_form.rs"]
mod tunnel_form;
pub(super) use deployment_form::Request;

#[derive(Clone, Copy)]
pub(super) struct BotTemplate {
    name: &'static str,
    address: &'static str,
    format: &'static str,
}

const CUSTOM_AI: BotTemplate = BotTemplate {
    name: "",
    address: "",
    format: "Chat Completions",
};

#[derive(Clone)]
pub(super) enum Action {
    Host(Option<u32>),
    Guest(u32, Option<u32>),
    Node(u32),
    Power(u32, Operation),
    Copy(u32, bool),
    Restore(u32),
    Forget(u32),
    Container(String, Operation),
    Deployment(Request),
    Clean,
    Tunnel(Box<tunnel_page::Prompt>),
    CloudConnect,
    CloudDisconnect,
    CloudEdit(Arc<cf::Zone>, Option<Arc<cf::Record>>),
    CloudDetails(Arc<cf::Record>),
    CloudConfirm(Box<cf::Change>),
    Zone,
    Record(Option<usize>),
    RemoveRecord(usize),
    Open(u32, Page),
    Console(Option<String>),
    Reset,
    ClearChat,
    PickBot,
    ConfigureBot(Option<BotTemplate>),
    DisconnectBot,
}

impl Action {
    fn is_cloud_editor(&self) -> bool {
        use tunnel_page::Prompt;
        match self {
            Self::CloudEdit(..) => true,
            Self::Tunnel(p) => matches!(
                p.as_ref(),
                Prompt::New
                    | Prompt::Add(_)
                    | Prompt::Edit(..)
                    | Prompt::Repair(..)
                    | Prompt::Protect
                    | Prompt::Emails(_)
            ),
            _ => false,
        }
    }

    // 내용 검토와 실제 적용 버튼이 같은 위치에 나타나도 한 번의 연속 클릭으로 두 단계를 넘기지 않는다.
    fn accepts_submit_click(&self, count: usize) -> bool {
        match self {
            Self::CloudConfirm(_) | Self::CloudDisconnect => count == 1,
            Self::Tunnel(prompt) if matches!(prompt.as_ref(), tunnel_page::Prompt::Confirm(_)) => {
                count == 1
            }
            _ => true,
        }
    }
}

pub(super) struct Dialog {
    target: u32,
    action: Action,
    title: String,
    note: String,
    pub(super) fields: Vec<(&'static str, Entity<Input>)>,
    choices: Vec<(&'static str, Vec<&'static str>, usize)>,
    error: &'static str,
    editor: Option<Box<Dialog>>,
}

impl Dialog {
    fn field(&mut self, title: &'static str, value: impl ToString, cx: &mut App) {
        self.fields
            .push((title, Input::new(cx, title, &value.to_string(), false)));
    }
    fn choice(&mut self, title: &'static str, options: &[&'static str], selected: &str) {
        self.choices.push((
            title,
            options.to_vec(),
            options.iter().position(|s| *s == selected).unwrap_or(0),
        ));
    }
    fn chosen(&self, i: usize) -> &'static str {
        let (_, v, j) = &self.choices[i];
        v[*j]
    }
    pub(super) fn next_field(&self, w: &mut Window, cx: &mut App) {
        if self.fields.is_empty() {
            return;
        }
        let i = self
            .fields
            .iter()
            .position(|(_, f)| f.read(cx).focus.is_focused(w))
            .map_or(0, |i| (i + 1) % self.fields.len());
        let i = (0..self.fields.len())
            .map(|n| (n + i) % self.fields.len())
            .find(|index| self.show_dns_field(*index))
            .unwrap_or(0);
        w.focus(&self.fields[i].1.read(cx).focus.clone(), cx);
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|(_, f)| f.read(cx).composing())
    }
}

impl Dashboard {
    pub(super) fn act(
        &self,
        id: impl Into<gpui::ElementId>,
        title: &'static str,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(id, title, false)
            .border_1()
            .border_color(rgb(LINE))
            .on_click(cx.listener(move |this, _, w, cx| this.prompt(action.clone(), w, cx)))
    }
    fn enter_target(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Console(container) => self.open_shell(container.as_deref(), w, cx),
            Action::Open(id, page) => {
                w.focus(&self.focus, cx);
                if self.monitor.read(cx).lab.active != id {
                    self.switch_to(id, cx);
                    if self.monitor.read(cx).lab.active != id {
                        return;
                    }
                }
                if page == Page::Terminal {
                    self.open_shell(None, w, cx);
                } else {
                    self.navigate(page, cx);
                }
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn prompt(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        use Action::*;
        let model = self.monitor.clone();
        let mut d = Dialog {
            action: action.clone(),
            target: model.read(cx).lab.active,
            title: String::new(),
            note: String::new(),
            fields: vec![],
            choices: vec![],
            error: "",
            editor: None,
        };
        let h = model.read(cx).lab.current();
        d.note = format!("{} · 데모에만 반영됩니다.", h.name);
        match action {
            Tunnel(prompt) => {
                if self.page != Page::Dns || !self.prepare_tunnel(&mut d, &prompt, cx) {
                    return;
                }
            }
            CloudConnect | CloudDisconnect | CloudEdit(..) | CloudDetails(_) | CloudConfirm(_) => {
                if self.page != Page::Dns || !self.prepare_cloud_form(&mut d, action, cx) {
                    return;
                }
            }
            Open(_, _) | Console(_) => {
                let id = if let Open(id, _) = action { id } else { h.id };
                let lab = &model.read(cx).lab;
                let Ok(host) = lab.host(id) else {
                    return;
                };
                if let Ok(false) = lab.via_tunnel(id) {
                    self.enter_target(action, w, cx);
                    return;
                }
                d.title = format!("{} · Tunnel 연결", host.name);
                d.note =
                    "모의 비밀번호 demo를 입력하세요. 실제 계정 정보를 입력하지 마세요.".into();
                d.field("연습용 비밀번호 · demo", "", cx);
            }
            Host(id) => {
                let old = id.and_then(|id| model.read(cx).lab.host(id).ok()).cloned();
                d.title = if old.is_some() {
                    "서버 편집"
                } else {
                    "서버 추가"
                }
                .into();
                d.note = "연습용 이름과 주소를 사용하세요. 외부로 연결하지 않습니다.".into();
                d.field("이름", old.as_ref().map_or("", |o| &o.name), cx);
                d.field("주소 · 선택", old.as_ref().map_or("", |o| &o.address), cx);
                d.choice(
                    "유형",
                    &SYSTEMS,
                    old.as_ref().map_or(SYSTEMS[0], |o| o.kind),
                );
                d.choice(
                    "연결",
                    &["로컬", "Tailscale", "Cloudflare Tunnel"],
                    old.as_ref().map_or("로컬", |o| o.connection),
                );
                d.choice(
                    "Docker",
                    &["설치", "미설치"],
                    if old.as_ref().is_some_and(|o| !o.docker) {
                        "미설치"
                    } else {
                        "설치"
                    },
                );
            }
            Guest(node, id) => {
                let old = id.and_then(|id| model.read(cx).lab.host(id).ok()).cloned();
                d.title = if old.is_some() {
                    "게스트 편집"
                } else {
                    "VM · LXC 만들기"
                }
                .into();
                let Ok(host) = model.read(cx).lab.host(node) else {
                    return;
                };
                d.note = format!(
                    "{} · 최대 {}코어 / {} GiB · 정지 상태로 구성합니다.",
                    host.name, host.cores, host.ram
                );
                d.field("이름", old.as_ref().map_or("", |o| &o.name), cx);
                d.field("CPU 코어", old.as_ref().map_or(2, |o| o.cores), cx);
                d.field("메모리 GiB", old.as_ref().map_or(4, |o| o.ram), cx);
                if old.is_none() {
                    d.choice("게스트 유형", &["VM", "LXC"], "VM");
                }
                d.choice(
                    "Docker",
                    &["설치", "미설치"],
                    if old.as_ref().is_some_and(|o| !o.docker) {
                        "미설치"
                    } else {
                        "설치"
                    },
                );
            }
            Node(id) => {
                let Ok(n) = model.read(cx).lab.host(id).cloned() else {
                    return;
                };
                d.title = format!("{} · 노드 설정", n.name);
                d.note = "네트워크 · 방화벽 · 스토리지 모의 설정".into();
                d.field("브리지", n.bridge, cx);
                d.field("주소", n.address, cx);
                d.field("게이트웨이", n.gateway, cx);
                d.field("스토리지", n.storage, cx);
                d.field("용량 GB", n.capacity, cx);
                d.choice(
                    "방화벽",
                    &["켜짐", "꺼짐"],
                    if n.firewall { "켜짐" } else { "꺼짐" },
                );
                d.choice("인바운드", &["DROP", "REJECT", "ACCEPT"], n.policy);
            }
            Power(id, op) => {
                let Ok(o) = model.read(cx).lab.host(id) else {
                    return;
                };
                d.title = format!("{} · {} {}", o.name, o.kind, op.title());
                d.note = if op == Operation::Delete {
                    "대상과 연결된 복사본 및 터미널 기록도 함께 삭제됩니다."
                } else {
                    "게스트 안에서 실행 중인 모의 터미널이 종료될 수 있습니다."
                }
                .into();
            }
            Copy(id, backup) => {
                let Ok(o) = model.read(cx).lab.host(id) else {
                    return;
                };
                let tag = if backup { "백업" } else { "스냅샷" };
                d.title = format!("{} · {tag} 만들기", o.name);
                d.note = "현재 구성과 Docker 상태를 앱 종료 전까지 보관합니다.".into();
                d.field(
                    "기록 이름",
                    format!("{tag}-{}", model.read(cx).current().second),
                    cx,
                );
            }
            Forget(key) | Restore(key) => {
                let Some(copy) = model
                    .read(cx)
                    .lab
                    .copies
                    .iter()
                    .find(|p| p.id == key)
                    .cloned()
                else {
                    return;
                };
                let backup = copy.backup;
                let name = &copy.state.name;
                let delete = matches!(action, Forget(_));
                d.title = format!(
                    "{} · {}",
                    copy.label,
                    if delete {
                        "복사본 삭제"
                    } else if backup {
                        "새 게스트로 복원"
                    } else {
                        "스냅샷 복원"
                    }
                );
                d.note = format!(
                    "{name} · {}코어 / {} GiB · {}",
                    copy.state.cores,
                    copy.state.ram,
                    if delete {
                        "이 기록만 제거합니다."
                    } else if backup {
                        "기존 게스트를 유지합니다."
                    } else {
                        "현재 구성을 덮어씁니다. 먼저 중지하세요."
                    }
                );
                if backup && !delete {
                    d.field("새 이름", format!("{name}-copy"), cx);
                }
            }
            Deployment(request) => {
                if let Err(err) = request.form(&mut d, &model, cx) {
                    self.notice = err.into();
                    cx.notify();
                    return;
                }
            }
            Container(name, op) => {
                d.title = format!("{name} {}", op.title());
                d.note = format!("{} · 이 컨테이너를 {}하시겠습니까?", h.name, op.title());
            }
            Clean => {
                let names = self.clean_selection.join(", ");
                d.title = "Docker 정리".into();
                d.note = format!("{} · 선택한 항목을 삭제합니다. {names}", h.name);
            }
            Zone => {
                d.title = if model.read(cx).dns.connected {
                    "Cloudflare 연결 해제"
                } else {
                    "Cloudflare 데모 연결"
                }
                .into();
                d.note =
                    "example.test 영역을 사용합니다. 실제 로그인이나 DNS 변경은 없습니다.".into();
            }
            Record(index) => {
                let old = index
                    .and_then(|i| model.read(cx).dns.records.get(i))
                    .cloned();
                d.title = if old.is_some() {
                    "DNS 레코드 편집"
                } else {
                    "DNS 레코드 추가"
                }
                .into();
                d.note =
                    "example.test · 프록시 사용 시 TTL은 자동이며 TXT는 DNS 전용입니다.".into();
                d.field(
                    "이름 · @ 또는 하위 도메인",
                    old.as_ref().map_or("", |r| &r.name),
                    cx,
                );
                d.field("값", old.as_ref().map_or("", |r| &r.value), cx);
                d.field("TTL 초", old.as_ref().map_or(300, |r| r.ttl), cx);
                d.choice(
                    "유형",
                    &["A", "AAAA", "CNAME", "TXT"],
                    old.as_ref().map_or("A", |r| r.kind),
                );
                d.choice(
                    "라우팅",
                    &["DNS 전용", "프록시"],
                    if old.is_some_and(|r| r.proxy) {
                        "프록시"
                    } else {
                        "DNS 전용"
                    },
                );
            }
            RemoveRecord(i) => {
                let Some(r) = model.read(cx).dns.records.get(i) else {
                    return;
                };
                d.title = format!("{} · {} 삭제", r.kind, r.name);
                d.note = format!("example.test · {}", r.value);
            }
            PickBot => {
                d.title = "AI 추가".into();
                d.note = "직접 입력하거나 예시를 골라 연결 정보를 설정하세요.".into();
            }
            ConfigureBot(template) => {
                let (url, model, format) = if let Some(preset) = template {
                    d.title = "AI 추가".into();
                    d.note = "메시지를 전송할 때만 API를 호출합니다. 연결 정보는 창을 닫으면 사라집니다.".into();
                    d.field("표시 이름", preset.name, cx);
                    (preset.address, "", preset.format)
                } else {
                    let Some((name, api)) = self.chat.connection() else {
                        return;
                    };
                    d.title = format!("{name} 연결 설정");
                    d.note =
                        "변경하면 기존 대화가 지워집니다. 필요한 API 키는 다시 입력하세요.".into();
                    (api.endpoint(), api.model.as_str(), api.format)
                };
                d.fields.push((
                    "API 주소",
                    Input::new(cx, "신뢰하는 API의 전체 요청 주소", url, false),
                ));
                d.fields.push((
                    "모델 ID",
                    Input::new(cx, "JSON 봇은 생략 가능", model, false),
                ));
                d.fields
                    .push(("API 키", Input::secret(cx, "필요한 경우 입력하세요")));
                d.choice("API 형식", &crate::chat_api::FORMATS, format);
            }
            DisconnectBot => {
                let Some((name, _)) = self.chat.connection() else {
                    return;
                };
                d.title = format!("{name} 연결 해제");
                d.note = "이 AI의 설정과 대화가 사라집니다. 이미 전송한 요청은 취소되지 않습니다."
                    .into();
            }
            ClearChat => {
                let Some((name, _)) = self.chat.connection() else {
                    return;
                };
                d.title = format!("{name} 대화 지우기");
                d.note = "선택한 AI와 주고받은 메시지와 작성 중인 내용이 사라집니다.".into();
            }
            Reset => {
                d.title = "데모 초기화".into();
                d.note = "서버와 게스트, DNS, 설정, 터미널 및 작업 기록이 처음 상태로 돌아갑니다."
                    .into();
            }
        }
        if let Some((_, field)) = d.fields.first() {
            w.focus(&field.read(cx).focus.clone(), cx)
        } else {
            w.focus(&self.focus, cx)
        }
        self.form = Some(d);
        cx.notify();
    }

    fn save_dialog(&mut self, d: &Dialog, m: &mut Monitor, cx: &mut App) -> Result<()> {
        use Action::*;
        if m.lab.active != d.target {
            return Err("선택한 서버가 바뀌었습니다. 다시 시도하세요.");
        }
        let v: Vec<String> = d
            .fields
            .iter()
            .map(|(_, f)| f.read(cx).text.trim().to_owned())
            .collect();
        let number = |i: usize| v[i].parse::<u32>().map_err(|_| "숫자를 확인하세요.");
        let lab = &mut m.lab;
        let mut location = lab.current().name.clone();
        let mut detail = d.title.clone();
        let mut changed = None;
        match d.action.clone() {
            Tunnel(_) | CloudConnect | CloudDisconnect | CloudEdit(..) | CloudDetails(_)
            | CloudConfirm(_) => {
                return Err("Cloudflare에서 다시 선택하세요.");
            }
            Host(id) => {
                let address = &v[1];
                if !address.is_empty()
                    && (address.len() > 100
                        || !address
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || ".:-[]".contains(c)))
                {
                    return Err("계정 정보나 경로 없이 호스트 이름 또는 IP를 입력하세요.");
                }
                lab.validate_name(id.unwrap_or(0), &v[0])?;
                let id = if let Some(id) = id {
                    if d.chosen(0) != PVE && lab.hosts.iter().any(|h| h.parent == Some(id)) {
                        return Err("게스트가 남아 있는 Proxmox 노드의 유형은 변경할 수 없습니다.");
                    }
                    id
                } else {
                    lab.add(&v[0], d.chosen(0), None, 8, 16)?
                };
                let o = lab.get_mut(id)?;
                o.name = v[0].clone();
                o.address = if address.is_empty() {
                    format!("{}.local", o.name)
                } else {
                    address.clone()
                };
                o.kind = d.chosen(0);
                o.connection = d.chosen(1);
                o.docker = d.chosen(2) == "설치";
                if !o.docker {
                    o.cleanup = false;
                }
                location = o.name.clone();
                let active = lab.current();
                if active.id == id || active.parent == Some(id) {
                    self.shells.clear();
                    self.tab = 0;
                    self.clean_selection.clear();
                }
            }
            Guest(node, id) => {
                let cores = number(1)?;
                let ram = number(2)?;
                lab.validate_name(id.unwrap_or(0), &v[0])?;
                let n = lab.host(node)?;
                if cores > n.cores || ram > n.ram {
                    return Err("노드의 최대 자원을 초과합니다.");
                }
                let guest = if let Some(id) = id {
                    let o = lab.get_mut(id)?;
                    if o.running || o.parent != Some(node) {
                        return Err("게스트를 먼저 중지하세요.");
                    }
                    o.resources(cores, ram)?;
                    o.name = v[0].clone();
                    o.address = format!("{}.local", o.name);
                    id
                } else {
                    lab.add(&v[0], d.chosen(0), Some(node), cores, ram)?
                };
                let host = lab.get_mut(guest)?;
                host.docker = d.chosen(usize::from(id.is_none())) == "설치";
                if !host.docker {
                    host.cleanup = false;
                }
                self.node = node;
                self.guest = Some(guest);
                location = v[0].clone();
            }
            Node(id) => {
                let cap = number(4)?;
                let o = lab.get_mut(id)?;
                if v[..4]
                    .iter()
                    .any(|s| s.is_empty() || s.chars().count() > 48)
                    || !(o.used..=1000000).contains(&cap)
                {
                    return Err("모든 항목과 사용량 이상의 용량을 확인하세요.");
                }
                if v[2].parse::<std::net::IpAddr>().is_err() {
                    return Err("게이트웨이 IP를 확인하세요.");
                }
                o.bridge = v[0].clone();
                o.address = v[1].clone();
                o.gateway = v[2].clone();
                o.storage = v[3].clone();
                o.capacity = cap;
                o.firewall = d.chosen(0) == "켜짐";
                o.policy = d.chosen(1);
                location = o.name.clone();
            }
            Power(id, op) => {
                location = lab.host(id)?.name.clone();
                lab.change_state(id, op)?;
                self.shells.retain(|s| s.host != id);
                if op == Operation::Delete {
                    if self.guest == Some(id) {
                        self.guest = None;
                    }
                    if self.node == id {
                        self.guest = None;
                    }
                }
            }
            Copy(id, b) => {
                lab.copy(id, b, &v[0])?;
                location = lab.host(id)?.name.clone();
            }
            Forget(id) => {
                let copy = lab
                    .copies
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or("복사본이 없습니다.")?;
                location = lab.host(copy.source)?.name.clone();
                lab.copies.retain(|p| p.id != id);
            }
            Restore(id) => {
                let restored = lab.restore(id, v.first().map_or("", String::as_str))?;
                self.guest = Some(restored);
                location = lab.host(restored)?.name.clone();
            }
            Container(name, op) => {
                lab.current_mut().control(&name, op)?;
                changed = Some(name);
                if op == Operation::Delete {
                    self.selected = None;
                }
            }
            Deployment(request) => {
                (detail, changed) =
                    request.apply(d, &v, lab.current_mut(), &mut self.deployment)?;
            }
            Clean => {
                lab.current_mut().clean(&self.clean_selection)?;
                self.clean_selection.clear();
            }
            Zone => {
                m.dns.connected = !m.dns.connected;
                location = "Cloudflare".into();
            }
            Record(i) => {
                m.dns.save(
                    i,
                    crate::dns::Record {
                        kind: d.chosen(0),
                        name: v[0].clone(),
                        value: v[1].clone(),
                        proxy: d.chosen(1) == "프록시",
                        ttl: number(2)?,
                    },
                )?;
                location = format!("{} · example.test", v[0]);
            }
            RemoveRecord(i) => {
                if i >= m.dns.records.len() {
                    return Err("레코드가 없습니다.");
                }
                m.dns.records.remove(i);
                location = "example.test".into();
            }
            PickBot | ConfigureBot(_) | DisconnectBot | ClearChat => {
                return Err("대화를 다시 선택하세요.");
            }
            Reset => {
                self.chat = chat::Chat::default();
                *m = Monitor::demo();
                self.deployment = Default::default();
                self.shells.clear();
                self.node = 3;
                self.guest = None;
                self.clean_selection.clear();
                self.page = Page::Overview;
                self.chart.reset();
                self.selected = None;
                self.tab = 0;
                self.filter = 0;
                self.sort = 0;
                self.range = 60;
                self.search.update(cx, |f, c| f.set(String::new(), c));
                self.command.update(cx, |f, c| f.set(String::new(), c));
                self.fullscreen = false;
                return Ok(());
            }
            Open(_, _) | Console(_) => return Err("대상을 다시 선택하세요."),
        }
        if let Some(name) = changed.as_ref()
            && !matches!(d.action, Deployment(Request::Attach { .. }))
        {
            // 앞쪽 컨테이너 탭을 닫아도 명령을 보낸 서버 탭을 유지한다.
            let closing_current = self
                .shells
                .get(self.tab)
                .is_some_and(|s| s.host == d.target && s.container.as_ref() == Some(name));
            for i in (0..self.shells.len()).rev() {
                let s = &self.shells[i];
                if s.host == d.target && s.container.as_ref() == Some(name) {
                    self.shells.remove(i);
                    if i < self.tab {
                        self.tab -= 1;
                    }
                }
            }
            self.tab = self.tab.min(self.shells.len().saturating_sub(1));
            if closing_current {
                let draft = self
                    .shells
                    .get_mut(self.tab)
                    .map(|s| std::mem::take(&mut s.draft))
                    .unwrap_or_default();
                self.command.update(cx, |f, c| f.set(draft, c));
            }
        }
        lab.log(
            location,
            detail,
            changed.as_deref().map(|name| (d.target, name)),
        );
        Ok(())
    }

    fn review_cloud_change(
        &mut self,
        mut editor: Dialog,
        next: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt(next, w, cx);
        // 입력으로 돌아갈 때까지 원본을 한 단계만 둔다. 연결용 인증 입력은 대상에서 제외한다.
        if editor.action.is_cloud_editor()
            && let Some(review) = &mut self.form
        {
            editor.error = "";
            review.editor = Some(Box::new(editor));
        }
    }

    fn edit_cloud_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.form.as_mut().and_then(|review| review.editor.take()) {
            editor.next_field(w, cx);
            self.form = Some(*editor);
            cx.notify();
        }
    }

    pub(super) fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut d) = self.form.take() else {
            return;
        };
        if d.composing(cx) {
            self.form = Some(d);
            return;
        }
        if let Action::Tunnel(prompt) = &d.action {
            match self.submit_tunnel(&d, prompt, cx) {
                Ok(Some(next)) => {
                    self.review_cloud_change(d, Action::Tunnel(Box::new(next)), w, cx)
                }
                Ok(None) => w.focus(&self.focus, cx),
                Err(msg) => {
                    d.error = msg;
                    self.form = Some(d);
                }
            }
            cx.notify();
            return;
        }
        if matches!(
            d.action,
            Action::CloudConnect
                | Action::CloudDisconnect
                | Action::CloudEdit(..)
                | Action::CloudConfirm(_)
        ) {
            match self.submit_cloud_form(&d, cx) {
                Ok(Some(change)) => {
                    self.review_cloud_change(d, Action::CloudConfirm(Box::new(change)), w, cx)
                }
                Ok(None) => w.focus(&self.focus, cx),
                Err(message) => {
                    d.error = message;
                    self.form = Some(d);
                }
            }
            cx.notify();
            return;
        }
        if matches!(
            d.action,
            Action::ClearChat | Action::ConfigureBot(_) | Action::DisconnectBot
        ) {
            match d.action {
                Action::ConfigureBot(template) => {
                    let add = template.is_some();
                    let get = |i: usize| d.fields[i].1.read(cx).text.trim();
                    let idx = usize::from(add);
                    let config = crate::chat_api::Connection::new(
                        get(idx),
                        get(idx + 1),
                        d.chosen(0),
                        get(idx + 2),
                    );
                    let name = if add {
                        get(0).to_owned()
                    } else {
                        String::new()
                    };
                    if let Err(message) =
                        config.and_then(|cfg| self.chat.configure(&name, cfg, add, cx))
                    {
                        d.error = message;
                        self.form = Some(d);
                        cx.notify();
                        return;
                    }
                }
                Action::ClearChat => self.chat.clear(cx),
                Action::DisconnectBot => self.chat.disconnect(),
                _ => unreachable!(),
            }
            self.focus_chat(w, cx);
            cx.notify();
            return;
        }
        let result = match d.action {
            Action::Open(_, _) | Action::Console(_) => {
                if d.fields[0].1.read(cx).text != "demo" {
                    Err("모의 비밀번호는 demo입니다.")
                } else if self.monitor.read(cx).lab.active != d.target {
                    Err("선택한 서버가 바뀌었습니다.")
                } else {
                    self.enter_target(d.action, w, cx);
                    return;
                }
            }
            _ => self.monitor.clone().update(cx, |m, c| {
                let r = self.save_dialog(&d, m, c);
                if r.is_ok() {
                    c.notify();
                }
                r
            }),
        };
        if let Err(err) = result {
            d.error = err;
            self.form = Some(d);
        } else {
            if self.page == Page::Terminal
                && let Some(shell) = self.shells.get_mut(self.tab)
            {
                shell.write(format!("{} 완료", d.title));
            }
            self.notice = format!("{} 완료", d.title);
            if self.page == Page::Terminal && !self.shells.is_empty() {
                w.focus(&self.command.read(cx).focus.clone(), cx);
            } else {
                w.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }
}

impl Dashboard {
    pub(super) fn cancel_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog {
            action: Action::CloudDetails(record),
            ..
        }) = self.form.take()
            && self.return_to_dns_search(&record.id, w, cx)
        {
            cx.notify();
            return;
        }
        if self.page == Page::Chat {
            self.focus_chat(w, cx);
        } else if self.page == Page::Terminal {
            w.focus(&self.command.read(cx).focus.clone(), cx);
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    fn ai_choices(&self, cx: &Context<Self>) -> Div {
        let examples = [
            BotTemplate {
                name: "Grok Bot",
                address: "https://api.x.ai/v1/responses",
                format: "Responses",
            },
            BotTemplate {
                name: "Dots",
                address: "https://api.openai.com/v1/responses",
                format: "Responses",
            },
            BotTemplate {
                name: "Duet",
                address: "https://api.anthropic.com/v1/messages",
                format: "Claude Messages",
            },
        ];
        let pick = |preset: BotTemplate| {
            cx.listener(move |this, _: &ClickEvent, w, cx| {
                this.prompt(Action::ConfigureBot(Some(preset)), w, cx)
            })
        };
        col()
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                row()
                    .id("ai-custom")
                    .role(gpui::Role::Button)
                    .aria_label("직접 입력")
                    .cursor_pointer()
                    .bg(rgb(BLUE_BG))
                    .hover(|s| s.bg(rgb(0xdde9ff)))
                    .px(px(14.))
                    .py(px(13.))
                    .gap(px(10.))
                    .rounded(px(10.))
                    .child(icon("M12 4v16 M4 12h16", CPU, 17.))
                    .child(bold("직접 입력", 14.).text_color(rgb(CPU)))
                    .child(label("호환 API · Ollama · JSON 봇", 12., MUTED).ml_auto())
                    .child(icon("M9 5l7 7-7 7", CPU, 15.))
                    .on_click(pick(CUSTOM_AI)),
            )
            .child(label("API 주소가 포함된 예시", 12., MUTED).mt(px(8.)))
            .children(examples.map(|preset| {
                row()
                    .id(preset.name)
                    .role(gpui::Role::Button)
                    .aria_label(preset.name)
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(LINE))
                    .rounded(px(8.))
                    .hover(|s| s.bg(rgb(0xf4f7fb)))
                    .px(px(14.))
                    .h(px(40.))
                    .gap(px(8.))
                    .child(bold(preset.name, 13.))
                    .child(label(preset.address, 12., MUTED).ml_auto())
                    .child(icon("M9 5l7 7-7 7", MUTED, 15.))
                    .on_click(pick(preset))
            }))
    }

    pub(super) fn dialog(&self, d: &Dialog, cx: &Context<Self>) -> Div {
        let deploying = matches!(d.action, Action::Deployment(Request::Configure { .. }));
        let cloud_connect = matches!(d.action, Action::CloudConnect);
        let inline =
            deploying || matches!(d.action, Action::ConfigureBot(_) | Action::CloudEdit(..));
        let dismiss = |id| {
            div()
                .id(id)
                .size_full()
                .on_click(cx.listener(|this, _, w, cx| this.cancel_dialog(w, cx)))
        };
        let comparison = d.dns_comparison();
        let details = matches!(d.action, Action::CloudDetails(_));
        let pane = card()
            .w(px(if inline || comparison.is_some() {
                580.
            } else {
                490.
            }))
            .when(details || comparison.is_some(), |v| v.max_w(relative(0.95)))
            .max_h(relative(0.92))
            .overflow_hidden()
            .child(
                col()
                    .id("form-body")
                    .overflow_y_scroll()
                    .p(px(if deploying { 16. } else { 22. }))
                    .gap(px(if deploying { 8. } else { 14. }))
                    .child(bold(d.title.clone(), 17.))
                    .map(|v| match &d.action {
                        Action::CloudDetails(record) => v.child(dns_details::view(record, cx)),
                        _ => v.child(label(d.note.clone(), 13., MUTED)),
                    })
                    .when_some(comparison, |v, (before, after)| {
                        v.child(dns_review::comparison(before, after))
                    })
                    .when(cloud_connect, |v| {
                        v.child(
                            button("cf-token", "Cloudflare에서 API 토큰 만들기 ↗", true)
                                .role(gpui::Role::Button)
                                .aria_label("Cloudflare에서 API 토큰 만들기")
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://dash.cloudflare.com/profile/api-tokens")
                                }),
                        )
                    })
                    .when(matches!(d.action, Action::PickBot), |r| {
                        r.child(self.ai_choices(cx))
                    })
                    .children(
                        d.fields
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| d.show_dns_field(*i))
                            .map(|(_, (name, field))| {
                                if inline {
                                    return row()
                                        .flex_shrink_0()
                                        .child(label(*name, 13., MUTED).w(px(84.)))
                                        .child(div().flex_1().min_w_0().child(field.clone()));
                                }
                                col()
                                    .gap(px(5.))
                                    .flex_shrink_0()
                                    .child(label(*name, 12., MUTED))
                                    .child(field.clone())
                            }),
                    )
                    .children(
                        d.choices
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| {
                                *i != 1
                                    || !matches!(d.action, Action::CloudEdit(..))
                                    || d.dns_proxy_available()
                            })
                            .map(|(i, (name, choices, selected))| {
                                col()
                                    .when(inline, |s| s.flex_row().items_center())
                                    .gap(px(5.))
                                    .flex_shrink_0()
                                    .child(
                                        label(*name, 12., MUTED)
                                            .when(inline, |s| s.text_size(px(13.)).w(px(79.))),
                                    )
                                    .child(
                                        row()
                                            .gap(px(5.))
                                            .flex_wrap()
                                            .when(inline, |s| s.flex_1())
                                            .children(choices.iter().enumerate().map(
                                                move |(j, c)| {
                                                    let active = j == *selected;
                                                    button(("choice", i * 16 + j), c, active)
                                                        .when(cloud_connect, |s| {
                                                            // macOS는 일반 버튼의 AXSelected를 전달하지 않는다.
                                                            let state = if active {
                                                                " · 선택됨"
                                                            } else {
                                                                ""
                                                            };
                                                            s.role(gpui::Role::Button)
                                                                .aria_label(format!("{c}{state}"))
                                                                .aria_selected(active)
                                                        })
                                                        .when(inline, |s| s.px(px(7.)))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(form) = &mut this.form {
                                                                    form.choices[i].2 = j;
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                },
                                            )),
                                    )
                            }),
                    )
                    .min_h_0(),
            )
            .child(
                col()
                    .flex_shrink_0()
                    .px(px(22.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .when(!d.error.is_empty(), |el| {
                        el.child(label(d.error, 13., 0xb22e36).mb(px(5.)))
                    })
                    .child(
                        row()
                            .justify_end()
                            .gap(px(9.))
                            .pt(px(3.))
                            .flex_shrink_0()
                            .when(details && !d.note.is_empty(), |r| {
                                r.child(label(d.note.clone(), 12., GREEN).mr_auto())
                            })
                            .when(d.editor.is_some(), |r| {
                                r.child(
                                    button("edit-cloud-change", "입력 수정", false)
                                        .mr_auto()
                                        .on_click(cx.listener(
                                            |this, event: &ClickEvent, w, cx| {
                                                if event.click_count() == 1 {
                                                    this.edit_cloud_change(w, cx);
                                                }
                                            },
                                        )),
                                )
                            })
                            .child(
                                button(
                                    "cancel",
                                    if matches!(d.action, Action::CloudDetails(_)) {
                                        "닫기"
                                    } else {
                                        "취소"
                                    },
                                    false,
                                )
                                .when(cloud_connect, |s| {
                                    s.role(gpui::Role::Button).aria_label("취소")
                                })
                                .on_click(cx.listener(|this, _, w, cx| this.cancel_dialog(w, cx))),
                            )
                            .when(
                                !matches!(d.action, Action::PickBot | Action::CloudDetails(_)),
                                |r| {
                                    r.child(
                                        button(
                                            "confirm",
                                            if let Some(text) = d.cloud_button() {
                                                text
                                            } else if matches!(
                                                d.action,
                                                Action::Deployment(Request::Configure { .. })
                                            ) {
                                                "배포"
                                            } else if matches!(
                                                d.action,
                                                Action::ConfigureBot(Some(_))
                                            ) {
                                                "추가"
                                            } else if d.fields.is_empty() {
                                                "확인"
                                            } else if matches!(
                                                d.action,
                                                Action::Console(_) | Action::Open(_, _)
                                            ) {
                                                "연결"
                                            } else {
                                                "적용"
                                            },
                                            true,
                                        )
                                        .when(cloud_connect, |s| {
                                            s.role(gpui::Role::Button).aria_label("연결")
                                        })
                                        .on_click(
                                            cx.listener(|this, event: &ClickEvent, w, cx| {
                                                if this.form.as_ref().is_some_and(|form| {
                                                    form.action
                                                        .accepts_submit_click(event.click_count())
                                                }) {
                                                    this.submit(w, cx)
                                                }
                                            }),
                                        ),
                                    )
                                },
                            ),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x142133).alpha(0.35))
            .flex()
            .items_center()
            .justify_center()
            .child(dismiss("form-shade").absolute().inset_0())
            .child(pane.occlude())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cloud_editors_can_be_reopened_from_review() {
        use tunnel_page::{Origin, Prompt};
        let tunnel = |p| Action::Tunnel(Box::new(p));
        let zone = Arc::new(cf::Zone {
            id: "a".repeat(32),
            name: "example.com".into(),
            status: "active".into(),
            account: None,
        });
        for action in [
            Action::CloudEdit(zone, None),
            tunnel(Prompt::New),
            tunnel(Prompt::Add(Origin::Manual)),
            tunnel(Prompt::Edit("app".into(), "http://localhost".into())),
            tunnel(Prompt::Repair("app".into(), "http://localhost".into())),
            tunnel(Prompt::Protect),
        ] {
            assert!(action.is_cloud_editor());
        }
        for action in [
            Action::CloudConnect,
            Action::CloudDisconnect,
            tunnel(Prompt::Pve),
            tunnel(Prompt::Confirm(tunnel_page::Change::Create("lab".into()))),
            Action::ConfigureBot(None),
            Action::Zone,
        ] {
            assert!(!action.is_cloud_editor());
        }
    }

    #[test]
    fn requires_a_separate_click_only_for_final_cloud_changes() {
        let zone = Arc::new(cf::Zone {
            id: "a".repeat(32),
            name: "example.com".into(),
            status: "active".into(),
            account: None,
        });
        let change = cf::Change {
            zone: zone.as_ref().clone(),
            before: None,
            after: Some(cf::Fields {
                kind: "A".into(),
                name: "web.example.com".into(),
                content: "192.0.2.1".into(),
                ttl: 1,
                proxied: Some(false),
                priority: None,
            }),
        };
        let tunnel = |p| Action::Tunnel(Box::new(p));
        for action in [
            Action::CloudConfirm(Box::new(change)),
            Action::CloudDisconnect,
            tunnel(tunnel_page::Prompt::Confirm(tunnel_page::Change::Create(
                "lab".into(),
            ))),
        ] {
            assert!(action.accepts_submit_click(1));
            for count in [0, 2, 3] {
                assert!(!action.accepts_submit_click(count));
            }
        }
        for action in [
            Action::CloudEdit(zone, None),
            tunnel(tunnel_page::Prompt::New),
            Action::Zone,
        ] {
            assert!(action.accepts_submit_click(2));
        }
    }
}
