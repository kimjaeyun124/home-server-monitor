//! 예시 영역과 DNS 레이블 검증. 운영 계정 및 토큰은 이곳에 보관하지 않는다.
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

pub(crate) fn domain(s: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: &'static str, name: &str, value: &str) -> Record {
        Record {
            kind,
            name: name.into(),
            value: value.into(),
            ttl: 300,
            proxy: true,
        }
    }

    #[test]
    fn invalid_or_conflicting_updates_leave_records_unchanged() {
        let mut zone = Zone::default();
        for candidate in [
            record("AAAA", "@", "192.0.2.1"),
            record("A", "HOME", "192.0.2.1"),
            record("A", "bad..label", "192.0.2.1"),
            record("CNAME", "api", "192.0.2.1"),
            Record {
                ttl: 30,
                ..record("TXT", "other", "value")
            },
        ] {
            assert!(zone.save(Some(0), candidate).is_err());
        }
        assert_eq!(zone.records[0].value, "192.0.2.20");
        assert_eq!(zone.records.len(), 3);
        assert!(zone.save(None, zone.records[0].clone()).is_err());
    }

    #[test]
    fn edit_replaces_one_record_and_txt_is_always_dns_only() {
        let mut zone = Zone::default();
        zone.save(None, record("AAAA", "API", "2001:db8::1"))
            .unwrap();
        assert_eq!(zone.records[3].name, "api");
        zone.save(Some(3), record("TXT", "api", "데모")).unwrap();
        assert_eq!(zone.records.len(), 4);
        assert!(!zone.records[3].proxy);
        assert!(zone.save(Some(4), record("TXT", "other", "demo")).is_err());
    }
}
