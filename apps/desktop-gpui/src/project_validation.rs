//! SSH 배포 모듈의 형식 제한만 먼저 확인한다. 저장소 접근과 배포 가능 여부는 서버가 결정한다.
use super::*;
use std::collections::BTreeSet;

pub(super) const REPOSITORY: &str = "저장소는 https://github.com/owner/repo 또는 git@github.com:owner/repo.git 형식으로 입력하세요.";

pub(super) fn github(s: &str) -> bool {
    let Some(path) = s
        .strip_prefix("https://github.com/")
        .or_else(|| s.strip_prefix("git@github.com:"))
    else {
        return false;
    };
    let Some((owner, repo)) = path.split_once('/') else {
        return false;
    };
    !path.contains("..")
        && [owner, repo].iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
}

fn branch_or_file(input: &str, branch: bool) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let Some(first) = input.chars().next() else {
        return false;
    };
    (word(first) || (!branch && first == '.'))
        && input.chars().count() <= (if branch { 200 } else { 241 })
        && input.chars().all(|c| word(c) || "-./".contains(c))
        && if branch {
            !input.contains("..")
        } else {
            !input.split('/').any(|p| p == "..")
        }
}

fn domain(s: &str) -> bool {
    crate::dns::domain(s)
        && !s.contains('_')
        && s.rsplit_once('.')
            .is_some_and(|(_, tld)| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
}

fn variable<'a>(key: &'a str, seen: &mut BTreeSet<&'a str>) -> Option<&'static str> {
    if key.len() > 128
        || !key
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Some("변수 이름은 영문이나 밑줄로 시작하고 영문·숫자·밑줄로 128자까지 입력하세요.");
    }
    if ["DOCKER_", "COMPOSE_", "BUILDKIT_"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
    {
        return Some(
            "DOCKER_, COMPOSE_, BUILDKIT_로 시작하는 이름은 Docker 제어용으로 예약되어 있습니다.",
        );
    }
    if !seen.insert(key) {
        return Some("위에 같은 이름의 변수가 있습니다. 이름을 바꾸거나 중복 항목을 삭제하세요.");
    }
    None
}

#[derive(Default)]
pub(super) struct Hints {
    pub first: Option<Entity<Input>>,
    pub source: Option<&'static str>,
    pub branch: Option<&'static str>,
    pub file: Option<&'static str>,
    pub domain: Option<&'static str>,
    pub keys: Vec<Option<&'static str>>,
}

impl Hints {
    pub fn count(&self) -> usize {
        [self.source, self.branch, self.file, self.domain]
            .iter()
            .chain(&self.keys)
            .flatten()
            .count()
    }

    pub fn read(edit: &Editor, cx: &App, required: bool) -> Self {
        let mut hints = Self::default();
        // 빈 필드도 검토 버튼의 이동 대상이다. 최초 입력 전에는 안내를 숨긴다.
        let mut mark = |field: &Entity<Input>, issue: &'static str, show: bool| {
            hints.first.get_or_insert_with(|| field.clone());
            (required || show).then_some(issue)
        };
        if edit.kind.repository() {
            let source = text(&edit.source, cx);
            let branch = text(&edit.branch, cx);
            let file = text(&edit.file, cx);
            if !github(&source) {
                hints.source = mark(
                    &edit.source,
                    REPOSITORY,
                    edit.checked_repository || !source.is_empty(),
                );
            }
            if !branch_or_file(&branch, true) {
                hints.branch = mark(
                    &edit.branch,
                    "브랜치는 글자·숫자·밑줄로 시작하고 200자까지 입력하세요. 공백과 연속된 점은 쓸 수 없습니다.",
                    !branch.is_empty(),
                );
            }
            if !branch_or_file(&file, false) {
                hints.file = mark(
                    &edit.file,
                    "파일 경로는 저장소 기준 상대 경로로 241자까지 입력하세요. 공백과 상위 폴더 이동은 허용되지 않습니다.",
                    !file.is_empty(),
                );
            }
        }
        let address = text(&edit.domain, cx);
        if !address.is_empty() && !domain(&address) {
            hints.domain = mark(
                &edit.domain,
                "도메인은 app.example.com처럼 입력하세요. 주소 앞의 https://와 포트, 경로는 빼세요.",
                true,
            );
        }
        let mut seen = BTreeSet::new();
        // 화면과 오류 메시지에는 변수 값이나 입력한 이름을 복제하지 않는다.
        for var in &edit.variables {
            let key = var.key.read(cx).text.trim();
            hints.keys.push(
                variable(key, &mut seen).and_then(|issue| mark(&var.key, issue, !key.is_empty())),
            );
        }
        hints
    }
}

