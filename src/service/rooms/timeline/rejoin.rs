//! Recover a short, linear piece of shared history on a remote rejoin.
//!
//! A later prepend would put the messages before the previous membership.
//! The caller already holds both room guards. Prepare the messages before
//! taking any stream positions and stage them with the join or not at all.

use std::{collections::HashMap, iter::once, num::NonZeroUsize, pin::pin, time::Duration};

use futures::TryStreamExt;
use ruma::{
	CanonicalJsonObject, CanonicalJsonValue, EventId, OwnedEventId, RoomId, RoomVersionId,
	ServerName, events::room::history_visibility::HistoryVisibility,
	room_version_rules::RoomVersionRules, uint,
};
use serde_json::value::RawValue as RawJsonValue;
use tokio::time::timeout;
use tuwunel_core::{
	Err, Result, arrayvec::ArrayVec, async_noinline, debug, err, implement,
	utils::result::NotFound,
};
use tuwunel_database::Txn;
use tuwunel_matrix::{
	PduEvent,
	event::{Event, gen_event_id},
	pdu::{MAX_PDU_BYTES, PduCount, PduId, RawPduId},
	room::state::resolution::auth_check,
	room_version,
};

use super::{EventGuards, Service};
use crate::{
	fetcher::{Op, Opts},
	globals::Permit,
	rooms::{
		event_handler::PolicyCheck,
		short::{ShortEventId, ShortRoomId, ShortStateHash, ShortStateKey},
		state::IdMapState,
	},
};

#[cfg(test)]
mod tests;

const LIMIT: usize = 50;
const BATCH: NonZeroUsize = NonZeroUsize::new(LIMIT).unwrap();
const BUDGET: Duration = Duration::from_secs(2);

type Candidate = (OwnedEventId, CanonicalJsonObject);

/// Historical messages, in placement order, and the evaluation guards for
/// these messages and the join. Keep this value through the join's commit.
pub(crate) struct RejoinHistory {
	messages: Vec<Message>,
	_guards: EventGuards,
}

struct Message {
	pdu: PduEvent,
	json: CanonicalJsonObject,
	shorteventid: ShortEventId,
}

/// Always claim the join. A gap is optional, and only eligible when the
/// response's entire pre-join state is the same as the held room state.
#[implement(Service)]
#[async_noinline]
pub(crate) async fn claim_remote_join<'a>(
	&'a self,
	join: &'a PduEvent,
	via: &'a ServerName,
	snapshot: ShortStateHash,
	unchanged: Option<&'a HashMap<ShortStateKey, OwnedEventId>>,
) -> Result<RejoinHistory> {
	if let Some(state) = unchanged {
		let fill = self.collect_rejoin_history(join, via, snapshot, state);
		match timeout(BUDGET, fill).await {
			| Ok(Ok(Some(history))) => return Ok(history),
			| Ok(Ok(None)) => {},
			| Ok(Err(_)) | Err(_) => {
				debug!(room_id = %join.room_id, "Leaving rejoin history incomplete");
			},
		}
	}

	Ok(RejoinHistory {
		messages: Vec::new(),
		_guards: [self.claim_event(join.event_id()).await?].into(),
	})
}

#[implement(Service)]
async fn collect_rejoin_history(
	&self,
	join: &PduEvent,
	via: &ServerName,
	snapshot: ShortStateHash,
	state: &HashMap<ShortStateKey, OwnedEventId>,
) -> Result<Option<RejoinHistory>> {
	let room = join.room_id();
	let [head] = join.prev_events.as_slice() else {
		return Ok(None);
	};
	let anchor = {
		let mut leaves = pin!(
			self.services
				.state
				.forward_extremities_checked(room)
		);
		let Some(id) = leaves.try_next().await?.map(ToOwned::to_owned) else {
			return Ok(None);
		};

		if head == &id || leaves.try_next().await?.is_some() {
			return Ok(None);
		}
		id
	};

	let last = self.get_non_outlier_pdu(&anchor).await?;
	if last.room_id() != room
		|| last.event_id() != anchor
		|| !matches!(
			self.services
				.state_accessor
				.try_history_visibility(snapshot)
				.await?,
			HistoryVisibility::Shared | HistoryVisibility::WorldReadable
		) {
		return Ok(None);
	}

	let version = self.services.state.get_room_version(room).await?;
	let rules = room_version::rules(&version)?;
	if rules.event_format.require_event_id {
		return Ok(None);
	}

	let opts = Opts::new(Op::MissingEvents, room.to_owned())
		.earliest_events([anchor.clone()])
		.latest_events([join.event_id.clone()])
		.candidates([via.to_owned()])
		.room_version(version.clone())
		.attempt_limit(NonZeroUsize::MIN)
		.backfill_limit(BATCH);

	let response = self.services.fetcher.fetch(opts).await?;
	let path = linked_messages(&response.bytes, room, &version, &anchor, head)?;
	let current = IdMapState { services: &self.services, ids: state };

	let history = self
		.verify_rejoin_history(room, join.event_id(), &response.origin, &rules, current, path)
		.await?;
	if let Some(batch) = &history {
		let mut depth = last.depth;
		for pdu in batch
			.messages
			.iter()
			.map(|message| &message.pdu)
			.chain(once(join))
		{
			depth = depth.saturating_add(uint!(1));
			if pdu.depth != depth {
				return Err!(BadServerResponse("Inconsistent depth in rejoin history"));
			}
		}
	}

	Ok(history)
}

