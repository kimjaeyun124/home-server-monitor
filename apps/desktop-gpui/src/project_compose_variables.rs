//! 붙여넣은 Compose에서 참조 이름만 꺼낸다. 실제 치환과 파일 검증은 서버가 담당한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use std::collections::{BTreeMap, BTreeSet};

const PAGE: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Expression {
    Required,
    Direct,
    Default,
    Alternate,
    Nested,
}

impl Expression {
    fn label(self) -> &'static str {
        match self {
            Self::Required => "필수 조건",
            Self::Direct => "직접 참조",
            Self::Default => "기본값",
            Self::Alternate => "대체값",
            Self::Nested => "중첩 참조",
        }
    }
}

struct Candidate {
    name: String,
    first: usize,
    count: usize,
    expression: Expression,
}

pub(super) struct Inspector {
    rows: Vec<Candidate>,
    page: usize,
}

fn reference(body: &str) -> Option<(&str, Expression)> {
    let n = body
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if n == 0 || n > 128 || body.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    let (name, rest) = body.split_at(n);
    let expression = if rest.is_empty() {
        Expression::Direct
    } else {
        match rest.strip_prefix(':').unwrap_or(rest).as_bytes().first()? {
            b'?' => Expression::Required,
            b'-' => Expression::Default,
            b'+' => Expression::Alternate,
            _ => return None,
        }
    };
    Some((name, expression))
}

fn candidates(yaml: &str) -> Vec<Candidate> {
    let mut names = BTreeMap::<&str, Candidate>::new();
    let mut stack = Vec::new();
    for (line, source) in yaml.lines().enumerate() {
        if source.trim_start().starts_with('#') {
            continue;
        }
        // 한 줄 단위로 짝이 맞는 중괄호만 처리한다. 깊은 중첩에도 재귀 호출을 하지 않는다.
        stack.clear();
        let mut bytes = source.bytes().enumerate().peekable();
        while let Some((i, b)) = bytes.next() {
            if b == b'$' {
                if bytes.next_if(|(_, b)| *b == b'$').is_some() {
                    continue;
                }
                if bytes.next_if(|(_, b)| *b == b'{').is_some() {
                    stack.push(i + 2);
                }
            } else if b == b'}'
                && let Some(start) = stack.pop()
                && let Some((name, kind)) = reference(&source[start..i])
            {
                let expression = if stack.is_empty() {
                    kind
                } else {
                    Expression::Nested
                };
                let entry = names.entry(name).or_insert_with(|| Candidate {
                    name: name.to_owned(),
                    first: line + 1,
                    count: 0,
                    expression,
                });
                entry.count += 1;
                entry.expression = entry.expression.min(expression);
            }
        }
    }
    let mut rows: Vec<_> = names.into_values().collect();
    rows.sort_by_key(|r| (r.expression, r.first));
    rows
}

impl Inspector {
    pub(super) fn open(yaml: &str) -> Self {
        Self {
            rows: candidates(yaml),
            page: 0,
        }
    }

    fn page_button(
        &self,
        index: usize,
        label: &'static str,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        control(("compose-ref-page", index), label, false).on_click(cx.listener(
            move |this, _, _, cx| {
                if let Some(view) = this
                    .projects
                    .edit
                    .as_mut()
                    .and_then(|e| e.references.as_mut())
                    && index < view.rows.len().div_ceil(PAGE)
                {
                    view.page = index;
                    cx.notify();
                }
            },
        ))
    }

    pub(super) fn view(&self, editor: &Editor, cx: &Context<Dashboard>) -> Div {
        let mut panel = col()
            .p(px(12.))
            .gap(px(9.))
            .rounded(px(9.))
            .bg(rgb(0xf6f8fc));
        if self.rows.is_empty() {
            return panel.child(label(
                "한 줄 안에 완성된 ${NAME} 형식의 변수 후보를 찾지 못했습니다.",
                12.,
                MUTED,
            ));
        }
        let mut fields = BTreeMap::new();
        for v in &editor.variables {
            // 중복된 이름의 수정 대상은 양식에서 가장 위의 행으로 통일한다.
            fields.entry(v.key.read(cx).text.trim()).or_insert(v);
        }
        let missing = self
            .rows
            .iter()
            .filter(|r| !fields.contains_key(r.name.as_str()))
            .count();
        let pages = self.rows.len().div_ceil(PAGE);
        let mut nav = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold(format!("변수 후보 {}개", self.rows.len()), 13.))
            .child(label(
                format!("양식에 없는 이름 {missing}개"),
                12.,
                if missing > 0 { ORANGE } else { GREEN },
            ));
        if pages > 1 {
            nav = nav
                .child(label(format!("{} / {pages}", self.page + 1), 12., MUTED).ml_auto())
                .when(self.page > 0, |r| {
                    r.child(self.page_button(self.page - 1, "이전", cx))
                })
                .when(self.page + 1 < pages, |r| {
                    r.child(self.page_button(self.page + 1, "다음", cx))
                });
        }
        panel = panel.child(nav).child(label(
            "한 줄 안의 ${NAME} 표현만 찾습니다. 실제 치환 여부는 배포 시 결정됩니다.",
            12.,
            MUTED,
        ));
        for (index, item) in self
            .rows
            .iter()
            .enumerate()
            .skip(self.page * PAGE)
            .take(PAGE)
        {
            let field = fields.get(item.name.as_str());
            let exists = field.is_some();
            let (status, color) = match field {
                None => ("미작성", ORANGE),
                Some(v) if !v.value.read(cx).text.is_empty() => ("입력됨", GREEN),
                Some(v) if v.saved => ("저장값 유지", MUTED),
                _ => ("빈 값", ORANGE),
            };
            let reserved = validation::variable(&item.name, &mut BTreeSet::new()).is_some();
            let name = item.name.clone();
            let tip = name.clone();
            let mut line = row()
                .gap(px(9.))
                .border_t_1()
                .border_color(rgb(LINE))
                .pt(px(7.))
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .child(
                            bold(name.clone(), 13.)
                                .id(("compose-ref-name", index))
                                .truncate()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ToolLabel(tip.clone().into())).into()
                                }),
                        )
                        .child(label(
                            format!(
                                "{}  ·  첫 참조 {}행  ·  {}회",
                                item.expression.label(),
                                item.first,
                                item.count
                            ),
                            11.,
                            MUTED,
                        )),
                );
            if reserved && !exists {
                line = line.child(label("예약된 이름", 12., ORANGE));
            } else {
                line = line.child(label(status, 12., color)).child(
                    control(
                        ("compose-ref", index),
                        if exists {
                            "값 칸으로"
                        } else {
                            "빈칸 추가"
                        },
                        false,
                    )
                    .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, w, cx| {
                            if event.click_count() == 1 {
                                this.use_compose_name(index, &name, exists, w, cx);
                            }
                        },
                    )),
                );
            }
            panel = panel.child(line);
        }
        panel.child(label(
            "빈칸 추가는 초안에 이름만 넣습니다. 빈 값은 기본값 적용에 영향을 줄 수 있습니다.",
            11.,
            MUTED,
        ))
    }
}

