import { useEffect, useRef } from "react";
import { Terminal, type ITheme } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import "@xterm/xterm/css/xterm.css";
import { attachTerminal, resizeTerminal, subscribeTerminal, writeTerminal, type TerminalSession } from "../lib/terminal";

/** 터미널 배경 · 글자색은 디자인 값(밝게 #FBFBFB / 어둡게 #191919)이고 ANSI 색은 macOS 터미널의 기본 팔레트를 따릅니다. */
const LIGHT: ITheme = {
  background: "#FBFBFB", foreground: "#1D1D1F", cursor: "#1D1D1F", cursorAccent: "#FBFBFB", selectionBackground: "rgba(0, 98, 204, 0.28)",
  black: "#000000", red: "#C23621", green: "#25A624", yellow: "#999900", blue: "#492EE1", magenta: "#B93DB9", cyan: "#00A2B2", white: "#BFBFBF",
  brightBlack: "#666666", brightRed: "#E50000", brightGreen: "#00A600", brightYellow: "#8A8A00", brightBlue: "#0000E5", brightMagenta: "#B200B2", brightCyan: "#00A5B2", brightWhite: "#4D4D4D",
};
const DARK: ITheme = {
  background: "#191919", foreground: "#E5E5E5", cursor: "#E5E5E5", cursorAccent: "#191919", selectionBackground: "rgba(77, 163, 255, 0.35)",
  black: "#000000", red: "#E5534B", green: "#4CD964", yellow: "#E5C07B", blue: "#6C8EFF", magenta: "#D16CD1", cyan: "#4FD1D9", white: "#E5E5E5",
  brightBlack: "#7F7F7F", brightRed: "#FF6B63", brightGreen: "#6BE57B", brightYellow: "#F2D58D", brightBlue: "#8DA8FF", brightMagenta: "#E58CE5", brightCyan: "#7FE5EA", brightWhite: "#FFFFFF",
};

const dark = () => window.matchMedia("(prefers-color-scheme: dark)").matches;
export const terminalBackground = () => (dark() ? DARK : LIGHT).background as string;

interface TerminalViewProps {
  session: TerminalSession;
  /** 이 탭이 보이는 중인지(패널이 열려 있고 선택된 탭) */
  active: boolean;
  fontFamily: string;
  fontSize: number;
  /** 세션이 끝난 뒤 Return 키를 누르면 같은 곳에 다시 연결합니다. */
  onReconnect: (session: TerminalSession) => void;
  /** 셸이 보낸 제목(OSC)이 바뀌면 알립니다. */
  onTitle: (id: number, title: string) => void;
}

const family = (name: string) => `"${name.replace(/"/g, "")}", ui-monospace, Menlo, monospace`;

