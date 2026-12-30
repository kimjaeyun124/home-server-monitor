//! 붙여넣은 Compose에서 참조 이름만 꺼낸다. 실제 치환과 파일 검증은 서버가 담당한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use std::cell::Cell;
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
    missing_only: bool,
    page: Cell<usize>,
}

struct CandidatePage {
    page: usize,
    pages: usize,
    missing: usize,
    // 필터를 적용해도 원본 후보 번호와 양식의 첫 일치 행을 유지한다.
    rows: Vec<(usize, Option<usize>)>,
}

fn name_prefix(body: &str) -> Option<&str> {
    let n = body
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if n == 0 || n > 128 || body.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    Some(&body[..n])
}

fn reference(body: &str) -> Option<(&str, Expression)> {
    let name = name_prefix(body)?;
    let rest = &body[name.len()..];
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

// 표시용 탐색에서만 주석과 매핑 키를 제외한다. 원본 YAML은 그대로 배포한다.
#[derive(Default)]
struct CommentContext {
    quote: Option<u8>,
    block_indent: Option<usize>,
    flow_keys: Vec<std::ops::Range<usize>>,
}

impl CommentContext {
    fn content<'a>(&mut self, source: &'a str) -> &'a str {
        self.flow_keys.clear();
        let trimmed = source.trim_start();
        let indent = source.len() - trimmed.len();
        if trimmed.is_empty() || self.block_indent.is_some_and(|base| indent > base) {
            return source;
        }
        self.block_indent = None;

        // 목록의 KEY=VALUE는 한 문자열이다. 흐름형이나 이어진 인용문은
        // 첫 콜론 앞도 실제 값일 수 있어 줄 단위로 잘라내지 않는다.
        let item = trimmed
            .strip_prefix('-')
            .filter(|rest| rest.starts_with([' ', '\t']))
            .unwrap_or(trimmed)
            .trim_start();
        let block_entry = self.quote.is_none() && !item.starts_with(['[', '{', '?']);
        // 값의 첫 문자에서 시작한 묶음만 해석한다. 명령 안의 JSON은 문자열이다.
        let mut flow_start = self.quote.is_none().then_some(source.len() - item.len());
        let mut flow: Vec<(u8, Option<usize>)> = Vec::new();
        let mut value_start = 0;
        let mut content = source;
        let mut bytes = source.bytes().enumerate().peekable();
        while let Some((i, byte)) = bytes.next() {
            let prev = if i == 0 {
                b' '
            } else {
                source.as_bytes()[i - 1]
            };
            match (self.quote, byte) {
                (Some(b'"'), b'\\') => {
                    bytes.next();
                }
                (Some(b'\''), b'\'') if bytes.next_if(|(_, b)| *b == b'\'').is_some() => {}
                (Some(q), b) if q == b => self.quote = None,
                (None, b'\'' | b'"')
                    if matches!(prev, b' ' | b'\t' | b'[' | b'{' | b',' | b':' | b'=') =>
                {
                    self.quote = Some(byte);
                }
                (None, b'#') if i == indent || matches!(prev, b' ' | b'\t') => {
                    content = &source[..i];
                    break;
                }
                (None, b'[' | b'{') if flow_start == Some(i) || !flow.is_empty() => {
                    if byte == b'{' && prev == b'$' {
                        // 기본값에 포함된 쉼표와 콜론은 매핑 구분자가 아니다.
                        flow.push((b'$', None));
                    } else {
                        // 복합 키는 경계가 확실한 단일 문자열 키로 취급하지 않는다.
                        if let Some((_, key)) = flow.last_mut() {
                            *key = None;
                        }
                        flow.push((byte, (byte == b'{').then_some(i + 1)));
                    }
                }
                (None, b'}' | b']') if !flow.is_empty() => {
                    if !matches!(
                        (flow.pop(), byte),
                        (Some((b'{' | b'$', _)), b'}') | (Some((b'[', _)), b']')
                    ) {
                        self.flow_keys.clear();
                        flow.clear();
                    }
                }
                (None, b',') if !flow.is_empty() => {
                    if let Some((b'{', key)) = flow.last_mut() {
                        *key = Some(i + 1);
                    }
                }
                (None, b':') if !flow.is_empty() => {
                    if let Some((b'{', key)) = flow.last_mut()
                        && (matches!(prev, b'\'' | b'"')
                            || bytes
                                .peek()
                                .is_some_and(|(_, b)| matches!(b, b' ' | b'\t' | b',' | b'}')))
                        && let Some(start) = key.take()
                    {
                        self.flow_keys.push(start - value_start..i - value_start);
                    }
                }
                (None, b':')
                    if block_entry
                        && value_start == 0
                        && bytes
                            .peek()
                            .is_none_or(|(_, next)| matches!(next, b' ' | b'\t')) =>
                {
                    value_start = i + 1;
                    flow_start = Some(source.len() - source[value_start..].trim_start().len());
                }
                _ => {}
            }
        }

        // 닫히지 않은 한 줄 입력은 키와 값을 단정하지 않는다.
        if !flow.is_empty() {
            self.flow_keys.clear();
        }
        // |-, >+2 같은 블록 머리 뒤의 들여쓴 줄은 그대로 탐색한다.
        if self.quote.is_none()
            && let Some(marker) = content.split_ascii_whitespace().next_back()
            && let Some(flags) = marker.strip_prefix(['|', '>'])
            && flags
                .bytes()
                .all(|b| matches!(b, b'+' | b'-' | b'1'..=b'9'))
        {
            self.block_indent = Some(indent);
        }
        &content[value_start..]
    }
}

