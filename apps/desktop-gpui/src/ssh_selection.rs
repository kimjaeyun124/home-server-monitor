//! 화면 선택은 로컬에서 처리한다. 셸의 편집 버퍼나 프롬프트 위치를 추측하지 않는다.
use super::*;
use kerminal_terminal::snapshot::TerminalRow;

#[derive(Clone, Copy)]
pub(super) struct Selection {
    anchor: TerminalPoint,
    head: TerminalPoint,
    epoch: u64,
    origin: u64,
}

fn cells(row: &TerminalRow) -> impl DoubleEndedIterator<Item = (Range<u16>, &str)> {
    row.runs.iter().flat_map(|run| {
        run.cell_spans.iter().map(move |span| {
            (
                span.column_range.clone(),
                &run.text[span.byte_range.clone()],
            )
        })
    })
}

fn line_end(row: &TerminalRow) -> u16 {
    cells(row)
        .rev()
        .find(|(_, s)| !s.trim().is_empty())
        .map_or(0, |(r, _)| r.end)
}

// 각 셀의 실제 열 범위를 따라가야 한글이나 결합 문자 중간에 선택이 끊기지 않는다.
fn step(row: &TerminalRow, column: u16, left: bool, word: bool) -> u16 {
    let mut result = column;
    let mut in_word = false;
    let mut visit = |(range, s): (Range<u16>, &str)| {
        if in_word && s.trim().is_empty() {
            return false;
        }
        result = if left { range.start } else { range.end };
        in_word |= !s.trim().is_empty();
        word
    };
    if left {
        cells(row)
            .rev()
            .filter(|(r, _)| r.start < column)
            .all(&mut visit);
    } else {
        cells(row).filter(|(r, _)| r.end > column).all(&mut visit);
    }
    result
}

impl Pane {
    pub(super) fn clear_selection(&mut self) {
        self.selection = None;
        self.anchor = None;
        self.engine.get_mut().set_selection(None);
    }

    pub(super) fn extend_selection(&mut self, key: &gpui::Keystroke) {
        let engine = self.engine.get_mut();
        let frame = engine.render_snapshot(RenderSnapshotRequest::default());
        let top = -(frame.scrollback_offset as i64);
        let cursor = TerminalPoint {
            line: top + i64::from(frame.cursor.row),
            column: frame.cursor.column,
        };
        let mut selection = self
            .selection
            .filter(|s| s.epoch == frame.grid_epoch && s.origin == frame.scroll_origin)
            .unwrap_or(Selection {
                anchor: cursor,
                head: cursor,
                epoch: frame.grid_epoch,
                origin: frame.scroll_origin,
            });
        let mut head = selection.head;
        let arrow = key.key.as_str();
        let first = -(frame.history_size as i64);
        let last = i64::from(frame.size.rows()) - 1;
        let mut destination = head.line.clamp(first, last);
        match arrow {
            "up" => {
                destination = if key.modifiers.platform {
                    first
                } else {
                    (destination - 1).max(first)
                }
            }
            "down" => {
                destination = if key.modifiers.platform {
                    last
                } else {
                    (destination + 1).min(last)
                }
            }
            _ => {}
        }
        let frame = if destination < top || destination > top + last {
            let offset = if destination < top {
                -destination
            } else {
                last - destination
            };
            engine.scroll_to_offset(offset.max(0) as usize);
            engine.render_snapshot(RenderSnapshotRequest::default())
        } else {
            frame
        };
        let Some(row) = frame.rows.iter().find(|r| r.absolute_line == destination) else {
            return;
        };
        head.line = destination;
        head.column = match arrow {
            "left" if key.modifiers.platform => 0,
            "right" if key.modifiers.platform => line_end(row).max(head.column),
            "left" | "right" => step(row, head.column, arrow == "left", key.modifiers.alt),
            "up" if key.modifiers.platform => 0,
            "down" if key.modifiers.platform => line_end(row),
            _ => cells(row)
                .find(|(r, _)| r.contains(&head.column))
                .map_or(head.column, |(r, _)| r.start),
        };
        selection.head = head;
        self.selection = Some(selection);
        self.anchor = None;
        let mut start = selection.anchor;
        let mut end = head;
        if (start.line, start.column) > (end.line, end.column) {
            std::mem::swap(&mut start, &mut end);
        }
        // 키보드 선택은 두 삽입점 사이이고 Kerminal은 마지막 셀까지 포함한다.
        if start == end {
            engine.set_selection(None);
            return;
        }
        let columns = frame.size.columns();
        if start.column == columns {
            start.line += 1;
            start.column = 0;
        }
        if end.column == 0 {
            end.line -= 1;
            end.column = columns;
        }
        end.column -= 1;
        engine.set_selection(
            ((start.line, start.column) <= (end.line, end.column)).then_some(TerminalSelection {
                start,
                end,
                kind: TerminalSelectionKind::Character,
            }),
        );
    }
}
