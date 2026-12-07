package api

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	dockercollector "home-server-monitor/agent/internal/docker"
	"home-server-monitor/agent/internal/model"
)

type testSnapshotReader struct {
	snapshot model.Snapshot
}

func (r testSnapshotReader) Current() model.Snapshot { return r.snapshot }

func TestHTTPAuthenticationAndOriginPolicy(t *testing.T) {
	snapshot := model.EmptySnapshot(time.Now().UTC())
	handler := NewServer("a-long-test-token-with-at-least-32-bytes", []string{"http://app.test"}, testSnapshotReader{snapshot}, nil, NewHub(2)).Handler()

	request := httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
	request.Header.Set("Origin", "http://app.test")
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusUnauthorized {
		t.Fatalf("missing token status = %d, want %d", response.Code, http.StatusUnauthorized)
	}
	if got := response.Header().Get("Access-Control-Allow-Origin"); got != "http://app.test" {
		t.Fatalf("allowed origin header = %q", got)
	}

	request = httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
	request.Header.Set("Origin", "http://app.test")
	request.Header.Set("Authorization", "Bearer a-long-test-token-with-at-least-32-bytes")
	response = httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("authenticated status = %d, want %d", response.Code, http.StatusOK)
	}
	var health map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &health); err != nil || health["status"] != "ok" {
		t.Fatalf("health response = %s, error = %v", response.Body.String(), err)
	}

	request = httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
	request.Header.Set("Origin", "https://untrusted.test")
	request.Header.Set("Authorization", "Bearer a-long-test-token-with-at-least-32-bytes")
	response = httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusForbidden {
		t.Fatalf("untrusted origin status = %d, want %d", response.Code, http.StatusForbidden)
	}

	request = httptest.NewRequest(http.MethodOptions, "/api/v1/health", nil)
	request.Header.Set("Origin", "http://app.test")
	request.Header.Set("Access-Control-Request-Method", http.MethodGet)
	response = httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusNoContent {
		t.Fatalf("allowed preflight status = %d, want %d", response.Code, http.StatusNoContent)
	}
}

func TestWebSocketTicketIsSingleUse(t *testing.T) {
	snapshot := model.EmptySnapshot(time.Now().UTC())
	apiServer := NewServer("a-long-test-token-with-at-least-32-bytes", []string{"http://app.test"}, testSnapshotReader{snapshot}, nil, NewHub(2))
	httpServer := httptest.NewServer(apiServer.Handler())
	defer httpServer.Close()

	ticket, ok := apiServer.tickets.issue(time.Now())
	if !ok {
		t.Fatal("ticket could not be issued")
	}
	endpoint := "ws" + strings.TrimPrefix(httpServer.URL, "http") + "/api/v1/stream?ticket=" + url.QueryEscape(ticket)
	headers := http.Header{"Origin": []string{"http://app.test"}}
	connection, response, err := websocket.DefaultDialer.Dial(endpoint, headers)
	if err != nil {
		if response != nil {
			t.Fatalf("websocket connection failed with status %d: %v", response.StatusCode, err)
		}
		t.Fatalf("websocket connection failed: %v", err)
	}
	defer connection.Close()

	var message struct {
		Type string `json:"type"`
	}
	if err := connection.ReadJSON(&message); err != nil {
		t.Fatalf("initial snapshot could not be read: %v", err)
	}
	if message.Type != "snapshot" {
		t.Fatalf("initial websocket message type = %q, want snapshot", message.Type)
	}
	_ = connection.Close()

	_, response, err = websocket.DefaultDialer.Dial(endpoint, headers)
	if err == nil {
		t.Fatal("a consumed ticket unexpectedly opened a second websocket")
	}
	if response == nil || response.StatusCode != http.StatusUnauthorized {
		t.Fatalf("reused ticket response = %#v, error = %v", response, err)
	}
}

func TestTicketExpiryAndCapacity(t *testing.T) {
	store := newTicketStore(1)
	now := time.Now()
	ticket, ok := store.issue(now)
	if !ok {
		t.Fatal("ticket could not be issued")
	}
	if _, ok := store.issue(now); ok {
		t.Fatal("ticket store exceeded its capacity")
	}
	if store.consume(ticket, now.Add(30*time.Second)) {
		t.Fatal("expired ticket was accepted")
	}
	if _, ok := store.issue(now.Add(31 * time.Second)); !ok {
		t.Fatal("expired tickets did not release capacity")
	}
}

// fakeController는 컨테이너 제어 호출을 기록하고, 정해 둔 오류를 돌려줍니다.
type fakeController struct {
	mu     sync.Mutex
	calls  []string
	err    error
	block  chan struct{}
	called chan struct{}
}

func (f *fakeController) Control(ctx context.Context, id string, action dockercollector.Action) error {
	f.mu.Lock()
	f.calls = append(f.calls, string(action)+" "+id)
	f.mu.Unlock()
	if f.called != nil {
		f.called <- struct{}{}
	}
	if f.block != nil {
		select {
		case <-f.block:
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	return f.err
}

func (f *fakeController) callList() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.calls...)
}

