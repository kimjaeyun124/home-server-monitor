import { invoke } from "@tauri-apps/api/core";
import type { ContainerMetrics, ContainerPort, ServerProfile } from "../types";
import { isDesktop } from "./notify";

/**
 * 컨테이너가 게시한 웹 포트의 링크. 접속 주소는 Tailscale 주소가 기본입니다.
 * 주소 결정 규칙은 백엔드(`src-tauri/src/links.rs`의 `resolve`)와 같습니다. 실제로 브라우저를 여는 쪽은 백엔드가
 * 저장된 설정으로 URL을 다시 만들어 검증하고, 여기서는 화면에 보여 주기 위해 같은 규칙을 씁니다.
 */

export type LinkSource = "setting" | "agentAddress" | "sshHost" | "serverAddress";
export type Scheme = "http" | "https";

export interface LinkHost {
  host: string;
  /** 주소를 어디서 골랐는지 */
  source: LinkSource;
  /** Tailscale 주소(`*.ts.net` · 100.64.0.0/10 · fd7a:115c:a1e0::/48)인지 */
  tailscale: boolean;
}

const WILDCARD = new Set(["", "0.0.0.0", "::"]);

const bare = (host: string) => host.trim().replace(/^\[|\]$/g, "").replace(/\.$/, "").toLowerCase();

export function isTailscaleHost(host: string): boolean {
  const name = bare(host);
  if (name.endsWith(".ts.net")) return true;
  const v4 = name.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (v4) { const [first, second] = [Number(v4[1]), Number(v4[2])]; return first === 100 && second >= 64 && second <= 127; }
  return name.startsWith("fd7a:115c:a1e0:");
}

/** 호스트 이름이나 IP 주소만(스킴 · 포트 · 경로 없이, IPv6 zone 없이). 백엔드 `valid_link_host`와 같은 규칙입니다. */
export function validLinkHost(host: string): boolean {
  if (!host || host.length > 253 || host.startsWith("-") || host.includes("%")) return false;
  if (host.includes(":")) { try { new URL(`http://[${host}]/`); return true; } catch { return false; } }
  return host.replace(/\.$/, "").split(".").every((label) => /^[A-Za-z0-9_](?:[A-Za-z0-9_-]{0,61}[A-Za-z0-9_])?$/.test(label));
}

function agentHost(baseUrl: string): string | null {
  try { return new URL(baseUrl).hostname.replace(/^\[|\]$/g, "") || null; } catch { return null; }
}

/**
 * 링크가 향할 주소: 서버별 ‘링크 주소’ 설정 → 서버 주소가 Tailscale이면 그 주소 → SSH 호스트가 Tailscale이면 그 주소 → 서버 주소.
 * 쓸 수 있는 주소가 없으면 null.
 */
export function resolveLinkHost(profile: Pick<ServerProfile, "baseUrl" | "sshHost" | "linkHost">): LinkHost | null {
  const make = (host: string, source: LinkSource): LinkHost => ({ host, source, tailscale: isTailscaleHost(host) });
  const setting = profile.linkHost?.trim();
  if (setting) return validLinkHost(setting) ? make(setting, "setting") : null;
  const agent = agentHost(profile.baseUrl);
  if (agent && isTailscaleHost(agent) && validLinkHost(agent)) return make(agent, "agentAddress");
  const ssh = profile.sshHost?.trim();
  if (ssh && isTailscaleHost(ssh) && validLinkHost(ssh)) return make(ssh, "sshHost");
  return agent && validLinkHost(agent) ? make(agent, "serverAddress") : null;
}

/** `scheme://host[:port]/` — 기본 포트(http 80 · https 443)는 생략하고 IPv6는 대괄호로 감쌉니다. */
export function buildUrl(scheme: Scheme, host: string, port: number): string | null {
  if (!Number.isInteger(port) || port < 1 || port > 65535 || !validLinkHost(host)) return null;
  try { return new URL(`${scheme}://${host.includes(":") ? `[${host}]` : host}:${port}/`).href; } catch { return null; }
}

/** 웹 서비스가 아닌 것으로 알려진 컨테이너 포트(DB · 메일 · DNS · 파일 공유 · 메시지 큐 등). 이 포트는 링크 대신 주소 복사만 줍니다. */
const NON_WEB_PORTS = new Set([
  20, 21, 22, 23, 25, 53, 67, 68, 69, 110, 111, 119, 123, 135, 137, 138, 139, 143, 161, 162, 389, 445, 465, 500, 514, 515, 587, 636, 873,
  989, 990, 993, 995, 1080, 1194, 1433, 1521, 1701, 1723, 1883, 2049, 2181, 2375, 2376, 3306, 3389, 3478, 4369, 5060, 5061, 5222, 5269,
  4222, 5201, 5353, 5432, 5672, 5900, 6379, 6881, 6882, 8883, 9042, 9092, 11211, 25565, 27017, 27018, 28015, 51413, 51820,
]);

