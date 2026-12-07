import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  CONFIRM_WORD, buildPlan, confirmReady, emptySelection, fetchCleanupInventory, formatBytes, imageBlockers, imageName, pruneSelection, removeCleanupItems, removingNames, selectionCount, suggestedIds, volumeBlockers,
  type CleanupInventory, type CleanupKind, type CleanupSelection, type RemoveOutcome,
} from "../lib/dockerCleanup";
import { Segmented } from "./Toolbar";
import { Icon } from "./Icons";

interface DockerCleanupProps {
  serverId: string;
  serverName: string;
  /** `user@host` */
  login: string;
  /** 컨테이너 상세의 "삭제…"로 열면 그 컨테이너를 미리 골라 둡니다(에이전트의 컨테이너 ID는 짧은 형태일 수 있어 앞부분이나 이름으로 찾습니다). */
  initialSelect?: { kind: CleanupKind; id: string; name?: string };
  onClose: () => void;
  /** 무언가 지운 뒤 지워진 항목들(상세 화면에서 보던 컨테이너가 지워졌으면 목록으로 돌아가는 데 씁니다) */
  onChanged?: (removed: RemovedItem[]) => void;
}

export interface RemovedItem { kind: CleanupKind; id: string; name: string }

type Stage = "select" | "confirm" | "running" | "done";
interface Done { kind: CleanupKind; name: string; outcome: RemoveOutcome }

const KIND_NAME: Record<CleanupKind, string> = { container: "컨테이너", image: "이미지", volume: "볼륨" };
const TAB_NOTE: Record<CleanupKind, string> = {
  container: "지우면 컨테이너 안에만 있던 파일은 사라집니다. 실행 중인 컨테이너는 이름을 직접 입력해야 지울 수 있습니다.",
  image: "필요하면 다시 받을 수 있습니다. 컨테이너가 쓰는 이미지는 그 컨테이너를 먼저 지워야 합니다.",
  volume: "볼륨 안의 데이터는 지우면 복구할 수 없습니다. 컨테이너가 쓰는 볼륨은 Docker가 지우지 않습니다.",
};

const stateLabel = (state: string): string => ({ running: "실행 중", restarting: "재시작 중", paused: "일시정지", exited: "중지됨", created: "생성됨", dead: "오류로 종료", removing: "삭제 중" } as Record<string, string>)[state] ?? "알 수 없음";

function Badge({ tone, children }: { tone: "warn" | "ok" | "muted"; children: ReactNode }) {
  return <span className={`cleanup-badge is-${tone}`}>{children}</span>;
}

function Row({ checked, disabled, onToggle, label, title, sub, badges, size, hint }: {
  checked: boolean; disabled?: boolean; onToggle: () => void; label: string; title: string; sub: string; badges: ReactNode; size?: string; hint?: string;
}) {
  return <label className={`cleanup-row ${checked ? "is-checked" : ""} ${disabled ? "is-disabled" : ""}`} title={hint}>
    <input type="checkbox" aria-label={label} checked={checked} disabled={disabled} onChange={onToggle}/>
    <span className="cleanup-main"><span className="cleanup-title">{title}</span><span className="cleanup-sub">{sub}</span></span>
    <span className="cleanup-badges">{badges}</span>
    <span className="cleanup-size">{size ?? ""}</span>
  </label>;
}

interface CleanupIntroProps {
  serverName: string;
  /** `user@host` */
  login: string;
  onEnable: () => void;
  onCancel: () => void;
}

/**
 * 처음 쓸 때 한 번 보여 주는 안내. 이 기능은 서버에서 docker 명령을 실행해 컨테이너 · 이미지 · 볼륨을 지우므로
 * 서버마다 사용자가 직접 켠 경우에만 동작합니다(설정 → 서버 → Docker 정리 허용). 기본 버튼은 취소입니다.
 */
