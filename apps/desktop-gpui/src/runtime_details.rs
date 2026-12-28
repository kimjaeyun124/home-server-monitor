//! 실행 현황에 이미 조회된 값만 펼친다. 로그와 Swarm 작업 조회는 별도 버튼에서만 시작한다.
use super::*;
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Selection {
    id: Option<String>,
    copied: Option<&'static str>,
    reveal: Cell<bool>,
}

fn page_ids<'a>(rows: &Results<'a>) -> Vec<&'a str> {
    rows.compose
        .values()
        .flatten()
        .map(|c| c.id.as_str())
        .chain(rows.services.iter().map(|(_, s)| s.id.as_str()))
        .chain(rows.local.iter().map(|c| c.id.as_str()))
        .collect()
}

impl Selection {
    fn set(&mut self, id: Option<String>) {
        self.reveal.set(id.is_some());
        self.id = id;
        self.copied = None;
    }

    pub(super) fn opened(&self, id: &str) -> bool {
        self.id.as_deref() == Some(id)
    }

    pub(super) fn close(&mut self) -> bool {
        if self.id.is_none() {
            return false;
        }
        self.set(None);
        true
    }

    pub(super) fn step(&mut self, filter: &mut Filter, catalog: &Catalog, query: &str, up: bool) {
        let rows = filter.select(catalog, query);
        let ids = page_ids(&rows);
        if ids.is_empty() {
            self.close();
            return;
        }
        let first = filter.page * PAGE;
        let index = match ids.iter().position(|id| self.opened(id)) {
            None if up => first + ids.len() - 1,
            None => first,
            Some(i) if up => (first + i).saturating_sub(1),
            Some(i) => (first + i + 1).min(rows.count - 1),
        };
        let target = if filter.page == index / PAGE {
            ids.get(index % PAGE).copied()
        } else {
            filter.page = index / PAGE;
            page_ids(&filter.select(catalog, query))
                .get(index % PAGE)
                .copied()
        };
        self.set(target.map(str::to_owned));
    }

    pub(super) fn name(
        &self,
        id: &str,
        name: &str,
        size: f32,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let expanded = self.opened(id);
        let id = id.to_owned();
        row()
            .id(SharedString::from(format!("runtime-name-{id}")))
            .role(gpui::Role::Button)
            .aria_label(format!(
                "{name} 상세 {}",
                if expanded { "접기" } else { "펼치기" }
            ))
            .gap(px(5.))
            .cursor_pointer()
            .min_w_0()
            .rounded(px(4.))
            .hover(|r| r.bg(rgb(0xf4f7fd)))
            .child(
                bold(name.to_owned(), size)
                    .min_w_0()
                    .truncate()
                    .when(expanded, |v| v.text_color(rgb(CPU))),
            )
            .child(
                icon(
                    if expanded {
                        "m5 9 7 7 7-7"
                    } else {
                        "m9 5 7 7-7 7"
                    },
                    if expanded { CPU } else { MUTED },
                    13.,
                )
                .flex_shrink_0(),
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                let p = &mut this.delivery;
                if !p.runtime() || e.click_count() != 1 {
                    return;
                }
                p.selection.set((!expanded).then(|| id.clone()));
                w.focus(&p.search.read(cx).focus.clone(), cx);
                cx.notify();
            }))
    }

    fn fields(&self, id: &str, name: &str, image: &str, cx: &Context<Dashboard>) -> Div {
        let values = [
            ("runtime-copy-name", "이름", name),
            ("runtime-copy-image", "이미지", image),
            ("runtime-copy-id", "ID", id),
        ];
        col()
            .relative()
            .flex_shrink_0()
            .bg(rgb(0xf4f7fd))
            .rounded(px(8.))
            .p(px(10.))
            .gap(px(6.))
            .children(values.into_iter().filter(|(_, _, s)| !s.is_empty()).map(
                |(key, title, raw)| {
                    let value = raw.to_owned();
                    let target = id.to_owned();
                    let copied = self.copied == Some(key);
                    row()
                        .gap(px(8.))
                        .items_start()
                        .child(
                            label(title, 12., MUTED)
                                .w(px(40.))
                                .pt(px(3.))
                                .flex_shrink_0(),
                        )
                        .child(
                            label(value.clone(), 12., INK)
                                .min_w_0()
                                .line_height(px(18.))
                                .pt(px(2.))
                                .flex_1(),
                        )
                        .child(
                            button(key, if copied { "완료" } else { "복사" }, copied)
                                .role(gpui::Role::Button)
                                .aria_label(format!("{title} 복사"))
                                .h(px(24.))
                                .flex_shrink_0()
                                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                                    let p = &mut this.delivery;
                                    if p.runtime()
                                        && p.selection.opened(&target)
                                        && e.click_count() == 1
                                    {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            value.clone(),
                                        ));
                                        p.selection.copied = Some(key);
                                        w.focus(&p.search.read(cx).focus.clone(), cx);
                                        cx.notify();
                                    }
                                })),
                        )
                },
            ))
    }
}

impl Panel {
    pub(super) fn inspected(
        &self,
        summary: Div,
        id: &str,
        name: &str,
        image: &str,
        cx: &Context<Dashboard>,
    ) -> Div {
        if !self.selection.opened(id) {
            return summary;
        }
        // 검색 결과가 페이지를 넘어갈 때 실행 상태와 원본 행까지 함께 보이게 한다.
        col()
            .relative()
            .gap(px(8.))
            .flex_shrink_0()
            .child(summary)
            .child(self.selection.fields(id, name, image, cx))
            .when(self.selection.reveal.take(), |v| {
                v.child(proxmox_page::reveal_row(self.scroll.clone()))
            })
    }
}
