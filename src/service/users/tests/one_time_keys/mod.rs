//! These tests follow a device's one-time and fallback keys from upload
//! through claim.
//!
//! Uploads and claims of one device's keys run one at a time, so neither acts
//! on keys another is changing, and a claim marks the keys as changed only when
//! it changes them.

use std::{collections::BTreeMap, iter::once, sync::Arc};

use futures::{StreamExt, TryStreamExt};
use ruma::{
	DeviceId, OneTimeKeyAlgorithm, OneTimeKeyId, OwnedOneTimeKeyId, UInt, UserId, device_id,
	encryption::OneTimeKey, serde::Raw, user_id,
};
use serde_json::{Value, from_value, json};
use tuwunel_core::{Result, config::Figment};
use tuwunel_database::{Deserialized, Json, Map};

use crate::{
	test_utils::{create_devices, fixture, phased_fixture, released_after},
	users::Service,
};

type OneTimeKeys = BTreeMap<OwnedOneTimeKeyId, Raw<OneTimeKey>>;
type Row = (Vec<u8>, Vec<u8>);

#[tokio::test]
async fn unused_fallback_keys_stay_with_their_device() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let user_id = user_id!("@fallback:localhost");
	let device_id = device_id!("FALLBACK");
	let longer_id = device_id!("FALLBACK2");

	create_devices(users, user_id, &[device_id, longer_id]).await?;

	let key_id = <&OneTimeKeyId>::try_from("signed_curve25519:AAAAAQ")?;
	let key: Raw<OneTimeKey> = from_value(json!("fallback key"))?;

	users
		.add_fallback_keys(user_id, longer_id, once((key_id, &key)))
		.await?;

	let unused = async |device_id| {
		users
			.unused_fallback_key_algorithms(user_id, device_id)
			.collect::<Vec<_>>()
			.await
	};

	assert_eq!(unused(device_id).await, []);
	assert_eq!(unused(longer_id).await, [OneTimeKeyAlgorithm::SignedCurve25519]);

	users
		.take_fallback_key(user_id, longer_id, &OneTimeKeyAlgorithm::SignedCurve25519)
		.await?;

	assert_eq!(unused(longer_id).await, []);

	Ok(())
}

/// A cleared pool issues none of the keys a restore put back.
///
/// A pool restored from an older backup reissues an already claimed key. Once
/// cleared, every device's count reads zero, the fallback key still answers,
/// and a fresh upload is taken.
#[tokio::test]
async fn cleared_pool_issues_no_restored_key() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let bob = user_id!("@bob:localhost");
	let (phone, laptop, tablet) =
		(device_id!("PHONE"), device_id!("LAPTOP"), device_id!("TABLET"));

	let devices = [(alice, phone), (alice, laptop), (bob, tablet)];
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");

	create_devices(users, alice, &[phone, laptop]).await?;
	create_devices(users, bob, &[tablet]).await?;

	for (user_id, device_id) in devices {
		upload_one_time_keys(users, user_id, device_id, &["AAAAAA", "AAAAAQ"]).await?;
	}

	let fallback_id = <&OneTimeKeyId>::try_from("curve25519:fallback")?;
	let fallback: Raw<OneTimeKey> = from_value(json!("fallback key"))?;

	users
		.add_fallback_keys(alice, phone, once((fallback_id, &fallback)))
		.await?;

	let otk = pool(users);
	let backup = rows(otk).await?;
	let (claimed, _) = users
		.take_one_time_key(alice, phone, &curve25519)
		.await?;

	restore(otk, &backup);
	let (again, _) = users
		.take_one_time_key(alice, phone, &curve25519)
		.await?;

	assert_eq!(again, claimed, "a restored pool issues a claimed key again");

	restore(otk, &backup);
	let marked = users.last_one_time_keys_update(alice).await;

	assert_eq!(users.clear_one_time_keys(None).await?, (6, 3));
	assert!(users.last_one_time_keys_update(alice).await > marked);

	for (user_id, device_id) in devices {
		let counts = users
			.count_one_time_keys(user_id, device_id)
			.await;

		assert!(counts.values().all(|&count| count == UInt::MIN), "{device_id}: {counts:?}");
	}

	users
		.take_one_time_key(alice, phone, &curve25519)
		.await
		.expect_err("a cleared pool issues no one-time key");

	let (served, _) = users
		.take_fallback_key(alice, phone, &curve25519)
		.await?;

	assert_eq!(served, fallback_id);

	upload_one_time_keys(users, alice, phone, &["AAAAAg"]).await?;

	let (fresh, _) = users
		.take_one_time_key(alice, phone, &curve25519)
		.await?;

	assert_eq!(fresh.as_str(), "curve25519:AAAAAg");

	Ok(())
}

