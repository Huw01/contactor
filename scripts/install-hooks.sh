#!/usr/bin/env bash
set -eu
root=$(git rev-parse --show-toplevel); cd "$root"
chmod +x scripts/gates.sh scripts/verify-kernel.sh scripts/verify-insights.sh scripts/verify-tla.sh scripts/privacy-guard.sh scripts/lint-invariants.sh scripts/install-hooks.sh physics/pitot/regen-selftest.sh .githooks/pre-commit .githooks/pre-push
git config core.hooksPath .githooks
git config user.name  "Huw01"
git config user.email "Huw01@users.noreply.github.com"
echo "hooks installed (core.hooksPath=.githooks); identity set to Huw01 <Huw01@users.noreply.github.com>"
[ -f .privacy-denylist.local ] || echo "NOTE: no .privacy-denylist.local yet. Create it (git-ignored) with your personal terms, see scripts/privacy-guard.sh header."
