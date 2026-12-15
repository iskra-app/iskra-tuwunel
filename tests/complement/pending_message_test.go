// Run in the pinned Complement tester as described in docs/TESTING.md.
package tests

import (
	"context"
	"encoding/json"
	"net/http"
	"reflect"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/federation"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib"
	"github.com/matrix-org/gomatrixserverlib/spec"
)

// A remote event may pass its declared auth before the room has the
// history to place it. A member must see neither a direct read nor a sync
// entry until the missing predecessor arrives and the event is accepted.
func TestIskraPendingMessageVisibility(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	peer := federation.NewServer(t, d, federation.HandleKeyRequests(),
		federation.HandleTransactionRequests(nil, nil))
	stop := peer.Listen()
	defer stop()
	local := d.Register(t, "hs1", helpers.RegistrationOpts{})
	roomID := local.MustCreateRoom(t, map[string]interface{}{"room_version": "10", "preset": "public_chat"})
	remote := peer.UserID("author")
	room := peer.MustJoinRoom(t, d, "hs1", roomID, remote)
	base := room.CurrentState(spec.MRoomMember, remote).EventID()
	since := local.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(remote, roomID))

	makeMessage := func(prev, text string) gomatrixserverlib.PDU {
		event := peer.MustCreateEvent(t, room, federation.Event{
			Type: "m.room.message", Sender: remote, PrevEvents: []string{prev},
			Content: map[string]interface{}{"body": text, "msgtype": "m.text"},
		})
		room.AddEvent(event)
		return event
	}
	first := makeMessage(base, "missing")
	second := makeMessage(first.EventID(), "initial delivery")

	peer.Mux().HandleFunc("/_matrix/federation/v1/get_missing_events/{room}", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		if err := json.NewEncoder(w).Encode(map[string]any{"events": []any{}}); err != nil {
			t.Errorf("encode batch: %v", err)
		}
	})
	unavailable := func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusNotFound)
		if err := json.NewEncoder(w).Encode(map[string]string{"errcode": "M_NOT_FOUND", "error": "history unavailable"}); err != nil {
			t.Errorf("encode error: %v", err)
		}
	}
	peer.Mux().HandleFunc("/_matrix/federation/v1/event/{event}", unavailable)
	peer.Mux().HandleFunc("/_matrix/federation/v1/state_ids/{room}", unavailable)
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	send := func(txnID gomatrixserverlib.TransactionID, event gomatrixserverlib.PDU) {
		t.Helper()
		result, err := peer.FederationClient(d).SendTransaction(ctx, gomatrixserverlib.Transaction{
			TransactionID: txnID, Origin: peer.ServerName(), Destination: "hs1",
			OriginServerTS: spec.AsTimestamp(time.Now()), PDUs: []json.RawMessage{event.JSON()},
		})
		if err != nil {
			t.Fatal(err)
		}
		if _, ok := result.PDUs[event.EventID()]; !ok {
			t.Error("transaction has no result for the sent event")
		}
	}
	read := func(event gomatrixserverlib.PDU, status int) {
		t.Helper()
		res := local.Do(t, http.MethodGet, []string{"_matrix", "client", "v3", "rooms", roomID, "event", event.EventID()})
		defer res.Body.Close()
		if res.StatusCode != status {
			t.Errorf("read returned %d, want %d", res.StatusCode, status)
		}
	}
	receipt := func(status int) {
		t.Helper()
		path := []string{"_matrix", "client", "v3", "rooms", roomID, "receipt", "m.read.private", second.EventID()}
		res := local.Do(t, http.MethodPost, path, client.WithJSONBody(t, map[string]string{}))
		defer res.Body.Close()
		if res.StatusCode != status {
			t.Errorf("private receipt returned %d, want %d", res.StatusCode, status)
		}
	}

	send("pending", second)
	read(first, http.StatusNotFound)
	read(second, http.StatusNotFound)
	receipt(http.StatusNotFound)
	req := client.SyncReq{Since: since, TimeoutMillis: "0"}
	response, _ := local.MustSync(t, req)
	for _, ev := range response.Get("rooms.join").Map()[roomID].Get("timeline.events").Array() {
		if ev.Get("event_id").Str == second.EventID() {
			t.Error("pending event was present in sync")
		}
	}

	send("predecessor", first)
	read(first, http.StatusOK)
	read(second, http.StatusNotFound)
	send("redelivery", second)
	read(second, http.StatusOK)
	receipt(http.StatusOK)
	local.MustSyncUntil(t, req, client.SyncTimelineHasEventID(roomID, second.EventID()))
	response, _ = local.MustSync(t, req)
	var got []string
	for _, ev := range response.Get("rooms.join").Map()[roomID].Get("timeline.events").Array() {
		if ev.Get("type").Str == "m.room.message" {
			got = append(got, ev.Get("event_id").Str)
		}
	}
	if !reflect.DeepEqual(got, []string{first.EventID(), second.EventID()}) {
		t.Errorf("got %d messages, want both in order", len(got))
	}
}

