package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const testOrigin = "https://home.example.test"
const password = "demo-password-only"

func fixture(t *testing.T) (*web, string) {
	t.Helper()
	dir := t.TempDir()
	db, err := openAccounts(filepath.Join(dir, "team.sqlite3"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { db.Close() })
	origin, err := publicOrigin(testOrigin)
	if err != nil {
		t.Fatal(err)
	}
	s := newWeb(db, origin, []target{{id: "one", Name: "Shared"}, {id: "two", Name: "Private"}})
	if err := s.bootstrap(dir); err != nil {
		t.Fatal(err)
	}
	raw, err := os.ReadFile(filepath.Join(dir, "owner-setup.txt"))
	if err != nil {
		t.Fatal(err)
	}
	return s, strings.TrimPrefix(strings.TrimSpace(string(raw)), testOrigin+"/#join=")
}

func call(h http.Handler, cookie *http.Cookie, path, body string) *httptest.ResponseRecorder {
	method := "GET"
	if body != "" {
		method = "POST"
	}
	r := httptest.NewRequest(method, testOrigin+"/api/"+path, strings.NewReader(body))
	if cookie != nil {
		r.AddCookie(cookie)
	}
	r.Header.Set("Content-Type", "application/json")
	r.Header.Set("Origin", testOrigin)
	r.Header.Set("X-HSM-Web", "1")
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func expect(t *testing.T, h http.Handler, cookie *http.Cookie, path, body string, status int) *httptest.ResponseRecorder {
	t.Helper()
	w := call(h, cookie, path, body)
	if w.Code != status {
		t.Fatalf("%s: 결과 %d, 예상 %d", path, w.Code, status)
	}
	return w
}

func credentials(name, code string) string {
	return fmt.Sprintf(`{"name":%q,"password":%q,"code":%q}`, name, password, code)
}

func signIn(t *testing.T, h http.Handler, name string) *http.Cookie {
	t.Helper()
	w := expect(t, h, nil, "login", fmt.Sprintf(`{"name":%q,"password":%q}`, name, password), 200)
	c := w.Result().Cookies()[0]
	if !c.HttpOnly || !c.Secure || c.SameSite != http.SameSiteStrictMode || !strings.HasPrefix(c.Name, "__Host-") {
		t.Fatal("HTTPS 세션 쿠키 설정 누락")
	}
	return c
}
func setup(t *testing.T, s *web, code string) (http.Handler, *http.Cookie) {
	t.Helper()
	h := s.handler(nil)
	expect(t, h, nil, "registration", credentials("admin", code), 200)
	return h, signIn(t, h, "admin")
}
func invite(t *testing.T, h http.Handler, owner *http.Cookie, name string) string {
	t.Helper()
	w := expect(t, h, owner, "invites", fmt.Sprintf(`{"name":%q,"access":{"one":"viewer"}}`, name), 200)
	var result struct{ URL string }
	if err := json.Unmarshal(w.Body.Bytes(), &result); err != nil {
		t.Fatal(err)
	}
	return strings.TrimPrefix(result.URL, testOrigin+"/#join=")
}

func TestOwnerAndSession(t *testing.T) {
	s, code := fixture(t)
	h, owner := setup(t, s, code)
	expect(t, h, nil, "registration", credentials("other", code), 400)
	expect(t, h, nil, "registration", credentials("other", secret()), 400)
	expect(t, h, nil, "me", "", 401)
	expect(t, h, owner, "members/1/remove", "{}", 400)
	expect(t, h, owner, "members/1/access", `{"access":{"one":"viewer"}}`, 400)
	expect(t, h, nil, "login", `{"name":"admin","password":"wrong"}`, 401)
	var hash, d []byte
	if err := s.db.QueryRow("SELECT password,digest FROM accounts JOIN sessions ON sessions.account=accounts.id").Scan(&hash, &d); err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(hash), password) || string(d) == owner.Value || !matches(password, hash) {
		t.Fatal("자격 증명 보관 형식 오류")
	}
	other := signIn(t, h, "admin")
	expect(t, h, owner, "logout", "{}", 200)
	expect(t, h, owner, "me", "", 401)
	expect(t, h, other, "me", "", 200)
	s.db.Exec("UPDATE sessions SET expires=0")
	expect(t, h, other, "me", "", 401)
}

func TestInviteConsumptionAndRevocation(t *testing.T) {
	s, code := fixture(t)
	h, owner := setup(t, s, code)
	for _, in := range []string{`{"name":"guest","access":{}}`, `{"name":"guest","access":{"one":"owner"}}`, `{"name":"guest","access":{"three":"viewer"}}`} {
		expect(t, h, owner, "invites", in, 400)
	}
	link := invite(t, h, owner, "guest")
	expect(t, h, owner, "invites", `{"name":"GUEST","access":{"one":"operator"}}`, 409)
	expect(t, h, nil, "login", `{"name":"guest","password":"guess"}`, 401)
	if strings.Contains(expect(t, h, owner, "team", "", 200).Body.String(), link) {
		t.Fatal("초대 코드가 목록에 노출됨")
	}
	expect(t, h, owner, "members/2/revoke", "{}", 200)
	expect(t, h, nil, "registration", credentials("guest", link), 400)
	expired := invite(t, h, owner, "expired")
	if _, err := s.db.Exec("UPDATE accounts SET expires=1 WHERE name='expired'"); err != nil {
		t.Fatal(err)
	}
	expect(t, h, nil, "registration/preview", fmt.Sprintf(`{"code":%q}`, expired), 400)
	expect(t, h, nil, "registration", credentials("expired", expired), 400)
	valid := invite(t, h, owner, "friend")
	start := make(chan struct{})
	results := make(chan int, 2)
	for range 2 {
		go func() { <-start; results <- call(h, nil, "registration", credentials("renamed", valid)).Code }()
	}
	close(start)
	counts := map[int]int{}
	for range 2 {
		counts[<-results]++
	}
	if counts[200] != 1 || counts[400] != 1 {
		t.Fatalf("동시 수락 결과 %v", counts)
	}
	expect(t, h, nil, "registration", credentials("friend", valid), 400)
	signIn(t, h, "friend")
}

func TestScopedMonitoringAndControl(t *testing.T) {
	s, code := fixture(t)
	var calls atomic.Int32
	agent := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		if r.Header.Get("Authorization") != "Bearer test-agent" || r.Header.Get("Cookie") != "" {
			t.Error("에이전트 인증 정보 분리 실패")
		}
		switch r.URL.Path {
		case "/api/v1/system/snapshot":
			fmt.Fprint(w, `{"collectedAt":"2026-12-12T00:00:00Z","private":"test-agent","docker":{"controlEnabled":true,"error":"private detail"}}`)
		case "/api/v1/docker/containers/0123456789ab/restart":
			if r.Method != "POST" {
				t.Error("잘못된 제어 메서드")
			}
			fmt.Fprint(w, `{"ok":true}`)
		default:
			t.Error("허용된 경로가 아닙니다")
		}
	}))
	defer agent.Close()
	s.targets[0].URL = agent.URL
	s.targets[0].token = "test-agent"
	h, owner := setup(t, s, code)
	expect(t, h, nil, "registration", credentials("guest", invite(t, h, owner, "guest")), 200)
	guest := signIn(t, h, "guest")
	list := expect(t, h, guest, "me", "", 200).Body.String()
	for _, v := range []string{"Private", "test-agent", agent.URL} {
		if strings.Contains(list, v) {
			t.Fatal("권한 밖의 서버 정보가 포함됨")
		}
	}
	expect(t, h, guest, "team", "", 403)
	expect(t, h, guest, "invites", "{}", 403)
	expect(t, h, guest, "members/2/access", `{"access":{"one":"operator"}}`, 403)
	expect(t, h, guest, "servers/two/snapshot", "", 403)
	action := "servers/one/containers/0123456789ab/"
	expect(t, h, guest, action+"restart", "{}", 403)
	if calls.Load() != 0 {
		t.Fatal("거부된 요청이 실제 에이전트에 전달됨")
	}
	snapshot := expect(t, h, guest, "servers/one/snapshot", "", 200).Body.String()
	if strings.Contains(snapshot, "test-agent") || strings.Contains(snapshot, "private detail") || !strings.Contains(snapshot, `"controlEnabled":false`) {
		t.Fatal("조회자 응답 오류")
	}
	expect(t, h, owner, "members/2/access", `{"access":{"one":"operator"}}`, 200)
	expect(t, h, guest, action+"delete", "{}", 400)
	expect(t, h, guest, action+"restart", "{}", 200)
	expect(t, h, owner, "members/2/access", `{"access":{}}`, 200)
	expect(t, h, guest, "servers/one/snapshot", "", 403)
	expect(t, h, guest, action+"restart", "{}", 403)
	if calls.Load() != 2 {
		t.Fatal("허용되지 않은 요청이 중계됨")
	}
	expect(t, h, owner, "members/2/logout", "{}", 200)
	expect(t, h, guest, "me", "", 401)
	guest = signIn(t, h, "guest")
	expect(t, h, owner, "members/2/remove", "{}", 200)
	expect(t, h, guest, "me", "", 401)
	expect(t, h, nil, "login", fmt.Sprintf(`{"name":"guest","password":%q}`, password), 401)
}

