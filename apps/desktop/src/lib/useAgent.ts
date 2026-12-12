import { useEffect, useMemo, useRef, useState } from "react";
import { createAgentWebSocket, getHistory, getSnapshot, getWebSocketTicket } from "../api";
import { readServerCredential } from "../native";
import type { AgentSnapshot, ConnectionState, HistoryPoint, ServerProfile } from "../types";

export interface AgentView {
  state: ConnectionState;
  snapshot: AgentSnapshot | null;
  /** 에이전트 기록 + 마지막 기록 이후에 받은 실시간 표본 */
  points: HistoryPoint[];
  error: string | null;
  /** 마지막으로 화면에 반영한 데이터를 받은 시각(ms) */
  lastReceivedAt: number | null;
  /** 다음 재연결 시도 시각(ms). 연결 중이면 null */
  retryAt: number | null;
}

const LIVE_LIMIT = 900;

function livePoint(snapshot: AgentSnapshot): HistoryPoint {
  const networks = snapshot.system.networks;
  const receive = networks.reduce((sum, item) => sum + (item.receiveBytesPerSecond ?? 0), 0);
  const send = networks.reduce((sum, item) => sum + (item.sendBytesPerSecond ?? 0), 0);
  const hasRate = networks.some((item) => item.receiveBytesPerSecond != null);
  return {
    timestamp: snapshot.collectedAt,
    cpuPercent: snapshot.system.cpu.usagePercent,
    memoryPercent: snapshot.system.memory.usagePercent,
    temperatureCelsius: snapshot.system.cpu.temperatureCelsius,
    networkReceiveBytesPerSecond: hasRate ? receive : null,
    networkSendBytesPerSecond: hasRate ? send : null,
  };
}

