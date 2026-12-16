import { useEffect, useRef, useState } from 'react';
import { api, type HubProblem, type HubTestRow, type Say } from '../api';
import { errMsg, nextMessage, onlyHelper, useData, type Channel } from '../data';
import { formatCountdown } from '../format';
import { Badge, Icon, Modal, Notice, Switch, Tile, toast } from '../ui';

// What the shop says in the lives of one channel: messages sent on a timer, and answers to words
// customers type. Both are sections of the channel's setup.

type What = 'timed' | 'answers';

/** Saves what is said in this channel only. */
function useSay(c: Channel) {
  const { save } = useData();
  return (patch: Record<string, unknown>, ok?: string) => save({ for: [c.id], ...patch }, ok);
}

/** Text typed but not saved, kept while other pages are looked at. */
const drafts = new Map<string, string>();
function useDraft(key: string): [string | undefined, (t: string | undefined) => void] {
  const [, again] = useState(0);
  return [drafts.get(key), (t) => { if (t === undefined) drafts.delete(key); else drafts.set(key, t); again((n) => n + 1); }];
}

export const every = (sec: number) => `${+(sec / 60).toFixed(1)} นาที`;
/** One line about what is set, for the setup menu and for choosing a channel to copy. */
export function saySummary(s: Say, what: What): string {
  const n = what === 'timed' ? s.promoLines.length : s.lines.length;
  if (!n) return what === 'timed' ? 'ยังไม่มีข้อความ' : 'ยังไม่มีคำตอบ';
  const on = what === 'timed' ? s.promo.enabled : !s.noReplies;
  return `${n} ${what === 'timed' ? 'ข้อความ' : 'เรื่อง'} · ${!on ? 'ปิดอยู่' : what === 'timed' ? `ทุก ${every(s.promo.everyMin)}` : 'ตอบอยู่'}`;
}

/** Brings another channel's messages here, or gives these to other channels. */
function CopySay({ c, what, hidden }: { c: Channel; what: What; hidden?: boolean }) {
  const { channels, save, busy } = useData();
  const [open, setOpen] = useState<'' | 'to' | 'from'>('');
  const d = useData();
  const others = channels.filter((x) => x.id !== c.id && !onlyHelper(x, d));
  const has = (s: Say) => (what === 'timed' ? s.promo.lines : s.script).trim() !== '';
  const from = others.filter((x) => has(x.say));
  const word = what === 'timed' ? 'ข้อความ' : 'คำตอบ';
  const part = (s: Say) => what === 'timed'
    ? { promo: { lines: s.promo.lines, enabled: s.promo.enabled, everyMin: s.promo.everyMin, everyMax: s.promo.everyMin } }
    : { script: s.script, noReplies: s.noReplies, mention: s.mention };
  const copy = async (s: Say, ids: string[], ok: string) => {
    const before = channels.filter((x) => ids.includes(x.id)).map((x) => ({ id: x.id, say: x.say }));
    if (!(await save({ for: ids, ...part(s) }))) return;
    setOpen('');
    toast(ok, 'ok', async () => { for (const b of before) await save({ for: [b.id], ...part(b.say) }); });
  };
  if (hidden || !(has(c.say) ? others.length : from.length)) return null;
  return (
    <>
      {has(c.say) ? <button className="btn" onClick={() => setOpen('to')}>ใช้{word}ชุดนี้กับช่องอื่น</button>
        : <button className="btn" onClick={() => setOpen('from')}>คัดลอก{word}จากช่องอื่น</button>}
      {open === 'from' ? (
        <Modal title={`คัดลอก${word}จากช่องไหน`} onClose={() => setOpen('')}>
          <div className="copy-list">
            {from.map((x) => <button key={x.id} disabled={busy} onClick={() => copy(x.say, [c.id], `คัดลอกจาก ${x.name} แล้ว`)}><Tile name={x.name} icon={x.icon} photo={x.photo} size={36} /><span><b className="truncate">{x.name}</b><small>{saySummary(x.say, what)}</small></span></button>)}
          </div>
        </Modal>
      ) : null}
      {open === 'to' ? (
        <PickChannels title={`ใช้${word}ชุดนี้กับช่องไหนบ้าง`} channels={others} onClose={() => setOpen('')}
          line={(x) => `${saySummary(x.say, what)}${has(x.say) ? ' · จะถูกแทนที่' : ''}`}
          note={`${what === 'timed' ? 'รวมเวลาที่ตั้งไว้ และสวิตช์เปิดปิด' : 'รวมสวิตช์เปิดปิด'} หลังจากนี้แต่ละช่องแก้แยกกันได้`}
          onCopy={(ids) => copy(c.say, ids, `ใช้${word}ชุดนี้กับอีก ${ids.length} ช่องแล้ว`)} />
      ) : null}
    </>
  );
}