func TestPasswordRotationAndOrigin(t *testing.T) {
	s, code := fixture(t)
	h, owner := setup(t, s, code)
	another := signIn(t, h, "admin")
	for _, origin := range []string{"", "null", "https://other.example.test"} {
		r := httptest.NewRequest("POST", testOrigin+"/api/logout", nil)
		r.Header.Set("Origin", origin)
		r.Header.Set("X-HSM-Web", "1")
		r.Header.Set("Content-Type", "application/json")
		r.AddCookie(owner)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != 403 {
			t.Fatal("다른 출처의 변경 요청 허용")
		}
	}
	expect(t, h, owner, "password", `{"current":"wrong","password":"new-password-only"}`, 400)
	expect(t, h, owner, "password", fmt.Sprintf(`{"current":%q,"password":"new-password-only"}`, password), 200)
	expect(t, h, owner, "me", "", 401)
	expect(t, h, another, "me", "", 401)
	expect(t, h, nil, "login", fmt.Sprintf(`{"name":"admin","password":%q}`, password), 401)
	expect(t, h, nil, "login", `{"name":"admin","password":"new-password-only"}`, 200)
}

func TestSetupTimeoutAndServerAddresses(t *testing.T) {
	s, code := fixture(t)
	s.setupUntil = time.Now().Add(-time.Minute)
	expect(t, s.handler(nil), nil, "registration", credentials("admin", code), 400)
	t.Setenv("HSM_TEST_AGENT", strings.Repeat("t", 32))
	file := filepath.Join(t.TempDir(), "servers.json")
	for _, address := range []string{"http://home.example.test", "https://name:pw@home.example.test", "https://home.example.test/path", "https://home.example.test?query"} {
		if err := os.WriteFile(file, []byte(fmt.Sprintf(`[{"name":"home","url":%q,"tokenEnv":"HSM_TEST_AGENT"}]`, address)), 0600); err != nil {
			t.Fatal(err)
		}
		if _, err := loadServers(file); err == nil {
			t.Fatal("잘못된 에이전트 주소 허용")
		}
	}
}

