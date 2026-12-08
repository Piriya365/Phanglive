//! Video library, playlists, pin cues and clip preparation (api.go, features.go).

use rusqlite::params;

use crate::app::{App, Req, lock};
use crate::gojson::{self, Fields, J};
use crate::model::{PinCue, load_cues, sql_err};
use crate::resp::{self, Resp};
use crate::servefile;
use crate::text::{normalize_video_filename, rune_count, truncate};

const MAX_PLAYLIST_LEN: usize = 200;
const MAX_CUE_SECONDS: i64 = 86400;
const MAX_FILENAME_BYTES: usize = 255;

fn cues_json(list: Option<Vec<PinCue>>) -> J {
    list.map_or(J::Null, |l| J::Arr(l.iter().map(PinCue::to_json).collect()))
}

fn invalid_name() -> Resp {
    resp::api_err(
        400,
        "INVALID_NAME",
        &format!("ชื่อเพลย์ลิสต์ต้องมี 1–{MAX_PLAYLIST_LEN} ตัวอักษร"),
    )
}

/// `{"name": …}` decoded leniently (`_ = readBody(r, &in)`).
fn lenient_name(r: &Req) -> String {
    let mut name = String::new();
    if let Ok(v) = r.json() {
        let mut err = false;
        for (_, val) in Fields::of(&v, &["name"], &mut err).items {
            gojson::set_str(val, &mut name, &mut err);
        }
    }
    name.trim().to_string()
}

impl App {
    fn library_dir(&self) -> String {
        self.data_path(&["library"])
    }

    // ---------------------------------------------------------------- videos

