//! Tests the short ID mappings against seeded rows.
//!
//! A single-ID lookup's mapping that does not decode, whether found by the
//! first read or by the read under its identity's lock, returns its error and
//! mints no identifier. A batched read returns its read errors too, and takes
//! only a missing mapping for a miss.

use std::{
	fmt::Debug,
	io::{Error as IoError, ErrorKind as IoErrorKind},
	iter::once,
};

use futures::StreamExt;
use ruma::{EventId, event_id, events::StateEventType, room_id};
use tuwunel_core::{
	Err, Result,
	config::Figment,
	utils::{calculate_hash, hash::sha256::Digest},
};
use tuwunel_database::Handle;
use tuwunel_matrix::StateKey;

use super::{ShortId, stored_shorteventid};
use crate::{
	Services,
	test_utils::{fixture, phased_fixture, released_after},
};

const UNREADABLE: &[u8] = b"bad";

fn assert_allocation_error<T: Debug>(result: Result<T>) {
	let error = result.expect_err("a failed allocation must return an error");
	assert!(!error.is_missing(), "a failure must be distinguishable from an absent row");
}

/// Read-only services may reuse existing numbers but cannot allocate
/// missing ones. Even dispatching a number would require writing the counter.
#[tokio::test]
async fn read_only_misses_do_not_dispatch_identifiers() -> Result {
	let config = |phase| {
		Figment::new()
			.merge(("rocksdb.read_only", phase == 1))
			.merge(("database_migrations", false))
	};
	let Some((phase, fixture)) = phased_fixture(2, config).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let short = &services.short;
	let room = room_id!("!existing:localhost");
	let event = event_id!("$existing");
	let missing = event_id!("$absent");
	let kind = StateEventType::RoomName;
	if phase == 0 {
		short.get_or_create_shortroomid(room).await?;
		short.get_or_create_shorteventid(event).await?;
		short
			.get_or_create_shortstatekey(&kind, "")
			.await?;
		return services.db.engine.sync();
	}

	assert!(services.db.is_read_only());
	let counter = services.globals.pending_count();
	let valid = short.get_shorteventid(event).await?;
	assert_eq!(short.get_or_create_shortroomid(room).await?, short.get_shortroomid(room).await?);
	assert_eq!(short.get_or_create_shorteventid(event).await?, valid);
	assert_eq!(
		short
			.get_or_create_shortstatekey(&kind, "")
			.await?,
		short.get_shortstatekey(&kind, "").await?
	);

	assert_allocation_error(short.get_or_create_shorteventid(missing).await);
	assert_allocation_error(
		short
			.get_or_create_shortroomid(room_id!("!absent:localhost"))
			.await,
	);
	assert_allocation_error(
		short
			.get_or_create_shortstatekey(&kind, "absent")
			.await,
	);
	let digest = calculate_hash(once("absent"));
	assert_allocation_error(
		short
			.get_or_create_shortstatehash(&digest, |_, _| Ok(()))
			.await,
	);
	let batch = short
		.multi_get_or_create_shorteventid([missing, event].into_iter())
		.collect::<Vec<_>>()
		.await;
	assert!(
		matches!(batch.as_slice(), [Err(error), Ok(id)] if !error.is_missing() && *id == valid)
	);
	assert_eq!(services.globals.pending_count(), counter);
	Ok(())
}

#[tokio::test]
async fn an_unreadable_digest_mapping_returns_its_error() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let digest = calculate_hash(once("unreadable"));

	services.db["statehash_shortstatehash"].insert(&digest, UNREADABLE);

	let count = services.globals.current_count();
	let created = services
		.short
		.get_or_create_shortstatehash(&digest, |_, _| Ok(()))
		.await;

	assert_digest_refused(services, &digest, count, created).await
}

