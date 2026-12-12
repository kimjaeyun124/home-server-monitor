import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  actionNames,
  type Action,
  type Command,
  type CopyRecord,
  type Guest,
  type Inventory,
} from "../lib/proxmoxDemo";

export type DemoSelection = {
  action: Action;
  guest?: Guest;
  record?: CopyRecord;
  container?: string;
  node: string;
  session: string;
  revision: number;
};

export function ProxmoxDemoDialog({
  selection,
  nodes,
  busy,
  error,
  submit,
  close,
}: {
  selection: DemoSelection;
  nodes: Inventory["nodes"];
  busy: boolean;
  error: string;
  submit: (cmd: Command) => void;
  close: () => void;
}) {
  const { action, guest, record } = selection;
  const create = action === "create";
  const edit = create || action === "configure";
  const labelRequired = action === "snapshot" || action === "backup";
  const [name, setName] = useState(guest?.name ?? "");
  const [cores, setCores] = useState(String(guest?.cores ?? 2));
  const [memory, setMemory] = useState(String(guest?.memoryMiB ?? 2048));
  const [kind, setKind] = useState<Guest["kind"]>("VM");
  const [node, setNode] = useState(selection.node);
  const [label, setLabel] = useState("");
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  function apply(event: FormEvent) {
    event.preventDefault();
    submit({
      action,
      guestId: guest?.id,
      copyId: record?.id,
      container: selection.container,
      ...(create ? { node, kind } : {}),
      ...(edit ? { name: name.trim(), cores: Number(cores), memoryMiB: Number(memory) } : {}),
      ...(labelRequired ? { label: label.trim() } : {}),
    });
  }
  return (
    <dialog
      className="pve-dialog"
      ref={ref}
      aria-labelledby="pve-dialog-title"
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) close();
      }}
    >
      <form onSubmit={apply}>
        <h2 id="pve-dialog-title">{actionNames[action]}</h2>
        {guest && (
          <p className="pve-target">
            {guest.node} / {guest.kind} {guest.id} · {guest.name}
          </p>
        )}
        {selection.container && <p>이 게스트의 Docker 컨테이너 ‘{selection.container}’에만 적용합니다.</p>}
        {action === "restore" && (
          <p>백업 ‘{record?.label}’의 설정으로 같은 노드에 정지된 새 게스트를 만듭니다.</p>
        )}
        {action === "rollback" && (
          <p>이 게스트의 이름, vCPU, 메모리를 ‘{record?.label}’ 시점의 설정으로 되돌립니다.</p>
        )}
        {["start", "stop", "restart"].includes(action) && (
          <p>이 데모 게스트를 {actionNames[action]}할까요?</p>
        )}
        <fieldset disabled={busy}>
          {create && (
            <div className="pve-pair">
              <label>
                노드
                <select value={node} onChange={(e) => setNode(e.target.value)}>
                  {nodes.map((n) => (
                    <option key={n}>{n}</option>
                  ))}
                </select>
              </label>
              <label>
                유형
                <select value={kind} onChange={(e) => setKind(e.target.value as Guest["kind"])}>
                  <option>VM</option>
                  <option>LXC</option>
                </select>
              </label>
            </div>
          )}
          {edit && (
            <>
              <label>
                게스트 이름
                <input
                  autoFocus
                  required
                  maxLength={63}
                  value={name}
                  placeholder="ubuntu-lab"
                  onChange={(e) => setName(e.target.value)}
                />
              </label>
              <div className="pve-pair">
                <label>
                  vCPU
                  <input
                    type="number"
                    required
                    min={1}
                    max={32}
                    value={cores}
                    onChange={(e) => setCores(e.target.value)}
                  />
                </label>
                <label>
                  메모리 (MiB)
                  <input
                    type="number"
                    required
                    min={128}
                    max={65536}
                    value={memory}
                    onChange={(e) => setMemory(e.target.value)}
                  />
                </label>
              </div>
            </>
          )}
          {labelRequired && (
            <label>
              기록 이름
              <input
                required
                autoFocus
                maxLength={64}
                placeholder="업데이트 전"
                value={label}
                onChange={(e) => setLabel(e.target.value)}
              />
            </label>
          )}
        </fieldset>
        {error && (
          <p className="pve-error" role="alert">
            {error}
          </p>
        )}
        <div className="pve-actions">
          <button
            className="btn"
            type="button"
            onClick={close}
            disabled={busy}
            autoFocus={!edit && !labelRequired}
          >
            취소
          </button>
          <button className="btn btn-primary" type="submit" disabled={busy}>
            {busy ? "처리 중…" : actionNames[action]}
          </button>
        </div>
      </form>
    </dialog>
  );
}
