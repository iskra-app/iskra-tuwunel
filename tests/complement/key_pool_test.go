// Run with the pinned standalone tester described in docs/TESTING.md.
package tests

import (
	"encoding/base64"
	"fmt"
	"net/http"
	"sort"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/matrix-org/gomatrixserverlib/spec"
	"github.com/tidwall/gjson"
)

// A client on another server and one on the same server consume a single
// device's keys. Synthetic public records suffice to check the ordering,
// fallback usage and client notifications without starting an Olm session.
func TestIskraFederatedKeyPool(t *testing.T) {
	d := complement.Deploy(t, 2)
	defer d.Destroy(t)
	owner := d.Register(t, "hs1", helpers.RegistrationOpts{})
	local := d.Register(t, "hs1", helpers.RegistrationOpts{})
	remote := d.Register(t, "hs2", helpers.RegistrationOpts{})
	id := owner.MustCreateRoom(t, map[string]any{
		"preset": "public_chat",
		"initial_state": []map[string]any{{
			"type": "m.room.encryption", "state_key": "",
			"content": map[string]string{"algorithm": "m.megolm.v1.aes-sha2"},
		}},
	})
	for _, reader := range []*client.CSAPI{local, remote} {
		reader.MustJoinRoom(t, id, []spec.ServerName{d.GetFullyQualifiedHomeserverName(t, "hs1")})
	}
	const alg = "signed_curve25519"
	post := func(c *client.CSAPI, action string, body any) gjson.Result {
		t.Helper()
		res := c.MustDo(t, http.MethodPost, []string{"_matrix", "client", "v3", "keys", action}, client.WithJSONBody(t, body))
		return gjson.ParseBytes(client.ParseJSON(t, res))
	}
	send := func(kind, id, key string, count int64) {
		t.Helper()
		value := map[string]any{"key": key, "signatures": map[string]any{}}
		if kind == "fallback_keys" {
			value["fallback"] = true
		}
		res := post(owner, "upload", map[string]any{kind: map[string]any{alg + ":" + id: value}})
		n := res.Get("one_time_key_counts." + alg)
		if !n.Exists() || n.Int() != count {
			t.Fatalf("after %s upload got %v keys, want %d", kind, n.Raw, count)
		}
	}
	claim := func(reader *client.CSAPI, id string, fallback bool) {
		t.Helper()
		res := post(reader, "claim", map[string]any{"one_time_keys": map[string]any{
			owner.UserID: map[string]string{owner.DeviceID: alg},
		}})
		if len(res.Get("failures").Map()) != 0 {
			t.Fatal("key claim could not reach the other homeserver")
		}
		keys := res.Get("one_time_keys").Map()[owner.UserID].Map()[owner.DeviceID].Map()
		entry := keys[alg+":"+id]
		if len(keys) != 1 || !entry.Get("key").Exists() || entry.Get("fallback").Bool() != fallback {
			t.Fatalf("claim did not return exactly the expected %s key", id)
		}
	}
	check := func(stage string, count int64, unused bool) {
		t.Helper()
		res, _ := owner.MustSync(t, client.SyncReq{TimeoutMillis: "0"})
		n := res.Get("device_one_time_keys_count." + alg)
		list := res.Get("device_unused_fallback_key_types")
		if !n.Exists() || n.Int() != count || !list.IsArray() {
			t.Fatalf("%s: wrong sync counts or missing fallback list", stage)
		}
		if keys := list.Array(); (unused && (len(keys) != 1 || keys[0].Str != alg)) || (!unused && len(keys) != 0) {
			t.Errorf("%s: unexpected fallback usage, want unused=%t", stage, unused)
		}
	}

	const first = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
	const second = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"
	const reserve = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI"
	const replacement = "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAw"
	send("one_time_keys", "z", first, 1)
	send("one_time_keys", "a", second, 2)
	send("one_time_keys", "z", first, 2)
	send("fallback_keys", "spare", reserve, 2)
	check("uploads", 2, true)
	claim(remote, "z", false)
	check("oldest remote claim", 1, true)
	claim(local, "a", false)
	check("local claim", 0, true)
	claim(remote, "spare", true)
	check("remote fallback claim", 0, false)
	send("fallback_keys", "spare", reserve, 0)
	check("retry", 0, false)
	claim(local, "spare", true)
	check("reuse", 0, false)
	send("fallback_keys", "next", replacement, 0)
	check("rotation", 0, true)
	claim(remote, "next", true)
	check("new remote claim", 0, false)
}

// Compare the cost of checking a fully duplicated upload. Include the HTTP
// exchange and decoding, and verify that the pool never grows during retries.
func TestIskraDuplicateUploadCost(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	for _, size := range []int{32, 128} {
		user := d.Register(t, "hs1", helpers.RegistrationOpts{})
		keys := make(map[string]any, size)
		for i := 1; i <= size; i++ {
			var value [32]byte
			value[0] = byte(i)
			keys[fmt.Sprintf("signed_curve25519:%04d", i)] = map[string]any{
				"key": base64.RawStdEncoding.EncodeToString(value[:]), "signatures": map[string]any{},
			}
		}
		upload := func() {
			res := user.MustDo(t, http.MethodPost, []string{"_matrix", "client", "v3", "keys", "upload"},
				client.WithJSONBody(t, map[string]any{"one_time_keys": keys}))
			count := gjson.ParseBytes(client.ParseJSON(t, res)).Get("one_time_key_counts.signed_curve25519")
			if count.Int() != int64(size) {
				t.Fatalf("got %d held keys, want %d", count.Int(), size)
			}
		}
		upload()
		upload()
		var times [41]time.Duration
		for i := range times {
			start := time.Now()
			upload()
			times[i] = time.Since(start)
		}
		sort.Slice(times[:], func(i, j int) bool { return times[i] < times[j] })
		t.Logf("%d duplicate keys, median %s, p95 %s", size, times[20], times[38])
	}
}
