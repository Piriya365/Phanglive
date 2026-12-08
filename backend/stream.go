package main

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"
)

// Values from MECHANICS.md (mechanics.json). Kept as written there.
const (
	audioBitrate          = "128k"     // media.buildArgs: "-b:a" "128k"
	encodePreset          = "veryfast" // media.buildArgs string table
	encodeVideoKbps       = 4500       // media.rateControlFor @0x100e3e330 (default when no override)
	encodeMaxrateKbps     = 6000       // media.rateControlFor @0x100e3e330: bitrate×4÷3
	encodeBufsizeKbps     = 9000       // media.rateControlFor @0x100e3e330: bitrate×2
	gopFrames             = 60         // media.rateControlFor @0x100e3e330 (default -g)
	stopGraceSeconds      = 5          // config.Load @0x100733c50: FFMPEG_STOP_TIMEOUT default 5 s
	concurrentLiveWarnAt  = 3          // sessions.(*Service).Start @0x100e95558: warn when this start is the one past 3 (cmp #3, message shows 4)
	ffmpegMaxRestarts     = 8          // config.Load @0x100733c50: FFMPEG_MAX_RESTARTS default
	ffmpegRestartDelayMs  = 1000       // config.Load @0x100733c50: FFMPEG_RESTART_DELAY default 1 s
	ffmpegBackoffMaxMs    = 30000      // config.Load @0x100733c50: FFMPEG_RESTART_BACKOFF_MAX default 30 s
	ffmpegRecoverAfterMs  = 10000      // config.Load @0x100733c50: FFMPEG_RECOVER_AFTER default 10 s
	ffmpegStartupGraceMs  = 3000       // config.Load @0x100733c50: FFMPEG_STARTUP_GRACE default 3 s
	autoStopMinSeconds    = 60         // AutoTab.tsx AUTO_STOP_MIN_SECONDS
	autoRestartMinSeconds = 30         // AutoTab.tsx AUTO_RESTART_MIN_SECONDS
	autoMaxSeconds        = 86400      // AutoTab.tsx AUTO_MAX_SECONDS
)

type clip struct {
	ItemID   string
	VideoID  string
	Name     string
	Path     string
	Duration float64
	Cues     []pinCue
}

type pinCue struct {
	ID              string `json:"id"`
	Product         string `json:"product"`
	OffsetSeconds   int    `json:"offsetSeconds"`
	DurationSeconds int    `json:"durationSeconds"`
	ProductID       string `json:"productId"`
}

type liveSession struct {
	mu         sync.Mutex
	ID         string
	AccountID  string
	StartedAt  time.Time
	State      string
	Clips      []clip
	cmd        *exec.Cmd
	stdin      io.WriteCloser
	bin        string
	args       []string
	runStart   time.Time
	crashes    int
	stopReason string
	curIndex   int
	curOffset  float64
	elapsed    float64
	loops      int
	pinned     string
	pinnedTill float64 // clip position to auto-unpin at; 0 = no unpin (sticky)
	pinnedClip string  // "loop:clip" the unpin belongs to
	fired      map[string]bool
	clipsDone  int
	pinsFired  int
	autoStop   *time.Timer
	stderrTail []string
	pinnedPID  string
	silenceCmd *exec.Cmd
	acctName   string
}

type liveStatus struct {
	SessionID    string  `json:"sessionId"`
	AccountID    string  `json:"accountId"`
	State        string  `json:"state"`
	StartedAt    string  `json:"startedAt"`
	ClipIndex    int     `json:"clipIndex"`
	ClipCount    int     `json:"clipCount"`
	ClipName     string  `json:"clipName"`
	ClipOffset   float64 `json:"clipOffset"`
	ClipDuration float64 `json:"clipDuration"`
	Loops        int     `json:"loops"`
	Pinned       string  `json:"pinned"`
	NextPin      string  `json:"nextPin"`
	NextPinIn    float64 `json:"nextPinIn"`
	AutoStopAt   string  `json:"autoStopAt,omitempty"`
}

