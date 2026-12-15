#![cfg(test)]

use serde_json::{Value, json};
use tuwunel_core::{Err, Result, err, ruma::RoomId};
use tuwunel_service::Services;

use self::{
	client::{Client, field, register},
	fixture::boot,
	membership::room_path,
};

mod client;
mod fixture;

#[path = "client/get.rs"]
mod get;

#[path = "client/membership.rs"]
mod membership;

#[path = "client/message.rs"]
mod message;

#[path = "client/put.rs"]
mod put;

const OWNER_TOKEN: &str = "sync-left-foreign-count-owner-access-token";
const LEAVER_TOKEN: &str = "sync-left-foreign-count-leaver-access-token";

const TOPIC_PATH: &str = "state/m.room.topic/";

/// A left room's state stays at the departure when its left count names no event.
///
/// A database migrated from a sibling conduwuit-lineage server records each
/// leave at a count drawn after the leave event rather than at the event. An
/// initial sync whose timeline reaches a room's creation must still serve the
/// topic from before the departure. A second room, whose count names its leave
/// event, is the control.
#[test]
fn foreign_left_count_reads_state_at_departure() -> Result {
	boot("sync-left-foreign-count", [], exercise)
}

#[tracing::instrument(level = "debug", skip_all)]
async fn exercise(services: &Services, base: &str) -> Result {
	register(services, "leftcountowner", OWNER_TOKEN).await?;

	let leaver_id = register(services, "leftcountleaver", LEAVER_TOKEN).await?;

	let client = |token| Client { services, base, token };
	let owner = client(OWNER_TOKEN);
	let leaver = client(LEAVER_TOKEN);

	let room = json!({ "preset": "public_chat", "topic": "before" });
	let foreign = owner.create_room(&room).await?;
	let native = owner.create_room(&room).await?;
	let rooms = [&foreign, &native];

	for room_id in rooms {
		owner.admit(room_id, &leaver, &leaver_id).await?;
		leaver.act(room_id, "leave").await?;
	}

	let stamped = *services.globals.next_count();

	services.db["roomuserid_leftcount"].put_raw((&foreign, &leaver_id), stamped.to_be_bytes());

	let after = json!({ "topic": "after" });

	for room_id in rooms {
		owner
			.put(&room_path(room_id, TOPIC_PATH), &after)
			.await?;
	}

	services.clear_cache().await;

	let filter = json!({ "room": { "include_leave": true, "timeline": { "limit": 50 } } });
	let created = leaver
		.post(&format!("user/{leaver_id}/filter"), &filter)
		.await?;

	let filter_id = field(&created, "filter_id")?;
	let response = leaver
		.get(&format!("sync?timeout=0&filter={filter_id}"))
		.await?;

	rooms
		.iter()
		.try_for_each(|room_id| match left_topic(&response, room_id)? {
			| "before" => Ok(()),
			| topic =>
				Err!("left room {room_id} served topic {topic:?}, not the one at departure"),
		})
}

fn left_topic<'a>(response: &'a Value, room_id: &RoomId) -> Result<&'a str> {
	response["rooms"]["leave"][room_id.as_str()]["state"]["events"]
		.as_array()
		.into_iter()
		.flatten()
		.find(|event| event["type"] == "m.room.topic")
		.and_then(|event| event["content"]["topic"].as_str())
		.ok_or_else(|| err!("sync served no topic for left room {room_id}"))
}

/// Filtering creation and early state out of a timeline moves its start.
/// Legacy state must describe the first returned message. State after the
/// window must stop at departure, even for an imported departure count.
#[test]
fn filtered_archive_has_distinct_state_boundaries() -> Result {
	boot(
		"sync-left-filtered",
		["database.pool.max_workers=32", "logging.enable=false"],
		filtered_history,
	)
}

