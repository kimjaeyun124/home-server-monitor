//! 기본 서버 주소와 토큰을 하나의 키체인 항목으로 교체한다. DNS의 세션과 공유하지 않는다.
use crate::lab::Result;
use serde::{Deserialize, Serialize};
use std::ffi::{CStr, CString, c_char, c_int};

const HASH: Option<&str> = option_env!("HSM_PVE_HELPER_CDHASH");
const ERROR: &str = "Proxmox 키체인 접근에 실패했습니다. 앱 서명과 키체인 권한을 확인하세요.";
#[derive(Serialize, Deserialize)]
pub struct Profile {
    version: u8,
    pub address: String,
    pub id: String,
    pub secret: String,
}

impl Profile {
    pub fn new(address: &str, id: &str, secret: &str) -> Self {
        Self {
            version: 1,
            address: address.trim().into(),
            id: id.trim().into(),
            secret: secret.trim().into(),
        }
    }
}

unsafe extern "C" {
    fn hsm_proxmox(
        requirement: *const c_char,
        operation: *const c_char,
        buffer: *mut u8,
        length: usize,
    ) -> c_int;
}

pub fn available() -> bool {
    HASH.is_some()
}

fn exchange(operation: &CStr, buf: &mut [u8]) -> Result<usize> {
    let hash = HASH
        .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(ERROR)?;
    let pin = CString::new(format!("cdhash H\"{hash}\"")).map_err(|_| ERROR)?;
    // XPC 반환 시점까지만 호출자의 버퍼를 빌리고, 지연 응답은 client.m에서 버린다.
    let n = unsafe {
        hsm_proxmox(
            pin.as_ptr(),
            operation.as_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
        )
    };
    usize::try_from(n)
        .ok()
        .filter(|n| *n <= buf.len())
        .ok_or(ERROR)
}

fn decode(data: &[u8]) -> Result<Profile> {
    let profile: Profile = serde_json::from_slice(data).map_err(|_| ERROR)?;
    if profile.version != 1 {
        return Err(ERROR);
    }
    Ok(profile)
}

pub fn load() -> Result<Option<Profile>> {
    let mut buf = [0; 4096];
    let result = exchange(c"load", &mut buf).and_then(|n| {
        if n == 0 {
            Ok(None)
        } else {
            decode(&buf[..n]).map(Some)
        }
    });
    buf.fill(0);
    result
}
pub fn save(profile: &Profile) -> Result<()> {
    let mut data = serde_json::to_vec(profile).map_err(|_| ERROR)?;
    let result = if data.len() > 4096 {
        Err("Proxmox 연결 정보가 너무 깁니다.")
    } else {
        exchange(c"save", &mut data).map(|_| ())
    };
    data.fill(0);
    result
}
pub fn forget() -> Result<()> {
    exchange(c"forget", &mut []).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_partial_or_unrecognized_profiles() {
        let profile = Profile::new("https://pve.test:8006", "user@pve!test", "placeholder");
        let mut value = serde_json::to_value(profile).unwrap();
        assert_eq!(
            decode(&serde_json::to_vec(&value).unwrap()).unwrap().id,
            "user@pve!test"
        );
        value["version"] = serde_json::json!(2);
        assert!(decode(&serde_json::to_vec(&value).unwrap()).is_err());
        assert!(decode(b"{").is_err());
    }
}
