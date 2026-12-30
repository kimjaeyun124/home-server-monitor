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

fn image_registry(address: &str) -> bool {
    let host = if let Some((host, port)) = address.split_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        host
    } else {
        address
    };
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b))
}

pub(super) fn image_reference(source: &str) -> Result<(), &'static str> {
    if source.is_empty() {
        return Err("레지스트리 이미지 주소를 입력하세요.");
    }
    let mut path = source;
    if let Some((base, digest)) = path.split_once('@') {
        if !digest.strip_prefix("sha256:").is_some_and(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err("이미지 다이제스트는 @sha256: 뒤에 소문자 16진수 64자를 입력하세요.");
        }
        path = base;
    }
    // 마지막 슬래시 앞의 콜론은 레지스트리 포트에 쓰인다.
    if let Some((base, tag)) = path.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')) {
        if tag.is_empty()
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Err("이미지 태그는 영문·숫자·밑줄·점·하이픈으로 입력하세요.");
        }
        path = base;
    }
    let valid_name = |s: &str| {
        let mut bytes = s.bytes();
        bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._/-".contains(&b))
    };
    // deploy_g10.py의 IMAGE에서 레지스트리는 선택 사항이므로 첫 경로도 이미지 이름일 수 있다.
    (valid_name(path)
        || path
            .split_once('/')
            .is_some_and(|(registry, rest)| image_registry(registry) && valid_name(rest)))
    .then_some(())
    .ok_or("이미지 이름은 소문자로 쓰고 https:// 없이 ghcr.io/owner/app:tag처럼 입력하세요.")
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

pub(super) fn domain(s: &str) -> bool {
    crate::dns::domain(s)
        && !s.contains('_')
        && s.rsplit_once('.')
            .is_some_and(|(_, tld)| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
}

pub(super) fn variable<'a>(key: &'a str, seen: &mut BTreeSet<&'a str>) -> Option<&'static str> {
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

const NAME_LIMIT: usize = 36;

pub(super) fn project_name(name: &str) -> Result<(), &'static str> {
    (name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.len() <= NAME_LIMIT
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'))
    .then_some(())
    .ok_or("이름은 영문 소문자로 시작하고 소문자·숫자·하이픈으로 36자까지 입력하세요.")
}

pub(super) fn suggested_name<'a>(
    name: &str,
    names: impl Iterator<Item = &'a str>,
) -> Option<String> {
    project_name(name).ok()?;
    let used: BTreeSet<_> = names.collect();
    if !used.contains(name) {
        return None;
    }
    // 이름 검증을 통과한 ASCII만 자른다. 긴 이름의 뒷부분이 이미 -2인 경우도 건너뛴다.
    (2..=used.len() + 2).find_map(|n| {
        let suffix = format!("-{n}");
        let base = name[..name.len().min(NAME_LIMIT - suffix.len())].trim_end_matches('-');
        let candidate = format!("{base}{suffix}");
        (!used.contains(candidate.as_str())).then_some(candidate)
    })
}

pub(super) fn internal_port(port: &str) -> Result<u16, &'static str> {
    port.parse::<u16>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("컨테이너 포트는 1~65535 사이로 입력하세요.")
}

pub(super) fn server_port(port: &str, has_domain: bool) -> Result<u16, &'static str> {
    if port.is_empty() {
        return if has_domain {
            Err("도메인에 연결할 서버 로컬 포트를 입력하세요.")
        } else {
            Ok(0)
        };
    }
    port.parse::<u16>()
        .ok()
        .filter(|n| *n >= 1024)
        .ok_or("서버 로컬 포트는 1024~65535 사이로 입력하세요.")
}

#[derive(Default)]
pub(super) struct Hints {
    pub targets: Vec<gpui::FocusHandle>,
    pub name: Option<&'static str>,
    pub internal: Option<&'static str>,
    pub port: Option<&'static str>,
    pub source: Option<&'static str>,
    pub branch: Option<&'static str>,
    pub file: Option<&'static str>,
    pub domain: Option<&'static str>,
    pub keys: Vec<Option<&'static str>>,
}

impl Hints {
    pub fn count(&self) -> usize {
        self.targets.len()
    }

