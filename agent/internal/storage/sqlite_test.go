package storage

import (
	"context"
	"math"
	"path/filepath"
	"testing"
	"time"

	"home-server-monitor/agent/internal/model"
)

func TestHistoryAggregatesSystemAndContainerSamples(t *testing.T) {
	store, err := Open(filepath.Join(t.TempDir(), "metrics.sqlite3"))
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()

	base := time.Date(2026, 10, 11, 12, 0, 1, 0, time.UTC)
	first := sampleSnapshot(base, 50, 35, 20, 1024, 100, 200)
	second := sampleSnapshot(base.Add(4*time.Second), 60, 45, 40, 2048, 300, 400)
	for _, snapshot := range []model.Snapshot{first, second} {
		if err := store.Save(context.Background(), snapshot); err != nil {
			t.Fatal(err)
		}
	}

	history, err := store.History(context.Background(), "5m", base.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if len(history.Points) != 1 {
		t.Fatalf("system history points = %d, want 1", len(history.Points))
	}
	if history.Points[0].CPUPercent == nil || math.Abs(*history.Points[0].CPUPercent-55) > 0.001 {
		t.Fatalf("aggregated CPU = %v, want 55", history.Points[0].CPUPercent)
	}
	if history.Points[0].MemoryPercent == nil || math.Abs(*history.Points[0].MemoryPercent-40) > 0.001 {
		t.Fatalf("aggregated memory = %v, want 40", history.Points[0].MemoryPercent)
	}

	containerHistory, err := store.ContainerHistory(context.Background(), "container-id", "5m", base.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if len(containerHistory.Points) != 1 {
		t.Fatalf("container history points = %d, want 1", len(containerHistory.Points))
	}
	point := containerHistory.Points[0]
	if point.CPUPercent == nil || math.Abs(*point.CPUPercent-30) > 0.001 {
		t.Fatalf("aggregated container CPU = %v, want 30", point.CPUPercent)
	}
	if point.MemoryBytes == nil || *point.MemoryBytes != 1536 {
		t.Fatalf("aggregated container memory = %v, want 1536", point.MemoryBytes)
	}
	if point.NetworkReceivedBytes == nil || *point.NetworkReceivedBytes != 200 {
		t.Fatalf("aggregated network receive = %v, want 200", point.NetworkReceivedBytes)
	}
}

func TestHistoryRejectsUnsupportedRange(t *testing.T) {
	store, err := Open(filepath.Join(t.TempDir(), "metrics.sqlite3"))
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	if _, err := store.History(context.Background(), "30d", time.Now()); err == nil {
		t.Fatal("unsupported history range was accepted")
	}
}

func sampleSnapshot(at time.Time, cpu, memory, containerCPU float64, containerMemory, receive, send uint64) model.Snapshot {
	containerMemoryValue := containerMemory
	containerCPUValue := containerCPU
	receiveValue, sendValue := receive, send
	return model.Snapshot{
		CollectedAt: at,
		System: model.SystemMetrics{
			CPU:    model.CPUMetrics{UsagePercent: &cpu},
			Memory: model.MemoryMetrics{UsagePercent: &memory},
		},
		Docker: model.DockerMetrics{Containers: []model.ContainerMetrics{{
			ID:                   "container-id",
			CPUPercent:           &containerCPUValue,
			MemoryBytes:          &containerMemoryValue,
			NetworkReceivedBytes: &receiveValue,
			NetworkSentBytes:     &sendValue,
		}}},
	}
}
