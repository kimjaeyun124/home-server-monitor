use super::*;
use std::{
    cell::Cell,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

const T: &str = "acde070d-8c4c-4f0d-9c18-90ce0f12ff11";
const P: &str = "f174e90a-fafe-4643-bbbc-4a0ed4fc8415";
const H: &str = "app.example.test";
const DOMAIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
thread_local! {static PORT:Cell<u16>=const {Cell::new(0)};}
pub(super) fn endpoint() -> String {
    format!("http://127.0.0.1:{}", PORT.get())
}
fn zone() -> Zone {
    serde_json::from_value(json!({"id":DOMAIN,"name":"example.test","status":"active","account":{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}})).unwrap()
}
fn snapshot() -> Value {
    json!({"version":5,"config":{"ingress":[{"hostname":"other.example.test","service":"https://other","originRequest":{"connectTimeout":10}},{"service":"http_status:404"}],"warp-routing":{"enabled":true}}})
}
fn route() -> Route {
    Route {
        host: H.into(),
        service: "http://127.0.0.1:8080".into(),
        mode: Mode::Publish {
            require_access: false,
        },
    }
}
fn server(steps: Vec<(&'static str, &'static str, Value)>) -> thread::JoinHandle<Vec<Value>> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    PORT.set(listener.local_addr().unwrap().port());
    thread::spawn(move || {
        let mut writes = vec![];
        for (verb, path, data) in steps {
            let end = Instant::now() + Duration::from_secs(4);
            let mut conn = loop {
                if let Ok((c, _)) = listener.accept() {
                    break c;
                }
                assert!(Instant::now() < end, "{verb} {path} 요청 누락");
                thread::sleep(Duration::from_millis(3))
            };
            // macOS에서 수락한 연결이 리스너의 비차단 모드를 상속해도 분할 수신을 기다린다.
            conn.set_nonblocking(false).unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut input = BufReader::new(&conn);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(input.read_line(&mut head).unwrap() > 0)
            }
            let line = head.lines().next().unwrap();
            assert!(line.starts_with(verb) && line.contains(path), "{line}");
            assert!(
                head.to_ascii_lowercase()
                    .contains("authorization: bearer fixture")
            );
            let len: usize = head
                .to_ascii_lowercase()
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap_or("0")
                .parse()
                .unwrap();
            if len > 0 {
                let mut out = vec![0; len];
                input.read_exact(&mut out).unwrap();
                writes.push(serde_json::from_slice(&out).unwrap());
            }
            let (code, body) = if data == "conflict" {
                ("409 Conflict", json!({"success":false}))
            } else {
                ("200 OK", json!({"success":true,"result":data}))
            };
            let text = body.to_string();
            write!(conn,"HTTP/1.1 {code}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",text.len()).unwrap();
        }
        writes
    })
}
fn client() -> Client {
    Client::new("fixture", true).unwrap()
}

#[test]
fn mock_server_reads_a_json_body_split_across_packets() {
    let response = server(vec![("POST", "/split", json!({}))]);
    let mut sender = std::net::TcpStream::connect(("127.0.0.1", PORT.get())).unwrap();
    sender
        .write_all(b"POST /split HTTP/1.1\r\nAuthorization: Bearer fixture\r\nContent-Length: 11\r\n\r\n{\"ok\":")
        .unwrap();
    // 리스너가 첫 조각을 받아도 나머지 본문은 잠시 뒤에 도착한다.
    thread::sleep(Duration::from_millis(40));
    sender.write_all(b"true}").unwrap();
    assert_eq!(response.join().unwrap(), vec![json!({"ok": true})]);
}

