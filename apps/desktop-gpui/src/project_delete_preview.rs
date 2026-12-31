//! 삭제 확인 화면에서만 조회한 자원을 보여 준다. 실제 삭제 요청에는 조회 결과를 넣지 않는다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::deploy_client::{DeletePreview, ProxyImpact, ResourceNames};

const PER_PAGE: usize = 12;

#[derive(Default)]
struct Matches {
    page: usize,
    rows: Vec<usize>,
}

impl Matches {
    fn find(&mut self, group: Option<&ResourceNames>, query: &str) {
        self.rows.clear();
        let Some(group) = group.filter(|g| g.names.len() == g.total) else {
            return;
        };
        if query.is_empty() || query.len() > 255 {
            return;
        }
        for (index, name) in group.names.iter().enumerate() {
            if name.to_ascii_lowercase().contains(query) {
                self.rows.push(index);
            }
        }
        if let Some(first) = self.rows.first() {
            self.page = first / PER_PAGE;
        }
    }

    fn next_page(&self) -> Option<usize> {
        self.rows
            .iter()
            .map(|i| i / PER_PAGE)
            .find(|page| *page > self.page)
            .or_else(|| self.rows.first().map(|i| i / PER_PAGE))
            .filter(|page| *page != self.page)
    }
}

// 쪽 번호는 이번 조회에만 속한다. 선택 옵션은 기존 삭제 요청에 그대로 둔다.
pub(super) struct Inventory {
    pub(super) preview: DeletePreview,
    search: Entity<Input>,
    scroll: gpui::ScrollHandle,
    query: String,
    volumes: Matches,
    images: Matches,
}

impl Inventory {
    pub(super) fn new(
        preview: DeletePreview,
        scroll: &gpui::ScrollHandle,
        cx: &mut Context<Dashboard>,
    ) -> Self {
        let search = Input::new(cx, "볼륨·이미지 이름 찾기  ⌘F", "", false);
        cx.observe(&search, |this, field, cx| {
            let Some(view) = this
                .projects
                .delete_preview
                .as_mut()
                .filter(|v| v.search == field)
            else {
                return;
            };
            let input = field.read(cx);
            if input.composing() {
                return;
            }
            let query = input.text.trim().to_ascii_lowercase();
            if query != view.query {
                view.volumes.find(view.preview.volumes.as_ref(), &query);
                view.images.find(view.preview.images.as_ref(), &query);
                view.query = query;
                cx.notify();
            }
        })
        .detach();
        Self {
            preview,
            search,
            scroll: scroll.clone(),
            query: String::new(),
            volumes: Matches::default(),
            images: Matches::default(),
        }
    }

    fn searchable(&self) -> bool {
        [&self.preview.volumes, &self.preview.images]
            .into_iter()
            .flatten()
            .any(|group| group.total > 0 && group.total == group.names.len())
    }

    pub(super) fn search_key(
        &self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Dashboard>,
    ) -> bool {
        if !self.searchable() || e.keystroke.modifiers.shift {
            return false;
        }
        let field = self.search.read(cx);
        match (e.keystroke.modifiers.platform, e.keystroke.key.as_str()) {
            (true, "f") => {
                w.focus(&field.focus.clone(), cx);
                // 이미 입력 칸에 포커스가 있어도 목록 끝에서 다시 찾을 수 있어야 한다.
                self.scroll.set_offset(Default::default());
                cx.notify();
            }
            (false, "escape") if field.focus.is_focused(w) => {
                if field.composing() || e.is_held {
                    return true;
                }
                if field.text.is_empty() {
                    return false;
                }
                self.search.update(cx, |s, cx| s.set(String::new(), cx));
            }
            (false, "enter") if field.focus.is_focused(w) => {}
            _ => return false,
        }
        true
    }
}

pub(super) fn request(pending: &Request) -> Option<Request> {
    let Request::Delete {
        name,
        generation,
        last_event,
        ..
    } = pending
    else {
        return None;
    };
    Some(Request::DeletePreview {
        name: name.clone(),
        generation: generation.clone(),
        last_event: last_event.clone(),
    })
}

fn page_range(page: usize, total: usize) -> std::ops::Range<usize> {
    let last = total.saturating_sub(1) / PER_PAGE;
    let start = page.min(last) * PER_PAGE;
    start..start.saturating_add(PER_PAGE).min(total)
}

