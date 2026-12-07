import { useEffect, useState, type ReactNode } from "react";

/** macOS 설정/시트에서 쓰는 폼 요소 (Claude Design의 AddServer · Settings 보드와 같은 규격) */
export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean }) {
  return <button type="button" role="switch" aria-checked={checked} aria-label={label} disabled={disabled} className={`switch ${checked ? "is-on" : ""}`} onClick={() => onChange(!checked)}><span/></button>;
}

export function Group({ title, children, note }: { title?: string; children: ReactNode; note?: ReactNode }) {
  return <div className="form-section">
    {title && <div className="form-title">{title}</div>}
    <div className="form-group">{children}</div>
    {note && <p className="form-note">{note}</p>}
  </div>;
}

export function Row({ label, htmlFor, children, align = "between" }: { label?: ReactNode; htmlFor?: string; children: ReactNode; align?: "between" | "field" }) {
  return <div className={`form-row ${align === "field" ? "is-field" : ""}`}>
    {label != null && (htmlFor ? <label htmlFor={htmlFor}>{label}</label> : <span className="form-label">{label}</span>)}
    {children}
  </div>;
}

export function PopupSelect({ value, onChange, options, label }: { value: string | number; onChange: (value: string) => void; options: Array<{ value: string | number; label: string }>; label: string }) {
  return <span className="popup">
    <select aria-label={label} value={value} onChange={(event) => onChange(event.target.value)}>{options.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}</select>
    <svg width="10" height="12" viewBox="0 0 10 12" fill="none" stroke="currentColor" strokeWidth="1.3" aria-hidden="true"><polyline points="2.5,4.5 5,2 7.5,4.5"/><polyline points="2.5,7.5 5,10 7.5,7.5"/></svg>
  </span>;
}

/** 입력하는 동안은 로컬 값만 바꾸고, 포커스를 잃거나 Enter를 누르면 한 번에 확정합니다. */
export function CommitInput({ id, value, onCommit, type = "text", min, max, placeholder, className, label }: { id?: string; value: string | number; onCommit: (value: string) => void; type?: "text" | "number"; min?: number; max?: number; placeholder?: string; className?: string; label?: string }) {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => { setDraft(String(value)); }, [value]);
  const commit = () => { if (draft !== String(value)) onCommit(draft); };
  return <input id={id} className={className} type={type} min={min} max={max} placeholder={placeholder} aria-label={label} autoComplete="off" spellCheck={false} value={draft} onChange={(event) => setDraft(event.target.value)} onBlur={commit} onKeyDown={(event) => { if (event.key === "Enter") (event.target as HTMLInputElement).blur(); }}/>;
}
