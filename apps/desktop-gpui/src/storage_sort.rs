//! 현재 조회한 항목의 참조만 정렬한다. 표시 순서와 파일 작업 대상의 식별은 독립적이다.
use super::{Entry, Kind, Listing, Mode};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Scope {
    #[default]
    All,
    Files,
    Folders,
    Other,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Column {
    #[default]
    Name,
    Size,
    Modified,
}

#[derive(Default, PartialEq)]
pub(super) struct View {
    pub scope: Scope,
    pub min_bytes: u64,
    pub column: Column,
    pub descending: bool,
}

impl View {
    pub(super) fn set_scope(&mut self, scope: Scope) {
        self.scope = scope;
        if scope != Scope::Files {
            self.min_bytes = 0;
        }
    }

    pub(super) fn sort_by(&mut self, column: Column) {
        self.descending = if self.column == column {
            !self.descending
        } else {
            column != Column::Name
        };
        self.column = column;
    }

    pub(super) fn items<'a>(&self, list: &'a Listing, mode: &Mode, query: &str) -> Vec<&'a Entry> {
        let filter = query.trim().to_lowercase();
        let mut items: Vec<_> = list
            .entries
            .iter()
            .filter(|item| {
                let visible = if let Mode::Move {
                    source,
                    item: original,
                } = mode
                {
                    item.kind == Kind::Folder
                        && !(source == &list.folder && original.name == item.name)
                } else {
                    match self.scope {
                        Scope::All => true,
                        Scope::Files => item.kind == Kind::File && item.size >= self.min_bytes,
                        Scope::Folders => item.kind == Kind::Folder,
                        Scope::Other => matches!(item.kind, Kind::Link | Kind::Other),
                    }
                };
                visible && (filter.is_empty() || item.name.to_lowercase().contains(&filter))
            })
            .collect();
        if matches!(mode, Mode::Move { .. }) {
            return items;
        }
        // 서버가 폴더 우선, 이름순으로 보낸다. 동률은 그 순서를 유지한다.
        let direction = |order: std::cmp::Ordering| {
            if self.descending {
                order.reverse()
            } else {
                order
            }
        };
        match self.column {
            Column::Name if self.descending => {
                for group in
                    items.chunk_by_mut(|a, b| (a.kind == Kind::Folder) == (b.kind == Kind::Folder))
                {
                    group.reverse();
                }
            }
            Column::Name => {}
            Column::Size => {
                items.sort_by(|a, b| match (a.kind == Kind::File, b.kind == Kind::File) {
                    (true, true) => direction(a.size.cmp(&b.size)),
                    (left, right) => right.cmp(&left),
                })
            }
            Column::Modified => items.sort_by(|a, b| direction(a.modified.cmp(&b.modified))),
        }
        items
    }
}