/// Check the entire path before taking placement locks. A successful
/// result still has no readable events until the join's transaction runs.
#[implement(Service)]
async fn verify_rejoin_history(
	&self,
	room: &RoomId,
	join: &EventId,
	origin: &ServerName,
	rules: &RoomVersionRules,
	current: IdMapState<'_>,
	path: Vec<Candidate>,
) -> Result<Option<RejoinHistory>> {
	let mut messages = Vec::with_capacity(path.len());

	for (event_id, object) in path {
		if self
			.services
			.pdu_metadata
			.is_event_soft_failed(&event_id)
			.await?
		{
			return Err!(BadServerResponse("Withheld event in rejoin history"));
		}

		let (pdu, mut json) = self
			.services
			.event_handler
			.admit_rejoin_message(origin, room, &event_id, object)
			.await?;
		if pdu.sticky.is_some() {
			return Err!(BadServerResponse("Sticky event in rejoin history"));
		}

		// Both snapshots are identical and every recovered event is a
		// message. Its positional auth state is therefore the held map.
		auth_check(rules, &pdu, self, current)
			.await?
			.into_result()?;
		let policy = self
			.services
			.event_handler
			.verify_or_fetch_inbound_policy_signature(&mut json, &pdu)
			.await;
		if !matches!(policy, PolicyCheck::NotApplicable | PolicyCheck::Pass) {
			return Err!(BadServerResponse("Room policy withheld rejoin history"));
		}
		messages.push(Message {
			pdu,
			json,
			shorteventid: self
				.services
				.short
				.get_or_create_shorteventid(&event_id)
				.await?,
		});
	}

	// Acquire all event guards together, in key order, after the last
	// network request. A concurrent placement or soft failure wins.
	let ids = messages
		.iter()
		.map(|message| message.pdu.event_id.clone());
	let guards: EventGuards = self
		.mutex_event
		.lock_all(ids.chain(once(join.to_owned())))
		.await;
	for event in messages
		.iter()
		.map(|message| message.pdu.event_id())
		.chain(once(join))
	{
		if self.get_pdu_id(event).await.present()?.is_some()
			|| self
				.services
				.pdu_metadata
				.is_event_soft_failed(event)
				.await?
		{
			return Ok(None);
		}
	}

	Ok(Some(RejoinHistory { messages, _guards: guards }))
}

/// Follow references from the join back to the held extremity. Neither the
/// order returned by the peer nor the claimed timestamps decide placement.
fn linked_messages(
	bytes: &[u8],
	room: &RoomId,
	version: &RoomVersionId,
	anchor: &EventId,
	head: &EventId,
) -> Result<Vec<Candidate>> {
	if bytes.len() > LIMIT * (MAX_PDU_BYTES + 1) + 2 {
		return Err!(BadServerResponse("Large rejoin batch"));
	}
	let events: ArrayVec<&RawJsonValue, LIMIT> = serde_json::from_slice(bytes)?;

	let mut by_id = HashMap::with_capacity(events.len());
	for event in events {
		if event.get().len() > MAX_PDU_BYTES {
			return Err!(BadServerResponse("Large rejoin event"));
		}
		let value: CanonicalJsonObject = serde_json::from_str(event.get())?;
		if value
			.get("room_id")
			.and_then(CanonicalJsonValue::as_str)
			!= Some(room.as_str())
			|| value.contains_key("state_key")
			|| !matches!(
				value
					.get("type")
					.and_then(CanonicalJsonValue::as_str),
				Some("m.room.message" | "m.room.encrypted")
			) {
			return Err!(BadServerResponse("Expected messages from the rejoined room"));
		}
		let id = gen_event_id(&value, version)?;
		if by_id.insert(id, value).is_some() {
			return Err!(BadServerResponse("Repeated rejoin event"));
		}
	}

	let mut path = Vec::with_capacity(by_id.len());
	let mut next = head.to_owned();
	while next != anchor {
		let value = by_id
			.remove(&next)
			.ok_or_else(|| err!(BadServerResponse("Incomplete rejoin path")))?;
		let Some([prev]) = value
			.get("prev_events")
			.and_then(CanonicalJsonValue::as_array)
		else {
			return Err!(BadServerResponse("Expected a linear rejoin path"));
		};
		let parent = prev
			.as_str()
			.ok_or_else(|| err!(BadServerResponse("Missing predecessor")))?;
		let parent = OwnedEventId::try_from(parent)?;
		path.push((next, value));
		next = parent;
	}
	if !by_id.is_empty() {
		return Err!(BadServerResponse("Unconnected rejoin events"));
	}

	path.reverse();
	Ok(path)
}

#[implement(Service)]
pub(super) fn stage_rejoin_history(
	&self,
	mut txn: Txn,
	history: &RejoinHistory,
	shortroomid: ShortRoomId,
	before: ShortStateHash,
) -> (Txn, Option<Permit>) {
	let mut first = None;
	for message in &history.messages {
		let permit = self.services.globals.next_count();
		let count = PduCount::Normal(*permit);
		let id: RawPduId = PduId { shortroomid, count }.into();
		first = first.or(Some(permit));

		txn = self.stage_history(txn, &id, &message.pdu, &message.json);
		txn = self
			.services
			.state
			.stage_event_state(txn, message.shorteventid, before);
		txn = self.services.pdu_metadata.stage_referenced(
			txn,
			message.pdu.room_id(),
			message.pdu.prev_events().map(AsRef::as_ref),
		);
	}
	(txn, first)
}