type manager struct {
	s        *server
	mu       sync.Mutex
	live     map[string]*liveSession // by account id
	restarts map[string]time.Time    // account id → next auto restart
	timers   map[string]*time.Timer
}

func newManager(s *server) *manager {
	return &manager{s: s, live: map[string]*liveSession{}, restarts: map[string]time.Time{}, timers: map[string]*time.Timer{}}
}

func (m *manager) logf(sid, level, stage, format string, a ...any) {
	_, _ = m.s.db.Exec(`INSERT INTO session_logs(session_id,at,level,stage,message) VALUES(?,?,?,?,?)`,
		sid, nowISO(), level, stage, fmt.Sprintf(format, a...))
}

type startError struct {
	Code    string
	Message string
}

func (e *startError) Error() string { return e.Message }

func (m *manager) activeCount() int {
	m.mu.Lock()
	defer m.mu.Unlock()
	return len(m.live)
}

// Start opens a live for one account. One account = one active session (idempotent).
func (m *manager) Start(accountID string, manual bool) (*liveSession, []string, error) {
	m.mu.Lock()
	if ls, ok := m.live[accountID]; ok {
		m.mu.Unlock()
		return ls, nil, nil
	}
	if manual {
		if t, ok := m.timers[accountID]; ok {
			t.Stop()
			delete(m.timers, accountID)
			delete(m.restarts, accountID)
		}
	}
	m.mu.Unlock()

	a, err := m.s.loadAccount(accountID)
	if err != nil {
		return nil, nil, &startError{"ACCOUNT_NOT_FOUND", "ไม่พบบัญชีนี้"}
	}
	var warnings []string
	target := ""
	switch a.TargetMode {
	case "test":
		dir := filepath.Join(m.s.dataDir, "test-output")
		_ = os.MkdirAll(dir, 0o755)
		target = filepath.Join(dir, time.Now().Format("20060102-150405")+"-"+safeName(a.displayName())+".flv")
	default:
		key := m.s.vault.open(a.streamKeyEnc)
		if strings.TrimSpace(a.RTMPURL) == "" || key == "" {
			return nil, nil, &startError{"NO_STREAM_TARGET", "ยังไม่ได้ใส่ Server URL และ Stream key ของบัญชีนี้"}
		}
		target = strings.TrimRight(strings.TrimSpace(a.RTMPURL), "/") + "/" + strings.TrimLeft(key, "/")
	}
	if a.PlaylistID == "" {
		return nil, nil, &startError{"NO_PLAYLIST", "ยังไม่ได้เลือกเพลย์ลิสต์ที่จะไลฟ์"}
	}
	clips, plName, err := m.s.loadClips(a.PlaylistID)
	if err != nil {
		return nil, nil, &startError{"NO_PLAYLIST", "ไม่พบเพลย์ลิสต์ที่เลือก"}
	}
	if len(clips) == 0 {
		return nil, nil, &startError{"EMPTY_PLAYLIST", "เพลย์ลิสต์นี้ยังไม่มีคลิป"}
	}
	for _, c := range clips {
		if _, err := os.Stat(c.Path); err != nil {
			return nil, nil, &startError{"CLIP_MISSING", "ไม่พบไฟล์วิดีโอ " + c.Name}
		}
	}
	bin := m.s.ffmpeg()
	if bin == "" {
		return nil, nil, &startError{"FFMPEG_MISSING", "ไม่พบโปรแกรม ffmpeg — ตั้งค่าที่หน้า ตั้งค่า"}
	}
	if m.activeCount() == concurrentLiveWarnAt {
		warnings = append(warnings, fmt.Sprintf("ห้องนี้ทำให้มีไลฟ์พร้อมกัน %d บัญชี — เปิดหลายห้องพร้อมกันเสี่ยงถูก TikTok ระงับ และเครื่องหรือเน็ตอาจไม่พอ", concurrentLiveWarnAt+1))
	}

	sid := newID()
	listPath := filepath.Join(m.s.dataDir, "tmp", sid+".txt")
	_ = os.MkdirAll(filepath.Dir(listPath), 0o755)
	var b strings.Builder
	for _, c := range clips {
		b.WriteString("file '" + strings.ReplaceAll(c.Path, "'", `'\''`) + "'\n")
	}
	if err := os.WriteFile(listPath, []byte(b.String()), 0o644); err != nil {
		return nil, nil, err
	}
	opts := m.s.options(accountID)
	encodeMode := a.EncodeMode
	var ov *overlayOpt
	if opts.Overlay.Path != "" {
		if _, err := os.Stat(opts.Overlay.Path); err == nil {
			ov = &opts.Overlay
			encodeMode = "encode" // an overlay has to be drawn into the picture
		}
	}
	// sessions.(*Service).duplicateClipWarning @0x100e9d920 / chatReplyWarnings @0x100e9da30:
	// warn (not refuse) when a clip is already airing elsewhere, or when nobody will answer chat.
	if dup := m.duplicateClip(accountID, clips); dup != "" {
		warnings = append(warnings, "คลิป "+dup+" กำลังออกอากาศอยู่ในอีกห้อง — คลิปซ้ำกันหลายห้องเสี่ยงถูก TikTok มองว่าเป็นเนื้อหาซ้ำ")
	}
	if opts.AIReply {
		if _, key := m.s.aiConfig(); key == "" {
			warnings = append(warnings, "เปิด AI ตอบแชทไว้ แต่ยังไม่ได้ใส่ API key — AI จะยังไม่ตอบ")
		}
	}
	_, hubAcct, viaHub := m.s.hubFor(accountID)
	if viaHub && !a.HasCookie {
		warnings = append(warnings, "บัญชีนี้ยังไม่ได้เชื่อม TikTok — บัญชีกลาง "+hubAcct.displayName()+" จะตอบคอมเมนต์ให้ แต่ปักหมุดและยอดขายใช้ไม่ได้")
	} else if (opts.KeywordReply || opts.AIReply) && !a.HasCookie {
		warnings = append(warnings, "บัญชีนี้ยังไม่ได้เชื่อม TikTok — ไลฟ์นี้จะไม่มีการอ่านหรือตอบแชท")
	}
	if encodeMode == "copy" {
		// media.ClipFormat.Conforms @0x100e36940: passing clips through untouched only works
		// when they all share one format.
		if w := m.s.clipFormatWarning(clips); w != "" {
			warnings = append(warnings, w)
		}
	}
	args := buildPushArgs(listPath, target, encodeMode, a.TargetMode == "test", ov)
	ls := &liveSession{ID: sid, AccountID: accountID, StartedAt: time.Now(), State: "starting", Clips: clips, bin: bin, args: args, fired: map[string]bool{}, acctName: a.displayName()}

	_, err = m.s.db.Exec(`INSERT INTO sessions(id,account_id,account_name,playlist_id,playlist_name,state,started_at) VALUES(?,?,?,?,?,?,?)`,
		sid, accountID, a.displayName(), a.PlaylistID, plName, "starting", nowISO())
	if err != nil {
		return nil, nil, err
	}
	mode := "ส่งต่อไฟล์ตรง (copy)"
	if a.EncodeMode == "encode" {
		mode = "เข้ารหัสใหม่ (libx264 " + encodePreset + ")"
	}
	dest := "เซิร์ฟเวอร์ RTMP"
	if a.TargetMode == "test" {
		dest = "ไฟล์ทดสอบ " + filepath.Base(target)
	}
	m.logf(sid, "info", "prepare", "เตรียมเพลย์ลิสต์ \"%s\" %d คลิป · โหมด %s · ปลายทาง %s", plName, len(clips), mode, dest)
	if err := m.spawn(ls); err != nil {
		m.finish(ls, "error", "เปิด ffmpeg ไม่ได้: "+err.Error())
		return nil, nil, &startError{"FFMPEG_START_FAILED", "เปิด ffmpeg ไม่ได้"}
	}
	m.mu.Lock()
	m.live[accountID] = ls
	m.mu.Unlock()

	if a.AutoStopSeconds != nil && *a.AutoStopSeconds > 0 {
		d := time.Duration(*a.AutoStopSeconds) * time.Second
		ls.autoStop = time.AfterFunc(d, func() { m.stopSession(ls, "auto_stop") })
		m.logf(sid, "info", "auto", "ตั้งปิดไลฟ์อัตโนมัติเมื่อครบ %s", thaiDuration(*a.AutoStopSeconds))
	}

	m.s.openRoom(sid, a)
	if opts.SilenceStop {
		m.startSilenceWatch(ls, listPath)
	}
	m.s.notify("started", a.displayName(), "เริ่มไลฟ์เพลย์ลิสต์ \""+plName+"\"")
	m.s.audit("live.start", accountID, plName)
	return ls, warnings, nil
}

