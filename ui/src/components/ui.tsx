import type { ComponentChildren } from 'preact';
import { useEffect, useState } from 'preact/hooks';
import { Link } from '../lib/router';
import { getTheme, isDark, setTheme } from '../lib/theme';
import { auth } from '../lib/api';

const P: Record<string, string> = {
  chevron: 'm7 10 5 5 5-5', x: 'M6 6l12 12M18 6 6 18', plus: 'M12 5v14M5 12h14', back: 'M19 12H5M11 6l-6 6 6 6', arrow: 'M5 12h14M13 6l6 6-6 6',
  filter: 'M4 6h16M7 12h10M10 18h4', search: 'M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-3.5-3.5', moon: 'M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z',
  sun: 'M12 4V2M12 22v-2M4 12H2M22 12h-2M5.6 5.6 4.2 4.2M19.8 19.8l-1.4-1.4M5.6 18.4l-1.4 1.4M19.8 4.2l-1.4 1.4M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z',
  calendar: 'M3 5h18v16H3zM3 10h18M8 3v4M16 3v4', layers: 'M12 3 3 8l9 5 9-5-9-5zM3 13l9 5 9-5', trash: 'M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3',
  upload: 'M12 16V4M7 9l5-5 5 5M4 20h16', download: 'M12 4v12M7 11l5 5 5-5M4 20h16', chart: 'M4 20V10M10 20V4M16 20v-7M22 20H2', mail: 'M4 6h16v12H4zM4 7l8 6 8-6',
  check: 'M5 12l5 5 9-10', gear: 'M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-2.8 1.2V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-2.9-1.2l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0-1.2-2.9H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.2-2.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1A1.7 1.7 0 0 0 10 3.1V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 2.9 1.2l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0 1.2 2.9H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z',
  copy: 'M9 9h11v11H9zM5 15H4V4h11v1', info: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8h.01', external: 'M14 4h6v6M20 4l-9 9M19 14v6H4V5h6', expand: 'M4 9V4h5M20 15v5h-5M4 4l6 6M20 20l-6-6',
};
export function Icon({ name, size = 16, stroke = 1.8 }: { name: keyof typeof P | string; size?: number; stroke?: number }) {
  return <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width={stroke} stroke-linecap="round" stroke-linejoin="round"><path d={P[name]} /></svg>;
}

export function ThemeToggle() {
  const [, force] = useState(0);
  return <button class="btn btn-icon" aria-label={isDark() ? 'Switch to light theme' : 'Switch to dark theme'} onClick={() => {
    const next = isDark() ? 'light' : 'dark'; setTheme(next); force((n) => n + 1);
    auth.updateMe({ theme: next }).catch(() => {});
  }}><Icon name={isDark() ? 'sun' : 'moon'} /></button>;
}
export { getTheme };

let avatarUrl: string | null = null;
let avatarFailed = false;
/** Set once /api/auth/me loads; the top bar shows the Gravatar instead of initials when there is one. */
export function setAvatar(url: string | null) { if (url !== avatarUrl) avatarFailed = false; avatarUrl = url; }

/** Oxide Analytics mark: an "O" with a live data point breaking out of it. Colours follow the theme. */
export function Logo({ size = 28 }: { size?: number }) {
  return <svg class="logo" width={size} height={size} viewBox="0 0 48 48" aria-hidden="true">
    <rect width="48" height="48" rx="12" fill="#4F46E5" />
    <path d="M34.49 23.45A10.5 10.5 0 1 1 24.55 13.51" fill="none" stroke="#fff" stroke-width="4.5" stroke-linecap="round" />
    <circle cx="31.42" cy="16.58" r="3" fill="#fff" />
  </svg>;
}

export function TopBar({ children, initials }: { children?: ComponentChildren; initials?: string }) {
  const [, setBroken] = useState(false);
  return <header class="topbar"><div class="topbar-in">
    <Link href="/sites" aria-label="All sites" style={{ textDecoration: 'none' }}><Logo /></Link>
    {children}
    <div class="spacer" />
    <span class="hide-sm"><ThemeToggle /></span>
    {initials && <Link href="/settings" class="btn btn-icon" aria-label="Account settings" style={{ borderRadius: '50%', width: 34, height: 34, fontSize: 12, fontWeight: 600, color: 'var(--ink2)', background: 'var(--chip)', overflow: 'hidden', padding: 0 }}>{avatarUrl && !avatarFailed ? <img src={avatarUrl} alt="" width={34} height={34} style={{ display: 'block', width: '100%', height: '100%', objectFit: 'cover' }} onError={() => { avatarFailed = true; setBroken(true); }} /> : initials}</Link>}
  </div></header>;
}