/** 기본으로 https를 쓰는 포트(443 계열 · Proxmox 8006 · Synology 5001 …). 아니면 http로 엽니다. */
const HTTPS_PORTS = new Set([443, 4443, 5001, 6443, 7443, 8006, 8443, 8444, 9443, 10443]);

export const defaultScheme = (port: Pick<ContainerPort, "hostPort" | "containerPort">): Scheme => HTTPS_PORTS.has(port.containerPort) || HTTPS_PORTS.has(port.hostPort) ? "https" : "http";
export const otherScheme = (scheme: Scheme): Scheme => scheme === "https" ? "http" : "https";

export interface PortLink {
  url: string;
  scheme: Scheme;
  /** 접속 주소(링크 주소 또는 특정 IP에만 게시된 포트의 그 IP) */
  host: string;
  /** 서버(호스트)에 게시된 포트 */
  port: number;
  /** 특정 IP에만 게시된 포트일 때 그 IP(아니면 null → 백엔드가 링크 주소 설정으로 엽니다) */
  bindIp: string | null;
  tailscale: boolean;
  /** 표시용 `주소:포트` (스킴 · 기본 포트 생략) */
  display: string;
  note: string | null;
}

export interface PortAccess {
  /** 복사할 수 있는 `주소:포트`. 서버 밖에서 접속할 수 없거나 게시하지 않은 포트는 null */
  address: string | null;
  link: PortLink | null;
  /** 링크를 만들지 않은 이유(툴팁 · 안내) */
  reason: string | null;
  /** 이유의 짧은 표시(표의 한 칸) */
  short: string | null;
}

const isLoopback = (ip: string) => ip === "::1" || ip.startsWith("127.");

/** 게시된 포트 하나에 대해 접속 주소 · 링크를 정합니다. */
export function portAccess(container: Pick<ContainerMetrics, "state">, port: ContainerPort, host: LinkHost | null, scheme?: Scheme): PortAccess {
  if (!(port.hostPort > 0)) return { address: null, link: null, reason: null, short: null };
  const bind = (port.hostIp ?? "").trim();
  if (isLoopback(bind)) return { address: null, link: null, reason: `서버 안에서만 열려 있습니다(${bind}). 다른 기기에서는 접속할 수 없어 링크를 만들지 않습니다.`, short: "서버 안에서만 열림" };
  const specific = !WILDCARD.has(bind);
  const target = specific ? bind : host?.host;
  if (!target) return { address: null, link: null, reason: null, short: null };
  const address = `${target.includes(":") ? `[${target}]` : target}:${port.hostPort}`;
  if ((port.protocol || "tcp").toLowerCase() !== "tcp") return { address, link: null, reason: "UDP 포트는 브라우저로 열 수 없습니다.", short: "UDP" };
  if (NON_WEB_PORTS.has(port.containerPort)) return { address, link: null, reason: "웹 포트가 아닌 것으로 보여 링크를 만들지 않았습니다. 주소만 복사할 수 있습니다.", short: "웹 포트 아님" };
  if (container.state !== "running") return { address, link: null, reason: "실행 중인 컨테이너만 열 수 있습니다.", short: "실행 중 아님" };
  const chosen = scheme ?? defaultScheme(port);
  const url = buildUrl(chosen, target, port.hostPort);
  if (!url) return { address, link: null, reason: null, short: null };
  return {
    address,
    reason: null,
    short: null,
    link: {
      url, scheme: chosen, host: target, port: port.hostPort, bindIp: specific ? bind : null,
      tailscale: specific ? isTailscaleHost(bind) : !!host?.tailscale,
      display: url.replace(/^https?:\/\//, "").replace(/\/$/, ""),
      note: specific ? `이 포트는 ${bind} 주소에만 열려 있습니다.` : null,
    },
  };
}

/** 화면의 컨테이너 목록 · 상세가 링크를 만들고 여는 데 쓰는 값 */
export interface LinkContext {
  host: LinkHost | null;
  onOpen: (container: ContainerMetrics, link: PortLink) => void;
}

/** 링크가 하나라도 만들어지는 컨테이너가 있는지(목록 위 안내를 보일지 판단) */
export function hasAnyLink(containers: ContainerMetrics[], host: LinkHost | null): boolean {
  return containers.some((container) => (container.ports ?? []).some((port) => portAccess(container, port, host).link != null));
}

/** 기본 브라우저로 엽니다. 앱에서는 백엔드가 저장된 설정으로 URL을 다시 만들어 열고, 개발용 브라우저에서는 새 탭으로 엽니다. */
export async function openContainerLink(serverId: string, link: PortLink): Promise<string> {
  if (!isDesktop()) { window.open(link.url, "_blank", "noopener,noreferrer"); return link.url; }
  try { return await invoke<string>("open_container_link", { serverId, port: link.port, scheme: link.scheme, bindIp: link.bindIp }); }
  catch (error) { throw new Error(typeof error === "string" ? error : error instanceof Error ? error.message : "브라우저를 열지 못했습니다."); }
}
