import { useState } from 'react';
import { api, desktop, type PinCue, type Playlist, type PlaylistItem, type Video } from '../api';
import { formatBytes, formatCountdown, formatDate, formatMMSS, parseMMSS, thaiDuration } from '../format';
import { Badge, Confirm, Empty, Icon, Modal, toast, usePoll } from '../ui';

const errMsg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function VideosPage() {
  const vids = usePoll(() => api.videos(), 3000);
  const pls = usePoll(() => api.playlists(), 0);
  const [tab, setTab] = useState<'playlists' | 'library'>('playlists');
  const reloadAll = () => {
    vids.reload();
    pls.reload();
  };

  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>คลังวิดีโอ</h1>
          <p className="muted">เก็บคลิปที่อัดไว้ จัดเป็นเพลย์ลิสต์ และวางผังเวลาปักหมุดสินค้าในแต่ละคลิป</p>
        </div>
        <ImportButton onDone={reloadAll} />
      </header>
      <div className="tabs">
        <button className={`tab ${tab === 'playlists' ? 'active' : ''}`} onClick={() => setTab('playlists')}>
          เพลย์ลิสต์ {pls.data ? <span className="count">{pls.data.length}</span> : null}
        </button>
        <button className={`tab ${tab === 'library' ? 'active' : ''}`} onClick={() => setTab('library')}>
          วิดีโอทั้งหมด {vids.data ? <span className="count">{vids.data.items.length}</span> : null}
        </button>
      </div>
      {tab === 'playlists' ? (
        <PlaylistManager playlists={pls.data} videos={vids.data?.items ?? []} reload={reloadAll} />
      ) : (
        <Library data={vids.data} reload={reloadAll} />
      )}
    </div>
  );
}

