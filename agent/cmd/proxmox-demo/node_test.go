package main

import (
	"errors"
	"testing"
)

func TestDemoNodeSettings(t *testing.T) {
	c := newCluster()
	before := c.Infrastructure["pve-01"]
	other := c.Infrastructure["pve-02"]
	next := before
	next.Bridge, next.Address = "vmbr1", "192.168.10.21/24"
	next.Firewall, next.InputPolicy = false, "REJECT"
	next.Storage, next.CapacityGiB, next.UsedGiB = "fast-ssd", 1024, 0
	cmd := command{Session: c.Session, Revision: c.Revision, Node: "pve-01", Action: "node-config", Settings: &next}
	if err := c.apply(cmd); err != nil {
		t.Fatal(err)
	}
	want := next
	want.UsedGiB = before.UsedGiB
	if c.Infrastructure["pve-01"] != want || c.Infrastructure["pve-02"] != other || len(c.Tasks) != 1 {
		t.Fatal("수정한 노드 외의 상태가 변경됐거나 사용량을 덮어썼습니다")
	}
	if !errors.Is(c.apply(cmd), conflict) {
		t.Fatal("지난 버전으로 수정할 수 없습니다")
	}
}

func TestInvalidDemoSettingsKeepOriginalState(t *testing.T) {
	for _, test := range []struct {
		name   string
		change func(*nodeConfig)
	}{
		{"bridge", func(s *nodeConfig) { s.Bridge = "vmbr-x" }},
		{"duplicate", func(s *nodeConfig) { s.Address = "192.168.10.12/24" }},
		{"network", func(s *nodeConfig) { s.Address = "192.168.10.0/24" }},
		{"broadcast", func(s *nodeConfig) { s.Gateway = "192.168.10.255" }},
		{"gateway", func(s *nodeConfig) { s.Gateway = "192.168.15.1" }},
		{"policy", func(s *nodeConfig) { s.InputPolicy = "UNKNOWN" }},
		{"storage", func(s *nodeConfig) { s.Storage = "../data" }},
		{"capacity", func(s *nodeConfig) { s.UsedGiB = 0; s.CapacityGiB = 10 }},
	} {
		t.Run(test.name, func(t *testing.T) {
			c := newCluster()
			before := c.Infrastructure["pve-01"]
			next := before
			test.change(&next)
			cmd := command{Session: c.Session, Revision: c.Revision, Node: "pve-01", Action: "node-config", Settings: &next}
			if err := c.apply(cmd); err == nil || c.Revision != cmd.Revision || c.Infrastructure[cmd.Node] != before || len(c.Tasks) > 0 {
				t.Fatal("잘못된 입력은 상태 및 작업 기록을 바꾸면 안 됩니다")
			}
		})
	}
}

func TestGuestDockerLifecycle(t *testing.T) {
	c := newCluster()
	apply := func(id int, action, name string, allowed bool) {
		t.Helper()
		revision := c.Revision
		err := c.apply(command{Session: c.Session, Revision: revision, Action: action, GuestID: id, Container: name})
		if (err == nil) != allowed || (c.Revision != revision) != allowed {
			t.Fatalf("%s, %s: %v", name, action, err)
		}
	}
	apply(101, "container-stop", "nginx", false)
	apply(102, "container-stop", "nginx", false)
	apply(101, "container-stop", "homeassistant", true)
	if c.Guests[0].Containers[0].Running || !c.Guests[0].Running || !c.Guests[0].Containers[1].Running {
		t.Fatal("선택한 컨테이너만 정지해야 합니다")
	}
	apply(101, "container-restart", "homeassistant", false)
	apply(101, "container-start", "homeassistant", true)
	apply(101, "container-restart", "homeassistant", true)
	apply(101, "stop", "", true)
	apply(101, "container-stop", "homeassistant", false)
	if len(c.Tasks) != 4 {
		t.Fatal("성공한 작업만 기록해야 합니다")
	}
}
