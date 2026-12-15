// Run inside the repository's pinned Complement tester. See docs/TESTING.md.
package tests

import (
	"context"
	"encoding/json"
	"net/http"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/mux"
	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/federation"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/complement/must"
	"github.com/matrix-org/gomatrixserverlib"
	"github.com/matrix-org/gomatrixserverlib/spec"
)

// One peer member updates their profile twice while another sends a message.
// The sender's auth references are all available locally. Only the state
// fallback needs the intermediate profile, so we can exercise it independently
// of the initial auth check in TestCorruptedAuthChain.
func TestIskraFetchedState(t *testing.T) {
	t.Run("missing_auth", func(t *testing.T) { checkFetchedState(t, false) })
	t.Run("complete", func(t *testing.T) { checkFetchedState(t, true) })
}

func checkFetchedState(t *testing.T, complete bool) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	peer := federation.NewServer(t, d, federation.HandleKeyRequests(),
		federation.HandleTransactionRequests(nil, nil))
	stop := peer.Listen()
	defer stop()

	local := d.Register(t, "hs1", helpers.RegistrationOpts{})
	id := local.MustCreateRoom(t, map[string]interface{}{"room_version": "10", "preset": "public_chat"})
	member, writer := peer.UserID("member"), peer.UserID("writer")
	peer.MustJoinRoom(t, d, "hs1", id, member)
	room := peer.MustJoinRoom(t, d, "hs1", id, writer)
	original := room.CurrentState(spec.MRoomMember, member)
	base := room.CurrentState(spec.MRoomMember, writer).EventID()
	since := local.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(writer, id))

	message := func(parent, text string) gomatrixserverlib.PDU {
		return peer.MustCreateEvent(t, room, federation.Event{
			Type: "m.room.message", Sender: writer, PrevEvents: []string{parent},
			Content: map[string]interface{}{"msgtype": "m.text", "body": text},
		})
	}
	control := message(base, "independent delivery")
	profile := func(name string) gomatrixserverlib.PDU {
		event := peer.MustCreateEvent(t, room, federation.Event{
			Type: spec.MRoomMember, Sender: member, StateKey: &member,
			Content: map[string]interface{}{"membership": "join", "displayname": name},
		})
		room.AddEvent(event)
		return event
	}
	first, last := profile("one"), profile("two")
	gap := message(last.EventID(), "unavailable history")
	room.AddEvent(gap)
	candidate := message(gap.EventID(), "requires state fallback")

	var state, auth []string
	snapshot := room.AllCurrentState()
	for _, ev := range snapshot {
		state = append(state, ev.EventID())
	}
	// Only the two profile changes superseded events in this room.
	listed := make(map[string]bool)
	for _, ev := range append(snapshot, original, first) {
		for _, ref := range ev.AuthEventIDs() {
			if !listed[ref] {
				auth = append(auth, ref)
				listed[ref] = true
			}
		}
	}
	if !listed[first.EventID()] || !listed[original.EventID()] {
		t.Fatal("the fixture must link both profile changes to the initial membership")
	}

	var askedState, askedProfile, askedDependency atomic.Bool
	reply := func(w http.ResponseWriter, data any) {
		w.Header().Set("Content-Type", "application/json")
		if err := json.NewEncoder(w).Encode(data); err != nil {
			t.Errorf("encode federation response: %v", err)
		}
	}
	peer.Mux().HandleFunc("/_matrix/federation/v1/get_missing_events/{room}", func(w http.ResponseWriter, r *http.Request) {
		reply(w, map[string]any{"events": []any{}})
	})
	peer.Mux().HandleFunc("/_matrix/federation/v1/state_ids/{room}", func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Query().Get("event_id") != candidate.EventID() || mux.Vars(r)["room"] != id {
			t.Error("state requested for an unexpected event or room")
			http.NotFound(w, r)
			return
		}
		askedState.Store(true)
		reply(w, map[string]any{"pdu_ids": state, "auth_chain_ids": auth})
	})
	peer.Mux().HandleFunc("/_matrix/federation/v1/event/{event}", func(w http.ResponseWriter, r *http.Request) {
		var ev gomatrixserverlib.PDU
		switch mux.Vars(r)["event"] {
		case last.EventID():
			askedProfile.Store(true)
			ev = last
		case first.EventID():
			askedDependency.Store(true)
			if complete {
				ev = first
			}
		case gap.EventID():
			// A missing history event forces the state fetch in both runs.
		default:
			t.Error("unexpected event request")
		}
		if ev == nil {
			w.WriteHeader(http.StatusNotFound)
			reply(w, map[string]string{"errcode": "M_NOT_FOUND", "error": "event unavailable"})
			return
		}
		reply(w, gomatrixserverlib.Transaction{
			Origin: peer.ServerName(), OriginServerTS: spec.AsTimestamp(time.Now()),
			PDUs: []json.RawMessage{ev.JSON()},
		})
	})

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	result, err := peer.FederationClient(d).SendTransaction(ctx, gomatrixserverlib.Transaction{
		TransactionID: "state-check", Origin: peer.ServerName(), Destination: "hs1",
		OriginServerTS: spec.AsTimestamp(time.Now()), PDUs: []json.RawMessage{candidate.JSON()},
	})
	if err != nil {
		t.Fatalf("state transaction failed: %v", err)
	}
	if !askedState.Load() || !askedProfile.Load() || !askedDependency.Load() {
		t.Fatalf("fixture did not reach state, profile and dependency: %t %t %t",
			askedState.Load(), askedProfile.Load(), askedDependency.Load())
	}
	outcome, ok := result.PDUs[candidate.EventID()]
	if !ok || (outcome.Error == "") != complete {
		t.Errorf("unexpected PDU result: present=%t accepted=%t", ok, outcome.Error == "")
	}

	peer.MustSendTransaction(t, d, "hs1", []json.RawMessage{control.JSON()}, nil)
	req := client.SyncReq{Since: since}
	local.MustSyncUntil(t, req, client.SyncTimelineHasEventID(id, control.EventID()))
	response, _ := local.MustSync(t, req)
	seen, seenControl := false, false
	for _, ev := range response.Get("rooms.join").Map()[id].Get("timeline.events").Array() {
		switch ev.Get("event_id").Str {
		case candidate.EventID():
			seen = true
		case control.EventID():
			seenControl = true
		}
	}
	if !seenControl || seen != complete {
		t.Errorf("unexpected sync: independent message=%t dependent message=%t", seenControl, seen)
	}
	if complete {
		return
	}

	res := local.MustDo(t, http.MethodGet, []string{"_matrix", "client", "v3", "rooms", id, "state"})
	defer res.Body.Close()
	for _, ev := range must.ParseJSON(t, res.Body).Array() {
		if ev.Get("type").Str == spec.MRoomMember && ev.Get("state_key").Str == member {
			if ev.Get("event_id").Str != original.EventID() || ev.Get("content.displayname").Str != "" {
				t.Error("the unverified change replaced the original membership")
			}
			return
		}
	}
	t.Error("the original membership disappeared")
}