/// Clearing one user's keys leaves everyone else's.
///
/// The rows of that user's deleted device are removed with the rest.
#[tokio::test]
async fn clearing_one_users_keys_leaves_the_others() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let bob = user_id!("@bob:localhost");
	let (phone, tablet, watch) = (device_id!("PHONE"), device_id!("TABLET"), device_id!("WATCH"));
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");

	create_devices(users, alice, &[phone]).await?;
	create_devices(users, bob, &[tablet, watch]).await?;

	for (user_id, device_id) in [(alice, phone), (bob, tablet), (bob, watch)] {
		upload_one_time_keys(users, user_id, device_id, &["AAAAAA", "AAAAAQ"]).await?;
	}

	let otk = pool(users);
	let backup = rows(otk).await?;

	users.remove_device(bob, watch).await;
	restore(otk, &backup);

	assert_eq!(users.clear_one_time_keys(Some(bob)).await?, (4, 2));
	assert_eq!(rows(otk).await?.len(), 2);

	let counts = users.count_one_time_keys(alice, phone).await;

	assert_eq!(counts.get(&curve25519), Some(&UInt::from(2_u32)));

	Ok(())
}

/// A row that does not read as a key is cleared and counted too.
///
/// Counting it means a clearing never reports an empty pool while a row
/// remains.
#[tokio::test]
async fn a_row_that_does_not_read_as_a_key_is_cleared_too() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");

	create_devices(users, alice, &[phone]).await?;
	upload_one_time_keys(users, alice, phone, &["AAAAAA"]).await?;

	let otk = pool(users);

	otk.insert(b"not a key row", b"one-time key");

	assert_eq!(users.clear_one_time_keys(None).await?, (2, 1));
	assert_eq!(rows(otk).await?, []);

	Ok(())
}

/// An upload waiting on another's commit skips the key that commit stored.
///
/// An upload checking its keys before the lock would miss the row written
/// meanwhile and store the key a second time, so the device would count three.
#[tokio::test]
async fn concurrent_uploads_store_one_row_per_key_id() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");

	create_devices(users, alice, &[phone]).await?;

	// Warms the pool's prefix, so the upload's scan cannot pause at a seek.
	upload_one_time_keys(users, alice, phone, &["AAAAAQ"]).await?;

	let otk = pool(users);
	let keys = one_time_keys(&["AAAAAA"])?;
	let lock = users.lock_one_time_keys(alice, phone).await;
	let uploaded_meanwhile =
		async { otk.put((alice, phone, u64::MAX, "curve25519:AAAAAA"), Json("one-time key")) };

	let upload = users.add_one_time_keys(alice, phone, &keys, 256);

	released_after(lock, uploaded_meanwhile, upload).await?;

	let counts = users.count_one_time_keys(alice, phone).await;

	assert_eq!(counts.get(&curve25519), Some(&UInt::from(2_u32)));

	Ok(())
}

