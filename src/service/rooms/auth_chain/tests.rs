//! An uncached walk over an existing store should work even if caching
//! is unavailable. Reopen the same database to check reads and writes.

use std::iter::once;

use ruma::{RoomVersionId, event_id, events::StateEventType, room_id};
use serde_json::json;
use tuwunel_core::{Result, config::Figment, utils::result::NotFound};

use crate::test_utils::{phased_fixture, store_outlier};

#[tokio::test]
async fn read_only_walk_returns_the_chain_without_caching() -> Result {
	let config = |phase| {
		Figment::new()
			.merge(("rocksdb.read_only", phase == 1))
			.merge(("database_migrations", false))
	};
	let Some((phase, fixture)) = phased_fixture(3, config).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let room = room_id!("!chain:localhost");
	let root = event_id!("$root");
	let create = event_id!("$create");
	if phase == 0 {
		for (event, kind, auth) in [
			(create, StateEventType::RoomCreate, json!([])),
			(root, StateEventType::RoomTopic, json!([create])),
		] {
			let pdu = json!({"auth_events": auth, "room_id": room});
			store_outlier(services, &kind, "", event, pdu).await?;
		}
		return services.db.engine.sync();
	}

	let read_only = phase == 1;
	assert_eq!(services.db.is_read_only(), read_only);
	let start = services.short.get_shorteventid(root).await?;
	let expected = services.short.get_shorteventid(create).await?;
	let chain = &services.auth_chain;
	assert!(
		chain
			.get_cached_auth_chain(once(start))
			.await
			.is_not_found()
	);
	let result = chain
		.get_auth_chain(room, &RoomVersionId::V11, once(root))
		.await?;
	assert_eq!(result, [expected]);
	let stored = chain.get_cached_auth_chain(once(start)).await;
	if read_only {
		assert!(stored.is_not_found());
	} else {
		assert_eq!(stored?, result);
	}
	Ok(())
}
