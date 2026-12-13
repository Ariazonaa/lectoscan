#!/usr/bin/env bash
# Regenerates THIRD_PARTY_NOTICES.md from about.toml and about.hbs with cargo-about.
# Needs cargo-about (version: see .github/workflows/release.yml). The release workflow runs this
# and fails when the committed file differs.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo fetch --locked
# offline: licence texts only from the crates themselves, so the result does not depend on the
# state of other websites; some crates ship CRLF licence files, the notices file stays LF
cargo about generate --frozen --fail --config about.toml about.hbs | tr -d '\r' > THIRD_PARTY_NOTICES.md.tmp
mv THIRD_PARTY_NOTICES.md.tmp THIRD_PARTY_NOTICES.md
