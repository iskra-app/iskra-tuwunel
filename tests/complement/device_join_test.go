// Run inside the repository's pinned Complement tester. See docs/TESTING.md.
package tests

import (
	"context"
	"encoding/json"
	"net/http"
	"net/url"
	"os"
	"reflect"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/b"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/federation"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib"
	"github.com/matrix-org/gomatrixserverlib/fclient"
	"github.com/matrix-org/gomatrixserverlib/spec"
	"github.com/tidwall/gjson"
)

// A peer sees an existing device on first contact. The next actual
// change makes a deterministic boundary for checking redundant joins.
func TestIskraDeviceJoin(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	alice := d.Register(t, "hs1", helpers.RegistrationOpts{})
	other := d.Register(t, "hs1", helpers.RegistrationOpts{})
	keys, otks := alice.MustGenerateOneTimeKeys(t, 3)
	alice.MustUploadKeys(t, keys, otks)
	rename := func(name string) {
		res := alice.MustDo(t, http.MethodPut,
			[]string{"_matrix", "client", "v3", "devices", alice.DeviceID},
			client.WithJSONBody(t, map[string]string{"display_name": name}))
		res.Body.Close()
	}
	rename("private first name")

	updates := make(chan gjson.Result, 16)
	peer := federation.NewServer(t, d, federation.HandleKeyRequests(),
		federation.HandleMakeSendJoinRequests(),
		federation.HandleTransactionRequests(nil, func(e gomatrixserverlib.EDU) {
			if e.Type == "m.device_list_update" {
				select {
				case updates <- gjson.ParseBytes(e.Content):
				default:
					t.Error("excessive device updates")
				}
			}
		}))
	peer.UnexpectedRequestsAreErrors = false
	stop := peer.Listen()
	defer stop()
	via := []spec.ServerName{peer.ServerName()}
	makeRoom := func() string {
		const v = gomatrixserverlib.RoomVersion("10")
		owner := peer.UserID("owner")
		events := append(federation.InitialRoomEvents(v, owner), federation.Event{
			Type: "m.room.encryption", Sender: owner, StateKey: b.Ptr(""),
			Content: map[string]interface{}{"algorithm": "m.megolm.v1.aes-sha2"},
		})
		return peer.MustMakeRoom(t, v, events).RoomID
	}
	snapshot := func() gjson.Result {
		req := fclient.NewFederationRequest("GET", peer.ServerName(), d.GetFullyQualifiedHomeserverName(t, "hs1"),
			"/_matrix/federation/v1/user/devices/"+url.PathEscape(alice.UserID))
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		var body json.RawMessage
		if err := peer.SendFederationRequest(ctx, t, d, req, &body); err != nil {
			t.Fatal("reading device snapshot failed")
		}
		return gjson.ParseBytes(body)
	}
	// The stock testee enables display names. Also run with the normal
	// private setting via Complement's environment forwarding.
	private := os.Getenv("ISKRA_TEST_HS_TUWUNEL_ALLOW_DEVICE_NAME_FEDERATION") == "false"
	next := func(want *client.CSAPI, display string) gjson.Result {
		t.Helper()
		select {
		case u := <-updates:
			if u.Get("user_id").Str != want.UserID || u.Get("device_id").Str != want.DeviceID ||
				u.Get("deleted").Bool() || u.Get("stream_id").Type != gjson.Number {
				t.Fatal("unexpected device or stream on join")
			}
			if private || display == "" {
				display = want.DeviceID
			}
			if u.Get("device_display_name").Str != display {
				t.Fatal("device name disagrees with federation settings")
			}
			for _, field := range []string{"one_time_keys", "fallback_keys", "keys.one_time_keys", "keys.fallback_keys"} {
				if u.Get(field).Exists() {
					t.Fatal("unexpected key material in notification")
				}
			}
			return u
		case <-time.After(10 * time.Second):
			t.Fatal("missing device update")
			return gjson.Result{}
		}
	}

	a, b := makeRoom(), makeRoom()
	alice.MustJoinRoom(t, a, via)
	first := next(alice, "private first name")
	current := snapshot()
	if current.Get("devices.#").Int() != 1 || current.Get("stream_id").Int() != first.Get("stream_id").Int() ||
		first.Get("keys.user_id").Str != alice.UserID || first.Get("keys.device_id").Str != alice.DeviceID ||
		first.Get("device_display_name").Str != current.Get("devices.0.device_display_name").Str ||
		!first.Get("keys.keys").IsObject() || !reflect.DeepEqual(first.Get("keys.keys").Value(), current.Get("devices.0.keys.keys").Value()) {
		t.Fatal("join does not agree with public device snapshot")
	}

	alice.MustJoinRoom(t, a, via)
	alice.MustJoinRoom(t, b, via)
	if snapshot().Get("stream_id").Int() != first.Get("stream_id").Int() {
		t.Fatal("another shared room advanced the device stream")
	}
	rename("private second name")
	change := next(alice, "private second name")
	if change.Get("stream_id").Int() <= first.Get("stream_id").Int() ||
		change.Get("prev_id.#").Int() != 1 || change.Get("prev_id.0").Int() != first.Get("stream_id").Int() {
		t.Fatal("first real change did not follow the joined device")
	}

	// The second user's local join is their first contact with this peer.
	other.MustJoinRoom(t, a, via)
	if next(other, "").Get("keys").Exists() {
		t.Fatal("keyless device acquired keys")
	}
}
