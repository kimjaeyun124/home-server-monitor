package dockerproxy

import (
	"encoding/json"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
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