export function CleanupIntro({ serverName, login, onEnable, onCancel }: CleanupIntroProps) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); onCancel(); } };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);
  return <div className="alert-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onCancel()}>
    <div className="alert-dialog cleanup-confirm" role="alertdialog" aria-modal="true" aria-labelledby="cleanup-intro-title" aria-describedby="cleanup-intro-body">
      <div className="alert-icon" aria-hidden="true"><Icon name="trash" size={28}/></div>
      <div id="cleanup-intro-title" className="alert-title">{serverName}에서 Docker 정리를 켤까요?</div>
      <div id="cleanup-intro-body" className="alert-body cleanup-confirm-body">
        <p>SSH로 서버({login})에 접속해 docker 명령으로 컨테이너 · 이미지 · 볼륨 목록을 읽고, <strong>직접 고른 항목만</strong> 확인을 거쳐 지웁니다.</p>
        <p>비밀번호를 묻지 않는 키 로그인이 필요합니다. 설정 → 서버에서 언제든 끌 수 있습니다.</p>
      </div>
      <div className="alert-actions">
        <button className="alert-btn is-primary" autoFocus onClick={onCancel}>취소</button>
        <button className="alert-btn" onClick={onEnable}>켜고 계속</button>
      </div>
    </div>
  </div>;
}

/** 목록에서 일부만 보여 줄 때 "a, b, c 외 4개" */
const nameList = (names: string[], limit = 5): string => names.length <= limit ? names.join(", ") : `${names.slice(0, limit).join(", ")} 외 ${names.length - limit}개`;

/**
 * 이미지 · 볼륨 행의 사용 상태 배지: 지울 수 있으면 초록(미사용 · 쓰던 컨테이너를 함께 지우면 미사용),
 * 다른 컨테이너가 쓰고 있으면 그 이름과 함께(실행 중인 컨테이너가 있으면 주황) 보여 줍니다.
 */
function usageBadge({ blockers, usedBy, running, unusedLabel, unused = usedBy.length === 0 }: { blockers: string[]; usedBy: string[]; running: ReadonlySet<string>; unusedLabel: string; unused?: boolean }): ReactNode {
  if (blockers.length === 0) return <Badge tone="ok">{unused ? unusedLabel : "컨테이너 삭제 후 미사용"}</Badge>;
  const names = usedBy.length ? ` · ${nameList(blockers, 2)}` : "";
  return <Badge tone={blockers.some((name) => running.has(name)) ? "warn" : "muted"}>사용 중{names}</Badge>;
}

/**
 * Docker 정리(컨테이너 · 이미지 · 볼륨 삭제). 서버에 SSH로 접속해 목록을 읽고, 고른 것만 지웁니다.
 * - 처음에는 아무것도 골라져 있지 않습니다. "정리 후보 선택"(중지된 컨테이너 · 쓰지 않는 이미지 · 쓰지 않는 볼륨)으로 한 번에 고를 수 있습니다.
 * - 실행 중인 컨테이너를 지우거나 볼륨(데이터)을 지울 때는 "삭제"를 직접 입력해야 실행됩니다. 이미지와 볼륨은 강제로 지우지 않습니다(Docker가 거절).
 */
