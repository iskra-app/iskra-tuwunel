# Working on Iskra Tuwunel

Iskra Tuwunel is a Rust Matrix homeserver derived from Tuwunel. Implement the published Matrix contract for any compatible client. Check the [compatibility matrix](docs/COMPATIBILITY.md) and [roadmap](docs/ROADMAP.md) before picking a task.

## Where changes belong

- Follow a request from the router through the Ruma extractor to its API crate and the owning service. Keep storage, concurrency and retry policy in the service. Put room-version-dependent rules in `tuwunel_matrix`. See the [architecture](docs/ARCHITECTURE.md).
- Follow the checkout's [contributor guide](CONTRIBUTING.md), nightly rustfmt configuration, error types and existing HTTP test fixtures. Bound user-controlled work. Preserve stored representations and test upgrades when changing them. Add a dependency or unsafe block only with a documented need.
- Use the published [specification](https://spec.matrix.org/) first. Record the status and wire names of an MSC before implementing it. Consult Synapse's public behavior independently. Keep the Apache-2.0 notices, attribution and commit history. Verify provenance and license compatibility before importing any third-party code.
- Standard features belong on standard endpoints. Keep Iskra extensions optional, namespaced, documented and usable alongside ordinary Matrix clients.

## Development loop

1. Describe an observable failure and its acceptance criterion. Reproduce it with an existing test or a focused regression before changing the implementation.
2. Build with `cargo build --locked -p tuwunel`. Run the affected crate or HTTP test with `cargo test --locked -p <package> --lib` or `cargo test --locked -p tuwunel --test <target>`. For the Docker CI vectors, formatting, Clippy and Complement see [testing](docs/TESTING.md).
3. Review authorization, visibility, signed federation inputs, durability and resource costs where the change crosses those boundaries. Auth, crypto, federation and access-control changes need a separate review before production use. Follow the [security model](docs/SECURITY.md).
4. Update the compatibility row and roadmap in the same change where the evidence changes. Record the commit, feature set and command behind a new result. Keep inherited baselines distinct from local runs.
5. Keep each change cherry-pickable, with a subsystem and action in the subject and a `Category:` trailer of `upstream-ready`, `fork-specific`, `experimental` or `infrastructure`. Document material deviations in [upstream tracking](docs/UPSTREAM.md). Preserve `origin` for the fork. Publishing, upstream submissions and destructive Git or data operations require an explicit request.
