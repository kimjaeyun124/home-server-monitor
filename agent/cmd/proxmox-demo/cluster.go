package main

import (
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"time"
)

type resources struct {
	Name   string `json:"name"`
	Cores  int    `json:"cores"`
	Memory int    `json:"memoryMiB"`
}
type container struct {
	Name    string `json:"name"`
	Image   string `json:"image"`
	Running bool   `json:"running"`
}

type guest struct {
	resources
	ID         int         `json:"id"`
	Node       string      `json:"node"`
	Kind       string      `json:"kind"`
	Running    bool        `json:"running"`
	Containers []container `json:"containers,omitempty"`
}
type copyRecord struct {
	resources
	ID      int       `json:"id"`
	GuestID int       `json:"guestId"`
	Kind    string    `json:"kind"`
	Label   string    `json:"label"`
	Created time.Time `json:"created"`
}
type task struct {
	Text string    `json:"text"`
	At   time.Time `json:"at"`
}
type cluster struct {
	Session        string                `json:"session"`
	Revision       uint64                `json:"revision"`
	Nodes          []string              `json:"nodes"`
	Infrastructure map[string]nodeConfig `json:"infrastructure"`
	Guests         []guest               `json:"guests"`
	Copies         []copyRecord          `json:"copies"`
	Tasks          []task                `json:"tasks"`
	nextID         int
	nextCopy       int
}
type command struct {
	Session   string      `json:"session"`
	Revision  uint64      `json:"revision"`
	Action    string      `json:"action"`
	Container string      `json:"container"`
	Settings  *nodeConfig `json:"settings"`
	GuestID   int         `json:"guestId"`
	CopyID    int         `json:"copyId"`
	Node      string      `json:"node"`
	Kind      string      `json:"kind"`
	Label     string      `json:"label"`
	resources
}

func newCluster() *cluster {
	var instance [16]byte
	rand.Read(instance[:])
	return &cluster{
		Session: hex.EncodeToString(instance[:]), Revision: 1, Nodes: []string{"pve-01", "pve-02"},
		Infrastructure: map[string]nodeConfig{
			"pve-01": defaultNode("192.168.10.11/24", 148),
			"pve-02": defaultNode("192.168.10.12/24", 96),
		},
		Guests: []guest{
			{ID: 101, Node: "pve-01", Kind: "VM", Running: true, resources: resources{"home-assistant", 2, 4096},
				Containers: []container{{"homeassistant", "ghcr.io/home-assistant/home-assistant:stable", true}, {"mosquitto", "eclipse-mosquitto:2", true}, {"node-red", "nodered/node-red:latest", false}}},
			{ID: 102, Node: "pve-02", Kind: "VM", Running: false, resources: resources{"ubuntu-services", 4, 8192},
				Containers: []container{{"nginx", "nginx:alpine", true}, {"postgres", "postgres:16", true}}},
			{ID: 103, Node: "pve-01", Kind: "LXC", Running: true, resources: resources{"media", 2, 2048}},
		},
		Copies: []copyRecord{}, Tasks: []task{}, nextID: 104, nextCopy: 1,
	}
}

var guestName = regexp.MustCompile(`^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$`)
var conflict = errors.New("다른 작업 또는 데모 서버 재실행으로 상태가 바뀌었습니다. 새로고침 후 다시 시도하세요.")

func (r resources) validate() error {
	if !guestName.MatchString(r.Name) {
		return errors.New("이름에는 영문 소문자, 숫자 및 중간의 하이픈을 사용하세요 (1–63자).")
	}
	if r.Cores < 1 || r.Cores > 32 || r.Memory < 128 || r.Memory > 65536 {
		return errors.New("vCPU는 1–32개, 메모리는 128–65536 MiB 범위로 입력하세요.")
	}
	return nil
}

func (c *cluster) addGuest(g guest) error {
	if len(c.Guests) >= 256 {
		return errors.New("이 데모에서 생성할 수 있는 게스트 수를 모두 사용했습니다.")
	}
	g.ID = c.nextID
	c.nextID++
	c.Guests = append(c.Guests, g)
	return nil
}

