package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"regexp"
	"strings"
	"time"

	"home-server-monitor/agent/internal/model"
)

type target struct {
	Name      string `json:"name"`
	URL       string `json:"url"`
	TokenEnv  string `json:"tokenEnv"`
	id, token string
}

type sharedServer struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Role string `json:"role"`
}

func loadServers(file string) ([]target, error) {
	var targets []target
	if file != "" {
		data, err := os.ReadFile(file)
		if err != nil {
			return nil, err
		}
		if err = json.Unmarshal(data, &targets); err != nil || targets == nil {
			return nil, errors.New("서버 목록 JSON을 확인하세요")
		}
	} else if os.Getenv("HSM_AUTH_TOKEN") != "" {
		targets = []target{{Name: "Home Server", URL: "http://127.0.0.1:8787", TokenEnv: "HSM_AUTH_TOKEN"}}
	}
	ids := make(map[string]bool)
	for i := range targets {
		t := &targets[i]
		u, err := url.Parse(strings.TrimSpace(t.URL))
		if err != nil || u.Hostname() == "" || !validPort(u) || u.User != nil || u.RawQuery != "" || u.Fragment != "" || u.ForceQuery ||
			(u.Path != "" && u.Path != "/") || !(u.Scheme == "https" || u.Scheme == "http" && loopback(u.Hostname())) {
			return nil, fmt.Errorf("서버 목록 %d번째 주소는 HTTPS 또는 이 기기의 HTTP 기본 주소여야 합니다. 포트도 확인하세요", i+1)
		}
		t.URL = u.Scheme + "://" + strings.ToLower(u.Host)
		t.Name = strings.TrimSpace(t.Name)
		t.token = strings.TrimSpace(os.Getenv(t.TokenEnv))
		if t.Name == "" || len(t.token) < 32 || len(t.token) > 512 || strings.ContainsAny(t.token, "\r\n") {
			return nil, fmt.Errorf("서버 목록 %d번째 이름과 에이전트 토큰 환경 변수를 확인하세요", i+1)
		}
		// 목록 순서나 이름을 바꾸어도 권한을 유지하고 새 주소에는 기존 권한을 넘기지 않습니다.
		t.id = hex.EncodeToString(digest(t.URL)[:16])
		if ids[t.id] {
			return nil, errors.New("서버 주소가 중복되었습니다")
		}
		ids[t.id] = true
	}
	return targets, nil
}

func (a account) role(id string) string {
	if a.Owner {
		return "owner"
	}
	return a.Access[id]
}

func (s *web) validGrants(g grants) bool {
	for id, role := range g {
		if role != "viewer" && role != "operator" {
			return false
		}
		if s.targetFor(id) == nil {
			return false
		}
	}
	return g != nil
}

func (s *web) targetFor(id string) *target {
	for i := range s.targets {
		if s.targets[i].id == id {
			return &s.targets[i]
		}
	}
	return nil
}

var agentClient = &http.Client{
	Timeout:       150 * time.Second,
	CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
}
var containerID = regexp.MustCompile(`^[0-9a-f]{12,64}$`)

func (s *web) server(w http.ResponseWriter, r *http.Request, a account) {
	id := r.PathValue("server")
	t := s.targetFor(id)
	role := a.role(id)
	if t == nil || (role != "owner" && role != "viewer" && role != "operator") {
		fail(w, 403, "이 서버에 접근할 수 없습니다.")
		return
	}
	path := "/api/v1/system/snapshot"
	control := r.Method == http.MethodPost
	if control {
		if role != "owner" && role != "operator" {
			fail(w, 403, "조회자는 컨테이너를 제어할 수 없습니다.")
			return
		}
		container, action := r.PathValue("container"), r.PathValue("action")
		if !containerID.MatchString(container) || (action != "start" && action != "stop" && action != "restart") {
			fail(w, 400, "대상과 작업을 확인하세요.")
			return
		}
		path = "/api/v1/docker/containers/" + container + "/" + action
	}
	// 임의 프록시를 제공하지 않습니다. 허용한 경로만 새 요청으로 보내고 쿠키나 응답 헤더는 중계하지 않습니다.
	ctx := r.Context()
	if !control {
		var cancel func()
		ctx, cancel = context.WithTimeout(ctx, 8*time.Second)
		defer cancel()
	}
	req, err := http.NewRequestWithContext(ctx, r.Method, t.URL+path, nil)
	if err != nil {
		fail(w, 502, "에이전트 주소를 확인하세요.")
		return
	}
	req.Header.Set("Authorization", "Bearer "+t.token)
	res, err := agentClient.Do(req)
	if err != nil {
		fail(w, 502, "에이전트에 연결하지 못했습니다.")
		return
	}
	defer res.Body.Close()
	if res.StatusCode != 200 {
		if control && res.StatusCode == 403 {
			fail(w, 403, "에이전트에서 Docker 제어를 허용하지 않았습니다.")
			return
		}
		if control && res.StatusCode == 409 {
			fail(w, 409, "컨테이너 상태가 변경됐거나 작업이 진행 중입니다.")
			return
		}
		if res.StatusCode == 429 {
			fail(w, 429, "요청이 많습니다. 잠시 후 다시 시도하세요.")
			return
		}
		fail(w, 502, "에이전트가 요청을 처리하지 못했습니다.")
		return
	}
	if control {
		var result struct {
			OK bool `json:"ok"`
		}
		if err = json.NewDecoder(io.LimitReader(res.Body, 4096)).Decode(&result); err != nil || !result.OK {
			fail(w, 502, "작업 결과를 확인할 수 없습니다.")
			return
		}
		success(w)
		return
	}
	var m model.Snapshot
	if err = json.NewDecoder(io.LimitReader(res.Body, 8<<20)).Decode(&m); err != nil || m.CollectedAt.IsZero() {
		fail(w, 502, "측정값을 확인할 수 없습니다.")
		return
	}
	// 내부 오류 경로와 Docker 소켓 정보는 사용자에게 노출하지 않습니다.
	m.Docker.Error = nil
	m.Docker.ControlEnabled = m.Docker.ControlEnabled && role != "viewer"
	reply(w, m)
}
