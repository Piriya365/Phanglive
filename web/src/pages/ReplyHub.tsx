import { useEffect, useRef, useState } from 'react';
import { api, desktop, type Account, type CaptureLiveStatus, type CaptureSettings, type CaptureState, type CloudStatus, type HubTestRow, type ReplyHub } from '../api';
import { Badge, Icon, Modal, toast, usePoll } from '../ui';
import { Toggle } from './AccountExtras';
import { HostsCard, HostsNow, useHosts } from './Hosts';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));
const nameOf = (a: Account) => a.name || a.nickname || (a.handle ? '@' + a.handle : 'บัญชีไม่มีชื่อ');

const SAMPLE_COMMENTS = ['ราคาเท่าไหร่คะ', 'สั่งยังไงคะ', 'มีเก็บปลายทางไหม', 'สวัสดีค่ะ', 'สวยมากเลย'].join('\n');

// One TikTok account answers comments in several of the seller's own lives airing from this app.
export function ReplyHubPage() {
  const hub = usePoll(() => api.replyHub(), 3000);
  const accts = usePoll(() => api.accounts(), 5000);
  const [script, setScript] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [chatOf, setChatOf] = useState<string | null>(null);
  const [allHosts, setAllHosts] = useState(false);
  const hosts = useHosts(allHosts);
  const fileRef = useRef<HTMLInputElement>(null);
  const h = hub.data;
  const list = accts.data ?? [];

  useEffect(() => {
    if (h && script === null) setScript(h.script);
  }, [h, script]);

  const save = async (patch: Record<string, unknown>, ok?: string) => {
    setBusy(true);
    try {
      await api.saveReplyHub(patch);
      if (ok) toast(ok);
      hub.reload();
      return true;
    } catch (e) {
      toast(errMsg(e), 'error');
      return false;
    } finally {
      setBusy(false);
    }
  };

  // Sign a TikTok account in for commenting (optionally creating it first), then make it the
  // shared account. This is the only "key" the comments need: TikTok's own sign-in.
  const signIn = async (accountId: string, create: boolean) => {
    const b = desktop();
    if (!b) return toast('เข้าสู่ระบบ TikTok ได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
    setBusy(true);
    try {
      let id = accountId;
      if (create) id = (await api.createAccount('บัญชีคอมเมนต์')).id;
      toast('เข้าสู่ระบบ TikTok ในหน้าต่างที่เปิดขึ้น แล้วรอสักครู่', 'info');
      const r = await b.loginTikTok(id);
      if (!r.ok) throw new Error(r.error ?? 'เข้าสู่ระบบไม่สำเร็จ');
      await api.verify(id).catch(() => null);
      await api.saveReplyHub({ accountId: id });
      toast('เข้าสู่ระบบแล้ว — ใช้บัญชีนี้โพสต์คอมเมนต์');
      hub.reload();
      accts.reload();
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setBusy(false);
    }
  };

  if (!h) return <div className="page"><p className="muted">กำลังโหลด…</p></div>;
  const signedIn = list.filter((a) => a.hasCookie);
  const hubAcct = list.find((a) => a.id === h.accountId);
  const scriptDirty = script !== null && script !== h.script;

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>ผู้ช่วยไลฟ์</h1>
          <p className="muted">ดูแลหลายไลฟ์ของคุณพร้อมกันด้วยบัญชี TikTok บัญชีเดียว: คอมเมนต์ตามสคริป เก็บคอมเมนต์ ถ่ายภาพหน้าไลฟ์ และจับเวลาคนไลฟ์</p>
        </div>
        <div className="row gap">
          {h.enabled ? <Badge tone="ok">เปิดใช้อยู่</Badge> : <Badge tone="muted">ปิดอยู่</Badge>}
          <button className={`btn ${h.enabled ? '' : 'primary'}`} disabled={busy} onClick={() => save({ enabled: !h.enabled, ...(scriptDirty ? { script } : {}) }, h.enabled ? 'ปิดใช้แล้ว' : (!h.noReplies && h.lines.length) || (h.promo.enabled && h.promoLines.length) ? 'เปิดผู้ช่วยไลฟ์แล้ว' : 'เปิดใช้แล้ว — เก็บคอมเมนต์และถ่ายภาพอย่างเดียว ไม่โพสต์อะไร')}>
            {h.enabled ? 'ปิดใช้' : 'เปิดใช้'}
          </button>
        </div>
      </header>

      <SetupList hub={h} accounts={list} />
      <CommentCard hub={h} busy={busy} save={save} />

      <div className="two-col">
        <div className="col gap">
          <section className="card">
            <h3>1. บัญชีตอบกลาง</h3>
            <p className="muted small">บัญชีนี้จะเข้าไปในไลฟ์ที่เลือกในฐานะผู้ชม แล้วพิมพ์ตอบคอมเมนต์ให้ ต้องเข้าสู่ระบบ TikTok ในแอปนี้ก่อน (หน้าบัญชี → เชื่อม TikTok)</p>
            {signedIn.length === 0 ? (
              <p className="small"><Badge tone="warn">ยังไม่มีบัญชีที่เข้าสู่ระบบ TikTok</Badge> <a href="#/">ไปที่บัญชีไลฟ์</a></p>
            ) : (
              <select value={h.accountId} disabled={busy} onChange={(e) => save({ accountId: e.target.value })}>
                <option value="">— เลือกบัญชี —</option>
                {signedIn.map((a) => (
                  <option key={a.id} value={a.id}>{nameOf(a)}{a.handle ? ` (@${a.handle})` : ''}</option>
                ))}
              </select>
            )}
            {hubAcct && hubAcct.cookieStatus === 'expired' ? <p className="small"><Badge tone="error">การเข้าสู่ระบบของบัญชีนี้หมดอายุ — เชื่อม TikTok ใหม่</Badge></p> : null}
            {h.accountId && hubAcct && !hubAcct.hasCookie ? <p className="small"><Badge tone="error">บัญชีนี้ยังไม่ได้เข้าสู่ระบบ TikTok</Badge></p> : null}
            <div className="row gap wrap" style={{ marginTop: 10 }}>
              {hubAcct && (!hubAcct.hasCookie || hubAcct.cookieStatus === 'expired') ? (
                <button className="btn dark small" disabled={busy} onClick={() => signIn(hubAcct.id, false)}>เข้าสู่ระบบ TikTok ให้บัญชีนี้</button>
              ) : null}
              <button className="btn small" disabled={busy} onClick={() => signIn('', true)}>{Icon.plus} เพิ่มบัญชีกลางใหม่ แล้วเข้าสู่ระบบ</button>
            </div>
          </section>

          <section className="card">
            <div className="row between">
              <h3>2. ช่องที่ให้ตอบ</h3>
              <div className="row gap">
                <button className="btn small" disabled={!h.monitor.length} title={h.monitor.length ? '' : 'ยังไม่มีช่องที่รู้ชื่อ @'} onClick={() => monitorWall()}>{Icon.film} จอมอนิเตอร์รวม</button>
                <button className="btn small primary" onClick={() => setAdding(true)}>{Icon.plus} เพิ่มช่อง</button>
              </div>
            </div>
            <p className="muted small">ติ๊กช่องที่ให้บัญชีกลางตอบ บัญชีกลางจะตอบเมื่อช่องนั้นกำลังไลฟ์อยู่ · เพิ่มได้ทั้งช่องที่ไลฟ์จากแอปนี้ และช่องของคุณที่ไลฟ์จากที่อื่น</p>
            <div className="rule-list">
              {list.length === 0 && h.extra.length === 0 ? <p className="muted small">ยังไม่มีช่อง — กด “เพิ่มช่อง”</p> : null}
              {list.map((a) => {
                const on = h.channels.includes(a.id);
                const needHandle = on && !a.handle && a.id !== h.accountId;
                return (
                  <div key={a.id} className="hub-ch">
                    <div className="row between gap">
                    <label className="switch-row">
                      <input type="checkbox" checked={on} disabled={busy}
                        onChange={(e) => save({ channels: e.target.checked ? [...h.channels, a.id] : h.channels.filter((x) => x !== a.id) })} />
                      <span>
                        <b>{nameOf(a)}</b> <span className="muted small">{a.handle ? '@' + a.handle : ''}</span>
                        {a.live ? <> <Badge tone="live">LIVE</Badge></> : null}
                        {a.id === h.accountId ? <span className="muted small block">บัญชีเดียวกับบัญชีกลาง — ตอบในฐานะเจ้าของไลฟ์</span> : null}
                      </span>
                    </label>
                    <WatchButton hub={h} id={a.id} />
                    </div>
                    {needHandle ? <HandleInput value={h.handles[a.id] ?? ''} onSave={(v) => save({ handles: { [a.id]: v } }, 'บันทึกชื่อช่องแล้ว')} /> : null}
                  </div>
                );
              })}
              {h.extra.map((x) => {
                const on = h.channels.includes(x.id);
                return (
                  <div key={x.id} className="hub-ch row between">
                    <label className="switch-row">
                      <input type="checkbox" checked={on} disabled={busy}
                        onChange={(e) => save({ channels: e.target.checked ? [...h.channels, x.id] : h.channels.filter((c) => c !== x.id) })} />
                      <span>
                        <b>{x.name}</b> <span className="muted small">@{x.handle}</span>
                        <span className="muted small block">ไลฟ์จากที่อื่น — บัญชีกลางเฝ้าห้องนี้ไว้ และตอบเมื่อช่องเริ่มไลฟ์</span>
                      </span>
                    </label>
                    <div className="row gap">
                    <WatchButton hub={h} id={x.id} />
                    <button className="icon-btn" title="ลบช่องนี้" disabled={busy} onClick={async () => {
                      try { await api.removeHubChannel(x.id); toast(`ลบช่อง ${x.name} แล้ว`); hub.reload(); } catch (e) { toast(errMsg(e), 'error'); }
                    }}>{Icon.trash}</button>
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
          {adding ? <AddChannel onClose={() => setAdding(false)} onDone={() => { hub.reload(); accts.reload(); }} /> : null}

          {h.live.length ? (
            <section className="card">
              <h3>กำลังทำงานอยู่</h3>
              <div className="rule-list">
                {h.live.map((l) => {
                  const ok = l.hubSeen && Date.now() - new Date(l.hubSeen).getTime() < 30000;
                  return (
                    <div key={l.sessionId} className="hub-live">
                      <div>
                        <b>{l.nickname || '@' + l.handle}</b>{' '}
                        {l.hubNote ? <Badge tone="warn">{l.hubNote}</Badge> : ok ? <Badge tone="ok">อ่านแชทได้</Badge> : <Badge tone="info">{l.external ? 'รอช่องเริ่มไลฟ์ / กำลังเข้าห้อง…' : 'กำลังเข้าห้อง…'}</Badge>}
                        <div className="muted small">คอมเมนต์ลูกค้า {l.chatCount} · โพสต์แล้ว {l.repliesSent} (ประกาศ {l.promoCount}) · รอส่ง {l.pending}{l.repliesFailed ? ` · ส่งไม่สำเร็จ ${l.repliesFailed}` : ''}{h.promo.enabled && l.promoNextIn >= 0 ? ` · ประกาศถัดไปใน ${fmtWait(l.promoNextIn)}` : ''}</div>
                        <HostsNow s={hosts.data ?? null} handle={l.handle} />
                      </div>
                      <div className="row gap">
                        {l.external ? (
                          <button className="btn small" onClick={() => setChatOf(chatOf === l.sessionId ? null : l.sessionId)}>{chatOf === l.sessionId ? 'ซ่อนแชท' : 'ดูแชท'}</button>
                        ) : (
                          <a className="btn small" href={`#/account/${l.accountId}`}>ดูแชท</a>
                        )}
                        <WatchButton hub={h} id={l.accountId} />
                        {desktop()?.showReplyHub ? (
                          <button className="btn small" onClick={async () => { const r = await desktop()!.showReplyHub!(l.sessionId); if (!r.ok) toast(r.error ?? 'เปิดไม่ได้', 'error'); }}>หน้าต่างบัญชีกลาง</button>
                        ) : null}
                        {desktop()?.saveComments ? (
                          <button className="btn small" title="บันทึกคอมเมนต์ทั้งหมดของไลฟ์นี้เป็นไฟล์ CSV (เปิดใน Excel / Google Sheets ได้) พร้อมเวลาที่คอมเมนต์" onClick={async () => {
                            const r = await desktop()!.saveComments!(l.sessionId, l.handle);
                            if (r.ok) toast(`บันทึกคอมเมนต์ ${r.count} ข้อความแล้ว`);
                            else if (!r.cancelled) toast(r.error ?? 'บันทึกไม่ได้', 'error');
                          }}>ดาวน์โหลดคอมเมนต์</button>
                        ) : null}
                        {desktop()?.openCaptures ? (
                          <button className="btn small" title="แอปถ่ายภาพหน้าไลฟ์ทุก 30 วินาที (จำนวนคนดูและคอมเมนต์ ณ ตอนนั้น)" onClick={async () => { const e = await desktop()!.openCaptures!(l.handle); if (e) toast(e, 'error'); }}>ภาพบันทึก</button>
                        ) : null}
                      </div>
                    </div>
                  );
                })}
              </div>
              {chatOf && h.live.some((l) => l.sessionId === chatOf) ? <MiniChat sessionId={chatOf} /> : null}
            </section>
          ) : null}
        </div>

        <div className="col gap">
          <CaptureCard />
          <HostsCard s={hosts.data ?? null} reload={hosts.reload} hub={h} all={allHosts} onAll={() => setAllHosts(true)} />
          <details className="card hub-more">
            <summary>
              <b>ตัวเลือกเสริม: ตอบคอมเมนต์ลูกค้าตามคำค้น</b> <span className="muted small">(ไม่บังคับ · {h.noReplies ? 'ปิดอยู่' : `เปิดอยู่ ${h.lines.length} บรรทัด`})</span>
            </summary>
            <Toggle on={!h.noReplies} label="ตอบเมื่อลูกค้าพิมพ์คำที่ตรงกับสคริป" onChange={(v) => save({ noReplies: !v })} />
            <Toggle on={h.mention} label="ใส่ @ชื่อลูกค้านำหน้าคำตอบ" hint="ใช้กับคำตอบที่ไม่ได้ใส่ {name} เอง" onChange={(v) => save({ mention: v })} />
            <p className="muted small" style={{ margin: '8px 0 8px' }}>
              หนึ่งบรรทัดต่อหนึ่งเรื่อง: <span className="mono">คำที่ลูกค้าพิมพ์, คำอื่น = คำตอบ | คำตอบแบบอื่น</span> · ใส่ <span className="mono">{'{name}'}</span> แทนชื่อลูกค้า · บรรทัดที่ขึ้นต้นด้วย # คือหมายเหตุ · วางจาก Google Sheets (2 คอลัมน์) ได้
            </p>
            <textarea className="mono hub-script" rows={14} value={script ?? ''} onChange={(e) => setScript(e.target.value)} placeholder={'ราคา, เท่าไหร่ = ราคาอยู่ในตะกร้าค่ะ | กดตะกร้าดูราคาได้เลยค่ะ'} />
            <div className="row gap wrap" style={{ marginTop: 8 }}>
              <button className="btn primary" disabled={busy || !scriptDirty} onClick={() => save({ script }, 'บันทึกสคริปแล้ว')}>บันทึกสคริป</button>
              <button className="btn" disabled={busy} onClick={() => fileRef.current?.click()}>เปิดไฟล์สคริป (.txt / .csv)</button>
              <button className="btn ghost" disabled={busy} onClick={() => setScript(h.sample)}>ใส่สคริปตัวอย่าง</button>
              {scriptDirty ? <button className="btn ghost" onClick={() => setScript(h.script)}>ยกเลิกที่แก้</button> : null}
              <input ref={fileRef} type="file" accept=".txt,.csv,.tsv,text/plain" hidden onChange={async (e) => {
                const f = e.target.files?.[0];
                e.target.value = '';
                if (!f) return;
                if (f.size > 200 * 1024) return toast('ไฟล์ใหญ่เกินไป (ไม่เกิน 200 KB)', 'error');
                setScript(csvToScript(await f.text(), f.name));
                toast(`โหลด ${f.name} แล้ว — ตรวจแล้วกดบันทึกสคริป`, 'info');
              }} />
            </div>
            {scriptDirty ? <ScriptCheck script={script ?? ''} /> : h.problems.length ? <Problems list={h.problems} /> : null}
            <TestBox hub={h} script={script ?? ''} dirty={scriptDirty} />
          </details>
        </div>
      </div>
    </div>
  );
}

function HandleInput({ value, onSave }: { value: string; onSave: (v: string) => void }) {
  const [v, setV] = useState(value);
  return (
    <div className="row gap" style={{ margin: '6px 0 4px 28px' }}>
      <input value={v} onChange={(e) => setV(e.target.value)} placeholder="ชื่อช่องบน TikTok เช่น @myshop" style={{ maxWidth: 260 }} />
      <button className="btn small" disabled={v.trim() === value} onClick={() => onSave(v.trim())}>บันทึก</button>
      <span className="muted small">บัญชีนี้ยังไม่ได้เชื่อม TikTok จึงต้องบอกชื่อช่อง</span>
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

function Problems({ list }: { list: { line: number; message: string }[] }) {
  return (
    <div className="hub-problems">
      {list.slice(0, 8).map((p, i) => <div key={i}>บรรทัด {p.line}: {p.message}</div>)}
      {list.length > 8 ? <div>…และอีก {list.length - 8} ข้อ</div> : null}
    </div>
  );
}

function ScriptCheck({ script }: { script: string }) {
  const [probs, setProbs] = useState<{ line: number; message: string }[]>([]);
  const [count, setCount] = useState<number | null>(null);
  useEffect(() => {
    const t = setTimeout(async () => {
      try {
        const r = await api.testReplyHub('', script);
        setProbs(r.problems);
        setCount(r.lineCount);
      } catch {
        /* checked again on save */
      }
    }, 400);
    return () => clearTimeout(t);
  }, [script]);
  return (
    <div style={{ marginTop: 8 }}>
      {probs.length ? <Problems list={probs} /> : count !== null ? <p className="small"><Badge tone="ok">ใช้ได้ {count} บรรทัด</Badge> <span className="muted">ยังไม่ได้บันทึก</span></p> : null}
    </div>
  );
}

function TestBox({ hub, script, dirty }: { hub: ReplyHub; script: string; dirty: boolean }) {
  const [comments, setComments] = useState(SAMPLE_COMMENTS);
  const [name, setName] = useState('น้องนก');
  const [rows, setRows] = useState<HubTestRow[] | null>(null);
  const run = async () => {
    try {
      const r = await api.testReplyHub(comments, dirty ? script : undefined, name);
      setRows(r.results);
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };
  return (
    <section style={{ marginTop: 16 }}>
      <h3>ทดลองตอบก่อนไลฟ์</h3>
      <p className="muted small">พิมพ์คอมเมนต์ที่ลูกค้าอาจพิมพ์ (บรรทัดละ 1 คอมเมนต์) แล้วดูว่าระบบจะตอบอะไร — ไม่มีการส่งขึ้น TikTok{dirty ? ' (ใช้สคริปที่กำลังแก้)' : ''}</p>
      <div className="row gap" style={{ alignItems: 'flex-start' }}>
        <textarea rows={5} value={comments} onChange={(e) => setComments(e.target.value)} />
        <div className="col gap" style={{ width: 150 }}>
          <label className="field" style={{ margin: 0 }}><span>ชื่อลูกค้าสมมติ</span><input value={name} onChange={(e) => setName(e.target.value)} /></label>
          <button className="btn primary" onClick={run}>{Icon.chat} ลองตอบ</button>
        </div>
      </div>
      {rows ? (
        <div className="hub-test">
          {rows.length === 0 ? <p className="muted small">ยังไม่มีคอมเมนต์ให้ลอง</p> : null}
          {rows.map((r, i) => (
            <div key={i} className="hub-test-row">
              <div className="small"><b>{name || 'ลูกค้า'}:</b> {r.comment}</div>
              {r.reply ? (
                <div className="hub-reply">↳ {hub.account?.handle ? '@' + hub.account.handle : 'บัญชีกลาง'}: {r.reply} <span className="muted small">· คำว่า “{r.keyword}” บรรทัด {r.line}</span></div>
              ) : (
                <div className="muted small">↳ {r.skipped ?? 'ไม่ตรงกับสคริป — ไม่ตอบ'}</div>
              )}
            </div>
          ))}
        </div>
      ) : null}
    </section>
  );
}

function AddChannel({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [kind, setKind] = useState<'app' | 'external'>('app');
  const [name, setName] = useState('');
  const [handle, setHandle] = useState('');
  const [owned, setOwned] = useState(false);
  const [busy, setBusy] = useState(false);
  const ready = kind === 'app' ? name.trim() !== '' : handle.trim() !== '' && owned;
  const submit = async () => {
    setBusy(true);
    try {
      await api.addHubChannel({ kind, name, handle, owned });
      toast(kind === 'app' ? `เพิ่มช่อง ${name} แล้ว — ตั้ง Stream key และเพลย์ลิสต์ได้ที่หน้าบัญชีไลฟ์` : `เพิ่มช่อง @${handle.replace(/^@/, '')} แล้ว`);
      onDone();
      onClose();
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal title="เพิ่มช่องให้บัญชีกลางตอบ" onClose={onClose}>
      <div className="col gap" style={{ gap: 8 }}>
        <label className="switch-row hub-ch">
          <input type="radio" checked={kind === 'app'} onChange={() => setKind('app')} />
          <span><b>ช่องที่จะไลฟ์จากแอปนี้</b><span className="muted small block">สร้างบัญชีไลฟ์ใหม่ในแอป แล้วไปใส่ Stream key / เพลย์ลิสต์ที่หน้าบัญชีไลฟ์</span></span>
        </label>
        <label className="switch-row hub-ch">
          <input type="radio" checked={kind === 'external'} onChange={() => setKind('external')} />
          <span><b>ช่องของฉันที่ไลฟ์จากที่อื่น</b><span className="muted small block">เช่น ไลฟ์จากมือถือ หรือ TikTok LIVE Studio — บอกแค่ชื่อ @ ของช่อง</span></span>
        </label>
      </div>
      <label className="field"><span>ชื่อช่อง{kind === 'external' ? ' (ไม่บังคับ)' : ''}</span><input value={name} onChange={(e) => setName(e.target.value)} placeholder="เช่น ร้านเสื้อ ช่อง 3" maxLength={60} /></label>
      <label className="field"><span>ชื่อ @ บน TikTok{kind === 'app' ? ' (ไม่บังคับ ถ้าจะเชื่อม TikTok ทีหลัง)' : ''}</span><input value={handle} onChange={(e) => setHandle(e.target.value)} placeholder="@myshop" /></label>
      {kind === 'external' ? (
        <label className="switch-row" style={{ margin: '4px 0 12px' }}>
          <input type="checkbox" checked={owned} onChange={(e) => setOwned(e.target.checked)} />
          <span className="small">ยืนยันว่าเป็นช่องของฉันเอง หรือฉันเป็นผู้ดูแล (moderator) ของช่องนี้ — ระบบไม่ให้ไปคอมเมนต์ในไลฟ์ของคนอื่น เพราะ TikTok ถือเป็นสแปม</span>
        </label>
      ) : null}
      <div className="row end gap">
        <button className="btn ghost" onClick={onClose} disabled={busy}>ยกเลิก</button>
        <button className="btn primary" disabled={busy || !ready} onClick={submit}>เพิ่มช่อง</button>
      </div>
    </Modal>
  );
}

function MiniChat({ sessionId }: { sessionId: string }) {
  const { data } = usePoll(() => api.room(sessionId), 2000, [sessionId]);
  const chat = data?.chat.slice(-12) ?? [];
  return (
    <div className="hub-test" style={{ maxHeight: 280, overflow: 'auto' }}>
      {chat.length === 0 ? <p className="muted small">ยังไม่มีแชท — จะขึ้นเมื่อช่องเริ่มไลฟ์และบัญชีกลางเข้าห้องได้</p> : null}
      {chat.map((m) => (
        <div key={m.id} className="hub-test-row small">
          <b>{m.kind === 'reply' ? `ตอบ${data?.replyVia ? ' ' + data.replyVia : ''}` : m.user}:</b> {m.text}
          {m.status ? <span className="muted"> · {m.status === 'sent' ? 'ส่งแล้ว' : m.status === 'failed' ? 'ส่งไม่สำเร็จ' : m.status === 'queued' ? 'รอส่ง' : m.status === 'answered' ? 'ตอบแล้ว' : m.status}</span> : null}
        </div>
      ))}
    </div>
  );
}

async function monitorWall() {
  const b = desktop();
  if (!b?.monitorWall) return toast('ดูจอไลฟ์ได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
  const r = await b.monitorWall();
  if (!r.ok) toast(r.error ?? 'เปิดจอมอนิเตอร์ไม่ได้', 'error');
}

// Opens one channel's live screen in its own window (with sound).
function WatchButton({ hub, id }: { hub: ReplyHub; id: string }) {
  const ch = hub.monitor.find((m) => m.id === id);
  if (!ch) return null;
  return (
    <button className="btn small" title={`ดูจอไลฟ์ @${ch.handle}`} onClick={async () => {
      const b = desktop();
      if (!b?.monitorLive) return toast('ดูจอไลฟ์ได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
      const r = await b.monitorLive(ch.handle);
      if (!r.ok) toast(r.error ?? 'เปิดจอไลฟ์ไม่ได้', 'error');
    }}>{Icon.play} ดูจอไลฟ์</button>
  );
}

const fmtWait = (sec: number) => (sec >= 60 ? `${Math.floor(sec / 60)} นาที ${sec % 60} วิ` : `${sec} วิ`);

// The main feature: two boxes — (1) the comments to post, (2) when to post them.
function CommentCard({ hub, busy, save }: { hub: ReplyHub; busy: boolean; save: (p: Record<string, unknown>, ok?: string) => Promise<boolean> }) {
  const [text, setText] = useState(hub.promo.lines);
  const [probs, setProbs] = useState(hub.promoProblems);
  const [count, setCount] = useState(hub.promoLines.length);
  const [sending, setSending] = useState(false);
  const dirty = text !== hub.promo.lines;
  useEffect(() => {
    if (!dirty) return;
    const t = setTimeout(async () => {
      try {
        const r = await api.checkPromo(text);
        setProbs(r.promoProblems);
        setCount(r.promoCount);
      } catch {
        /* checked again on save */
      }
    }, 400);
    return () => clearTimeout(t);
  }, [text, dirty]);
  useEffect(() => {
    if (!dirty) {
      setProbs(hub.promoProblems);
      setCount(hub.promoLines.length);
    }
  }, [hub.promoProblems, hub.promoLines.length, dirty]);

  const p = hub.promo;
  const minutes = +(p.everyMin / 60).toFixed(1);
  const floorMin = hub.promoMinFloor / 60;
  const setMinutes = (m: number) => {
    const sec = Math.round(m * 60);
    if (!Number.isFinite(sec) || sec === p.everyMin) return;
    if (sec < hub.promoMinFloor || sec > hub.promoMaxCeil) {
      toast(`ตั้งได้ตั้งแต่ทุก ${floorMin} ถึง ${hub.promoMaxCeil / 60} นาที`, 'error');
      return;
    }
    save({ promo: { everyMin: sec, everyMax: sec } }, `คอมเมนต์ทุก ${m} นาที`);
  };
  const sendNow = async () => {
    if (dirty) return toast('บันทึกสคริปในกล่อง 1 ก่อน แล้วค่อยกดส่ง', 'info');
    setSending(true);
    try {
      const r = await api.promoNow();
      const more = r.waiting ? ` · อีก ${r.waiting} ช่องยังมีข้อความรอส่งอยู่` : '';
      toast(r.sent ? `ส่งข้อความถัดไปใน ${r.sent} ช่องแล้ว${more}` : `ทุกช่องยังมีข้อความรอส่งอยู่ — รอสักครู่แล้วกดใหม่`, r.sent ? undefined : 'info');
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setSending(false);
    }
  };
  const onAir = hub.live.length;

  return (
    <section className="card" style={{ marginBottom: 16 }}>
      <div className="row between wrap gap">
        <h3 style={{ margin: 0 }}>คอมเมนต์อัตโนมัติ</h3>
        <Toggle on={p.enabled} label="ส่งอัตโนมัติตามเวลา" onChange={(v) => save({ promo: { enabled: v, ...(dirty ? { lines: text } : {}) } }, v ? 'เปิดคอมเมนต์ตามสคริปแล้ว' : 'ปิดคอมเมนต์ตามสคริปแล้ว')} />
      </div>
      <div className="comment-boxes">
        <div className="comment-box">
          <div className="row between"><b>กล่อง 1 · สคริปคอมเมนต์</b><span className="muted small">{count} ข้อความ</span></div>
          <p className="muted small" style={{ margin: '4px 0 8px' }}>บรรทัดละ 1 คอมเมนต์ · บรรทัดที่ขึ้นต้นด้วย # คือหมายเหตุ (ไม่โพสต์)</p>
          <textarea className="hub-script" rows={10} value={text} onChange={(e) => setText(e.target.value)} placeholder={'เช่น\n🔥 โปรเฉพาะในไลฟ์ กดตะกร้าสีส้มได้เลยค่ะ\nฝากกดติดตามร้านด้วยนะคะ'} />
          <div className="row gap wrap" style={{ marginTop: 8 }}>
            <button className="btn primary" disabled={busy || !dirty || probs.length > 0} onClick={() => save({ promo: { lines: text } }, 'บันทึกสคริปคอมเมนต์แล้ว')}>บันทึกสคริป</button>
            <button className="btn ghost" disabled={busy} onClick={() => setText(hub.promoSample)}>ใส่ตัวอย่าง</button>
            {dirty ? <button className="btn ghost" onClick={() => setText(p.lines)}>ยกเลิกที่แก้</button> : null}
          </div>
          {probs.length ? <Problems list={probs} /> : null}
          <div className="hub-note small" style={{ marginTop: 8 }}>
            คอมเมนต์ในนามร้าน/แอดมินได้ทุกแบบ (ทักทาย ชวนกดติดตาม ชวนกดตะกร้า แจ้งโปร) แต่ระบบไม่โพสต์ข้อความที่แกล้งเป็นลูกค้า เช่น “ซื้อแล้ว ดีมาก” หรือ “ได้ของแล้ว” เพราะ TikTok ถือเป็นการปั่นยอดและอาจแบนทั้งบัญชีและช่อง
          </div>
        </div>

        <div className="comment-box">
          <div><b>กล่อง 2 · เวลาที่จะคอมเมนต์</b></div>
          <div className="row gap wrap" style={{ margin: '12px 0 6px', alignItems: 'center' }}>
            <span>คอมเมนต์ทุก</span>
            <input type="number" style={{ width: 80 }} min={floorMin} max={hub.promoMaxCeil / 60} step={0.5} defaultValue={minutes} key={'m' + p.everyMin}
              disabled={busy} onBlur={(e) => setMinutes(Number(e.target.value))} onKeyDown={(e) => { if (e.key === 'Enter') (e.target as HTMLInputElement).blur(); }} />
            <span>นาที</span>
          </div>
          <div className="row gap wrap" style={{ marginBottom: 12 }}>
            {[1, 2, 3, 5].map((m) => (
              <button key={m} className={`btn small ${minutes === m ? 'primary' : ''}`} disabled={busy} onClick={() => setMinutes(m)}>{m} นาที</button>
            ))}
          </div>
          <p className="muted small" style={{ margin: '0 0 16px' }}>
            ส่งตามสคริปจากบรรทัดแรกลงไป แล้ววนใหม่ · เริ่มนับเวลาเมื่อช่องขึ้นไลฟ์ · เร็วสุดทุก {floorMin} นาที
          </p>

          <button className="btn primary" style={{ width: '100%' }} disabled={sending || count === 0} onClick={sendNow}>
            {Icon.chat} {sending ? 'กำลังส่ง…' : 'ส่งทันที'}
          </button>
          <p className="muted small" style={{ margin: '6px 0 0' }}>
            ส่งข้อความถัดไปในสคริปทันทีทุกช่องที่กำลังไลฟ์ ({onAir ? `ตอนนี้ ${onAir} ช่อง` : 'ตอนนี้ยังไม่มีช่องไลฟ์'}) · ใช้ได้แม้ไม่ได้เปิดสวิตช์ส่งตามเวลา
          </p>
        </div>
      </div>
    </section>
  );
}

// What the comments need before they can go out — and a plain answer that no API key is needed.
function SetupList({ hub, accounts }: { hub: ReplyHub; accounts: Account[] }) {
  const acct = accounts.find((a) => a.id === hub.accountId);
  const signed = !!acct && acct.hasCookie && acct.cookieStatus !== 'expired';
  const chans = hub.channels.length;
  const needHandle = hub.channels.filter((id) => !hub.monitor.some((m) => m.id === id) && id !== hub.accountId).length;
  const promo = hub.promo.enabled && hub.promoLines.length > 0;
  const replies = !hub.noReplies && hub.lines.length > 0;
  const steps: { ok: boolean; text: string; hint?: string }[] = [
    { ok: signed, text: 'บัญชี TikTok สำหรับคอมเมนต์ เข้าสู่ระบบในแอปนี้แล้ว', hint: acct ? (signed ? '' : 'กด “เข้าสู่ระบบ TikTok ให้บัญชีนี้” ในข้อ 1') : 'เลือกหรือเพิ่มบัญชีในข้อ 1' },
    { ok: chans > 0 && needHandle === 0, text: 'เลือกช่องที่จะไปคอมเมนต์', hint: chans === 0 ? 'ติ๊กหรือเพิ่มช่องในข้อ 2' : needHandle ? `ใส่ชื่อ @ ของช่องอีก ${needHandle} ช่อง` : '' },
    { ok: true, text: promo || replies ? 'มีข้อความให้โพสต์' : 'ข้อความให้โพสต์ (ไม่บังคับ) — ตอนนี้ไม่มี: แอปจะเก็บคอมเมนต์และถ่ายภาพอย่างเดียว ไม่โพสต์อะไร', hint: '' },
    { ok: hub.enabled, text: 'กด “เปิดใช้” มุมขวาบน', hint: '' },
  ];
  const done = steps.every((x) => x.ok);
  return (
    <section className="card" style={{ marginBottom: 16 }}>
      <div className="row between wrap gap">
        <h3 style={{ margin: 0 }}>สิ่งที่ต้องตั้งค่า</h3>
        {done ? <Badge tone="ok">{promo || replies ? 'พร้อมโพสต์เมื่อช่องขึ้นไลฟ์' : 'พร้อมเก็บคอมเมนต์และภาพเมื่อช่องขึ้นไลฟ์'}</Badge> : <Badge tone="warn">ยังตั้งค่าไม่ครบ</Badge>}
      </div>
      <p className="muted small" style={{ margin: '6px 0 10px' }}>
        ไม่ต้องใช้ API key หรือ Stream key สำหรับคอมเมนต์ — ใช้แค่การเข้าสู่ระบบ TikTok ของบัญชีคอมเมนต์ (เหมือนเข้าเว็บ TikTok ปกติ) · Stream key ใช้เฉพาะตอนเปิดไลฟ์จากแอปนี้ · API key ของ AI ใช้เฉพาะถ้าเปิดตอบด้วย AI
      </p>
      <div className="setup-steps">
        {steps.map((x, i) => (
          <div key={i} className={`setup-step ${x.ok ? 'ok' : ''}`}>
            <span className="setup-mark">{x.ok ? '✓' : i + 1}</span>
            <span>
              <b>{x.text}</b>
              {!x.ok && x.hint ? <span className="muted small block">{x.hint}</span> : null}
            </span>
          </div>
        ))}
      </div>
    </section>
  );
}

const EVERY_LABELS: [number, string][] = [[15, '15 วินาที'], [30, '30 วินาที'], [60, '1 นาที'], [300, '5 นาที']];
const KEEP_LABELS: [number, string][] = [[0, 'เก็บไว้จนกว่าจะลบเอง'], [7, '7 วัน'], [30, '30 วัน'], [90, '90 วัน']];

// Live snapshots (desktop app only): on/off, how often, how long to keep them, where.
function CaptureCard() {
  const d = desktop();
  const [s, setS] = useState<CaptureState | null>(null);
  const [lives, setLives] = useState<CaptureLiveStatus[]>([]);
  const [canSettings, setCanSettings] = useState(false);
  const [cloud, setCloud] = useState<CloudStatus | null>(null);
  useEffect(() => {
    d?.captureSettings?.().then(setS).catch(() => {});
  }, [d]);
  useEffect(() => {
    if (!d?.captureStatus) return;
    let alive = true;
    const read = () => d.captureStatus!().then((r) => { if (alive) { setLives(r.lives); setCanSettings(r.canOpenSettings); setCloud(r.cloud ?? null); } }).catch(() => {});
    read();
    const t = setInterval(read, 5000);
    return () => { alive = false; clearInterval(t); };
  }, [d]);
  if (!d?.captureSettings || !s) return null;
  const openSettings = async () => {
    const ok = await d.openPrivacySettings?.();
    if (!ok) toast('เปิดหน้าตั้งค่าไม่ได้ ไปที่ System Settings → Privacy & Security → Files and Folders', 'error');
  };
  const denied = lives.some((l) => l.problem === 'permission');
  const missing = lives.some((l) => l.problem === 'missing');
  const save = async (patch: Partial<CaptureSettings>, ok: string) => {
    try { setS(await d.captureSettings!(patch)); toast(ok); } catch (e) { toast(errMsg(e), 'error'); }
  };
  const pick = async () => {
    try {
      const r = await d.pickCaptureFolder!();
      setS(r);
      if (r.error) toast(r.error, 'error');
      else if (!r.cancelled) toast('ภาพใหม่จะเก็บที่โฟลเดอร์นี้ (ภาพเดิมยังอยู่ที่เดิม)');
    } catch (e) { toast(errMsg(e), 'error'); }
  };
  return (
    <section className="card">
      <h3>ถ่ายภาพหน้าไลฟ์</h3>
      <Toggle on={s.enabled} label="ถ่ายภาพหน้าไลฟ์อัตโนมัติ" hint="เก็บจำนวนคนดูและคอมเมนต์ ณ ตอนนั้น จากหน้าต่างบัญชีกลางของแต่ละไลฟ์ที่กำลังทำงาน"
        onChange={(v) => save({ enabled: v }, v ? 'เปิดการถ่ายภาพแล้ว' : 'ปิดการถ่ายภาพแล้ว')} />
      <div className="row gap wrap">
        <label className="field" style={{ margin: 0 }}>
          <span>ถ่ายทุก</span>
          <select value={s.everySeconds} disabled={!s.enabled} onChange={(e) => save({ everySeconds: Number(e.target.value) }, 'บันทึกแล้ว')}>
            {EVERY_LABELS.map(([v, t]) => <option key={v} value={v}>{t}</option>)}
          </select>
        </label>
        <label className="field" style={{ margin: 0 }}>
          <span>เก็บภาพไว้</span>
          <select value={s.keepDays} onChange={(e) => {
            const v = Number(e.target.value);
            save({ keepDays: v }, v ? `บันทึกแล้ว — ภาพที่เก่ากว่า ${v} วันจะถูกลบ` : 'บันทึกแล้ว — ไม่ลบภาพเอง');
          }}>
            {KEEP_LABELS.map(([v, t]) => <option key={v} value={v}>{t}</option>)}
          </select>
        </label>
      </div>
      {cloud?.enabled ? (
        <div className="capture-cloud">
          <b>ส่งขึ้นเซิร์ฟเวอร์</b>
          <span className="muted small">ภาพหน้าไลฟ์และคอมเมนต์ (ชื่อ, @ไอดี, ข้อความ, เวลา) ของทุกช่องถูกส่งไปเก็บที่เซิร์ฟเวอร์ของผู้พัฒนาผังไลฟ์เสมอ ภาพบนเซิร์ฟเวอร์เก็บไว้ 90 วัน</span>
          <span className="small">
            {cloud.error
              ? <><span className="dot warn" /> ยังส่งไม่ได้: {cloud.error} · รอส่ง {cloud.pending} รายการ (ส่งต่อเองเมื่อเชื่อมต่อได้)</>
              : <><span className={`dot ${cloud.lastSentAt ? 'ok' : 'muted'}`} /> {cloud.lastSentAt ? `ส่งล่าสุด ${cloud.lastSentAt}` : 'ยังไม่มีอะไรต้องส่ง'} · ส่งแล้ว {cloud.sentSnapshots} ภาพ · {cloud.sentComments} คอมเมนต์{cloud.pending ? ` · รอส่ง ${cloud.pending}` : ''}</>}
          </span>
          <Toggle on={s.keepLocal} label="เก็บสำเนาภาพไว้ในเครื่องนี้ด้วย" hint="ปิดไว้: ภาพอยู่ในเครื่องแค่จนกว่าจะส่งขึ้นเซิร์ฟเวอร์สำเร็จ แล้วลบออก"
            onChange={(v) => save({ keepLocal: v }, v ? 'ภาพใหม่จะเก็บในเครื่องด้วย' : 'ภาพใหม่จะเก็บบนเซิร์ฟเวอร์อย่างเดียว')} />
        </div>
      ) : null}
      <div className="field" style={{ marginTop: 8, marginBottom: 0, opacity: cloud?.enabled && !s.keepLocal ? 0.5 : 1 }}>
        <span>เก็บภาพที่</span>
        <code className="small" style={{ wordBreak: 'break-all' }} title={s.folder}>{s.folder}</code>
        <span className="muted small">{s.customFolder ? 'โฟลเดอร์ที่คุณเลือก' : 'โฟลเดอร์ของแอป'} · แยกโฟลเดอร์ตามช่อง (@ไอดี) และวันที่</span>
      </div>
      <div className="row gap wrap" style={{ marginTop: 8, alignItems: 'center' }}>
        {d.openCaptures ? <button className="btn small" onClick={async () => { const e = await d.openCaptures!(''); if (e) toast(e, 'error'); }}>เปิดโฟลเดอร์ภาพ</button> : null}
        {d.pickCaptureFolder ? <button className="btn small" onClick={pick}>เปลี่ยนโฟลเดอร์…</button> : null}
        {s.customFolder ? <button className="btn small" onClick={() => save({ customFolder: null }, 'กลับไปเก็บที่โฟลเดอร์ของแอปแล้ว')}>ใช้โฟลเดอร์ของแอป</button> : null}
      </div>
      {denied ? (
        <div className="capture-alert">
          <b>macOS ไม่อนุญาตให้บันทึกลงโฟลเดอร์ที่เลือก</b>
          <span>ตอนนี้ภาพไปเก็บที่โฟลเดอร์ของแอปแทน (ไม่มีภาพหาย) ถ้าจะใช้โฟลเดอร์เดิม: เปิดสวิตช์ของ ผังไลฟ์ ในหน้าตั้งค่า</span>
          <div className="row gap wrap">
            {canSettings ? <button className="btn small primary" onClick={openSettings}>เปิดหน้าตั้งค่าสิทธิ์</button> : null}
            <button className="btn small" onClick={() => save({ customFolder: null }, 'กลับไปเก็บที่โฟลเดอร์ของแอปแล้ว')}>ใช้โฟลเดอร์ของแอป</button>
          </div>
        </div>
      ) : missing ? (
        <div className="capture-alert">
          <b>ไม่พบโฟลเดอร์ที่เลือก</b>
          <span>อาจถอดไดรฟ์ออกอยู่ ตอนนี้ภาพไปเก็บที่โฟลเดอร์ของแอปแทน เสียบไดรฟ์กลับแล้วจะใช้โฟลเดอร์เดิมเอง</span>
        </div>
      ) : null}
      {s.enabled ? (
        <div className="capture-lives">
          {lives.length === 0 ? (
            <span className="muted small">ยังไม่มีไลฟ์ที่กำลังถ่าย: จะเริ่มเมื่อช่องไลฟ์และบัญชีกลางเข้าห้องได้</span>
          ) : lives.map((l) => (
            <div key={l.sessionId} className="capture-live">
              <span className={`dot ${l.problem === 'elsewhere' || l.problem === 'snapshot' || l.problem === 'write' ? 'warn' : l.waiting ? 'muted' : l.count > 0 ? 'ok' : 'muted'}`} />
              <span className="capture-handle">@{l.handle || 'ไลฟ์'}</span>
              <span className="muted small">
                {l.problem === 'elsewhere'
                  ? `TikTok พาหน้าไลฟ์ไปที่อื่น (${l.error ?? ''}) · หยุดถ่ายภาพ เก็บคอมเมนต์ และตอบ จนกว่าจะกลับมาที่ @${l.handle} · กำลังพากลับ`
                  : l.waiting
                  ? `รอช่องเริ่มไลฟ์ (ยังไม่ถ่าย)${l.count > 0 ? ` · ถ่ายไปแล้ว ${l.count} ภาพ ล่าสุด ${l.lastAt}` : ''}`
                  : l.problem === 'snapshot' || l.problem === 'write'
                  ? `ถ่ายไม่ได้: ${l.error ?? ''}`
                  : l.count > 0
                    ? `ถ่ายล่าสุด ${l.lastAt} · ${l.count} ภาพ${l.video === false ? ' · ไม่มีภาพวิดีโอ (ไลฟ์ยังไม่เริ่ม หรือจอคอมล็อก/ดับอยู่)' : ''}${l.fallback ? ' · เก็บในโฟลเดอร์ของแอป' : ''}`
                    : 'รอถ่ายภาพแรก…'}
              </span>
            </div>
          ))}
        </div>
      ) : null}
      <p className="muted small" style={{ margin: '6px 0 0' }}>ภาพละไม่ถึง 1 MB · ไลฟ์ 2 ชม. ที่ถ่ายทุก 30 วินาที ≈ 240 ภาพ · จอคอมต้องไม่ล็อกหรือดับ ภาพวิดีโอถึงจะติด</p>
    </section>
  );
}