/** Which channels get a copy of this channel's settings; `line` says what each has now. */
export function PickChannels({ title, channels, line, note, onCopy, onClose }: { title: string; channels: Channel[]; line: (c: Channel) => string; note: string; onCopy: (ids: string[]) => Promise<void>; onClose: () => void }) {
  const [to, setTo] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  return (
    <Modal title={title} onClose={onClose}>
      <div className="copy-list">
        {channels.map((x) => (
          <label key={x.id}><input type="checkbox" checked={to.includes(x.id)} onChange={(e) => setTo(e.target.checked ? [...to, x.id] : to.filter((y) => y !== x.id))} /><Tile name={x.name} icon={x.icon} photo={x.photo} size={36} />
            <span><b className="truncate">{x.name}</b><small>{line(x)}</small></span></label>
        ))}
      </div>
      <p className="muted small">{note}</p>
      <div className="row end gap">
        <button className="btn ghost" onClick={onClose}>ยกเลิก</button>
        <button className="btn primary" disabled={busy || !to.length} onClick={async () => { setBusy(true); try { await onCopy(to); } finally { setBusy(false); } }}>คัดลอก{to.length ? ` ${to.length} ช่อง` : ''}</button>
      </div>
    </Modal>
  );
}

// ---- sent on a timer ----

/** The saved text, one message a line. Lines starting with # are the seller's notes. */
const split = (text: string) => text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
const isNote = (l: string) => l.startsWith('#');

