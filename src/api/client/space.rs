use std::{
	collections::{BTreeMap, BTreeSet},
	convert::identity,
	str::FromStr,
};

use axum::extract::State;
use futures::{
	StreamExt, TryStreamExt,
	future::ready,
	stream::{once, unfold},
};
use http::Uri;
use ruma::{
	OwnedRoomId, OwnedServerName, RoomId, UInt, UserId,
	api::{
		client::space::{SpaceHierarchyRoomsChunk, get_hierarchy},
		federation::space::SpaceHierarchyParentSummary,
	},
};
use tuwunel_core::{
	Err, Result, debug_error, error,
	smallvec::SmallVec,
	trace,
	utils::{
		BoolExt,
		stream::{IterStream, ReadyExt, WidebandExt},
	},
};
use tuwunel_service::{
	Services,
	rooms::{
		short::ShortRoomId,
		spaces::{
			Accessibility, Identifier, PaginationToken, get_parent_children_via,
			is_summary_serializable, retain_suggested_children, summary_to_chunk,
		},
	},
};
use url::form_urlencoded;

use crate::Ruma;

type Via = SmallVec<[OwnedServerName; 1]>;

/// Inputs for [`get_client_hierarchy`], shared by the client-server
/// `/hierarchy` route and the admin room-hierarchy endpoint.
pub struct HierarchyArgs<'a> {
	/// User requesting the room hierarchy.
	pub sender_user: &'a UserId,

	/// Root room of the hierarchy traversal.
	pub room_id: &'a RoomId,

	/// Maximum number of rooms returned on the page.
	pub limit: usize,

	/// Maximum depth to traverse below the root room.
	pub max_depth: usize,

	/// Whether to include only suggested links in child state and traversal.
	pub suggested_only: bool,

	/// Short room IDs omitted from the returned page.
	pub skip_room_ids: &'a [ShortRoomId],

	/// Traverse from the server's perspective without federating and skip the
	/// per-user visibility gate, for admin callers.
	pub bypass_visibility: bool,
}

/// # `GET /_matrix/client/v1/rooms/{room_id}/hierarchy`
///
/// Paginates over the space tree in a depth-first manner to locate child rooms
/// of a given space.
pub(crate) async fn get_hierarchy_route(
	State(services): State<crate::State>,
	uri: Uri,
	body: Ruma<get_hierarchy::v1::Request>,
) -> Result<get_hierarchy::v1::Response> {
	let limit = body
		.limit
		.unwrap_or_else(|| UInt::from(10_u32))
		.min(UInt::from(100_u32));

	if u64::from(limit) == 0 {
		return Err!(Request(InvalidParam("Hierarchy limit must be positive.")));
	}

	let max_depth = body
		.max_depth
		.unwrap_or_else(|| UInt::from(3_u32))
		.min(UInt::from(10_u32));

	// Ruma's compat-empty-string-null maps an explicit `from=` to None.
	// Only an omitted cursor should start a fresh traversal.
	if body.from.is_none()
		&& let Some(query) = uri.query()
		&& form_urlencoded::parse(query.as_bytes()).any(|(key, _)| key == "from")
	{
		return Err!(Request(InvalidParam("Hierarchy pagination token cannot be empty.")));
	}

	let key = body
		.from
		.as_deref()
		.map(PaginationToken::from_str)
		.transpose()?;

	// Page size may change, but the tree being traversed must stay the same.
	if let Some(ref token) = key
		&& (token.suggested_only != body.suggested_only || token.max_depth != max_depth)
	{
		return Err!(Request(InvalidParam(
			"suggested_only and max_depth cannot change on paginated requests"
		)));
	}

	get_client_hierarchy(&services, HierarchyArgs {
		sender_user: body.sender_user(),
		room_id: &body.room_id,
		limit: limit.try_into().unwrap_or(10),
		max_depth: max_depth.try_into().unwrap_or(usize::MAX),
		suggested_only: body.suggested_only,
		skip_room_ids: key
			.as_ref()
			.map(|t| t.short_room_ids.as_slice())
			.unwrap_or_default(),
		bypass_visibility: false,
	})
	.await
}

