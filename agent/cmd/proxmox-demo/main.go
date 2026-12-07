// proxmox-demo runs a disposable, loopback-only guest inventory for the desktop app.
// It has no Proxmox, SSH, Docker, credential or disk-image integration.
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"mime"
	"net"
	"net/http"
	"sync"
	"time"
)

const address = "127.0.0.1:18787"
const endpoint = "/demo/v1/proxmox"

type demoAPI struct {
	mu    sync.Mutex
	state *cluster
}

func (api *demoAPI) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	if r.Host != address || r.URL.Path != endpoint {
		http.NotFound(w, r)
		return
	}
	origin := r.Header.Get("Origin")
	switch origin {
	case "tauri://localhost", "http://tauri.localhost", "https://tauri.localhost", "http://localhost:1420":
		w.Header().Set("Access-Control-Allow-Origin", origin)
		w.Header().Set("Vary", "Origin")
	case "":
		// Local CLI clients can inspect the demo without a browser Origin.
	default:
		http.Error(w, "허용되지 않은 출처입니다.", http.StatusForbidden)
		return
	}
	switch r.Method {
	case http.MethodOptions:
		w.Header().Set("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
		w.Header().Set("Access-Control-Allow-Headers", "Content-Type")
		w.WriteHeader(http.StatusNoContent)
		return
	case http.MethodGet, http.MethodPost:
	default:
		w.Header().Set("Allow", "GET, POST, OPTIONS")
		http.Error(w, "지원하지 않는 요청입니다.", http.StatusMethodNotAllowed)
		return
	}
	var cmd command
	if r.Method == http.MethodPost {
		contentType, _, _ := mime.ParseMediaType(r.Header.Get("Content-Type"))
		if contentType != "application/json" {
			http.Error(w, "JSON 요청이 필요합니다.", http.StatusUnsupportedMediaType)
			return
		}
		decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8<<10))
		decoder.DisallowUnknownFields()
		if err := decoder.Decode(&cmd); err != nil {
			http.Error(w, "요청 형식이 올바르지 않습니다.", http.StatusBadRequest)
			return
		}
		if err := decoder.Decode(new(any)); err != io.EOF {
			http.Error(w, "요청에는 한 작업만 넣어 주세요.", http.StatusBadRequest)
			return
		}
	}

	api.mu.Lock()
	if r.Method == http.MethodPost {
		if err := api.state.apply(cmd); err != nil {
			api.mu.Unlock()
			status := http.StatusBadRequest
			if errors.Is(err, conflict) {
				status = http.StatusConflict
			}
			http.Error(w, err.Error(), status)
			return
		}
	}
	// Copy the response before releasing the lock; socket writes must not block other users.
	data, err := json.Marshal(api.state)
	api.mu.Unlock()
	if err != nil {
		http.Error(w, "데모 상태를 읽지 못했습니다.", 500)
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	_, _ = w.Write(data)
}

func main() {
	listener, err := net.Listen("tcp4", address)
	if err != nil {
		log.Fatalf("%s에서 데모를 시작할 수 없습니다. 이미 실행 중인 데모 창이 있는지 확인하세요: %v", address, err)
	}
	fmt.Printf("Proxmox 데모 서버가 준비되었습니다 (%s).\nHome Server Monitor의 사이드바에서 ‘Proxmox 데모’를 선택하세요.\n종료하려면 Control+C를 누르세요. 예시 데이터는 다음 실행 때 초기화됩니다.\n", address)
	server := http.Server{Handler: &demoAPI{state: newCluster()}, ReadHeaderTimeout: 3 * time.Second, ReadTimeout: 5 * time.Second, WriteTimeout: 10 * time.Second, IdleTimeout: 30 * time.Second, MaxHeaderBytes: 16 << 10}
	if err = server.Serve(listener); err != nil && !errors.Is(err, http.ErrServerClosed) {
		log.Fatal(err)
	}
}
