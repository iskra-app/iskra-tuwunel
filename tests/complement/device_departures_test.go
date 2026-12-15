// Run inside the repository's pinned Complement tester. See docs/TESTING.md.
package tests

import (
	"net/http"
	"net/url"
	"testing"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/complement/must"
	"github.com/matrix-org/gomatrixserverlib/spec"
)

// Both clients recover their device tracking from their own /sync tokens.
// The older window is queried again after the second departure.
func TestIskraKeyChanges(t *testing.T) {
	d := complement.Deploy(t, 2)
	defer d.Destroy(t)
	for _, host := range []string{"hs1", "hs2"} {
		t.Run(host, func(t *testing.T) {
			owner := d.Register(t, "hs1", helpers.RegistrationOpts{})
			reader := d.Register(t, host, helpers.RegistrationOpts{})
			var rooms [2]string
			for i := range rooms {
				rooms[i] = owner.MustCreateRoom(t, map[string]interface{}{
					"preset": "public_chat",
					"initial_state": []map[string]interface{}{{
						"type": "m.room.encryption", "state_key": "",
						"content": map[string]string{"algorithm": "m.megolm.v1.aes-sha2"},
					}},
				})
				reader.MustJoinRoom(t, rooms[i], []spec.ServerName{d.GetFullyQualifiedHomeserverName(t, "hs1")})
			}

			var a, b [3]string
			a[0] = owner.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(reader.UserID, rooms[0]), client.SyncJoinedTo(reader.UserID, rooms[1]))
			b[0] = reader.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(reader.UserID, rooms[0]), client.SyncJoinedTo(reader.UserID, rooms[1]))
			for i, room := range rooms {
				reader.MustLeaveRoom(t, room)
				a[i+1] = owner.MustSyncUntil(t, client.SyncReq{Since: a[i]}, client.SyncLeftFrom(reader.UserID, room))
				b[i+1] = reader.MustSyncUntil(t, client.SyncReq{Since: b[i]}, client.SyncLeftFrom(reader.UserID, room))
			}
			checkKeyWindows(t, owner, reader.UserID, a)
			checkKeyWindows(t, reader, owner.UserID, b)
		})
	}
}

func checkKeyWindows(t *testing.T, caller *client.CSAPI, peer string, positions [3]string) {
	t.Helper()
	for _, window := range []struct {
		from, to int
		left     bool
	}{{0, 1, false}, {1, 2, true}, {0, 2, true}, {2, 2, false}} {
		query := url.Values{"from": {positions[window.from]}, "to": {positions[window.to]}}
		res := caller.MustDo(t, http.MethodGet, []string{"_matrix", "client", "v3", "keys", "changes"}, client.WithQueries(query))
		lists := must.ParseJSON(t, res.Body)
		res.Body.Close()
		left := lists.Get("left")
		if !left.IsArray() {
			t.Fatal("missing left list")
		}
		ids := left.Array()
		if (window.left && (len(ids) != 1 || ids[0].Str != peer)) || (!window.left && len(ids) != 0) {
			t.Errorf("wrong departed users for window %d..%d, got %d", window.from, window.to, len(ids))
		}
		for _, changed := range lists.Get("changed").Array() {
			if window.left && changed.Str == peer {
				t.Error("the same user was reported as changed and left")
			}
		}
	}
}
