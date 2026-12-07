import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import {
  CONFIRM_WORD, bufferText, checkCommand, complete, consoleStore, visibleLines,
  type ConsoleCheck, type ConsoleLevel, type ConsoleRun,
} from "../lib/dockerConsole";
import type { ContainerMetrics } from "../types";
import { Icon } from "./Icons";

/** 다른 화면(컨테이너 행의 "로그" 단추, ⌘K)이 입력줄에 보내는 요청. `nonce`가 바뀔 때마다 한 번 처리합니다. */
export interface ConsoleRequest { nonce: number; command?: string; /** 읽기 명령이면 바로 실행 */ run?: boolean; focus?: boolean }

interface DockerConsoleProps {
  serverId: string;
  serverName: string;
  /** `user@host`. SSH 사용자가 없으면 null */
  login: string | null;
  /** 서버 설정에서 Docker 명령 보내기를 켰는지 */
  enabled: boolean;
  /** 자동 완성에 쓰는 컨테이너 · 이미지 이름 */
  containers: ContainerMetrics[];
  request: ConsoleRequest | null;
  /** 꺼져 있을 때 눌렀을 때(안내를 열어 켜게 합니다) */
  onActivate: () => void;
}

const LEVEL_LABEL: Record<ConsoleLevel, string> = { read: "바로 실행", change: "확인 필요", destructive: "위험 · 확인 필요", blocked: "실행 불가" };
const LEVEL_HELP: Record<ConsoleLevel, string> = {
  read: "읽기만 하는 명령입니다. Enter를 누르면 바로 실행합니다.",
  change: "서버의 상태를 바꿀 수 있어 실행 전에 한 번 확인합니다.",
  destructive: "지우거나 서버에서 프로그램을 실행합니다. 실행 전에 확인하고 “실행”을 입력해야 합니다.",
  blocked: "여기서는 실행할 수 없는 명령입니다.",
};

/** 입력줄이 마지막으로 처리한 요청 번호(화면이 다시 그려져도 같은 요청을 두 번 처리하지 않으려고 모듈에 둡니다). */
let handledRequest = 0;

const HEIGHT_KEY = "hsm.consoleHeight";
const MIN_HEIGHT = 96;
const DEFAULT_HEIGHT = 200;
const PAGE_LINES = 500;
const maxHeight = () => Math.max(MIN_HEIGHT + 40, Math.round(window.innerHeight * 0.55));

