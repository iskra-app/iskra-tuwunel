#![cfg(test)]

use reqwest::{RequestBuilder, StatusCode};
use serde_json::{Value, json};
use tuwunel_core::{
	Result, err, ruma::api::federation::space::get_hierarchy::v1::Request as HierarchyRequest,
};
use tuwunel_service::Services;

use self::{
	client::{Client, accepted, field, register},
	fixture::boot,
};

mod client;
#[expect(dead_code)] // Only signed hierarchy requests use the federation fixture.
mod federation;
mod fixture;

#[path = "client/put.rs"]
mod put;

const OPTIONS: [&str; 1] = ["logging.global_default=false"];

#[test]
fn nested_spaces_are_visited_depth_first_across_pages() -> Result {
	boot("hierarchy-depth-first", OPTIONS, exercise)
}

#[test]
fn hierarchy_rejects_invalid_pagination_parameters() -> Result {
	boot("hierarchy-pagination", OPTIONS, async |services, base| {
		let token = "hierarchy-pagination-explorer-token";
		register(services, "explorer", token).await?;
		let client = Client { services, base, token };
		let root = client
			.create_room(&json!({"creation_content": {"type": "m.space"}}))
			.await?;
		let child = client.create_room(&json!({})).await?;
		let link = json!({"via": [services.globals.server_name()]});
		client
			.put(&format!("rooms/{root}/state/m.space.child/{child}"), &link)
			.await?;

		let url = client.client_url("v1/", &format!("rooms/{root}/hierarchy"));
		let (first, next) = page(&client, &url, 1, None).await?;
		assert_eq!(first, [root.as_str()]);
		let next = next.ok_or_else(|| err!("missing hierarchy continuation"))?;
		let mixed = format!("bad,{next}");
		for (query, limit, from) in [
			("", 1, Some("bad")),
			("", 1, Some("")),
			("?fr%6Fm=", 1, None),
			("", 1, Some(mixed.as_str())),
			("", 1, Some("_1_3_false")),
			("", 0, None),
			("?suggested_only=true", 1, Some(next.as_str())),
			("?max_depth=1", 1, Some(next.as_str())),
		] {
			let response = request(&client, &format!("{url}{query}"), limit, from)
				.send()
				.await?;
			assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query} {limit} {from:?}");
			let body: Value = response.json().await?;
			assert_eq!(body["errcode"], "M_INVALID_PARAM");
		}

		// A continuation may change the page size.
		let (second, end) = page(&client, &url, 2, Some(&next)).await?;
		assert_eq!(second, [child.as_str()]);
		assert!(end.is_none());
		Ok(())
	})
}

#[test]
fn federation_filters_child_state_and_room_lists_together() -> Result {
	boot("hierarchy-suggested", OPTIONS, async |services, base| {
		let token = "hierarchy-federation-explorer-token";
		register(services, "explorer", token).await?;
		let client = Client { services, base, token };
		let space = json!({"preset": "public_chat", "creation_content": {"type": "m.space"}});
		let root = client.create_room(&space).await?;
		let public = json!({"preset": "public_chat"});
		let suggested = client.create_room(&public).await?;
		let ordinary = client.create_room(&public).await?;
		let private = client.create_room(&json!({})).await?;
		let via = services.globals.server_name();
		for (child, link) in [
			(&suggested, json!({"via": [via], "suggested": true})),
			(&ordinary, json!({"via": [via], "suggested": false})),
			(&private, json!({"via": [via]})),
		] {
			client
				.put(&format!("rooms/{root}/state/m.space.child/{child}"), &link)
				.await?;
		}

		for suggested_only in [true, false] {
			let request = HierarchyRequest { room_id: root.clone(), suggested_only };
			let (status, body) = federation::send(services, base, request).await?;
			assert_eq!(status, 200);
			let response: Value = serde_json::from_str(&body)?;
			let state = response["room"]["children_state"]
				.as_array()
				.ok_or_else(|| err!("missing federated child state"))?;
			let children = response["children"]
				.as_array()
				.ok_or_else(|| err!("missing federated children"))?;
			if suggested_only {
				assert_eq!(state.len(), 1);
				assert_eq!(state[0]["state_key"], suggested.as_str());
				assert_eq!(children.len(), 1);
				assert_eq!(children[0]["room_id"], suggested.as_str());
				assert_eq!(response["inaccessible_children"], json!([]));
			} else {
				assert_eq!(state.len(), 3);
				assert_eq!(children.len(), 2);
				assert_eq!(response["inaccessible_children"], json!([private]));
			}
		}
		Ok(())
	})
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

	// Child state is still returned at the depth limit. Filtering a cached
	// summary must leave both links available to the next unrestricted read.
	let nested = hierarchy(&client, &format!("{tree}&max_depth=1"), 10, None).await?;
	for (parent, leaf) in [(&left, &left_leaf), (&right, &right_leaf)] {
		let room = nested["rooms"]
			.as_array()
			.and_then(|rooms| {
				rooms
					.iter()
					.find(|room| room["room_id"] == parent.as_str())
			})
			.ok_or_else(|| err!("missing nested space"))?;
		let children = room["children_state"]
			.as_array()
			.ok_or_else(|| err!("missing child state"))?;
		assert_eq!(children.len(), 1);
		assert_eq!(children[0]["state_key"], leaf.as_str());
	}

	let branch = client.client_url("v1/", &format!("rooms/{left}/hierarchy"));
	for suggested in [true, false, true] {
		let url = format!("{branch}?max_depth=0&suggested_only={suggested}");
		let response = hierarchy(&client, &url, 10, None).await?;
		let children = response["rooms"][0]["children_state"]
			.as_array()
			.ok_or_else(|| err!("missing root child state"))?;
		assert_eq!(children.len(), if suggested { 1 } else { 2 });
		assert!(
			children
				.iter()
				.any(|child| child["state_key"] == left_leaf.as_str())
		);
		assert_eq!(
			children
				.iter()
				.any(|child| child["state_key"] == right.as_str()),
			!suggested
		);
	}
	Ok(())
}

fn request(client: &Client<'_>, url: &str, limit: u32, from: Option<&str>) -> RequestBuilder {
	client
		.services
		.client
		.clients
		.default
		.get(url)
		.bearer_auth(client.token)
		.query(&[("limit", limit)])
		.query(&[("from", from)])
}

async fn hierarchy(
	client: &Client<'_>,
	url: &str,
	limit: u32,
	from: Option<&str>,
) -> Result<Value> {
	accepted(request(client, url, limit, from).send().await?).await
}

async fn page(
	client: &Client<'_>,
	url: &str,
	limit: u32,
	from: Option<&str>,
) -> Result<(Vec<String>, Option<String>)> {
	let response = hierarchy(client, url, limit, from).await?;
	let rooms = response["rooms"]
		.as_array()
		.ok_or_else(|| err!("missing rooms"))?;
	let ids = rooms
		.iter()
		.map(|room| field(room, "room_id").map(str::to_owned))
		.collect::<Result<_>>()?;
	Ok((ids, response["next_batch"].as_str().map(str::to_owned)))
}
