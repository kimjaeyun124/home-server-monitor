//! 게스트 SSH 연결이 확인될 때까지 배포 설정을 보내지 않는다. 작업 결과가 불명확하면 재시도하지 않는다.
use super::{CONNECTION, Destination, Result, SSH, guest::GuestRoute};
use crate::deploy_client::{Request, Response};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::Weak,
};

const CHANGED: &str = "배포 대상이 변경됐습니다. 게스트를 다시 선택하세요.";
const INVALID: &str = "게스트의 배포 응답을 확인할 수 없습니다.";
pub(crate) const UNKNOWN: &str =
    "실행 결과를 확인하지 못했습니다. 다시 실행하기 전에 배포 이력과 Docker 상태를 확인하세요.";

fn program(host: &str, vm_sudo: Option<bool>) -> Result<String> {
    // 호스트 이름은 GuestRoute에서도 검사한다. 타이머가 같은 대상을 검사하도록 실행 파일에 고정한다.
    let expected = host.split('.').next().ok_or(CHANGED)?;
    if expected.is_empty()
        || expected.len() > 63
        || !expected
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return Err(CHANGED);
    }
    // 확인한 VM 세션의 실행 방식만 전달한다. 배포 설정이나 원격 환경 변수로 바꿀 수 없다.
    let mode = match vm_sudo {
        None => "None",
        Some(false) => "False",
        Some(true) => "True",
    };
    Ok(format!(
        "GUEST_HOST = \"{expected}\"\nVM_SUDO = {mode}\n{}\n{}",
        include_str!("deploy_guest.py"),
        include_str!("deploy_g10.py")
    ))
}

pub fn send(route: GuestRoute, req: Request, docker_sudo: bool) -> Result<Response> {
    let session = route.session.clone();
    let vm = route.guest.kind == "qemu" && route.vm.is_some();
    let source = program(&route.guest.name, vm.then_some(docker_sudo))?;
    let script = source.replace('\'', "'\\''");
    let limit = if req.change().is_some() { 1800 } else { 120 };
    let cmd = format!("exec timeout {limit} python3 -I -c '{script}'");
    let args = Destination::Guest(route).args(false, &cmd)?;
    exchange(Command::new(SSH).args(args), &session, &source, req)
}

fn line(reader: &mut impl BufRead, limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader
        .take(limit + 1)
        .read_until(b'\n', &mut out)
        .map_err(|_| CONNECTION)?;
    if out.is_empty() {
        return Err(CONNECTION);
    }
    if out.len() as u64 > limit || out.last() != Some(&b'\n') {
        return Err(INVALID);
    }
    Ok(out)
}