impl Dashboard {
    fn use_compose_name(
        &mut self,
        index: usize,
        name: &str,
        exists: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.projects.edit.as_mut() else {
            return;
        };
        let Some(view) = &edit.references else { return };
        if edit.kind != Kind::Yaml
            || edit.discard.is_some()
            || edit.paste.is_some()
            || edit.finder.is_some()
            || edit.yaml.is_none()
            || view.page != index / PAGE
            || view.rows.get(index).is_none_or(|item| item.name != name)
        {
            return;
        }
        let current = edit
            .variables
            .iter()
            .position(|v| v.key.read(cx).text.trim() == name);
        if current.is_some() != exists {
            return;
        }
        let target = if let Some(i) = current {
            &edit.variables[i]
        } else {
            if validation::variable(name, &mut BTreeSet::new()).is_some() {
                return;
            }
            // 기존 키가 있는 변수는 저장한 값 유지로 해석하므로 항상 신규 빈 행으로 만든다.
            let variable = Variable::new("", cx);
            variable.key.update(cx, |k, cx| k.set(name.to_owned(), cx));
            let index = edit.variables.len();
            edit.variables.push(variable);
            &edit.variables[index]
        };
        edit.reveal_focus.set(true);
        w.focus(&target.value.read(cx).focus.clone(), cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_name_and_combines_uses_including_nested_expressions() {
        let yaml = "이미지: ${TAG:-default-private}\n\
                    value: ${TAG}\n\
                    endpoint: ${URL:?private-warning}\n\
                    retries: ${COUNT-${FALLBACK:-3}}\n\
                    label: ${PROFILE+hidden}\n\
                    use: ${COUNT?message}\n";
        let rows = candidates(yaml);
        let keys = rows
            .iter()
            .map(|r| (r.name.as_str(), r.first, r.count, r.expression))
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            [
                ("URL", 3, 1, Expression::Required),
                ("COUNT", 4, 2, Expression::Required),
                ("TAG", 1, 2, Expression::Direct),
                ("PROFILE", 5, 1, Expression::Alternate),
                ("FALLBACK", 4, 1, Expression::Nested),
            ]
        );
    }

    #[test]
    fn ignores_comments_doubled_dollars_bare_text_and_malformed_names() {
        let yaml = "# ${IGNORE}\n  # ${KEY:-défaut}\n$${SKIP} $UNBRACED ${A/unsupported} ${A:} ${3BAD} ${한글}\n${UNCLOSED\n$$${_YES1} ${case} ${CASE}";
        let rows = candidates(yaml);
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["CASE", "_YES1", "case"]
        );
        assert!(rows.iter().all(|r| r.first == 5));
    }

    #[test]
    fn supports_explicit_operator_variants_and_form_name_boundaries() {
        for (syntax, kind) in [
            ("KEY", Expression::Direct),
            ("KEY?why", Expression::Required),
            ("KEY:?why", Expression::Required),
            ("KEY-default", Expression::Default),
            ("KEY:-fallback", Expression::Default),
            ("KEY+replace", Expression::Alternate),
            ("KEY:+", Expression::Alternate),
        ] {
            assert_eq!(reference(syntax), Some(("KEY", kind)));
        }
        assert!(reference(&"X".repeat(128)).is_some());
        assert!(reference(&"X".repeat(129)).is_none());
        assert!(reference("SECRET=value").is_none());
        assert!(reference("").is_none());
    }

    #[test]
    fn handles_deeply_nested_defaults_without_recursive_expansion() {
        let yaml = "${A:-".repeat(18000) + &"}".repeat(18000);
        let rows = candidates(&yaml);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].count, 18000);
        assert_eq!(rows[0].expression, Expression::Default);
    }
}
