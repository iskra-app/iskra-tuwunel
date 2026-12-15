#!/bin/bash
# Keep the separate SwiftPM project and the two temporary stores out of app data.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."

build=(swift build --package-path tests/sdk-swift --scratch-path "$PWD/target/sdk-swift" --jobs 1)
"${build[@]}" --product SDKTest
ISKRA_SWIFT_SDK_TEST="$("${build[@]}" --show-bin-path)/SDKTest"
export ISKRA_SWIFT_SDK_TEST
cargo +stable test --locked --no-default-features --jobs 1 -p tuwunel \
  --config 'profile.test.package.tuwunel_service.debug=0' \
  --config 'profile.test.package.tuwunel_api_client.debug=0' \
  --test sdk_swift -- --ignored --test-threads=1
