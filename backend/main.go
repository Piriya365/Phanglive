// Command phanglive-backend is the local engine of ผังไลฟ์: a loopback HTTP API over SQLite that
// manages accounts, the video library, playlists and ffmpeg live pushes, and serves the UI.
package main

import (
	"context"
	"database/sql"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"
)

const appVersion = "0.1.0"

type server struct {
	db      *sql.DB
	dataDir string
	vault   *vault
	mgr     *manager
}

func main() {
	dataDir := flag.String("data", "", "folder for the database and library")
	webDir := flag.String("web", "", "folder with the built UI")
	port := flag.Int("port", 0, "port on 127.0.0.1 (0 picks a free one)")
	flag.Parse()

	if *dataDir == "" {
		home, _ := os.UserHomeDir()
		*dataDir = filepath.Join(home, ".phanglive")
	}
	if err := os.MkdirAll(*dataDir, 0o755); err != nil {
		log.Fatal(err)
	}
	db, err := openDB(filepath.Join(*dataDir, "phanglive.db"))
	if err != nil {
		log.Fatal(err)
	}
	v, err := openVault(*dataDir)
	if err != nil {
		log.Fatal(err)
	}
	s := &server{db: db, dataDir: *dataDir, vault: v}
	s.mgr = newManager(s)
	// Sessions left "live" by a crash are closed on start.
	_, _ = db.Exec(`UPDATE sessions SET state='stopped', end_reason='shutdown', ended_at=? WHERE ended_at=''`, nowISO())

	mux := http.NewServeMux()
	s.routes(mux)
	if *webDir != "" {
		fs := http.FileServer(http.Dir(*webDir))
		mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
			p := filepath.Join(*webDir, filepath.Clean(r.URL.Path))
			if st, err := os.Stat(p); err != nil || st.IsDir() {
				if !strings.HasPrefix(r.URL.Path, "/assets/") {
					http.ServeFile(w, r, filepath.Join(*webDir, "index.html"))
					return
				}
			}
			fs.ServeHTTP(w, r)
		})
	}

	ln, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", *port))
	if err != nil {
		log.Fatal(err)
	}
	fmt.Printf("LISTEN %d\n", ln.Addr().(*net.TCPAddr).Port)
	srv := &http.Server{Handler: guard(mux), ReadHeaderTimeout: 10 * time.Second}

	go func() {
		ch := make(chan os.Signal, 1)
		signal.Notify(ch, os.Interrupt, syscall.SIGTERM)
		<-ch
		s.mgr.StopAll()
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
		defer cancel()
		_ = srv.Shutdown(ctx)
	}()
	if err := srv.Serve(ln); err != nil && err != http.ErrServerClosed {
		log.Fatal(err)
	}
}

// guard refuses requests addressed to any host but this computer (DNS-rebinding protection).
func guard(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		host := r.Host
		if h, _, err := net.SplitHostPort(host); err == nil {
			host = h
		}
		if host != "127.0.0.1" && host != "localhost" {
			http.Error(w, "forbidden", http.StatusForbidden)
			return
		}
		next.ServeHTTP(w, r)
	})
}
