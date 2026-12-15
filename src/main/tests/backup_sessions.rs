#![cfg(test)]

//! Distinguish an empty backup from a missing version and a damaged row.
//! Only the temporary fixture's synthetic encrypted values are used here.

use std::sync::atomic::Ordering;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tuwunel_core::{Result, ruma::RoomId, utils::random_string};
use tuwunel_service::{Services, users::device::TOKEN_LENGTH};

use self::client::{Client, field, register};

#[expect(
	dead_code,
	reason = "This test only exercises backup endpoints."
)]
mod client;
mod fixture;
#[path = "client/get.rs"]
mod get;

#[test]
fn session_reads_and_replacements_require_a_complete_backup() -> Result {
	fixture::boot(
		"backup-sessions",
		["database.pool.max_workers=16", "logging.enable=false"],
		exercise,
	)
}

async fn exercise(services: &Services, base: &str) -> Result {
	let token = random_string(TOKEN_LENGTH);
	let owner = register(services, "sessionowner", &token).await?;
	let client = Client { services, base, token: &token };
	let algorithm = json!({
		"algorithm": "m.megolm_backup.v1.curve25519-aes-sha2",
		"auth_data": {"public_key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "signatures": {}}
	});
	let room = RoomId::parse("!one:localhost")?;
	let other = RoomId::parse("!two:localhost")?;
	let version = client
		.post("room_keys/version", &algorithm)
		.await?;
	let version = field(&version, "version")?;
	let all = format!("room_keys/keys?version={version}");
	let room_path = format!("room_keys/keys/{room}?version={version}");
	let session = format!("room_keys/keys/{room}/one?version={version}");
	let sibling = format!("room_keys/keys/{other}/two?version={version}");
	assert_eq!(client.get(&all).await?, json!({"rooms": {}}));
	assert_eq!(client.get(&room_path).await?, json!({"sessions": {}}));
	let missing = client.get_url(&client.url(&session)).await?;
	assert_eq!(missing.status(), StatusCode::NOT_FOUND);

	let key = json!({
		"is_verified": true, "first_message_index": 0, "forwarded_count": 0,
		"session_data": {"ciphertext": "YQ", "ephemeral": "Yg", "mac": "Yw"}
	});
	for path in [&session, &sibling] {
		let response = client
			.request(Method::PUT, &client.url(path), &key)
			.await?;
		assert_eq!(response.status(), StatusCode::OK);
		assert_eq!(client.get(path).await?, key);
	}
	let first = json!({"sessions": {"one": key}});
	let second = json!({"sessions": {"two": key}});
	assert_eq!(client.get(&room_path).await?, first);
	assert_eq!(
		client.get(&all).await?,
		json!({"rooms": {
			room.as_str(): first, other.as_str(): second
		}})
	);

	let rows = &services.db["backupkeyid_backup"];
	let id = (&*owner, version, &*room, "one");
	let before = services
		.key_backups
		.get_count_etag(&owner, version)
		.await?;
	assert_eq!(before.0, 2);
	let broken = b"{".as_slice();
	rows.put_raw(id, broken);

	// None of the three read shapes may silently return a partial result.
	for path in [&all, &room_path, &session] {
		let response = client.get_url(&client.url(path)).await?;
		assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
	}
	assert_eq!(client.get(&sibling).await?, key);
	let other_path = format!("room_keys/keys/{other}?version={version}");
	assert_eq!(client.get(&other_path).await?, second);
	let replacement = client
		.request(Method::PUT, &client.url(&session), &key)
		.await?;
	assert_eq!(replacement.status(), StatusCode::INTERNAL_SERVER_ERROR);
	assert!(rows.qry(&id).await?.as_ref() == broken, "unreadable session replaced");
	assert_eq!(
		before,
		services
			.key_backups
			.get_count_etag(&owner, version)
			.await?
	);

	// An unrelated user must see neither these records nor the existence
	// of a version with the same identifier on this account.
	let second = random_string(TOKEN_LENGTH);
	register(services, "otherowner", &second).await?;
	let other_client = Client { services, base, token: &second };
	let paths = [all.as_str(), room_path.as_str(), session.as_str()];
	assert_missing(&other_client, paths).await?;

	// Simulate key rows left behind by a version removal interrupted after
	// its metadata commit. Reusing the version must not expose stale rows.
	rows.put_raw(id, key.to_string());
	services.db["backupid_algorithm"].del((&*owner, version));
	assert_missing(&client, paths).await?;

	let panics = services
		.server
		.metrics
		.requests_panic
		.load(Ordering::Acquire);
	assert_eq!(panics, 0, "requests panicked instead of returning an error");
	Ok(())
}

async fn assert_missing(client: &Client<'_>, paths: [&str; 3]) -> Result {
	for path in paths {
		let response = client.get_url(&client.url(path)).await?;
		assert_eq!(response.status(), StatusCode::NOT_FOUND);
		let body: Value = response.json().await?;
		assert_eq!(body["errcode"], "M_NOT_FOUND");
	}
	Ok(())
}
