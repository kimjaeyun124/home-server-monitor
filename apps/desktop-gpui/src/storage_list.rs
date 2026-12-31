//! 저장 공간에서 사용하는 파일 목록과 전송 확인 화면.
use super::*;
use crate::dashboard::console::ToolLabel;
use time::{OffsetDateTime, UtcOffset};

const FOLDER: &str = "M3 5h7l2 3h9v11H3z M3 10h18";
const FILE: &str = "M6 3h8l5 5v13H6z M14 3v6h5 M9 13h7 M9 17h5";
const UPLOAD: &str = "M12 16V3 M6 9l6-6 6 6 M3 15v5h18v-5";
const PAGE: usize = 30;

#[derive(Clone, Copy, PartialEq)]
enum PageBar {
    Top,
    Bottom,
    Upload { has_conflicts: bool },
}

pub(super) struct PageJump {
    bar: PageBar,
    input: Entity<Input>,
    reveal: std::cell::Cell<bool>,
}

fn page_target(text: &str, composing: bool, pages: usize) -> Option<usize> {
    if composing || pages < 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<usize>()
        .ok()?
        .checked_sub(1)
        .filter(|&page| page < pages)
}

fn file_page_range(page: usize, count: usize) -> std::ops::Range<usize> {
    let start = page.min(count.saturating_sub(1) / PAGE) * PAGE;
    start..count.min(start.saturating_add(PAGE))
}

fn control(id: impl Into<gpui::ElementId>, label: &'static str, active: bool) -> Stateful<Div> {
    button(id, label, active)
        .flex_shrink_0()
        .role(gpui::Role::Button)
        .aria_label(label)
        .border_1()
        .border_color(rgb(if active { 0xc7d9ff } else { LINE }))
}

pub(super) fn size_label(size: u64) -> String {
    if size < 1024 {
        return format!("{size} B");
    }
    let mut n = size as f64;
    for suffix in ["KiB", "MiB", "GiB", "TiB", "PiB"] {
        n /= 1024.;
        if n < 1024. || suffix == "PiB" {
            return format!("{n:.1} {suffix}");
        }
    }
    size.to_string()
}

struct UploadSummary {
    waiting: usize,
    waiting_bytes: u64,
    current: Option<UploadProgress>,
}

struct UploadProgress {
    number: usize,
    total: usize,
    bytes: u64,
    size: u64,
    percent: u8,
}

fn upload_summary(
    mut sizes: impl ExactSizeIterator<Item = u64>,
    done: usize,
    progress: Option<u64>,
) -> UploadSummary {
    // 서버가 성공을 응답해야 첫 파일이 큐에서 빠진다. 실패 후에는 이 파일도 다시 대기한다.
    let total = done.saturating_add(sizes.len());
    let current = progress.and_then(|bytes| {
        let size = sizes.next()?;
        let bytes = bytes.min(size);
        // 큰 파일의 마지막 바이트 직전에도 반올림으로 100%가 되지 않도록 한다.
        let percent = if bytes == size {
            100
        } else {
            (u128::from(bytes) * 100 / u128::from(size)) as u8
        };
        Some(UploadProgress {
            number: done.saturating_add(1),
            total,
            bytes,
            size,
            percent,
        })
    });
    UploadSummary {
        waiting: sizes.len(),
        waiting_bytes: sizes.fold(0, u64::saturating_add),
        current,
    }
}

// 중복은 이름끼리 모으고, 나머지 행과 실제 전송 큐는 선택한 순서를 보존한다.
fn upload_order<'a>(
    names: impl ExactSizeIterator<Item = &'a str>,
    conflicts: &HashSet<&str>,
    start: usize,
) -> (Vec<usize>, usize) {
    if conflicts.is_empty() {
        return ((0..names.len()).skip(start).take(PAGE).collect(), 0);
    }
    let mut issues = Vec::new();
    let mut rest = Vec::new();
    for (index, name) in names.enumerate() {
        if conflicts.contains(name) {
            issues.push((name, index));
        } else {
            rest.push(index);
        }
    }
    let count = issues.len();
    issues.sort_unstable();
    (
        issues
            .into_iter()
            .map(|(_, index)| index)
            .chain(rest)
            .skip(start)
            .take(PAGE)
            .collect(),
        count,
    )
}

// Mac에서 고른 파일끼리만 중복된 이름은 사용자가 원본 폴더를 보고 고른다.
struct ExistingUploads {
    folder: Folder,
    items: Vec<(usize, LocalFile)>,
}

impl ExistingUploads {
    fn collect(list: &Listing, files: &VecDeque<LocalFile>) -> Option<Self> {
        let names: HashSet<_> = list.entries.iter().map(|e| e.name.as_str()).collect();
        let items: Vec<_> = files
            .iter()
            .enumerate()
            .filter(|(_, file)| names.contains(file.name.as_str()))
            .map(|(i, file)| (i, file.clone()))
            .collect();
        (items.len() > 1).then(|| Self {
            folder: list.folder.clone(),
            items,
        })
    }

    fn exclude(&self, list: &Listing, files: &mut VecDeque<LocalFile>) -> bool {
        if list.folder != self.folder {
            return false;
        }
        // 이전 화면에 남은 클릭으로 새롭게 추가된 동명 파일이 빠지지 않도록 대상을 확인한다.
        let Some(current) = Self::collect(list, files) else {
            return false;
        };
        if self.items.len() != current.items.len()
            || self
                .items
                .iter()
                .zip(&current.items)
                .any(|((i, a), (j, b))| i != j || a.name != b.name || !a.same_selection(b))
        {
            return false;
        }
        let names: HashSet<_> = self.items.iter().map(|(_, f)| f.name.as_str()).collect();
        files.retain(|file| !names.contains(file.name.as_str()));
        true
    }
}

