//! 파일 작업은 대화형 셸과 분리한다. 경로는 JSON으로, 본문은 크기만큼 순차 전송한다.
use super::{CONNECTION, Destination, SSH};
use crate::ubuntu::Profile;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata},
    io::{BufRead, BufReader, Read, Write},
    os::unix::fs::MetadataExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Weak,
        atomic::{AtomicU64, Ordering},
    },
};

const CHANGED: &str = "서버 연결이 바뀌었습니다. 폴더를 다시 여세요.";
const VERIFY: &str = "작업 결과를 확인하지 못했습니다. 다시 시도하기 전에 목록을 새로고침하세요.";
const LOCAL: &str = "Mac 원본을 읽을 수 없거나 선택 후 변경되었습니다. 파일을 다시 선택하세요.";

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Folder {
    pub root: String,
    root_id: String,
    pub path: Vec<String>,
    id: String,
}

impl Folder {
    pub fn display(&self) -> String {
        format!(
            "{}/{}",
            self.root.trim_end_matches('/'),
            self.path.join("/")
        )
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: i64,
    version: String,
}

#[derive(Deserialize)]
pub struct Listing {
    pub folder: Folder,
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

#[derive(Clone, Serialize)]
pub struct LocalFile {
    pub name: String,
    pub size: u64,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    original: Metadata,
}

pub fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name.len() <= 255
        && !name.starts_with(".hsm-upload-")
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

impl LocalFile {
    // 표시할 수 없는 폴더를 건너뛰면 실제 경로와 다른 이름이 되므로 거기서 멈춘다.
    fn source_folders(&self) -> impl Iterator<Item = &str> {
        self.path.ancestors().skip(1).map_while(|folder| {
            folder
                .file_name()?
                .to_str()
                .filter(|s| !s.chars().any(char::is_control))
        })
    }

    pub fn source_folder(&self) -> Option<&str> {
        self.source_folders().next()
    }

    pub fn source_folder_label<'a>(&self, files: impl Iterator<Item = &'a Self>) -> Option<String> {
        let mut folders = self.source_folders();
        let first = folders.next()?;
        // 다른 페이지의 동명 파일까지 비교해 가장 긴 공통 끝부분보다 한 단계만 더 표시한다.
        let shared = files
            .filter(|other| other.name == self.name && other.path != self.path)
            .map(|other| {
                self.source_folders()
                    .zip(other.source_folders())
                    .take_while(|(a, b)| a == b)
                    .count()
            })
            .max()
            .unwrap_or(0);
        let mut label = vec![first];
        label.extend(folders.take(shared));
        label.reverse();
        Some(label.join("/"))
    }

    pub fn same_selection(&self, other: &Self) -> bool {
        self.path == other.path && self.unchanged(&other.original)
    }

    pub fn prepare(path: PathBuf) -> Result<Self, String> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| valid_name(s))
            .ok_or("파일 이름을 확인하세요.")?
            .to_owned();
        let original = fs::symlink_metadata(&path).map_err(|_| LOCAL)?;
        if !original.is_file() {
            return Err(format!(
                "{name} · 폴더와 링크는 업로드할 수 없습니다. 일반 파일만 선택하세요."
            ));
        }
        Ok(Self {
            name,
            size: original.len(),
            path,
            original,
        })
    }

    fn unchanged(&self, m: &Metadata) -> bool {
        m.is_file()
            && self.original.dev() == m.dev()
            && self.original.ino() == m.ino()
            && self.size == m.len()
            && self.original.mtime() == m.mtime()
            && self.original.mtime_nsec() == m.mtime_nsec()
    }

    fn stream(
        &self,
        out: &mut impl Write,
        connection: &Connection,
        progress: &AtomicU64,
    ) -> Result<(), String> {
        if !self.unchanged(&fs::symlink_metadata(&self.path).map_err(|_| LOCAL)?) {
            return Err(LOCAL.into());
        }
        let mut file = File::open(&self.path).map_err(|_| LOCAL)?;
        if !self.unchanged(&file.metadata().map_err(|_| LOCAL)?) {
            return Err(LOCAL.into());
        }
        let mut remaining = self.size;
        let mut buffer = vec![0; 256 * 1024];
        while remaining > 0 {
            if !connection.active() {
                return Err(CHANGED.into());
            }
            let size = remaining.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..size]).map_err(|_| LOCAL)?;
            out.write_all(&buffer[..size]).map_err(|_| VERIFY)?;
            remaining -= size as u64;
            progress.store(self.size - remaining, Ordering::Relaxed);
        }
        if !self.unchanged(&file.metadata().map_err(|_| LOCAL)?) {
            return Err(LOCAL.into());
        }
        connection.check()?;
        out.write_all(&[1]).map_err(|_| VERIFY.into())
    }
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Request {
    Open {
        root: String,
    },
    Browse {
        folder: Folder,
        path: Vec<String>,
    },
    Mkdir {
        folder: Folder,
        name: String,
    },
    Move {
        folder: Folder,
        source: Folder,
        item: Entry,
        name: String,
    },
    Upload {
        folder: Folder,
        #[serde(flatten)]
        file: LocalFile,
    },
}

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    ok: bool,
    error: Option<String>,
    listing: Option<Listing>,
}

#[derive(Clone)]
pub struct Connection {
    pub profile: Option<Profile>,
    pub destination: Destination,
    pub session: Weak<()>,
    pub owner: Weak<()>,
}

impl Connection {
    fn active(&self) -> bool {
        self.session.upgrade().is_some() && self.owner.upgrade().is_some()
    }

