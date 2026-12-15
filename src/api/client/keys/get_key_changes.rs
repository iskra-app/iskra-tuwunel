use std::collections::HashSet;

use axum::extract::State;
use futures::{StreamExt, future::join, stream};
use itertools::Itertools;
use ruma::{OwnedRoomId, api::client::keys::get_key_changes};
use tuwunel_core::{
	Result, at, err,
	utils::{IterStream, stream::BroadbandExt},
};

use crate::Ruma;

/// # `GET /_matrix/client/r0/keys/changes`
///
/// Reports device changes and users no longer sharing an encrypted room
/// between two sync positions.
pub(crate) async fn get_key_changes_route(
	State(services): State<crate::State>,
	body: Ruma<get_key_changes::v3::Request>,
) -> Result<get_key_changes::v3::Response> {
	let sender_user = body.sender_user();

	let from = body
		.from
		.parse()
		.map_err(|_| err!(Request(InvalidParam("Invalid `from`."))))?;

	let to = body
		.to
		.parse()
		.map_err(|_| err!(Request(InvalidParam("Invalid `to`."))))?;

	if from >= to {
		return Ok(get_key_changes::v3::Response::new(Vec::new(), Vec::new()));
	}

	let user_changes = services
		.users
		.keys_changed(sender_user, from, Some(to))
		.map(ToOwned::to_owned);

	let room_changes = services
		.state_cache
		.rooms_joined(sender_user)
		.map(ToOwned::to_owned)
		.broad_then(async |room_id: OwnedRoomId| {
			services
				.users
				.room_keys_changed(&room_id, from, Some(to))
				.map(at!(0))
				.map(ToOwned::to_owned)
				.collect::<HashSet<_>>()
				.await
		})
		.flat_map(stream::iter);

	let (changed, left) = join(
		user_changes
			.chain(room_changes)
			.collect::<HashSet<_>>(),
		services
			.users
			.device_list_departures(sender_user, from, to),
	)
	.await;

	// A room's change stream can reach back before the caller joined.
	// Check current sharing once per distinct user, keeping own updates.
	let changed = changed
		.into_iter()
		.filter(|user_id| !left.contains(user_id))
		.stream()
		.broad_filter_map(async |user_id| {
			(user_id == sender_user
				|| services
					.state_cache
					.user_sees_user(sender_user, &user_id)
					.await)
				.then_some(user_id)
		})
		.collect::<Vec<_>>()
		.await
		.into_iter()
		.sorted_unstable()
		.collect();

	Ok(get_key_changes::v3::Response {
		left: left.into_iter().sorted_unstable().collect(),
		changed,
	})
}