func TestInviteBeforeServerInstallation(t *testing.T) {
	s, code := fixture(t)
	s.targets = nil
	h, owner := setup(t, s, code)
	result := expect(t, h, owner, "invites", `{"name":"early","access":{}}`, 200)
	var link struct{ URL string }
	if err := json.Unmarshal(result.Body.Bytes(), &link); err != nil {
		t.Fatal(err)
	}
	expect(t, h, nil, "registration", credentials("early", strings.TrimPrefix(link.URL, testOrigin+"/#join=")), 200)
	guest := signIn(t, h, "early")
	// 서버를 추가한 다음 프로세스를 다시 시작해도 이전 사용자가 자동으로 권한을 얻지 않아야 합니다.
	restarted := newWeb(s.db, s.origin, []target{{id: "new", Name: "Lab"}}).handler(nil)
	expect(t, restarted, guest, "servers/new/snapshot", "", 403)
	if strings.Contains(expect(t, restarted, guest, "me", "", 200).Body.String(), "Lab") {
		t.Fatal("새 서버가 자동으로 공유됨")
	}
	expect(t, restarted, owner, "members/2/access", `{"access":{"new":"viewer"}}`, 200)
	if !strings.Contains(expect(t, restarted, guest, "me", "", 200).Body.String(), "Lab") {
		t.Fatal("지정한 서버가 표시되지 않음")
	}
}
