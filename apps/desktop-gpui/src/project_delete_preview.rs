//! 삭제 확인 화면에서만 조회한 자원을 보여 준다. 실제 삭제 요청에는 조회 결과를 넣지 않는다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::deploy_client::{DeletePreview, ResourceNames};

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

fn candidates(title: &'static str, group: Option<&ResourceNames>) -> Div {
    let section = col().flex_1().flex_basis(px(225.)).min_w_0().gap(px(4.));
    let Some(group) = group else {
        return section.child(bold(title, 12.)).child(label(
            "확인 불가 · 보존하거나 다시 조회하세요.",
            12.,
            ORANGE,
        ));
    };
    let mut list = section.child(bold(format!("{title}  ·  {}개", group.total), 12.));
    for (index, name) in group.names.iter().enumerate() {
        let full = SharedString::from(name.clone());
        list = list.child(
            label(full.clone(), 12., INK)
                .min_w_0()
                .truncate()
                .id((title, index))
                .tooltip(move |_, cx| cx.new(|_| ToolLabel(full.clone())).into()),
        );
    }
    if group.total > group.names.len() {
        list = list.child(label(
            format!("외 {}개", group.total - group.names.len()),
            12.,
            MUTED,
        ));
    }
    list
}

fn summary(preview: &DeletePreview) -> Div {
    col()
        .gap(px(8.))
        .child(label(
            format!("컨테이너 {}개  ·  전용 네트워크 {}개  ·  배포 태그 {}개",
                    preview.containers, preview.networks, preview.tags),
            13., INK,
        ))
        .child(row().items_start().flex_wrap().gap(px(12.))
            .child(candidates("전용 데이터 볼륨", preview.volumes.as_ref()))
            .child(candidates("원본 이미지 후보", preview.images.as_ref())))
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

impl Dashboard {
    pub(super) fn deletion_inventory(&self, request: Request, cx: &Context<Self>) -> Div {
        let p = &self.projects;
        let title = if p.delete_preview.is_some() || !p.error.is_empty() {
            "다시 조회"
        } else {
            "삭제 대상 조회"
        };
        let mut box_view = col()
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
        if !p.error.is_empty() {
            box_view = box_view.child(label(p.error.clone(), 12., ORANGE));
        } else if let Some(preview) = &p.delete_preview {
            box_view = box_view.child(summary(preview));
        } else {
            box_view = box_view.child(label(
                "서비스를 중지하지 않고 전용 볼륨과 원본 이미지 후보를 확인할 수 있습니다.",
                12.,
                MUTED,
            ));
        }
        box_view
    }
}
