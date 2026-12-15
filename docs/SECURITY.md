# Security boundaries

This is the fork's engineering threat model. The inherited [private disclosure policy](../SECURITY.md) describes how to contact the upstream maintainers.

| Boundary and assets | Required behavior | Review evidence |
| --- | --- | --- |
| Clients, administrators and appservices | Bind actions to the authenticated user and device. Check appservice namespaces, administrative permissions and UIA on operations that require them. Protect bearer credentials, backups and registration secrets in storage and logs. | [Scheme dispatch](../src/api/router/auth/dispatch.rs), [appservice authentication](../src/api/router/auth/appservice.rs), [UIA](../src/service/uiaa) |
| Homeserver peers and room state | Validate signatures, room version, event authorization and membership before adopting remote state. A valid request signature identifies the peer, while event authorization governs each state transition. Preserve history visibility on read paths and caches. | [Signed requests](../src/api/router/auth/server.rs), [incoming events](../src/service/rooms/event_handler), [state resolution](../src/matrix/room/state) |
| Devices, key material and recovery | The homeserver distributes device keys and stores encrypted backup material. Device trust decisions and message decryption belong to clients. Review responses for departed users, revoked devices, cross-user access and concurrent updates. | [Key APIs](../src/api/client/keys), [backup API](../src/api/client/backup), [crypto expectations](../tests/complement-crypto/results.jsonl) |
| Outbound HTTP, joins, push and media | Constrain destinations, redirects, work queues, retries, response sizes and disk usage. Network policy and timeouts must hold during retries and federation. Treat downloaded media and federation content as untrusted. | [Resolver](../src/service/resolver), [HTTP client](../src/service/client), [media](../src/service/media), [sending](../src/service/sending) |
| Database, operator and backups | Commit dependent indexes with the authoritative change. Verify restart/retry behavior, access to backup stores and restoration of media. Operators have privileged access to server-held data, metadata and unencrypted rooms. | [Transactions](../src/database/txn.rs), [post-commit effects](../src/service/rooms/obligations), [operator backup guide](backups.md) |

Use existing cryptographic libraries and room-version rules. Keep request bodies, passwords, bearer tokens, private keys and message content out of new diagnostics. Preserve the deployment's telemetry choices. For work on auth, federation, crypto or permissions, record the affected trust boundary, expected rejection, data retained on failure and test coverage. Obtain independent review before production deployment.

### Hard rejection and missing evidence

