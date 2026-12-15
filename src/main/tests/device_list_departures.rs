#![cfg(test)]

//! Device tracking is scoped to the interval between two sync positions.
//! A client leaving a room needs the users it used to share it with, even
//! when the client has no remaining joined rooms.

use serde_json::{Value, json};
use tuwunel_core::{Result, ruma::UserId};
use tuwunel_service::{Services, users::DeviceListChange};

use self::{
	account::account,
	client::{Client, field},
	fixture::boot,
};

mod client;
mod fixture;

#[path = "client/account.rs"]
mod account;
#[path = "client/get.rs"]
mod get;
#[path = "client/membership.rs"]
mod membership;

#[test]
fn encrypted_room_departures() -> Result {
	boot(
		"device-list-departures",
		["database.pool.max_workers=32", "logging.enable=false"],
		exercise,
	)
}

async fn exercise(services: &Services, base: &str) -> Result {
	let (owner_id, owner) =
		account(services, base, "host", "device-list-departures-host-token").await?;
	let (reader_id, reader) =
		account(services, base, "reader", "device-list-departures-reader-token").await?;
	let (late_id, late) =
		account(services, base, "late", "device-list-departures-late-token").await?;
	let encrypted = json!({
		"preset": "private_chat",
		"initial_state": [{
			"type": "m.room.encryption",
			"state_key": "",
			"content": {"algorithm": "m.megolm.v1.aes-sha2"}
		}]
	});
	let one = owner.create_room(&encrypted).await?;
	let two = owner.create_room(&encrypted).await?;
	owner.admit(&one, &reader, &reader_id).await?;
	owner.admit(&two, &reader, &reader_id).await?;

	let before = token(&reader).await?;
	let owner_before = token(&owner).await?;
	services
		.users
		.mark_device_key_update(&owner_id, DeviceListChange::Resync)
		.await;
	services
		.users
		.mark_device_key_update(&reader_id, DeviceListChange::Resync)
		.await;
	reader.act(&one, "leave").await?;
	let first = token(&reader).await?;
	let owner_first = token(&owner).await?;
	let changes = keys(&reader, &before, &first).await?;
	assert!(listed(&changes, "changed", &owner_id));
	assert_left(&changes, &[]);
	assert_left(&keys(&owner, &owner_before, &owner_first).await?, &[]);

	reader.act(&two, "leave").await?;
	let last = token(&reader).await?;
	let owner_last = token(&owner).await?;
	owner.admit(&two, &late, &late_id).await?;

	// A later reader of the first window must still see the second shared room.
	assert_left(&keys(&reader, &before, &first).await?, &[]);
	assert_left(&keys(&owner, &owner_before, &owner_first).await?, &[]);
	assert_left(&keys(&reader, &first, &last).await?, &[&owner_id]);
	assert_left(&keys(&owner, &owner_first, &owner_last).await?, &[&reader_id]);
	let both = keys(&reader, &before, &last).await?;
	assert_left(&both, &[&owner_id]);
	assert!(listed(&both, "changed", &reader_id), "own updates survive the last departure");
	assert_left(&keys(&owner, &owner_before, &owner_last).await?, &[&reader_id]);
	let empty = keys(&reader, &last, &last).await?;
	assert_left(&empty, &[]);
	assert!(!listed(&empty, "changed", &owner_id));

	owner.admit(&two, &reader, &reader_id).await?;
	let rejoined = token(&reader).await?;
	let owner_rejoined = token(&owner).await?;
	assert_left(&keys(&reader, &first, &rejoined).await?, &[]);
	assert_left(&keys(&owner, &owner_first, &owner_rejoined).await?, &[]);

	// A ban is a departure too. Only the two remaining members were shared.
	owner.act_on(&two, "ban", &reader_id).await?;
	let banned = token(&reader).await?;
	let owner_banned = token(&owner).await?;
	assert_left(&keys(&reader, &rejoined, &banned).await?, &[&owner_id, &late_id]);
	assert_left(&keys(&owner, &owner_rejoined, &owner_banned).await?, &[&reader_id]);

	// An invite alone cannot establish a shared encrypted room.
	let invitation = owner.create_room(&encrypted).await?;
	owner
		.act_on(&invitation, "invite", &reader_id)
		.await?;
	let invited = token(&reader).await?;
	let owner_invited = token(&owner).await?;
	reader.act(&invitation, "leave").await?;
	let declined = token(&reader).await?;
	let owner_declined = token(&owner).await?;
	assert_left(&keys(&reader, &invited, &declined).await?, &[]);
	assert_left(&keys(&owner, &owner_invited, &owner_declined).await?, &[]);

	let plain = owner
		.create_room(&json!({"preset": "private_chat"}))
		.await?;
	// A room's change log can include users who left before the caller
	// arrived. Their device activity must not be replayed to the newcomer.
	let before_join = token(&reader).await?;
	owner.admit(&plain, &late, &late_id).await?;
	services
		.users
		.mark_device_key_update(&late_id, DeviceListChange::Resync)
		.await;
	late.act(&plain, "leave").await?;
	owner.admit(&plain, &reader, &reader_id).await?;
	let joined = token(&reader).await?;
	let owner_joined = token(&owner).await?;
	let earlier = keys(&reader, &before_join, &joined).await?;
	assert!(!listed(&earlier, "changed", &late_id), "device activity from before sharing");
	assert_left(&earlier, &[]);
	reader.act(&plain, "leave").await?;
	let left = token(&reader).await?;
	let owner_left = token(&owner).await?;
	assert_left(&keys(&reader, &joined, &left).await?, &[]);
	assert_left(&keys(&owner, &owner_joined, &owner_left).await?, &[]);

	Ok(())
}

async fn token(client: &Client<'_>) -> Result<String> {
	let response = client.get("sync?timeout=0").await?;
	Ok(field(&response, "next_batch")?.to_owned())
}

async fn keys(client: &Client<'_>, from: &str, to: &str) -> Result<Value> {
	client
		.get(&format!("keys/changes?from={from}&to={to}"))
		.await
}

fn listed(lists: &Value, key: &str, user: &UserId) -> bool {
	lists[key]
		.as_array()
		.is_some_and(|ids| ids.iter().any(|id| id == user.as_str()))
}

#[track_caller]
fn assert_left(lists: &Value, expected: &[&UserId]) {
	let ids = lists["left"]
		.as_array()
		.expect("expected left in the key changes response");
	assert_eq!(ids.len(), expected.len(), "unexpected departures: {ids:?}");
	for &user in expected {
		assert!(listed(lists, "left", user));
		assert!(!listed(lists, "changed", user));
	}
}
