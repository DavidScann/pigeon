#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
account_test_dir=$(mktemp -d /tmp/pigeon-accounts.XXXXXX)
trap 'rm -rf -- "$account_test_dir"' EXIT
"${SWIFTC:-swiftc}" -module-cache-path "$account_test_dir/cache" -swift-version 5 \
  -strict-concurrency=complete -warnings-as-errors -parse-as-library \
  Pigeon/AccountStore.swift Pigeon/AccountLifecycle.swift HostTests/AccountTests.swift \
  -o "$account_test_dir/accounts"
"$account_test_dir/accounts"
"${SWIFTC:-swiftc}" -frontend -parse Pigeon/AccountView.swift Pigeon/Model.swift Pigeon/Vault.swift \
  Pigeon/LoginSheet.swift Pigeon/WelcomeView.swift Pigeon/PigeonApp.swift Pigeon/ChatsView.swift
