package runner

import (
	"sync"
	"time"

	"home-server-monitor/agent/internal/model"
)

type State struct {
	mu       sync.RWMutex
	snapshot model.Snapshot
}

func NewState() *State {
	return &State{snapshot: model.EmptySnapshot(time.Now().UTC())}
}

func (s *State) Current() model.Snapshot {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.snapshot
}

func (s *State) UpdateSystem(system model.SystemMetrics, at time.Time) model.Snapshot {
	s.mu.Lock()
	s.snapshot.System = system
	s.snapshot.CollectedAt = at.UTC()
	current := s.snapshot
	s.mu.Unlock()
	return current
}

func (s *State) UpdateDocker(docker model.DockerMetrics, at time.Time) model.Snapshot {
	s.mu.Lock()
	s.snapshot.Docker = docker
	s.snapshot.CollectedAt = at.UTC()
	current := s.snapshot
	s.mu.Unlock()
	return current
}
