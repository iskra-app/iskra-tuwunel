use std::{collections::HashMap, iter::once, num::NonZeroUsize, time::Duration};

use futures::{
	FutureExt, StreamExt, TryStreamExt,
	stream::{FuturesOrdered, FuturesUnordered},
};
use ruma::{
	CanonicalJsonObject, CanonicalJsonValue, EventId, MilliSecondsSinceUnixEpoch, OwnedEventId,
	RoomVersionId, int, uint,
};
use serde_json::value::RawValue as RawJsonValue;
use tokio::time::{Instant, timeout_at};
use tuwunel_core::{
	Err, Result,
	arrayvec::ArrayVec,
	err, implement,
	utils::{
		BoolExt,
		result::NotFound,
		stream::{IterStream, automatic_width},
	},
};
use tuwunel_matrix::{
	Event, PduEvent,
	event::gen_event_id,
	pdu::{MAX_PDU_BYTES, MAX_PREV_EVENTS, check_room_id},
	room::state::resolution::topological_sort,
	room_version,
};

use super::eval::Eval;
use crate::fetcher::{EventWindow, Op, Opts};

const MISSING_LIMIT: usize = 10;
const MISSING_BATCH: NonZeroUsize = NonZeroUsize::new(MISSING_LIMIT).unwrap();
// The fetcher supplies the compact array, with two brackets and N-1 commas.
const MISSING_BYTES: usize = MISSING_LIMIT * (MAX_PDU_BYTES + 1) + 1;

pub(super) type Pdus = HashMap<OwnedEventId, (PduEvent, CanonicalJsonObject)>;

/// An incoming event's missing previous events, walked backwards.
///
/// The incoming event's handler upgrades the walked events and records
/// `capped` in the prev-walk counters.
pub(super) struct PrevFetch {
	/// Walked event ids in topological order, including placeholders for events
	/// that failed to fetch or fell past the cap.
	pub(super) sorted: Vec<OwnedEventId>,

	/// Fetched PDUs of the walked events.
	pub(super) pdus: Pdus,

	/// Whether the `max_fetch_prev_events` cap cut the walk.
	pub(super) capped: bool,
}

