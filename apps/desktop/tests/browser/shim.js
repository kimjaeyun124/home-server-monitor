// Injected before the app boots. Fakes Tauri IPC, the agent REST API and its WebSocket so the
// populated UI can be rendered in a plain browser with the same sample data as the Claude Design canvas.
(() => {
  const M = Object.assign({ servers: 2, scenario: "live" }, window.__MOCK__ || {});
  if (M.slow) {
    // 화면 비교용: 시계를 거의 멈춰 그래프 X축이 스크린샷 사이에 밀리지 않게 합니다.
    const RealDate = Date; const base = RealDate.now(); const K = M.slow;
    const fake = () => base + (RealDate.now() - base) * K;
    function FakeDate(...args) { if (!new.target) return new RealDate(fake()).toString(); return args.length ? new RealDate(...args) : new RealDate(fake()); }
    FakeDate.prototype = RealDate.prototype; FakeDate.now = fake; FakeDate.parse = RealDate.parse; FakeDate.UTC = RealDate.UTC;
    window.Date = FakeDate;
  }
  const GiB = 1073741824, MiB = 1048576;
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const T0 = Date.now();
  let snapshotCalls = 0;

  function rng(seed) { let s = seed; return () => { s = (s * 16807) % 2147483647; return (s - 1) / 2147483646; }; }
  function series(seed, n, base, amp, spike, lo, hi, pull = 0.12, spikeMul = 3) {
    const r = rng(seed); let v = base; const out = [];
    for (let i = 0; i < n; i++) {
      v += (r() - 0.5) * amp; v += (base - v) * pull;
      if (spike && r() < spike) v += amp * spikeMul * r();
      out.push(Math.max(lo, Math.min(hi, v)));
    }
    return out;
  }
  const N = 90;
  const cpu = series(7, N, 20, 9, 0.05, 2, 96); cpu[N - 2] = (cpu[N - 2] + 23) / 2; cpu[N - 1] = 23;
  const temp = []; let tv = 52; cpu.forEach((c) => { tv += (44 + c * 0.45 - tv) * 0.18; temp.push(tv); });
  const mem = series(31, N, 9.8, 0.14, 0, 0, 16);
  const rx = series(53, N, 9, 7, 0.06, 0.2, 25);
  const tx = series(91, N, 1.4, 1.2, 0.03, 0.05, 25);
  const last = (a) => a[a.length - 1];

  const HOST_CORES = 8, HOST_MEM = 16 * GiB;
  // Same fixtures as Docker.dc.html. cpu is "% of host"; the agent reports docker-stats style (x cores).
  const FIX = [
    { id: "3f9a1c2e7b4d", name: "screenbridge-api", image: "screenbridge-api:latest", state: "running", status: "Up 2 days", cpu: 7.4, mem: 420, limit: 1024, rx: 2.4, tx: 1.2, rd: 12, wr: 3, up: 2 * 86400 + 14 * 3600 + 120, seed: 11, restarts: 0, created: "2026-10-09T04:12:00Z", ports: [{ hostIp: "0.0.0.0", hostPort: 8443, containerPort: 8443, protocol: "tcp" }] },
    { id: "a7e2b9f0c318", name: "postgres", image: "postgres:16", state: "running", status: "Up 12 days", cpu: 5.2, mem: 3277, limit: 4096, rx: 1.1, tx: 2.0, rd: 4.1, wr: 6.8, up: 12 * 86400 + 120, seed: 23, restarts: 0, created: "2026-09-29T10:03:00Z", ports: [{ hostIp: "127.0.0.1", hostPort: 5432, containerPort: 5432, protocol: "tcp" }] },
    { id: "8c41d07e2a95", name: "remotesleep-server", image: "remotesleep-server:latest", state: "running", status: "Up 2 days", cpu: 3.1, mem: 640, limit: 0, rx: 0.3, tx: 0.1, rd: 0.2, wr: 0.5, up: 2 * 86400 + 14 * 3600 + 60, seed: 37, restarts: 0, created: "2026-10-09T04:12:00Z", ports: [], net: "host" },
    { id: "5b3e8a7c0d16", name: "nginx", image: "nginx:alpine", state: "running", status: "Up 12 days", cpu: 1.6, mem: 96, limit: 0, rx: 3.1, tx: 5.6, rd: 0, wr: 0.1, up: 12 * 86400 + 60, seed: 41, restarts: 0, created: "2026-09-29T10:03:00Z", ports: [{ hostIp: "0.0.0.0", hostPort: 80, containerPort: 80, protocol: "tcp" }, { hostIp: "0.0.0.0", hostPort: 443, containerPort: 443, protocol: "tcp" }] },
    { id: "d20f6e4b91ac", name: "redis", image: "redis:7-alpine", state: "running", status: "Up 12 days", cpu: 0.9, mem: 720, limit: 1024, rx: 0.8, tx: 0.9, rd: 0, wr: 0.1, up: 12 * 86400 + 60, seed: 53, restarts: 0, created: "2026-09-29T10:03:00Z", ports: [{ hostIp: "", hostPort: 0, containerPort: 6379, protocol: "tcp" }] },
    { id: "0e9d4c2b7f53", name: "pihole", image: "pihole/pihole:latest", state: "running", status: "Up 12 days", cpu: 0.4, mem: 88, limit: 0, rx: 0.02, tx: 0.01, rd: 0, wr: 0.02, up: 12 * 86400 + 60, seed: 67, restarts: 0, created: "2026-09-29T09:58:00Z", ports: [{ hostIp: "0.0.0.0", hostPort: 53, containerPort: 53, protocol: "tcp" }, { hostIp: "0.0.0.0", hostPort: 53, containerPort: 53, protocol: "udp" }, { hostIp: "0.0.0.0", hostPort: 8080, containerPort: 80, protocol: "tcp" }, { hostIp: "", hostPort: 0, containerPort: 67, protocol: "udp" }] },
    { id: "c6a1f8e3d904", name: "vaultwarden", image: "vaultwarden/server:latest", state: "restarting", status: "Restarting (1) 12 seconds ago", restarts: 3, seed: 71, created: "2026-09-29T10:03:00Z", ports: [{ hostIp: "0.0.0.0", hostPort: 8081, containerPort: 80, protocol: "tcp" }] },
    { id: "91b7e0d5a2c8", name: "backup-cron", image: "alpine:3.20", state: "exited", status: "Exited (0) 40 minutes ago", exitCode: 0, restarts: 0, seed: 83, created: "2026-09-29T10:03:00Z", finishedAgo: 40 * 60, ports: [] },
  ];
  // 컨테이너가 많은 서버 · 중지된 컨테이너가 많은 서버
  for (let i = 0; i < (M.manyContainers || 0); i++) {
    const hex = (7000 + i * 37).toString(16).padStart(4, "0");
    FIX.push({ id: `5e1${hex}c0a${i % 10}${hex.slice(0, 2)}`.slice(0, 12).padEnd(12, "0"), name: `svc-${String(i + 1).padStart(2, "0")}`, image: `registry.local/svc-${i + 1}:latest`, state: "running", status: "Up 3 days", cpu: 0.2 + (i % 7) * 0.3, mem: 80 + (i % 9) * 40, limit: 0, rx: 0.05 + (i % 5) * 0.1, tx: 0.05 + (i % 4) * 0.1, rd: 0, wr: 0.05, up: 3 * 86400 + i * 60, seed: 200 + i, restarts: 0, created: "2026-10-08T04:12:00Z", ports: i % 3 === 0 ? [{ hostIp: "0.0.0.0", hostPort: 9000 + i, containerPort: 8080, protocol: "tcp" }] : [] });
  }
  for (let i = 0; i < (M.manyStopped || 0); i++) {
    const hex = (9000 + i * 53).toString(16).padStart(4, "0");
    FIX.push({ id: `9a0${hex}d1b${i % 10}`.slice(0, 12).padEnd(12, "0"), name: `old-job-${String(i + 1).padStart(2, "0")}`, image: `registry.local/job-${i + 1}:1.${i}`, state: "exited", status: `Exited (0) ${i + 2} days ago`, exitCode: 0, restarts: 0, seed: 300 + i, created: "2026-09-01T04:12:00Z", finishedAgo: (i + 2) * 86400, ports: [] });
  }
  if (M.healthy) {
    // 문제 컨테이너가 없는 서버
    Object.assign(FIX.find((c) => c.name === "vaultwarden"), { state: "running", status: "Up 12 days", cpu: 0.6, mem: 110, limit: 0, rx: 0.1, tx: 0.1, rd: 0, wr: 0.05, up: 12 * 86400, restarts: 0 });
    Object.assign(FIX.find((c) => c.name === "backup-cron"), { state: "running", status: "Up 3 hours", cpu: 0.2, mem: 20, limit: 0, rx: 0, tx: 0, rd: 0, wr: 0, up: 3 * 3600, restarts: 0 });
  }
  const dockerScenario = M.dockerScenario || (M.scenario === "partial" ? "unreachable" : "live");

  // ── 실제 서버처럼 갱신마다 달라지는 값(M.fuzz) ──
  const fuzzRng = rng(M.fuzzSeed || 4242);
  const kindOn = (k) => !window.__fuzzOnly || window.__fuzzOnly === k;
  const fuzzOn = () => (M.fuzz || 0) > 0 || window.__fuzz > 0;
  const fuzzP = (p) => fuzzOn() && fuzzRng() < p * ((window.__fuzz ?? M.fuzz) || 0);

  function snapshot(now) {
    snapshotCalls += 1;
    const el = (now - T0) / 1000;
    const partial = M.scenario === "partial";
    const containers = FIX.map((c) => {
      const run = c.state === "running";
      const base = {
        id: c.id, name: c.name, image: c.image, state: c.state, status: c.status,
        cpuPercent: null, memoryBytes: null, memoryLimitBytes: null,
        networkReceivedBytes: null, networkSentBytes: null, blockReadBytes: null, blockWriteBytes: null,
        startedAt: run ? new Date(now - c.up * 1000).toISOString() : null,
        ports: ((M.portsOverride && M.portsOverride[c.name]) ?? c.ports ?? []).map((p) => ({ ...p })), networkMode: c.net ?? "bridge",
        restartCount: c.restarts ?? 0, createdAt: c.created, exitCode: c.exitCode ?? null,
        finishedAt: c.finishedAgo ? new Date(now - c.finishedAgo * 1000).toISOString() : null, health: null,
      };
      if (!run) return base;
      return Object.assign(base, {
        cpuPercent: c.cpu * HOST_CORES, memoryBytes: Math.round(c.mem * MiB), memoryLimitBytes: c.limit ? c.limit * MiB : HOST_MEM,
        networkReceivedBytes: Math.round(5e9 + c.rx * MiB * el), networkSentBytes: Math.round(4e9 + c.tx * MiB * el),
        blockReadBytes: Math.round(9e9 + c.rd * MiB * el), blockWriteBytes: Math.round(7e9 + c.wr * MiB * el),
      });
    });
    if (M.control === "old") containers.forEach((c) => { delete c.ports; delete c.networkMode; });
    if (fuzzOn()) {
      containers.forEach((c) => {
        if (c.state !== "running") return;
        if (kindOn("stats") && fuzzP(0.12)) { c.cpuPercent = null; c.memoryBytes = null; c.memoryLimitBytes = null; c.networkReceivedBytes = null; c.networkSentBytes = null; c.blockReadBytes = null; c.blockWriteBytes = null; }
        else if (kindOn("cpu0") && fuzzP(0.04)) { c.cpuPercent = 0; }
        else if (kindOn("restart") && fuzzP(0.05)) { c.state = "restarting"; c.status = "Restarting (1) 1 second ago"; c.startedAt = null; }
        else if (kindOn("unhealthy") && fuzzP(0.05)) { c.health = "unhealthy"; }
      });
      if (kindOn("reorder") && fuzzP(0.1)) containers.reverse();
    }
    const dropControlFlag = (snap) => { if (M.control === "old" && snap.docker) delete snap.docker.controlEnabled; return snap; };
    const running = containers.filter((c) => c.state === "running");
    const mode = window.__dockerMode || dockerScenario;
    const dockerOk = mode === "live" || mode === "empty-ok";
    const list = mode === "empty-ok" ? [] : containers;
    return dropControlFlag({
      collectedAt: new Date(now).toISOString(),
      system: {
        hostname: "g10", operatingSystem: "Ubuntu 24.04 LTS", kernelVersion: "6.8.0", uptimeSeconds: 12 * 86400 + 5000,
        loadAverage: { oneMinute: 0.9, fiveMinutes: 0.8, fifteenMinutes: 0.7 },
        cpu: { model: "Intel N305", physicalCores: 8, logicalCores: HOST_CORES, usagePercent: kindOn("cpu") && fuzzP(0.1) ? null : 23, perCorePercent: [], frequencyMHz: 3400, temperatureCelsius: partial || (kindOn("temp") && fuzzP(0.15)) ? null : Math.round(last(temp)) },
        memory: { totalBytes: HOST_MEM, usedBytes: Math.round(last(mem) * GiB), availableBytes: Math.round((16 - last(mem) - 3.1) * GiB), usagePercent: last(mem) / 16 * 100, swapTotalBytes: 0, swapUsedBytes: 0, swapUsagePercent: 0 },
        networks: kindOn("net") && fuzzP(0.1) ? [] : [{ name: "enp3s0", isUp: true, receivedBytes: Math.round(8e11 + last(rx) * MiB * el), sentBytes: Math.round(2e11 + last(tx) * MiB * el), receiveBytesPerSecond: last(rx) * MiB, sendBytesPerSecond: last(tx) * MiB }],
        disks: [
          { device: "NVMe", mountpoint: "/", totalBytes: 1e12, usedBytes: 412e9, freeBytes: 588e9, usagePercent: 41.2, readBytesPerSecond: 0.4 * MiB, writeBytesPerSecond: 0.2 * MiB },
          { device: "SATA SSD", mountpoint: "/mnt/data", totalBytes: 2e12, usedBytes: 1.72e12, freeBytes: 280e9, usagePercent: 86, readBytesPerSecond: 0.1 * MiB, writeBytesPerSecond: 0.1 * MiB },
        ].filter((_, index) => !(index === 1 && kindOn("disk") && fuzzP(0.08))),
      },
      docker: dockerOk ? {
        available: true, error: null, controlEnabled: M.control !== false && M.control !== "old", totalContainers: list.length, runningContainers: list.filter((c) => c.state === "running").length,
        stoppedContainers: list.filter((c) => c.state === "exited").length,
        cpuPercent: running.reduce((s, c) => s + (c.cpuPercent || 0), 0), memoryBytes: running.reduce((s, c) => s + (c.memoryBytes || 0), 0), containers: list,
      } : { available: false, error: "Docker 엔진에 접근할 수 없습니다.", totalContainers: 0, runningContainers: 0, stoppedContainers: 0, cpuPercent: null, memoryBytes: null, containers: [] },
    });
  }

  const RANGE = { "5m": 300, "15m": 900, "1h": 3600, "6h": 21600, "24h": 86400, "7d": 604800 };
  function ts(range, i, n) {
    const span = RANGE[range] || 300; const now = Date.now();
    return new Date(now - span * 1000 * (n - 1 - i) / (n - 1)).toISOString();
  }
  function history(range) {
    return { points: cpu.map((_, i) => ({ timestamp: ts(range, i, N), cpuPercent: cpu[i], memoryPercent: mem[i] / 16 * 100, temperatureCelsius: M.scenario === "partial" ? null : temp[i], networkReceiveBytesPerSecond: rx[i] * MiB, networkSendBytesPerSecond: tx[i] * MiB })) };
  }
  function containerHistory(id, range) {
    const c = FIX.find((x) => x.id === id || x.name === id);
    if (!c || c.state !== "running" || M.history === "none") return { points: [] };
    const span = RANGE[range] || 300;
    const collected = M.collectedMinutes ? M.collectedMinutes * 60 : span;
    const cov = Math.min(1, collected / span);
    const n = N;
    const cpuA = series(c.seed, n, c.cpu * HOST_CORES, Math.max(0.3, c.cpu * HOST_CORES * 0.35), 0.04, 0, 800, 0.14, 2.5);
    const memA = series(c.seed + 1, n, c.mem, c.mem * 0.03, 0, 0, 1e6, 0.14);
    const rxA = series(c.seed + 2, n, c.rx, Math.max(0.05, c.rx * 0.8), 0.06, 0, 1e4, 0.14, 2.5);
    const txA = series(c.seed + 3, n, c.tx, Math.max(0.05, c.tx * 0.8), 0.06, 0, 1e4, 0.14, 2.5);
    const rdA = series(c.seed + 4, n, c.rd, Math.max(0.05, c.rd * 0.9), 0.05, 0, 1e4, 0.14, 2.5);
    const wrA = series(c.seed + 5, n, c.wr, Math.max(0.05, c.wr * 0.9), 0.05, 0, 1e4, 0.14, 2.5);
    const now = Date.now(); const stepS = (span * cov) / (n - 1);
    let rxC = 5e9, txC = 4e9, rdC = 9e9, wrC = 7e9;
    const points = [];
    for (let i = 0; i < n; i++) {
      const t = now - (n - 1 - i) * stepS * 1000;
      rxC += rxA[i] * MiB * stepS; txC += txA[i] * MiB * stepS; rdC += rdA[i] * MiB * stepS; wrC += wrA[i] * MiB * stepS;
      points.push({ timestamp: new Date(t).toISOString(), cpuPercent: cpuA[i], memoryBytes: Math.round(memA[i] * MiB), networkReceivedBytes: Math.round(rxC), networkSentBytes: Math.round(txC), blockReadBytes: Math.round(rdC), blockWriteBytes: Math.round(wrC) });
    }
    return { points };
  }

  const config = {
    servers: M.servers === 0 ? [] : [
      { id: "g10", name: "G10", baseUrl: "http://192.168.0.10:8787", tokenStored: true, ...(M.ssh || M.cleanupOn || M.consoleOn ? { sshUser: "kim" } : {}), ...(M.cleanupOn ? { dockerCleanup: true } : {}), ...(M.consoleOn ? { dockerConsole: true } : {}) },
      { id: "nas", name: "NAS", baseUrl: "http://192.168.0.20:8787", tokenStored: true },
    ].slice(0, M.servers),
    activeServerId: M.servers === 0 ? null : "g10",
    refreshIntervalSeconds: 2,
    alerts: { cpuPercent: 90, memoryPercent: 90, diskPercent: 90, enabled: true },
    menuBar: { enabled: true, notifyOnDisconnect: true },
    ...(M.config || {}),
  };

  // ── Tauri 이벤트 · 터미널 · 전원 모의 구현 ─────────────────────────────
  const callbacks = new Map(); let callbackId = 1;
  const listeners = []; let listenerId = 1;
  const fire = (event, payload) => listeners.filter((l) => l.event === event).forEach((l) => { const cb = callbacks.get(l.handlerId); if (cb) cb({ event, id: l.id, payload }); });
  window.__fireEvent = fire;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener(event, id) { const i = listeners.findIndex((l) => l.id === id); if (i >= 0) listeners.splice(i, 1); } };
  const b64 = (text) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
  const PROMPT = "kim@g10:~$ ";
  let nextTerm = 1; const terms = [];
  const termView = (t) => ({ id: t.id, serverId: t.serverId, containerId: t.containerId, containerName: t.containerName, login: "kim@192.168.0.10", host: "192.168.0.10", port: 22, owner: t.owner, exitCode: t.exitCode });
  const termEmit = (t, text) => { t.replay += text; if (t.owner === (window.__label || "main")) fire("terminal-output", { id: t.id, data: b64(text) }); };
  window.__terms = terms;
  window.__label = M.label || "main";
  const POWER = []; window.__power = POWER; window.__powerCalls = [];

  // ── Docker 정리(SSH) 모의 구현 ─────────────────────────────────────────
  const fullId = (id) => id + "0".repeat(64 - id.length);
  if (M.cleanupExtra) {
    FIX.push({ id: "7d3c1a9e5b20", name: "old-experiment", image: "node:20", state: "exited", status: "Exited (137) 3 weeks ago", exitCode: 137, restarts: 0, seed: 91, created: "2026-09-20T10:03:00Z", finishedAgo: 21 * 86400, ports: [] });
    FIX.push({ id: "b84e2f6a1c07", name: "temp-job", image: "python:3.12-slim", state: "created", status: "Created", restarts: 0, seed: 97, created: "2026-10-10T10:03:00Z", ports: [] });
  }
  const CL = {
    images: [
      { id: "sha256:" + "1a2b3c4d5e6f".repeat(5) + "1a2b", repo: "screenbridge-api", tag: "latest", size: "612MB", bytes: 612e6, created: "2 days ago" },
      { id: "sha256:" + "2b3c4d5e6f7a".repeat(5) + "2b3c", repo: "postgres", tag: "16", size: "432MB", bytes: 432e6, created: "3 weeks ago" },
      { id: "sha256:" + "3c4d5e6f7a8b".repeat(5) + "3c4d", repo: "remotesleep-server", tag: "latest", size: "210MB", bytes: 210e6, created: "2 days ago" },
      { id: "sha256:" + "4d5e6f7a8b9c".repeat(5) + "4d5e", repo: "nginx", tag: "alpine", size: "52.5MB", bytes: 52.5e6, created: "3 weeks ago" },
      { id: "sha256:" + "5e6f7a8b9c0d".repeat(5) + "5e6f", repo: "redis", tag: "7-alpine", size: "41.2MB", bytes: 41.2e6, created: "3 weeks ago" },
      { id: "sha256:" + "6f7a8b9c0d1e".repeat(5) + "6f7a", repo: "pihole/pihole", tag: "latest", size: "334MB", bytes: 334e6, created: "5 weeks ago" },
      { id: "sha256:" + "7a8b9c0d1e2f".repeat(5) + "7a8b", repo: "vaultwarden/server", tag: "latest", size: "190MB", bytes: 190e6, created: "4 weeks ago" },
      { id: "sha256:" + "8b9c0d1e2f3a".repeat(5) + "8b9c", repo: "alpine", tag: "3.20", size: "7.8MB", bytes: 7.8e6, created: "8 weeks ago" },
      { id: "sha256:" + "9c0d1e2f3a4b".repeat(5) + "9c0d", repo: "node", tag: "20", size: "1.1GB", bytes: 1.1e9, created: "6 weeks ago" },
      { id: "sha256:" + "0d1e2f3a4b5c".repeat(5) + "0d1e", repo: "python", tag: "3.12-slim", size: "130MB", bytes: 130e6, created: "7 weeks ago" },
      { id: "sha256:" + "ab12cd34ef56".repeat(5) + "ab12", repo: "<none>", tag: "<none>", size: "344MB", bytes: 344e6, created: "9 weeks ago" },
      { id: "sha256:" + "cd34ef56ab12".repeat(5) + "cd34", repo: "ubuntu", tag: "22.04", size: "77.9MB", bytes: 77.9e6, created: "10 weeks ago" },
    ],
    volumes: [
      { name: "pgdata", users: ["postgres"], size: "1.2GB", bytes: 1.2e9 },
      { name: "redis-data", users: ["redis"], size: "12.3MB", bytes: 12.3e6 },
      { name: "vw-data", users: ["vaultwarden"], size: "3.1MB", bytes: 3.1e6 },
      { name: "f3a91c07d2b84e65a0c17d93be4f2a68d5c1097e3b842fa6d07c15e9a3b8d4f2", users: [], size: "88MB", bytes: 88e6 },
      { name: "old-backup", users: [], size: "4.2GB", bytes: 4.2e9 },
      { name: "test_cache", users: [], size: "512kB", bytes: 512e3 },
      { name: "exp-data", users: ["old-experiment"], size: "230MB", bytes: 230e6 },
    ],
  };
  window.__cleanup = CL; window.__cleanupCalls = [];
  const clRunning = (c) => ["running", "restarting", "paused"].includes(c.state);
  const clUses = (c, img) => c.image === `${img.repo}:${img.tag}` || (c.image === img.repo && img.tag === "latest");
  function cleanupInventory() {
    const containers = FIX.map((c) => ({ id: fullId(c.id), name: c.name, image: c.image, state: c.state, status: c.status, running: clRunning(c) }));
    const images = CL.images.map((i) => ({
      id: i.id, shortId: i.id.slice(7, 19), repository: i.repo, tag: i.tag, dangling: i.repo === "<none>", size: i.size, sizeBytes: Math.round(i.bytes), created: i.created,
      usedBy: FIX.filter((c) => clUses(c, i)).map((c) => c.name),
    }));
    const volumes = CL.volumes.map((v) => { const usedBy = FIX.filter((c) => v.users.includes(c.name)).map((c) => c.name); return { name: v.name, driver: "local", unused: usedBy.length === 0, anonymous: /^[0-9a-f]{64}$/.test(v.name), size: v.size, sizeBytes: Math.round(v.bytes), usedBy }; });
    return { containers, images, volumes, sizesKnown: true };
  }
  async function cleanupRemove(args) {
    const { kind, ids, force, withVolumes } = args.request;
    window.__cleanupCalls.push({ kind, ids: [...ids], force, withVolumes });
    await sleep(M.cleanupDelay ?? 400);
    if (M.cleanupSshFail) throw M.cleanupSshFail;
    return ids.map((id) => {
      const fail = (message) => ({ id, ok: false, message });
      if (M.cleanupFailIds && M.cleanupFailIds.includes(id)) return fail("서버가 거절했습니다(모의 실패).");
      if (kind === "container") {
        const index = FIX.findIndex((c) => fullId(c.id) === id);
        if (index < 0) return fail("이미 없는 컨테이너입니다.");
        if (clRunning(FIX[index]) && !force) return fail("실행 중인 컨테이너입니다. 먼저 멈추거나 강제로 지워야 합니다.");
        FIX.splice(index, 1); return { id, ok: true, message: "" };
      }
      if (kind === "image") {
        const index = CL.images.findIndex((i) => i.id === id);
        if (index < 0) return fail("이미 없는 이미지입니다.");
        const users = FIX.filter((c) => clUses(c, CL.images[index])).map((c) => c.name);
        if (users.length) return fail(`컨테이너(${users.join(", ")})가 쓰고 있어 지울 수 없습니다. 먼저 그 컨테이너를 지우세요.`);
        CL.images.splice(index, 1); return { id, ok: true, message: "" };
      }
      const index = CL.volumes.findIndex((v) => v.name === id);
      if (index < 0) return fail("이미 없는 볼륨입니다.");
      if (FIX.some((c) => CL.volumes[index].users.includes(c.name))) return fail("컨테이너가 쓰고 있는 볼륨이라 지울 수 없습니다.");
      CL.volumes.splice(index, 1); return { id, ok: true, message: "" };
    });
  }

  // ── Docker 명령 입력줄(SSH) 모의 구현 ─────────────────────────────────
  // Rust(docker_console.rs)와 같은 규칙의 아주 작은 판. 실제 판정은 Rust가 합니다.
  const consoleCalls = window.__consoleCalls = [];
  function tokenize(text) {
    const args = []; let cur = null; let quote = null;
    for (let i = 0; i < text.length; i++) {
      const ch = text[i];
      if (quote) {
        if (ch === quote) quote = null;
        else if (quote === '"' && ch === "\\" && (text[i + 1] === '"' || text[i + 1] === "\\")) { cur += text[++i]; }
        else if (quote === '"' && (ch === "$" || ch === "`")) throw new Error("변수($)와 명령 치환($(…), 백틱)은 지원하지 않습니다. 값을 직접 입력해 주세요.");
        else cur += ch;
        continue;
      }
      if (ch === "'" || ch === '"') { quote = ch; cur = cur ?? ""; continue; }
      if (ch === "\\" && i + 1 < text.length) { cur = (cur ?? "") + text[++i]; continue; }
      if (/\s/.test(ch)) { if (cur !== null) { args.push(cur); cur = null; } continue; }
      if ("|&;<>".includes(ch)) throw new Error("파이프(|) · 리다이렉션(<, >) · 명령 연결(;, &)은 쓸 수 없습니다. 결과를 걸러 보려면 출력 필터를 쓰세요.");
      if (ch === "$" || ch === "`") throw new Error("변수($)와 명령 치환($(…), 백틱)은 지원하지 않습니다. 값을 직접 입력해 주세요.");
      cur = (cur ?? "") + ch;
    }
    if (quote) throw new Error("따옴표가 닫히지 않았습니다.");
    if (cur !== null) args.push(cur);
    return args;
  }
  const READ = new Set(["ps", "images", "inspect", "logs", "top", "stats", "port", "diff", "history", "info", "version", "events", "search", "help", "--help", "-h", "--version", "-v"]);
  const BLOCKED = new Set(["login", "logout"]);
  const DESTRUCTIVE = new Set(["rm", "rmi", "prune", "run", "exec"]);
  function classify(args) {
    if (!args.length) return { level: "blocked", message: "명령을 입력해 주세요." };
    const [sub, second] = args;
    if (BLOCKED.has(sub)) return { level: "blocked", message: "docker login · logout은 여기서 쓸 수 없습니다(비밀번호를 다루지 않습니다)." };
    if (sub.startsWith("-") && !READ.has(sub)) return { level: "blocked", message: "첫 인자는 docker 하위 명령이어야 합니다(예: ps, logs)." };
    if (["container", "image", "volume", "network", "system"].includes(sub)) {
      if (["ls", "list", "ps", "inspect", "logs", "top", "stats", "port", "diff", "history", "df", "info", "events"].includes(second)) return { level: "read" };
      if (["rm", "prune"].includes(second)) return { level: "destructive" };
      return { level: "change" };
    }
    if (READ.has(sub)) return { level: "read" };
    if (DESTRUCTIVE.has(sub)) return { level: "destructive" };
    return { level: "change" };
  }
  const fmtCmd = (args) => ["docker", ...args.map((a) => (/^[A-Za-z0-9_@%+=:,./-]+$/.test(a) ? a : `'${a.replace(/'/g, "'\\''")}'`))].join(" ");
  function consoleCheck(command) {
    let args;
    try { args = tokenize(String(command ?? "").trim()); } catch (e) { return { ok: false, level: "blocked", args: [], display: "", message: e.message }; }
    if (args[0] === "docker") args = args.slice(1);
    const verdict = classify(args);
    const reason = verdict.message ?? (verdict.level === "change" ? "서버의 컨테이너 · 이미지 · 설정을 바꿀 수 있는 명령입니다." : verdict.level === "destructive" ? "컨테이너 · 이미지 · 볼륨을 지우거나 서버에서 프로그램을 실행하는 명령입니다. 되돌릴 수 없을 수 있습니다." : null);
    return { ok: verdict.level !== "blocked", level: verdict.level, args, display: fmtCmd(args), message: reason };
  }
  const FAKE_OUT = {
    ps: () => "CONTAINER ID   IMAGE                       COMMAND                  CREATED        STATUS                  PORTS                    NAMES\n" + FIX.map((c) => `${c.id}   ${c.image.padEnd(26)}  "/entrypoint.sh"         2 days ago     ${c.status.padEnd(22)}  ${(c.ports || []).map((p) => (p.hostPort ? `${p.hostIp || "0.0.0.0"}:${p.hostPort}->${p.containerPort}/${p.protocol}` : `${p.containerPort}/${p.protocol}`)).join(", ").padEnd(23)}  ${c.name}`).join("\n") + "\n",
    images: () => "REPOSITORY            TAG       IMAGE ID       CREATED       SIZE\n" + CL.images.map((i) => `${i.repo.padEnd(20)}  ${i.tag.padEnd(8)}  ${i.id.slice(7, 19)}   ${i.created.padEnd(12)}  ${i.size}`).join("\n") + "\n",
  };
  async function consoleRun(args) {
    const { command, confirmed } = args.request ? args.request : args;
    const check = consoleCheck(command);
    consoleCalls.push({ command, confirmed: !!confirmed, level: check.level });
    if (!check.ok) throw check.message || "실행할 수 없는 명령입니다.";
    if (check.level !== "read" && !confirmed) throw "확인이 필요한 명령입니다.";
    if (M.consoleFail) throw M.consoleFail;
    const id = args.request ? args.request.id : (window.__consoleNext = (window.__consoleNext || 0) + 1);
    const started = Date.now();
    const sub = check.args[0];
    (async () => {
      await sleep(M.consoleDelay ?? 250);
      const emit = (stream, text) => fire("docker-console-output", { id, stream, text });
      let code = 0;
      if (sub === "ps") emit("stdout", FAKE_OUT.ps());
      else if (sub === "images") emit("stdout", FAKE_OUT.images());
      else if (sub === "logs") { const name = check.args[check.args.length - 1]; for (let i = 1; i <= 5; i++) { if ((window.__consoleCanceled || []).includes(id)) break; emit("stdout", `2026-11-24T01:0${i}:00Z [${name}] request ${i} ok\n`); await sleep(120); } if (check.args.includes("-f") || check.args.includes("--follow")) { window.__consoleStops = window.__consoleStops || {}; await new Promise((resolve) => { if ((window.__consoleCanceled || []).includes(id)) resolve(); else window.__consoleStops[id] = resolve; }); } }
      else if (sub === "stats") emit("stdout", "CONTAINER ID   NAME        CPU %     MEM USAGE / LIMIT   MEM %\n3f9a1c2e7b4d   screenbridge-api   7.40%     420MiB / 1GiB       41.02%\n");
      else if (sub === "inspect") emit("stdout", '[\n  {\n    "Id": "3f9a1c2e7b4d",\n    "State": { "Status": "running" }\n  }\n]\n');
      else if (sub === "version") emit("stdout", "Client: Docker Engine - Community\n Version:           27.3.1\n");
      else if (sub === "slow") { await sleep(3000); emit("stdout", "done\n"); }
      else if (check.args.includes("nosuch")) { emit("stderr", "Error response from daemon: No such container: nosuch\n"); code = 1; }
      else emit("stdout", `(모의) ${check.display} 실행됨\n`);
      fire("docker-console-done", { id, exitCode: code, durationMs: Date.now() - started, canceled: !!(window.__consoleCanceled || []).includes(id), timedOut: false, truncated: false, note: null });
    })();
    return { id, level: check.level, display: check.display };
  }

  window.__TAURI_INTERNALS__ = {
    invoke: async (cmd, args) => {
      (window.__calls = window.__calls || []).push({ cmd, args: JSON.parse(JSON.stringify(args ?? {})) });
      if (cmd === "load_app_config") return JSON.parse(JSON.stringify(config));
      if (cmd === "save_app_config") { window.__saved = JSON.parse(JSON.stringify(args.config)); Object.assign(config, JSON.parse(JSON.stringify(args.config))); return null; }
      if (cmd === "read_server_credential") return "mock-token-0123456789abcdef0123456789abcdef";
      if (cmd.startsWith("plugin:notification")) return cmd.includes("permission") ? true : null;
      if (cmd === "plugin:event|listen") { const id = listenerId++; listeners.push({ id, event: args.event, handlerId: args.handler }); return id; }
      if (cmd === "plugin:event|unlisten") return null;
      if (cmd === "plugin:event|emit" || cmd === "plugin:event|emit_to") { fire(args.event, args.payload); return null; }
      if (cmd === "terminal_list") return terms.filter((t) => !args.serverId || t.serverId === args.serverId).map(termView);
      if (cmd === "terminal_apps") return [{ id: "terminal", name: "Terminal", installed: true }, { id: "ghostty", name: "Ghostty", installed: M.ghostty !== false }];
      if (cmd === "open_terminal_app") { (window.__external = window.__external || []).push(JSON.parse(JSON.stringify(args.request))); if (M.externalFail) throw M.externalFail; return "Terminal"; }
      if (cmd === "docker_ports_via_ssh") {
        (window.__sshPortsCalls = window.__sshPortsCalls || []).push(args.serverId);
        await sleep(M.sshPortsDelay ?? 150);
        if (M.sshPortsFail) throw M.sshPortsFail;
        return FIX.map((c) => ({ id: c.id + "0".repeat(52), networkMode: c.net ?? (c.name === "redis" ? "proj_default" : "bridge"), ports: (c.ports ?? []).map((p) => ({ ...p })) }));
      }
      if (cmd === "open_container_link") { if (M.openFail) throw M.openFail; return args.scheme + "://" + (args.bindIp ?? "mock-link-host") + ":" + args.port + "/"; }
      // Docker 정리
      if (cmd === "docker_cleanup_inventory") {
        await sleep(M.cleanupListDelay ?? 250);
        const server = config.servers.find((x) => x.id === args.serverId);
        if (!server?.dockerCleanup) throw "이 서버는 Docker 정리가 꺼져 있습니다. 설정 → 서버에서 ‘Docker 정리 허용’을 켜 주세요.";
        if (M.cleanupListFail) throw M.cleanupListFail;
        return JSON.parse(JSON.stringify(cleanupInventory()));
      }
      if (cmd === "docker_cleanup_remove") return cleanupRemove(args);
      // Docker 명령 입력줄
      if (cmd === "docker_console_check") return consoleCheck(args.command);
      if (cmd === "docker_console_run") {
        const server = config.servers.find((x) => x.id === args.serverId);
        if (!server?.dockerConsole) throw "이 서버는 Docker 명령 보내기가 꺼져 있습니다. 설정 → 서버에서 ‘Docker 명령 허용’을 켜 주세요.";
        return consoleRun(args);
      }
      if (cmd === "docker_console_cancel") { (window.__consoleCanceled = window.__consoleCanceled || []).push(args.id); const stop = (window.__consoleStops || {})[args.id]; if (stop) stop(); return true; }
      // 전원
      if (cmd === "power_status") return JSON.parse(JSON.stringify(POWER));
      if (cmd === "power_dismiss") { const i = POWER.findIndex((p) => p.serverId === args.serverId); if (i >= 0) POWER.splice(i, 1); fire("power-cleared", args.serverId); return null; }
      return null;
    },
    transformCallback: (callback) => { const id = callbackId++; callbacks.set(id, callback); return id; },
    metadata: { currentWindow: { label: M.label || "main" }, currentWebview: { label: M.label || "main", windowLabel: M.label || "main" } },
  };

  const realFetch = window.fetch.bind(window);
  const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  window.fetch = async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input.url);
    if (url.hostname === "192.168.0.20") { await sleep(200); throw new TypeError("Failed to fetch"); }
    if (url.hostname !== "192.168.0.10" && !url.hostname.endsWith(".ts.net")) return realFetch(input, init);
    if (M.scenario === "loading") return new Promise(() => {});
    if (window.__netDown && (url.pathname.includes("/system/snapshot") || url.pathname.includes("/auth/ws-ticket") || url.pathname.includes("/history"))) { await sleep(150); throw new TypeError("Failed to fetch"); }
    if (M.scenario === "disconnected" && snapshotCalls >= 2 && url.pathname.includes("/system/snapshot")) { await sleep(150); throw new TypeError("Failed to fetch"); }
    if (M.scenario === "disconnected" && snapshotCalls >= 2 && url.pathname.includes("/auth/ws-ticket")) { await sleep(150); throw new TypeError("Failed to fetch"); }
    await sleep(20);
    const p = url.pathname;
    const act = p.match(/^\/api\/v1\/docker\/containers\/([^/]+)\/(start|stop|restart)$/);
    if (act && (init?.method || "GET") === "POST") {
      (window.__actions = window.__actions || []).push(`${act[2]} ${act[1]}`);
      if (M.controlError) return json({ error: "mock failure", code: M.controlError }, M.controlError === "busy" ? 409 : M.controlError === "control-disabled" ? 403 : 502);
      const target = FIX.find((x) => x.id === act[1] || x.id.startsWith(act[1]));
      if (!target) return json({ error: "container not found" }, 404);
      await sleep(M.controlDelay ?? 700);
      if (act[2] === "stop") { target.state = "exited"; target.status = "Exited (0) just now"; target.exitCode = 0; target.finishedAgo = 1; }
      else if (act[2] === "start") { target.state = "running"; target.status = "Up 1 second"; target.up = 1; target.cpu = target.cpu ?? 0.5; target.mem = target.mem ?? 64; target.limit = target.limit ?? 0; target.rx = target.rx ?? 0.1; target.tx = target.tx ?? 0.1; target.rd = target.rd ?? 0; target.wr = target.wr ?? 0; delete target.finishedAgo; }
      else { target.state = "running"; target.status = "Up 1 second"; target.up = 1; }
      return json({ ok: true, action: act[2], id: target.id });
    }
    if (p === "/api/v1/health") return json({ status: "ok", hostname: "g10" });
    if (p === "/api/v1/system/snapshot") return json(snapshot(Date.now()));
    if (p === "/api/v1/history") return json(history(url.searchParams.get("range") || "5m"));
    if (p === "/api/v1/auth/ws-ticket") return json({ ticket: "mock-ticket" });
    const m = p.match(/^\/api\/v1\/docker\/containers\/([^/]+)\/history$/);
    if (m) return json(containerHistory(decodeURIComponent(m[1]), url.searchParams.get("range") || "5m"));
    return json({ error: "not found" }, 404);
  };

  window.WebSocket = class FakeSocket {
    constructor() {
      this.readyState = 0;
      setTimeout(() => {
        this.readyState = 1; this.onopen && this.onopen({});
        if (M.scenario === "disconnected") { setTimeout(() => { this.readyState = 3; this.onclose && this.onclose({}); }, 400); return; }
        if (M.noLive) return;
        this.timer = setInterval(() => {
          if (window.__netDown) { clearInterval(this.timer); this.readyState = 3; this.onclose && this.onclose({}); return; }
          this.onmessage && this.onmessage({ data: JSON.stringify({ type: "snapshot", data: snapshot(Date.now()) }) });
        }, 2000);
      }, 60);
    }
    close() { clearInterval(this.timer); this.readyState = 3; }
    send() {}
    addEventListener() {}
  };
  window.__mock = { snapshot, history, containerHistory, FIX, consoleCheck };
})();
