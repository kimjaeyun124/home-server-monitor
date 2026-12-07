package storage

import (
	"context"
	"database/sql"
	"fmt"
	"path/filepath"
	"time"

	"home-server-monitor/agent/internal/model"
	_ "modernc.org/sqlite"
)

type Store struct {
	db *sql.DB
}

func Open(path string) (*Store, error) {
	if err := filepath.IsAbs(path); !err {
		return nil, fmt.Errorf("SQLite 경로는 절대 경로여야 합니다")
	}
	db, err := sql.Open("sqlite", path)
	if err != nil {
		return nil, fmt.Errorf("SQLite를 열지 못했습니다: %w", err)
	}
	db.SetMaxOpenConns(1)
	db.SetMaxIdleConns(1)
	for _, statement := range []string{
		`PRAGMA journal_mode=WAL`,
		`PRAGMA synchronous=NORMAL`,
		`PRAGMA busy_timeout=5000`,
		`CREATE TABLE IF NOT EXISTS metric_samples (
			sampled_at TEXT PRIMARY KEY,
			cpu_percent REAL,
			memory_percent REAL,
			network_receive_bytes_per_second REAL,
			network_send_bytes_per_second REAL
		)`,
		`CREATE INDEX IF NOT EXISTS idx_metric_samples_sampled_at ON metric_samples(sampled_at)`,
		`CREATE TABLE IF NOT EXISTS container_samples (
			sampled_at TEXT NOT NULL,
			container_id TEXT NOT NULL,
			cpu_percent REAL,
			memory_bytes INTEGER,
			network_received_bytes INTEGER,
			network_sent_bytes INTEGER,
			block_read_bytes INTEGER,
			block_write_bytes INTEGER,
			PRIMARY KEY(sampled_at, container_id)
		)`,
		`CREATE INDEX IF NOT EXISTS idx_container_samples_lookup ON container_samples(container_id, sampled_at)`,
	} {
		if _, err := db.Exec(statement); err != nil {
			_ = db.Close()
			return nil, fmt.Errorf("SQLite 스키마를 준비하지 못했습니다: %w", err)
		}
	}
	// 온도 기록은 나중에 추가된 열이라 이전 버전에서 만든 DB에는 없을 수 있습니다.
	if err := ensureColumn(db, "metric_samples", "cpu_temperature_celsius", "REAL"); err != nil {
		_ = db.Close()
		return nil, err
	}
	return &Store{db: db}, nil
}