#[tokio::test]
async fn reupload_counts_duplicates_against_the_limit() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");

	create_devices(users, alice, &[phone]).await?;
	upload_one_time_keys(users, alice, phone, &["AAAAAA"]).await?;

	let keys = one_time_keys(&["AAAAAA", "AAAAAQ", "AAAAAg"])?;

	users
		.add_one_time_keys(alice, phone, &keys, 2)
		.await?;

	let claim = || users.take_one_time_key(alice, phone, &curve25519);

	assert_eq!(claim().await?.0.as_str(), "curve25519:AAAAAA");
	assert_eq!(claim().await?.0.as_str(), "curve25519:AAAAAQ");

	claim()
		.await
		.expect_err("the pool holds no third key");

	Ok(())
}

/// A held key past an upload's limit does not count toward the held keys
/// within it.
///
/// The scan stops once it has found every key within the limit, so a key
/// counted from past it would stop the scan early and leave a held key to be
/// stored a second time.
#[tokio::test]
async fn a_held_key_past_the_limit_does_not_end_the_scan() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");

	create_devices(users, alice, &[phone]).await?;
	upload_one_time_keys(users, alice, phone, &["AAAAAQ"]).await?;
	upload_one_time_keys(users, alice, phone, &["AAAAAA"]).await?;

	let keys = one_time_keys(&["AAAAAA", "AAAAAQ"])?;

	users
		.add_one_time_keys(alice, phone, &keys, 1)
		.await?;

	let counts = users.count_one_time_keys(alice, phone).await;

	assert_eq!(counts.get(&curve25519), Some(&UInt::from(2_u32)));

	Ok(())
}

/// A fallback claim waiting on an upload serves and marks the key it stored.
///
/// A claim reading the key before the lock would serve the replaced key and
/// write it back, marked used, over the upload.
#[tokio::test]
async fn fallback_claim_takes_the_key_uploaded_meanwhile() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");
	let (first, second) = ("curve25519:AAAAAA", "curve25519:AAAAAQ");
	let row = (alice, phone, &curve25519);
	let fallback = &users.db.userdeviceidalgorithm_fallback;

	create_devices(users, alice, &[phone]).await?;
	upload_fallback_key(users, alice, phone, first).await?;

	let lock = users.lock_one_time_keys(alice, phone).await;
	let uploaded_meanwhile = async { fallback.put(row, fallback_entry(second, false)) };
	let claim = users.take_fallback_key(alice, phone, &curve25519);
	let (served, _) = released_after(lock, uploaded_meanwhile, claim).await?;

	assert_eq!(served.as_str(), second);
	assert_eq!(stored_fallback(fallback, row).await?, fallback_entry(second, true).0);

	Ok(())
}

async fn upload_fallback_key(
	users: &Service,
	user_id: &UserId,
	device_id: &DeviceId,
	key_id: &str,
) -> Result {
	let key_id = <&OneTimeKeyId>::try_from(key_id)?;
	let key: Raw<OneTimeKey> = from_value(json!("fallback key"))?;

	users
		.add_fallback_keys(user_id, device_id, once((key_id, &key)))
		.await
}

fn fallback_entry(key_id: &str, used: bool) -> Json<Value> {
	Json(json!({"key_id": key_id, "key": "fallback key", "used": used}))
}

async fn stored_fallback(
	fallback: &Arc<Map>,
	row: (&UserId, &DeviceId, &OneTimeKeyAlgorithm),
) -> Result<Value> {
	let Json(stored) = fallback.qry(&row).await.deserialized()?;

	Ok(stored)
}

/// A fallback upload waiting on a claim replaces the key the claim marked used.
///
/// An upload that did not wait could be overwritten by the claim's rewrite of
/// the key it read, leaving the device a used key it had replaced.
#[tokio::test]
async fn fallback_upload_waits_for_a_claim() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");
	let (first, second) = ("curve25519:AAAAAA", "curve25519:AAAAAQ");
	let row = (alice, phone, &curve25519);
	let fallback = &users.db.userdeviceidalgorithm_fallback;

	create_devices(users, alice, &[phone]).await?;
	upload_fallback_key(users, alice, phone, first).await?;

	let lock = users.lock_one_time_keys(alice, phone).await;
	let claimed_meanwhile = async { fallback.put(row, fallback_entry(first, true)) };
	let upload = upload_fallback_key(users, alice, phone, second);

	released_after(lock, claimed_meanwhile, upload).await?;

	assert_eq!(stored_fallback(fallback, row).await?, fallback_entry(second, false).0);

	Ok(())
}

