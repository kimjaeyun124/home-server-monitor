//! 실제 게스트에 보내는 Python 프로그램과 Mac 쪽의 대화를 로컬 HTTP 서버로 검증한다.
use super::*;
use serde_json::{Value, json};
use std::{net::TcpListener, sync::Arc, thread, time::Duration};

const KEY: &str = "mock-key-for-loopback";
const DATE: &str = "2026-02-03T12:00:00.000Z";

fn catalog(status: &str) -> Value {
    json!([{"projectId":"p","name":"demo","environments":[{
        "name":"prod","environmentId":"e",
        "applications":[{"applicationId":"a","name":"web","applicationStatus":status}],
        "compose":[{"composeId":"c","name":"stack","composeStatus":status}]
    }]}])
}

fn target(kind: Kind) -> Target {
    let (name, id) = match kind {
        Kind::Application => ("web", "a"),
        Kind::Compose => ("stack", "c"),
    };
    Target {
        project_id: "p".into(),
        project: "demo".into(),
        environment_id: "e".into(),
        environment: "prod".into(),
        kind,
        name: name.into(),
        id: id.into(),
    }
}

fn change(kind: Kind, action: Action) -> Request {
    Request::Change {
        target: target(kind),
        revision: Revision {
            app_name: "service-123".into(),
            created: DATE.into(),
            status: if action == Action::Start {
                "idle"
            } else {
                "done"
            }
            .into(),
            local: true,
            latest: Some("d".into()),
            in_progress: false,
        },
        action,
    }
}

struct Step(&'static str, u16, Value);
fn detail(kind: Kind, status: &str) -> Vec<Step> {
    let (key, state, history, one) = match kind {
        Kind::Application => (
            "applicationId",
            "applicationStatus",
            "GET /api/deployment.all?applicationId=a",
            "GET /api/application.one?applicationId=a",
        ),
        Kind::Compose => (
            "composeId",
            "composeStatus",
            "GET /api/deployment.allByCompose?composeId=c",
            "GET /api/compose.one?composeId=c",
        ),
    };
    let t = target(kind);
    vec![
        Step("GET /api/project.all", 200, catalog(status)),
        Step(
            history,
            200,
            json!([{
                (key):t.id,"deploymentId":"d","title":"release\nversion","status":"done",
                "createdAt":DATE,"startedAt":DATE,"finishedAt":"2026-02-03T12:02:30Z",
                "logPath":KEY,"errorMessage":KEY
            }]),
        ),
        Step(
            one,
            200,
            json!({
                (key):t.id,"name":t.name,(state):status,"appName":"service-123",
                "createdAt":DATE,"environmentId":"e","serverId":null,"env":KEY,
                "environment":{"projectId":"p"},"password":KEY,
            }),
        ),
    ]
}

fn run(req: Request, steps: Vec<Step>, deselect: bool) -> Result<Reply> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let mut guest = Some(Arc::new(()));
    let session =
        Arc::new(Session::new(Arc::downgrade(guest.as_ref().unwrap()), &port, KEY).unwrap());
    let weak = Arc::downgrade(&session);
    let child = thread::spawn(move || {
        exchange(
            Command::new("python3").args(["-I", "-c", BRIDGE]),
            weak,
            req,
        )
    });
    let mut steps = steps.into_iter();
    while !child.is_finished() {
        let (mut socket, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(e) => panic!("모의 HTTP 수신 실패 {e}"),
        };
        // macOS에서는 수신한 연결도 리스너의 비차단 모드를 상속할 수 있다.
        // 요청이 분할되어 도착해도 헤더와 본문은 아래 제한 시간까지 기다린다.
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let Step(route, code, data) = steps.next().expect("예상하지 않은 추가 요청");
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut headers).unwrap() > 0);
        }
        assert_eq!(headers.lines().next().unwrap(), format!("{route} HTTP/1.1"));
        assert!(headers.lines().any(|v| v == format!("x-api-key: {KEY}")));
        if route.starts_with("POST") {
            let size = headers
                .lines()
                .find_map(|v| v.strip_prefix("Content-Length: "))
                .unwrap();
            let mut body = vec![0; size.parse().unwrap()];
            reader.read_exact(&mut body).unwrap();
            let expected = if route.contains("application.") {
                json!({"applicationId":"a"})
            } else {
                json!({"composeId":"c"})
            };
            assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
        }
        if deselect && steps.len() == 0 {
            guest.take();
        }
        if code == 0 {
            continue;
        }
        let body = if code == 204 {
            String::new()
        } else {
            data.to_string()
        };
        write!(socket, "HTTP/1.1 {code} Mock\r\nContent-Type: application/json\r\nLocation: /unexpected\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    }
    let result = child.join().unwrap();
    assert_eq!(steps.len(), 0);
    result
}

