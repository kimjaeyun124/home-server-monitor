import { useEffect, useRef, useState } from "react";
import type { ContainerMetrics, ContainerPort } from "../types";
import { portChips } from "../lib/docker";
import { formatAgo } from "../lib/format";
import { otherScheme, portAccess, type LinkContext } from "../lib/links";
import type { PortSource } from "../lib/sshPorts";
import { Icon } from "./Icons";
import { Banner } from "./Metric";

const WILDCARD = new Set(["", "0.0.0.0", "::"]);

/** 칩 하나의 대략적인 폭(px): 11px 고정폭 글자 6.6px + 좌우 여백 12px, 칩 사이 4px, 줄임 칩(+N) 약 30px */
const CHAR_PX = 6.6;
const CHIP_PAD_PX = 12;
const CHIP_GAP_PX = 4;
const MORE_PX = 30;

/**
 * 표의 한 칸에 들어가는 포트 요약. 칸 폭(px 예산) 안에서 처음 몇 개만 보이고 나머지는 +N으로 줄입니다(+N 칩이 들어갈 자리도 남깁니다).
 * 링크가 되는 웹 포트는 앞에 두어 +N 뒤로 숨지 않게 하고, 누르면 브라우저로 엽니다.
 */
export function PortChips({ container, budget = 112, links }: { container: ContainerMetrics; budget?: number; links?: LinkContext }) {
  const all = portChips(container);
  if (!all.length) return <span className="port-none">—</span>;
  const linked = (chip: (typeof all)[number]) => !!links && !!chip.port && portAccess(container, chip.port, links.host).link != null;
  const chips = links ? [...all.filter((chip) => chip.kind === "host"), ...all.filter((chip) => chip.kind !== "host" && linked(chip)), ...all.filter((chip) => chip.kind !== "host" && !linked(chip))] : all;
  let used = 0;
  let count = 0;
  for (const chip of chips) {
    const width = chip.text.length * CHAR_PX + CHIP_PAD_PX + (count > 0 ? CHIP_GAP_PX : 0);
    const reserve = count + 1 < chips.length ? CHIP_GAP_PX + MORE_PX : 0;
    if (count > 0 && used + width + reserve > budget) break;
    used += width;
    count += 1;
  }
  const shown = chips.slice(0, count);
  const hidden = chips.slice(count);
  return <span className="port-chips" role="group" aria-label={`포트 ${chips.map((chip) => chip.text).join(", ")}`}>
    {shown.map((chip, index) => {
      const link = links && chip.port ? portAccess(container, chip.port, links.host).link : null;
      if (!link || !links) return <span key={index} className={`port-chip is-${chip.kind}`} title={chip.title}>{chip.text}</span>;
      // 웹 포트: 누르면 브라우저로 엽니다(행을 눌러 상세로 들어가는 동작과 겹치지 않게 이벤트를 막습니다).
      return <button key={index} type="button" className={`port-chip is-${chip.kind} is-link`} aria-label={`${chip.text} 포트 열기, ${link.display}`} title={`${link.url} 열기${link.note ? `\n${link.note}` : ""}\n${chip.title}`}
        onClick={(event) => { event.stopPropagation(); links.onOpen(container, link); }} onKeyDown={(event) => event.stopPropagation()}>{chip.text}</button>;
    })}
    {hidden.length > 0 && <span className="port-chip is-more" title={hidden.map((chip) => `${chip.text} — ${chip.title}`).join("\n")}>+{hidden.length}</span>}
  </span>;
}

function networkLabel(mode: string | null | undefined): string {
  if (!mode) return "";
  if (mode === "host") return "호스트 네트워크";
  if (mode === "default" || mode === "bridge") return "bridge 네트워크";
  if (mode === "none") return "네트워크 없음";
  return `네트워크 ${mode}`;
}

function hostLabel(port: ContainerPort): string {
  return WILDCARD.has(port.hostIp) ? "모든 주소" : port.hostIp;
}

/**
 * 포트 정보를 어디서 얻는지 알려 주는 한 줄 안내. 에이전트가 포트를 보내면(신버전) 아무것도 보이지 않고,
 * 구버전 에이전트면 SSH로 읽어 올 수 있다는 것(처음 한 번 사용자가 켬)과 읽어 온 시각을 알려 줍니다.
 */
/** 문구 속 `백틱`으로 감싼 부분을 코드 칩으로 보여 준다 */
function withCode(text: string): React.ReactNode[] {
  return text.split("`").map((part, index) => index % 2 === 1 ? <code key={index}>{part}</code> : part);
}

export function PortsNotice({ source, now, onOpenSettings }: { source: PortSource; now: number; onOpenSettings: () => void }) {
  if (!source.agentMissing) return null;
  if (!source.canUseSsh) {
    return <Banner><Icon name="info" size={15} className="banner-icon is-info"/><strong>포트를 가져올 수 없습니다</strong>
      <span className="banner-text">이 서버의 에이전트가 포트 정보를 보내지 않습니다. 에이전트를 업데이트하거나, 설정 → 서버에서 SSH 사용자를 입력하면 SSH로 포트를 가져올 수 있습니다.</span>
      <span className="grow"/><button className="btn btn-sm" onClick={onOpenSettings}>설정 열기…</button></Banner>;
  }
  if (!source.enabled) {
    return <Banner><Icon name="info" size={15} className="banner-icon is-info"/><strong>포트 정보 없음</strong>
      <span className="banner-text">이 서버의 에이전트가 포트를 보내지 않습니다. SSH로 서버에 접속해 <code>docker ps</code>를 한 번 읽어 포트를 보여 드릴 수 있습니다(읽기 전용 · 비밀번호는 묻지 않음). 에이전트를 업데이트하면 필요 없습니다.</span>
      <span className="grow"/><button className="btn btn-sm btn-primary" onClick={source.enable}>SSH로 포트 가져오기</button></Banner>;
  }
  if (source.state === "error") {
    return <Banner tone="warning"><Icon name="warning" size={16} className="banner-icon"/><strong>SSH로 포트를 가져오지 못했습니다</strong>
      <span className="banner-text">{withCode(source.error ?? "")}</span>
      <span className="grow"/><button className="btn btn-sm" onClick={source.refresh}>다시 시도</button></Banner>;
  }
  if (source.state === "loading" || source.state === "idle") {
    return <div className="ports-source" role="status"><Icon name="spinner" size={12} className="spin"/>SSH로 포트를 가져오는 중…</div>;
  }
  return <div className="ports-source" role="status">
    <Icon name="check" size={12}/>
    <span>포트는 SSH로 <code>docker ps</code>를 실행해 읽어 온 값입니다{source.updatedAt ? ` · ${formatAgo(now - source.updatedAt)}` : ""}</span>
    <button className="link" onClick={source.refresh}>새로고침</button>
    <span className="ports-source-hint">에이전트를 업데이트하면 자동으로 표시됩니다.</span>
  </div>;
}