/// A one-time key claim marks the device's keys as changed only when it removes
/// a key.
///
/// The mark wakes the device's syncs, and a claim on an empty pool changes
/// nothing they would report.
#[tokio::test]
async fn claim_marks_only_a_removal() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");
	let claim = || users.take_one_time_key(alice, phone, &curve25519);

	create_devices(users, alice, &[phone]).await?;
	upload_one_time_keys(users, alice, phone, &["AAAAAA"]).await?;

	let uploaded = users.last_one_time_keys_update(alice).await;

	claim().await?;

	let claimed = users.last_one_time_keys_update(alice).await;

	assert!(claimed > uploaded, "the removal is marked");
	assert_eq!(rows(pool(users)).await?, []);

	claim().await.expect_err("the pool is empty");

	assert_eq!(users.last_one_time_keys_update(alice).await, claimed);

	Ok(())
}

/// Only the claim that first serves a fallback key marks the device's keys as
/// changed.
///
/// A used key is served again without a write, so a second claim leaves the
/// mark, and the device's syncs, alone. Uploading the same key again keeps it
/// used, and new JSON under the same ID replaces it.
#[tokio::test]
async fn fallback_flip_marks_once() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let users = &fixture.services.users;
	let alice = user_id!("@alice:localhost");
	let phone = device_id!("PHONE");
	let curve25519 = OneTimeKeyAlgorithm::from("curve25519");
	let claim = || users.take_fallback_key(alice, phone, &curve25519);

	create_devices(users, alice, &[phone]).await?;
	upload_fallback_key(users, alice, phone, "curve25519:AAAAAA").await?;

	let uploaded = users.last_one_time_keys_update(alice).await;
	let (served, _) = claim().await?;
	let flipped = users.last_one_time_keys_update(alice).await;
	let unused = users
		.unused_fallback_key_algorithms(alice, phone)
		.collect::<Vec<_>>()
		.await;

	assert!(flipped > uploaded, "the first claim is marked");
	assert_eq!(unused, []);

	let (again, _) = claim().await?;

	assert_eq!(again, served, "a used fallback key is served again");
	assert_eq!(users.last_one_time_keys_update(alice).await, flipped);

	upload_fallback_key(users, alice, phone, "curve25519:AAAAAA").await?;

	let unused = users
		.unused_fallback_key_algorithms(alice, phone)
		.collect::<Vec<_>>()
		.await;

	assert_eq!(unused, [], "an identical upload keeps the key used");
	assert_eq!(users.last_one_time_keys_update(alice).await, flipped);

	let key_id = <&OneTimeKeyId>::try_from("curve25519:AAAAAA")?;
	let rotated: Raw<OneTimeKey> = from_value(json!("rotated key"))?;

	users
		.add_fallback_keys(alice, phone, once((key_id, &rotated)))
		.await?;

	let unused = users
		.unused_fallback_key_algorithms(alice, phone)
		.collect::<Vec<_>>()
		.await;

	assert_eq!(unused, [curve25519], "new JSON under the same ID replaces the key");

	Ok(())
}

async fn upload_one_time_keys(
	users: &Service,
	user_id: &UserId,
	device_id: &DeviceId,
	names: &[&str],
) -> Result {
	users
		.add_one_time_keys(user_id, device_id, &one_time_keys(names)?, 256)
		.await
}

