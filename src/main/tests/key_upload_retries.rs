#![cfg(test)]

//! Observe key counts and fallback usage as two clients see them. The
//! fixture sends synthetic public keys and does not establish an Olm session.

use futures::future::try_join;
use serde_json::json;
use tuwunel_core::{Result, ruma::DeviceId};
use tuwunel_service::Services;

use self::{
	client::{Client, field, register},
	fixture::boot,
};

#[expect(
	dead_code,
	reason = "The key endpoints need only part of the client harness."
)]
mod client;
mod fixture;
#[path = "client/get.rs"]
mod get;
mod sliding_sync;

const OWNER: &str = "key-upload-retries-owner-test-token";
const PEER: &str = "key-upload-retries-claimant-test-token";
const ALGORITHM: &str = "signed_curve25519";
const OPTIONS: [&str; 2] = ["database.pool.max_workers=32", "logging.enable=false"];

#[test]
fn key_upload_retries_keep_the_pool_and_usage_in_sync() -> Result {
	boot("key-upload-retries", OPTIONS, exercise)
}

async fn exercise(services: &Services, base: &str) -> Result {
	let user = register(services, "keyowner", OWNER).await?;
	register(services, "keypeer", PEER).await?;
	let owner = Client { services, base, token: OWNER };
	let peer = Client { services, base, token: PEER };
	let identity = owner.get("account/whoami").await?;
	let device = field(&identity, "device_id")?;
	let user_id = user.as_str();
	let request = json!({"one_time_keys": {user_id: {device: ALGORITHM}}});
	let claim = || peer.post("keys/claim", &request);
	let otk = json!({"signed_curve25519:single": {
		"key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "signatures": {},
	}});
	let fallback = json!({"signed_curve25519:first": {
		"key": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE", "signatures": {}, "fallback": true,
	}});
	let upload = json!({"one_time_keys": otk, "fallback_keys": fallback});
	let retry = json!({"fallback_keys": fallback});

	let send = || owner.post("keys/upload", &upload);
	let (first, second) = try_join(send(), send()).await?;
	for response in [first, second] {
		assert_eq!(response["one_time_key_counts"][ALGORITHM], 1, "duplicate upload");
	}
	assert_keys(&owner, 1, true, "concurrent upload").await?;

	let result = claim().await?;
	assert_eq!(result["one_time_keys"][user_id][device], otk);
	assert_keys(&owner, 0, true, "one-time claim").await?;

	let result = claim().await?;
	assert_eq!(result["one_time_keys"][user_id][device], fallback);
	assert_keys(&owner, 0, false, "first fallback claim").await?;

	// Retrying a claim may reuse the fallback. Retrying its upload must
	// not make a client believe that the fallback is still unused.
	let mark = services
		.users
		.last_one_time_keys_update(&user)
		.await;
	let repeated = claim().await?;
	assert_eq!(repeated["one_time_keys"][user_id][device], fallback);
	let after_claim = services
		.users
		.last_one_time_keys_update(&user)
		.await;
	owner.post("keys/upload", &retry).await?;
	assert_keys(&owner, 0, false, "identical upload retry").await?;
	assert_eq!(after_claim, mark, "repeated fallback claim");
	// Whitespace on the wire must not rotate a previously used key.
	services
		.client
		.clients
		.default
		.post(owner.url("keys/upload"))
		.bearer_auth(owner.token)
		.header("content-type", "application/json")
		.body(serde_json::to_string_pretty(&retry)?)
		.send()
		.await?
		.error_for_status()?;
	assert_keys(&owner, 0, false, "pretty-printed retry").await?;
	assert_eq!(
		services
			.users
			.last_one_time_keys_update(&user)
			.await,
		mark,
		"upload retry"
	);

	let replacement = json!({"signed_curve25519:second": {
		"key": "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI", "signatures": {}, "fallback": true,
	}});
	owner
		.post("keys/upload", &json!({"fallback_keys": replacement}))
		.await?;
	assert_keys(&owner, 0, true, "replacement").await?;
	let replaced = claim().await?;
	assert_eq!(replaced["one_time_keys"][user_id][device], replacement);
	assert_keys(&owner, 0, false, "replacement claim").await?;
	Ok(())
}

async fn assert_keys(owner: &Client<'_>, count: u64, unused: bool, phase: &str) -> Result {
	let classic = owner.get("sync?timeout=0").await?;
	let body = json!({"extensions": {"e2ee": {"enabled": true}}});
	let sliding = owner.sliding_sync(None, 0, &body).await?;
	let expected = if unused { json!([ALGORITHM]) } else { json!([]) };
	for (source, keys) in [("classic", &classic), ("sliding", &sliding["extensions"]["e2ee"])] {
		assert_eq!(
			keys["device_one_time_keys_count"][ALGORITHM], count,
			"{phase} / {source} pool"
		);
		assert_eq!(
			keys["device_unused_fallback_key_types"], expected,
			"{phase} / {source} usage"
		);
	}
	Ok(())
}

