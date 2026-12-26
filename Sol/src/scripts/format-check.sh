#!/usr/bin/env bash

set -euo pipefail

stylua .sol crates scripts --glob "**/*.luau" --check

cargo fmt --check
