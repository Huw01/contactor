# CLAUDE.md

The rules for this repo live in [AGENTS.md](AGENTS.md). Read it first. It is the single source of truth, and every rule in it is enforced by a gate:

1. No comments in `engine/src/`.
2. Every commit passes `scripts/gates.sh`: clippy `-D warnings`, `cargo test --locked`, `verify-kernel.sh`, `lint-invariants.sh`, `check-api-schema.py`, `verify-insights.sh`, `verify-tla.sh --full` and `privacy-guard.sh --all --history`.
3. Any new or changed state machine or concurrency protocol needs a TLA+ spec with zero TLC counterexamples.
4. Privacy is the only path. VIN, home and personal data never appear in IDs, logs, API responses or telemetry.
