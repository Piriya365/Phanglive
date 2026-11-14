# ผังไลฟ์ — mechanics sheet

What was learned from the original (an Electron shell + Go engine `rerun-desktop` + bundled ffmpeg)
and the values this rewrite uses. Sources: the original's React source map (`web/assets/index-*.js.map`,
file names below), its Electron main process (`app.asar/src/*.js`), and the Go engine's function
table / disassembly (addresses below). No original code was copied; everything here was rewritten.

## Features found in the original

| Area | Original | This app |
|---|---|---|
| บัญชีไลฟ์ (control room) | account cards, start/stop, live status, uptime | same |
| Account login | in-app TikTok login window; cookie captured from the first logged-in request, sent to the engine as a cURL (`src/tiktok-login.js`) | login window reads the window's tiktok.com cookies; or paste Cookie / cURL |
| Open live room | engine calls TikTok's private `webcast/room/create` with the cookie, gets `rtmp_push_url`, keeps it alive with `webcast/room/ping/anchor/` | **not rebuilt** — uses the Server URL + Stream key the seller gets from TikTok's own LIVE tools |
| Video library | upload .mp4, thumbs, preview, quota | import from disk (copied into the app's library), thumbs, preview |
| Playlists | create/rename/delete, add clips, reorder | same |
| Pin schedule | per clip: product, offset, duration (0 = sticky) (`use-pin-cues.ts`) | same; fires on-screen reminders (no automatic pin on TikTok) |
| AUTO | auto-stop after N s, auto-restart after M s (`AutoTab.tsx`) | same |
| Keyword replies | contains / exact rules (`use-list-keyword-rules.ts`) | rules + tester (live chat reading not rebuilt) |
| Session history | list, 7/30-day summary, stage log | same |
| Camouflage (พราง) | per-session colour/zoom/grain/tempo changes to dodge TikTok duplicate detection (`CamouflageTab.tsx`) | **not rebuilt** (detection evasion) |
| AI reply, Telegram, overlays, GMV, product basket, proxy | present | rebuilt (see “Added features” below) |

## Decompiled rules (engine `rerun-desktop`, Go, arm64)

Functions past the built-in engine's 50 000-function limit were cut out of the program by their
pclntab address and decompiled as raw arm64 code; string lists were read from the slices the code
loads. Ghidra could not start for this program in this session, so these come from the built-in
decompiler and the disassembly.

| Rule | Value | Function |
|---|---|---|
| auto-stop window | 60 ≤ s ≤ 86 400 (`v-60 ≤ 86340`); null = off | livesettings.(*Service).SetAutoStop @0x100e43880 |
| auto-restart window | 30 ≤ s ≤ 86 400 (`v-30 ≤ 86370`); null = off | livesettings.(*Service).SetAutoRestart @0x100e43ce0 |
| keyword length | ≤ 64 runes after trim (`orr x2, #0x40`) | keywordrules.validateRule @0x100ee6d00 |
| reply length | ≤ 500 runes after trim (`mov x2, #0x1f4`) | keywordrules.validateRule @0x100ee6d00 |
| keyword/reply must contain a visible rune | yes | keywordrules.validateText @0x100ee6de0, hasVisibleRune @0x100ee6ef0 |
| matching | message lowercased + trimmed, empty never matches; rules in order, first enabled hit wins; `exact` = equal, `contains` = substring, other modes skipped | keywordreply.match @0x100ee75d0 |
| echo guard | never answer a message equal to a reply, "@name reply", or a long (weight ≥ 298; ASCII 1, other 2) reply cut with "…" | keywordreply.isEcho @0x100ee7990 |
| pin cue rules | product required; offset ≥ 0; duration ≥ 0; one cue per product per clip; sorted by offset | pincue.validateCues @0x100ef2c60 |
| video filename | trimmed, non-empty, ≤ 255 bytes, `[a-z0-9_.-]`, must end `.mp4`, name before it | videos.validateFilename @0x100e4c6d0 |
| account check status | 401/403 → expired; redirect whose Location host+path holds a login marker → expired; 200 + `statusCode`/`status_code`/`status` = 0 + a uniqueId → ok; else auth-failure words in `message`/`prompts`/`status_msg` → expired; else unknown | accounts.judgeProfile @0x100702fa0 |
| profile fields | user.X → data.user.X → user.snake_x → data.user.snake_x for uniqueId/unique_id, nickName, secUid/sec_uid; avatar = avatarUri[0] | accounts.extractProfile @0x1007032d0 |
| login markers | login, passport, signup, /sso, account/login | accounts.looksLikeLogin @0x100707690 (slice @0x1028db740) |
| auth-failure words | login, log in, logged in, session, expired, not authorized, unauthorized, token | accounts.looksLikeAuthFailure @0x100707750 (slice @0x1028db760) |
| replayed headers dropped | x-gorgon, x-argus, x-ladon, x-khronos, x-ss-stub, content-length, host | accounts.(*Service).fetchProfile @0x100702cf0 (slice @0x1028db720) |
| profile request timeout | 15 s (0x37e11d600 ns) | accounts.(*Service).fetchProfile @0x100702cf0 |
| main program `Contents/MacOS/Takra Rerun` | Electron launcher only: `ElectronMain` (or Node when ELECTRON_RUN_AS_NODE is set) — no app rules | entry @0x1000005a8 |
| concurrent-live warning | only when this start makes it the 4th live at once (active == 3, message shows 4) | sessions.(*Service).Start @0x100e95558 |
| ffmpeg crash recovery | restart after FFMPEG_RESTART_DELAY 1 s, growing to at most FFMPEG_RESTART_BACKOFF_MAX 30 s, up to FFMPEG_MAX_RESTARTS 8 in a row; a run lasting FFMPEG_RECOVER_AFTER 10 s clears the count; FFMPEG_STARTUP_GRACE 3 s marks an early exit | config.Load @0x100733c50 (defaults) |
| backoff growth | delay = base; for each crash after the first, while delay < cap: delay += delay; then min(delay, cap) → 1, 2, 4, 8, 16, 30, 30 … s | sessions.(*mediaRuntime).backoffDelay @0x100e86be0 |
| auto-restart gives up | a round that can't start ends the loop and switches auto-restart off, saying why | sessions.(*Service).attemptRestart @0x100e758c0 → circuitBreak @0x100e76480 (30 s context) |
| pin timing | every play of a clip: pin at exactly offset (not a window); auto-unpin at offset+duration only if that is before the clip ends, otherwise it stays pinned; events sorted by time | pinsched.loopEvents @0x100f82ba0 |
| cue past clip end | offset ≥ clip length is skipped ("rejected at arm"); ผังไลฟ์ also refuses it when saving | pinsched.Run @0x100f82ff0 |
| thumbnail | 1 frame, `-vf scale=540:-2` (width 540 when unset, height in proportion), `-q:v 3` | media.StillArgs @0x100e39530 |
| ffmpeg pass-through tail | `-c copy -f flv <url>` (5 args, no -map) | media.buildArgs @0x100e3bac0 |
| ffmpeg re-encode tail | `-map 0:v:0 -map 0:a:0?` + encoder args + `-c:a aac -b:a 128k -f flv <url>` | media.buildArgs @0x100e3bac0 |
| libx264 encoder args | `-preset veryfast -b:v N -maxrate N -bufsize M -pix_fmt yuv420p -g G` (N = 4500k, maxrate = N×4÷3, bufsize = N×2, G = 60 — media.rateControlFor @0x100e3e330) | media encoder-args function @0x100e3d8a0 |
| other encoders the original can pick | h264_videotoolbox (`-realtime 1 -allow_sw`), h264_nvenc (`-preset p5 -tune hq -rc vbr`), h264_qsv (`-preset medium`), h264_amf (`-usage transcoding -quality quality -rc vbr_peak`) — not used here | same @0x100e3d8a0 |

Our own addition (not in the original): when the original's check answers "unknown", ผังไลฟ์ also
asks `passport/web/account/info`, which says `session_expired` for a dead cookie.

## Cookie → API

* Login detection: cookie `sessionid` present ⇒ logged in (`src/tiktok-login.js`, "sessionid + multi_sids").
* User id: `multi_sids` (URL-decoded) holds `uid:sessionid` pairs split by `|`; the pair whose
  session id equals `sessionid` names the user — `accounts.userIDFromCookie` @ 0x100706ae0.
* cURL parsing: `curlx.ParseCurl` @ 0x10064bce0 — reads `-H 'cookie: …'` / `-b '…'`.
* Verify: GET `https://www.tiktok.com/node-webapp/api/common-app-context` with the cookie
  (`accounts.(*Service).fetchProfile` @ 0x100702cf0, `extractProfile` @ 0x1007032d0) → user
  `uniqueId`, `nickName`, `avatarUri[0]`.
* Expired: final URL host+path contains `login`, `passport`, `signup`, `/sso`, `account/login`
  (`LOGIN_MARKERS` in `tiktok-login.js`, mirror of backend `verify.go`).
* Storage: the original keeps it in a vault; here AES-256-GCM with a key file in the data folder.
* Our API caller only sends the cookie to `https://*.tiktok.com` (GET).

## Streaming (ffmpeg)

From `media.buildArgs` @ 0x100e3bac0 (string references resolved from its disassembly):
`-nostats`, `-re`, `-stream_loop -1`, `-i`, `-map 0:v:0`, `-map 0:a:0?`, `-c copy` or re-encode with
`-c:v … -b:v … -maxrate -bufsize -pix_fmt yuv420p -g`, `-c:a aac -b:a 128k`, `-f flv`.
Preset strings `veryfast`/`superfast` are in the same table. Concat of the playlist:
`media.buildConcatArgs` @ 0x100e3c810.

| Value | Used | Source |
|---|---|---|
| audio bitrate | 128k | media.buildArgs @0x100e3bac0 |
| x264 preset (encode mode) | veryfast | media.buildArgs string table |
| video bitrate (encode mode) | 4500k; -maxrate = kbps×4÷3 (6000k); -bufsize = kbps×2 (9000k) | media.rateControlFor @0x100e3e330 |
| keyframe interval (-g) | 60 | media.rateControlFor @0x100e3e330 (default; a locked frame-rate profile can change it) |
| thumbnail frame time | 0.5 s | `-ss 0.5` near media.buildArgs strings |
| stop grace before kill | 5 s (send quit, wait, then kill) | config.Load @0x100733c50 (FFMPEG_STOP_TIMEOUT default 0x12a05f200 ns), media.(*Pusher).Stop.func1 @0x100e3b210 |

## Rules and limits

| Value | Number | Source |
|---|---|---|
| auto-stop minimum | 60 s | AutoTab.tsx AUTO_STOP_MIN_SECONDS |
| auto-restart minimum | 30 s | AutoTab.tsx AUTO_RESTART_MIN_SECONDS |
| auto window maximum | 86 400 s | AutoTab.tsx AUTO_MAX_SECONDS |
| keyword max length | 64 | QATab.tsx MAX_KEYWORD |
| reply max length | 500 | QATab.tsx MAX_RESPONSE |
| playlist name max | 200 | CreatePlaylistDialog.tsx MAX_NAME |
| pin duration max | 86 400 s | PinCueEditor.tsx MAX_DURATION_SECONDS |
| pin duration 0 | sticky (no auto-unpin) | use-pin-cues.ts |
| concurrent-live warning | at 3 lives | use-start-session.ts CONCURRENT_LIVE_WARN_THRESHOLD |
| active-session poll | 5000 ms (we poll 2000 ms) | use-active-sessions.ts |
| filename fold | lowercase, `[^a-z0-9_.-]`→`_`, collapse, trim, empty→`video` | video-validator.ts |
| keyword match | contains = substring; exact = trimmed lowercase equality | use-list-keyword-rules.ts |
| mm:ss parse | `m:ss`, bare seconds; seconds > 59 rejected | mm-ss.ts |
| uptime format | HH:MM:SS, hours accumulate | countdown.ts formatUptime |

## Added features (round: everything Takra has)

| Rule | Value | Source |
|---|---|---|
| keyword reply delay | random 0–7 s before sending | keywordreply.defaultJitter @0x100ee7210 (rand(0x1a13b8600 ns)) |
| keyword reply on by default | yes | config.Load @0x100733c50 KEYWORD_REPLY_ENABLED=1 |
| AI round | every 15 s, ≤3 replies, 5–8 s between sends, same topic not again within 180 s, 15 s timeout, 400 max tokens | config.Load @0x100733c50 AI_REPLY_* defaults |
| AI prompt parts | basket (id · name · price), pinned product, banned topics, shop notes, recent topics | aireply.buildPrompt @0x100ceba40 (Thai section headers) |
| silence stop | 2nd ffmpeg: -stream_loop -1 -re … -af silencedetect=noise=-50dB:d=180 -f null - ; stop on silence_start | media.silenceArgs @0x100e3f460, SILENCE_STOP_SEC=180 |
| GMV poll | every 5 s, POST insights core/stats as the shop page, baht | gmv.(*Poller).Run @0x100e61aa0, postInsights @0x100e63430, parseGmv @0x100e63f80 |
| chat source | hidden TikTok Shop dashboard window; page WebSocket + /webcast/im/fetch frames decoded with tiktok-live-connector 2.1.1-beta1 | electron src/oracle.js, preload-webcast.js |
| reply send | POST streamer_desktop/message/chat (signed query swapped from a captured streamer_desktop request), body {content, meta{source:2, app_id:253642, room_id, ec_streamer_key}} | electron src/oracle.js sendChatJS |
| product pin | POST streamer_desktop/live_product/pin {room_id, product_id, op 1=pin 2=unpin} | electron src/oracle.js pinOpBody |
| basket import | shop product-set page; pc_product_set/list → pc_product_set_item/list (type, product_set_id, count 50, cursor, request_from 1) | electron src/tiktok-login.js importSetsJS |
| power guard | prevent-app-suspension while any live, checked every 15 s | electron src/power-guard.js DEFAULT_INTERVAL_MS |
| Telegram | getMe to check token, getUpdates to find chats, sendMessage; events started/stopped/auto-stopped/silence/errored/restart-failed | telegram.(*Client) @0x100f051c0… |
| clip preparation | re-encode -map 0:v:0 -map 0:a:0? libx264 (live encoder settings) aac 128k -movflags +faststart | media.PrepareArgs @0x100e38910 |
| same viewer + same rule | answered at most once a minute | estimated |
| chat lines kept per live | 300 | estimated |
| reply length | 150 characters | estimated |
| room id lookup | api-live/user/room every 15 s until found (also read from chat frames / shop requests) | estimated |
| helper poll | every 3 s | estimated |
| default AI model | gpt-4.1-mini (one of the models listed in the original) | strings near llmgw allowlist |

Not rebuilt on purpose: camouflage (changing each re-air to dodge TikTok's duplicate detection) and opening the TikTok room with the cookie through webcast/room/create. Sales, chat, reply, pin and basket paths are UNVERIFIED against a real live.
