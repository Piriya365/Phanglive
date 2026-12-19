import { useEffect, useRef, useState, type ReactNode } from 'react';
import { CHANGED } from './api';

export function useNow(intervalMs = 1000): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), intervalMs);
    return () => clearInterval(t);
  }, [intervalMs]);
  return now;
}

/** Load data, refresh on an interval, and expose reload(). */
/** Asks again every `intervalMs`, and right away when something was changed (see `changed`). */
export function usePoll<T>(load: () => Promise<T>, intervalMs: number, deps: unknown[] = []) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const loadRef = useRef(load);
  loadRef.current = load;
  const asked = useRef(0);
  const shown = useRef({ n: 0, text: '' });
  const reload = async () => {
    const n = ++asked.current;
    try {
      const v = await loadRef.current();
      // An answer that was overtaken by a later one is old.
      if (n < shown.current.n) return;
      const text = JSON.stringify(v) ?? '';
      // The same again: nothing to draw.
      if (text !== shown.current.text || !shown.current.n) setData(v);
      shown.current = { n, text };
      setError(null);
    } catch (e) {
      if (n >= shown.current.n) setError(e instanceof Error ? e.message : String(e));
    }
  };
  useEffect(() => {
    // What was asked for another channel (say) no longer counts.
    shown.current = { n: asked.current + 1, text: '' };
    reload();
    // Nothing is asked while nobody can see it.
    const back = () => { if (!document.hidden) reload(); };
    const t = intervalMs > 0 ? setInterval(back, intervalMs) : undefined;
    // At once after something was changed anywhere in the app, and on coming back to it.
    window.addEventListener(CHANGED, back);
    window.addEventListener('focus', back);
    document.addEventListener('visibilitychange', back);
    return () => {
      clearInterval(t);
      window.removeEventListener(CHANGED, back);
      window.removeEventListener('focus', back);
      document.removeEventListener('visibilitychange', back);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);
  return { data, error, reload };
}

// ---- toasts ----
type Toast = { id: number; text: string; kind: 'ok' | 'error' | 'info'; undo?: () => void };
let pushToast: (t: Omit<Toast, 'id'>) => void = () => {};
export function toast(text: string, kind: Toast['kind'] = 'ok', undo?: () => void) {
  pushToast({ text, kind, undo });
}
export function Toaster() {
  const [list, setList] = useState<Toast[]>([]);
  useEffect(() => {
    let n = 0;
    pushToast = (t) => {
      const id = ++n;
      setList((l) => [...l, { ...t, id }]);
      setTimeout(() => setList((l) => l.filter((x) => x.id !== id)), t.undo ? 8000 : 4200);
    };
  }, []);
  return (
    <div className="toaster" role="status">
      {list.map((t) => (
        <div key={t.id} className={`toast toast-${t.kind}`}>
          {t.text}
          {t.undo ? <button onClick={() => { t.undo!(); setList((l) => l.filter((x) => x.id !== t.id)); }}>เลิกทำ</button> : null}
        </div>
      ))}
    </div>
  );
}

export function Modal({ title, children, onClose, wide }: { title: string; children: ReactNode; onClose: () => void; wide?: boolean }) {
  useEscape(onClose);
  return (
    <div className="modal-back" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className={`modal ${wide ? 'modal-wide' : ''}`} role="dialog" aria-label={title}>
        <div className="modal-head">
          <h3>{title}</h3>
          <button className="icon-btn" onClick={onClose} aria-label="ปิด">
            ✕
          </button>
        </div>
        <div className="modal-body">{children}</div>
      </div>
    </div>
  );
}

function useEscape(fn: () => void) {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    const on = (e: KeyboardEvent) => e.key === 'Escape' && ref.current();
    window.addEventListener('keydown', on);
    return () => window.removeEventListener('keydown', on);
  }, []);
}

export function Switch({ on, label, disabled, title, onChange }: { on: boolean; label: string; disabled?: boolean; title?: string; onChange: (v: boolean) => void }) {
  return <input type="checkbox" role="switch" className="switch" aria-label={label} title={title} checked={on} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />;
}

