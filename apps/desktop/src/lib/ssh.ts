/** SSH 설정 값 검증. 백엔드(Rust `ssh.rs`)가 같은 규칙으로 다시 확인하므로, 여기서는 입력 중에 바로 알려 주기 위한 것입니다. */

export const validSshUser = (user: string) => /^[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}$/.test(user);

/** `sudo docker`처럼 공백으로 나뉜 단어 몇 개(따옴표 · 파이프 · 세미콜론 불가) */
export const validCommandLine = (command: string) => command.length > 0 && command.length <= 120 && command === command.trim() && command.split(" ").length <= 6 && command.split(" ").every((word) => /^[A-Za-z0-9_./=+-]+$/.test(word));

/** 전원 명령은 재시동 · 종료 명령어가 들어 있어야 합니다. */
export const validPowerCommand = (command: string) => validCommandLine(command) && command.split(" ").some((word) => ["reboot", "poweroff", "halt", "shutdown"].includes(word.split("/").pop() ?? ""));

export const validSshHost = (host: string) => host.length > 0 && host.length <= 253 && !host.startsWith("-") && /^[A-Za-z0-9._:%-]+$/.test(host);

export const validTunnelHost = (host: string) => host.length <= 253 && host.includes(".") && !/^[\d.]+$/.test(host)
  && host.split(".").every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label));

/** 빈 값은 "설정 안 함"으로 보고, 올바르면 정수 포트를 돌려줍니다. 잘못되면 null. */
export function parseSshPort(value: string): number | undefined | null {
  const text = value.trim();
  if (text === "") return undefined;
  const port = Number(text);
  return Number.isInteger(port) && port >= 1 && port <= 65535 ? port : null;
}
