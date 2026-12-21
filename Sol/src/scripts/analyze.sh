#!/usr/bin/env bash

set -euo pipefail

sol run scripts/analyze_copy_typedefs

luau-lsp analyze \
	--platform=standard \
	--settings=".vscode/settings.json" \
	--ignore="tests/roblox/rbx-test-files/**" \
	.sol crates scripts tests
