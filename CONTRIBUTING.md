# Contributing to Contactor

Thanks for helping. Contactor is a small, read-only telemetry framework; contributions that keep it that way are the easiest to merge.

## Ground rules

The permanent rules (no comments in `engine/src/`, every gate on every commit, TLC proofs for state machines, privacy as the only path) are in [AGENTS.md](AGENTS.md).


- **Framework code only.** Never commit real data: no real VINs, GPS, tokens, `.env`, databases, certs, screenshots of live data. Use synthetic data (see the `engine/src/vin.rs` tests and `dashboard/api/replay-fixture.json`).
- **Read-only.** No feature that sends a vehicle command or wakes the car. If you think one is needed, open an issue first.
- **Cost-aware.** Prefer streaming and cached data over polling. Say what a change costs per month.
- Attribute yourself however you like; commits to this repo use pseudonymous identities.

## Setup

```bash
git clone https://github.com/Huw01/contactor.git && cd contactor
make install-hooks        # git config core.hooksPath .githooks: privacy guard and every gate run before every commit
make demo                 # sanity check: dashboard on http://127.0.0.1:8767
```

Needed: Rust 1.85+ (the runtime; CI pins 1.100.1), Python 3 as `python3` (lints, schema check, insights verifiers only), wasm-bindgen 0.2.100 and the `wasm32-unknown-unknown` target (kernel and dashcam gate). Gates 8 and 9 need Java 17+ and the TLA+ tools jar. `make tools WITH_JDK=1` installs Temurin 21 and the sha256-pinned v1.8.0 jar.

## Workflow

1. Branch from `main`.
2. Make the change. Keep the layout: engine code in `engine/`, views in `dashboard/`, TLA+ in `formal/`, physics in `physics/`, queries in `insights/`, specs in `vehicles/`, templates in `config/`, deploy files in `deploy/`.
3. Run every gate (all mandatory, see [AGENTS.md](AGENTS.md)):
   ```bash
   make gates           # the ten gates in AGENTS.md: clippy, cargo test, kernel + dashcam wasm, lint-invariants, API schema, public fixtures, insights, TLC --full, pitot regen-selftest, privacy guard --all --history
   ```
4. Commit. The pre-commit hook runs the privacy guard on staged files and then every gate; if it blocks you, fix the content. Do not bypass it with `--no-verify`, and do not weaken the guard to get a commit through.
5. Open a pull request titled as an imperative sentence ending in a period (for example `Clamp negative soak minutes.`). Describe why, what changed, and how you verified it. Keep PRs focused.

## Changing a model or the schema

- **TLA+ specs** (`formal/`, `physics/`): every new invariant needs a mutant that violates it and a witness that proves the state is reachable. Full TLC is `make gates` or `make verify-tla`. Both run `scripts/verify-tla.sh --full` and must report every mutant caught and every witness reachable.
- **SQLite schema** (`engine/src/store.rs`): update the query packs in `insights/`. `make test-insights` runs them against that schema.
- **API shape** (`dashboard/api/`): update `schema.json` and `replay-fixture.json` together; `make test-schema` keeps them in sync.

## Reporting bugs

Open an issue with the command you ran, the output, and your OS. Strip VINs, coordinates and tokens first. Security problems go through the private route in [SECURITY.md](SECURITY.md).
