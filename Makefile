CARGO := ~/.cargo/bin/cargo
BIN   := ez

# Default dirs (can override: make run DIR=/tmp)
DIR ?=

.PHONY: run build release ci clean

## Run in dev mode (optional: make run DIR=/some/path)
run:
	$(CARGO) run --bin $(BIN) -- $(DIR)

## Debug build
build:
	$(CARGO) build --bin $(BIN)

## Optimised release build → target/release/ez
release:
	$(CARGO) build --bin $(BIN) --release

## Full CI: fmt + clippy + tests
ci:
	$(CARGO) xtask ci

## Remove build artefacts
clean:
	$(CARGO) clean
