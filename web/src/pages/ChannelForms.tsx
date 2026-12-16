import { useState } from 'react';
import { api, desktop } from '../api';
import { go } from '../App';
import { errMsg, useData, type Channel } from '../data';
import { Confirm, Icon, Modal, TILES, Tile, toast } from '../ui';

// Adding a channel, its name / @name / picture, and removing it.

const plain = (h: string) => h.trim().replace(/^@/, '');
const OWNED = 'ยืนยันว่าเป็นช่องของฉันเอง หรือฉันเป็นผู้ดูแล (moderator) ของช่องนี้ ผู้ช่วยไม่ไปคอมเมนต์ในไลฟ์ของคนอื่น เพราะ TikTok ถือเป็นสแปม';

export function AddChannel({ onClose }: { onClose: () => void }) {
  const { reload } = useData();
  const [kind, setKind] = useState<'app' | 'external'>('external');
  const [name, setName] = useState('');
  const [handle, setHandle] = useState('');
  const [owned, setOwned] = useState(false);
  const [busy, setBusy] = useState(false);
  const ready = kind === 'app' ? name.trim() !== '' : plain(handle) !== '' && owned;
  const submit = async () => {
    setBusy(true);
    try {
      const before = new Set((await api.accounts()).map((a) => a.id));
      await api.addHubChannel({ kind, name, handle, owned });
      toast(`เพิ่มช่อง ${name.trim() || '@' + plain(handle)} แล้ว`);
      const made = kind === 'app' ? (await api.accounts()).find((a) => !before.has(a.id)) : undefined;
      await reload();
      onClose();
      // A channel fed by this app needs its clips and stream key next.
      if (made) go(`channel/${made.id}/setup/clips`);
    } catch (e) {
      toast(errMsg(e), 'error');
      setBusy(false);
    }
  };
  const option = (k: typeof kind, title: string, text: string) => (
    <label className={kind === k ? 'on' : ''}><input type="radio" name="kind" checked={kind === k} onChange={() => setKind(k)} /><b>{title}</b><span className="muted small">{text}</span></label>
  );
  return (
    <Modal title="เพิ่มช่อง" onClose={onClose}>
      <form onSubmit={(e) => { e.preventDefault(); if (ready && !busy) submit(); }}>
        <div className="radio-cards">
          {option('external', 'ไลฟ์จากที่อื่น', 'เช่น มือถือ หรือ TikTok LIVE Studio')}
          {option('app', 'ไลฟ์จากแอปนี้', 'แอปเล่นคลิปที่อัดไว้ให้')}
        </div>
        {kind === 'external' ? <label className="field"><span>ชื่อ @ บน TikTok</span><input autoFocus value={handle} onChange={(e) => setHandle(e.target.value)} placeholder="@myshop" /></label> : null}
        <label className="field"><span>ชื่อช่อง{kind === 'external' ? ' (ไม่บังคับ)' : ''}</span><input value={name} onChange={(e) => setName(e.target.value)} placeholder="เช่น ร้านเสื้อ ช่อง 3" maxLength={60} /></label>
        {kind === 'app' ? <label className="field"><span>ชื่อ @ บน TikTok (ใส่ทีหลังได้)</span><input value={handle} onChange={(e) => setHandle(e.target.value)} placeholder="@myshop" /></label>
          : <label className="switch-row" style={{ margin: '4px 0 12px', alignItems: 'flex-start' }}><input type="checkbox" checked={owned} onChange={(e) => setOwned(e.target.checked)} /><span className="small">{OWNED}</span></label>}
        <div className="row end gap">
          <button type="button" className="btn ghost" onClick={onClose} disabled={busy}>ยกเลิก</button>
          <button className="btn primary" disabled={busy || !ready}>เพิ่มช่อง</button>
        </div>
      </form>
    </Modal>
  );
}