export function DockerCleanup({ serverId, serverName, login, initialSelect, onClose, onChanged }: DockerCleanupProps) {
  const [inventory, setInventory] = useState<CleanupInventory | null>(null);
  const [loadError, setLoadError] = useState("");
  const [loading, setLoading] = useState(true);
  const [tab, setTab] = useState<CleanupKind>(initialSelect?.kind ?? "container");
  const [selection, setSelection] = useState<CleanupSelection>(emptySelection);
  const [stage, setStage] = useState<Stage>("select");
  const [typed, setTyped] = useState("");
  const [withVolumes, setWithVolumes] = useState(false);
  const [results, setResults] = useState<Done[]>([]);
  const [runError, setRunError] = useState("");
  const initial = useRef(initialSelect);
  // 화면이 닫힌 뒤 늦게 도착한 응답은 버립니다. StrictMode는 효과를 한 번 정리했다가 다시 실행하므로 true로 되돌려야 합니다.
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const load = useCallback(async () => {
    setLoading(true); setLoadError("");
    try {
      const next = await fetchCleanupInventory(serverId);
      if (!alive.current) return;
      setInventory(next);
      // 처음 열 때 지정한 항목은 한 번만 미리 고릅니다. (갱신 함수는 StrictMode에서 두 번 불리므로 ref는 밖에서 읽고 비웁니다.)
      const first = initial.current;
      initial.current = undefined;
      const preset = first?.kind === "container" ? next.containers.find((item) => item.id.startsWith(first.id) || first.id.startsWith(item.id) || (!!first.name && item.name === first.name)) : undefined;
      // 없어진 항목은 선택에서 뺍니다.
      setSelection((current) => {
        const kept: CleanupSelection = {
          container: new Set(next.containers.filter((item) => current.container.has(item.id)).map((item) => item.id)),
          image: new Set(next.images.filter((item) => current.image.has(item.id)).map((item) => item.id)),
          volume: new Set(next.volumes.filter((item) => current.volume.has(item.name)).map((item) => item.name)),
        };
        if (preset) kept.container.add(preset.id);
        return pruneSelection(next, kept);
      });
    } catch (cause) { if (alive.current) { setInventory(null); setLoadError(cause instanceof Error ? cause.message : "서버의 Docker 목록을 가져오지 못했습니다."); } }
    finally { if (alive.current) setLoading(false); }
  }, [serverId]);
  useEffect(() => { void load(); }, [load]);

  const busy = stage === "running";
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || busy) return;
      event.preventDefault();
      if (stage === "confirm") { setStage("select"); setTyped(""); } else onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, stage, onClose]);

  const plan = useMemo(() => inventory ? buildPlan(inventory, selection) : null, [inventory, selection]);
  const total = selectionCount(selection);
  const runningNames = useMemo(() => new Set((inventory?.containers ?? []).filter((item) => item.running).map((item) => item.name)), [inventory]);
  // 지우려고 고른 컨테이너. 이 컨테이너만 쓰는 이미지 · 볼륨은 함께 지울 수 있고, 다른 컨테이너가 쓰는 것은 고를 수 없습니다.
  const removing = useMemo(() => inventory ? removingNames(inventory, selection) : new Set<string>(), [inventory, selection]);

  // 컨테이너 선택을 바꾸면 그 때문에 지울 수 없게 된 이미지 · 볼륨은 선택에서 빠집니다.
  const change = (update: (current: CleanupSelection) => CleanupSelection) => setSelection((current) => { const next = update(current); return inventory ? pruneSelection(inventory, next) : next; });
  const toggle = (kind: CleanupKind, id: string) => change((current) => {
    const next = new Set(current[kind]);
    if (next.has(id)) next.delete(id); else next.add(id);
    return { ...current, [kind]: next };
  });
  const suggested = inventory ? suggestedIds(inventory, tab, selection) : [];
  const allSuggestedChosen = suggested.every((id) => selection[tab].has(id));
  const chooseSuggested = () => change((current) => ({ ...current, [tab]: new Set([...current[tab], ...(inventory ? suggestedIds(inventory, tab, current) : [])]) }));
  const clearTab = () => change((current) => ({ ...current, [tab]: new Set<string>() }));

  const counts = { container: inventory?.containers.length ?? 0, image: inventory?.images.length ?? 0, volume: inventory?.volumes.length ?? 0 };
  const tabs = (["container", "image", "volume"] as CleanupKind[]).map((kind) => ({ value: kind, label: KIND_NAME[kind] }));

  const askConfirm = () => { setTyped(""); setRunError(""); setStage("confirm"); };

  const run = async () => {
    if (!inventory || !plan) return;
    setStage("running"); setRunError("");
    const done: Done[] = [];
    const record = (kind: CleanupKind, names: Map<string, string>, outcomes: RemoveOutcome[]) => outcomes.forEach((outcome) => done.push({ kind, name: names.get(outcome.id) ?? outcome.id, outcome }));
    try {
      // 컨테이너 → 이미지 → 볼륨 순서로 지웁니다(컨테이너를 지우면 그 이미지 · 볼륨도 쓰는 곳이 없어집니다).
      const stopped = plan.containers.filter((item) => !item.running);
      if (stopped.length) record("container", new Map(stopped.map((item) => [item.id, item.name])), await removeCleanupItems(serverId, "container", stopped.map((item) => item.id), { withVolumes }));
      if (plan.runningContainers.length) record("container", new Map(plan.runningContainers.map((item) => [item.id, item.name])), await removeCleanupItems(serverId, "container", plan.runningContainers.map((item) => item.id), { force: true, withVolumes }));
      if (plan.images.length) record("image", new Map(plan.images.map((item) => [item.id, imageName(item)])), await removeCleanupItems(serverId, "image", plan.images.map((item) => item.id)));
      if (plan.volumes.length) record("volume", new Map(plan.volumes.map((item) => [item.name, item.name])), await removeCleanupItems(serverId, "volume", plan.volumes.map((item) => item.name)));
    } catch (cause) { setRunError(cause instanceof Error ? cause.message : "지우지 못했습니다."); }
    if (!alive.current) return;
    setResults(done);
    setStage("done");
    setSelection(emptySelection());
    const removed = done.filter((item) => item.outcome.ok).map((item) => ({ kind: item.kind, id: item.outcome.id, name: item.name }));
    if (removed.length) onChanged?.(removed);
    void load();
  };

  const okCount = results.filter((item) => item.outcome.ok).length;
  const failures = results.filter((item) => !item.outcome.ok);

  // ── 확인 대화상자 ───────────────────────────────────────────────────────
  const confirmDialog = stage === "confirm" && plan && <div className="alert-backdrop cleanup-confirm-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && setStage("select")}>
    <div className="alert-dialog cleanup-confirm" role="alertdialog" aria-modal="true" aria-labelledby="cleanup-confirm-title" aria-describedby="cleanup-confirm-body">
      <div className="alert-icon" aria-hidden="true"><Icon name="trash" size={28}/></div>
      <div id="cleanup-confirm-title" className="alert-title">
        {[plan.containers.length && `컨테이너 ${plan.containers.length}개`, plan.images.length && `이미지 ${plan.images.length}개`, plan.volumes.length && `볼륨 ${plan.volumes.length}개`].filter(Boolean).join(" · ")}를 삭제할까요?
      </div>
      <div id="cleanup-confirm-body" className="alert-body cleanup-confirm-body">
        {plan.containers.length > 0 && <p><strong className="cleanup-kind">컨테이너</strong>{nameList(plan.containers.map((item) => item.name))}</p>}
        {plan.images.length > 0 && <p><strong className="cleanup-kind">이미지</strong>{nameList(plan.images.map((item) => imageName(item)))}</p>}
        {plan.volumes.length > 0 && <p><strong className="cleanup-kind">볼륨</strong>{nameList(plan.volumes.map((item) => item.name.length > 20 ? `${item.name.slice(0, 12)}…` : item.name))}</p>}
        {plan.runningContainers.length > 0 && <p className="is-warn">실행 중인 컨테이너 {plan.runningContainers.length}개({nameList(plan.runningContainers.map((item) => item.name), 3)})는 강제로 멈춘 뒤 지웁니다. 이 컨테이너가 제공하는 서비스가 중단됩니다.</p>}
        {plan.volumes.length > 0 && <p className="is-warn">볼륨 안의 데이터는 복구할 수 없습니다.</p>}
        {plan.containers.length > 0 && <label className="cleanup-check"><input type="checkbox" checked={withVolumes} onChange={(event) => setWithVolumes(event.target.checked)}/>컨테이너에 딸린 익명 볼륨도 함께 삭제</label>}
        {plan.reclaimBytes > 0 && <p>확보되는 공간: 최대 약 {formatBytes(plan.reclaimBytes)} <span className="cleanup-note">(여러 이미지가 함께 쓰는 층은 겹쳐 계산됩니다)</span></p>}
      </div>
      {plan.needsTyping && <label className="alert-confirm">
        <span>계속하려면 <strong>{CONFIRM_WORD}</strong>를 입력하세요</span>
        <input value={typed} onChange={(event) => setTyped(event.target.value)} placeholder={CONFIRM_WORD} autoComplete="off" spellCheck={false} aria-label={`${CONFIRM_WORD} 입력`} autoFocus/>
      </label>}
      <div className="alert-command">{login} · docker {[plan.containers.length && (plan.runningContainers.length ? "rm -f" : "rm"), plan.images.length && "rmi", plan.volumes.length && "volume rm"].filter(Boolean).join(" / ")}</div>
      <div className="alert-actions">
        <button className="alert-btn is-primary" autoFocus={!plan.needsTyping} onClick={() => { setStage("select"); setTyped(""); }}>취소</button>
        <button className="alert-btn is-danger" disabled={plan.needsTyping && !confirmReady(typed)} onClick={() => void run()}>삭제</button>
      </div>
    </div>
  </div>;

  const list = () => {
    if (!inventory) return null;
    if (tab === "container") return inventory.containers.length === 0
      ? <div className="cleanup-empty">컨테이너가 없습니다.</div>
      : inventory.containers.map((item) => <Row key={item.id} checked={selection.container.has(item.id)} onToggle={() => toggle("container", item.id)}
          label={`${item.name} 선택`} title={item.name} sub={`${item.image} · ${item.status}`}
          badges={<Badge tone={item.running ? "warn" : "muted"}>{stateLabel(item.state)}</Badge>}/>);
    if (tab === "image") return inventory.images.length === 0
      ? <div className="cleanup-empty">이미지가 없습니다.</div>
      : inventory.images.map((item) => {
        const blockers = imageBlockers(item, removing);
        return <Row key={item.id} checked={selection.image.has(item.id)} disabled={blockers.length > 0} onToggle={() => toggle("image", item.id)}
          label={`${imageName(item)} 선택`} title={imageName(item)} sub={`${item.shortId} · ${item.created}`}
          hint={blockers.length ? `쓰는 컨테이너: ${nameList(blockers, 4)}. 그 컨테이너를 함께 선택하면 이 이미지도 지울 수 있습니다.` : undefined}
          badges={usageBadge({ blockers, usedBy: item.usedBy, running: runningNames, unusedLabel: item.dangling ? "이름 없음 · 미사용" : "미사용" })}
          size={item.size}/>;
      });
    return inventory.volumes.length === 0
      ? <div className="cleanup-empty">볼륨이 없습니다.</div>
      : inventory.volumes.map((item) => {
        const blockers = volumeBlockers(item, removing);
        return <Row key={item.name} checked={selection.volume.has(item.name)} disabled={blockers.length > 0} onToggle={() => toggle("volume", item.name)}
          label={`${item.name} 선택`} title={item.anonymous ? `${item.name.slice(0, 12)}… (익명 볼륨)` : item.name} sub={item.driver}
          hint={blockers.length ? (item.usedBy.length ? `쓰는 컨테이너: ${nameList(blockers, 4)}. 그 컨테이너를 함께 선택하면 이 볼륨도 지울 수 있습니다.` : "컨테이너가 쓰는 볼륨입니다. 그 컨테이너를 먼저 지워야 합니다.") : undefined}
          badges={usageBadge({ blockers, usedBy: item.usedBy, running: runningNames, unusedLabel: "미사용", unused: item.unused })} size={item.size ?? (inventory.sizesKnown ? "—" : "")}/>;
      });
  };

  return <div className="sheet-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && !busy && stage !== "confirm" && onClose()}>
    <div className="sheet cleanup-sheet" role="dialog" aria-modal="true" aria-labelledby="cleanup-title">
      <div className="cleanup-head">
        <div className="sheet-head">
          <h1 id="cleanup-title">Docker 정리</h1>
          <p>{serverName} · {login} · SSH로 서버의 docker 명령을 실행합니다</p>
        </div>
        <button className="icon-btn" aria-label="목록 다시 불러오기" title="목록 다시 불러오기" disabled={loading || busy} onClick={() => void load()}><Icon name={loading ? "spinner" : "restart"} size={14} className={loading ? "spin" : undefined}/></button>
      </div>

      {stage === "done" && <div className={`cleanup-result ${failures.length || runError ? "has-failure" : ""}`} role="status" aria-live="polite">
        <strong>{runError ? "중간에 멈췄습니다" : failures.length ? `${okCount}개 삭제 · ${failures.length}개 실패` : `${okCount}개를 삭제했습니다`}</strong>
        {runError && <p>{runError}</p>}
        {failures.length > 0 && <ul>{failures.map((item) => <li key={`${item.kind}-${item.outcome.id}`}><span className="cleanup-fail-name">{KIND_NAME[item.kind]} {item.name}</span> {item.outcome.message}</li>)}</ul>}
        {!failures.length && !runError && results.length > 0 && <p>{nameList(results.map((item) => item.name), 6)}</p>}
        <button className="btn btn-sm" onClick={() => { setStage("select"); setResults([]); setRunError(""); }}>확인</button>
      </div>}

      {loadError ? <div className="cleanup-error" role="alert">
        <Icon name="warning" size={16}/><div><strong>서버의 Docker 목록을 가져오지 못했습니다</strong><p>{loadError}</p></div>
        <button className="btn btn-sm" onClick={() => void load()}>다시 시도</button>
      </div> : <>
        <Segmented label="정리할 대상" options={tabs} value={tab} onChange={(value) => setTab(value as CleanupKind)} dense trailing={(option) => {
          const kind = option.value as CleanupKind;
          return <>{" "}<span className="seg-count">{counts[kind]}</span>{selection[kind].size > 0 && <span className="cleanup-pick" aria-label={`${selection[kind].size}개 선택됨`}>{selection[kind].size}</span>}</>;
        }}/>
        <p className="cleanup-note">{TAB_NOTE[tab]}</p>
        <div className="cleanup-bar">
          <button className="btn btn-sm" disabled={!inventory || suggested.length === 0 || allSuggestedChosen || busy} onClick={chooseSuggested}>
            {tab === "container" ? "중지된 컨테이너 모두 선택" : tab === "image" ? "쓰지 않는 이미지 모두 선택" : "쓰지 않는 볼륨 모두 선택"}{inventory ? ` (${suggested.length})` : ""}
          </button>
          <button className="btn btn-sm" disabled={selection[tab].size === 0 || busy} onClick={clearTab}>선택 해제</button>
          <span className="grow"/>
          {tab === "image" && inventory && <span className="cleanup-total">이미지 합계 {formatBytes(inventory.images.reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0))}</span>}
          {tab === "volume" && inventory?.sizesKnown && <span className="cleanup-total">볼륨 합계 {formatBytes(inventory.volumes.reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0))}</span>}
        </div>
        <div className="cleanup-list" role="group" aria-label={`${KIND_NAME[tab]} 목록`} aria-busy={loading}>
          {loading && !inventory ? <div className="cleanup-empty"><Icon name="spinner" size={14} className="spin"/> 서버에 접속해 목록을 읽는 중…</div> : list()}
        </div>
      </>}

      <div className="sheet-actions cleanup-actions">
        <span className="cleanup-selected" aria-live="polite">{total > 0 && plan ? `선택 ${total}개${plan.reclaimBytes > 0 ? ` · 최대 약 ${formatBytes(plan.reclaimBytes)} 확보` : ""}` : "삭제할 항목을 고르세요"}</span>
        <span className="grow"/>
        <button type="button" className="btn" onClick={onClose} disabled={busy}>닫기</button>
        <button type="button" className="btn btn-danger" disabled={total === 0 || busy || !!loadError} onClick={askConfirm}>{busy ? "삭제하는 중…" : `선택 ${total}개 삭제…`}</button>
      </div>
      {busy && <div className="cleanup-busy" role="status" aria-live="polite"><Icon name="spinner" size={14} className="spin"/> 서버에서 삭제하는 중입니다… 창을 닫지 마세요.</div>}
    </div>
    {confirmDialog}
  </div>;
}
