package storage

import (
	"context"
	"database/sql"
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

func TestHistoryIncludesAveragedTemperature(t *testing.T) {
	store, err := Open(filepath.Join(t.TempDir(), "metrics.sqlite3"))
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()

	base := time.Date(2026, 10, 11, 12, 0, 1, 0, time.UTC)
	for index, celsius := range []float64{50, 60} {
		snapshot := sampleSnapshot(base.Add(time.Duration(index*4)*time.Second), 10, 20, 1, 1, 1, 1)
		value := celsius
		snapshot.System.CPU.TemperatureCelsius = &value
		if err := store.Save(context.Background(), snapshot); err != nil {
			t.Fatal(err)
		}
	}
	// 온도 센서가 없는 표본은 평균에 영향을 주지 않고, 표본이 모두 없으면 null입니다.
	missing := sampleSnapshot(base.Add(10*time.Minute), 10, 20, 1, 1, 1, 1)
	if err := store.Save(context.Background(), missing); err != nil {
		t.Fatal(err)
	}

	history, err := store.History(context.Background(), "1h", base.Add(11*time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if len(history.Points) != 2 {
		t.Fatalf("history points = %d, want 2", len(history.Points))
	}
	if history.Points[0].TemperatureCelsius == nil || math.Abs(*history.Points[0].TemperatureCelsius-55) > 0.001 {
		t.Fatalf("aggregated temperature = %v, want 55", history.Points[0].TemperatureCelsius)
	}
	if history.Points[1].TemperatureCelsius != nil {
		t.Fatalf("temperature without a sensor = %v, want nil", history.Points[1].TemperatureCelsius)
	}
}

func TestOpenMigratesDatabaseWithoutTemperatureColumn(t *testing.T) {
	path := filepath.Join(t.TempDir(), "legacy.sqlite3")
	legacy, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := legacy.Exec(`CREATE TABLE metric_samples (
		sampled_at TEXT PRIMARY KEY, cpu_percent REAL, memory_percent REAL,
		network_receive_bytes_per_second REAL, network_send_bytes_per_second REAL)`); err != nil {
		t.Fatal(err)
	}
	if _, err := legacy.Exec(`INSERT INTO metric_samples VALUES ('2026-10-11T12:00:01Z', 40, 50, 1, 2)`); err != nil {
		t.Fatal(err)
	}
	_ = legacy.Close()

	store, err := Open(path)
	if err != nil {
		t.Fatalf("legacy database could not be opened: %v", err)
	}
	defer store.Close()
	// 두 번째로 열어도 열 추가가 다시 실행되지 않아야 합니다.
	if err := ensureColumn(store.db, "metric_samples", "cpu_temperature_celsius", "REAL"); err != nil {
		t.Fatal(err)
	}
	history, err := store.History(context.Background(), "5m", time.Date(2026, 10, 11, 12, 1, 0, 0, time.UTC))
	if err != nil {
		t.Fatal(err)
	}
	if len(history.Points) != 1 || history.Points[0].CPUPercent == nil || *history.Points[0].CPUPercent != 40 {
		t.Fatalf("legacy sample was not preserved: %+v", history.Points)
	}
	if history.Points[0].TemperatureCelsius != nil {
		t.Fatalf("legacy sample temperature = %v, want nil", history.Points[0].TemperatureCelsius)
	}
}