func (m *manager) duplicateClip(accountID string, clips []clip) string {
	m.mu.Lock()
	defer m.mu.Unlock()
	for acct, ls := range m.live {
		if acct == accountID {
			continue
		}
		for _, other := range ls.Clips {
			for _, c := range clips {
				if c.VideoID == other.VideoID {
					return c.Name
				}
			}
		}
	}
	return ""
}

// startSilenceWatch mirrors media.WatchSilence/silenceArgs @0x100e3f460: a second ffmpeg reads
// the same looping playlist at native speed through silencedetect; a silent stretch of
// SILENCE_STOP_SEC ends the live.
func (m *manager) startSilenceWatch(ls *liveSession, listPath string) {
	cmd := exec.Command(ls.bin, "-hide_banner", "-loglevel", "info", "-nostats", "-stream_loop", "-1", "-re",
		"-f", "concat", "-safe", "0", "-i", listPath, "-vn",
		"-af", fmt.Sprintf("silencedetect=noise=%ddB:d=%d", silenceNoiseDB, silenceStopSeconds), "-f", "null", "-")
	stderr, err := cmd.StderrPipe()
	if err != nil || cmd.Start() != nil {
		return
	}
	ls.mu.Lock()
	ls.silenceCmd = cmd
	ls.mu.Unlock()
	go func() {
		sc := bufio.NewScanner(stderr)
		for sc.Scan() {
			if strings.Contains(sc.Text(), "silence_start") {
				m.logf(ls.ID, "warn", "silence", "เสียงเงียบนาน %s — ปิดไลฟ์อัตโนมัติ", thaiDuration(silenceStopSeconds))
				m.stopSession(ls, "silence")
				break
			}
		}
		_ = cmd.Wait()
	}()
}

