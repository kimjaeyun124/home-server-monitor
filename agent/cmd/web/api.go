package main

import (
	"crypto/subtle"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"
)

type web struct {
	db         *sql.DB
	targets    []target
	origin     *url.URL
	setup      []byte
	setupUntil time.Time
	hashSlots  chan struct{}
	attempts   struct {
		sync.Mutex
		reset time.Time
		count int
	}
}

func reply(w http.ResponseWriter, result any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	json.NewEncoder(w).Encode(result)
}
func success(w http.ResponseWriter) { reply(w, map[string]bool{"ok": true}) }
func fail(w http.ResponseWriter, status int, msg string) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(map[string]string{"error": msg})
}
func readBody(w http.ResponseWriter, r *http.Request, body any) bool {
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 32<<10))
	d.DisallowUnknownFields()
	if d.Decode(body) != nil || d.Decode(&struct{}{}) != io.EOF {
		fail(w, 400, "입력 내용을 확인하세요.")
		return false
	}
	return true
}

func (s *web) cookie(value string, age int) *http.Cookie {
	name := "hsm_session"
	secure := s.origin.Scheme == "https"
	if secure {
		name = "__Host-hsm_session"
	}
	return &http.Cookie{Name: name, Value: value, Path: "/", MaxAge: age, HttpOnly: true, Secure: secure, SameSite: http.SameSiteStrictMode}
}

type protected func(http.ResponseWriter, *http.Request, account)

func (s *web) auth(owner bool, next protected) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		c, err := r.Cookie(s.cookie("", 0).Name)
		if err != nil {
			fail(w, 401, "로그인해 주세요.")
			return
		}
		a, err := currentAccount(s.db, c.Value)
		if err != nil {
			fail(w, 401, "세션이 만료되었습니다. 다시 로그인해 주세요.")
			return
		}
		// 같은 브라우저의 다른 탭에서 계정을 전환했을 때 이전 탭의 작업을 새 계정으로 실행하지 않습니다.
		if expected := r.Header.Get("X-HSM-Account"); expected != "" && expected != strconv.FormatInt(a.ID, 10) {
			fail(w, 401, "로그인 계정이 변경되었습니다.")
			return
		}
		if owner && !a.Owner {
			fail(w, 403, "소유자만 팀을 관리할 수 있습니다.")
			return
		}
		next(w, r, a)
	}
}

// 소형 홈서버에서 인증 요청이 몰려도 비밀번호 계산용 메모리를 제한합니다.
func (s *web) limited(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		a := &s.attempts
		a.Lock()
		if time.Now().After(a.reset) {
			a.reset = time.Now().Add(time.Minute)
			a.count = 0
		}
		a.count++
		reject := a.count > 40
		a.Unlock()
		if !reject {
			select {
			case s.hashSlots <- struct{}{}:
				defer func() { <-s.hashSlots }()
				next(w, r)
				return
			default:
			}
		}
		fail(w, 429, "로그인 요청이 많습니다. 잠시 후 다시 시도하세요.")
	}
}

func (s *web) me(w http.ResponseWriter, r *http.Request, a account) {
	servers := []sharedServer{}
	for _, t := range s.targets {
		if role := a.role(t.id); role == "owner" || role == "operator" || role == "viewer" {
			servers = append(servers, sharedServer{t.id, t.Name, role})
		}
	}
	reply(w, map[string]any{"id": a.ID, "name": a.Name, "owner": a.Owner, "servers": servers})
}

var loginName = regexp.MustCompile(`^[a-z0-9][a-z0-9_.-]{2,31}$`)

func normalize(name string) string { return strings.ToLower(strings.TrimSpace(name)) }

func (s *web) login(w http.ResponseWriter, r *http.Request) {
	var in struct{ Name, Password string }
	if !readBody(w, r, &in) {
		return
	}
	token, err := newSession(s.db, normalize(in.Name), in.Password)
	if err != nil {
		fail(w, 401, "아이디 또는 비밀번호가 올바르지 않습니다.")
		return
	}
	if old, err := r.Cookie(s.cookie("", 0).Name); err == nil {
		s.db.Exec("DELETE FROM sessions WHERE digest=?", digest(old.Value))
	}
	http.SetCookie(w, s.cookie(token, int(sessionLifetime.Seconds())))
	success(w)
}