const (
	controlToken = "a-long-test-token-with-at-least-32-bytes"
	idWeb        = "aaaaaaaaaaaa1111111111111111111111111111111111111111111111111111"
	idDB         = "aaaaaaaaaaaa2222222222222222222222222222222222222222222222222222"
	idCache      = "bbbbbbbbbbbb3333333333333333333333333333333333333333333333333333"
)

func controlSnapshot() model.Snapshot {
	snapshot := model.EmptySnapshot(time.Now().UTC())
	snapshot.Docker = model.DockerMetrics{Available: true, ControlEnabled: true, Containers: []model.ContainerMetrics{
		{ID: idWeb, Name: "web", State: "running"},
		{ID: idDB, Name: "db", State: "exited"},
		{ID: idCache, Name: "cache", State: "running"},
	}}
	return snapshot
}

func controlRequest(handler http.Handler, path, token, origin string) *httptest.ResponseRecorder {
	request := httptest.NewRequest(http.MethodPost, path, nil)
	if token != "" {
		request.Header.Set("Authorization", "Bearer "+token)
	}
	if origin != "" {
		request.Header.Set("Origin", origin)
	}
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	return response
}

func TestContainerControlIsDisabledByDefault(t *testing.T) {
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2))
	response := controlRequest(server.Handler(), "/api/v1/docker/containers/"+idWeb+"/stop", controlToken, "http://app.test")
	if response.Code != http.StatusForbidden || !strings.Contains(response.Body.String(), "control-disabled") {
		t.Fatalf("status = %d body = %s, want 403 control-disabled", response.Code, response.Body.String())
	}
}

func TestContainerControlRequiresTokenAndAllowedOrigin(t *testing.T) {
	controller := &fakeController{}
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(controller, nil)
	handler := server.Handler()
	path := "/api/v1/docker/containers/" + idWeb + "/stop"
	if response := controlRequest(handler, path, "", "http://app.test"); response.Code != http.StatusUnauthorized {
		t.Errorf("missing token status = %d, want 401", response.Code)
	}
	if response := controlRequest(handler, path, "wrong-token-wrong-token-wrong-token-xx", "http://app.test"); response.Code != http.StatusUnauthorized {
		t.Errorf("wrong token status = %d, want 401", response.Code)
	}
	if response := controlRequest(handler, path, controlToken, "https://evil.test"); response.Code != http.StatusForbidden {
		t.Errorf("untrusted origin status = %d, want 403", response.Code)
	}
	if len(controller.callList()) != 0 {
		t.Fatalf("an unauthenticated request reached the controller: %v", controller.callList())
	}
}

func TestContainerControlPreflightAllowsPost(t *testing.T) {
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(&fakeController{}, nil)
	request := httptest.NewRequest(http.MethodOptions, "/api/v1/docker/containers/"+idWeb+"/stop", nil)
	request.Header.Set("Origin", "http://app.test")
	request.Header.Set("Access-Control-Request-Method", http.MethodPost)
	request.Header.Set("Access-Control-Request-Headers", "authorization")
	response := httptest.NewRecorder()
	server.Handler().ServeHTTP(response, request)
	if response.Code != http.StatusNoContent || !strings.Contains(response.Header().Get("Access-Control-Allow-Methods"), "POST") {
		t.Fatalf("preflight status = %d, methods = %q", response.Code, response.Header().Get("Access-Control-Allow-Methods"))
	}
}

func TestContainerControlValidatesTargetAndAction(t *testing.T) {
	controller := &fakeController{}
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(controller, nil)
	handler := server.Handler()
	tests := []struct {
		name string
		path string
		want int
	}{
		{"unknown action", "/api/v1/docker/containers/" + idWeb + "/kill", http.StatusNotFound},
		{"delete is not an action", "/api/v1/docker/containers/" + idWeb + "/remove", http.StatusNotFound},
		{"unknown container", "/api/v1/docker/containers/ffffffffffff/stop", http.StatusNotFound},
		{"id too short", "/api/v1/docker/containers/aaaaaaaa/stop", http.StatusNotFound},
		{"ambiguous prefix", "/api/v1/docker/containers/aaaaaaaaaaaa/stop", http.StatusNotFound},
		{"name instead of id", "/api/v1/docker/containers/web/stop", http.StatusNotFound},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			if response := controlRequest(handler, test.path, controlToken, "http://app.test"); response.Code != test.want {
				t.Fatalf("status = %d, want %d (%s)", response.Code, test.want, response.Body.String())
			}
		})
	}
	if len(controller.callList()) != 0 {
		t.Fatalf("invalid requests reached the controller: %v", controller.callList())
	}
}

