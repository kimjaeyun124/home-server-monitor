package dockerproxy

import (
	"encoding/json"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestProxyRejectsUnapprovedDockerRequests(t *testing.T) {
	proxy := New(filepath.Join(t.TempDir(), "missing-docker.sock"))
	requests := []struct {
		method string
		path   string
	}{
		{http.MethodPost, "/v1.56/containers/0123456789ab/start"},
		{http.MethodGet, "/v1.56/events"},
		{http.MethodGet, "/v1.56/containers/json?all=0"},
		{http.MethodGet, "/v1.56/containers/json?all=1&all=1"},
		{http.MethodGet, "/v1.56/containers/0123456789ab/stats?stream=true"},
	}
	for _, test := range requests {
		t.Run(test.method+" "+test.path, func(t *testing.T) {
			request := httptest.NewRequest(test.method, test.path, nil)
			response := httptest.NewRecorder()
			proxy.ServeHTTP(response, request)
			if response.Code != http.StatusForbidden {
				t.Fatalf("status = %d, want %d; body = %s", response.Code, http.StatusForbidden, response.Body.String())
			}
		})
	}
}

func TestContainerListResponseRemovesSensitiveFields(t *testing.T) {
	temporaryDirectory, err := os.MkdirTemp("/tmp", "hsm-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(temporaryDirectory) })
	socketPath := filepath.Join(temporaryDirectory, "docker.sock")
	listener, err := net.Listen("unix", socketPath)
	if err != nil {
		t.Fatal(err)
	}
	engine := &http.Server{Handler: http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.URL.Path != "/v1.56/containers/json" || request.URL.Query().Get("all") != "1" {
			http.Error(writer, "unexpected upstream request", http.StatusBadRequest)
			return
		}
		writer.Header().Set("Content-Type", "application/json")
		_, _ = writer.Write([]byte(`[{"Id":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","Names":["/web"],"Image":"nginx:latest","ImageID":"sha256:secret","Command":"secret","Created":123,"Labels":{"private":"value"},"State":"running","Status":"Up"}]`))
	})}
	go func() { _ = engine.Serve(listener) }()
	t.Cleanup(func() {
		_ = engine.Close()
	})

	request := httptest.NewRequest(http.MethodGet, "/v1.56/containers/json?all=1", nil)
	response := httptest.NewRecorder()
	New(socketPath).ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("proxy status = %d, body = %s", response.Code, response.Body.String())
	}
	var items []map[string]json.RawMessage
	if err := json.Unmarshal(response.Body.Bytes(), &items); err != nil {
		t.Fatalf("filtered response is invalid JSON: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("container count = %d, want 1", len(items))
	}
	for _, field := range []string{"Id", "Names", "Image", "State", "Status"} {
		if _, ok := items[0][field]; !ok {
			t.Errorf("safe response is missing %q", field)
		}
	}
	for _, field := range []string{"ImageID", "Command", "Created", "Labels"} {
		if _, ok := items[0][field]; ok {
			t.Errorf("sensitive response field %q was not removed", field)
		}
	}
}

func TestContainerInspectResponseKeepsOnlyDisplayFields(t *testing.T) {
	temporaryDirectory, err := os.MkdirTemp("/tmp", "hsm-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(temporaryDirectory) })
	socketPath := filepath.Join(temporaryDirectory, "docker.sock")
	listener, err := net.Listen("unix", socketPath)
	if err != nil {
		t.Fatal(err)
	}
	engine := &http.Server{Handler: http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		writer.Header().Set("Content-Type", "application/json")
		_, _ = writer.Write([]byte(`{"Id":"0123456789abcdef","Created":"2026-10-09T04:12:00.5Z","RestartCount":3,"Path":"/secret","Args":["--token=abc"],
			"State":{"Status":"exited","Running":false,"ExitCode":137,"Error":"boom","StartedAt":"2026-10-09T04:12:01Z","FinishedAt":"2026-10-11T18:20:04Z",
			"Health":{"Status":"unhealthy","FailingStreak":4,"Log":[{"Output":"password=hunter2"}]}},
			"Config":{"Env":["DB_PASSWORD=hunter2"]},"HostConfig":{"Binds":["/etc:/etc"]},"Mounts":[{"Source":"/etc"}]}`))
	})}
	go func() { _ = engine.Serve(listener) }()
	t.Cleanup(func() { _ = engine.Close() })

	request := httptest.NewRequest(http.MethodGet, "/v1.56/containers/0123456789ab/json", nil)
	response := httptest.NewRecorder()
	New(socketPath).ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("proxy status = %d, body = %s", response.Code, response.Body.String())
	}
	body := response.Body.String()
	for _, secret := range []string{"hunter2", "DB_PASSWORD", "--token", "/etc", "boom", "Config", "HostConfig", "Mounts"} {
		if strings.Contains(body, secret) {
			t.Errorf("inspect response leaked %q: %s", secret, body)
		}
	}
	var inspected struct {
		Created      string
		RestartCount int
		State        struct {
			Status     string
			ExitCode   int
			FinishedAt string
			Health     struct{ Status string }
		}
	}
	if err := json.Unmarshal(response.Body.Bytes(), &inspected); err != nil {
		t.Fatalf("filtered inspect response is invalid JSON: %v", err)
	}
	if inspected.RestartCount != 3 || inspected.State.ExitCode != 137 || inspected.State.Status != "exited" || inspected.State.Health.Status != "unhealthy" {
		t.Fatalf("display fields were not preserved: %+v", inspected)
	}
	if inspected.Created == "" || inspected.State.FinishedAt == "" {
		t.Fatalf("created/finished timestamps were dropped: %+v", inspected)
	}
}

