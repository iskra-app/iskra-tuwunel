use std::collections::HashMap;

use ruma::{
	CanonicalJsonObject, EventId, OwnedEventId, RoomVersionId, event_id, room_id, server_name,
};
use serde_json::{Value, from_value, json, to_vec};
use tuwunel_core::{Result, config::Figment};
use tuwunel_matrix::{event::gen_event_id, room_version};

use super::{LIMIT, linked_messages};
use crate::{
	rooms::state::IdMapState,
	test_utils::{fixture, room, signed, timeline_room},
};

fn message(parent: &EventId) -> Value {
	json!({
		"type": "m.room.message",
		"sender": "@alice:hs1.test",
		"room_id": "!rejoin:hs1.test",
		"content": {"body": "history", "msgtype": "m.text"},
		"prev_events": [parent],
		"auth_events": [],
		"origin_server_ts": 1000,
		"depth": 42,
	})
}

fn id(value: &Value) -> Result<OwnedEventId> {
	let object: CanonicalJsonObject = from_value(value.clone())?;
	gen_event_id(&object, &RoomVersionId::V11)
}

#[test]
fn joins_both_edges_in_reference_order() -> Result {
	let anchor = event_id!("$leave");
	let room = room_id!("!rejoin:hs1.test");
	let version = RoomVersionId::V11;
	let a = message(anchor);
	let mut b = message(&id(&a)?);
	b["type"] = json!("m.room.encrypted");
	let head = id(&b)?;
	let recover = |bytes: &[u8]| linked_messages(bytes, room, &version, anchor, &head);

	let path = recover(&to_vec(&[&b, &a])?)?;
	assert_eq!(path.len(), 2);
	assert_eq!(path[0].0, id(&a)?);
	assert_eq!(path[1].0, head);
	recover(&to_vec(&[&a])?).expect_err("missing head");
	recover(&to_vec(&[&b])?).expect_err("missing parent");
	recover(&to_vec(&[&a, &b, &b])?).expect_err("duplicate event");
	recover(&to_vec(&[&a, &b, &message(&head)])?).expect_err("unreferenced event");
	Ok(())
}

#[test]
fn a_full_window_must_still_reach_the_anchor() -> Result {
	let room = room_id!("!rejoin:hs1.test");
	let anchor = event_id!("$leave");
	let mut head = anchor.to_owned();
	let mut batch = Vec::new();
	for _ in 0..LIMIT {
		let next = message(&head);
		head = id(&next)?;
		batch.push(next);
	}
	let recover = |events: &[Value], last: &EventId| {
		linked_messages(&to_vec(events)?, room, &RoomVersionId::V11, anchor, last)
	};
	assert_eq!(recover(&batch, &head)?.len(), LIMIT);
	let next = message(&head);
	head = id(&next)?;
	batch.push(next);
	recover(&batch, &head).expect_err("oversized batch");
	recover(&batch[1..], &head).expect_err("disconnected batch");
	Ok(())
}

#[test]
fn incomplete_or_non_message_paths_do_not_qualify() -> Result {
	let anchor = event_id!("$leave");
	let room = room_id!("!rejoin:hs1.test");
	for (name, value) in [
		("type", json!("m.room.redaction")),
		("state_key", json!("")),
		("room_id", json!("!elsewhere:hs1.test")),
		("prev_events", json!([anchor, "$fork"])),
		("prev_events", json!(["$another"])),
		("prev_events", json!([])),
	] {
		let mut event = message(anchor);
		event[name] = value;
		let head = id(&event)?;
		let bytes = to_vec(&[event])?;
		assert!(
			linked_messages(&bytes, room, &RoomVersionId::V11, anchor, &head).is_err(),
			"{name}"
		);
	}

	Ok(())
}

#[tokio::test]
async fn only_a_complete_authorized_path_can_be_placed() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};
	let services = &fixture.services;
	let timeline = &services.timeline;
	let room_id = room_id!("!gap:localhost");
	let via = server_name!("peer.example");
	let version = RoomVersionId::V11;
	let rules = room_version::rules(&version)?;
	let initial = room(services, room_id)?;
	let create = initial[0].0.clone();
	let anchor = initial[1].0.clone();
	timeline_room(services, room_id, initial).await?;
	let snapshot = services
		.state
		.get_room_shortstatehash(room_id)
		.await?;
	let ids: HashMap<_, _> = services
		.state_accessor
		.state_full_ids_complete(snapshot)
		.await?
		.into_iter()
		.collect();
	let current = IdMapState { services, ids: &ids };
	let make = |prev: &EventId, depth: u32| {
		signed(
			services,
			&version,
			json!({
				"type": "m.room.message",
				"sender": "@bob:localhost",
				"room_id": room_id,
				"content": {"body":"hello","msgtype":"m.text"},
				"auth_events": [create, anchor],
				"prev_events": [prev],
				"depth": depth,
				"origin_server_ts": 1000,
			}),
		)
	};
	let (a_id, a) = make(&anchor, 3)?;
	let (b_id, b) = make(&a_id, 4)?;
	let join = event_id!("$rejoin");
	let path =
		|last: &Value| linked_messages(&to_vec(&[last, &a])?, room_id, &version, &anchor, &b_id);
	let verify =
		|map, events| timeline.verify_rejoin_history(room_id, join, via, &rules, map, events);

	let mut unsigned = b.clone();
	unsigned["signatures"] = json!({});
	assert!(verify(current, path(&unsigned)?).await.is_err());
	// Auth references are valid but positional membership is missing.
	let mut absent = ids.clone();
	absent.retain(|_, id| *id != anchor);
	assert!(
		verify(IdMapState { services, ids: &absent }, path(&b)?)
			.await
			.is_err()
	);
	assert!(!timeline.pdu_exists(&a_id).await);
	assert!(!timeline.pdu_exists(&b_id).await);

	let shortroomid = services.short.get_shortroomid(room_id).await?;
	let history = verify(current, path(&b)?)
		.await?
		.expect("verified both messages");
	let stage = || {
		timeline.stage_rejoin_history(
			timeline.db.db.indexed_txn(),
			&history,
			shortroomid,
			snapshot,
		)
	};
	drop(stage());
	assert!(!timeline.pdu_exists(&a_id).await);
	assert!(!timeline.pdu_exists(&b_id).await);
	assert!(
		!services
			.pdu_metadata
			.is_event_referenced(room_id, &a_id)
			.await?
	);

	let (txn, first) = stage();
	txn.execute();
	drop(first);
	drop(history);
	let a_count = timeline.get_pdu_count(&a_id).await?;
	let b_count = timeline.get_pdu_count(&b_id).await?;
	assert!(timeline.get_pdu_count(&anchor).await? < a_count && a_count < b_count);
	assert!(
		services
			.pdu_metadata
			.is_event_referenced(room_id, &a_id)
			.await?
	);
	for event in [&a_id, &b_id] {
		let short = services.short.get_shorteventid(event).await?;
		assert_eq!(services.state.get_shortstatehash(short).await?, snapshot);
	}
	assert!(verify(current, path(&b)?).await?.is_none(), "already placed");
	assert_eq!(timeline.get_pdu_count(&a_id).await?, a_count);

	Ok(())
}
