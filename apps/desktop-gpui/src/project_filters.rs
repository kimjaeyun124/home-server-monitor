//! 직접 배포의 설정과 실행 상태는 서로 독립적이다. 상태를 못 받은 경우는 정지에 포함하지 않는다.
use super::*;

#[derive(Clone, Copy, Default, PartialEq)]
enum Choice<T> {
    #[default]
    All,
    Value(T),
    Missing,
}

impl<T: PartialEq> Choice<T> {
    fn matches(&self, value: Option<T>) -> bool {
        match self {
            Self::All => true,
            Self::Value(target) => value.as_ref() == Some(target),
            Self::Missing => value.is_none(),
        }
    }
}

const METHODS: [(Choice<Kind>, &str); 5] = [
    (Choice::Value(Kind::Git), "GitHub"),
    (Choice::Value(Kind::Image), "Docker 이미지"),
    (Choice::Value(Kind::Compose), "GitHub Compose"),
    (Choice::Value(Kind::Yaml), "Compose YAML"),
    (Choice::Missing, "활성 버전 없음"),
];
const STATES: [(Choice<Runtime>, &str); 6] = [
    (Choice::Value(Runtime::Running), "실행 중"),
    (Choice::Value(Runtime::Stopped), "정지"),
    (Choice::Value(Runtime::Partial), "일부 실행·점검 필요"),
    (Choice::Value(Runtime::Missing), "컨테이너 없음"),
    (Choice::Value(Runtime::Conflict), "대상 불일치"),
    (Choice::Missing, "상태 미확인"),
];

pub(super) fn status(state: Option<Runtime>) -> Div {
    let (text, color) = match state {
        Some(Runtime::Partial) => ("실행 점검", ORANGE),
        None => ("상태 미확인", MUTED),
        Some(known) => return runtime_badge(known),
    };
    row()
        .gap(px(6.))
        .child(dot(color))
        .child(label(text, 12., color))
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Details {
    pub expanded: bool,
    method: Choice<Kind>,
    state: Choice<Runtime>,
}

impl Details {
    pub(super) fn active(&self) -> bool {
        self.method != Choice::All || self.state != Choice::All
    }

    pub(super) fn matches(&self, p: &Project) -> bool {
        self.method.matches(p.config.as_ref().map(|s| s.kind)) && self.state.matches(p.runtime)
    }

    pub(super) fn toggle(&self, cx: &Context<Dashboard>) -> Stateful<Div> {
        button(
            "project-details-toggle",
            "상세 조건",
            self.expanded || self.active(),
        )
        .px(px(8.))
        .child(icon(
            if self.expanded {
                "M6 15l6-6 6 6"
            } else {
                "M6 9l6 6 6-6"
            },
            MUTED,
            13.,
        ))
        .on_click(cx.listener(|this, _, _, cx| {
            let d = &mut this.projects.filter.details;
            d.expanded = !d.expanded;
            cx.notify()
        }))
    }

    pub(super) fn view(self, all: &[Project], cx: &Context<Dashboard>) -> Div {
        let group =
            |id: &'static str, label_text, choices: &[(bool, &'static str, usize, Self)]| {
                let mut r = row().gap(px(4.)).flex_wrap();
                if self.expanded {
                    r = r.child(label(label_text, 12., MUTED).w(px(65.)))
                }
                for (index, (selected, name, n, next)) in choices.iter().copied().enumerate() {
                    if !selected && (!self.expanded || n == 0) {
                        continue;
                    }
                    r = r.child(
                        button((id, index), name, selected)
                            .h(px(27.))
                            .px(px(8.))
                            .child(label(
                                if self.expanded {
                                    n.to_string()
                                } else {
                                    "×".to_string()
                                },
                                11.,
                                if selected { CPU } else { MUTED },
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.projects.filter.details = next;
                                this.projects.search_changed(cx);
                                cx.notify();
                            })),
                    );
                }
                r
            };
        let methods = group(
            "project-method",
            "배포 방식",
            &METHODS.map(|(kind, title)| {
                let selected = kind == self.method;
                let n = all
                    .iter()
                    .filter(|p| kind.matches(p.config.as_ref().map(|s| s.kind)))
                    .count();
                (
                    selected,
                    title,
                    n,
                    Self {
                        method: if selected { Choice::All } else { kind },
                        ..self
                    },
                )
            }),
        );
        let states = group(
            "project-runtime",
            "실행 상태",
            &STATES.map(|(state, title)| {
                let selected = state == self.state;
                let n = all.iter().filter(|p| state.matches(p.runtime)).count();
                (
                    selected,
                    title,
                    n,
                    Self {
                        state: if selected { Choice::All } else { state },
                        ..self
                    },
                )
            }),
        );
        if !self.expanded {
            return row()
                .gap(px(6.))
                .flex_wrap()
                .child(label("적용 중", 12., MUTED))
                .child(methods)
                .child(states);
        }
        col()
            .gap(px(6.))
            .rounded(px(8.))
            .p(px(8.))
            .bg(rgb(0xf5f8fc))
            .child(methods)
            .child(states)
            .child(
                row()
                    .gap(px(4.))
                    .flex_wrap()
                    .child(label(
                        "전체 프로젝트 기준  ·  선택한 조건을 다시 누르면 해제됩니다.",
                        11.,
                        MUTED,
                    ))
                    .when(self.active(), |r| {
                        r.child(
                            button("remove-project-details", "상세 조건 해제", false)
                                .ml_auto()
                                .h(px(24.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.projects.filter.details = Self {
                                        expanded: true,
                                        ..Self::default()
                                    };
                                    this.projects.search_changed(cx);
                                    cx.notify()
                                })),
                        )
                    }),
            )
    }
}
