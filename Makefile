.PHONY: pq-smoke
pq-smoke:
	@python3 -B scripts/pq-smoke

.PHONY: pq-userop-smoke
pq-userop-smoke:
	@python3 -B scripts/pq-userop-smoke

.PHONY: pq-bundler-smoke
pq-bundler-smoke:
	@python3 -B scripts/pq-bundler-smoke
