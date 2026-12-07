package api

import (
	stdcontext "context"
	"crypto/subtle"
	"errors"
	"log/slog"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/gorilla/websocket"
	dockercollector "home-server-monitor/agent/internal/docker"
	"home-server-monitor/agent/internal/model"
	"home-server-monitor/agent/internal/storage"
)

// controlRequestTimeout은 컨테이너 종료 유예 시간(기본 10초, 컨테이너별 설정 가능)을 기다릴 수 있는 상한입니다.
const controlRequestTimeout = 140 * time.Second

// DockerController는 컨테이너 시작 · 종료 · 재시작을 실행합니다.
type DockerController interface {
	Control(ctx stdcontext.Context, id string, action dockercollector.Action) error
}

type SnapshotReader interface {
	Current() model.Snapshot
}

type Server struct {
	token     []byte
	origins   map[string]struct{}
	snapshots SnapshotReader
	store     *storage.Store
	hub       *Hub
	tickets   *ticketStore
	upgrader  websocket.Upgrader

	// docker가 nil이면 컨테이너 제어가 꺼진 것입니다. afterControl은 작업이 끝난 뒤 Docker 정보를 바로 다시 수집하게 합니다.
	docker       DockerController
	afterControl func()
	busy         sync.Map
	limiter      *actionLimiter
}

func NewServer(token string, origins []string, snapshots SnapshotReader, store *storage.Store, hub *Hub) *Server {
	allowed := make(map[string]struct{}, len(origins))
	for _, origin := range origins {
		allowed[strings.TrimRight(origin, "/")] = struct{}{}
	}
	server := &Server{
		token: []byte(token), origins: allowed, snapshots: snapshots, store: store, hub: hub,
		tickets: newTicketStore(128), limiter: newActionLimiter(30, time.Minute),
	}
	server.upgrader = websocket.Upgrader{
		ReadBufferSize:  2048,
		WriteBufferSize: 4096,
		CheckOrigin: func(request *http.Request) bool {
			_, ok := server.origins[strings.TrimRight(request.Header.Get("Origin"), "/")]
			return ok
		},
	}
	return server
}

// WithDockerControl은 컨테이너 시작 · 종료 · 재시작 API를 켭니다. 에이전트 설정(HSM_DOCKER_CONTROL)이 켜져 있을 때만 부릅니다.
func (s *Server) WithDockerControl(controller DockerController, afterControl func()) *Server {
	s.docker = controller
	s.afterControl = afterControl
	return s
}

func (s *Server) Handler() http.Handler {
	gin.SetMode(gin.ReleaseMode)
	router := gin.New()
	router.Use(s.securityHeaders(), s.cors(), s.recoverPanics())
	api := router.Group("/api/v1")
	api.GET("/stream", s.stream)
	authenticated := api.Group("")
	authenticated.Use(s.authenticate())
	authenticated.GET("/health", s.health)
	authenticated.GET("/system/snapshot", s.snapshot)
	authenticated.GET("/history", s.history)
	authenticated.GET("/auth/ws-ticket", s.issueTicket)
	authenticated.GET("/docker/containers", s.containers)
	authenticated.GET("/docker/containers/:id/history", s.containerHistory)
	authenticated.GET("/docker/containers/:id", s.container)
	authenticated.POST("/docker/containers/:id/:action", s.controlContainer)
	return router
}

func (s *Server) securityHeaders() gin.HandlerFunc {
	return func(context *gin.Context) {
		context.Header("X-Content-Type-Options", "nosniff")
		context.Header("Cache-Control", "no-store")
		context.Header("Referrer-Policy", "no-referrer")
		context.Next()
	}
}

func (s *Server) cors() gin.HandlerFunc {
	return func(context *gin.Context) {
		origin := strings.TrimRight(context.GetHeader("Origin"), "/")
		if origin != "" {
			if _, allowed := s.origins[origin]; !allowed {
				context.AbortWithStatusJSON(http.StatusForbidden, gin.H{"error": "origin is not allowed"})
				return
			}
			context.Header("Access-Control-Allow-Origin", origin)
			context.Header("Vary", "Origin")
			context.Header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
			context.Header("Access-Control-Allow-Headers", "Authorization, Content-Type")
			context.Header("Access-Control-Max-Age", "600")
		}
		if context.Request.Method == http.MethodOptions {
			context.AbortWithStatus(http.StatusNoContent)
			return
		}
		context.Next()
	}
}