func (s *web) logout(w http.ResponseWriter, r *http.Request) {
	if c, err := r.Cookie(s.cookie("", 0).Name); err == nil {
		if _, err = s.db.Exec("DELETE FROM sessions WHERE digest=?", digest(c.Value)); err != nil {
			fail(w, 500, "로그아웃하지 못했습니다.")
			return
		}
	}
	http.SetCookie(w, s.cookie("", -1))
	success(w)
}

func (s *web) password(w http.ResponseWriter, r *http.Request, a account) {
	var in struct{ Current, Password string }
	if !readBody(w, r, &in) {
		return
	}
	if !validPassword(in.Password) || in.Current == in.Password {
		fail(w, 400, "현재와 다른 12자 이상의 비밀번호를 입력하세요.")
		return
	}
	if err := changePassword(s.db, a.ID, in.Current, in.Password); err != nil {
		fail(w, 400, "현재 비밀번호와 계정을 확인하세요.")
		return
	}
	http.SetCookie(w, s.cookie("", -1))
	success(w)
}

func (s *web) registration(w http.ResponseWriter, r *http.Request) {
	var in struct{ Code, Name, Password string }
	if !readBody(w, r, &in) {
		return
	}
	invalid := func() {
		fail(w, 400, "만료되었거나 사용할 수 없는 링크입니다. 새 링크를 요청하세요.")
	}
	if len(in.Code) != 43 {
		invalid()
		return
	}
	setup := time.Now().Before(s.setupUntil) && subtle.ConstantTimeCompare(s.setup, digest(in.Code)) == 1
	name := normalize(in.Name)
	if setup {
		var count int
		if s.db.QueryRow("SELECT COUNT(*) FROM accounts WHERE owner=1").Scan(&count) != nil || count != 0 {
			invalid()
			return
		}
	} else {
		err := s.db.QueryRow("SELECT name FROM accounts WHERE invitation=? AND expires>?", digest(in.Code), time.Now().Unix()).Scan(&name)
		if err != nil {
			invalid()
			return
		}
	}
	if r.URL.Path == "/api/registration/preview" {
		reply(w, map[string]any{"setup": setup, "name": name})
		return
	}
	if !loginName.MatchString(name) || !validPassword(in.Password) {
		fail(w, 400, "아이디 형식과 비밀번호 길이를 확인하세요.")
		return
	}
	if err := activate(s.db, setup, name, in.Code, passwordHash(in.Password, nil)); err != nil {
		invalid()
		return
	}
	reply(w, map[string]string{"name": name})
}

func (s *web) team(w http.ResponseWriter, r *http.Request, a account) {
	people, err := listTeam(s.db)
	if err != nil {
		fail(w, 500, "팀 목록을 불러오지 못했습니다.")
		return
	}
	reply(w, people)
}

func (s *web) invite(w http.ResponseWriter, r *http.Request, a account) {
	var in struct {
		Name   string
		Access grants
	}
	if !readBody(w, r, &in) {
		return
	}
	name := normalize(in.Name)
	if !loginName.MatchString(name) {
		fail(w, 400, "아이디는 영문 소문자 또는 숫자로 시작해 3~32자로 입력하세요.")
		return
	}
	// 서버를 설치하기 전에도 팀을 만들 수 있습니다. 새 서버의 권한은 항상 별도 지정합니다.
	if !s.validGrants(in.Access) || (len(s.targets) > 0 && len(in.Access) == 0) {
		fail(w, 400, "공유할 서버와 권한을 선택하세요.")
		return
	}
	raw, _ := json.Marshal(in.Access)
	code := secret()
	until := time.Now().Add(inviteLifetime).Unix()
	err := exactlyOne(s.db.Exec(`INSERT OR IGNORE INTO accounts(name,access,invitation,expires) VALUES(?,?,?,?)`, name, string(raw), digest(code), until))
	if errors.Is(err, errInvalid) {
		fail(w, 409, "사용 중이거나 초대 대기 중인 아이디입니다.")
		return
	}
	if err != nil {
		fail(w, 500, "초대 링크를 만들지 못했습니다.")
		return
	}
	reply(w, map[string]any{"url": s.link(code), "expires": until})
}