// spawn starts (or restarts) the ffmpeg push for a session and watches it.
func (m *manager) spawn(ls *liveSession) error {
	cmd := exec.Command(ls.bin, ls.args...)
	stdout, _ := cmd.StdoutPipe()
	stderr, _ := cmd.StderrPipe()
	stdin, _ := cmd.StdinPipe()
	if err := cmd.Start(); err != nil {
		return err
	}
	ls.mu.Lock()
	ls.cmd, ls.stdin, ls.runStart = cmd, stdin, time.Now()
	ls.stderrTail = nil
	ls.mu.Unlock()
	go m.readStderr(ls, stderr)
	go m.readProgress(ls, stdout)
	go m.wait(ls, cmd)
	return nil
}

// restartDelay mirrors sessions.(*mediaRuntime).backoffDelay @0x100e86be0: start at
// FFMPEG_RESTART_DELAY, double once per crash after the first while under the cap, then cap at
// FFMPEG_RESTART_BACKOFF_MAX.
func restartDelay(crash int) time.Duration {
	d := ffmpegRestartDelayMs
	for i := 1; i < crash && d < ffmpegBackoffMaxMs; i++ {
		d *= 2
	}
	if d > ffmpegBackoffMaxMs {
		d = ffmpegBackoffMaxMs
	}
	return time.Duration(d) * time.Millisecond
}

