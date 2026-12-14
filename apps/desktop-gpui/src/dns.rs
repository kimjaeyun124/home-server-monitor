//! 로컬 전용 예시 영역. 주소를 해석하거나 Cloudflare로 전송하지 않는다.
use crate::lab::Result;

#[derive(Clone)]
pub struct Record {
    pub kind: &'static str,
    pub name: String,
    pub value: String,
    pub proxy: bool,
    pub ttl: u32,
}

pub struct Zone {
    pub connected: bool,
    pub records: Vec<Record>,
}

impl Default for Zone {
    fn default() -> Self {
        let mut zone = Self {
            connected: false,
            records: vec![],
        };
        for (kind, name, value, proxy) in [
            ("A", "@", "192.0.2.20", true),
            ("CNAME", "home", "gateway.example.test", true),
            ("TXT", "_demo", "home-server-monitor", false),
        ] {
            zone.save(
                None,
                Record {
                    kind,
                    name: name.into(),
                    value: value.into(),
                    proxy,
                    ttl: 300,
                },
            )
            .unwrap();
        }
        zone
    }
}

fn domain(s: &str) -> bool {
    s.len() <= 253
        && s.split('.').all(|p| {
            (1..=63).contains(&p.len())
                && !p.starts_with('-')
                && !p.ends_with('-')
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
}

impl Zone {
    pub fn save(&mut self, index: Option<usize>, mut record: Record) -> Result<()> {
        record.name = record.name.to_ascii_lowercase();
        if record.name != "@" && !domain(&record.name) {
            return Err("이름에는 @ 또는 유효한 하위 도메인을 입력하세요.");
        }
        let ok = match record.kind {
            "A" => record.value.parse::<std::net::Ipv4Addr>().is_ok(),
            "AAAA" => record.value.parse::<std::net::Ipv6Addr>().is_ok(),
            "CNAME" => {
                domain(record.value.trim_end_matches('.'))
                    && record.value.parse::<std::net::IpAddr>().is_err()
            }
            "TXT" => !record.value.is_empty(),
            _ => false,
        };
        if !ok {
            return Err("선택한 레코드 형식에 맞는 값을 입력하세요.");
        }
        if record.kind == "TXT" {
            record.proxy = false;
        }
        if !(60..=86400).contains(&record.ttl) {
            return Err("TTL은 60~86400초 범위입니다.");
        }
        if self.records.iter().enumerate().any(|(i, r)| {
            Some(i) != index
                && r.name == record.name
                && (record.kind == "CNAME"
                    || r.kind == "CNAME"
                    || (record.kind == r.kind && record.value == r.value))
        }) {
            return Err("같은 이름의 CNAME 또는 중복 레코드가 있습니다.");
        }
        if let Some(i) = index {
            *self.records.get_mut(i).ok_or("레코드가 없습니다.")? = record;
        } else {
            if self.records.len() >= 100 {
                return Err("데모에서는 100개까지 등록할 수 있습니다.");
            }
            self.records.push(record);
        }
        Ok(())
    }
}
