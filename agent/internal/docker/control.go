package docker

import (
	"context"
	"errors"
	"fmt"

	cerrdefs "github.com/containerd/errdefs"
	"github.com/moby/moby/client"
)

// Action은 앱에서 요청할 수 있는 컨테이너 작업입니다. 삭제 · 생성 · exec 같은 작업은 지원하지 않습니다.
type Action string

const (
	ActionStart   Action = "start"
	ActionStop    Action = "stop"
	ActionRestart Action = "restart"
)

// ParseAction은 문자열을 지원하는 작업으로 바꿉니다.
func ParseAction(value string) (Action, bool) {
	switch Action(value) {
	case ActionStart, ActionStop, ActionRestart:
		return Action(value), true
	}
	return "", false
}

var (
	ErrNotFound    = errors.New("컨테이너를 찾을 수 없습니다")
	ErrConflict    = errors.New("현재 상태에서는 이 작업을 할 수 없습니다")
	ErrForbidden   = errors.New("Docker 프록시가 컨테이너 제어를 허용하지 않습니다")
	ErrTimeout     = errors.New("컨테이너 작업 시간이 초과되었습니다")
	ErrUnavailable = errors.New("Docker 엔진에 접근할 수 없습니다")
)

// Control은 이미 있는 컨테이너를 시작 · 종료 · 재시작합니다. 이미 원하는 상태여도 성공으로 봅니다(Docker가 304로 응답).
func (c *Collector) Control(ctx context.Context, id string, action Action) error {
	if c == nil || c.client == nil {
		return ErrUnavailable
	}
	var err error
	switch action {
	case ActionStart:
		_, err = c.client.ContainerStart(ctx, id, client.ContainerStartOptions{})
	case ActionStop:
		_, err = c.client.ContainerStop(ctx, id, client.ContainerStopOptions{})
	case ActionRestart:
		_, err = c.client.ContainerRestart(ctx, id, client.ContainerRestartOptions{})
	default:
		return fmt.Errorf("지원하지 않는 컨테이너 작업입니다: %q", action)
	}
	return classify(err)
}

// Invalidate는 다음 수집에서 컨테이너 목록을 곧바로 다시 읽도록 합니다.
func (c *Collector) Invalidate() {
	if c != nil {
		c.forceRefresh.Store(true)
	}
}

func classify(err error) error {
	switch {
	case err == nil:
		return nil
	case errors.Is(err, context.DeadlineExceeded):
		return ErrTimeout
	case cerrdefs.IsNotFound(err):
		return ErrNotFound
	case cerrdefs.IsConflict(err):
		return ErrConflict
	case cerrdefs.IsPermissionDenied(err):
		return ErrForbidden
	default:
		return fmt.Errorf("%w: %v", ErrUnavailable, err)
	}
}
