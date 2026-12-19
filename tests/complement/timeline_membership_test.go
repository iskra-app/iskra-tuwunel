// Run in the pinned Complement tester as described in docs/TESTING.md.
package tests

import (
	"fmt"
	"net/http"
	"sort"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/b"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/tidwall/gjson"
)

// A room's current member list cannot explain the same events for both users.
// A message-only filter must not lose membership transitions between messages.
func TestIskraTimelineMembership(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	owner := d.Register(t, "hs1", helpers.RegistrationOpts{})
	guest := d.Register(t, "hs1", helpers.RegistrationOpts{})
	id := owner.MustCreateRoom(t, map[string]any{"preset": "public_chat"})
	want := map[string]string{}
	send := func(label string, membership string) {
		event := owner.SendEventSynced(t, id, b.Event{
			Type: "m.room.message", Content: map[string]any{"msgtype": "m.text", "body": label},
		})
		want[event] = membership
	}
	send("before", "leave")
	owner.MustDo(t, http.MethodPost, []string{"_matrix", "client", "v3", "rooms", id, "invite"},
		client.WithJSONBody(t, map[string]string{"user_id": guest.UserID})).Body.Close()
	send("invited", "invite")
	guest.MustJoinRoom(t, id, nil)
	send("joined", "join")
	guest.MustLeaveRoom(t, id)
	send("away", "leave")
	guest.MustJoinRoom(t, id, nil)
	send("back", "join")
	check := func(label string, events gjson.Result, reader *client.CSAPI, filtered bool) {
		t.Helper()
		seen := map[string]bool{}
		for _, event := range events.Array() {
			eid := event.Get("event_id").Str
			expected, known := want[eid]
			if known {
				if seen[eid] {
					t.Errorf("%s duplicated a message", label)
				}
				seen[eid] = true
				if reader == owner {
					expected = "join"
				}
			} else if event.Get("type").Str == "m.room.member" && event.Get("state_key").Str == reader.UserID {
				if filtered {
					t.Errorf("%s retained a filtered membership", label)
				}
				expected = event.Get("content.membership").Str
			} else {
				continue
			}
			if got := event.Get("unsigned.membership").Str; got != expected {
				t.Errorf("%s membership at %q: got %q want %q", label, event.Get("content.body").Str, got, expected)
			}
		}
		if len(seen) != len(want) {
			t.Errorf("%s got %d messages, want %d", label, len(seen), len(want))
		}
	}
	for i, user := range []*client.CSAPI{guest, owner, guest} {
		for _, filtered := range []bool{false, true} {
			filter := `{"room":{"timeline":{"limit":50}}}`
			if filtered {
				filter = `{"room":{"timeline":{"limit":50,"types":["m.room.message"]}}}`
			}
			sync, _ := user.MustSync(t, client.SyncReq{Filter: filter, TimeoutMillis: "0"})
			check(fmt.Sprintf("classic %d filter=%t", i, filtered), sync.Get("rooms.join").Map()[id].Get("timeline.events"), user, filtered)
		}
		res := user.MustDo(t, http.MethodPost, []string{"_matrix", "client", "unstable", "org.matrix.simplified_msc3575", "sync"},
			client.WithJSONBody(t, map[string]any{"room_subscriptions": map[string]any{id: map[string]any{
				"timeline_limit": 50, "required_state": [][]string{},
			}}}))
		check(fmt.Sprintf("sliding %d", i), gjson.ParseBytes(client.ParseJSON(t, res)).Get("rooms").Map()[id].Get("timeline"), user, false)
	}
}

// A small read-only comparison. One state snapshot covers every message.
func TestIskraTimelineReadCost(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	owner := d.Register(t, "hs1", helpers.RegistrationOpts{})
	user := d.Register(t, "hs1", helpers.RegistrationOpts{})
	id := owner.MustCreateRoom(t, map[string]any{"preset": "public_chat"})
	user.MustJoinRoom(t, id, nil)
	for i := 0; i < 50; i++ {
		owner.SendEventSynced(t, id, b.Event{Type: "m.room.message", Content: map[string]any{"msgtype": "m.text", "body": fmt.Sprintf("event %d", i)}})
	}
	var times [41]time.Duration
	for i := range times {
		start := time.Now()
		sync, _ := user.MustSync(t, client.SyncReq{TimeoutMillis: "0", Filter: `{"room":{"timeline":{"limit":50}}}`})
		times[i] = time.Since(start)
		events := sync.Get("rooms.join").Map()[id].Get("timeline.events").Array()
		if len(events) != 50 || events[49].Get("content.body").Str != "event 49" {
			t.Fatal("incomplete timeline")
		}
	}
	sort.Slice(times[:], func(i, j int) bool { return times[i] < times[j] })
	t.Logf("50 messages, median %s, p95 %s", times[20], times[38])
}