func (s *Server) recoverPanics() gin.HandlerFunc {
	return func(context *gin.Context) {
		defer func() {
			if recover() != nil {
				slog.Error("API handler recovered from panic", "method", context.Request.Method, "path", context.Request.URL.Path)
				context.AbortWithStatusJSON(http.StatusInternalServerError, gin.H{"error": "internal server error"})
			}
		}()
		context.Next()
	}
}

func (s *Server) authenticate() gin.HandlerFunc {
	return func(context *gin.Context) {
		value := context.GetHeader("Authorization")
		if !strings.HasPrefix(value, "Bearer ") || subtle.ConstantTimeCompare([]byte(strings.TrimPrefix(value, "Bearer ")), s.token) != 1 {
			context.AbortWithStatusJSON(http.StatusUnauthorized, gin.H{"error": "unauthorized"})
			return
		}
		context.Next()
	}
}

func (s *Server) health(context *gin.Context) {
	snapshot := s.snapshots.Current()
	var hostname *string = snapshot.System.Hostname
	context.JSON(http.StatusOK, gin.H{"status": "ok", "hostname": hostname, "time": time.Now().UTC()})
}

func (s *Server) snapshot(context *gin.Context) {
	context.JSON(http.StatusOK, s.snapshots.Current())
}

func (s *Server) history(context *gin.Context) {
	name := context.DefaultQuery("range", "5m")
	history, err := s.store.History(context.Request.Context(), name, time.Now().UTC())
	if err != nil {
		context.JSON(http.StatusBadRequest, gin.H{"error": "history range is invalid or unavailable"})
		return
	}
	context.JSON(http.StatusOK, history)
}

func (s *Server) issueTicket(context *gin.Context) {
	ticket, ok := s.tickets.issue(time.Now())
	if !ok {
		context.JSON(http.StatusServiceUnavailable, gin.H{"error": "ticket service is temporarily unavailable"})
		return
	}
	context.JSON(http.StatusOK, gin.H{"ticket": ticket, "expiresInSeconds": 30})
}

func (s *Server) stream(context *gin.Context) {
	if !s.tickets.consume(context.Query("ticket"), time.Now()) {
		context.AbortWithStatusJSON(http.StatusUnauthorized, gin.H{"error": "websocket ticket is invalid or expired"})
		return
	}
	connection, err := s.upgrader.Upgrade(context.Writer, context.Request, nil)
	if err != nil {
		return
	}
	defer connection.Close()
	updates, unsubscribe, err := s.hub.Subscribe()
	if err != nil {
		_ = connection.WriteControl(websocket.CloseMessage, websocket.FormatCloseMessage(websocket.CloseTryAgainLater, "too many clients"), time.Now().Add(time.Second))
		return
	}
	defer unsubscribe()
	connection.SetReadLimit(1024)
	_ = connection.SetReadDeadline(time.Now().Add(45 * time.Second))
	connection.SetPongHandler(func(string) error {
		return connection.SetReadDeadline(time.Now().Add(45 * time.Second))
	})
	closed := make(chan struct{})
	go func() {
		defer close(closed)
		for {
			if _, _, err := connection.ReadMessage(); err != nil {
				return
			}
		}
	}()

	if err := connection.WriteJSON(gin.H{"type": "snapshot", "data": s.snapshots.Current()}); err != nil {
		return
	}
	ping := time.NewTicker(20 * time.Second)
	defer ping.Stop()
	for {
		select {
		case <-closed:
			return
		case snapshot := <-updates:
			_ = connection.SetWriteDeadline(time.Now().Add(5 * time.Second))
			if err := connection.WriteJSON(gin.H{"type": "snapshot", "data": snapshot}); err != nil {
				return
			}
		case <-ping.C:
			if err := connection.WriteControl(websocket.PingMessage, nil, time.Now().Add(5*time.Second)); err != nil {
				return
			}
		}
	}
}

func (s *Server) containers(context *gin.Context) {
	context.JSON(http.StatusOK, s.snapshots.Current().Docker)
}

