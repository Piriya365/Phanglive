package main

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"
)

// media.StillArgs @0x100e39530: still frames default to 540 px wide (height kept in proportion,
// "%d:-2") at JPEG quality "-q:v 3", one frame.
const (
	thumbWidth   = 540
	thumbQuality = 3
)

var ffmpegCandidates = []string{"/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"}

func findTool(name, override string) string {
	if override != "" {
		if st, err := os.Stat(override); err == nil && !st.IsDir() {
			return override
		}
	}
	if p, err := exec.LookPath(name); err == nil {
		return p
	}
	for _, d := range ffmpegCandidates {
		p := filepath.Join(d, name)
		if st, err := os.Stat(p); err == nil && !st.IsDir() {
			return p
		}
	}
	return ""
}

func (s *server) ffmpeg() string {
	return findTool("ffmpeg", s.getSetting("ffmpeg_path"))
}

func (s *server) ffprobe() string {
	ov := s.getSetting("ffmpeg_path")
	if ov != "" {
		ov = filepath.Join(filepath.Dir(ov), "ffprobe")
	}
	return findTool("ffprobe", ov)
}

type probe struct {
	Duration float64
	Width    int
	Height   int
	VCodec   string
	ACodec   string
}

func (s *server) probeVideo(path string) (probe, error) {
	var p probe
	bin := s.ffprobe()
	if bin == "" {
		return p, errors.New("ไม่พบ ffprobe")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	out, err := exec.CommandContext(ctx, bin, "-v", "error", "-print_format", "json", "-show_format", "-show_streams", path).Output()
	if err != nil {
		return p, err
	}
	var doc struct {
		Format struct {
			Duration string `json:"duration"`
		} `json:"format"`
		Streams []struct {
			CodecType string `json:"codec_type"`
			CodecName string `json:"codec_name"`
			Width     int    `json:"width"`
			Height    int    `json:"height"`
		} `json:"streams"`
	}
	if err := json.Unmarshal(out, &doc); err != nil {
		return p, err
	}
	p.Duration, _ = strconv.ParseFloat(doc.Format.Duration, 64)
	for _, st := range doc.Streams {
		switch st.CodecType {
		case "video":
			if p.VCodec == "" {
				p.VCodec, p.Width, p.Height = st.CodecName, st.Width, st.Height
			}
		case "audio":
			if p.ACodec == "" {
				p.ACodec = st.CodecName
			}
		}
	}
	return p, nil
}

func (s *server) makeThumb(src, dst string, duration float64) error {
	bin := s.ffmpeg()
	if bin == "" {
		return errors.New("ไม่พบ ffmpeg")
	}
	at := 0.5 // the original grabs its frame at -ss 0.5
	if duration > 0 && duration < 1 {
		at = 0
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	return exec.CommandContext(ctx, bin, "-v", "error", "-y", "-ss", strconv.FormatFloat(at, 'f', 1, 64),
		"-i", src, "-frames:v", "1", "-vf", "scale="+strconv.Itoa(thumbWidth)+":-2", "-q:v", strconv.Itoa(thumbQuality), dst).Run()
}

// normalizeVideoFilename folds a picked name into [a-z0-9_.-] (same rule as the original's
// upload gate: lowercase, out-of-charset → "_", collapse runs, trim "_.-", empty → "video").
var (
	badChars  = regexp.MustCompile(`[^a-z0-9_.-]`)
	underRuns = regexp.MustCompile(`_+`)
)

func normalizeVideoFilename(name string) string {
	s := strings.ToLower(strings.TrimSpace(name))
	ext := filepath.Ext(s)
	base := strings.TrimSuffix(s, ext)
	base = badChars.ReplaceAllString(base, "_")
	base = underRuns.ReplaceAllString(base, "_")
	base = strings.Trim(base, "_.-")
	if base == "" {
		base = "video"
	}
	return base + ext
}

// videos.validateFilename @0x100e4c6d0: trimmed, non-empty, ≤ 255 bytes, [a-z0-9_.-], ends ".mp4",
// with a name before the extension. normalizeFilename @0x100e4c5d0 folds a picked name first.
var allowedVideoExt = map[string]bool{".mp4": true}

const maxFilenameBytes = 255
