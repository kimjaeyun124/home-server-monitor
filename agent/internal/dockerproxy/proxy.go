package dockerproxy

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"time"

	containertypes "github.com/moby/moby/api/types/container"
)

const (
	maxDockerResponseBytes = 4 << 20
	// 컨테이너 종료는 유예 시간(최대 120초)을 기다릴 수 있어 읽기 요청보다 훨씬 긴 제한을 둡니다.
	controlTimeout    = 150 * time.Second
	maxStopTimeoutSec = 120
)

var (
	versionPath = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/(?:_ping|version)$`)
	listPath    = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/json$`)
	inspectPath = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/([a-fA-F0-9]{12,64})/json$`)
	statsPath   = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/([a-fA-F0-9]{12,64})/stats$`)
	// 제어는 이미 있는 컨테이너의 시작 · 종료 · 재시작만 허용합니다. 생성 · 삭제 · kill · exec · 이름 변경 등은 열지 않습니다.
	controlPath = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/([a-fA-F0-9]{12,64})/(start|stop|restart)$`)
	stopTimeout = regexp.MustCompile(`^[0-9]{1,3}$`)
)

type Proxy struct {
	socketPath     string
	client         *http.Client
	controlClient  *http.Client
	controlEnabled bool
}

// Option은 프록시의 선택 기능을 켭니다.
type Option func(*Proxy)

// WithContainerControl은 컨테이너 시작 · 종료 · 재시작(POST)을 허용합니다. 기본값은 읽기 전용입니다.
func WithContainerControl(enabled bool) Option {
	return func(p *Proxy) { p.controlEnabled = enabled }
}

func New(socketPath string, options ...Option) *Proxy {
	if strings.TrimSpace(socketPath) == "" {
		socketPath = "/var/run/docker.sock"
	}
	transport := &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return (&net.Dialer{Timeout: 2 * time.Second}).DialContext(ctx, "unix", socketPath)
		},
		MaxIdleConns:        4,
		MaxIdleConnsPerHost: 4,
		IdleConnTimeout:     30 * time.Second,
	}
	proxy := &Proxy{
		socketPath:    socketPath,
		client:        &http.Client{Transport: transport, Timeout: 5 * time.Second},
		controlClient: &http.Client{Transport: transport, Timeout: controlTimeout},
	}
	for _, option := range options {
		option(proxy)
	}
	return proxy
}

func (p *Proxy) ServeHTTP(writer http.ResponseWriter, request *http.Request) {
	if request.Method == http.MethodPost {
		p.serveControl(writer, request)
		return
	}
	if request.Method != http.MethodGet {
		writeError(writer, http.StatusForbidden, "only read-only Docker requests are allowed")
		return
	}
	path := request.URL.EscapedPath()
	if versionPath.MatchString(path) {
		if request.URL.RawQuery != "" {
			writeError(writer, http.StatusForbidden, "query parameters are not allowed")
			return
		}
		p.forward(writer, request, nil)
		return
	}
	if listPath.MatchString(path) {
		query := request.URL.Query()
		allValues := query["all"]
		if len(query) != 1 || len(allValues) != 1 || allValues[0] != "1" {
			writeError(writer, http.StatusForbidden, "only the all-containers query is allowed")
			return
		}
		p.forward(writer, request, func(body []byte) ([]byte, error) {
			var items []containertypes.Summary
			if err := json.Unmarshal(body, &items); err != nil {
				return nil, err
			}
			filtered := make([]safeSummary, 0, len(items))
			for _, item := range items {
				ports := item.Ports
				if ports == nil {
					ports = []containertypes.PortSummary{}
				}
				filtered = append(filtered, safeSummary{
					ID: item.ID, Names: item.Names, Image: item.Image, State: item.State, Status: item.Status,
					Ports: ports, HostConfig: safeSummaryHostConfig{NetworkMode: item.HostConfig.NetworkMode},
				})
			}
			return json.Marshal(filtered)
		})
		return
	}
	if inspectPath.MatchString(path) {
		if request.URL.RawQuery != "" {
			writeError(writer, http.StatusForbidden, "query parameters are not allowed")
			return
		}
		p.forward(writer, request, func(body []byte) ([]byte, error) {
			var item containertypes.InspectResponse
			if err := json.Unmarshal(body, &item); err != nil {
				return nil, err
			}
			safe := safeInspect{ID: item.ID, Created: item.Created, RestartCount: item.RestartCount}
			if item.State != nil {
				safe.State = &safeState{Status: item.State.Status, ExitCode: item.State.ExitCode, StartedAt: item.State.StartedAt, FinishedAt: item.State.FinishedAt}
				if item.State.Health != nil {
					// 상태 값만 전달하고 healthcheck 실행 로그(명령 출력)는 전달하지 않습니다.
					safe.State.Health = &safeHealth{Status: item.State.Health.Status}
				}
			}
			return json.Marshal(safe)
		})
		return
	}
	if statsPath.MatchString(path) {
		query := request.URL.Query()
		streamValues := query["stream"]
		oneShotValues := query["one-shot"]
		oneShot := len(query) == 2 && len(streamValues) == 1 && streamValues[0] == "false" && len(oneShotValues) == 1 && oneShotValues[0] == "true"
		previousSample := len(query) == 1 && len(streamValues) == 1 && streamValues[0] == "false"
		if !oneShot && !previousSample {
			writeError(writer, http.StatusForbidden, "only bounded container statistics requests are allowed")
			return
		}
		p.forward(writer, request, func(body []byte) ([]byte, error) {
			var stats containertypes.StatsResponse
			if err := json.Unmarshal(body, &stats); err != nil {
				return nil, err
			}
			return json.Marshal(stats)
		})
		return
	}
	writeError(writer, http.StatusForbidden, "Docker API endpoint is not enabled")
}

// serveControl은 컨테이너 시작 · 종료 · 재시작 요청만 Docker 엔진으로 넘깁니다.
func (p *Proxy) serveControl(writer http.ResponseWriter, request *http.Request) {
	if !p.controlEnabled {
		writeError(writer, http.StatusForbidden, "container control is disabled")
		return
	}
	match := controlPath.FindStringSubmatch(request.URL.EscapedPath())
	if match == nil {
		writeError(writer, http.StatusForbidden, "Docker API endpoint is not enabled")
		return
	}
	if request.ContentLength > 0 || !validControlQuery(match[3], request.URL.Query()) {
		writeError(writer, http.StatusForbidden, "request body and query parameters are not allowed")
		return
	}
	slog.Info("container control request", "action", match[3], "container", match[2][:12])
	p.forwardControl(writer, request)
}

// validControlQuery는 시작에는 쿼리를 허용하지 않고, 종료 · 재시작에는 유예 시간 `t`(초) 하나만 허용합니다.
func validControlQuery(action string, query url.Values) bool {
	if len(query) == 0 {
		return true
	}
	if action == "start" || len(query) != 1 {
		return false
	}
	values := query["t"]
	if len(values) != 1 || !stopTimeout.MatchString(values[0]) {
		return false
	}
	seconds, err := strconv.Atoi(values[0])
	return err == nil && seconds <= maxStopTimeoutSec
}

func (p *Proxy) forwardControl(writer http.ResponseWriter, incoming *http.Request) {
	request, err := http.NewRequestWithContext(incoming.Context(), http.MethodPost, "http://docker"+incoming.URL.RequestURI(), nil)
	if err != nil {
		writeError(writer, http.StatusBadRequest, "invalid Docker request")
		return
	}
	response, err := p.controlClient.Do(request)
	if err != nil {
		writeError(writer, http.StatusBadGateway, "Docker engine is unavailable")
		return
	}
	defer response.Body.Close()
	_, _ = io.Copy(io.Discard, io.LimitReader(response.Body, 64<<10))
	switch {
	case response.StatusCode >= 200 && response.StatusCode < 300, response.StatusCode == http.StatusNotModified:
		// 이미 원하는 상태(304)도 성공으로 전달합니다. 본문 없이 상태 코드만 넘깁니다.
		writer.WriteHeader(response.StatusCode)
	case response.StatusCode == http.StatusNotFound:
		writeError(writer, http.StatusNotFound, "container not found")
	case response.StatusCode == http.StatusConflict:
		writeError(writer, http.StatusConflict, "container state does not allow this action")
	default:
		status := response.StatusCode
		if status < 400 || status > 599 {
			status = http.StatusBadGateway
		}
		writeError(writer, status, "Docker engine rejected the request")
	}
}

func (p *Proxy) forward(writer http.ResponseWriter, incoming *http.Request, filter func([]byte) ([]byte, error)) {
	upstream, err := url.Parse("http://docker")
	if err != nil {
		writeError(writer, http.StatusInternalServerError, "proxy is not configured")
		return
	}
	request, err := http.NewRequestWithContext(incoming.Context(), http.MethodGet, upstream.String()+incoming.URL.RequestURI(), nil)
	if err != nil {
		writeError(writer, http.StatusBadRequest, "invalid Docker request")
		return
	}
	request.Header.Set("Accept", "application/json")
	response, err := p.client.Do(request)
	if err != nil {
		writeError(writer, http.StatusBadGateway, "Docker engine is unavailable")
		return
	}
	defer response.Body.Close()
	body, err := io.ReadAll(io.LimitReader(response.Body, maxDockerResponseBytes+1))
	if err != nil || len(body) > maxDockerResponseBytes {
		writeError(writer, http.StatusBadGateway, "Docker response is unavailable")
		return
	}
	if response.StatusCode < 200 || response.StatusCode >= 300 {
		writeError(writer, response.StatusCode, "Docker engine rejected the request")
		return
	}
	if filter != nil {
		body, err = filter(body)
		if err != nil {
			writeError(writer, http.StatusBadGateway, "Docker response could not be parsed")
			return
		}
	}
	contentType := response.Header.Get("Content-Type")
	if contentType == "" {
		contentType = "application/json"
	}
	writer.Header().Set("Content-Type", contentType)
	writer.WriteHeader(response.StatusCode)
	_, _ = writer.Write(body)
}

type safeSummary struct {
	ID         string                        `json:"Id"`
	Names      []string                      `json:"Names"`
	Image      string                        `json:"Image"`
	State      containertypes.ContainerState `json:"State"`
	Status     string                        `json:"Status"`
	Ports      []containertypes.PortSummary  `json:"Ports"`
	HostConfig safeSummaryHostConfig         `json:"HostConfig"`
}

// safeSummaryHostConfig는 목록 응답의 HostConfig 중 네트워크 방식만 남깁니다.
type safeSummaryHostConfig struct {
	NetworkMode string `json:"NetworkMode,omitempty"`
}

type safeInspect struct {
	ID           string     `json:"Id"`
	Created      string     `json:"Created,omitempty"`
	RestartCount int        `json:"RestartCount"`
	State        *safeState `json:"State,omitempty"`
}

type safeState struct {
	Status     containertypes.ContainerState `json:"Status"`
	ExitCode   int                           `json:"ExitCode"`
	StartedAt  string                        `json:"StartedAt"`
	FinishedAt string                        `json:"FinishedAt"`
	Health     *safeHealth                   `json:"Health,omitempty"`
}

type safeHealth struct {
	Status containertypes.HealthStatus `json:"Status"`
}

func writeError(writer http.ResponseWriter, status int, message string) {
	writer.Header().Set("Content-Type", "application/json")
	writer.WriteHeader(status)
	_, _ = fmt.Fprintf(writer, `{"message":%q}`, strings.TrimSpace(message))
}