/// The creator returns the locked read's error even when its first lookup found
/// no mapping.
///
/// The row turns unreadable while the creator waits on the digest's lock.
#[tokio::test]
async fn a_digest_mapping_unreadable_under_the_lock_returns_its_error() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let digest = calculate_hash(once("raced"));
	let mappings = &services.db["statehash_shortstatehash"];
	let lock = services
		.short
		.creating
		.shortstatehash
		.lock(&digest)
		.await;

	let count = services.globals.current_count();
	let written_meanwhile = async { mappings.insert(&digest, UNREADABLE) };
	let creating = services
		.short
		.get_or_create_shortstatehash(&digest, |_, _| Ok(()));

	let created = released_after(lock, written_meanwhile, creating).await;

	assert_digest_refused(services, &digest, count, created).await
}

#[tokio::test]
async fn an_unreadable_event_mapping_refuses_a_second_id() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let event_id = event_id!("$unreadable:localhost");

	services.db["eventid_shorteventid"].insert(event_id, UNREADABLE);

	let count = services.globals.current_count();
	let created = services
		.short
		.get_or_create_shorteventid(event_id)
		.await;

	assert_event_refused(services, event_id, count, created).await
}

/// The creator refuses on the locked read even when its first lookup found no
/// mapping, so an unreadable row is never overwritten.
///
/// The row turns unreadable while the creator waits on the event's lock.
#[tokio::test]
async fn an_event_mapping_unreadable_under_the_lock_refuses_a_second_id() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let event_id = event_id!("$raced:localhost");
	let mappings = &services.db["eventid_shorteventid"];
	let lock = services
		.short
		.creating
		.shorteventid
		.lock(event_id)
		.await;

	let count = services.globals.current_count();
	let written_meanwhile = async { mappings.insert(event_id, UNREADABLE) };
	let creating = services
		.short
		.get_or_create_shorteventid(event_id);

	let created = released_after(lock, written_meanwhile, creating).await;

	assert_event_refused(services, event_id, count, created).await
}

/// A batch can report an unreadable ID without losing its neighbors.
#[tokio::test]
async fn malformed_batched_event_preserves_neighbors() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let other = event_id!("$other:localhost");
	let event = event_id!("$malformed:localhost");
	let valid = services
		.short
		.get_or_create_shorteventid(other)
		.await?;
	let saved = services
		.short
		.get_or_create_shorteventid(event)
		.await?;
	let mappings = &services.db["eventid_shorteventid"];
	let count = services.globals.current_count();
	for bytes in [UNREADABLE, b"12345678\xff", b"123456789"] {
		mappings.insert(event, bytes);
		let batch = services
			.short
			.multi_get_or_create_shorteventid([other, event, other].into_iter())
			.collect::<Vec<_>>()
			.await;

		assert!(
			matches!(batch.as_slice(), [Ok(a), Err(error), Ok(b)] if !error.is_missing() && *a == valid && *b == valid)
		);
		assert_eq!(mappings.get(event).await?.as_ref(), bytes);
		assert_eq!(services.globals.current_count(), count);
	}

	mappings.insert(event, saved.to_be_bytes());
	let recovered = services
		.short
		.multi_get_or_create_shorteventid(once(event))
		.collect::<Vec<_>>()
		.await;

	assert!(matches!(recovered.as_slice(), [Ok(id)] if *id == saved));
	assert_eq!(services.globals.current_count(), count);
	Ok(())
}

/// Forward mappings each store one big-endian number. Even a record
/// separator after it is extra data in this format.
#[tokio::test]
async fn malformed_scalar_ids_do_not_use_a_valid_prefix() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let short = &services.short;
	let event = event_id!("$oversize:localhost");
	let room = room_id!("!oversize:localhost");
	let kind = StateEventType::RoomName;
	let digest = calculate_hash(once("oversize"));
	let count = services.globals.current_count();
	for bytes in [b"12345678\xff", b"123456789"] {
		services.db["eventid_shorteventid"].insert(event, bytes);
		services.db["roomid_shortroomid"].insert(room, bytes);
		services.db["statekey_shortstatekey"].put_raw((&kind, ""), bytes);
		services.db["statehash_shortstatehash"].insert(&digest, bytes);

		assert_allocation_error(short.get_or_create_shorteventid(event).await);
		assert_allocation_error(short.get_or_create_shortroomid(room).await);
		assert_allocation_error(short.get_or_create_shortstatekey(&kind, "").await);
		assert_allocation_error(
			short
				.get_or_create_shortstatehash(&digest, |_, _| Ok(()))
				.await,
		);
		assert_eq!(services.globals.current_count(), count);
	}
	Ok(())
}

