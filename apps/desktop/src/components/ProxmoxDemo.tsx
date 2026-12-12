import { Fragment, useEffect, useRef, useState } from "react";
import {
  actionNames,
  demoRequest,
  type Action,
  type Command,
  type CopyRecord,
  type Guest,
  type Inventory,
} from "../lib/proxmoxDemo";
import { Icon } from "./Icons";
import { ProxmoxDemoDialog, type DemoSelection } from "./ProxmoxDemoDialog";
import "../styles/proxmox-demo.css";

const allNodes = "";
const when = (value: string) =>
  new Date(value).toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit" });

export function ProxmoxDemo() {
  const [data, setData] = useState<Inventory | null>(null);
  const [node, setNode] = useState(allNodes);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [selection, setSelection] = useState<DemoSelection | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [dialogError, setDialogError] = useState("");
  const pending = useRef<AbortController | null>(null);
  async function request(change?: Command & Pick<Inventory, "session" | "revision">) {
    if (pending.current) return;
    const controller = new AbortController();
    pending.current = controller;
    setBusy(true);
    setDialogError("");
    const timeout = window.setTimeout(() => controller.abort(), 6000);
    try {
      const inventory = await demoRequest(controller.signal, change);
      if (pending.current !== controller) return;
      setData(inventory);
      setError("");
      setSelection(null);
      if (change?.action === "create" || change?.action === "restore") {
        const newest = inventory.guests[inventory.guests.length - 1];
        setNode(newest.node);
        setSelectedId(newest.id);
      }
    } catch (cause) {
      if (pending.current !== controller) return;
      const message = cause instanceof Error ? cause.message : "데모 서버에 연결할 수 없습니다.";
      if (change) setDialogError(message);
      else setError(message);
    } finally {
      window.clearTimeout(timeout);
      if (pending.current === controller) {
        pending.current = null;
        setBusy(false);
      }
    }
  }
  useEffect(() => {
    void request();
    return () => {
      const active = pending.current;
      pending.current = null;
      active?.abort();
    };
  }, []);
  const guests = data?.guests.filter((g) => !node || g.node === node) ?? [];
  const guest = guests.find((g) => g.id === selectedId) ?? guests[0];
  const copies =
    data?.copies
      .filter((c) => c.guestId === guest?.id)
      .slice()
      .reverse() ?? [];
  const unavailable = busy || !!error;
  function review(action: Action, target?: Guest, record?: CopyRecord, container?: string) {
    if (!data || unavailable) return;
    setDialogError("");
    setSelection({
      action,
      guest: target,
      record,
      container,
      node: node || data.nodes[0],
      session: data.session,
      revision: data.revision,
    });
  }
  function editNode(name: string) {
    const settings = data?.infrastructure?.[name];
    if (!data || !settings || unavailable) return;
    setDialogError("");
    setSelection({ action: "node-config", node: name, settings, session: data.session, revision: data.revision });
  }
  function actionButton(action: Action, disabled = false) {
    return (
      <button className="btn" disabled={unavailable || disabled} onClick={() => review(action, guest)}>
        {actionNames[action]}
      </button>
    );
  }
  return (
    <section className="pve-demo" aria-label="Proxmox 데모">
      <header className="pve-head">
        <div>
          <h1>Proxmox 데모</h1>
          <p>로컬 실습 환경 · 서버를 다시 시작하면 변경 사항이 초기화됩니다.</p>
        </div>
        <button className="btn" disabled={busy} onClick={() => void request()}>
          {busy ? "확인 중…" : error ? "다시 연결" : "새로고침"}
        </button>
      </header>
      {error && (
        <p role="alert" className="pve-error">
          {error}
        </p>
      )}
      {!data && !error && (
        <div className="skeleton" role="status" aria-label="데모 환경 불러오는 중">
          <i />
          <i />
          <i />
        </div>
      )}
      {data && (
        <>
          <div className="pve-bar">
            <label>
              노드{" "}
              <select
                value={node}
                onChange={(e) => {
                  setNode(e.target.value);
                  setSelectedId(null);
                }}
              >
                <option value="">전체 노드</option>
                {data.nodes.map((n) => (
                  <option key={n}>{n}</option>
                ))}
              </select>
            </label>
            <button className="btn btn-primary" onClick={() => review("create")} disabled={unavailable}>
              <Icon name="plus" size={13} /> VM·LXC 만들기
            </button>
          </div>
          {data.infrastructure ? (
            <section className="pve-nodes" aria-label="노드 설정">
              {data.nodes.filter((name) => !node || node === name).map((name) => {
                const info = data.infrastructure?.[name];
                if (!info) return null;
                return (
                  <article key={name} className="pve-card">
                    <div className="pve-section-title">
                      <h2>{name}</h2>
                      <button className="btn btn-sm" disabled={unavailable} aria-label={`${name} 노드 편집`} onClick={() => editNode(name)}>
                        노드 편집
                      </button>
                    </div>
                    <dl className="pve-node-info">
                      <dt>네트워크</dt><dd>{info.bridge} · {info.address}</dd>
                      <dt>방화벽</dt><dd>{info.firewall ? `사용 중 · ${info.inputPolicy}` : "사용 안 함"}</dd>
                      <dt>스토리지</dt><dd>{info.storage} · {info.usedGiB} / {info.capacityGiB} GiB</dd>
                    </dl>
                  </article>
                );
              })}
            </section>
          ) : <p>노드 편집과 Docker 목록을 보려면 데모 서버를 최신 버전으로 다시 시작하세요.</p>}
          <div className="pve-grid">
            <section className="pve-card">
              <div className="pve-section-title">
                <h2>게스트</h2>
                <span>{guests.length}대</span>
              </div>
              <div className="pve-list">
                {guests.map((g) => (
                  <Fragment key={g.id}>
                    <button
                      className={guest?.id === g.id ? "is-current" : ""}
                      aria-pressed={guest?.id === g.id}
                      onClick={() => setSelectedId(g.id)}
                    >
                      <Icon name={g.kind === "VM" ? "tab-server" : "cube"} size={17} />
                      <span>
                        <strong>{g.name}</strong>
                        <small>
                          {g.kind} {g.id} · {g.node}
                        </small>
                      </span>
                      <span className={g.running ? "pve-running" : "pve-stopped"}>
                        {g.running ? "실행 중" : "정지"}
                      </span>
                    </button>
                    {!!g.containers?.length && (
                      <details className="pve-docker">
                        <summary>
                          <Icon name="chevron-right" />
                          <Icon name="cube" size={14} />
                          Docker
                          <span>{g.running ? `${g.containers.filter((item) => item.running).length}/${g.containers.length} 실행 중` : "VM 정지"}</span>
                        </summary>
                        {g.containers.map((item) => (
                          <div className="pve-container" key={item.name}>
                            <div>
                              <strong>{item.name}</strong>
                              <small title={item.image}>{item.image}</small>
                            </div>
                            {g.running && (
                              <div className="pve-actions">
                                <span className={item.running ? "pve-running" : "pve-stopped"}>{item.running ? "실행 중" : "정지"}</span>
                                {(item.running ? (["container-restart", "container-stop"] as const) : (["container-start"] as const)).map((action) => (
                                  <button key={action} className="btn btn-sm" disabled={unavailable}
                                    aria-label={`${item.name} ${actionNames[action]}`}
                                    onClick={() => review(action, g, undefined, item.name)}>
                                    {actionNames[action].replace("컨테이너 ", "")}
                                  </button>
                                ))}
                              </div>
                            )}
                          </div>
                        ))}
                      </details>
                    )}
                  </Fragment>
                ))}
              </div>
            </section>
            {guest && (
              <section className="pve-card">
                <div className="pve-section-title">
                  <h2>{guest.name}</h2>
                  <span>
                    {guest.kind} {guest.id}
                  </span>
                </div>
                <dl className="pve-spec">
                  <div>
                    <dt>노드</dt>
                    <dd>{guest.node}</dd>
                  </div>
                  <div>
                    <dt>vCPU</dt>
                    <dd>{guest.cores}개</dd>
                  </div>
                  <div>
                    <dt>메모리</dt>
                    <dd>{guest.memoryMiB.toLocaleString()} MiB</dd>
                  </div>
                </dl>
                <div className="pve-actions">
                  {guest.running ? (
                    <>
                      {actionButton("stop")}
                      {actionButton("restart")}
                    </>
                  ) : (
                    <>
                      {actionButton("start")}
                      {actionButton("configure")}
                    </>
                  )}
                </div>
                {(["snapshot", "backup"] as const).map((kind) => {
                  const records = copies.filter((c) => c.kind === kind);
                  const title = kind === "snapshot" ? "스냅샷" : "백업";
                  return (
                    <div className="pve-records" key={kind}>
                      <div className="pve-section-title">
                        <h3>{title}</h3>
                        {actionButton(kind)}
                      </div>
                      {!records.length && <p>저장된 {title}이 없습니다.</p>}
                      {records.map((c) => (
                        <div className="pve-record" key={c.id}>
                          <span>
                            <strong>{c.label}</strong>
                            <small>
                              {when(c.created)} · {c.cores} vCPU · {c.memoryMiB.toLocaleString()} MiB
                            </small>
                          </span>
                          <button
                            className="btn"
                            disabled={unavailable || (kind === "snapshot" && guest.running)}
                            onClick={() => review(kind === "snapshot" ? "rollback" : "restore", guest, c)}
                          >
                            {kind === "snapshot" ? "되돌리기" : "새 게스트로 복원"}
                          </button>
                        </div>
                      ))}
                      {kind === "snapshot" && records.length > 0 && guest.running && (
                        <p>되돌리려면 게스트를 먼저 중지하세요.</p>
                      )}
                    </div>
                  );
                })}
              </section>
            )}
          </div>
          <section className="pve-card">
            <div className="pve-section-title">
              <h2>최근 작업</h2>
              <span>{data.tasks.length}건</span>
            </div>
            {!data.tasks.length ? (
              <p>완료된 작업이 없습니다.</p>
            ) : (
              <ol className="pve-history" aria-label="최근 작업" tabIndex={0}>
                {data.tasks.map((t, i) => (
                  <li key={data.revision - i}>
                    <span>{t.text}</span>
                    <time dateTime={t.at}>{when(t.at)}</time>
                  </li>
                ))}
              </ol>
            )}
          </section>
        </>
      )}
      {selection && data && (
        <ProxmoxDemoDialog
          selection={selection}
          nodes={data.nodes}
          busy={busy}
          error={dialogError}
          close={() => {
            setSelection(null);
            if (dialogError) void request();
          }}
          submit={(cmd) => void request({ ...cmd, session: selection.session, revision: selection.revision })}
        />
      )}
    </section>
  );
}
