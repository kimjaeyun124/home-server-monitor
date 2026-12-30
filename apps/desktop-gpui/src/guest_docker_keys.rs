//! 검색 결과의 행 위치가 바뀌어도 사용자가 가리킨 대상을 다시 대조한다.
use super::*;
use std::cell::Cell;

#[derive(Clone, PartialEq, Debug)]
enum Entry {
    Group(Option<String>),
    Container(String),
}

#[derive(Default)]
pub(super) struct Cursor {
    current: Option<Entry>,
    reveal: Cell<bool>,
}

impl Cursor {
    // 실행 현황은 첫 Docker 응답 전에 검색어를 설정한다. 정확한 ID만 먼저
    // 기억하고 실제 열기는 position에서 현재 목록의 일치 여부를 확인한다.
    fn requested_container(query: &str) -> Option<Entry> {
        let (key, id) = query.trim().split_once(':')?;
        (key.eq_ignore_ascii_case("id") && crate::ssh::valid_id(id))
            .then(|| Entry::Container(id.to_ascii_lowercase()))
    }

    fn position(&self, entries: &[Entry]) -> Option<usize> {
        let current = self.current.as_ref()?;
        let mut hits = entries
            .iter()
            .enumerate()
            .filter(|(_, key)| *key == current);
        let (index, _) = hits.next()?;
        hits.next().is_none().then_some(index)
    }

    fn step(&mut self, entries: &[Entry], up: bool) -> Option<usize> {
        let Some(last) = entries.len().checked_sub(1) else {
            *self = Self::default();
            return None;
        };
        let next = match (self.position(entries), up) {
            (Some(i), true) => i.saturating_sub(1),
            (Some(i), false) => (i + 1).min(last),
            (None, true) => last,
            (None, false) => 0,
        };
        self.current = Some(entries[next].clone());
        self.reveal.set(true);
        Some(next)
    }

    pub fn group(&self, name: Option<&str>) -> bool {
        matches!(&self.current, Some(Entry::Group(project)) if project.as_deref() == name)
    }

    pub fn container(&self, id: &str) -> bool {
        matches!(&self.current, Some(Entry::Container(marker)) if marker == id)
    }

    pub fn back_to(&mut self, name: Option<String>) {
        self.current = Some(Entry::Group(name));
        // 그룹을 보는 동안 정렬이나 사용량이 바뀌면 저장한 위치에 다른 행이 올 수 있다.
        self.reveal.set(true);
    }

    pub fn reveal(&self) -> bool {
        self.reveal.take()
    }
}

impl Tools {
    fn entries(&self, cx: &gpui::App) -> Vec<Entry> {
        let rows = self.list.select(&self.docker, &self.search.read(cx).text);
        if self.view == View::Groups {
            return guest_docker_groups::summarize(&rows, self.list.order)
                .into_iter()
                .map(|g| Entry::Group(g.name.map(str::to_owned)))
                .collect();
        }
        rows.iter()
            .filter(|r| self.view.matches(r.item))
            .map(|r| Entry::Container(r.item.identifier().to_owned()))
            .collect()
    }

    pub(super) fn search_changed(&mut self, cx: &gpui::App) {
        self.list_changed();
        self.mark_only_result(cx);
    }

    pub(super) fn mark_only_result(&mut self, cx: &gpui::App) {
        self.cursor = Cursor::default();
        let field = self.search.read(cx);
        // 유일한 검색 결과도 입력 시점에 고정한다. 다음 조회로 교체되면 Enter로 열 수 없다.
        if field.composing() || field.text.trim().is_empty() {
            return;
        }
        self.cursor.current = match self.entries(cx).as_slice() {
            [only] => Some(only.clone()),
            [] if self.view == View::Containers => Cursor::requested_container(&field.text),
            _ => None,
        };
    }

    pub(super) fn navigate_results(&mut self, e: &KeyDownEvent, cx: &mut Context<Dashboard>) {
        let key = e.keystroke.key.as_str();
        if self.pending.is_some() || (key == "enter" && e.is_held) {
            return;
        }
        let entries = self.entries(cx);
        if key != "enter" {
            self.expanded = None;
            if self.cursor.step(&entries, key == "up") == Some(0) {
                self.scroll.set_offset(Default::default());
            }
        } else if let Some(i) = self.cursor.position(&entries) {
            match &entries[i] {
                Entry::Container(id) => {
                    self.expanded = (self.expanded.as_ref() != Some(id)).then(|| id.clone());
                    self.cursor.reveal.set(true);
                }
                Entry::Group(name) => {
                    self.change_view(View::Members(name.clone()));
                    self.mark_only_result(cx);
                }
            }
        } else {
            self.cursor = Cursor::default();
        }
        cx.notify();
    }
}