#[test]
fn a_damaged_pool_does_not_consume_a_fallback_key() -> Result {
	boot("key-claim-read-error", OPTIONS, damaged_pool)
}

async fn damaged_pool(services: &Services, base: &str) -> Result {
	let user = register(services, "damagedpool", OWNER).await?;
	let other = register(services, "anotherpool", PEER).await?;
	let owner = Client { services, base, token: OWNER };
	let peer = Client { services, base, token: PEER };
	let identity = owner.get("account/whoami").await?;
	let peer_identity = peer.get("account/whoami").await?;
	let device = field(&identity, "device_id")?;
	let peer_device = field(&peer_identity, "device_id")?;
	let user_id = user.as_str();
	let other_id = other.as_str();
	let fallback = json!({"signed_curve25519:reserve": {
		"key": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE", "signatures": {}, "fallback": true,
	}});
	let single = json!({"signed_curve25519:available": {
		"key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "signatures": {},
	}});
	owner
		.post("keys/upload", &json!({"fallback_keys": fallback}))
		.await?;
	peer.post("keys/upload", &json!({"one_time_keys": single}))
		.await?;
	let mark = services
		.users
		.last_one_time_keys_update(&user)
		.await;
	let pool = &services.db["onetimekeyid4225_otk"];
	let invalid = (&*user, <&DeviceId>::from(device), 0_u64, "invalid");
	pool.put_raw(invalid, br#""unreadable ID""#);

	let status = owner
		.post_url(&owner.url("keys/upload"), &json!({}))
		.await?
		.status();
	assert!(status.is_server_error(), "unreadable pool status {status}");
	let classic = owner.get("sync?timeout=0").await?;
	let body = json!({"extensions": {"e2ee": {"enabled": true}}});
	let sliding = owner.sliding_sync(None, 0, &body).await?;
	for keys in [&classic, &sliding["extensions"]["e2ee"]] {
		assert!(
			keys["device_one_time_keys_count"]
				.get(ALGORITHM)
				.is_none()
		);
		assert_eq!(keys["device_unused_fallback_key_types"], json!([ALGORITHM]));
	}

	let batch = json!({"one_time_keys": {
		user_id: {device: ALGORITHM},
		other_id: {peer_device: ALGORITHM},
	}});
	let result = peer.post("keys/claim", &batch).await?;
	let claims = &result["one_time_keys"];
	assert_eq!(claims[other_id][peer_device], single);
	assert!(claims.get(user_id).is_none(), "a broken pool must not select fallback");
	assert_eq!(
		services
			.users
			.last_one_time_keys_update(&user)
			.await,
		mark
	);

	pool.del(invalid);
	assert_keys(&owner, 0, true, "recovered device").await?;
	let retry = peer.post("keys/claim", &batch).await?;
	assert_eq!(retry["one_time_keys"][user_id][device], fallback);
	assert!(retry["one_time_keys"].get(other_id).is_none());
	assert_keys(&owner, 0, false, "depleted pool").await?;
	Ok(())
}

#[test]
fn the_upload_response_counts_only_claimable_keys() -> Result {
	boot(
		"key-upload-limit",
		[OPTIONS[0], OPTIONS[1], "encryption.one_time_key_limit=2"],
		bounded_pool,
	)
}

async fn bounded_pool(services: &Services, base: &str) -> Result {
	let user = register(services, "boundedpool", OWNER).await?;
	register(services, "poolreader", PEER).await?;
	let owner = Client { services, base, token: OWNER };
	let peer = Client { services, base, token: PEER };
	let identity = owner.get("account/whoami").await?;
	let device = field(&identity, "device_id")?;
	let user_id = user.as_str();
	let request = json!({"one_time_keys": {user_id: {device: ALGORITHM}}});
	let sample = |id: &str, key: &str| json!({id: {"key": key, "signatures": {}}});
	let first = sample("signed_curve25519:z", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
	let second = sample("signed_curve25519:b", "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE");
	let last = sample("signed_curve25519:a", "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI");
	for (uploaded, count) in [(&first, 1), (&second, 2), (&last, 2), (&last, 2)] {
		let body = json!({"one_time_keys": uploaded});
		let res = owner.post("keys/upload", &body).await?;
		assert_eq!(res["one_time_key_counts"][ALGORITHM], count, "capacity");
	}
	assert_keys(&owner, 2, false, "full device").await?;
	for expected in [second, last] {
		let result = peer.post("keys/claim", &request).await?;
		assert_eq!(result["one_time_keys"][user_id][device], expected);
	}
	assert_keys(&owner, 0, false, "claimed retained keys").await?;
	Ok(())
}
