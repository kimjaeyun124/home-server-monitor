package api

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"home-server-monitor/agent/internal/model"
)

type testSnapshotReader struct {
	snapshot model.Snapshot
}

func (r testSnapshotReader) Current() model.Snapshot { return r.snapshot }

func TestHTTPAuthenticationAndOriginPolicy(t *testing.T) {
	snapshot := model.EmptySnapshot(time.Now().UTC())
	handler := NewServer("a-long-test-token-with-at-least-32-bytes", []string{"http://app.test"}, testSnapshotReader{snapshot}, nil, NewHub(2)).Handler()

	request := httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
	request.Header.Set("Origin", "http://app.test")
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusUnauthorized {
		t.Fatalf("missing token status = %d, want %d", response.Code, http.StatusUnauthorized)
	}
	if got := response.Header().Get("Access-Control-Allow-Origin"); got != "http://app.test" {
		t.Fatalf("allowed origin header = %q", got)
	}

	request = httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
	request.Header.Set("Origin", "http://app.test")
	request.Header.Set("Authorization", "Bearer a-long-test-token-with-at-least-32-bytes")
	response = httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("authenticated status = %d, want %d", response.Code, http.StatusOK)
	}
	var health map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &health); err != nil || health["status"] != "ok" {
		t.Fatalf("health response = %s, error = %v", response.Body.String(), err)
	}

	request = httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
	request.Header.Set("Origin", "https://untrusted.test")
	request.Header.Set("Authorization", "Bearer a-long-test-token-with-at-least-32-bytes")
	response = httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusForbidden {
		t.Fatalf("untrusted origin status = %d, want %d", response.Code, http.StatusForbidden)
	}

	request = httptest.NewRequest(http.MethodOptions, "/api/v1/health", nil)
	request.Header.Set("Origin", "http://app.test")
	request.Header.Set("Access-Control-Request-Method", http.MethodGet)
	response = httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusNoContent {
		t.Fatalf("allowed preflight status = %d, want %d", response.Code, http.StatusNoContent)
	}
}

func TestWebSocketTicketIsSingleUse(t *testing.T) {
	snapshot := model.EmptySnapshot(time.Now().UTC())
	apiServer := NewServer("a-long-test-token-with-at-least-32-bytes", []string{"http://app.test"}, testSnapshotReader{snapshot}, nil, NewHub(2))
	httpServer := httptest.NewServer(apiServer.Handler())
	defer httpServer.Close()

	ticket, ok := apiServer.tickets.issue(time.Now())
	if !ok {
		t.Fatal("ticket could not be issued")
	}
	endpoint := "ws" + strings.TrimPrefix(httpServer.URL, "http") + "/api/v1/stream?ticket=" + url.QueryEscape(ticket)
	headers := http.Header{"Origin": []string{"http://app.test"}}
	connection, response, err := websocket.DefaultDialer.Dial(endpoint, headers)
	if err != nil {
		if response != nil {
			t.Fatalf("websocket connection failed with status %d: %v", response.StatusCode, err)
		}
		t.Fatalf("websocket connection failed: %v", err)
	}
	defer connection.Close()

	var message struct {
		Type string `json:"type"`
	}
	if err := connection.ReadJSON(&message); err != nil {
		t.Fatalf("initial snapshot could not be read: %v", err)
	}
	if message.Type != "snapshot" {
		t.Fatalf("initial websocket message type = %q, want snapshot", message.Type)
	}
	_ = connection.Close()

	_, response, err = websocket.DefaultDialer.Dial(endpoint, headers)
	if err == nil {
		t.Fatal("a consumed ticket unexpectedly opened a second websocket")
	}
	if response == nil || response.StatusCode != http.StatusUnauthorized {
		t.Fatalf("reused ticket response = %#v, error = %v", response, err)
	}
}

func TestTicketExpiryAndCapacity(t *testing.T) {
	store := newTicketStore(1)
	now := time.Now()
	ticket, ok := store.issue(now)
	if !ok {
		t.Fatal("ticket could not be issued")
	}
	if _, ok := store.issue(now); ok {
		t.Fatal("ticket store exceeded its capacity")
	}
	if store.consume(ticket, now.Add(30*time.Second)) {
		t.Fatal("expired ticket was accepted")
	}
	if _, ok := store.issue(now.Add(31 * time.Second)); !ok {
		t.Fatal("expired tickets did not release capacity")
	}
}
