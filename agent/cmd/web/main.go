// 계정 기반 웹 콘솔입니다. 바깥에서 연결할 때는 로컬 HTTPS 리버스 프록시나 터널 뒤에서 실행합니다.
package main

import (
	"context"
	"database/sql"
	"errors"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

func loopback(host string) bool { return host == "localhost" || net.ParseIP(host).IsLoopback() }

func validPort(u *url.URL) bool {
	if u.Port() == "" {
		return !strings.HasSuffix(u.Host, ":")
	}
	port, err := strconv.ParseUint(u.Port(), 10, 16)
	return err == nil && port > 0
}

func publicOrigin(raw string) (*url.URL, error) {
	u, err := url.Parse(strings.TrimSuffix(raw, "/"))
	if err != nil || u.Hostname() == "" || !validPort(u) || u.User != nil || u.Path != "" || u.RawQuery != "" || u.Fragment != "" || u.ForceQuery ||
		!(u.Scheme == "https" || u.Scheme == "http" && loopback(u.Hostname())) {
		return nil, errors.New("공개 웹 주소는 경로 없는 HTTPS 주소 또는 로컬 HTTP 주소를 사용하세요")
	}
	u.Host = strings.ToLower(u.Host)
	if u.Scheme == "https" && u.Port() == "443" || u.Scheme == "http" && u.Port() == "80" {
		u.Host = strings.TrimSuffix(u.Host, ":"+u.Port())
	}
	return u, nil
}

func newWeb(db *sql.DB, origin *url.URL, targets []target) *web {
	return &web{db: db, origin: origin, targets: targets, hashSlots: make(chan struct{}, 2)}
}

func (s *web) bootstrap(dir string) error {
	var count int
	if err := s.db.QueryRow("SELECT COUNT(*) FROM accounts WHERE owner=1").Scan(&count); err != nil {
		return err
	}
	path := filepath.Join(dir, "owner-setup.txt")
	if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
		return err
	}
	if count != 0 {
		return nil
	}
	code := secret()
	s.setup = digest(code)
	s.setupUntil = time.Now().Add(setupLifetime)
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	if _, err = fmt.Fprintln(f, s.link(code)); err != nil {
		f.Close()
		return err
	}
	if err = f.Close(); err != nil {
		return err
	}
	log.Printf("첫 소유자 등록 링크는 %s 파일에 있습니다. 30분 안에 열어 주세요.", path)
	return nil
}

func run() error {
	port := flag.Int("port", 8080, "로컬 웹 포트")
	origin := flag.String("origin", "", "브라우저가 접속할 웹 주소 (기본값은 로컬 주소)")
	dir := flag.String("data", "", "계정 보관용 전용 폴더")
	webRoot := flag.String("assets", "../apps/web", "웹 화면 파일이 있는 폴더")
	servers := flag.String("servers", "", "에이전트 목록 JSON 파일")
	check := flag.Bool("check", false, "서버 연결과 데이터 생성 없이 설정과 웹 파일 검사")
	flag.Parse()
	if flag.NArg() != 0 || *port < 1 || *port > 65535 {
		return errors.New("실행 옵션을 확인하세요. 웹 포트는 1~65535 사이여야 합니다")
	}
	addr := fmt.Sprintf("127.0.0.1:%d", *port)
	if *origin == "" {
		*origin = "http://" + addr
	}
	u, err := publicOrigin(*origin)
	if err != nil {
		return err
	}
	targets, err := loadServers(*servers)
	if err != nil {
		return err
	}
	assets := map[string][]byte{}
	for _, name := range []string{"team.html", "team.css", "team.js", "console.css", "vendor/lucide.js"} {
		b, err := os.ReadFile(filepath.Join(*webRoot, name))
		if err != nil {
			return err
		}
		if len(b) == 0 {
			return fmt.Errorf("빈 웹 파일입니다: %s", name)
		}
		assets["/"+name] = b
	}
	if *check {
		fmt.Printf("설정 검사 통과 · 웹 포트 %d · 등록 서버 %d대 (연결 생략)\n", *port, len(targets))
		return nil
	}
	if *dir == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return err
		}
		*dir = filepath.Join(home, ".local", "share", "home-server-monitor", "web")
	}
	listener, err := net.Listen("tcp", addr)
	if err != nil {
		return err
	}
	defer listener.Close()
	db, err := openAccounts(filepath.Join(*dir, "accounts.sqlite3"))
	if err != nil {
		return err
	}
	defer db.Close()
	s := newWeb(db, u, targets)
	if err = s.bootstrap(*dir); err != nil {
		return err
	}
	srv := http.Server{Handler: s.handler(assets), ReadTimeout: 10 * time.Second, WriteTimeout: 160 * time.Second, IdleTimeout: 60 * time.Second, MaxHeaderBytes: 16 << 10}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	go func() { <-ctx.Done(); srv.Close() }()
	log.Printf("Home Server 웹 %s · 등록 서버 %d대", u, len(targets))
	if err := srv.Serve(listener); !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}

func main() {
	if err := run(); err != nil {
		log.Fatal(err)
	}
}
