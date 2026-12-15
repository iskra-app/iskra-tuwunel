//! A rejected event leaves the state at its position unchanged. Remember only
//! the accepted ancestor of a linear run of such events. The rejected PDUs
//! never enter outlier storage and cannot become auth or state inputs.

use std::collections::HashMap;

use futures::TryStreamExt;
use ruma::{CanonicalJsonObject, EventId, OwnedEventId, RoomId, events::StateEventType};
use tuwunel_core::{Err, Result, implement, result::NotFound};
use tuwunel_database::{Deserialized, Interfix};
use tuwunel_matrix::{Event, PduEvent, event::gen_event_id, pdu::check_room_id};

use super::eval::Eval;
use crate::rooms::short::ShortStateHash;

/// Only called for a completed auth denial after signature, content hash,
/// format and provenance checks. Re-derive the reference hash before binding
/// the denial to an ID, including when a peer supplied the requested ID.
#[implement(super::Service)]
pub(super) async fn remember_rejection(
	&self,
	Eval { room_id, event_id, room_version, .. }: Eval<'_>,
	event: &PduEvent,
	mut json: CanonicalJsonObject,
) -> Result {
	let Some(cache) = &self.db.roomideventid_rejectedprev else {
		return Ok(());
	};

	let mut parents = event.prev_events();
	let (Some(prev), None) = (parents.next(), parents.next()) else {
		return Ok(());
	};

	json.remove("event_id");
	if gen_event_id(&json, room_version)? != event_id {
		return Err!(Request(InvalidParam("Rejected event does not match the requested ID")));
	}

	// Flatten on write. Even a long series of denials takes one lookup on read.
	let ancestor = self.rejected_prev(room_id, prev).await?;
	let anchor = ancestor.as_deref().unwrap_or(prev);
	if self
		.rejection_anchor(room_id, anchor)
		.await
		.present()?
		.is_some()
	{
		cache.put_raw((room_id, event_id), anchor.as_bytes());
	}

	Ok(())
}

#[implement(super::Service)]
async fn rejection_anchor(
	&self,
	room_id: &RoomId,
	anchor: &EventId,
) -> Result<(PduEvent, ShortStateHash)> {
	let pdu = self
		.services
		.timeline
		.get_non_outlier_pdu(anchor)
		.await?;

	check_room_id(&pdu, room_id)?;
	if pdu.event_id() != anchor {
		return Err!(Database("The stored predecessor {anchor} names another event"));
	}

	let hash = self
		.services
		.state
		.pdu_shortstatehash(anchor)
		.await?;
	Ok((pdu, hash))
}

#[implement(super::Service)]
pub(super) async fn rejected_prev(
	&self,
	room_id: &RoomId,
	event_id: &EventId,
) -> Result<Option<OwnedEventId>> {
	let Some(cache) = &self.db.roomideventid_rejectedprev else {
		return Ok(None);
	};

	cache
		.qry(&(room_id, event_id))
		.await
		.deserialized()
		.present()
}

#[implement(super::Service)]
pub(super) async fn has_rejected_auth(&self, event: &PduEvent) -> Result<bool> {
	for id in event.auth_events() {
		if self
			.rejected_prev(event.room_id(), id)
			.await?
			.is_some()
		{
			return Ok(true);
		}
	}

	Ok(false)
}

/// Re-read the accepted event and its complete state. The cache supplies no
/// state and confers no authority on the successor.
#[implement(super::Service)]
pub(super) async fn state_after_rejection(
	&self,
	room_id: &RoomId,
	prev: &EventId,
) -> Result<Option<HashMap<u64, OwnedEventId>>> {
	let Some(anchor) = self.rejected_prev(room_id, prev).await? else {
		return Ok(None);
	};

	let (pdu, hash) = self.rejection_anchor(room_id, &anchor).await?;
	let accessor = &self.services.state_accessor;
	let state = accessor
		.state_full_ids_strict(hash)
		.try_collect::<HashMap<_, _>>()
		.await?;
	let view = accessor
		.state_after_event_interned(hash, &pdu)
		.await?;

	let state = view.apply_to_short_state(state);
	let create = self
		.services
		.short
		.get_shortstatekey(&StateEventType::RoomCreate, "")
		.await?;
	let known = accessor
		.room_state_get_id(room_id, &StateEventType::RoomCreate, "")
		.await?;
	if state.get(&create) != Some(&known) {
		return Err!(Database("Predecessor state is missing the room's create event"));
	}

	Ok(Some(state))
}

#[implement(super::Service)]
pub(in crate::rooms) async fn clear_rejected_prevs(&self, room_id: &RoomId) {
	if let Some(cache) = &self.db.roomideventid_rejectedprev {
		cache.del_prefix(&(room_id, Interfix)).await;
	}
}
