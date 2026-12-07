package config

import (
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

type Config struct {
	ListenAddress string
	TLSCertFile   string
	TLSKeyFile    string
	Token         string
	DatabasePath  string
	DockerHost    string
	// DockerControl이 true일 때만 컨테이너 시작 · 종료 · 재시작 요청을 받습니다(기본 꺼짐).
	DockerControl   bool
	SystemInterval  time.Duration
	DockerInterval  time.Duration
	HistoryInterval time.Duration
	Retention       time.Duration
	AllowedOrigins  []string
}

func Load() (Config, error) {
	baseDir := strings.TrimSpace(os.Getenv("HSM_DATA_DIR"))
	if baseDir == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return Config{}, fmt.Errorf("사용자 홈 디렉터리를 확인하지 못했습니다: %w", err)
		}
		baseDir = filepath.Join(home, ".local", "share", "home-server-monitor")
	}
	if err := os.MkdirAll(baseDir, 0o700); err != nil {
		return Config{}, fmt.Errorf("데이터 디렉터리를 만들지 못했습니다: %w", err)
	}

	token := strings.TrimSpace(os.Getenv("HSM_AUTH_TOKEN"))
	if len(token) < 32 || len(token) > 512 {
		return Config{}, fmt.Errorf("HSM_AUTH_TOKEN은 32~512자여야 합니다. `home-server-monitor-agent -generate-token`으로 생성하세요")
	}

	config := Config{
		ListenAddress:   envOr("HSM_LISTEN_ADDRESS", "127.0.0.1:8787"),
		TLSCertFile:     strings.TrimSpace(os.Getenv("HSM_TLS_CERT_FILE")),
		TLSKeyFile:      strings.TrimSpace(os.Getenv("HSM_TLS_KEY_FILE")),
		Token:           token,
		DatabasePath:    filepath.Join(baseDir, "metrics.sqlite3"),
		DockerHost:      envOr("HSM_DOCKER_HOST", "unix:///run/home-server-monitor-docker-proxy/docker.sock"),
		SystemInterval:  1 * time.Second,
		DockerInterval:  2 * time.Second,
		HistoryInterval: 10 * time.Second,
		Retention:       7 * 24 * time.Hour,
		AllowedOrigins:  defaultAllowedOrigins(),
	}
	var err error
	if (config.TLSCertFile == "") != (config.TLSKeyFile == "") {
		return Config{}, fmt.Errorf("HTTPS를 사용하려면 HSM_TLS_CERT_FILE과 HSM_TLS_KEY_FILE을 함께 설정하세요")
	}
	if raw := strings.TrimSpace(os.Getenv("HSM_DOCKER_CONTROL")); raw != "" {
		if config.DockerControl, err = strconv.ParseBool(raw); err != nil {
			return Config{}, fmt.Errorf("HSM_DOCKER_CONTROL은 true 또는 false여야 합니다")
		}
	}
	if config.SystemInterval, err = durationFromEnv("HSM_SYSTEM_INTERVAL", config.SystemInterval, 500*time.Millisecond, 30*time.Second); err != nil {
		return Config{}, err
	}
	if config.DockerInterval, err = durationFromEnv("HSM_DOCKER_INTERVAL", config.DockerInterval, 1*time.Second, 1*time.Minute); err != nil {
		return Config{}, err
	}
	if config.HistoryInterval, err = durationFromEnv("HSM_HISTORY_INTERVAL", config.HistoryInterval, 5*time.Second, 10*time.Minute); err != nil {
		return Config{}, err
	}
	if days := strings.TrimSpace(os.Getenv("HSM_RETENTION_DAYS")); days != "" {
		value, parseErr := strconv.Atoi(days)
		if parseErr != nil || value < 1 || value > 365 {
			return Config{}, fmt.Errorf("HSM_RETENTION_DAYS는 1~365 사이의 정수여야 합니다")
		}
		config.Retention = time.Duration(value) * 24 * time.Hour
	}
	if raw := strings.TrimSpace(os.Getenv("HSM_ALLOWED_ORIGINS")); raw != "" {
		config.AllowedOrigins = splitOrigins(raw)
	}
	if len(config.AllowedOrigins) == 0 {
		return Config{}, fmt.Errorf("허용된 앱 Origin이 하나 이상 필요합니다")
	}
	if _, _, err := net.SplitHostPort(config.ListenAddress); err != nil {
		return Config{}, fmt.Errorf("HSM_LISTEN_ADDRESS 형식이 올바르지 않습니다: %w", err)
	}
	return config, nil
}

func defaultAllowedOrigins() []string {
	return []string{"tauri://localhost", "http://tauri.localhost", "https://tauri.localhost", "http://localhost:1420"}
}

func splitOrigins(raw string) []string {
	values := strings.Split(raw, ",")
	result := make([]string, 0, len(values))
	for _, value := range values {
		origin := strings.TrimRight(strings.TrimSpace(value), "/")
		if origin != "" {
			result = append(result, origin)
		}
	}
	return result
}

func envOr(key, fallback string) string {
	if value := strings.TrimSpace(os.Getenv(key)); value != "" {
		return value
	}
	return fallback
}

func durationFromEnv(key string, fallback, minimum, maximum time.Duration) (time.Duration, error) {
	value := strings.TrimSpace(os.Getenv(key))
	if value == "" {
		return fallback, nil
	}
	parsed, err := time.ParseDuration(value)
	if err != nil || parsed < minimum || parsed > maximum {
		return 0, fmt.Errorf("%s는 %s~%s 범위의 시간 값이어야 합니다", key, minimum, maximum)
	}
	return parsed, nil
}