func (s *Server) container(context *gin.Context) {
	id := context.Param("id")
	for _, item := range s.snapshots.Current().Docker.Containers {
		if item.ID == id || strings.HasPrefix(item.ID, id) {
			context.JSON(http.StatusOK, item)
			return
		}
	}
	context.JSON(http.StatusNotFound, gin.H{"error": "container not found"})
}

func (s *Server) containerHistory(context *gin.Context) {
	id := context.Param("id")
	if !validContainerID(id, s.snapshots.Current().Docker.Containers) {
		context.JSON(http.StatusNotFound, gin.H{"error": "container not found"})
		return
	}
	history, err := s.store.ContainerHistory(context.Request.Context(), id, context.DefaultQuery("range", "5m"), time.Now().UTC())
	if err != nil {
		context.JSON(http.StatusBadRequest, gin.H{"error": "container history range is invalid or unavailable"})
		return
	}
	context.JSON(http.StatusOK, history)
}

// controlContainer는 컨테이너를 시작 · 종료 · 재시작합니다. 현재 스냅샷에 있는 컨테이너만 대상으로 합니다.
func (s *Server) controlContainer(context *gin.Context) {
	action, ok := dockercollector.ParseAction(context.Param("action"))
	if !ok {
		context.JSON(http.StatusNotFound, gin.H{"error": "unsupported container action"})
		return
	}
	if s.docker == nil {
		context.JSON(http.StatusForbidden, gin.H{"error": "container control is disabled on this agent", "code": "control-disabled"})
		return
	}
	container, found := resolveContainer(context.Param("id"), s.snapshots.Current().Docker.Containers)
	if !found {
		context.JSON(http.StatusNotFound, gin.H{"error": "container not found"})
		return
	}
	if !s.limiter.allow(time.Now()) {
		context.JSON(http.StatusTooManyRequests, gin.H{"error": "too many container actions; wait a moment", "code": "rate-limited"})
		return
	}
	if _, running := s.busy.LoadOrStore(container.ID, struct{}{}); running {
		context.JSON(http.StatusConflict, gin.H{"error": "another action is already running for this container", "code": "busy"})
		return
	}
	defer s.busy.Delete(container.ID)

	requestContext, cancel := stdcontext.WithTimeout(context.Request.Context(), controlRequestTimeout)
	defer cancel()
	err := s.docker.Control(requestContext, container.ID, action)
	switch {
	case err == nil:
	case errors.Is(err, dockercollector.ErrNotFound):
		context.JSON(http.StatusNotFound, gin.H{"error": "container not found"})
		return
	case errors.Is(err, dockercollector.ErrConflict):
		context.JSON(http.StatusConflict, gin.H{"error": "container state does not allow this action", "code": "state-conflict"})
		return
	case errors.Is(err, dockercollector.ErrForbidden):
		context.JSON(http.StatusForbidden, gin.H{"error": "the Docker proxy does not allow container control", "code": "proxy-forbidden"})
		return
	case errors.Is(err, dockercollector.ErrTimeout):
		context.JSON(http.StatusGatewayTimeout, gin.H{"error": "container action timed out", "code": "timeout"})
		return
	default:
		slog.Warn("container action failed", "action", action, "container", container.Name, "error", err)
		context.JSON(http.StatusBadGateway, gin.H{"error": "Docker engine could not complete the action", "code": "docker-unavailable"})
		return
	}
	slog.Info("container action", "action", action, "container", container.Name, "id", container.ID[:12])
	if s.afterControl != nil {
		s.afterControl()
	}
	context.JSON(http.StatusOK, gin.H{"ok": true, "action": action, "id": container.ID})
}

// resolveContainer는 ID 앞 12자리 이상이 정확히 한 컨테이너와 맞을 때만 그 컨테이너를 돌려줍니다.
func resolveContainer(id string, items []model.ContainerMetrics) (model.ContainerMetrics, bool) {
	if len(id) < 12 {
		return model.ContainerMetrics{}, false
	}
	var match model.ContainerMetrics
	count := 0
	for _, item := range items {
		if item.ID == id || strings.HasPrefix(item.ID, id) {
			match = item
			count++
		}
	}
	return match, count == 1
}

func validContainerID(id string, items []model.ContainerMetrics) bool {
	if id == "" {
		return false
	}
	for _, item := range items {
		if item.ID == id || strings.HasPrefix(item.ID, id) {
			return true
		}
	}
	return false
}
