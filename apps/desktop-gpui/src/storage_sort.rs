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
    pub column: Column,
    pub descending: bool,
}

impl View {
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
                        Scope::Files => item.kind == Kind::File,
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