fn exchange(
    command: &mut Command,
    session: &Weak<()>,
    source: &str,
    req: Request,
) -> Result<Response> {
    let writing = req.change().is_some();
    let mut payload = serde_json::to_value(&req).map_err(|_| INVALID)?;
    if matches!(
        req,
        Request::Publish { .. } | Request::Update { .. } | Request::Rollback { .. }
    ) {
        payload["engine"] = source.into();
    }
    let mut data = serde_json::to_vec(&payload).map_err(|_| INVALID)?;
    data.push(b'\n');
    if data.len() > 1024 * 1024 {
        return Err("요청 크기가 1 MiB를 초과했습니다. 배포 설정을 줄이세요.");
    }
    session.upgrade().ok_or(CHANGED)?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| CONNECTION)?;
    let mut committed = false;
    let reply = (|| {
        let mut input = child.stdin.take().ok_or(CONNECTION)?;
        let mut output = BufReader::new(child.stdout.take().ok_or(CONNECTION)?);
        if line(&mut output, 64)? != b"HSM-DEPLOY/1\n" {
            return Err(INVALID);
        }
        session.upgrade().ok_or(CHANGED)?;
        input.write_all(&data).map_err(|_| CONNECTION)?;
        if writing {
            if line(&mut output, 64)? != b"CONFIRM\n" {
                return Err(INVALID);
            }
            session.upgrade().ok_or(CHANGED)?;
            committed = true;
            input.write_all(b"OK\n").map_err(|_| UNKNOWN)?;
        }
        drop(input);
        let bytes = line(&mut output, 4 * 1024 * 1024)?;
        let result: Response = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        // 조회 결과에 다른 작업의 응답이 섞이면 현재 프로젝트 목록과 옵션을 유지한다.
        if let Request::DeletePreview {
            name,
            generation,
            last_event,
        } = &req
        {
            if result.projects.is_some()
                || result.branches.is_some()
                || result.docker_sudo
                || !result.message.is_empty()
                || !result.log.is_empty()
            {
                return Err(INVALID);
            }
            return match &result.delete_preview {
                Some(preview)
                    if result.error.is_empty()
                        && preview.valid_for(name, generation, last_event) =>
                {
                    Ok(result)
                }
                None if !result.error.is_empty() => Ok(result),
                _ => Err(INVALID),
            };
        }
        if result.delete_preview.is_some() {
            return Err(INVALID);
        }
        if !result.error.is_empty() {
            return Ok(result);
        }
        match req {
            // 삭제 후에도 대상이 남아 있으면 완료로 단정하거나 같은 요청을 반복하지 않는다.
            Request::Delete { ref name, .. }
                if result
                    .projects
                    .as_ref()
                    .is_some_and(|list| list.iter().any(|p| &p.name == name)) =>
            {
                Err(INVALID)
            }
            Request::Branches { .. } if result.branches.is_some() => Ok(result),
            Request::Log { .. } if !result.log.is_empty() => Ok(result),
            Request::Check { .. } | Request::Inspect { .. } if !result.message.is_empty() => {
                Ok(result)
            }
            _ if (writing || matches!(req, Request::List))
                && result
                    .projects
                    .as_ref()
                    .is_some_and(|p| p.iter().all(|v| v.runtime.is_some())) =>
            {
                Ok(result)
            }
            _ => Err(INVALID),
        }
    })();
    if reply.is_err() && child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
    }
    let code = child.wait().ok().and_then(|s| s.code());
    if committed && (code != Some(0) || reply.is_err()) {
        return Err(UNKNOWN);
    }
    match code {
        Some(0) => reply,
        Some(79) => Err("선택한 게스트와 호스트 이름이 일치하지 않습니다."),
        Some(127) => Err("게스트에 Python 3와 timeout이 필요합니다."),
        Some(124) => Err("게스트 배포 응답 시간이 초과됐습니다."),
        _ => Err(reply.err().unwrap_or(CONNECTION)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn python(code: &str) -> Command {
        let mut child = Command::new("python3");
        child.args(["-I", "-c", code]);
        child
    }

    fn stop() -> Request {
        Request::Stop {
            name: "web".into(),
            generation: "current".into(),
        }
    }

    #[test]
    fn guest_program_binds_host_and_ignores_shell_context() {
        assert!(program("bad'input", None).is_err());
        let session = Arc::new(());
        let target = Arc::downgrade(&session);
        let source = program("fixture.example", None).unwrap();
        let script = format!(
            "import socket,os\nos.environ['PATH']='/nonexistent'\nsocket.gethostname=lambda: 'fixture'\n{source}"
        );
        let mut cmd = python(&script);
        // 빈 실행 경로로 실제 Docker를 실행할 수 없게 한다.
        cmd.env("DOCKER_HOST", "tcp://example.invalid");
        let response = exchange(&mut cmd, &target, &source, Request::List).unwrap();
        assert!(response.error.contains("docker"));
        let mut wrong = python(&script.replace("lambda: 'fixture'", "lambda: 'other'"));
        assert!(exchange(&mut wrong, &target, &source, stop()).is_err());
        drop(session);
        assert_eq!(
            exchange(&mut cmd, &target, &source, stop()).err(),
            Some(CHANGED)
        );
    }

    #[test]
    fn only_vm_discovery_can_select_sudo_and_bind_it_to_the_timer() {
        let session = Arc::new(());
        let target = Arc::downgrade(&session);
        let isolated = r#"import os,socket,subprocess,tempfile
home = tempfile.TemporaryDirectory()
os.environ["HOME"] = home.name
socket.gethostname = lambda: "fixture"
def fake(cmd, **kwargs):
    if cmd[0] == "docker":
        return subprocess.CompletedProcess(cmd, 1, stderr=b"dial unix /var/run/docker.sock: connect: permission denied")
    assert cmd[:5] == ["/usr/bin/sudo", "-n", "/usr/bin/docker", "--context", "default"]
    return subprocess.CompletedProcess(cmd, 0)
subprocess.run = fake
"#;
        let list = |mode| {
            let source = program("fixture", mode).unwrap();
            let mut cmd = python(&format!("{isolated}{source}"));
            exchange(&mut cmd, &target, &source, Request::List).unwrap()
        };
        let lxc = list(None);
        assert!(!lxc.error.is_empty() && !lxc.docker_sudo);
        let vm = list(Some(false));
        assert!(vm.error.is_empty() && vm.docker_sudo);
        let engine = program("fixture", Some(vm.docker_sudo)).unwrap();
        let mut remote = python(
            r#"import json
print("HSM-DEPLOY/1", flush=True)
request = json.loads(input())
assert request["engine"].splitlines()[:2] == ['GUEST_HOST = "fixture"', 'VM_SUDO = True']
assert "docker_sudo" not in request["spec"]
print("CONFIRM", flush=True)
assert input() == "OK"
print(json.dumps(dict(projects=[], docker_sudo=True)))
"#,
        );
        let req = Request::Publish {
            name: "web".into(),
            generation: String::new(),
            spec: Box::default(),
        };
        assert!(
            exchange(&mut remote, &target, &engine, req)
                .unwrap()
                .docker_sudo
        );
    }

    #[test]
    fn only_confirmed_actions_receive_permission_and_lost_results_are_not_replayed() {
        let session = Arc::new(());
        let target = Arc::downgrade(&session);
        let prompt = r#"import json
print("HSM-DEPLOY/1", flush=True)
request = json.loads(input())
print("CONFIRM", flush=True)
assert input() == "OK"
assert request == dict(op="stop", name="web", generation="current")
"#;
        let mut ok = python(&format!("{prompt}print(json.dumps(dict(projects=[])))"));
        assert!(
            exchange(&mut ok, &target, "", stop())
                .unwrap()
                .projects
                .unwrap()
                .is_empty()
        );
        let mut interrupted = python(prompt);
        assert_eq!(
            exchange(&mut interrupted, &target, "", stop()).err(),
            Some(UNKNOWN)
        );
        assert_eq!(
            exchange(&mut interrupted, &target, "", Request::List).err(),
            Some(INVALID)
        );
    }

    #[test]
    fn deletion_requires_a_managed_guest_and_the_latest_completed_event() {
        use crate::deploy_client::{Project, Runtime};

        let mut project: Project = serde_json::from_value(serde_json::json!({
            "name": "web", "config": {"generation": "current"}, "runtime": "running",
            "history": [
                {"id":"latest","release":"new","time":"","version":"","action":"배포","status":"실패"},
                {"id":"older","release":"old","time":"","version":"","action":"배포","status":"성공"}
            ]
        }))
        .unwrap();
        assert_eq!(project.deletion_ids(), Some(("current", "latest")));
        project.config.as_mut().unwrap().auto = true;
        assert_eq!(project.deletion_ids(), None);
        project.config.as_mut().unwrap().auto = false;
        for runtime in [None, Some(Runtime::Conflict)] {
            project.runtime = runtime;
            assert_eq!(project.deletion_ids(), None);
        }
        project.runtime = Some(Runtime::Missing);
        project.config = None;
        assert_eq!(project.deletion_ids(), None);
        project.history.pop();
        assert_eq!(project.deletion_ids(), Some(("", "latest")));
        project.history[0].status = "진행 중".into();
        assert_eq!(project.deletion_ids(), None);
        project.history[0].status = "실패".into();
        project.history[0].id.clear();
        assert_eq!(project.deletion_ids(), None);
        project.history.clear();
        assert_eq!(project.deletion_ids(), None);
    }

    #[test]
    fn preview_never_sends_mutation_fields_or_permission_and_only_accepts_the_same_target() {
        let session = Arc::new(());
        let target = Arc::downgrade(&session);
        let request = Request::DeletePreview {
            name: "web".into(),
            generation: "current".into(),
            last_event: "latest".into(),
        };
        assert!(request.change().is_none());
        let run = |reply: serde_json::Value| {
            let script = format!(
                r#"import sys,json
print("HSM-DEPLOY/1", flush=True)
assert json.loads(input()) == dict(op="deletepreview", name="web", generation="current", last_event="latest")
assert sys.stdin.read() == ""
print(r'{}')
"#,
                reply
            );
            exchange(&mut python(&script), &target, "unused", request.clone())
        };
        let reply = serde_json::json!({"delete_preview":{
            "name":"web", "generation":"current", "last_event":"latest",
            "containers":2, "networks":1, "tags":3, "volumes":null,
            "images":{"total":1,"names":["registry.example:5050/app:rc"]}
        }});
        let preview = run(reply.clone()).unwrap().delete_preview.unwrap();
        assert!(preview.volumes.is_none());
        assert!(preview.proxy.is_none());
        use crate::deploy_client::ProxyImpact;
        for (wire, impact) in [
            ("remove", ProxyImpact::Remove),
            ("detach", ProxyImpact::Detach),
            ("reapply", ProxyImpact::Reapply),
            ("absent", ProxyImpact::Absent),
        ] {
            let mut with_proxy = reply.clone();
            with_proxy["delete_preview"]["proxy"] = wire.into();
            assert_eq!(
                run(with_proxy).unwrap().delete_preview.unwrap().proxy,
                Some(impact)
            );
        }
        let mut unknown = reply.clone();
        unknown["delete_preview"]["proxy"] = "unrecognized".into();
        assert_eq!(run(unknown).err(), Some(INVALID));
        assert_eq!(
            preview.images.unwrap().names,
            ["registry.example:5050/app:rc"]
        );
        let mut many = reply.clone();
        let tags: Vec<_> = (0..13).map(|i| format!("app:{i:02}")).collect();
        many["delete_preview"]["images"] = serde_json::json!({"total":13,"names":tags});
        let group = run(many.clone())
            .unwrap()
            .delete_preview
            .unwrap()
            .images
            .unwrap();
        assert_eq!(group.names, tags);
        many["delete_preview"]["images"]["names"] = serde_json::json!(&tags[..12]);
        assert_eq!(run(many).err(), Some(INVALID));
        let failure = run(serde_json::json!({"error":"다시 조회하세요."})).unwrap();
        assert_eq!(failure.error, "다시 조회하세요.");
        assert!(failure.delete_preview.is_none());
        for key in ["name", "generation", "last_event"] {
            let mut wrong = reply.clone();
            wrong["delete_preview"][key] = "other".into();
            assert_eq!(run(wrong).err(), Some(INVALID));
        }
        let mut mixed = reply.clone();
        mixed["projects"] = serde_json::json!([]);
        assert_eq!(run(mixed).err(), Some(INVALID));
        assert_eq!(run(serde_json::json!({})).err(), Some(INVALID));
        drop(session);
        assert_eq!(run(reply).err(), Some(CHANGED));
    }

    #[test]
    fn delete_needs_confirmation_and_a_fresh_list_without_the_project() {
        let session = Arc::new(());
        let target = Arc::downgrade(&session);
        let request = Request::Delete {
            name: "web".into(),
            generation: "current".into(),
            last_event: "latest".into(),
            delete_volumes: false,
            delete_images: false,
        };
        let start = r#"import json
print("HSM-DEPLOY/1", flush=True)
assert json.loads(input()) == dict(op="delete", name="web", generation="current", last_event="latest",
                                   delete_volumes=False, delete_images=False)
"#;
        let confirmed = format!("{start}print('CONFIRM', flush=True)\nassert input() == 'OK'\n");
        let run = |script: &str, remaining: &str| {
            let mut child = python(&format!(
                "{script}print(json.dumps(dict(projects=[dict(name='{remaining}', history=[], runtime='running')])))"
            ));
            exchange(&mut child, &target, "unused", request.clone())
        };
        assert_eq!(run(start, "other").err(), Some(INVALID));
        assert_eq!(run(&confirmed, "web").err(), Some(UNKNOWN));
        let reply = run(&confirmed, "other").unwrap();
        assert_eq!(reply.projects.unwrap()[0].name, "other");
        drop(session);
        assert_eq!(run(&confirmed, "other").err(), Some(CHANGED));
    }
}
