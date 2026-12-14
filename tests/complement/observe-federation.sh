#!/bin/bash
# Run inside a disposable Complement tester. See docs/TESTING.md.
# Read the client-visible state even when the original test calls FailNow
# before its final assertions. Preserve the test sources and exit status.
set -euo pipefail

cd /usr/src/complement
# The two insertion points below belong to Complement 306d9d22.
sha256sum --check --quiet <<'SUMS'
9668e2f994f6bde02aa9ef3f3fd7f59d1218900587410ee0ab9c5bf2000d114d  tests/federation_room_get_missing_events_test.go
b4e4930d83b7f09f7626caa01edd0cccb7a58674011f78d6a53c61f05e0108fc  tests/federation_room_event_auth_test.go
SUMS

# Register the reads before each test's first failing assertion. Go runs
# these defers before the peer stops and the deployment is destroyed.
cat >/tmp/check-member <<'GO'
	defer func() {
		res := alice.MustDo(t, "GET", []string{"_matrix", "client", "v3", "rooms", roomID, "state"})
		defer res.Body.Close()
		for _, ev := range must.ParseJSON(t, res.Body).Array() {
			if ev.Get("type").Str == spec.MRoomMember && ev.Get("state_key").Str == bob {
				original := ev.Get("event_id").Str == bobOriginalJoinEvent.EventID()
				t.Logf("readback: original_join=%t", original)
				if !original {
					t.Error("readback: current membership changed")
				}
				if ev.Get("content.displayname").Str != "" {
					t.Error("readback: unexpected membership display name")
				}
				return
			}
		}
		t.Error("readback: membership missing")
	}()
GO

cat >/tmp/check-events <<'GO'
	defer func() {
		for _, event := range []struct{ name, id string }{
			{"outlier", outlierEvent.EventID()},
			{"first", sentEvent1.EventID()},
			{"second", sentEvent2.EventID()},
		} {
			res := alice.Do(t, "GET", []string{"_matrix", "client", "v3", "rooms", testRoomID, "event", event.id})
			res.Body.Close()
			t.Logf("readback: %s HTTP %d", event.name, res.StatusCode)
			if res.StatusCode != 404 {
				t.Error("readback: expected HTTP 404")
			}
		}
	}()
GO

sed '899r /tmp/check-member' tests/federation_room_get_missing_events_test.go >/tmp/member.go
sed '229r /tmp/check-events' tests/federation_room_event_auth_test.go >/tmp/events.go
cat >/tmp/observe.json <<'JSON'
{"Replace":{
    "tests/federation_room_get_missing_events_test.go": "/tmp/member.go",
    "tests/federation_room_event_auth_test.go": "/tmp/events.go"
}}
JSON

# Keep event content, identifiers and server logs out of the report.
go test -overlay=/tmp/observe.json -json -parallel=1 -count=1 -timeout=3m \
    -tags=conduwuit_blacklist \
    -run='^(TestCorruptedAuthChain|TestInboundFederationRejectsEventsWithRejectedAuthEvents)$' ./tests |
    jq -r 'select(.Test) |
        if (.Output // "" | contains("readback: ")) then
            [.Test, (.Output | split("readback: ")[1] | rtrimstr("\n"))] | @tsv
        elif .Action == "fail" or .Action == "pass" or .Action == "skip" then
            [.Test, .Action] | @tsv
        else empty end'
