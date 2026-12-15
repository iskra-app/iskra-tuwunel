// Standalone test for the pinned Complement tester. See docs/TESTING.md.
// All Olm accounts and private material live only in this test process.
package tests

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib/spec"
	"github.com/tidwall/gjson"
	"maunium.net/go/mautrix/crypto/canonicaljson"
	"maunium.net/go/mautrix/crypto/goolm/account"
	"maunium.net/go/mautrix/crypto/olm"
	"maunium.net/go/mautrix/crypto/signatures"
	"maunium.net/go/mautrix/id"
)

const olmAlgorithm = "m.olm.v1.curve25519-aes-sha2"

type olmTestDevice struct {
	*client.CSAPI
	account *account.Account
	signing id.Ed25519
	curve   id.Curve25519
	since   string
}

func (d *olmTestDevice) keysAPI(t *testing.T, action string, body any) gjson.Result {
	t.Helper()
	res := d.MustDo(t, http.MethodPost, []string{"_matrix", "client", "v3", "keys", action}, client.WithJSONBody(t, body))
	return gjson.ParseBytes(client.ParseJSON(t, res))
}

func (d *olmTestDevice) sign(t *testing.T, obj map[string]any) map[string]any {
	t.Helper()
	raw, err := canonicaljson.Marshal(obj)
	if err != nil {
		t.Fatal("canonicalizing public device data")
	}
	signature, err := d.account.Sign(raw)
	if err != nil {
		t.Fatal("signing public device data")
	}
	obj["signatures"] = map[string]any{d.UserID: map[string]string{"ed25519:" + d.DeviceID: string(signature)}}
	return obj
}

func (d *olmTestDevice) verify(t *testing.T, obj gjson.Result) {
	t.Helper()
	ok, err := signatures.VerifySignatureJSON(json.RawMessage(obj.Raw), id.UserID(d.UserID), d.DeviceID, d.signing)
	if err != nil || !ok {
		t.Fatal("public key signature did not verify for this device")
	}
}

func (d *olmTestDevice) publish(t *testing.T) map[string]map[string]any {
	t.Helper()
	a, err := account.NewAccount()
	if err != nil {
		t.Fatal("creating ephemeral Olm account")
	}
	d.account = a
	d.signing, d.curve, err = a.IdentityKeys()
	if err != nil || a.GenOneTimeKeys(1) != nil || a.GenFallbackKey() != nil {
		t.Fatal("creating device keys")
	}
	device := d.sign(t, map[string]any{
		"user_id": d.UserID, "device_id": d.DeviceID,
		"algorithms": []string{olmAlgorithm, "m.megolm.v1.aes-sha2"},
		"keys":       map[string]string{"curve25519:" + d.DeviceID: string(d.curve), "ed25519:" + d.DeviceID: string(d.signing)},
	})
	signed := func(keys map[string]id.Curve25519, fallback bool) map[string]map[string]any {
		if len(keys) != 1 {
			t.Fatal("expected exactly one generated public key")
		}
		result := make(map[string]map[string]any)
		for name, key := range keys {
			value := map[string]any{"key": key}
			if fallback {
				value["fallback"] = true
			}
			result["signed_curve25519:"+name] = d.sign(t, value)
		}
		return result
	}
	keys, err := a.OneTimeKeys()
	if err != nil {
		t.Fatal("reading public one-time key")
	}
	spare := signed(a.FallbackKey(), true)
	d.keysAPI(t, "upload", map[string]any{"device_keys": device, "one_time_keys": signed(keys, false), "fallback_keys": spare})
	a.MarkKeysAsPublished()
	_, d.since = d.MustSync(t, client.SyncReq{TimeoutMillis: "0"})
	return spare
}

func (d *olmTestDevice) checkIdentity(t *testing.T, peer *olmTestDevice) {
	t.Helper()
	res := d.keysAPI(t, "query", map[string]any{"device_keys": map[string][]string{peer.UserID: {peer.DeviceID}}})
	device := res.Get("device_keys").Map()[peer.UserID].Map()[peer.DeviceID]
	peer.verify(t, device)
	keys := device.Get("keys").Map()
	if device.Get("user_id").Str != peer.UserID || device.Get("device_id").Str != peer.DeviceID ||
		keys["curve25519:"+peer.DeviceID].Str != string(peer.curve) || keys["ed25519:"+peer.DeviceID].Str != string(peer.signing) {
		t.Fatal("federation returned a different device identity")
	}
}

