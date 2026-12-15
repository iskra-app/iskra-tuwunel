//! Membership changes for live sync and device list recovery.

use std::collections::HashSet;

use futures::StreamExt;
use ruma::{
	OwnedRoomId, OwnedUserId, RoomId, UserId,
	events::{StateEventType, room::member::MembershipState},
};
use tuwunel_core::{
	implement,
	utils::{IterStream, ReadyExt, stream::BroadbandExt},
};
use tuwunel_matrix::{Event, pdu::PduCount};

use crate::rooms::short::ShortStateHash;

/// A client leaving a room stops seeing changes from all of its former
/// peers. Consult the state at the client's position, never a later roster.
#[implement(super::Service)]
pub async fn departed_room_devices(
	&self,
	user: &UserId,
	room: &RoomId,
	from: u64,
	to: u64,
) -> Option<HashSet<OwnedUserId>> {
	if from == 0 || from >= to {
		return None;
	}

	let count = self
		.services
		.state_cache
		.get_left_count(room, user)
		.await
		.ok()?;
	if count <= from || count > to {
		return None;
	}

	let before = self.tracked_room_at(user, room, from).await?;
	Some(
		self.previous_device_users(user, room, before, None)
			.await,
	)
}

/// A leave or ban in a joined room can also replace a pending invitation.
/// Only a peer joined at the previous position was being tracked.
#[implement(super::Service)]
pub async fn tracked_departures(
	&self,
	user: &UserId,
	room: &RoomId,
	from: u64,
	candidates: HashSet<OwnedUserId>,
) -> HashSet<OwnedUserId> {
	if candidates.is_empty() || from == 0 {
		return HashSet::new();
	}

	let Some(before) = self.tracked_room_at(user, room, from).await else {
		return HashSet::new();
	};

	candidates
		.into_iter()
		.filter(|id| id != user)
		.stream()
		.broad_filter_map(async |id: OwnedUserId| {
			self.services
				.state_accessor
				.user_was_joined(before, &id)
				.await
				.then_some(id)
		})
		.collect()
		.await
}

#[implement(super::Service)]
async fn tracked_room_at(
	&self,
	user: &UserId,
	room: &RoomId,
	from: u64,
) -> Option<ShortStateHash> {
	if self.services.metadata.is_disabled(room).await
		|| self.services.metadata.is_banned(room).await
	{
		return None;
	}

	let before = self
		.services
		.timeline
		.shortstatehash_after(room, PduCount::Normal(from))
		.await
		.ok()?;
	self.encrypted_member_at(user, room, before)
		.await
		.then_some(before)
}

/// Users who shared an encrypted room at `from` and no longer share one at
/// `to`. A later request for an older interval must use that interval's end
/// even if both users have since left a second shared room.
#[implement(super::Service)]
pub async fn device_list_departures(
	&self,
	user: &UserId,
	from: u64,
	to: u64,
) -> HashSet<OwnedUserId> {
	if from == 0 || from >= to {
		return HashSet::new();
	}

	let cache = &self.services.state_cache;
	let rooms = cache
		.rooms_joined(user)
		.map(|id| (id.to_owned(), true))
		.chain(
			cache
				.rooms_left(user)
				.map(|id| (id.to_owned(), false)),
		);

	let (candidates, retained) = rooms
		.broad_filter_map(async |(room, joined)| {
			let departed = if joined {
				false
			} else {
				let count = cache.get_left_count(&room, user).await.ok()?;
				if count <= from {
					return None;
				}

				count <= to
			};

			if self.services.metadata.is_disabled(&room).await
				|| self.services.metadata.is_banned(&room).await
			{
				return None;
			}

			let timeline = &self.services.timeline;
			let before = timeline
				.shortstatehash_after(&room, PduCount::Normal(from))
				.await
				.ok();
			let after = if departed {
				None
			} else {
				let hash = timeline
					.shortstatehash_after(&room, PduCount::Normal(to))
					.await
					.ok()?;
				self.encrypted_member_at(user, &room, hash)
					.await
					.then_some(hash)
			};

			let candidates = if let Some(before) = before
				&& Some(before) != after
				&& self
					.encrypted_member_at(user, &room, before)
					.await
			{
				self.previous_device_users(user, &room, before, after)
					.await
			} else {
				HashSet::new()
			};

			Some((candidates, after.map(|hash| (room, hash))))
		})
		.ready_fold(
			(HashSet::new(), Vec::new()),
			|(mut all, mut retained), (candidates, after)| {
				all.extend(candidates);
				retained.extend(after);
				(all, retained)
			},
		)
		.await;

	if candidates.is_empty() || retained.is_empty() {
		return candidates;
	}

	self.exclude_shared(candidates, retained).await
}

