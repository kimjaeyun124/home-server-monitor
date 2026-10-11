package api

import (
	"crypto/subtle"
	"log/slog"
	"net/http"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/gorilla/websocket"
	"home-server-monitor/agent/internal/model"
	"home-server-monitor/agent/internal/storage"
)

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
}

func NewServer(token string, origins []string, snapshots SnapshotReader, store *storage.Store, hub *Hub) *Server {
	allowed := make(map[string]struct{}, len(origins))
	for _, origin := range origins {
		allowed[strings.TrimRight(origin, "/")] = struct{}{}
	}
	server := &Server{
		token: []byte(token), origins: allowed, snapshots: snapshots, store: store, hub: hub,
		tickets: newTicketStore(128),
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
			context.Header("Access-Control-Allow-Methods", "GET, OPTIONS")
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
