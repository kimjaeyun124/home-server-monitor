use super::*;
use gpui::App;
#[path = "project_branches.rs"]
mod branches;
#[path = "project_discard.rs"]
mod discard;
use discard::Leave;
#[path = "project_compose_variables.rs"]
mod compose_variables;
#[path = "project_validation.rs"]
mod validation;
#[path = "project_variable_find.rs"]
mod variable_find;
#[path = "project_variable_paste.rs"]
mod variable_paste;

struct Variable {
    key: Entity<Input>,
    value: Entity<Input>,
    saved: bool,
}

impl Variable {
    fn new(key: &str, cx: &mut App) -> Self {
        Self {
            key: Input::new(cx, "환경 변수 이름", key, false),
            value: Input::strict_secret(
                cx,
                if key.is_empty() {
                    "값"
                } else {
                    "비워 두면 저장된 값 유지"
                },
            ),
            saved: !key.is_empty(),
        }
    }
}

pub(super) struct Editor {
    name: Entity<Input>,
    existing: bool,
    generation: String,
    kind: Kind,
    source: Entity<Input>,
    branch: Entity<Input>,
    picker: Option<branches::Picker>,
    branch_source: String,
    checked_repository: bool,
    reviewed: bool,
    file: Entity<Input>,
    port: Entity<Input>,
    internal: Entity<Input>,
    domain: Entity<Input>,
    binding_anchor: Option<gpui::ScrollAnchor>,
    https: bool,
    auto: bool,
    variables: Vec<Variable>,
    finder: Option<variable_find::Finder>,
    paste: Option<variable_paste::Preview>,
    yaml: Option<String>,
    references: Option<compose_variables::Inspector>,
    yaml_focus: gpui::FocusHandle,
    stored_yaml: bool,
    discard: Option<discard::Review>,
    reveal_focus: std::cell::Cell<bool>,
}

// 주소를 비교할 때만 전송 방식과 .git 접미사를 제외한다. 배포할 주소는 그대로 둔다.
pub(super) fn github_path(source: &str) -> Option<&str> {
    if !validation::github(source) {
        return None;
    }
    let path = source
        .strip_prefix("https://github.com/")
        .or_else(|| source.strip_prefix("git@github.com:"))?;
    let path = path
        .rsplit_once('.')
        .filter(|(_, suffix)| suffix.eq_ignore_ascii_case("git"))
        .map_or(path, |(base, _)| base);
    (!path.ends_with('/') && !path.ends_with("/.")).then_some(path)
}

fn default_file(kind: Kind) -> &'static str {
    if kind == Kind::Git {
        "Dockerfile"
    } else {
        "compose.yaml"
    }
}

fn text(field: &Entity<Input>, cx: &App) -> String {
    field.read(cx).text.trim().to_string()
}

fn replace_yaml(
    yaml: &mut Option<String>,
    references: &mut Option<compose_variables::Inspector>,
    clipboard: Option<String>,
) -> Result<(), &'static str> {
    let next = clipboard.unwrap_or_default();
    if next.len() > 128 * 1024 {
        return Err("Compose YAML은 최대 128 KiB까지 붙여넣을 수 있습니다.");
    }
    if next.trim().is_empty() {
        return Err("클립보드에서 Compose YAML을 찾지 못했습니다.");
    }
    if next.contains('\0') {
        return Err("Compose YAML에서 NUL 문자를 제거한 뒤 다시 붙여넣으세요.");
    }
    if yaml.as_ref() != Some(&next) {
        *yaml = Some(next);
        *references = None;
    }
    Ok(())
}

struct RoutePreview {
    url: Option<String>,
    destination: String,
}

// 양식의 포트 설정만 예고한다. 실제 바인딩과 DNS, 인증서 상태는 알 수 없다.
fn route_preview(
    kind: Kind,
    internal: &str,
    port: &str,
    host: &str,
    https: bool,
) -> (Option<RoutePreview>, &'static str) {
    if https && host.is_empty() {
        return (
            None,
            "도메인과 서버 로컬 포트를 지정하면 HTTPS 경로가 표시됩니다.",
        );
    }
    if !host.is_empty() && !validation::domain(host) {
        return (None, "도메인을 확인하면 예상 경로가 표시됩니다.");
    }
    let Ok(port) = validation::server_port(port, !host.is_empty()) else {
        return (None, "서버 로컬 포트를 확인하면 예상 경로가 표시됩니다.");
    };
    if kind.compose() && host.is_empty() {
        return (
            None,
            "게시 포트는 Compose 파일에서 설정합니다. 도메인을 쓰려면 서버 로컬 포트도 입력하세요.",
        );
    }
    if port == 0 {
        return (
            None,
            "서버 로컬 포트를 비워 두면 컨테이너 포트를 서버에 게시하지 않습니다.",
        );
    }
    let mut path = RoutePreview {
        url: None,
        destination: format!("127.0.0.1:{port}"),
    };
    if !kind.compose() {
        let Ok(internal) = validation::internal_port(internal) else {
            return (None, "컨테이너 포트를 확인하면 예상 경로가 표시됩니다.");
        };
        path.destination
            .push_str(&format!("  →  컨테이너 {internal}"));
    }
    if host.is_empty() {
        return (Some(path), "서버 내부에서만 접속할 수 있습니다.");
    }
    let scheme = if https { "https" } else { "http" };
    path.url = Some(format!("{scheme}://{}", host.to_ascii_lowercase()));
    let note = match (kind.compose(), https) {
        (true, true) => {
            "Compose에 같은 로컬 포트를 TCP로 게시하세요. Caddy가 인증서를 발급·갱신합니다."
        }
        (true, false) => {
            "Compose에 같은 로컬 포트를 TCP로 게시하세요. HTTP 연결에는 인증서를 쓰지 않습니다."
        }
        (false, true) => "DNS를 서버에 연결하세요. Caddy가 HTTPS 인증서를 발급·갱신합니다.",
        (false, false) => "HTTP 연결은 암호화되지 않습니다. 인증서가 필요하면 HTTPS를 켜세요.",
    };
    (Some(path), note)
}