pub(super) fn regular_bytes(items: &[&Entry]) -> Option<u64> {
    items
        .iter()
        .filter(|i| i.kind == Kind::File)
        .try_fold(0_u64, |sum, i| sum.checked_add(i.size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listing() -> Listing {
        serde_json::from_value(json!({
            "folder":{"root":"~/work","root_id":"root","path":[],"id":"root"},
            "entries":[
                {"name":"logs","kind":"folder","size":400,"modified":100,"version":"v0"},
                {"name":"백업","kind":"folder","size":40,"modified":30,"version":"v1"},
                {"name":"a.zip","kind":"file","size":22,"modified":2,"version":"v2"},
                {"name":"b.zip","kind":"file","size":22,"modified":0,"version":"v3"},
                {"name":"empty","kind":"file","size":0,"modified":10,"version":"v4"},
                {"name":"latest","kind":"link","size":9000,"modified":50,"version":"v5"},
                {"name":"pipe","kind":"other","size":999,"modified":-20,"version":"v6"}
            ],"skipped":1
        }))
        .unwrap()
    }

    #[test]
    fn size_order_preserves_file_identity_ties_and_zero_excluding_link_sizes() {
        let list = listing();
        let mut view = View::default();
        view.sort_by(Column::Size);
        let all = view.items(&list, &Mode::Browse, "");
        assert!(std::ptr::eq(all[0], &list.entries[2]));
        assert!(std::ptr::eq(all[1], &list.entries[3]));
        assert_eq!(regular_bytes(&all), Some(44));
        assert_eq!(all[2].name, "empty");
        view.sort_by(Column::Size);
        let asc = view.items(&list, &Mode::Browse, "");
        assert_eq!(asc[0].name, "empty");
        assert!(asc[3].kind == Kind::Folder);
        assert_eq!(list.entries[0].name, "logs");
    }

    #[test]
    fn kind_and_search_apply_before_aggregation_with_folder_first_name_order() {
        let mut list = listing();
        let mut view = View::default();
        view.sort_by(Column::Name);
        assert_eq!(view.items(&list, &Mode::Browse, "")[0].name, "백업");
        view.scope = Scope::Files;
        assert!(view.items(&list, &Mode::Browse, "백업").is_empty());
        assert_eq!(
            regular_bytes(&view.items(&list, &Mode::Browse, "A.ZIP")),
            Some(22)
        );
        view.scope = Scope::Other;
        assert_eq!(view.items(&list, &Mode::Browse, "").len(), 2);
        view.scope = Scope::All;
        view.sort_by(Column::Modified);
        assert_eq!(view.items(&list, &Mode::Browse, "")[0].name, "logs");
        view.sort_by(Column::Modified);
        assert_eq!(view.items(&list, &Mode::Browse, "")[0].name, "pipe");
        list.entries[2].size = u64::MAX;
        assert_eq!(
            regular_bytes(&view.items(&list, &Mode::Browse, ".zip")),
            None
        );
    }

    #[test]
    fn minimum_size_is_inclusive_before_name_sort_and_total() {
        for minimum in [100_u64 << 20, 1 << 30, 10 << 30] {
            let mut list = listing();
            list.entries[0].size = minimum;
            list.entries[2].size = minimum;
            list.entries[3].size = minimum + 1;
            list.entries[4].size = minimum - 1;
            list.entries[5].size = u64::MAX;
            let mut view = View {
                scope: Scope::Files,
                min_bytes: minimum,
                ..View::default()
            };
            view.sort_by(Column::Size);
            let results = view.items(&list, &Mode::Browse, "");
            assert_eq!(results.len(), 2);
            assert_eq!(results[0].name, "b.zip");
            assert_eq!(regular_bytes(&results), Some(2 * minimum + 1));
            assert_eq!(
                regular_bytes(&view.items(&list, &Mode::Browse, " A.ZIP ")),
                Some(minimum)
            );
            assert!(view.items(&list, &Mode::Browse, "empty").is_empty());
            view.min_bytes = 0;
            assert_eq!(view.items(&list, &Mode::Browse, "").len(), 3);
        }
    }

    #[test]
    fn leaving_files_clears_the_size_condition_but_preserves_sort_order() {
        let list = listing();
        for other in [Scope::Folders, Scope::All, Scope::Other] {
            let mut view = View {
                scope: Scope::Files,
                min_bytes: 1 << 30,
                ..View::default()
            };
            view.sort_by(Column::Modified);
            view.set_scope(other);
            view.set_scope(Scope::Files);
            assert_eq!(view.min_bytes, 0);
            let files = view.items(&list, &Mode::Browse, "");
            assert_eq!(files.len(), 3);
            assert_eq!(files[0].name, "empty");
        }
    }

    #[test]
    fn moving_ignores_file_filter_and_excludes_only_the_original_folder() {
        let mut list = listing();
        let mode = Mode::Move {
            source: list.folder.clone(),
            item: list.entries[0].clone(),
        };
        let view = View {
            scope: Scope::Files,
            min_bytes: 10 << 30,
            column: Column::Size,
            descending: true,
        };
        let result = view.items(&list, &mode, "");
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].name, "백업");
        assert!(view.items(&list, &mode, "logs").is_empty());
        list.folder.path.push("another".into());
        assert_eq!(view.items(&list, &mode, "logs").len(), 1);
    }
}