fn one_time_keys(names: &[&str]) -> Result<OneTimeKeys> {
	names
		.iter()
		.map(|name| -> Result<_> {
			let id = OwnedOneTimeKeyId::try_from(format!("curve25519:{name}"))?;

			Ok((id, from_value(json!("one-time key"))?))
		})
		.collect()
}

/// The one-time-key pool, which a backup copies and a restore puts back.
fn pool(users: &Service) -> &Arc<Map> {
	users
		.db
		.onetimekeyid4225_otk
		.as_ref()
		.expect("the one-time-key column should be open")
}

async fn rows(map: &Arc<Map>) -> Result<Vec<Row>> {
	map.raw_stream()
		.map_ok(|(key, val)| (key.to_vec(), val.to_vec()))
		.try_collect()
		.await
}

/// Puts rows back as a restore from a backup does.
fn restore(map: &Map, rows: &[Row]) {
	for (key, val) in rows {
		map.insert(key, val);
	}
}

/// An unreadable index entry is neither a missing upload nor an exhausted
/// pool. Preserve its bytes and any later keys until it can be recovered.
#[tokio::test]
async fn an_unreadable_pool_index_stops_both_upload_and_claim() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};
	let users = &fixture.services.users;
	let owner = user_id!("@pool:localhost");
	let device = device_id!("OWNER");
	let algorithm = OneTimeKeyAlgorithm::from("curve25519");
	create_devices(users, owner, &[device]).await?;
	upload_one_time_keys(users, owner, device, &["first"]).await?;
	let otk = pool(users);
	let damaged = (owner, device, 0_u64, "invalid");
	otk.put_raw(damaged, br#""unreadable ID""#);
	let original = rows(otk).await?;
	let mark = users.last_one_time_keys_update(owner).await;

	let upload = upload_one_time_keys(users, owner, device, &["another"]).await;
	let claim = users
		.take_one_time_key(owner, device, &algorithm)
		.await;
	let bad_upload = upload.expect_err("the held keys could not be enumerated");
	let bad_claim = claim.expect_err("the oldest key could not be determined");
	assert!(!bad_upload.is_missing());
	assert!(!bad_claim.is_missing());
	assert_eq!(rows(otk).await?, original);
	assert_eq!(users.last_one_time_keys_update(owner).await, mark);

	otk.del(damaged);
	upload_one_time_keys(users, owner, device, &["another"]).await?;
	for expected in ["curve25519:first", "curve25519:another"] {
		let (key, _) = users
			.take_one_time_key(owner, device, &algorithm)
			.await?;
		assert_eq!(key.as_str(), expected);
	}
	Ok(())
}

/// An offline copy must never hand out its replica of a live device's key.
/// Read the pool to check it, then reopen writable and consume it once.
#[tokio::test]
async fn read_only_key_pools_are_observable_but_cannot_issue_keys() -> Result {
	let config = |phase| {
		Figment::new()
			.merge(("rocksdb.read_only", phase == 1))
			.merge(("database_migrations", false))
	};
	let Some((phase, fixture)) = phased_fixture(3, config).await? else {
		return Ok(());
	};
	let services = &fixture.services;
	let users = &services.users;
	let owner = user_id!("@pool:localhost");
	let device = device_id!("OWNER");
	let algorithm = OneTimeKeyAlgorithm::from("curve25519");
	if phase == 0 {
		create_devices(users, owner, &[device]).await?;
		upload_one_time_keys(users, owner, device, &["first"]).await?;
		upload_fallback_key(users, owner, device, "curve25519:reserve").await?;
		return services.db.engine.sync();
	}

	let counts = users.count_one_time_keys(owner, device).await;
	assert_eq!(counts.get(&algorithm), Some(&UInt::from(1_u32)));
	if phase == 1 {
		let pending = services.globals.pending_count();
		let claim = users
			.take_one_time_key(owner, device, &algorithm)
			.await;
		let fallback = users
			.take_fallback_key(owner, device, &algorithm)
			.await;
		let upload = upload_one_time_keys(users, owner, device, &["second"]).await;
		let rotate = upload_fallback_key(users, owner, device, "curve25519:late").await;
		assert!(claim.is_err_and(|e| !e.is_missing()));
		assert!(fallback.is_err_and(|e| !e.is_missing()));
		assert!(upload.is_err_and(|e| !e.is_missing()));
		assert!(rotate.is_err_and(|e| !e.is_missing()));
		assert_eq!(services.globals.pending_count(), pending);
		return Ok(());
	}
	let (key, _) = users
		.take_one_time_key(owner, device, &algorithm)
		.await?;
	assert_eq!(key.as_str(), "curve25519:first");
	assert!(rows(pool(users)).await?.is_empty());
	let (key, _) = users
		.take_fallback_key(owner, device, &algorithm)
		.await?;
	assert_eq!(key.as_str(), "curve25519:reserve");
	Ok(())
}