/** One choice out of a few: a row of pills (links when `href` is given). */
export function Pills<T extends string>({ items, value, onPick, href, label, disabled }: {
  items: { key: T; label: ReactNode }[]; value: T; label: string; onPick?: (k: T) => void; href?: (k: T) => string; disabled?: boolean;
}) {
  return (
    <nav className="pills" aria-label={label}>
      {items.map((i) => href
        ? <a key={i.key} href={href(i.key)} className={i.key === value ? 'on' : ''} aria-current={i.key === value ? 'page' : undefined}>{i.label}</a>
        : <button key={i.key} type="button" className={i.key === value ? 'on' : ''} aria-pressed={i.key === value} disabled={disabled} onClick={() => onPick?.(i.key)}>{i.label}</button>)}
    </nav>
  );
}

/** A list to choose from, in the app's own look on both Mac and Windows. */
export function Select<T extends string>({ items, value, onPick, label, disabled, placeholder = 'เลือก' }: {
  items: { key: T; label: string; hint?: string }[]; value: T; onPick: (k: T) => void; label: string; disabled?: boolean; placeholder?: string;
}) {
  const on = items.find((i) => i.key === value);
  return (
    <Pop className="menu options" button={(open, toggle) => (
      <button type="button" className={`select ${open ? 'open' : ''}`} aria-label={`${label}: ${on?.label ?? placeholder}`} aria-haspopup="listbox" aria-expanded={open} disabled={disabled} onClick={toggle}
        onKeyDown={(e) => { if (!open && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { e.preventDefault(); toggle(); } }}>
        <span className={`truncate ${on ? '' : 'muted'}`}>{on?.label ?? placeholder}</span>{Icon.down}
      </button>
    )}>
      {(close) => <Options items={items} value={value} label={label} pick={(k, back) => { close(); back?.focus(); if (k !== value) onPick(k); }} />}
    </Pop>
  );
}
function Options<T extends string>({ items, value, label, pick }: { items: { key: T; label: string; hint?: string }[]; value: T; label: string; pick: (k: T, back?: HTMLElement | null) => void }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const all = box.current?.querySelectorAll('button');
    (box.current?.querySelector<HTMLElement>('[aria-selected=true]') ?? all?.[0])?.focus();
  }, []);
  const move = (e: React.KeyboardEvent) => {
    const all = [...(box.current?.querySelectorAll('button') ?? [])];
    const at = all.indexOf(document.activeElement as HTMLButtonElement);
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    all[Math.min(all.length - 1, Math.max(0, to))]?.focus();
  };
  return (
    <div ref={box} role="listbox" aria-label={label} onKeyDown={move}>
      {items.map((i) => (
        <button key={i.key} type="button" role="option" aria-selected={i.key === value} onClick={(e) => pick(i.key, e.currentTarget.closest('.pop-wrap')?.querySelector<HTMLElement>('.select'))}>
          <span>{i.label}{i.hint ? <span className="muted small block">{i.hint}</span> : null}</span>{i.key === value ? Icon.check : null}
        </button>
      ))}
    </div>
  );
}

/** A button that opens something under it; a click outside or Esc closes it. */
export function Pop({ button, className = '', children }: { button: (open: boolean, toggle: () => void) => ReactNode; className?: string; children: (close: () => void) => ReactNode }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const out = (e: Event) => { if (!box.current?.contains(e.target as Node)) setOpen(false); };
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { setOpen(false); box.current?.querySelector('button')?.focus(); } };
    window.addEventListener('pointerdown', out);
    window.addEventListener('keydown', esc);
    return () => { window.removeEventListener('pointerdown', out); window.removeEventListener('keydown', esc); };
  }, [open]);
  return (
    <div className="pop-wrap" ref={box}>
      {button(open, () => setOpen(!open))}
      {open ? <div className={`pop ${className}`}>{children(() => setOpen(false))}</div> : null}
    </div>
  );
}

