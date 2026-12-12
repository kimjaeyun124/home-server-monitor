import { useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { testAgentConnection, type ConnectionTestResult } from "../api";
import { openCloudflareMonitor, saveServer } from "../native";
import { SERVER_PLATFORMS, type AppConfig, type ServerProfile } from "../types";
import { Group, PopupSelect, Row, Switch } from "./Controls";
import { Icon } from "./Icons";
import { parseSshPort, validSshUser, validTunnelHost } from "../lib/ssh";

interface AddServerDialogProps {
  config: AppConfig;
  onClose: () => void;
  onSaved: (next: AppConfig) => void;
}

const REFRESH_OPTIONS = [1, 2, 5, 10].map((seconds) => ({ value: seconds, label: `${seconds}초` }));
const CONNECTION_OPTIONS = [{ value: "direct", label: "직접 연결" }, { value: "cloudflare", label: "Cloudflare Tunnel" }];

export function AddServerDialog({ config, onClose, onSaved }: AddServerDialogProps) {
  const [platform, setPlatform] = useState("");
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [method, setMethod] = useState("direct");
  const [tunnelHost, setTunnelHost] = useState("");
  const [localPort, setLocalPort] = useState("18788");
  const [agentPort, setAgentPort] = useState("8787");
  const [tunnelOpened, setTunnelOpened] = useState(false);
  const [port, setPort] = useState("8787");
  const [token, setToken] = useState("");
  const [sshUser, setSshUser] = useState("");
  const [sshPort, setSshPort] = useState("22");
  const [refresh, setRefresh] = useState(String(config.refreshIntervalSeconds));
  const [inMenuBar, setInMenuBar] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [tested, setTested] = useState<ConnectionTestResult | null>(null);
  const hostRef = useRef<HTMLInputElement>(null);
  const tunneled = method === "cloudflare";

  const dialogRef = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = dialogRef.current!;
    const trigger = document.activeElement === document.body ? document.querySelector<HTMLElement>(".add-server, .rail-add") : null;
    dialog.showModal();
    return () => {
      dialog.close();
      trigger?.focus({ preventScroll: true });
    };
  }, []);
  useLayoutEffect(() => { hostRef.current?.focus(); }, [method]);

  const handleKey = (event: KeyboardEvent<HTMLDialogElement>) => {
    event.stopPropagation();
    if (event.key !== "Tab") return;
    // macOS의 키보드 설정에 따라 WebKit이 버튼을 건너뛰어도 모든 조작에 접근할 수 있게 합니다.
    const fields = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("input:enabled, select:enabled, button:enabled"));
    const current = fields.indexOf(event.target as HTMLElement);
    const next = current < 0 ? (event.shiftKey ? fields.length - 1 : 0) : current + (event.shiftKey ? -1 : 1);
    event.preventDefault();
    fields[(next + fields.length) % fields.length]?.focus();
  };

  const buildProfile = (): ServerProfile => {
    if (tunneled) {
      const host = tunnelHost.trim().toLowerCase();
      const user = sshUser.trim();
      const local = parseSshPort(localPort);
      const remote = parseSshPort(agentPort);
      if (!validTunnelHost(host)) throw new Error("Cloudflare에 등록한 SSH 도메인을 입력해 주세요.");
      if (!validSshUser(user)) throw new Error("서버의 SSH 사용자 이름을 입력해 주세요.");
      if (!local || local < 1024 || !remote) throw new Error("Mac 로컬 포트는 1024–65535, 에이전트 포트는 1–65535로 입력해 주세요.");
      const baseUrl = `http://127.0.0.1:${local}`;
      if (config.servers.some((server) => server.baseUrl === baseUrl)) throw new Error("등록된 서버가 이 Mac 로컬 포트를 사용 중입니다.");
      return { id: crypto.randomUUID(), platform: platform || undefined, name: name.trim() || host, baseUrl, tokenStored: true,
        sshUser: user, cloudflareSshHost: host, cloudflareAgentPort: remote, refreshIntervalSeconds: Number(refresh), showsInMenuBar: inMenuBar };
    }
    const raw = address.trim();
    const candidate = /^https?:\/\//i.test(raw) ? raw : `http://${raw}`;
    const parsed = new URL(candidate);
    if (!parsed.hostname || parsed.username || parsed.password || parsed.hash) throw new Error("서버 주소 형식을 확인해 주세요.");
    if (parsed.protocol === "http:" && !parsed.port) parsed.port = port;
    const baseUrl = `${parsed.origin}${parsed.pathname.replace(/\/+$/, "")}`;
    const user = sshUser.trim();
    if (user && !validSshUser(user)) throw new Error("SSH 사용자 이름에는 영문, 숫자, ., _, -만 쓸 수 있습니다.");
    const sshPortNumber = parseSshPort(sshPort) ?? 22;
    if (user && parseSshPort(sshPort) === null) throw new Error("SSH 포트는 1–65535 사이여야 합니다.");
    return {
      id: crypto.randomUUID(), platform: platform || undefined, name: name.trim() || parsed.hostname, baseUrl, tokenStored: true, refreshIntervalSeconds: Number(refresh), showsInMenuBar: inMenuBar,
      ...(user ? { sshUser: user, ...(sshPortNumber !== 22 ? { sshPort: sshPortNumber } : {}) } : {}),
    };
  };

  const launchTunnel = async () => {
    setError(""); setTested(null); setBusy(true);
    try { await openCloudflareMonitor(buildProfile()); setTunnelOpened(true); }
    catch (cause) { setError(String(cause instanceof Error ? cause.message : cause)); }
    finally { setBusy(false); }
  };

  const runTest = async () => {
    setError(""); setBusy(true);
    try { setTested(await testAgentConnection(buildProfile(), token.trim())); }
    catch (cause) { setTested(null); setError(cause instanceof Error ? cause.message : "연결에 실패했습니다."); }
    finally { setBusy(false); }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault(); setBusy(true); setError("");
    try {
      const profile = buildProfile();
      await testAgentConnection(profile, token.trim());
      await saveServer(profile, token.trim(), config);
      onSaved({ ...config, servers: [...config.servers.filter((server) => server.id !== profile.id), profile], activeServerId: profile.id });
      onClose();
    } catch (cause) { setError(cause instanceof Error ? cause.message : "서버를 저장하지 못했습니다."); }
    finally { setBusy(false); }
  };

  const ready = !!token.trim() && (tunneled ? !!tunnelHost.trim() && !!sshUser.trim() : !!address.trim());
  const okLabels = tested?.checks.filter((check) => check.ok).map((check) => check.label) ?? [];
  const missing = tested?.checks.filter((check) => !check.ok).map((check) => `${check.label} 사용 불가`) ?? [];
  const insecure = !tunneled && address.trim() !== "" && !address.trim().toLowerCase().startsWith("https://");

  return <dialog ref={dialogRef} className="sheet-backdrop" aria-label="서버 추가" aria-modal="true"
    onKeyDown={handleKey} onCancel={(event) => { event.preventDefault(); onClose(); }}
    onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
    <form className="sheet" aria-label="서버 추가" onSubmit={submit}>
      <div className="sheet-head">
        <h1>서버 추가</h1>
        <p>{platform === "proxmox" ? "Proxmox 호스트의 모니터링 에이전트 주소와 토큰을 입력하세요. VM 관리는 별도 데모에서 지원합니다." : "서버에서 실행 중인 메트릭 에이전트의 주소와 토큰을 입력하세요."}</p>
      </div>

      <Group>
        <Row label="OS 유형"><PopupSelect label="OS 유형" value={platform} options={SERVER_PLATFORMS} onChange={setPlatform}/></Row>
        <Row label="연결 방식"><PopupSelect label="연결 방식" value={method} options={CONNECTION_OPTIONS} onChange={value => { setMethod(value); setTested(null); setError(""); }}/></Row>
        <Row label="이름" htmlFor="f-name" align="field"><input id="f-name" value={name} onChange={(event) => setName(event.target.value)} autoComplete="off"/></Row>
        {tunneled ? <Row label="Cloudflare SSH 도메인" htmlFor="f-tunnel-host" align="field"><input id="f-tunnel-host" ref={hostRef} value={tunnelHost} placeholder="ssh.example.net" onChange={(event) => { setTunnelHost(event.target.value); setTunnelOpened(false); setTested(null); }} autoComplete="off" spellCheck={false} required/></Row>
        : <Row label="서버 주소" htmlFor="f-host" align="field"><input id="f-host" ref={hostRef} value={address} placeholder="https://server.home.arpa:8787" onChange={(event) => { setAddress(event.target.value); setTested(null); }} autoComplete="off" spellCheck={false} required/></Row>}
        {insecure && <Row label="HTTP 기본 포트" htmlFor="f-port" align="field"><input id="f-port" value={port} placeholder="8787" inputMode="numeric" pattern="[0-9]{1,5}" onChange={(event) => { setPort(event.target.value); setTested(null); }}/></Row>}
        <Row label="접근 토큰" htmlFor="f-token" align="field"><input id="f-token" type="password" value={token} onChange={(event) => { setToken(event.target.value); setTested(null); }} autoComplete="off" required/></Row>
      </Group>

      <Group title="터미널 (SSH)" note={tunneled ? "터널을 열고 macOS 터미널에 서버 계정 비밀번호를 입력하세요. 모니터링 중에는 터널 창을 열어 둡니다." : "키 인증은 ~/.ssh/config와 ssh-agent를 그대로 사용합니다. 비워 두면 터미널 기능만 꺼집니다. 서버 재시동 · 종료도 이 설정으로 접속합니다."}>
        <Row label="사용자" htmlFor="f-ssh-user" align="field"><input id="f-ssh-user" value={sshUser} placeholder="예: kim" onChange={(event) => { setSshUser(event.target.value); setTunnelOpened(false); setTested(null); }} autoComplete="off" spellCheck={false} required={tunneled}/></Row>
        {tunneled ? <>
          <Row label="Mac 로컬 포트" htmlFor="f-local-port" align="field"><input id="f-local-port" value={localPort} inputMode="numeric" pattern="[0-9]{1,5}" onChange={(event) => { setLocalPort(event.target.value); setTunnelOpened(false); setTested(null); }} required/></Row>
          <Row label="서버의 에이전트 포트" htmlFor="f-agent-port" align="field"><input id="f-agent-port" value={agentPort} inputMode="numeric" pattern="[0-9]{1,5}" onChange={(event) => { setAgentPort(event.target.value); setTunnelOpened(false); setTested(null); }} required/></Row>
        </> : <Row label="SSH 포트" htmlFor="f-ssh-port" align="field"><input id="f-ssh-port" value={sshPort} inputMode="numeric" pattern="[0-9]{1,5}" onChange={(event) => setSshPort(event.target.value)}/></Row>}
      </Group>

      <Group>
        <Row label="갱신 주기"><PopupSelect label="갱신 주기" value={refresh} onChange={setRefresh} options={REFRESH_OPTIONS}/></Row>
        <Row label="메뉴 막대에 표시"><Switch label="메뉴 막대에 표시" checked={inMenuBar} onChange={setInMenuBar}/></Row>
      </Group>

      {insecure && <p className="form-note is-warning">HTTP로 연결하면 접근 토큰이 평문으로 전송됩니다. HTTPS 주소를 입력하면 암호화된 연결을 사용합니다.</p>}
      {!insecure && <p className="form-note">접근 토큰은 이 Mac의 Keychain에 저장되며 일반 설정 파일에는 기록하지 않습니다.</p>}

      <div className="test-row">
        {tunneled && <button type="button" className="btn" onClick={launchTunnel} disabled={busy || !tunnelHost.trim() || !sshUser.trim()}>터널 열기</button>}
        <button type="button" className="btn" onClick={runTest} disabled={busy || !ready}>{busy ? "확인 중…" : "연결 테스트"}</button>
        <span role="status" className={`test-result ${error ? "is-error" : ""}`}>
          {tested && !error && <><Icon name="check" size={14} className="test-ok"/><strong>연결됨</strong><span className="muted">· 응답 {tested.latencyMs} ms{okLabels.length ? ` · ${okLabels.join(", ")} 확인` : ""}{missing.length ? ` · ${missing.join(", ")}` : ""}</span></>}
          {error}
          {tunneled && tunnelOpened && !error && !tested && "터미널에서 비밀번호를 입력한 뒤 연결 테스트를 누르세요."}
        </span>
      </div>

      <div className="sheet-actions">
        <button type="button" className="btn" onClick={onClose}>취소</button>
        <button type="submit" className="btn btn-primary" disabled={busy || !ready}>{busy ? "저장 중…" : "추가"}</button>
      </div>
    </form>
  </dialog>;
}