pub(super) fn hint(view: Div, issue: &'static str) -> Div {
    view.child(label(issue, 12., ORANGE).w_full())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_requires_a_github_owner_and_one_repository() {
        for valid in [
            "https://github.com/lab/app-1",
            "git@github.com:owner/app.v3.git",
            "https://github.com/abc/.github",
        ] {
            assert!(github(valid));
        }
        for invalid in [
            "",
            "https://github.com/lab",
            "https://github.com//app",
            "git@github.com:lab/",
            "https://github.com/lab/../app",
            "https://github.com/lab/app/tree/dev",
            "https://github.com/lab/app?ref=a",
            "https://github.com.example.com/lab/app",
            "https://u@github.com/lab/app",
        ] {
            assert!(!github(invalid));
        }
    }
    #[test]
    fn validates_git_paths_and_counts_unicode_characters() {
        for branch in ["release/한글-2.0", "_staging", "main"] {
            assert!(branch_or_file(branch, true));
        }
        for branch in ["", ".dev", "-b", "main test", "dev..v2", "dev:next"] {
            assert!(!branch_or_file(branch, true));
        }
        assert!(branch_or_file(&"가".repeat(200), true));
        assert!(!branch_or_file(&"가".repeat(201), true));
        assert!(branch_or_file(&"가".repeat(241), false));
        assert!(!branch_or_file(&"가".repeat(242), false));
        assert!(branch_or_file("./.github/build/app..yaml", false));
        for path in [
            "",
            "../Dockerfile",
            "a/../app",
            "a/..",
            "/Dockerfile",
            "dir a/Dockerfile",
        ] {
            assert!(!branch_or_file(path, false));
        }
    }
    #[test]
    fn deployment_requires_hostname_without_scheme_path_port_or_service_label() {
        assert!(domain("App.Example.COM"));
        assert!(domain(&format!("{}.net", "a".repeat(63))));
        assert!(!domain(&format!("{}.net", "a".repeat(64))));
        for input in [
            "https://example.com",
            "app:8080",
            "app.test/a",
            "app-test",
            "a_.net",
            "a-.net",
            "a.1",
            "a.2b",
            "a.n",
            "127.0.0.1",
            "api..test",
            "app.test.",
        ] {
            assert!(!domain(input));
        }
    }
    #[test]
    fn environment_names_are_case_sensitive_unique_and_do_not_leak_into_errors() {
        let max = "X".repeat(128);
        let mut names = BTreeSet::new();
        for key in ["APP", "app", "_A2", "docker_url", "DOCKER", max.as_str()] {
            assert!(variable(key, &mut names).is_none());
        }
        for key in [
            "APP",
            "DOCKER_HOST",
            "COMPOSE_PROJECT_NAME",
            "BUILDKIT_PROGRESS",
            "2APP",
            "A-B",
            "한글",
        ] {
            let msg = variable(key, &mut names).unwrap();
            assert!(!msg.contains(key));
        }
        assert!(variable("", &mut names).is_some());
        assert!(variable(&"X".repeat(129), &mut names).is_some());
    }
}
