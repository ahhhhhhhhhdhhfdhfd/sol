#!/usr/bin/env bash

set -euo pipefail

sol run scripts/analyze_copy_typedefs

luau-lsp analyze \
	--platform=standard \
	--settings=".vscode/settings.json" \
	.sol crates scripts