// A remote join supplies room state without a local timeline entry. Read
// the installed membership, then check what happens to three candidates
// signed against the same earlier state when the server fills a gap.
func TestIskraInstalledAndRejectedState(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	observer := d.Register(t, "hs1", helpers.RegistrationOpts{})
	peer, stop := newGapFillServer(t, d)
	defer stop()
	room, creator, writer := peer.makeGapFillRoom(t, observer)

	check := func(label string, event gomatrixserverlib.PDU, status int) {
		t.Helper()
		res := observer.Do(t, http.MethodGet, []string{"_matrix", "client", "v3", "rooms", room.RoomID, "event", event.EventID()})
		defer res.Body.Close()
		var result struct {
			EventID string `json:"event_id"`
			ErrCode string `json:"errcode"`
		}
		if err := json.NewDecoder(res.Body).Decode(&result); err != nil {
			t.Fatalf("%s response: %v", label, err)
		}
		if res.StatusCode != status {
			t.Errorf("%s returned %d, want %d", label, res.StatusCode, status)
		} else if status == http.StatusOK && result.EventID != event.EventID() {
			t.Errorf("%s returned the wrong event", label)
		} else if status == http.StatusNotFound && (result.ErrCode != "M_NOT_FOUND" || result.EventID != "") {
			t.Errorf("%s did not return a plain M_NOT_FOUND", label)
		}
	}
	check("installed", room.CurrentState(spec.MRoomMember, creator), http.StatusOK)
	check("create", room.CurrentState(spec.MRoomCreate, ""), http.StatusOK)
	ban := peer.srv.MustCreateEvent(t, room, federation.Event{
		Type: spec.MRoomMember, Sender: creator, StateKey: &writer,
		Content: map[string]interface{}{"membership": "ban"},
	})
	event := func(sender, kind string, key *string, body map[string]any, prev gomatrixserverlib.PDU) gomatrixserverlib.PDU {
		return peer.srv.MustCreateEvent(t, room, federation.Event{
			Type: kind, Sender: sender, StateKey: key, Content: body, PrevEvents: []string{prev.EventID()},
		})
	}
	message := func(sender string, prev gomatrixserverlib.PDU) gomatrixserverlib.PDU {
		return event(sender, "m.room.message", nil, map[string]any{"msgtype": "m.text", "body": "history"}, prev)
	}
	first := message(writer, ban)
	member := event(writer, spec.MRoomMember, &writer, map[string]any{"membership": "join", "displayname": "pending"}, first)
	last := message(writer, member)
	live := message(creator, last)
	for _, ev := range []gomatrixserverlib.PDU{ban, first, member, last, live} {
		room.AddEvent(ev)
	}
	peer.setMissingEvents(room.RoomID, missingEventsResponder(t, first, member, last))
	host := d.GetFullyQualifiedHomeserverName(t, "hs1")
	since, _ := observer.MustSync(t, client.SyncReq{})
	peer.srv.MustSendTransaction(t, d, host, []json.RawMessage{ban.JSON()}, nil)
	observer.MustSyncUntil(t, client.SyncReq{}, client.SyncTimelineHasEventID(room.RoomID, ban.EventID()))
	peer.srv.MustSendTransaction(t, d, host, []json.RawMessage{live.JSON()}, nil)
	req := client.SyncReq{Since: since.Get("next_batch").Str, TimeoutMillis: "0"}
	observer.MustSyncUntil(t, req, client.SyncTimelineHasEventID(room.RoomID, live.EventID()))
	check("ban", ban, http.StatusOK)
	check("before membership", first, http.StatusNotFound)
	check("rejected membership", member, http.StatusNotFound)
	check("after membership", last, http.StatusNotFound)
	check("successor", live, http.StatusOK)
	if got := observer.MustGetStateEventContent(t, room.RoomID, spec.MRoomMember, writer); got.Get("membership").Str != "ban" || got.Get("displayname").Exists() {
		t.Error("rejected membership changed the installed state")
	}
	response, _ := observer.MustSync(t, req)
	var got []string
	for _, ev := range response.Get("rooms.join").Map()[room.RoomID].Get("timeline.events").Array() {
		got = append(got, ev.Get("event_id").Str)
	}
	if !reflect.DeepEqual(got, []string{ban.EventID(), live.EventID()}) {
		t.Errorf("got %d events, want only the ban and successor in order", len(got))
	}
}
