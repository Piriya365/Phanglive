import { useEffect, useState } from 'react';
import { api, desktop, type Account, type ApiResult, type Rule } from '../api';
import { formatCountdown, formatDate, thaiDuration } from '../format';
import { Badge, Icon, Pills, Select, Switch, toast, usePoll } from '../ui';
import { AITab, KeywordReplyToggle, OverlayTab, ProductsTab, ProxyField, SilenceToggle } from './AccountExtras';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The parts of a channel's setup that only lives from this app have. */
export const SECTIONS: { key: string; label: string; body: (a: Account, onChange: () => void) => JSX.Element }[] = [
  { key: 'clips', label: 'คลิปที่จะเล่น', body: (a, f) => <ClipsTab a={a} onChange={f} /> },
  { key: 'target', label: 'ปลายทางสตรีม', body: (a, f) => <TargetTab a={a} onChange={f} /> },
  { key: 'auto', label: 'ปิดและเปิดเอง', body: (a, f) => <AutoTab a={a} onChange={f} /> },
  { key: 'chat', label: 'กฎตอบแชทเพิ่มเติม', body: (a) => <ChatTab a={a} /> },
  { key: 'ai', label: 'ตอบด้วย AI', body: (a) => <AITab a={a} /> },
  { key: 'products', label: 'สินค้า', body: (a) => <ProductsTab a={a} /> },
  { key: 'overlay', label: 'ภาพซ้อน', body: (a) => <OverlayTab a={a} /> },
  { key: 'tiktok', label: 'เชื่อมต่อ TikTok', body: (a, f) => <TikTokTab a={a} onChange={f} /> },
];

export function ConnectionBadge({ a }: { a: Account }) {
  if (!a.hasCookie) return <Badge tone="muted">ยังไม่เชื่อมต่อ TikTok</Badge>;
  if (a.cookieStatus === 'ok') return <Badge tone="ok">เชื่อมต่อแล้ว</Badge>;
  if (a.cookieStatus === 'expired') return <Badge tone="error">Cookie หมดอายุ</Badge>;
  return <Badge tone="warn">ยังยืนยันไม่ได้</Badge>;
}