fn modified(seconds: i64) -> String {
    let Ok(t) = OffsetDateTime::from_unix_timestamp(seconds) else {
        return "—".into();
    };
    let t = t.to_offset(UtcOffset::from_hms(9, 0, 0).unwrap());
    format!(
        "{:04}.{:02}.{:02}  {:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

fn child_folder_feedback<'a>(
    mode: &Mode,
    target: Option<&'a str>,
    busy: Option<&str>,
    error: &str,
) -> Option<(&'static str, &'a str)> {
    let name = target?;
    let title = match (mode, busy, error.is_empty()) {
        (Mode::Browse, Some(_), _) => "폴더 여는 중",
        (Mode::Browse, None, false) => "폴더 열기 실패",
        (Mode::Move { .. }, Some(_), _) => "이동 대상 폴더 여는 중",
        (Mode::Move { .. }, None, false) => "이동 대상 폴더 열기 실패",
        _ => return None,
    };
    Some((title, name))
}

impl Dashboard {
    pub(in crate::dashboard) fn child_folder_status(
        &self,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let f = &self.files;
        if self.page != Page::Storage {
            return None;
        }
        let (title, name) =
            child_folder_feedback(&f.mode, f.child_folder.as_deref(), f.busy, &f.error)?;
        let m = self.monitor.read(cx);
        let session = if m.pve.active {
            self.pve.route(m)?.session
        } else {
            let live = m.live.as_ref()?;
            live.latest.as_ref()?;
            Arc::downgrade(&live.session)
        };
        if !f.session.as_ref()?.ptr_eq(&session) {
            return None;
        }
        let failed = f.busy.is_none();
        let color = if failed { 0x954807 } else { CPU };
        let hint: SharedString = if failed {
            format!("{title} · {name}  {}", f.error)
        } else {
            format!("{title} · {name}")
        }
        .into();
        Some(
            row()
                .id("child-folder-status")
                .role(gpui::Role::Status)
                .aria_label(hint.clone())
                .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone())).into())
                .flex_shrink_0()
                .gap(px(8.))
                .px(px(18.))
                .py(px(8.))
                .border_t_1()
                .border_color(rgb(LINE))
                .bg(rgb(if failed { 0xfff5e8 } else { BLUE_BG }))
                .child(icon(FOLDER, color, 16.).flex_shrink_0())
                .child(label(title, 12., color).flex_shrink_0())
                .child(
                    bold(name.to_owned(), 12.)
                        .min_w_0()
                        .truncate()
                        .when(failed, |v| v.max_w(relative(0.35))),
                )
                .when(failed, |r| {
                    r.child(
                        label(f.error.clone(), 12., INK)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        control("dismiss-folder-error", "닫기", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                if this.files.busy.is_none() && this.files.child_folder.is_some() {
                                    this.files.clear_messages();
                                    cx.notify();
                                }
                            },
                        )),
                    )
                }),
        )
    }

    pub(in crate::dashboard) fn storage_files(&self, cx: &Context<Self>) -> Div {
        let f = &self.files;
        let connection = self.file_connection(cx);
        let name = connection
            .as_ref()
            .map(|c| c.destination.label())
            .unwrap_or_else(|| "서버".into());
        let ready = connection.is_some();
        let idle = f.busy.is_none();
        let normal = matches!(f.mode, Mode::Browse);
        let mut header = row()
            .gap(px(7.))
            .child(icon(FOLDER, CPU, 18.))
            .child(bold("파일 관리", 15.))
            .child(label(name, 12., MUTED))
            .child(div().flex_1());
        if let Some(busy) = f.busy.filter(|_| f.child_folder.is_none()) {
            header = header.child(label(busy, 12., CPU));
        } else if normal && idle {
            header = header
                .child(
                    control("change-root", "폴더 변경", false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.files.clear_messages();
                            this.files.page_jump = None;
                            this.files.mode = Mode::Open;
                            w.focus(&this.files.root.read(cx).focus.clone(), cx);
                            cx.notify();
                        },
                    )),
                )
                .when(ready, |r| {
                    r.child(
                        control("mkdir", "새 폴더", false)
                            .on_click(cx.listener(|this, _, w, cx| this.edit_file(None, w, cx))),
                    )
                    .child(
                        control("upload", "파일 업로드", true)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
                    )
                });
        }
        let mut panel = card()
            .p(px(16.))
            .gap(px(12.))
            .child(header)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if this.files.busy.is_some() || e.is_held {
                    return;
                }
                if this.files.browser_key(e, w, cx) {
                    cx.stop_propagation();
                    return;
                }
                let field = match this.files.mode {
                    Mode::Open => Some(&this.files.root),
                    Mode::Name(_) => Some(&this.files.name),
                    _ => None,
                };
                if field.is_some_and(|i| i.read(cx).composing()) {
                    return;
                }
                if field.is_some()
                    && e.keystroke.modifiers != Default::default()
                    && matches!(e.keystroke.key.as_str(), "enter" | "escape")
                {
                    cx.stop_propagation();
                    return;
                }
                match e.keystroke.key.as_str() {
                    "enter" if field.is_some_and(|i| i.read(cx).focus.is_focused(w)) => {
                        this.submit_files(w, cx);
                        cx.stop_propagation();
                    }
                    // 업로드 검토의 Esc는 창에서 전송 상태를 확인한 뒤 처리한다.
                    "escape" if !matches!(this.files.mode, Mode::Upload { .. }) => {
                        this.cancel_files(w, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }));
        if !ready && f.child_folder.is_none() {
            panel = panel.child(label(
                "파일을 관리하려면 서버 연결과 실시간 갱신을 확인하세요.",
                12.,
                ORANGE,
            ));
        }
        if !f.notice.is_empty() {
            panel = panel.child(label(f.notice.clone(), 12., GREEN));
        }
        if !f.error.is_empty() && f.child_folder.is_none() {
            panel = panel.child(label(f.error.clone(), 12., ORANGE));
        }
        let cancel = || {
            control("files-cancel", "취소", false)
                .on_click(cx.listener(|this, _, w, cx| this.cancel_files(w, cx)))
        };
        let submit = |text| {
            control("files-submit", text, true)
                .on_click(cx.listener(|this, _, w, cx| this.submit_files(w, cx)))
        };
        if matches!(f.mode, Mode::Open) {
            return panel.child(
                col().p(px(16.)).rounded(px(9.)).bg(rgb(0xf6f8fc)).gap(px(9.))
                    .child(bold("관리할 폴더 열기", 14.))
                    .child(label("기존 폴더의 경로를 입력하세요. 이 폴더 안에서 파일을 올리고 정리할 수 있습니다.", 12., MUTED))
                    .child(row().gap(px(8.))
                        .child(div().flex_1().min_w_0().child(f.root.clone()))
                        .when(idle && f.listing.is_some(), |r| r.child(cancel()))
                        .when(idle && ready, |r| r.child(submit("폴더 열기"))))
                    .child(label("~는 접속한 계정의 홈 폴더입니다. 폴더 선택은 현재 창에서만 유지됩니다.", 11.5, MUTED)));
        }
        let Some(list) = &f.listing else { return panel };
        let folder = &list.folder;
        let location = folder.display();
        let moving = matches!(f.mode, Mode::Move { .. });
        if normal || moving {
            let path = row()
                .id("storage-path")
                .anchor_scroll(Some(f.path_anchor.clone()))
                .gap(px(7.))
                .flex_wrap()
                .items_start()
                .child(self.folder_path(folder, idle && ready, cx))
                .child(
                    row()
                        .gap(px(7.))
                        .ml_auto()
                        .flex_shrink_0()
                        .child(div().w(px(162.)).child(f.search.clone()))
                        .child(label("⌘F", 11., MUTED))
                        .when(idle && ready, |r| {
                            r.child(control("files-refresh", "새로고침", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.files.clear_messages();
                                    this.refresh_folder(cx);
                                }),
                            ))
                        }),
                );
            panel = panel.child(path);
        } else {
            panel = panel.child(
                label(format!("대상 폴더   {location}"), 12., MUTED)
                    .id("storage-destination")
                    .anchor_scroll(Some(f.path_anchor.clone())),
            );
        }
        match &f.mode {
            Mode::Name(item) => {
                let title = item.as_ref().map_or_else(
                    || "새 폴더".into(),
                    |i| format!("이름 변경   ·   {}", i.name),
                );
                panel.child(bold(title, 13.)).child(
                    row()
                        .gap(px(7.))
                        .child(div().min_w_0().flex_1().child(f.name.clone()))
                        .when(idle, |r| r.child(cancel()))
                        .when(idle && ready, |r| {
                            r.child(submit(if item.is_some() {
                                "변경"
                            } else {
                                "만들기"
                            }))
                        }),
                )
            }
            Mode::Upload { files, done } => {
                panel.child(self.upload_review(files, *done, ready, cx))
            }
            Mode::Move { item, source } => {
                let conflict = source != folder && f.conflicts(&item.name);
                let locations = storage_path::move_paths(item, source, folder, conflict);
                panel
                    .child(
                        locations.child(
                            row()
                                .gap(px(6.))
                                .justify_end()
                                .when(idle, |r| r.child(cancel()))
                                .when(idle && ready && source != folder && !conflict, |r| {
                                    r.child(submit("여기로 이동"))
                                }),
                        ),
                    )
                    .child(self.folder_rows(list, ready && idle, cx))
            }
            Mode::Browse => panel
                .when(idle && ready, |v| {
                    v.drag_over::<ExternalPaths>(|s, _, _, _| {
                        s.bg(rgb(BLUE_BG)).border_color(rgb(CPU))
                    })
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        this.prepare_files(paths.paths(), cx)
                    }))
                    .child(
                        row()
                            .h(px(39.))
                            .rounded(px(7.))
                            .gap(px(8.))
                            .justify_center()
                            .bg(rgb(0xf5f8fe))
                            .child(icon(UPLOAD, CPU, 16.))
                            .child(label(
                                "Finder에서 파일을 끌어 놓거나 ‘파일 업로드’를 누르세요.",
                                12.,
                                MUTED,
                            )),
                    )
                })
                .child(self.folder_rows(list, ready && idle, cx)),
            Mode::Open => unreachable!(),
        }
    }

    fn folder_rows(&self, list: &Listing, active: bool, cx: &Context<Self>) -> Div {
        let f = &self.files;
        let filter = &f.search.read(cx).text;
        let mut items = f.view.items(list, &f.mode, filter);
        let browsing = matches!(f.mode, Mode::Browse);
        let usage = f.usage.as_ref().filter(|_| browsing).map(|panel| {
            let filtered = !filter.trim().is_empty() || f.view.min_bytes > 0;
            let chart = self.file_usage(panel, &items, filtered, cx);
            panel.filter(&mut items);
            chart
        });
        let count = items.len();
        let summary_row = || {
            row()
                .flex_wrap()
                .gap(px(6.))
                .child(label(format!("{count}개 항목"), 12., MUTED))
        };
        let mut summary = summary_row();
        if browsing && items.iter().any(|i| i.kind == Kind::File) {
            let size = usage::file_total(&items);
            summary = summary.child(label(format!("  ·  파일 합계 {size}"), 12., INK));
        }
        if list.skipped > 0 {
            summary = summary.child(label(
                format!("표시할 수 없는 항목 {}개 제외", list.skipped),
                11.,
                MUTED,
            ));
        }
        let (summary, start) = self.file_pages(summary, count, PageBar::Top, cx);
        col()
            .gap(px(4.))
            .when(browsing, |v| {
                v.child(self.file_filters(!filter.is_empty(), cx))
            })
            .when(browsing && f.view.scope == Scope::Files, |v| {
                v.child(self.file_size_filters(cx))
            })
            .when_some(usage, |v, chart| v.child(chart))
            .child(summary)
            .child(
                row()
                    .h(px(30.))
                    .px(px(8.))
                    .bg(rgb(0xf6f8fb))
                    .rounded(px(6.))
                    .child(
                        self.file_column(Column::Name, "이름", browsing, cx)
                            .flex_1(),
                    )
                    .child(
                        self.file_column(Column::Size, "크기", browsing, cx)
                            .justify_end()
                            .w(px(85.)),
                    )
                    .child(
                        self.file_column(Column::Modified, "수정일 (KST)", browsing, cx)
                            .justify_end()
                            .w(px(126.)),
                    )
                    .child(div().w(px(135.))),
            )
            .when(count == 0, |r| {
                let hint = if !filter.trim().is_empty()
                    || (browsing
                        && (f.view.scope != Scope::All
                            || f.usage.as_ref().is_some_and(|u| u.selected.is_some())))
                {
                    "검색 결과가 없습니다."
                } else if matches!(f.mode, Mode::Move { .. }) {
                    "이 위치에는 다른 하위 폴더가 없습니다."
                } else {
                    "폴더가 비어 있습니다."
                };
                r.child(label(hint, 13., MUTED).my(px(18.)).text_center())
            })
            .children(
                items
                    .into_iter()
                    .skip(start)
                    .take(PAGE)
                    .enumerate()
                    .map(|(i, item)| self.file_row(i, item, active, cx)),
            )
            .when(count > PAGE, |v| {
                v.child(
                    div()
                        .id("file-footer")
                        .pt(px(4.))
                        .child(self.file_pages(summary_row(), count, PageBar::Bottom, cx).0),
                )
            })
    }

    fn file_filters(&self, searching: bool, cx: &Context<Self>) -> Div {
        let mut tabs = row().gap(px(4.)).flex_wrap();
        for (id, (scope, title)) in [
            (Scope::All, "전체"),
            (Scope::Files, "파일"),
            (Scope::Folders, "폴더"),
            (Scope::Other, "링크 · 기타"),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                button(("file-type", id), title, self.files.view.scope == scope).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.files.view.set_scope(scope);
                        this.files.usage = None;
                        this.files.reset_page();
                        cx.notify();
                    }),
                ),
            );
        }
        if matches!(self.files.view.scope, Scope::All | Scope::Files) {
            tabs = tabs.child(
                control("file-usage", "확장자별 용량", self.files.usage.is_some()).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.files.usage = this.files.usage.is_none().then(usage::Panel::default);
                        this.files.reset_page();
                        cx.notify();
                    }),
                ),
            );
        }
        tabs.when(
            searching || self.files.view != View::default() || self.files.usage.is_some(),
            |v| {
                v.child(
                    button("file-reset", "초기화", false)
                        .ml_auto()
                        .on_click(cx.listener(|this, _, _, cx| this.files.reset_view(cx))),
                )
            },
        )
    }

    fn file_size_filters(&self, cx: &Context<Self>) -> Div {
        let mut choices = row()
            .gap(px(4.))
            .flex_wrap()
            .child(label("최소 크기", 12., MUTED));
        for (bytes, title) in [
            (0u64, "모든 크기"),
            (100 << 20, "100 MiB 이상"),
            (1 << 30, "1 GiB 이상"),
            (10 << 30, "10 GiB 이상"),
        ] {
            let active = self.files.view.min_bytes == bytes;
            choices = choices.child(control(("file-min-bytes", bytes), title, active).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.files.view.min_bytes = bytes;
                    this.files.reset_page();
                    if let Some(panel) = &mut this.files.usage {
                        panel.page = 0;
                    }
                    cx.notify();
                }),
            ));
        }
        choices
    }

    fn file_column(
        &self,
        column: Column,
        title: &'static str,
        browsing: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let view = &self.files.view;
        let selected = browsing && view.column == column;
        let color = if selected { CPU } else { MUTED };
        row()
            .id(title)
            .h_full()
            .gap(px(5.))
            .child(label(title, 12., color))
            .when(selected, |v| {
                v.child(label(if view.descending { "↓" } else { "↑" }, 12., color))
            })
            .when(browsing, |v| {
                v.cursor_pointer()
                    .hover(|s| s.bg(rgb(BLUE_BG)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.files.view.sort_by(column);
                        this.files.reset_page();
                        cx.notify();
                    }))
            })
    }

    fn open_page_jump(&mut self, bar: PageBar, w: &mut Window, cx: &mut Context<Self>) {
        if self.files.busy.is_some() || !matches!(self.files.mode, Mode::Browse | Mode::Move { .. })
        {
            return;
        }
        let input = Input::new(cx, "쪽 번호", "", false);
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        w.focus(&input.read(cx).focus.clone(), cx);
        self.files.page_jump = Some(PageJump {
            bar,
            input,
            reveal: true.into(),
        });
        cx.notify();
    }

    fn close_page_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(jump) = self.files.page_jump.take() {
            if jump.input.read(cx).focus.is_focused(w) {
                w.focus(&self.focus, cx);
            }
            cx.notify();
        }
    }

    fn submit_page_jump(&mut self, pages: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(jump) = &self.files.page_jump else {
            return;
        };
        if self.files.busy.is_some() || !matches!(self.files.mode, Mode::Browse | Mode::Move { .. })
        {
            return;
        }
        let input = jump.input.read(cx);
        let Some(page) = page_target(&input.text, input.composing(), pages) else {
            return;
        };
        self.close_page_jump(w, cx);
        self.files.page = page;
        // ScrollAnchor는 두 축을 모두 정렬하므로 경로의 왼쪽 여백만큼 화면이 밀리지 않게 한다.
        let scroll = self.files.scroll.clone();
        let x = scroll.offset().x;
        self.files.path_anchor.scroll_to(w, cx);
        w.on_next_frame(move |_, _| scroll.set_offset(gpui::point(x, scroll.offset().y)));
    }

    fn page_jump_editor(&self, jump: &PageJump, pages: usize, cx: &Context<Self>) -> Div {
        let input = jump.input.read(cx);
        let valid = page_target(&input.text, input.composing(), pages).is_some();
        let invalid = !valid && !input.text.is_empty() && !input.composing();
        let hint = if invalid {
            label(format!("1~{pages} 숫자만 입력"), 12., ORANGE)
        } else {
            label(format!("페이지 이동  1~{pages}쪽"), 12., MUTED)
        };
        let field = jump.input.clone();
        row()
            .ml_auto()
            .max_w_full()
            .flex_wrap()
            .gap(px(6.))
            .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.close_page_jump(w, cx)))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                if !matches!(key, "enter" | "escape") {
                    return;
                }
                // 번호 입력 중 Esc가 검색 조건이나 파일 이동 작업까지 취소하지 않게 한다.
                cx.stop_propagation();
                if e.is_held
                    || e.keystroke.modifiers != Default::default()
                    || field.read(cx).composing()
                {
                    return;
                }
                if key == "enter" {
                    this.submit_page_jump(pages, w, cx);
                } else {
                    this.close_page_jump(w, cx);
                }
            }))
            .child(hint.w(px(116.)).flex_shrink_0())
            .child(div().w(px(72.)).flex_shrink_0().child(jump.input.clone()))
            .child(
                control("files-jump-go", "이동", valid)
                    .aria_label("입력한 페이지로 이동")
                    .when(!valid, |b| b.opacity(0.45).cursor_default())
                    .when(valid, |b| {
                        b.on_click(cx.listener(move |this, _, w, cx| {
                            this.submit_page_jump(pages, w, cx);
                        }))
                    }),
            )
            .child(
                control("files-jump-cancel", "취소", false)
                    .on_click(cx.listener(|this, _, w, cx| this.close_page_jump(w, cx))),
            )
            .when(jump.reveal.take(), |r| {
                // 좁은 창에서 입력란이 다음 줄로 내려간 만큼만 세로 위치를 조정한다.
                let scroll = self.files.scroll.clone();
                r.relative().child(
                    gpui::canvas(
                        move |bounds, w, _| {
                            let view = scroll.bounds();
                            let shift = (view.top() - bounds.top()).max(px(0.))
                                + (view.bottom() - bounds.bottom()).min(px(0.));
                            if shift != px(0.) {
                                scroll.set_offset(scroll.offset() + gpui::point(px(0.), shift));
                                w.refresh();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
    }

    fn file_pages(
        &self,
        summary: Div,
        count: usize,
        bar: PageBar,
        cx: &Context<Self>,
    ) -> (Div, usize) {
        if count <= PAGE {
            return (summary, 0);
        }
        let range = file_page_range(self.files.page, count);
        let page = range.start / PAGE;
        let pages = count.div_ceil(PAGE);
        let (can_jump, has_conflicts) = match bar {
            PageBar::Top | PageBar::Bottom => (self.files.busy.is_none(), false),
            PageBar::Upload { has_conflicts } => (false, has_conflicts),
        };
        if can_jump && let Some(jump) = self.files.page_jump.as_ref().filter(|j| j.bar == bar) {
            return (
                summary.child(self.page_jump_editor(jump, pages, cx)),
                range.start,
            );
        }
        let position = if range.len() == 1 {
            format!("{}번째", range.end)
        } else {
            format!("{}–{}번째", range.start + 1, range.end)
        };
        let go = |id, title, to| {
            control(id, title, false).on_click(cx.listener(move |this, _, w, cx| {
                this.files.page_jump = None;
                this.files.path_anchor.scroll_to(w, cx);
                this.files.page = to;
                cx.notify();
            }))
        };
        let open_jump =
            cx.listener(move |this, _: &ClickEvent, w, cx| this.open_page_jump(bar, w, cx));
        let pager = row()
            .ml_auto()
            .flex_wrap()
            .gap(px(6.))
            .child(label(position, 12., MUTED))
            .when(has_conflicts && page > 0, |r| {
                r.child(go("first-upload-conflict", "첫 중복 보기", 0))
            })
            .when(!has_conflicts && page > 1, |r| {
                r.child(go("files-first", "처음", 0))
            })
            .when(page > 0, |r| r.child(go("files-prev", "이전", page - 1)))
            .child(label(format!("{} / {pages}쪽", page + 1), 12., MUTED))
            .when(page + 1 < pages, |r| {
                r.child(go("files-next", "다음", page + 1))
            })
            .when(page + 2 < pages, |r| {
                r.child(go("files-last", "끝", pages - 1))
            })
            .when(can_jump, |r| {
                r.max_w_full()
                    .child(control("files-jump", "페이지 이동", false).on_click(open_jump))
            });
        (summary.child(pager), range.start)
    }

    fn file_row(&self, i: usize, item: &Entry, active: bool, cx: &Context<Self>) -> Div {
        let folder = item.kind == Kind::Folder;
        let size = match item.kind {
            Kind::Folder => "폴더".into(),
            Kind::Link => "링크".into(),
            Kind::File => size_label(item.size),
            Kind::Other => "기타".into(),
        };
        let name = item.name.clone();
        let full_name = name.clone();
        let mut actions = row().w(px(135.)).justify_end().gap(px(4.));
        if active
            && matches!(self.files.mode, Mode::Browse)
            && matches!(item.kind, Kind::Folder | Kind::File)
        {
            let rename = item.clone();
            let moving = item.clone();
            actions = actions
                .child(button(("file-rename", i), "이름 변경", false).on_click(
                    cx.listener(move |this, _, w, cx| this.edit_file(Some(rename.clone()), w, cx)),
                ))
                .child(
                    button(("file-move", i), "이동", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(source) = this.files.folder().cloned() {
                                this.files.clear_messages();
                                this.files.first_page();
                                this.files.mode = Mode::Move {
                                    source,
                                    item: moving.clone(),
                                };
                                this.files
                                    .search
                                    .update(cx, |input, cx| input.set(String::new(), cx));
                                cx.notify();
                            }
                        },
                    )),
                );
        }
        row()
            .h(px(40.))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .id(("entry", i))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(full_name.clone().into())).into())
                    .gap(px(8.))
                    .min_w_0()
                    .flex_1()
                    .h_full()
                    .pr(px(8.))
                    .child(
                        icon(
                            if folder { FOLDER } else { FILE },
                            if folder { CPU } else { MUTED },
                            16.,
                        )
                        .flex_shrink_0(),
                    )
                    .child(label(item.name.clone(), 13., if folder { CPU } else { INK }).truncate())
                    .when(folder && active, |r| {
                        r.cursor_pointer()
                            .hover(|s| s.bg(rgb(0xf4f7fd)))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                if event.click_count() == 1 {
                                    this.open_child_folder(&name, cx);
                                }
                            }))
                    }),
            )
            .child(label(size, 12., MUTED).text_right().w(px(85.)))
            .child(
                label(modified(item.modified), 12., MUTED)
                    .text_right()
                    .w(px(126.)),
            )
            .child(actions)
    }

    fn exclude_existing_uploads(
        &mut self,
        existing: &ExistingUploads,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.files;
        let (Some(list), Mode::Upload { files, done: 0 }) = (&state.listing, &mut state.mode)
        else {
            return;
        };
        if state.busy.is_some() || !existing.exclude(list, files) {
            return;
        }
        let empty = files.is_empty();
        state.first_page();
        if empty {
            self.cancel_files(w, cx);
        } else {
            state.path_anchor.scroll_to(w, cx);
        }
        self.files.notice = format!(
            "서버와 이름이 같은 파일 {}개를 대기열에서 제외했습니다.",
            existing.items.len()
        );
        cx.notify();
    }

    fn upload_review(
        &self,
        files: &VecDeque<LocalFile>,
        done: usize,
        ready: bool,
        cx: &Context<Self>,
    ) -> Div {
        let f = &self.files;
        let idle = f.busy.is_none();
        let conflicts = if idle {
            f.upload_conflicts()
        } else {
            HashSet::new()
        };
        let (pages, start) = self.file_pages(
            row(),
            files.len(),
            PageBar::Upload {
                has_conflicts: !conflicts.is_empty(),
            },
            cx,
        );
        let (order, issues) =
            upload_order(files.iter().map(|f| f.name.as_str()), &conflicts, start);
        let summary = upload_summary(
            files.iter().map(|file| file.size),
            done,
            f.busy.map(|_| f.progress.load(Ordering::Relaxed)),
        );
        let mut view = col().gap(px(8.)).child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(bold(format!("업로드 대기 {}개", summary.waiting), 13.))
                .child(label(size_label(summary.waiting_bytes), 12., MUTED))
                .when(summary.current.is_some() || done > 0, |r| {
                    r.child(label(format!("완료 {done}개"), 12., GREEN))
                })
                .child(div().flex_1())
                .when(idle, |r| {
                    r.child(
                        control("upload-cancel", "취소", false)
                            .on_click(cx.listener(|this, _, w, cx| this.cancel_files(w, cx))),
                    )
                })
                .when(idle && ready && conflicts.is_empty(), |r| {
                    r.child(control("upload-send", "업로드", true).on_click(cx.listener(
                        |this, event: &ClickEvent, _, cx| {
                            if event.click_count() == 1
                                && this.files.busy.is_none()
                                && this.files.upload_conflicts().is_empty()
                            {
                                this.files.first_page();
                                this.upload_next(cx);
                            }
                        },
                    )))
                }),
        );
        if !conflicts.is_empty() {
            view = view.child(label(
                format!("이름이 겹치는 파일 {issues}개를 목록 맨 앞에 모았습니다. 제외해도 Mac과 서버의 원본은 유지됩니다."),
                12.,
                ORANGE,
            ));
            if done == 0
                && let Some(existing) = f
                    .listing
                    .as_ref()
                    .and_then(|list| ExistingUploads::collect(list, files))
            {
                let count = existing.items.len();
                let owner = Arc::downgrade(&f.owner);
                view = view.child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(label(
                            format!("전체 대기열 중 서버와 이름이 같은 파일 {count}개"),
                            12.,
                            MUTED,
                        ))
                        .child(
                            control("exclude-existing", "서버 중복 모두 제외", false).on_click(
                                cx.listener(move |this, event: &ClickEvent, w, cx| {
                                    if event.click_count() == 1
                                        && owner.ptr_eq(&Arc::downgrade(&this.files.owner))
                                    {
                                        this.exclude_existing_uploads(&existing, w, cx);
                                    }
                                }),
                            ),
                        ),
                );
            }
        }
        if let (Some(current), Some(file)) = (&summary.current, files.front()) {
            let stage = if current.bytes == current.size {
                "서버 확인 중"
            } else {
                "전송 중"
            };
            let name = file.name.clone();
            let position = format!("{stage} {} / {}", current.number, current.total);
            let amount = format!(
                "{} / {}",
                size_label(current.bytes),
                size_label(current.size)
            );
            let bar = div()
                .flex_1()
                .min_w_0()
                .rounded_full()
                .bg(rgb(LINE))
                .h(px(5.))
                .child(
                    div()
                        .rounded_full()
                        .bg(rgb(CPU))
                        .h_full()
                        .w(relative(f32::from(current.percent) / 100.)),
                );
            view = view
                .child(
                    row()
                        .gap(px(8.))
                        .child(label(position, 12., CPU).flex_shrink_0())
                        .child(
                            label(name.clone(), 12., INK)
                                .id("upload-current-name")
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ToolLabel(name.clone().into())).into()
                                }),
                        ),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .child(bar)
                        .child(label(format!("{}%", current.percent), 12., CPU).flex_shrink_0())
                        .child(label(amount, 12., MUTED).flex_shrink_0()),
                );
        }
        view.when(files.len() > PAGE, |v| v.child(pages))
            .children(order.into_iter().map(|i| {
                let file = &files[i];
                let conflict = conflicts.contains(file.name.as_str());
                let reason = if conflict && f.conflicts(&file.name) {
                    "서버에 있음"
                } else {
                    "대기열 중복"
                };
                let folder = if conflict {
                    file.source_folder_label(files.iter())
                } else {
                    file.source_folder().map(str::to_owned)
                };
                let source = folder.as_deref();
                let tip = source.map_or_else(
                    || file.name.clone(),
                    |name| format!("{name} / {}", file.name),
                );
                row()
                    .h(px(if conflict { 52. } else { 34. }))
                    .gap(px(9.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(icon(FILE, if conflict { ORANGE } else { MUTED }, 16.))
                    .when(i == 0 && summary.current.is_some(), |r| {
                        r.child(label("현재", 12., CPU).flex_shrink_0())
                    })
                    .child(
                        col()
                            .id(("upload-origin", i))
                            .flex_1()
                            .min_w_0()
                            .child(label(file.name.clone(), 13., INK).truncate())
                            .when(conflict, |v| {
                                v.child(
                                    label(
                                        format!(
                                            "대기열 {}번   ·   원본 폴더  {}",
                                            i + 1,
                                            source.unwrap_or("—")
                                        ),
                                        11.,
                                        MUTED,
                                    )
                                    .truncate(),
                                )
                            })
                            .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into()),
                    )
                    .when(conflict, |r| r.child(label(reason, 12., ORANGE)))
                    .child(label(size_label(file.size), 12., MUTED))
                    .when(idle, |r| {
                        let expected = file.clone();
                        r.child(button(("exclude", i), "제외", false).on_click(cx.listener(
                            move |this, event: &ClickEvent, w, cx| {
                                if event.click_count() == 1
                                    && this.files.busy.is_none()
                                    && let Mode::Upload { files, .. } = &mut this.files.mode
                                    && files
                                        .get(i)
                                        .is_some_and(|item| expected.same_selection(item))
                                {
                                    files.remove(i);
                                    if files.is_empty() {
                                        this.cancel_files(w, cx);
                                    }
                                    cx.notify();
                                }
                            },
                        )))
                    })
            }))
    }
}