export function Timed({ c }: { c: Channel }) {
  const { hub, busy } = useData();
  const save = useSay(c);
  const promo = c.say.promo;
  // What was just changed, until the engine has it.
  const [ahead, setAhead] = useState<string[] | null>(null);
  const lines = ahead ?? split(promo.lines);
  const [edit, setEdit] = useState<{ at: number; text: string; error?: string } | null>(null);
  const [typed, setFresh] = useDraft(`new:${c.id}`);
  const fresh = typed ?? '';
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
    setFresh(undefined);
    if (typed.length > 1) toast(`เพิ่ม ${typed.length} ข้อความแล้ว`);
  };

  const next = c.live ? nextMessage(c) : null;

  const sendNow = async () => {
    setSending(true);
    try {
      const r = await api.promoNow(c.id);
      toast(r.sent ? 'ส่งข้อความแล้ว' : 'ยังมีข้อความรอส่งอยู่ รอสักครู่แล้วกดใหม่', r.sent ? 'ok' : 'info');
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
          const when = !note && next?.at === no - 1 ? `ถัดไป${next.in >= 0 ? ` ${formatCountdown(next.in)}` : ''}` : '';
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
        <div className="row gap wrap" style={{ marginTop: 14 }}><CopySay c={c} what="timed" /></div>
        {lines.length ? null : <p className="muted small">ข้อความส่งตามลำดับจากบนลงล่าง แล้ววนใหม่ เช่น ทักทาย แจ้งโปร ชวนกดติดตาม</p>}
      </div>

      <section className="card" style={{ padding: 24 }}>
        <label className="switch-line" style={{ marginBottom: 20 }}>
          <b style={{ fontSize: 17 }}>ส่งเองตามเวลา</b>
          <Switch on={promo.enabled} label="ส่งเองตามเวลา" disabled={busy} onChange={(v) => save({ promo: { enabled: v } }, v ? 'เปิดส่งตามเวลาแล้ว' : 'ปิดส่งตามเวลาแล้ว')} />
        </label>
        <span className="muted">ส่งทุก</span>
        <Stepper c={c} />
        {!c.joined ? <Notice>เปิด “เข้าไลฟ์เองเมื่อช่องขึ้น” ด้านบนก่อน จึงจะส่งข้อความได้</Notice>
          : !hub.enabled ? <Notice>ผู้ช่วยปิดอยู่ เปิดสวิตช์ “ผู้ช่วย” มุมขวาบนก่อน จึงจะส่งข้อความได้</Notice> : null}
        {next && hub.enabled
          ? <button className="btn primary full" disabled={sending} onClick={sendNow}>{Icon.send} {sending ? 'กำลังส่ง…' : `ส่งข้อความที่ ${next.at + 1} ตอนนี้`}</button>
          : <p className="muted" style={{ margin: 0 }}>เริ่มส่งเมื่อ {c.name} ขึ้นไลฟ์ เรียงจากบนลงล่างแล้ววนใหม่</p>}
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

function Stepper({ c }: { c: Channel }) {
  const { hub, busy } = useData();
  const save = useSay(c);
  const now = +(c.say.promo.everyMin / 60).toFixed(1);
  const [lo, hi] = [hub.promoMinFloor / 60, hub.promoMaxCeil / 60];
  const [text, setText] = useState(String(now));
  useEffect(() => setText(String(now)), [now]);
  const set = async (m: number) => {
    const sec = Math.round(m * 60);
    if (!Number.isFinite(sec) || sec < hub.promoMinFloor || sec > hub.promoMaxCeil) {
      toast(`ตั้งได้ตั้งแต่ทุก ${lo} ถึง ${hi} นาที`, 'error');
      setText(String(now));
    } else if (sec !== c.say.promo.everyMin) await save({ promo: { everyMin: sec, everyMax: sec } }, `จะส่งทุก ${m} นาที`);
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

export function Answers({ c }: { c: Channel }) {
  const { hub, busy } = useData();
  const save = useSay(c);
  const say = c.say;
  const [typed, setTyped] = useDraft(`answers:${c.id}`);
  const file = useRef<HTMLInputElement>(null);
  const script = typed ?? say.script;
  const dirty = script !== say.script;
  return (
    <div className="say-grid">
      <section className="card">
        <p className="muted" style={{ margin: '0 0 10px' }}>
          บรรทัดละหนึ่งเรื่อง: <span className="mono">คำที่ลูกค้าพิมพ์, คำอื่น = คำตอบ | คำตอบแบบอื่น</span><br />
          ใส่ <span className="mono">{'{name}'}</span> แทนชื่อลูกค้า · บรรทัดที่ขึ้นต้นด้วย # คือหมายเหตุ · วางจาก Google Sheets 2 คอลัมน์ได้
        </p>
        <textarea className="mono hub-script" rows={16} aria-label="คำและคำตอบ" value={script} onChange={(e) => setTyped(e.target.value)} placeholder={'ราคา, เท่าไหร่ = ราคาอยู่ในตะกร้าค่ะ | กดตะกร้าดูราคาได้เลยค่ะ'} />
        {dirty ? <ScriptCheck script={script} /> : say.problems.length ? <Problems list={say.problems} /> : null}
        <div className="row gap wrap" style={{ marginTop: 12 }}>
          <button className="btn primary" disabled={busy || !dirty} onClick={async () => { if (await save({ script }, 'บันทึกคำตอบแล้ว')) setTyped(undefined); }}>บันทึก</button>
          {dirty ? <button className="btn ghost" onClick={() => setTyped(undefined)}>ยกเลิกที่แก้</button> : null}
          <button className="btn" disabled={busy} onClick={() => file.current?.click()}>เปิดไฟล์ .txt / .csv</button>
          {!script.trim() ? <button className="btn" onClick={() => setTyped(hub.sample)}>ใส่ตัวอย่าง</button> : null}
          <CopySay c={c} what="answers" hidden={dirty} />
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
          <label className="switch-line"><span><b>ตอบเองเมื่อคำตรง</b><span className="muted small block">{say.noReplies ? 'ปิดอยู่' : `ใช้อยู่ ${say.lines.length} เรื่อง`}</span></span><Switch on={!say.noReplies} label="ตอบเองเมื่อคำตรง" disabled={busy} onChange={(v) => save({ noReplies: !v }, v ? 'เปิดตอบตามคำแล้ว' : 'ปิดตอบตามคำแล้ว')} /></label>
          <label className="switch-line"><span><b>ใส่ @ชื่อลูกค้านำหน้า</b><span className="muted small block">ใช้กับคำตอบที่ไม่ได้ใส่ {'{name}'} เอง</span></span><Switch on={say.mention} label="ใส่ @ชื่อลูกค้านำหน้า" disabled={busy} onChange={(v) => save({ mention: v })} /></label>
        </section>
        <TestBox c={c} script={script} dirty={dirty} />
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
    const t = setTimeout(() => { api.testReplyHub('', '', script).then(setR).catch(() => { /* checked again on save */ }); }, 400);
    return () => clearTimeout(t);
  }, [script]);
  if (!r) return null;
  return r.problems.length ? <Problems list={r.problems} /> : <p className="small"><Badge tone="ok">ใช้ได้ {r.lineCount} เรื่อง</Badge> <span className="muted">ยังไม่ได้บันทึก</span></p>;
}

function TestBox({ c, script, dirty }: { c: Channel; script: string; dirty: boolean }) {
  const { hub } = useData();
  const [comments, setComments] = useState(SAMPLE_COMMENTS);
  const [name, setName] = useState('น้องนก');
  const [rows, setRows] = useState<HubTestRow[] | null>(null);
  const run = async () => {
    try { setRows((await api.testReplyHub(c.id, comments, dirty ? script : undefined, name)).results); } catch (e) { toast(errMsg(e), 'error'); }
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
