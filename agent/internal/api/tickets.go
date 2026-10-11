package api

import (
	"crypto/rand"
	"encoding/base64"
	"sync"
	"time"
)

type ticketStore struct {
	mu      sync.Mutex
	tickets map[string]time.Time
	max     int
}

func newTicketStore(max int) *ticketStore {
	return &ticketStore{tickets: make(map[string]time.Time), max: max}
}

func (s *ticketStore) issue(now time.Time) (string, bool) {
	raw := make([]byte, 32)
	if _, err := rand.Read(raw); err != nil {
		return "", false
	}
	ticket := base64.RawURLEncoding.EncodeToString(raw)
	s.mu.Lock()
	defer s.mu.Unlock()
	for value, expiresAt := range s.tickets {
		if !now.Before(expiresAt) {
			delete(s.tickets, value)
		}
	}
	if len(s.tickets) >= s.max {
		return "", false
	}
	s.tickets[ticket] = now.Add(30 * time.Second)
	return ticket, true
}

func (s *ticketStore) consume(ticket string, now time.Time) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	expiresAt, ok := s.tickets[ticket]
	delete(s.tickets, ticket)
	return ok && now.Before(expiresAt)
}
