#![cfg(test)]

use serde_json::{Value, json};
use tuwunel_core::{Result, err};
use tuwunel_service::Services;

use self::{
	client::{Client, field, register},
	fixture::boot,
};

mod client;
mod fixture;

#[path = "client/put.rs"]
mod put;

#[test]
fn nested_spaces_are_visited_depth_first_across_pages() -> Result {
	boot("hierarchy-depth-first", [], exercise)
}

async fn exercise(services: &Services, base: &str) -> Result {
	let token = "hierarchy-depth-first-user-token";
	register(services, "explorer", token).await?;
	let client = Client { services, base, token };
	let space = json!({"creation_content": {"type": "m.space"}});
	let root = client.create_room(&space).await?;
	let left = client.create_room(&space).await?;
	let right = client.create_room(&space).await?;
	let left_leaf = client.create_room(&json!({})).await?;
	let right_leaf = client.create_room(&json!({})).await?;

	for (parent, child, suggested) in [
		(&root, &left, true),
		(&root, &right, true),
		(&left, &left_leaf, true),
		(&right, &right_leaf, true),
		(&left, &right, false),
		(&right, &left, false),
	] {
		let path = format!("rooms/{parent}/state/m.space.child/{child}");
		let link = json!({"via": [services.globals.server_name()], "suggested": suggested});
		client.put(&path, &link).await?;
	}

	let url = client.client_url("v1/", &format!("rooms/{root}/hierarchy"));
	let tree = format!("{url}?suggested_only=true");
	let (all, _) = page(&client, &tree, 10, None).await?;
	// Both siblings have a child, so either sibling order distinguishes DFS from BFS.
	let expected = if all.get(1).map(String::as_str) == Some(left.as_str()) {
		[&root, &left, &left_leaf, &right, &right_leaf]
	} else {
		[&root, &right, &right_leaf, &left, &left_leaf]
	};
	assert_eq!(all, expected.map(|room| room.as_str()));

	let (first, next) = page(&client, &tree, 2, None).await?;
	assert_eq!(first, all[..2]);
	let second_token = next.ok_or_else(|| err!("missing second hierarchy page"))?;
	let (second, next) = page(&client, &tree, 2, Some(&second_token)).await?;
	assert_eq!(second, all[2..4]);
	let third_token = next.ok_or_else(|| err!("missing third hierarchy page"))?;
	let (third, next) = page(&client, &tree, 2, Some(&third_token)).await?;
	assert_eq!(third, all[4..]);
	assert!(next.is_none());

	// Whichever sibling we visit first reaches the other at the depth limit.
	// The shorter, direct link must still expose the second sibling's child.
	let (mut bounded, _) = page(&client, &format!("{url}?max_depth=2"), 10, None).await?;
	let mut expected = all;
	bounded.sort_unstable();
	expected.sort_unstable();
	assert_eq!(bounded, expected);
	Ok(())
}

async fn page(
	client: &Client<'_>,
	url: &str,
	limit: u32,
	from: Option<&str>,
) -> Result<(Vec<String>, Option<String>)> {
	let response: Value = client
		.services
		.client
		.clients
		.default
		.get(url)
		.bearer_auth(client.token)
		.query(&[("limit", limit)])
		.query(&[("from", from)])
		.send()
		.await?
		.error_for_status()?
		.json()
		.await?;
	let rooms = response["rooms"]
		.as_array()
		.ok_or_else(|| err!("missing rooms"))?;
	let ids = rooms
		.iter()
		.map(|room| field(room, "room_id").map(str::to_owned))
		.collect::<Result<_>>()?;
	Ok((ids, response["next_batch"].as_str().map(str::to_owned)))
}
