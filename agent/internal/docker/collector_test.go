package docker

import (
	"context"
	"errors"
	"fmt"
	"net/netip"
	"testing"
	"time"

	cerrdefs "github.com/containerd/errdefs"
	containertypes "github.com/moby/moby/api/types/container"
	"home-server-monitor/agent/internal/model"
)

func TestParseDockerTimeIgnoresUnsetValues(t *testing.T) {
	for _, value := range []string{"", "0001-01-01T00:00:00Z", "not a time"} {
		if parsed := parseDockerTime(value); parsed != nil {
			t.Errorf("parseDockerTime(%q) = %v, want nil", value, parsed)
		}
	}
	parsed := parseDockerTime("2026-10-11T18:20:04.123456789Z")
	if parsed == nil || !parsed.Equal(time.Date(2026, 10, 11, 18, 20, 4, 123456789, time.UTC)) {
		t.Fatalf("parseDockerTime(valid) = %v", parsed)
	}
}

func TestParseInspectionCollectsDisplayDetails(t *testing.T) {
	detail := parseInspection(containertypes.InspectResponse{
		Created:      "2026-09-29T10:03:00Z",
		RestartCount: 3,
		State: &containertypes.State{
			Status:     containertypes.StateExited,
			ExitCode:   1,
			StartedAt:  "2026-10-11T18:20:04Z",
			FinishedAt: "2026-10-11T18:22:11Z",
			Health:     &containertypes.Health{Status: containertypes.Unhealthy},
		},
	})
	if detail.restartCount == nil || *detail.restartCount != 3 {
		t.Fatalf("restart count = %v, want 3", detail.restartCount)
	}
	if detail.exitCode == nil || *detail.exitCode != 1 {
		t.Fatalf("exit code = %v, want 1", detail.exitCode)
	}
	if detail.createdAt == nil || detail.startedAt == nil || detail.finishedAt == nil {
		t.Fatalf("timestamps were not parsed: %+v", detail)
	}
	if detail.health != "unhealthy" {
		t.Fatalf("health = %q, want unhealthy", detail.health)
	}
}

func TestParseInspectionWithoutStateStillReportsRestartCount(t *testing.T) {
	detail := parseInspection(containertypes.InspectResponse{RestartCount: 2})
	if detail.restartCount == nil || *detail.restartCount != 2 || detail.exitCode != nil || detail.startedAt != nil {
		t.Fatalf("unexpected detail: %+v", detail)
	}
}

func portSummary(t *testing.T, address string, privatePort, publicPort uint16, protocol string) containertypes.PortSummary {
	t.Helper()
	port := containertypes.PortSummary{PrivatePort: privatePort, PublicPort: publicPort, Type: protocol}
	if address != "" {
		parsed, err := netip.ParseAddr(address)
		if err != nil {
			t.Fatal(err)
		}
		port.IP = parsed
	}
	return port
}

func TestMapPortsMergesIPv4AndIPv6AndOrdersPublishedFirst(t *testing.T) {
	ports := mapPorts([]containertypes.PortSummary{
		portSummary(t, "", 9000, 0, "tcp"),
		portSummary(t, "::", 80, 8080, "tcp"),
		portSummary(t, "0.0.0.0", 80, 8080, "tcp"),
		portSummary(t, "0.0.0.0", 53, 53, "udp"),
		portSummary(t, "0.0.0.0", 53, 53, "tcp"),
		portSummary(t, "127.0.0.1", 5432, 15432, "tcp"),
	})
	want := []model.ContainerPort{
		{HostIP: "0.0.0.0", HostPort: 53, ContainerPort: 53, Protocol: "tcp"},
		{HostIP: "0.0.0.0", HostPort: 53, ContainerPort: 53, Protocol: "udp"},
		{HostIP: "0.0.0.0", HostPort: 8080, ContainerPort: 80, Protocol: "tcp"},
		{HostIP: "127.0.0.1", HostPort: 15432, ContainerPort: 5432, Protocol: "tcp"},
		{ContainerPort: 9000, Protocol: "tcp"},
	}
	if len(ports) != len(want) {
		t.Fatalf("ports = %+v, want %d entries", ports, len(want))
	}
	for index := range want {
		if ports[index] != want[index] {
			t.Errorf("ports[%d] = %+v, want %+v", index, ports[index], want[index])
		}
	}
}

func TestMapPortsKeepsDistinctBindAddresses(t *testing.T) {
	ports := mapPorts([]containertypes.PortSummary{
		portSummary(t, "127.0.0.1", 80, 8080, "tcp"),
		portSummary(t, "192.168.0.5", 80, 8080, "tcp"),
	})
	if len(ports) != 2 {
		t.Fatalf("ports = %+v, want both bind addresses to stay listed", ports)
	}
}

func TestMapPortsReturnsEmptySliceForHostNetworking(t *testing.T) {
	if ports := mapPorts(nil); ports == nil || len(ports) != 0 {
		t.Fatalf("ports = %#v, want a non-nil empty slice so JSON shows []", ports)
	}
}

func TestParseActionAcceptsOnlyStartStopRestart(t *testing.T) {
	for _, value := range []string{"start", "stop", "restart"} {
		if action, ok := ParseAction(value); !ok || string(action) != value {
			t.Errorf("ParseAction(%q) = %q, %v", value, action, ok)
		}
	}
	for _, value := range []string{"", "kill", "remove", "rm", "pause", "exec", "START", "stop;"} {
		if _, ok := ParseAction(value); ok {
			t.Errorf("ParseAction(%q) unexpectedly succeeded", value)
		}
	}
}

func TestClassifyMapsEngineErrors(t *testing.T) {
	tests := []struct {
		name string
		err  error
		want error
	}{
		{"not found", fmt.Errorf("No such container: %w", cerrdefs.ErrNotFound), ErrNotFound},
		{"conflict", fmt.Errorf("container is paused: %w", cerrdefs.ErrConflict), ErrConflict},
		{"proxy forbids", fmt.Errorf("denied: %w", cerrdefs.ErrPermissionDenied), ErrForbidden},
		{"deadline", context.DeadlineExceeded, ErrTimeout},
		{"other", errors.New("connection refused"), ErrUnavailable},
	}
	for _, test := range tests {
		if got := classify(test.err); !errors.Is(got, test.want) {
			t.Errorf("%s: classify = %v, want %v", test.name, got, test.want)
		}
	}
	if classify(nil) != nil {
		t.Error("classify(nil) should be nil")
	}
}

func TestControlWithoutDockerClientReportsUnavailable(t *testing.T) {
	var missing *Collector
	if err := missing.Control(context.Background(), "abc", ActionStop); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("Control on a missing collector = %v, want ErrUnavailable", err)
	}
	missing.Invalidate() // nil 수신자에서도 패닉하지 않아야 합니다.
}

func TestInvalidateForcesNextListRefresh(t *testing.T) {
	collector := &Collector{}
	collector.Invalidate()
	if !collector.forceRefresh.Swap(false) {
		t.Fatal("Invalidate did not mark the container list for refresh")
	}
}