const readNumber = (key: string, fallback: number) => { try { const value = Number(window.localStorage.getItem(key)); return Number.isFinite(value) && value >= MIN_HEIGHT ? value : fallback; } catch { return fallback; } };
const writeStored = (key: string, value: string) => { try { window.localStorage.setItem(key, value); } catch { /* 저장하지 못해도 이번 실행에서는 적용됩니다. */ } };

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.max(0, Math.round(ms))}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}초`;
  return `${Math.floor(ms / 60_000)}분 ${Math.round((ms % 60_000) / 1000)}초`;
}

function statusOf(run: ConsoleRun, now: number, lines: number): { kind: "running" | "ok" | "fail" | "stop"; text: string } {
  switch (run.status) {
    case "running": return { kind: "running", text: run.stopping ? "중지하는 중…" : `실행 중 · ${formatDuration(now - run.startedAt)}` };
    case "done": return { kind: "ok", text: `완료 · ${formatDuration(run.durationMs)} · ${lines}줄` };
    case "canceled": return { kind: "stop", text: `중지됨 · ${formatDuration(run.durationMs)}` };
    case "blocked": return { kind: "fail", text: "실행하지 않음" };
    default: return { kind: "fail", text: run.timedOut ? "시간 제한으로 중단" : run.truncated ? "출력 한도로 중단" : run.exitCode != null ? `실패 · 종료 코드 ${run.exitCode} · ${formatDuration(run.durationMs)}` : `연결 오류 · ${formatDuration(run.durationMs)}` };
  }
}

function LevelPill({ check }: { check: ConsoleCheck }) {
  return <span className={`console-pill is-${check.level}`} title={check.message ?? LEVEL_HELP[check.level]}>
    <i className="console-pill-dot" aria-hidden="true"/>{LEVEL_LABEL[check.level]}
  </span>;
}

/** 처음 쓸 때 한 번 보여 주는 안내. 서버마다 사용자가 직접 켠 경우에만 동작합니다(설정 → 서버 → Docker 명령 허용). 기본 버튼은 취소입니다. */
export function ConsoleIntro({ serverName, login, onEnable, onCancel }: { serverName: string; login: string; onEnable: () => void; onCancel: () => void }) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); onCancel(); } };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);
  return <div className="alert-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onCancel()}>
    <div className="alert-dialog cleanup-confirm" role="alertdialog" aria-modal="true" aria-labelledby="console-intro-title" aria-describedby="console-intro-body">
      <div className="alert-icon" aria-hidden="true"><Icon name="terminal" size={28}/></div>
      <div id="console-intro-title" className="alert-title">{serverName}에 Docker 명령을 보낼까요?</div>
      <div id="console-intro-body" className="alert-body cleanup-confirm-body">
        <p>Docker 화면 아래 입력줄에 <strong>ps</strong>, <strong>logs nginx</strong>처럼 입력하면 SSH로 서버({login})에서 docker 명령을 실행하고 결과를 바로 보여 줍니다.</p>
        <p>읽기만 하는 명령은 바로 실행하고, 상태를 바꾸는 명령(restart 등)은 확인을 거치며, 지우거나 실행하는 명령(rm, run, exec…)은 확인과 함께 “{CONFIRM_WORD}” 입력이 필요합니다. docker login은 막혀 있고 비밀번호는 다루지 않습니다.</p>
        <p className="is-warn">docker를 쓸 수 있는 사용자는 서버를 폭넓게 제어할 수 있습니다. 설정 → 서버에서 언제든 끌 수 있습니다.</p>
      </div>
      <div className="alert-actions">
        <button className="alert-btn is-primary" autoFocus onClick={onCancel}>취소</button>
        <button className="alert-btn" onClick={onEnable}>켜고 계속</button>
      </div>
    </div>
  </div>;
}

export function DockerConsole({ serverId, serverName, login, enabled, containers, request, onActivate }: DockerConsoleProps) {
  const state = useSyncExternalStore(consoleStore.subscribe, () => consoleStore.state(serverId));
  const { run, history } = state;
  const running = run?.status === "running";

  const [text, setText] = useState("");
  const [check, setCheck] = useState<ConsoleCheck | null>(null);
  const [confirm, setConfirm] = useState<{ command: string; check: ConsoleCheck } | null>(null);
  const [typed, setTyped] = useState("");
  const [historyIndex, setHistoryIndex] = useState<number | null>(null);
  const [draft, setDraft] = useState("");
  const [completion, setCompletion] = useState<{ base: string; candidates: string[]; index: number } | null>(null);
  const [filter, setFilter] = useState("");
  const [limit, setLimit] = useState(PAGE_LINES);
  const [copied, setCopied] = useState(false);
  const [height, setHeight] = useState(() => readNumber(HEIGHT_KEY, DEFAULT_HEIGHT));
  const [tick, setTick] = useState(0);

  const inputRef = useRef<HTMLInputElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const dragging = useRef<{ startY: number; startHeight: number } | null>(null);
  const copyTimer = useRef(0);
  const clamped = Math.min(height, maxHeight());
  const names = useMemo(() => ({ containers: containers.map((item) => item.name), images: Array.from(new Set(containers.map((item) => item.image))) }), [containers]);

  // Docker 화면을 떠나거나 서버를 바꾸면 실행 중인 명령(특히 logs -f)을 멈춥니다. 보이지 않는 곳에서 계속 흐르지 않게 하려는 것입니다.
  useEffect(() => () => consoleStore.stopRunning(serverId), [serverId]);
  useEffect(() => () => window.clearTimeout(copyTimer.current), []);
  useEffect(() => { setText(""); setConfirm(null); setCheck(null); setHistoryIndex(null); setCompletion(null); setFilter(""); setLimit(PAGE_LINES); }, [serverId]);
  useEffect(() => { if (!running) return; const timer = window.setInterval(() => setTick((value) => value + 1), 500); return () => window.clearInterval(timer); }, [running]);

  // 입력 중인 명령이 바로 실행되는지 · 확인이 필요한지 미리 보여 줍니다(분류는 백엔드가 합니다).
  useEffect(() => {
    const value = text.trim();
    if (!enabled || !value) { setCheck(null); return; }
    let alive = true;
    const timer = window.setTimeout(() => { void checkCommand(value).then((result) => { if (alive) setCheck(result); }); }, 120);
    return () => { alive = false; window.clearTimeout(timer); };
  }, [text, enabled]);

  const view = useMemo(() => run ? visibleLines(run.buffer, filter, limit) : null, [run, run?.version, filter, limit]); // eslint-disable-line react-hooks/exhaustive-deps
  const now = Date.now() + tick * 0;

  useLayoutEffect(() => {
    const body = bodyRef.current;
    if (body && stick.current) body.scrollTop = body.scrollHeight;
  }, [run?.id, run?.version, filter]);
  useEffect(() => { stick.current = true; setFilter(""); setLimit(PAGE_LINES); }, [run?.id]);

  const submit = useCallback(async (raw: string) => {
    const value = raw.trim();
    if (!value) return;
    if (!enabled) { onActivate(); return; }
    if (running) return;
    if (value === "clear" || value === "cls") { consoleStore.clear(serverId); setText(""); return; }
    const result = await checkCommand(value);
    setCompletion(null);
    if (result.level === "blocked") { consoleStore.reject(serverId, value, result.message ?? "이 명령은 여기서 실행할 수 없습니다."); return; }
    if (result.level === "read") { void consoleStore.run(serverId, value); setText(""); setHistoryIndex(null); return; }
    setConfirm({ command: value, check: result });
    setTyped("");
  }, [enabled, running, serverId, onActivate]);
  const submitRef = useRef(submit);
  submitRef.current = submit;

  // 컨테이너 행의 "로그" 단추 · ⌘K 요청. 요청마다 한 번만 처리합니다: Docker 화면을 떠났다 돌아와 입력줄이 다시 그려져도 지난 요청을 되풀이하지 않습니다.
  useEffect(() => {
    if (!request || request.nonce <= handledRequest) return;
    handledRequest = request.nonce;
    if (request.command != null) { setText(request.command); setHistoryIndex(null); setConfirm(null); }
    if (request.focus || request.command != null) window.setTimeout(() => inputRef.current?.focus(), 0);
    const command = request.run ? request.command : undefined;
    if (!command) return;
    // 다른 명령이 실행 중이면 먼저 멈추고(곧 끝납니다) 이어서 실행합니다.
    void (async () => {
      if (consoleStore.state(serverId).run?.status === "running") {
        consoleStore.cancel(serverId);
        for (let waited = 0; waited < 30 && consoleStore.state(serverId).run?.status === "running"; waited += 1) await new Promise((resolve) => window.setTimeout(resolve, 100));
      }
      void submitRef.current(command);
    })();
  }, [request?.nonce]); // eslint-disable-line react-hooks/exhaustive-deps

  const confirmRun = () => {
    if (!confirm) return;
    const destructive = confirm.check.level === "destructive";
    void consoleStore.run(serverId, confirm.command, { confirmed: true, typed: destructive ? typed : undefined });
    setConfirm(null); setTyped(""); setText(""); setHistoryIndex(null);
    window.setTimeout(() => inputRef.current?.focus(), 0);
  };
  const cancelConfirm = () => { setConfirm(null); setTyped(""); window.setTimeout(() => inputRef.current?.focus(), 0); };

  const onKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return; // 한글 입력 중 Enter · 방향키는 조합을 끝내는 데 쓰입니다(WebKit은 조합이 끝난 뒤에도 keyCode 229로 알립니다).
    if (event.key === "Enter") { event.preventDefault(); void submit(text); return; }
    if (event.key === "Escape") {
      event.preventDefault();
      if (completion) setCompletion(null);
      else if (text) { setText(""); setHistoryIndex(null); }
      else event.currentTarget.blur();
      return;
    }
    if (event.key === "Tab" && !event.shiftKey) {
      if (completion && completion.candidates.length > 1) {
        event.preventDefault();
        const next = (completion.index + 1) % completion.candidates.length;
        const word = completion.candidates[next];
        setText(completion.base ? `${completion.base} ${word}` : word);
        setCompletion({ ...completion, index: next });
        return;
      }
      const result = complete(text, names);
      if (!result) return; // 완성할 것이 없으면 Tab은 평소처럼 다음 단추로 포커스를 옮깁니다(키보드 사용자가 입력칸에 갇히지 않게).
      event.preventDefault();
      setText(result.value);
      setCompletion(result.candidates.length > 1 ? { base: result.base, candidates: result.candidates, index: -1 } : null);
      return;
    }
    if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      if (!history.length) return;
      event.preventDefault();
      if (event.key === "ArrowUp") {
        const index = Math.max(0, (historyIndex ?? history.length) - 1);
        if (historyIndex == null) setDraft(text);
        setHistoryIndex(index); setText(history[index]);
      } else if (historyIndex != null) {
        const index = historyIndex + 1;
        if (index >= history.length) { setHistoryIndex(null); setText(draft); } else { setHistoryIndex(index); setText(history[index]); }
      }
    }
  };

  const copyOutput = () => {
    if (!run) return;
    void navigator.clipboard?.writeText(bufferText(run.buffer)).then(() => { setCopied(true); window.clearTimeout(copyTimer.current); copyTimer.current = window.setTimeout(() => setCopied(false), 1400); }).catch(() => undefined);
  };

  const commit = useCallback((next: number) => { const value = Math.round(Math.min(maxHeight(), Math.max(MIN_HEIGHT, next))); setHeight(value); writeStored(HEIGHT_KEY, String(value)); }, []);
  const onGripDown = (event: ReactPointerEvent<HTMLDivElement>) => { event.preventDefault(); event.currentTarget.setPointerCapture(event.pointerId); dragging.current = { startY: event.clientY, startHeight: clamped }; };
  const onGripMove = (event: ReactPointerEvent<HTMLDivElement>) => { const drag = dragging.current; if (drag) setHeight(Math.round(Math.min(maxHeight(), Math.max(MIN_HEIGHT, drag.startHeight + drag.startY - event.clientY)))); };
  const onGripUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragging.current;
    if (!drag) return;
    event.currentTarget.releasePointerCapture(event.pointerId);
    commit(drag.startHeight + drag.startY - event.clientY);
    dragging.current = null;
  };
  const onGripKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "ArrowUp") { event.preventDefault(); commit(clamped + 16); }
    if (event.key === "ArrowDown") { event.preventDefault(); commit(clamped - 16); }
  };
  useEffect(() => {
    const onResize = () => setHeight((current) => Math.min(current, maxHeight()));
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  if (!enabled) {
    return <section className="console is-off" aria-label="Docker 명령">
      <button type="button" className="console-off-bar" onClick={onActivate}>
        <Icon name="terminal" size={14}/>
        <span className="console-off-title">Docker 명령 보내기</span>
        <span className="console-off-hint">눌러서 켜기</span>
      </button>
    </section>;
  }

  const lineCount = view?.total ?? 0;
  const status = run ? statusOf(run, now, lineCount) : null;
  const showOutput = !!run;

  return <section className="console" aria-label="Docker 명령" data-state={run?.status ?? "idle"}>
    {showOutput && run && <div className="console-output" style={{ height: clamped }} role="region" aria-label="명령 출력">
      <div className="console-grip" role="separator" aria-orientation="horizontal" aria-label="출력 높이 조절 (↑ ↓ 키)" tabIndex={0} onPointerDown={onGripDown} onPointerMove={onGripMove} onPointerUp={onGripUp} onPointerCancel={onGripUp} onKeyDown={onGripKey}><span/></div>
      <div className="console-out-head">
        <span className={`console-state is-${status?.kind}`} aria-hidden="true">
          {status?.kind === "running" ? <Icon name="spinner" size={12} className="spin"/> : status?.kind === "ok" ? <Icon name="check" size={12}/> : status?.kind === "stop" ? <Icon name="stop" size={10}/> : <Icon name="warning" size={13}/>}
        </span>
        <code className="console-cmd" title={run.display || run.command}>{run.display || `docker ${run.command}`}</code>
        <span className="console-meta" role="status" aria-live="polite">{status?.text}</span>
        <span className="grow"/>
        <label className="console-filter" title="출력에서 글자가 들어 있는 줄만 보기">
          <Icon name="search" size={11}/>
          <input aria-label="출력 필터" placeholder="출력 필터" value={filter} spellCheck={false} onChange={(event) => { setFilter(event.target.value); setLimit(PAGE_LINES); }}/>
        </label>
        <button type="button" className="console-tool" aria-label={copied ? "복사됨" : "출력 복사"} title="출력 전체 복사" disabled={lineCount === 0} onClick={copyOutput}><Icon name={copied ? "check" : "copy"} size={12}/></button>
        <button type="button" className="console-tool" aria-label="출력 닫기" title="닫기 — 실행 중이면 멈추고 출력을 지웁니다" onClick={() => consoleStore.clear(serverId)}><Icon name="close" size={9}/></button>
      </div>
      <div className="console-out-body" ref={bodyRef} role="log" aria-live="off" aria-label="출력"
        onScroll={(event) => { const element = event.currentTarget; stick.current = element.scrollHeight - element.scrollTop - element.clientHeight < 28; }}>
        {view && view.hidden > 0 && <button type="button" className="console-more" onClick={() => { stick.current = false; setLimit((value) => value + 1000); }}>{filter.trim() ? `필터에 맞는 줄 ${view.hidden}개 더 보기` : `이전 ${view.hidden}줄 더 보기`}</button>}
        {run.buffer.dropped > 0 && !filter.trim() && <div className="console-dropped">오래된 {run.buffer.dropped}줄은 메모리를 아끼려고 지웠습니다.</div>}
        {view?.lines.map((line, index) => <div key={`${run.buffer.dropped}-${view.hidden}-${index}`} className={`console-line ${line.stream === "stderr" ? "is-err" : ""}`}>{line.text || " "}</div>)}
        {view && view.total === 0 && <div className="console-empty">{running ? "서버의 응답을 기다리는 중…" : run.status === "done" ? "출력이 없습니다." : ""}</div>}
        {view && view.total > 0 && view.lines.length === 0 && <div className="console-empty">필터에 맞는 줄이 없습니다.</div>}
      </div>
      {run.note && <div className="console-note" role="status"><Icon name="warning" size={13}/><span>{run.note}</span></div>}
    </div>}

    {completion && completion.candidates.length > 1 && <div className="console-cands" role="listbox" aria-label="자동 완성 후보">
      {completion.candidates.map((word, index) => <button key={word} type="button" role="option" aria-selected={index === completion.index} className={`console-cand ${index === completion.index ? "is-active" : ""}`}
        onMouseDown={(event) => event.preventDefault()} onClick={() => { setText(`${completion.base ? `${completion.base} ` : ""}${word} `); setCompletion(null); inputRef.current?.focus(); }}>{word}</button>)}
    </div>}

    {confirm && <div className={`console-confirm is-${confirm.check.level}`} role="alertdialog" aria-label="명령 실행 확인" aria-describedby="console-confirm-text" onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); cancelConfirm(); } }}>
      <Icon name="warning" size={15} className="console-confirm-icon"/>
      <div className="console-confirm-text" id="console-confirm-text">
        <div>{serverName}{login ? `(${login})` : ""}에서 실행할까요? <code className="console-confirm-cmd">{confirm.check.display}</code></div>
        {confirm.check.message && <div className="console-confirm-note">{confirm.check.message}</div>}
        {confirm.check.level === "destructive" && <label className="console-typed">계속하려면 <strong>{CONFIRM_WORD}</strong>를 입력하세요
          <input value={typed} onChange={(event) => setTyped(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter" && !event.nativeEvent.isComposing && event.keyCode !== 229 && typed.trim() === CONFIRM_WORD) { event.preventDefault(); confirmRun(); } }} placeholder={CONFIRM_WORD} autoComplete="off" spellCheck={false} aria-label={`${CONFIRM_WORD} 입력`} autoFocus/>
        </label>}
      </div>
      <div className="console-confirm-actions">
        <button type="button" className="btn btn-sm" onClick={cancelConfirm}>취소</button>
        <button type="button" className={`btn btn-sm ${confirm.check.level === "destructive" ? "btn-danger" : "btn-primary"}`} disabled={confirm.check.level === "destructive" && typed.trim() !== CONFIRM_WORD} autoFocus={confirm.check.level !== "destructive"} onClick={confirmRun}>실행</button>
      </div>
    </div>}

    <form className="console-bar" onSubmit={(event) => { event.preventDefault(); void submit(text); }}>
      <span className="console-prompt" aria-hidden="true"><Icon name="terminal" size={14}/>docker</span>
      <input ref={inputRef} className="console-input" aria-label="Docker 명령 입력" placeholder="명령 입력 — 예: ps, logs nginx, restart redis" value={text} spellCheck={false} autoComplete="off" autoCapitalize="off" autoCorrect="off"
        disabled={!!confirm} onChange={(event) => { setText(event.target.value); setHistoryIndex(null); setCompletion(null); }} onKeyDown={onKeyDown}/>
      {check && check.level !== "read" && text.trim() && !confirm && <LevelPill check={check}/>}
      {running
        ? <button type="button" className="console-run is-stop" onClick={() => consoleStore.cancel(serverId)} disabled={run?.stopping}><Icon name="stop" size={11}/>{run?.stopping ? "중지 중…" : "중지"}</button>
        : <button type="submit" className={`console-run ${text.trim() ? "is-ready" : ""}`} disabled={!text.trim() || !!confirm}>실행</button>}
    </form>
  </section>;
}