func buildPushArgs(listPath, target, encodeMode string, toFile bool, ov *overlayOpt) []string {
	// media.buildArgs @0x100e3bac0: "-re", "-stream_loop" "-1", "-i" <input>, then either the
	// pass-through tail "-c" "copy" "-f" "flv" <url> (exactly five args), or the re-encode tail
	// "-map" "0:v:0" "-map" "0:a:0?" + encoder args (media @0x100e3d8a0: libx264 "-preset"
	// "veryfast" "-b:v" "-maxrate" "-bufsize" "-pix_fmt" "yuv420p" "-g") + "-c:a" "aac" "-b:a"
	// "128k" "-f" "flv" <url>. The playlist goes in through ffmpeg's concat reader.
	args := []string{"-hide_banner", "-nostats", "-loglevel", "warning", "-progress", "pipe:1",
		"-re", "-stream_loop", "-1", "-f", "concat", "-safe", "0", "-i", listPath}
	if encodeMode == "encode" {
		kb := strconv.Itoa(encodeVideoKbps) + "k"
		if ov != nil {
			args = append(args, "-loop", "1", "-i", ov.Path, "-filter_complex", overlayFilter(*ov), "-map", "[v]", "-map", "0:a:0?")
		} else {
			args = append(args, "-map", "0:v:0", "-map", "0:a:0?")
		}
		args = append(args,
			"-c:v", "libx264", "-preset", encodePreset, "-b:v", kb, "-maxrate", strconv.Itoa(encodeMaxrateKbps)+"k",
			"-bufsize", strconv.Itoa(encodeBufsizeKbps)+"k", "-pix_fmt", "yuv420p",
			"-g", strconv.Itoa(gopFrames),
			"-c:a", "aac", "-b:a", audioBitrate)
	} else {
		args = append(args, "-c", "copy")
	}
	if toFile {
		args = append(args, "-y")
	}
	return append(args, "-f", "flv", target)
}

func (m *manager) readStderr(ls *liveSession, r io.Reader) {
	sc := bufio.NewScanner(r)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" {
			continue
		}
		ls.mu.Lock()
		ls.stderrTail = append(ls.stderrTail, line)
		if len(ls.stderrTail) > 20 {
			ls.stderrTail = ls.stderrTail[len(ls.stderrTail)-20:]
		}
		ls.mu.Unlock()
	}
}

func (m *manager) readProgress(ls *liveSession, r io.Reader) {
	sc := bufio.NewScanner(r)
	total := 0.0
	for _, c := range ls.Clips {
		total += c.Duration
	}
	for sc.Scan() {
		k, v, ok := strings.Cut(sc.Text(), "=")
		if !ok || k != "out_time_us" {
			continue
		}
		us, err := strconv.ParseInt(strings.TrimSpace(v), 10, 64)
		if err != nil || us < 0 {
			continue
		}
		m.onProgress(ls, float64(us)/1e6, total)
	}
}