// startFakeEngine은 Unix 소켓에서 Docker 엔진 흉내를 내는 서버를 띄우고 소켓 경로를 돌려줍니다.
func startFakeEngine(t *testing.T, handler http.HandlerFunc) string {
	t.Helper()
	directory, err := os.MkdirTemp("/tmp", "hsm-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(directory) })
	socketPath := filepath.Join(directory, "docker.sock")
	listener, err := net.Listen("unix", socketPath)
	if err != nil {
		t.Fatal(err)
	}
	engine := &http.Server{Handler: handler}
	go func() { _ = engine.Serve(listener) }()
	t.Cleanup(func() { _ = engine.Close() })
	return socketPath
}

const controlTestID = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

func TestControlRequestsAreRejectedUnlessEnabled(t *testing.T) {
	called := false
	socketPath := startFakeEngine(t, func(writer http.ResponseWriter, request *http.Request) {
		called = true
		writer.WriteHeader(http.StatusNoContent)
	})
	for _, action := range []string{"start", "stop", "restart"} {
		request := httptest.NewRequest(http.MethodPost, "/v1.56/containers/"+controlTestID+"/"+action, nil)
		response := httptest.NewRecorder()
		New(socketPath).ServeHTTP(response, request)
		if response.Code != http.StatusForbidden {
			t.Errorf("%s status = %d, want %d while control is disabled", action, response.Code, http.StatusForbidden)
		}
	}
	if called {
		t.Fatal("a disabled proxy forwarded a control request to the Docker engine")
	}
}

func TestEnabledProxyForwardsOnlyStartStopRestart(t *testing.T) {
	var received []string
	socketPath := startFakeEngine(t, func(writer http.ResponseWriter, request *http.Request) {
		received = append(received, request.Method+" "+request.URL.RequestURI())
		writer.WriteHeader(http.StatusNoContent)
	})
	proxy := New(socketPath, WithContainerControl(true))
	allowed := []string{
		"/v1.56/containers/" + controlTestID + "/start",
		"/v1.56/containers/" + controlTestID + "/stop",
		"/v1.56/containers/" + controlTestID + "/stop?t=30",
		"/v1.56/containers/0123456789ab/restart?t=0",
		"/containers/" + controlTestID + "/restart?t=120",
	}
	for _, path := range allowed {
		request := httptest.NewRequest(http.MethodPost, path, nil)
		response := httptest.NewRecorder()
		proxy.ServeHTTP(response, request)
		if response.Code != http.StatusNoContent {
			t.Errorf("POST %s status = %d, want %d; body = %s", path, response.Code, http.StatusNoContent, response.Body.String())
		}
	}
	if len(received) != len(allowed) {
		t.Fatalf("upstream received %d requests, want %d: %v", len(received), len(allowed), received)
	}
	if received[2] != "POST /v1.56/containers/"+controlTestID+"/stop?t=30" {
		t.Errorf("stop timeout was not forwarded as-is: %q", received[2])
	}

	received = nil
	denied := []struct{ method, path string }{
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/kill"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/pause"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/rename?name=x"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/exec"},
		{http.MethodPost, "/v1.56/containers/create"},
		{http.MethodPost, "/v1.56/containers/prune"},
		{http.MethodPost, "/v1.56/containers/short/start"},
		{http.MethodPost, "/v1.56/containers/my-web/stop"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/start?checkpoint=x"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/stop?t=121"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/stop?t=-1"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/stop?signal=SIGKILL"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/stop?t=5&signal=SIGKILL"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/stop?t=1&t=2"},
		{http.MethodPost, "/v1.56/containers/" + controlTestID + "/start/../json"},
		{http.MethodDelete, "/v1.56/containers/" + controlTestID},
		{http.MethodPut, "/v1.56/containers/" + controlTestID + "/stop"},
		{http.MethodPost, "/v1.56/images/create?fromImage=alpine"},
	}
	for _, test := range denied {
		request := httptest.NewRequest(test.method, test.path, nil)
		response := httptest.NewRecorder()
		proxy.ServeHTTP(response, request)
		if response.Code != http.StatusForbidden {
			t.Errorf("%s %s status = %d, want %d", test.method, test.path, response.Code, http.StatusForbidden)
		}
	}
	if len(received) != 0 {
		t.Fatalf("denied requests reached the Docker engine: %v", received)
	}
}

