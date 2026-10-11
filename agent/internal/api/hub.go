package api

import (
	"errors"
	"sync"

	"home-server-monitor/agent/internal/model"
)

var ErrClientLimit = errors.New("WebSocket client limit reached")

type Hub struct {
	mu      sync.Mutex
	nextID  uint64
	clients map[uint64]chan model.Snapshot
	max     int
}

func NewHub(maxClients int) *Hub {
	return &Hub{clients: make(map[uint64]chan model.Snapshot), max: maxClients}
}

func (h *Hub) Subscribe() (<-chan model.Snapshot, func(), error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(h.clients) >= h.max {
		return nil, nil, ErrClientLimit
	}
	h.nextID++
	id := h.nextID
	channel := make(chan model.Snapshot, 1)
	h.clients[id] = channel
	return channel, func() {
		h.mu.Lock()
		delete(h.clients, id)
		h.mu.Unlock()
	}, nil
}

func (h *Hub) Publish(snapshot model.Snapshot) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, channel := range h.clients {
		select {
		case channel <- snapshot:
		default:
			select {
			case <-channel:
			default:
			}
			select {
			case channel <- snapshot:
			default:
			}
		}
	}
}