impl Editor {
    fn route_note(&self, cx: &App) -> Div {
        let (path, note) = route_preview(
            self.kind,
            self.internal.read(cx).text.trim(),
            self.port.read(cx).text.trim(),
            self.domain.read(cx).text.trim(),
            self.https,
        );
        col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .when_some(path, |view, path| {
                view.child(
                    row()
                        .gap(px(6.))
                        .child(bold("예상 경로", 12.).flex_shrink_0())
                        .when_some(path.url, |r, url| {
                            // 도메인이 길어도 연결할 포트는 남기고 전체 주소는 도구 설명에 보여 준다.
                            let tip = url
                                .as_bytes()
                                .chunks(54)
                                .filter_map(|part| std::str::from_utf8(part).ok())
                                .collect::<Vec<_>>()
                                .join("\n");
                            r.child(
                                bold(url, 13.)
                                    .text_color(rgb(CPU))
                                    .min_w_0()
                                    .id("project-route")
                                    .truncate()
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| console::ToolLabel(tip.clone().into())).into()
                                    }),
                            )
                            .child(label("→", 13., MUTED).flex_shrink_0())
                        })
                        .child(bold(path.destination, 13.).flex_shrink_0()),
                )
            })
            .child(label(note, 12., MUTED))
    }

    fn new_spec() -> Spec {
        Spec {
            file: default_file(Kind::Git).into(),
            branch: "main".into(),
            internal: 80,
            ..Default::default()
        }
    }

    pub(super) fn cancel_discard(&mut self) {
        self.discard = None;
    }

    pub(super) fn new(project: Option<&Project>, cx: &mut App) -> Self {
        let old = project.and_then(|p| p.config.as_ref());
        let default = Self::new_spec();
        let spec = old.unwrap_or(&default);
        Self {
            name: Input::new(
                cx,
                "예시  my-service",
                project.map_or("", |p| p.name.as_str()),
                false,
            ),
            existing: project.is_some(),
            generation: spec.generation.clone(),
            kind: spec.kind,
            source: Input::new(
                cx,
                if spec.kind == Kind::Image {
                    "nginx:alpine"
                } else {
                    "https://github.com/owner/repo.git"
                },
                &spec.source,
                false,
            ),
            branch: Input::new(cx, "main", &spec.branch, false),
            picker: None,
            branch_source: String::new(),
            checked_repository: false,
            reviewed: false,
            file: Input::new(cx, "저장소의 상대 경로", &spec.file, false),
            internal: Input::new(cx, "80", &spec.internal.to_string(), false),
            port: Input::new(
                cx,
                "선택 · 1024~65535",
                &if spec.port > 0 {
                    spec.port.to_string()
                } else {
                    String::new()
                },
                false,
            ),
            domain: Input::new(cx, "선택 · app.example.com", &spec.domain, false),
            binding_anchor: None,
            https: spec.https,
            auto: spec.auto,
            finder: None,
            paste: None,
            variables: spec.env.keys().map(|k| Variable::new(k, cx)).collect(),
            yaml: None,
            references: None,
            yaml_focus: cx.focus_handle(),
            stored_yaml: spec.kind == Kind::Yaml,
            discard: None,
            reveal_focus: Default::default(),
        }
    }

    pub(super) fn tab(&self, reverse: bool, w: &mut Window, cx: &mut Context<Dashboard>) -> bool {
        if self.discard.is_some() || self.branch_picker(cx).is_some() || self.finder.is_some() {
            return true;
        }
        let mut fields = Vec::new();
        if !self.existing {
            fields.push(&self.name);
        }
        if self.kind != Kind::Yaml {
            fields.push(&self.source);
        }
        if self.kind.repository() {
            fields.extend([&self.branch, &self.file]);
        }
        if !self.kind.compose() {
            fields.push(&self.internal);
        }
        fields.extend([&self.port, &self.domain]);
        for var in &self.variables {
            if !var.saved {
                fields.push(&var.key);
            }
            fields.push(&var.value);
        }
        let current = fields.iter().position(|f| f.read(cx).focus.is_focused(w));
        if current.is_some_and(|i| fields[i].read(cx).composing()) {
            // 입력기로 Tab이 전달되면 조합 범위가 제어 문자로 대체될 수 있다.
            return true;
        }
        let Some(next) = next_field(current, fields.len(), reverse) else {
            return false;
        };
        self.reveal_focus.set(true);
        w.focus(&fields[next].read(cx).focus.clone(), cx);
        cx.notify();
        true
    }

    pub(super) fn jump_issue(&self, reverse: bool, w: &mut Window, cx: &mut Context<Dashboard>) {
        if self.discard.is_some() || self.branch_picker(cx).is_some() || self.finder.is_some() {
            return;
        }
        let hints = validation::Hints::read(self, cx, self.reviewed);
        // 수정 직후 현재 입력이 오류 목록에서 빠져도 바로 그 자리에서 이어 간다.
        let fields = [
            &self.name,
            &self.source,
            &self.branch,
            &self.file,
            &self.internal,
            &self.port,
            &self.domain,
        ]
        .into_iter()
        .chain(self.variables.iter().flat_map(|v| [&v.key, &v.value]));
        let mut before = 0;
        let mut on_issue = false;
        for field in fields {
            let input = field.read(cx);
            let focus = if self.kind == Kind::Yaml && field == &self.source {
                &self.yaml_focus
            } else {
                &input.focus
            };
            let issue = hints.targets.get(before) == Some(focus);
            if focus.is_focused(w) {
                if input.composing() {
                    return;
                }
                on_issue = issue;
                break;
            }
            before += usize::from(issue);
        }
        let Some(next) = issue_position(before, on_issue, hints.count(), reverse) else {
            return;
        };
        self.reveal_focus.set(true);
        w.focus(&hints.targets[next], cx);
        cx.notify();
    }

    fn request(&self, cx: &App) -> Result<Request, &'static str> {
        let name = text(&self.name, cx);
        validation::project_name(&name)?;
        let mut spec = Spec {
            kind: self.kind,
            domain: text(&self.domain, cx).to_ascii_lowercase(),
            https: self.https,
            ..Default::default()
        };
        if self.kind == Kind::Yaml {
            if !self.stored_yaml && self.yaml.is_none() {
                return Err("Compose YAML을 붙여넣으세요.");
            }
            spec.yaml = self.yaml.clone();
        } else {
            spec.source = text(&self.source, cx);
            if spec.source.is_empty() {
                return Err("저장소 또는 이미지 주소가 필요합니다.");
            }
            if self.kind.repository() {
                if !spec.source.starts_with("https://github.com/")
                    && !spec.source.starts_with("git@github.com:")
                {
                    return Err(
                        "GitHub HTTPS 또는 git@github.com:owner/repo.git 주소를 사용하세요.",
                    );
                }
                spec.file = text(&self.file, cx);
                spec.branch = text(&self.branch, cx);
                spec.auto = self.auto;
                if spec.file.is_empty() || spec.branch.is_empty() {
                    return Err("브랜치와 파일 경로를 입력하세요.");
                }
            } else if self.kind == Kind::Image {
                validation::image_reference(&spec.source)?;
            }
        }
        if !self.kind.compose() {
            spec.internal = validation::internal_port(&text(&self.internal, cx))?;
        }
        spec.port = validation::server_port(&text(&self.port, cx), !spec.domain.is_empty())?;
        if spec.https && spec.domain.is_empty() {
            return Err("HTTPS 도메인을 입력하세요.");
        }
        for var in &self.variables {
            let key = text(&var.key, cx);
            let value = var.value.read(cx);
            if let Some(issue) = value.rejection() {
                return Err(issue);
            }
            let val = &value.text;
            if key.is_empty() || spec.env.contains_key(&key) {
                return Err("환경 변수 이름은 비워 두거나 중복할 수 없습니다.");
            }
            spec.env
                .insert(key, (!var.saved || !val.is_empty()).then(|| val.clone()));
        }
        Ok(Request::Publish {
            name,
            generation: self.generation.clone(),
            spec: Box::new(spec),
        })
    }
}