// onProgress maps elapsed stream time onto (loop, clip, offset) and fires pin cues.
func (m *manager) onProgress(ls *liveSession, elapsed, total float64) {
	ls.mu.Lock()
	defer ls.mu.Unlock()
	if ls.State == "starting" {
		ls.State = "live"
		_, _ = m.s.db.Exec(`UPDATE sessions SET state='live' WHERE id=?`, ls.ID)
		m.logf(ls.ID, "info", "live", "ส่งภาพขึ้นไลฟ์แล้ว")
	}
	ls.elapsed = elapsed
	if total <= 0 {
		return
	}
	loop := int(elapsed / total)
	pos := elapsed - float64(loop)*total
	idx := 0
	for i, c := range ls.Clips {
		if pos < c.Duration || i == len(ls.Clips)-1 {
			idx = i
			break
		}
		pos -= c.Duration
	}
	if loop != ls.loops || idx != ls.curIndex || ls.clipsDone == 0 {
		if ls.clipsDone > 0 || elapsed > 0 {
			ls.clipsDone++
			_, _ = m.s.db.Exec(`UPDATE sessions SET clips_played=? WHERE id=?`, ls.clipsDone, ls.ID)
			m.logf(ls.ID, "info", "clip", "เล่นคลิป %d/%d: %s (รอบที่ %d)", idx+1, len(ls.Clips), ls.Clips[idx].Name, loop+1)
		}
		ls.loops, ls.curIndex = loop, idx
	}
	ls.curOffset = pos
	// pinsched.loopEvents @0x100f82ba0: on every play of a clip each cue pins at exactly its offset;
	// the auto-unpin is scheduled at offset+duration only when that is still inside the clip
	// (otherwise the product stays pinned); a cue at or past the clip's length is skipped
	// ("cue offset >= clip length, rejected at arm").
	clipKey := fmt.Sprintf("%d:%d", loop, idx)
	if ls.pinned != "" && ls.pinnedTill > 0 && ls.pinnedClip == clipKey && pos >= ls.pinnedTill {
		m.logf(ls.ID, "info", "pin", "ถึงเวลาเลิกปักหมุด: %s", ls.pinned)
		if ls.pinnedPID != "" && m.s.options(ls.AccountID).AutoPin {
			m.s.enqueuePin(ls.ID, "unpin", ls.pinnedPID)
		}
		ls.pinned, ls.pinnedTill, ls.pinnedClip, ls.pinnedPID = "", 0, "", ""
	}
	clipLen := ls.Clips[idx].Duration
	for _, cue := range ls.Clips[idx].Cues {
		at := float64(cue.OffsetSeconds)
		key := clipKey + ":" + cue.ID
		if ls.fired[key] || pos < at || (clipLen > 0 && at >= clipLen) {
			continue
		}
		ls.fired[key] = true
		ls.pinned, ls.pinnedTill, ls.pinnedClip, ls.pinnedPID = cue.Product, 0, clipKey, cue.ProductID
		if cue.ProductID != "" && m.s.options(ls.AccountID).AutoPin {
			m.s.enqueuePin(ls.ID, "pin", cue.ProductID)
		}
		if cue.DurationSeconds > 0 && (clipLen <= 0 || at+float64(cue.DurationSeconds) < clipLen) {
			ls.pinnedTill = at + float64(cue.DurationSeconds)
		}
		ls.pinsFired++
		_, _ = m.s.db.Exec(`UPDATE sessions SET pins_fired=? WHERE id=?`, ls.pinsFired, ls.ID)
		m.logf(ls.ID, "pin", "pin", "ถึงเวลาปักหมุดสินค้า: %s", cue.Product)
	}
}

func (m *manager) wait(ls *liveSession, cmd *exec.Cmd) {
	err := cmd.Wait()
	ls.mu.Lock()
	reason := ls.stopReason
	tail := strings.Join(ls.stderrTail, " | ")
	ran := time.Since(ls.runStart)
	ls.mu.Unlock()
	if reason != "" {
		m.finish(ls, reason, "")
		return
	}
	msg := "ffmpeg หยุดเอง"
	if err != nil {
		msg += ": " + err.Error()
	}
	if tail != "" {
		msg += " — " + truncate(tail, 400)
	}
	// Crash recovery (sessions/media, defaults read from config.Load @0x100733c50): a run that
	// lasted FFMPEG_RECOVER_AFTER clears the crash count; otherwise retry with a growing wait,
	// at most FFMPEG_MAX_RESTARTS times in a row, then give up.
	ls.mu.Lock()
	if ran >= time.Duration(ffmpegRecoverAfterMs)*time.Millisecond {
		ls.crashes = 0
	}
	ls.crashes++
	n := ls.crashes
	ls.mu.Unlock()
	if n > ffmpegMaxRestarts {
		m.finish(ls, "error", fmt.Sprintf("ลองต่อใหม่ครบ %d ครั้งแล้วยังหยุดอีก · %s", ffmpegMaxRestarts, msg))
		m.cancelAutoRestart(ls.AccountID)
		return
	}
	early := ""
	if ran < time.Duration(ffmpegStartupGraceMs)*time.Millisecond {
		early = " (หยุดก่อนเริ่มส่งภาพได้)"
	}
	delay := restartDelay(n)
	m.logf(ls.ID, "warn", "recover", "%s%s — จะลองต่อใหม่ครั้งที่ %d/%d ใน %.0f วินาที", truncate(msg, 300), early, n, ffmpegMaxRestarts, delay.Seconds())
	time.Sleep(delay)
	ls.mu.Lock()
	reason = ls.stopReason
	ls.mu.Unlock()
	if reason != "" {
		m.finish(ls, reason, "")
		return
	}
	if err := m.spawn(ls); err != nil {
		m.finish(ls, "error", "เปิด ffmpeg ใหม่ไม่ได้: "+err.Error())
		return
	}
	m.logf(ls.ID, "info", "recover", "ต่อการส่งภาพใหม่แล้ว (ครั้งที่ %d)", n)
}

