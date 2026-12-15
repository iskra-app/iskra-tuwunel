# Fork testing record

## Build and run

The workspace pins MSRV 1.91.1. CI additionally runs stable and nightly. Use the locked graph and the same feature set on both sides of a comparison. The following focused commands cover the Matrix model and an existing HTTP hierarchy/cache integration fixture. The latter builds the server with a small feature set and creates a fresh RocksDB and loopback listener.

```sh
cargo +stable test --locked -p tuwunel_matrix --lib
cargo +stable test --locked --no-default-features -p tuwunel_service --lib rooms::spaces::
cargo +stable test --locked --no-default-features -p tuwunel \
  --test hierarchy_depth_first --test hierarchy_cache_authority --test hierarchy_room_type
cargo +stable build --locked --profile test --no-default-features -p tuwunel --bin tuwunel
cargo +nightly fmt --all -- --check
cargo +stable clippy --locked --profile test --no-default-features -p tuwunel \
  --test hierarchy_depth_first --test hierarchy_cache_authority --test hierarchy_room_type
```

For the full CI configuration, use the [Bake targets](development/testing/bake.md) and [test vectors](development/testing/matrix.md). The [integration test fixtures](../src/main/tests) start real services. The [acceptance workflows](../.github/workflows/acceptance.yml) exercise external applications. Repeat focused regressions with defaults or all features on Linux before claiming parity across builds.

### Native federation checks

```sh
cargo +stable test --locked --no-default-features -p tuwunel \
  --test auth_chain_distinct --test federation_room_event_binding --test state_local_build \
  --test federation_prev_event_room --test federation_rejected_prev
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 \
  cargo +stable test --locked --no-default-features -p tuwunel_service --lib rooms::event_handler::
```

On Apple Silicon at `731fa9dbb`, the [local state fixture](../src/main/tests/state_local_build.rs) stopped twice with OS error 35 during the `corrupt-chain-cache` case, once in the group and once alone. Setting only `TUWUNEL_DB_POOL_MAX_WORKERS=64` let all 20 cases complete. The fixture now sets that cap on each test server. It boots a fresh server for each case in the same process. No deployment defaults changed.

## Complement