// ensureColumn은 열이 없을 때만 추가합니다. table과 column은 호출부의 상수만 넘깁니다.
func ensureColumn(db *sql.DB, table, column, definition string) error {
	rows, err := db.Query(`PRAGMA table_info(` + table + `)`)
	if err != nil {
		return fmt.Errorf("SQLite 열 정보를 읽지 못했습니다: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var id, notNull, primaryKey int
		var name, columnType string
		var defaultValue sql.NullString
		if err := rows.Scan(&id, &name, &columnType, &notNull, &defaultValue, &primaryKey); err != nil {
			return fmt.Errorf("SQLite 열 정보를 해석하지 못했습니다: %w", err)
		}
		if name == column {
			return nil
		}
	}
	if err := rows.Err(); err != nil {
		return fmt.Errorf("SQLite 열 정보를 읽지 못했습니다: %w", err)
	}
	if _, err := db.Exec(`ALTER TABLE ` + table + ` ADD COLUMN ` + column + ` ` + definition); err != nil {
		return fmt.Errorf("SQLite 열을 추가하지 못했습니다: %w", err)
	}
	return nil
}

func (s *Store) Close() error { return s.db.Close() }

func (s *Store) Save(ctx context.Context, snapshot model.Snapshot) error {
	var receive, send float64
	var receiveAvailable, sendAvailable bool
	for _, network := range snapshot.System.Networks {
		if network.ReceiveBytesPerSecond != nil {
			receive += *network.ReceiveBytesPerSecond
			receiveAvailable = true
		}
		if network.SendBytesPerSecond != nil {
			send += *network.SendBytesPerSecond
			sendAvailable = true
		}
	}
	var receiveValue, sendValue any
	if receiveAvailable {
		receiveValue = receive
	}
	if sendAvailable {
		sendValue = send
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("SQLite 기록 작업을 시작하지 못했습니다: %w", err)
	}
	defer tx.Rollback()
	_, err = tx.ExecContext(ctx, `INSERT OR REPLACE INTO metric_samples
		(sampled_at, cpu_percent, memory_percent, cpu_temperature_celsius, network_receive_bytes_per_second, network_send_bytes_per_second)
		VALUES (?, ?, ?, ?, ?, ?)`,
		snapshot.CollectedAt.UTC().Format(time.RFC3339Nano),
		optionalFloat(snapshot.System.CPU.UsagePercent),
		optionalFloat(snapshot.System.Memory.UsagePercent),
		optionalFloat(snapshot.System.CPU.TemperatureCelsius),
		receiveValue, sendValue,
	)
	if err != nil {
		return fmt.Errorf("모니터링 기록을 저장하지 못했습니다: %w", err)
	}
	for _, container := range snapshot.Docker.Containers {
		_, err = tx.ExecContext(ctx, `INSERT OR REPLACE INTO container_samples
			(sampled_at, container_id, cpu_percent, memory_bytes, network_received_bytes, network_sent_bytes, block_read_bytes, block_write_bytes)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
			snapshot.CollectedAt.UTC().Format(time.RFC3339Nano), container.ID,
			optionalFloat(container.CPUPercent), optionalUint(container.MemoryBytes), optionalUint(container.NetworkReceivedBytes),
			optionalUint(container.NetworkSentBytes), optionalUint(container.BlockReadBytes), optionalUint(container.BlockWriteBytes),
		)
		if err != nil {
			return fmt.Errorf("컨테이너 기록을 저장하지 못했습니다: %w", err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("SQLite 기록 작업을 완료하지 못했습니다: %w", err)
	}
	return nil
}

func (s *Store) History(ctx context.Context, rangeName string, now time.Time) (model.HistoryResponse, error) {
	duration, bucket, ok := historyRange(rangeName)
	if !ok {
		return model.HistoryResponse{}, fmt.Errorf("지원하지 않는 기록 범위입니다")
	}
	query := `SELECT
		strftime('%Y-%m-%dT%H:%M:%SZ', (CAST(strftime('%s', sampled_at) AS INTEGER) / ?) * ?, 'unixepoch'),
		AVG(cpu_percent), AVG(memory_percent), AVG(cpu_temperature_celsius),
		AVG(network_receive_bytes_per_second), AVG(network_send_bytes_per_second)
		FROM metric_samples WHERE sampled_at >= ?
		GROUP BY (CAST(strftime('%s', sampled_at) AS INTEGER) / ?) ORDER BY 1`
	rows, err := s.db.QueryContext(ctx, query, int64(bucket.Seconds()), int64(bucket.Seconds()), now.Add(-duration).UTC().Format(time.RFC3339Nano), int64(bucket.Seconds()))
	if err != nil {
		return model.HistoryResponse{}, fmt.Errorf("과거 기록을 조회하지 못했습니다: %w", err)
	}
	defer rows.Close()
	response := model.HistoryResponse{Points: make([]model.HistoryPoint, 0, int(duration.Seconds()/bucket.Seconds())+1)}
	for rows.Next() {
		var timestamp string
		var cpuPercent, memoryPercent, temperature, networkReceive, networkSend sql.NullFloat64
		if err := rows.Scan(&timestamp, &cpuPercent, &memoryPercent, &temperature, &networkReceive, &networkSend); err != nil {
			return model.HistoryResponse{}, fmt.Errorf("기록 행을 읽지 못했습니다: %w", err)
		}
		parsed, err := time.Parse(time.RFC3339, timestamp)
		if err != nil {
			return model.HistoryResponse{}, fmt.Errorf("기록 시각을 해석하지 못했습니다: %w", err)
		}
		response.Points = append(response.Points, model.HistoryPoint{
			Timestamp:                    parsed,
			CPUPercent:                   nullableFloat(cpuPercent),
			MemoryPercent:                nullableFloat(memoryPercent),
			TemperatureCelsius:           nullableFloat(temperature),
			NetworkReceiveBytesPerSecond: nullableFloat(networkReceive),
			NetworkSendBytesPerSecond:    nullableFloat(networkSend),
		})
	}
	if err := rows.Err(); err != nil {
		return model.HistoryResponse{}, fmt.Errorf("기록 조회를 완료하지 못했습니다: %w", err)
	}
	return response, nil
}

func (s *Store) Prune(ctx context.Context, olderThan time.Time) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("SQLite 정리 작업을 시작하지 못했습니다: %w", err)
	}
	defer tx.Rollback()
	cutoff := olderThan.UTC().Format(time.RFC3339Nano)
	if _, err := tx.ExecContext(ctx, `DELETE FROM metric_samples WHERE sampled_at < ?`, cutoff); err != nil {
		return fmt.Errorf("보존 기간이 지난 기록을 정리하지 못했습니다: %w", err)
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM container_samples WHERE sampled_at < ?`, cutoff); err != nil {
		return fmt.Errorf("보존 기간이 지난 컨테이너 기록을 정리하지 못했습니다: %w", err)
	}
	return tx.Commit()
}

func (s *Store) ContainerHistory(ctx context.Context, containerID, rangeName string, now time.Time) (model.ContainerHistoryResponse, error) {
	duration, bucket, ok := historyRange(rangeName)
	if !ok {
		return model.ContainerHistoryResponse{}, fmt.Errorf("지원하지 않는 기록 범위입니다")
	}
	seconds := int64(bucket.Seconds())
	query := `SELECT strftime('%Y-%m-%dT%H:%M:%SZ', (CAST(strftime('%s', sampled_at) AS INTEGER) / ?) * ?, 'unixepoch'),
		AVG(cpu_percent), AVG(memory_bytes), AVG(network_received_bytes), AVG(network_sent_bytes), AVG(block_read_bytes), AVG(block_write_bytes)
		FROM container_samples WHERE container_id = ? AND sampled_at >= ?
		GROUP BY (CAST(strftime('%s', sampled_at) AS INTEGER) / ?) ORDER BY 1`
	rows, err := s.db.QueryContext(ctx, query, seconds, seconds, containerID, now.Add(-duration).UTC().Format(time.RFC3339Nano), seconds)
	if err != nil {
		return model.ContainerHistoryResponse{}, fmt.Errorf("컨테이너 기록을 조회하지 못했습니다: %w", err)
	}
	defer rows.Close()
	response := model.ContainerHistoryResponse{Points: make([]model.ContainerHistoryPoint, 0, int(duration.Seconds()/bucket.Seconds())+1)}
	for rows.Next() {
		var timestamp string
		var cpuPercent, memoryBytes, networkReceived, networkSent, blockRead, blockWrite sql.NullFloat64
		if err := rows.Scan(&timestamp, &cpuPercent, &memoryBytes, &networkReceived, &networkSent, &blockRead, &blockWrite); err != nil {
			return model.ContainerHistoryResponse{}, fmt.Errorf("컨테이너 기록 행을 읽지 못했습니다: %w", err)
		}
		parsed, err := time.Parse(time.RFC3339, timestamp)
		if err != nil {
			return model.ContainerHistoryResponse{}, fmt.Errorf("컨테이너 기록 시각을 해석하지 못했습니다: %w", err)
		}
		response.Points = append(response.Points, model.ContainerHistoryPoint{
			Timestamp:            parsed,
			CPUPercent:           nullableFloat(cpuPercent),
			MemoryBytes:          nullableUint(memoryBytes),
			NetworkReceivedBytes: nullableUint(networkReceived),
			NetworkSentBytes:     nullableUint(networkSent),
			BlockReadBytes:       nullableUint(blockRead),
			BlockWriteBytes:      nullableUint(blockWrite),
		})
	}
	if err := rows.Err(); err != nil {
		return model.ContainerHistoryResponse{}, fmt.Errorf("컨테이너 기록 조회를 완료하지 못했습니다: %w", err)
	}
	return response, nil
}

func historyRange(value string) (time.Duration, time.Duration, bool) {
	switch value {
	case "5m":
		return 5 * time.Minute, 10 * time.Second, true
	case "15m":
		return 15 * time.Minute, 10 * time.Second, true
	case "1h":
		return time.Hour, 20 * time.Second, true
	case "6h":
		return 6 * time.Hour, 2 * time.Minute, true
	case "24h":
		return 24 * time.Hour, 8 * time.Minute, true
	case "7d":
		return 7 * 24 * time.Hour, 56 * time.Minute, true
	default:
		return 0, 0, false
	}
}

func optionalFloat(value *float64) any {
	if value == nil {
		return nil
	}
	return *value
}

func optionalUint(value *uint64) any {
	if value == nil {
		return nil
	}
	return *value
}

func nullableFloat(value sql.NullFloat64) *float64 {
	if !value.Valid {
		return nil
	}
	return &value.Float64
}

func nullableUint(value sql.NullFloat64) *uint64 {
	if !value.Valid || value.Float64 < 0 {
		return nil
	}
	converted := uint64(value.Float64)
	return &converted
}