    fn check(&self) -> Result<(), String> {
        let valid = match (&self.destination, &self.profile) {
            (Destination::Ubuntu, Some(profile)) => Profile::load().as_ref() == Some(profile),
            (Destination::Guest(route), None) => route.session.ptr_eq(&self.session),
            _ => false,
        };
        if !self.active() || !valid {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    pub fn send(&self, req: Request, progress: &AtomicU64) -> Result<Option<Listing>, String> {
        self.check()?;
        let mut header =
            serde_json::to_vec(&req).map_err(|_| "파일 요청을 구성하지 못했습니다.")?;
        header.push(b'\n');
        if header.len() > 128 * 1024 {
            return Err("경로가 너무 깁니다.".into());
        }
        let script = include_str!("files_g10.py").replace('\'', "'\\''");
        let timeout = if matches!(req, Request::Upload { .. }) {
            3600
        } else {
            45
        };
        let args = self.destination.args(
            false,
            &format!("exec timeout {timeout} python3 -I -c '{script}'"),
        )?;
        self.check()?;
        let mut child = Command::new(SSH)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| CONNECTION)?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut reply = Vec::new();
        let sent = (|| -> Result<(), String> {
            input.write_all(&header).map_err(|_| CONNECTION)?;
            if let Request::Upload { file, .. } = &req {
                // 대상 폴더와 중복 여부를 먼저 검사한 뒤에만 로컬 파일을 연다.
                output
                    .by_ref()
                    .take(4096)
                    .read_until(b'\n', &mut reply)
                    .map_err(|_| VERIFY)?;
                if reply != b"READY\n" {
                    return Err(VERIFY.into());
                }
                reply.clear();
                file.stream(&mut input, self, progress)?;
            }
            Ok(())
        })();
        drop(input);
        const MAX_REPLY: u64 = 12 * 1024 * 1024;
        if output.take(MAX_REPLY + 1).read_to_end(&mut reply).is_err()
            || reply.len() as u64 > MAX_REPLY
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err("폴더 응답을 읽지 못했습니다. 목록 크기와 연결을 확인하세요.".into());
        }
        match child.wait().map_err(|_| VERIFY)?.code() {
            Some(0) => {}
            Some(79) => return Err("선택한 호스트 이름이 일치하지 않습니다.".into()),
            Some(124) => {
                return Err("파일 작업 시간이 초과되었습니다. 목록을 새로고침하세요.".into());
            }
            Some(127) => return Err("대상에 Python 3와 timeout 명령이 필요합니다.".into()),
            Some(255) => return Err(CONNECTION.into()),
            _ => return Err(VERIFY.into()),
        }
        let result: Reply = serde_json::from_slice(&reply).map_err(|_| VERIFY)?;
        if let Err(reason) = &sent
            && reason != VERIFY
        {
            return Err(reason.clone());
        }
        if let Some(error) = result.error {
            return Err(error);
        }
        sent?;
        if !result.ok
            || matches!(req, Request::Open { .. } | Request::Browse { .. })
                != result.listing.is_some()
        {
            return Err(VERIFY.into());
        }
        Ok(result.listing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_label_uses_only_enough_parent_names_across_the_whole_queue() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let template = LocalFile::prepare(manifest).unwrap();
        let file = |path: &str| {
            let mut item = template.clone();
            item.path = PathBuf::from(path);
            item.name = item.path.file_name().unwrap().to_str().unwrap().into();
            item
        };
        let first = file("/Users/test/업무/자료/보고서.txt");
        let mut queue = vec![first.clone(); 31];
        queue.push(file("/Users/test/개인/자료/다른파일.txt"));
        assert_eq!(
            first.source_folder_label(queue.iter()).as_deref(),
            Some("자료")
        );
        queue.push(file("/Users/test/개인/자료/보고서.txt"));
        assert_eq!(
            first.source_folder_label(queue.iter()).as_deref(),
            Some("업무/자료")
        );
        let private = queue.last().unwrap();
        assert_eq!(
            private.source_folder_label(queue.iter()).as_deref(),
            Some("개인/자료")
        );
        assert_eq!(
            serde_json::to_value(private).unwrap(),
            serde_json::json!({"name": "보고서.txt","size": template.size})
        );
        queue.push(file("/tmp/업무/자료/보고서.txt"));
        assert_eq!(
            first.source_folder_label(queue.iter()).as_deref(),
            Some("test/업무/자료")
        );
        assert_eq!(
            queue
                .last()
                .unwrap()
                .source_folder_label(queue.iter())
                .as_deref(),
            Some("tmp/업무/자료")
        );
        assert_eq!(
            file("/자료/보고서.txt")
                .source_folder_label(queue.iter())
                .as_deref(),
            Some("자료")
        );
        assert_eq!(
            file("/private/x\nx/자료/보고서.txt")
                .source_folder_label(queue.iter())
                .as_deref(),
            Some("자료")
        );
        assert!(
            file("/private/x\nx/보고서.txt")
                .source_folder_label(queue.iter())
                .is_none()
        );
        assert!(
            file("/보고서.txt")
                .source_folder_label(queue.iter())
                .is_none()
        );
    }

    #[test]
    fn queue_source_and_identity_stay_local() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let original = LocalFile::prepare(manifest.clone()).unwrap();
        let mut other = original.clone();
        assert!(original.same_selection(&other));
        other.path = manifest.with_file_name("another-folder").join("Cargo.toml");
        assert_eq!(other.source_folder(), Some("another-folder"));
        assert!(!original.same_selection(&other));
        assert_eq!(
            serde_json::to_value(&other).unwrap(),
            serde_json::json!({"name":"Cargo.toml","size":original.size})
        );
        other.path = manifest.with_file_name("line\nbreak").join("Cargo.toml");
        assert_eq!(other.source_folder(), None);
    }
}