func (s *web) link(code string) string {
	return fmt.Sprintf("%s/#join=%s", s.origin.String(), code)
}

func (s *web) member(w http.ResponseWriter, r *http.Request, a account) {
	id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
	if err != nil || id <= 0 || id == a.ID {
		fail(w, 400, "구성원을 확인하세요.")
		return
	}
	switch r.PathValue("operation") {
	case "access":
		var in struct{ Access grants }
		if !readBody(w, r, &in) {
			return
		}
		if !s.validGrants(in.Access) {
			fail(w, 400, "서버와 권한을 확인하세요.")
			return
		}
		data, _ := json.Marshal(in.Access)
		err = exactlyOne(s.db.Exec("UPDATE accounts SET access=? WHERE id=? AND owner=0 AND password IS NOT NULL", string(data), id))
	case "revoke":
		err = exactlyOne(s.db.Exec("DELETE FROM accounts WHERE id=? AND owner=0 AND invitation IS NOT NULL", id))
	case "remove":
		err = exactlyOne(s.db.Exec("DELETE FROM accounts WHERE id=? AND owner=0 AND password IS NOT NULL", id))
	case "logout":
		_, err = s.db.Exec("DELETE FROM sessions WHERE account=? AND account IN (SELECT id FROM accounts WHERE owner=0)", id)
	default:
		err = errInvalid
	}
	if err != nil {
		fail(w, 400, "구성원이나 초대 상태가 변경되었습니다. 다시 확인하세요.")
		return
	}
	success(w)
}

func (s *web) handler(assets map[string][]byte) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /api/login", s.limited(s.login))
	mux.HandleFunc("POST /api/logout", s.logout)
	mux.HandleFunc("POST /api/registration/preview", s.limited(s.registration))
	mux.HandleFunc("POST /api/registration", s.limited(s.registration))
	mux.HandleFunc("POST /api/password", s.limited(s.auth(false, s.password)))
	mux.HandleFunc("GET /api/me", s.auth(false, s.me))
	mux.HandleFunc("GET /api/team", s.auth(true, s.team))
	mux.HandleFunc("POST /api/invites", s.auth(true, s.invite))
	mux.HandleFunc("POST /api/members/{id}/{operation}", s.auth(true, s.member))
	mux.HandleFunc("GET /api/servers/{server}/snapshot", s.auth(false, s.server))
	mux.HandleFunc("POST /api/servers/{server}/containers/{container}/{action}", s.auth(false, s.server))
	mux.HandleFunc("GET /", func(w http.ResponseWriter, r *http.Request) {
		path := r.URL.Path
		if path == "/" || path == "/index.html" {
			path = "/team.html"
		}
		data, ok := assets[path]
		if !ok {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", mime.TypeByExtension(path[strings.LastIndexByte(path, '.'):]))
		w.Write(data)
	})
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		w.Header().Set("Referrer-Policy", "no-referrer")
		w.Header().Set("Content-Security-Policy", "default-src 'self'; base-uri 'none'; object-src 'none'; frame-ancestors 'none'; form-action 'self'")
		if !strings.EqualFold(r.Host, s.origin.Host) {
			fail(w, 403, "설정된 웹 주소로 접속하세요.")
			return
		}
		if r.Method == http.MethodPost && (r.Header.Get("Origin") != s.origin.String() || r.Header.Get("X-HSM-Web") != "1" || r.Header.Get("Content-Type") != "application/json") {
			fail(w, 403, "요청 출처를 확인하세요.")
			return
		}
		mux.ServeHTTP(w, r)
	})
}