// Deliver a real encrypted dummy through the remote homeserver. The
// recipient must decrypt and recover the expected identities and content.
func (d *olmTestDevice) deliver(t *testing.T, peer *olmTestDevice, tx string, send, recv olm.Session) olm.Session {
	t.Helper()
	payload, err := canonicaljson.Marshal(map[string]any{
		"sender": d.UserID, "recipient": peer.UserID, "keys": map[string]any{"ed25519": d.signing},
		"recipient_keys": map[string]any{"ed25519": peer.signing}, "type": "m.dummy", "content": map[string]any{},
	})
	if err != nil {
		t.Fatal("serializing Olm payload")
	}
	kind, body, err := send.Encrypt(payload)
	if err != nil || (recv == nil && kind != id.OlmMsgTypePreKey) || (recv != nil && kind != id.OlmMsgTypeMsg) {
		t.Fatal("unexpected Olm message type or encryption error")
	}
	event := map[string]any{"algorithm": olmAlgorithm, "sender_key": d.curve,
		"ciphertext": map[string]any{string(peer.curve): map[string]any{"type": kind, "body": string(body)}}}
	req := map[string]any{"messages": map[string]any{peer.UserID: map[string]any{peer.DeviceID: event}}}
	resp := d.MustDo(t, http.MethodPut, []string{"_matrix", "client", "v3", "sendToDevice", "m.room.encrypted", tx}, client.WithJSONBody(t, req))
	resp.Body.Close()
	for deadline := time.Now().Add(10 * time.Second); time.Now().Before(deadline); {
		sync, next := peer.MustSync(t, client.SyncReq{Since: peer.since, TimeoutMillis: "1000"})
		peer.since = next
		for _, ev := range sync.Get("to_device.events").Array() {
			if ev.Get("sender").Str != d.UserID || ev.Get("type").Str != "m.room.encrypted" {
				continue
			}
			content := ev.Get("content")
			box := content.Get("ciphertext").Map()[string(peer.curve)]
			if content.Get("algorithm").Str != olmAlgorithm || content.Get("sender_key").Str != string(d.curve) ||
				box.Get("type").Type != gjson.Number || box.Get("type").Int() != int64(kind) || box.Get("body").Str == "" {
				t.Fatal("incorrect to-device envelope")
			}
			wire := box.Get("body").Str
			if recv == nil {
				recv, err = peer.account.NewInboundSessionFrom(&d.curve, wire)
				if err != nil {
					t.Fatal("opening inbound Olm session")
				}
			}
			plain, err := recv.Decrypt(wire, kind)
			if err != nil || !bytes.Equal(plain, payload) || recv.ID() != send.ID() {
				t.Fatal("Olm round trip failed")
			}
			return recv
		}
	}
	t.Fatal("encrypted to-device event did not arrive")
	return nil
}

// Both homeservers participate in key lookup, claim and two-way delivery.
// The same fallback must support two distinct sessions even across a retry.
func TestIskraOlmDelivery(t *testing.T) {
	d := complement.Deploy(t, 2)
	defer d.Destroy(t)
	if synapse := os.Getenv("ISKRA_EXPECT_SYNAPSE"); synapse != "" {
		if synapse != "hs1" && synapse != "hs2" {
			t.Fatal("ISKRA_EXPECT_SYNAPSE must be hs1 or hs2")
		}
		httpClient := http.Client{Transport: d.RoundTripper(), Timeout: 10 * time.Second}
		for _, hs := range []string{"hs1", "hs2"} {
			want := "Tuwunel"
			if hs == synapse {
				want = "Synapse"
			}
			res, err := httpClient.Get("https://" + hs + "/_matrix/federation/v1/version")
			if err != nil {
				t.Fatalf("cannot identify %s", hs)
			}
			server := gjson.ParseBytes(client.ParseJSON(t, res)).Get("server")
			if res.StatusCode != http.StatusOK || server.Get("name").Str != want || server.Get("version").Str == "" {
				t.Fatalf("expected %s on %s", want, hs)
			}
			t.Logf("%s runs %s %.100q", hs, want, server.Get("version").Str)
		}
	}
	owner := &olmTestDevice{CSAPI: d.Register(t, "hs1", helpers.RegistrationOpts{})}
	sender := &olmTestDevice{CSAPI: d.Register(t, "hs2", helpers.RegistrationOpts{})}
	room := owner.MustCreateRoom(t, map[string]any{
		"preset": "public_chat",
		"initial_state": []map[string]any{{
			"type": "m.room.encryption", "state_key": "",
			"content": map[string]string{"algorithm": "m.megolm.v1.aes-sha2"},
		}},
	})
	sender.MustJoinRoom(t, room, []spec.ServerName{d.GetFullyQualifiedHomeserverName(t, "hs1")})
	spare := owner.publish(t)
	sender.publish(t)
	sender.checkIdentity(t, owner)
	owner.checkIdentity(t, sender)

	const alg = "signed_curve25519"
	sessions := make(map[string]bool)
	for i := 0; i < 3; i++ {
		response := sender.keysAPI(t, "claim", map[string]any{"one_time_keys": map[string]any{owner.UserID: map[string]string{owner.DeviceID: alg}}})
		keys := response.Get("one_time_keys").Map()[owner.UserID].Map()[owner.DeviceID].Map()
		if len(keys) != 1 || len(response.Get("failures").Map()) != 0 {
			t.Fatal("expected one remotely claimed key")
		}
		for keyID, obj := range keys {
			owner.verify(t, obj)
			expected, isSpare := spare[keyID]
			if isSpare != (i != 0) || obj.Get("fallback").Bool() != isSpare {
				t.Fatal("expected the one-time key followed by two fallback claims")
			}
			curve := id.Curve25519(obj.Get("key").Str)
			if isSpare && curve != expected["key"] {
				t.Fatal("the stored fallback key changed")
			}
			outbound, err := sender.account.NewOutboundSession(owner.curve, curve)
			if err != nil || sessions[string(outbound.ID())] {
				t.Fatal("expected a fresh outbound session")
			}
			sessions[string(outbound.ID())] = true
			inbound := sender.deliver(t, owner, fmt.Sprintf("pre-%d", i), outbound, nil)
			if i == 0 && owner.account.RemoveOneTimeKeys(inbound) != nil {
				t.Fatal("retiring consumed one-time key")
			}
			owner.deliver(t, sender, fmt.Sprintf("reply-%d", i), inbound, outbound)
		}

		if i == 1 {
			owner.keysAPI(t, "upload", map[string]any{"fallback_keys": spare})
			sync, next := owner.MustSync(t, client.SyncReq{Since: owner.since, TimeoutMillis: "0"})
			owner.since = next
			unused := sync.Get("device_unused_fallback_key_types")
			if !unused.IsArray() || len(unused.Array()) != 0 {
				t.Error("an identical retry reported the used fallback as unused")
			}
			count := sync.Get("device_one_time_keys_count." + alg)
			if count.Type != gjson.Number || count.Int() != 0 {
				t.Error("the used one-time key was still counted")
			}
		}
	}
}