/** The "…" button with its choices. */
export function More({ label, children }: { label: string; children: ReactNode }) {
  return (
    <Pop className="menu" button={(open, toggle) => <button className={`btn icon ${open ? 'on' : ''}`} aria-label={label} aria-expanded={open} onClick={toggle}>{Icon.dots}</button>}>
      {(close) => <MenuBody close={close}>{children}</MenuBody>}
    </Pop>
  );
}
function MenuBody({ close, children }: { close: () => void; children: ReactNode }) {
  return <div style={{ display: 'contents' }} onClick={close}>{children}</div>;
}

export function Notice({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return <div className="notice">{Icon.warn}<span>{children}</span>{action}</div>;
}

// ---- pictures of channels and people ----

const A = 'currentColor';
const O = 'var(--primary)';
/** The pictures a channel can have. The names are saved, so keep them. */
export const TILES: Record<string, { label: string; art: ReactNode }> = {
  shirt: { label: 'เสื้อผ้า', art: <><path fill={A} d="M17 8 4 14l5 10 4-2v20h22V22l4 2 5-10-13-6c-2 4-12 4-14 0z" /><rect x="11" y="26" width="26" height="4.5" rx="2.2" fill={O} /></> },
  basket: { label: 'ตะกร้า', art: <><path d="M15 21 22 7M33 21 26 7" stroke={O} strokeWidth="4" strokeLinecap="round" fill="none" /><path fill={A} d="M6 20h36l-4 22H10z" /><path d="M18 26v10M24 26v10M30 26v10" stroke="var(--up)" strokeWidth="2.4" strokeLinecap="round" /></> },
  pot: { label: 'อาหาร', art: <><path d="M16 12c-3-3 3-4 0-8M24 12c-3-3 3-4 0-8M32 12c-3-3 3-4 0-8" stroke={O} strokeWidth="2.6" strokeLinecap="round" fill="none" /><rect x="3" y="17" width="42" height="4" rx="2" fill={A} /><path fill={A} d="M8 21h32v15a6 6 0 0 1-6 6H14a6 6 0 0 1-6-6z" /></> },
  box: { label: 'กล่องของ', art: <><path fill={O} d="m24 5 17 8-17 8-17-8z" /><path fill={A} d="M6 16l16.6 8v20L6 36zM42 16l-16.6 8v20L42 36z" /></> },
  bottle: { label: 'ความงาม', art: <><rect x="19" y="4" width="10" height="9" rx="2" fill={O} /><path fill={A} d="M17 15h14a7 7 0 0 1 5 7v18a4 4 0 0 1-4 4H16a4 4 0 0 1-4-4V22a7 7 0 0 1 5-7z" /><rect x="17" y="26" width="14" height="9" rx="2" fill="var(--up)" /></> },
  phone: { label: 'ไอที', art: <><rect x="12" y="4" width="24" height="40" rx="5" fill={A} /><rect x="16" y="10" width="16" height="25" rx="1.5" fill="var(--up)" /><path fill={O} d="m21 17 9 5.5-9 5.5z" /></> },
  home: { label: 'ของใช้ในบ้าน', art: <><path fill={O} d="M24 5 3 22l3 4 18-14 18 14 3-4z" /><path fill={A} d="m24 16 15 11.5V43H28V32h-8v11H9V27.5z" /></> },
  heart: { label: 'สุขภาพ', art: <><path fill={A} d="M24 42C8 31 4 24 4 17a10 10 0 0 1 20-3 10 10 0 0 1 20 3c0 7-4 14-20 25z" /><path d="M24 18v14M17 25h14" stroke={O} strokeWidth="4.5" strokeLinecap="round" /></> },
  star: { label: 'รีวิว', art: <><path fill={A} d="m24 3 6.3 13.2L45 18l-10.6 10L37 43l-13-7-13 7 2.6-15L3 18l14.7-1.800z" /><circle cx="24" cy="25" r="5" fill={O} /></> },
  paw: { label: 'สัตว์เลี้ยง', art: <><path fill={A} d="M24 23c8 0 13 8 13 13 0 4-3 6-6 6s-4-1.5-7-1.500S20 42 17 42s-6-2-6-6c0-5 5-13 13-13z" /><ellipse cx="8" cy="21" rx="4" ry="5.5" fill={O} /><ellipse cx="18" cy="12" rx="4.5" ry="6" fill={O} /><ellipse cx="30" cy="12" rx="4.5" ry="6" fill={O} /><ellipse cx="40" cy="21" rx="4" ry="5.5" fill={O} /></> },
};

/** A channel's picture: the one chosen in the app, else its TikTok picture, else its first letter. */
export function Tile({ name, icon, photo, size }: { name: string; icon?: string; photo?: string; size: number }) {
  const t = icon ? TILES[icon] : undefined;
  if (!icon && photo) return <div className="tile" style={{ width: size, height: size }} aria-hidden><img src={photo} alt="" /></div>;
  return (
    <div className="tile" style={{ width: size, height: size, fontSize: size * 0.42 }} aria-hidden>
      {t ? <svg viewBox="0 0 48 48">{t.art}</svg> : <span className="letter">{firstLetter(name)}</span>}
    </div>
  );
}
// A Thai name can start with a vowel that is written before its consonant.
const firstLetter = (n: string) => (n.replace(/^[@\s]+/, '').match(/^[เแโใไ]?[^\s]/u)?.[0] ?? '?').toUpperCase();

/** Marks a channel as a favourite. */
export function Star({ on, name, disabled, onChange }: { on: boolean; name: string; disabled?: boolean; onChange: (on: boolean) => void }) {
  const t = on ? `เอาดาวของ ${name} ออก` : `ปักดาวให้ ${name} จะอยู่บนสุดเสมอ`;
  return <button type="button" className={`star ${on ? 'on' : ''}`} aria-pressed={on} aria-label={t} title={t} disabled={disabled} onClick={() => onChange(!on)}>
    <svg viewBox="0 0 24 24" width="20" height="20" strokeWidth="1.8" strokeLinejoin="round"><path d="m12 3.6 2.6 5.3 5.8.8-4.200 4.100 1 5.800-5.200-2.700-5.200 2.700 1-5.800-4.200-4.100 5.800-.8z" /></svg>
  </button>;
}

/** A person: their photo, else a plain figure. Orange while they are on camera. */
export function Face({ src, size, on }: { src?: string; size: number; on?: boolean }) {
  return (
    <span className={`face ${on ? 'on' : ''}`} style={{ width: size, height: size }} aria-hidden>
      {src ? <img src={src} alt="" /> : (
        <svg viewBox="0 0 48 48"><path fill="var(--dark)" d="M8 48c1-9 8-13 16-13s15 4 16 13z" /><rect x="20.5" y="26" width="7" height="12" rx="3.5" fill="#fff" /><ellipse cx="24" cy="21" rx="8.5" ry="10" fill="#fff" /><path fill="var(--dark)" d="M14.5 20c-.5-8 4-11.5 9.5-11.500S34 12 33.5 20c-2-1-4-3-5-6-3 3.5-9 5-14 6z" /></svg>
      )}
    </span>
  );
}

export function Confirm({ title, text, confirmLabel, danger, onConfirm, onClose }: {
  title: string; text: ReactNode; confirmLabel: string; danger?: boolean; onConfirm: () => void | Promise<void>; onClose: () => void;
}) {
  const [busy, setBusy] = useState(false);
  return (
    <Modal title={title} onClose={onClose}>
      <div className="muted" style={{ marginBottom: 20 }}>{text}</div>
      <div className="row end gap">
        <button className="btn ghost" onClick={onClose} disabled={busy}>ยกเลิก</button>
        <button
          className={`btn ${danger ? 'danger' : 'primary'}`}
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              await onConfirm();
              onClose();
            } finally {
              setBusy(false);
            }
          }}
        >
          {confirmLabel}
        </button>
      </div>
    </Modal>
  );
}

