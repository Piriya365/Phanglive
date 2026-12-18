// Time and size helpers (rules from the original's countdown.ts / mm-ss.ts, rewritten).

export function formatMMSS(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** "m:ss", "mm:ss" or a bare number of seconds; null when unreadable or seconds > 59. */
export function parseMMSS(text: string): number | null {
  const t = text.trim();
  if (t === '') return null;
  if (!t.includes(':')) return /^\d+$/.test(t) ? Number(t) : null;
  const m = /^(\d+):(\d{1,2})$/.exec(t);
  if (!m) return null;
  const secs = Number(m[2]);
  if (secs > 59) return null;
  return Number(m[1]) * 60 + secs;
}

/** HH:MM:SS, hours accumulate past 24. */
export function formatUptime(totalSeconds: number): string {
  const s = Number.isFinite(totalSeconds) ? Math.max(0, Math.floor(totalSeconds)) : 0;
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(Math.floor(s / 3600))}:${p(Math.floor((s % 3600) / 60))}:${p(s % 60)}`;
}

/** m:ss, or h:mm:ss past an hour. */
export function formatCountdown(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const p = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${p(m)}:${p(s % 60)}` : `${m}:${p(s % 60)}`;
}

export function thaiDuration(totalSeconds: number): string {
  const s = Number.isFinite(totalSeconds) ? Math.max(0, Math.floor(totalSeconds)) : 0;
  const parts: string[] = [];
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  if (h > 0) parts.push(`${h} ชม.`);
  if (m > 0) parts.push(`${m} นาที`);
  if (sec > 0 && h === 0) parts.push(`${sec} วินาที`);
  return parts.length ? parts.join(' ') : '0 วินาที';
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let i = 0;
  // Compared as shown, so rounding never gives "1024 KB" or "10.0 MB".
  while (Math.round(v) >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(Number(v.toFixed(1)) >= 10 ? 0 : 1)} ${units[i]}`;
}

const thaiDate = new Intl.DateTimeFormat('th-TH', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
export function formatDate(iso: string): string {
  if (!iso) return '—';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? '—' : thaiDate.format(d);
}

export function secondsSince(iso: string, now = Date.now()): number {
  const t = new Date(iso).getTime();
  return Number.isNaN(t) ? 0 : Math.max(0, (now - t) / 1000);
}

export function secondsUntil(iso: string, now = Date.now()): number {
  const t = new Date(iso).getTime();
  return Number.isNaN(t) ? 0 : Math.max(0, Math.ceil((t - now) / 1000));
}