fn candidates(yaml: &str) -> Vec<Candidate> {
    let mut names = BTreeMap::<&str, Candidate>::new();
    let mut stack = Vec::new();
    let mut comments = CommentContext::default();
    for (line, source) in yaml.lines().enumerate() {
        let source = comments.content(source);
        let mut keys = comments.flow_keys.iter().peekable();
        // 한 줄 단위로 짝이 맞는 중괄호만 처리한다. 깊은 중첩에도 재귀 호출을 하지 않는다.
        stack.clear();
        let mut bytes = source.bytes().enumerate().peekable();
        while let Some((i, b)) = bytes.next() {
            if let Some(key) = keys.next_if(|key| key.start == i) {
                while bytes.next_if(|(pos, _)| *pos < key.end).is_some() {}
                continue;
            }
            let found = match b {
                b'$' if bytes.next_if(|(_, b)| *b == b'$').is_some() => continue,
                b'$' if bytes.next_if(|(_, b)| *b == b'{').is_some() => {
                    stack.push(i + 2);
                    continue;
                }
                b'$' => name_prefix(&source[i + 1..]).map(|name| (name, Expression::Direct)),
                b'}' => stack.pop().and_then(|start| reference(&source[start..i])),
                _ => continue,
            };
            if let Some((name, kind)) = found {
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

fn value_status(saved: bool, has_input: bool, rejection: Option<&str>) -> (&'static str, u32) {
    // 거부된 붙여넣기는 이전 값을 보존하지만 다시 확인하기 전까지 배포할 수 없다.
    if rejection.is_some() {
        ("입력 확인 필요", ORANGE)
    } else if has_input {
        ("입력됨", GREEN)
    } else if saved {
        ("저장값 유지", MUTED)
    } else {
        ("빈 값", ORANGE)
    }
}

impl Inspector {
    pub(super) fn open(yaml: &str) -> Self {
        Self {
            rows: candidates(yaml),
            missing_only: false,
            page: Cell::new(0),
        }
    }

    fn select_filter(&mut self, missing_only: bool) {
        if self.missing_only != missing_only {
            self.missing_only = missing_only;
            self.page.set(0);
        }
    }

    fn page_for<'a>(&self, keys: impl Iterator<Item = &'a str>) -> CandidatePage {
        let mut fields = BTreeMap::new();
        for (index, key) in keys.enumerate() {
            fields.entry(key.trim()).or_insert(index);
        }
        let matches = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, item)| (index, fields.get(item.name.as_str()).copied()));
        let missing = matches.clone().filter(|(_, field)| field.is_none()).count();
        let total = if self.missing_only {
            missing
        } else {
            self.rows.len()
        };
        let pages = total.div_ceil(PAGE);
        let page = self.page.get().min(pages.saturating_sub(1));
        // 마지막 항목을 채운 뒤 다시 이름을 지워도 이전 페이지로 튀지 않게 한다.
        self.page.set(page);
        let rows = matches
            .filter(|(_, field)| !self.missing_only || field.is_none())
            .skip(page * PAGE)
            .take(PAGE)
            .collect();
        CandidatePage {
            page,
            pages,
            missing,
            rows,
        }
    }

    fn current_page(&self, editor: &Editor, cx: &App) -> CandidatePage {
        self.page_for(
            editor
                .variables
                .iter()
                .map(|v| v.key.read(cx).text.as_str()),
        )
    }

    fn page_button(
        &self,
        index: usize,
        label: &'static str,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let missing_only = self.missing_only;
        control(("compose-ref-page", index), label, false).on_click(cx.listener(
            move |this, _, _, cx| {
                if let Some(edit) = &this.projects.edit
                    && let Some(view) = &edit.references
                    && view.missing_only == missing_only
                    && index < view.current_page(edit, cx).pages
                {
                    view.page.set(index);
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
                "한 줄 안에 완성된 $NAME 또는 ${NAME} 형식의 변수 후보를 찾지 못했습니다.",
                12.,
                MUTED,
            ));
        }
        let CandidatePage {
            page,
            pages,
            missing,
            rows,
        } = self.current_page(editor, cx);
        let mut nav = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold(format!("변수 후보 {}개", self.rows.len()), 13.))
            .child(label(
                format!("양식에 없는 이름 {missing}개"),
                12.,
                if missing > 0 { ORANGE } else { GREEN },
            ));
        for (missing_only, title) in [(false, "전체"), (true, "미작성")] {
            nav = nav.child(
                control(
                    ("compose-ref-filter", usize::from(missing_only)),
                    title,
                    self.missing_only == missing_only,
                )
                .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(view) = this
                        .projects
                        .edit
                        .as_mut()
                        .and_then(|e| e.references.as_mut())
                    {
                        view.select_filter(missing_only);
                        cx.notify();
                    }
                })),
            );
        }
        if pages > 1 {
            nav = nav
                .child(label(format!("{} / {pages}", page + 1), 12., MUTED).ml_auto())
                .when(page > 0, |r| {
                    r.child(self.page_button(page - 1, "이전", cx))
                })
                .when(page + 1 < pages, |r| {
                    r.child(self.page_button(page + 1, "다음", cx))
                });
        }
        panel = panel.child(nav).child(label(
            "각 줄에서 $NAME과 ${NAME}을 찾습니다. 실제 치환 여부는 배포 시 결정됩니다.",
            12.,
            MUTED,
        ));
        if rows.is_empty() {
            return panel.child(label(
                "미작성 이름이 없습니다. 전체를 누르면 각 변수의 입력 상태를 확인할 수 있습니다.",
                12.,
                MUTED,
            ));
        }
        for (index, field_index) in rows {
            let item = &self.rows[index];
            let field = field_index.map(|i| &editor.variables[i]);
            let exists = field.is_some();
            let (status, color) = match field {
                None => ("미작성", ORANGE),
                Some(v) => {
                    let value = v.value.read(cx);
                    value_status(v.saved, !value.text.is_empty(), value.rejection())
                }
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
            || view.rows.get(index).is_none_or(|item| item.name != name)
        {
            return;
        }
        let Some((_, current)) = view
            .current_page(edit, cx)
            .rows
            .into_iter()
            .find(|(i, _)| *i == index)
        else {
            return;
        };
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
    fn rejected_values_need_attention_even_when_a_previous_value_is_preserved() {
        for (saved, has_input, accepted) in [
            (false, false, ("빈 값", ORANGE)),
            (true, false, ("저장값 유지", MUTED)),
            (false, true, ("입력됨", GREEN)),
            (true, true, ("입력됨", GREEN)),
        ] {
            assert_eq!(
                value_status(saved, has_input, Some("줄바꿈을 제거하세요.")),
                ("입력 확인 필요", ORANGE)
            );
            assert_eq!(value_status(saved, has_input, None), accepted);
        }
    }

    #[test]
    fn missing_names_keep_original_indices_and_first_matching_form_row() {
        let mut view = Inspector::open("${A}\n${B}\n${C}\n${D}\n${DOCKER_HOST}\n${E}\n${F}");
        let keys = [" B ", "D", "B", " C", "a"];
        let all = view.page_for(keys.into_iter());
        assert_eq!(
            all.rows,
            [(0, None), (1, Some(0)), (2, Some(3)), (3, Some(1))]
        );
        assert_eq!((all.missing, all.page, all.pages), (4, 0, 2));
        view.page.set(1);
        view.select_filter(true);
        let missing = view.page_for(keys.into_iter());
        assert_eq!((missing.missing, missing.page, missing.pages), (4, 0, 1));
        assert_eq!(missing.rows, [(0, None), (4, None), (5, None), (6, None)]);
        assert_eq!(view.rows[missing.rows[1].0].name, "DOCKER_HOST");
        view.select_filter(false);
        assert_eq!(view.page_for(keys.into_iter()).rows, all.rows);
    }

    #[test]
    fn filling_the_last_missing_name_clamps_the_page_even_if_names_return() {
        let mut view = Inspector::open("${A}\n${B}\n${C}\n${D}\n${E}\n${F}");
        view.select_filter(true);
        view.page.set(1);
        view.select_filter(true);
        let tail = view.page_for(["A"].into_iter());
        assert_eq!((tail.page, tail.pages, tail.missing), (1, 2, 5));
        assert_eq!(tail.rows, [(5, None)]);
        let first = view.page_for(["A", "F"].into_iter());
        assert_eq!((first.page, first.pages, first.missing), (0, 1, 4));
        assert_eq!(view.page_for(["A"].into_iter()).page, 0);
        let done = view.page_for(["A", "B", "C", "D", "E", "F"].into_iter());
        assert_eq!((done.page, done.pages, done.missing), (0, 0, 0));
        assert!(done.rows.is_empty());
        view.select_filter(false);
        assert_eq!(view.page_for(std::iter::empty()).rows.len(), PAGE);
    }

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
    fn only_values_contribute_to_a_block_mapping_candidate() {
        let yaml = r###"labels:
  "com.example.${ONLY_KEY:?unused}": "${VALUE:-on}"
  com.example.${VALUE:?unused}: echo
  'it''s: ${KEY}': ${VALUE}
  "escaped \"${ANOTHER}\"": ${USER:-${FALLBACK}} # ${IGNORE}
  ${EMPTY}:
items:
  - "${MAPPED}": ${OTHER}"###;
        let rows = candidates(yaml);
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.first, r.count, r.expression))
                .collect::<Vec<_>>(),
            [
                ("VALUE", 2, 2, Expression::Direct),
                ("OTHER", 8, 1, Expression::Direct),
                ("USER", 5, 1, Expression::Default),
                ("FALLBACK", 5, 1, Expression::Nested),
            ]
        );
    }

    #[test]
    fn flow_mapping_keys_do_not_change_value_priority_count_or_first_line() {
        let yaml = r###"labels: {"app.${TAG:?unused}": "${VALUE:-x}", "app.$SHORT":"$VALUE"}
environment: { $NAME: "$NAME", 'prefix, ''a'': ${OTHER}': "${TAG:-${FALLBACK}}" } # $OFF
extra: [{ "$VALUE": "$VALUE" }, {"sub": {"$EXCLUDED": "$NAME"}}]"###;
        let rows = candidates(yaml);
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.first, r.count, r.expression))
                .collect::<Vec<_>>(),
            [
                ("VALUE", 1, 3, Expression::Direct),
                ("NAME", 2, 2, Expression::Direct),
                ("TAG", 2, 1, Expression::Default),
                ("FALLBACK", 2, 1, Expression::Nested),
            ]
        );
    }

    #[test]
    fn quoted_lists_and_commands_preserve_interpolation_that_looks_like_yaml_keys() {
        let yaml = r###"labels: ["prefix.$PART=$VALUE", "json={\"$BODY\":\"$VALUE\"}"]
command: echo {"$JSON": "$ARG"}
script: |
  {"$SCRIPT": "$LITERAL"}
items:
  - { "$OMIT": "https://example.invalid:$PORT/${PATHNAME:-home}", "$SKIP": "$KEEP: here" }
  - ["$PRESERVE: $ALSO", { "한글.$EXCLUDE": "$LAST" }]"###;
        let names = candidates(yaml)
            .into_iter()
            .map(|c| c.name)
            .collect::<BTreeSet<_>>();
        let expected = [
            "PART", "VALUE", "BODY", "JSON", "ARG", "SCRIPT", "LITERAL", "PORT", "PATHNAME",
            "KEEP", "PRESERVE", "ALSO", "LAST",
        ]
        .into_iter()
        .map(String::from)
        .collect::<BTreeSet<_>>();
        assert_eq!(names, expected);
    }

    #[test]
    fn unfinished_flow_falls_back_without_leaking_key_offsets_to_the_next_line() {
        for yaml in [
            "x: { $KEY: $VALUE\ny: $NEXT",
            "x: [{ $KEY: $VALUE ]\ny: $NEXT",
            "x: [{ $KEY: $VALUE }\ny: $NEXT",
        ] {
            let rows = candidates(yaml);
            assert_eq!(
                rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
                ["KEY", "VALUE", "NEXT"]
            );
        }
    }

    #[test]
    fn list_items_urls_tags_and_colons_in_multiline_values_keep_references() {
        let yaml = r###"labels:
  - "com.${PART}=${VALUE}: text"
  - plain.${NAME}=${HOST:-https://example.invalid:8080}
image: registry.invalid:5000/api:${TAG:-stable}
command: |
  ${LITERAL}: keep ${ALSO}
note: "start
  ${WRAPPED}: ${END}"
links:
  - ["${ONE}", {"key": "${TWO}"}]"###;
        let names = candidates(yaml)
            .into_iter()
            .map(|r| r.name)
            .collect::<BTreeSet<_>>();
        let expected = [
            "PART", "VALUE", "NAME", "HOST", "TAG", "LITERAL", "ALSO", "WRAPPED", "END", "ONE",
            "TWO",
        ]
        .into_iter()
        .map(String::from)
        .collect::<BTreeSet<_>>();
        assert_eq!(names, expected);
    }

    #[test]
    fn trailing_yaml_comments_cannot_create_or_promote_missing_names() {
        let yaml = "services:\r\n  app:\r\n    image: web:${TAG:-latest} # ${IGNORED:?demo}\r\n    restart: always\t# ${TAG:?example}\r\n    # ${OFF}\r\n    command: ${RUN} # ${RUN} ${TAG}\r\n";
        let mut inspector = Inspector::open(yaml);
        let fields = inspector
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.first, r.count, r.expression))
            .collect::<Vec<_>>();
        assert_eq!(
            fields,
            [
                ("RUN", 6, 1, Expression::Direct),
                ("TAG", 3, 1, Expression::Default)
            ]
        );
        inspector.select_filter(true);
        let page = inspector.page_for(["RUN"].into_iter());
        assert_eq!(
            (page.missing, page.pages, page.rows),
            (1, 1, vec![(1, None)])
        );
    }

    #[test]
    fn preserves_literal_hashes_and_quoted_values_before_the_comment() {
        let yaml = r###"labels:
  doc: https://example.invalid/guide#${ANCHOR} # ${OFF1}
  text: "say \"hi\" # ${MESSAGE}" # ${OFF2}
  title: 'it''s # ${LABEL}' # ${OFF3}
  list: ["# ${IN_LIST}", "${MORE}"] # ${OFF4}
  plain: don't # ${OFF5}
  hash: abc#def-${TAG}
  nested: "${VALUE:-#${BACKUP}}" # ${OFF6}
  text2: "한글 # ${NAME} $${ESCAPED}" # ${OFF7}"###;
        let names = candidates(yaml)
            .into_iter()
            .map(|r| r.name)
            .collect::<BTreeSet<_>>();
        let expected = [
            "ANCHOR", "MESSAGE", "LABEL", "IN_LIST", "MORE", "TAG", "VALUE", "BACKUP", "NAME",
        ]
        .into_iter()
        .map(String::from)
        .collect::<BTreeSet<_>>();
        assert_eq!(names, expected);
    }

    #[test]
    fn block_scalars_and_wrapped_quotes_keep_their_contents_and_end_at_the_right_line() {
        let yaml = r###"command: |- # ${OFF1}
  echo "here # ${IN_COMMAND}"
  # ${IN_LITERAL}
note: >-
  words # ${IN_FOLDED}

  more ${AGAIN}
wrapped: "start
  # ${WRAPPED}
  end" # ${OFF2}
image: example:${TAG} # ${OFF3}"###;
        let rows = candidates(yaml);
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.first))
                .collect::<Vec<_>>(),
            [
                ("IN_COMMAND", 2),
                ("IN_LITERAL", 3),
                ("IN_FOLDED", 5),
                ("AGAIN", 7),
                ("WRAPPED", 9),
                ("TAG", 11)
            ]
        );
    }

    #[test]
    fn recognizes_unbraced_names_and_skips_comments_escapes_and_malformed_names() {
        let yaml = "# ${IGNORE}\n  # ${KEY:-défaut}\n$${SKIP} $UNBRACED ${A/unsupported} ${A:} ${3BAD} ${한글}\n${UNCLOSED\n$$${_YES1} ${case} ${CASE}";
        let rows = candidates(yaml);
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["UNBRACED", "CASE", "_YES1", "case"]
        );
        assert_eq!(
            rows.iter().map(|r| r.first).collect::<Vec<_>>(),
            [3, 5, 5, 5]
        );
    }

    #[test]
    fn compose_short_names_share_first_use_and_operator_priority_with_braced_names() {
        let yaml = r#"image: example.invalid/api:$TAG
labels:
  "io.$KEY": "$TAG.$USER 한글$TAG끝"
  other: "D=$$IGNORED $$$USER $3bad $"
  check: "${TAG:?required} ${DEFAULT:-$BACKUP}" # $COMMENT
  adjacent: "$_A$B_2"
"#;
        let rows = candidates(yaml);
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.first, r.count, r.expression))
                .collect::<Vec<_>>(),
            [
                ("TAG", 1, 4, Expression::Required),
                ("USER", 3, 2, Expression::Direct),
                ("B_2", 6, 1, Expression::Direct),
                ("_A", 6, 1, Expression::Direct),
                ("DEFAULT", 5, 1, Expression::Default),
                ("BACKUP", 5, 1, Expression::Nested),
            ]
        );
    }

    #[test]
    fn overlong_short_names_never_offer_a_truncated_form_variable() {
        let name = "A".repeat(128);
        let source = format!("value: $AA{name} $한글 $0 ${name} $X{name}$LAST");
        let result = candidates(&source);
        assert_eq!(
            result
                .iter()
                .map(|r| (r.name.as_str(), r.count))
                .collect::<Vec<_>>(),
            [(name.as_str(), 1), ("LAST", 1)]
        );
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
