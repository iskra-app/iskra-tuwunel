#![cfg(test)]
#![cfg(target_os = "macos")]

//! Cross-process Matrix Rust SDK check. See tests/sdk-swift/run.sh.
//! The driver connects to the disposable HTTP fixture on loopback.

use std::{
	env::{temp_dir, var_os},
	fs::{DirBuilder, remove_dir_all},
	io::Error,
	os::unix::fs::DirBuilderExt,
	path::{Path, PathBuf},
	process::Stdio,
	time::Duration,
};

use tokio::{io::AsyncWriteExt, process::Command, time::timeout};
use tuwunel_core::{Result, ruma::UserId, utils::random_string};
use tuwunel_service::{Services, users::Register};

#[expect(
	dead_code,
	reason = "The fixture uses only the listener readiness check."
)]
mod client;
mod fixture;

#[test]
#[ignore = "requires the Matrix Rust SDK Swift bindings and tests/sdk-swift/run.sh"]
fn encrypted_messages_survive_a_cold_start() -> Result {
	fixture::boot("sdk-swift", ["database.pool.max_workers=16", "logging.enable=false"], exercise)
}

async fn exercise(services: &Services, base: &str) -> Result {
	let driver = var_os("ISKRA_SWIFT_SDK_TEST")
		.map(PathBuf::from)
		.ok_or_else(|| Error::other("Build the driver with tests/sdk-swift/run.sh"))?
		.canonicalize()?;
	let port = base
		.strip_prefix("http://127.0.0.1:")
		.ok_or_else(|| Error::other("Expected a loopback listener"))?;
	let password = random_string(32);
	for name in ["alice", "bob"] {
		let user = UserId::parse_with_server_name(name, services.globals.server_name())?;
		services
			.users
			.full_register(Register {
				user_id: Some(&user),
				password: Some(&password),
				..Default::default()
			})
			.await?;
	}

	let root = temp_dir().join(format!("tuwunel-sdk-{}", random_string(24)));
	DirBuilder::new().mode(0o700).create(&root)?;
	let result = async {
		let stores = root.join("original");
		DirBuilder::new().mode(0o700).create(&stores)?;
		let checkpoint = phase(&driver, &stores, port, "start", password.as_bytes()).await?;
		assert!(!checkpoint.is_empty(), "first process returned no state");
		let recovery = phase(&driver, &stores, port, "resume", &checkpoint).await?;
		assert!(!recovery.is_empty(), "second process returned no recovery data");

		// Neither the original SQLite stores nor the old processes can supply
		// the Megolm session used by the new device.
		remove_dir_all(&stores)?;
		let fresh = root.join("replacement");
		DirBuilder::new().mode(0o700).create(&fresh)?;
		let reply = phase(&driver, &fresh, port, "recover", &recovery).await?;
		assert!(reply.is_empty(), "unexpected recovery process output");
		Ok(())
	}
	.await;
	remove_dir_all(&root)?;
	result
}

async fn phase(
	driver: &Path,
	stores: &Path,
	port: &str,
	name: &str,
	input: &[u8],
) -> Result<Vec<u8>> {
	// Neither command lines nor failure diagnostics should contain a password,
	// access token, store passphrase or decrypted message.
	let mut child = Command::new(driver)
		.args([name, port])
		.env_clear()
		.env("HOME", stores)
		.env("TMPDIR", stores)
		.current_dir(stores)
		.kill_on_drop(true)
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.spawn()?;
	let mut pipe = child
		.stdin
		.take()
		.ok_or_else(|| Error::other("SDK input pipe"))?;
	pipe.write_all(input).await?;
	drop(pipe);
	let output = timeout(Duration::from_secs(120), child.wait_with_output())
		.await
		.map_err(|_| Error::other(format!("SDK phase {name} timed out")))??;
	assert!(output.status.success(), "SDK phase {name} failed with {}", output.status);
	Ok(output.stdout)
}