// The caller serializes validation and mutation so two windows cannot apply a stale confirmation.
func (c *cluster) apply(cmd command) error {
	if cmd.Session != c.Session || cmd.Revision != c.Revision {
		return conflict
	}
	var description string
	if cmd.Action == "node-config" {
		if err := c.configureNode(cmd); err != nil {
			return err
		}
		description = cmd.Node + " · 노드 설정 변경"
	} else if cmd.Action == "create" {
		if !slices.Contains(c.Nodes, cmd.Node) || (cmd.Kind != "VM" && cmd.Kind != "LXC") {
			return errors.New("노드와 게스트 유형을 확인하세요.")
		}
		if err := cmd.resources.validate(); err != nil {
			return err
		}
		id := c.nextID
		if err := c.addGuest(guest{resources: cmd.resources, Node: cmd.Node, Kind: cmd.Kind}); err != nil {
			return err
		}
		description = fmt.Sprintf("%s %d · %s 생성", cmd.Kind, id, cmd.Name)
	} else {
		index := slices.IndexFunc(c.Guests, func(g guest) bool { return g.ID == cmd.GuestID })
		if index < 0 {
			return errors.New("선택한 게스트가 없습니다.")
		}
		g := &c.Guests[index]
		prefix := fmt.Sprintf("%s %d · ", g.Kind, g.ID)
		detail, err := c.changeGuest(g, cmd)
		if err != nil {
			return err
		}
		description = prefix + detail
	}
	c.Revision++
	c.Tasks = append([]task{{Text: description, At: time.Now().UTC()}}, c.Tasks...)
	if len(c.Tasks) > 100 {
		c.Tasks = c.Tasks[:100]
	}
	return nil
}

func (c *cluster) changeGuest(g *guest, cmd command) (string, error) {
	switch cmd.Action {
	case "container-start", "container-stop", "container-restart":
		if !g.Running {
			return "", errors.New("게스트를 먼저 시작하세요.")
		}
		index := slices.IndexFunc(g.Containers, func(item container) bool { return item.Name == cmd.Container })
		if index < 0 {
			return "", errors.New("선택한 게스트에서 컨테이너를 찾을 수 없습니다.")
		}
		item := &g.Containers[index]
		if item.Running == (cmd.Action == "container-start") {
			return "", errors.New("현재 컨테이너 상태에서는 이 작업을 실행할 수 없습니다.")
		}
		item.Running = cmd.Action != "container-stop"
		label := map[string]string{"container-start": "시작", "container-stop": "중지", "container-restart": "재시작"}
		return "Docker " + item.Name + " " + label[cmd.Action], nil
	case "start", "stop", "restart":
		if cmd.Action == "start" && g.Running {
			return "", errors.New("이미 실행 중입니다.")
		}
		if cmd.Action != "start" && !g.Running {
			return "", errors.New("게스트가 정지 상태입니다.")
		}
		g.Running = cmd.Action != "stop"
		return map[string]string{"start": "시작", "stop": "중지", "restart": "재시작"}[cmd.Action], nil
	case "configure":
		if g.Running {
			return "", errors.New("게스트를 중지한 뒤 설정을 변경하세요.")
		}
		if err := cmd.resources.validate(); err != nil {
			return "", err
		}
		g.resources = cmd.resources
		return "설정 변경", nil
	case "snapshot", "backup":
		label := strings.TrimSpace(cmd.Label)
		if label == "" || len([]rune(label)) > 64 {
			return "", errors.New("기록 이름을 1–64자로 입력하세요.")
		}
		if len(c.Copies) >= 1024 {
			return "", errors.New("데모의 기록 한도에 도달했습니다.")
		}
		if slices.ContainsFunc(c.Copies, func(r copyRecord) bool { return r.GuestID == g.ID && r.Kind == cmd.Action && r.Label == label }) {
			return "", errors.New("같은 이름의 기록이 있습니다.")
		}
		c.Copies = append(c.Copies, copyRecord{resources: g.resources, ID: c.nextCopy, GuestID: g.ID, Kind: cmd.Action, Label: label, Created: time.Now().UTC()})
		c.nextCopy++
		if cmd.Action == "backup" {
			return "백업 · " + label, nil
		}
		return "스냅샷 · " + label, nil
	case "rollback", "restore":
		kind := "snapshot"
		if cmd.Action == "restore" {
			kind = "backup"
		}
		index := slices.IndexFunc(c.Copies, func(r copyRecord) bool { return r.GuestID == g.ID && r.ID == cmd.CopyID && r.Kind == kind })
		if index < 0 {
			return "", errors.New("이 게스트의 기록을 선택하세요.")
		}
		record := c.Copies[index]
		if cmd.Action == "rollback" {
			if g.Running {
				return "", errors.New("게스트를 중지한 뒤 스냅샷으로 되돌리세요.")
			}
			g.resources = record.resources
			return "스냅샷 복원 · " + record.Label, nil
		}
		restored := guest{resources: record.resources, Node: g.Node, Kind: g.Kind}
		id := c.nextID
		suffix := fmt.Sprintf("-restore-%d", id)
		restored.Name = strings.TrimRight(restored.Name[:min(len(restored.Name), 63-len(suffix))], "-") + suffix
		if err := c.addGuest(restored); err != nil {
			return "", err
		}
		return fmt.Sprintf("백업 복원 · %d번 게스트 생성", id), nil
	default:
		return "", errors.New("지원하지 않는 데모 작업입니다.")
	}
}
