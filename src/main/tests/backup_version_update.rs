#![cfg(test)]

//! Only auth_data may change on a backup version. Rejected metadata updates
//! must leave the original public data and etag intact.

use reqwest::{Method, StatusCode};
use serde_json::json;
use tuwunel_core::{Result, utils::random_string};
use tuwunel_service::{Services, users::device::TOKEN_LENGTH};

use self::client::{Client, field, register};

#[expect(
	dead_code,
	reason = "This test only exercises backup metadata."
)]
mod client;
mod fixture;
#[path = "client/get.rs"]
mod get;

const ALGORITHM: &str = "m.megolm_backup.v1.curve25519-aes-sha2";
const LATEST: &str = "room_keys/version";

#[test]
fn backup_metadata_changes_are_bound_to_the_version() -> Result {
	fixture::boot(
		"backup-version-update",
		["database.pool.max_workers=16", "logging.enable=false"],
		exercise,
	)
}

async fn exercise(services: &Services, base: &str) -> Result {
	let token = random_string(TOKEN_LENGTH);
	let user = register(services, "backupmeta", &token).await?;
	let client = Client { services, base, token: &token };
	let auth =
		json!({"public_key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "signatures": {}});
	let original = json!({"algorithm": ALGORITHM, "auth_data": auth});
	for bad in [
		json!({"algorithm": ALGORITHM}),
		json!({"algorithm": ALGORITHM, "auth_data": []}),
		json!({"algorithm": false, "auth_data": {}}),
		json!({"algorithm": "", "auth_data": {}}),
	] {
		let response = client.post_url(&client.url(LATEST), &bad).await?;
		assert_eq!(response.status(), StatusCode::BAD_REQUEST);
	}
	let missing = client.get_url(&client.url(LATEST)).await?;
	assert_eq!(missing.status(), StatusCode::NOT_FOUND);

	// Older clients can still write their algorithm-specific auth data.
	let legacy = json!({"algorithm": "m.megolm_backup.v1", "auth_data": {"custom": 1}});
	let result = client.post(LATEST, &legacy).await?;
	let old = format!("{LATEST}/{}", field(&result, "version")?);
	let created = client.post(LATEST, &original).await?;
	let version = field(&created, "version")?;
	let path = format!("{LATEST}/{version}");
	let info = client.get(&path).await?;
	let mut failures = Vec::new();
	for (case, patch) in [
		("different version", json!({"version": "another"})),
		("different algorithm", json!({"algorithm": "org.example.other"})),
		("non-string version", json!({"version": 1})),
		("null version", json!({"version": null})),
		("non-string algorithm", json!({"algorithm": false})),
		("non-object auth_data", json!({"auth_data": "invalid"})),
	] {
		let mut change = original.clone();
		for (field, value) in patch.as_object().expect("patch object") {
			change[field] = value.clone();
		}
		let response = client
			.request(Method::PUT, &client.url(&path), &change)
			.await?;
		if response.status() != StatusCode::BAD_REQUEST || client.get(&path).await? != info {
			failures.push(case);
		}
	}
	let mut changed = original.clone();
	changed["version"] = json!(version);
	changed["auth_data"]["org.example.extra"] = json!(true);
	let response = client
		.request(Method::PUT, &client.url(&path), &changed)
		.await?;
	assert_eq!(response.status(), StatusCode::OK);
	let current = client.get(LATEST).await?;
	assert_eq!(current["auth_data"], changed["auth_data"]);
	assert_eq!(current["version"], version);
	assert_eq!(current["algorithm"], ALGORITHM);
	assert_ne!(current["etag"], info["etag"]);
	assert_eq!(current, client.get(&path).await?);
	let update = json!({"algorithm": "m.megolm_backup.v1", "auth_data": {"custom": 2}});
	let response = client
		.request(Method::PUT, &client.url(&old), &update)
		.await?;
	assert_eq!(response.status(), StatusCode::OK);
	assert_eq!(client.get(&old).await?["auth_data"], update["auth_data"]);
	assert_eq!(client.get(LATEST).await?, current);

	let row = (&*user, version);
	let db = &services.db["backupid_algorithm"];
	let etag = services
		.key_backups
		.get_etag(&user, version)
		.await?;
	for invalid in [json!({"algorithm": ALGORITHM}), json!({"algorithm": 1, "auth_data": {}})] {
		let raw = invalid.to_string();
		db.put_raw(row, &raw);
		for target in [LATEST, &path] {
			let response = client.get_url(&client.url(target)).await?;
			if response.status() != StatusCode::INTERNAL_SERVER_ERROR {
				failures.push("unreadable stored metadata");
			}
		}
		let keys = format!("room_keys/keys?version={version}");
		let empty = json!({"rooms": {}});
		let write = client
			.request(Method::PUT, &client.url(&keys), &empty)
			.await?;
		assert_eq!(write.status(), StatusCode::INTERNAL_SERVER_ERROR);
		let read = client.get_url(&client.url(&keys)).await?;
		assert_eq!(read.status(), StatusCode::INTERNAL_SERVER_ERROR);
		let response = client
			.request(Method::PUT, &client.url(&path), &original)
			.await?;
		if response.status() != StatusCode::INTERNAL_SERVER_ERROR
			|| db.qry(&row).await?.as_ref() != raw.as_bytes()
			|| services
				.key_backups
				.get_etag(&user, version)
				.await?
				!= etag
		{
			failures.push("overwrote unreadable metadata");
		}
	}
	assert!(failures.is_empty(), "invalid metadata handling: {failures:?}");
	Ok(())
}
