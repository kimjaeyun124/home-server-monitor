package dockerproxy

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"time"

	containertypes "github.com/moby/moby/api/types/container"
)

const maxDockerResponseBytes = 4 << 20

var (
	versionPath = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/(?:_ping|version)$`)
	listPath    = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/json$`)
	inspectPath = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/([a-fA-F0-9]{12,64})/json$`)
	statsPath   = regexp.MustCompile(`^(/v[0-9]+(?:\.[0-9]+)?)?/containers/([a-fA-F0-9]{12,64})/stats$`)
)

type Proxy struct {
	socketPath string
	client     *http.Client
}

func New(socketPath string) *Proxy {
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
	return &Proxy{socketPath: socketPath, client: &http.Client{Transport: transport, Timeout: 5 * time.Second}}
}

func (p *Proxy) ServeHTTP(writer http.ResponseWriter, request *http.Request) {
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
				filtered = append(filtered, safeSummary{ID: item.ID, Names: item.Names, Image: item.Image, State: item.State, Status: item.Status})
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
			if item.State == nil {
				return json.Marshal(safeInspect{ID: item.ID})
			}
			return json.Marshal(safeInspect{ID: item.ID, State: &safeState{Status: item.State.Status, StartedAt: item.State.StartedAt}})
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
	ID     string                        `json:"Id"`
	Names  []string                      `json:"Names"`
	Image  string                        `json:"Image"`
	State  containertypes.ContainerState `json:"State"`
	Status string                        `json:"Status"`
}

type safeInspect struct {
	ID    string     `json:"Id"`
	State *safeState `json:"State,omitempty"`
}

type safeState struct {
	Status    containertypes.ContainerState `json:"Status"`
	StartedAt string                        `json:"StartedAt"`
}

func writeError(writer http.ResponseWriter, status int, message string) {
	writer.Header().Set("Content-Type", "application/json")
	writer.WriteHeader(status)
	_, _ = fmt.Fprintf(writer, `{"message":%q}`, strings.TrimSpace(message))
}
