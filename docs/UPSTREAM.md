# Upstream tracking

On 2026-12-13, before the first fork changes, local `main`, `origin/main` and freshly fetched `upstream/main` all resolved to **`1df609fe379e49e688a83806e296a9b2cf472b32`**. The merge base was that commit and the left/right counts were `0 0`. Use this immutable revision when reproducing the initial audit. [Upstream commit](https://github.com/matrix-construct/tuwunel/commit/1df609fe379e49e688a83806e296a9b2cf472b32) · [Iskra fork](https://github.com/iskra-app/iskra-tuwunel)

On 2026-12-15 a fresh fetch found [upstream 2.1.1](https://github.com/matrix-construct/tuwunel/commit/a5cef0cbd84a516c4cc4275891abbadfd352ee6b) 153 commits beyond the common base. Its incoming handler changes PDU size validation and event attribution. The [stored Complement suite](https://github.com/matrix-construct/tuwunel/blob/a5cef0cbd84a516c4cc4275891abbadfd352ee6b/tests/complement/results.jsonl) is unchanged from the base. Keep measurements at the common base separate from the results of a future integration.

## Compare a checkout

```sh
# Once per clone, if the remote does not already exist
git remote add upstream https://github.com/matrix-construct/tuwunel.git
git fetch --no-tags upstream main
git merge-base HEAD upstream/main
git rev-list --left-right --count HEAD...upstream/main
git log --left-right --cherry-pick --oneline HEAD...upstream/main
```

The left count belongs to the local checkout. The right count belongs to upstream. Check both commits when recording new measurements. Bring upstream into a topic branch, resolve conflicts in the owning subsystem and run the affected tests before integrating. The fork uses `origin` for its own history.

## Fork differences

| Category | Difference | Portability |
| --- | --- | --- |
| `infrastructure` | Fork guidance, audit, roadmap, pinned upstream test image and optional tester callback address | The published-image control and callback override work with the existing Complement harness. Upstream's book and stored test expectations are the reference at the common base. |
| `upstream-ready` | Depth-first space hierarchy traversal across pages and an HTTP regression for nested spaces with shared descendants | Implements the standard Matrix endpoint. It uses the existing visibility rules, summary order, depth limit and cursor representation. [Implementation](../src/api/client/space.rs) · [Regression](../src/main/tests/hierarchy_depth_first.rs) |
| `upstream-ready` | Honor child links only when the parent has room type `m.space` | Applies the [Matrix child-event rule](https://spec.matrix.org/v1.19/client-server-api/#mspacechild) to local, cached and federated summaries and the Sliding Sync space filter. [HTTP regression](../src/main/tests/hierarchy_room_type.rs) |
| `upstream-ready` | Apply `suggested_only` to child state as well as traversal | The [client](../src/api/client/space.rs) and [federation](../src/api/federation/hierarchy.rs) routes filter the request's copy of each parent summary. Cached summaries retain the full set of links. [HTTP regressions](../src/main/tests/hierarchy_depth_first.rs) |
| `upstream-ready` | Reject malformed hierarchy continuations and zero page sizes on the client route | Keeps the [token format](../src/service/rooms/spaces/pagination_token.rs) and permits a different positive limit on each page. The [client handler](../src/api/client/space.rs) propagates the parser's Matrix error. [HTTP regression](../src/main/tests/hierarchy_depth_first.rs) |
| `upstream-ready` | Bound the database worker pool in the [local state fixture](../src/main/tests/state_local_build.rs) | Reuses the [smoke tests](../src/main/tests/smoke.rs) limit across 20 consecutive boots. [Reproduction](TESTING.md#native-federation-checks) |
| `infrastructure` | [Additional client reads](../tests/complement/observe-federation.sh) in two pinned federation fixtures | An opt-in Go build overlay runs against the stock tester. The source checksums tie it to Complement `306d9d22`. [Results](TESTING.md#inbound-federation-and-rejected-events) |
| `upstream-ready` | Recover state for a linear successor of a rejected federation event | [Cache of accepted ancestors](../src/service/rooms/event_handler/rejected_prev.rs), [storage and upgrade behavior](ARCHITECTURE.md#rejected-federation-predecessors) and [restart test](../src/main/tests/federation_rejected_prev.rs). Requires independent review before deployment. |
| `upstream-ready` | Require all named state events on federation fallback | [State assembly](../src/service/rooms/event_handler/fetch_state.rs) checks the reply before using it. The [independent Complement test](../tests/complement/federation_state_test.go) uses the pinned tester with a disposable peer. [Evidence and limitations](TESTING.md#state-across-a-history-gap). |
| `upstream-ready` | Recover device-list departures between sync tokens | [Key changes](../src/api/client/keys/get_key_changes.rs) reuse the [existing membership snapshots](ARCHITECTURE.md#device-tracking-after-an-interval-offline). The newer upstream route takes `RumaInline`. Retain that extractor when porting. [HTTP and inter-server checks](TESTING.md#device-tracking-between-two-sync-tokens). |
| `upstream-ready` | Deliver device departures to both sides during incremental sync | [Classic and Sliding Sync](ARCHITECTURE.md#device-tracking-during-sync) use the prior membership checks from `c70b4f265`. Upstream `a5cef0cbd` passes classic sync's user through `requester.user_id`. The transient departure watch uses the existing index. |
| `upstream-ready` | Select archived-room state at the start of the filtered timeline | [Archive window](ARCHITECTURE.md#filtered-archived-timelines) and [fixture](../src/main/tests/sync_left_foreign_count.rs). Upstream `a5cef0cbd` also chooses the first event before filtering. Keep its requester context when porting. |
| `upstream-ready` | Report forced removals on initial sync | The [upstream guard](https://github.com/matrix-construct/tuwunel/blob/a5cef0cbd84a516c4cc4275891abbadfd352ee6b/src/api/client/sync/v3/left.rs#L168-L171) still drops all departures by default. Keep its requester context when porting. [The kick exception](TESTING.md#initial-sync-after-removal) is limited to sync notification. |
| `upstream-ready` | Announce the device list on a local user's first shared room with a peer | [Join and queue handling](ARCHITECTURE.md#device-tracking-on-first-contact) use the existing device stream and privacy settings. The accepting server gets a bounded wait after the room locks are released. No schema changes. [Peer tests](TESTING.md#first-device-update-on-a-federated-join) |
| `infrastructure` | Restore three Complement cases for interrupted and restarted peers | [Docker-only timing](TESTING.md#federation-delivery-across-restarts) accommodates temporary removal of container aliases. Refresh the tester baseline when porting. No runtime default or test code changes. |
| `upstream-ready` | Recover shared messages between a leave and a remote rejoin | [Placement with the join](ARCHITECTURE.md#filling-the-gap-before-a-remote-rejoin) uses the current event guards and timeline tables. When porting, keep upstream's pending redactions (`e122a5caf`) in the shared history write and the boundary change in `f9c982243`. [Two-server checks](TESTING.md#shared-history-on-a-remote-rejoin) and [review scope](SECURITY.md#history-at-a-remote-rejoin). |
| `upstream-ready` | Restrict current-state visibility for events without a snapshot | [The shared visibility check](ARCHITECTURE.md#visibility-while-a-message-is-pending) uses the existing checked position reader and verifies the installed ID for unplaced state. Upstream `a5cef0cbd` still has the current-state fallback in this path. [Service and peer tests](TESTING.md#pending-message-visibility). The [thread reader](TESTING.md#recovering-a-thread-reply-without-a-reverse-index) can establish placement from the exact accepted row when the reverse index is absent. |
| `infrastructure` | Preserve checks within the deep-chain failure | The pinned test expects direct client access to rejected events. [Record the actual failure](TESTING.md#rejected-events-in-the-deep-chain-test) and gate on the exact refusal. Revisit the check at the next Complement update. |
| `infrastructure` | Isolate [reduced joins](TESTING.md#reduced-join-responses-and-background-state-recovery) from background recovery | [A standalone peer](../tests/complement/omitted_members_test.go) checks the current synchronous request at the join boundary without changing pinned Complement. Keep a complete roster as the acceptance criterion when adding asynchronous recovery. |
| `upstream-ready` | Request history hidden behind a stored predecessor | [A bounded window](ARCHITECTURE.md#retrying-an-incomplete-predecessor-chain) per walk, including after a failed delivery. Validate the strict room's JSON before submitting any candidate. [Peer tests](TESTING.md#retrying-history-after-a-non-canonical-reply) cover an invalid batch and a later valid one. |

Use `fork-specific` for deliberate Iskra behavior and `experimental` for opt-in proposals. A candidate for upstream can be reviewed or cherry-picked independently. Upstream submission is a separate maintainer decision.

## Identifier storage

The first four upstream commits after the fork point address one data integrity issue. All four were authored by Jason Volk. They share the fork's [Apache-2.0 license](https://github.com/matrix-construct/tuwunel/blob/14499a865fe8d71a0b245590a7dbfcf42f4d94ed/LICENSE) (Git blob `a2b8feec0bf6da5b76c41e9c6fe5515c3048d8b3`). Each revision declares `Apache-2.0` in the workspace manifest. The range changes no manifest, dependency or license file.

| Original revision | What a read failure must do |
| --- | --- |
| [`84f0e8a8e`](https://github.com/matrix-construct/tuwunel/commit/84f0e8a8edc355fba27fdd32dca83e7b0dbd45c8) | Stop initialization when the global counter cannot be read. An absent key starts at zero. |
| [`f0d34ea82`](https://github.com/matrix-construct/tuwunel/commit/f0d34ea82e236f4d4cc4ce58d5f6e9138abd2173) | Preserve the event ID mapping, including batched lookups. |
| [`3bd62cbd7`](https://github.com/matrix-construct/tuwunel/commit/3bd62cbd7799b8ea796a1ebc10ee2d6d67d521a7) | Preserve the state key mapping even when the first lookup preceded another writer. |
| [`14499a865`](https://github.com/matrix-construct/tuwunel/commit/14499a865fe8d71a0b245590a7dbfcf42f4d94ed) | Preserve the room ID mapping and report an error to callers that need it. |

The integration keeps the original commits in the history. The [space endpoint](../src/api/client/space.rs) needs both depth-first child selection and fallible creation of the continuation's short room IDs. [Shared history](../src/service/rooms/timeline/rejoin.rs) must propagate a failed event lookup before staging recovered messages. The [regression](../src/main/tests/short_mapping_retention.rs) exercises the three mappings together. The original fork point remains the reference for historical test results.

The fork's [rejection handler](../src/service/rooms/event_handler/rejected_prev.rs) also checks for errors while applying an accepted predecessor to its snapshot. The [visibility fixture](../src/service/rooms/state_accessor/user_can/tests.rs) now requires an allocated room ID. With the four commits integrated the common ancestor with the audited `a5cef0cbd` is `14499a865`, leaving 149 upstream commits outside this range. See the [local checks](TESTING.md#persistent-identifiers).

### Counter startup errors

The fork propagates a [database initialization error](../src/service/globals/data.rs) through the existing service builder. At [the integrated revision](https://github.com/matrix-construct/tuwunel/blob/14499a865fe8d71a0b245590a7dbfcf42f4d94ed/src/service/globals/data.rs#L43-L54) failure here panicked. Both versions refuse startup. The [local check](TESTING.md#starting-with-a-stored-counter) requires a normal error and retains the original row.

### Compact ID values

The upstream [scalar decoder](https://github.com/matrix-construct/tuwunel/blob/14499a865fe8d71a0b245590a7dbfcf42f4d94ed/src/database/de.rs#L37-L48) supports composite records, with an optional trailing separator. The [ID writer](../src/database/ser.rs) emits a single eight-byte big-endian number. The fork uses the existing fallible [fixed-width decoder](../src/core/utils/bytes.rs) for all four forward mappings and for batched event IDs. The [allocator](../src/service/rooms/short/mod.rs) checks writability after a locked miss, before dispatch. There is no new query on the hit path. [Tests](TESTING.md#exact-width-reads-and-read-only-stores) cover malformed values and read-only stores.

## Authorization ancestry

The fork carries Jason Volk's [`9fe99a4ff`](https://github.com/matrix-construct/tuwunel/commit/9fe99a4ff93c00756a26566889536e752faffe47) for [state resolution](TESTING.md#resolving-state-with-an-unreadable-ancestor). The four source and test files match that revision. We checked the Apache-2.0 workspace declaration and [license](https://github.com/matrix-construct/tuwunel/blob/9fe99a4ff93c00756a26566889536e752faffe47/LICENSE) against the fork's license blob. The patch changes no dependencies. The added test notes and compatibility assessment belong to the fork.

For a read-only database, Jason Volk's [`d0724f232`](https://github.com/matrix-construct/tuwunel/commit/d0724f2321546eb5a0970750647b12f1c20dfd25) prevents an insert when an uncached chain has been calculated. The license and workspace declaration match the previous change. The fork adds a [writable, read-only and writable sequence](../src/service/rooms/auth_chain/tests.rs) to verify both the returned chain and when the cache is populated.

## Membership requests

Jason Volk's [`c94a0db13`](https://github.com/matrix-construct/tuwunel/commit/c94a0db13362bfe90c3985832a01a6cd00594724) retains request attribution across the join and knock routes. The [license](https://github.com/matrix-construct/tuwunel/blob/c94a0db13362bfe90c3985832a01a6cd00594724/LICENSE) has the same Apache-2.0 blob and the workspace declaration matches. All four source and fixture files match that revision. See the [request identity tests](TESTING.md#server-identity-for-joins-and-knocks) for the interpretation of the common endpoint tables.

## One-time key ordering and synchronization

The [seven commits following `14499a865`](https://github.com/matrix-construct/tuwunel/compare/14499a865fe8d71a0b245590a7dbfcf42f4d94ed...9c6bc456eecbf7c621a641f8656b2bd94f7aba93) are by Jason Volk. Before merging, we checked the Apache-2.0 workspace declaration and identical [license](https://github.com/matrix-construct/tuwunel/blob/9c6bc456eecbf7c621a641f8656b2bd94f7aba93/LICENSE) blob `a2b8feec0bf6da5b76c41e9c6fe5515c3048d8b3` at each revision.

- [`00464b3b4`](https://github.com/matrix-construct/tuwunel/commit/00464b3b48e1ec3091dfb1acf97cd11b0d6a0b5c) and [`d229c611d`](https://github.com/matrix-construct/tuwunel/commit/d229c611de0b2f7b38b7ee50bf85c420618d33a2) update the MSC tables. The fork retains its [tested departure behavior](TESTING.md#device-departures-in-incremental-sync) in both MSC4543 rows.
- [`65abe34d8`](https://github.com/matrix-construct/tuwunel/commit/65abe34d8637da2c2ca0d3d51ec8ad5e294f9735) groups the [one-time key tests](../src/service/users/tests/one_time_keys/mod.rs).
- [`3af8f3d92`](https://github.com/matrix-construct/tuwunel/commit/3af8f3d921c81c73a3036cbe97c21bfa765ddd37) and [`ed1a86dbe`](https://github.com/matrix-construct/tuwunel/commit/ed1a86dbe5275e9425da21085096389b683a67cc) serialize concurrent uploads for one device and scan its existing pool at most once per upload.
- [`17825df66`](https://github.com/matrix-construct/tuwunel/commit/17825df667e3ac374ba07af73e72043ed6c5b908) and [`9c6bc456e`](https://github.com/matrix-construct/tuwunel/commit/9c6bc456eecbf7c621a641f8656b2bd94f7aba93) serialize fallback claims against uploads and commit a sync mark with each claim that changes the keys.

The [key service](../src/service/users/keys.rs) keeps the fork's device-list notification on join. The storage format and the sorting of previously uploaded keys stay unchanged.

### Keeping the fallback used

Jason Volk's [`f6209c332`](https://github.com/matrix-construct/tuwunel/commit/f6209c3329de31d54386841a488e6f7b6334b4df) compares an incoming fallback with the latest stored key for that algorithm. We verified the same Apache-2.0 workspace and license blob. The MSC2732 row already had a score of 100 at the earlier merge base. We applied the upstream description and kept the [client retry results](TESTING.md#retrying-an-uploaded-fallback-key) separate from that score.

### Key upload diagnostics

The fork replaces raw key fields and decoder text in [device uploads](../src/api/client/keys/upload_keys.rs) and [one-time key validation](../src/service/users/keys.rs) with fixed diagnostics. [A local test](TESTING.md#key-upload-diagnostics) checks both the response and the log. A stored device key is considered missing only on a missing-record error.

### Incomplete key storage

The fork uses [fallible iteration](../src/service/users/keys.rs) during duplicate detection and claims. The [claim helper](../src/api/client/keys/claim_keys.rs) delegates the distinction between an empty pool and a failed read to the service. Both sync mark dispatch and one-time key mutation require a writable store. The index representation is unchanged. Upstream candidates should include [both test configurations](TESTING.md#claims-with-incomplete-storage).

### Device removal and the new pool lock

The upstream per-device pool lock also protects [device cleanup](../src/service/users/device.rs) here. Keep the order of the two locks and the [regression test](TESTING.md#outstanding-key-writes-at-device-removal) when integrating later changes to logout or device storage. No new column or row format is needed.

### One-time and fallback key selection

The [combined service operation](../src/service/users/keys.rs) shares one lock between both halves of a local claim. The single-pool methods remain available. Keep the [ordered refill case](TESTING.md#claim-during-a-refill) when updating the HTTP or federation claim paths.

### Capacity and observable counts

Iskra retains Tuwunel's [per-device limit](../src/core/config/encryption.rs) across algorithms, including the existing ID-ordered input window and the policy of evicting older rows. [MSC4225](https://github.com/matrix-org/matrix-spec-proposals/pull/4225) specifies claim order across uploads. The capacity policy is local. [Synapse](https://github.com/element-hq/synapse/blob/aaab45681e2bfad5a7579f714db541d8745766a8/synapse/handlers/e2e_keys.py#L1006-L1027) can reject an upload over its per-algorithm threshold. Our [test](TESTING.md#key-counts-at-capacity) requires an accurate count for the actual retained keys. In a future merge, keep removals in the same batch as insertions and the sync mark.

### Matrix Rust SDK driver

The [optional client package](../tests/sdk-swift/Package.swift) depends on the [Apache-2.0 Swift bindings](https://github.com/matrix-org/matrix-rust-components-swift/blob/462ae1a446cd3294158c8353468a6d6fe66c71d9/LICENSE) at release 26.08.11. The pin matches the version used by Iskra. SwiftPM supplies the published FFI binary so the [cold start test](TESTING.md#matrix-rust-sdk-cold-start) exercises the client's crypto and sync implementation. No SDK code is vendored or linked into the homeserver. The native test harness remains optional and does not change Complement's baseline.

## Backup version errors

[PR 753](https://github.com/matrix-construct/tuwunel/pull/753) merged as [`cfb416973`](https://github.com/matrix-construct/tuwunel/commit/cfb41697345603bf5cab5a3054a619fce350f90b). The fork took [changl's original `8dd18b9e7`](https://github.com/matrix-construct/tuwunel/commit/8dd18b9e703564ddfa6c33c30191b31f2407f662) without changing any of its four files. The affected manifests inherit Apache-2.0 from the workspace. Its license file matches the fork's blob `a2b8feec0bf6da5b76c41e9c6fe5515c3048d8b3`. Preserve the [metadata error fixture](TESTING.md#missing-backup-versions-and-storage-errors) and the bounded scan over this user's version prefix during a future sync. This change covers read errors, including undecodable rows. JSON objects with missing required fields and reads of session data require separate checks.