/** Name, @name and picture of one channel, in its setup. */
export function ChannelBasics({ c }: { c: Channel }) {
  const { hosts, save, reload, findPhoto } = useData();
  const [finding, setFinding] = useState(false);
  const [name, setName] = useState(c.name);
  const [handle, setHandle] = useState(c.handle);
  const [owned, setOwned] = useState(false);
  const [busy, setBusy] = useState(false);
  const [gone, setGone] = useState(false);
  const linked = !!c.account?.handle;
  const pictures = [
    ...(c.photo ? [{ key: '', label: 'รูปโปรไฟล์จาก TikTok' }] : []),
    { key: 'letter', label: 'ตัวอักษรแรกของชื่อ' },
    ...Object.entries(TILES).map(([key, t]) => ({ key, label: t.label })),
  ];
  const chosen = c.icon || (c.photo ? '' : 'letter');
  const moved = plain(handle).toLowerCase() !== c.handle.toLowerCase();
  const dirty = name.trim() !== c.name || moved;
  const ready = dirty && (c.account ? name.trim() !== '' : plain(handle) !== '' && (!moved || owned));
  const submit = async () => {
    setBusy(true);
    try {
      if (c.account) {
        if (name.trim() !== c.name) await api.updateAccount(c.id, { name: name.trim() });
        if (moved && !(await save({ handles: { [c.id]: plain(handle) } }))) return;
      } else await api.editHubChannel(c.id, { name, handle, owned });
      // Faces are switched on per @name: take the choice along.
      if (moved && c.handle && hosts?.isOn(c.handle)) {
        await hosts.setOn(c.handle, false, true);
        if (plain(handle)) await hosts.setOn(plain(handle), true, true);
      }
      toast('บันทึกช่องแล้ว');
      await reload();
      // Another @name is another channel, with its own address here.
      if (!c.account && moved) {
        const hub = await api.replyHub();
        const now = hub.extra.find((x) => x.handle.toLowerCase() === plain(handle).toLowerCase());
        if (now) go(`channel/${now.id}/setup`);
      }
    } catch (e) { toast(errMsg(e), 'error'); } finally { setBusy(false); }
  };
  return (
    <div className="col gap">
      <section className="card">
        <h3>รูปช่อง</h3>
        <div className="icon-pick">
          {pictures.map((p) => (
            <button key={p.key} className={chosen === p.key ? 'on' : ''} aria-pressed={chosen === p.key} aria-label={p.label} title={p.label} onClick={() => save({ icons: { [c.id]: p.key } })}>
              <Tile name={c.name} icon={p.key} photo={c.photo} size={52} />
            </button>
          ))}
        </div>
        {findPhoto && c.handle ? (
          <div className="row gap wrap" style={{ marginTop: 14 }}>
            <button className="btn" disabled={finding} onClick={async () => {
              setFinding(true);
              if (await findPhoto(c.handle)) { if (c.icon) await save({ icons: { [c.id]: '' } }); toast('ใช้รูปโปรไฟล์จาก TikTok แล้ว'); }
              setFinding(false);
            }}>{Icon.down2} {finding ? 'กำลังดึงรูป…' : c.photo ? 'ดึงรูปใหม่ตอนนี้' : 'ลองดึงตอนนี้'}</button>
            <span className="muted small">{c.photo ? `แอปดึงรูปของ @${c.handle} ให้เอง และเช็กรูปใหม่ทุก 7 วัน` : `แอปกำลังดึงรูปของ @${c.handle} ให้เอง ไม่ต้องกด`}</span>
          </div>
        ) : null}
      </section>
      <form className="card" onSubmit={(e) => { e.preventDefault(); if (ready && !busy) submit(); }}>
        <h3>ชื่อ</h3>
        <label className="field"><span>ชื่อช่อง</span><input value={name} onChange={(e) => setName(e.target.value)} maxLength={60} /></label>
        <label className="field">
          <span>ชื่อ @ บน TikTok</span>
          <input value={handle} disabled={linked} onChange={(e) => setHandle(e.target.value)} placeholder="@myshop" />
          {linked ? <span className="muted small" style={{ fontWeight: 400 }}>มาจากบัญชี TikTok ที่เชื่อมไว้ ถ้าจะเปลี่ยน ให้<a href={`#/channel/${c.id}/setup/tiktok`}>เชื่อมบัญชีใหม่</a></span> : null}
        </label>
        {!c.account && moved && plain(handle) ? (
          <label className="switch-row" style={{ margin: '4px 0 12px', alignItems: 'flex-start' }}><input type="checkbox" checked={owned} onChange={(e) => setOwned(e.target.checked)} /><span className="small">{OWNED}</span></label>
        ) : null}
        <button className="btn primary" disabled={busy || !ready}>บันทึก</button>
      </form>
      <div><button className="btn danger-line" disabled={c.live && !!c.account} title={c.live && c.account ? 'ปิดไลฟ์ก่อน' : ''} onClick={() => setGone(true)}>{Icon.trash} ลบช่องนี้</button></div>
      {gone ? <DeleteChannel c={c} onClose={() => setGone(false)} /> : null}
    </div>
  );
}

export function DeleteChannel({ c, onClose }: { c: Channel; onClose: () => void }) {
  const { hosts, reload } = useData();
  return (
    <Confirm title={`ลบช่อง ${c.name}`} confirmLabel="ลบช่อง" danger onClose={onClose}
      text={c.account
        ? 'ลบช่องนี้พร้อมการเชื่อม TikTok, Stream key และกฎตอบแชทที่เก็บในเครื่อง กู้คืนไม่ได้ ประวัติไลฟ์ยังอยู่'
        : 'ผู้ช่วยจะเลิกเข้าไลฟ์ช่องนี้ ภาพและคอมเมนต์ที่เก็บไว้แล้วไม่ถูกลบ'}
      onConfirm={async () => {
        try {
          if (c.account) {
            await desktop()?.logoutTikTok(c.id);
            await api.deleteAccount(c.id);
          } else await api.removeHubChannel(c.id);
          if (c.handle && hosts?.isOn(c.handle)) await hosts.setOn(c.handle, false, true);
          toast(`ลบช่อง ${c.name} แล้ว`);
          go('');
        } catch (e) { toast(errMsg(e), 'error'); }
        await reload();
      }} />
  );
}