    pub fn h_list_videos(&self) -> Resp {
        type Row = (
            String,
            String,
            String,
            i64,
            f64,
            i64,
            i64,
            String,
            String,
            String,
            String,
            String,
            String,
            i64,
        );
        let rows: Vec<Row> = {
            let c = self.conn();
            let mut st = match c.prepare(
                "SELECT v.id,v.filename,v.path,v.size_bytes,v.duration_sec,v.width,v.height,v.vcodec,v.acodec,v.thumb_path,v.created_at,v.prepare_state,v.prepare_error,
	 (SELECT COUNT(DISTINCT playlist_id) FROM playlist_items i WHERE i.video_id=v.id) FROM videos v ORDER BY v.created_at DESC",
            ) {
                Ok(s) => s,
                Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
            };
            let it = match st.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                    r.get(13)?,
                ))
            }) {
                Ok(i) => i,
                Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
            };
            it.filter_map(Result::ok).collect()
        };
        let mut total: i64 = 0;
        let mut items = Vec::new();
        for (id, filename, path, size, dur, w, h, vc, ac, thumb, created, prep, prep_err, used) in
            rows
        {
            let missing = std::fs::metadata(&path).is_err();
            total += size;
            items.push(J::obj([
                ("id", J::str(id)),
                ("filename", J::str(filename)),
                ("path", J::str(path)),
                ("sizeBytes", J::int(size)),
                ("duration", J::float(dur)),
                ("width", J::int(w)),
                ("height", J::int(h)),
                ("vcodec", J::str(vc)),
                ("acodec", J::str(ac)),
                ("hasThumb", J::Bool(!thumb.is_empty())),
                ("missing", J::Bool(missing)),
                ("usedIn", J::int(used)),
                ("createdAt", J::str(created)),
                ("prepareState", J::str(prep)),
                ("prepareError", J::str(prep_err)),
            ]));
        }
        resp::json(
            200,
            &J::map([("items", J::Arr(items)), ("totalBytes", J::int(total))]),
        )
    }

    pub fn h_import_videos(&self, r: &Req) -> Resp {
        let mut paths: Vec<String> = Vec::new();
        let mut copy = false;
        let ok = match r.json() {
            Ok(v) => {
                let mut err = false;
                for (i, val) in Fields::of(&v, &["paths", "copy"], &mut err).items {
                    match i {
                        0 => gojson::set_vec_str(val, &mut paths, &mut err),
                        _ => gojson::set_bool(val, &mut copy, &mut err),
                    }
                }
                !err
            }
            Err(_) => false,
        };
        if !ok || paths.is_empty() {
            return resp::api_err(400, "INVALID_REQUEST", "ยังไม่ได้เลือกไฟล์");
        }
        let lib_dir = self.library_dir();
        let thumb_dir = self.data_path(&["thumbs"]);
        let _ = std::fs::create_dir_all(&lib_dir);
        let _ = std::fs::create_dir_all(&thumb_dir);
        let mut results = Vec::new();
        for p in &paths {
            let mut id_out = String::new();
            let mut error = String::new();
            let st = std::fs::metadata(p);
            let ext = crate::text::go_lower(crate::gopath::ext(p));
            let name = normalize_video_filename(&crate::gopath::base(p));
            if st.as_ref().map_or(true, |m| m.is_dir()) {
                error = "ไม่พบไฟล์".into();
            } else if ext != ".mp4" {
                error = "รองรับเฉพาะไฟล์ .mp4 เท่านั้น".into();
            } else if name.len() > MAX_FILENAME_BYTES {
                error = format!("ชื่อไฟล์ยาวเกิน {MAX_FILENAME_BYTES} ตัวอักษร");
            } else {
                let size = st.as_ref().map_or(0, |m| m.len() as i64);
                let id = phang_core::new_id();
                let mut dst = p.clone();
                'one: {
                    if copy {
                        dst = crate::gopath::join(&[&lib_dir, &format!("{id}-{name}")]);
                        if crate::api::options::copy_file(p, &dst).is_err() {
                            error = "คัดลอกไฟล์ไม่สำเร็จ".into();
                            break 'one;
                        }
                    }
                    let ffprobe = self.ffprobe();
                    let pr = if ffprobe.is_empty() {
                        Err("ไม่พบ ffprobe".to_string())
                    } else {
                        self.media.probe(&ffprobe, &dst)
                    };
                    let pr = match pr {
                        Ok(pr) if !pr.vcodec.is_empty() => pr,
                        _ => {
                            error = "อ่านไฟล์วิดีโอนี้ไม่ได้".into();
                            if copy {
                                let _ = std::fs::remove_file(&dst);
                            }
                            break 'one;
                        }
                    };
                    let mut thumb = crate::gopath::join(&[&thumb_dir, &format!("{id}.jpg")]);
                    let ff = self.ffmpeg();
                    let made = !ff.is_empty()
                        && self
                            .media
                            .make_thumb(&ff, &dst, &thumb, pr.duration)
                            .is_ok();
                    if !made {
                        thumb.clear();
                    }
                    if let Err(e) = self.conn().execute(
                        "INSERT INTO videos(id,filename,path,size_bytes,duration_sec,width,height,vcodec,acodec,thumb_path,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                        params![id, name, dst, size, pr.duration, pr.width, pr.height, pr.vcodec, pr.acodec, thumb, phang_core::now_iso()],
                    ) {
                        error = sql_err(&e);
                        break 'one;
                    }
                    id_out = id;
                }
            }
            let mut row = J::obj([("path", J::str(p))]);
            if !id_out.is_empty() {
                row.push("id", J::str(id_out));
            }
            if !error.is_empty() {
                row.push("error", J::str(error));
            }
            results.push(row);
        }
        resp::json(200, &J::map([("results", J::Arr(results))]))
    }

    pub fn h_delete_video(&self, vid: &str) -> Resp {
        let row: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT path,thumb_path FROM videos WHERE id=?",
                [vid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let Some((path, thumb)) = row else {
            return resp::api_err(404, "VIDEO_NOT_FOUND", "ไม่พบวิดีโอ");
        };
        if self.mgr.video_airing(vid) {
            return resp::api_err(409, "VIDEO_AIRING", "คลิปนี้กำลังออกอากาศอยู่ ปิดไลฟ์ก่อนแล้วค่อยลบ");
        }
        let _ = self.conn().execute("DELETE FROM videos WHERE id=?", [vid]);
        if path.starts_with(&self.library_dir()) {
            let _ = std::fs::remove_file(&path);
        }
        if !thumb.is_empty() {
            let _ = std::fs::remove_file(&thumb);
        }
        resp::empty(204)
    }

    pub fn h_thumb(&self, r: &Req) -> Resp {
        let thumb: Option<String> = self
            .conn()
            .query_row("SELECT thumb_path FROM videos WHERE id=?", [r.p(0)], |x| {
                x.get(0)
            })
            .ok();
        match thumb {
            Some(t) if !t.is_empty() => {
                servefile::serve_file(r, &t, Some((http::header::CACHE_CONTROL, "max-age=86400")))
            }
            _ => resp::not_found(),
        }
    }

    pub fn h_video_file(&self, r: &Req) -> Resp {
        let path: Option<String> = self
            .conn()
            .query_row("SELECT path FROM videos WHERE id=?", [r.p(0)], |x| x.get(0))
            .ok();
        match path {
            Some(p) => servefile::serve_file(r, &p, None),
            None => resp::not_found(),
        }
    }

    pub fn h_prepare_video(&self, vid: &str) -> Resp {
        let row: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT path,prepare_state FROM videos WHERE id=?",
                [vid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let Some((path, state)) = row else {
            return resp::api_err(404, "VIDEO_NOT_FOUND", "ไม่พบวิดีโอ");
        };
        if state == "preparing" {
            return resp::json(202, &J::map([("state", J::str(state))]));
        }
        if self.mgr.video_airing(vid) {
            return resp::api_err(409, "VIDEO_AIRING", "คลิปนี้กำลังออกอากาศ ปิดไลฟ์ก่อนแล้วค่อยเตรียม");
        }
        let bin = self.ffmpeg();
        if bin.is_empty() {
            return resp::api_err(400, "FFMPEG_MISSING", "ไม่พบ ffmpeg");
        }
        let _ = self.conn().execute(
            "UPDATE videos SET prepare_state='preparing', prepare_error='' WHERE id=?",
            [vid],
        );
        let me = self.arc();
        let vid = vid.to_string();
        std::thread::spawn(move || me.prepare_worker(&bin, &vid, &path));
        resp::json(202, &J::map([("state", J::str("preparing"))]))
    }

    /// The goroutine of `hPrepareVideo` (one at a time).
    fn prepare_worker(&self, bin: &str, vid: &str, path: &str) {
        let _one = lock(&self.prepare_lock);
        let dst = crate::gopath::join(&[
            &self.library_dir(),
            &format!("{vid}-prepared-{}.mp4", chrono::Utc::now().timestamp()),
        ]);
        let _ = std::fs::create_dir_all(crate::gopath::dir(&dst));
        if let Err(out) = self.media.prepare(bin, path, &dst) {
            let _ = std::fs::remove_file(&dst);
            let _ = self.conn().execute(
                "UPDATE videos SET prepare_state='error', prepare_error=? WHERE id=?",
                params![truncate(out.trim(), 300), vid],
            );
            return;
        }
        let ffprobe = self.ffprobe();
        let pr = if ffprobe.is_empty() {
            Default::default()
        } else {
            self.media.probe(&ffprobe, &dst).unwrap_or_default()
        };
        let size = std::fs::metadata(&dst).map_or(0, |m| m.len() as i64);
        let _ = self.conn().execute(
            "UPDATE videos SET path=?, size_bytes=?, duration_sec=?, width=?, height=?, vcodec=?, acodec=?, prepare_state='done', prepare_error='' WHERE id=?",
            params![dst, size, pr.duration, pr.width, pr.height, pr.vcodec, pr.acodec, vid],
        );
        if path.starts_with(&self.library_dir()) {
            let _ = std::fs::remove_file(path);
        }
        self.audit("video.prepare", "", &crate::gopath::base(&dst));
    }

    // ---------------------------------------------------------------- playlists

    pub fn h_list_playlists(&self) -> Resp {
        let c = self.conn();
        let list: Vec<(String, String, String)> = {
            let mut st =
                match c.prepare("SELECT id,name,created_at FROM playlists ORDER BY created_at") {
                    Ok(s) => s,
                    Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
                };
            match st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
            }
        };
        let mut out = Vec::new();
        for (id, name, created) in list {
            let mut items: Vec<(String, String, String, f64, bool)> = Vec::new();
            let mut duration = 0.0;
            if let Ok(mut st) = c.prepare(
                "SELECT i.id,v.id,v.filename,v.duration_sec,v.thumb_path FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.playlist_id=? ORDER BY i.position",
            ) && let Ok(rows) = st.query_map([&id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, f64>(3)?,
                    !r.get::<_, String>(4)?.is_empty(),
                ))
            }) {
                for it in rows.flatten() {
                    duration += it.3;
                    items.push(it);
                }
            }
            let items_j: Vec<J> = items
                .into_iter()
                .map(|(iid, vid, fname, dur, thumb)| {
                    let cues = Some(load_cues(&c, &iid));
                    J::obj([
                        ("id", J::str(iid)),
                        ("videoId", J::str(vid)),
                        ("filename", J::str(fname)),
                        ("duration", J::float(dur)),
                        ("hasThumb", J::Bool(thumb)),
                        ("cues", cues_json(cues)),
                    ])
                })
                .collect();
            let mut used_by = Vec::new();
            if let Ok(mut st) = c.prepare(
                "SELECT CASE WHEN name<>'' THEN name WHEN nickname<>'' THEN nickname ELSE handle END FROM accounts WHERE playlist_id=?",
            ) && let Ok(rows) = st.query_map([&id], |r| r.get::<_, String>(0))
            {
                used_by = rows.flatten().collect();
            }
            out.push(J::obj([
                ("id", J::str(id)),
                ("name", J::str(name)),
                ("createdAt", J::str(created)),
                ("items", J::Arr(items_j)),
                ("duration", J::float(duration)),
                ("usedBy", J::strs(used_by)),
            ]));
        }
        resp::json(200, &J::map([("items", J::Arr(out))]))
    }

    pub fn h_create_playlist(&self, r: &Req) -> Resp {
        let name = lenient_name(r);
        if name.is_empty() || rune_count(&name) > MAX_PLAYLIST_LEN {
            return invalid_name();
        }
        let id = phang_core::new_id();
        let _ = self.conn().execute(
            "INSERT INTO playlists(id,name,created_at) VALUES(?,?,?)",
            params![id, name, phang_core::now_iso()],
        );
        self.audit("playlist.create", "", &name);
        resp::json(201, &J::map([("id", J::str(id)), ("name", J::str(name))]))
    }

    pub fn h_rename_playlist(&self, r: &Req) -> Resp {
        let name = lenient_name(r);
        if name.is_empty() || rune_count(&name) > MAX_PLAYLIST_LEN {
            return invalid_name();
        }
        let _ = self.conn().execute(
            "UPDATE playlists SET name=? WHERE id=?",
            params![name, r.p(0)],
        );
        resp::json(
            200,
            &J::map([("id", J::str(r.p(0))), ("name", J::str(name))]),
        )
    }

    pub fn h_delete_playlist(&self, pid: &str) -> Resp {
        if self.playlist_airing(pid) {
            return resp::api_err(409, "PLAYLIST_IN_USE", "เพลย์ลิสต์นี้กำลังไลฟ์อยู่ ปิดไลฟ์ก่อนแล้วค่อยลบ");
        }
        let _ = self
            .conn()
            .execute("DELETE FROM playlists WHERE id=?", [pid]);
        self.audit("playlist.delete", "", pid);
        let _ = self.conn().execute(
            "UPDATE accounts SET playlist_id='' WHERE playlist_id=?",
            [pid],
        );
        resp::empty(204)
    }

    fn read_ids(r: &Req, key: &str) -> Option<Vec<String>> {
        let v = r.json().ok()?;
        let mut err = false;
        let mut ids = Vec::new();
        for (_, val) in Fields::of(&v, &[key], &mut err).items {
            gojson::set_vec_str(val, &mut ids, &mut err);
        }
        (!err).then_some(ids)
    }

    pub fn h_add_items(&self, r: &Req) -> Resp {
        let pid = r.p(0);
        let Some(ids) = Self::read_ids(r, "videoIds") else {
            return resp::invalid_request();
        };
        let c = self.conn();
        let mut max_pos: i64 = c
            .query_row(
                "SELECT COALESCE(MAX(position),0) FROM playlist_items WHERE playlist_id=?",
                [pid],
                |x| x.get(0),
            )
            .unwrap_or(0);
        for v in ids {
            max_pos += 1;
            if let Err(e) = c.execute(
                "INSERT INTO playlist_items(id,playlist_id,video_id,position) VALUES(?,?,?,?)",
                params![phang_core::new_id(), pid, v, max_pos],
            ) {
                return resp::api_err(400, "DB", &sql_err(&e));
            }
        }
        resp::empty(204)
    }

    pub fn h_reorder(&self, r: &Req) -> Resp {
        let Some(ids) = Self::read_ids(r, "itemIds") else {
            return resp::invalid_request();
        };
        let c = self.conn();
        for (i, id) in ids.iter().enumerate() {
            let _ = c.execute(
                "UPDATE playlist_items SET position=? WHERE id=? AND playlist_id=?",
                params![i as i64 + 1, id, r.p(0)],
            );
        }
        resp::empty(204)
    }

    pub fn h_remove_item(&self, iid: &str) -> Resp {
        let _ = self
            .conn()
            .execute("DELETE FROM playlist_items WHERE id=?", [iid]);
        resp::empty(204)
    }

    pub fn h_put_cues(&self, r: &Req) -> Resp {
        let iid = r.p(0);
        let Ok(v) = r.json() else {
            return resp::invalid_request();
        };
        let mut err = false;
        let mut cues: Vec<PinCue> = Vec::new();
        for (_, val) in Fields::of(&v, &["cues"], &mut err).items {
            match val {
                J::Null => cues.clear(),
                J::Arr(items) => {
                    cues.clear();
                    for it in items {
                        let mut c = PinCue::default();
                        let names = [
                            "id",
                            "product",
                            "offsetSeconds",
                            "durationSeconds",
                            "productId",
                        ];
                        for (j, f) in Fields::of(it, &names, &mut err).items {
                            match j {
                                0 => gojson::set_str(f, &mut c.id, &mut err),
                                1 => gojson::set_str(f, &mut c.product, &mut err),
                                2 => gojson::set_int(f, &mut c.offset_seconds, &mut err),
                                3 => gojson::set_int(f, &mut c.duration_seconds, &mut err),
                                _ => gojson::set_str(f, &mut c.product_id, &mut err),
                            }
                        }
                        cues.push(c);
                    }
                }
                _ => err = true,
            }
        }
        if err {
            return resp::invalid_request();
        }
        let clip_len: f64 = self
            .conn()
            .query_row(
                "SELECT v.duration_sec FROM playlist_items i JOIN videos v ON v.id=i.video_id WHERE i.id=?",
                [iid],
                |x| x.get(0),
            )
            .unwrap_or(0.0);
        for c in &cues {
            if clip_len > 0.0 && c.offset_seconds as f64 >= clip_len {
                return resp::api_err(
                    400,
                    "CUE_PAST_CLIP_END",
                    &format!(
                        "เวลา {}:{:02} เลยความยาวคลิป — ตั้งได้ไม่เกินก่อนคลิปจบ",
                        c.offset_seconds / 60,
                        c.offset_seconds % 60
                    ),
                );
            }
        }
        let mut seen = std::collections::HashSet::new();
        for c in &cues {
            let name = c.product.trim();
            if name.is_empty()
                || !(0..=MAX_CUE_SECONDS).contains(&c.offset_seconds)
                || !(0..=MAX_CUE_SECONDS).contains(&c.duration_seconds)
            {
                return resp::api_err(400, "INVALID_CUE", "เวลาหรือชื่อสินค้าไม่ถูกต้อง");
            }
            if !seen.insert(crate::text::go_lower(name)) {
                return resp::api_err(
                    400,
                    "DUPLICATE_PRODUCT",
                    &format!("สินค้า \"{name}\" ซ้ำในคลิปเดียวกัน — ใส่ได้ครั้งเดียวต่อคลิป"),
                );
            }
        }
        let c = self.conn();
        let tx = match c.unchecked_transaction() {
            Ok(t) => t,
            Err(e) => return resp::api_err(500, "DB", &sql_err(&e)),
        };
        let _ = tx.execute("DELETE FROM pin_cues WHERE item_id=?", [iid]);
        for cue in &cues {
            let _ = tx.execute(
                "INSERT INTO pin_cues(id,item_id,product,offset_seconds,duration_seconds,product_id) VALUES(?,?,?,?,?,?)",
                params![
                    phang_core::new_id(),
                    iid,
                    cue.product.trim(),
                    cue.offset_seconds,
                    cue.duration_seconds,
                    cue.product_id.trim()
                ],
            );
        }
        if let Err(e) = tx.commit() {
            return resp::api_err(500, "DB", &sql_err(&e));
        }
        let cues = Some(load_cues(&c, iid));
        resp::json(200, &J::map([("cues", cues_json(cues))]))
    }
}
