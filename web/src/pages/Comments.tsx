import { useEffect, useRef, useState } from 'react';
import { api, type HubProblem, type HubTestRow } from '../api';
import { errMsg, nextMessage, useData } from '../data';
import { formatCountdown } from '../format';
import { Badge, Icon, Notice, Pills, Switch, Tile, toast } from '../ui';

// What the shop says in its lives: messages sent on a timer, and answers to words customers type.

export function CommentsPage({ tab }: { tab: string }) {
  const on = tab === 'replies' ? 'replies' : '';
  return (
    <div className="page">
      <header className="page-head">
        <h1>{on ? 'คำตอบเมื่อลูกค้าถาม' : 'ข้อความที่ร้านจะพูดในไลฟ์'}</h1>
        <Pills label="แบบข้อความ" items={[{ key: '', label: 'ส่งตามเวลา' }, { key: 'replies', label: 'ตอบตามคำ' }]} value={on} href={(k) => `#/comments${k ? '/' + k : ''}`} />
      </header>
      <div hidden={on !== ''}><Timed /></div>
      <div hidden={on !== 'replies'}><Replies /></div>
    </div>
  );
}

// ---- sent on a timer ----

/** The saved text, one message a line. Lines starting with # are the seller's notes. */
const split = (text: string) => text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
const isNote = (l: string) => l.startsWith('#');

