export type Resources = { name: string; cores: number; memoryMiB: number };
export type GuestContainer = { name: string; image: string; running: boolean };
export type Guest = Resources & { containers?: GuestContainer[]; id: number; node: string; kind: "VM" | "LXC"; running: boolean };
export type CopyRecord = Resources & {
  id: number;
  guestId: number;
  kind: "snapshot" | "backup";
  label: string;
  created: string;
};
export type NodeConfig = {
  bridge: string;
  address: string;
  gateway: string;
  firewall: boolean;
  inputPolicy: "DROP" | "ACCEPT" | "REJECT";
  storage: string;
  capacityGiB: number;
  usedGiB: number;
};
export type Inventory = {
  session: string;
  revision: number;
  nodes: string[];
  infrastructure?: Record<string, NodeConfig>;
  guests: Guest[];
  copies: CopyRecord[];
  tasks: { text: string; at: string }[];
};
export type Action =
  "node-config" | "container-start" | "container-stop" | "container-restart" |
  "create" | "configure" | "start" | "stop" | "restart" | "snapshot" | "rollback" | "backup" | "restore";
export type Command = Partial<Resources> & {
  action: Action;
  guestId?: number;
  node?: string;
  kind?: Guest["kind"];
  label?: string;
  copyId?: number;
  container?: string;
  settings?: NodeConfig;
};
export const actionNames: Record<Action, string> = {
  "node-config": "노드 설정 변경",
  "container-start": "컨테이너 시작",
  "container-stop": "컨테이너 중지",
  "container-restart": "컨테이너 재시작",
  create: "게스트 생성",
  configure: "설정 변경",
  start: "시작",
  stop: "중지",
  restart: "재시작",
  snapshot: "스냅샷 생성",
  rollback: "스냅샷 복원",
  backup: "백업 생성",
  restore: "새 게스트로 복원",
};

export async function demoRequest(
  signal: AbortSignal,
  change?: Command & Pick<Inventory, "session" | "revision">,
): Promise<Inventory> {
  let response: Response;
  try {
    response = await fetch("http://127.0.0.1:18787/demo/v1/proxmox", {
      method: change ? "POST" : "GET",
      signal,
      cache: "no-store",
      credentials: "omit",
      redirect: "error",
      ...(change ? { headers: { "Content-Type": "application/json" }, body: JSON.stringify(change) } : {}),
    });
  } catch {
    throw new Error("Mac에서 ‘Proxmox 데모 시작.command’를 실행한 뒤 다시 연결하세요.");
  }
  if (!response.ok)
    throw new Error((await response.text()).trim() || "데모 서버가 요청을 처리하지 못했습니다.");
  const data: Inventory = await response.json();
  if (
    typeof data.session !== "string" ||
    !Number.isSafeInteger(data.revision) ||
    !Array.isArray(data.nodes) ||
    !Array.isArray(data.guests) ||
    !Array.isArray(data.copies) ||
    !Array.isArray(data.tasks)
  ) {
    throw new Error("호환되는 Proxmox 데모 서버가 아닙니다.");
  }
  return data;
}
