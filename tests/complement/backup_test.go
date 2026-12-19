// Standalone client checks on the pinned Complement tester. See docs/TESTING.md.
package tests

import (
	"fmt"
	"net/http"
	"net/url"
	"sort"
	"testing"
	"time"

	"github.com/matrix-org/complement"
	"github.com/matrix-org/complement/client"
	"github.com/matrix-org/complement/helpers"
	"github.com/tidwall/gjson"
)

const backupAlgorithm = "m.megolm_backup.v1.curve25519-aes-sha2"

func backupPath(parts ...string) []string {
	return append([]string{"_matrix", "client", "v3", "room_keys"}, parts...)
}

func backupMetadata() map[string]any {
	return map[string]any{"algorithm": backupAlgorithm, "auth_data": map[string]any{
		"public_key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "signatures": map[string]any{},
	}}
}

func newBackup(t *testing.T, c *client.CSAPI) string {
	t.Helper()
	res := c.MustDo(t, http.MethodPost, backupPath("version"), client.WithJSONBody(t, backupMetadata()))
	v := gjson.ParseBytes(client.ParseJSON(t, res)).Get("version")
	if v.Type != gjson.String || v.Str == "" {
		t.Fatal("missing backup version")
	}
	return v.Str
}

func backupKey() map[string]any {
	return map[string]any{
		"is_verified": true, "first_message_index": 0, "forwarded_count": 0,
		"session_data": map[string]string{"ciphertext": "YQ", "ephemeral": "Yg", "mac": "Yw"},
	}
}

// Exercise a client looking up the current version and reading an older one.
func TestIskraBackupVersion(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	c := d.Register(t, "hs1", helpers.RegistrationOpts{})
	other := d.Register(t, "hs1", helpers.RegistrationOpts{})
	old := newBackup(t, c)
	path := backupPath("version", old)
	read := func() gjson.Result {
		res := c.MustDo(t, http.MethodGet, path)
		return gjson.ParseBytes(client.ParseJSON(t, res))
	}
	metadata := read()
	for _, name := range []string{"version", "algorithm"} {
		change := backupMetadata()
		if name == "version" {
			change[name] = old + "1"
		} else {
			change[name] = "org.example.other"
		}
		res := c.Do(t, http.MethodPut, path, client.WithJSONBody(t, change))
		response := gjson.ParseBytes(client.ParseJSON(t, res))
		if res.StatusCode != 400 || response.Get("errcode").Str != "M_INVALID_PARAM" {
			t.Errorf("changing %s: expected 400 M_INVALID_PARAM, got status %d", name, res.StatusCode)
		}
		next := read()
		if next.Get("algorithm").Str != backupAlgorithm || next.Get("etag").Str != metadata.Get("etag").Str {
			t.Errorf("changing %s modified metadata", name)
		}
	}
	query := client.WithQueries(url.Values{"version": {old}})
	for _, suffix := range [][]string{{"keys"}, {"keys", "!test:hs1"}, {"keys", "!test:hs1", "abc"}} {
		missing := other.Do(t, http.MethodGet, backupPath(suffix...), query)
		err := gjson.ParseBytes(client.ParseJSON(t, missing))
		if missing.StatusCode != 404 || err.Get("errcode").Str != "M_NOT_FOUND" {
			t.Errorf("unknown backup, path length %d: wanted 404 M_NOT_FOUND, got status %d", len(suffix), missing.StatusCode)
		}
	}
	empty := c.MustDo(t, http.MethodGet, backupPath("keys"), query)
	rooms := gjson.ParseBytes(client.ParseJSON(t, empty)).Get("rooms")
	if !rooms.IsObject() || len(rooms.Map()) != 0 {
		t.Fatal("empty version should have no rooms")
	}
	keyPath := backupPath("keys", "!test:hs1", "abc")
	k := backupKey()
	wrote := c.MustDo(t, http.MethodPut, keyPath, query, client.WithJSONBody(t, k))
	wrote.Body.Close()
	stored := read()
	if stored.Get("count").Int() != 1 || stored.Get("etag").Str == metadata.Get("etag").Str {
		t.Fatal("key write did not update the count and change tag")
	}
	next := newBackup(t, c)
	stale := c.Do(t, http.MethodPut, keyPath, query, client.WithJSONBody(t, k))
	body := gjson.ParseBytes(client.ParseJSON(t, stale))
	if stale.StatusCode != 403 || body.Get("errcode").Str != "M_WRONG_ROOM_KEYS_VERSION" || body.Get("current_version").Str != next {
		t.Errorf("writing the obsolete version: wanted 403 with the current version, got status %d", stale.StatusCode)
	}
	oldSession := c.MustDo(t, http.MethodGet, keyPath, query)
	if gjson.ParseBytes(client.ParseJSON(t, oldSession)).Get("session_data.ciphertext").Str != "YQ" {
		t.Error("a version change lost the previous backup")
	}
}

// Warm reads of the same version. The measured interval includes client
// transport, parsing and checking that the requested data is present.
func TestIskraBackupReadCost(t *testing.T) {
	d := complement.Deploy(t, 1)
	defer d.Destroy(t)
	c := d.Register(t, "hs1", helpers.RegistrationOpts{})
	version := newBackup(t, c)
	query := client.WithQueries(url.Values{"version": {version}})
	rooms := make(map[string]any)
	for i := 0; i < 8; i++ {
		sessions := make(map[string]any)
		for j := 0; j < 64; j++ {
			sessions[fmt.Sprint(j)] = backupKey()
		}
		rooms[fmt.Sprintf("!room%d:hs1", i)] = map[string]any{"sessions": sessions}
	}
	res := c.MustDo(t, http.MethodPut, backupPath("keys"), query, client.WithJSONBody(t, map[string]any{"rooms": rooms}))
	if gjson.ParseBytes(client.ParseJSON(t, res)).Get("count").Int() != 512 {
		t.Fatal("wrong stored session count")
	}
	for _, tc := range []struct {
		name  string
		path  []string
		field string
	}{
		{"single", backupPath("keys", "!room7:hs1", "63"), "session_data.ciphertext"},
		{"room", backupPath("keys", "!room7:hs1"), "sessions.63.session_data.ciphertext"},
		{"all", backupPath("keys"), "rooms.!room7:hs1.sessions.63.session_data.ciphertext"},
	} {
		read := func() {
			t.Helper()
			data := c.MustDo(t, http.MethodGet, tc.path, query)
			if gjson.ParseBytes(client.ParseJSON(t, data)).Get(tc.field).Str != "YQ" {
				t.Fatal("expected an encrypted session")
			}
		}
		read()
		var times [41]time.Duration
		for i := range times {
			start := time.Now()
			read()
			times[i] = time.Since(start)
		}
		sort.Slice(times[:], func(i, j int) bool { return times[i] < times[j] })
		t.Logf("backup %s median %s p95 %s", tc.name, times[20], times[38])
	}
}
