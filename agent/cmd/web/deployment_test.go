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
)

func TestDeploymentAddresses(t *testing.T) {
	t.Setenv("HSM_TEST_AGENT", strings.Repeat("t", 43))
	file := filepath.Join(t.TempDir(), "servers.json")
	write := func(data string) {
		t.Helper()
		if err := os.WriteFile(file, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
	}
	write("null")
	if _, err := loadServers(file); err == nil {
		t.Fatal("null 목록을 허용했습니다")
	}
	write("[]")
	if servers, err := loadServers(file); err != nil || len(servers) != 0 {
		t.Fatal("비어 있는 설치를 허용해야 합니다")
	}
	for _, port := range []string{"0", "65536", "99999999", ""} {
		url := "https://agent.example.test:" + port
		if _, err := publicOrigin(url); err == nil {
			t.Errorf("잘못된 웹 주소를 허용했습니다. %s", url)
		}
		write(fmt.Sprintf(`[{"name":"test","url":%q,"tokenEnv":"HSM_TEST_AGENT"}]`, url))
		if _, err := loadServers(file); err == nil {
			t.Errorf("잘못된 에이전트 주소를 허용했습니다. %s", url)
		}
	}
}

func TestIndependentAgentCredentialsAndGrants(t *testing.T) {
	var calls atomic.Int32
	snapshot := func(name, token string) http.HandlerFunc {
		return func(w http.ResponseWriter, r *http.Request) {
			calls.Add(1)
			if r.URL.Path != "/api/v1/system/snapshot" || r.Header.Get("Authorization") != "Bearer "+token {
				t.Errorf("%s 요청에 해당 서버의 토큰이 사용되지 않았습니다", name)
				w.WriteHeader(401)
				return
			}
			fmt.Fprintf(w, `{"collectedAt":"2026-12-12T00:00:00Z","system":{"hostname":%q}}`, name)
		}
	}
	localKey, remoteKey := secret(), secret()
	t.Setenv("HSM_TEST_LOCAL", localKey)
	t.Setenv("HSM_TEST_REMOTE", remoteKey)
	local := httptest.NewServer(snapshot("local", localKey))
	defer local.Close()
	remote := httptest.NewTLSServer(snapshot("remote", remoteKey))
	defer remote.Close()
	// 테스트 서버의 인증서만 신뢰하며 실제 TLS 검증 경로를 사용합니다.
	previous := agentClient
	agentClient = remote.Client()
	defer func() { agentClient = previous }()

	read := func(entries ...target) []target {
		t.Helper()
		file := filepath.Join(t.TempDir(), "servers.json")
		data, err := json.Marshal(entries)
		if err != nil {
			t.Fatal(err)
		}
		if err = os.WriteFile(file, data, 0600); err != nil {
			t.Fatal(err)
		}
		servers, err := loadServers(file)
		if err != nil {
			t.Fatal(err)
		}
		return servers
	}
	first := target{Name: "A", URL: local.URL, TokenEnv: "HSM_TEST_LOCAL"}
	second := target{Name: "B", URL: remote.URL, TokenEnv: "HSM_TEST_REMOTE"}
	s, code := fixture(t)
	s.targets = read(first, second)
	h, owner := setup(t, s, code)
	localID, remoteID := s.targets[0].id, s.targets[1].id
	body := fmt.Sprintf(`{"name":"reader","access":{%q:"viewer"}}`, remoteID)
	var invitation struct{ URL string }
	if err := json.Unmarshal(expect(t, h, owner, "invites", body, 200).Body.Bytes(), &invitation); err != nil {
		t.Fatal(err)
	}
	expect(t, h, nil, "registration", credentials("reader", strings.TrimPrefix(invitation.URL, testOrigin+"/#join=")), 200)
	guest := signIn(t, h, "reader")

	second.Name = "Renamed"
	h = newWeb(s.db, s.origin, read(second, first)).handler(nil)
	list := expect(t, h, guest, "me", "", 200).Body.String()
	if !strings.Contains(list, "Renamed") || strings.Contains(list, localID) ||
		strings.Contains(list, remoteKey) || strings.Contains(list, localKey) {
		t.Fatal("목록 순서 변경 후 조회 범위가 잘못되었습니다")
	}
	localPath, remotePath := "servers/"+localID+"/snapshot", "servers/"+remoteID+"/snapshot"
	expect(t, h, guest, localPath, "", 403)
	if calls.Load() != 0 {
		t.Fatal("등록, 로그인 또는 권한 거부 중 에이전트에 요청했습니다")
	}
	for path, want := range map[string]string{localPath: "local", remotePath: "remote"} {
		if !strings.Contains(expect(t, h, owner, path, "", 200).Body.String(), `"hostname":"`+want+`"`) {
			t.Fatal("다른 기기의 지표를 반환했습니다")
		}
	}
	expect(t, h, guest, remotePath, "", 200)
	if calls.Load() != 3 {
		t.Fatal("허용한 요청만 전달되어야 합니다")
	}
}
