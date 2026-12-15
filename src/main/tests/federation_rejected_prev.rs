#![cfg(test)]

//! A hard rejection leaves the previous state available to the next event.
//! A missing auth event on its own does not establish a rejection.

use std::{
	env::{current_exe, var_os},
	fs::{read, remove_dir_all, write},
	path::PathBuf,
	process::Command,
};

use reqwest::StatusCode;
use serde_json::{from_slice, from_value, json, to_vec};
use tuwunel::Args;
use tuwunel_core::{
	Error, Result,
	result::NotFound,
	ruma::{
		CanonicalJsonObject, EventId, OwnedEventId, OwnedRoomId, RoomId, RoomVersionId, UserId,
		event_id,
		events::{StateEventType, room::message::RoomMessageEventContent},
	},
};
use tuwunel_matrix::{
	Event,
	pdu::{PduBuilder, into_outgoing_federation},
};
use tuwunel_service::Services;

use self::{
	client::{Client, register},
	fixture::{boot, boot_at},
	sign::sign,
};

mod client;
mod fixture;

#[path = "client/get.rs"]
mod get;
#[path = "fixture/sign.rs"]
mod sign;

type Signed = (OwnedEventId, CanonicalJsonObject);
type Chain = (OwnedRoomId, OwnedEventId, OwnedEventId, Signed);
const TOKEN: &str = "rejected-prev-test-device-token-000";
const DATABASE: &str = "REJECTED_PREV_TEST_DATABASE";
const PHASE: &str = "REJECTED_PREV_TEST_PHASE";
const OPTIONS: [&str; 2] = ["database.pool.max_workers=32", "logging.enable=false"];

#[test]
fn rejected_predecessors() -> Result {
	if let Some(path) = var_os(DATABASE) {
		let database = PathBuf::from(path);
		let record = database.join("test-chain.json");

		return match var_os(PHASE)
			.as_deref()
			.and_then(|phase| phase.to_str())
		{
			| Some("reject") =>
				boot_at(&database, &["fresh"], OPTIONS, async |services, base| {
					let chain = reject(services, base).await?;
					write(record, to_vec(&chain)?)?;
					Ok(())
				}),
			| Some("deliver") => {
				let chain = from_slice(&read(record)?)?;
				boot_at(&database, &[], OPTIONS, async |services, base| {
					deliver(services, base, chain).await
				})
			},
			| _ => panic!("missing test phase"),
		};
	}

	boot("rejected-prev", OPTIONS, async |services, base| {
		let chain = reject(services, base).await?;
		deliver(services, base, chain).await
	})?;

	// Each process closes its own RocksDB handles before the next boot.
	let database = Args::test_database_path("rejected-prev-restart");
	for phase in ["reject", "deliver"] {
		let result = Command::new(current_exe()?)
			.env(DATABASE, &database)
			.env(PHASE, phase)
			.status()?;
		assert!(result.success(), "rejected predecessor {phase} phase failed");
	}
	remove_dir_all(database)?;
	Ok(())
}

async fn reject(services: &Services, base: &str) -> Result<Chain> {
	let user = register(services, "predecessor", TOKEN).await?;
	let client = Client { services, base, token: TOKEN };
	let room = client
		.create_room(&json!({"room_version": "12", "preset": "public_chat"}))
		.await?;
	let anchor = services
		.state_accessor
		.room_state_get_id(&room, &StateEventType::RoomMember, user.as_str())
		.await?;
	let missing = event_id!("$missing");
	let unavailable = message(services, &user, &room, &anchor, Some(&[missing])).await?;
	let unverified = receive(services, &room, &unavailable).await;
	assert!(
		unverified.is_err_and(|e| e.is_missing()),
		"unavailable auth must stay retryable"
	);

	// The message's only possible auth keys are power levels and the sender's
	// membership. A third entry proves rejection even if one cannot be read.
	let power = services
		.state_accessor
		.room_state_get_id(&room, &StateEventType::RoomPowerLevels, "")
		.await?;
	let auth = [&*anchor, &*power, missing];
	let first = message(services, &user, &room, &anchor, Some(&auth)).await?;
	let second = message(services, &user, &room, &first.0, Some(&auth)).await?;
	let cache = &services.db["roomideventid_rejectedprev"];
	assert!(
		cache
			.qry(&(&room, &unavailable.0))
			.await
			.present()?
			.is_none()
	);
	let mut unsigned = first.clone();
	unsigned.1.remove("signatures");
	receive(services, &room, &unsigned)
		.await
		.expect_err("an unsigned PDU must be refused");
	let mut damaged = first.clone();
	damaged
		.1
		.insert("content".into(), from_value(json!({"body":"damaged"}))?);
	receive(services, &room, &damaged)
		.await
		.expect_err("the invalid auth set survived redaction");
	assert!(
		cache
			.qry(&(&room, &first.0))
			.await
			.present()?
			.is_none()
	);
	let wrong_id = (second.0.clone(), first.1.clone());
	receive(services, &room, &wrong_id)
		.await
		.expect_err("the requested ID differs from the signed event");
	assert!(
		cache
			.qry(&(&room, &second.0))
			.await
			.present()?
			.is_none()
	);
	for event in [&first, &second] {
		let result = receive(services, &room, event).await;
		assert!(
			matches!(result, Err(Error::AuthCheck(..))),
			"expected a hard rejection: {result:?}"
		);
		absent(services, &client, &room, &event.0).await?;
		assert_eq!(&*cache.qry(&(&room, &event.0)).await?, anchor.as_bytes());
	}

	// A rejected event can only be used as history, never for authorization.
	let child = message(services, &user, &room, &second.0, Some(&[&first.0, &anchor])).await?;
	assert!(matches!(receive(services, &room, &child).await, Err(Error::AuthCheck(..))));
	absent(services, &client, &room, &child.0).await?;

	check_position(services, base, &room, &second.0).await?;
	let sentinel = message(services, &user, &room, &second.0, None).await?;
	Ok((room, first.0, second.0, sentinel))
}

