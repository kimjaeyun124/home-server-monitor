use super::*;
use crate::ssh;
use async_channel::TryRecvError;
use std::{thread, time::Instant};

#[test]
fn kerminal_decodes_split_utf8_ansi_and_cursor_moves() {
    let mut terminal = new_engine(false);
    for byte in "G10\r\n\x1b[32m한글\x1b[0mAB\x1b[1DC".as_bytes() {
        terminal.process_output(&[*byte]);
    }
    let frame = terminal.render_snapshot(Default::default());
    assert_eq!((frame.cursor.row, frame.cursor.column), (1, 6));
    assert!(terminal.export_text(2048).contains("한글AC"));
    assert_ne!(
        frame.rows[1].runs[0].style.foreground,
        kerminal_terminal::TerminalColor::DefaultForeground
    );
}

#[test]
fn scrollback_is_bounded_and_independent_across_panes() {
    let mut first = new_engine(true);
    let mut second = new_engine(false);
    first.process_output("line\r\n".repeat(1250).as_bytes());
    first.scroll(4);
    let log = first.render_snapshot(Default::default());
    assert_eq!(log.scrollback_offset, 4);
    assert!(log.history_size <= 600);
    assert_eq!(second.render_snapshot(Default::default()).history_size, 0);
    assert!(!second.export_text(2048).contains("line"));
}

#[test]
fn kerminal_encodes_special_keys_and_paste() {
    let mut term = new_engine(false);
    term.process_output(b"\x1b[?2004h");
    let paste = InputEvent::Paste("한글".into());
    assert_eq!(
        encode_input(&paste, term.input_modes()).unwrap(),
        "\x1b[200~한글\x1b[201~".as_bytes()
    );
    let ctrl_c = InputEvent::Key(TerminalKeyEvent {
        key: Key::Character('c'),
        phase: KeyPhase::Press,
        modifiers: InputModifiers {
            control: true,
            ..Default::default()
        },
    });
    assert_eq!(encode_input(&ctrl_c, term.input_modes()).unwrap(), [3]);
}

// 실서버 검증은 명시적으로 선택해야 한다. 테스트 출력에 터미널 원문이나 로그를 남기지 않는다.
fn probe(target: &Target) -> Result<(bool, bool), &'static str> {
    let log = target.read_only();
    let follow = matches!(target,Target::Logs(c) if c.running());
    let mut engine = new_engine(log);
    let (pty, events) = Transport::open(
        target,
        PtySize {
            cols: 80,
            rows: 24,
            ..Default::default()
        },
    )?;
    let start = Instant::now();
    let mut ready = None;
    let mut received = false;
    let mut later = false;
    while start.elapsed() < Duration::from_secs(15) {
        match events.try_recv() {
            Ok(Event::Ready) => {
                ready = Some(Instant::now());
                if !log {
                    if !pty.resize(PtySize {
                        cols: 96,
                        rows: 25,
                        ..Default::default()
                    }) {
                        return Err("창 크기 전달 실패");
                    }
                    engine
                        .resize(TerminalSize::new(96, 25, 0, 0).unwrap())
                        .unwrap();
                    // 셸이 명령을 그대로 에코한 문자열로는 성공할 수 없도록 결과를 조합한다.
                    let command = " unset HISTFILE; printf 'HSM_%s\\n' PTY_OK; exit";
                    let mut bytes =
                        encode_input(&InputEvent::Text(command.into()), engine.input_modes())
                            .unwrap();
                    bytes.push(b'\r');
                    if !pty.send(bytes) {
                        return Err("입력 전송 실패");
                    }
                }
            }
            Ok(Event::Data(data)) => {
                let output = engine.process_output(&data);
                if !log {
                    for reply in output.pty_writes {
                        pty.send(reply);
                    }
                }
                received = true;
                if ready.is_some_and(|t| t.elapsed() > Duration::from_millis(700)) {
                    later = true;
                }
            }
            Ok(Event::NetworkLost) => return Err("SSH 네트워크 연결이 끊어졌습니다."),
            Err(TryRecvError::Empty) => thread::sleep(Duration::from_millis(10)),
            Err(TryRecvError::Closed) => {
                let code = pty.finish();
                if target.missing_shell(ready.is_some(), code) {
                    return Err("셸 미지원");
                }
                if ready.is_none() {
                    return Err("SSH 연결 또는 대상 확인 실패");
                }
                if !log && !engine.export_text(16384).contains("HSM_PTY_OK") {
                    return Err("셸 응답 없음");
                }
                if code != 0 {
                    return Err("원격 명령 실패");
                }
                if follow {
                    return Err("로그 조기 종료");
                }
                return Ok((received, later));
            }
        }
        if follow && ready.is_some_and(|t| t.elapsed() > Duration::from_millis(1600)) {
            let _ = engine.render_snapshot(Default::default());
            return Ok((received, later));
        }
    }
    Err("응답 시간 초과")
}