#[cfg(test)]
mod existing_upload_tests {
    use super::*;
    use serde_json::json;

    fn listing() -> Listing {
        serde_json::from_value(json!({
            "folder": {"root": "~/test", "root_id": "root", "path": [], "id": "root"},
            "entries": [
                {"name": "old", "kind": "file", "size": 5, "modified": 1, "version": "v1"},
                {"name": "logs", "kind": "folder", "size": 0, "modified": 1, "version": "v2"}
            ],
            "skipped": 0
        }))
        .unwrap()
    }

    fn queued(name: &str) -> LocalFile {
        let mut file =
            LocalFile::prepare(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
                .unwrap();
        file.name = name.into();
        file
    }

    #[test]
    fn escape_can_dismiss_only_an_unstarted_upload_without_an_error() {
        let queue = |done| Mode::Upload {
            files: VecDeque::from([queued("report.txt")]),
            done,
        };
        let first = queue(0);
        assert!(first.can_dismiss_upload(None, ""));
        assert!(!first.can_dismiss_upload(Some("서버 확인 중"), ""));
        assert!(!first.can_dismiss_upload(None, "저장 여부를 확인할 수 없습니다."));
        assert!(!queue(1).can_dismiss_upload(None, ""));
        assert!(!Mode::Browse.can_dismiss_upload(None, ""));
    }

    #[test]
    fn skip_counts_each_server_collision_and_preserves_all_local_duplicates_in_order() {
        let list = listing();
        let mut files: VecDeque<_> = ["local", "old", "OLD", "logs", "local", "old", "end"]
            .into_iter()
            .map(queued)
            .collect();
        let selection = ExistingUploads::collect(&list, &files).unwrap();
        assert_eq!(selection.items.len(), 3);
        assert!(selection.exclude(&list, &mut files));
        assert_eq!(
            files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["local", "OLD", "local", "end"]
        );
        assert!(ExistingUploads::collect(&list, &files).is_none());
        assert!(!selection.exclude(&list, &mut files));
    }

    #[test]
    fn stale_folder_queue_or_local_source_never_removes_any_entry() {
        let mut list = listing();
        let mut files = VecDeque::from([queued("old"), queued("logs")]);
        let selection = ExistingUploads::collect(&list, &files).unwrap();
        list.folder.path.push("other".into());
        assert!(!selection.exclude(&list, &mut files));
        list.folder.path.clear();
        files.swap(0, 1);
        assert!(!selection.exclude(&list, &mut files));
        files.swap(0, 1);
        let mut other =
            LocalFile::prepare(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("README.md"))
                .unwrap();
        other.name = "logs".into();
        files[1] = other;
        assert!(!selection.exclude(&list, &mut files));
        assert_eq!(files.len(), 2);
        assert!(
            ExistingUploads::collect(&list, &files)
                .unwrap()
                .exclude(&list, &mut files)
        );
        assert!(files.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_folder_browse_keeps_the_full_target_until_success() {
        let name = "긴 폴더 이름 ".repeat(10);
        let target = Some(name.as_str());
        let reading = Some("폴더를 읽고 있습니다");
        assert_eq!(
            child_folder_feedback(&Mode::Browse, target, reading, ""),
            Some(("폴더 여는 중", name.as_str()))
        );
        assert_eq!(
            child_folder_feedback(&Mode::Browse, target, None, "접근 거부"),
            Some(("폴더 열기 실패", name.as_str()))
        );
        assert_eq!(child_folder_feedback(&Mode::Browse, target, None, ""), None);
        assert_eq!(
            child_folder_feedback(&Mode::Browse, None, reading, ""),
            None
        );
    }

    #[test]
    fn child_folder_move_distinguishes_choosing_a_folder_from_moving_the_item() {
        let mode = Mode::Move {
            source: serde_json::from_value(serde_json::json!({
                "root": "/fixture", "root_id": "r", "path": [], "id": "r"
            }))
            .unwrap(),
            item: serde_json::from_value(serde_json::json!({
                "name": "원본", "kind": "file", "size": 1, "modified": 0, "version": "v1"
            }))
            .unwrap(),
        };
        let target = Some("보관");
        assert_eq!(
            child_folder_feedback(&mode, target, Some("폴더를 읽고 있습니다"), ""),
            Some(("이동 대상 폴더 여는 중", "보관"))
        );
        assert_eq!(
            child_folder_feedback(&mode, target, None, "연결 끊김"),
            Some(("이동 대상 폴더 열기 실패", "보관"))
        );
        assert_eq!(
            child_folder_feedback(&mode, None, Some("이동 중"), ""),
            None
        );
        assert_eq!(child_folder_feedback(&mode, None, None, "이동 실패"), None);
    }

    #[test]
    fn child_folder_unrelated_modes_ignore_a_stale_target() {
        for mode in [
            Mode::Open,
            Mode::Name(None),
            Mode::Upload {
                files: VecDeque::new(),
                done: 0,
            },
        ] {
            assert_eq!(
                child_folder_feedback(&mode, Some("이전"), Some("처리 중"), ""),
                None
            );
            assert_eq!(
                child_folder_feedback(&mode, Some("이전"), None, "오류"),
                None
            );
        }
    }

    #[test]
    fn page_target_uses_one_based_numbers_through_the_partial_last_page() {
        for (count, last) in [(31usize, 2), (60, 2), (61, 3), (20_000, 667)] {
            let pages = count.div_ceil(PAGE);
            assert_eq!(page_target("1", false, pages), Some(0));
            let target = page_target(&last.to_string(), false, pages).unwrap();
            assert_eq!(target, last - 1);
            assert_eq!(file_page_range(target, count).end, count);
            assert_eq!(page_target(&(last + 1).to_string(), false, pages), None);
        }
        assert_eq!(page_target("1", false, 0), None);
        assert_eq!(page_target("1", false, 1), None);
    }

    #[test]
    fn page_target_rejects_uncommitted_text_whitespace_signs_and_overflow() {
        assert_eq!(page_target("2", true, 3), None);
        assert_eq!(page_target("2", false, 3), Some(1));
        for text in [
            "",
            " ",
            "0",
            "00",
            " 2",
            "2 ",
            "1 2",
            "2\n",
            "-1",
            "+2",
            "2.0",
            "２",
            "둘",
            "2쪽",
            "18446744073709551616",
        ] {
            assert_eq!(page_target(text, false, 12), None, "{text:?}");
        }
    }

    #[test]
    fn page_target_uses_search_size_and_extension_results_before_pagination() {
        let entries = (0..96)
            .map(|i| {
                let group = if i < 64 { "match" } else { "skip" };
                let ext = if i < 32 { "txt" } else { "zip" };
                let bytes = if i == 32 { 32 } else { 33 };
                serde_json::json!({
                    "name": format!("{group}-{i}.{ext}"), "kind": "file", "size": bytes,
                    "modified": 0, "version": "fixture"
                })
            })
            .collect::<Vec<_>>();
        let list: Listing = serde_json::from_value(serde_json::json!({
            "folder": {"root": "/fixture", "root_id": "r", "path": [], "id": "r"},
            "entries": entries, "skipped": 0
        }))
        .unwrap();
        let view = View {
            scope: Scope::Files,
            min_bytes: 33,
            ..View::default()
        };
        let mut items = view.items(&list, &Mode::Browse, "match");
        assert_eq!(items.len(), 63);
        usage::Panel {
            selected: Some("zip".into()),
            ..Default::default()
        }
        .filter(&mut items);
        assert_eq!(items.len(), 31);
        let pages = items.len().div_ceil(PAGE);
        assert_eq!(page_target("2", false, pages), Some(1));
        assert_eq!(page_target("3", false, pages), None);
        assert_eq!(
            page_target("3", false, list.entries.len().div_ceil(PAGE)),
            Some(2)
        );
    }

    #[test]
    fn file_pages_clamp_after_filtering_or_removing_the_last_file() {
        for (count, page, expected) in [
            (0, 0, 0..0),
            (1, 0, 0..1),
            (30, 0, 0..30),
            (31, 1, 30..31),
            (60, 2, 30..60),
            (61, usize::MAX, 60..61),
            (121, 2, 60..90),
            (121, 4, 120..121),
            (120, 4, 90..120),
            (3, 4, 0..3),
            (0, 4, 0..0),
        ] {
            assert_eq!(file_page_range(page, count), expected, "{page} / {count}");
        }
    }

    #[test]
    fn consecutive_file_pages_cover_large_folders_without_gaps_or_repeats() {
        for count in [31usize, 60, 121, 20_000] {
            let displayed = (0..count.div_ceil(PAGE)).flat_map(|page| file_page_range(page, count));
            assert!(displayed.eq(0..count));
        }
    }

    #[test]
    fn queue_review_keeps_original_indices_of_distant_conflicts() {
        let mut names = (0..62).map(|i| format!("file-{i}")).collect::<Vec<_>>();
        names[6] = "notes".into();
        names[56] = "notes".into();
        names[59] = "archive".into();
        let conflicts = HashSet::from(["notes", "archive"]);
        let pages = [0, PAGE, PAGE * 2]
            .into_iter()
            .flat_map(|start| {
                let (rows, count) =
                    upload_order(names.iter().map(String::as_str), &conflicts, start);
                assert_eq!(count, 3);
                rows
            })
            .collect::<Vec<_>>();
        assert_eq!(&pages[..3], &[59, 6, 56]);
        assert_eq!(
            &pages[3..],
            (0..62)
                .filter(|i| ![6, 56, 59].contains(i))
                .collect::<Vec<_>>()
        );
        names.remove(pages[0]);
        names.remove(pages[2]);
        let (rows, count) = upload_order(names.iter().map(String::as_str), &HashSet::new(), PAGE);
        assert_eq!((rows.len(), count), (30, 0));
        assert_eq!((rows[0], rows[29]), (30, 59));
        assert_eq!(names[6], "notes");
        assert_eq!(names[59], "file-61");
    }

    #[test]
    fn upload_counts_only_subsequent_files_as_waiting_until_acknowledged() {
        let sizes = [100, 40, 10];
        let before = upload_summary(sizes.into_iter(), 0, None);
        assert!(before.current.is_none());
        assert_eq!((before.waiting, before.waiting_bytes), (3, 150));

        let pending = upload_summary(sizes.into_iter(), 2, Some(100));
        assert_eq!((pending.waiting, pending.waiting_bytes), (2, 50));
        let active = pending.current.unwrap();
        assert_eq!((active.number, active.total), (3, 5));
        assert_eq!((active.bytes, active.size, active.percent), (100, 100, 100));
        let failed = upload_summary(sizes.into_iter(), 2, None);
        assert!(failed.current.is_none());
        assert_eq!((failed.waiting, failed.waiting_bytes), (3, 150));
        let next = upload_summary([40, 10].into_iter(), 3, Some(7));
        assert_eq!((next.waiting, next.waiting_bytes), (1, 10));
        let current = next.current.unwrap();
        assert_eq!((current.number, current.total, current.percent), (4, 5, 17));
    }

    #[test]
    fn upload_progress_is_bounded_and_never_rounds_a_partial_file_to_full() {
        for (size, bytes, pct) in [
            (0, 0, 100),
            (3, 0, 0),
            (3, 9, 100),
            (u64::MAX, u64::MAX - 1, 99),
            (u64::MAX, u64::MAX, 100),
        ] {
            let summary = upload_summary([size].into_iter(), 0, Some(bytes));
            let active = summary.current.unwrap();
            assert_eq!(active.bytes, size.min(bytes));
            assert_eq!(active.percent, pct);
            assert_eq!((summary.waiting, summary.waiting_bytes), (0, 0));
        }
        let empty = upload_summary([].into_iter(), 0, Some(0));
        assert!(empty.current.is_none());
        assert_eq!(
            upload_summary([u64::MAX, 1].into_iter(), 0, None).waiting_bytes,
            u64::MAX
        );
    }
}
