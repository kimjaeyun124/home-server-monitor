//! 진단 기록: 화면에서 "스크롤이 튄 일" 같은 드문 현상을 숫자만 담은 짧은 줄로 남깁니다.
//!
//! 사용자가 직접 읽거나 개발자에게 보여 줄 수 있도록 `~/Library/Logs/Home Server Monitor/<이름>.log`에 덧붙입니다.
//! - 파일 이름은 허용 목록(`scroll`)만 받습니다. 화면(webview)이 경로를 정하지 못합니다.
//! - 한 번에 받는 줄 수 · 줄 길이를 제한하고, 제어 문자는 공백으로 바꿉니다.
//! - 파일이 `MAX_BYTES`를 넘으면 `<이름>.log.1`로 넘기고(이전 것은 덮어씀) 새로 씁니다. 그래서 디스크를 계속 차지하지 않습니다.
//! - 서버 주소 · 이름 · 토큰은 화면이 보내지 않으며(숫자와 요소 이름뿐), 여기서도 어떤 설정도 읽지 않습니다.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

const ALLOWED: [&str; 1] = ["scroll"];
const MAX_LINES: usize = 100;
const MAX_LINE_CHARS: usize = 600;
const MAX_BYTES: u64 = 512 * 1024;

/// `~/Library/Logs/Home Server Monitor`
pub fn log_directory() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join("Library").join("Logs").join("Home Server Monitor"))
}

fn clean(line: &str) -> String {
    line.chars().map(|character| if character.is_control() { ' ' } else { character }).take(MAX_LINE_CHARS).collect()
}

/// 줄들을 `<directory>/<name>.log` 끝에 덧붙입니다. 허용되지 않은 이름이나 너무 많은 줄은 거절합니다.
pub fn append_to(directory: &Path, name: &str, lines: &[String]) -> Result<(), String> {
    if !ALLOWED.contains(&name) { return Err("허용되지 않은 기록 이름입니다.".to_string()); }
    if lines.is_empty() { return Ok(()); }
    if lines.len() > MAX_LINES { return Err(format!("한 번에 {MAX_LINES}줄까지만 기록할 수 있습니다.")); }
    let write = || -> io::Result<()> {
        fs::create_dir_all(directory)?;
        let path = directory.join(format!("{name}.log"));
        if fs::metadata(&path).map(|meta| meta.len() > MAX_BYTES).unwrap_or(false) {
            let _ = fs::rename(&path, directory.join(format!("{name}.log.1")));
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        let mut text = String::new();
        for line in lines { text.push_str(&clean(line)); text.push('\n'); }
        file.write_all(text.as_bytes())
    };
    write().map_err(|error| format!("기록을 남기지 못했습니다: {error}"))
}

/// 화면이 보낸 진단 줄을 기록합니다.
#[tauri::command]
pub fn append_diagnostics(name: String, lines: Vec<String>) -> Result<(), String> {
    let directory = log_directory().ok_or_else(|| "로그 폴더를 찾지 못했습니다.".to_string())?;
    append_to(&directory, &name, &lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("hsm-diag-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        directory
    }

    #[test]
    fn lines_are_appended_in_order() {
        let directory = temp("append");
        append_to(&directory, "scroll", &["첫째".to_string(), "둘째".to_string()]).unwrap();
        append_to(&directory, "scroll", &["셋째".to_string()]).unwrap();
        assert_eq!(fs::read_to_string(directory.join("scroll.log")).unwrap(), "첫째\n둘째\n셋째\n");
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn only_allowed_names_and_sane_sizes_are_accepted() {
        let directory = temp("limits");
        for bad in ["", "../etc/passwd", "scroll/../x", "other", "scroll.log", "SCROLL"] {
            assert!(append_to(&directory, bad, &["x".to_string()]).is_err(), "{bad}");
        }
        let many: Vec<String> = (0..=MAX_LINES).map(|index| index.to_string()).collect();
        assert!(append_to(&directory, "scroll", &many).is_err());
        assert!(!directory.exists(), "거절된 요청은 폴더도 만들지 않습니다");
        append_to(&directory, "scroll", &[]).unwrap();
        assert!(!directory.exists(), "빈 요청은 아무 것도 하지 않습니다");
    }

    #[test]
    fn control_characters_cannot_forge_extra_lines_and_long_lines_are_cut() {
        let directory = temp("clean");
        append_to(&directory, "scroll", &["a\nFORGED\r\u{1b}[31mred".to_string(), "x".repeat(MAX_LINE_CHARS * 3)]).unwrap();
        let text = fs::read_to_string(directory.join("scroll.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text:?}");
        assert!(!lines[0].contains('\u{1b}') && lines[0].starts_with("a FORGED"));
        assert_eq!(lines[1].chars().count(), MAX_LINE_CHARS);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_big_log_rotates_instead_of_growing_forever() {
        let directory = temp("rotate");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("scroll.log"), vec![b'a'; (MAX_BYTES + 1) as usize]).unwrap();
        append_to(&directory, "scroll", &["새 기록".to_string()]).unwrap();
        assert_eq!(fs::read_to_string(directory.join("scroll.log")).unwrap(), "새 기록\n");
        assert_eq!(fs::metadata(directory.join("scroll.log.1")).unwrap().len(), MAX_BYTES + 1);
        let _ = fs::remove_dir_all(&directory);
    }
}
