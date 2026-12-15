# Iskra Tuwunel architecture

The fork starts with the upstream Rust workspace. Its operator and crate guides cover configuration, build features and the full dependency graph. This page follows the runtime boundaries that matter for compatibility patches. [Workspace guide](development.md) · [Manifest](../Cargo.toml) · [Resolved dependencies](../Cargo.lock)

## From HTTP to storage

| Boundary | Code | Responsibility |
| --- | --- | --- |
| Process | [main](../src/main), [router](../src/router) | Start the Tokio runtime and services, serve HTTP with Axum/Tower, apply layers and coordinate shutdown. |
| Protocol | [API extractor and dispatch](../src/api/router), [client](../src/api/client), [federation](../src/api/federation) | Convert HTTP to typed Ruma requests. Select access-token, appservice or signed-server authentication. Handlers turn service results into Matrix responses. Admin, OIDC and MAS have separate API crates. |
| Runtime state | [Services](../src/service/services.rs), [workers](../src/service/manager.rs) | Own account, room, media, appservice, OAuth and delivery state. A service can use another service through the registry. Workers handle queued work and shutdown. |
| Protocol rules | [Matrix model](../src/matrix), [room state algorithms](../src/matrix/room/state) | Represent PDUs and apply rules specific to an event's room version. The dependency on the project's Ruma fork is pinned by revision. |
| Persistence | [map catalog](../src/database/maps.rs), [transactions](../src/database/txn.rs), [migrations](../src/service/migrations) | Named RocksDB column families store keyed state and indexes. A write batch commits across maps in the same engine. A failed WAL sync after a write needs reconciliation. Migrations use markers to track completed work. |
| Shared support | [core](../src/core), [macros](../src/macros) | Configuration, errors, tracing, bounded stream combinators and build-time helpers used across the workspace. |

## Event and sync paths

A local send enters the client API and builds an event against the room state. An incoming federation transaction goes through signed request authentication, event parsing, event checks and the room's incoming-event handler. The two paths meet in the timeline and state services. Durable post-commit records tie effects such as appservice and federation delivery to the event transaction. A worker completes the effect or parks a failed record. Changing event admission or ordering can affect later federation and sync after a restart. [Incoming PDUs](../src/service/rooms/event_handler/handle_incoming_pdu.rs) · [Timeline](../src/service/rooms/timeline) · [Obligations](../src/service/rooms/obligations/mod.rs)

Classic sync builds joined, invited and left room responses relative to a position. Simplified Sliding Sync adds list selection, required state, room subscriptions and extensions. The sync service watches changes that should wake long polls. A change to a room projection should be checked on the first response, on a later response and after a client resumes with an old position. [Classic sync](../src/api/client/sync/v3) · [Sliding Sync](../src/api/client/sync/v5) · [Watchers](../src/service/sync/watch.rs)

### Filtered archived timelines