function Timed() {
  const { hub, channels, save, busy } = useData();
  // What was just changed, until the engine has it.
  const [ahead, setAhead] = useState<string[] | null>(null);
  const lines = ahead ?? split(hub.promo.lines);
  const [edit, setEdit] = useState<{ at: number; text: string; error?: string } | null>(null);
  const [fresh, setFresh] = useState('');
  const [freshError, setFreshError] = useState('');
  const [sending, setSending] = useState(false);
  const drag = useDrag(lines.length, (from, to) => move(from, to));

  /** Saves the list, or says which line cannot be posted and changes nothing. */
  const put = async (next: string[], from = -1): Promise<string> => {
    const text = next.join('\n');
    try {
      const r = await api.checkPromo(text);
      const bad = r.promoProblems.find((p) => from < 0 || p.line > from) ?? r.promoProblems[0];
      if (bad) return bad.message;
    } catch (e) { return errMsg(e); }
    setAhead(next);
    const ok = await save({ promo: { lines: text } });
    setAhead(null);
    return ok ? '' : 'บันทึกไม่ได้ ลองอีกครั้ง';
  };
  const move = async (from: number, to: number) => {
    const next = [...lines];
    next.splice(to, 0, ...next.splice(from, 1));
    const bad = await put(next);
    if (bad) toast(bad, 'error');
  };
  const saveEdit = async () => {
    if (!edit) return;
    const typed = split(edit.text);
    const same = typed.length === 1 && typed[0] === lines[edit.at];
    if (same) return setEdit(null);
    const next = [...lines];
    next.splice(edit.at, 1, ...typed);
    const bad = await put(next, edit.at);
    if (bad) setEdit({ ...edit, error: bad });
    else setEdit(null);
  };
  const remove = async (at: number) => {
    const before = lines;
    const bad = await put(lines.filter((_, i) => i !== at));
    if (bad) toast(bad, 'error');
    else toast('ลบข้อความแล้ว', 'ok', () => { put(before); });
  };
  const addNew = async () => {
    const typed = split(fresh);
    if (!typed.length) return;
    const bad = await put([...lines, ...typed], lines.length);
    setFreshError(bad);
    if (bad) return;
    setFresh('');
    if (typed.length > 1) toast(`เพิ่ม ${typed.length} ข้อความแล้ว`);
  };

  // Which lives get which message next (each live keeps its own place in the list).
  const joined = channels.filter((c) => c.joined);
  const lives = joined.filter((c) => c.live && c.hub);
  const nexts = lives.map((c) => ({ c, n: nextMessage(hub, c.hub)! })).filter((x) => x.n);
  const same = new Set(nexts.map((x) => x.n.at)).size === 1;
  const soon = (msg: number) => {
    const here = nexts.filter((x) => x.n.at === msg).sort((a, b) => a.n.in - b.n.in);
    if (!here.length) return '';
    const t = here[0].n.in >= 0 ? ` ${formatCountdown(here[0].n.in)}` : '';
    return same ? `ถัดไป${t}` : `ถัดไป ${here.map((x) => x.c.name).join(', ')}${t}`;
  };

  const sendNow = async () => {
    setSending(true);
    try {
      const r = await api.promoNow();
      const more = r.waiting ? ` อีก ${r.waiting} ช่องยังมีข้อความรอส่งอยู่` : '';
      toast(r.sent ? `ส่งข้อความใน ${r.sent} ช่องแล้ว${more}` : 'ทุกช่องยังมีข้อความรอส่งอยู่ รอสักครู่แล้วกดใหม่', r.sent ? 'ok' : 'info');
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setSending(false);
    }
  };

  let n = 0;
  return (
    <div className="say-grid">
      <div>
        {lines.map((l, i) => {
          const note = isNote(l);
          const no = note ? 0 : ++n;
          const when = note ? '' : soon(no - 1);
          const editing = edit?.at === i;
          return (
            <div key={`${i}:${l}`} {...drag.row(i)}>
              <div className={`say ${note ? 'note' : ''} ${when ? 'next' : ''} ${drag.from === i ? 'drag' : ''} ${editing && edit.error ? 'bad' : ''}`}>
                <span className="n">{note ? '#' : no}</span>
                {editing
                  ? <Grow value={edit.text} label={`ข้อความที่ ${no}`} onChange={(t) => setEdit({ at: i, text: t })} onDone={saveEdit} onCancel={() => setEdit(null)} />
                  : <button className="txt" title="กดเพื่อแก้" onClick={() => setEdit({ at: i, text: l })}>{note ? l.replace(/^#\s*/, '') || 'หมายเหตุ' : l}</button>}
                <button className="icon-btn" aria-label={`ลบข้อความที่ ${no || 'เป็นหมายเหตุ'}`} title="ลบ" disabled={busy} onClick={() => remove(i)}>{Icon.trash}</button>
                {when ? <span className="soon">{when}</span> : null}
                <button className="icon-btn grip" aria-label="ลากเพื่อเรียงใหม่ หรือกดลูกศรขึ้นลง" title="ลากเพื่อเรียงใหม่" {...drag.handle(i)}
                  onKeyDown={(e) => {
                    const to = e.key === 'ArrowUp' ? i - 1 : e.key === 'ArrowDown' ? i + 1 : -1;
                    if (to >= 0 && to < lines.length) { e.preventDefault(); move(i, to); }
                  }}>{Icon.grip}</button>
              </div>
              {editing && edit.error ? <div className="say-err">{edit.error}</div> : null}
            </div>
          );
        })}
        <div className={`say add ${freshError ? 'bad' : ''}`}>
          <span className="n">{Icon.plus}</span>
          <Grow value={fresh} label="ข้อความใหม่" placeholder="พิมพ์ข้อความใหม่ หรือวางหลายบรรทัดพร้อมกัน" onChange={(t) => { setFresh(t); setFreshError(''); }} onDone={addNew} keep />
          {fresh.trim() ? <button className="btn small primary" disabled={busy} onMouseDown={(e) => e.preventDefault()} onClick={addNew} style={{ marginRight: 8 }}>เพิ่ม</button> : null}
        </div>
        {freshError ? <div className="say-err">{freshError}</div> : null}
        <div className="row between wrap gap muted" style={{ marginTop: 14 }}>
          <span>พูดในนามร้านเท่านั้น ข้อความที่แกล้งเป็นลูกค้าจะไม่ถูกส่ง</span>
          {!lines.length ? <button className="link" disabled={busy} onClick={() => put(split(hub.promoSample))}>ใส่ข้อความตัวอย่าง</button> : null}
        </div>
        {lines.length ? null : <p className="muted small">ข้อความส่งตามลำดับจากบนลงล่าง แล้ววนใหม่ เช่น ทักทาย แจ้งโปร ชวนกดติดตาม</p>}
      </div>

      <section className="card" style={{ padding: 24 }}>
        <label className="switch-line" style={{ marginBottom: 20 }}>
          <b style={{ fontSize: 17 }}>ส่งเองตามเวลา</b>
          <Switch on={hub.promo.enabled} label="ส่งเองตามเวลา" disabled={busy} onChange={(v) => save({ promo: { enabled: v } }, v ? 'เปิดส่งตามเวลาแล้ว' : 'ปิดส่งตามเวลาแล้ว')} />
        </label>
        <span className="muted">ส่งทุก</span>
        <Stepper />
        <span className="muted">ส่งในช่องที่ผู้ช่วยเข้าไลฟ์อยู่</span>
        <div className="who-gets">
          {joined.map((c) => (
            <div key={c.id}><Tile name={c.name} icon={c.icon} photo={c.photo} size={36} /><span className="truncate">{c.name}</span>
              <span style={c.live ? { color: 'var(--primary-strong)' } : undefined} className={c.live ? '' : 'muted'}>{c.live ? 'ไลฟ์อยู่' : 'รอขึ้นไลฟ์'}</span></div>
          ))}
          {!joined.length ? <div className="muted">ยังไม่มีช่องที่ให้ผู้ช่วยเข้าไลฟ์ <a href="#/">เลือกช่อง</a></div> : null}
        </div>
        {!hub.enabled ? <Notice>ผู้ช่วยปิดอยู่ เปิดสวิตช์ “ผู้ช่วย” มุมขวาบนก่อน จึงจะส่งข้อความได้</Notice> : null}
        <button className="btn primary full" disabled={sending || !lives.length || !hub.promoLines.length || !hub.enabled} onClick={sendNow}>
          {Icon.send} {sending ? 'กำลังส่ง…' : same && nexts.length ? `ส่งข้อความที่ ${nexts[0].n.at + 1} ตอนนี้` : 'ส่งข้อความถัดไปตอนนี้'}
        </button>
        <p className="muted" style={{ textAlign: 'center', margin: '10px 0 0' }}>{lives.length ? `ส่งใน ${lives.length} ช่องที่ไลฟ์อยู่` : 'ส่งได้เมื่อมีช่องไลฟ์อยู่'}</p>
      </section>
    </div>
  );
}

/** A text box as tall as its text. Enter is done; Shift+Enter starts another message. */
function Grow({ value, label, placeholder, keep, onChange, onDone, onCancel }: {
  value: string; label: string; placeholder?: string; keep?: boolean; onChange: (t: string) => void; onDone: () => void; onCancel?: () => void;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const el = ref.current!;
    const fit = () => {
      if (!el.clientWidth) return; // the page is mounted but hidden: there is nothing to measure yet
      el.style.height = '0';
      el.style.height = `${el.scrollHeight}px`;
    };
    fit();
    // again when the page is shown and when the window changes width
    let width = el.clientWidth;
    const seen = new ResizeObserver(() => { if (el.clientWidth !== width) { width = el.clientWidth; fit(); } });
    seen.observe(el);
    return () => seen.disconnect();
  }, [value]);
  useEffect(() => {
    if (keep) return;
    const el = ref.current!;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, [keep]);
  return <textarea ref={ref} className="txt" rows={1} aria-label={label} placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)}
    onBlur={() => { if (!keep) onDone(); }}
    onKeyDown={(e) => {
      // Enter also ends a word being typed with an input method: leave that one alone.
      if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if (keep) onDone(); else e.currentTarget.blur(); }
      if (e.key === 'Escape') { onCancel?.(); }
    }} />;
}