/** 세션 하나를 그리는 xterm 화면. 탭을 오가거나 패널을 숨겨도 화면 내용이 남도록 세션이 있는 동안 계속 마운트해 둡니다. */
export function TerminalView({ session, active, fontFamily, fontSize, onReconnect, onTitle }: TerminalViewProps) {
  const host = useRef<HTMLDivElement>(null);
  const term = useRef<Terminal | null>(null);
  const fit = useRef<FitAddon | null>(null);
  const exited = useRef<number | null>(session.exitCode);
  const callbacks = useRef({ onReconnect, onTitle, session });
  callbacks.current = { onReconnect, onTitle, session };
  const activeRef = useRef(active);
  activeRef.current = active;

  useEffect(() => {
    const element = host.current;
    if (!element) return;
    const terminal = new Terminal({
      allowProposedApi: true,
      cursorBlink: true,
      fontFamily: family(fontFamily),
      fontSize,
      lineHeight: 1.3,
      scrollback: 5000,
      theme: dark() ? DARK : LIGHT,
      macOptionIsMeta: false,
    });
    const fitAddon = new FitAddon();
    terminal.loadAddon(fitAddon);
    // 한글 등 넓은 글자의 폭을 유니코드 11 규칙으로 계산합니다.
    terminal.loadAddon(new Unicode11Addon());
    terminal.unicode.activeVersion = "11";
    // 앱 단축키(⌘T 새 탭 · ⌘, 설정 · ⌃Tab 탭 전환 등)는 터미널이 가로채지 않고 앱이 받게 합니다.
    terminal.attachCustomKeyEventHandler((event) => !(event.type === "keydown" && ((event.metaKey && !event.altKey && ["t", "w", "n", ",", "j"].includes(event.key.toLowerCase())) || (event.ctrlKey && (event.key === "Tab" || event.key === "`")))));
    terminal.open(element);
    term.current = terminal;
    fit.current = fitAddon;

    const id = session.id;
    let disposed = false;
    let live = false;
    const pending: Uint8Array[] = [];
    const unsubscribe: Array<() => void> = [];

    const exitNotice = (code: number) => {
      exited.current = code;
      terminal.write(`\r\n\x1b[2m[연결 종료됨 (코드 ${code}) · Return 키로 다시 연결]\x1b[0m\r\n`);
    };

    // 입력과 크기 변경을 백엔드로 보냅니다. 끝난 세션에서는 Return이 재연결입니다.
    const dataSub = terminal.onData((data) => {
      if (exited.current != null) { if (data === "\r") callbacks.current.onReconnect(callbacks.current.session); return; }
      void writeTerminal(id, data).catch(() => undefined);
    });
    const resizeSub = terminal.onResize(({ cols, rows }) => { if (exited.current == null) void resizeTerminal(id, cols, rows).catch(() => undefined); });
    const titleSub = terminal.onTitleChange((title) => callbacks.current.onTitle(id, title));

    void (async () => {
      try {
        // 구독을 먼저 걸고 지난 출력을 받은 뒤, 그 사이에 도착한 출력을 이어 씁니다.
        const stop = await subscribeTerminal(id, (bytes) => { if (live) terminal.write(bytes); else pending.push(bytes); }, (code) => { if (live) exitNotice(code); else exited.current = code; });
        if (disposed) { stop(); return; }
        unsubscribe.push(stop);
        const attached = await attachTerminal(id);
        if (disposed) return;
        if (attached.replay.length) terminal.write(attached.replay);
        for (const chunk of pending) if (chunk.length) terminal.write(chunk);
        pending.length = 0;
        live = true;
        if (attached.exitCode != null) exitNotice(attached.exitCode);
        else if (exited.current != null) exitNotice(exited.current);
        fitAddon.fit();
        void resizeTerminal(id, terminal.cols, terminal.rows).catch(() => undefined);
        if (activeRef.current) terminal.focus();
      } catch { /* 세션이 이미 사라졌습니다. 목록 갱신이 탭을 정리합니다. */ }
    })();

    let frame = 0;
    const refit = () => {
      window.cancelAnimationFrame(frame);
      frame = window.requestAnimationFrame(() => { if (element.clientWidth > 0 && element.clientHeight > 0) fitAddon.fit(); });
    };
    const observer = new ResizeObserver(refit);
    observer.observe(element);

    const scheme = window.matchMedia("(prefers-color-scheme: dark)");
    const onScheme = () => { terminal.options.theme = dark() ? DARK : LIGHT; };
    scheme.addEventListener("change", onScheme);

    return () => {
      disposed = true;
      window.cancelAnimationFrame(frame);
      observer.disconnect();
      scheme.removeEventListener("change", onScheme);
      unsubscribe.forEach((stop) => stop());
      dataSub.dispose(); resizeSub.dispose(); titleSub.dispose();
      terminal.dispose();
      term.current = null; fit.current = null;
    };
    // 세션이 바뀌면(다른 id) 화면도 새로 만듭니다. 글꼴 변경은 아래 효과에서 반영합니다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.id]);

  useEffect(() => {
    const terminal = term.current;
    if (!terminal) return;
    terminal.options.fontFamily = family(fontFamily);
    terminal.options.fontSize = fontSize;
    fit.current?.fit();
  }, [fontFamily, fontSize]);

  // 탭이 보이게 되면 크기를 다시 맞추고 입력 포커스를 줍니다(숨겨져 있는 동안은 크기를 잴 수 없습니다).
  useEffect(() => {
    if (!active) return;
    const frame = window.requestAnimationFrame(() => {
      fit.current?.fit();
      term.current?.refresh(0, Math.max(0, term.current.rows - 1));
      term.current?.focus();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [active]);

  return <div className={`terminal-view ${active ? "is-active" : ""}`} ref={host} role="tabpanel" aria-label={`터미널 ${session.id}`} hidden={!active}/>;
}