/// Walk an incoming event's missing previous events backwards.
///
/// Each fetched event queues its own missing previous events in turn, until
/// they reach the timeline, predate the room, or exceed the
/// `max_fetch_prev_events` cap.
#[implement(super::Service)]
#[tracing::instrument(
	level = "debug",
	skip_all,
	fields(
		%origin,
		events = %initial_set.clone().count(),
	),
)]
pub(super) async fn fetch_prev<'a, Events>(
	&self,
	eval @ Eval { origin, room_id, .. }: Eval<'_>,
	first_normal_ts: MilliSecondsSinceUnixEpoch,
	initial_set: Events,
) -> Result<PrevFetch>
where
	Events: Iterator<Item = &'a EventId> + Clone + Send,
{
	let has_gap = initial_set
		.clone()
		.stream()
		.any(async |event_id| !self.services.timeline.pdu_exists(event_id).await)
		.await;

	// A rejected predecessor will never become a timeline event. Its verified
	// parent supplies the state for a linear successor during upgrade.
	let mut parents = initial_set.clone();
	if has_gap
		&& let (Some(prev), None) = (parents.next(), parents.next())
		&& self.rejected_prev(room_id, prev).await?.is_some()
	{
		return Ok(PrevFetch {
			sorted: Vec::new(),
			pdus: HashMap::new(),
			capped: false,
		});
	}

	let wait_ms = self
		.services
		.server
		.config
		.federation
		.history
		.fetch_prev_wait_ms;

	let has_gap = (has_gap && wait_ms > 0)
		.then_async(|| self.await_prev_gap(initial_set.clone(), Duration::from_millis(wait_ms)))
		.await
		.unwrap_or(has_gap);

	let mut prefetched = has_gap;
	if has_gap {
		self.prefetch_missing_events(eval).await?;
	}

	let mut todo_outlier_stack: FuturesOrdered<_> = initial_set
		.try_stream()
		.map_ok(ToOwned::to_owned)
		.try_filter_map(async |event_id| {
			// A prev event already in the timeline is not walked below, so its room is
			// checked here instead.
			match self
				.services
				.timeline
				.get_non_outlier_pdu(&event_id)
				.await
			{
				| Ok(pdu) => check_room_id(&pdu, room_id).map(|()| None),
				| Err(_) => Ok(Some(event_id)),
			}
		})
		.map_ok(async |event_id| {
			let events = once(event_id.as_ref());
			let auth = self.fetch_auth(eval, events).await;

			(event_id, auth)
		})
		.map_ok(FutureExt::boxed) // heterogeneous FuturesOrdered
		.try_collect()
		.await?;

	let limit: usize = self
		.services
		.server
		.config
		.federation
		.history
		.max_fetch_prev_events
		.into();

	let mut amount = 0_usize;
	let mut pdus = HashMap::new();
	let mut graph: HashMap<OwnedEventId, _> = HashMap::with_capacity(todo_outlier_stack.len());

	while let Some((prev_event_id, mut outlier)) = todo_outlier_stack.next().await {
		self.services.server.check_running()?;

		let Some((pdu, mut json_opt)) = outlier.pop() else {
			// Fetch and handle failed
			graph.insert(prev_event_id.clone(), Default::default());
			continue;
		};

		check_room_id(&pdu, room_id)?;

		if amount > limit {
			// keep counting so the capped check below sees the cut
			amount = amount.saturating_add(1);
			graph.insert(prev_event_id.clone(), Default::default());
			continue;
		}

		if json_opt.is_none() {
			json_opt = self
				.services
				.timeline
				.get_outlier_pdu_json(&prev_event_id)
				.await
				.ok();
		}

		let Some(json) = json_opt else {
			// Get json failed, so this was not fetched over federation
			graph.insert(prev_event_id.clone(), Default::default());
			continue;
		};

		// handle_prev_pdu upgrades events this old too, so their prev events must be
		// walked and room-checked as well.
		if pdu.origin_server_ts() >= first_normal_ts {
			amount = amount.saturating_add(1);
			debug_assert!(
				pdu.prev_events().count() <= MAX_PREV_EVENTS,
				"PduEvent {prev_event_id} has too many prev_events"
			);

			for prev_prev in pdu.prev_events() {
				if graph.contains_key(prev_prev) {
					continue;
				}

				if !prefetched {
					prefetched = self
						.prefetch_ancestor_gap(eval, prev_prev)
						.await?;
				}

				let prev_prev = prev_prev.to_owned();
				let fetch = async move {
					let fetch = self
						.fetch_auth(eval, once(prev_prev.as_ref()))
						.await;

					(prev_prev, fetch)
				};

				todo_outlier_stack.push_back(fetch.boxed()); // heterogeneous FuturesOrdered
			}

			graph.insert(
				prev_event_id.clone(),
				pdu.prev_events().map(ToOwned::to_owned).collect(),
			);
		} else {
			// Time based check failed
			graph.insert(prev_event_id.clone(), Default::default());
		}

		pdus.insert(prev_event_id.clone(), (pdu, json));
	}

	let event_fetch = async |event_id: OwnedEventId| {
		let origin_server_ts = pdus
			.get(&event_id)
			.map_or_else(|| uint!(0), |info| info.0.origin_server_ts().get());

		// This return value is the key used for sorting events,
		// events are then sorted by power level, time,
		// and lexically by event_id.
		Ok((int!(0).into(), MilliSecondsSinceUnixEpoch(origin_server_ts)))
	};

	let graph_len = graph.len();
	let sorted = topological_sort(graph, &event_fetch)
		.await
		.map_err(|e| err!(Database(error!("Error sorting prev events: {e}"))))?;

	debug_assert_eq!(
		sorted.len(),
		graph_len,
		"topological sort returned a different number of outputs than inputs"
	);

	debug_assert!(
		sorted.len() >= pdus.len(),
		"returned topologically sorted events differ from pdus"
	);

	// at most limit + 1 events are admitted, so more means one was cut
	let capped = amount > limit.saturating_add(1);

	Ok(PrevFetch { sorted, pdus, capped })
}

