//! 저장 공간에서 사용하는 파일 목록과 전송 확인 화면.
use super::*;
use time::{OffsetDateTime, UtcOffset};

const FOLDER: &str = "M3 5h7l2 3h9v11H3z M3 10h18";
const FILE: &str = "M6 3h8l5 5v13H6z M14 3v6h5 M9 13h7 M9 17h5";
const UPLOAD: &str = "M12 16V3 M6 9l6-6 6 6 M3 15v5h18v-5";
const PAGE: usize = 30;

fn control(id: impl Into<gpui::ElementId>, label: &'static str, active: bool) -> Stateful<Div> {
    button(id, label, active)
        .flex_shrink_0()
        .role(gpui::Role::Button)
        .aria_label(label)
        .border_1()
        .border_color(rgb(if active { 0xc7d9ff } else { LINE }))
}

fn size_label(size: u64) -> String {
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

impl Dashboard {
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
        if let Some(busy) = f.busy {
            header = header.child(label(busy, 12., CPU));
        } else if normal {
            header = header
                .child(
                    control("change-root", "폴더 변경", false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.files.clear_messages();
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
                let field = match this.files.mode {
                    Mode::Open => Some(&this.files.root),
                    Mode::Name(_) => Some(&this.files.name),
                    _ => None,
                };
                if field.is_some_and(|i| i.read(cx).composing()) {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "enter" if field.is_some_and(|i| i.read(cx).focus.is_focused(w)) => {
                        this.submit_files(w, cx);
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.cancel_files(w, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }));
        if !ready {
            panel = panel.child(label(
                "파일을 관리하려면 서버 연결과 실시간 갱신을 확인하세요.",
                12.,
                ORANGE,
            ));
        }
        if !f.notice.is_empty() {
            panel = panel.child(label(f.notice.clone(), 12., GREEN));
        }
        if !f.error.is_empty() {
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
            let mut path = row().gap(px(7.));
            if !folder.path.is_empty() && idle && ready {
                path =
                    path.child(control("root-folder", "처음", false).on_click(
                        cx.listener(|this, _, _, cx| this.browse_folder(Vec::new(), cx)),
                    ))
                    .child(
                        control("parent-folder", "상위 폴더", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(folder) = this.files.folder() {
                                    let mut path = folder.path.clone();
                                    path.pop();
                                    this.browse_folder(path, cx);
                                }
                            },
                        )),
                    );
            }
            path = path
                .child(label(location.clone(), 12., INK).flex_1().min_w_0())
                .child(div().w(px(162.)).child(f.search.clone()))
                .when(idle && ready, |r| {
                    r.child(
                        control("files-refresh", "새로고침", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.files.clear_messages();
                                this.refresh_folder(cx);
                            },
                        )),
                    )
                });
            panel = panel.child(path);
        } else {
            panel = panel.child(label(format!("대상 폴더   {location}"), 12., MUTED));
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
            Mode::Move { item, source } => panel
                .child(
                    row()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(7.))
                        .bg(rgb(BLUE_BG))
                        .child(
                            label(
                                format!("{}  ·  이동할 폴더를 선택하세요.", item.name),
                                12.,
                                INK,
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .when(idle, |r| r.child(cancel()))
                        .when(idle && ready && source != folder, |r| {
                            r.child(submit("여기로 이동"))
                        }),
                )
                .child(self.folder_rows(list, ready && idle, cx)),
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
        let filter = f.search.read(cx).text.trim().to_lowercase();
        let mut items = list.entries.iter().filter(|item| {
            if let Mode::Move {
                source,
                item: original,
            } = &f.mode
                && (item.kind != Kind::Folder
                    || (source == &list.folder && original.name == item.name))
            {
                return false;
            }
            filter.is_empty() || item.name.to_lowercase().contains(&filter)
        });
        let count = items.clone().count();
        let mut summary = row()
            .gap(px(6.))
            .child(label(format!("{count}개 항목"), 12., MUTED));
        if list.skipped > 0 {
            summary = summary.child(label(
                format!("표시할 수 없는 항목 {}개 제외", list.skipped),
                11.,
                MUTED,
            ));
        }
        let (summary, start) = self.file_pages(summary, count, cx);
        col()
            .gap(px(4.))
            .child(summary)
            .child(
                row()
                    .h(px(30.))
                    .px(px(8.))
                    .bg(rgb(0xf6f8fb))
                    .rounded(px(6.))
                    .child(label("이름", 12., MUTED).flex_1())
                    .child(label("크기", 12., MUTED).text_right().w(px(85.)))
                    .child(label("수정일 (KST)", 12., MUTED).text_right().w(px(126.)))
                    .child(div().w(px(135.))),
            )
            .when(count == 0, |r| {
                let hint = if !filter.is_empty() {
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
                    .by_ref()
                    .skip(start)
                    .take(PAGE)
                    .enumerate()
                    .map(|(i, item)| self.file_row(i, item, active, cx)),
            )
    }

    fn file_pages(&self, mut summary: Div, count: usize, cx: &Context<Self>) -> (Div, usize) {
        let page = self.files.page.min(count.saturating_sub(1) / PAGE);
        if count > PAGE {
            summary = summary
                .child(div().flex_1())
                .when(page > 0, |r| {
                    r.child(control("files-prev", "이전", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.files.page = page - 1;
                            cx.notify();
                        },
                    )))
                })
                .child(label(
                    format!("{} / {}", page + 1, count.div_ceil(PAGE)),
                    12.,
                    MUTED,
                ))
                .when((page + 1) * PAGE < count, |r| {
                    r.child(control("files-next", "다음", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.files.page = page + 1;
                            cx.notify();
                        },
                    )))
                });
        }
        (summary, page * PAGE)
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
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(folder) = this.files.folder() {
                                    let mut path = folder.path.clone();
                                    path.push(name.clone());
                                    this.files.clear_messages();
                                    this.browse_folder(path, cx);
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
        let total = files
            .iter()
            .fold(0u64, |sum, item| sum.saturating_add(item.size));
        let mut view = col().gap(px(8.)).child(
            row()
                .gap(px(8.))
                .child(bold(format!("업로드 대기 {}개", files.len()), 13.))
                .child(label(size_label(total), 12., MUTED))
                .when(done > 0, |r| {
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
                        |this, _, _, cx| {
                            if this.files.upload_conflicts().is_empty() {
                                this.files.first_page();
                                this.upload_next(cx);
                            }
                        },
                    )))
                }),
        );
        if !conflicts.is_empty() {
            view = view.child(label(
                "이름이 겹치는 항목을 대기열에서 제외하세요. 기존 파일은 유지됩니다.",
                12.,
                ORANGE,
            ));
        }
        if !idle && let Some(file) = files.front() {
            let bytes = f.progress.load(Ordering::Relaxed);
            let fraction = (bytes as f32 / file.size.max(1) as f32).min(1.);
            view = view
                .child(label(
                    format!(
                        "{}   ·   {} / {}",
                        file.name,
                        size_label(bytes),
                        size_label(file.size)
                    ),
                    12.,
                    CPU,
                ))
                .child(
                    div().rounded_full().bg(rgb(LINE)).h(px(5.)).child(
                        div()
                            .rounded_full()
                            .bg(rgb(CPU))
                            .h_full()
                            .w(relative(fraction)),
                    ),
                );
        }
        let (pages, start) = self.file_pages(row().gap(px(6.)), files.len(), cx);
        view.when(files.len() > PAGE, |v| v.child(pages)).children(
            files
                .iter()
                .enumerate()
                .skip(start)
                .take(PAGE)
                .map(|(i, file)| {
                    let conflict = conflicts.contains(file.name.as_str());
                    row()
                        .h(px(34.))
                        .gap(px(9.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(icon(FILE, MUTED, 16.))
                        .child(
                            label(file.name.clone(), 13., INK)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .when(conflict, |r| r.child(label("이름 중복", 12., ORANGE)))
                        .child(label(size_label(file.size), 12., MUTED))
                        .when(idle, |r| {
                            r.child(button(("exclude", i), "제외", false).on_click(cx.listener(
                                move |this, _, w, cx| {
                                    if this.files.busy.is_none()
                                        && let Mode::Upload { files, .. } = &mut this.files.mode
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
                }),
        )
    }
}