function ClipsTab({ a, onChange }: { a: Account; onChange: () => void }) {
  const playlists = usePoll(() => api.playlists(), 5000);
  const [title, setTitle] = useState(a.title);
  useEffect(() => setTitle(a.title), [a.id]); // eslint-disable-line react-hooks/exhaustive-deps
  const live = a.live;
  const pl = playlists.data?.find((p) => p.id === a.playlistId);

  async function save(patch: Record<string, unknown>, msg = 'บันทึกแล้ว') {
    try {
      await api.updateAccount(a.id, patch);
      toast(msg);
      onChange();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  }
  return (
    <div className="col gap">
      <section className="card">
        <h3>เพลย์ลิสต์ที่จะไลฟ์</h3>
        <Select label="เพลย์ลิสต์ที่จะไลฟ์" value={a.playlistId} disabled={!!live} placeholder="เลือกเพลย์ลิสต์" onPick={(k) => save({ playlistId: k }, 'เปลี่ยนเพลย์ลิสต์แล้ว')}
          items={(playlists.data ?? []).map((p) => ({ key: p.id, label: p.name, hint: `${p.items.length} คลิป` }))} />
        {live ? <p className="muted small">เปลี่ยนเพลย์ลิสต์ได้หลังปิดไลฟ์</p> : null}
        {pl ? (
          <ol className="clip-mini">
            {pl.items.map((it, i) => (
              <li key={it.id} className={live && live.clipIndex === i ? 'now' : ''}>
                <span className="truncate">{it.filename}</span>
                <span className="muted mono">{formatCountdown(it.duration)}{it.cues.length ? ` · ${it.cues.length} หมุด` : ''}</span>
              </li>
            ))}
            {pl.items.length === 0 ? <li className="muted">เพลย์ลิสต์ว่าง — เพิ่มคลิปที่หน้า “คลิป”</li> : null}
          </ol>
        ) : (
          <p className="muted small">จัดเพลย์ลิสต์และผังปักหมุดสินค้าได้ที่ <a href="#/videos">หน้าคลิป</a></p>
        )}
      </section>

      <section className="card">
        <h3>ชื่อไลฟ์ (บันทึกไว้ใช้เอง)</h3>
        <div className="row gap">
          <input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="เช่น ลดล้างสต็อก 9.9" />
          <button className="btn" onClick={() => save({ title })}>บันทึก</button>
        </div>
        <p className="muted small">ตั้งชื่อห้องจริงใน TikTok ตอนสร้าง Stream key</p>
      </section>
    </div>
  );
}

function TargetTab({ a, onChange }: { a: Account; onChange: () => void }) {
  const [url, setUrl] = useState(a.rtmpUrl);
  const [key, setKey] = useState('');
  const [mode, setMode] = useState(a.targetMode);
  const [enc, setEnc] = useState(a.encodeMode);
  async function save() {
    try {
      const patch: Record<string, unknown> = { rtmpUrl: url, targetMode: mode, encodeMode: enc };
      if (key.trim()) patch.streamKey = key.trim();
      await api.updateAccount(a.id, patch);
      setKey('');
      toast('บันทึกปลายทางแล้ว');
      onChange();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  }
  return (
    <div className="two-col">
      <section className="card">
        <h3>ส่งภาพไปที่ไหน</h3>
        <div className="radio-cards">
          <label className={mode === 'rtmp' ? 'on' : ''}>
            <input type="radio" checked={mode === 'rtmp'} onChange={() => setMode('rtmp')} />
            <b>TikTok / RTMP</b>
            <span className="muted small">ใช้ Server URL + Stream key ของบัญชี</span>
          </label>
          <label className={mode === 'test' ? 'on' : ''}>
            <input type="radio" checked={mode === 'test'} onChange={() => setMode('test')} />
            <b>ไฟล์ทดสอบในเครื่อง</b>
            <span className="muted small">ซ้อมผังโดยไม่ขึ้นไลฟ์จริง (บันทึกเป็น .flv)</span>
          </label>
        </div>
        <label className="field">
          <span>Server URL</span>
          <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="rtmp://…" disabled={mode === 'test'} />
        </label>
        <label className="field">
          <span>Stream key {a.hasStreamKey ? <Badge tone="ok">บันทึกไว้แล้ว</Badge> : null}</span>
          <input type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={a.hasStreamKey ? 'เว้นว่างไว้เพื่อใช้ค่าเดิม' : 'วาง Stream key'} disabled={mode === 'test'} autoComplete="off" />
        </label>
        <div className="field">
          <span>วิธีส่งภาพ</span>
          <Select label="วิธีส่งภาพ" value={enc} onPick={setEnc} items={[
            { key: 'copy', label: 'ส่งต่อไฟล์ตรง', hint: 'เบาเครื่อง คลิปต้องเป็น H.264/AAC ขนาดเดียวกัน' },
            { key: 'encode', label: 'เข้ารหัสใหม่ระหว่างไลฟ์', hint: 'รองรับคลิปหลายแบบ แต่ใช้ CPU มากกว่า' },
          ]} />
        </div>
        <div className="row end"><button className="btn primary" disabled={!!a.live} onClick={save}>บันทึก</button></div>
        {a.live ? <p className="muted small">แก้ได้หลังปิดไลฟ์</p> : null}
      </section>
      <section className="card help">
        <h3>ยังไม่มี Server URL / Stream key?</h3>
        <p>ทั้งสองค่านี้ <b>TikTok เป็นคนออกให้</b> กับบัญชีที่ได้รับสิทธิ์ไลฟ์ผ่านโปรแกรมภายนอก ไม่ต้องยื่นเรื่องที่อื่น — ลองเปิดหน้า LIVE Producer ของ TikTok ดูก่อน:</p>
        <ol>
          <li>
            {desktop() ? (
              <button className="btn primary" onClick={() => fetchStreamTarget(a.id, onChange)} disabled={!a.hasCookie}>
                ดึง Server URL / Stream key จาก TikTok
              </button>
            ) : (
              <span>เปิด <span className="mono">livecenter.tiktok.com/producer</span> ในเบราว์เซอร์ที่ล็อกอินบัญชีนี้ไว้</span>
            )}
            {!a.hasCookie ? <div className="muted small">ไปที่ “เชื่อมต่อ TikTok” ก่อน หน้านี้จะเปิดแบบล็อกอินอยู่แล้ว</div> : null}
          </li>
          <li>แอปเปิดหน้า LIVE Producer ของ TikTok ในบัญชีนี้ ถ้าบัญชีมีสิทธิ์ จะเห็นช่อง <b>Server URL</b> และ <b>Stream key</b> (บางทีต้องตั้งชื่อไลฟ์แล้วกด “สร้าง/Generate” ก่อน) — พอค่าขึ้นบนหน้า แอปจะดึงมาบันทึกให้เอง ไม่ต้องคัดลอก</li>
          <li>ถ้าไม่เห็นช่องเหล่านี้ แปลว่า TikTok ยังไม่เปิดสิทธิ์ให้บัญชีนี้ โดยทั่วไปต้องอายุ 18+ บัญชีไม่ติดการลงโทษ และมีผู้ติดตามตามเกณฑ์ (มักอยู่ที่ราว 1,000 คน) เกณฑ์จริงแต่ละประเทศ/บัญชีต่างกัน — ดูได้ที่หน้า LIVE ในแอป TikTok หรือ LIVE Center</li>
          <li>Stream key เปลี่ยนได้ทุกครั้งที่สร้างใหม่ ถ้าไลฟ์ไม่ขึ้นให้คัดลอกค่าล่าสุดมาใส่อีกครั้ง</li>
        </ol>
        <p className="muted small">ระหว่างรอสิทธิ์: เลือก “ไฟล์ทดสอบในเครื่อง” เพื่อซ้อมผังได้เลย หรือใส่ RTMP ของแพลตฟอร์มอื่นที่ให้ Stream key (เช่น YouTube, Facebook) ก็ใช้ได้เหมือนกัน</p>
        <p className="muted small">หมายเหตุ: แอปต้นฉบับไม่ใช้ Stream key แต่ใช้ cookie สั่งเปิดห้องผ่านระบบภายในของ TikTok แทน — ผังไลฟ์ตั้งใจไม่ทำแบบนั้น เพราะเป็นการใช้งานที่ TikTok ไม่อนุญาตและเสี่ยงให้บัญชีโดนระงับ</p>
      </section>
      <ProxyField a={a} />
    </div>
  );
}

function DurationInput({ label, hint, value, min, onSave }: { label: string; hint: string; value: number | null; min: number; onSave: (v: number | null) => Promise<void> }) {
  const [on, setOn] = useState(value != null);
  const [h, setH] = useState(value ? Math.floor(value / 3600) : 1);
  const [m, setM] = useState(value ? Math.floor((value % 3600) / 60) : 0);
  const [s, setS] = useState(value ? value % 60 : 0);
  const total = h * 3600 + m * 60 + s;
  const bad = on && (total < min || total > 86400);
  return (
    <section className="card">
      <label className="switch-line"><b>{label}</b><Switch on={on} label={label} onChange={setOn} /></label>
      <p className="muted small">{hint}</p>
      <div className={`hms ${on ? '' : 'off'} ${bad ? 'bad' : ''}`}>
        {([['ชม.', h, setH, 24], ['นาที', m, setM, 59], ['วินาที', s, setS, 59]] as const).map(([unit, v, set, max]) => (
          <label key={unit}><input type="text" inputMode="numeric" value={v} disabled={!on} onFocus={(e) => e.target.select()} onChange={(e) => set(Math.min(max, Number(e.target.value.replace(/\D/g, ''))))} />{unit}</label>
        ))}
      </div>
      {bad ? <p className="error-text small">ต้องอยู่ระหว่าง {thaiDuration(min)} ถึง 24 ชม.</p> : on ? <p className="small">= {thaiDuration(total)}</p> : null}
      <div className="row end">
        <button className="btn primary" disabled={bad} onClick={() => onSave(on ? total : null)}>บันทึก</button>
      </div>
    </section>
  );
}

function AutoTab({ a, onChange }: { a: Account; onChange: () => void }) {
  const save = (key: 'autoStopSeconds' | 'autoRestartSeconds', clear: 'clearAutoStop' | 'clearAutoRestart') => async (v: number | null) => {
    try {
      await api.updateAccount(a.id, v == null ? { [clear]: true } : { [key]: v });
      toast('บันทึกการตั้งค่า AUTO แล้ว');
      onChange();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  };
  return (
    <div className="two-col">
      <DurationInput
        key={'s' + a.id}
        label="ปิดไลฟ์เองเมื่อครบเวลา"
        hint="นับจากตอนเริ่มไลฟ์ ขั้นต่ำ 1 นาที สูงสุด 24 ชม."
        value={a.autoStopSeconds}
        min={60}
        onSave={save('autoStopSeconds', 'clearAutoStop')}
      />
      <DurationInput
        key={'r' + a.id}
        label="พักแล้วเปิดรอบใหม่เอง"
        hint="หลังปิดตามเวลา จะพักตามที่ตั้งแล้วเริ่มไลฟ์รอบใหม่ วนไปเรื่อยๆ (ขั้นต่ำ 30 วินาที) — ใช้คู่กับการปิดเอง"
        value={a.autoRestartSeconds}
        min={30}
        onSave={save('autoRestartSeconds', 'clearAutoRestart')}
      />
      <SilenceToggle a={a} />
    </div>
  );
}

function ChatTab({ a }: { a: Account }) {
  const rules = usePoll(() => api.rules(a.id), 5000, [a.id]);
  const [kw, setKw] = useState('');
  const [resp, setResp] = useState('');
  const [mt, setMt] = useState<Rule['matchType']>('contains');
  const [test, setTest] = useState('');
  const [result, setResult] = useState<Rule | null | undefined>(undefined);

  async function add() {
    try {
      await api.createRule(a.id, { keyword: kw, response: resp, matchType: mt });
      setKw('');
      setResp('');
      rules.reload();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  }
  return (
    <div className="two-col">
      <section className="card">
        <h3>กฎตอบแชท</h3>
        <KeywordReplyToggle a={a} />
        <p className="muted small">เมื่อข้อความผู้ชมตรงกับคำค้น ให้ตอบด้วยข้อความที่ตั้งไว้ กฎที่อยู่บนสุดชนะก่อน</p>
        <div className="rule-form">
          <input value={kw} maxLength={64} onChange={(e) => setKw(e.target.value)} placeholder="คำค้น เช่น ราคา" />
          <Pills label="แบบที่ตรง" value={mt} onPick={setMt} items={[{ key: 'contains', label: 'มีคำนี้' }, { key: 'exact', label: 'ตรงทั้งข้อความ' }]} />
          <textarea value={resp} maxLength={500} onChange={(e) => setResp(e.target.value)} placeholder="ข้อความตอบ เช่น ราคาอยู่ในตะกร้าเลยค่ะ" />
          <div className="row between small">
            <span className="muted">{kw.length}/64 · {resp.length}/500</span>
            <button className="btn primary" disabled={!kw.trim() || !resp.trim()} onClick={add}>{Icon.plus} เพิ่มกฎ</button>
          </div>
        </div>
        <div className="rule-list">
          {rules.data?.map((r) => (
            <div key={r.id} className={`rule ${r.enabled ? '' : 'off'}`}>
              <label className="switch-row">
                <input type="checkbox" checked={r.enabled} onChange={async (e) => { await api.updateRule({ ...r, enabled: e.target.checked }); rules.reload(); }} />
              </label>
              <div style={{ flex: 1, minWidth: 0 }}>
                <div><b>{r.keyword}</b> <Badge tone="muted">{r.matchType === 'exact' ? 'ตรงทั้งข้อความ' : 'มีคำนี้'}</Badge></div>
                <div className="muted small">{r.response}</div>
              </div>
              <button className="icon-btn" aria-label="ลบกฎ" onClick={async () => { await api.deleteRule(r.id); rules.reload(); }}>{Icon.trash}</button>
            </div>
          ))}
          {rules.data?.length === 0 ? <p className="muted small">ยังไม่มีกฎ</p> : null}
        </div>
      </section>
      <section className="card">
        <h3>ลองพิมพ์แชท</h3>
        <div className="row gap">
          <input value={test} onChange={(e) => setTest(e.target.value)} placeholder="พิมพ์ข้อความแบบที่ผู้ชมพิมพ์" onKeyDown={async (e) => { if (e.key === 'Enter') setResult((await api.testRules(a.id, test)).match); }} />
          <button className="btn" onClick={async () => setResult((await api.testRules(a.id, test)).match)}>{Icon.chat} ทดสอบ</button>
        </div>
        {result === undefined ? null : result ? (
          <div className="chat-demo">
            <div className="bubble viewer">{test}</div>
            <div className="bubble shop">{result.response}</div>
            <div className="muted small">ตรงกับกฎ “{result.keyword}”</div>
          </div>
        ) : (
          <p className="muted">ไม่มีกฎที่ตรง — ข้อความนี้จะไม่ถูกตอบ</p>
        )}
        <p className="muted small" style={{ marginTop: 16 }}>ระหว่างไลฟ์ แอปอ่านแชทจริงผ่านตัวช่วยไลฟ์และตอบตามกฎเหล่านี้ ดูแชทสดได้ที่หน้าช่อง แท็บ “ตอนนี้”</p>
      </section>
    </div>
  );
}

const API_PRESETS = [
  { label: 'โปรไฟล์ของฉัน (ใช้ตรวจ cookie)', url: 'https://www.tiktok.com/node-webapp/api/common-app-context' },
  { label: 'ข้อมูลผู้ใช้จากชื่อบัญชี', url: 'https://www.tiktok.com/api/user/detail/?uniqueId={handle}' },
];

function TikTokTab({ a, onChange }: { a: Account; onChange: () => void }) {
  const bridge = desktop();
  const [busy, setBusy] = useState(false);
  const [paste, setPaste] = useState('');
  const [verify, setVerify] = useState<{ status: string; http: ApiResult | null } | null>(null);
  const [url, setUrl] = useState(API_PRESETS[0].url);
  const [res, setRes] = useState<ApiResult | null>(null);

  async function run(fn: () => Promise<void>) {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setBusy(false);
      onChange();
    }
  }
  const doVerify = () =>
    run(async () => {
      const r = await api.verify(a.id);
      setVerify({ status: r.status, http: r.http });
      toast(verdictText(r.status, r.profile?.nickname || (r.account.handle ? '@' + r.account.handle : '')), r.status === 'ok' ? 'ok' : r.status === 'expired' ? 'error' : 'info');
    });

  return (
    <div className="two-col">
      <div className="col gap">
        <section className="card">
          <h3>บัญชี TikTok</h3>
          <div className="kv">
            <div><span className="muted">สถานะ</span><ConnectionBadge a={a} /></div>
            <div><span className="muted">ชื่อที่แสดง</span><b>{a.nickname || '—'}</b></div>
            <div><span className="muted">ชื่อบัญชี</span><b>{a.handle ? '@' + a.handle : '—'}</b></div>
            <div><span className="muted">User ID (จาก cookie)</span><b className="mono">{a.uid || '—'}</b></div>
            <div><span className="muted">ตรวจล่าสุด</span><b>{formatDate(a.verifiedAt)}</b></div>
          </div>
          <div className="row gap wrap" style={{ marginTop: 12 }}>
            {bridge ? (
              <button className="btn dark" disabled={busy} onClick={() => run(async () => {
                const r = await bridge.loginTikTok(a.id);
                if (!r.ok) throw new Error(r.error ?? 'เข้าสู่ระบบไม่สำเร็จ');
                toast(`ได้ cookie ${r.cookieCount} รายการ กำลังตรวจ…`, 'info');
                const v = await api.verify(a.id);
                setVerify({ status: v.status, http: v.http });
                const who = v.account.nickname || (v.account.handle ? '@' + v.account.handle : '');
                toast(verdictText(v.status, who), v.status === 'ok' ? 'ok' : v.status === 'expired' ? 'error' : 'info');
                if (v.status !== 'expired' && !a.hasStreamKey) {
                  // Same as the original's flow: right after login, go get the stream target.
                  await fetchStreamTarget(a.id, onChange);
                }
              })}>
                {busy ? 'กำลังรอเข้าสู่ระบบ…' : 'เข้าสู่ระบบด้วย TikTok'}
              </button>
            ) : (
              <span className="muted small">ปุ่มเข้าสู่ระบบใช้ได้ในแอปเดสก์ท็อป</span>
            )}
            <button className="btn" disabled={busy || !a.hasCookie} onClick={doVerify}>ตรวจ cookie</button>
            {a.hasCookie ? (
              <button className="btn ghost danger-text" disabled={busy} onClick={() => run(async () => { await bridge?.logoutTikTok(a.id); await api.clearCookie(a.id); toast('ลบ cookie แล้ว'); })}>
                ลบ cookie
              </button>
            ) : null}
          </div>
          {verify?.http ? (
            <p className="muted small">ผลตรวจ: HTTP {verify.http.status} · {verify.http.elapsedMs} ms{verify.http.loggedOut ? ' · ถูกพาไปหน้าเข้าสู่ระบบ' : ''}</p>
          ) : null}
        </section>

        <section className="card">
          <h3>หรือวาง cookie เอง</h3>
          <p className="muted small">วางค่า <b>Cookie</b> หรือคำสั่ง <b>Copy as cURL</b> ของคำขอใดก็ได้ไปที่ tiktok.com จากเบราว์เซอร์ที่เข้าสู่ระบบบัญชีของคุณไว้ (เครื่องมือนักพัฒนา → Network)</p>
          <textarea className="mono" rows={4} value={paste} onChange={(e) => setPaste(e.target.value)} placeholder="sessionid=…; multi_sids=…; tt_csrf_token=…   หรือ   curl 'https://www.tiktok.com/…' -H 'cookie: …'" />
          <div className="row end" style={{ marginTop: 8 }}>
            <button className="btn primary" disabled={busy || !paste.trim()} onClick={() => run(async () => {
              const r = await api.setCookie(a.id, paste);
              setPaste('');
              setVerify({ status: r.status ?? '', http: r.http ?? null });
              toast(r.status === 'ok' ? 'บันทึกและตรวจ cookie แล้ว' : 'บันทึกแล้ว แต่ TikTok ไม่ยอมรับ cookie นี้', r.status === 'ok' ? 'ok' : 'error');
            })}>บันทึก cookie</button>
          </div>
        </section>
      </div>

      <div className="col gap">
        <section className="card">
          <h3>ทดลองดึง API ด้วย cookie</h3>
          <p className="muted small">แอปจะส่งคำขอ GET ไปที่ tiktok.com พร้อม cookie ของบัญชีนี้และ User-Agent แบบเบราว์เซอร์ — เหมือนที่หน้าเว็บ TikTok ที่ล็อกอินอยู่ส่งเอง (ส่งได้เฉพาะที่อยู่ https://*.tiktok.com)</p>
          <div className="row gap wrap">
            {API_PRESETS.map((p) => (
              <button key={p.url} className="chip" onClick={() => setUrl(p.url.replace('{handle}', a.handle || 'tiktok'))}>{p.label}</button>
            ))}
          </div>
          <div className="row gap" style={{ marginTop: 8 }}>
            <input className="mono" value={url} onChange={(e) => setUrl(e.target.value)} />
            <button className="btn primary" disabled={busy || !a.hasCookie} onClick={() => run(async () => setRes(await api.apiCall(a.id, url)))}>ส่ง</button>
          </div>
          {res ? (
            <div className="api-res">
              <div className="row gap small">
                <Badge tone={res.status < 300 && !res.loggedOut ? 'ok' : 'error'}>HTTP {res.status}</Badge>
                <span className="muted">{res.contentType || '—'} · {res.elapsedMs} ms{res.truncated ? ' · ตัดให้สั้น' : ''}</span>
              </div>
              {res.loggedOut ? <p className="error-text small">ถูกพาไปหน้าเข้าสู่ระบบ — cookie หมดอายุ</p> : null}
              <pre>{prettyBody(res.body)}</pre>
            </div>
          ) : null}
        </section>
        <section className="card help">
          <h3>cookie ทำงานอย่างไร</h3>
          <ol>
            <li>เข้าสู่ระบบ TikTok ในหน้าต่างของแอป (แต่ละบัญชีแยกที่เก็บกัน) แอปอ่าน cookie ของ tiktok.com จากหน้าต่างนั้น</li>
            <li>ตัวที่บอกว่าล็อกอินอยู่คือ <span className="mono">sessionid</span>; ส่วน <span className="mono">multi_sids</span> เก็บคู่ “User ID:sessionid” ใช้หาว่าเป็นบัญชีไหน</li>
            <li>ทุกคำขอไป tiktok.com แนบหัว <span className="mono">Cookie</span> นี้ไปด้วย ถ้าถูกพาไปหน้า login แปลว่าหมดอายุ ต้องเข้าสู่ระบบใหม่</li>
            <li>cookie เข้ารหัสเก็บไว้ในเครื่องนี้ ไม่ถูกส่งไปที่อื่น และไม่แสดงบนหน้าจอ — อย่าแชร์ให้ใคร เพราะใช้แทนรหัสผ่านได้</li>
          </ol>
        </section>
      </div>
    </div>
  );
}

/** Opens TikTok's LIVE Producer as this account and saves the Server URL / Stream key it shows. */
export async function fetchStreamTarget(accountId: string, onDone?: () => void) {
  const bridge = desktop();
  if (!bridge) return;
  toast('เปิดหน้า LIVE Producer ของ TikTok — ถ้ายังไม่มีค่า ให้ตั้งชื่อไลฟ์แล้วกดสร้าง/Generate ในหน้านั้น แอปจะดึงให้เอง', 'info');
  const r = await bridge.fetchStreamKey(accountId);
  if (r.ok) toast(`บันทึก Server URL และ Stream key (${r.keyHint}) แล้ว พร้อมไลฟ์`, 'ok');
  else toast(r.error ?? 'ดึง Server URL / Stream key ไม่สำเร็จ', r.partial ? 'info' : 'error');
  onDone?.();
}

function verdictText(status: string, who: string): string {
  if (status === 'ok') return `เข้าสู่ระบบแล้ว${who ? ': ' + who : ''}`;
  if (status === 'expired') return 'TikTok แจ้งว่า session หมดอายุ — เข้าสู่ระบบใหม่อีกครั้ง';
  return 'บันทึก cookie แล้ว แต่ TikTok ยังไม่บอกชื่อบัญชี — กด “ตรวจ cookie” อีกครั้งในอีกสักครู่';
}

function prettyBody(body: string): string {
  try {
    return JSON.stringify(JSON.parse(body), null, 2).slice(0, 20000);
  } catch {
    return body;
  }
}

