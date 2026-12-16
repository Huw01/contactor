SHELL := /bin/bash
.DEFAULT_GOAL := help
PORT ?= 8767
COMPOSE := docker compose -f deploy/docker-compose.yml
JAVA ?= $(if $(wildcard tools/jdk/bin/java),$(CURDIR)/tools/jdk/bin/java,$(shell command -v java 2>/dev/null))
export JAVA

.PHONY: help build demo gates test lint test-rust test-vin test-schema test-insights privacy-check install-hooks tools verify-tla check-data-dir up down kernel kernel-wasm dashcam-wasm

help: ## list targets
	@grep -hE '^[a-zA-Z_-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  make %-16s %s\n", $$1, $$2}'

BIN := engine/target/release/contactor

KERNEL_OUT ?= dashboard/replay
DASHCAM_OUT ?= dashboard/dashcam

kernel-wasm: ## path-remapped wasm32 package (byte-stable across machines)
	cd physics/kernel && RUSTFLAGS="--remap-path-prefix=$(CURDIR)=. --remap-path-prefix=$${CARGO_HOME:-$$HOME/.cargo}=/cargo" cargo build --release --locked --target wasm32-unknown-unknown
	wasm-bindgen --target web --no-typescript --out-dir "$(KERNEL_OUT)" physics/kernel/target/wasm32-unknown-unknown/release/contactor_physics.wasm

dashcam-wasm: ## path-remapped dashcam wasm32 package (same bindgen path as the kernel)
	cd dashcam && RUSTFLAGS="--remap-path-prefix=$(CURDIR)=. --remap-path-prefix=$${CARGO_HOME:-$$HOME/.cargo}=/cargo" cargo build --release --locked --target wasm32-unknown-unknown
	wasm-bindgen --target web --no-typescript --out-dir "$(DASHCAM_OUT)" dashcam/target/wasm32-unknown-unknown/release/contactor_dashcam.wasm

kernel: ## champion physics tests and the wasm package served at /replay
	cd physics/kernel && cargo test --release --locked
	$(MAKE) kernel-wasm

build: ## one binary: engine + dashboard server + VIN decoder -> $(BIN)
	cd engine && cargo build --release --locked

demo: build ## replay dashboard on http://127.0.0.1:$(PORT) (synthetic data, no Tesla, no database)
	@echo "Contactor demo -> http://127.0.0.1:$(PORT)   (/consumer, /wiki, and /replay are the other views; Ctrl-C to stop)"
	@CONTACTOR_DATA_DIR="$(mktemp -d)" $(BIN) serve --mode replay --port $(PORT)

test: lint test-rust test-vin test-schema test-insights ## everything that needs no hardware

	@echo "ALL TESTS PASSED"

lint: ## no-comments ratchet + executable invariants (rust, python/shell, formal/JS)
	scripts/lint-invariants.sh

test-rust: ## engine, dashboard server and VIN decoder tests, then the 18-check synthetic self-test
	cd engine && cargo test --locked && cargo run --locked --quiet -- --self-test

test-vin: ## VIN decoder unit tests (synthetic VINs only)
	cd engine && cargo run --locked --quiet -- decode-vin --self-test

test-schema: ## replay fixture matches dashboard/api/schema.json
	python3 scripts/check-api-schema.py

test-insights: ## every insights query pack runs against a temp DB built from engine/src/store.rs
	python3 insights/aero-winter/verify/gen_and_run.py
	python3 insights/aero-winter/verify/check_cypher.py
	python3 insights/battery-lfp/verify/verify_sql.py
	python3 insights/battery-lfp/verify/lint_cypher.py
	python3 insights/driving-fsd/verify_sqlite.py
	python3 insights/driving-fsd/verify/lint_cypher.py
	python3 insights/ops-anomalies/verify.py

privacy-check: ## scan the whole tracked tree for VINs, GPS, secrets, personal strings
	@test -x scripts/privacy-guard.sh || { echo "scripts/privacy-guard.sh is missing or not executable"; exit 1; }
	scripts/privacy-guard.sh --all

gates: ## every mandatory gate (clippy, tests, lints, schema, insights, TLC --full, privacy --history); the pre-commit hook runs this
	scripts/gates.sh

install-hooks: ## run the privacy guard and every gate before every commit (git config core.hooksPath .githooks)
	git config core.hooksPath .githooks
	@echo "hooks installed: .githooks/pre-commit now runs scripts/privacy-guard.sh --staged and scripts/gates.sh (every mandatory gate)"

tools: ## download tla2tools.jar (sha256-pinned) into tools/ (add WITH_JDK=1 for a local Temurin 21)
	scripts/fetch-tla-tools.sh $(if $(WITH_JDK),--with-jdk)

verify-tla: ## TLC: base statechart, HV precharge layer, pitot physics layer (clean + every mutant + witnesses)
	@test -f tools/tla2tools.jar || { echo "tools/tla2tools.jar missing: run 'make tools' first"; exit 1; }
	@test -n "$(JAVA)" || { echo "no java found: run 'make tools WITH_JDK=1' or install Java 17+"; exit 1; }
	sh formal/layers/contactor-precharge/regen.sh
	sh physics/pitot/regen.sh

check-data-dir: ## refuse to run containers if CONTACTOR_DATA_DIR is inside this git checkout
	@test -n "$$CONTACTOR_DATA_DIR" || { echo "set CONTACTOR_DATA_DIR (e.g. export CONTACTOR_DATA_DIR=~/.contactor)"; exit 1; }
	@mkdir -p "$$CONTACTOR_DATA_DIR"; d="$$(cd "$$CONTACTOR_DATA_DIR" && pwd -P)/"; \
	  case "$$d" in "$(CURDIR)"/*) echo "refusing: $$d is inside the git checkout (Two-Directory Rule)"; exit 1;; esac

up: check-data-dir ## docker compose up -d (contactor serve on 127.0.0.1 only, reads $CONTACTOR_DATA_DIR)
	$(COMPOSE) up -d --build
	@echo "dashboard: http://127.0.0.1:$(PORT)"

down: ## docker compose down
	$(COMPOSE) down
