import { useEffect, useMemo, useRef, useState } from "react";
import { getSnapshot } from "../api";
import { readServerCredential } from "../native";
import type { ServerProfile } from "../types";

export interface ServerPulse {
  status: "checking" | "online" | "offline";
  cpuPercent: number | null;
}

const POLL_MS = 15_000;
const TIMEOUT_MS = 4_000;

/** 선택하지 않은 서버도 사이드바에 상태 점과 CPU를 보여주기 위해 가볍게 확인합니다. */
export function useServerPulse(servers: ServerProfile[], activeId: string | null): Record<string, ServerPulse> {
  const [pulses, setPulses] = useState<Record<string, ServerPulse>>({});
  const tokens = useRef(new Map<string, string>());
  const key = useMemo(() => servers.filter((server) => server.id !== activeId).map((server) => `${server.id}@${server.baseUrl}`).join("|"), [servers, activeId]);

  useEffect(() => {
    const targets = servers.filter((server) => server.id !== activeId);
    setPulses((current) => Object.fromEntries(targets.map((server) => [server.id, current[server.id] ?? { status: "checking", cpuPercent: null }])));
    let disposed = false;
    const controllers = new Set<AbortController>();
    const check = async (server: ServerProfile) => {
      const controller = new AbortController();
      controllers.add(controller);
      const timeout = window.setTimeout(() => controller.abort(), TIMEOUT_MS);
      try {
        let token = tokens.current.get(server.id);
        if (!token) { token = await readServerCredential(server.id); tokens.current.set(server.id, token); }
        const snapshot = await getSnapshot(server, token, controller.signal);
        if (!disposed) setPulses((current) => ({ ...current, [server.id]: { status: "online", cpuPercent: snapshot.system.cpu.usagePercent } }));
      } catch {
        if (!disposed) setPulses((current) => ({ ...current, [server.id]: { status: "offline", cpuPercent: null } }));
      } finally {
        window.clearTimeout(timeout);
        controllers.delete(controller);
      }
    };
    for (const server of targets) void check(server);
    const timer = targets.length ? window.setInterval(() => { for (const server of targets) void check(server); }, POLL_MS) : 0;
    return () => { disposed = true; window.clearInterval(timer); controllers.forEach((controller) => controller.abort()); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return pulses;
}