/** 상세 화면 포트 표의 ‘접속’ 칸: 열기 · 접속 주소 · 복사. 링크를 만들지 않은 포트는 이유를 짧게 보여 줍니다. */
function AccessCell({ container, port, links }: { container: ContainerMetrics; port: ContainerPort; links?: LinkContext }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef(0);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  if (!(port.hostPort > 0)) return <span className="port-access" role="cell"/>;
  const access = portAccess(container, port, links?.host ?? null);
  const alternative = access.link ? portAccess(container, port, links?.host ?? null, otherScheme(access.link.scheme)).link : null;
  const copy = (text: string) => { void navigator.clipboard?.writeText(text).then(() => { setCopied(true); window.clearTimeout(timer.current); timer.current = window.setTimeout(() => setCopied(false), 1400); }).catch(() => undefined); };
  const copyText = access.link?.url ?? access.address;
  return <span className="port-access" role="cell">
    {access.link && links && <>
      <button type="button" className="btn btn-sm port-open" aria-label={`${port.hostPort}번 포트 열기, ${access.link.display}`} title={`${access.link.url} 열기${access.link.note ? `\n${access.link.note}` : ""}`} onClick={() => links.onOpen(container, access.link!)}>열기<Icon name="external" size={11}/></button>
      <span className="port-url" title={access.link.url}>{access.link.url.replace(/\/$/, "")}</span>
      {access.link.tailscale && <span className="port-badge" title="Tailscale 주소">Tailscale</span>}
    </>}
    {!access.link && access.address && <span className="port-url is-dim" title={access.reason ?? undefined}>{access.address}</span>}
    {!access.link && access.short && <span className="port-why" title={access.reason ?? undefined}>{access.short}</span>}
    {copyText && <button type="button" className="copy-btn" aria-label={copied ? "복사됨" : access.link ? `${access.link.display} 주소 복사` : `${access.address} 복사`} title={copied ? "복사됨" : access.link ? "주소 복사" : "주소:포트 복사"} onClick={() => copy(copyText)}><Icon name={copied ? "check" : "copy"} size={12}/></button>}
    {alternative && links && <button type="button" className="link port-alt" title={alternative.url} onClick={() => links.onOpen(container, alternative)}>{alternative.scheme}로 열기</button>}
  </span>;
}

/** 상세 화면의 포트 목록: 호스트 포트 → 컨테이너 포트, 그리고 접속 링크 */
export function PortsSection({ container, notice, links }: { container: ContainerMetrics; notice?: React.ReactNode; links?: LinkContext }) {
  const ports = container.ports ?? [];
  const hostNetwork = container.networkMode === "host";
  const unsupported = container.ports == null && !hostNetwork;
  const showAccess = !!links && ports.some((port) => port.hostPort > 0);
  return <section className="ports" aria-label="포트">
    <div className="block-head"><h2>포트</h2><span className="block-note">{networkLabel(container.networkMode)}</span></div>
    {hostNetwork && <div className="ports-note">호스트 네트워크를 사용하므로 포트 매핑이 없습니다. 컨테이너 안의 프로그램이 서버의 포트를 직접 엽니다.</div>}
    {notice}
    {!notice && !hostNetwork && unsupported && <div className="ports-note">이 서버의 에이전트가 포트 정보를 보내지 않습니다. 에이전트를 업데이트하면 표시됩니다.</div>}
    {!hostNetwork && !unsupported && ports.length === 0 && <div className="ports-note">노출된 포트가 없습니다.</div>}
    {ports.length > 0 && <div className={`port-table ${showAccess ? "has-access" : ""}`} role="table" aria-label="포트 목록">
      <div className="port-row port-head" role="row"><span role="columnheader">서버(호스트)</span><span/><span role="columnheader">컨테이너</span><span role="columnheader">프로토콜</span>{showAccess && <span role="columnheader">접속</span>}</div>
      {ports.map((port, index) => <div className="port-row" role="row" key={index}>
        {port.hostPort > 0
          ? <span className="port-host" role="cell"><strong>{port.hostPort}</strong><small>{hostLabel(port)}</small></span>
          : <span className="port-host is-dim" role="cell"><small>게시 안 됨</small></span>}
        <span className="port-arrow" aria-hidden="true">{port.hostPort > 0 ? "→" : ""}</span>
        <span role="cell"><strong>{port.containerPort}</strong></span>
        <span className="port-proto" role="cell">{(port.protocol || "tcp").toUpperCase()}</span>
        {showAccess && <AccessCell container={container} port={port} links={links}/>}
      </div>)}
    </div>}
  </section>;
}
