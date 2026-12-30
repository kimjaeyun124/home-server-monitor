//! 실행 현황에 이미 조회된 값만 펼친다. 로그와 Swarm 작업 조회는 별도 버튼에서만 시작한다.
use super::*;
use runtime_filter::Origin;
use std::cell::Cell;

const SERVICE_PAGE: usize = 5;

#[derive(Default)]
pub(super) struct Selection {
    id: Option<String>,
    service_page: usize,
    pending: Option<Origin>,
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
        self.service_page = 0;
        self.pending = None;
        self.copied = None;
    }

    pub(super) fn opened(&self, id: &str) -> bool {
        self.id.as_deref() == Some(id)
    }

    pub(super) fn close(&mut self) -> bool {
        let opened = self.id.is_some();
        self.set(None);
        opened
    }

    pub(super) fn begin_refresh(&mut self, catalog: &Catalog) {
        // 다른 화면에서 조회가 끝났다면 다음 진입 때까지 기존 복귀 대상을 유지한다.
        let Some(id) = self.id.take() else {
            return;
        };
        self.set(None);
        self.pending = if catalog.services.iter().any(|s| s.id == id) {
            Some(Origin::Service(id))
        } else if catalog.local.iter().any(|c| c.id == id) {
            Some(Origin::Container { project: None, id })
        } else {
            catalog.compose.iter().find_map(|(name, items)| {
                items.iter().any(|c| c.id == id).then(|| Origin::Container {
                    project: Some(name.clone()),
                    id: id.clone(),
                })
            })
        };
    }

    pub(super) fn restore_log(
        &mut self,
        filter: &mut Filter,
        catalog: &Catalog,
        query: &str,
        origin: LogOrigin,
    ) {
        filter.page = origin.page;
        self.pending = Some(Origin::Container {
            project: origin.project,
            id: origin.id,
        });
        self.restore(filter, catalog, query);
    }

    pub(super) fn restore_service_log(
        &mut self,
        filter: &mut Filter,
        catalog: &Catalog,
        query: &str,
        service: String,
        container: &str,
    ) {
        self.pending = Some(Origin::Service(service.clone()));
        self.restore(filter, catalog, query);
        // 서비스는 그대로여도 교체된 컨테이너의 이름이나 이전 행 번호로 페이지를 찾지 않는다.
        if self.opened(&service) {
            self.service_page = catalog
                .service_containers(&service)
                .iter()
                .position(|item| item.container.id == container)
                .unwrap_or_default()
                / SERVICE_PAGE;
        }
    }

    pub(super) fn restore(&mut self, filter: &mut Filter, catalog: &Catalog, query: &str) {
        let origin = self.pending.take();
        if origin.is_none() && filter.page == 0 {
            return;
        }
        let rows = filter.select_with_origin(catalog, query, origin.as_ref());
        filter.page = rows
            .origin_page
            .unwrap_or_else(|| filter.page.min(rows.count.saturating_sub(1) / PAGE));
        self.set(rows.origin_page.and(origin).map(|target| match target {
            Origin::Container { id, .. } | Origin::Service(id) => id,
        }));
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
    pub(super) fn service_containers(
        &self,
        service: &str,
        catalog: &Catalog,
        session: Option<&std::sync::Weak<()>>,
        cx: &Context<Dashboard>,
    ) -> Div {
        let items = catalog.service_containers(service);
        let unconfirmed = catalog.unconfirmed_service_container_count(service);
        let title = if unconfirmed == 0 {
            format!("이 게스트의 컨테이너 {}개", items.len())
        } else {
            format!("이 게스트의 컨테이너  ·  확인 {}개", items.len())
        };
        let pages = items.len().div_ceil(SERVICE_PAGE);
        let page = self.selection.service_page.min(pages.saturating_sub(1));
        let turn = |id, title, target| {
            let service = service.to_owned();
            button(id, title, false)
                .role(gpui::Role::Button)
                .aria_label(format!("이 게스트의 컨테이너 {title} 페이지"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let p = &mut this.delivery;
                    if p.runtime() && p.selection.opened(&service) {
                        p.selection.service_page = target;
                        cx.notify();
                    }
                }))
        };
        let header = row()
            .gap(px(6.))
            .flex_wrap()
            .child(bold(title, 13.))
            .when(unconfirmed > 0, |r| {
                r.child(label(format!("소속 미확인 {unconfirmed}개"), 12., ORANGE))
            })
            .when(pages > 1, |r| {
                r.child(div().ml_auto())
                    .when(page > 0, |r| {
                        r.child(turn("service-prev", "이전", page - 1))
                    })
                    .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                    .when(page + 1 < pages, |r| {
                        r.child(turn("service-next", "다음", page + 1))
                    })
            });
        col()
            .gap(px(9.))
            .flex_shrink_0()
            .child(header)
            .when(unconfirmed > 0, |v| {
                v.child(label(
                    "축약 ID가 겹치거나 서비스 이름이 달라 소속을 확인하지 못한 항목은 로그를 열 수 없습니다.",
                    12.,
                    MUTED,
                ))
            })
            .when(items.is_empty() && unconfirmed == 0, |v| {
                v.child(label(
                    "다른 노드의 복제본은 이 목록에 표시되지 않습니다.",
                    12.,
                    MUTED,
                ))
            })
            .children(
                items
                    .iter()
                    .skip(page * SERVICE_PAGE)
                    .take(SERVICE_PAGE)
                    .map(|item| {
                        let origin = LogReturn::Service {
                            service: service.to_owned(),
                            container: item.container.id.clone(),
                        };
                        runtime_container(self, &item.container, origin, item.health, session, cx)
                    }),
            )
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::inventory::Service;

    fn container(i: usize) -> Container {
        Container {
            id: format!("{i:064x}"),
            name: format!("worker-{i}"),
            image: "test/web:latest".into(),
            state: if i == 4 { "exited" } else { "running" }.into(),
            created: String::new(),
        }
    }

    fn mixed() -> Catalog {
        let mut catalog = Catalog::default();
        catalog
            .compose
            .insert("site".into(), (1..=15).map(container).collect());
        for (name, id, replicas) in [
            ("worker-4", "123456789abc", "1/1"),
            ("api", "123456789abd", "1/2"),
        ] {
            catalog.services.push(Service {
                id: id.into(),
                name: name.into(),
                image: "test/api:latest".into(),
                replicas: replicas.into(),
            });
        }
        catalog.local.push(container(16));
        catalog
    }

    #[test]
    fn navigation_crosses_pages_in_render_order_and_stops_at_the_ends() {
        let catalog = mixed();
        let mut f = Filter::default();
        let mut pick = Selection::default();
        pick.step(&mut f, &catalog, "", false);
        assert!(pick.opened(&container(1).id));
        pick.step(&mut f, &catalog, "", true);
        assert!(pick.opened(&container(1).id));
        assert!(pick.close());
        pick.step(&mut f, &catalog, "", true);
        assert!(pick.opened("123456789abc"));
        pick.step(&mut f, &catalog, "", false);
        assert_eq!(f.page, 1);
        assert!(pick.opened("123456789abd"));
        for _ in 0..2 {
            pick.step(&mut f, &catalog, "", false);
            assert!(pick.opened(&container(16).id));
        }
        for _ in 0..2 {
            pick.step(&mut f, &catalog, "", true);
        }
        assert_eq!(f.page, 0);
        assert!(pick.opened("123456789abc"));
    }

    #[test]
    fn selection_uses_ids_even_when_names_match_and_drops_copy_feedback() {
        let catalog = mixed();
        let mut f = Filter::default();
        let mut pick = Selection::default();
        pick.step(&mut f, &catalog, "worker-4", false);
        assert!(pick.opened(&container(4).id));
        pick.copied = Some("runtime-copy-id");
        pick.step(&mut f, &catalog, "worker-4", false);
        assert!(pick.opened("123456789abc"));
        assert!(pick.copied.is_none());
        pick.step(&mut f, &catalog, "no-such-thing", false);
        assert!(pick.id.is_none());
        assert!(!pick.reveal.get());
    }

    #[test]
    fn steps_only_between_filtered_items_and_stays_in_a_linked_group() {
        let catalog = mixed();
        let mut f = Filter {
            attention: true,
            ..Default::default()
        };
        let mut pick = Selection::default();
        pick.step(&mut f, &catalog, "", false);
        assert!(pick.opened(&container(4).id));
        pick.step(&mut f, &catalog, "", false);
        assert!(pick.opened("123456789abd"));
        f.group = Some("site".into());
        f.scope = Scope::Compose;
        pick.close();
        pick.step(&mut f, &catalog, "", true);
        assert!(pick.opened(&container(4).id));
    }

    #[test]
    fn returning_from_a_log_takes_priority_over_the_pending_swarm_selection() {
        let before = mixed();
        let mut after = mixed();
        after.compose.clear();
        let origin = || LogOrigin {
            project: None,
            id: container(16).id,
            page: 1,
        };
        let mut selected = Selection::default();
        let mut filter = Filter::default();
        for replaced in [false, true] {
            selected.set(Some(before.services[1].id.clone()));
            selected.begin_refresh(&before);
            if replaced {
                // 같은 이름과 ID 접두사를 가진 새 컨테이너도 원래 로그의 대상이 아니다.
                after.local[0].id = container(17).id;
            }
            selected.restore_log(&mut filter, &after, "", origin());
            assert_eq!(filter.page, 0);
            assert_eq!(selected.opened(&container(16).id), !replaced);
            assert_eq!(selected.reveal.get(), !replaced);
            assert!(selected.pending.is_none());
            if replaced {
                assert!(selected.id.is_none());
            }
        }
    }

    #[test]
    fn service_log_return_follows_both_pages_by_id_and_never_reopens_a_replacement() {
        let service = "aaaaaaaaaaaa";
        let target = container(1).id;
        let snapshot = |sid: &str, last: usize| {
            let mut data = String::new();
            for i in (2..=SERVICE_PAGE + 1).chain([last]) {
                let slot = if i == last { 1 } else { i };
                data += &format!(
                    "[\"{i:064x}\",\"web.{slot}\",\"demo\",\"running\",\"now\",\"\",\"{sid}\",\"web\"]\n"
                );
            }
            data += &format!("\x1emanager\n[\"{sid}\",\"web\",\"demo\",\"6/6\"]");
            let mut catalog = Catalog::from_test_snapshot(data.as_bytes());
            catalog
                .compose
                .insert("site".into(), (100..100 + PAGE).map(container).collect());
            catalog
        };
        let mut selection = Selection::default();
        let mut filter = Filter::default();
        selection.set(Some(container(4).id));
        selection.begin_refresh(&mixed());
        let current = snapshot(service, 1);
        selection.restore_service_log(&mut filter, &current, "", service.into(), &target);
        assert!(selection.opened(service) && selection.reveal.get());
        assert_eq!((filter.page, selection.service_page), (1, 1));
        assert!(selection.pending.is_none());

        // 같은 서비스에 이름과 앞 63자리가 같은 대체 컨테이너가 생겨도 그 페이지를 선택하지 않는다.
        let replaced = snapshot(service, SERVICE_PAGE + 2);
        selection.restore_service_log(&mut filter, &replaced, "", service.into(), &target);
        assert!(selection.opened(service));
        assert_eq!((filter.page, selection.service_page), (1, 0));

        let other_service = snapshot("bbbbbbbbbbbb", 1);
        selection.restore_service_log(&mut filter, &other_service, "", service.into(), &target);
        assert!(selection.id.is_none() && !selection.reveal.get());
        selection.restore_service_log(&mut filter, &current, "미일치", service.into(), &target);
        assert!(selection.id.is_none() && !selection.reveal.get());
        assert_eq!(filter.page, 0);
    }

    #[test]
    fn returning_from_a_log_follows_the_container_across_swarm_rows_and_pages() {
        let mut catalog = mixed();
        let mut filter = Filter::default();
        let mut selected = Selection::default();
        let origin = || LogOrigin {
            project: None,
            id: container(16).id,
            page: 1,
        };
        selected.restore_log(&mut filter, &catalog, "", origin());
        assert_eq!(filter.page, 1);
        assert!(selected.opened(&container(16).id) && selected.reveal.get());
        catalog.services.clear();
        selected.restore_log(&mut filter, &catalog, "", origin());
        assert_eq!(filter.page, 0);
        assert!(selected.opened(&container(16).id));
        catalog.local[0].id = container(17).id;
        selected.restore_log(&mut filter, &catalog, "", origin());
        assert_eq!(filter.page, 0);
        assert!(selected.id.is_none() && !selected.reveal.get());
    }

    #[test]
    fn log_return_requires_a_matching_project_and_a_visible_result() {
        let mut catalog = mixed();
        let mut filter = Filter::default();
        let mut selected = Selection::default();
        let origin = || LogOrigin {
            project: Some("site".into()),
            id: container(4).id,
            page: 1,
        };
        selected.restore_log(&mut filter, &catalog, "worker-4", origin());
        assert_eq!(filter.page, 0);
        assert!(selected.opened(&container(4).id));
        selected.restore_log(&mut filter, &catalog, "absent", origin());
        assert!(selected.id.is_none());
        assert_eq!(filter.page, 0);
        let items = catalog.compose.remove("site").unwrap();
        catalog.compose.insert("new-site".into(), items);
        selected.restore_log(&mut filter, &catalog, "", origin());
        assert!(selected.id.is_none());
        assert_eq!(filter.page, 1);
        catalog = Catalog::default();
        selected.restore_log(&mut filter, &catalog, "", origin());
        assert!(selected.id.is_none());
        assert_eq!(filter.page, 0);
    }

    #[test]
    fn a_log_origin_hidden_by_the_attention_filter_does_not_select_a_neighbor() {
        let catalog = mixed();
        let mut selected = Selection::default();
        let mut filter = Filter {
            attention: true,
            ..Default::default()
        };
        let from_site = |i| LogOrigin {
            project: Some("site".into()),
            id: container(i).id,
            page: 0,
        };
        selected.restore_log(&mut filter, &catalog, "", from_site(4));
        assert!(selected.opened(&container(4).id));
        selected.copied = Some("image");
        selected.restore_log(&mut filter, &catalog, "", from_site(3));
        assert!(selected.id.is_none() && selected.copied.is_none());
        assert!(!selected.reveal.get());
    }

    #[test]
    fn refresh_follows_each_kind_across_pages_after_a_retry() {
        let before = mixed();
        let mut after = mixed();
        after
            .compose
            .insert("first".into(), (17..17 + PAGE).map(container).collect());
        for (id, page) in [
            (container(4).id, 0),
            ("123456789abd".into(), 1),
            (container(16).id, 1),
        ] {
            let mut filter = Filter {
                page,
                ..Default::default()
            };
            let mut selected = Selection::default();
            selected.set(Some(id.clone()));
            selected.copied = Some("runtime-copy-id");
            selected.begin_refresh(&before);
            assert!(selected.id.is_none() && selected.copied.is_none() && !selected.reveal.get());
            // 화면 밖에서 받은 목록은 복귀 위치를 소비하지 않는다.
            selected.begin_refresh(&Catalog::default());
            selected.restore(&mut filter, &after, "");
            assert_eq!(filter.page, page + 1);
            assert!(selected.opened(&id) && selected.reveal.get());
        }
    }

    #[test]
    fn refresh_rejects_replacements_and_moves_between_groups_or_kinds() {
        let before = mixed();
        let mut after = mixed();
        let site = after.compose.get_mut("site").unwrap();
        site[0].id = container(42).id;
        let moved = site.remove(1);
        after.local.push(site.remove(1));
        after.compose.insert("site-dev".into(), vec![moved]);
        after.services[1].id.push_str("abcdefghijklm");
        for id in [
            container(1).id,
            container(2).id,
            container(3).id,
            "123456789abd".into(),
        ] {
            let mut selected = Selection::default();
            selected.set(Some(id));
            selected.begin_refresh(&before);
            selected.restore(&mut Filter::default(), &after, "");
            assert!(selected.id.is_none() && !selected.reveal.get());
        }
    }

    #[test]
    fn log_return_and_explicit_close_override_a_pending_refresh() {
        let catalog = mixed();
        let mut filter = Filter::default();
        let mut selected = Selection::default();
        selected.step(&mut filter, &catalog, "", false);
        selected.begin_refresh(&catalog);
        let log = LogOrigin {
            project: None,
            id: container(16).id,
            page: 1,
        };
        selected.restore_log(&mut filter, &catalog, "", log);
        assert_eq!(filter.page, 1);
        assert!(selected.opened(&container(16).id));
        selected.begin_refresh(&catalog);
        selected.close();
        selected.restore(&mut filter, &catalog, "");
        assert!(selected.id.is_none() && !selected.reveal.get());
        assert_eq!(filter.page, 1);
    }

    #[test]
    fn refresh_keeps_an_unselected_page_and_clamps_it_when_a_search_result_disappears() {
        let mut catalog = mixed();
        let mut filter = Filter {
            page: 1,
            ..Default::default()
        };
        let mut selected = Selection::default();
        selected.begin_refresh(&catalog);
        selected.restore(&mut filter, &catalog, "worker");
        assert_eq!(filter.page, 1);
        assert!(selected.id.is_none());
        selected.step(&mut filter, &catalog, "worker", false);
        assert!(selected.opened(&container(16).id));
        selected.begin_refresh(&catalog);
        catalog.local[0].name = "archiver".into();
        selected.restore(&mut filter, &catalog, "worker");
        assert_eq!(filter.page, 0);
        assert!(selected.id.is_none() && !selected.reveal.get());
        filter.page = 1;
        selected.restore(&mut filter, &Catalog::default(), "");
        assert_eq!(filter.page, 0);
    }
}