async fn filtered_history(services: &Services, base: &str) -> Result {
	register(services, "archiveowner", OWNER_TOKEN).await?;
	let leaver_id = register(services, "archiveleaver", LEAVER_TOKEN).await?;
	let owner = Client { services, base, token: OWNER_TOKEN };
	let leaver = Client { services, base, token: LEAVER_TOKEN };

	for (foreign, types) in [
		(false, json!(["m.room.message", "m.room.topic"])),
		(true, json!(["m.room.message"])),
	] {
		let mut body = json!({"preset": "public_chat"});
		if foreign {
			body["topic"] = json!("at start");
		}

		let room = owner.create_room(&body).await?;
		leaver.act(&room, "join").await?;
		let start = leaver.get("sync?timeout=0").await?;
		let since = field(&start, "next_batch")?;
		let message = owner
			.send_text(&room, &format!("first-{foreign}"), "before")
			.await?;
		let topic = room_path(&room, TOPIC_PATH);
		owner
			.put(&topic, &json!({"topic": "at departure"}))
			.await?;
		leaver.act(&room, "leave").await?;
		if foreign {
			let stamped = *services.globals.next_count();
			services.db["roomuserid_leftcount"]
				.put_raw((&room, &leaver_id), stamped.to_be_bytes());
		}
		owner
			.send_text(&room, &format!("later-{foreign}"), "after")
			.await?;
		owner
			.put(&topic, &json!({"topic": "after"}))
			.await?;

		let filter = json!({"room": {
			"include_leave": true,
			"timeline": {"types": types, "limit": 50},
			"state": {"types": ["m.room.topic"]},
		}});
		let created = leaver
			.post(&format!("user/{leaver_id}/filter"), &filter)
			.await?;
		let query = format!("sync?timeout=0&filter={}", field(&created, "filter_id")?);
		for suffix in [String::new(), format!("&since={since}")] {
			let legacy = leaver.get(&format!("{query}{suffix}")).await?;
			let left = &legacy["rooms"]["leave"][room.as_str()];
			let events = left["timeline"]["events"]
				.as_array()
				.expect("timeline");
			assert_eq!(events.len(), if foreign { 1 } else { 2 });
			assert_eq!(events[0]["event_id"], message.as_str());
			if !foreign {
				assert_eq!(events[1]["content"]["topic"], "at departure");
			}
			assert!(left.get("state_after").is_none());
			if foreign && suffix.is_empty() {
				assert_eq!(left_topic(&legacy, &room)?, "at start");
			} else {
				assert!(
					left["state"]
						.get("events")
						.is_none_or(|value| value.as_array().is_some_and(Vec::is_empty)),
					"unexpected state before filtered timeline"
				);
			}

			let after = leaver
				.get(&format!("{query}{suffix}&use_state_after=true"))
				.await?;
			let left = &after["rooms"]["leave"][room.as_str()];
			assert!(left.get("state").is_none());
			let events = left["state_after"]["events"]
				.as_array()
				.expect("state after");
			assert_eq!(events.len(), 1);
			assert_eq!(events[0]["content"]["topic"], "at departure");
		}

		// With no matching events, the archive still has a state and a
		// pagination cursor. Neither can reach the owner's later updates.
		let empty_filter = json!({"room": {"include_leave": true, "timeline": {"limit": 0}}});
		let created = leaver
			.post(&format!("user/{leaver_id}/filter"), &empty_filter)
			.await?;
		let filter_id = field(&created, "filter_id")?;
		let delta = leaver
			.get(&format!("sync?timeout=0&filter={filter_id}&since={since}"))
			.await?;
		let left = &delta["rooms"]["leave"][room.as_str()];
		assert_eq!(left["timeline"]["events"], json!([]));
		assert_eq!(left_topic(&delta, &room)?, "at departure");
		let state = left["state"]["events"]
			.as_array()
			.expect("incremental state");
		assert!(state.iter().any(|e| e["type"] == "m.room.member"
			&& e["state_key"] == leaver_id.as_str()
			&& e["content"]["membership"] == "leave"));

		for limit in [0, 1, 50] {
			let filter = json!({"room": {
				"include_leave": true,
				"timeline": {"types": ["m.room.encrypted"], "limit": limit},
				"state": {"types": ["m.room.topic"]},
			}});
			let created = leaver
				.post(&format!("user/{leaver_id}/filter"), &filter)
				.await?;
			let empty = leaver
				.get(&format!("sync?timeout=0&filter={}", field(&created, "filter_id")?))
				.await?;
			let timeline = &empty["rooms"]["leave"][room.as_str()]["timeline"];
			assert_eq!(timeline["events"], json!([]));
			assert_eq!(left_topic(&empty, &room)?, "at departure");
			let cursor = field(timeline, "prev_batch")?;
			let page = leaver
				.get(&room_path(&room, &format!("messages?dir=b&from={cursor}&limit=50")))
				.await?;
			let events = page["chunk"].as_array().expect("earlier events");
			if limit <= 1 {
				assert!(
					events
						.iter()
						.any(|e| e["event_id"] == message.as_str())
				);
			}
			assert!(
				events
					.iter()
					.all(|e| e["content"]["topic"] != "after" && e["content"]["body"] != "after")
			);
		}
	}

	Ok(())
}
