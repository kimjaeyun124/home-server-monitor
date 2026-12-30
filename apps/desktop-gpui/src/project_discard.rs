//! 확인 화면에는 사라지는 입력의 종류만 기록한다. 값과 YAML은 편집기에 둔다.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Leave {
    Cancel,
    Switch(Kind),
    Remove { index: usize, key: gpui::EntityId },
    PasteYaml,
}

pub(super) struct Review {
    action: Leave,
    fields: Vec<&'static str>,
    focus: Option<FocusHandle>,
    previous: Option<(gpui::ScrollHandle, gpui::Point<gpui::Pixels>)>,
}

fn yaml_losses(has_draft: bool, inspecting: bool) -> Vec<&'static str> {
    if !has_draft {
        return vec![];
    }
    let mut fields = vec!["내용이 다르면 작성 중인 Compose YAML이 교체됩니다."];
    if inspecting {
        fields.push("교체하면 변수 점검 결과가 초기화됩니다. 입력한 환경 변수는 유지됩니다.");
    }
    fields
}

fn variable_losses(saved: bool, has_name: bool, has_value: bool) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if saved {
        fields.push("저장된 변수는 다음 배포에서 제외됩니다.");
    } else if has_name {
        fields.push("입력한 변수 이름이 지워집니다.");
    }
    if has_value {
        fields.push("이번에 입력한 값은 다시 가져올 수 없습니다.");
    }
    fields
}

fn type_losses(
    from: Kind,
    to: Kind,
    has_source: bool,
    file: &str,
    auto: bool,
) -> Vec<&'static str> {
    if from == to {
        return vec![];
    }
    let mut fields = Vec::new();
    if has_source && !(from.repository() && to.repository()) {
        fields.push(if from == Kind::Image {
            "이미지 주소"
        } else {
            "저장소 주소"
        });
    }
    if from.repository()
        && !file.is_empty()
        && file != default_file(from)
        && !(to.repository() && file == default_file(to))
    {
        fields.push("직접 입력한 파일 경로");
    }
    if auto {
        fields.push("자동 배포 선택");
    }
    fields
}

impl Editor {
    fn losses(&self, action: Leave, current: Option<&Spec>, cx: &App) -> Vec<&'static str> {
        if let Leave::PasteYaml = action {
            return yaml_losses(self.yaml.is_some(), self.references.is_some());
        }
        if let Leave::Remove { index, .. } = action {
            return self.variables.get(index).map_or_else(Vec::new, |v| {
                variable_losses(
                    v.saved,
                    !v.key.read(cx).text.is_empty(),
                    !v.value.read(cx).text.is_empty(),
                )
            });
        }
        if let Leave::Switch(next) = action {
            return type_losses(
                self.kind,
                next,
                !self.source.read(cx).text.is_empty(),
                &self.file.read(cx).text,
                self.auto,
            );
        }
        let default = Self::new_spec();
        let original = current.unwrap_or(&default);
        let mut fields = Vec::new();
        if !self.existing && !self.name.read(cx).text.is_empty() {
            fields.push("프로젝트 이름");
        }
        if self.kind != original.kind
            || self.source.read(cx).text != original.source
            || self.branch.read(cx).text != original.branch
            || self.file.read(cx).text != original.file
            || self.auto != original.auto
        {
            fields.push("배포 방식 및 소스 설정");
        }
        if self.yaml.is_some() {
            fields.push("붙여넣은 Compose YAML");
        }
        let port = if original.port > 0 {
            original.port.to_string()
        } else {
            String::new()
        };
        if self.domain.read(cx).text != original.domain
            || self.https != original.https
            || self.internal.read(cx).text != original.internal.to_string()
            || self.port.read(cx).text != port
        {
            fields.push("포트 및 도메인");
        }
        if self.variables.len() != original.env.len()
            || self
                .variables
                .iter()
                .any(|v| !v.saved || !v.value.read(cx).text.is_empty())
        {
            fields.push("환경 변수 변경");
        }
        fields
    }

    pub(in crate::dashboard::live_projects) fn continue_writing(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Dashboard>,
    ) -> bool {
        let Some(review) = self.discard.take() else {
            return false;
        };
        review.restore_position();
        if let Some(focus) = review.focus {
            self.reveal_focus.set(true);
            w.focus(&focus, cx);
        }
        cx.notify();
        true
    }
}

impl Dashboard {
    pub(super) fn leave_form(&mut self, action: Leave, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects;
        let Some(edit) = &mut p.edit else { return };
        if edit.discard.is_some() || matches!(action, Leave::Switch(next) if next == edit.kind) {
            return;
        }
        let current = p
            .list
            .iter()
            .flatten()
            .find(|project| Some(&project.name) == p.selected.as_ref())
            .and_then(|project| project.config.as_ref());
        let fields = edit.losses(action, current, cx);
        if fields.is_empty() {
            self.apply_leave(action, w, cx);
            return;
        }
        edit.discard = Some(Review {
            action,
            fields,
            focus: w.focused(cx),
            previous: matches!(action, Leave::Remove { .. } | Leave::PasteYaml)
                .then(|| (p.scroll.clone(), p.scroll.offset())),
        });
        p.scroll.set_offset(Default::default());
        w.focus(&self.focus, cx);
        cx.notify();
    }
}

