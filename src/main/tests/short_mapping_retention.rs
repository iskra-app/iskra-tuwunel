#![cfg(test)]

//! Exercise all three compact identifiers in one database. A temporary
//! failure to read an existing mapping must leave the original numbering
//! available for recovery, including the reverse lookup of an event.

use tuwunel_core::{
	Result,
	ruma::{OwnedEventId, event_id, events::StateEventType, room_id},
};
use tuwunel_service::Services;

#[expect(dead_code)] // Only the readiness check is needed.
mod client;
mod fixture;

#[test]
fn existing_identifiers_survive_an_unreadable_mapping() -> Result {
	fixture::boot(
		"short-mapping-retention",
		["database.pool.max_workers=32", "logging.enable=false"],
		retention,
	)
}

async fn retention(services: &Services, _: &str) -> Result {
	let short = &services.short;
	let event = event_id!("$mapping-retention:localhost");
	let room = room_id!("!mapping-retention:localhost");
	let kind = StateEventType::RoomTopic;
	let key = "retention";

	let room_id = short.get_or_create_shortroomid(room).await?;
	let event_id = short.get_or_create_shorteventid(event).await?;
	let state_id = short
		.get_or_create_shortstatekey(&kind, key)
		.await?;

	let rooms = &services.db["roomid_shortroomid"];
	let events = &services.db["eventid_shorteventid"];
	let keys = &services.db["statekey_shortstatekey"];
	let saved_room = rooms.get(room).await?.to_vec();
	let saved_event = events.get(event).await?.to_vec();
	let saved_state = keys.qry(&(&kind, key)).await?.to_vec();
	let broken = b"bad";
	rooms.insert(room, broken);
	events.insert(event, broken);
	keys.put_raw((&kind, key), broken);
	services.clear_cache().await;

	let count = services.globals.current_count();
	let room_read = short.get_or_create_shortroomid(room).await;
	let event_read = short.get_or_create_shorteventid(event).await;
	let state_read = short
		.get_or_create_shortstatekey(&kind, key)
		.await;

	let intact = [
		rooms.get(room).await?.as_ref() == broken,
		events.get(event).await?.as_ref() == broken,
		keys.qry(&(&kind, key)).await?.as_ref() == broken,
	];
	assert_eq!(intact, [true; 3], "room, event and state key rows");
	assert_eq!(services.globals.current_count(), count);
	assert!(room_read.is_err() && event_read.is_err() && state_read.is_err());
	let original: OwnedEventId = short.get_eventid_from_short(event_id).await?;
	assert_eq!(original, event);

	rooms.insert(room, &saved_room);
	events.insert(event, &saved_event);
	keys.put_raw((&kind, key), &saved_state);
	services.clear_cache().await;
	assert_eq!(short.get_shortroomid(room).await?, room_id);
	assert_eq!(short.get_shorteventid(event).await?, event_id);
	assert_eq!(short.get_shortstatekey(&kind, key).await?, state_id);
	Ok(())
}