fn issue_position(before: usize, on_issue: bool, count: usize, reverse: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(if reverse {
        before.checked_sub(1).unwrap_or(last)
    } else {
        (before + usize::from(on_issue)) % count
    })
}

fn next_field(current: Option<usize>, len: usize, reverse: bool) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match (reverse, current) {
        (true, Some(i)) if i > 0 => i - 1,
        (true, _) => last,
        (false, Some(i)) if i < last => i + 1,
        (false, _) => 0,
    })
}

// 화면 안에 있는 입력 칸은 제자리에 둔다. 화면을 벗어날 때만 제목까지 드러낸다.
fn show_field(scroll: gpui::ScrollHandle, issue: bool) -> impl IntoElement {
    gpui::canvas(
        move |bounds, w, _| {
            let view = scroll.bounds();
            let top = view.top() + px(8.) - bounds.top();
            // 포트와 도메인처럼 한 행에 안내가 여러 개 붙을 수 있다.
            let shift = if issue && (top > px(0.) || bounds.bottom() + px(110.) > view.bottom()) {
                // 긴 양식에서 돌아올 때 앞쪽 버튼이나 직전 변수도 함께 볼 수 있게 한다.
                top + ((view.size.height - bounds.size.height - px(126.)) * 0.5).max(px(0.))
            } else {
                top.max(px(0.)) + (view.bottom() - px(8.) - bounds.bottom()).min(px(0.))
            };
            if shift != px(0.) {
                scroll.set_offset(scroll.offset() + gpui::point(px(0.), shift));
                w.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

impl Dashboard {
    pub(super) fn return_to_variable(
        &mut self,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = &self.projects;
        let Some(Request::Publish { spec, .. }) = &p.pending else {
            return;
        };
        let Some(edit) = &p.edit else { return };
        if !matches!(spec.env.get(name), Some(Some(_))) {
            return;
        }
        let Some(row) = edit.variables.iter().find(|v| text(&v.key, cx) == name) else {
            return;
        };
        let input = if row.saved { &row.value } else { &row.key };
        let focus = input.read(cx).focus.clone();
        edit.reveal_focus.set(true);
        self.back_from_project_review(w, cx);
        w.focus(&focus, cx);
    }

    pub(super) fn apply_port_candidate(
        &mut self,
        port: u16,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = &self.projects;
        let (Some(Request::Publish { name, spec, .. }), Some(edit), Some(list)) =
            (&p.pending, &p.edit, &p.list)
        else {
            return;
        };
        if p.busy
            || p.unconfirmed
            || text(&edit.name, cx) != *name
            || text(&edit.port, cx).parse::<u16>().ok() != Some(spec.port)
            || project_review::port_candidate(list, name, spec) != Some(port)
        {
            return;
        }
        edit.port
            .update(cx, |field, cx| field.set(port.to_string(), cx));
        self.return_to_binding(project_review::Binding::Port, w, cx);
    }

    pub(super) fn return_to_binding(
        &mut self,
        binding: project_review::Binding,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.projects.pending, Some(Request::Publish { .. })) {
            return;
        }
        let Some(edit) = &mut self.projects.edit else {
            return;
        };
        let field = match binding {
            project_review::Binding::Domain => &edit.domain,
            project_review::Binding::Port => &edit.port,
        };
        let anchor = gpui::ScrollAnchor::for_handle(self.projects.scroll.clone());
        edit.binding_anchor = Some(anchor.clone());
        self.projects.pending = None;
        self.projects.review_origin = None;
        w.focus(&field.read(cx).focus.clone(), cx);
        w.on_next_frame(move |w, cx| anchor.scroll_to(w, cx));
        cx.notify();
    }

    fn edit_project(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Editor, &mut App)) {
        if let Some(edit) = self.projects.edit.as_mut() {
            change(edit, cx);
            self.projects.error.clear();
            cx.notify();
        }
    }
    fn apply_leave(&mut self, action: Leave, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Leave::Cancel => {
                self.projects.edit = None;
                self.projects.reset_info();
                cx.notify();
            }
            Leave::PasteYaml => {
                let p = &mut self.projects;
                let Some(edit) = &mut p.edit else { return };
                if edit.kind != Kind::Yaml || p.busy || p.pending.is_some() {
                    return;
                }
                // 확인 대기 중에는 클립보드를 읽거나 YAML 사본을 보관하지 않는다.
                let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
                match replace_yaml(&mut edit.yaml, &mut edit.references, clipboard) {
                    Ok(()) => p.error.clear(),
                    Err(message) => p.error = message.into(),
                }
                edit.reveal_focus.set(true);
                w.focus(&edit.yaml_focus, cx);
                cx.notify();
                return;
            }
            Leave::Remove { index, key } => self.edit_project(cx, |edit, _| {
                // 같은 위치에 다른 행이 들어왔으면 이전 확인을 적용하지 않는다.
                if edit
                    .variables
                    .get(index)
                    .is_some_and(|row| row.key.entity_id() == key)
                {
                    edit.variables.remove(index);
                }
            }),
            Leave::Switch(kind) => self.edit_project(cx, |editor, cx| {
                if !(editor.kind.repository() && kind.repository()) {
                    editor.source = Input::new(
                        cx,
                        if kind == Kind::Image {
                            "nginx:alpine"
                        } else {
                            "https://github.com/owner/repo.git"
                        },
                        "",
                        false,
                    );
                    editor.picker = None;
                }
                editor.checked_repository = false;
                editor.reviewed = false;
                editor.kind = kind;
                editor.references = None;
                editor.file = Input::new(cx, "저장소의 상대 경로", default_file(kind), false);
                editor.auto = false;
            }),
        }
        w.focus(&self.focus, cx);
    }

    fn project_name_note(&self, edit: &Editor, cx: &Context<Self>) -> Option<Div> {
        let projects = self.projects.list.as_deref()?;
        if edit.name.read(cx).composing() || self.projects.unconfirmed {
            return None;
        }
        let name = text(&edit.name, cx);
        let project = projects.iter().find(|p| p.name == name)?;
        let message = project_review::name_notice(project, edit.existing)?;
        let mut note = col()
            .gap(px(6.))
            .rounded(px(8.))
            .p(px(10.))
            .bg(rgb(0xfff7ed))
            .child(label(message, 12., 0x914014));
        if !edit.existing
            && let Some(candidate) =
                validation::suggested_name(&name, projects.iter().map(|p| p.name.as_str()))
        {
            let id = edit.name.entity_id();
            let caption = label(candidate.clone(), 13., INK).font_weight(FontWeight::SEMIBOLD);
            let apply = control("use-free-name", "이 이름 사용", false).on_click(cx.listener(
                move |this, event: &ClickEvent, w, cx| {
                    if event.click_count() == 1 {
                        this.accept_project_name(id, &name, &candidate, w, cx);
                    }
                },
            ));
            note = note.child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(label("현재 목록에 없는 이름", 12., MUTED))
                    .child(caption)
                    .child(apply),
            );
        }
        Some(note)
    }

    fn accept_project_name(
        &self,
        id: gpui::EntityId,
        name: &str,
        candidate: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = &self.projects;
        let (Some(edit), Some(list)) = (&p.edit, &p.list) else {
            return;
        };
        if p.unconfirmed
            || p.pending.is_some()
            || p.busy
            || edit.existing
            || edit.name.entity_id() != id
            || edit.name.read(cx).composing()
            || text(&edit.name, cx) != name
        {
            return;
        }
        // 새로고침이나 다른 입력으로 표시한 제안이 달라졌으면 다시 선택하게 한다.
        let available = validation::suggested_name(name, list.iter().map(|p| p.name.as_str()));
        if available.as_deref() == Some(candidate) {
            edit.name
                .update(cx, |f, cx| f.set(candidate.to_owned(), cx));
            w.focus(&edit.name.read(cx).focus.clone(), cx);
            cx.notify();
        }
    }

    pub(super) fn render_editor(&self, e: &Editor, w: &Window, cx: &Context<Self>) -> Div {
        if let Some(review) = &e.discard {
            return review.view(e.kind, cx);
        }
        if let Some(picker) = e.branch_picker(cx) {
            return picker.view(e, w, cx);
        }
        if let Some(preview) = &e.paste {
            return preview.view(cx);
        }
        if let Some(finder) = &e.finder {
            return finder.view(e.variables.len(), w, cx);
        }
        let hints = validation::Hints::read(e, cx, e.reviewed);
        let reveal = e.reveal_focus.take();
        let reveal_field = |focus: &gpui::FocusHandle| {
            show_field(self.projects.scroll.clone(), hints.targets.contains(focus))
        };
        let focused = |field: &Entity<Input>| reveal && field.read(cx).focus.is_focused(w);
        let field = |title: &'static str, input: &Entity<Input>| {
            col()
                .gap(px(5.))
                .min_w_0()
                .flex_1()
                .child(label(title, 12., MUTED))
                .child(input.clone())
                .when(focused(input), |r| {
                    r.relative().child(reveal_field(&input.read(cx).focus))
                })
        };
        // 변경 확인을 취소하면 마지막으로 편집하던 입력 칸에 돌아가야 한다.
        let keep_focus =
            |_: &gpui::MouseDownEvent, w: &mut Window, _: &mut App| w.prevent_default();
        let issue_controls = |position: &'static str| {
            let n = hints.count();
            let caption = hints
                .targets
                .iter()
                .position(|target| target.is_focused(w))
                .map_or_else(
                    || format!("입력 오류 {n}개"),
                    |i| format!("입력 오류  {} / {n}", i + 1),
                );
            row()
                .gap(px(7.))
                .flex_wrap()
                .child(label(caption, 12., ORANGE).min_w(px(106.)))
                .children([(true, "이전  ⇧⌘G"), (false, "다음  ⌘G")].into_iter().map(
                    |(back, title)| {
                        control((position, usize::from(back)), title, false)
                            .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                                if event.click_count() == 1
                                    && let Some(edit) = &this.projects.edit
                                {
                                    edit.jump_issue(back, w, cx);
                                }
                            }))
                    },
                ))
        };
        let mut form = card()
            .p(px(16.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(10.))
                    .child(bold(
                        if e.existing {
                            format!("{}  /  {}", self.project_target(cx), text(&e.name, cx))
                        } else {
                            "새 프로젝트".into()
                        },
                        16.,
                    ))
                    .child(
                        control("cancel-form", "취소", false)
                            .ml_auto()
                            .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                            .on_click(cx.listener(|this, event: &ClickEvent, w, cx| {
                                if event.click_count() == 1 {
                                    this.leave_form(Leave::Cancel, w, cx);
                                }
                            })),
                    ),
            )
            .when(hints.count() > 1, |r| {
                r.child(issue_controls("issues-above"))
            })
            .when(!e.existing, |r| r.child(field("프로젝트 이름", &e.name)))
            .when_some(hints.name, validation::hint)
            .children(self.project_name_note(e, cx))
            .child(
                row().gap(px(6.)).flex_wrap().children(
                    [Kind::Git, Kind::Image, Kind::Compose, Kind::Yaml]
                        .into_iter()
                        .map(|kind| {
                            control(kind.title(), kind.title(), kind == e.kind)
                                .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                                    if event.click_count() == 1 {
                                        this.leave_form(Leave::Switch(kind), w, cx);
                                    }
                                }))
                        }),
                ),
            );
        if e.kind.repository() {
            form = form
                .child(
                    field(
                        "GitHub 저장소  ·  비공개 저장소는 서버에 등록한 Git 권한을 사용합니다.",
                        &e.source,
                    )
                    .id("repo-check"),
                )
                .when_some(hints.source, validation::hint)
                .child(
                    row()
                        .id("source-files-check")
                        .items_end()
                        .gap(px(8.))
                        .child(field("브랜치", &e.branch))
                        .child(control("load-branches", "브랜치 조회", false).on_click(
                            cx.listener(|this, _, w, cx| {
                                if let Some(edit) = this.projects.edit.as_mut() {
                                    let source = text(&edit.source, cx);
                                    if !validation::github(&source) {
                                        edit.checked_repository = true;
                                        w.focus(&edit.source.read(cx).focus.clone(), cx);
                                        this.projects.reset_info();
                                        cx.notify();
                                        return;
                                    }
                                    edit.branch_source = source.clone();
                                    edit.picker = None;
                                    this.project_request(Request::Branches { source }, cx);
                                }
                            }),
                        ))
                        .child(field("파일 경로", &e.file)),
                )
                .when_some(hints.branch, validation::hint)
                .when_some(hints.file, validation::hint);
            form = form.child(
                row()
                    .gap(px(7.))
                    .child(
                        control(
                            "push",
                            if e.auto {
                                "✓ 자동 배포"
                            } else {
                                "자동 배포"
                            },
                            e.auto,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit_project(cx, |edit, _| edit.auto = !edit.auto)
                        })),
                    )
                    .child(label(
                        "서버에서 약 90초마다 브랜치의 새 커밋을 확인합니다.",
                        12.,
                        MUTED,
                    )),
            );
        } else if e.kind == Kind::Image {
            form = form
                .child(field("레지스트리 이미지 및 태그", &e.source))
                .when_some(hints.source, validation::hint);
        } else {
            let info = e
                .yaml
                .as_ref()
                .map(|s| format!("{}줄  ·  {}바이트", s.lines().count(), s.len()))
                .unwrap_or_else(|| {
                    if e.stored_yaml {
                        "기존 YAML 유지".into()
                    } else {
                        "클립보드에서 최대 128 KiB".into()
                    }
                });
            form = form
                .child(
                    row()
                        .when(reveal && e.yaml_focus.is_focused(w), |r| {
                            r.relative().child(reveal_field(&e.yaml_focus))
                        })
                        .gap(px(10.))
                        .child(
                            control("paste-yaml", "Compose 붙여넣기", e.yaml_focus.is_focused(w))
                                .track_focus(&e.yaml_focus)
                                .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                                .on_click(cx.listener(|this, event: &ClickEvent, w, cx| {
                                    if event.click_count() == 1 {
                                        this.leave_form(Leave::PasteYaml, w, cx);
                                    }
                                })),
                        )
                        .child(label(info, 12., MUTED))
                        .when(e.yaml.is_some(), |bar| {
                            bar.child(
                                control(
                                    "compose-inspect",
                                    if e.references.is_some() {
                                        "점검 닫기"
                                    } else {
                                        "변수 점검"
                                    },
                                    e.references.is_some(),
                                )
                                .ml_auto()
                                .on_click(cx.listener(
                                    |this, event: &ClickEvent, _, cx| {
                                        if event.click_count() == 1
                                            && let Some(edit) = &mut this.projects.edit
                                            && edit.kind == Kind::Yaml
                                        {
                                            edit.references = if edit.references.is_some() {
                                                None
                                            } else {
                                                edit.yaml
                                                    .as_deref()
                                                    .map(compose_variables::Inspector::open)
                                            };
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                        }),
                )
                .when_some(hints.source, validation::hint)
                .when_some(e.references.as_ref(), |form, r| form.child(r.view(e, cx)));
        }
        form = form
            .child(bold("포트 및 도메인", 14.))
            .child(
                row()
                    .id("domain-check")
                    .anchor_scroll(e.binding_anchor.clone())
                    .gap(px(9.))
                    .items_end()
                    .when(!e.kind.compose(), |r| {
                        r.child(field("컨테이너 포트", &e.internal))
                    })
                    .child(field("서버 로컬 포트", &e.port))
                    .child(field("도메인", &e.domain))
                    .child(
                        control("https", if e.https { "✓ HTTPS" } else { "HTTPS" }, e.https)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.edit_project(cx, |edit, _| edit.https = !edit.https)
                            })),
                    ),
            )
            .when_some(hints.internal, validation::hint)
            .when_some(hints.port, validation::hint)
            .when_some(hints.domain, validation::hint)
            .child(
                row().gap(px(8.)).child(e.route_note(cx)).child(
                    control("project-dns", "DNS 열기", false)
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, w, cx| {
                            if this.monitor.read(cx).pve.active {
                                this.guest_navigate(Page::Dns, w, cx);
                            } else {
                                this.live_navigate(Page::Dns, w, cx);
                            }
                        })),
                ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(bold("환경 변수", 14.))
                    .child(label(
                        if e.kind.compose() {
                            "Compose 치환용"
                        } else {
                            "실행 시 주입"
                        },
                        12.,
                        MUTED,
                    ))
                    .when(!e.variables.is_empty(), |row| {
                        row.child(
                            control("find-variable", "변수 찾기  ⌘F", false)
                                .ml_auto()
                                .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                                .on_click(cx.listener(|this, _, w, cx| this.find_variable(w, cx))),
                        )
                    })
                    .child(
                        control("paste-vars", "여러 줄 붙여넣기", false)
                            .when(e.variables.is_empty(), |v| v.ml_auto())
                            .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                            .on_click(cx.listener(|this, event: &ClickEvent, w, cx| {
                                if event.click_count() == 1 {
                                    this.preview_variables(w, cx);
                                }
                            })),
                    )
                    .child(control("add-var", "＋ 변수", false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.edit_project(cx, |edit, cx| {
                                let variable = Variable::new("", cx);
                                w.focus(&variable.key.read(cx).focus.clone(), cx);
                                edit.variables.push(variable);
                                edit.reveal_focus.set(true);
                            });
                        },
                    ))),
            );
        for (i, v) in e.variables.iter().enumerate() {
            let remove = Leave::Remove {
                index: i,
                key: v.key.entity_id(),
            };
            let key = if v.saved {
                label(text(&v.key, cx), 13., INK).truncate()
            } else {
                div().child(v.key.clone())
            };
            form = form
                .child(
                    row()
                        .id(("variable-check", i))
                        .when(focused(&v.key) || focused(&v.value), |r| {
                            let target = if focused(&v.value) { &v.value } else { &v.key };
                            r.relative().child(reveal_field(&target.read(cx).focus))
                        })
                        .gap(px(7.))
                        .child(
                            label(format!("{}", i + 1), 12., MUTED)
                                .min_w(px(19.))
                                .flex_shrink_0(),
                        )
                        .child(key.flex_1().min_w_0())
                        .child(div().flex_1().min_w_0().child(v.value.clone()))
                        .child(
                            control(("remove-var", i), "삭제", false)
                                .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                                    if event.click_count() == 1 {
                                        this.leave_form(remove, w, cx);
                                    }
                                })),
                        ),
                )
                .when_some(hints.keys[i], validation::hint);
            if let Some(issue) = v.value.read(cx).rejection() {
                let field = v.value.clone();
                let keep = if !field.read(cx).text.is_empty() {
                    "기존 입력 유지"
                } else if v.saved {
                    "저장값 유지"
                } else {
                    "빈 값 유지"
                };
                form = form.child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(label(issue, 12., ORANGE))
                        .child(
                            control(("keep-variable-input", i), keep, false)
                                .role(gpui::Role::Button)
                                .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                                    let current = this
                                        .projects
                                        .edit
                                        .as_ref()
                                        .and_then(|e| e.variables.get(i));
                                    if event.click_count() != 1
                                        || current.is_none_or(|v| v.value != field)
                                    {
                                        return;
                                    }
                                    let focus = field.read(cx).focus.clone();
                                    field.update(cx, |v, c| v.keep_text(c));
                                    w.focus(&focus, cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        if self.projects.unconfirmed {
            return form.child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(label(
                        "결과를 다시 조회하기 전에는 배포할 수 없습니다.",
                        13.,
                        ORANGE,
                    ))
                    .child(
                        control("cancel-unconfirmed", "양식 취소", false)
                            .ml_auto()
                            .on_click(cx.listener(|this, event: &ClickEvent, w, cx| {
                                if event.click_count() == 1 {
                                    this.leave_form(Leave::Cancel, w, cx);
                                }
                            })),
                    ),
            );
        }
        if hints.count() > 1 {
            form = form.child(issue_controls("issues-below"));
        } else if hints.count() == 1 {
            form = form.child(label("입력 오류 1개  ·  ⌘G로 이동", 12., ORANGE));
        }
        form.child(
            row()
                .gap(px(9.))
                .child(label(
                    "값은 대상 서버의 사용자 전용 파일에 평문으로 저장됩니다.",
                    12.,
                    MUTED,
                ))
                .child(
                    control("review-deploy", "배포 검토", true)
                        .ml_auto()
                        .on_mouse_down(gpui::MouseButton::Left, keep_focus)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(edit) = &mut this.projects.edit {
                                edit.reviewed = true;
                                if let Some(field) =
                                    validation::Hints::read(edit, cx, true).targets.first()
                                {
                                    edit.reveal_focus.set(true);
                                    this.projects.reset_info();
                                    w.focus(field, cx);
                                    cx.notify();
                                    return;
                                }
                                match edit.request(cx) {
                                    Ok(req) => this.review_project(req, w, cx),
                                    Err(msg) => {
                                        this.projects.reset_info();
                                        this.projects.error = msg.into();
                                        cx.notify();
                                    }
                                }
                            }
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Kind, compose_variables::Inspector, issue_position, next_field, replace_yaml, route_preview,
    };

    #[test]
    fn rejected_or_identical_yaml_keeps_draft_and_inspection() {
        let source = "services:\n  web:\n    image: ${IMAGE}\n";
        let mut draft = Some(source.to_string());
        let mut inspection = Some(Inspector::open(source));
        for value in [
            None,
            Some(String::new()),
            Some(" \r\n\t".into()),
            Some("services:\0\n".into()),
            Some("가".repeat(128 * 1024 / 3 + 1)),
        ] {
            assert!(replace_yaml(&mut draft, &mut inspection, value).is_err());
            assert_eq!(draft.as_deref(), Some(source));
            assert!(inspection.is_some());
        }
        replace_yaml(&mut draft, &mut inspection, Some(source.into())).unwrap();
        assert_eq!(draft.as_deref(), Some(source));
        assert!(inspection.is_some());
    }

    #[test]
    fn replacing_yaml_accepts_the_byte_limit_and_clears_old_references() {
        let mut draft = None;
        let mut inspection = None;
        let source = "image: ${OLD}\n";
        replace_yaml(&mut draft, &mut inspection, Some(source.into())).unwrap();
        assert_eq!(draft.as_deref(), Some(source));
        inspection = Some(Inspector::open(source));
        let next = format!("#{}\n", "한".repeat((128 * 1024 - 2) / 3));
        assert_eq!(next.len(), 128 * 1024);
        replace_yaml(&mut draft, &mut inspection, Some(next.clone())).unwrap();
        assert_eq!(draft, Some(next));
        assert!(inspection.is_none());
    }

    #[test]
    fn draft_paths_distinguish_local_only_and_public_protocols() {
        let (local, _) = route_preview(Kind::Git, "8080", "01024", "", false);
        let local = local.unwrap();
        assert!(local.url.is_none());
        assert_eq!(local.destination, "127.0.0.1:1024  →  컨테이너 8080");

        for (https, url) in [(false, "http://app.test"), (true, "https://app.test")] {
            let (route, note) = route_preview(Kind::Image, "80", "65535", "App.Test", https);
            let route = route.unwrap();
            assert_eq!(route.url.as_deref(), Some(url));
            assert_eq!(route.destination, "127.0.0.1:65535  →  컨테이너 80");
            assert_eq!(note.contains("발급"), https);
        }
    }

    #[test]
    fn compose_does_not_guess_container_ports_or_implicit_bindings() {
        for kind in [Kind::Compose, Kind::Yaml] {
            assert!(route_preview(kind, "80", "8040", "", false).0.is_none());
            let (route, note) = route_preview(kind, "80", "8040", "app.test", false);
            let route = route.unwrap();
            assert_eq!(route.destination, "127.0.0.1:8040");
            assert_eq!(route.url.as_deref(), Some("http://app.test"));
            assert!(note.contains("Compose") && !note.contains("발급"));
        }
    }

    #[test]
    fn missing_and_untrusted_bindings_never_become_preview_addresses() {
        for (internal, port, host, https) in [
            ("80", "", "", false),
            ("80", "8040", "", true),
            ("80", "", "app.test", true),
            ("80", "1023", "app.test", false),
            ("80", "65536", "app.test", true),
            ("0", "8040", "app.test", false),
            ("api", "8040", "app.test", true),
            ("80", "8040", "user@secret.test", true),
            ("80", "8040", "app.test/path", false),
        ] {
            let (path, note) = route_preview(Kind::Image, internal, port, host, https);
            assert!(path.is_none());
            assert!(host.is_empty() || !note.contains(host));
        }
    }

    #[test]
    fn issue_navigation_wraps_both_ways_and_ignores_empty_results() {
        for reverse in [false, true] {
            assert_eq!(issue_position(0, false, 0, reverse), None);
            assert_eq!(issue_position(0, true, 1, reverse), Some(0));
        }
        assert_eq!(issue_position(0, true, 7, true), Some(6));
        assert_eq!(issue_position(6, true, 7, false), Some(0));
        assert_eq!(issue_position(7, false, 7, true), Some(6));
        assert_eq!(issue_position(7, false, 7, false), Some(0));
    }

    #[test]
    fn correcting_the_active_field_does_not_skip_its_next_neighbour() {
        assert_eq!(issue_position(2, true, 5, false), Some(3));
        assert_eq!(issue_position(2, false, 4, false), Some(2));
        assert_eq!(issue_position(2, false, 4, true), Some(1));
    }

    #[test]
    fn tab_visits_the_whole_form_and_returns_to_first_or_last() {
        // GitHub 신규 양식의 기본 칸과 변수 이름·값 32쌍을 왕복한다.
        let count = 7 + 32 * 2;
        let mut current = None;
        for i in 0..count {
            current = next_field(current, count, false);
            assert_eq!(current, Some(i));
        }
        current = next_field(current, count, false);
        assert_eq!(current, Some(0));
        for i in (0..count).rev() {
            current = next_field(current, count, true);
            assert_eq!(current, Some(i));
        }
        assert_eq!(next_field(None, count, true), Some(count - 1));
        assert_eq!(next_field(None, 0, true), None);
    }
}