/// Traverses a room hierarchy with the supplied visibility policy.
///
/// Administrator visibility bypass uses the server's perspective without federating.
pub async fn get_client_hierarchy(
	services: &Services,
	args: HierarchyArgs<'_>,
) -> Result<get_hierarchy::v1::Response> {
	let HierarchyArgs {
		sender_user,
		room_id,
		limit,
		max_depth,
		suggested_only,
		skip_room_ids,
		bypass_visibility,
	} = args;

	// Admin callers traverse from the server's perspective and never federate,
	// so remote children surface as holes and the visibility gate is skipped.
	let sender = match bypass_visibility {
		| true => Identifier::ServerName(services.globals.server_name()),
		| false => Identifier::UserId(sender_user),
	};

	// A v12 room id carries no server name, so fall back to any via recorded from
	// an invite rather than declining to federate at all.
	let root_via: Via = match room_id.server_name() {
		| _ if bypass_visibility => Via::new(),
		| Some(server) => [server.to_owned()].into(),
		| None =>
			services
				.state_cache
				.servers_invite_via(room_id)
				.collect()
				.await,
	};

	// Fetch the root room up front so we can return precise errors for
	// inaccessibility rather than silently dropping it.
	let mut root_summary = match services
		.spaces
		.get_summary_and_children(room_id, &sender, &root_via)
		.await
	{
		| Err(e) => {
			debug_error!(?room_id, "space hierarchy root: {e}");
			return Err(e);
		},
		| Ok(Accessibility::Inaccessible) => {
			return Err!(Request(Forbidden(debug_error!("The requested room is inaccessible."))));
		},
		| Ok(Accessibility::Accessible(s)) => s,
	};

	// The root was fetched above and is the first room in the response.
	let visited = BTreeMap::from([(room_id.to_owned(), 0)]);
	let mut pending = Vec::new();
	prepare_children(&mut pending, &mut root_summary, 0, &visited, &args);

	// Short IDs of rooms already returned on previous pages; skip them in output
	// but still traverse their children to preserve depth-first order.
	let skip_ids: BTreeSet<ShortRoomId> = skip_room_ids.iter().copied().collect();

	// Stream all accessible rooms in depth-first order: root first, then
	// descendants discovered by unfolding the stack.
	let rooms = once(ready(Some(root_summary)))
		.chain(unfold((pending, visited), async |(mut pending, mut visited)| {
			let (current_room, via, depth) = pending.pop()?;

			// A shorter path can reach descendants the depth limit cut off earlier.
			if visited
				.get(&current_room)
				.is_some_and(|&seen| seen <= depth)
			{
				return Some((None, (pending, visited)));
			}

			match services
				.spaces
				.get_summary_and_children(&current_room, &sender, &via)
				.await
			{
				| Err(e) if !e.is_not_found() => {
					error!(?current_room, ?depth, "space child error: {e}");

					Some((None, (pending, visited)))
				},
				| Err(_) | Ok(Accessibility::Inaccessible) => {
					trace!(?current_room, ?depth, "child inaccessible or not found");

					Some((None, (pending, visited)))
				},
				| Ok(Accessibility::Accessible(mut s)) => {
					// An unbounded admin walk can expand each room fully on its first visit.
					let visit_depth = if max_depth == usize::MAX { 0 } else { depth };
					let first_visit = visited
						.insert(current_room, visit_depth)
						.is_none();

					prepare_children(&mut pending, &mut s, depth, &visited, &args);

					Some((first_visit.then_some(s), (pending, visited)))
				},
			}
		}))
		.ready_filter_map(identity)
		.wide_filter_map(async |summary| {
			skip_ids
				.is_empty()
				.is_false()
				.then_async(async || {
					services
						.short
						.get_shortroomid(&summary.summary.room_id)
						.await
						.ok()
						.filter(|shortid| skip_ids.contains(shortid))
				})
				.await
				.flatten()
				.is_none()
				.then_some(summary)
				.filter(is_summary_serializable)
				.map(summary_to_chunk)
		})
		.take(limit)
		.collect::<Vec<_>>()
		.await;

	// If we filled the page, produce a continuation token encoding every room
	// emitted so far (previous pages + this page). The next request skips all
	// of them and resumes from the next position in the traversal order.
	let next_batch = (limit > 0 && rooms.len() >= limit)
		.then_async(async || -> Result<Option<PaginationToken>> {
			let next_skip = emitted_short_room_ids(services, skip_room_ids, &rooms).await?;

			// Backstop against pagination loops: only return a token if the skip
			// set strictly grew. With every emitted room's short ID created this
			// should always hold when `rooms.len() >= limit`, but checking is cheap.
			let grew = next_skip.len() > skip_room_ids.len();
			let token = grew.then_some(PaginationToken {
				suggested_only,
				short_room_ids: next_skip,
				limit: limit.try_into().unwrap_or_default(),
				max_depth: max_depth.try_into().unwrap_or_default(),
			});

			Ok(token)
		})
		.await
		.transpose()?
		.flatten()
		.as_ref()
		.map(ToString::to_string);

	Ok(get_hierarchy::v1::Response { rooms, next_batch })
}

fn prepare_children(
	pending: &mut Vec<(OwnedRoomId, Via, usize)>,
	parent: &mut SpaceHierarchyParentSummary,
	depth: usize,
	visited: &BTreeMap<OwnedRoomId, usize>,
	args: &HierarchyArgs<'_>,
) {
	// Even a room at max_depth carries child state in the response.
	if args.suggested_only {
		retain_suggested_children(parent);
	}

	if depth >= args.max_depth {
		return;
	}

	let child_depth = depth.saturating_add(1);
	// Popping the stack must yield children in the order supplied by the summary.
	for (child, via) in get_parent_children_via(parent).rev() {
		if visited
			.get(&child)
			.is_none_or(|&seen| child_depth < seen)
		{
			let via = if args.bypass_visibility {
				Via::new()
			} else {
				via.collect()
			};
			pending.push((child, via, child_depth));
		}
	}
}

/// Returns the short IDs of every room emitted so far, the earlier pages' skip
/// set followed by this page's rooms.
///
/// Each room's short ID is created when missing: a room in a remote hierarchy
/// this server never touched has none yet, and dropping it from the skip set
/// would make the next page emit the same rooms under the same token forever.
async fn emitted_short_room_ids(
	services: &Services,
	skip_room_ids: &[ShortRoomId],
	rooms: &[SpaceHierarchyRoomsChunk],
) -> Result<Vec<ShortRoomId>> {
	skip_room_ids
		.iter()
		.copied()
		.map(Ok)
		.stream()
		.chain(rooms.iter().stream().then(async |chunk| {
			services
				.short
				.get_or_create_shortroomid(&chunk.summary.room_id)
				.await
		}))
		.try_collect()
		.await
}