function ImportButton({ onDone }: { onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const [manual, setManual] = useState(false);
  const [paths, setPaths] = useState('');
  const bridge = desktop();

  async function doImport(list: string[]) {
    if (!list.length) return;
    setBusy(true);
    try {
      const r = await api.importVideos(list, true);
      const ok = r.results.filter((x) => x.id).length;
      const bad = r.results.filter((x) => x.error);
      if (ok) toast(`เพิ่มวิดีโอแล้ว ${ok} ไฟล์`);
      bad.forEach((b) => toast(`${b.path.split('/').pop()}: ${b.error}`, 'error'));
      onDone();
    } catch (e) {
      toast(errMsg(e), 'error');
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <button
        className="btn primary"
        disabled={busy}
        onClick={async () => {
          if (bridge) doImport(await bridge.pickVideos());
          else setManual(true);
        }}
      >
        {Icon.plus} {busy ? 'กำลังเพิ่ม…' : 'เพิ่มวิดีโอ'}
      </button>
      {manual ? (
        <Modal title="เพิ่มวิดีโอจากที่อยู่ไฟล์" onClose={() => setManual(false)}>
          <textarea rows={4} value={paths} onChange={(e) => setPaths(e.target.value)} placeholder="/Users/…/clip1.mp4 (หนึ่งไฟล์ต่อบรรทัด)" />
          <div className="row end gap" style={{ marginTop: 12 }}>
            <button className="btn primary" onClick={() => { setManual(false); doImport(paths.split('\n').map((p) => p.trim()).filter(Boolean)); }}>เพิ่ม</button>
          </div>
        </Modal>
      ) : null}
    </>
  );
}

function Thumb({ id, has, missing }: { id: string; has: boolean; missing?: boolean }) {
  return (
    <div className="thumb">
      {has ? <img src={`/api/videos/${id}/thumb`} alt="" loading="lazy" /> : <div className="thumb-ph">{Icon.film}</div>}
      {missing ? <span className="thumb-warn">ไม่พบไฟล์</span> : null}
    </div>
  );
}

function Library({ data, reload }: { data: { items: Video[]; totalBytes: number } | null; reload: () => void }) {
  const [del, setDel] = useState<Video | null>(null);
  const [preview, setPreview] = useState<Video | null>(null);
  if (!data) return <p className="muted">กำลังโหลด…</p>;
  if (data.items.length === 0)
    return <Empty icon={Icon.film} title="ยังไม่มีวิดีโอ" text="กด “เพิ่มวิดีโอ” เพื่อเลือกคลิป .mp4 จากเครื่อง ระบบจะคัดลอกเก็บไว้ในคลังของแอป" />;
  return (
    <>
      <div className="muted small" style={{ marginBottom: 10 }}>
        ใช้พื้นที่ {formatBytes(data.totalBytes)} · {data.items.length} ไฟล์
      </div>
      <div className="table-wrap card flush">
        <table>
          <thead>
            <tr>
              <th style={{ width: 92 }}></th>
              <th>ชื่อไฟล์</th>
              <th>ความยาว</th>
              <th>ขนาดภาพ</th>
              <th>รูปแบบ</th>
              <th>ขนาดไฟล์</th>
              <th>อยู่ในเพลย์ลิสต์</th>
              <th>เพิ่มเมื่อ</th>
              <th>เตรียมคลิป</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {data.items.map((v) => (
              <tr key={v.id}>
                <td><button className="plain" onClick={() => setPreview(v)}><Thumb id={v.id} has={v.hasThumb} missing={v.missing} /></button></td>
                <td className="truncate" style={{ maxWidth: 260 }}><b>{v.filename}</b></td>
                <td className="mono">{formatCountdown(v.duration)}</td>
                <td>{v.width}×{v.height} {v.height > v.width ? <Badge tone="info">แนวตั้ง</Badge> : null}</td>
                <td className="small muted">{v.vcodec}{v.acodec ? ' / ' + v.acodec : ' / ไม่มีเสียง'}</td>
                <td>{formatBytes(v.sizeBytes)}</td>
                <td>{v.usedIn || '—'}</td>
                <td className="small muted">{formatDate(v.createdAt)}</td>
                <td>
                  {v.prepareState === 'preparing' ? <Badge tone="warn">กำลังเตรียม…</Badge>
                    : v.prepareState === 'done' ? <Badge tone="ok">พร้อมส่งตรง</Badge>
                    : <button className="btn small" title="แปลงเป็น H.264/AAC มาตรฐานเดียวกัน ให้ส่งต่อไฟล์ตรงได้ลื่น" onClick={async () => { try { await api.prepareVideo(v.id); reload(); } catch (e) { toast(errMsg(e), 'error'); } }}>เตรียม</button>}
                  {v.prepareState === 'error' ? <div className="error-text small" title={v.prepareError}>เตรียมไม่สำเร็จ</div> : null}
                </td>
                <td><button className="icon-btn" aria-label="ลบวิดีโอ" onClick={() => setDel(v)}>{Icon.trash}</button></td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {del ? (
        <Confirm title="ลบวิดีโอ" danger confirmLabel="ลบ" text={`ลบ "${del.filename}" ออกจากคลังและทุกเพลย์ลิสต์?`} onClose={() => setDel(null)}
          onConfirm={async () => { try { await api.deleteVideo(del.id); toast('ลบแล้ว'); reload(); } catch (e) { toast(errMsg(e), 'error'); } }} />
      ) : null}
      {preview ? (
        <Modal title={preview.filename} onClose={() => setPreview(null)} wide>
          <video src={`/api/videos/${preview.id}/file`} controls autoPlay className="preview-video" />
        </Modal>
      ) : null}
    </>
  );
}

function PlaylistManager({ playlists, videos, reload }: { playlists: Playlist[] | null; videos: Video[]; reload: () => void }) {
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState('');
  const [selected, setSelected] = useState<string | null>(null);
  const current = playlists?.find((p) => p.id === selected) ?? playlists?.[0] ?? null;

  async function create() {
    try {
      const r = await api.createPlaylist(name);
      setCreating(false);
      setName('');
      setSelected(r.id);
      reload();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  }

  if (!playlists) return <p className="muted">กำลังโหลด…</p>;
  return (
    <div className="pl-layout">
      <aside className="card flush pl-list">
        <div className="pl-list-head">
          <b>เพลย์ลิสต์</b>
          <button className="btn small" onClick={() => setCreating(true)}>{Icon.plus} สร้าง</button>
        </div>
        {playlists.map((p) => (
          <button key={p.id} className={`pl-row ${current?.id === p.id ? 'active' : ''}`} onClick={() => setSelected(p.id)}>
            <div className="truncate"><b>{p.name}</b></div>
            <div className="muted small">{p.items.length} คลิป · {thaiDuration(p.duration)}</div>
            {p.usedBy.length ? <div className="small used-by">ใช้กับ: {p.usedBy.join(', ')}</div> : null}
          </button>
        ))}
        {playlists.length === 0 ? <p className="muted small pad">ยังไม่มีเพลย์ลิสต์</p> : null}
      </aside>
      {current ? (
        <PlaylistEditor key={current.id} p={current} videos={videos} reload={reload} />
      ) : (
        <Empty icon={Icon.list} title="สร้างเพลย์ลิสต์แรก" text="เพลย์ลิสต์คือลำดับคลิปที่จะเล่นวนระหว่างไลฟ์" action={<button className="btn primary" onClick={() => setCreating(true)}>{Icon.plus} สร้างเพลย์ลิสต์</button>} />
      )}
      {creating ? (
        <Modal title="สร้างเพลย์ลิสต์" onClose={() => setCreating(false)}>
          <label className="field"><span>ชื่อเพลย์ลิสต์</span><input autoFocus maxLength={200} value={name} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && name.trim() && create()} placeholder="เช่น ชุดเช้า สินค้าขายดี" /></label>
          <div className="row end gap" style={{ marginTop: 16 }}>
            <button className="btn ghost" onClick={() => setCreating(false)}>ยกเลิก</button>
            <button className="btn primary" disabled={!name.trim()} onClick={create}>สร้าง</button>
          </div>
        </Modal>
      ) : null}
    </div>
  );
}

function PlaylistEditor({ p, videos, reload }: { p: Playlist; videos: Video[]; reload: () => void }) {
  const [adding, setAdding] = useState(false);
  const [pick, setPick] = useState<string[]>([]);
  const [cuesFor, setCuesFor] = useState<PlaylistItem | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(p.name);
  const [del, setDel] = useState(false);
  const [rulesOpen, setRulesOpen] = useState(false);

  async function move(i: number, dir: -1 | 1) {
    const ids = p.items.map((x) => x.id);
    const j = i + dir;
    if (j < 0 || j >= ids.length) return;
    [ids[i], ids[j]] = [ids[j], ids[i]];
    await api.reorder(p.id, ids);
    reload();
  }

  return (
    <section className="card pl-editor">
      <div className="row between">
        <div>
          {renaming ? (
            <div className="row gap">
              <input value={name} maxLength={200} onChange={(e) => setName(e.target.value)} />
              <button className="btn small primary" onClick={async () => { try { await api.renamePlaylist(p.id, name); setRenaming(false); reload(); } catch (e) { toast(errMsg(e), 'error'); } }}>บันทึก</button>
            </div>
          ) : (
            <h2 className="row gap">{p.name} <button className="link small" onClick={() => setRenaming(true)}>เปลี่ยนชื่อ</button></h2>
          )}
          <div className="muted small">{p.items.length} คลิป · รวม {thaiDuration(p.duration)} · เล่นวนต่อเนื่องจนกว่าจะปิดไลฟ์</div>
        </div>
        <div className="row gap">
          <button className="btn" onClick={() => setRulesOpen(true)}>{Icon.chat} กฎตอบแชทของเพลย์ลิสต์</button>
          <button className="btn primary" onClick={() => { setPick([]); setAdding(true); }}>{Icon.plus} เพิ่มคลิป</button>
          <button className="icon-btn" aria-label="ลบเพลย์ลิสต์" onClick={() => setDel(true)}>{Icon.trash}</button>
        </div>
      </div>

      <div className="timeline">
        {p.items.map((it) => (
          <div key={it.id} className="timeline-seg" style={{ flex: Math.max(it.duration, 1) }} title={it.filename}>
            {it.cues.map((c, k) => (
              <span key={k} className="tl-pin" style={{ left: `${Math.min(100, (c.offsetSeconds / Math.max(it.duration, 1)) * 100)}%` }} />
            ))}
          </div>
        ))}
      </div>

      <ol className="clip-list">
        {p.items.map((it, i) => (
          <li key={it.id}>
            <span className="num">{i + 1}</span>
            <Thumb id={it.videoId} has={it.hasThumb} />
            <div style={{ flex: 1, minWidth: 0 }}>
              <div className="truncate"><b>{it.filename}</b></div>
              <div className="muted small">{formatCountdown(it.duration)} · {it.cues.length ? `${it.cues.length} จุดปักหมุด: ${it.cues.map((c) => `${formatMMSS(c.offsetSeconds)} ${c.product}`).join(', ')}` : 'ยังไม่มีผังปักหมุด'}</div>
            </div>
            <button className="btn small" onClick={() => setCuesFor(it)}>{Icon.pin} ผังปักหมุด</button>
            <div className="col">
              <button className="icon-btn sm" aria-label="เลื่อนขึ้น" disabled={i === 0} onClick={() => move(i, -1)}>{Icon.up}</button>
              <button className="icon-btn sm" aria-label="เลื่อนลง" disabled={i === p.items.length - 1} onClick={() => move(i, 1)}>{Icon.down}</button>
            </div>
            <button className="icon-btn" aria-label="เอาออก" onClick={async () => { await api.removeItem(it.id); reload(); }}>{Icon.trash}</button>
          </li>
        ))}
        {p.items.length === 0 ? <li className="muted">ยังไม่มีคลิป — กด “เพิ่มคลิป”</li> : null}
      </ol>

      {adding ? (
        <Modal title={`เพิ่มคลิปเข้า "${p.name}"`} onClose={() => setAdding(false)} wide>
          {videos.length === 0 ? <p className="muted">คลังยังว่าง — เพิ่มวิดีโอก่อน</p> : (
            <div className="pick-grid">
              {videos.map((v) => {
                const n = pick.filter((x) => x === v.id).length;
                return (
                  <button key={v.id} className={`pick ${n ? 'on' : ''}`} onClick={() => setPick([...pick, v.id])} onContextMenu={(e) => { e.preventDefault(); const i = pick.lastIndexOf(v.id); if (i >= 0) setPick(pick.filter((_, k) => k !== i)); }}>
                    <Thumb id={v.id} has={v.hasThumb} />
                    <div className="truncate small"><b>{v.filename}</b></div>
                    <div className="muted small">{formatCountdown(v.duration)}</div>
                    {n ? <span className="pick-n">{n}</span> : null}
                  </button>
                );
              })}
            </div>
          )}
          <div className="row between" style={{ marginTop: 16 }}>
            <span className="muted small">คลิกเพื่อเพิ่ม (คลิกซ้ำ = ใส่ซ้ำ, คลิกขวา = เอาออก) · เลือกแล้ว {pick.length}</span>
            <button className="btn primary" disabled={!pick.length} onClick={async () => { await api.addItems(p.id, pick); setAdding(false); reload(); }}>เพิ่ม {pick.length} คลิป</button>
          </div>
        </Modal>
      ) : null}
      {rulesOpen ? <PlaylistRules p={p} onClose={() => setRulesOpen(false)} /> : null}
      {cuesFor ? <CueEditor item={cuesFor} onClose={() => setCuesFor(null)} onSaved={reload} /> : null}
      {del ? (
        <Confirm title="ลบเพลย์ลิสต์" danger confirmLabel="ลบ" text={`ลบ "${p.name}"? วิดีโอในคลังยังอยู่${p.usedBy.length ? ` · บัญชีที่ใช้อยู่ (${p.usedBy.join(', ')}) จะต้องเลือกเพลย์ลิสต์ใหม่` : ''}`}
          onClose={() => setDel(false)} onConfirm={async () => { try { await api.deletePlaylist(p.id); reload(); } catch (e) { toast(errMsg(e), 'error'); } }} />
      ) : null}
    </section>
  );
}

type CueRow = { product: string; at: string; dur: string; pid: string };

function CueEditor({ item, onClose, onSaved }: { item: PlaylistItem; onClose: () => void; onSaved: () => void }) {
  const [rows, setRows] = useState<CueRow[]>(
    item.cues.map((c) => ({ product: c.product, at: formatMMSS(c.offsetSeconds), dur: c.durationSeconds ? String(c.durationSeconds) : '', pid: c.productId ?? '' })),
  );
  const parsed = rows.map((r) => ({ r, at: parseMMSS(r.at), dur: r.dur.trim() === '' ? 0 : /^\d+$/.test(r.dur.trim()) ? Number(r.dur) : null }));
  const names = parsed.map((x) => x.r.product.trim().toLowerCase());
  const dupes = new Set(names.filter((n, i) => n && names.indexOf(n) !== i));
  const pastEnd = (at: number | null) => at != null && item.duration > 0 && at >= item.duration;
  const bad = dupes.size > 0 || parsed.some((x) => !x.r.product.trim() || x.at == null || pastEnd(x.at) || x.dur == null || (x.at ?? 0) > 86400 || (x.dur ?? 0) > 86400);
  const basket = usePoll(() => api.allProducts(), 0);
  const set = (i: number, patch: Partial<CueRow>) => setRows(rows.map((r, k) => (k === i ? { ...r, ...patch } : r)));

  async function save() {
    const cues: PinCue[] = parsed.map((x) => ({ product: x.r.product.trim(), offsetSeconds: x.at ?? 0, durationSeconds: x.dur ?? 0, productId: x.r.pid }));
    try {
      await api.putCues(item.id, cues);
      toast('บันทึกผังปักหมุดแล้ว');
      onSaved();
      onClose();
    } catch (e) {
      toast(errMsg(e), 'error');
    }
  }

  return (
    <Modal title={`ผังปักหมุดสินค้า · ${item.filename}`} onClose={onClose} wide>
      <datalist id="basket-products">{[...new Map((basket.data ?? []).map((p) => [p.productId, p])).values()].map((p) => <option key={p.productId} value={p.title}>{p.price}</option>)}</datalist>
      <p className="muted small">ระหว่างไลฟ์ เมื่อคลิปนี้เล่นถึงเวลาที่ตั้ง แอปจะเตือนให้ปักหมุดสินค้า และเตือนเลิกปักเมื่อครบระยะ (เว้นว่าง = ปักค้างไว้) · คลิปยาว {formatCountdown(item.duration)}</p>
      <div className="cue-head small muted"><span>สินค้า</span><span>เวลาในคลิป (นาที:วินาที)</span><span>ปักนาน (วินาที)</span><span></span></div>
      {rows.map((r, i) => (
        <div key={i} className="cue-row">
          <div>
            <input list="basket-products" className={dupes.has(r.product.trim().toLowerCase()) ? 'bad' : ''} value={r.product} onChange={(e) => { const t = e.target.value; const hit = basket.data?.find((p) => p.title === t); set(i, { product: t, pid: hit ? hit.productId : '' }); }} placeholder="ชื่อสินค้า (เลือกจากตะกร้าได้)" />
            {r.pid ? <span className="small" style={{ color: 'var(--ok)' }}>ผูกกับสินค้าในตะกร้า · ปักบน TikTok ได้</span> : null}
          </div>
          <input className={`mono ${parsed[i].at == null || pastEnd(parsed[i].at) ? 'bad' : ''}`} value={r.at} onChange={(e) => set(i, { at: e.target.value })} placeholder="0:30" />
          <input className={`mono ${parsed[i].dur == null ? 'bad' : ''}`} value={r.dur} onChange={(e) => set(i, { dur: e.target.value })} placeholder="ค้างไว้" />
          <button className="icon-btn" aria-label="ลบแถว" onClick={() => setRows(rows.filter((_, k) => k !== i))}>{Icon.trash}</button>
        </div>
      ))}
      {dupes.size ? <p className="error-text small">สินค้าเดียวกันใส่ได้ครั้งเดียวต่อคลิป</p> : null}
      {parsed.some((x) => pastEnd(x.at)) ? <p className="error-text small">เวลาปักหมุดต้องอยู่ก่อนคลิปจบ ({formatCountdown(item.duration)})</p> : null}
      <p className="muted small">ถ้าเวลาเลิกปักเลยตอนคลิปจบ สินค้าจะปักค้างไว้จนถึงหมุดถัดไป (แบบเดียวกับต้นฉบับ)</p>
      <button className="btn small" onClick={() => setRows([...rows, { product: '', at: rows.length ? rows[rows.length - 1].at : '0:00', dur: '', pid: '' }])}>{Icon.plus} เพิ่มจุดปักหมุด</button>
      <div className="row end gap" style={{ marginTop: 16 }}>
        <button className="btn ghost" onClick={onClose}>ยกเลิก</button>
        <button className="btn primary" disabled={bad} onClick={save}>บันทึก</button>
      </div>
    </Modal>
  );
}

function PlaylistRules({ p, onClose }: { p: Playlist; onClose: () => void }) {
  const rules = usePoll(() => api.playlistRules(p.id), 0, [p.id]);
  const [kw, setKw] = useState('');
  const [resp, setResp] = useState('');
  const [mt, setMt] = useState<'contains' | 'exact'>('contains');
  return (
    <Modal title={`กฎตอบแชทของ "${p.name}"`} onClose={onClose} wide>
      <p className="muted small">ใช้เฉพาะตอนไลฟ์เพลย์ลิสต์นี้ และถูกตรวจก่อนกฎของบัญชี เหมาะกับคำถามเฉพาะสินค้าในชุดนี้</p>
      <div className="rule-form">
        <input value={kw} maxLength={64} onChange={(e) => setKw(e.target.value)} placeholder="คำค้น" />
        <select value={mt} onChange={(e) => setMt(e.target.value as 'contains' | 'exact')}>
          <option value="contains">มีคำนี้</option>
          <option value="exact">ตรงทั้งข้อความ</option>
        </select>
        <textarea value={resp} maxLength={500} onChange={(e) => setResp(e.target.value)} placeholder="ข้อความตอบ" />
        <div className="row end"><button className="btn primary" disabled={!kw.trim() || !resp.trim()} onClick={async () => { try { await api.createPlaylistRule(p.id, { keyword: kw, response: resp, matchType: mt }); setKw(''); setResp(''); rules.reload(); } catch (e) { toast(errMsg(e), 'error'); } }}>{Icon.plus} เพิ่มกฎ</button></div>
      </div>
      <div className="rule-list">
        {rules.data?.map((r) => (
          <div key={r.id} className={`rule ${r.enabled ? '' : 'off'}`}>
            <label className="switch-row"><input type="checkbox" checked={r.enabled} onChange={async (e) => { await api.updateRule({ ...r, enabled: e.target.checked }); rules.reload(); }} /></label>
            <div style={{ flex: 1, minWidth: 0 }}><div><b>{r.keyword}</b> <Badge tone="muted">{r.matchType === 'exact' ? 'ตรงทั้งข้อความ' : 'มีคำนี้'}</Badge></div><div className="muted small">{r.response}</div></div>
            <button className="icon-btn" aria-label="ลบกฎ" onClick={async () => { await api.deleteRule(r.id); rules.reload(); }}>{Icon.trash}</button>
          </div>
        ))}
        {rules.data?.length === 0 ? <p className="muted small">ยังไม่มีกฎของเพลย์ลิสต์นี้</p> : null}
      </div>
    </Modal>
  );
}