// cancelAutoRestart turns the account's waiting restart off (sessions.(*Service).circuitBreak
// @0x100e76480 does the same when restarting keeps failing).
func (m *manager) cancelAutoRestart(accountID string) {
	m.mu.Lock()
	if t, ok := m.timers[accountID]; ok {
		t.Stop()
		delete(m.timers, accountID)
		delete(m.restarts, accountID)
	}
	m.mu.Unlock()
}

func (m *manager) finish(ls *liveSession, reason, detail string) {
	if ls.autoStop != nil {
		ls.autoStop.Stop()
	}
	state := "stopped"
	if reason == "error" {
		state = "error"
	}
	_, _ = m.s.db.Exec(`UPDATE sessions SET state=?, ended_at=?, end_reason=? WHERE id=?`, state, nowISO(), reason, ls.ID)
	label := map[string]string{"manual": "ปิดไลฟ์โดยผู้ใช้", "auto_stop": "ปิดไลฟ์อัตโนมัติเมื่อครบเวลา", "silence": "ปิดไลฟ์เพราะเสียงเงียบนาน", "shutdown": "ปิดแอป", "error": "ไลฟ์หยุดเพราะเกิดข้อผิดพลาด"}[reason]
	if detail != "" {
		label += " · " + detail
	}
	lvl := "info"
	if state == "error" {
		lvl = "error"
	}
	m.logf(ls.ID, lvl, "end", "%s", label)
	_ = os.Remove(filepath.Join(m.s.dataDir, "tmp", ls.ID+".txt"))
	ls.mu.Lock()
	if ls.silenceCmd != nil && ls.silenceCmd.Process != nil {
		_ = ls.silenceCmd.Process.Kill()
	}
	ls.mu.Unlock()
	m.s.closeRoom(ls.ID)
	event := map[string]string{"manual": "stopped", "auto_stop": "auto_stopped", "silence": "silence_stopped", "error": "errored", "shutdown": "stopped"}[reason]
	if event != "" {
		m.s.notify(event, ls.acctName, label)
	}
	m.s.audit("live.stop", ls.AccountID, label)

	m.mu.Lock()
	if m.live[ls.AccountID] == ls {
		delete(m.live, ls.AccountID)
	}
	m.mu.Unlock()

	if reason == "auto_stop" {
		if a, err := m.s.loadAccount(ls.AccountID); err == nil && a.AutoRestartSeconds != nil && *a.AutoRestartSeconds > 0 {
			d := time.Duration(*a.AutoRestartSeconds) * time.Second
			acct := ls.AccountID
			m.mu.Lock()
			m.restarts[acct] = time.Now().Add(d)
			m.timers[acct] = time.AfterFunc(d, func() {
				m.mu.Lock()
				delete(m.restarts, acct)
				delete(m.timers, acct)
				m.mu.Unlock()
				if _, _, err := m.Start(acct, false); err != nil {
					// sessions.(*Service).attemptRestart @0x100e758c0 → circuitBreak @0x100e76480:
					// a round that can't start ends the loop and says why.
					m.logf(ls.ID, "error", "auto", "เปิดไลฟ์รอบใหม่ไม่สำเร็จ — ปิดการเปิดรอบใหม่อัตโนมัติ: %s", err.Error())
					m.s.notify("restart_failed", ls.acctName, "เปิดไลฟ์รอบใหม่ไม่สำเร็จ: "+err.Error())
				}
			})
			m.mu.Unlock()
			m.logf(ls.ID, "info", "auto", "จะเปิดไลฟ์รอบใหม่ใน %s", thaiDuration(*a.AutoRestartSeconds))
		}
	}
}

