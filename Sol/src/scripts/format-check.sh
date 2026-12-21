#!/usr/bin/env bash

set -euo pipefail

stylua .sol crates scripts tests \
	--glob "tests/**/*.luau" \
	--glob "!tests/roblox/rbx-test-files/**" \
	--check

cargo fmt --check