fn page_controls(
    resource: DeleteResource,
    title: &str,
    page: usize,
    last: usize,
    next_match: Option<usize>,
    cx: &Context<Dashboard>,
) -> Div {
    let key = match resource {
        DeleteResource::Volumes => "volumes",
        DeleteResource::Images => "images",
    };
    let turn = |action: &str, caption: &'static str, to: usize| {
        let id = SharedString::from(format!("delete-{key}-{action}"));
        let btn = control(id, caption, false)
            .role(gpui::Role::Button)
            .aria_label(format!("{title} {caption} 쪽"))
            .px(px(8.))
            .flex_shrink_0();
        if to == page {
            return btn.opacity(0.38).cursor_default();
        }
        btn.on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            if event.click_count() == 1
                && let Some(view) = &mut this.projects.delete_preview
            {
                match resource {
                    DeleteResource::Volumes => view.volumes.page = to,
                    DeleteResource::Images => view.images.page = to,
                }
                cx.notify();
            }
        }))
    };
    row()
        .gap(px(4.))
        .flex_wrap()
        .when(last > 1, |r| r.child(turn("first", "처음", 0)))
        .child(turn("prev", "이전", page.saturating_sub(1)))
        .child(turn("next", "다음", (page + 1).min(last)))
        .when(last > 1, |r| r.child(turn("last", "끝", last)))
        .when_some(next_match, |r, to| r.child(turn("match", "다음 일치", to)))
}

