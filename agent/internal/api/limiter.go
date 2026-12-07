package api

import (
	"sync"
	"time"
)

// actionLimiter는 컨테이너 제어 요청이 짧은 시간에 몰리는 것을 막는 고정 창 제한기입니다.
// 토큰이 유출되더라도 컨테이너를 연달아 흔들 수 없게 하는 안전장치입니다.
type actionLimiter struct {
	mu      sync.Mutex
	limit   int
	window  time.Duration
	started time.Time
	count   int
}

func newActionLimiter(limit int, window time.Duration) *actionLimiter {
	return &actionLimiter{limit: limit, window: window}
}

func (l *actionLimiter) allow(now time.Time) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.started.IsZero() || now.Sub(l.started) >= l.window {
		l.started = now
		l.count = 0
	}
	if l.count >= l.limit {
		return false
	}
	l.count++
	return true
}
