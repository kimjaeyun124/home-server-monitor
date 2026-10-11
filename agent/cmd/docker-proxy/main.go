package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"home-server-monitor/agent/internal/dockerproxy"
)

func main() {
	if err := run(); err != nil {
		slog.Error("Docker proxy stopped", "error", err)
		os.Exit(1)
	}
}

func run() error {
	socketPath := strings.TrimSpace(os.Getenv("HSM_DOCKER_PROXY_SOCKET"))
	if socketPath == "" {
		socketPath = "/run/home-server-monitor-docker-proxy/docker.sock"
	}
	if !filepath.IsAbs(socketPath) {
		return fmt.Errorf("HSM_DOCKER_PROXY_SOCKET must be an absolute path")
	}
	if err := os.MkdirAll(filepath.Dir(socketPath), 0o750); err != nil {
		return fmt.Errorf("create Docker proxy socket directory: %w", err)
	}
	listener, err := net.Listen("unix", socketPath)
	if err != nil {
		return fmt.Errorf("listen on Docker proxy socket: %w", err)
	}
	defer listener.Close()
	if err := os.Chmod(socketPath, 0o660); err != nil {
		return fmt.Errorf("set Docker proxy socket permissions: %w", err)
	}
	if unixListener, ok := listener.(*net.UnixListener); ok {
		unixListener.SetUnlinkOnClose(true)
	}

	server := &http.Server{Handler: dockerproxy.New(os.Getenv("HSM_DOCKER_SOCKET")), ReadHeaderTimeout: 3 * time.Second, MaxHeaderBytes: 8 << 10}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	shutdownDone := make(chan struct{})
	go func() {
		defer close(shutdownDone)
		<-ctx.Done()
		shutdownCtx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		if err := server.Shutdown(shutdownCtx); err != nil {
			_ = server.Close()
		}
	}()
	slog.Info("read-only Docker API proxy started", "socket", socketPath)
	err = server.Serve(listener)
	stop()
	<-shutdownDone
	if err != nil && !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}
