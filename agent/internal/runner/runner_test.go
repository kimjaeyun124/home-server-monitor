package runner

import (
	"testing"
	"time"

	"home-server-monitor/agent/internal/config"
)

func TestRefreshDockerCoalescesRequestsWithoutBlocking(t *testing.T) {
	runner := New(config.Config{}, NewState(), nil, nil, nil, nil)
	done := make(chan struct{})
	go func() {
		defer close(done)
		for index := 0; index < 5; index++ {
			runner.RefreshDocker()
		}
	}()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("RefreshDocker blocked while a refresh was already pending")
	}
	if pending := len(runner.dockerKick); pending != 1 {
		t.Fatalf("pending refresh requests = %d, want them merged into 1", pending)
	}
}
