package runner

import (
	"context"
	"log/slog"
	"time"

	"home-server-monitor/agent/internal/api"
	"home-server-monitor/agent/internal/collector"
	"home-server-monitor/agent/internal/config"
	dockercollector "home-server-monitor/agent/internal/docker"
	"home-server-monitor/agent/internal/model"
	"home-server-monitor/agent/internal/storage"
)

type Runner struct {
	config config.Config
	state  *State
	system *collector.System
	docker *dockercollector.Collector
	store  *storage.Store
	hub    *api.Hub
	// dockerKick은 컨테이너를 시작·종료한 직후 정해진 주기를 기다리지 않고 Docker 정보를 다시 수집하게 합니다.
	dockerKick chan struct{}
}

func New(cfg config.Config, state *State, system *collector.System, docker *dockercollector.Collector, store *storage.Store, hub *api.Hub) *Runner {
	return &Runner{config: cfg, state: state, system: system, docker: docker, store: store, hub: hub, dockerKick: make(chan struct{}, 1)}
}

// RefreshDocker는 Docker 정보를 바로 다시 수집하도록 요청합니다. 이미 요청이 쌓여 있으면 합칩니다.
func (r *Runner) RefreshDocker() {
	if r.docker != nil {
		r.docker.Invalidate()
	}
	select {
	case r.dockerKick <- struct{}{}:
	default:
	}
}

func (r *Runner) Start(ctx context.Context) {
	go r.runSystem(ctx)
	go r.runDocker(ctx)
	go r.runHistory(ctx)
	go r.runRetention(ctx)
}

func (r *Runner) runSystem(ctx context.Context) {
	collect := func() {
		started := time.Now()
		collectionCtx, cancel := context.WithTimeout(ctx, 900*time.Millisecond)
		metrics := r.system.Collect(collectionCtx)
		cancel()
		snapshot := r.state.UpdateSystem(metrics, time.Now())
		r.hub.Publish(snapshot)
		if elapsed := time.Since(started); elapsed > r.config.SystemInterval {
			slog.Warn("system collection exceeded target interval", "elapsed", elapsed.Round(time.Millisecond))
		}
	}
	collect()
	ticker := time.NewTicker(r.config.SystemInterval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			collect()
		}
	}
}

func (r *Runner) runDocker(ctx context.Context) {
	collect := func() {
		started := time.Now()
		collectionCtx, cancel := context.WithTimeout(ctx, r.config.DockerInterval)
		var metrics model.DockerMetrics
		if r.docker == nil {
			message := "Docker SDK를 초기화하지 못했습니다."
			metrics = model.DockerMetrics{Available: false, Error: &message, Containers: []model.ContainerMetrics{}}
		} else {
			metrics = r.docker.Collect(collectionCtx, time.Now().UTC())
		}
		metrics.ControlEnabled = r.config.DockerControl && r.docker != nil
		cancel()
		snapshot := r.state.UpdateDocker(metrics, time.Now())
		r.hub.Publish(snapshot)
		if elapsed := time.Since(started); elapsed > r.config.DockerInterval {
			slog.Warn("Docker collection exceeded target interval", "elapsed", elapsed.Round(time.Millisecond))
		}
	}
	collect()
	ticker := time.NewTicker(r.config.DockerInterval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			collect()
		case <-r.dockerKick:
			collect()
		}
	}
}

func (r *Runner) runHistory(ctx context.Context) {
	store := func() {
		writeCtx, cancel := context.WithTimeout(ctx, 2*time.Second)
		defer cancel()
		if err := r.store.Save(writeCtx, r.state.Current()); err != nil {
			slog.Warn("history sample could not be stored", "error", err)
		}
	}
	writeCtx, cancel := context.WithTimeout(ctx, 2*time.Second)
	if err := r.store.Save(writeCtx, r.state.Current()); err != nil {
		slog.Warn("initial history sample could not be stored", "error", err)
	}
	cancel()
	ticker := time.NewTicker(r.config.HistoryInterval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			store()
		}
	}
}

func (r *Runner) runRetention(ctx context.Context) {
	prune := func() {
		pruneCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
		defer cancel()
		if err := r.store.Prune(pruneCtx, time.Now().Add(-r.config.Retention)); err != nil {
			slog.Warn("history retention cleanup failed", "error", err)
		}
	}
	prune()
	ticker := time.NewTicker(1 * time.Hour)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			prune()
		}
	}
}