/// An upload or a first fallback claim can still be waiting to commit when
/// the device is removed. Simulate both writes under their shared lock.
#[tokio::test]
async fn device_removal_drains_the_last_key_commit() -> Result {
	use std::{pin::pin, time::Duration};

	use tokio::time::timeout;

	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};
	let users = &fixture.services.users;
	let owner = user_id!("@pool:localhost");
	let device = device_id!("OWNER");
	let algorithm = OneTimeKeyAlgorithm::from("curve25519");
	create_devices(users, owner, &[device]).await?;
	upload_one_time_keys(users, owner, device, &["initial"]).await?;
	upload_fallback_key(users, owner, device, "curve25519:reserve").await?;

	let lock = users.lock_one_time_keys(owner, device).await;
	let mut removal = pin!(users.remove_device(owner, device));
	assert!(
		timeout(Duration::from_millis(200), removal.as_mut())
			.await
			.is_err(),
		"device removal finished with a key commit outstanding"
	);
	pool(users).put((owner, device, u64::MAX, "curve25519:last"), Json("last key"));
	users
		.db
		.userdeviceidalgorithm_fallback
		.put((owner, device, &algorithm), fallback_entry("curve25519:reserve", true));
	drop(lock);
	removal.await;
	assert!(!users.try_device_exists(owner, device).await?);
	assert!(rows(pool(users)).await?.is_empty());
	assert!(
		rows(&users.db.userdeviceidalgorithm_fallback)
			.await?
			.is_empty()
	);

	upload_one_time_keys(users, owner, device, &["late"]).await?;
	upload_fallback_key(users, owner, device, "curve25519:late").await?;
	assert!(rows(pool(users)).await?.is_empty());
	assert!(
		rows(&users.db.userdeviceidalgorithm_fallback)
			.await?
			.is_empty()
	);
	Ok(())
}

/// Queue a refill behind a claim against an empty pool. A claim can see
/// the first fallback before that refill, or the new one-time key after
/// it. It cannot consume the replacement fallback across those two reads.
#[tokio::test]
async fn a_refill_cannot_split_a_claim() -> Result {
	use std::{pin::pin, task::Waker};

	use crate::test_utils::poll_once;

	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};
	let users = &fixture.services.users;
	let owner = user_id!("@pool:localhost");
	let device = device_id!("OWNER");
	let algorithm = OneTimeKeyAlgorithm::from("curve25519");
	let fallback = &users.db.userdeviceidalgorithm_fallback;
	let row = (owner, device, &algorithm);
	let original = "curve25519:original";
	let replacement = "curve25519:replacement";
	create_devices(users, owner, &[device]).await?;
	upload_fallback_key(users, owner, device, original).await?;

	let lock = users.lock_one_time_keys(owner, device).await;
	let mut claim = pin!(users.claim_one_time_key(owner, device, &algorithm));
	let mut refill = pin!(async {
		let _keys = users.lock_one_time_keys(owner, device).await;
		pool(users).put((owner, device, 1_u64, "curve25519:fresh"), Json("fresh key"));
		fallback.put(row, fallback_entry(replacement, false));
	});
	assert!(poll_once(claim.as_mut(), Waker::noop()).is_pending());
	assert!(poll_once(refill.as_mut(), Waker::noop()).is_pending());
	drop(lock);

	let (served, ()) = tokio::join!(claim, refill);
	assert_eq!(served?.0.as_str(), original);
	assert_eq!(stored_fallback(fallback, row).await?, fallback_entry(replacement, false).0);
	let (next, _) = users
		.claim_one_time_key(owner, device, &algorithm)
		.await?;
	assert_eq!(next.as_str(), "curve25519:fresh");
	Ok(())
}

