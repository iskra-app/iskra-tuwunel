use std::sync::Arc;

use futures::StreamExt;
use ruma::{
	device_id, event_id,
	events::{
		StateEventType,
		room::member::MembershipState::{Invite, Join, Leave},
	},
	room_id, user_id,
};
use serde_json::json;
use tuwunel_core::{Result, config::Figment};

use crate::{
	test_utils::{
		create_devices, fixture, pdu_json, save_room_state, set_membership, store_outlier,
		with_state_key,
	},
	users::DeviceListChange,
};

#[tokio::test]
async fn the_earliest_shared_join_announces_one_existing_device() -> Result {
	let Some(fixture) = fixture(Figment::new()).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let users = &services.users;
	let local = user_id!("@local:localhost");
	let one = user_id!("@one:a.test");
	let two = user_id!("@two:b.test");
	let first = room_id!("!first:a.test");
	let later = room_id!("!later:a.test");
	let mixed = room_id!("!mixed:b.test");

	create_devices(users, local, &[device_id!("D1"), device_id!("D2")]).await?;
	let start = users.get_devicelist_version(local).await?;

	set_membership(services, first, one, Join).await?;
	set_membership(services, first, local, Invite).await?;
	assert!(
		users
			.notify_device_join(local, first)
			.await
			.is_none()
	);
	assert_eq!(users.get_devicelist_version(local).await?, start);

	// Both joins have committed by the time the earlier notification runs.
	set_membership(services, first, local, Join).await?;
	set_membership(services, later, one, Join).await?;
	set_membership(services, later, local, Join).await?;
	assert!(
		users
			.notify_device_join(local, later)
			.await
			.is_none()
	);
	assert_eq!(users.get_devicelist_version(local).await?, start);
	let published = users.notify_device_join(local, first).await;
	assert_eq!(users.get_devicelist_version(local).await?, start + 1);

	let counts: Vec<_> = users
		.room_keys_changed(first, 0, None)
		.map(|(_, count)| count)
		.collect()
		.await;
	assert_eq!(counts.len(), 1);
	assert_eq!(counts.first().copied(), published);
	let record = users.device_list_change(counts[0]).await?;
	assert_eq!(record.stream_id, start + 1);
	assert!(matches!(record.change, DeviceListChange::Device(id)
		if id == device_id!("D1") || id == device_id!("D2")));

	set_membership(services, mixed, one, Join).await?;
	set_membership(services, mixed, two, Join).await?;
	set_membership(services, mixed, local, Join).await?;
	assert!(
		users
			.notify_device_join(local, mixed)
			.await
			.is_some()
	);
	assert_eq!(users.get_devicelist_version(local).await?, start + 2);

	set_membership(services, mixed, local, Leave).await?;
	assert!(
		users
			.notify_device_join(local, mixed)
			.await
			.is_none()
	);
	assert_eq!(users.get_devicelist_version(local).await?, start + 2);

	Ok(())
}

#[tokio::test]
async fn plaintext_rooms_do_not_subscribe_a_peer_in_encrypted_only_mode() -> Result {
	let config =
		Figment::new().merge(("encryption.device_key_update_encrypted_rooms_only", true));
	let Some(fixture) = fixture(config).await? else {
		return Ok(());
	};

	let services = &fixture.services;
	let users = &services.users;
	let user = user_id!("@local:localhost");
	let peer = user_id!("@peer:remote.test");
	let plain = room_id!("!plain:remote.test");
	let encrypted = room_id!("!encrypted:remote.test");
	create_devices(users, user, &[device_id!("D")]).await?;
	let start = users.get_devicelist_version(user).await?;

	let id = event_id!("$encrypted:remote.test");
	let kind = StateEventType::RoomEncryption;
	let content = json!({"algorithm": "m.megolm.v1.aes-sha2"});
	let pdu = with_state_key(pdu_json(id, encrypted, peer, &kind, &content), "");
	let entry = store_outlier(services, &kind, "", id, pdu).await?;
	save_room_state(services, encrypted, Arc::new([entry].into())).await?;
	assert!(
		services
			.state_accessor
			.is_encrypted_room(encrypted)
			.await
	);

	for room in [plain, encrypted] {
		set_membership(services, room, peer, Join).await?;
		set_membership(services, room, user, Join).await?;
		assert_eq!(
			users
				.notify_device_join(user, room)
				.await
				.is_some(),
			room == encrypted
		);
	}

	assert_eq!(users.get_devicelist_version(user).await?, start + 1);
	assert_eq!(
		users
			.room_keys_changed(plain, 0, None)
			.count()
			.await,
		0
	);
	assert_eq!(
		users
			.room_keys_changed(encrypted, 0, None)
			.count()
			.await,
		1
	);

	Ok(())
}
