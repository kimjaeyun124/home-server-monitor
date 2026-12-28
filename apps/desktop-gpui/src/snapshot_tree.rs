//! API 목록의 순서는 보존하고 부모 관계를 따라 표시할 행만 따로 계산한다.
use super::Point;
use std::collections::{HashMap, HashSet};

pub(super) struct Branch<'a> {
    pub point: &'a Point,
    pub depth: usize,
    pub children: usize,
    pub context: bool,
    pub warning: Option<&'static str>,
}

pub(super) struct Layout<'a> {
    pub rows: Vec<Branch<'a>>,
    pub forks: usize,
    pub current_index: Option<usize>,
}

// 스냅샷마다 부모는 최대 한 개다. 순환은 화면에서만 한 번 끊고 원래 부모 이름은 상세에 남긴다.
fn disconnect_cycles(parents: &mut [Option<usize>], warnings: &mut [Option<&'static str>]) {
    let mut seen = vec![None; parents.len()];
    for start in 0..parents.len() {
        let mut next = Some(start);
        while let Some(i) = next {
            if let Some(owner) = seen[i] {
                if owner == start {
                    warnings[i] = Some("부모 순환");
                    parents[i] = None;
                }
                break;
            }
            seen[i] = Some(start);
            next = parents[i];
        }
    }
}

pub(super) fn layout<'a>(
    points: &'a [Point],
    current: Option<&str>,
    hits: Option<&[&Point]>,
    collapsed: &HashSet<String>,
) -> Layout<'a> {
    let by_name: HashMap<_, _> = points
        .iter()
        .enumerate()
        .map(|(i, p)| (p.name.as_str(), i))
        .collect();
    let mut warnings = vec![None; points.len()];
    let mut parents = vec![None; points.len()];
    for (i, p) in points.iter().enumerate() {
        if let Some(parent) = p.parent.as_deref() {
            parents[i] = by_name.get(parent).copied();
            if parents[i].is_none() {
                warnings[i] = Some("부모 누락");
            }
        }
    }
    disconnect_cycles(&mut parents, &mut warnings);

    let mut roots = Vec::new();
    let mut children = vec![Vec::new(); points.len()];
    for (i, &parent) in parents.iter().enumerate() {
        match parent {
            Some(parent) => children[parent].push(i),
            None => roots.push(i),
        }
    }
    // 검색 중에는 접은 분기 안의 일치 항목도 찾고 필요한 상위 경로만 함께 보여 준다.
    let mut included = vec![hits.is_none(); points.len()];
    let mut direct = included.clone();
    if let Some(hits) = hits {
        for hit in hits {
            let Some(&index) = by_name.get(hit.name.as_str()) else {
                continue;
            };
            direct[index] = true;
            let mut next = Some(index);
            while let Some(i) = next {
                if included[i] {
                    break;
                }
                included[i] = true;
                next = parents[i];
            }
        }
    }
    let mut view = Layout {
        rows: Vec::new(),
        forks: children.iter().filter(|c| c.len() > 1).count(),
        current_index: None,
    };
    // 경로가 깊어도 호출 스택을 사용하지 않는다. 형제끼리는 기존 최신순이다.
    let mut stack: Vec<_> = roots.into_iter().rev().map(|i| (i, 0, false)).collect();
    let mut index = 0;
    while let Some((i, depth, hidden)) = stack.pop() {
        let point = &points[i];
        if current == Some(&point.name) {
            // 현재 기준으로 이동하면 분기를 전부 펼치므로 원래 순서의 위치를 사용한다.
            view.current_index = Some(index);
        }
        index += 1;
        if !hidden && included[i] {
            view.rows.push(Branch {
                point,
                depth,
                children: children[i].len(),
                context: !direct[i],
                warning: warnings[i],
            });
        }
        let hide = hidden || (hits.is_none() && collapsed.contains(&point.name));
        stack.extend(
            children[i]
                .iter()
                .rev()
                .map(|&child| (child, depth + 1, hide)),
        );
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(name: &str, parent: Option<&str>) -> Point {
        Point {
            name: name.into(),
            parent: parent.map(str::to_owned),
            time: None,
            description: String::new(),
            state: None,
            ram: false,
        }
    }

    fn rows<'a>(view: &Layout<'a>) -> Vec<(&'a str, usize)> {
        view.rows
            .iter()
            .map(|b| (b.point.name.as_str(), b.depth))
            .collect()
    }

    #[test]
    fn siblings_keep_latest_order_even_when_children_precede_parents() {
        let all = [
            point("right", Some("root")),
            point("other", None),
            point("tip", Some("left")),
            point("left", Some("root")),
            point("root", None),
        ];
        let view = layout(&all, Some("tip"), None, &HashSet::new());
        assert_eq!(
            rows(&view),
            vec![
                ("other", 0),
                ("root", 0),
                ("right", 1),
                ("left", 1),
                ("tip", 2)
            ]
        );
        assert_eq!((view.forks, view.current_index), (1, Some(4)));
        assert_eq!(view.rows[1].children, 2);
        assert!(view.rows.iter().all(|b| !b.context && b.warning.is_none()));
    }

    #[test]
    fn search_temporarily_reveals_shared_path_without_changing_folds() {
        let all = [
            point("a", Some("middle")),
            point("b", Some("middle")),
            point("c", Some("root")),
            point("middle", Some("root")),
            point("root", None),
        ];
        let folds = HashSet::from(["middle".into(), "root".into()]);
        let found = layout(&all, Some("b"), Some(&[&all[1], &all[0], &all[3]]), &folds);
        assert_eq!(
            rows(&found),
            [("root", 0), ("middle", 1), ("a", 2), ("b", 2)]
        );
        assert!(found.rows[0].context);
        assert!(found.rows[1..].iter().all(|b| !b.context));
        assert_eq!(found.current_index, Some(4));
        let hidden = layout(&all, Some("b"), None, &folds);
        assert_eq!(rows(&hidden), [("root", 0)]);
        assert_eq!(hidden.current_index, found.current_index);
        assert!(layout(&all, None, Some(&[]), &folds).rows.is_empty());
    }

    #[test]
    fn broken_links_are_visible_once_without_changing_reported_parent() {
        let all = [
            point("leaf", Some("a")),
            point("a", Some("b")),
            point("b", Some("a")),
            point("self", Some("self")),
            point("orphan", Some("removed")),
        ];
        let view = layout(&all, Some("deleted"), None, &HashSet::new());
        assert_eq!(view.current_index, None);
        assert_eq!(
            rows(&view),
            [("a", 0), ("leaf", 1), ("b", 1), ("self", 0), ("orphan", 0)]
        );
        assert_eq!(view.rows[0].point.parent.as_deref(), Some("b"));
        assert_eq!(
            view.rows
                .iter()
                .filter_map(|b| b.warning)
                .collect::<Vec<_>>(),
            ["부모 순환", "부모 순환", "부모 누락"]
        );
        let found = layout(&all, None, Some(&[&all[2]]), &HashSet::new());
        assert_eq!(rows(&found), [("a", 0), ("b", 1)]);
    }

    #[test]
    fn deep_history_uses_the_full_index_even_when_only_one_row_is_visible() {
        let all: Vec<_> = (0..10_000usize)
            .rev()
            .map(|i| {
                point(
                    &i.to_string(),
                    i.checked_sub(1).map(|p| p.to_string()).as_deref(),
                )
            })
            .collect();
        let view = layout(&all, Some("9999"), None, &HashSet::from(["0".into()]));
        assert_eq!(rows(&view), [("0", 0)]);
        assert_eq!(view.current_index, Some(9999));
        let view = layout(&all, None, Some(&[&all[0]]), &HashSet::new());
        assert_eq!(view.rows.len(), 10_000);
        assert_eq!(view.rows.last().unwrap().depth, 9999);
    }
}
