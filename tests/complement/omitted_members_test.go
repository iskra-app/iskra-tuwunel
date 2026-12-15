// Run in the pinned Complement tester as described in docs/TESTING.md.
package tests

import (
	"encoding/json"
	"net/http"
	"sync/atomic"
	"testing"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/federation"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib"
	"github.com/matrix-org/gomatrixserverlib/spec"
	"github.com/tidwall/gjson"
)

// A reduced send_join omits the last member, who need not occur in the
// auth chain either. Serve the full state only at the actual join event.
// This checks a complete join, not availability during resynchronization.
func TestIskraOmittedMembersAtJoin(t *testing.T) {
	for _, version := range []gomatrixserverlib.RoomVersion{"10", "12"} {
		t.Run(string(version), func(t *testing.T) { omittedAtJoin(t, version) })
	}
}

func omittedAtJoin(t *testing.T, version gomatrixserverlib.RoomVersion) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	local := d.Register(t, "hs1", helpers.RegistrationOpts{})
	peer := federation.NewServer(t, d, federation.HandleKeyRequests(),
		federation.HandlePartialStateMakeSendJoinRequests(), federation.HandleEventRequests(),
		federation.HandleTransactionRequests(nil, nil))
	stop := peer.Listen()
	defer stop()
	owner, other := peer.UserID("owner"), peer.UserID("other")
	room := peer.MustMakeRoom(t, version, federation.InitialRoomEvents(version, owner))
	room.AddEvent(peer.MustCreateEvent(t, room, federation.Event{
		Type: spec.MRoomMember, Sender: other, StateKey: &other,
		Content: map[string]any{"membership": "join", "displayname": "Before joining"},
	}))
	before := room.AllCurrentState()
	response := map[string]any{
		"pdus":       gomatrixserverlib.NewEventJSONsFromEvents(before),
		"auth_chain": gomatrixserverlib.NewEventJSONsFromEvents(room.AuthChainForEvents(before)),
	}
	var answered atomic.Bool
	peer.Mux().HandleFunc("/_matrix/federation/v1/state/"+room.RoomID, func(w http.ResponseWriter, r *http.Request) {
		join := room.CurrentState(spec.MRoomMember, local.UserID)
		if r.Method != http.MethodGet || join == nil || r.URL.Query().Get("event_id") != join.EventID() {
			t.Error("state requested outside the join boundary")
			http.NotFound(w, r)
			return
		}
		answered.Store(true)
		w.Header().Set("Content-Type", "application/json")
		if err := json.NewEncoder(w).Encode(response); err != nil {
			t.Errorf("responding with pre-join state: %v", err)
		}
	})
	local.MustJoinRoom(t, room.RoomID, []spec.ServerName{peer.ServerName()})
	if !answered.Load() {
		t.Fatal("join returned before requesting the omitted state")
	}
	res := local.MustDo(t, http.MethodGet, []string{"_matrix", "client", "v3", "rooms", room.RoomID, "joined_members"})
	joined := gjson.ParseBytes(client.ParseJSON(t, res)).Get("joined").Map()
	if len(joined) != 3 || !joined[local.UserID].Exists() || !joined[owner].Exists() || joined[other].Get("display_name").Str != "Before joining" {
		t.Fatal("joined_members did not combine the two earlier members with the local join")
	}
	initial, _ := local.MustSync(t, client.SyncReq{TimeoutMillis: "0"})
	r := initial.Get("rooms.join").Map()[room.RoomID]
	var seen int
	for _, section := range []string{"timeline.events", "state.events"} {
		for _, ev := range r.Get(section).Array() {
			if ev.Get("type").Str == spec.MRoomMember && ev.Get("state_key").Str == other && ev.Get("content.membership").Str == "join" {
				seen++
			}
		}
	}
	if seen != 1 {
		t.Fatalf("initial sync contained %d copies of the omitted membership", seen)
	}
}
