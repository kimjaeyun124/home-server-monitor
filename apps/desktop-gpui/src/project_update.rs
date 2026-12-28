//! 이미 받은 버전 확인 결과만 분류한다. 이 표시는 배포 실행 여부를 결정하지 않는다.
use super::*;
use crate::dashboard::console::ToolLabel;

const PAGE: usize = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Changed,
    Unknown,
    Same,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Changed => "변경 있음",
            Self::Unknown => "미확인",
            Self::Same => "동일",
        }
    }

    fn color(self) -> u32 {
        match self {
            Self::Changed => CPU,
            Self::Unknown => ORANGE,
            Self::Same => GREEN,
        }
    }
}

struct Entry<'a> {
    status: Status,
    name: &'a str,
    detail: &'a str,
}

fn short_hash(s: &str) -> bool {
    s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn entry(line: &str) -> Entry<'_> {
    // deploy_g10.py의 check와 image_status가 보내는 온전한 결과만 비교 성공으로 읽는다.
    let mut parts = line.split(" · ");
    let label = parts.next().unwrap_or_default();
    let second = parts.next().unwrap_or_default();
    let third = parts.next();
    if third.is_none() && short_hash(second) && matches!(label, "현재 커밋" | "새 커밋 있음")
    {
        return Entry {
            status: if label == "현재 커밋" {
                Status::Same
            } else {
                Status::Changed
            },
            name: "원격 커밋",
            detail: second,
        };
    }
    if let Some(digest) = third
        && parts.next().is_none()
        && matches!(label, "현재 버전" | "새 버전 있음")
        && second
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && second
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b))
        && digest.strip_prefix("sha256:").is_some_and(short_hash)
    {
        return Entry {
            status: if label == "현재 버전" {
                Status::Same
            } else {
                Status::Changed
            },
            name: second,
            detail: digest,
        };
    }
    Entry {
        status: Status::Unknown,
        name: line,
        detail: "",
    }
}

pub(super) struct Check {
    target: String,
    filter: Option<Status>,
    page: usize,
}

impl Check {
    pub(super) fn for_request(req: &Request) -> Option<Self> {
        let target = match req {
            Request::Check { name } => name.clone(),
            Request::Inspect { image, .. } => image.clone(),
            _ => return None,
        };
        Some(Self {
            target,
            filter: None,
            page: 0,
        })
    }

    fn select(&mut self, filter: Option<Status>) {
        self.filter = filter;
        self.page = 0;
    }