impl Review {
    fn restore_position(&self) {
        if let Some((scroll, offset)) = &self.previous {
            scroll.set_offset(*offset);
        }
    }

    pub(super) fn view(&self, from: Kind, cx: &Context<Dashboard>) -> Div {
        let (title, button) = match self.action {
            Leave::Cancel => (
                "작성 중인 배포 설정을 버릴까요?".to_owned(),
                "작성 내용 버리기",
            ),
            Leave::Remove { index, .. } => (
                format!("환경 변수 {}번을 양식에서 제외할까요?", index + 1),
                "변수 제외",
            ),
            Leave::PasteYaml => (
                "작성 중인 Compose YAML을 교체할까요?".to_owned(),
                "YAML 교체",
            ),
            Leave::Switch(next) => (
                format!("{}에서 {}로 변경할까요?", from.title(), next.title()),
                "방식 변경",
            ),
        };
        card()
            .p(px(18.))
            .gap(px(12.))
            .child(bold(title, 16.))
            .child(label(
                match self.action {
                    Leave::PasteYaml => "‘YAML 교체’를 누른 시점의 클립보드 내용을 사용합니다. 서버 설정은 그대로 유지됩니다.",
                    Leave::Remove { .. } => "현재 양식에서만 제외합니다. 서버 설정은 배포를 확정할 때 변경됩니다.",
                    Leave::Cancel | Leave::Switch(_) => "다음 입력이 초기화됩니다. 서버에 저장된 설정은 그대로 유지됩니다.",
                },
                13.,
                MUTED,
            ))
            .child(
                col()
                    .p(px(12.))
                    .gap(px(5.))
                    .rounded(px(8.))
                    .bg(rgb(0xfff5e9))
                    .children(self.fields.iter().map(|field| label(*field, 13., 0x854015))),
            )
            .child(
                row()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        control("keep-writing", "계속 작성  Esc", true).on_click(cx.listener(
                            |this, _, w, cx| {
                                if let Some(edit) = &mut this.projects.edit {
                                    edit.continue_writing(w, cx);
                                }
                            },
                        )),
                    )
                    .child(control("leave-form", button, false).on_click(cx.listener(
                        |this, event: &ClickEvent, w, cx| {
                            if event.click_count() == 1
                                && let Some(review) = this
                                    .projects
                                    .edit
                                    .as_mut()
                                    .and_then(|edit| edit.discard.take())
                            {
                                review.restore_position();
                                this.apply_leave(review.action, w, cx);
                            }
                        },
                    ))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_local_yaml_draft_needs_replacement_review() {
        assert!(yaml_losses(false, false).is_empty());
        assert!(yaml_losses(false, true).is_empty());
        assert_eq!(yaml_losses(true, false).len(), 1);
        let fields = yaml_losses(true, true);
        assert_eq!(fields.len(), 2);
        assert!(fields.iter().any(|field| field.contains("변수 점검")));
    }

    #[test]
    fn only_an_empty_unsaved_row_can_be_removed_immediately() {
        assert!(variable_losses(false, false, false).is_empty());
        for saved in [true, false] {
            for name in [true, false] {
                for value in [true, false] {
                    let losses = variable_losses(saved, name, value);
                    assert_eq!(
                        losses.len(),
                        usize::from(saved || name) + usize::from(value)
                    );
                    assert_eq!(losses.iter().any(|item| item.contains("다음 배포")), saved);
                    assert_eq!(losses.iter().any(|item| item.contains("입력한 값")), value);
                }
            }
        }
    }

    #[test]
    fn switching_repository_types_retains_source_and_warns_only_on_lost_fields() {
        for file in ["", "Dockerfile", "compose.yaml"] {
            assert!(type_losses(Kind::Git, Kind::Compose, true, file, false).is_empty());
        }
        assert_eq!(
            type_losses(Kind::Compose, Kind::Git, true, "app/docker.yaml", true),
            ["직접 입력한 파일 경로", "자동 배포 선택"]
        );
    }

    #[test]
    fn moving_away_from_an_image_or_repository_clears_only_its_source_inputs() {
        assert_eq!(
            type_losses(Kind::Image, Kind::Yaml, true, "", false),
            ["이미지 주소"]
        );
        assert_eq!(
            type_losses(Kind::Git, Kind::Image, true, "app/Build", true),
            ["저장소 주소", "직접 입력한 파일 경로", "자동 배포 선택"]
        );
        assert!(type_losses(Kind::Git, Kind::Git, true, "app/Build", true).is_empty());
        assert!(type_losses(Kind::Yaml, Kind::Image, false, "", false).is_empty());
    }
}
