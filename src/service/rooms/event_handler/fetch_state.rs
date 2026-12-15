use std::collections::{HashMap, hash_map};

use futures::FutureExt;
use ruma::{OwnedEventId, RoomId, ServerName, events::StateEventType};
use serde::Deserialize;
use tuwunel_core::{Err, Result, debug, debug_warn, err, implement};
use tuwunel_matrix::{Event, PduEvent, pdu::check_room_id};

use super::eval::Eval;
use crate::{
	fetcher::{Op, Opts},
	rooms::short::ShortStateKey,
};

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
struct StateIdsResponse {
	pdu_ids: Vec<OwnedEventId>,
}

/// Fetch state before this PDU. A peer can omit IDs, but every state event
/// it does name must be available and checked before we use the snapshot.
#[implement(super::Service)]
#[tracing::instrument(
	level = "debug",
	skip_all,
	fields(%origin),
)]
pub(super) async fn fetch_state(
	&self,
	eval @ Eval { origin, room_id, event_id, .. }: Eval<'_>,
) -> Result<Option<HashMap<u64, OwnedEventId>>> {
	let opts = Opts::new(Op::StateIds, room_id.to_owned())
		.event_id(event_id.to_owned())
		.hint(origin.to_owned())
		.attempt_limit(super::EVENT_FETCH_ATTEMPT_LIMIT)
		.fanout_for_op();

	let outcome = self
		.services
		.fetcher
		.fetch(opts)
		.await
		.inspect_err(|e| debug_warn!("Fetching state for event failed: {e}"))?;

	let StateIdsResponse { pdu_ids } = serde_json::from_slice(&outcome.bytes)
		.map_err(|e| err!(BadServerResponse("malformed state_ids response: {e}")))?;

	self.assemble_state(pdu_ids, eval, &outcome.origin)
		.await
		.map(Some)
}

/// Walks each distinct state ID and keys the events by type and state key.
///
/// A repeated ID names the same event again, so it is dropped before the walks;
/// two different events for one type and state key still refuse the state.
#[implement(super::Service)]
async fn assemble_state(
	&self,
	pdu_ids: Vec<OwnedEventId>,
	eval @ Eval { room_id, create_event_id, .. }: Eval<'_>,
	responder: &ServerName,
) -> Result<HashMap<ShortStateKey, OwnedEventId>> {
	let (pdu_ids, repeated) = distinct(pdu_ids);

	if repeated > 0 {
		debug_warn!(%responder, %room_id, repeated, "Dropped repeated state IDs");
	}

	debug!("Fetching state events");
	let state_ids = pdu_ids.iter().map(AsRef::as_ref);
	let state_vec = self
		.fetch_auth(eval, state_ids)
		.boxed() // cold arm: federation fallback
		.await;

	// fetch_auth is best-effort and unordered. Compare only borrowed IDs
	// against the sorted request before interning any state keys.
	if state_vec.len() != pdu_ids.len() {
		return Err!(Request(NotFound("Could not obtain every event named in state_ids.")));
	}

	let mut fetched: Vec<_> = state_vec
		.iter()
		.map(|(pdu, _)| pdu.event_id())
		.collect();
	fetched.sort_unstable();
	if !fetched.into_iter().eq(pdu_ids) {
		return Err!(BadServerResponse("Fetched events do not match the requested state IDs."));
	}

	let mut state: HashMap<ShortStateKey, OwnedEventId> = HashMap::with_capacity(state_vec.len());
	for (pdu, _) in state_vec {
		let state_key = room_state_key(&pdu, room_id)?;
		let event_type = pdu.event_type().to_cow_str().into();
		let shortstatekey = self
			.services
			.short
			.get_or_create_shortstatekey(&event_type, state_key)
			.await?;

		match state.entry(shortstatekey) {
			| hash_map::Entry::Vacant(v) => {
				v.insert(pdu.event_id().to_owned());
			},
			| hash_map::Entry::Occupied(_) => {
				return Err!(Request(InvalidParam(
					"State event's type and state_key ({:?},{:?}) exists multiple times.",
					pdu.event_type(),
					state_key,
				)));
			},
		}
	}

	// The original create event must still be in the state
	let create_shortstatekey = self
		.services
		.short
		.get_shortstatekey(&StateEventType::RoomCreate, "")
		.await?;

	if state
		.get(&create_shortstatekey)
		.map(AsRef::as_ref)
		!= Some(create_event_id)
	{
		return Err!(Database("Incoming event refers to wrong create event."));
	}

	Ok(state)
}

fn distinct(mut pdu_ids: Vec<OwnedEventId>) -> (Vec<OwnedEventId>, usize) {
	let received = pdu_ids.len();

	pdu_ids.sort_unstable();
	pdu_ids.dedup();

	let repeated = received.saturating_sub(pdu_ids.len());

	(pdu_ids, repeated)
}

fn room_state_key<'a>(pdu: &'a PduEvent, room_id: &RoomId) -> Result<&'a str> {
	check_room_id(pdu, room_id)?;
	pdu.state_key()
		.ok_or_else(|| err!(Database("Found non-state pdu in state events.")))
}