func (m *manager) stopSession(ls *liveSession, reason string) {
	ls.mu.Lock()
	if ls.stopReason != "" {
		ls.mu.Unlock()
		return
	}
	ls.stopReason = reason
	cmd, stdin := ls.cmd, ls.stdin
	ls.mu.Unlock()
	if stdin != nil {
		_, _ = stdin.Write([]byte("q"))
		_ = stdin.Close()
	}
	go func() {
		time.Sleep(stopGraceSeconds * time.Second)
		if cmd != nil && cmd.ProcessState == nil && cmd.Process != nil {
			_ = cmd.Process.Kill()
		}
	}()
}

func (m *manager) Stop(accountID string) error {
	m.mu.Lock()
	ls, ok := m.live[accountID]
	if t, has := m.timers[accountID]; has {
		t.Stop()
		delete(m.timers, accountID)
		delete(m.restarts, accountID)
	}
	m.mu.Unlock()
	if !ok {
		return errors.New("not live")
	}
	m.stopSession(ls, "manual")
	return nil
}

func (m *manager) StopAll() {
	m.mu.Lock()
	list := make([]*liveSession, 0, len(m.live))
	for _, ls := range m.live {
		list = append(list, ls)
	}
	for k, t := range m.timers {
		t.Stop()
		delete(m.timers, k)
	}
	m.mu.Unlock()
	for _, ls := range list {
		m.stopSession(ls, "shutdown")
	}
	for _, ls := range list {
		for i := 0; i < 50; i++ {
			ls.mu.Lock()
			c := ls.cmd
			ls.mu.Unlock()
			if c == nil || c.ProcessState != nil {
				break
			}
			time.Sleep(100 * time.Millisecond)
		}
	}
}

func (m *manager) Status(accountID string) (*liveStatus, string) {
	m.mu.Lock()
	ls, ok := m.live[accountID]
	restart := m.restarts[accountID]
	m.mu.Unlock()
	nextRestart := ""
	if !restart.IsZero() {
		nextRestart = restart.UTC().Format(time.RFC3339)
	}
	if !ok {
		return nil, nextRestart
	}
	ls.mu.Lock()
	defer ls.mu.Unlock()
	st := &liveStatus{SessionID: ls.ID, AccountID: accountID, State: ls.State, StartedAt: ls.StartedAt.UTC().Format(time.RFC3339),
		ClipIndex: ls.curIndex, ClipCount: len(ls.Clips), ClipOffset: ls.curOffset, Loops: ls.loops, Pinned: ls.pinned}
	if ls.curIndex < len(ls.Clips) {
		c := ls.Clips[ls.curIndex]
		st.ClipName, st.ClipDuration = c.Name, c.Duration
		best := -1.0
		for _, cue := range c.Cues {
			if d := float64(cue.OffsetSeconds) - ls.curOffset; d > 0 && (best < 0 || d < best) {
				best, st.NextPin = d, cue.Product
			}
		}
		if best > 0 {
			st.NextPinIn = best
		}
	}
	return st, nextRestart
}

func thaiDuration(sec int64) string {
	h, mnt, s := sec/3600, (sec%3600)/60, sec%60
	var parts []string
	if h > 0 {
		parts = append(parts, fmt.Sprintf("%d ชม.", h))
	}
	if mnt > 0 {
		parts = append(parts, fmt.Sprintf("%d นาที", mnt))
	}
	if s > 0 {
		parts = append(parts, fmt.Sprintf("%d วินาที", s))
	}
	if len(parts) == 0 {
		return "0 วินาที"
	}
	return strings.Join(parts, " ")
}

func truncate(s string, n int) string {
	if len([]rune(s)) <= n {
		return s
	}
	return string([]rune(s)[:n]) + "…"
}

func safeName(s string) string {
	out := normalizeVideoFilename(s + ".x")
	return strings.TrimSuffix(out, ".x")
}

func (m *manager) isLive(accountID string) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	_, ok := m.live[accountID]
	return ok
}