/// A client uses the first upload response to decide when to top up its
/// device. The keys it can claim must match that response, even at capacity.
#[tokio::test]
async fn an_upload_evicts_the_oldest_keys_before_it_returns() -> Result {
	let config = Figment::new().merge(("encryption.one_time_key_limit", 2));
	let Some(fixture) = fixture(config).await? else {
		return Ok(());
	};
	let users = &fixture.services.users;
	let owner = user_id!("@pool:localhost");
	let device = device_id!("OWNER");
	let algorithm = OneTimeKeyAlgorithm::from("curve25519");
	create_devices(users, owner, &[device]).await?;
	upload_one_time_keys(users, owner, device, &["first", "second"]).await?;
	upload_one_time_keys(users, owner, device, &["second", "third"]).await?;
	assert_eq!(rows(pool(users)).await?.len(), 2, "committed pool size");
	let mark = users.last_one_time_keys_update(owner).await;
	let counts = users.count_one_time_keys(owner, device).await;
	assert_eq!(counts.get(&algorithm), Some(&UInt::from(2_u32)));
	assert_eq!(users.last_one_time_keys_update(owner).await, mark);
	for expected in ["curve25519:second", "curve25519:third"] {
		let (key, _) = users
			.take_one_time_key(owner, device, &algorithm)
			.await?;
		assert_eq!(key.as_str(), expected);
	}
	assert!(rows(pool(users)).await?.is_empty());
	Ok(())
}

/// Old stores may be oversized after the operator lowers the configured
/// limit. An incomplete scan is not sufficient evidence for deleting keys.
#[tokio::test]
async fn a_lower_limit_trims_only_an_intact_pool() -> Result {
	let config = Figment::new().merge(("encryption.one_time_key_limit", 2));
	let Some(fixture) = fixture(config).await? else {
		return Ok(());
	};
	let users = &fixture.services.users;
	let owner = user_id!("@pool:localhost");
	let device = device_id!("OWNER");
	let algorithm = OneTimeKeyAlgorithm::from("curve25519");
	create_devices(users, owner, &[device]).await?;
	let otk = pool(users);
	for (i, id) in [(1_u64, "curve25519:old"), (2, "curve25519:b"), (3, "curve25519:a")] {
		otk.put((owner, device, i, id), Json("one-time key"));
	}
	let invalid = (owner, device, 0_u64, "invalid");
	otk.put_raw(invalid, br#""unreadable ID""#);
	let original = rows(otk).await?;
	let mark = users.last_one_time_keys_update(owner).await;

	assert!(
		users
			.count_one_time_keys(owner, device)
			.await
			.is_empty(),
		"unknown count"
	);
	assert_eq!(rows(otk).await?, original);
	assert_eq!(users.last_one_time_keys_update(owner).await, mark);
	otk.del(invalid);
	let counts = users.count_one_time_keys(owner, device).await;
	assert_eq!(counts.get(&algorithm), Some(&UInt::from(2_u32)));
	assert!(users.last_one_time_keys_update(owner).await > mark);
	for expected in ["curve25519:b", "curve25519:a"] {
		let (key, _) = users
			.take_one_time_key(owner, device, &algorithm)
			.await?;
		assert_eq!(key.as_str(), expected);
	}
	Ok(())
}
