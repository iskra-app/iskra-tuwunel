// Run inside the repository's pinned Complement tester. See docs/TESTING.md.
package tests

import (
	"net/http"
	"net/url"
	"reflect"
	"testing"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/b"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib/spec"
	"github.com/tidwall/gjson"
)

// A rejoin must preserve the order of local history on both sides of
// the gap. A joined-only room must keep its intervening messages private.
func TestIskraRejoinedHistory(t *testing.T) {
	d := complement.Deploy(t, 2)
	defer d.Destroy(t)
	owner := d.Register(t, "hs1", helpers.RegistrationOpts{})
	reader := d.Register(t, "hs2", helpers.RegistrationOpts{})
	departed := d.Register(t, "hs2", helpers.RegistrationOpts{})
	via := []spec.ServerName{d.GetFullyQualifiedHomeserverName(t, "hs1")}
	for _, scenario := range []struct {
		name, visibility string
		count            int
		change           bool
	}{
		{"joined", "joined", 7, false},
		{"visibility changes", "shared", 7, true},
		{"shared", "shared", 7, false},
		{"shared full window", "shared", 50, false},
	} {
		t.Run(scenario.name, func(t *testing.T) {
			visible := scenario.visibility == "shared" && !scenario.change
			id := owner.MustCreateRoom(t, map[string]interface{}{
				"preset": "public_chat",
				"initial_state": []map[string]interface{}{{
					"type": "m.room.history_visibility", "state_key": "",
					"content": map[string]string{"history_visibility": scenario.visibility},
				}},
			})
			send := func(body string) string {
				return owner.SendEventSynced(t, id, b.Event{
					Type:    "m.room.message",
					Content: map[string]interface{}{"msgtype": "m.text", "body": body},
				})
			}
			reader.MustJoinRoom(t, id, via)
			since := owner.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(reader.UserID, id))
			departed.MustJoinRoom(t, id, via)
			since = owner.MustSyncUntil(t, client.SyncReq{Since: since}, client.SyncJoinedTo(departed.UserID, id))
			before := send("before")
			departed.MustSyncUntil(t, client.SyncReq{}, client.SyncTimelineHasEventID(id, before))
			departed.MustLeaveRoom(t, id)
			since = owner.MustSyncUntil(t, client.SyncReq{Since: since}, client.SyncLeftFrom(departed.UserID, id))
			reader.MustSyncUntil(t, client.SyncReq{}, client.SyncTimelineHasEventID(id, before))
			reader.MustLeaveRoom(t, id)
			owner.MustSyncUntil(t, client.SyncReq{Since: since}, client.SyncLeftFrom(reader.UserID, id))

			setVisibility := func(value string) {
				owner.SendEventSynced(t, id, b.Event{
					Type: "m.room.history_visibility", StateKey: b.Ptr(""),
					Content: map[string]interface{}{"history_visibility": value},
				})
			}
			if scenario.change {
				setVisibility("joined")
			}
			var middle []string
			for i := 0; i < scenario.count; i++ {
				middle = append(middle, send("during"))
			}
			if scenario.change {
				setVisibility("shared")
			}
			reader.MustJoinRoom(t, id, via)
			after := send("after")
			reader.MustSyncUntil(t, client.SyncReq{}, client.SyncTimelineHasEventID(id, after))
			checkEvent := func(user *client.CSAPI, event string, status int) {
				t.Helper()
				path := []string{"_matrix", "client", "v3", "rooms", id, "event", event}
				res := user.Do(t, http.MethodGet, path)
				defer res.Body.Close()
				if res.StatusCode != status {
					t.Errorf("direct read returned %d, want %d", res.StatusCode, status)
				}
			}
			checkEvent(departed, before, http.StatusOK)
			checkEvent(departed, middle[0], http.StatusNotFound)
			checkEvent(departed, after, http.StatusNotFound)
			if visible {
				checkEvent(reader, middle[0], http.StatusOK)
			} else {
				checkEvent(reader, middle[0], http.StatusNotFound)
			}
			want := []string{after}
			if visible {
				for i := len(middle) - 1; i >= 0; i-- {
					want = append(want, middle[i])
				}
			}
			want = append(want, before)
			for _, limit := range []string{"2", "50"} {
				if limit == "50" && visible {
					d.StopServer(t, "hs2")
					d.StartServer(t, "hs2")
					checkEvent(reader, middle[0], http.StatusOK)
					checkEvent(departed, middle[0], http.StatusNotFound)
				}
				var actual []string
				q := url.Values{"dir": {"b"}, "limit": {limit}}
				path := []string{"_matrix", "client", "v3", "rooms", id, "messages"}
				seen := map[string]bool{}
				for page := 0; ; page++ {
					if page >= 25+scenario.count {
						t.Fatal("pagination never exhausted the small room")
					}
					res := reader.MustDo(t, http.MethodGet, path, client.WithQueries(q))
					data := gjson.ParseBytes(client.ParseJSON(t, res))
					for _, ev := range data.Get("chunk").Array() {
						if ev.Get("type").Str == "m.room.message" {
							actual = append(actual, ev.Get("event_id").Str)
						}
					}
					end := data.Get("end")
					if !end.Exists() {
						break
					}
					if end.Str == "" || seen[end.Str] {
						t.Fatal("empty or repeated pagination token")
					}
					seen[end.Str] = true
					q.Set("from", end.Str)
				}
				if !reflect.DeepEqual(actual, want) {
					t.Errorf("limit %s: got %d messages, want %d in reverse order, newest first=%t oldest last=%t", limit, len(actual), len(want),
						len(actual) > 0 && actual[0] == after, len(actual) > 0 && actual[len(actual)-1] == before)
				}
			}
		})
	}
}