    pub(super) fn view(&self, message: &str, cx: &Context<Dashboard>) -> Div {
        let rows: Vec<_> = message
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(entry)
            .collect();
        let mut bar = row().gap(px(5.)).flex_wrap();
        let mut count = 0;
        for (i, filter) in [
            None,
            Some(Status::Changed),
            Some(Status::Unknown),
            Some(Status::Same),
        ]
        .into_iter()
        .enumerate()
        {
            let n = rows
                .iter()
                .filter(|r| filter.is_none_or(|s| r.status == s))
                .count();
            if self.filter == filter {
                count = n;
            }
            let item = button(
                ("version-filter", i),
                filter.map_or("전체", Status::label),
                self.filter == filter,
            )
            .child(label(
                n.to_string(),
                11.,
                filter.map_or(MUTED, Status::color),
            ));
            bar = bar.child(if n == 0 {
                item.opacity(0.45).cursor_default()
            } else {
                item.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(check) = this.projects.check.as_mut() {
                        check.select(filter);
                        cx.notify();
                    }
                }))
            });
        }
        let pages = count.div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        if pages > 1 {
            bar = bar.child(label(format!("{} / {pages}", page + 1), 12., MUTED).ml_auto());
            for (i, (caption, to)) in [
                ("이전", page.checked_sub(1)),
                ("다음", (page + 1 < pages).then_some(page + 1)),
            ]
            .into_iter()
            .enumerate()
            {
                let btn = button(("version-page", i), caption, false);
                bar = bar.child(if let Some(to) = to {
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(check) = this.projects.check.as_mut() {
                            check.page = to;
                            cx.notify();
                        }
                    }))
                } else {
                    btn.opacity(0.38).cursor_default()
                });
            }
        }

        let header = row()
            .gap(px(9.))
            .child(bold("버전 확인 결과", 15.).flex_shrink_0())
            .child(label(self.target.clone(), 13., MUTED).truncate().min_w_0())
            .child(
                button("dismiss-version", "닫기  Esc", false)
                    .ml_auto()
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.projects.close_check();
                        cx.notify();
                    })),
            );
        let mut area = card().p(px(14.)).gap(px(7.)).child(header).child(bar);
        if rows.is_empty() {
            return area.child(label("비교 결과를 확인할 수 없습니다.", 12., ORANGE));
        }
        for (index, item) in rows
            .iter()
            .enumerate()
            .filter(|(_, r)| self.filter.is_none_or(|s| s == r.status))
            .skip(page * PAGE)
            .take(PAGE)
        {
            let ink = item.status.color();
            let mut line = row()
                .id(("version-result", index))
                .gap(px(10.))
                .pt(px(7.))
                .border_t_1()
                .border_color(rgb(LINE))
                .child(
                    label(item.status.label(), 12., ink)
                        .font_weight(FontWeight::SEMIBOLD)
                        .w(px(65.))
                        .flex_shrink_0(),
                );
            if item.status == Status::Unknown {
                line = line.child(label(item.name.to_owned(), 12., INK).min_w_0().flex_1());
            } else {
                let hint = item
                    .name
                    .chars()
                    .enumerate()
                    .fold(String::new(), |mut s, (i, c)| {
                        if i > 0 && i % 48 == 0 {
                            s.push('\n');
                        }
                        s.push(c);
                        s
                    });
                line = line
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone().into())).into())
                    .child(
                        label(item.name.to_owned(), 13., INK)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(
                        label(item.detail.to_owned(), 12., MUTED)
                            .font_family("Menlo")
                            .flex_shrink_0(),
                    );
            }
            area = area.child(line);
        }
        area
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_and_image_status_come_from_the_complete_comparison() {
        for (status, label) in [
            (Status::Changed, "새 커밋 있음"),
            (Status::Same, "현재 커밋"),
        ] {
            let text = format!("{label} · 987654abcd01");
            let row = entry(&text);
            assert_eq!(row.status, status);
            assert_eq!(row.name, "원격 커밋");
            assert_eq!(row.detail, "987654abcd01");
        }
        for (status, label) in [
            (Status::Changed, "새 버전 있음"),
            (Status::Same, "현재 버전"),
        ] {
            let name = "registry.example:5000/api/release:Git_32.1";
            let text = format!("{label} · {name} · sha256:ab0123456789");
            let row = entry(&text);
            assert_eq!(row.status, status);
            assert_eq!(row.name, name);
            assert_eq!(row.detail, "sha256:ab0123456789");
        }
    }

    #[test]
    fn partial_failures_and_malformed_labels_keep_the_original_message() {
        for line in [
            "worker · 레지스트리 조회 · Docker Buildx 설치 및 로그인 확인 실패",
            "로컬 이미지 다이제스트를 확인할 수 없습니다.",
            "현재 커밋 · abc",
            "현재 커밋 · 12345678901x",
            "현재 커밋 · 123456789012 · 응답 오류",
            "현재 버전 · api:prod · sha256:abc",
            "현재 버전 · api:prod · sha256:0123456789ab · 실패",
            "현재 버전 ·  · sha256:0123456789ab",
            "새 버전 있음 · [가림] · sha256:0123456789ab",
            "새 버전 있음 · a b · sha256:0123456789ab",
            "현재 버전 · api:prod · sha512:0123456789ab",
            "응답 변경 · api:prod · sha256:0123456789ab",
        ] {
            let row = entry(line);
            assert_eq!(row.status, Status::Unknown);
            assert_eq!(row.name, line);
        }
    }

    #[test]
    fn changing_status_filter_resets_the_page_and_new_requests_start_unfiltered() {
        let mut check = Check::for_request(&Request::Check { name: "api".into() }).unwrap();
        check.page = 3;
        check.select(Some(Status::Unknown));
        assert_eq!(check.page, 0);
        let next = Check::for_request(&Request::Inspect {
            id: "abc".into(),
            image: "worker:stable".into(),
        })
        .unwrap();
        assert_eq!(next.target, "worker:stable");
        assert_eq!(next.filter, None);
        assert!(Check::for_request(&Request::List).is_none());
        assert!(
            Check::for_request(&Request::Update {
                name: "api".into(),
                generation: "test".into()
            })
            .is_none()
        );
    }
}