// 키를 눌렀을 때 한 번만 잘린 만큼 이동한다. 상세를 열 때는 내용 높이도 포함한다.
pub(super) fn reveal(scroll: gpui::ScrollHandle) -> impl IntoElement {
    gpui::canvas(
        move |item, w, _| {
            let view = scroll.bounds();
            let delta = if item.top() < view.top() || item.size.height > view.size.height {
                view.top() - item.top()
            } else {
                (view.bottom() - item.bottom()).min(px(0.))
            };
            if delta != px(0.) {
                scroll.set_offset(scroll.offset() + gpui::point(px(0.), delta));
                w.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_response_can_only_select_the_explicit_complete_id() {
        let id = "a".repeat(64);
        let exact = Entry::Container(id.clone());
        let cursor = Cursor {
            current: Cursor::requested_container(&format!(" ID:{} ", id.to_uppercase())),
            ..Default::default()
        };
        assert_eq!(cursor.position(&[]), None);
        let similar = Entry::Container(format!("{}b", &id[..63]));
        assert_eq!(cursor.position(std::slice::from_ref(&similar)), None);
        assert_eq!(cursor.position(&[similar, exact.clone()]), Some(1));
        assert_eq!(cursor.position(&[exact.clone(), exact]), None);
        for query in [
            id.clone(),
            format!("id:{}", &id[..63]),
            format!("id:{}g", &id[..63]),
            format!("id:{id} app"),
            format!("name:{id}"),
        ] {
            assert_eq!(Cursor::requested_container(&query), None);
        }
    }

    #[test]
    fn follows_id_after_resorting_but_never_reuses_a_position_or_short_id() {
        let mut c = Cursor::default();
        let first = Entry::Container("a".repeat(64));
        let other = Entry::Container("b".repeat(64));
        let replaced = Entry::Container(format!("{}b", "a".repeat(63)));
        c.step(&[first.clone(), other.clone()], false);
        assert_eq!(c.position(&[other.clone(), first.clone()]), Some(1));
        assert_eq!(c.position(&[replaced, other]), None);
        assert_eq!(c.position(&[first.clone(), first]), None);
        assert_eq!(c.step(&[], false), None);
        assert!(c.current.is_none());
    }

    #[test]
    fn group_names_cannot_collide_with_a_container_or_an_unassigned_group() {
        let mut c = Cursor::default();
        let key = "f".repeat(64);
        c.back_to(Some(key.clone()));
        assert!(c.group(Some(&key)));
        assert!(!c.group(None));
        assert!(!c.container(&key));
        assert_eq!(c.position(&[Entry::Container(key)]), None);
        c.back_to(None);
        assert!(c.group(None));
        assert!(!c.group(Some("unassigned")));
    }

    #[test]
    fn returning_to_a_project_follows_its_name_and_requests_one_visibility_check() {
        for selected in [Some("shop".to_string()), None] {
            let mut c = Cursor::default();
            c.back_to(selected.clone());
            let requested = Entry::Group(selected);
            let neighbor = Entry::Group(Some("lab".into()));
            assert_eq!(c.position(&[neighbor.clone(), requested.clone()]), Some(1));
            assert_eq!(c.position(&[requested, neighbor.clone()]), Some(0));
            assert!(c.reveal());
            assert!(!c.reveal());
            assert_eq!(c.position(&[neighbor]), None);
        }
    }

    #[test]
    fn keyboard_steps_stop_at_edges_and_request_one_scroll() {
        let rows = [
            Entry::Group(Some("a".into())),
            Entry::Group(Some("b".into())),
            Entry::Group(None),
        ];
        let mut c = Cursor::default();
        assert_eq!(c.step(&rows, true), Some(2));
        assert!(c.reveal());
        assert!(!c.reveal());
        assert_eq!(c.step(&rows, false), Some(2));
        assert_eq!(c.step(&rows, true), Some(1));
        assert_eq!(c.step(&rows, true), Some(0));
        assert_eq!(c.step(&rows, true), Some(0));
        assert!(c.group(Some("a")));
    }
}