func TestControlRejectsRequestBodies(t *testing.T) {
	socketPath := startFakeEngine(t, func(writer http.ResponseWriter, _ *http.Request) { writer.WriteHeader(http.StatusNoContent) })
	request := httptest.NewRequest(http.MethodPost, "/v1.56/containers/"+controlTestID+"/start", strings.NewReader(`{"HostConfig":{"Privileged":true}}`))
	response := httptest.NewRecorder()
	New(socketPath, WithContainerControl(true)).ServeHTTP(response, request)
	if response.Code != http.StatusForbidden {
		t.Fatalf("status = %d, want %d for a request with a body", response.Code, http.StatusForbidden)
	}
}

func TestControlRelaysEngineOutcomes(t *testing.T) {
	tests := []struct {
		name     string
		upstream int
		want     int
	}{
		{"already in that state", http.StatusNotModified, http.StatusNotModified},
		{"success", http.StatusNoContent, http.StatusNoContent},
		{"no such container", http.StatusNotFound, http.StatusNotFound},
		{"conflicting state", http.StatusConflict, http.StatusConflict},
		{"engine error", http.StatusInternalServerError, http.StatusInternalServerError},
	}
	for _, test := range tests {
		t.Run(test.name, func(t *testing.T) {
			socketPath := startFakeEngine(t, func(writer http.ResponseWriter, _ *http.Request) {
				writer.WriteHeader(test.upstream)
				if test.upstream >= 400 {
					_, _ = writer.Write([]byte(`{"message":"secret engine detail"}`))
				}
			})
			request := httptest.NewRequest(http.MethodPost, "/v1.56/containers/"+controlTestID+"/stop", nil)
			response := httptest.NewRecorder()
			New(socketPath, WithContainerControl(true)).ServeHTTP(response, request)
			if response.Code != test.want {
				t.Fatalf("status = %d, want %d", response.Code, test.want)
			}
			if strings.Contains(response.Body.String(), "secret engine detail") {
				t.Fatalf("engine error text leaked to the client: %s", response.Body.String())
			}
		})
	}
}

func TestControlReportsUnavailableEngine(t *testing.T) {
	proxy := New(filepath.Join(t.TempDir(), "missing.sock"), WithContainerControl(true))
	request := httptest.NewRequest(http.MethodPost, "/v1.56/containers/"+controlTestID+"/start", nil)
	response := httptest.NewRecorder()
	proxy.ServeHTTP(response, request)
	if response.Code != http.StatusBadGateway {
		t.Fatalf("status = %d, want %d", response.Code, http.StatusBadGateway)
	}
}

func TestContainerListKeepsPortsAndNetworkModeOnly(t *testing.T) {
	socketPath := startFakeEngine(t, func(writer http.ResponseWriter, _ *http.Request) {
		writer.Header().Set("Content-Type", "application/json")
		_, _ = writer.Write([]byte(`[{"Id":"` + controlTestID + `","Names":["/flame"],"Image":"pawelmalak/flame","State":"running","Status":"Up",
			"Ports":[{"IP":"0.0.0.0","PrivatePort":5005,"PublicPort":5005,"Type":"tcp"},{"IP":"::","PrivatePort":5005,"PublicPort":5005,"Type":"tcp"},{"PrivatePort":9000,"Type":"tcp"}],
			"HostConfig":{"NetworkMode":"bridge","Annotations":{"secret":"value"}},
			"Labels":{"private":"value"},"Mounts":[{"Source":"/etc"}],"NetworkSettings":{"Networks":{"bridge":{"IPAddress":"172.17.0.2"}}}}]`))
	})
	request := httptest.NewRequest(http.MethodGet, "/v1.56/containers/json?all=1", nil)
	response := httptest.NewRecorder()
	New(socketPath).ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("status = %d, body = %s", response.Code, response.Body.String())
	}
	body := response.Body.String()
	for _, leaked := range []string{"secret", "private", "/etc", "172.17.0.2", "Labels", "Mounts", "NetworkSettings", "Annotations"} {
		if strings.Contains(body, leaked) {
			t.Errorf("list response leaked %q: %s", leaked, body)
		}
	}
	var items []struct {
		Ports []struct {
			IP          string
			PrivatePort int
			PublicPort  int
			Type        string
		}
		HostConfig struct{ NetworkMode string }
	}
	if err := json.Unmarshal(response.Body.Bytes(), &items); err != nil || len(items) != 1 {
		t.Fatalf("invalid list response: %v (%s)", err, body)
	}
	if len(items[0].Ports) != 3 || items[0].Ports[0].PublicPort != 5005 || items[0].Ports[2].PrivatePort != 9000 {
		t.Fatalf("ports were not preserved: %+v", items[0].Ports)
	}
	if items[0].HostConfig.NetworkMode != "bridge" {
		t.Fatalf("network mode = %q, want bridge", items[0].HostConfig.NetworkMode)
	}
}