The [controlled federation runs](TESTING.md#inbound-federation-and-rejected-events) exposed a delivery failure in room v12. A 404 alone cannot distinguish a rejected event from unavailable evidence. The [predecessor cache](ARCHITECTURE.md#rejected-federation-predecessors) records a link only after a definitive auth denial with a verified signature, matching content and reference hashes, one predecessor and an accepted ancestor in the same room. It retains identifiers in a separate bounded column family. It must never supply an event to a client, an auth check or a state snapshot. Eviction can cost a history fetch or delay a successor.

The [regression](../src/main/tests/federation_rejected_prev.rs) distinguishes missing evidence from proven denial. It checks the absence of records after signature, content-hash and ID mismatches, refuses to use a rejected auth dependency and exercises a sender who joined too late for the recovered state. A restart separates the denials from a successful delivery and retry. Independent review of the cache, state reconstruction and admission logic remains required before production deployment.

### State fetched across a history gap

The [state fallback](../src/service/rooms/event_handler/fetch_state.rs) requires the full set of distinct IDs the peer lists in `pdu_ids`. An event with an unavailable auth dependency can leave a gap even when other state events and the original create event are available. An unresolved snapshot stops the upgrade before positional authorization, keeping the incoming event off the timeline. Independently verified outliers can remain stored for a future retry.

Equality with the advertised set cannot prove that the peer disclosed every state key. The server follows each event's auth references through the existing fetcher. A peer's `auth_chain_ids` list alone grants no authority. The [v10 fixture](TESTING.md#state-across-a-history-gap) exercises a missing dependency and a complete control. Review the availability tradeoff and event admission independently before deploying.

### Device-list visibility

Device changes identify users even without any key material. For [key changes](../src/api/client/keys/get_key_changes.rs), the requester's own updates remain visible. Another user's updates require current shared membership. A room's change log can include users who left before the requester arrived.

The [departure calculation](../src/service/users/device_lists.rs) checks the requester's prior join and encryption in the selected room snapshot. Only joined peers from that snapshot can become candidates. A subsequent join after the requester left, an unaccepted invitation and a plaintext room cannot supply a new candidate. The endpoint excludes forgotten rooms and skips unavailable source snapshots. Missing historical data can make recovery incomplete. The server retains no additional key or membership data for this computation. Review visibility and the cost of large departures before production deployment.

The [sync paths](ARCHITECTURE.md#device-tracking-during-sync) apply the same historical membership checks. A leave or ban can replace an invitation. The server must establish that both users had joined at the previous position before reporting the other user. The live watch carries a change signal only. Clients can replay a previous position, so review the cost of rescanning long membership histories and rooms with many members. Classic sync still derives candidates from its selected rooms. Interleaved membership updates can affect the final check for another shared room, which uses the current membership index.

### Joining a room with new device subscribers

Only a completed local user join with a current membership record can trigger the [first-contact update](ARCHITECTURE.md#device-tracking-on-first-contact). Invite destinations and join routing hints confer no subscription. The existing per-device lock orders the announcement against deletion. The sender applies the configured device-name visibility and loads public identity keys only. The optional encrypted-room restriction applies both to the new room and to previous subscriptions.

Review the cost of first contact for users who share many rooms and the ordering of joins, departures, device removal and retries before production. Membership and device publication use separate writes. A crash between them can leave the peer dependent on a later update or initial query. State replays can also move join positions and cause extra updates.

### Reading an archived room

Initial notification of a removal requires the requester's own departure in room state. A timeline lookup at the recorded count can suppress a voluntary leave. It cannot grant access. [Check both local and remote removals](TESTING.md#initial-sync-after-removal), including a banned user who never joined a private room. Only that user's membership may appear there. Repeat with a zero timeline, a shifted count and a forgotten room. Review the cost of accounts with many retained departures and many forced removals before rollout.

For [filtered timelines](ARCHITECTURE.md#filtered-archived-timelines), select the start of legacy state within the authorized window. The departure still bounds the timeline, its pagination cursor and the end-state lookup. The archive retains its special checks for forgotten rooms and users who never joined. A filtered page can be empty, so test its cursor against later messages as well as checking both forms of state. Review these visibility boundaries before deployment.

### History at a remote rejoin

The [rejoin check](../src/service/rooms/timeline/rejoin.rs) runs only after the join passes authorization against the admitted response. Treat the response order, claimed event IDs and timestamps as untrusted. Each predecessor must be bound to the same room and the complete path must be anchored locally. Reject a branch, a duplicate, a state event or an unconnected extra. Retain the usual checks for blocked servers, content hashes, signatures and declared auth. Require a second successful authorization against the matching historical state. A missing auth dependency, an inconclusive policy check, a failed read or a soft-failed event prevents placement.

A failed attempt leaves the gap. A valid rejoin can still succeed. The verified messages stay out of readable outlier storage while the batch is checked. An earlier placement wins. Read-time visibility continues to use each event's state and its position relative to a user's departure. Independently review concurrency with purge, redactions, state replacement, the cost of delayed peer replies under the join locks, and behavior on cancellation before deploying.

### Pending messages and client reads

[Client visibility](ARCHITECTURE.md#visibility-while-a-message-is-pending) applies even in a world-readable room. A stored non-state event without its own snapshot or a timeline position remains unavailable. For unplaced state, require the event ID installed at that exact tuple in the snapshot used to decide visibility. A malformed position propagates a read error to callers that distinguish failures from denials. Verify that a direct read and a sync agree, and that later admission restores normal access. This check covers the fallback for missing snapshots. Review messages with a soft-fail snapshot, older remote state that has since been replaced, sticky grants and redaction retention separately before deployment.

A [soft failure](https://spec.matrix.org/v1.19/server-server-api/#soft-failure) has a stored snapshot for later state calculations. The [sticky-event test](../src/main/tests/sticky_events.rs) currently expects a successful client read with sticky metadata removed before the candidate is accepted. Review that behavior separately from the [MSC4354](https://github.com/matrix-org/matrix-spec-proposals/pull/4354) requirement to re-evaluate live candidates after authorization changes. Preserve re-evaluation and test the transition to normal delivery.

For [thread summaries](TESTING.md#recovering-a-thread-reply-without-a-reverse-index), verify both room identity and the precise accepted row on a missing reverse index. A broken index, a missing position or a different event cannot supply that evidence. The relation walk still applies history visibility and ignored-user rules. Review both the sender's private copy and the public copy before production use.

### Retrying missing history

A stored outlier proves neither placement nor completeness of its ancestors. [Retry from the new tip](ARCHITECTURE.md#retrying-an-incomplete-predecessor-chain) at most once per walk, within the fetcher's peer-attempt limits. A malformed canonical value in a strict room invalidates that reply before any entry is submitted for admission. This gives no authority to another event citing it. A later successful response still passes the normal checks.

The ten-event limit and corresponding byte bound based on the [PDU maximum](../src/matrix/pdu.rs) apply to the re-encoded array handed to the handler. Transport and Ruma already received and decoded the outer response by then. Review peak memory at both layers, retries under repeated delivery and the effect of withholding a mixed reply before deploying.

### Identity of stored records

An error reading an allocated number must stop allocation for that identity. Replacing a forward mapping can disconnect existing reverse, state and timeline entries. The [storage regression](TESTING.md#persistent-identifiers) verifies retention and recovery of the original mappings. Keep backups together with their signing identity and media. Never clear the counter or individual mappings to recover startup. The checks cannot detect a missing row that once existed or a wrong value with a valid encoding. They do not reconcile prior inconsistent records.

### Resolving state with local read errors

If a forward or reverse mapping used to reconstruct an authorization chain fails, [state resolution](../src/service/rooms/event_handler/state_at_incoming.rs) must not use a smaller conflict set. The [chain service](../src/service/rooms/auth_chain/mod.rs) distinguishes failures of these lookups from missing event bodies. Its tolerant interface can still serve the readable subset. Incomplete walks must stay out of the cache. A pre-existing cache entry is trusted for the list of numbers it holds. The checks cannot recover IDs already missing from that list. Recheck old cache entries and the gap policy in the independent review before deployment.

### Membership request attribution

For [send_join](../src/api/federation/send_join.rs) and [send_knock](../src/api/federation/send_knock.rs), carry the authenticated request origin into the incoming event handler. Keep the room, sender, membership, state-key, ACL and signature checks in place. The [legacy field check](../src/api/federation/utils.rs) validates its syntax when present. A conflicting event field cannot select another server for request processing. [Signed local tests](TESTING.md#server-identity-for-joins-and-knocks) cover both routes. A separate review including older room versions and restricted joins remains required before deployment.

### Key upload diagnostics

On [`/keys/upload`](https://spec.matrix.org/v1.19/client-server-api/#post_matrixclientv3keysupload) the intended keys are public, but a malformed field can carry arbitrary client data. Use fixed messages for invalid input, identical retries and unreadable stored keys. A decoder error can include the original field value even if the request itself is omitted. The [regression](TESTING.md#key-upload-diagnostics) covers the client response and server log in this upload path. It does not cover external tracing, reverse proxies or every key API.

### Incomplete one-time key storage

A fallback is reusable. Handing it out changes the device's first-use state and can cause the client to rotate it. Treat only a complete search with no matching one-time key as exhaustion. On a read error omit this device from the claim. Preserve claims for other devices and never serve the affected device's fallback. Local omissions do not add a remote server to `failures`.

[Storage tests](TESTING.md#claims-with-incomplete-storage) cover an unreadable index and a read-only copy. The service also refuses claims when the pool column is unavailable. Counters can be observed on the copy, but claiming, uploading and clearing keys need a writable primary. The checks concern the pool index. An invalid **value** found under a readable ID still follows the existing rule that removes the row on claim. A writable restore still requires [clearing old one-time keys](backups.md) before accepting traffic.

Review key selection, state changes on first use, recovery of damaged storage and the replica boundary separately before deployment.

[Device removal](../src/service/users/device.rs) takes the device lock first, then the pool lock. It clears the pool, fallback and metadata before releasing the pool lock. An upload under the pool lock reads metadata directly and must never acquire the device lock. Key-list notifications run after the pool lock is released. This covers concurrent local writers, including a first-use update to a fallback key. Crash recovery across the separate database writes and reuse of the same device ID across sessions still need review.

A [single claim](../src/service/users/keys.rs) holds the same per-device lock from the scan through selection and any usage update. Release between reads would allow a waiting refill to change both the reason to use a fallback and the key returned. The lock protects only local storage. Remote requests run outside it.

The [device limit](../src/core/config/encryption.rs) covers all one-time key algorithms together. New uploads stage excess deletions in the insertion batch. A count read can trim an oversized pool from a previous configuration only after another complete scan under the device's pool lock. It cannot prune a read-only copy. The normal read path keeps a single index scan. Include recovery from unusually large old pools when reviewing memory and lock duration.

### SDK client fixture

The [cold start test](TESTING.md#matrix-rust-sdk-cold-start) runs an explicitly selected local test executable on macOS. Run only a trusted build. The driver accepts a numeric port and constructs a loopback URL. Both accounts, their password, store passphrases, recovery key and message bodies are disposable. The SDK's session delegate keeps state in memory. The test runner pipes the checkpoint directly between client processes, captures no SDK diagnostics, and removes its private scratch directory on completion. The [replacement device](TESTING.md#restoring-history-on-an-empty-device) starts after the original stores are removed. It receives no original access tokens or store passphrase. It requires no app entitlements, Keychain access or real accounts. Forced termination of the test runner can leave a temporary store behind.

### Encrypted key backups

Backup versions and their room/session prefixes belong to the authenticated user. All [session reads](TESTING.md#complete-backup-reads-and-preserved-sessions) require version metadata and a change tag. Treat a failed read as an error before choosing a replacement. A damaged slot cannot establish that the submitted key is better. Aggregate reads serialize with writes for that account. The lock ends before sending the HTTP response. Reading a committed session by ID can proceed during a larger upload. An upload that fails after committing earlier sessions retains them and the associated etag. Server-side checks do not establish trust in a backup's client signatures or decrypt any session.
