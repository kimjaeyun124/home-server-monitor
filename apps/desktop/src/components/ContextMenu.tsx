import { useEffect, useLayoutEffect, useRef, useState } from "react";

export type MenuEntry =
  | { type?: "item"; label: string; onSelect: () => void; disabled?: boolean; danger?: boolean; /** 비활성 이유 등 보조 설명 */ hint?: string }
  | { type: "sep" }
  | { type: "note"; text: string };

interface ContextMenuProps {
  /** 화면 좌표(뷰포트 기준). 메뉴가 화면 밖으로 나가면 안쪽으로 밀어 넣습니다. */
  x: number;
  y: number;
  entries: MenuEntry[];
  label: string;
  onClose: () => void;
}

/** macOS 메뉴처럼 동작하는 작은 메뉴: 바깥을 누르거나 Esc · 창 포커스를 잃으면 닫히고, ↑ ↓ 로 항목을 옮깁니다. */
export function ContextMenu({ x, y, entries, label, onClose }: ContextMenuProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const { width, height } = element.getBoundingClientRect();
    setPosition({ left: Math.max(8, Math.min(x, window.innerWidth - width - 8)), top: Math.max(8, Math.min(y, window.innerHeight - height - 8)) });
  }, [x, y, entries.length]);

  useEffect(() => {
    ref.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const onPointer = (event: PointerEvent) => { if (!ref.current?.contains(event.target as Node)) onClose(); };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") { event.preventDefault(); onClose(); return; }
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      const buttons = Array.from(ref.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []);
      if (!buttons.length) return;
      const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
      buttons[(index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length].focus();
    };
    window.addEventListener("pointerdown", onPointer, true);
    window.addEventListener("keydown", onKey);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("pointerdown", onPointer, true);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  return <div className="ctx-menu" role="menu" aria-label={label} ref={ref} style={position} onContextMenu={(event) => event.preventDefault()}>
    {entries.map((entry, index) => {
      if (entry.type === "sep") return <div className="ctx-sep" role="separator" key={index}/>;
      if (entry.type === "note") return <div className="ctx-note" key={index}>{entry.text}</div>;
      return <button key={index} role="menuitem" className={`ctx-item ${entry.danger ? "is-danger" : ""}`} disabled={entry.disabled} title={entry.hint} onClick={() => { onClose(); entry.onSelect(); }}>
        <span>{entry.label}</span>{entry.hint && <small>{entry.hint}</small>}
      </button>;
    })}
  </div>;
}