fn candidates(
    resource: DeleteResource,
    group: Option<&ResourceNames>,
    matches: &Matches,
    searching: bool,
    cx: &Context<Dashboard>,
) -> Div {
    let title = match resource {
        DeleteResource::Volumes => "전용 데이터 볼륨",
        DeleteResource::Images => "원본 이미지 후보",
    };
    let section = col().flex_1().flex_basis(px(225.)).min_w_0().gap(px(4.));
    let Some(group) = group.filter(|g| g.total == g.names.len()) else {
        return section.child(bold(title, 12.)).child(label(
            "확인 불가 · 보존하거나 다시 조회하세요.",
            12.,
            ORANGE,
        ));
    };
    let mut list = section.child(bold(format!("{title}  ·  {}개", group.total), 12.));
    if searching {
        list = list.child(label(
            format!("이름 일치 {}개", matches.rows.len()),
            12.,
            CPU,
        ));
    }
    let range = page_range(matches.page, group.total);
    let pages = group.total.div_ceil(PER_PAGE);
    if pages > 1 {
        let page = range.start / PER_PAGE;
        list = list
            .child(label(
                format!(
                    "{}–{}번째  ·  {} / {pages}쪽",
                    range.start + 1,
                    range.end,
                    page + 1
                ),
                12.,
                MUTED,
            ))
            .child(page_controls(
                resource,
                title,
                page,
                pages - 1,
                matches.next_page(),
                cx,
            ));
    }
    for index in range {
        let full = SharedString::from(group.names[index].clone());
        let found = matches.rows.binary_search(&index).is_ok();
        list = list.child(
            label(full.clone(), 12., INK)
                .when(found, |row| {
                    row.bg(rgb(BLUE_BG))
                        .text_color(rgb(CPU))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .min_w_0()
                .truncate()
                .id((title, index))
                .tooltip(move |_, cx| cx.new(|_| ToolLabel(full.clone())).into()),
        );
    }
    list
}

fn proxy_summary(impact: ProxyImpact) -> Div {
    let (title, detail, color) = match impact {
        ProxyImpact::Remove => (
            "전용 프록시 삭제",
            "마지막 사이트입니다. 프로젝트와 함께 Caddy 컨테이너도 삭제합니다.",
            ORANGE,
        ),
        ProxyImpact::Detach => (
            "공유 프록시 유지",
            "이 프로젝트의 경로만 제거하고 다른 사이트의 설정은 유지합니다.",
            INK,
        ),
        ProxyImpact::Reapply => (
            "공유 프록시 다시 적용",
            "이미 이 경로가 빠져 있습니다. 남은 사이트 설정을 다시 적용합니다.",
            INK,
        ),
        ProxyImpact::Absent => (
            "전용 프록시 없음",
            "정리할 Caddy 컨테이너가 없습니다. 새로 시작하지 않습니다.",
            MUTED,
        ),
    };
    row()
        .flex_wrap()
        .gap(px(8.))
        .child(bold(title, 13.).text_color(rgb(color)))
        .child(label(detail, 12., MUTED))
}

fn summary(view: &Inventory, cx: &Context<Dashboard>) -> Div {
    let preview = &view.preview;
    col()
        .gap(px(8.))
        .child(label(
            format!("컨테이너 {}개  ·  전용 네트워크 {}개  ·  배포 태그 {}개",
                    preview.containers, preview.networks, preview.tags),
            13., INK,
        ))
        .when_some(preview.proxy, |v, impact| v.child(proxy_summary(impact)))
        .when(view.searchable(), |v| v.child(row().flex_wrap().gap(px(8.))
            .child(div().flex_1().min_w(px(175.)).child(view.search.clone()))
            .child(label("이름 찾기는 삭제 범위를 바꾸지 않습니다.", 12., MUTED))))
        .child(row().items_start().flex_wrap().gap(px(12.))
            .child(candidates(DeleteResource::Volumes, preview.volumes.as_ref(), &view.volumes, !view.query.is_empty(), cx))
            .child(candidates(DeleteResource::Images, preview.images.as_ref(), &view.images, !view.query.is_empty(), cx)))
        .child(label(
            "조회한 시점의 목록입니다. 삭제할 때 다시 확인하며 다른 컨테이너나 태그가 참조하는 원본 이미지는 유지합니다.",
            12., MUTED,
        ))
}

pub(super) fn allows(preview: Option<&DeletePreview>, pending: &Request) -> bool {
    let Request::Delete {
        name,
        generation,
        last_event,
        delete_volumes,
        delete_images,
    } = pending
    else {
        return false;
    };
    preview.is_none_or(|data| {
        data.valid_for(name, generation, last_event)
            && (!*delete_volumes || data.volumes.is_some())
            && (!*delete_images || data.images.is_some())
    })
}

#[derive(Clone, Copy)]
pub(super) enum Inspection<'a> {
    NotRequested,
    Unavailable(&'a str),
    Ready(&'a Inventory),
}

impl State {
    // 전체 목록과 확인 버튼 옆의 수량은 항상 같은 배포의 조회 결과를 사용한다.
    pub(super) fn deletion_inspection(
        &self,
        name: &str,
        generation: &str,
        last_event: &str,
    ) -> Inspection<'_> {
        if !self.error.is_empty() {
            return Inspection::Unavailable(&self.error);
        }
        let Some(view) = &self.delete_preview else {
            return Inspection::NotRequested;
        };
        let data = &view.preview;
        if data.name != name || data.generation != generation || data.last_event != last_event {
            return Inspection::Unavailable("배포 정보가 일치하지 않습니다. 다시 조회하세요.");
        }
        Inspection::Ready(view)
    }
}

impl Inspection<'_> {
    fn caption(self, resource: DeleteResource, selected: bool) -> String {
        let title = match resource {
            DeleteResource::Volumes => "전용 볼륨",
            DeleteResource::Images => "원본 태그",
        };
        let count = match self {
            Self::NotRequested => "미조회".into(),
            Self::Unavailable(_) => "확인 불가".into(),
            Self::Ready(view) => {
                let group = match resource {
                    DeleteResource::Volumes => &view.preview.volumes,
                    DeleteResource::Images => &view.preview.images,
                };
                match group {
                    Some(g) if g.total == g.names.len() => format!("전체 후보 {}개", g.total),
                    _ => "확인 불가".into(),
                }
            }
        };
        format!("{title} · {} · {count}", resource.action(selected))
    }

    pub(super) fn impact(self, volumes: bool, images: bool) -> Stateful<Div> {
        let volume = self.caption(DeleteResource::Volumes, volumes);
        let image = self.caption(DeleteResource::Images, images);
        let item =
            |text, selected| bold(text, 12.).text_color(rgb(if selected { 0xb22e36 } else { INK }));
        row()
            .id("delete-project-impact")
            .role(gpui::Role::Status)
            .aria_label(format!("추가 삭제 범위 · {volume} · {image}"))
            .flex_wrap()
            .gap_x(px(18.))
            .gap_y(px(4.))
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(10.))
            .child(item(volume, volumes))
            .child(item(image, images))
    }
}