/** Reordering with the pointer: pick a row up by its handle, drop it on another row. */
function useDrag(count: number, onMove: (from: number, to: number) => void) {
  const rows = useRef<(HTMLDivElement | null)[]>([]);
  const [from, setFrom] = useState(-1);
  const [to, setTo] = useState(-1);
  const target = (y: number) => {
    for (let i = 0; i < count; i++) {
      const r = rows.current[i]?.getBoundingClientRect();
      if (r && y < r.top + r.height / 2) return i;
    }
    return count;
  };
  return {
    from,
    row: (i: number) => ({
      ref: (el: HTMLDivElement | null) => { rows.current[i] = el; },
      // A line where it will land.
      style: from >= 0 && to !== from && to !== from + 1 && (to === i || (to === count && i === count - 1)) ? { boxShadow: to === i ? '0 -3px 0 -1px var(--primary)' : '0 3px 0 -1px var(--primary)' } : undefined,
    }),
    handle: (i: number) => ({
      onPointerDown: (e: React.PointerEvent) => { if (e.button) return; e.currentTarget.setPointerCapture(e.pointerId); setFrom(i); setTo(i); },
      onPointerMove: (e: React.PointerEvent) => { if (from >= 0) setTo(target(e.clientY)); },
      onPointerUp: () => {
        // `to` is the gap before that row; taking the row out first moves later gaps up by one.
        const at = to > from ? to - 1 : to;
        if (from >= 0 && at !== from) onMove(from, at);
        setFrom(-1);
      },
      onPointerCancel: () => setFrom(-1),
    }),
  };
}

const STEPS = [0.5, 1, 1.5, 2, 3, 4, 5, 7, 10, 15, 20, 30, 45, 60];