func TestContainerControlRunsActionAndRequestsRefresh(t *testing.T) {
	controller := &fakeController{}
	refreshed := 0
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(controller, func() { refreshed++ })
	handler := server.Handler()
	for _, action := range []string{"start", "stop", "restart"} {
		response := controlRequest(handler, "/api/v1/docker/containers/"+idCache+"/"+action, controlToken, "http://app.test")
		if response.Code != http.StatusOK {
			t.Fatalf("%s status = %d body = %s", action, response.Code, response.Body.String())
		}
		var body struct {
			OK     bool   `json:"ok"`
			Action string `json:"action"`
			ID     string `json:"id"`
		}
		if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || !body.OK || body.Action != action || body.ID != idCache {
			t.Fatalf("%s response = %s (%v)", action, response.Body.String(), err)
		}
	}
	want := []string{"start " + idCache, "stop " + idCache, "restart " + idCache}
	if got := controller.callList(); strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("controller calls = %v, want %v", got, want)
	}
	if refreshed != 3 {
		t.Fatalf("refresh requests = %d, want 3", refreshed)
	}
	// 12자리 이상의 고유한 앞부분으로도 지정할 수 있습니다.
	if response := controlRequest(handler, "/api/v1/docker/containers/bbbbbbbbbbbb/stop", controlToken, "http://app.test"); response.Code != http.StatusOK {
		t.Fatalf("unique 12-character prefix status = %d", response.Code)
	}
}

func TestContainerControlMapsEngineErrors(t *testing.T) {
	tests := []struct {
		name string
		err  error
		want int
		code string
	}{
		{"not found", dockercollector.ErrNotFound, http.StatusNotFound, ""},
		{"conflict", dockercollector.ErrConflict, http.StatusConflict, "state-conflict"},
		{"proxy forbids", dockercollector.ErrForbidden, http.StatusForbidden, "proxy-forbidden"},
		{"timeout", dockercollector.ErrTimeout, http.StatusGatewayTimeout, "timeout"},
		{"engine down", fmt.Errorf("%w: connection refused", dockercollector.ErrUnavailable), http.StatusBadGateway, "docker-unavailable"},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			refreshed := false
			controller := &fakeController{err: test.err}
			server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(controller, func() { refreshed = true })
			response := controlRequest(server.Handler(), "/api/v1/docker/containers/"+idCache+"/stop", controlToken, "http://app.test")
			if response.Code != test.want || (test.code != "" && !strings.Contains(response.Body.String(), test.code)) {
				t.Fatalf("status = %d body = %s, want %d %s", response.Code, response.Body.String(), test.want, test.code)
			}
			if strings.Contains(response.Body.String(), "connection refused") {
				t.Fatalf("engine error text leaked: %s", response.Body.String())
			}
			if refreshed {
				t.Fatal("a failed action still requested a refresh")
			}
		})
	}
}

func TestContainerControlRejectsConcurrentActionsOnOneContainer(t *testing.T) {
	controller := &fakeController{block: make(chan struct{}), called: make(chan struct{}, 2)}
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(controller, nil)
	handler := server.Handler()
	first := make(chan int, 1)
	go func() {
		first <- controlRequest(handler, "/api/v1/docker/containers/"+idCache+"/stop", controlToken, "http://app.test").Code
	}()
	<-controller.called // 첫 요청이 컨트롤러 안에서 기다리는 중
	if response := controlRequest(handler, "/api/v1/docker/containers/"+idCache+"/start", controlToken, "http://app.test"); response.Code != http.StatusConflict {
		t.Fatalf("concurrent action status = %d, want 409", response.Code)
	}
	// 다른 컨테이너는 막지 않습니다.
	otherDone := make(chan int, 1)
	go func() {
		otherDone <- controlRequest(handler, "/api/v1/docker/containers/"+idWeb+"/stop", controlToken, "http://app.test").Code
	}()
	<-controller.called
	close(controller.block)
	if code := <-first; code != http.StatusOK {
		t.Fatalf("first action status = %d", code)
	}
	if code := <-otherDone; code != http.StatusOK {
		t.Fatalf("other container action status = %d", code)
	}
}

func TestContainerControlIsRateLimited(t *testing.T) {
	controller := &fakeController{}
	server := NewServer(controlToken, []string{"http://app.test"}, testSnapshotReader{controlSnapshot()}, nil, NewHub(2)).WithDockerControl(controller, nil)
	server.limiter = newActionLimiter(2, time.Minute)
	handler := server.Handler()
	for index := 0; index < 2; index++ {
		if response := controlRequest(handler, "/api/v1/docker/containers/"+idCache+"/start", controlToken, "http://app.test"); response.Code != http.StatusOK {
			t.Fatalf("request %d status = %d", index+1, response.Code)
		}
	}
	if response := controlRequest(handler, "/api/v1/docker/containers/"+idCache+"/start", controlToken, "http://app.test"); response.Code != http.StatusTooManyRequests {
		t.Fatalf("over-limit status = %d, want 429", response.Code)
	}
	if len(controller.callList()) != 2 {
		t.Fatalf("controller calls = %d, want 2", len(controller.callList()))
	}
}