    pub fn read(edit: &Editor, cx: &App, required: bool) -> Self {
        let mut hints = Self::default();
        // 검토 전에는 이미 안내가 보이는 칸만 탐색한다.
        let mut mark = |focus: &gpui::FocusHandle, issue: &'static str, show: bool| {
            (required || show).then(|| {
                hints.targets.push(focus.clone());
                issue
            })
        };
        if !edit.existing {
            let name = text(&edit.name, cx);
            if let Err(issue) = project_name(&name) {
                hints.name = mark(&edit.name.read(cx).focus, issue, !name.is_empty());
            }
        }
        if edit.kind.repository() {
            let source = text(&edit.source, cx);
            let branch = text(&edit.branch, cx);
            let file = text(&edit.file, cx);
            if !github(&source) {
                hints.source = mark(
                    &edit.source.read(cx).focus,
                    REPOSITORY,
                    edit.checked_repository || !source.is_empty(),
                );
            }
            if !branch_or_file(&branch, true) {
                hints.branch = mark(
                    &edit.branch.read(cx).focus,
                    "브랜치는 글자·숫자·밑줄로 시작하고 200자까지 입력하세요. 공백과 연속된 점은 쓸 수 없습니다.",
                    !branch.is_empty(),
                );
            }
            if !branch_or_file(&file, false) {
                hints.file = mark(
                    &edit.file.read(cx).focus,
                    "파일 경로는 저장소 기준 상대 경로로 241자까지 입력하세요. 공백과 상위 폴더 이동은 허용되지 않습니다.",
                    !file.is_empty(),
                );
            }
        } else if edit.kind == Kind::Image {
            let source = text(&edit.source, cx);
            if let Err(issue) = image_reference(&source) {
                hints.source = mark(&edit.source.read(cx).focus, issue, !source.is_empty());
            }
        } else if edit.kind == Kind::Yaml && !edit.stored_yaml && edit.yaml.is_none() {
            hints.source = mark(
                &edit.yaml_focus,
                "배포할 Compose YAML을 붙여넣으세요.",
                false,
            );
        }
        if !edit.kind.compose() {
            let internal = text(&edit.internal, cx);
            if let Err(issue) = internal_port(&internal) {
                hints.internal = mark(&edit.internal.read(cx).focus, issue, !internal.is_empty());
            }
        }
        let address = text(&edit.domain, cx);
        let port = text(&edit.port, cx);
        if let Err(issue) = server_port(&port, !address.is_empty()) {
            hints.port = mark(&edit.port.read(cx).focus, issue, !port.is_empty());
        }
        if address.is_empty() && edit.https {
            hints.domain = mark(
                &edit.domain.read(cx).focus,
                "HTTPS에 사용할 도메인을 입력하세요.",
                false,
            );
        } else if !address.is_empty() && !domain(&address) {
            hints.domain = mark(
                &edit.domain.read(cx).focus,
                "도메인은 app.example.com처럼 입력하세요. 주소 앞의 https://와 포트, 경로는 빼세요.",
                true,
            );
        }
        let mut seen = BTreeSet::new();
        // 화면과 오류 메시지에는 변수 값이나 입력한 이름을 복제하지 않는다.
        for var in &edit.variables {
            let key = var.key.read(cx).text.trim();
            hints.keys.push(
                variable(key, &mut seen)
                    .and_then(|issue| mark(&var.key.read(cx).focus, issue, !key.is_empty())),
            );
            let value = var.value.read(cx);
            if let Some(issue) = value.rejection() {
                mark(&value.focus, issue, true);
            }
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
    fn suggested_names_skip_existing_projects_and_require_a_valid_collision() {
        let names = [
            "service",
            "service-2",
            "service-4",
            "web-",
            "web-2",
            "앱",
            "",
        ];
        for (name, expected) in [
            ("service", Some("service-3")),
            ("web-", Some("web-3")),
            ("web", None),
            ("앱", None),
            ("", None),
            ("Service", None),
        ] {
            assert_eq!(suggested_name(name, names.into_iter()).as_deref(), expected);
        }
    }

    #[test]
    fn truncation_keeps_suffixes_distinct_across_numeric_widths() {
        let prefix = "a".repeat(34);
        let name = format!("{prefix}-2");
        let names: Vec<_> = (2..=9).map(|n| format!("{prefix}-{n}")).collect();
        let next = suggested_name(&name, names.iter().map(String::as_str)).unwrap();
        assert_eq!(next, format!("{}-10", "a".repeat(33)));
        assert!(project_name(&next).is_ok());
        assert!(!names.contains(&next));
    }

    #[test]
    fn project_names_match_the_published_name_limits() {
        assert!(project_name("a").is_ok());
        assert!(project_name(&format!("web-{}", "9".repeat(32))).is_ok());
        assert!(project_name(&"x".repeat(37)).is_err());
        for invalid in ["", "9a", "Web", "-api", "web_api", "test/old", "app한"] {
            assert!(project_name(invalid).is_err());
        }
    }

    #[test]
    fn only_server_ports_can_be_blank_and_only_without_a_domain() {
        assert!(internal_port("").is_err());
        assert_eq!(server_port("", false), Ok(0));
        assert!(server_port("", true).is_err());
        for s in ["1", "1023"] {
            assert!(internal_port(s).is_ok());
            assert!(server_port(s, false).is_err());
        }
        for s in ["1024", "65535"] {
            let expected = s.parse::<u16>().unwrap();
            assert_eq!(internal_port(s), Ok(expected));
            assert_eq!(server_port(s, true), Ok(expected));
        }
        for s in ["0", "-1", "65536", "12.3", "443/tcp"] {
            assert!(internal_port(s).is_err());
            assert!(server_port(s, false).is_err());
        }
    }

    #[test]
    fn image_references_allow_optional_registry_tag_and_digest() {
        let digest = "a9".repeat(32);
        for valid in [
            "nginx",
            "nginx:alpine",
            "registry.example:5000/team/api",
            "team_name/_api",
            "-registry/api",
            &format!("app@sha256:{digest}"),
            &format!("registry.example:5000/team/api:RC_1.0-2@sha256:{digest}"),
        ] {
            assert!(image_reference(valid).is_ok(), "{valid}");
        }
    }

    #[test]
    fn invalid_image_references_do_not_leak_into_errors() {
        assert_eq!(
            image_reference(""),
            Err("레지스트리 이미지 주소를 입력하세요.")
        );
        for invalid in [
            "https://registry.example/team/private-app",
            "Team/private-app",
            "bad_host:5000/private-app",
            "registry:abc/private-app",
            "registry:5000/_private-app",
            "private-app:",
            "private-app:한글",
            "private-app:v1:next",
            &format!("private-app@sha512:{}", "a".repeat(64)),
            &format!("private-app@sha256:{}", "A".repeat(64)),
            &format!("private-app@sha256:{}", "a".repeat(63)),
            &format!("private-app@sha256:{}", "a".repeat(65)),
        ] {
            let issue = image_reference(invalid).unwrap_err();
            assert!(!issue.contains("private-app"));
        }
    }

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