#[test]
fn remote_and_local_tunnels_have_distinct_controls() {
    let s = server(vec![
        (
            "GET",
            "cfd_tunnel?is_deleted=false",
            json!([{"id":T,"name":"remote","status":"healthy","config_src":"cloudflare"},{"id":P,"name":"local","status":"down","config_src":"local"}]),
        ),
        (
            "GET",
            T,
            json!({"id":T,"name":"remote","status":"healthy","config_src":"cloudflare"}),
        ),
        ("GET", "/connections", json!([{"id":P,"version":"2026.1"}])),
        ("GET", "/configurations", snapshot()),
        (
            "GET",
            P,
            json!({"id":P,"name":"local","status":"down","config_src":"local"}),
        ),
        ("GET", "/connections", json!([])),
    ]);
    let c = client();
    let rows = c.tunnels(&zone()).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].remote());
    let detail = c.tunnel_info(&zone(), T).unwrap();
    assert_eq!(detail.connectors[0].version.as_deref(), Some("2026.1"));
    assert!(c.tunnel_info(&zone(), P).unwrap().config.is_none());
    s.join().unwrap();
}
#[test]
fn create_and_remove_only_inactive_empty_tunnel() {
    let blank = json!({"config":{"ingress":[{"service":"http_status:404"}]}});
    let s = server(vec![
        ("POST", "cfd_tunnel", json!({"id":T})),
        ("PUT", "/configurations", blank.clone()),
        (
            "GET",
            T,
            json!({"id":T,"name":"box","status":"inactive","config_src":"cloudflare"}),
        ),
        ("GET", "/connections", json!([])),
        ("GET", "/configurations", blank.clone()),
        ("DELETE", T, json!({"id":T})),
    ]);
    let c = client();
    assert_eq!(c.tunnel_create(&zone(), "box").unwrap(), T);
    c.tunnel_delete(&zone(), T, "box").unwrap();
    let bodies = s.join().unwrap();
    assert_eq!(bodies[0]["config_src"], "cloudflare");
    assert_eq!(bodies[1], blank);
    assert!(!empty_config(&snapshot()));
}
#[test]
fn cname_failure_preserves_routes_and_repair_skips_config_write() {
    let mut expected = snapshot();
    expected["config"]["ingress"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!({"hostname":H,"service":route().service}));
    let s = server(vec![
        ("GET", "dns_records?name.exact=app.example.test", json!([])),
        ("GET", "configurations", snapshot()),
        ("PUT", "configurations", expected.clone()),
        ("GET", "configurations", expected.clone()),
        ("POST", "dns_records", json!("conflict")),
        ("GET", "dns_records?", json!([])),
        ("GET", "configurations", expected.clone()),
        ("GET", "configurations", expected.clone()),
        ("POST", "dns_records", json!({"id":DOMAIN})),
    ]);
    let c = client();
    assert!(
        c.change_route(&zone(), T, &snapshot(), &route())
            .unwrap_err()
            .contains("DNS 복구")
    );
    let repair = Route {
        mode: Mode::Repair {
            require_access: false,
        },
        ..route()
    };
    c.change_route(&zone(), T, &expected, &repair).unwrap();
    let writes = s.join().unwrap();
    assert_eq!(writes.len(), 3);
    assert_eq!(writes[0]["config"], expected["config"]);
    assert_eq!(writes[1], writes[2]);
    assert_eq!(
        writes[1],
        json!({"content":format!("{T}.cfargotunnel.com"),"type":"CNAME","name":H,"proxied":true,"ttl":1})
    );
}
#[test]
fn edit_preserves_advanced_fields_and_remove_checks_dns_id() {
    let mut config = snapshot();
    config["config"]["ingress"][0]["hostname"] = json!(H);
    let record = json!({"name":H,"id":DOMAIN,"type":"CNAME","content":format!("{T}.cfargotunnel.com"),"proxied":true});
    let s = server(vec![
        ("GET", "dns_records?", json!([record])),
        ("GET", "configurations", config.clone()),
        ("PUT", "configurations", json!({})),
        ("GET", "dns_records?", json!([record])),
        ("GET", "configurations", config.clone()),
        ("GET", DOMAIN, record),
        ("DELETE", DOMAIN, json!({})),
        ("GET", "configurations", config.clone()),
        ("PUT", "configurations", json!({})),
    ]);
    let c = client();
    for mode in [Mode::Edit, Mode::Remove] {
        c.change_route(&zone(), T, &config, &Route { mode, ..route() })
            .unwrap();
    }
    let writes = s.join().unwrap();
    assert_eq!(
        writes[0]["config"]["ingress"][0]["originRequest"]["connectTimeout"],
        10
    );
    assert_eq!(
        writes[1]["config"]["ingress"],
        json!([{"service":"http_status:404"}])
    );
}
#[test]
fn protected_publish_without_policy_and_dns_collisions_stop_before_writes() {
    let s = server(vec![
        ("GET", "dns_records?", json!([])),
        ("GET", "access/apps", json!([])),
        ("GET", "dns_records?", json!([{"type":"A"}])),
        ("GET", "dns_records?", json!([])),
        (
            "GET",
            "configurations",
            json!({"version":99,"config":snapshot()["config"]}),
        ),
    ]);
    let c = client();
    let protected = Route {
        mode: Mode::Publish {
            require_access: true,
        },
        ..route()
    };
    assert!(
        c.change_route(&zone(), T, &snapshot(), &protected)
            .unwrap_err()
            .contains("Access")
    );
    assert!(
        c.change_route(&zone(), T, &snapshot(), &route())
            .unwrap_err()
            .contains("다른 DNS")
    );
    assert_eq!(
        c.change_route(&zone(), T, &snapshot(), &route()),
        Err(CHANGED)
    );
    assert!(s.join().unwrap().is_empty());
}
#[test]
fn access_attaches_reusable_policy_and_rejects_shared_edits() {
    let app = json!({"name":format!("Home Server · {H}"),"id":T,"type":"self_hosted","domain":H,"policies":[{"id":P}]});
    let mut policy = json!({"name":app["name"],"id":P,"decision":"allow","app_count":1,"include":[{"email":{"email":"a@example.test"}}]});
    let mut steps = vec![
        ("GET", "access/apps", json!([])),
        ("POST", "access/policies", json!({"id":P})),
        ("POST", "access/apps", app.clone()),
    ];
    for count in [1, 1, 2] {
        policy["app_count"] = json!(count);
        steps.extend([
            ("GET", "access/apps", json!([app])),
            ("GET", T, app.clone()),
            ("GET", P, policy.clone()),
        ]);
    }
    let s = server(steps);
    let c = client();
    c.protect(&zone(), H, "a@example.test").unwrap();
    let p = c.protection(&zone(), H).unwrap();
    assert!(
        c.access_update(&zone(), &p, Some("b@example.test"))
            .is_err()
    );
    let writes = s.join().unwrap();
    assert_eq!(writes[1]["policies"], json!([{"id":P,"precedence":1}]));
    assert_eq!(writes[0]["include"][0]["email"]["email"], "a@example.test");
}
#[test]
fn reject_untrusted_targets_and_read_only_changes() {
    for s in [
        "https://user:pass@server",
        "javascript:alert(1)",
        "file:///tmp",
        "http://example/?secret=value",
        "http://x:0",
    ] {
        assert!(origin(s).is_err());
    }
    assert!(hostname(&zone(), "bad.example.org").is_err());
    assert!(tunnel_path(&zone(), "../../path").is_err());
    assert!(addresses("*@example.test").is_err());
    let c = Client::new("fixture", false).unwrap();
    assert_eq!(
        c.tunnel_create(&zone(), "box"),
        Err("조회 전용 연결입니다.")
    );
    assert_eq!(c.connector_token(&zone(), T), Err(DENIED));
    assert!(c.change_route(&zone(), T, &snapshot(), &route()).is_err());
}