function Stepper() {
  const { hub, busy, save } = useData();
  const now = +(hub.promo.everyMin / 60).toFixed(1);
  const [lo, hi] = [hub.promoMinFloor / 60, hub.promoMaxCeil / 60];
  const [text, setText] = useState(String(now));
  useEffect(() => setText(String(now)), [now]);
  const set = async (m: number) => {
    const sec = Math.round(m * 60);
    if (!Number.isFinite(sec) || sec < hub.promoMinFloor || sec > hub.promoMaxCeil) {
      toast(`ตั้งได้ตั้งแต่ทุก ${lo} ถึง ${hi} นาที`, 'error');
      setText(String(now));
    } else if (sec !== hub.promo.everyMin) await save({ promo: { everyMin: sec, everyMax: sec } }, `จะส่งทุก ${m} นาที`);
  };
  const down = STEPS.filter((s) => s < now && s >= lo).at(-1);
  const up = STEPS.find((s) => s > now && s <= hi);
  return (
    <div className="stepper">
      <button aria-label="ส่งถี่ขึ้น" disabled={busy || down === undefined} onClick={() => set(down!)}>{Icon.minus}</button>
      <label><input type="text" inputMode="decimal" aria-label="นาที" value={text} style={{ width: `${Math.max(1, text.length) + 0.4}ch` }} onChange={(e) => setText(e.target.value)} onBlur={() => set(Number(text))} onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()} />นาที</label>
      <button aria-label="ส่งห่างขึ้น" disabled={busy || up === undefined} onClick={() => set(up!)}>{Icon.plus}</button>
    </div>
  );
}

// ---- answers to words ----

const SAMPLE_COMMENTS = ['ราคาเท่าไหร่คะ', 'สั่งยังไงคะ', 'มีเก็บปลายทางไหม', 'สวัสดีค่ะ', 'สวยมากเลย'].join('\n');

function Replies() {
  const { hub, busy, save } = useData();
  const [typed, setTyped] = useState<string | null>(null);
  const file = useRef<HTMLInputElement>(null);
  const script = typed ?? hub.script;
  const dirty = script !== hub.script;
  return (
    <div className="say-grid">
      <section className="card">
        <p className="muted" style={{ margin: '0 0 10px' }}>
          บรรทัดละหนึ่งเรื่อง: <span className="mono">คำที่ลูกค้าพิมพ์, คำอื่น = คำตอบ | คำตอบแบบอื่น</span><br />
          ใส่ <span className="mono">{'{name}'}</span> แทนชื่อลูกค้า · บรรทัดที่ขึ้นต้นด้วย # คือหมายเหตุ · วางจาก Google Sheets 2 คอลัมน์ได้
        </p>
        <textarea className="mono hub-script" rows={16} aria-label="คำและคำตอบ" value={script} onChange={(e) => setTyped(e.target.value)} placeholder={'ราคา, เท่าไหร่ = ราคาอยู่ในตะกร้าค่ะ | กดตะกร้าดูราคาได้เลยค่ะ'} />
        {dirty ? <ScriptCheck script={script} /> : hub.problems.length ? <Problems list={hub.problems} /> : null}
        <div className="row gap wrap" style={{ marginTop: 12 }}>
          <button className="btn primary" disabled={busy || !dirty} onClick={async () => { if (await save({ script }, 'บันทึกคำตอบแล้ว')) setTyped(null); }}>บันทึก</button>
          {dirty ? <button className="btn ghost" onClick={() => setTyped(null)}>ยกเลิกที่แก้</button> : null}
          <button className="btn" disabled={busy} onClick={() => file.current?.click()}>เปิดไฟล์ .txt / .csv</button>
          {!script.trim() ? <button className="btn" onClick={() => setTyped(hub.sample)}>ใส่ตัวอย่าง</button> : null}
          <input ref={file} type="file" accept=".txt,.csv,.tsv,text/plain" hidden onChange={async (e) => {
            const f = e.target.files?.[0];
            e.target.value = '';
            if (!f) return;
            if (f.size > 200 * 1024) return toast('ไฟล์ใหญ่เกินไป (ไม่เกิน 200 KB)', 'error');
            setTyped(csvToScript(await f.text(), f.name));
            toast(`โหลด ${f.name} แล้ว ตรวจแล้วกดบันทึก`, 'info');
          }} />
        </div>
      </section>
      <div className="col gap">
        <section className="card col" style={{ gap: 18 }}>
          <label className="switch-line"><span><b>ตอบเองเมื่อคำตรง</b><span className="muted small block">{hub.noReplies ? 'ปิดอยู่' : `ใช้อยู่ ${hub.lines.length} เรื่อง`}</span></span><Switch on={!hub.noReplies} label="ตอบเองเมื่อคำตรง" disabled={busy} onChange={(v) => save({ noReplies: !v }, v ? 'เปิดตอบตามคำแล้ว' : 'ปิดตอบตามคำแล้ว')} /></label>
          <label className="switch-line"><span><b>ใส่ @ชื่อลูกค้านำหน้า</b><span className="muted small block">ใช้กับคำตอบที่ไม่ได้ใส่ {'{name}'} เอง</span></span><Switch on={hub.mention} label="ใส่ @ชื่อลูกค้านำหน้า" disabled={busy} onChange={(v) => save({ mention: v })} /></label>
        </section>
        <TestBox script={script} dirty={dirty} />
      </div>
    </div>
  );
}