In [classic sync](../src/api/client/sync/v3/left.rs), an incremental token selects departures by position. Initial sync with `include_leave` requests all retained departures. Without that option a real ban or a leave sent by someone other than the requester still qualifies, following [Synapse's notification behavior](TESTING.md#initial-sync-after-removal). An absent event or a synthetic leave cannot establish a forced removal. Room filters, the token boundary and the forgotten marker take precedence.

A direct timeline read at the recorded departure count can rule out a self-authored leave without loading a room snapshot. A count from another implementation may point beyond the departure. Any other result goes through the normal membership lookup, which also supplies the event for users who never joined. The code preserves the existing storage format and incremental path.

The [classic sync archive](../src/api/client/sync/v3/left.rs) bounds the room scan at the user's departure. For a positive limit the room filter and ignored-sender rules run on that bounded window before selecting the first event. Legacy `state` uses that event's preceding snapshot. The previous behavior could choose a hidden creation event, find no preceding state and substitute the later departure snapshot. `state_after` continues to use the end of the user's membership.

An empty filtered page retains the scan's resume position or its oldest examined event. With a zero limit the server still reads one event so the caller can receive their own departure in state. These choices preserve the scan budget and the existing handling of imported departure positions. See [the HTTP fixture](TESTING.md#state-at-the-start-of-an-archived-timeline).

### Filling the gap before a remote rejoin

The [ordinary backfill path](../src/service/rooms/timeline/backfill.rs) gives old messages negative positions. A message sent after the last local user departed belongs after the leave. Prepending it could place it inside an earlier membership interval. The [join service](../src/service/membership/join.rs) compares its held snapshot with the admitted pre-join state. Only an unchanged snapshot qualifies. A first join drops its response map before saving the snapshot.

For a single forward extremity and a single new predecessor, [timeline recovery](../src/service/rooms/timeline/rejoin.rs) asks the accepting server for [missing events](https://spec.matrix.org/v1.19/server-server-api/#post_matrixfederationv1get_missing_eventsroomid) once. A backward walk from the join must reach the held event by reference hashes and consume the entire answer. Each depth through the join must increase by one until the [room version limit](https://spec.matrix.org/v1.19/rooms/v11/#event-format) is reached. It accepts a linear path of messages and encrypted messages in rooms with `shared` or `world_readable` history. The held state applies at every position because no intervening event can change state. Signature, declared auth, positional auth, server ACL and policy checks precede placement. The normal receive path still persists verified outliers. This path keeps the verified copies private until all checks succeed.

The existing federation and room state guards span the request. Recovery has a two-second budget, up to 50 events and at most 65,535 bytes per event. After the last fetch, take all event guards together in key order. The [join write](../src/service/rooms/timeline/append/install.rs) places them in causal order in the normal stream, attaches the snapshot and stages reference, timestamp and search rows. The oldest position permit stays live through the commit. The recovered messages generate no push, appservice or federation deliveries. They share the ordinary backfill limits for relation indexing. Larger gaps, different snapshots, forks, sticky events and rooms with server-assigned event IDs still need a more general solution.

### Rejected federation predecessors

The [incoming handler](../src/service/rooms/event_handler/handle_outlier_pdu.rs) distinguishes an authorization denial from an unavailable dependency. For a signed event with a matching content hash, the number of named auth events can itself prove denial. More entries than the room version's [allowed state keys](../src/matrix/room/state/resolution/event_auth/auth_types.rs) imply a duplicate or an unexpected key. A previously established rejection of a named auth event also requires denial. A missing entry alone leaves the check unresolved.

The [predecessor cache](../src/service/rooms/event_handler/rejected_prev.rs) handles linear chains with reference-hash event IDs. After a denial at the first authorization step, it checks the event ID against the signed object and records only `(room, rejected ID) → accepted ancestor ID`. The ancestor must belong to this room and have a timeline entry and a state snapshot. Consecutive denials carry the same ancestor forward, so looking it up requires no recursive walk. The optional RocksDB family `roomideventid_rejectedprev` uses the 64 MiB FIFO cache profile with a seven-day compaction TTL. A writable boot creates it on older databases. A read-only opening without the family treats it as empty. Room purge and cache clearing remove entries.

On a hit, the [single-predecessor path](../src/service/rooms/event_handler/state_at_incoming.rs) reads the accepted ancestor again, reconstructs the state after it and checks the create event. The successor keeps its signed references and passes through normal positional and current-state authorization. A miss follows normal history recovery. The cache holds no event content, grants no access to an event and creates no timeline, outlier, forward-extremity or authoritative state row for the denial. A soft failure still has its own state row. Multiple predecessors and rejections during positional checks follow the existing resolution paths.

### Recovering state from a peer

When local resolution cannot reconstruct the preceding snapshot, [state assembly](../src/service/rooms/event_handler/fetch_state.rs) requests the peer's state IDs. The shared [auth fetcher](../src/service/rooms/event_handler/fetch_auth.rs) may return an unordered subset. Assembly therefore compares its results with the distinct advertised IDs before interning state keys. Missing dependencies defer the upgrade. Duplicate copies of one ID collapse to one request, while two different events for the same key still invalidate the snapshot. See the [security boundary](SECURITY.md#state-fetched-across-a-history-gap).

### Retrying an incomplete predecessor chain

The [predecessor walk](../src/service/rooms/event_handler/fetch_prev.rs) can start from an event with an immediate parent already cached outside the timeline. That parent can itself refer to missing history. At the first missing ancestor the walk asks for one window from the new tip back to the accepted room extremities. The same walk cannot ask for another window. Known ancestors and verified rejection records consume no window. The common path where all parents are on the timeline never enters the outlier loop. A timeline position remains a boundary even when its PDU row is missing. In that case the existing state walk detects the missing body and requests state from federation. A malformed position or failed storage read aborts this look-up.

The service bounds the returned array before decoding the events. In strict rooms every object must decode as canonical JSON before any is passed to the outlier handler. Signatures, room identity, auth checks and eventual timeline placement remain separate decisions per event. A well-formed empty response leaves the individual fetch path available. When a retry cannot get a response and no concurrent delivery closed the gap, the event stays pending. A first lookup with an unavailable peer still uses its existing fallback.

### Visibility while a message is pending

[Room event reads](../src/api/client/room/event.rs) can find an outlier by ID while federation is still resolving its predecessors. The [visibility check](../src/service/rooms/state_accessor/user_can.rs) uses the event's snapshot when present. Without a snapshot, a non-state event must have a timeline position before current room state can decide access. This keeps the fallback available to older backfilled messages. A remote join supplies state events without timeline positions. These can use the fallback only when the room holds the exact event ID at the matching type and state key. The lookup and visibility decision use the same snapshot. A candidate for the same key cannot rely on its own proposed membership.

A normal placement can commit between the first snapshot read and the position lookup. On that path the reader checks for the committed snapshot again before falling back. Backfill positions have no corresponding snapshot. An ordinary event with its own snapshot incurs no extra lookup.

A [thread walk](../src/service/rooms/pdu_metadata/bundling.rs) already reads accepted replies by position. If the event has neither its own snapshot nor a reverse mapping, the visibility check can read the exact position in the root's room again. The stored event and room IDs must match. This exceptional read never repairs the index or authorizes a subsequent lookup by ID. The sender's private fields still require a successful reload by ID.

### Device tracking after an interval offline

The [key changes route](../src/api/client/keys/get_key_changes.rs) reads the user and room change streams for `(from, to]` and checks current sharing once per distinct peer. The [users service](../src/service/users/device_lists.rs) computes departures from the existing timeline snapshots and the requesting user's retained memberships. It needs no new database rows. A departure affects peers who shared an encrypted room at the start. In a retained room, only replaced or removed state entries can lose a join.

The end of the interval matters across rooms. A second shared encrypted room keeps the peer tracked. Where its state still matches the requested position, the membership index answers that check. If the room has moved on, the service uses its historical snapshot. A profile update that replaces a join with a join therefore leaves tracking intact. The query visits the requester's joined and retained left rooms. Enumerating all members is confined to rooms the requester stopped sharing. See [coverage and scope](TESTING.md#device-tracking-between-two-sync-tokens).

### Device tracking during sync

The [shared sync code](../src/api/client/sync/mod.rs) combines two sources. In joined rooms, membership changes nominate peers who left or were banned. In rooms the requester left, the [users service](../src/service/users/device_lists.rs) retrieves the peers from the previous sync position. Both sources require prior encrypted-room membership. The server checks each distinct candidate for another shared encrypted room and removes confirmed departures from `changed`.

Classic sync already collects departures in its room pass. [Sliding Sync](../src/api/client/sync/v5/extensions/e2ee.rs) also serves clients that request E2EE without subscribing to any rooms. To avoid a scan of all retained leaves on each poll, the connection holds a [watch](../src/service/sync/watch.rs) on the user's existing departure index and the position it covers. Registration precedes the sample of the next batch. A concurrent write therefore also invalidates the following pass. Only an unchanged watch at the requested position permits skipping the scan. Retries from an older position, closed watches and restarts fall back to the index. The watch stays in memory and leaves the persisted connection bytes unchanged.

### Device tracking on first contact

The [join service](../src/service/membership/join.rs) asks [users](../src/service/users/keys.rs) to check device subscriptions after either join path has released its room locks. Start with the participating remote servers in the joined room. Remove those already present in an eligible room the user joined earlier. A single remaining candidate takes an indexed lookup per earlier room. With multiple candidates, stream the other room's servers once. This bounds temporary storage by the current room's server count and avoids scanning the entire room list of a large peer. The join position orders two joins that have both committed before either notification runs.

The first new subscription advances the existing per-user stream once using a current device. [The federation sender](../src/service/sending/sender/select/device_changes.rs) can still coalesce updates. Existing subscribers, local clients and interested appservices can also observe this update. Each new peer can read the initial device inventory separately. No version or message is allocated per device. A repeat join or a room with only existing subscribers requires no change record. Device creation still covers a user who joins before registering their first device.

On a remote join only, [the sending service](../src/service/sending/data.rs) waits up to 250 ms for the server that accepted the join. It observes the selection cursor and active transaction rows. The cursor alone advances before delivery. This gives the peer time to observe the device change with the membership change. A late or overlapping sync can still report the same user twice. The bounded wait holds no room or device lock. Delivery to other servers and all retries remain asynchronous.

### Device key storage and selection

The [client](../src/api/client/keys/claim_keys.rs) and [federation](../src/api/federation/user.rs) handlers share one [local selection operation](../src/service/users/keys.rs). A lock on the user and device covers the search for an unclaimed key of the requested algorithm and the decision to use a fallback. Only a complete miss permits that second read. The separate device lock covers identity changes. [Removal](../src/service/users/device.rs) acquires the device lock before the key pool lock and clears metadata before releasing either.

The one-time key index sorts rows by device and then by upload count. An upload stages new keys, any evictions needed for the [configured device limit](../src/core/config/encryption.rs), and a change mark in one database batch. A claim likewise commits a removal or a first use with its mark. The oldest outstanding count permit keeps the sync frontier behind the uncommitted writes. Device identity, one-time keys and fallback keys in a single HTTP upload still use separate operations. See [capacity tests](TESTING.md#key-counts-at-capacity) and [recovery limits](SECURITY.md#incomplete-one-time-key-storage).

## Operational boundaries

- Native credentials, UIA, external identity providers, the native OAuth issuer and MAS provisioning have different token and session owners. Configuration determines which flows discovery advertises. [Authentication guide](authentication.md) · [Feature discovery](../src/api/client/versions.rs)
- Media metadata and content may live on different stores. Database recovery and media recovery need separate verification. [Storage providers](../src/service/storage/provider) · [Backup procedures](backups.md)
- The GitHub Actions workflows select test vectors, then Docker Bake constructs corresponding toolchain, dependencies, binary and runner images. The acceptance suites exercise external clients and peers. Cargo unit tests can exercise protocol rules without a booted homeserver. [Workflows](../.github/workflows) · [CI pipeline](development/testing/pipeline.md) · [Local testing](TESTING.md)

### Persistent identifiers

Room storage uses short numeric IDs so the same event, room and state key can be referenced by several indexes. [Allocation](../src/service/rooms/short/mod.rs) reads the mapping, locks the identity on a miss and looks again. Only an absent mapping on the second read permits allocation. Event and state key IDs have paired reverse mappings written in the same transaction. The batch iterator may complete other independent lookups before a caller observes an error.

The [global counter](../src/service/globals/data.rs) persists the dispatched number and tracks the retirement of outstanding permits. Only an absent counter starts at zero. These numbers remain internal to the store. Matrix clients should treat [sync tokens](https://spec.matrix.org/v1.19/client-server-api/#get_matrixclientv3sync) as opaque. The [upstream integration](UPSTREAM.md#identifier-storage) retains the on-disk representation, transaction boundaries and locks.

Each forward mapping is an eight-byte big-endian number. A short or long value returns an error, including in an event batch. A read-only or secondary store can resolve a known mapping. A genuine miss that would create a new mapping returns an error before the counter dispatches. This saves the write without scanning the other indexes.