/// A profile change also replaces a join. For rooms still at the requested
/// state, intersect the indexed memberships rather than reading a PDU per
/// candidate per room. Only rooms that moved past `to` need historical reads.
#[implement(super::Service)]
async fn exclude_shared(
	&self,
	candidates: HashSet<OwnedUserId>,
	retained: Vec<(OwnedRoomId, ShortStateHash)>,
) -> HashSet<OwnedUserId> {
	let mut current = HashSet::new();
	let mut historical = Vec::new();
	for (room, hash) in retained {
		if self
			.services
			.state
			.get_room_shortstatehash(&room)
			.await
			.is_ok_and(|now| now == hash)
		{
			current.insert(room);
		} else {
			historical.push(hash);
		}
	}

	candidates
		.into_iter()
		.stream()
		.broad_filter_map(async |id: OwnedUserId| {
			if !current.is_empty()
				&& self
					.services
					.state_cache
					.rooms_joined(&id)
					.ready_any(|room| current.contains(room))
					.await
			{
				return None;
			}

			for &hash in &historical {
				if self
					.services
					.state_accessor
					.user_was_joined(hash, &id)
					.await
				{
					return None;
				}
			}

			Some(id)
		})
		.collect()
		.await
}

/// Scope the snapshot to an encrypted room the requester actually belonged to.
/// A rejected invitation or an old leave record alone grants no member list.
#[implement(super::Service)]
async fn encrypted_member_at(&self, user: &UserId, room: &RoomId, hash: ShortStateHash) -> bool {
	let state = &self.services.state_accessor;
	state
		.state_get(hash, &StateEventType::RoomEncryption, "")
		.await
		.is_ok_and(|event| event.room_id() == room)
		&& state
			.state_get(hash, &StateEventType::RoomMember, user.as_str())
			.await
			.is_ok_and(|event| {
				event.room_id() == room
					&& event.membership_for(user) == Some(MembershipState::Join)
			})
}

/// A departure by the requester affects everyone they shared the room with.
/// In a retained room only replaced or removed joins can affect tracking.
#[implement(super::Service)]
async fn previous_device_users(
	&self,
	user: &UserId,
	room: &RoomId,
	before: ShortStateHash,
	after: Option<ShortStateHash>,
) -> HashSet<OwnedUserId> {
	let state = &self.services.state_accessor;
	if let Some(after) = after {
		return state
			.state_removed((before, after))
			.broad_filter_map(async |(_, event)| {
				let pdu = self
					.services
					.timeline
					.get_pdu_from_shorteventid(event)
					.await
					.ok()?;
				other_member(&pdu, user, room)
			})
			.collect()
			.await;
	}

	state
		.state_type_pdus(before, &StateEventType::RoomMember)
		.ready_filter_map(|event| other_member(&event, user, room))
		.collect()
		.await
}

fn other_member(event: &impl Event, user: &UserId, room: &RoomId) -> Option<OwnedUserId> {
	let id = <&UserId>::try_from(event.state_key()?).ok()?;
	(event.room_id() == room
		&& id != user
		&& event.membership_for(id) == Some(MembershipState::Join))
	.then(|| id.to_owned())
}
