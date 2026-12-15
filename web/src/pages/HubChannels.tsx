import { useState } from 'react';
import { api, desktop, type Account, type ReplyHub } from '../api';
import { Badge, Confirm, Empty, Icon, Modal, toast } from '../ui';
import type { HostsTool } from './Hosts';

// The channels tab's list: everything about one channel (on/off, faces, name, remove) in one row.

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));
const plain = (h: string) => h.trim().replace(/^@/, '');

interface Row {
  id: string;
  name: string;
  handle: string;
  account?: Account;
  live: boolean;
}

export function ChannelsCard({ hub, accounts, busy, save, hosts, reload }: {
  hub: ReplyHub; accounts: Account[]; busy: boolean; hosts: HostsTool | null;
  save: (p: Record<string, unknown>, ok?: string) => Promise<boolean>; reload: () => void;
}) {
  const [edit, setEdit] = useState<Row | 'new' | null>(null);
  const [gone, setGone] = useState<Row | null>(null);
  const running = new Set(hub.live.filter((l) => l.hubSeen && Date.now() - new Date(l.hubSeen).getTime() < 30000).map((l) => l.accountId));
  const rows: Row[] = [
    ...hub.extra.map((x) => ({ id: x.id, name: x.name, handle: x.handle, live: running.has(x.id) })),
    ...accounts.map((a) => ({ id: a.id, name: a.name || a.nickname || 'บัญชีไม่มีชื่อ', handle: a.handle || hub.handles[a.id] || '', account: a, live: !!a.live || running.has(a.id) })),
  ];
  const look = (r: Row, on: boolean) => save({ channels: on ? [...hub.channels, r.id] : hub.channels.filter((c) => c !== r.id) }, on ? `จะเข้าไลฟ์ ${r.name} เมื่อช่องขึ้นไลฟ์` : `เลิกเข้าไลฟ์ ${r.name} แล้ว`);
  return (
    <section className="card flush">
      <div className="row between wrap gap hub-list-head">
        <div>
          <h3>ช่องของฉัน</h3>
          <span className="muted small">ติ๊ก “เข้าไลฟ์ช่องนี้” แล้วบัญชีกลางจะเข้าไปเองเมื่อช่องขึ้นไลฟ์ เพื่อเก็บคอมเมนต์ ถ่ายภาพ และคอมเมนต์ตามสคริป</span>
        </div>
        <div className="row gap">
          <button className="btn" disabled={!hub.monitor.length} title={hub.monitor.length ? '' : 'ติ๊ก “เข้าไลฟ์ช่องนี้” อย่างน้อยหนึ่งช่องก่อน'} onClick={monitorWall}>{Icon.film} ดูทุกจอ</button>
          <button className="btn primary" onClick={() => setEdit('new')}>{Icon.plus} เพิ่มช่อง</button>
        </div>
      </div>
      {rows.length === 0 ? <Empty icon={Icon.grid} title="ยังไม่มีช่อง" text="กด “เพิ่มช่อง” แล้วใส่ชื่อ @ ของช่องบน TikTok" /> : (
        <div className="table-wrap">
          <table className="hub-table">
            <thead><tr><th>ช่อง</th><th className="c">เข้าไลฟ์ช่องนี้</th>{hosts ? <th className="c">จับหน้าคนไลฟ์</th> : null}<th /></tr></thead>
            <tbody>
              {rows.map((r) => {
                const on = hub.channels.includes(r.id);
                const isHub = r.id === hub.accountId;
                return (
                  <tr key={r.id}>
                    <td>
                      <b>{r.name}</b> {r.live ? <Badge tone="live">LIVE</Badge> : null}{isHub ? <> <Badge tone="info">บัญชีกลาง</Badge></> : null}
                      <span className="muted small block">
                        {r.handle ? '@' + r.handle : <button className="link" onClick={() => setEdit(r)}>ใส่ชื่อ @ ของช่อง</button>} · {r.account ? 'ไลฟ์จากแอปนี้' : 'ไลฟ์จากที่อื่น'}
                      </span>
                    </td>
                    <td className="c"><input type="checkbox" aria-label={`เข้าไลฟ์ ${r.name}`} checked={on} disabled={busy} onChange={(e) => look(r, e.target.checked)} /></td>
                    {hosts ? (
                      <td className="c">
                        <input type="checkbox" aria-label={`จับหน้าคนไลฟ์ของ ${r.name}`} checked={!!r.handle && hosts.isOn(r.handle)} disabled={!r.handle || (!on && !hosts.isOn(r.handle))}
                          title={!r.handle ? 'ใส่ชื่อ @ ของช่องก่อน' : on ? '' : 'ติ๊ก “เข้าไลฟ์ช่องนี้” ก่อน'} onChange={(e) => hosts.setOn(r.handle, e.target.checked)} />
                      </td>
                    ) : null}
                    <td>
                      <div className="row gap end">
                        <WatchButton hub={hub} id={r.id} />
                        <button className="btn small" onClick={() => setEdit(r)}>แก้ไข</button>
                        {r.account ? <a className="btn small" href={`#/account/${r.id}`} title="Stream key, เพลย์ลิสต์ และการเชื่อม TikTok">ตั้งค่าไลฟ์</a>
                          : <button className="icon-btn" aria-label={`ลบช่อง ${r.name}`} title="ลบช่องนี้" onClick={() => setGone(r)}>{Icon.trash}</button>}
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {edit === 'new' ? <AddChannel onClose={() => setEdit(null)} onDone={reload} /> : null}
      {edit && edit !== 'new' ? <EditChannel row={edit} hosts={hosts} save={save} onClose={() => setEdit(null)} onDone={reload} /> : null}
      {gone ? (
        <Confirm title={`ลบช่อง ${gone.name}`} text="บัญชีกลางจะเลิกเข้าไลฟ์ช่องนี้ ภาพและคอมเมนต์ที่เก็บไว้แล้วไม่ถูกลบ" confirmLabel="ลบช่อง" danger onClose={() => setGone(null)}
          onConfirm={async () => {
            try {
              await api.removeHubChannel(gone.id);
              if (hosts?.isOn(gone.handle)) await hosts.setOn(gone.handle, false, true);
              toast(`ลบช่อง ${gone.name} แล้ว`);
            } catch (e) { toast(errMsg(e), 'error'); }
            reload();
          }} />
      ) : null}
    </section>
  );
}

const OWNED = 'ยืนยันว่าเป็นช่องของฉันเอง หรือฉันเป็นผู้ดูแล (moderator) ของช่องนี้ — ระบบไม่ให้ไปคอมเมนต์ในไลฟ์ของคนอื่น เพราะ TikTok ถือเป็นสแปม';

function EditChannel({ row, hosts, save, onClose, onDone }: {
  row: Row; hosts: HostsTool | null; save: (p: Record<string, unknown>, ok?: string) => Promise<boolean>; onClose: () => void; onDone: () => void;
}) {
  const [name, setName] = useState(row.name);
  const [handle, setHandle] = useState(row.handle);
  const [owned, setOwned] = useState(false);
  const [busy, setBusy] = useState(false);
  const linked = !!row.account?.handle;
  const moved = plain(handle).toLowerCase() !== row.handle.toLowerCase();
  const ready = row.account ? name.trim() !== '' : plain(handle) !== '' && (!moved || owned);
  const submit = async () => {
    setBusy(true);
    try {
      if (row.account) {
        if (name.trim() !== row.name) await api.updateAccount(row.id, { name: name.trim() });
        if (moved && !(await save({ handles: { [row.id]: plain(handle) } }))) return;
      } else await api.editHubChannel(row.id, { name, handle, owned });
      // Faces are switched on per @name: take the choice along.
      if (moved && row.handle && hosts?.isOn(row.handle)) {
        await hosts.setOn(row.handle, false, true);
        if (plain(handle)) await hosts.setOn(plain(handle), true, true);
      }
      toast('บันทึกช่องแล้ว');
      onDone();
      onClose();
    } catch (e) { toast(errMsg(e), 'error'); } finally { setBusy(false); }
  };
  return (
    <Modal title="แก้ไขช่อง" onClose={onClose}>
      <label className="field"><span>ชื่อช่อง</span><input value={name} onChange={(e) => setName(e.target.value)} maxLength={60} autoFocus /></label>
      <label className="field">
        <span>ชื่อ @ บน TikTok</span>
        <input value={handle} disabled={linked} onChange={(e) => setHandle(e.target.value)} placeholder="@myshop" />
        {linked ? <span className="muted small">มาจากบัญชี TikTok ที่เชื่อมไว้ ถ้าจะเปลี่ยน ให้เชื่อมบัญชีใหม่ที่ <a href={`#/account/${row.id}`}>ตั้งค่าไลฟ์</a></span> : null}
      </label>
      {!row.account && moved && plain(handle) ? (
        <label className="switch-row" style={{ margin: '4px 0 12px' }}><input type="checkbox" checked={owned} onChange={(e) => setOwned(e.target.checked)} /><span className="small">{OWNED}</span></label>
      ) : null}
      <div className="row end gap">
        <button className="btn ghost" onClick={onClose} disabled={busy}>ยกเลิก</button>
        <button className="btn primary" disabled={busy || !ready} onClick={submit}>บันทึก</button>
      </div>
    </Modal>
  );
}

function AddChannel({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const [kind, setKind] = useState<'app' | 'external'>('external');
  const [name, setName] = useState('');
  const [handle, setHandle] = useState('');
  const [owned, setOwned] = useState(false);
  const [busy, setBusy] = useState(false);
  const ready = kind === 'app' ? name.trim() !== '' : handle.trim() !== '' && owned;
  const submit = async () => {
    setBusy(true);
    try {
      await api.addHubChannel({ kind, name, handle, owned });
      toast(kind === 'app' ? `เพิ่มช่อง ${name} แล้ว — ตั้ง Stream key และเพลย์ลิสต์ได้ที่ปุ่ม “ตั้งค่าไลฟ์”` : `เพิ่มช่อง @${handle.replace(/^@/, '')} แล้ว`);
      onDone();
      onClose();
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal title="เพิ่มช่อง" onClose={onClose}>
      <div className="col gap" style={{ gap: 8 }}>
        <label className="switch-row hub-ch">
          <input type="radio" checked={kind === 'external'} onChange={() => setKind('external')} />
          <span><b>ช่องของฉันที่ไลฟ์จากที่อื่น</b><span className="muted small block">เช่น ไลฟ์จากมือถือ หรือ TikTok LIVE Studio — บอกแค่ชื่อ @ ของช่อง</span></span>
        </label>
        <label className="switch-row hub-ch">
          <input type="radio" checked={kind === 'app'} onChange={() => setKind('app')} />
          <span><b>ช่องที่จะไลฟ์จากแอปนี้</b><span className="muted small block">สร้างบัญชีไลฟ์ใหม่ในแอป แล้วใส่ Stream key / เพลย์ลิสต์ที่ปุ่ม “ตั้งค่าไลฟ์”</span></span>
        </label>
      </div>
      <label className="field"><span>ชื่อช่อง{kind === 'external' ? ' (ไม่บังคับ)' : ''}</span><input value={name} onChange={(e) => setName(e.target.value)} placeholder="เช่น ร้านเสื้อ ช่อง 3" maxLength={60} /></label>
      <label className="field"><span>ชื่อ @ บน TikTok{kind === 'app' ? ' (ไม่บังคับ ถ้าจะเชื่อม TikTok ทีหลัง)' : ''}</span><input value={handle} onChange={(e) => setHandle(e.target.value)} placeholder="@myshop" /></label>
      {kind === 'external' ? (
        <label className="switch-row" style={{ margin: '4px 0 12px' }}>
          <input type="checkbox" checked={owned} onChange={(e) => setOwned(e.target.checked)} />
          <span className="small">{OWNED}</span>
        </label>
      ) : null}
      <div className="row end gap">
        <button className="btn ghost" onClick={onClose} disabled={busy}>ยกเลิก</button>
        <button className="btn primary" disabled={busy || !ready} onClick={submit}>เพิ่มช่อง</button>
      </div>
    </Modal>
  );
}

export async function monitorWall() {
  const b = desktop();
  if (!b?.monitorWall) return toast('ดูจอไลฟ์ได้ในแอปผังไลฟ์บนเครื่องเท่านั้น', 'info');
  const r = await b.monitorWall();
  if (!r.ok) toast(r.error ?? 'เปิดจอมอนิเตอร์ไม่ได้', 'error');
}

// Opens one channel's live screen in its own window (with sound).
export function WatchButton({ hub, id }: { hub: ReplyHub; id: string }) {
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