export function Empty({ icon, title, text, action }: { icon: ReactNode; title: string; text: string; action?: ReactNode }) {
  return (
    <div className="empty">
      <div className="empty-icon">{icon}</div>
      <div className="empty-title">{title}</div>
      <div className="muted">{text}</div>
      {action ? <div style={{ marginTop: 16 }}>{action}</div> : null}
    </div>
  );
}

export function Badge({ tone, children }: { tone: 'live' | 'ok' | 'warn' | 'error' | 'muted' | 'info'; children: ReactNode }) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

/** Small inline icons drawn with SVG (no third-party artwork). */
export const Icon = {
  dots: <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor"><circle cx="5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="19" cy="12" r="1.6"/></svg>,
  sliders: <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"><path d="M3 8h4M13 8h8M3 16h10M19 16h2"/><circle cx="10" cy="8" r="2.5"/><circle cx="16" cy="16" r="2.5"/></svg>,
  warn: <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinejoin="round" strokeLinecap="round"><path d="M12 4 2.5 20h19z"/><path d="M12 10.500v4M12 17.300v.1"/></svg>,
  down2: <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="M12 4v11M7 11l5 5 5-5M4 20h16"/></svg>,
  send: <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round"><path d="M21 3 3 10.500l7.5 3L14 21z"/></svg>,
  pencil: <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round"><path d="m4 20 1-5L16 4l4 4L9 19z"/></svg>,
  refresh: <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="M20 11a8 8 0 0 0-14.500-3.500L4 9M4 4v5h5M4 13a8 8 0 0 0 14.500 3.500L20 15M20 20v-5h-5"/></svg>,
  grip: <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"><path d="M5 6.500h14M5 12h14M5 17.500h14"/></svg>,
  minus: <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2.2"><path d="M5 12h14"/></svg>,
  check: <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12.5 4.5 4.500L19 7.5"/></svg>,
  grid: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>
  ),
  film: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4"/></svg>
  ),
  chart: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2"><path d="M4 20V10M10 20V4M16 20v-7M22 20H2"/></svg>
  ),
  gear: (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="2"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>
  ),
  plus: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2.4"><path d="M12 5v14M5 12h14"/></svg>
  ),
  play: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor"><path d="M7 4.5v15a1 1 0 0 0 1.5.86l12.5-7.5a1 1 0 0 0 0-1.72L8.5 3.64A1 1 0 0 0 7 4.5z"/></svg>
  ),
  stop: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor"><rect x="6" y="6" width="12" height="12" rx="2"/></svg>
  ),
  pin: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2"><path d="M12 17v5M5 17h14l-2-4V5H7v8z"/></svg>
  ),
  key: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2"><circle cx="7.5" cy="15.5" r="4.5"/><path d="m10.5 12.5 9-9M17 6l2.5 2.5M15 8l2 2"/></svg>
  ),
  chat: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2"><path d="M21 12a8 8 0 0 1-11.6 7.1L4 21l1.9-5.4A8 8 0 1 1 21 12z"/></svg>
  ),
  user: (
    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="2"><circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/></svg>
  ),
  list: (
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2"><path d="M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"/></svg>
  ),
  up: <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2.4"><path d="m6 15 6-6 6 6"/></svg>,
  down: <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2.4"><path d="m6 9 6 6 6-6"/></svg>,
  trash: (
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="2"><path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6"/></svg>
  ),
  back: <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2.4"><path d="m15 18-6-6 6-6"/></svg>,
};

export function Logo() {
  return (
    <svg viewBox="0 0 40 40" width="30" height="30" aria-hidden>
      <rect width="40" height="40" rx="9" fill="var(--primary)" />
      <path d="M7 12h17M7 20h17M7 28h17" stroke="var(--text)" strokeWidth="3.6" strokeLinecap="round" />
      <path d="m24 12.5 11 7.5-11 7.500z" fill="var(--text)" />
    </svg>
  );
}
