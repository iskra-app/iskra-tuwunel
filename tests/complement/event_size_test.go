// Run in the pinned Complement tester as described in docs/TESTING.md.
package tests

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/federation"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib"
	"github.com/matrix-org/gomatrixserverlib/spec"
)

// Measure signed federation JSON. The HTTP envelope and the IDs restored
// for local storage are outside the event size budget.
func TestIskraEventSize(t *testing.T) {
	for _, version := range []string{"10", "12"} {
		t.Run("v"+version, func(t *testing.T) { checkIskraSize(t, version) })
	}
}

func checkIskraSize(t *testing.T, version string) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	peer := federation.NewServer(t, d, federation.HandleKeyRequests(),
		federation.HandleTransactionRequests(nil, nil))
	stop := peer.Listen()
	defer stop()
	local := d.Register(t, "hs1", helpers.RegistrationOpts{})
	roomID := local.MustCreateRoom(t, map[string]any{"room_version": version, "preset": "public_chat"})
	remote := peer.UserID("author")
	room := peer.MustJoinRoom(t, d, "hs1", roomID, remote)
	local.MustSyncUntil(t, client.SyncReq{}, client.SyncJoinedTo(remote, roomID))
	ctx, cancel := context.WithTimeout(context.Background(), 45*time.Second)
	defer cancel()
	fed := peer.FederationClient(d)
	host := d.GetFullyQualifiedHomeserverName(t, "hs1")

	t.Run("local", func(t *testing.T) {
		send := func(txn string, n int, want int) int {
			t.Helper()
			res := local.Do(t, http.MethodPut,
				[]string{"_matrix", "client", "v3", "rooms", roomID, "send", "m.room.message", txn},
				client.WithJSONBody(t, map[string]any{"msgtype": "m.text", "body": strings.Repeat("x", n)}))
			defer res.Body.Close()
			var answer struct {
				ID   string `json:"event_id"`
				Code string `json:"errcode"`
			}
			if err := json.NewDecoder(res.Body).Decode(&answer); err != nil {
				t.Fatal(err)
			}
			if res.StatusCode != want {
				t.Errorf("send %s returned %d (%s), want %d", txn, res.StatusCode, answer.Code, want)
				return 0
			}
			if want != http.StatusOK {
				if answer.Code != "M_TOO_LARGE" || answer.ID != "" {
					t.Errorf("send %s expected only M_TOO_LARGE", txn)
				}
				return 0
			}
			got, err := fed.GetEvent(ctx, peer.ServerName(), host, answer.ID)
			if err != nil || len(got.PDUs) != 1 {
				t.Fatalf("read signed event %s: %v, %d events", txn, err, len(got.PDUs))
			}
			return len(got.PDUs[0])
		}
		// Let depth reach two digits before measuring the fixed fields.
		for i := 0; i < 4; i++ {
			send(fmt.Sprintf("warmup%d", i), 8, http.StatusOK)
		}
		overhead := send("calibration", 16, http.StatusOK) - 16
		if overhead <= 0 || overhead > 4096 {
			t.Fatalf("unexpected calibration: %d bytes", overhead)
		}
		for _, size := range []int{65535, 65536, 65537} {
			want := http.StatusOK
			if size > 65536 {
				want = http.StatusRequestEntityTooLarge
			}
			got := send(fmt.Sprint(size), size-overhead, want)
			if want == http.StatusOK && got != size {
				t.Errorf("signed federation event measured %d, want %d", got, size)
			}
		}
	})

	t.Run("inbound", func(t *testing.T) {
		build := func(n int) gomatrixserverlib.PDU {
			return peer.MustCreateEvent(t, room, federation.Event{
				Type: "m.room.message", Sender: remote,
				Content: map[string]any{"msgtype": "m.text", "body": strings.Repeat("a", n)},
			})
		}
		overhead := len(build(10).JSON()) - 10
		for _, size := range []int{65535, 65536, 65537} {
			padding := size - overhead
			if size > 65536 {
				// Add a normal unsigned field after signing. The receiver
				// must measure it before stripping unsigned data.
				padding -= len(`,"unsigned":{"age":1}`)
			}
			event := build(padding)
			wire := event.JSON()
			want := http.StatusOK
			if size > 65536 {
				want = http.StatusNotFound
				var obj map[string]json.RawMessage
				if err := json.Unmarshal(wire, &obj); err != nil {
					t.Fatal(err)
				}
				obj["unsigned"] = json.RawMessage(`{"age":1}`)
				var err error
				if wire, err = json.Marshal(obj); err != nil {
					t.Fatal(err)
				}
			}
			if len(wire) != size {
				t.Fatalf("test event measured %d, want %d", len(wire), size)
			}
			_, err := fed.SendTransaction(ctx, gomatrixserverlib.Transaction{
				TransactionID: gomatrixserverlib.TransactionID(fmt.Sprint(size)),
				Origin:        peer.ServerName(), Destination: host, OriginServerTS: spec.AsTimestamp(time.Now()),
				PDUs: []json.RawMessage{wire},
			})
			if err != nil {
				t.Fatal(err)
			}
			res := local.Do(t, http.MethodGet, []string{"_matrix", "client", "v3", "rooms", roomID, "event", event.EventID()})
			res.Body.Close()
			if res.StatusCode != want {
				t.Errorf("inbound %d returned %d, want %d", size, res.StatusCode, want)
			}
		}
	})
}
