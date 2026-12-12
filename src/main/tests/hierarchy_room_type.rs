#![cfg(test)]

use serde_json::json;
use tuwunel_core::Result;

use self::{
	client::{Client, accepted, register},
	fixture::boot,
};

mod client;
mod fixture;
mod sliding_sync;

#[path = "client/get.rs"]
mod get;
#[path = "client/put.rs"]
mod put;

#[test]
fn only_spaces_have_children_in_the_hierarchy() -> Result {
	boot("hierarchy-room-type", [], async |services, base| {
		let token = "hierarchy-room-type-test-user-token";
		register(services, "explorer", token).await?;
		let client = Client { services, base, token };
		let space = client
			.create_room(&json!({"creation_content": {"type": "m.space"}}))
			.await?;
		let child = client.create_room(&json!({})).await?;
		let link = json!({"via": [services.globals.server_name()]});
		let mut parents = Vec::new();

		for create in [json!({}), json!({"creation_content": {"type": "org.example.other"}})] {
			let parent = client.create_room(&create).await?;
			let state = format!("rooms/{parent}/state/m.space.child/{child}");
			client.put(&state, &link).await?;
			assert_eq!(client.get(&state).await?, link);

			client
				.put(&format!("rooms/{space}/state/m.space.child/{parent}"), &link)
				.await?;
			let url = client.client_url("v1/", &format!("rooms/{parent}/hierarchy"));
			let hierarchy = accepted(client.get_url(&url).await?).await?;
			let rooms = hierarchy["rooms"].as_array().unwrap();
			assert_eq!(rooms.len(), 1);
			assert_eq!(rooms[0]["room_id"], parent.as_str());
			assert_eq!(rooms[0]["children_state"], json!([]));
			parents.push(parent);
		}

		let url = client.client_url("v1/", &format!("rooms/{space}/hierarchy"));
		let hierarchy = accepted(client.get_url(&url).await?).await?;
		let rooms = hierarchy["rooms"].as_array().unwrap();
		assert_eq!(rooms.len(), 3);
		assert_eq!(
			rooms[0]["children_state"]
				.as_array()
				.unwrap()
				.len(),
			2
		);
		for parent in &parents {
			assert!(
				rooms[1..]
					.iter()
					.any(|room| room["room_id"] == parent.as_str()
						&& room["children_state"] == json!([]))
			);
		}

		let lists = json!({"lists": {
			"space": {"ranges": [[0, 9]], "timeline_limit": 0, "filters": {"spaces": [space]}},
			"non_spaces": {"ranges": [[0, 9]], "timeline_limit": 0, "filters": {"spaces": parents}},
		}});
		let sync = client.sliding_sync(None, 0, &lists).await?;
		assert_eq!(sync["lists"]["space"]["count"], 2);
		assert_eq!(sync["lists"]["non_spaces"]["count"], 0);
		Ok(())
	})
}