#[implement(super::Service)]
async fn await_prev_gap<'a, Events>(&self, initial_set: Events, wait: Duration) -> bool
where
	Events: Iterator<Item = &'a EventId> + Send,
{
	let deadline = Instant::now()
		.checked_add(wait)
		.expect("wait deadline overflows");

	// Each watcher registers before its existence recheck, so a prev that
	// arrives during the recheck still wakes us.
	let pending: FuturesUnordered<_> = initial_set
		.map(|event_id| (event_id, self.services.timeline.watch_event(event_id)))
		.stream()
		.filter_map(async |(event_id, watcher)| {
			(!self.services.timeline.pdu_exists(event_id).await).then_some(watcher)
		})
		.collect()
		.await;

	if pending.is_empty() {
		return false;
	}

	timeout_at(deadline, pending.count())
		.await
		.is_err()
}

/// A stored outlier may hide a gap left by an earlier delivery. Spend the
/// walk's one window at the first missing ancestor, still using the new tip
/// and the room's accepted extremities. Return whether the window was used.
#[implement(super::Service)]
async fn prefetch_ancestor_gap(&self, eval: Eval<'_>, ancestor: &EventId) -> Result<bool> {
	let timeline = &self.services.timeline;
	// A mapped frontier whose PDU row is unreadable still belongs to the
	// ordinary state walk and its federation fallback. Only an unplaced,
	// uncached ancestor opens a new history window.
	let known = async || -> Result<bool> {
		Ok(timeline
			.pdu_position(ancestor)
			.await?
			.pdu_id(ancestor)?
			.is_some()
			|| timeline
				.outlier_pdu_exists(ancestor)
				.await
				.present()?
				.is_some()
			|| self
				.rejected_prev(eval.room_id, ancestor)
				.await?
				.is_some())
	};
	if known().await? {
		return Ok(false);
	}

	if self.prefetch_missing_events(eval).await? || known().await? {
		return Ok(true);
	}

	Err!(Request(NotFound("Missing history behind a stored event")))
}

/// Fill the prev gap below `incoming_event_id` with one `/get_missing_events`
/// batch, landing each returned event as a local outlier so the per-event walk
/// resolves it without a federation fetch. `latest_events` is the held event
/// the server walks back from, bounded by our forward extremities so it returns
/// only the gap. A valid response (even empty) permits the per-event walk.
/// A transport failure leaves the initial gap on its usual fallback path.
/// On a retry behind an outlier, avoid repeating the same requests without
/// a response or a concurrent delivery of the missing event.
#[implement(super::Service)]
#[tracing::instrument(name = "missing", level = "debug", skip_all)]
async fn prefetch_missing_events(
	&self,
	eval @ Eval {
		origin,
		room_id,
		event_id: incoming_event_id,
		room_version,
		..
	}: Eval<'_>,
) -> Result<bool> {
	let boundary: EventWindow = self
		.services
		.state
		.get_forward_extremities(room_id)
		.map(ToOwned::to_owned)
		.collect()
		.await;

	let opts = Opts::new(Op::MissingEvents, room_id.to_owned())
		.latest_events([incoming_event_id.to_owned()])
		.earliest_events(boundary)
		.backfill_limit(MISSING_BATCH)
		.hint(origin.to_owned())
		.room_version(room_version.to_owned())
		.attempt_limit(super::EVENT_FETCH_ATTEMPT_LIMIT)
		.fanout_for_op();

	let Ok(outcome) = self.services.fetcher.fetch(opts).await else {
		return Ok(false);
	};

	missing_events(&outcome.bytes, room_version)?
		.into_iter()
		.stream()
		.for_each_concurrent(automatic_width(), async |pdu| {
			self.land_missing_event(eval, pdu)
				.map(Result::ok)
				.await;
		})
		.await;

	Ok(true)
}

