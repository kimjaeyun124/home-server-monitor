package main

import (
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
)

func TestSnapshotRollbackAndBackupClone(t *testing.T) {
	c := newCluster()
	apply := func(cmd command) {
		t.Helper()
		cmd.Session, cmd.Revision = c.Session, c.Revision
		if err := c.apply(cmd); err != nil {
			t.Fatal(err)
		}
	}
	original := resources{Name: "lab", Cores: 2, Memory: 1024}
	apply(command{Action: "create", Kind: "LXC", Node: "pve-02", resources: original})
	id := c.Guests[3].ID
	apply(command{Action: "snapshot", GuestID: id, Label: "original"})
	apply(command{Action: "backup", GuestID: id, Label: "original"})
	apply(command{Action: "configure", GuestID: id, resources: resources{"updated", 4, 4096}})
	apply(command{Action: "start", GuestID: id})
	oldRevision := c.Revision
	for _, cmd := range []command{
		{Action: "rollback", GuestID: id, CopyID: 1},
		{Action: "restore", GuestID: 102, CopyID: 2},
		{Action: "restore", GuestID: id, CopyID: 1},
		{Action: "snapshot", GuestID: id, Label: "original"},
		{Action: "start", GuestID: id},
	} {
		cmd.Session, cmd.Revision = c.Session, c.Revision
		if err := c.apply(cmd); err == nil {
			t.Fatalf("expected %s to be rejected", cmd.Action)
		}
	}
	if c.Revision != oldRevision {
		t.Fatal("invalid commands changed the revision")
	}
	apply(command{Action: "stop", GuestID: id})
	apply(command{Action: "restore", GuestID: id, CopyID: 2})
	source, clone := c.Guests[3], c.Guests[4]
	if source.Name != "updated" || clone.ID == id || clone.Running || clone.Node != source.Node || clone.Kind != source.Kind || clone.Cores != 2 || clone.Memory != 1024 {
		t.Fatalf("unexpected restore: %#v -> %#v", source, clone)
	}
	apply(command{Action: "rollback", GuestID: id, CopyID: 1})
	if c.Guests[3].resources != original || c.Guests[3].Running {
		t.Fatal("snapshot did not restore the original guest settings")
	}
}

func TestRestartInvalidatesOutstandingConfirmations(t *testing.T) {
	before, after := newCluster(), newCluster()
	err := after.apply(command{Session: before.Session, Revision: before.Revision, Action: "stop", GuestID: 101})
	if !errors.Is(err, conflict) || !after.Guests[0].Running || len(after.Tasks) > 0 {
		t.Fatal("old session modified the fresh inventory")
	}
}

func TestConcurrentChangesAndHTTPBoundary(t *testing.T) {
	api := &demoAPI{state: newCluster()}
	payload, err := json.Marshal(command{Action: "stop", GuestID: 101, Session: api.state.Session, Revision: api.state.Revision})
	if err != nil {
		t.Fatal(err)
	}
	post := func(host, origin, contentType string) int {
		r := httptest.NewRequest("POST", "http://"+host+endpoint, strings.NewReader(string(payload)))
		r.Header.Set("Origin", origin)
		r.Header.Set("Content-Type", contentType)
		w := httptest.NewRecorder()
		api.ServeHTTP(w, r)
		return w.Code
	}
	if post("unrelated.invalid", "tauri://localhost", "application/json") != http.StatusNotFound ||
		post(address, "https://unrelated.invalid", "application/json") != http.StatusForbidden ||
		post(address, "", "text/plain") != http.StatusUnsupportedMediaType {
		t.Fatal("unexpected host, origin or form submission was accepted")
	}
	var wg sync.WaitGroup
	results := make(chan int, 2)
	for range 2 {
		wg.Add(1)
		go func() { defer wg.Done(); results <- post(address, "tauri://localhost", "application/json") }()
	}
	wg.Wait()
	close(results)
	counts := map[int]int{}
	for code := range results {
		counts[code]++
	}
	if counts[200] != 1 || counts[409] != 1 || len(api.state.Tasks) != 1 || api.state.Guests[0].Running {
		t.Fatalf("unexpected results: %v", counts)
	}
}
