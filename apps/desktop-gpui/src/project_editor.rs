use super::*;
use gpui::App;
#[path = "project_branches.rs"]
mod branches;
#[path = "project_discard.rs"]
mod discard;
use discard::Leave;
#[path = "project_validation.rs"]
mod validation;

struct Variable {
    key: Entity<Input>,
    value: Entity<Input>,
    saved: bool,
}

impl Variable {
    fn new(key: &str, cx: &mut App) -> Self {
        Self {
            key: Input::new(cx, "환경 변수 이름", key, false),
            value: Input::secret(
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
    yaml: Option<String>,
    stored_yaml: bool,
    discard: Option<discard::Review>,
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

impl Editor {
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
            variables: spec.env.keys().map(|k| Variable::new(k, cx)).collect(),
            yaml: None,
            stored_yaml: spec.kind == Kind::Yaml,
            discard: None,
        }
    }

    fn request(&self, cx: &App) -> Result<Request, &'static str> {
        let name = text(&self.name, cx);
        if !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || name.len() > 36
            || !name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err("이름은 소문자로 시작하는 1~36자의 영문 소문자·숫자·하이픈만 허용합니다.");
        }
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
            }
        }
        if !self.kind.compose() {
            spec.internal = text(&self.internal, cx)
                .parse()
                .ok()
                .filter(|v| *v > 0)
                .ok_or("컨테이너 포트를 확인하세요.")?;
        }
        let port = text(&self.port, cx);
        if !port.is_empty() {
            spec.port = port
                .parse()
                .ok()
                .filter(|v| *v >= 1024)
                .ok_or("서버 포트는 1024~65535 사이로 입력하세요.")?;
        }
        if !spec.domain.is_empty() && spec.port == 0 {
            return Err("연결할 서버 포트를 입력하세요.");
        }
        if spec.https && spec.domain.is_empty() {
            return Err("HTTPS 도메인을 입력하세요.");
        }
        for var in &self.variables {
            let key = text(&var.key, cx);
            let val = &var.value.read(cx).text;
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

fn field(title: &'static str, input: &Entity<Input>) -> Div {
    col()
        .gap(px(5.))
        .min_w_0()
        .flex_1()
        .child(label(title, 12., MUTED))
        .child(input.clone())
}

impl Dashboard {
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
                editor.file = Input::new(cx, "저장소의 상대 경로", default_file(kind), false);
                editor.auto = false;
            }),
        }
        w.focus(&self.focus, cx);
    }
    pub(super) fn render_editor(&self, e: &Editor, w: &Window, cx: &Context<Self>) -> Div {
        if let Some(review) = &e.discard {
            return review.view(e.kind, cx);
        }
        if let Some(picker) = e.branch_picker(cx) {
            return picker.view(e, w, cx);
        }
        let hints = validation::Hints::read(e, cx, e.reviewed);
        let target = gpui::ScrollAnchor::for_handle(self.projects.scroll.clone());
        let anchor =
            |field: &Entity<Input>| (hints.first.as_ref() == Some(field)).then(|| target.clone());
        // 변경 확인을 취소하면 마지막으로 편집하던 입력 칸에 돌아가야 한다.
        let keep_focus =
            |_: &gpui::MouseDownEvent, w: &mut Window, _: &mut App| w.prevent_default();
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
            .when(!e.existing, |r| r.child(field("프로젝트 이름", &e.name)))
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
                    .id("repo-check")
                    .anchor_scroll(anchor(&e.source)),
                )
                .when_some(hints.source, validation::hint)
                .child(
                    row()
                        .id("source-files-check")
                        .anchor_scroll(anchor(&e.branch).or_else(|| anchor(&e.file)))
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
            form = form.child(field("레지스트리 이미지 및 태그", &e.source));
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
            form =
                form.child(
                    row()
                        .gap(px(10.))
                        .child(control("paste-yaml", "Compose 붙여넣기", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(yaml) = cx
                                    .read_from_clipboard()
                                    .and_then(|c| c.text())
                                    .filter(|text| {
                                        !text.trim().is_empty()
                                            && text.len() <= 131072
                                            && !text.contains('\0')
                                    })
                                {
                                    this.edit_project(cx, |edit, _| edit.yaml = Some(yaml));
                                } else {
                                    this.projects.error =
                                        "클립보드에서 Compose YAML을 찾지 못했습니다.".into();
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(label(info, 12., MUTED)),
                );
        }
        form=form.child(bold("포트 및 도메인",14.))
            .child(row().id("domain-check").anchor_scroll(anchor(&e.domain).or_else(||e.binding_anchor.clone())).gap(px(9.)).items_end()
                 .when(!e.kind.compose(),|r|r.child(field("컨테이너 포트",&e.internal)))
                 .child(field("서버 로컬 포트",&e.port)).child(field("도메인",&e.domain))
                 .child(control("https",if e.https{"✓ HTTPS"}else{"HTTPS"},e.https).on_click(cx.listener(
                      |this,_,_,cx|this.edit_project(cx,|edit,_|edit.https = !edit.https)))))
            .when_some(hints.domain, validation::hint)
            .child(row().gap(px(8.)).child(label(if e.kind.compose(){
                    "Compose에서 127.0.0.1로 게시한 포트를 지정하세요. 도메인은 서버를 가리켜야 합니다."
                }else{"게시 포트는 서버 내부에서만 열립니다. 도메인을 서버에 연결하면 Caddy가 HTTPS 인증서를 발급·갱신합니다."},12.,MUTED).flex_1())
                .child(control("project-dns","DNS 열기",false).on_click(cx.listener(|this,_,w,cx|{
                    if this.monitor.read(cx).pve.active {
                        this.guest_navigate(Page::Dns,w,cx);
                    } else {
                        this.live_navigate(Page::Dns,w,cx);
                    }
                }))))
            .child(row().gap(px(6.)).child(bold("환경 변수",14.))
                .child(label(if e.kind.compose(){"Compose 치환용"}else{"실행 시 주입"},12.,MUTED))
                .child(control("add-var","＋ 변수",false).ml_auto().on_click(cx.listener(|this,_,_,cx|{
                    this.edit_project(cx,|edit,cx| edit.variables.push(Variable::new("",cx)));
                }))));
        for (i, v) in e.variables.iter().enumerate() {
            let key = if v.saved {
                label(text(&v.key, cx), 13., INK).truncate()
            } else {
                div().child(v.key.clone())
            };
            form = form
                .child(
                    row()
                        .id(("variable-check", i))
                        .anchor_scroll(anchor(&v.key))
                        .gap(px(7.))
                        .child(key.flex_1().min_w_0())
                        .child(div().flex_1().min_w_0().child(v.value.clone()))
                        .child(
                            control(("remove-var", i), "삭제", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.edit_project(cx, |edit, _| {
                                        if i < edit.variables.len() {
                                            edit.variables.remove(i);
                                        }
                                    });
                                },
                            )),
                        ),
                )
                .when_some(hints.keys[i], validation::hint);
        }
        if hints.count() > 0 {
            form = form.child(label(
                format!(
                    "표시된 항목 {}개를 수정한 뒤 배포를 검토하세요.",
                    hints.count()
                ),
                13.,
                ORANGE,
            ));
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
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(edit) = &mut this.projects.edit {
                                edit.reviewed = true;
                                if let Some(field) = validation::Hints::read(edit, cx, true).first {
                                    this.projects.reset_info();
                                    if hints.first.as_ref() == Some(&field) {
                                        target.scroll_to(w, cx);
                                        w.focus(&field.read(cx).focus.clone(), cx);
                                    }
                                    cx.notify();
                                    return;
                                }
                                let request = edit.request(cx);
                                this.projects.reset_info();
                                match request {
                                    Ok(req) => this.projects.pending = Some(req),
                                    Err(msg) => this.projects.error = msg.into(),
                                }
                                cx.notify();
                            }
                        })),
                ),
        )
    }
}
