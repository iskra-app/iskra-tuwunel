# Complement 306d9d22, federation_room_state_local_build_test.go.
# Its last loop requires client access to positionally rejected events.
# Keep the raw failure. Catch earlier failures even if the status stays
# "fail", including non-fatal assertions for missing or unexpected events.
# Input is the test's compact {Test, Output} JSONL from docker/lib/uwu.sh.
# Non-fatal assertions for an unexpected fetch or a wrong timeline.
/federation_room_state_local_build_test[.]go:(97|103|118|534|536):/ { mismatch++ }
/server[.]go:126:|unexpected request/ { mismatch++ }
/client[.]go:.*GET .*\/messages.* => 200 OK/ { history++ }
/client[.]go:.*GET .*\/state\/m[.]room[.]member\/.* => 200 OK/ { members++ }
/client[.]go:.*GET .*\/event\// {
    reads++
    if ($0 !~ / => 404 Not Found/) mismatch++
}
/federation_room_state_local_build_test[.]go:549: .*MustDo GET .*\/event\/.*returned non-2xx code: 404 Not Found .*M_NOT_FOUND/ { denied++ }
END {
    if (mismatch || history != 1 || members != 2 || reads != 1 || denied != 1) {
        print "TestGapFillingDeepChain differed from the documented client denial." > "/dev/stderr"
        exit 1
    }
}