/// A batched read finds no mapping only when the mapping is missing.
///
/// An I/O error, even one of kind not-found, stays an error.
#[test]
fn a_batched_read_returns_none_only_for_a_missing_mapping() {
	let absent = Err!(Request(NotFound("mapping")));
	let unreadable = read_error(IoErrorKind::NotFound);
	let failed = read_error(IoErrorKind::Other);

	assert!(matches!(stored_shorteventid(absent), Ok(None)));
	assert!(matches!(stored_shorteventid(unreadable), Err(error) if error.is_not_found()));
	assert!(matches!(stored_shorteventid(failed), Err(error) if !error.is_not_found()));
}

/// The creator refuses on the locked read even when its first lookup found no
/// mapping, so an unreadable row is never overwritten.
///
/// The row turns unreadable while the creator waits on the pair's lock.
#[tokio::test]
async fn a_state_key_mapping_unreadable_under_the_lock_refuses_a_second_id() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let (event_type, state_key) = (StateEventType::RoomTopic, "raced");
	let mappings = &services.db["statekey_shortstatekey"];
	let lock = services
		.short
		.creating
		.shortstatekey
		.lock(&(event_type.clone(), StateKey::from_str(state_key)))
		.await;

	let count = services.globals.current_count();
	let written_meanwhile = async { mappings.put_raw((&event_type, state_key), UNREADABLE) };
	let creating = services
		.short
		.get_or_create_shortstatekey(&event_type, state_key);

	let created = released_after(lock, written_meanwhile, creating).await;

	let row = mappings.qry(&(&event_type, state_key)).await?;
	let read = services
		.short
		.get_shortstatekey(&event_type, state_key)
		.await;

	assert_refused(services, count, &row, read, created);

	Ok(())
}

/// The creator refuses on the locked read even when its first lookup found no
/// mapping, so an unreadable row is never overwritten.
///
/// The row turns unreadable while the creator waits on the room's lock.
#[tokio::test]
async fn a_room_mapping_unreadable_under_the_lock_refuses_a_second_id() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let room_id = room_id!("!raced:localhost");
	let mappings = &services.db["roomid_shortroomid"];
	let lock = services
		.short
		.creating
		.shortroomid
		.lock(room_id)
		.await;

	let count = services.globals.current_count();
	let written_meanwhile = async { mappings.insert(room_id, UNREADABLE) };
	let creating = services.short.get_or_create_shortroomid(room_id);

	let created = released_after(lock, written_meanwhile, creating).await;

	let row = mappings.get(room_id).await?;
	let read = services.short.get_shortroomid(room_id).await;

	assert_refused(services, count, &row, read, created);

	Ok(())
}

async fn assert_digest_refused<T: Debug>(
	services: &Services,
	digest: &Digest,
	count: u64,
	created: Result<T>,
) -> Result {
	let row = services.db["statehash_shortstatehash"]
		.get(digest)
		.await?;

	let read = services.short.get_shortstatehash(digest).await;

	assert_refused(services, count, &row, read, created);

	Ok(())
}

async fn assert_event_refused<T: Debug>(
	services: &Services,
	event_id: &EventId,
	count: u64,
	created: Result<T>,
) -> Result {
	let row = services.db["eventid_shorteventid"]
		.get(event_id)
		.await?;

	let read = services.short.get_shorteventid(event_id).await;

	assert_refused(services, count, &row, read, created);

	Ok(())
}

fn read_error(kind: IoErrorKind) -> Result<Handle<'static>> { Err(IoError::from(kind).into()) }

fn assert_refused<T: Debug>(
	services: &Services,
	count: u64,
	row: &[u8],
	read: Result<ShortId>,
	created: Result<T>,
) {
	let unreadable = read.expect_err("the row must be unreadable");
	let refused = created.expect_err("the creator must be refused");

	assert_eq!(refused.to_string(), unreadable.to_string(), "the read's error");
	assert_eq!(row, UNREADABLE, "the row unchanged");
	assert_eq!(services.globals.current_count(), count, "and no identifier minted");
}