/// Decode before landing the first outlier. A non-canonical reply in a
/// strict room cannot supply part of a gap or trigger individual fetches
/// for the rest. Older rooms keep skipping undecodable entries.
fn missing_events(bytes: &[u8], version: &RoomVersionId) -> Result<Vec<CanonicalJsonObject>> {
	if bytes.len() > MISSING_BYTES {
		return Err!(BadServerResponse("Large missing-events batch"));
	}

	let raw: ArrayVec<&RawJsonValue, MISSING_LIMIT> = serde_json::from_slice(bytes)
		.map_err(|_| err!(BadServerResponse("Invalid missing-events batch")))?;
	let strict = room_version::rules(version)?
		.authorization
		.strict_canonical_json;
	let mut events = Vec::with_capacity(raw.len());
	for pdu in raw {
		match serde_json::from_str(pdu.get()) {
			| Ok(value) => events.push(value),
			| Err(_) if strict => return Err!(BadServerResponse("Non-canonical missing event")),
			| Err(_) => {},
		}
	}

	Ok(events)
}

/// Authenticate and persist one event from the missing-events batch as an
/// outlier, deriving its id from content rather than trusting a requested id.
#[implement(super::Service)]
#[tracing::instrument(name = "land", level = "trace", skip_all)]
async fn land_missing_event(
	&self,
	eval @ Eval { room_id, room_version, .. }: Eval<'_>,
	value: CanonicalJsonObject,
) -> Result {
	value
		.get("room_id")
		.and_then(CanonicalJsonValue::as_str)
		.is_some_and(|id| id == room_id.as_str())
		.then_some(())
		.ok_or_else(|| {
			err!(Request(InvalidParam("missing-events pdu is for a different room")))
		})?;

	let event_id = gen_event_id(&value, room_version)?;
	let missing = Eval {
		event_id: &event_id,
		auth_events_known: false,
		..eval
	};

	// cold arm: missing events
	Box::pin(self.handle_outlier_pdu(missing, value))
		.await
		.map(|_| ())
}

#[cfg(test)]
mod tests {
	use ruma::RoomVersionId;
	use tuwunel_core::Result;

	use super::{MISSING_BYTES, MISSING_LIMIT, missing_events};

	#[test]
	fn strict_rooms_require_a_canonical_batch_before_storing_anything() -> Result {
		for bad in ["0.25", "1.0", "1e2", "-0", "9007199254740992"] {
			let mixed = format!(r#"[{{"depth":1}},{{"content":{{"n":{bad}}}}}]"#);
			for version in [RoomVersionId::V6, RoomVersionId::V10, RoomVersionId::V12] {
				assert!(missing_events(mixed.as_bytes(), &version).is_err(), "{version}: {bad}");
			}
			let legacy = missing_events(mixed.as_bytes(), &RoomVersionId::V5)?;
			assert_eq!(legacy.len(), 1);
			assert!(legacy[0].contains_key("depth"));
		}
		Ok(())
	}

	#[test]
	fn missing_event_window_accepts_empty_and_stops_at_the_request_limit() -> Result {
		let version = &RoomVersionId::V10;
		assert!(missing_events(b"[]", version)?.is_empty());
		missing_events(b"{}", version).expect_err("missing array");
		let full = vec![serde_json::json!({"depth": 7}); MISSING_LIMIT];
		let mut bytes = serde_json::to_vec(&full)?;
		assert_eq!(missing_events(&bytes, version)?.len(), MISSING_LIMIT);
		bytes.pop();
		bytes.extend_from_slice(b",{}]");
		missing_events(&bytes, version).expect_err("too many events");
		Ok(())
	}

	#[test]
	fn missing_event_window_bounds_bytes_before_decoding() -> Result {
		let version = &RoomVersionId::V10;
		let mut bytes = b"[]".to_vec();
		bytes.resize(MISSING_BYTES, b' ');
		assert!(missing_events(&bytes, version)?.is_empty());
		bytes.push(b' ');
		missing_events(&bytes, version).expect_err("oversized window");
		Ok(())
	}
}
