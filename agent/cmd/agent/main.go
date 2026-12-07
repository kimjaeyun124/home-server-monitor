package main

import (
	"context"
	"crypto/rand"
	"crypto/tls"
	"encoding/base64"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"home-server-monitor/agent/internal/api"
	"home-server-monitor/agent/internal/collector"
	"home-server-monitor/agent/internal/config"
	dockercollector "home-server-monitor/agent/internal/docker"
	"home-server-monitor/agent/internal/runner"
	"home-server-monitor/agent/internal/storage"
)

func main() {
	generateToken := flag.Bool("generate-token", false, "Generate a new API token and exit")
	flag.Parse()
	if *generateToken {
		if err := printToken(); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if err := run(); err != nil {
		slog.Error("agent stopped", "error", err)
		os.Exit(1)
	}
}

func run() error {
	cfg, err := config.Load()
	if err != nil {
		return err
	}
	store, err := storage.Open(cfg.DatabasePath)
	if err != nil {
		return err
	}
	defer store.Close()

	docker, dockerErr := dockercollector.New(cfg.DockerHost)
	if dockerErr != nil {
		slog.Warn("Docker monitoring is unavailable; system metrics will continue", "error", dockerErr)
	} else {
		defer docker.Close()
	}

	state := runner.NewState()
	hub := api.NewHub(32)
	collector := runner.New(cfg, state, collector.NewSystem(), docker, store, hub)
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	collector.Start(ctx)

	host, _, _ := net.SplitHostPort(cfg.ListenAddress)
	if cfg.TLSCertFile == "" && host != "localhost" && !strings.EqualFold(host, "127.0.0.1") && !strings.EqualFold(host, "::1") {
		slog.Warn("agent is serving plain HTTP beyond loopback; configure HTTPS or restrict access to a trusted reverse proxy", "address", cfg.ListenAddress)
	}
	apiServer := api.NewServer(cfg.Token, cfg.AllowedOrigins, state, store, hub)
	switch {
	case cfg.DockerControl && docker != nil:
		apiServer.WithDockerControl(docker, collector.RefreshDocker)
		slog.Warn("container control is enabled: clients that hold the API token can start, stop and restart containers")
	case cfg.DockerControl:
		slog.Warn("HSM_DOCKER_CONTROL is set but Docker is unavailable; container control stays disabled")
	}
	server := &http.Server{
		Addr:              cfg.ListenAddress,
		Handler:           apiServer.Handler(),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       60 * time.Second,
		MaxHeaderBytes:    16 << 10,
	}
	shutdownDone := make(chan struct{})
	go func() {
		defer close(shutdownDone)
		<-ctx.Done()
		shutdownCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		if err := server.Shutdown(shutdownCtx); err != nil {
			slog.Warn("graceful shutdown timed out", "error", err)
			_ = server.Close()
		}
	}()

	slog.Info("starting Home Server Monitor agent", "address", cfg.ListenAddress, "https", cfg.TLSCertFile != "", "systemInterval", cfg.SystemInterval, "dockerInterval", cfg.DockerInterval, "historyInterval", cfg.HistoryInterval, "retention", cfg.Retention, "dockerControl", cfg.DockerControl && docker != nil)
	if cfg.TLSCertFile != "" {
		server.TLSConfig = &tls.Config{MinVersion: tls.VersionTLS12}
		err = server.ListenAndServeTLS(cfg.TLSCertFile, cfg.TLSKeyFile)
	} else {
		err = server.ListenAndServe()
	}
	stop()
	<-shutdownDone
	if err != nil && !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}

func printToken() error {
	bytes := make([]byte, 32)
	if _, err := rand.Read(bytes); err != nil {
		return fmt.Errorf("토큰을 생성하지 못했습니다: %w", err)
	}
	fmt.Println(base64.RawURLEncoding.EncodeToString(bytes))
	return nil
}