// A later member passes auth against their own references and today's room
// state. They still could not have sent a message at this point in history.
async fn check_position(
	services: &Services,
	base: &str,
	room: &RoomId,
	prev: &EventId,
) -> Result {
	let token = "rejected-prev-second-test-user-token";
	let user = register(services, "later", token).await?;
	let client = Client { services, base, token };
	client
		.post(&format!("rooms/{room}/join"), &json!({}))
		.await?;
	let too_early = message(services, &user, room, prev, None).await?;
	let result = receive(services, room, &too_early).await;
	assert!(
		matches!(result, Err(Error::AuthCheck(..))),
		"unexpected position check: {result:?}"
	);
	services.timeline.get_pdu(&too_early.0).await?;
	assert!(
		services
			.timeline
			.get_pdu_id(&too_early.0)
			.await
			.present()?
			.is_none()
	);
	assert!(
		services
			.state
			.pdu_shortstatehash(&too_early.0)
			.await
			.present()?
			.is_none()
	);
	Ok(())
}

async fn deliver(services: &Services, base: &str, chain: Chain) -> Result {
	let (room, first, second, sentinel) = chain;
	let client = Client { services, base, token: TOKEN };
	let before = services
		.state
		.get_room_shortstatehash(&room)
		.await?;
	let accepted = receive(services, &room, &sentinel).await?;
	assert!(accepted, "the successor failed to reach the timeline");
	let position = services.timeline.get_pdu_id(&sentinel.0).await?;
	assert!(receive(services, &room, &sentinel).await?);
	assert_eq!(services.timeline.get_pdu_id(&sentinel.0).await?, position);
	assert_eq!(
		services
			.state
			.get_room_shortstatehash(&room)
			.await?,
		before
	);

	let stored = services
		.timeline
		.get_non_outlier_pdu(&sentinel.0)
		.await?;
	assert_eq!(stored.prev_events().next(), Some(second.as_ref()));
	let event = client
		.get(&format!("rooms/{room}/event/{}", sentinel.0))
		.await?;
	assert_eq!(event["event_id"], json!(sentinel.0));
	for rejected in [&first, &second] {
		absent(services, &client, &room, rejected).await?;
	}
	Ok(())
}

async fn absent(services: &Services, client: &Client<'_>, room: &RoomId, id: &EventId) -> Result {
	assert!(
		services
			.timeline
			.get_pdu(id)
			.await
			.present()?
			.is_none()
	);
	assert!(
		services
			.state
			.pdu_shortstatehash(id)
			.await
			.present()?
			.is_none()
	);
	let url = client.url(&format!("rooms/{room}/event/{id}"));
	assert_eq!(client.get_url(&url).await?.status(), StatusCode::NOT_FOUND);
	Ok(())
}

async fn receive(services: &Services, room: &RoomId, (id, pdu): &Signed) -> Result<bool> {
	let handler = &services.event_handler;
	let _guard = handler.mutex_federation.lock(room).await;
	let result = handler
		.handle_pushed_pdu(services.globals.server_name(), room, id, pdu.clone())
		.await?;
	Ok(result.is_some())
}

async fn message(
	services: &Services,
	user: &UserId,
	room: &RoomId,
	prev: &EventId,
	auth: Option<&[&EventId]>,
) -> Result<Signed> {
	let builder = PduBuilder::timeline(&RoomMessageEventContent::text_plain("successor"));
	let (_, mut pdu) = sign(services, user, room, builder).await?;
	pdu.insert("prev_events".into(), from_value(json!([prev]))?);
	if let Some(auth) = auth {
		pdu.insert("auth_events".into(), from_value(json!(auth))?);
	}
	let version = RoomVersionId::V12;
	let id = services
		.server_keys
		.gen_id_hash_and_sign_event(&mut pdu, &version)?;
	Ok((id, into_outgoing_federation(pdu, &version)))
}
