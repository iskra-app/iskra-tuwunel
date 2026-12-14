use std::{
	fmt::{Display, Formatter},
	str::FromStr,
};

use ruma::UInt;
use tuwunel_core::{Error, Result, err, itertools::Itertools};

use crate::rooms::short::ShortRoomId;

#[derive(Debug, Eq, PartialEq)]
pub struct PaginationToken {
	/// Rooms already returned on earlier pages, including the root.
	pub short_room_ids: Vec<ShortRoomId>,
	pub limit: UInt,
	pub max_depth: UInt,
	pub suggested_only: bool,
}

impl FromStr for PaginationToken {
	type Err = Error;

	fn from_str(value: &str) -> Result<Self> {
		let parse = || {
			let (rooms, limit, max_depth, suggested_only) = value.split('_').collect_tuple()?;
			let limit = UInt::from_str(limit).ok()?;
			if u64::from(limit) == 0 {
				return None;
			}

			Some(Self {
				// Dropping a malformed ID would silently repeat rooms on later pages.
				short_room_ids: rooms
					.split(',')
					.map(ShortRoomId::from_str)
					.try_collect()
					.ok()?,
				limit,
				max_depth: max_depth.parse().ok()?,
				suggested_only: suggested_only.parse().ok()?,
			})
		};

		parse().ok_or_else(|| err!(Request(InvalidParam("Invalid hierarchy pagination token."))))
	}
}

impl Display for PaginationToken {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		let short_room_ids = self
			.short_room_ids
			.iter()
			.map(ToString::to_string)
			.collect::<Vec<_>>()
			.join(",");

		write!(f, "{short_room_ids}_{}_{}_{}", self.limit, self.max_depth, self.suggested_only)
	}
}