#[test]
#[ignore = "명시적으로 승인한 G10 실서버에서만 실행"]
fn g10_live_sessions() {
    assert_eq!(std::env::var("HSM_TEST_SSH").as_deref(), Ok("g10-server"));
    let items = ssh::inventory().expect("G10 Docker 목록");
    assert!(!items.is_empty());
    probe(&Target::Host).expect("G10 SSH 응답");
    eprintln!("G10 셸 정상, 컨테이너 {}개", items.len());
    let mut failures = 0;
    let mut unsupported = 0;
    let running = items.iter().filter(|c| c.running()).count();
    let total = items.len();
    let mut shells = 0;
    let mut logs = 0;
    let mut nonempty = 0;
    let mut later = 0;
    for c in items {
        let (shell, log) = thread::scope(|scope| {
            let shell = scope.spawn(|| c.running().then(|| probe(&Target::Shell(c.clone()))));
            let log = probe(&Target::Logs(c.clone()));
            (shell.join().unwrap(), log)
        });
        if let Some(result) = shell {
            match result {
                Ok(_) => shells += 1,
                Err("셸 미지원") => {
                    unsupported += 1;
                    eprintln!("{} 셸 미지원", c.name);
                }
                Err(err) => {
                    eprintln!("{} 셸 {err}", c.name);
                    failures += 1;
                }
            }
        }
        match log {
            Ok((data, stream)) => {
                logs += 1;
                nonempty += usize::from(data);
                later += usize::from(stream);
            }
            Err(err) => {
                eprintln!("{} 로그 {err}", c.name);
                failures += 1;
            }
        }
        eprintln!(
            "누적 셸 {shells}, 셸 미지원 {unsupported}, 로그 {logs}, 출력 있음 {nonempty}, 후속 수신 {later}, 실패 {failures}"
        );
    }
    assert_eq!(failures, 0);
    assert_eq!(logs, total);
    assert_eq!(shells + unsupported, running);
    assert!(shells > 0);
}

#[test]
fn log_page_moves_overlap_one_row_and_skip_selection_shortcuts() {
    let step = |key| LogMove::for_key(&gpui::Keystroke::parse(key).unwrap(), 10);
    assert_eq!(step("pageup"), Some(LogMove::Lines(9)));
    assert_eq!(step("pagedown"), Some(LogMove::Lines(-9)));
    assert_eq!(step("cmd-up"), Some(LogMove::Oldest));
    assert_eq!(step("cmd-down"), Some(LogMove::Latest));
    for key in ["shift-up", "cmd-shift-down", "ctrl-up", "alt-down", "cmd-f"] {
        assert_eq!(step(key), None);
    }
}

#[test]
fn log_navigation_stays_in_retained_history_and_resumes_at_the_end() {
    let mut log = new_engine(true);
    LogMove::Oldest.apply(&mut log);
    assert_eq!(log.render_snapshot(Default::default()).scrollback_offset, 0);
    log.process_output("line\r\n".repeat(850).as_bytes());
    LogMove::Oldest.apply(&mut log);
    let first = log.render_snapshot(Default::default());
    assert_eq!(first.scrollback_offset, first.history_size);
    assert_eq!(first.history_size, 600);
    LogMove::Lines(-23).apply(&mut log);
    assert_eq!(
        log.render_snapshot(Default::default()).scrollback_offset,
        577
    );
    LogMove::Latest.apply(&mut log);
    log.process_output(b"another line\r\n");
    assert_eq!(log.render_snapshot(Default::default()).scrollback_offset, 0);
}

#[test]
fn only_option_enter_requests_the_last_match_in_a_log() {
    let latest = |key| latest_log_key(&gpui::Keystroke::parse(key).unwrap());
    assert!(latest("alt-enter"));
    for key in [
        "enter",
        "shift-enter",
        "cmd-enter",
        "ctrl-alt-enter",
        "alt-shift-enter",
        "cmd-alt-enter",
        "alt-g",
    ] {
        assert!(!latest(key), "{key}");
    }
}