Use the repository's [local runner](development/testing/complement.md), with Linux Docker, Bash 4.2+, Buildx, Git, sha1sum and zstd. The host Docker socket is used to launch isolated homeservers. The [tester Dockerfile](../docker/Dockerfile.complement) pins matrix-construct/complement at `306d9d22fefd6f9d1d86a8c04544908379d1dc7c`. This is Tuwunel's fork of [matrix-org/complement](https://github.com/matrix-org/complement). Save the Docker image IDs and the server Git SHA when comparing results. Debian testing and nightly are rolling inputs.

```sh
# Once per test Docker daemon
docker buildx create --name owo --driver docker-container \
  --driver-opt default-load=true \
  --buildkitd-flags '--allow-insecure-entitlement network.host' --bootstrap

# The default vector is x86_64. On native ARM64 Linux set these for build AND run.
# export rust_target=aarch64-unknown-linux-gnu sys_target=aarch64-v8-linux-gnu
CI=true docker/bake.sh complement-tester complement-testee

# Keep filtered runs separate from the checked-in full-suite expectation.
mkdir -p target/complement-spaces
complement_results_dir=target/complement-spaces complement_baseline_gate=0 \
  docker/complement.sh '^TestClientSpacesSummary$'

# Full run on the same pair of images
mkdir -p target/complement-full
complement_results_dir=target/complement-full complement_baseline_gate=0 docker/complement.sh
git diff --no-index -- tests/complement/results.jsonl target/complement-full/results.jsonl
```

A different result produces a nonzero diff. Inspect the first failed assertion in `logs.jsonl`, the peer assignment, build tags, enabled features and server logs. Run the same case at the common base before assigning the change to this fork. Repeat with the same build before classifying a result as flaky. A Go skip, a test excluded by the runner's pattern and an architectural non-applicability decision have different meanings. [Runner defaults](../docker/complement.sh) · [Mixed-server procedure](development/testing/complement.md#interoperability-runs-heterogeneous-homeservers)

### Published upstream control

The [optional Bake file](../docker/complement-upstream.hcl) puts the released upstream binary into the repository's Complement environment. It pins the manifest digest to the image whose OCI revision matches the fork point. The tester, test definitions and temporary homeserver configuration are shared with the source build. The release executable can have different features and optimization from a locally compiled test binary.

```sh
# Run after building complement-tester. Select the same system vector.
# ARM64: export sys_targets='["aarch64-v8-linux-gnu"]' sys_target=aarch64-v8-linux-gnu
docker_dir="$PWD/docker" docker buildx bake --builder owo --allow=network.host \
  -f docker/bake.hcl -f docker/complement-upstream.hcl complement-upstream
cargo_profile=release rust_toolchain=published rust_target=native feat_set=upstream \
  complement_baseline_gate=0 complement_results_dir=target/complement-upstream-spaces \
  bash docker/complement.sh '^TestClientSpacesSummary$'
```

On macOS this run used a separate Colima profile with a Linux ARM64 Docker daemon, Buildx 0.39.1 and Homebrew Bash for the outer runner. Start the profile before running the build and test commands above. On this host the active Docker context belongs to a different project.

```sh
colima start --profile iskra-tuwunel --cpu 4 --memory 6 --disk 24 --activate=false
export DOCKER_HOST="unix://$HOME/.colima/iskra-tuwunel/docker.sock"
export sys_target=aarch64-v8-linux-gnu rust_target=aarch64-unknown-linux-gnu
export sys_targets='["aarch64-v8-linux-gnu"]'
# The tester listens on the VM. Give the homeservers its docker0 gateway.
export COMPLEMENT_HOSTNAME_RUNNING_COMPLEMENT="$(docker network inspect bridge \
  --format '{{(index .IPAM.Config 0).Gateway}}')"
```

Use Bash 4.2 or newer for `docker/complement.sh`. This checkout's isolated Buildx configuration is under `target/complement-docker`. Set `DOCKER_CONFIG="$PWD/target/complement-docker"` to reuse its builder. It sets `cliPluginsExtraDirs` to Homebrew's `lib/docker/cli-plugins` directory. Pass the same callback address to both runs. In this VM `host.docker.internal` resolved to the Mac at `192.168.5.2`, while the tester listened inside the Linux guest. Selecting `172.17.0.1` made the room-v12 federation fixture pass. Update the checked-in expectation only when deliberately accepting a new full baseline.

## Inherited baseline

The [upstream result file](https://github.com/matrix-construct/tuwunel/blob/1df609fe379e49e688a83806e296a9b2cf472b32/tests/complement/results.jsonl) last changed before the fork at `2dd38c063d2f00fbc8c1a0eb499ae64f442fddac` (2026-11-18). The table counts rows from the file at the [fork point](UPSTREAM.md), including intermediate Go subtest groups.

| Stored Complement records | Rows | Pass | Fail | Skip |
| --- | ---: | ---: | ---: | ---: |
| Top-level records | 230 | 200 | 30 | 0 |
| Records with a slash in the test name | 637 | 535 | 94 | 8 |
| Total | 867 | 735 | 124 | 8 |

`TestSync` and `TestSync/parallel` each occur with two different outcomes in the file. It omits the Go package field. The [upstream report](https://github.com/matrix-construct/tuwunel/blob/1df609fe379e49e688a83806e296a9b2cf472b32/docs/development/compliance/complement.md) groups 229 distinct top-level names into 199 passing, 9 partly passing and 21 failing. Neither counting method measures flakiness. The raw stored delta against upstream at the fork point is zero. Counts of flaky and configuration-inapplicable cases are unknown.

```sh
git show 1df609fe3:tests/complement/results.jsonl | jq -s \
  'group_by([(.Test | contains("/")), .Action]) |
   map({subtest: (.[0].Test | contains("/")), action: .[0].Action, count: length})'
```

### Failure triage

The corrected local run reproduced all 30 failed top-level records and their nested outcomes. The index gives the first observable mismatch or failed prerequisite for each group. A timeout alone leaves its underlying cause open. Assertion locations refer to the [pinned Complement source](https://github.com/matrix-construct/complement/tree/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests).

| Failed top-level names (omit the `Test` prefix) | Initial assessment and next evidence |
| --- | --- |
| ClientSpacesSummary | Non-space child links, suggested-only child state and page contents diverge. See the four focused results below. |
| PartialStateJoin | Upstream fetches full state during join. [55 leaf cases](#reduced-join-responses-and-background-state-recovery) fail at the same join helper in the later fork run. Assess their downstream expectations once the partial-state precondition is met. [MSC inventory](development/compliance/msc.md) |
| MSC4242JoinLeaveRejoinPublicRoom, MSC4242JoinPublicRoomWithRejectedStateDAGEvents, MSC4242RejectionCascadesOnRejoin, MSC4242RejoinMergesOldAndNewStateDAGBranches | Join rejects the experimental state-DAG room version. |
| MSC3389RedactionPreservesPlainRelation, MSC3389RedactionPreservesRelation, MSC3757OwnedState | Room creation rejects the proposal-specific versions. The inventory identifies MSC4354 as the successor to MSC3757. |
| ThreadSubscriptions, MSC4308ThreadSubscriptionsSlidingSync | The unstable subscription request returns HTTP 404. Creating a subscription is also a prerequisite for the Sliding Sync cases. |
| ThreadedReceipts | The expected sync update times out in the thread-notification fixture. Trace the receipt and notification projections separately. |
| DeviceListUpdates, DeviceListsUpdateOverFederationOnRoomJoin | The local and remote last-room departures time out waiting for the sync update. The federation join case times out waiting for the device-list notification at the peer. |
| MSC4429ProfileUpdates | Several fixtures cannot set their status field (`M_BAD_JSON`). The initial-sync fixture times out waiting for the requested fields. Verify proposal revisions and field shape. |
| ArchivedRoomsHistory, MessagesOverFederation | The archived initial sync returns unexpected state. Federated backfill returns zero of the twenty expected matching events. |
| FilterMessagesByRelType, EventRelationships, FederatedEventRelationships | The filtered page contains an unrelated message. Both experimental MSC2836 relationship requests return HTTP 404. |
| CorruptedAuthChain, InboundFederationRejectsEventsWithRejectedAuthEvents | [Focused federation results](#inbound-federation-and-rejected-events) show an early per-event error in v10 and a missing timeline successor in v12. |
| OutboundFederationEventSizeGetMissingEvents, OutboundFederationIgnoresMissingEventWithBadJSONForRoomVersion6 | The fixtures time out waiting for a peer or sync observation. The first divergent state remains unverified. |
| MembersLocal, RemotePresence, Sync | The expected presence updates do not arrive within the sync window. Check producer, audience, delivery and configuration for local and federated membership. |
| MembershipOnEvents | Returned events omit expected unsigned membership information across the tested membership transitions. |
| Registration, UnknownEndpoints | Registration returns a different UIA status at `apidoc_register_test.go:312`. Review the flow and configuration. The unsupported method on key query returns HTTP 404 where the suite expects 405. |

Complement-crypto has 26 passing top-level records and 24 passing / 5 skipped subtest records. The separate Complemau file has 29 passing / 5 failing top-level records and 61 passing / 2 failing subtest records. Keep these distinct from the main suite. [Crypto](../tests/complement-crypto/results.jsonl) · [Complemau](../tests/complement/complemau/results.jsonl)


## Measurements on 2026-12-13

- **Native build.** Apple Silicon, rustc 1.98.1. The locked Matrix library suite ran 269 passing tests with 2 ignored. A local no-default-features server built in the test profile and reported version 2.1.0.
- **Upstream control.** The published ARM64 binary carried OCI revision `1df609fe379e49e688a83806e296a9b2cf472b32`. The tester image ID was `sha256:5e2432ca14f917aae7331b154bd6436bff509dfa7c5a032f1209eb194d0a608f` and the testee image ID was `sha256:19b7510c09309f49664c5b7c49d42ffecf1d0f5d3fba22eec11dca2d0468c487`. One of five `TestClientSpacesSummary` subtests passed (`max_depth`), four failed and none were skipped. This matches the stored group. The failed parent accounts for the fifth failure row in the runner summary.
- **Focused failures.** The whole-graph and redacted-link responses contained R5, reached through ordinary room R2. The pagination assertion encountered an unexpected room on a limited page. In the suggested-only response the root carried a non-suggested child link in `children_state`. The independent traversal defect has its own acceptance criterion in the [roadmap](ROADMAP.md). [Pinned test source](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/room_hierarchy_test.go)
- **Full upstream control.** The guest gateway restored 22 passing top-level tests on the same pair of images. With the default callback the result was 178 pass / 52 fail at top level. With the guest gateway it was **200 pass / 30 fail** at top level and **535 pass / 94 fail / 8 skip** among nested records. All 867 output rows matched the stored suite byte for byte (SHA-256 `070dbef5da7d34da07843000c1afa3b4a465f0094ed41ac6e752f58f5a789dc3`). Reproduce with the published-control command above, omit its test filter and set `complement_results_dir=target/complement-upstream-routed`. The matching `results.jsonl`, assertion log and runtime archive are in that directory. The earlier unrouted run is in `target/complement-upstream-full`.
- **Fork regression.** The [HTTP fixture](../src/main/tests/hierarchy_depth_first.rs) failed against the original traversal on its first ordering assertion. With the patch, it passed a single five-room response, the same response paged in batches of two, and a cyclic graph with competing paths to a room at the depth limit. The existing hierarchy cache-authority test and all 14 selected service tests passed. Nightly rustfmt and stable Clippy for both HTTP targets completed successfully.
- **Full fork run.** The standard ARM64 Bake testee (nightly, test profile, all features) built from the patched sources had image ID `sha256:dc301f951efa74110b2cee7444fb195d99cde692002d1a0e484e46e980c84f5f`. With the same tester and gateway, `target/complement-fork-full/results.jsonl` matched both the upstream control and checked-in baseline byte for byte. The counts mask one observable improvement. Upstream's pagination subtest stopped on the first page with unexpected R2 (line 325 of the pinned test). The fork passed the first-page assertion, then returned unexpected R5 on the second page (line 344). R5 also appeared in the whole-graph and redacted-link cases. The suggested-only case still returned an extra link in the root summary.

To reproduce the failing ordering assertion, copy only `src/main/tests/hierarchy_depth_first.rs` into a checkout of the fork point and run the `hierarchy_depth_first` test there. On a static tree of two nested spaces with one child each, the old route returns both sibling spaces before either child. The patched route returns the first space's child immediately after that space, including across a page boundary.

### Child links on ordinary rooms

At `93699143c`, a direct HTTP request for an ordinary room with a valid child event returned two rooms. With the fix, the room remains visible, its `children_state` is empty, and reading the raw state event still returns the link. The [HTTP regression](../src/main/tests/hierarchy_room_type.rs) checks ordinary and custom room types, links from a real space, and the same distinction in Sliding Sync lists. The [federation fixture](../src/main/tests/hierarchy_cache_authority.rs) checks that a peer's non-space summary cannot supply child entries to the cache. Four integration tests and 14 space-service tests passed.

The testee image was `sha256:d351f8492dd8da1739a80ac4647e2edfe34e61a1206848efce7a75c523cd39ee` (ARM64, nightly, test profile, all features). Using the same tester and guest gateway, the [full suite](../tests/complement/results.jsonl) recorded **738 pass / 121 fail / 8 skip**. Of 867 rows, exactly three changed from fail to pass: `TestClientSpacesSummary/query_whole_graph`, `pagination` and `redact_link`. The top-level counts stayed at 200 pass / 30 fail because `suggested_only` still fails. The raw run is in `target/complement-nonspace-full`. Its result file has SHA-256 `8a40eea78280e21df56a4b9f995e97de74df19af47d7e1f1072474873c01999c`.

Separate runs of `^TestClientSpacesSummary$` reproduced one passing subtest before the change and four after it. Their reports are in `target/complement-nonspace-before` and `target/complement-nonspace-after`.

## Measurements on 2026-12-14

### Suggested child links

At `883908f77`, the [HTTP fixture](../src/main/tests/hierarchy_depth_first.rs) found two links in a nested space where the request asked for the one suggested link. Traversal already skipped the other link. The [client](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv1roomsroomidhierarchy) and [federation](https://spec.matrix.org/v1.19/server-server-api/#get_matrixfederationv1hierarchyroomid) handlers now filter the owned summary before selecting children. This also covers rooms at the depth limit. The cache and outbound federation requests still use full summaries.

Run the three native hierarchy targets and the space service tests above. The client fixture alternates filtered, unrestricted and filtered requests at depth zero. The signed federation fixture checks the root state, accessible children and inaccessible IDs with public and private rooms. The service test checks that a missing or false flag excludes the link and that a retained event keeps its raw JSON.

The separate `^TestClientSpacesSummary$` run in `target/complement-suggested-focused` passed all five subtests and the parent. The earlier run in `target/complement-nonspace-after` failed the suggested-only assertion.

All five HTTP tests and 14 service tests passed on the locked no-default-features build. The ARM64 Bake testee (nightly, test profile, all features) had image ID `sha256:e34b972bb120fb4a280cb487b63dfc424662065d20783a9cdbd804a0927be5ef`. With the same tester and guest gateway, the [full run](../tests/complement/results.jsonl) recorded **740 pass / 119 fail / 8 skip**. This includes 201 pass / 29 fail at top level and 539 pass / 90 fail / 8 skip among nested records. Only `TestClientSpacesSummary/suggested_only` and its parent changed, both from fail to pass. The local artifacts are in `target/complement-suggested-full`. The SHA-256 of `results.jsonl` is `28ae9e33d4cca1687790c3f31b74eb21388db4c5ff0e9f67e57f4cc9e2d18e87`.

### Hierarchy pagination parameters

At `7216723c3`, the [HTTP fixture](../src/main/tests/hierarchy_depth_first.rs) got HTTP 200 on `from=bad`. The [parser test](../src/service/rooms/spaces/tests.rs) showed that `_1_3_false` decoded to an empty list of previously returned rooms. The client handler dropped parse errors and the parser silently discarded invalid room IDs.

The [Matrix endpoint](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv1roomsroomidhierarchy) requires a positive page size and lists unknown continuations as a reason for HTTP 400. The regression checks `M_INVALID_PARAM` for blank, malformed and partially corrupted cursors, a zero limit and changes to depth or suggestion filtering. It then reuses the original continuation with a larger page size and checks the remaining room. The service tests also cover an overflowing ID, empty list entries, zero in the stored limit and the existing valid encodings.

The [pinned Ruma request](https://github.com/matrix-construct/ruma/blob/bfffcf752801584db43b2b8d883d8b3ac4042454/crates/ruma-client-api/src/space/get_hierarchy.rs) treats an empty string as an omitted parameter under the workspace's compatibility features. The client handler checks the query for an explicit `from=` when Ruma supplies no cursor. Both plain and percent-encoded parameter names are covered. This is stricter than [Synapse's empty-string handling](https://github.com/element-hq/synapse/blob/4d589545f7c2128c8f62b3dab1080f00e8d2f8b6/synapse/handlers/room_summary.py#L250-L273). An empty string cannot represent a page issued by this server.

Validation is syntactic. Synapse stores a pagination session. This fork keeps its existing stateless format, so it cannot establish that the server issued an otherwise valid token for this requester and root. The traversal checks visibility on each request. The separate [admin handler](../src/api/admin/rooms/hierarchy.rs) still treats a parse error as a first-page request.

The locked no-default-features build passed all six HTTP tests, 14 service tests and Clippy on the HTTP targets. Nightly rustfmt passed. All three tests in `hierarchy_depth_first` passed again on fresh databases. The ARM64 Bake testee (nightly, test profile, all features) had image ID `sha256:6fd0b6c5f524b47ab94afdb603f65f89efe91ce128488a0eea643337d7297a8f`. Using the same tester and gateway, `target/complement-cursor-full/results.jsonl` matched the suggested-only run and the checked-in expectation byte for byte. Against the upstream control, four hierarchy subtests and the parent changed from fail to pass. All other outcomes stayed the same.

### Inbound federation and rejected events

On 2026-12-14, the two unmodified tests failed on both the published upstream control (`1df609fe3`) and the fork (`731fa9dbb`). Each fixture uses one homeserver and a Complement peer. The ARM64 tester, gateway, release control and all-features debug image are the ones recorded above. The fork's full run and focused run agree. Release and debug logs have different levels of detail.

| Fixture | First divergence on the fork | Additional client read on both builds |
| --- | --- | --- |
| [TestCorruptedAuthChain](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_room_get_missing_events_test.go#L649-L929), room v10 | The transaction returns HTTP 200 with a per-event `M_NOT_FOUND`. The test stops at line 900 before its state check. | The current membership event ID still equals the initial join ID. The display name remains empty. |
| [TestInboundFederationRejectsEventsWithRejectedAuthEvents](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_room_event_auth_test.go#L30-L262), room v12 | The second rejected predecessor has no local state. The peer reports unexpected history and state requests. The following regular message never arrives within the five-second sync window. | Client event lookup returns HTTP 404 for the outlier and both messages that name it in their auth events. |

**v10.** The [incoming handler](../src/service/rooms/event_handler/handle_incoming_pdu.rs) checks the pushed event's authorization dependencies before walking previous events. In the debug log the [auth fetch](../src/service/rooms/event_handler/fetch_auth.rs) reaches membership event E, then D, C and B. B is unavailable. The [stored dependency check](../src/service/rooms/event_handler/handle_outlier_pdu.rs) fails for C, D and E in turn. The handler returns early, before the fixture's expected missing-history and state requests. [Matrix v10](https://spec.matrix.org/v1.19/rooms/v10/#authorization-rules) requires authorization checks. The [transaction response](https://spec.matrix.org/v1.19/server-server-api/#put_matrixfederationv1sendtxnid) permits a per-PDU error within HTTP 200, which the [route](../src/api/federation/send.rs) reports. The result establishes a difference in the test's expected processing path. The original state-resolution scenario remains untested on this path.

**v12.** The power-level change fails authorization. The [outlier check](../src/service/rooms/event_handler/handle_outlier_pdu.rs) returns before saving that event. A subsequent dependency lookup requests it again and receives 404. The outlier and both messages that depend on it then fail with missing evidence. [Room v12](https://spec.matrix.org/v1.19/rooms/v12/#authorization-rules) implies the create event from the room ID and disallows rejected auth entries.

The later regular message references the second message through `prev_events`. It passes the initial auth check and is retained as an outlier. Its predecessor has no [state snapshot](../src/service/rooms/event_handler/state_at_incoming.rs), the [local walk](../src/service/rooms/event_handler/state_local_build.rs) reports an absent ancestor and the peer returns 404 for the [fallback](../src/service/rooms/event_handler/upgrade_outlier_pdu.rs). Timeline admission stops before positional authorization.

The [Matrix rejection rule](https://spec.matrix.org/v1.19/server-server-api/#rejection) allows independently authorized successors to reference rejected predecessors. A rejected state change must leave prior state intact. [Synapse](https://github.com/element-hq/synapse/blob/4d589545f7c2128c8f62b3dab1080f00e8d2f8b6/synapse/storage/databases/main/events.py#L4054) associates a rejected event with its preceding state. The open question here is how to recover verified predecessor state while keeping *unavailable* evidence distinct from a definitive denial. The client observations cover only these fixtures and this point in time. They establish neither restart behavior nor general safety.

#### Reproduction

Use the [Colima settings](#published-upstream-control) above, including the callback address. Run with Bash 4.2 or newer. Keep the two unmodified reports separate from the extra reads.

```sh
cases='^(TestCorruptedAuthChain|TestInboundFederationRejectsEventsWithRejectedAuthEvents)$'
complement_baseline_gate=0 complement_results_dir=target/complement-fed-731fa9dbb \
  bash docker/complement.sh "$cases"
cargo_profile=release rust_toolchain=published rust_target=native feat_set=upstream \
  complement_baseline_gate=0 complement_results_dir=target/complement-fed-upstream \
  bash docker/complement.sh "$cases"
```

The [observer](../tests/complement/observe-federation.sh) runs inside a disposable tester on a dedicated local Docker daemon. It checks both source hashes and uses a Go build overlay to add deferred client reads before teardown. It leaves the original assertions, test sources and CI expectations intact. Both diagnostic runs exited 1, as the original failures remain. Check for four observations as well as both test results. A missing observation is inconclusive.

```sh
suffix="debian--testing-slim--$sys_target"
tester="complement-tester--$suffix"
fork="complement-testee--test--nightly--$rust_target--all--$suffix"
control="complement-testee--release--published--native--upstream--$suffix"
observer_status=0
for image in "$fork" "$control"; do
  echo "$image"
  docker run --pull=never --rm -i --network=host \
    -v /var/run/docker.sock:/var/run/docker.sock \
    -e COMPLEMENT_HOSTNAME_RUNNING_COMPLEMENT -e COMPLEMENT_TESTEE_CAP_ADD=SYS_NICE \
    -e COMPLEMENT_RUN_ID="readback${RANDOM}" -e COMPLEMENT_BASE_IMAGE="$image" \
    --entrypoint=/bin/bash "$tester" -s < tests/complement/observe-federation.sh || observer_status=$?
done
test "$observer_status" -eq 0
```

The [native checks](#native-federation-checks) passed all three integration targets, including the 20 local state cases, and 83 event-handler tests. They exercise related invariants independently of the two failed Complement cases.

## Measurements on 2026-12-15

### Successors of rejected events

On top of `6f9c4c52b`, the change introducing [rejected_prev.rs](../src/service/rooms/event_handler/rejected_prev.rs) recovers the state of a known accepted ancestor across a linear sequence of hard auth rejections. Compare the [original failures](#inbound-federation-and-rejected-events), the [Matrix rejection rule](https://spec.matrix.org/v1.19/server-server-api/#rejection) and [Synapse's association with prior state](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/storage/databases/main/events.py#L4056-L4057).

Before the change, the [native regression](../src/main/tests/federation_rejected_prev.rs) failed to deliver the successor. A second case exposed a missing distinction between an unavailable auth reference and an already denied one. After the change, all five [integration targets and 83 handler tests](#native-federation-checks) passed. The fixture checks a bad signature, a changed body, an inconsistent ID, unavailable evidence and a user who joined too late. It verifies HTTP 404 for the denials, an unchanged room state and a single visible successor even after a retry. The same test closes and reopens the database in separate processes between denial and delivery. Stable Clippy for the five targets and nightly rustfmt passed.

```sh
git log -1 --diff-filter=A --format=%H -- src/service/rooms/event_handler/rejected_prev.rs
CI=true docker/bake.sh complement-testee
cases='^(TestInboundFederationRejectsEventsWithRejectedAuthEvents|TestCorruptedAuthChain|TestEventAuth|TestPowerLevels|TestMSC4297StateResolutionV2_1.*)$'
complement_baseline_gate=0 complement_results_dir=target/complement-fed-verified \
  bash docker/complement.sh "$cases"
complement_baseline_gate=0 complement_results_dir=target/complement-rejected-full \
  bash docker/complement.sh
```

The ARM64 testee used nightly, the test profile and all features, image `sha256:1e1d5e3993be8643b557a9a7ad6c6780c3b1f2358c75dab222f1f42f279ef859`. The [full suite](../tests/complement/results.jsonl) produced **744 pass / 118 fail / 8 skip**. It has 202 pass / 28 fail at top level and 542 pass / 90 fail / 8 skip among nested records. SHA-256 of `results.jsonl` is `88a81a958c6405aac332e2a2dc387e852098d127a7b14c29fe02e3063f09c842`.

The only changed group was `TestInboundFederationRejectsEventsWithRejectedAuthEvents`. The regular message reached sync and the peer's three event lookups all returned 404. Those three checks now run to completion, increasing the row count from 867 to 870. The separate v10 `TestCorruptedAuthChain` still receives an early per-event error. Independent review remains open for [production use](SECURITY.md#hard-rejection-and-missing-evidence).

### State across a history gap

The [v10 test](../tests/complement/federation_state_test.go) uses one local client and two users on the same Complement peer. One peer user updates their profile twice. The other sends a message whose own auth references are available. A gap in its history requires a [state_ids](https://spec.matrix.org/v1.19/server-server-api/#get_matrixfederationv1state_idsroomid) request. The test verifies requests for the snapshot, the second profile and its dependency. Only the availability of the first profile change varies between runs. The test also sends an independent message with known history and inspects the local client's sync and membership.

On the published control `1df609fe3` and the fork at `528761bf6`, the peer received success and the client saw both messages even when the first profile was unavailable. The [native regression](../src/service/rooms/event_handler/fetch_state/tests.rs) reproduced the cause. The fetch returned only the create and member events. State assembly used that subset even though a topic was also listed.

The [recovery path](../src/service/rooms/event_handler/fetch_state.rs) now requires one verified result per distinct advertised state ID. It compares sorted borrowed IDs, releases both lists before building the map and retains the original checks for the room, create event and conflicting keys. The extra work is one sort of references during federation fallback. It adds no network requests or persistent data. A peer can still omit IDs from its answer entirely. [Synapse's missing-predecessor recovery](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/federation_event.py#L1498-L1539) can continue with a warning if it has the predecessor but lacks some state. This fork defers admission when a named state event is unavailable, at a possible cost in delivery time.

Use the [dedicated Docker daemon](#published-upstream-control) and callback settings. The command adds a separate Go test to a disposable tester. Set `COMPLEMENT_BASE_IMAGE` to the [published control](#reproduction) to repeat the original failure. The added test stays separate from the pinned suite and its counters.

```sh
suffix="debian--testing-slim--$sys_target"
export COMPLEMENT_BASE_IMAGE="complement-testee--test--nightly--$rust_target--all--$suffix"
docker run --pull=never --rm -i --network=host \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -e COMPLEMENT_HOSTNAME_RUNNING_COMPLEMENT -e COMPLEMENT_TESTEE_CAP_ADD=SYS_NICE \
  -e COMPLEMENT_BASE_IMAGE -e COMPLEMENT_RUN_ID="iskra${RANDOM}" \
  --entrypoint=/bin/bash "complement-tester--$suffix" -euo pipefail -c '
    cd /usr/src/complement
    cat > tests/iskra_test.go
    go test -json -parallel=1 -count=1 -timeout=3m -tags=conduwuit_blacklist \
      -run="^TestIskraFetchedState$" ./tests |
      jq -r "select(.Test and (.Action == \"pass\" or .Action == \"fail\" or .Action == \"skip\")) | [.Test,.Action] | @tsv"
  ' < tests/complement/federation_state_test.go
```

In the change adding the test (`git log -1 --diff-filter=A --format=%H -- tests/complement/federation_state_test.go`), both cases passed on the ARM64 nightly all-features test image `sha256:ce1dc17af87766977591ff2987cf7028c0f377f83c3d568ffbc1ff21d045adc0`. The incomplete case returned a per-event error, preserved the original member ID and delivered only the independent message. The complete case delivered both messages. The locked [native handler tests](#native-federation-checks) passed all 84 cases, including recovery when a missing ID becomes available. Nightly rustfmt, gofmt and `cargo +stable clippy --locked --profile test --no-default-features -p tuwunel_service --lib --tests` passed.

The [full run](#successors-of-rejected-events) with `complement_results_dir=target/complement-state-ids-full` yielded the same SHA-256 and all 870 results as `528761bf6` (744 pass / 118 fail / 8 skip). The original `TestCorruptedAuthChain` failure remains visible.

### Device tracking between two sync tokens

The [client route](../src/api/client/keys/get_key_changes.rs) always returned an empty `left` at `89443c4ea`. The [native HTTP fixture](../src/main/tests/device_list_departures.rs) failed after the second departure. The [separate Complement case](../tests/complement/device_departures_test.go) reproduced the missing user on the published control and `89443c4ea`, on a single server and across two servers. Each side recovered its own tokens. Each checked the first departure, the last departure, both departures together and an empty interval.

Run the [disposable tester command](#state-across-a-history-gap) with `-run="^TestIskraKeyChanges$"` and input `tests/complement/device_departures_test.go`. Use the same image and gateway for both subtests. The native case also covers a ban, rejoining, an invitation declined without joining, membership after departure, a plaintext room and a real update to the device change stream.

```sh
cargo +stable test --locked --no-default-features -p tuwunel --test device_list_departures
cargo +stable clippy --locked --profile test --no-default-features -p tuwunel --test device_list_departures
```

The first revision of `src/service/users/device_lists.rs` passed both subtests, covering 16 interval reads on the all-features Linux ARM64 testee (manifest `724fe150ddab6c31702cb5f5632d0399ad10814d016882d48377ac183e8d528a`). Identify the commit with `git log -1 --diff-filter=A --format=%H -- src/service/users/device_lists.rs`. On macOS the native test and the `sync_join_detection`, `sync_lazy_members_device_lists`, `sync_v5_device_extensions` and `device_list_change_record` targets passed. The fixture also rejects an unrelated former member's device update from before the caller joined and preserves the caller's own updates after leaving.

The stock runner with `'^(TestDeviceListUpdates|TestDeviceManagement|TestUploadKeyIdempotency)$'` gave 17 passing rows and three failures. Both leave cases in the separate sync path and their parent still failed. The additional case above runs independently of the baseline.

[Matrix](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3keyschanges) distinguishes changes to keys from the end of encrypted-room sharing. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/rest/client/keys.py#L378-L404) computes changes from the earlier position through the present. The fork uses both ends of the requested interval. A later departure from the second room must leave a repeated query for the first interval unchanged.

### Device departures in incremental sync

The [classic contract](https://spec.matrix.org/v1.19/client-server-api/#e2e-extensions-to-sync) and accepted [MSC4543](https://github.com/matrix-org/matrix-spec-proposals/blob/e0a9359671ada422a37fd73515dd3c76800e80cf/proposals/4543-sliding-sync-extension-e2ee.md#device-lists) use `device_lists.left` when users stop sharing encrypted rooms. MSC4543 supersedes [MSC3884](https://github.com/matrix-org/matrix-spec-proposals/pull/3884). The fixture uses the [MSC4186](https://github.com/matrix-org/matrix-spec-proposals/pull/4186) endpoint `/_matrix/client/unstable/org.matrix.simplified_msc3575/sync` with `extensions.e2ee.enabled`. [Synapse's E2EE handler](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/sliding_sync/extensions.py#L393-L442) calculates changes from the previous position independently of room selection.

At `c70b4f265`, the [HTTP fixture](../src/main/tests/device_list_departures.rs) failed on the missing classic departure. The two stock `TestDeviceListUpdates/when_leaving_a_room_with_*` cases timed out. For both accounts the fixture now drives classic sync, a Sliding Sync list and a separate E2EE connection without lists. It distinguishes leaving the first room from leaving the last, and checks a later member, rejoining, a ban, a declined invitation, plaintext rooms and overlapping key updates.

```sh
git log -1 -S 'pub departure_watch:' --format=%H -- src/service/sync/mod.rs
cargo +stable test --locked --no-default-features -p tuwunel_service --lib sync::tests:: -- --test-threads=2
cargo +stable test --locked --no-default-features -p tuwunel_api_client --lib sync:: -- --test-threads=2
cargo +stable test --locked --no-default-features -p tuwunel \
  --test device_list_departures --test sync_join_detection --test sync_lazy_members_device_lists \
  --test sync_v5_device_extensions --test device_list_change_record --test sync_v5_rescinded_invite \
  --test sync_left_foreign_count --test sync_left_foreign_state
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-devices-focused \
  bash docker/complement.sh '^(TestDeviceListUpdates|TestDeviceManagement|TestUploadKeyIdempotency)$'
```

On macOS, 54 service tests and 99 client API tests passed. All nine tests across the eight HTTP targets passed, including a retry after a lost response and `/keys/changes` using the crypto connection's positions. The service tests also verify that a live watch leaves the CBOR representation unchanged.

On Linux ARM64 the all-features nightly testee (manifest `d8edef4f75fad5358eb274f9189fb3904f06e1d99020893caa5edb903e6d5183`) passed all 20 stock rows, including both previously failing cases and their parent. The independent single-server and two-server [key changes checks](#device-tracking-between-two-sync-tokens) passed again.

The [full run](#successors-of-rejected-events) using `complement_results_dir=target/complement-devices-full` yielded **747 pass / 115 fail / 8 skip**. Top-level records were 203 pass / 27 fail. Nested records were 544 pass / 88 fail / 8 skip. Exactly the same three rows changed from fail to pass compared with `c70b4f265`. The output SHA-256 was `5c3415719fa207ae5f75489c5172c271c01694d252b595489cb578df96953ff1`. After shortening three local names in the classic handler and formatting a test, stable Clippy for the eight targets, nightly rustfmt and the HTTP departure fixture passed.

### State at the start of an archived timeline

At `85849a4d7`, the pinned `TestArchivedRoomsHistory/timeline_has_events/initial_sync` failed at `sync_archive_test.go:214` with unexpected state. The [native case](../src/main/tests/sync_left_foreign_count.rs) reproduced the fault. The filtered timeline already contained the expected message and topic. The legacy state also carried the new topic, which did not exist before the first returned message.

[Matrix sync](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3sync) defines separate boundaries for `state` and `state_after`. [Synapse's full sync](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/sync.py#L1750-L1798) selects the first event of the delivered batch and bounds the archived end state at departure. The [fork implementation](ARCHITECTURE.md#filtered-archived-timelines) uses its own existing event-to-snapshot associations.

```sh
git log -1 -S 'async fn archive_window(' --format=%H -- src/api/client/sync/v3/left.rs
cargo +stable test --locked --no-default-features -p tuwunel --jobs 2 \
  --test sync_left_foreign_count --test sync_left_foreign_state --test sync_full_state \
  --test sync_history_visibility --test sync_state_after_corruption \
  --test sync_v5_rescinded_invite --test device_list_departures
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-archive-focused \
  bash docker/complement.sh '^(TestArchivedRoomsHistory|TestGappedSyncLeaveSection|TestLeaveEventInviteRejection|TestLeaveEventVisibility|TestLeftRoomFixture|TestOlderLeftRoomsNotInLeaveSection|TestRoomForget|TestSyncFilter|TestSyncLeaveSection|TestCumulativeJoinLeaveJoinSync|TestFederationSlidingSyncReInviteAfterLeave)$'
```

The Linux ARM64 testee (all features, nightly, manifest `37da31d69bf7104ce317580499cfc75ec1bcd8b64df425c3c12f8ac048ae7c61`) returned 36 pass / 0 fail / 1 skip across the eleven groups. The pinned [Complement fixture](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/csapi/sync_archive_test.go#L300-L305) explicitly skips empty incremental sync. On macOS all eight native tests above passed. The extended native test independently checks that a zero-limit incremental sync includes the leave event and the last pre-departure topic. For limits 0, 1 and 50 a fully filtered timeline still supplies a cursor. Following it via `/messages` exposed neither later messages nor later topics. Nightly rustfmt and stable Clippy passed.

The [full run](#successors-of-rejected-events) using `complement_results_dir=target/complement-archive-full` yielded **750 pass / 112 fail / 8 skip**. Top-level records were 204 pass / 26 fail. Nested records were 546 pass / 86 fail / 8 skip. Only `TestArchivedRoomsHistory/timeline_has_events/initial_sync` and its two parents changed from fail to pass compared with `85849a4d7`. The output SHA-256 was `3c62d54e184229d634ba321a2c59c92c98f1085a7d5d1c7d4820caeff2b3f6c4`.

### First device update on a federated join

The [device list contract](https://spec.matrix.org/v1.19/server-server-api/#device-management) includes the first room with a new subscribing server. The [pinned Complement test](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_device_list_update_test.go#L174-L233) skips Synapse and Dendrite. See the [Synapse issue](https://github.com/matrix-org/synapse/issues/11374) and [discussion of this behavior](https://github.com/element-hq/synapse/pull/16875#issuecomment-1923446390). At `1cc3fef51` the local device had no uploaded keys and the peer timed out. The [independent fixture](../tests/complement/device_join_test.go) reproduced the timeout after an upload and rename.

Run the [disposable tester command](#state-across-a-history-gap) with `-run="^TestIskraDeviceJoin$"` and input `tests/complement/device_join_test.go`. The peer compares the first update with a signed device query. A second join to the same room and a second shared room precede an actual rename, whose previous stream ID must still match. A second local account enters the resident room without uploaded keys.

```sh
git log -1 -S 'async fn notify_device_join' --format=%H -- src/service/users/keys.rs
cargo +stable test --locked --no-default-features -p tuwunel_service \
  --config 'profile.test.package.tuwunel_service.debug=0' --lib --jobs 1 -- \
  users:: membership::join:: sending::data::tests:: sending::sender::select::device_changes:: --test-threads=2
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-join-ordered \
  bash docker/complement.sh '^(TestDeviceListUpdates|TestDeviceListsUpdateOverFederation|TestDeviceListsUpdateOverFederationOnRoomJoin|TestDeviceManagement|TestUploadKey|TestUploadKeyIdempotency|TestUploadKeyIdempotencyOverlap|TestUserAppearsInChangedDeviceListOnJoinOverFederation)$'
```

The ARM64 Linux nightly testee with all features (`6141050d34bd75648086f57cc847f708b8f976e4c581ee80d4614777d0c91c7a`) passed all 35 rows in the eight groups. The [stock image](../docker/Dockerfile.complement) explicitly enables device-name federation. The independent case passed twice. For its second run add `-e COMPLEMENT_SHARE_ENV_PREFIX=ISKRA_TEST_HS_ -e ISKRA_TEST_HS_TUWUNEL_ALLOW_DEVICE_NAME_FEDERATION=false` to the tester. Both the EDU and the signed inventory returned the device ID in place of its private name. On macOS all 100 selected service tests passed, including a [two-device join, membership ordering and the encrypted-only option](../src/service/users/tests/device_join.rs).

The first version queued the update asynchronously. The initial peer test passed, but the next change in both connectivity tests included a delayed update for the first user at `federation_device_list_update_test.go:158`. A [bounded wait for the accepting server](ARCHITECTURE.md#device-tracking-on-first-contact) restored both tests. The [queue test](../src/service/sending/data/tests.rs) checks that the wait leaves unacknowledged rows in place and observes an acknowledgement before or during a wait. Rerunning the three federation groups `^(TestDeviceListsUpdateOverFederation|TestDeviceListsUpdateOverFederationOnRoomJoin|TestUserAppearsInChangedDeviceListOnJoinOverFederation)$` gave 5 pass / 0 fail.

With `complement_skip=''` on those three groups, the separately excluded `TestDeviceListsUpdateOverFederation/stopped_server` timed out at line 164. The receiving client read 12 sync responses over 50 seconds. Delivery retries from the restarted sender logged DNS lookup failures for the stopped peer. This extra run (4 pass / 2 fail including the parent) is outside the standard baseline.

The standard full run on 2026-12-15 (`complement_results_dir=target/complement-join-full`, ARM64 Linux, same image and skips as the preceding standard run) recorded 751 pass / 111 fail / 8 skip. Only `TestDeviceListsUpdateOverFederationOnRoomJoin` changed, from fail to pass. That gives 205 pass / 25 fail for top-level rows and 546 pass / 86 fail / 8 skip for subtests. Of 229 distinct group names, 204 passed (89.1%), six were mixed and 19 failed. The SHA-256 of `results.jsonl` was `2492d574f1c6ef7ccfc00f2923148923580d5eae033d1b681034c97e4a1e2cd9`.

### Federation delivery across restarts

Two [device-list scenarios](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_device_list_update_test.go#L58-L166) and [to-device delivery](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_to_device_test.go#L18-L113) stop the receiving server. The double restart starts the sender first. Docker temporarily removes the stopped container's name. With the [normal three-day negative DNS minimum](../src/core/config/network.rs), a lookup in that interval can outlive the entire 30 or 50 second test. The sender in the failed fork run retried its active transaction but still could not resolve `hs2`. [The upstream exclusion](https://github.com/matrix-construct/tuwunel/commit/104c3c875) records the intermittent restart race.

On 2026-12-15 at `e7c99dbd9`, the unchanged stopped-server device-list test timed out on both the [published control](#published-upstream-control) and the nightly fork. With just the negative minimum set to zero, it passed on both. Disabling the cache entirely also passed on the fork. The first to-device run on the old fixture passed good and interrupted connectivity and timed out after the double restart. With just the negative minimum changed, both entire groups passed twice (8/8 each). The effect depends on when the first DNS lookup races the restart.

For the comparison, use the [disposable tester](#state-across-a-history-gap) without copying in a new test file. Set `-e COMPLEMENT_SHARE_ENV_PREFIX=ISKRA_TEST_HS_` on the tester and pass each setting as `-e ISKRA_TEST_HS_TUWUNEL_DNS_MIN_TTL_NXDOMAIN=0` or `-e ISKRA_TEST_HS_TUWUNEL_DNS_CACHE_ENTRIES=0`. Use `-run='^TestDeviceListsUpdateOverFederation$/^stopped_server$'` for the isolated case. Build the old image from the commit above for its original defaults.

The [fixture](../docker/Dockerfile.complement) keeps caching enabled and honors the resolver's negative TTL. Its first transient retry uses a five-second grace. The [sender](../src/service/sending/sender/wake.rs) can add almost another grace period of jitter. The previous 15-second setting allowed up to 29 seconds against a 30-second to-device timeout. The [Matrix transaction contract](https://spec.matrix.org/v1.19/server-server-api/#transactions) requires retrying pending transactions. [Synapse](https://element-hq.github.io/synapse/latest/usage/configuration/config_documentation.html#federation) also separates destination backoff from individual requests. These tests check eventual delivery, without measuring transaction ID reuse. Server defaults, queue persistence, test timeouts and assertions are unchanged.

```sh
CI=true docker/bake.sh complement-testee
for run in first second third; do
  complement_baseline_gate=0 complement_results_dir="target/complement-dns-$run" \
    bash docker/complement.sh '^(TestToDeviceMessagesOverFederation|TestDeviceListsUpdateOverFederation)$'
done
complement_baseline_gate=0 complement_results_dir=target/complement-dns-full \
  bash docker/complement.sh
```

All three focused runs passed all eight rows with identical files (`ce0547ccda1a832ed36685ac3378e9aefe8acac399fba9608e104406c315fafa`). Each used the ARM64 Linux nightly all-features testee with manifest `ad6afc81dbc307cdb1ef43fda82485247edebd8e801275ace8f51d5b30a063c3`. All three newly included checks also passed in the full run. During concurrent native compilation, `TestMSC4297StateResolutionV2_1_starts_from_empty_set` stopped at `v12_test.go:1096` with HTTP 408 after 240.14 seconds. The failure preceded the final state assertion. The resulting 753 pass / 112 fail / 8 skip file (`bc1f46c2a4a5274cbf958fbb173924ac64e91419dcb0f81d900e55c4f5a6d640`) was excluded from the reference results.

Without concurrent compilation the same image passed all nine rows for `^(TestMSC4297StateResolutionV2_1_starts_from_empty_set|TestDeviceListsUpdateOverFederation|TestToDeviceMessagesOverFederation)$`. A second full run (`target/complement-dns-clean`) gave 754 pass / 111 fail / 8 skip. Comparing multisets of (test name, outcome) retained all 870 earlier rows and added three passes. Top-level results stayed at 205 pass / 25 fail. Of 643 subtests, 549 passed, 86 failed and eight were skipped. The three additions are new coverage. The number of fully passing groups stayed at 204 of 229. SHA-256 of `results.jsonl` was `3723bc904412c93e0c277f4ffcaa6df3d9d8ce8cdfe1b36453aa75236ee8d96a`.

### Shared history on a remote rejoin

After the last local user leaves, their server may miss messages that a later member can read under [shared history visibility](https://spec.matrix.org/v1.19/client-server-api/#room-history-visibility). Synapse's [backfill handler](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/federation.py#L240-L448) considers multiple backward extremities on a read. The [local timeline](ARCHITECTURE.md#filling-the-gap-before-a-remote-rejoin) uses an append position and a separate range for older prepends, so the gap has to be placed between the existing history and the rejoin. The [stock test](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/csapi/room_messages_test.go#L353-L484) sent 20 messages during the absence. The first-join cases passed but the rejoining user received none of the 20 at `4532ef973`.

The [two-server fixture](../tests/complement/rejoined_history_test.go) checks the exact event order in both small and large pages, and direct event reads before and after a receiver restart. A second member leaves permanently. Their last accessible message must stay readable, and they must not see the gap or the message after the rejoin. A `joined` room and a room switching to `joined` during the absence keep all seven intervening messages private. Run the [disposable tester command](#state-across-a-history-gap) with `-run="^TestIskraRejoinedHistory$"` and input `tests/complement/rejoined_history_test.go`. On the [published control](#published-upstream-control) and the pre-change fork, the two privacy cases passed. For gaps of 7 and 50 events the `shared` cases returned only 2 messages instead of 9 and 52. This held at both page sizes (2 and 50). Direct reads returned HTTP 404 instead of 200, even after restart.

```sh
git log -1 --format=%H -- src/service/rooms/timeline/rejoin.rs
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel_service --config 'profile.test.package.tuwunel_service.debug=0' \
  --lib --jobs 1 -- rooms::event_handler:: rooms::timeline:: membership::join:: rooms::state_accessor::user_can:: --test-threads=2
cargo +stable clippy --locked --no-default-features -p tuwunel_service --tests --jobs 1 --profile test
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test device_list_change_record --test device_key_read_errors --test device_key_removal --test federation_left_room --test federation_membership_refusal \
  --test device_list_departures --test sync_lazy_members_device_lists --test appservice_txn
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-gap-focused \
  bash docker/complement.sh '^Test(MessagesOverFederation|GetMissingEventsGapFilling|InboundCanReturnMissingEvents|FetchHistorical.*|SharedHistoryAfterLeaving|LeaveEventVisibility|JoinFederatedRoom.*|MSC4284PolicyServer|MSC4297StateResolutionV2_1.*|InboundFederationRejectsEventsWithRejectedAuthEvents|SendJoinPartialStateResponse|RoomMessagesLazyLoading.*|DeviceListsUpdateOverFederationOnRoomJoin)$'
```

On macOS, all 239 selected service tests passed. The [four new tests](../src/service/rooms/timeline/rejoin/tests.rs) check scrambled ordering, exact and excessive windows, disjoint paths, event shape, signature and positional membership failures. The signed fixture drops a staged write and verifies no placement or predecessor marker survives. It commits the same path, checks both positions and their state, then confirms that a second placement is refused. All eight HTTP targets passed. Run these without libtest arguments because some targets parse the server's command line. Stable Clippy on the service test targets reported only the existing manifest notices about nightly Cargo lints. Nightly rustfmt passed on the changed Rust files.

The all-features nightly Linux ARM64 image (manifest `6a087a66185bfed9afe5d3d8706e61bf5aebecfefda9eebceb09576958423bed`) passed 43 out of 43 focused rows, including the stock 20-message rejoin. All four independent cases passed, with 9 and 52 messages in order for the returning user, and only the original history available to the member who stayed away. The previously hidden messages in the two restrictive cases remained hidden.

The [full run](#complement) with `complement_baseline_gate=0 complement_results_dir=target/complement-gap-full bash docker/complement.sh` produced 757 pass / 108 fail / 8 skip on 873 rows. There were 206 pass and 24 fail at the top level, and 551 pass / 84 fail / 8 skip below it. Of 229 groups, 205 passed, 5 had mixed results and 19 failed. The only changes from `4532ef973` were the rejoin, its nested request-limit case and `TestMessagesOverFederation` moving to pass. SHA-256 of `results.jsonl` was `1e859872962726e0f49084c6852e73e6e2835da64d0858218fe3f8927c940486`.

### Pending message visibility

[Client event reads](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3roomsroomideventeventid) require permission and use HTTP 404 when an event is unavailable. The [federation checks](https://spec.matrix.org/v1.19/server-server-api/#checks-performed-on-receipt-of-a-pdu) include authorization against the state before an event. [Synapse's client filter](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/visibility.py#L432-L453) normally excludes outliers and has a separate case for the requesting user's own membership.

The [service test](../src/service/rooms/state_accessor/user_can/tests.rs) uses a world-readable room. At `3d2eebeb7` the first assertion failed. It expects no visibility for a pending message. The same test distinguishes a damaged position from an absent one, then checks the backfilled copy of the message. A second test gave two membership events the same key. Initially both were readable. Only the installed event should be visible. The [peer test](../tests/complement/pending_message_test.go) checks the observable transition from pending to accepted using signed transactions against a disposable room. Use the [standalone command](#state-across-a-history-gap) with `-run="^TestIskra(PendingMessageVisibility|InstalledAndRejectedState)$"` and input `tests/complement/pending_message_test.go`.

```sh
git log -1 -S 'pending_messages_do_not_inherit_public_visibility' --format=%H -- src/service/rooms/state_accessor/user_can/tests.rs
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel_service --config 'profile.test.package.tuwunel_service.debug=0' \
  --lib --jobs 1 -- rooms::state_accessor::user_can:: rooms::event_handler:: rooms::timeline::rejoin:: --test-threads=2
cargo +stable clippy --locked --no-default-features -p tuwunel_service --tests --jobs 1 --profile test
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test state_local_build --test sync_history_visibility --test peek_events_visibility --test federation_room_event_binding \
  --test federation_rejected_prev --test federation_prev_event_room --test federation_timestamp_access --test sticky_events
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-vis-focused \
  bash docker/complement.sh '^Test(GapFilling.*|FetchHistorical.*|MessagesOverFederation|GetMissingEventsGapFilling|InboundCanReturnMissingEvents|SharedHistoryAfterLeaving|LeaveEventVisibility|RoomMessagesLazyLoading.*|InboundFederationRejectsEventsWithRejectedAuthEvents|MSC4284PolicyServer|RoomEvent.*|Sticky.*|MSC4354.*|RoomContext.*|ArchivedRoomsHistory|EventVisibility.*|RoomReadMarkers|MSC4297StateResolutionV2_1.*)$'
```

The native suite passed all 104 selected service tests and all eight HTTP targets. The position test now checks a negative backfill count and a damaged mapping. Both visibility entry points reject the unplaced message. The checked variant distinguishes an unreadable position from an absent one. Stable Clippy reported only the existing manifest notices about the nightly Cargo feature. Nightly rustfmt, gofmt and Bash syntax checks passed. ShellCheck reported the same 13 diagnostics on the shared runner as before the change.

Both the [published control](#published-upstream-control) and `3d2eebeb7` returned HTTP 200 for the pending message twice, before and after the predecessor arrived. It had yet to be processed again. The initial sync interval correctly omitted it, and a private read receipt returned HTTP 404. The fixture then resends the original event, checks HTTP 200 for both the read and the receipt, and compares the two event IDs in sync order.

#### Rejected events in the deep-chain test

[Matrix rejection](https://spec.matrix.org/v1.19/server-server-api/#rejection) allows an authorized successor while withholding a rejected event from clients. [TestGapFillingDeepChain](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_room_state_local_build_test.go#L420-L555) in the pinned Complement fork checks a ban, an attempted rejoin, three unauthorized messages and the remaining history. It verifies all allowed events in the timeline, the membership after the ban and a different user's successful join. Its final loop also requires HTTP 200 on a client read for each rejected event. The server follows the rejection rule. The original loop remains in the suite and its failure is recorded.

The [extra check](../tests/complement/check-gap-visibility.awk) runs after the ordinary result comparison for this pinned failure. It requires the history and both membership reads to succeed. It rejects a timeline mismatch, an unexpected request, an extra event read or a failure other than the documented HTTP 404 at the final loop. Review it when changing the Complement pin. The separate `TestIskraInstalledAndRejectedState` checks direct reads of accepted state from a remote join, a ban, a rejected membership between two rejected messages, and an authorized successor. It also checks the exact incremental sync and current membership.

The published control returned HTTP 200 on all three rejected events in the independent test. A build checking only non-state events still returned HTTP 200 for the rejected membership. The final image (`sha256:235dc4d6166ee543a1dfb36eefad9e74c91fc913572c258df09cef2ba5d736c0`) passed both independent tests. All three denials had HTTP 404 and `M_NOT_FOUND`. Creation, installed membership, the ban and the authorized successor were readable by ID, and the incremental sync contained only the ban and the successor.

The focused run produced 57 passes, one failure and the existing skip for the empty incremental archive. The guard accepted the actual deep-chain log and rejected the intermediate build where the client first read the rejected membership successfully. It also rejected 15 synthetic variations covering missing requests, earlier non-fatal assertions, a second event read, a different failure site or the wrong status or error code.

```sh
LC_ALL=C grep -F '"Test":"TestGapFillingDeepChain"' target/complement-vis-focused/logs.jsonl \
  | awk -f tests/complement/check-gap-visibility.awk
complement_baseline_gate=0 complement_results_dir=target/complement-vis-full \
  bash docker/complement.sh
cmp tests/complement/results.jsonl target/complement-vis-full/results.jsonl
```

The ARM64 nightly all-features run on `3d2eebeb7` with this visibility change returned 756 passes, 109 failures and 8 skips across 873 records. The only status change was `TestGapFillingDeepChain` from pass to fail. The guard passed on the full log as well. The 230 parent rows had 205 passes and 25 failures. The 643 subtest rows stayed at 551 passes, 84 failures and 8 skips. Of 229 groups, 204 passed fully, 5 partially and 20 failed. SHA-256 of the committed result file at this change was `9edbfa0b8ba8310c271c599e6d97c963b5cff981bc512d81f86a1c4dc322d918`.

Use the repository's [CI reducer](../.github/workflows/summarise/complement_metrics.py) on the per-testee exit snapshots. Numbers below describe the test binaries under Complement. Each process runs a different fixture. This is a resource check, with no inference about steady-state memory or latency under production load.

```sh
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=.github/workflows/summarise python3 -S - <<'PY'
from pathlib import Path
import complement_metrics as m
for name in ['gap-full', 'vis-full']:
    rows, _ = m.load_tar(Path(f'target/complement-{name}/runtime_metrics.tar.zst'))
    s = m.aggregate(rows)
    print(name, len(rows), s['maxrss_kb_median'], s['maxrss_kb_p95'], s['cpu_total_us_median'])
PY
```

| ARM64 run | Processes | Median peak RSS (KiB) | p95 peak RSS (KiB) | Median CPU time (µs) |
| --- | ---: | ---: | ---: | ---: |
| `gap-full` | 281 | 142856 | 158848 | 207846 |
| `vis-full` | 281 | 143560 | 159036 | 196911 |

### Retrying history after a non-canonical reply

[Matrix missing events](https://spec.matrix.org/v1.19/server-server-api/#post_matrixfederationv1get_missing_eventsroomid) requests predecessors of a new tip up to the supplied boundary and defaults to ten events. [Room version 6](https://spec.matrix.org/v1.19/rooms/v6/#canonical-json) introduced strict canonical JSON. [Synapse's fetcher](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/federation/federation_client.py#L1687-L1746) parses the list before further processing. Its [event parser](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/federation/federation_base.py#L309-L373) checks the room's canonical JSON rule.

The [pinned Complement test](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_room_get_missing_events_test.go#L166-L337) uses the server's default version, despite the v6 name. A peer returns a number with a fractional part, then pushes a child of the event whose history is still missing. The first tip has an outlier row by this point. Previously the walk treated its presence as a closed gap and omitted the second window. The fixture checks the request and responds with `{}`, so it cannot establish eventual delivery.

The [independent v10 case](../tests/complement/pending_message_test.go) checks the frontier and the new head, first with a malformed entry alone, then in a separate run with a valid entry before it. The second response supplies the original signed events in reverse order. Both runs require HTTP 404 before recovery and all three messages exactly once in order afterwards. Run the [standalone command](#state-across-a-history-gap) with `-run="^TestIskra(PendingMessageVisibility|InstalledAndRejectedState|RetryMissingHistory)$"` and input `tests/complement/pending_message_test.go`. Also repeat `TestIskraFetchedState` to cover the valid empty-window fallback.

The published image and `97f9b9734` each made one window request across both deliveries in both subtests. The published image also allowed a direct read of the pending tip. With the valid prefix both controls returned HTTP 200 on the two reads before retry. The prefix was sufficient to place the tip even though the same response contained a non-canonical entry.

```sh
git log -1 -S 'prefetch_ancestor_gap' --format=%H -- src/service/rooms/event_handler/fetch_prev.rs
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel_service \
  --config 'profile.test.package.tuwunel_service.debug=0' --lib --jobs 1 -- \
  rooms::event_handler:: rooms::timeline::rejoin:: fetcher:: --test-threads=2
cargo +stable clippy --locked --no-default-features -p tuwunel_service --tests --jobs 1 --profile test
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-retry-focused \
  bash docker/complement.sh '^Test(OutboundFederationIgnoresMissingEventWithBadJSONForRoomVersion6|GapFilling.*|MessagesOverFederation|GetMissingEventsGapFilling|InboundCanReturnMissingEvents|Federation.*History.*|FetchHistorical.*|InboundFederationRejectsEventsWithRejectedAuthEvents|MSC4284PolicyServer|MSC4354.*|EventAuth|MSC4297StateResolutionV2_1.*)$'
```

All 117 selected service tests passed on macOS, including the three window tests. Coverage includes an empty response, the exact event count and byte limits, one over each limit, fractional and exponent notation, negative zero and an out-of-range integer. The v5 path keeps only decodable entries. The v6, v10 and v12 paths reject a mixed response. Stable Clippy emitted the existing manifest notices only.

The ARM64 all-features testee `sha256:eec223dbb2165ab7f040e33a293ead5222a2c5ad4f9fc43c60dd7af3afe9034a` passed all four standalone pending-event cases and both state-fetch cases. The focused run returned 50 passes and the [known deep-chain failure](#rejected-events-in-the-deep-chain-test). Reproduce the full suite with the same testee and no test filter.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test state_local_build --test federation_prev_event_room \
  --test federation_rejected_prev --test federation_room_event_binding
for run in retry-full retry-clean; do
  complement_baseline_gate=0 complement_results_dir=target/complement-$run bash docker/complement.sh
  grep -F '"Test":"TestGapFillingDeepChain"' target/complement-$run/logs.jsonl | awk -f tests/complement/check-gap-visibility.awk
done
```

| Complete run | Pass / fail / skip including parents | SHA-256 of `results.jsonl` |
| --- | --- | --- |
| `retry-full` | 756 / 109 / 8 | `8105a239b908ea820286eab54e99bab9a63c909bef7811178bea745dfffcb88f` |
| `retry-clean` | 757 / 108 / 8 | `cfa990c1bf6ed63e57d074195e64b3dfe983b2b3492c6818e49c5e6b064a3719` |

Both runs recovered `TestOutboundFederationIgnoresMissingEventWithBadJSONForRoomVersion6` and passed the additional deep-chain check. The first run also lost `TestUnbanViaInvite` while waiting for the ban. The receiving server had already stored it when the initial sync completed. The test passed ten times in isolation on each side of the change. A separate two-server reproduction that waits for the ban before requesting a fresh sync exposed the same missing departure on both builds.

In the second full run only the missing-history result changed from `97f9b9734`. It had 206 passing and 24 failing parent rows, 551 / 84 / 8 nested rows and 205 passing, 5 mixed and 19 failing groups. Across 281 testee processes the median and p95 peak RSS were 142872 and 160380 KiB, with median CPU time 203299 µs. The same [measurement](#rejected-events-in-the-deep-chain-test) on `vis-full` gave 143560 KiB, 159036 KiB and 196911 µs. These are whole-suite observations.

The native [missing-frontier case](../src/main/tests/state_local_build/missing_rows.rs) caught a regression after those two full runs. It removes the event body while preserving the timeline position and state. The first implementation treated this as missing history and stopped before the state walk. The revised walk checks the placement index separately. A damaged mapping fails the lookup, a missing body at a recorded position reaches the original state recovery path, and a truly absent ancestor can still trigger the retry. The existing test then passed all twenty cases on its own. The three HTTP targets for room binding, previous events and rejected predecessors also passed. Nightly `cargo fmt --all -- --check` and gofmt were clean.

After that correction the ARM64 nightly all-features testee `sha256:c5e4ae1d898277b1b668228c2152ccdee7ea5f535651319a58c0ea97b2c6b018` passed all six standalone peer cases on Linux. The native run of all 117 selected service tests and stable Clippy passed on macOS. The same filter in `retry-final-focused` again reported 50 passes and one failure. The third complete run, `retry-final-full`, reproduced `retry-clean` byte for byte (757 / 108 / 8). Its report is the checked-in expectation. The deep-chain guard passed in both final runs. Across 281 processes median and p95 peak RSS reached 143968 and 160656 KiB, with median CPU time 209092 µs.

### Initial sync after removal

Matrix defines [`rooms.leave`](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3sync) for departed and banned users. The [filter](https://spec.matrix.org/v1.19/client-server-api/#filtering) defaults `include_leave` to false. The [leaving rules](https://spec.matrix.org/v1.19/client-server-api/#leaving-rooms) give a kick the same effect as a voluntary leave. For initial notification of a kick the fork follows [Synapse's handling of removals](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/sync.py#L3738-L3753) as a compatibility exception. The [Rust SDK](https://github.com/matrix-org/matrix-rust-sdk/blob/6345082309c7a2aba176c7d1c04e8a95a1ec6748/crates/matrix-sdk-base/src/client.rs#L780-L795) processes these [membership updates](https://github.com/matrix-org/matrix-rust-sdk/blob/6345082309c7a2aba176c7d1c04e8a95a1ec6748/crates/matrix-sdk-base/src/response_processors/room/sync_v2.rs#L144-L173) through the leave map. Without the entry a client starting after delivery would never see the removal or its sender at the next token. Eligibility to rejoin and visibility of history do not change.

The [stock unban test](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/federation_room_ban_test.go#L23-L50) can start syncing before or after the ban arrives. The [two-server test](../tests/complement/initial_departures_test.go) waits for incremental delivery of three departures, then asks for a fresh sync. On `97f9b9734` and the first [history retry build](#retrying-history-after-a-non-canonical-reply), the default and explicit false filters omitted both removals. The inclusive filter returned all three. The native [HTTP regression](../src/main/tests/sync_left_foreign_count.rs) likewise failed with a missing ban before the change.

Use the [standalone command](#state-across-a-history-gap) with `-run="^TestIskra(InitialDepartures|RetainedLeaves)$"` and input `tests/complement/initial_departures_test.go`. The cost check creates 64 public rooms, keeps one owner joined in each and has the other user leave. It measures the first request after a server restart and 21 more initial syncs without a filter. All 64 rooms must remain retrievable with `include_leave=true`. These local times include the HTTP client. A restart may keep the filesystem cache warm.

```sh
git log -1 -S 'fn initial_sync_distinguishes_forced_and_voluntary_departures' --format=%H -- src/main/tests/sync_left_foreign_count.rs
RUST_TEST_THREADS=1 TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test sync_left_foreign_count --test sync_left_foreign_state --test sync_history_visibility \
  --test forgotten_leave --test sync_full_state --test sync_state_after_corruption \
  --test state_departed_member --test sync_join_detection --test sync_v5_rescinded_invite
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 cargo +stable test --locked --no-default-features -p tuwunel_api_client \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' \
  --lib --jobs 1 -- sync:: --test-threads=2
nice -n 12 cargo +stable clippy --locked --no-default-features --no-deps --jobs 1 --profile test \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' -p tuwunel_api_client --tests
nice -n 12 cargo +stable clippy --locked --no-default-features --no-deps --jobs 1 --profile test \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' -p tuwunel --test sync_left_foreign_count
CI=true docker/bake.sh complement-testee
complement_baseline_gate=0 complement_results_dir=target/complement-ban-focused \
  bash docker/complement.sh '^Test(ArchivedRoomsHistory|BannedUserCannotSendJoin|CannotKick.*|CannotSendNonLeaveViaSendLeaveV2|CumulativeJoinLeaveJoinSync|FederationRejectInvite|FederationRoomsInvite|FederationSlidingSyncReInviteAfterLeave|GappedSyncLeaveSection|InviteFiltering|InviteFromIgnoredUsersDoesNotAppearInSync|LeaveEvent.*|LeftRoomFixture|NotPresentUserCannotBanOthers|OlderLeftRoomsNotInLeaveSection|RoomForget|RoomsInvite|SyncFilter|SyncLeaveSection|SyncOmitsStateChangeOnFilteredEvents|SyncTimelineGap|UnbanViaInvite|DeviceListUpdates|MessagesOverFederation)$'
```

On macOS all twelve HTTP tests in the nine targets above and 99 client sync library tests passed. The native regression covers a migrated count just beyond the kick, a default response, timeline limits 0, 1 and 10, an incremental sync, forgetting, and messages sent after departure. The private-room case returned exactly one event to a user banned before joining. It contained their own ban. To run the HTTP fixture in this revision, pass the target name through Cargo's `--test` and set `RUST_TEST_THREADS` in the environment. The server's test argument parser also consumes test-name filters passed after `--` and rejects them before boot.

The first Clippy run including dependencies was interrupted during high host load. Both package checks above passed in the reduced-debug profile with dependency linting excluded. Nightly workspace formatting and gofmt passed. The two-server case also reproduced the original missing ban and kick on the final `774e21f04` history build.

The ARM64 nightly all-features testee `sha256:79af53ec52b1c0c2383b5a9e99da700d98d08e08b4f98b1e88d013c4ba00448c` passed both standalone tests. The stock `TestUnbanViaInvite` passed ten consecutive runs. The focused run returned 104 passes, no failures and one existing skip for the empty incremental archive timeline. `ban-full` reproduced the [previous full report](#retrying-history-after-a-non-canonical-reply) byte for byte (757 / 108 / 8). The additional deep-chain check passed. Across 281 testee processes median and p95 peak RSS reached 144296 and 156008 KiB, with median CPU time 201032 µs.

For the cost check add `-count=3` and select only `^TestIskraRetainedLeaves$` on each build. Both builds passed all three trials. Each column gives the median of the three per-trial values in milliseconds.

| ARM64 build | First after restart | Warm median | Warm p95 |
| --- | ---: | ---: | ---: |
| `774e21f04` | 6.140 | 3.528 | 3.893 |
| Initial removals | 10.213 | 6.548 | 7.121 |

Distinguishing removals added 3.02 ms to the warm median for 64 retained voluntary leaves with no joined rooms. This affects initial sync without inclusive history. The membership check uses the existing departure and timeline records. Measure a larger mixed workload before choosing how to batch these reads.

### Persistent identifiers

[Matrix sync](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3sync) defines continuation tokens at the API boundary. The representation and allocator are internal. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/storage/util/id_generators.py#L76-L110) uses a different SQL-based approach. No equivalent failure was simulated there.

In the [retention test](../src/main/tests/short_mapping_retention.rs), create three mappings in a disposable database and save their bytes. Replace each forward value with a three-byte record and clear caches. Every get-or-create must return a read error. The bytes, global count and original event reverse mapping must survive. Restoring the saved values must restore the same numbers.

Before [integrating the four upstream commits](UPSTREAM.md#identifier-storage) the test failed on the fork at `774e21f04`. All three original rows were overwritten. The earlier API returned a number directly, so the control ignored that return value, compared the bytes first and did not assert a returned error. The test passed with the fallible API. The [duplicate allocation test](../src/main/tests/short_id_allocation.rs) also passed. Reproduce the integration from the merge with `14499a865` as its second parent.

```sh
git log --first-parent --merges --format='%H %P' | awk '$3 == "14499a865fe8d71a0b245590a7dbfcf42f4d94ed" {print $1; exit}'
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 nice -n 10 cargo +stable test --locked --no-default-features -p tuwunel_service \
  --config 'profile.test.package.tuwunel_service.debug=0' --lib --jobs 1 -- globals:: rooms::short:: rooms::auth_chain:: rooms::timeline::rejoin:: rooms::state_accessor::user_can:: --test-threads=2
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 nice -n 10 cargo +stable test --locked --no-default-features -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test auth_chain_distinct --test migration_forbidden_names --test receipt_replay --test server_user_identity \
  --test short_id_allocation --test short_mapping_retention --test state_local_build --test sync_v5_knock_timeline \
  --test hierarchy_depth_first --test hierarchy_cache_authority --test hierarchy_room_type \
  --test federation_prev_event_room --test federation_rejected_prev --test sync_left_foreign_count
nice -n 12 cargo +stable check --locked --no-default-features -p tuwunel --jobs 1 --profile test \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --bench append --bench federation
nice -n 12 cargo +stable clippy --locked --no-default-features --no-deps --jobs 1 --profile test \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' -p tuwunel_service -p tuwunel_admin -p tuwunel_api_client -p tuwunel_api_admin --tests
nice -n 12 cargo +stable clippy --locked --no-default-features --no-deps --jobs 1 --profile test \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' -p tuwunel \
  --test auth_chain_distinct --test migration_forbidden_names --test receipt_replay --test server_user_identity \
  --test short_id_allocation --test short_mapping_retention --test state_local_build --test sync_v5_knock_timeline \
  --test hierarchy_depth_first --test hierarchy_cache_authority --test hierarchy_room_type \
  --test federation_prev_event_room --test federation_rejected_prev --test sync_left_foreign_count
cargo +nightly fmt --all -- --check
```

The macOS integration check passed both `short_id_allocation` and `short_mapping_retention` in isolation, all 29 selected service tests and nightly workspace formatting. The service run includes the tests for a read failure under the allocation lock, the global counter, rejoin placement and event visibility. The initial wider run was interrupted at link time under high system load. The longer command above includes the two isolated targets and the remaining integration checks for the combined storage changes. The bench command checks compilation only.

### Starting with a stored counter

At `3f4a13fa4` the [global service](../src/service/globals/mod.rs) stopped on a malformed counter by panicking. The [service construction test](../src/service/globals/data.rs) observed that panic on a three-byte row. It checks for a returned error and byte-for-byte retention of each malformed value, including a nine-byte value. A missing key starts at zero. After restoring a valid count above 32 bits the test allocates one permit and checks both the persistent and retired value after release. The fixture constructs the service directly against the open test store. It does not reboot the whole process.

Use the [service test command](#persistent-identifiers) with `globals::` or run only `invalid_counter_stops_service_initialization`.

The test passed with the returned startup error on macOS, including the read-back of the first new number after recovery. The [counter read test](../src/service/globals/data.rs) also passed. It distinguishes a missing row from an I/O failure of kind `NotFound`.

### Exact-width reads and read-only stores

Use the [service command](#persistent-identifiers) with `rooms::short::`. Three [new tests](../src/service/rooms/short/tests.rs) failed against `3f4a13fa4`. A three-byte ID in a batch panicked. The scalar event lookup accepted a nine-byte row ending in the record separator. Asking for an absent ID in a read-only store tried to write the global counter and panicked.

All three tests passed on macOS with the same fixture inputs after the fix. The batch returns the two valid neighbors and an error in the middle, preserves the bytes and the counter, then reads the restored ID. Single lookups reject both kinds of extra bytes for events, rooms, state keys and state hashes. The read-only test uses separate processes for preparing the database and reopening it. It checks existing numbers, absent numbers, a mixed batch and the unchanged dispatched and retired counts. It exercises RocksDB read-only mode. The secondary-follower setting uses the [same predicate](../src/database/engine.rs) and has no separate run here.

### Resolving state with an unreadable ancestor

[Room version 11](https://spec.matrix.org/v1.19/rooms/v11/#state-resolution) and [version 12](https://spec.matrix.org/v1.19/rooms/v12/#state-resolution) both use authorization ancestry when resolving forks. An event omitted from the only branch reaching it can disappear from the authorization difference. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/state/v2.py#L130-L174) computes that difference before collecting the conflicted events. There is no matched Synapse run under this storage fault.

With just the new upstream tests on `3f4a13fa4`, [the v11 fork](../src/service/rooms/event_handler/state_at_incoming/tests.rs) succeeded after omitting a local ancestor with a three-byte forward mapping. The [chain fixture](../src/main/tests/auth_chain_distinct.rs) also detected a skipped ancestor on a cache hit when the reverse row became unreadable. Run the [native commands](#persistent-identifiers) with the service filter `rooms::event_handler::state_at_incoming::` and the target `--test auth_chain_distinct`. This is a different failure from the [remote v10 test](#inbound-federation-and-rejected-events), which stops at delivery.

With the upstream change both tests passed on macOS. The fork test reports the chain error before state resolution. The integration case covers both cache paths, a forward read error and preservation of the readable subset for the tolerant caller. The combined selection of 41 service tests, including all 29 [earlier checks](#persistent-identifiers), passed with the additional `rooms::event_handler::state_at_incoming::` filter.

### Authorization cache on a read-only store

The [three-phase fixture](../src/service/rooms/auth_chain/tests.rs) creates a chain, flushes it and closes the process. A second process reopens the store read-only and computes the chain on a cache miss. The final process opens for writing and verifies a cache miss before reading the same result and observing a cache hit. Use the [service command](#persistent-identifiers) with `rooms::auth_chain::`.

At `3f4a13fa4` the second process tried to write its derived answer and panicked. With the upstream [cache guard](UPSTREAM.md#authorization-ancestry) all three phases passed on macOS. The test only uses existing IDs. [Unallocated numbers](#exact-width-reads-and-read-only-stores) have their own regression.

### Server identity for joins and knocks

The [join](https://spec.matrix.org/v1.19/server-server-api/#put_matrixfederationv2send_joinroomideventid) and [knock](https://spec.matrix.org/v1.19/server-server-api/#put_matrixfederationv1send_knockroomideventid) endpoints check the event sender against the authenticated server. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/federation/federation_server.py#L1142-L1258) uses the requesting server for room ACLs. The [event handler](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/federation_event.py#L423-L444) compares that server with the domain of the sender and checks the membership state key.

The common endpoint tables mark `origin` as required, while directing readers to the specific PDU format. A modern [v11 event](https://spec.matrix.org/v1.19/rooms/v11/#event-format-1) can omit the key. Following Tuwunel's compatibility choice, the two routes accept that omission. A present field must still name a syntactically valid server. The authenticated request supplies the identity for admission and further processing, including when a valid legacy field names a different server.

Use the [integration command](#persistent-identifiers) with `--test federation_membership_refusal`. At `3f4a13fa4` the expanded [upstream test](../src/main/tests/federation_membership_refusal.rs) failed on the first new join, with HTTP 400 `M_BAD_JSON` for absent `origin`. After the change the entire target passed on macOS. Each route accepts omission and a valid field naming a different, ACL-denied server when the authenticated peer is allowed. Null and invalid names fail. The fixture checks actual timeline placement for both accepted and refused entries. These are signed loopback requests.

### Combined storage and membership checks

On macOS at `d22646c75` the [storage commands](#persistent-identifiers) with `rooms::event_handler::state_at_incoming::` added to the service filters and `--test federation_membership_refusal` added to the integration list passed 41 service tests and 20 tests across 15 HTTP targets. After interrupting the first link under high memory pressure, the HTTP targets ran in six smaller groups with one build job. Checking the append and federation benches also passed. After simplifying the mapping decoder, all 41 service tests passed again. The error cases now check that bad data and a read-only allocation failure remain distinct from a missing row.

Running the same library command without filters returned 1,268 passes and six failures with default features disabled. Five push fixtures configure SMTP and require `--features email`. The [thread summary test](../src/service/rooms/threads/tests/redact.rs) also caught a regression in the visibility of an accepted reply when its reverse index is missing. The sender correctly lost the summary, but a second reader in a world-readable room lost it too.

### Recovering a thread reply without a reverse index

A [thread summary](https://spec.matrix.org/v1.19/client-server-api/#threads) can name the newest visible, unignored reply. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/relations.py#L360-L425) selects the latest reply per reader. How a server proves local placement depends on storage.

In the [combined run](#combined-storage-and-membership-checks) the [existing test](../src/service/rooms/threads/tests/redact.rs) failed when a timeline row remained but the reverse mapping for its reply was removed. A second member lost a public summary. The sender must still lose that summary because the private fields cannot be safely reloaded. Leave both assertions in place. The additional tests cover a foreign room in both paths and [absent, damaged and mismatched positions](../src/service/rooms/state_accessor/user_can/tests.rs). Direct reads by ID must remain denied without the reverse mapping or recorded snapshot, even after a successful read from the thread.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 nice -n 10 cargo +stable test --locked --no-default-features -p tuwunel_service \
  --config 'profile.test.package.tuwunel_service.debug=0' --lib --jobs 1 -- \
  rooms::threads:: rooms::pdu_metadata:: rooms::state_accessor::user_can:: --test-threads=2
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 nice -n 10 cargo +stable test --locked --no-default-features -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test raw_thread_bundle --test threads_ignored_replies --test thread_root_receipt \
  --test sync_history_visibility --test peek_events_visibility --test sync_state_after_corruption
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 nice -n 10 cargo +stable test --locked --no-default-features --features email -p tuwunel_service \
  --config 'profile.test.package.tuwunel_service.debug=0' --lib --jobs 1 -- --test-threads=2
```

On macOS at `c0ed14614` all 49 focused service tests and all 1,275 service tests with `email` passed. This includes the five push fixtures that require SMTP configuration. All 26 tests in the 21 HTTP targets passed in eight groups. These include the [15 earlier targets](#combined-storage-and-membership-checks) and the six listed above. The bench compilation check, nightly workspace formatting and stable Clippy on the five packages and 21 integration targets passed after rescheduling the checks around another build. Cargo still reports its manifest warnings about nightly lint configuration.

### Reduced join responses and background state recovery

[MSC3706](https://github.com/matrix-org/matrix-spec-proposals/pull/3706) was merged. The [v2 send_join response](https://spec.matrix.org/v1.19/server-server-api/#put_matrixfederationv2send_joinroomideventid) can omit membership events. The [MSC3902 overview](https://github.com/matrix-org/matrix-spec-proposals/pull/3902) was closed without merging. Responding to a reduced join and making a new room usable before state is complete are separate capabilities.

On the `af38b939b` run, `TestPartialStateJoin` accounted for 60 failing rows, including four group rows. Of 56 failing leaf tests, 55 reported HTTP 502 at the [shared join helper](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/msc3902/federation_room_join_partial_state_test.go#L4351-L4372). The [remaining case](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/msc3902/federation_room_join_partial_state_test.go#L1256-L1311) used a second homeserver. Six more tests in this group were skipped. Do not infer the results of the post-join checks from setup failures.

The peer registers [state_ids](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/msc3902/federation_room_join_partial_state_test.go#L4415-L4433) and [state](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/tests/msc3902/federation_room_join_partial_state_test.go#L4472-L4482) handlers for the last event **before** the join. [Tuwunel](../src/service/membership/join.rs) waits for `/state` at the join event itself. The [state response](https://spec.matrix.org/v1.19/server-server-api/#get_matrixfederationv1state_idsroomid) describes state before applying the named event. Merely changing the requested ID to the predecessor can lose the predecessor's own membership update. A server starting from an earlier snapshot must apply the missing events and resolve forks.

```sh
complement_results_dir=target/complement-partial complement_baseline_gate=0 \
  bash docker/complement.sh '^TestPartialStateJoin$'
jq -r 'select((.Output // "") | contains("federation_room_join_partial_state_test.go:4369:") and contains("502 Bad Gateway")) | .Test' \
  target/complement-partial/logs.jsonl | sort -u | wc -l
```

The [independent peer](../tests/complement/omitted_members_test.go) removes member events from `send_join`, then offers the full snapshot at the new join ID. The last event before the join adds a second remote member with a room-specific name. Check all three members through `joined_members` and exactly one copy of the omitted membership across the two sections of initial sync. Use the same [standalone tester](#state-across-a-history-gap) with `omitted_members_test.go` and `^TestIskraOmittedMembersAtJoin$`. This exercises the synchronous path in room versions 10 and 12.

On the ARM64 nightly all-features testee the omitted-member case passed on both versions at `af38b939b` and again at `c0ed14614`. This verifies the completed roster and initial sync. It gives no evidence that a room can be used during recovery.

### Combined federation and storage run

The ARM64 testee built from `c0ed14614` (nightly test profile, all features, manifest `sha256:147b0af1cca6405a84ab78772f9178b2565540d9f70d6dd501ce262dd4e6848f`) passed the standalone peers for [rejoined history](#shared-history-on-a-remote-rejoin), [pending visibility](#pending-message-visibility), [missing history retries](#retrying-history-after-a-non-canonical-reply), [initial removals](#initial-sync-after-removal) and [state recovery](#state-across-a-history-gap). The full [Complement command](#complement) with `complement_results_dir=target/complement-db-full` returned 757 pass, 108 fail and 8 skip including group rows, identical to the [earlier run](#initial-sync-after-removal) and the [checked-in results](../tests/complement/results.jsonl). The separate [visibility check](#rejected-events-in-the-deep-chain-test) passed.

Across the 281 process samples in each runtime archive, median peak RSS was 142,880 KiB (previously 144,296) and p95 was 155,732 KiB (156,008). Maximum RSS rose from 174,140 to 208,888 KiB in different cases. The new high came from `TestPartialStateJoin/PartialStateJoinSyncsUsingOtherHomeservers`. Total recorded CPU time rose from 120.93 to 135.00 seconds, including 30.55 versus 24.41 seconds on the MSC4297 conflicted subgraph. These are single full test runs on a shared machine. Use repeated matched workloads before attributing a cost to the storage change.

#### Paired measurements of the two largest cases

We repeated both cases three times on each of the **same images**, with `complement_parallel=1`, `complement_shuffle=off` and the filter below. The order was previous, current, current, previous, previous, current. Use the ARM64 environment from the [full run](#complement), a distinct `complement_results_dir` for every run and the [metrics reader](../.github/workflows/summarise/complement_metrics.py) on each `runtime_metrics.tar.zst`.

```sh
complement_results_dir="target/complement-${sample:?select the image and name this sample}" \
  complement_parallel=1 complement_shuffle=off complement_baseline_gate=0 \
  bash docker/complement.sh '^Test(MSC4297StateResolutionV2_1_includes_conflicted_subgraph|PartialStateJoin)$/^PartialStateJoinSyncsUsingOtherHomeservers$'
```

| Revision | MSC4297 CPU, seconds | MSC4297 peak RSS, KiB | Partial join maximum RSS over its three processes, KiB |
| --- | --- | --- | --- |
| `af38b939b` | 23.11 / 23.26 / 24.89 | 155,952 / 160,012 / 159,496 | 144,620 / 148,528 / 144,568 |
| `c0ed14614` | 23.19 / 23.21 / 24.14 | 157,460 / 157,736 / 160,484 | 144,256 / 142,288 / 138,740 |

The MSC4297 test passed six times. The known partial-state failure persisted in all six runs. Median CPU time for the conflicted subgraph was 23.26 vs 23.21 seconds. The partial join did not reproduce the single high RSS value. These measurements do not explain all of the CPU difference across the full suite.

### Concurrent uploads and claims

The [Matrix key rules](https://spec.matrix.org/v1.19/client-server-api/#one-time-and-fallback-keys) require single use of each one-time key and allow a fallback once the pool runs out. [MSC2732](https://github.com/matrix-org/matrix-spec-proposals/pull/2732) and [MSC4225](https://github.com/matrix-org/matrix-spec-proposals/pull/4225) were merged. The latter covers order **between uploads**. It does not impose an order on keys sent in one request. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/storage/databases/main/end_to_end_keys.py#L1268-L1310) consumes individual keys and [records first use](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/storage/databases/main/end_to_end_keys.py#L1398-L1436) of a fallback.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 nice -n 10 cargo +stable test --locked --no-default-features \
  -p tuwunel_service --config 'profile.test.package.tuwunel_service.debug=0' --lib --jobs 1 -- users:: --test-threads=2
```

The [service tests](../src/service/users/tests/one_time_keys/mod.rs) hold a device lock across a second upload or claim. They also check the upload window, order of distinct requests, used flags and changes to sync positions. On macOS all 60 tests matched by the users filter passed with the [seven upstream commits](UPSTREAM.md#one-time-key-ordering-and-synchronization) applied to `a3d63c31f`. Nightly workspace formatting passed.

### Retrying an uploaded fallback key

When a client repeats a successful upload, a [served fallback](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/storage/databases/main/end_to_end_keys.py#L920-L951) should remain used. Synapse compares the stored key with a canonical encoding. Here the [HTTP extractor](../src/api/router/args.rs) canonicalizes the input first. The [key service](../src/service/users/keys.rs) compares the key ID and the JSON text at its own boundary. A direct service caller supplying differently serialized bytes can still replace the record.

The [native fixture](../src/main/tests/key_upload_retries.rs) submits duplicate uploads concurrently, drains the pool and repeats the fallback claim. Then it retries the used fallback upload twice, once with whitespace, and finally rotates the key. It checks classic sync, the Sliding Sync E2EE extension and the persisted change mark. The [standalone peer](../tests/complement/key_pool_test.go) has local and remote clients in the same encrypted room. It uploads IDs `z` then `a` in separate requests, expects them in upload order and checks both first use and rotation of the fallback. Both fixtures use synthetic public records. A separate [Olm fixture](#encrypted-olm-delivery-across-federation) uses real sessions.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 nice -n 10 cargo +stable test --locked \
  --no-default-features -p tuwunel --config 'profile.test.package.tuwunel_service.debug=0' \
  --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 --test key_upload_retries
```

Use [the standalone peer command](#state-across-a-history-gap) with `key_pool_test.go` and `^TestIskraFederatedKeyPool$`. On `c0ed14614` both fixtures caught a used key reappearing in `device_unused_fallback_key_types` at the identical upload. The independent peer's earlier assertions about key order and first use passed. The native retry failed again at `0a2c85ec8`. With [the retry fix](UPSTREAM.md#keeping-the-fallback-used), the native HTTP test and all 60 users service tests passed on macOS.

### Key upload diagnostics

The [device upload test](../src/main/tests/device_key_read_errors.rs) adds a synthetic marker to an unchanged identity key, malformed client input and malformed one-time and fallback keys. It watches logging across the request and keeps just a Boolean. Run the [native HTTP command](#retrying-an-uploaded-fallback-key) with `--test device_key_read_errors`.

At `d2009c217` the marker appeared in **both** the HTTP 400 response and the server log. The [route](../src/api/client/keys/upload_keys.rs) included decoder details when reporting malformed device keys. Diagnostics in the [key service](../src/service/users/keys.rs) could also include the original key object. The test checks the response code, the Matrix error kind and the absence of the marker while retaining the existing assertions about stored bytes and signatures. After the fix the macOS test returned HTTP 400 `M_BAD_JSON` without the marker in either place. The stored-byte checks passed.

### Claims with incomplete storage

A [claim](https://spec.matrix.org/v1.19/client-server-api/#post_matrixclientv3keysclaim) can omit a device which has no available key. A fallback is eligible when the one-time pool is exhausted. A storage error does not establish that fact. The [federation route](https://spec.matrix.org/v1.19/server-server-api/#post_matrixfederationv1userkeysclaim) uses the same [local claim code](../src/api/client/keys/claim_keys.rs).

The [index test](../src/service/users/tests/one_time_keys/mod.rs) seeds an unreadable identifier ahead of a valid key. Upload and claim must return a storage error without consuming any later key. The [HTTP test](../src/main/tests/key_upload_retries.rs) requests keys for both a damaged pool with a fallback and a healthy user. Only the healthy key can be returned. After restoring the damaged index, the fallback must still be unused and claimable.

On the `38b1999d0` service code, the [stream adapter](../src/core/utils/stream/ignore.rs) panicked on the unreadable entry with debug assertions. Rebuilding just `tuwunel_core` with assertions disabled let an upload succeed without a complete duplicate check. These are native test builds, including the second one.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 nice -n 10 cargo +stable test --locked --no-default-features \
  -p tuwunel_service --config 'profile.test.package.tuwunel_service.debug=0' \
  --lib --jobs 1 -- users::tests::one_time_keys:: --test-threads=2
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 nice -n 10 cargo +stable test --locked --no-default-features \
  -p tuwunel_service --config 'profile.test.package.tuwunel_service.debug=0' \
  --config 'profile.test.package.tuwunel_core.debug-assertions=false' --lib --jobs 1 \
  -- users::tests::one_time_keys:: --test-threads=2
```

The [three-phase fixture](../src/service/users/tests/one_time_keys/mod.rs) seeds one key of each kind, then opens the same database read-only in a second process. On `38b1999d0` the first claim panicked while trying to persist the counter. With the guard, counts are readable, both uploads and both claims fail without advancing the counter, and a final writable process consumes the original keys. All 13 tests selected by the first command passed on macOS.

All 13 tests also passed with core debug assertions disabled. The [native HTTP command](#retrying-an-uploaded-fallback-key) with `--test device_key_read_errors --test federation_key_queries` added passed all four tests, including the mixed claim and the federation room-sharing checks.

### Outstanding key writes at device removal

[Device removal](https://spec.matrix.org/v1.19/client-server-api/#delete_matrixclientv3devicesdeviceid) retires the device. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/storage/databases/main/end_to_end_keys.py#L1687-L1725) deletes its identity, one-time and fallback keys together. In Iskra Tuwunel, a writer checking that a device exists must finish its commit before cleanup can pass it.

The [service test](../src/service/users/tests/one_time_keys/mod.rs) keeps the device's key lock, polls removal, commits a final one-time key and a used fallback under that lock and releases it. Removal must wait, clear both stored rows and leave late uploads unable to re-create them. On the `38b1999d0` implementation, removal completed with a writer outstanding on both native profiles [above](#claims-with-incomplete-storage).

With the removal change, the first service command above passed all 14 tests. The [native HTTP command](#retrying-an-uploaded-fallback-key) with `--test device_key_removal --test device_key_read_errors` added passed all four tests, including deletion and re-login with the same device ID.

### Claim during a refill

The [ordinary claim](https://spec.matrix.org/v1.19/client-server-api/#one-time-and-fallback-keys) can use a fallback once the device runs out of one-time keys. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/e2e_keys.py#L690-L748) also distinguishes this from the option to include fallback keys alongside other results. The following test concerns ordinary local selection, shared by the client and federation APIs.

The [fixture](../src/service/users/tests/one_time_keys/mod.rs) holds the device lock for key operations and queues a claim before a refill. The device starts with a fallback and no one-time keys. The refill inserts one new one-time key and rotates the fallback. The claim must see the original fallback, then a later claim must see the new one-time key. The replacement fallback must remain unused.

For the control, the two calls in the `026a02641` [claim path](https://github.com/iskra-app/iskra-tuwunel/blob/026a02641d60f68759ebdfe335de969ea3fb8537/src/api/client/keys/claim_keys.rs#L85-L105) were extracted into a service method with their original locking. Running `a_refill_cannot_split_a_claim` with that method returned the replacement fallback, which was never the only key available.

With the lock held across selection, the [first service command](#claims-with-incomplete-storage) passed all 15 tests, including the same refill case. The [native HTTP command](#retrying-an-uploaded-fallback-key) with `--test device_key_removal --test federation_key_queries` added passed all four tests.

### Key counts at capacity

[Upload counts](https://spec.matrix.org/v1.19/client-server-api/#post_matrixclientv3keysupload) describe the device's remaining unclaimed keys per algorithm. [Sync](https://spec.matrix.org/v1.19/client-server-api/#e2e-extensions-to-sync) permits omitting zero counts. We retain an explicit zero for `signed_curve25519` on an empty readable pool to support clients which use it to start replenishing.

The [native fixture](../src/main/tests/key_upload_retries.rs) sets the limit to two. Three separate uploads in reverse ID order and an identical retry must report 1, 2, 2 and 2. Verify both sync views at capacity and after claiming exactly the two newest keys in upload order. With the `38b1999d0` service the third response reported **3**. The pre-fix [service tests](../src/service/users/tests/one_time_keys/mod.rs) also observed three committed rows before any count read. An unreadable index in a previously oversized pool triggered a debug panic or a partial count with core assertions disabled.

Now the commit for new keys includes excess removals and the sync mark. A pure retry of a held batch does no write. A subsequent read can still encounter an older, oversized store after a limit reduction or restore. Recount under the key lock before deleting anything, so two readers cannot prune the same excess twice. A failed scan leaves the rows and mark intact. The upload endpoint propagates the failure, and sync reports no count for an unknown pool.

On macOS, the [user service run](#concurrent-uploads-and-claims) passed 66 tests. The [core assertions disabled run](#claims-with-incomplete-storage) passed 17 one-time key tests. With the [HTTP command](#retrying-an-uploaded-fallback-key), replace its final `--test` argument with each pair below. All 11 tests passed. The damaged index case also checks that a count-only upload returns a server error, both sync responses omit the unknown count, and the unused fallback remains visible.

```sh
--test key_upload_retries --test device_key_removal
--test device_key_read_errors --test sync_v5_fallback_key_wakeups
--test sync_v5_device_extensions --test device_list_departures
--test appservice_txn --test federation_key_queries
```

Stable Clippy ran on the service and client tests and these eight HTTP targets with the same package profile settings, `--profile test --locked --no-default-features --no-deps` and one build job. Nightly workspace formatting passed.

### Selecting a single native HTTP case

At `122873d72`, [the test server](../src/main/args.rs) tried to parse both the test name and libtest's `--ignored` flag as server options and exited with status 2. Test and Criterion fixtures now build default arguments independently of their runner. The normal server still parses the process arguments.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 nice -n 10 cargo +stable test --locked \
  --no-default-features -p tuwunel --config 'profile.test.package.tuwunel_service.debug=0' \
  --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 --test key_upload_retries \
  -- a_damaged_pool_does_not_consume_a_fallback_key --exact --test-threads=1
```

The command selected and passed exactly one test on macOS. Replacing the target and filter with `--lib -- args::tests:: --test-threads=1` passed 21 tests, including a subprocess checking the filter handling.

### Matrix Rust SDK cold start

Run [the optional macOS check](../tests/sdk-swift/run.sh) from the repository root with Swift 6, macOS 14 or newer and the native server build prerequisites.

```sh
tests/sdk-swift/run.sh
```

[SwiftPM](../tests/sdk-swift/Package.swift) pins the [Matrix Rust SDK bindings](https://github.com/matrix-org/matrix-rust-components-swift/tree/462ae1a446cd3294158c8353468a6d6fe66c71d9) used by Iskra. The [release](https://github.com/matrix-org/matrix-rust-components-swift/releases/tag/26.08.11) archive SHA-256 is `6d6ca99429491c50b6ba5138e640cf51087bb2a48c8a10213efed7709219ef72`. SwiftPM verifies it against the upstream manifest. The test package is independent of the app. At the time of this run the macOS FFI library in the SwiftPM artifact matched the one used by the local client build byte for byte.

The [Rust fixture](../src/main/tests/sdk_swift.rs) provisions two users on a new loopback listener. The [first process](../tests/sdk-swift/Sources/SDKTest/SDKTest.swift) signs in both accounts, discovers native [Sliding Sync](https://github.com/matrix-org/matrix-spec-proposals/pull/4186), invites the second account to a private encrypted room and joins it. It checks the raw server response for Megolm ciphertext and absence of the random plaintext, then compares the recipient's decrypted text and sender. A second message goes out with the receiver's sync stopped.

A fresh process opens the same encrypted stores with separate cache paths, restores both device IDs, and requires the missed message in the recipient's room preview before requesting history by ID. It decrypts the original message and sends an encrypted reply in the other direction. Both clients log out. The fixture caps each process at 120 seconds. Failures report the phase and the numeric exit code from `Check`. Running the full test binary without `--ignored` skips this optional check.

On macOS with the `f16d2c9c8` test server, the script passed in 3.99 s of test time. The server used the native test profile without default features and the SDK used SwiftPM debug. Five additional runs of the same two binaries with `TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1` passed with fresh accounts and stores in 2.48, 2.48, 2.04, 2.51 and 2.47 s. These durations include boot and shutdown. The same driver also passed when linked directly with the SDK objects from the local Iskra build. This covers two SDK clients on one Mac. The original run did not exercise iOS provisioning, notification delivery or recovery on a device with no previous store. The [expanded check](#restoring-history-on-an-empty-device) covers the last case.

### Encrypted Olm delivery across federation

The [Olm fixture](../tests/complement/olm_delivery_test.go) creates two accounts in memory with [mautrix-go v0.29.0](https://github.com/mautrix/go/tree/28acf6a0d554cfc5fbfcf1a66315431bdc590693/crypto/goolm) ([MPL-2.0](https://github.com/mautrix/go/blob/28acf6a0d554cfc5fbfcf1a66315431bdc590693/LICENSE)), already in the [pinned tester](https://github.com/matrix-construct/complement/blob/306d9d22fefd6f9d1d86a8c04544908379d1dc7c/go.mod). Neither the server nor the Rust workspace depends on it. Both clients publish their device identities and verify the other device's signature and keys through a remote query.

The sender on `hs2` verifies each signed key claimed from `hs1` and establishes three distinct [Olm sessions](https://spec.matrix.org/v1.19/client-server-api/#molmv1curve25519-aes-sha2). The first uses the one-time key. The second and third use the same fallback with an identical upload between them. Each session carries an encrypted `m.dummy` to the other device and a reply, both compared with the expected identities and content after decryption. An incremental sync on the owner must still report no unused fallback algorithm and no available signed one-time key.

Use the [standalone peer command](#state-across-a-history-gap) with `olm_delivery_test.go` and `^TestIskraOlmDelivery$`. With `c0ed14614` on both peers the messages decrypted but the retry incorrectly marked the served fallback unused. On `36a93a993` (ARM64 nightly test profile, all features, manifest `sha256:1ea3cfae45c8eb25eae000b42e01b20837d7f1536f535e1628c4611bb17ba2f4`) the full case passed, as did `TestIskraFederatedKeyPool`, `TestIskraKeyChanges` and `TestIskraDeviceJoin`.

The same encrypted exchange passed with **Synapse 1.167.0** (`b=master,798f815`) in each position on separate runs. Use the published [Synapse Complement image](../docker/complement.sh) on amd64 or with amd64 emulation in the test VM. The local run used the latter. The tester and Tuwunel ran natively on ARM64. Pull the pinned peer once in the same Docker context.

```sh
peer="ghcr.io/element-hq/synapse/complement-synapse@sha256:45e21fdde054ff10e2643b4e40962b4d6682bc3be9ff937f31985b0201b1786d"
docker pull --platform linux/amd64 "$peer"
hs=hs2
```

Add the following arguments to the tester container's `docker run` before `--entrypoint`. Keep the regular Tuwunel `COMPLEMENT_BASE_IMAGE`. Repeat with `hs=hs1` and a fresh run ID. The longer timeout covers Python startup under emulation.

```sh
-e "COMPLEMENT_BASE_IMAGE_${hs}=$peer" -e "ISKRA_EXPECT_SYNAPSE=$hs" \
-e COMPLEMENT_SPAWN_HS_TIMEOUT_SECS=75 \
```

In this mode the test checks both names and non-empty versions through [federation discovery](https://spec.matrix.org/v1.19/server-server-api/#get_matrixfederationv1version) before registration. One run exercised a remote Synapse sender and the Tuwunel key store. The other exercised the Tuwunel sender against Synapse's store. This tests pairwise encryption and delivery. The [native SDK check](#matrix-rust-sdk-cold-start) covers Megolm room messages. The synthetic ordering and rotation test `TestIskraFederatedKeyPool` also passed with each of the same two image overrides.

### Duplicate upload timings

Run [the standalone peer command](#state-across-a-history-gap) with `key_pool_test.go`, `^TestIskraDuplicateUploadCost$` and the desired testee image. Include the test's timing lines in the jq selection with `or ((.Output // "") | contains("duplicate keys, median"))`. The [test](../tests/complement/key_pool_test.go) sends 32 or 128 distinct signed-curve key entries on a new device, warms up with an identical retry and measures 41 more serial retries. Every response must report exactly the number retained. These synthetic public entries measure the upload path only.

Three pairs on ARM64 used the nightly test profile with all features. The image order was control, candidate, candidate, control, control, candidate. Times in milliseconds are the median of three per-run medians and the median of three per-run 95th percentiles. The timer includes JSON encoding, a local HTTP round trip, response parsing and the count check. It excludes server startup and the initial writes.

| Keys | [Control](#combined-federation-and-storage-run) `c0ed14614` median | Control p95 | `36a93a993` median | Candidate p95 |
|---:|---:|---:|---:|---:|
| 32 | 2.265 | 2.478 | 0.669 | 0.700 |
| 128 | 18.262 | 19.047 | 1.466 | 1.627 |

The comparison includes the [upstream single scan](UPSTREAM.md#one-time-key-ordering-and-synchronization) and the additional fork changes. It does not isolate a particular commit or measure concurrent writers, sustained writes to disk or external network latency.

### Combined key pool run

The [full ARM64 run](#complement) with `complement_results_dir=target/complement-otk-full` on the same `36a93a993` testee returned 757 pass, 108 fail and 8 skip including parents. The [result file](../tests/complement/results.jsonl) is byte-identical to [the control](#combined-federation-and-storage-run), SHA-256 `cfa990c1bf6ed63e57d074195e64b3dfe983b2b3492c6818e49c5e6b064a3719`. The [deep chain visibility guard](#rejected-events-in-the-deep-chain-test) passed. The standalone tests above and the Swift test are outside these counts. No local rerun of the separate Complement crypto suite is implied.

Across the 281 process samples on each side, median peak RSS was 143,560 KiB against 142,880 for the control. P95 was 157,884 against 155,732 KiB. Maximum RSS was 196,832 KiB in `TestACLsForEDUs` against 208,888 in a different case. Total recorded CPU time was 127.14 against 135.00 seconds. The different peak cases and single samples make the paired upload measurements more useful for assessing this particular workload.

### Restoring history on an empty device

The [same driver](#matrix-rust-sdk-cold-start) now adds a third process. After the encrypted reply the recipient enables recovery, waits for a stable upload, and checks the [current version](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3room_keysversion) and encrypted room sessions through the raw API. The algorithm must be `m.megolm_backup.v1.curve25519-aes-sha2`, the count must be positive, and each returned session must have nonempty ciphertext, ephemeral key and MAC.

Both original clients log out and exit. The Rust fixture removes the original client directory before starting a new process in a different empty directory. The replacement logs in with a new store passphrase. It must see the same user and backup version, a different device ID, and the original event still encrypted. Only after SDK recovery and device verification can the client pass the test by decrypting the exact original event and comparing the sender and random text.

This is a Matrix device change in the real SDK on one Mac. Two physical devices and the app's Keychain remain outside this fixture.

On macOS with the `f3d430749` server and the same SDK pin, `TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 tests/sdk-swift/run.sh` passed in 4.40 s of test time. Ten additional invocations of the two test binaries on fresh databases passed in 2.48 to 3.14 s (median 2.78 s). The accompanying server tests cover replacement by a newer version and refusal of stale writes to a session, room or whole backup. Each stale write must return HTTP 403 with `M_WRONG_ROOM_KEYS_VERSION` and the current version. This is separate from changing a recovery code.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 nice -n 10 cargo +stable test --locked \
  --no-default-features -p tuwunel --config 'profile.test.package.tuwunel_service.debug=0' \
  --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 --test backup_put_race --test backup_delete
```

Both HTTP targets passed. The same Cargo options with `clippy --profile test` in place of `test` and `--test sdk_swift` added passed, as did nightly formatting and ShellCheck on the script.

### Missing backup versions and storage errors

An absent [current backup](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3room_keysversion) or [named backup](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3room_keysversionversion) returns HTTP 404. A failure to read an existing record must not tell the client the backup disappeared. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/e2e_room_keys.py#L362-L395) treats a missing version separately from other storage failures.

The [upstream regression](../src/main/tests/backup_read_errors.rs) first checks genuine absence. It then tests malformed JSON, truncated JSON, invalid UTF-8, an unreadable version name, an unrelated account and a storage failure during update. Only this fixture's disposable database is used. It must see HTTP 500 for the failures and zero request panics.

```sh
TOKIO_WORKER_THREADS=2 TUWUNEL_DB_POOL_MAX_WORKERS=16 RUST_TEST_THREADS=1 nice -n 10 cargo +stable test --locked \
  --no-default-features -p tuwunel --config 'profile.test.package.tuwunel_service.debug=0' \
  --config 'profile.test.package.tuwunel_api_client.debug=0' --jobs 1 \
  --test backup_read_errors --test backup_put_race --test backup_delete
```

With only the new test on the `14e980e20` server, six metadata reads returned 404 instead of 500. Both GET forms failed on each of the three invalid encodings. With [the upstream fix](UPSTREAM.md#backup-version-errors) all three targets passed on macOS, including the storage fault, version replacement and deletion tests.

### Complete backup reads and preserved sessions

Matrix distinguishes a [whole backup](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3room_keyskeys) or [a room](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3room_keyskeysroomid) with no keys (200 with an empty map) from a version that does not exist (404). [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/e2e_room_keys.py#L62-L106) checks the user's version before returning sessions. The [replacement rules](https://spec.matrix.org/v1.19/client-server-api/#server-side-key-backups) require a comparison with an existing key. A failed read cannot establish that the slot is empty.

The [session fixture](../src/main/tests/backup_sessions.rs) creates two rooms' worth of synthetic records, damages one row and attempts a replacement. Whole-backup, affected room and single-session requests must fail with 500 and no request panics. The other room remains readable. No replacement, count or etag change may occur at the damaged slot. A different user querying the same version and an owner whose metadata vanished must both see 404 on all three read paths. On the `f565f3c80` server the replacement returned 200 and changed the row and etag. The two aggregate reads panicked in a debug build. Five of six missing-version checks returned 200, including the owner's orphaned session. The unrelated account only received empty maps.

The [concurrency test](../src/main/tests/backup_put_race.rs) pauses an upload after its first committed session. That session is immediately readable. Room and backup reads now wait and see both keys. A different user can write during the pause. The original cases for a cancelled write and an earlier valid key followed by an invalid one remain in force.

The [metadata regression command](#missing-backup-versions-and-storage-errors) plus `--test backup_sessions` passed all four HTTP targets on macOS with the session read fix.