/** 서버 한 대에 연결해 스냅샷·기록·실시간 표본을 모읍니다. 재시도 간격은 2→4→8→16→30초. */
export function useAgent(profile: ServerProfile | null, refreshIntervalSeconds: number, retryNonce: number, historyRange: string, paused: boolean): AgentView {
  const [state, setState] = useState<ConnectionState>("idle");
  const [snapshot, setSnapshot] = useState<AgentSnapshot | null>(null);
  const [history, setHistory] = useState<HistoryPoint[]>([]);
  const [live, setLive] = useState<HistoryPoint[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [lastReceivedAt, setLastReceivedAt] = useState<number | null>(null);
  const [retryAt, setRetryAt] = useState<number | null>(null);
  const pausedRef = useRef(paused);
  const rangeRef = useRef(historyRange);
  const refreshHistoryRef = useRef<(() => Promise<void>) | null>(null);
  const liveRef = useRef<HistoryPoint[]>([]);
  const lastProfileIdRef = useRef<string | null>(null);
  pausedRef.current = paused;
  rangeRef.current = historyRange;

  useEffect(() => {
    if (lastProfileIdRef.current !== (profile?.id ?? null)) {
      liveRef.current = [];
      setLive([]); setHistory([]); setSnapshot(null); setLastReceivedAt(null); setRetryAt(null); setError(null);
      // 서버를 바꾸면 이전 서버의 상태를 이어받지 않고 처음 연결하는 것으로 시작합니다.
      setState(profile ? "connecting" : "idle");
      lastProfileIdRef.current = profile?.id ?? null;
    }
    if (!profile) {
      setState("idle"); setSnapshot(null); setHistory([]); setLive([]); liveRef.current = []; setError(null); setRetryAt(null); setLastReceivedAt(null);
      return;
    }
    const controller = new AbortController();
    const { signal } = controller;
    let socket: WebSocket | null = null;
    let retryTimer = 0;
    let historyTimer = 0;
    let retryCount = 0;
    let token = "";
    let lastUiUpdate = 0;

    const acceptSnapshot = (next: AgentSnapshot) => {
      if (signal.aborted) return;
      lastUiUpdate = performance.now();
      setSnapshot(next);
      setLastReceivedAt(Date.now());
      const samples = liveRef.current.slice(1 - LIVE_LIMIT);
      samples.push(livePoint(next));
      liveRef.current = samples;
      setLive(samples);
      setError(null); setRetryAt(null); setState("connected");
    };
    const refreshHistory = async () => {
      if (!token || signal.aborted) return;
      try {
        const response = await getHistory(profile, token, rangeRef.current, signal);
        if (signal.aborted || pausedRef.current) return;
        setHistory(response.points);
        const lastTime = response.points.length ? Date.parse(response.points[response.points.length - 1].timestamp) : 0;
        liveRef.current = liveRef.current.filter((point) => Date.parse(point.timestamp) > lastTime);
        setLive(liveRef.current);
      } catch { /* 기록을 못 받아도 실시간 값은 계속 보여줍니다. */ }
    };
    const scheduleReconnect = () => {
      if (signal.aborted) return;
      retryCount += 1;
      // 1회 실패는 일시 지연으로 보고 상태를 바꾸지 않습니다. 2회 연속 stale, 3회 연속 disconnected.
      if (retryCount >= 3) setState("disconnected");
      else if (retryCount === 2) setState((current) => current === "connecting" ? current : "stale");
      const delay = Math.min(30_000, 2_000 * 2 ** Math.min(retryCount - 1, 4));
      setRetryAt(Date.now() + delay);
      retryTimer = window.setTimeout(connect, delay);
    };
    const connect = async () => {
      if (signal.aborted) return;
      setRetryAt(null);
      setState((current) => current === "connected" || current === "stale" || current === "disconnected" ? current : "connecting");
      try {
        if (!token) token = await readServerCredential(profile.id);
        // 키체인과 이미 완료된 응답은 취소할 수 없으므로 다음 작업을 시작하기 전에 확인합니다.
        if (signal.aborted) return;
        const initial = await getSnapshot(profile, token, signal);
        if (signal.aborted) return;
        acceptSnapshot(initial);
        await refreshHistory();
        if (signal.aborted) return;
        window.clearInterval(historyTimer);
        historyTimer = window.setInterval(() => { void refreshHistory(); }, 10_000);
        const ticket = await getWebSocketTicket(profile, token, signal);
        if (signal.aborted) return;
        socket = createAgentWebSocket(profile, ticket);
        socket.onopen = () => { if (signal.aborted) return; retryCount = 0; setState("connected"); setError(null); setRetryAt(null); };
        socket.onmessage = (event) => {
          // 서버가 UI보다 자주 보낼 때 버릴 스냅샷은 JSON 객체로 만들지 않습니다.
          if (signal.aborted || pausedRef.current || performance.now() - lastUiUpdate < refreshIntervalSeconds * 1000) return;
          try {
            const message = JSON.parse(String(event.data)) as { type?: string; data?: AgentSnapshot } | AgentSnapshot;
            const data = "data" in message && message.data ? message.data : message as AgentSnapshot;
            if (data.system && data.docker) acceptSnapshot(data);
          } catch { setError("서버에서 읽을 수 없는 실시간 데이터를 받았습니다."); }
        };
        socket.onerror = () => { if (!signal.aborted) setError("실시간 연결이 끊겼습니다. 다시 연결을 시도합니다."); };
        socket.onclose = () => scheduleReconnect();
      } catch (cause) {
        if (signal.aborted) return;
        setError(cause instanceof Error ? cause.message : "서버에 연결할 수 없습니다.");
        scheduleReconnect();
      }
    };
    refreshHistoryRef.current = refreshHistory;
    void connect();
    return () => {
      controller.abort();
      refreshHistoryRef.current = null;
      window.clearTimeout(retryTimer);
      window.clearInterval(historyTimer);
      socket?.close();
    };
  }, [profile?.id, profile?.baseUrl, refreshIntervalSeconds, retryNonce]);

  // 기록 범위만 바뀔 때는 연결을 다시 맺지 않고 기록만 다시 받습니다.
  useEffect(() => { void refreshHistoryRef.current?.(); }, [historyRange]);

  const points = useMemo(() => {
    if (!live.length) return history;
    if (!history.length) return live;
    const lastHistory = Date.parse(history[history.length - 1].timestamp);
    const merged = history.slice();
    for (const point of live) if (Date.parse(point.timestamp) > lastHistory) merged.push(point);
    return merged;
  }, [history, live]);
  return { state, snapshot, points, error, lastReceivedAt, retryAt };
}
