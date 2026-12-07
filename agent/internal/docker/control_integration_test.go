package docker

import (
	"context"
	"errors"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"testing"
	"time"

	"home-server-monitor/agent/internal/dockerproxy"
)

const integrationID = "fda7d9041e7f0123456789abcdef0123456789abcdef0123456789abcdef0123"

var engineRoute = regexp.MustCompile(`^/v[0-9.]+/containers/(json|[a-f0-9]+/(json|stats|start|stop|restart))$`)

// fakeEngine은 Docker 엔진의 필요한 부분만 흉내 내고, 받은 요청을 기록합니다.
type fakeEngine struct {
	mu       sync.Mutex
	requests []string
}

func (e *fakeEngine) record(request *http.Request) {
	e.mu.Lock()
	defer e.mu.Unlock()
	e.requests = append(e.requests, request.Method+" "+request.URL.RequestURI())
}

func (e *fakeEngine) log() []string {
	e.mu.Lock()
	defer e.mu.Unlock()
	return append([]string(nil), e.requests...)
}

func (e *fakeEngine) ServeHTTP(writer http.ResponseWriter, request *http.Request) {
	e.record(request)
	match := engineRoute.FindStringSubmatch(request.URL.Path)
	if match == nil {
		http.NotFound(writer, request)
		return
	}
	writer.Header().Set("Content-Type", "application/json")
	switch {
	case request.Method == http.MethodPost:
		writer.WriteHeader(http.StatusNoContent)
	case match[1] == "json":
		_, _ = writer.Write([]byte(`[{"Id":"` + integrationID + `","Names":["/flame"],"Image":"pawelmalak/flame:latest","State":"running","Status":"Up 1 hour",
			"Ports":[{"IP":"0.0.0.0","PrivatePort":5005,"PublicPort":5005,"Type":"tcp"},{"IP":"::","PrivatePort":5005,"PublicPort":5005,"Type":"tcp"}],
			"HostConfig":{"NetworkMode":"bridge"}}]`))
	case strings.HasSuffix(match[1], "/json"):
		_, _ = writer.Write([]byte(`{"Id":"` + integrationID + `","Created":"2026-10-12T08:42:00Z","RestartCount":0,"State":{"Status":"running","ExitCode":0,"StartedAt":"2026-10-12T08:42:01Z","FinishedAt":"0001-01-01T00:00:00Z"}}`))
	default:
		_, _ = writer.Write([]byte(`{"read":"2026-10-12T09:00:00Z","cpu_stats":{"cpu_usage":{"total_usage":200},"system_cpu_usage":2000,"online_cpus":2},"precpu_stats":{"cpu_usage":{"total_usage":100},"system_cpu_usage":1000},"memory_stats":{"usage":1048576,"limit":2097152}}`))
	}
}

func serveOnUnixSocket(t *testing.T, handler http.Handler) string {
	t.Helper()
	directory, err := os.MkdirTemp("/tmp", "hsm-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(directory) })
	path := filepath.Join(directory, "s.sock")
	listener, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	server := &http.Server{Handler: handler}
	go func() { _ = server.Serve(listener) }()
	t.Cleanup(func() { _ = server.Close() })
	return path
}

// 실제 Docker SDK가 보내는 요청이 프록시의 허용 목록을 통과해 엔진까지 가는지 확인합니다.
func TestCollectorThroughProxyReadsPortsAndControlsContainers(t *testing.T) {
	engine := &fakeEngine{}
	enginePath := serveOnUnixSocket(t, engine)
	proxyPath := serveOnUnixSocket(t, dockerproxy.New(enginePath, dockerproxy.WithContainerControl(true)))

	collector, err := New("unix://" + proxyPath)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = collector.Close() })

	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	metrics := collector.Collect(ctx, time.Now().UTC())
	if !metrics.Available || len(metrics.Containers) != 1 {
		t.Fatalf("collect through the proxy failed: %+v (error %v)", metrics, metrics.Error)
	}
	container := metrics.Containers[0]
	if len(container.Ports) != 1 || container.Ports[0].HostPort != 5005 || container.Ports[0].ContainerPort != 5005 || container.Ports[0].HostIP != "0.0.0.0" {
		t.Fatalf("ports were not read through the proxy: %+v", container.Ports)
	}
	if container.NetworkMode != "bridge" {
		t.Fatalf("network mode = %q, want bridge", container.NetworkMode)
	}

	for _, action := range []Action{ActionStop, ActionStart, ActionRestart} {
		if err := collector.Control(ctx, integrationID, action); err != nil {
			t.Fatalf("%s through the proxy failed: %v", action, err)
		}
	}
	var posts []string
	for _, line := range engine.log() {
		if strings.HasPrefix(line, "POST ") {
			posts = append(posts, line)
		}
	}
	if len(posts) != 3 {
		t.Fatalf("engine received %d control requests, want 3: %v", len(posts), posts)
	}
	for index, action := range []string{"stop", "start", "restart"} {
		if !strings.HasSuffix(posts[index], "/containers/"+integrationID+"/"+action) {
			t.Errorf("control request %d = %q, want a %s of the container", index, posts[index], action)
		}
	}
}

func TestControlThroughReadOnlyProxyIsForbidden(t *testing.T) {
	engine := &fakeEngine{}
	enginePath := serveOnUnixSocket(t, engine)
	proxyPath := serveOnUnixSocket(t, dockerproxy.New(enginePath))
	collector, err := New("unix://" + proxyPath)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = collector.Close() })
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := collector.Control(ctx, integrationID, ActionStop); !errors.Is(err, ErrForbidden) {
		t.Fatalf("Control through a read-only proxy = %v, want ErrForbidden", err)
	}
	for _, line := range engine.log() {
		if strings.HasPrefix(line, "POST ") {
			t.Fatalf("a read-only proxy forwarded %q to the engine", line)
		}
	}
}