impl Dashboard {
    pub(super) fn deletion_inventory(
        &self,
        request: Request,
        inspection: Inspection<'_>,
        cx: &Context<Self>,
    ) -> Div {
        let title = match inspection {
            Inspection::NotRequested => "삭제 대상 조회",
            _ => "다시 조회",
        };
        let box_view = col()
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(8.))
            .gap(px(8.))
            .p(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(bold("게스트 자원", 13.))
                    .child(
                        self.project_button("inspect-deletion", title, request, cx)
                            .ml_auto(),
                    ),
            );
        match inspection {
            Inspection::Unavailable(reason) => {
                box_view.child(label(reason.to_owned(), 12., ORANGE))
            }
            Inspection::Ready(view) => box_view.child(summary(view, cx)),
            Inspection::NotRequested => box_view.child(label(
                "서비스를 중지하지 않고 프록시 영향과 전용 볼륨, 원본 이미지 후보를 확인할 수 있습니다.",
                12.,
                MUTED,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninspected_resources_show_the_selected_action_without_a_count() {
        let inspection = Inspection::NotRequested;
        for (resource, selected, expected) in [
            (DeleteResource::Volumes, false, "전용 볼륨 · 보존 · 미조회"),
            (
                DeleteResource::Volumes,
                true,
                "전용 볼륨 · 영구 삭제 · 미조회",
            ),
            (DeleteResource::Images, false, "원본 태그 · 보존 · 미조회"),
            (
                DeleteResource::Images,
                true,
                "원본 태그 · 조건부 정리 · 미조회",
            ),
        ] {
            assert_eq!(inspection.caption(resource, selected), expected);
        }
    }

    #[test]
    fn failed_inspection_keeps_the_selection_without_reporting_zero_candidates() {
        let inspection = Inspection::Unavailable("조회 실패");
        assert_eq!(
            inspection.caption(DeleteResource::Volumes, false),
            "전용 볼륨 · 보존 · 확인 불가"
        );
        assert_eq!(
            inspection.caption(DeleteResource::Images, true),
            "원본 태그 · 조건부 정리 · 확인 불가"
        );
    }

    #[test]
    fn search_preserves_the_full_list_and_cycles_through_distinct_matching_pages() {
        let group = ResourceNames {
            total: 49,
            names: (0..49)
                .map(|i| {
                    if [12, 14, 48].contains(&i) {
                        format!("web:Build{i}")
                    } else {
                        format!("web:{i}")
                    }
                })
                .collect(),
        };
        let mut matches = Matches::default();
        matches.find(Some(&group), "build");
        assert_eq!(matches.rows, [12, 14, 48]);
        assert_eq!(matches.page, 1);
        assert_eq!(matches.next_page(), Some(4));
        matches.page = 4;
        assert_eq!(matches.next_page(), Some(1));
        matches.find(Some(&group), "build48");
        assert_eq!(matches.next_page(), None);
        matches.page = 0;
        assert_eq!(matches.next_page(), Some(4));
        matches.find(Some(&group), "");
        assert!(matches.rows.is_empty());
        assert_eq!(matches.next_page(), None);
        assert_eq!(group.total, 49);
        assert_eq!(group.names[13], "web:13");
    }

    #[test]
    fn search_never_reuses_positions_from_a_previous_or_incomplete_inventory() {
        let mut group = ResourceNames {
            total: 4096,
            names: (0..4096).map(|i| format!("hsp-web_{i:04}")).collect(),
        };
        let mut matches = Matches::default();
        matches.find(Some(&group), "_4095");
        assert_eq!(matches.page, 341);
        assert_eq!(matches.rows, [4095]);
        matches.find(Some(&group), "없는 이름");
        assert!(matches.rows.is_empty());
        matches.find(Some(&group), "hsp-web");
        assert_eq!(matches.rows.len(), 4096);
        matches.find(None, "hsp-web");
        assert!(matches.rows.is_empty());
        group.names.pop();
        matches.find(Some(&group), "hsp-web");
        assert!(matches.rows.is_empty());
    }

    fn pending(volumes: bool, images: bool) -> Request {
        Request::Delete {
            name: "web".into(),
            generation: "v1".into(),
            last_event: "event".into(),
            delete_volumes: volumes,
            delete_images: images,
        }
    }

    #[test]
    fn inspection_drops_options_and_only_blocks_the_unverified_choice() {
        let selection = pending(true, true);
        let probe = request(&selection).unwrap();
        assert!(matches!(probe, Request::DeletePreview { .. }));
        assert!(request(&probe).is_none());
        assert!(allows(None, &selection));
        let mut preview = DeletePreview {
            name: "web".into(),
            generation: "v1".into(),
            last_event: "event".into(),
            containers: 1,
            networks: 0,
            tags: 0,
            proxy: None,
            volumes: None,
            images: Some(ResourceNames {
                total: 0,
                names: vec![],
            }),
        };
        for volumes in [false, true] {
            for images in [false, true] {
                assert_eq!(allows(Some(&preview), &pending(volumes, images)), !volumes);
            }
        }
        preview.volumes = preview.images.take();
        assert!(allows(Some(&preview), &pending(true, false)));
        assert!(!allows(Some(&preview), &pending(false, true)));
        preview.last_event = "stale".into();
        assert!(!allows(Some(&preview), &pending(false, false)));
    }

    #[test]
    fn pages_show_every_name_once_and_clamp_stale_positions() {
        for total in [0_usize, 1, 11, 12, 13, 24, 25, 4096] {
            let last = total.saturating_sub(1) / 12;
            let rows: Vec<_> = (0..=last)
                .flat_map(|page| page_range(page, total))
                .collect();
            assert_eq!(rows, (0..total).collect::<Vec<_>>());
            assert_eq!(page_range(usize::MAX, total), page_range(last, total));
            assert!(page_range(last, total).len() <= 12);
        }
    }

    #[test]
    fn rejects_more_names_than_the_guest_can_send_in_a_single_group() {
        let mut preview = DeletePreview {
            name: "web".into(),
            generation: "v1".into(),
            last_event: "event".into(),
            containers: 0,
            networks: 0,
            tags: 0,
            proxy: None,
            volumes: None,
            images: Some(ResourceNames {
                total: 4096,
                names: (0..4096).map(|i| format!("app:{i:04}")).collect(),
            }),
        };
        assert!(allows(Some(&preview), &pending(false, true)));
        let group = preview.images.as_mut().unwrap();
        group.total += 1;
        group.names.push("app:4096".into());
        assert!(!allows(Some(&preview), &pending(false, true)));
    }

    #[test]
    fn incomplete_or_foreign_names_never_appear_as_the_projects_resources() {
        let mut preview = DeletePreview {
            name: "web".into(),
            generation: "v1".into(),
            last_event: "event".into(),
            containers: 0,
            networks: 0,
            tags: 0,
            proxy: None,
            volumes: Some(ResourceNames {
                total: 25,
                names: (0..25).map(|i| format!("hsp-web_{i:02}")).collect(),
            }),
            images: Some(ResourceNames {
                total: 1,
                names: vec!["server/app:latest".into()],
            }),
        };
        let safe = pending(false, false);
        assert!(allows(Some(&preview), &safe));
        preview.volumes.as_mut().unwrap().names[24] = "hsp-other_24".into();
        assert!(!allows(Some(&preview), &safe));
        preview.volumes.as_mut().unwrap().names[24] = "hsp-web_24".into();
        for name in [
            "hsp-other_00",
            "hsp-web_01",
            "hsp-web_",
            "hsp-web_/bad",
            "hsp-web_0\n",
        ] {
            preview.volumes.as_mut().unwrap().names[0] = name.into();
            assert!(!allows(Some(&preview), &safe));
        }
        preview.volumes.as_mut().unwrap().names[0] = "hsp-web_00".into();
        preview.volumes.as_mut().unwrap().names.pop();
        assert!(!allows(Some(&preview), &safe));
        preview.volumes.as_mut().unwrap().names.truncate(12);
        assert!(!allows(Some(&preview), &safe));
        preview.volumes = None;
        for name in [
            "",
            "-a:1",
            "server:5050/no-tag",
            "line\nbreak:tag",
            "x@y:tag",
        ] {
            preview.images.as_mut().unwrap().names[0] = name.into();
            assert!(!allows(Some(&preview), &safe));
        }
    }
}
