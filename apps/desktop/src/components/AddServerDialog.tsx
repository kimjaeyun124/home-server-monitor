import { useEffect, useRef, useState, type FormEvent } from "react";
import { testAgentConnection, type ConnectionTestResult } from "../api";
import { saveServer } from "../native";
import type { AppConfig, ServerProfile } from "../types";
import { Group, PopupSelect, Row, Switch } from "./Controls";
import { Icon } from "./Icons";
import { parseSshPort, validSshUser } from "../lib/ssh";

interface AddServerDialogProps {
  config: AppConfig;
  onClose: () => void;
  onSaved: (next: AppConfig) => void;
}

const REFRESH_OPTIONS = [1, 2, 5, 10].map((seconds) => ({ value: seconds, label: `${seconds}초` }));

export function AddServerDialog({ config, onClose, onSaved }: AddServerDialogProps) {
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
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

  useEffect(() => { hostRef.current?.focus(); }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const buildProfile = (): ServerProfile => {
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
      id: crypto.randomUUID(), name: name.trim() || parsed.hostname, baseUrl, tokenStored: true, refreshIntervalSeconds: Number(refresh), showsInMenuBar: inMenuBar,
      ...(user ? { sshUser: user, ...(sshPortNumber !== 22 ? { sshPort: sshPortNumber } : {}) } : {}),
    };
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

  const ready = !!address.trim() && !!token.trim();
  const okLabels = tested?.checks.filter((check) => check.ok).map((check) => check.label) ?? [];
  const missing = tested?.checks.filter((check) => !check.ok).map((check) => `${check.label} 사용 불가`) ?? [];
  const insecure = address.trim() !== "" && !address.trim().toLowerCase().startsWith("https://");

  return <div className="sheet-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
    <form className="sheet" aria-label="서버 추가" onSubmit={submit}>
      <div className="sheet-head">
        <h1>서버 추가</h1>
        <p>서버에서 실행 중인 메트릭 에이전트의 주소와 토큰을 입력합니다.</p>
      </div>

      <Group>
        <Row label="이름" htmlFor="f-name" align="field"><input id="f-name" value={name} onChange={(event) => setName(event.target.value)} autoComplete="off"/></Row>
        <Row label="호스트" htmlFor="f-host" align="field"><input id="f-host" ref={hostRef} value={address} placeholder="192.168.0.10 또는 https://g10.tailnet.ts.net" onChange={(event) => { setAddress(event.target.value); setTested(null); }} autoComplete="off" spellCheck={false} required/></Row>
        <Row label="포트" htmlFor="f-port" align="field"><input id="f-port" value={port} placeholder="[에이전트 포트]" inputMode="numeric" pattern="[0-9]{1,5}" onChange={(event) => setPort(event.target.value)}/></Row>
        <Row label="접근 토큰" htmlFor="f-token" align="field"><input id="f-token" type="password" value={token} onChange={(event) => { setToken(event.target.value); setTested(null); }} autoComplete="off" required/></Row>
      </Group>

      <Group title="터미널 (SSH)" note="키 인증은 ~/.ssh/config와 ssh-agent를 그대로 사용합니다. 비워 두면 터미널 기능만 꺼집니다. 서버 재시동 · 종료도 이 설정으로 접속합니다.">
        <Row label="사용자" htmlFor="f-ssh-user" align="field"><input id="f-ssh-user" value={sshUser} placeholder="예: kim" onChange={(event) => setSshUser(event.target.value)} autoComplete="off" spellCheck={false}/></Row>
        <Row label="SSH 포트" htmlFor="f-ssh-port" align="field"><input id="f-ssh-port" value={sshPort} inputMode="numeric" pattern="[0-9]{1,5}" onChange={(event) => setSshPort(event.target.value)}/></Row>
      </Group>

      <Group>
        <Row label="갱신 주기"><PopupSelect label="갱신 주기" value={refresh} onChange={setRefresh} options={REFRESH_OPTIONS}/></Row>
        <Row label="메뉴 막대에 표시"><Switch label="메뉴 막대에 표시" checked={inMenuBar} onChange={setInMenuBar}/></Row>
      </Group>

      {insecure && <p className="form-note is-warning">외부 네트워크에서는 Tailscale HTTPS 주소를 사용하세요. 일반 HTTP 연결은 네트워크에서 암호화되지 않습니다. 접근 토큰은 이 Mac의 Keychain에 저장됩니다.</p>}
      {!insecure && <p className="form-note">접근 토큰은 이 Mac의 Keychain에 저장되며 일반 설정 파일에는 기록하지 않습니다.</p>}

      <div className="test-row">
        <button type="button" className="btn" onClick={runTest} disabled={busy || !ready}>{busy ? "확인 중…" : "연결 테스트"}</button>
        <span role="status" className={`test-result ${error ? "is-error" : ""}`}>
          {tested && !error && <><Icon name="check" size={14} className="test-ok"/><strong>연결됨</strong><span className="muted">· 응답 {tested.latencyMs} ms{okLabels.length ? ` · ${okLabels.join(", ")} 확인` : ""}{missing.length ? ` · ${missing.join(", ")}` : ""}</span></>}
          {error}
        </span>
      </div>

      <div className="sheet-actions">
        <button type="button" className="btn" onClick={onClose}>취소</button>
        <button type="submit" className="btn btn-primary" disabled={busy || !ready}>{busy ? "저장 중…" : "추가"}</button>
      </div>
    </form>
  </div>;
}
