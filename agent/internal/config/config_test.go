package config

import (
	"strings"
	"testing"
)

const testToken = "a-long-test-token-with-at-least-32-bytes"

func TestTLSRequiresCertAndKeyTogether(t *testing.T) {
	for _, tt := range []struct {
		name, cert, key string
		valid           bool
	}{
		{"default HTTP", "", "", true},
		{"HTTPS", "cert.pem", "key.pem", true},
		{"missing key", "cert.pem", "", false},
		{"missing cert", "", "key.pem", false},
	} {
		t.Run(tt.name, func(t *testing.T) {
			t.Setenv("HSM_TLS_CERT_FILE", tt.cert)
			t.Setenv("HSM_TLS_KEY_FILE", tt.key)
			cfg, err := loadWith(t, "")
			if !tt.valid {
				if err == nil || !strings.Contains(err.Error(), "HSM_TLS") {
					t.Fatalf("incomplete TLS configuration: got %v", err)
				}
				return
			}
			if err != nil || cfg.TLSCertFile != tt.cert || cfg.TLSKeyFile != tt.key {
				t.Fatalf("expected certificate %q and key %q, got %q and %q (error %v)", tt.cert, tt.key, cfg.TLSCertFile, cfg.TLSKeyFile, err)
			}
		})
	}
}

func loadWith(t *testing.T, control string) (Config, error) {
	t.Helper()
	t.Setenv("HSM_DATA_DIR", t.TempDir())
	t.Setenv("HSM_AUTH_TOKEN", testToken)
	t.Setenv("HSM_DOCKER_CONTROL", control)
	return Load()
}

func TestDockerControlIsOffByDefault(t *testing.T) {
	cfg, err := loadWith(t, "")
	if err != nil {
		t.Fatal(err)
	}
	if cfg.DockerControl {
		t.Fatal("container control must stay off unless HSM_DOCKER_CONTROL is set")
	}
}

func TestDockerControlParsesBooleans(t *testing.T) {
	for value, want := range map[string]bool{"true": true, "1": true, "false": false, "0": false} {
		cfg, err := loadWith(t, value)
		if err != nil {
			t.Fatalf("HSM_DOCKER_CONTROL=%q: %v", value, err)
		}
		if cfg.DockerControl != want {
			t.Errorf("HSM_DOCKER_CONTROL=%q -> %v, want %v", value, cfg.DockerControl, want)
		}
	}
}

func TestDockerControlRejectsAmbiguousValues(t *testing.T) {
	for _, value := range []string{"yes", "enable", "maybe"} {
		if _, err := loadWith(t, value); err == nil || !strings.Contains(err.Error(), "HSM_DOCKER_CONTROL") {
			t.Errorf("HSM_DOCKER_CONTROL=%q error = %v, want a clear configuration error", value, err)
		}
	}
}
