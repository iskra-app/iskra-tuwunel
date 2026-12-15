// Run in the pinned Complement tester as described in docs/TESTING.md.
package tests

import (
	"encoding/json"
	"net/http"
	"sort"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib/spec"
)

// Wait until each removal has arrived across federation, then ask for
// a fresh initial sync. A race between the first sync and the remote
// transaction can otherwise hide a missing ban from the test.
func TestIskraInitialDepartures(t *testing.T) {
	d := complement.Deploy(t, 2)
	defer d.Destroy(t)
	owner := d.Register(t, "hs2", helpers.RegistrationOpts{})
	user := d.Register(t, "hs1", helpers.RegistrationOpts{})
	host := d.GetFullyQualifiedHomeserverName(t, "hs2")
	rooms := map[string]string{}
	for _, action := range []string{"ban", "kick", "leave"} {
		id := owner.MustCreateRoom(t, map[string]any{"preset": "public_chat"})
		rooms[action] = id
		user.MustJoinRoom(t, id, []spec.ServerName{host})
		since := user.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(user.UserID, id))
		check := client.SyncLeftFrom(user.UserID, id)
		if action == "leave" {
			user.MustLeaveRoom(t, id)
		} else {
			res := owner.MustDo(t, http.MethodPost, []string{"_matrix", "client", "v3", "rooms", id, action},
				client.WithJSONBody(t, map[string]string{"user_id": user.UserID}))
			res.Body.Close()
			if action == "ban" {
				check = client.SyncBannedFrom(user.UserID, id)
			}
		}
		user.MustSyncUntil(t, client.SyncReq{Since: since}, check)
	}

	check := func(label string, req client.SyncReq, want map[string]bool) {
		t.Helper()
		req.TimeoutMillis = "0"
		sync, _ := user.MustSync(t, req)
		for action, id := range rooms {
			if sync.Get("rooms.join").Map()[id].Exists() {
				t.Errorf("%s still joined after %s", label, action)
			}
			left := sync.Get("rooms.leave").Map()[id]
			if left.Exists() != want[action] {
				t.Errorf("%s %s present=%t, want %t", label, action, left.Exists(), want[action])
				continue
			}
			if !left.Exists() {
				continue
			}
			membership := "leave"
			if action == "ban" {
				membership = "ban"
			}
			sender := owner.UserID
			if action == "leave" {
				sender = user.UserID
			}
			found := 0
			for _, ev := range left.Get("timeline.events").Array() {
				if ev.Get("type").Str == spec.MRoomMember && ev.Get("state_key").Str == user.UserID &&
					ev.Get("content.membership").Str == membership && ev.Get("sender").Str == sender {
					found++
				}
			}
			if found != 1 {
				t.Errorf("%s %s got %d matching departures, want 1", label, action, found)
			}
		}
	}
	forced := map[string]bool{"ban": true, "kick": true}
	check("default", client.SyncReq{}, forced)
	check("explicit false", client.SyncReq{Filter: `{"room":{"include_leave":false}}`}, forced)
	check("all", client.SyncReq{Filter: `{"room":{"include_leave":true}}`},
		map[string]bool{"ban": true, "kick": true, "leave": true})
	filter, err := json.Marshal(map[string]any{"room": map[string]any{"not_rooms": []string{rooms["ban"]}}})
	if err != nil {
		t.Fatal(err)
	}
	check("excluded room", client.SyncReq{Filter: string(filter)}, map[string]bool{"kick": true})
	res := user.MustDo(t, http.MethodPost, []string{"_matrix", "client", "v3", "rooms", rooms["kick"], "forget"},
		client.WithJSONBody(t, map[string]any{}))
	res.Body.Close()
	check("forgotten", client.SyncReq{}, map[string]bool{"ban": true})
}

// Compare the cost of initial sync with retained voluntary leaves. Keep the
// owner joined so every room still has state after the reader leaves. Timings
// are observations only. The assertions cover membership and retention.
func TestIskraRetainedLeaves(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	owner := d.Register(t, "hs1", helpers.RegistrationOpts{})
	user := d.Register(t, "hs1", helpers.RegistrationOpts{})
	const rooms = 64
	for i := 0; i < rooms; i++ {
		id := owner.MustCreateRoom(t, map[string]any{"preset": "public_chat"})
		user.MustJoinRoom(t, id, nil)
		user.MustLeaveRoom(t, id)
	}

	d.StopServer(t, "hs1")
	d.StartServer(t, "hs1")
	initial := func() time.Duration {
		t.Helper()
		start := time.Now()
		sync, _ := user.MustSync(t, client.SyncReq{TimeoutMillis: "0"})
		elapsed := time.Since(start)
		if len(sync.Get("rooms.leave").Map()) != 0 || len(sync.Get("rooms.join").Map()) != 0 {
			t.Fatal("unexpected rooms in default initial sync")
		}
		return elapsed
	}
	cold := initial()
	var samples [21]time.Duration
	for i := range samples {
		samples[i] = initial()
	}
	sort.Slice(samples[:], func(i, j int) bool { return samples[i] < samples[j] })
	t.Logf("%d rooms, first sync after restart %s, warm median %s, p95 %s",
		rooms, cold, samples[len(samples)/2], samples[19])
	all, _ := user.MustSync(t, client.SyncReq{
		TimeoutMillis: "0", Filter: `{"room":{"include_leave":true,"timeline":{"limit":0}}}`,
	})
	if n := len(all.Get("rooms.leave").Map()); n != rooms {
		t.Errorf("got %d retained rooms, want %d", n, rooms)
	}
}
