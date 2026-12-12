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

## Operational boundaries

- Native credentials, UIA, external identity providers, the native OAuth issuer and MAS provisioning have different token and session owners. Configuration determines which flows discovery advertises. [Authentication guide](authentication.md) · [Feature discovery](../src/api/client/versions.rs)
- Media metadata and content may live on different stores. Database recovery and media recovery need separate verification. [Storage providers](../src/service/storage/provider) · [Backup procedures](backups.md)
- The GitHub Actions workflows select test vectors, then Docker Bake constructs corresponding toolchain, dependencies, binary and runner images. The acceptance suites exercise external clients and peers. Cargo unit tests can exercise protocol rules without a booted homeserver. [Workflows](../.github/workflows) · [CI pipeline](development/testing/pipeline.md) · [Local testing](TESTING.md)