// Spreadsheet export → script: "a,b" + reply columns become "a = b".
function csvToScript(text: string, name: string): string {
  if (!/\.(csv|tsv)$/i.test(name)) return text;
  const sep = /\.tsv$/i.test(name) ? '\t' : ',';
  return text
    .replace(/\r\n/g, '\n')
    .split('\n')
    .map((row) => {
      if (!row.trim() || row.trim().startsWith('#')) return row;
      const cells: string[] = [];
      let cur = '';
      let q = false;
      for (let i = 0; i < row.length; i++) {
        const c = row[i];
        if (c === '"') {
          if (q && row[i + 1] === '"') { cur += '"'; i++; } else q = !q;
        } else if (c === sep && !q) { cells.push(cur); cur = ''; } else cur += c;
      }
      cells.push(cur);
      const [k, ...rest] = cells.map((x) => x.trim());
      const replies = rest.filter(Boolean);
      return replies.length ? `${k.replace(/[;/]/g, ',')} = ${replies.join(' | ')}` : row;
    })
    .join('\n');
}

function Problems({ list }: { list: HubProblem[] }) {
  return (
    <div className="hub-problems">
      {list.slice(0, 8).map((p, i) => <div key={i}>บรรทัด {p.line}: {p.message}</div>)}
      {list.length > 8 ? <div>และอีก {list.length - 8} ข้อ</div> : null}
    </div>
  );
}

function ScriptCheck({ script }: { script: string }) {
  const [r, setR] = useState<{ problems: HubProblem[]; lineCount: number } | null>(null);
  useEffect(() => {
    const t = setTimeout(() => { api.testReplyHub('', script).then(setR).catch(() => { /* checked again on save */ }); }, 400);
    return () => clearTimeout(t);
  }, [script]);
  if (!r) return null;
  return r.problems.length ? <Problems list={r.problems} /> : <p className="small"><Badge tone="ok">ใช้ได้ {r.lineCount} เรื่อง</Badge> <span className="muted">ยังไม่ได้บันทึก</span></p>;
}

function TestBox({ script, dirty }: { script: string; dirty: boolean }) {
  const { hub } = useData();
  const [comments, setComments] = useState(SAMPLE_COMMENTS);
  const [name, setName] = useState('น้องนก');
  const [rows, setRows] = useState<HubTestRow[] | null>(null);
  const run = async () => {
    try { setRows((await api.testReplyHub(comments, dirty ? script : undefined, name)).results); } catch (e) { toast(errMsg(e), 'error'); }
  };
  return (
    <section className="card">
      <h3 style={{ marginBottom: 2 }}>ลองก่อนไลฟ์</h3>
      <p className="muted small" style={{ margin: '0 0 10px' }}>พิมพ์สิ่งที่ลูกค้าอาจถาม บรรทัดละข้อความ ไม่มีอะไรส่งขึ้น TikTok{dirty ? ' · ใช้คำตอบที่กำลังแก้' : ''}</p>
      <textarea rows={5} aria-label="ข้อความลูกค้า" value={comments} onChange={(e) => setComments(e.target.value)} />
      <div className="row gap" style={{ marginTop: 8 }}>
        <input aria-label="ชื่อลูกค้าสมมติ" value={name} onChange={(e) => setName(e.target.value)} />
        <button className="btn fill" onClick={run}>{Icon.chat} ลองตอบ</button>
      </div>
      {rows ? (
        <div className="hub-test">
          {rows.length === 0 ? <p className="muted small">ยังไม่มีข้อความให้ลอง</p> : null}
          {rows.map((r, i) => (
            <div key={i} className="hub-test-row">
              <div className="small"><b>{name || 'ลูกค้า'}:</b> {r.comment}</div>
              {r.reply
                ? <div className="hub-reply">{hub.account?.handle ? '@' + hub.account.handle : 'ผู้ช่วย'}: {r.reply} <span className="muted small">· คำว่า “{r.keyword}” บรรทัด {r.line}</span></div>
                : <div className="muted small">{r.skipped ?? 'ไม่ตรงกับคำไหน จะไม่ตอบ'}</div>}
            </div>
          ))}
        </div>
      ) : null}
    </section>
  );
}