export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (v: boolean) => void; label: string; disabled?: boolean }) {
  return <button type="button" class="switch" role="switch" aria-checked={checked} aria-label={label} disabled={disabled} onClick={() => onChange(!checked)}><span /></button>;
}

export function Dialog({ title, onClose, children, wide, footer, head }: { title: string; onClose: () => void; children: ComponentChildren; wide?: boolean; footer?: ComponentChildren; head?: ComponentChildren }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose(); };
    document.addEventListener('keydown', k); document.body.style.overflow = 'hidden';
    return () => { document.removeEventListener('keydown', k); document.body.style.overflow = ''; };
  }, []);
  return <div class="overlay" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
    <div class={'dialog' + (wide ? ' dialog-wide' : '')} role="dialog" aria-modal="true" aria-label={title}>
      <div class="dialog-head">
        <h2 class="display" style={{ flex: 1, minWidth: 200, fontSize: 20, fontWeight: 600 }}>{title}</h2>
        {head}
        <button class="btn btn-ghost btn-icon" aria-label="Close" onClick={onClose} autoFocus><Icon name="x" /></button>
      </div>
      {children}
      {footer && <div class="dialog-foot">{footer}</div>}
    </div>
  </div>;
}

let toastSet: ((m: string | null) => void) | null = null;
export function toast(m: string) { toastSet?.(m); }
export function Toaster() {
  const [m, setM] = useState<string | null>(null);
  useEffect(() => { toastSet = setM; return () => { toastSet = null; }; }, []);
  useEffect(() => { if (!m) return; const t = setTimeout(() => setM(null), 2600); return () => clearTimeout(t); }, [m]);
  return m ? <div class="toast" role="status">{m}</div> : null;
}

export function Card({ title, desc, action, children, danger }: { title: ComponentChildren; desc?: ComponentChildren; action?: ComponentChildren; children?: ComponentChildren; danger?: boolean }) {
  return <section class="card card-pad">
    <div class="card-head"><div><h2 class="card-title" style={danger ? { color: 'var(--bad)' } : undefined}>{title}</h2>{desc && <p class="card-desc">{desc}</p>}</div>{action}</div>
    {children}
  </section>;
}

export function Field({ label, hint, error, children }: { label: string; hint?: string; error?: string | null; children: ComponentChildren }) {
  return <label class="field">{label}{children}{error ? <span class="error">{error}</span> : hint && <span class="hint">{hint}</span>}</label>;
}

export function ErrorNote({ error, notFound }: { error?: Error | null; notFound?: string }) {
  if (!error) return null;
  if (notFound && (error as { status?: number }).status === 404) return <div class="notice">{notFound}</div>;
  return <div class="notice notice-error" role="alert">{error.message}</div>;
}
export function Skeleton({ h = 38, rows = 1 }: { h?: number; rows?: number }) {
  return <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>{Array.from({ length: rows }, (_, i) => <div key={i} class="skeleton" style={{ height: h }} />)}</div>;
}
export const val = (e: Event) => (e.currentTarget as HTMLInputElement).value;

/** A button that asks before doing something destructive, in our own dialog. */
export function ConfirmButton({ label, title, body, confirmLabel, onConfirm, class: cls = 'btn btn-ghost btn-sm', danger = true, ariaLabel }: { label: ComponentChildren; title: string; body: ComponentChildren; confirmLabel: string; onConfirm: () => Promise<unknown> | void; class?: string; danger?: boolean; ariaLabel?: string }) {
  const [open, setOpen] = useState(false); const [busy, setBusy] = useState(false);
  return <>
    <button class={cls} aria-label={ariaLabel} style={danger && cls.includes('ghost') ? { color: 'var(--bad)' } : undefined} onClick={() => setOpen(true)}>{label}</button>
    {open && <Dialog title={title} onClose={() => setOpen(false)} footer={<><button class="btn" onClick={() => setOpen(false)}>Cancel</button>
      <button class={danger ? 'btn btn-danger' : 'btn btn-primary'} disabled={busy} onClick={async () => { setBusy(true); try { await onConfirm(); setOpen(false); } catch (e) { toast((e as Error).message); } finally { setBusy(false); } }}>{confirmLabel}</button></>}>
      <div class="dialog-body"><div>{body}</div></div></Dialog>}
  </>;
}
