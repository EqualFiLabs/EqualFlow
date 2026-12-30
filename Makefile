.PHONY: pq-smoke
pq-smoke:
	@python3 -B scripts/pq-smoke

.PHONY: pq-userop-smoke
pq-userop-smoke:
	@python3 -B scripts/pq-userop-smoke

.PHONY: pq-bundler-smoke
pq-bundler-smoke:
	@python3 -B scripts/pq-bundler-smoke

.PHONY: pq-mobile-smoke
pq-mobile-smoke:
	@python3 -B scripts/mobile-smoke --device "$(DEVICE)"

.PHONY: pq-bundler-compat
pq-bundler-compat:
	@python3 -B scripts/pq-bundler-compat

.PHONY: pq-ethlabs-smoke
pq-ethlabs-smoke:
	@python3 -B scripts/ethlabs-smoke $(if $(DEVICE),--device "$(DEVICE)",--host-test)

PROFILE ?= 5646
ENTRYPOINT ?= 0.8
.PHONY: pq-interop
pq-interop:
	@python3 -B scripts/pq-interop --profile "$(PROFILE)" --entrypoint "$(ENTRYPOINT)"

CORE_PROFILE ?= 5646
.PHONY: core-execution
core-execution:
	@python3 -B scripts/core-execution --profile "$(CORE_PROFILE)"