#[test]
fn project_and_deployment_endpoints_keep_services_separate() {
    let result = run(
        Request::List,
        vec![Step("GET /api/project.all", 200, catalog("done"))],
        false,
    )
    .unwrap();
    let Reply::Catalog { projects } = result else {
        panic!()
    };
    let p = &projects[0];
    let e = &p.environments[0];
    assert_eq!(e.services.len(), 2);
    for (s, kind) in e.services.iter().zip([Kind::Application, Kind::Compose]) {
        let t = Target::new(p, e, s);
        assert!(t == target(kind));
        let response = run(Request::Read { target: t }, detail(kind, "done"), false).unwrap();
        let Reply::Detail { detail, .. } = response else {
            panic!()
        };
        assert!(detail.revision.local && !detail.revision.in_progress);
        assert_eq!(detail.history[0].title, "release version");
        assert_eq!(detail.total, 1);
    }
}

#[test]
fn service_changes_send_only_the_expected_id_once() {
    use Action::*;
    use Kind::*;
    for (kind, action, path, code, reply) in [
        (
            Application,
            Start,
            "POST /api/application.start",
            200,
            json!({"applicationId":"a","env":KEY}),
        ),
        (
            Application,
            Stop,
            "POST /api/application.stop",
            200,
            json!({"applicationId":"a"}),
        ),
        (
            Application,
            Redeploy,
            "POST /api/application.redeploy",
            204,
            Value::Null,
        ),
        (
            Application,
            Redeploy,
            "POST /api/application.redeploy",
            200,
            Value::Null,
        ),
        (Compose, Start, "POST /api/compose.start", 200, json!(true)),
        (Compose, Stop, "POST /api/compose.stop", 200, json!(true)),
        (
            Compose,
            Redeploy,
            "POST /api/compose.redeploy",
            200,
            json!({"success":true,"composeId":"c"}),
        ),
    ] {
        let mut steps = detail(kind, if action == Start { "idle" } else { "done" });
        steps.push(Step(path, code, reply));
        assert!(matches!(
            run(change(kind, action), steps, false),
            Ok(Reply::Accepted)
        ));
    }
}

#[test]
fn changes_are_blocked_by_stale_state_remote_servers_and_session_loss() {
    let kind = Kind::Application;
    for field in [
        "environmentId",
        "serverId",
        "buildServerId",
        "createdAt",
        "applicationStatus",
    ] {
        let mut steps = detail(kind, "done");
        steps[2].2[field] = json!("new");
        assert_eq!(
            run(change(kind, Action::Redeploy), steps, false).err(),
            Some(message("changed"))
        );
    }
    for field in ["deploymentId", "status"] {
        let mut steps = detail(kind, "done");
        steps[1].2[0][field] = json!("running");
        assert_eq!(
            run(change(kind, Action::Stop), steps, false).err(),
            Some(message("changed"))
        );
    }
    let steps = vec![Step("GET /api/project.all", 200, json!([]))];
    assert_eq!(
        run(change(kind, Action::Stop), steps, false).err(),
        Some(message("changed"))
    );
    assert_eq!(
        run(change(kind, Action::Stop), detail(kind, "done"), true).err(),
        Some(CHANGED)
    );
}

#[test]
fn denied_or_interrupted_changes_are_never_replayed() {
    for (code, err) in [
        (401, message("key")),
        (403, message("denied")),
        (429, message("limited")),
        (307, UNKNOWN),
        (503, UNKNOWN),
        (0, UNKNOWN),
        (200, UNKNOWN),
    ] {
        let mut steps = detail(Kind::Compose, "done");
        steps.push(Step(
            "POST /api/compose.stop",
            code,
            json!({"composeId":"other","message":KEY}),
        ));
        let result = run(change(Kind::Compose, Action::Stop), steps, false);
        assert_eq!(result.err(), Some(err));
    }
}

#[test]
fn session_rejects_header_injection_and_reflected_keys() {
    let lease = Arc::new(());
    for (port, key) in [
        ("0", KEY),
        ("65536", KEY),
        ("3000", ""),
        ("3000", "x\r\nx:y"),
    ] {
        assert!(Session::new(Arc::downgrade(&lease), port, key).is_err());
    }
    let mut data = catalog("done");
    data[0]["name"] = json!(KEY);
    assert_eq!(
        run(
            Request::List,
            vec![Step("GET /api/project.all", 200, data)],
            false
        )
        .err(),
        Some(INVALID)
    );
}
