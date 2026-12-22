//! Cloudflare 인증 전용. 빌드에서 검증한 XPC 서비스만 사용한다.
use super::{Client, Result};
use std::ffi::{CStr, CString, c_char, c_int};

const HELPER: Option<&str> = option_env!("HSM_CF_HELPER_CDHASH");
const ENTRY_SIZE: usize = 4096;
// 버전과 권한을 토큰과 같은 항목에 저장한다. 형식을 모르면 권한을 복원하지 않는다.
const VERSION: u8 = 1;
pub(super) const LIMIT: usize = ENTRY_SIZE - 2;
const READ_ERROR: &str =
    "키체인에서 Cloudflare 토큰을 읽지 못했습니다. 잠금과 접근 권한을 확인하세요.";

unsafe extern "C" {
    fn hsm_cloudflare(
        requirement: *const c_char,
        operation: *const c_char,
        buffer: *mut u8,
        length: usize,
    ) -> c_int;
}

pub fn available() -> bool {
    HELPER.is_some()
}

fn exchange(operation: &CStr, buffer: &mut [u8]) -> Option<usize> {
    let hash = HELPER?;
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let requirement = CString::new(format!("cdhash H\"{hash}\"")).ok()?;
    // 동기 호출 중에만 버퍼를 빌려 준다. 지연된 응답은 XPC 쪽에서 폐기한다.
    let result = unsafe {
        hsm_cloudflare(
            requirement.as_ptr(),
            operation.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    usize::try_from(result).ok().filter(|&n| n <= buffer.len())
}

pub fn load() -> Result<Option<Client>> {
    let mut data = [0u8; ENTRY_SIZE];
    let result = match exchange(c"load", &mut data) {
        Some(0) => Ok(None),
        Some(n) if n > 2 && data[0] == VERSION && data[1] <= 1 => std::str::from_utf8(&data[2..n])
            .map_err(|_| READ_ERROR)
            .and_then(|token| Client::new(token, data[1] == 1))
            .map(Some),
        _ => Err(READ_ERROR),
    };
    data.fill(0);
    result
}

pub fn save(client: &Client) -> Result<()> {
    const ERROR: &str =
        "Cloudflare 토큰을 키체인에 저장하지 못했습니다. 접근 권한을 확인한 후 다시 연결하세요.";
    let token = client
        .authorization
        .as_bytes()
        .strip_prefix(b"Bearer ")
        .ok_or(ERROR)?;
    let mut data = Vec::with_capacity(2 + token.len());
    data.extend_from_slice(&[VERSION, u8::from(client.writable)]);
    data.extend_from_slice(token);
    let result = exchange(c"save", &mut data);
    data.fill(0);
    result.map(|_| ()).ok_or(ERROR)
}

pub fn forget() -> Result<()> {
    exchange(c"forget", &mut []).map(|_| ()).ok_or(
        "키체인에서 토큰 삭제를 확인하지 못했습니다. 잠금과 접근 권한을 확인한 후 다시 시도하세요.",
    )
}
