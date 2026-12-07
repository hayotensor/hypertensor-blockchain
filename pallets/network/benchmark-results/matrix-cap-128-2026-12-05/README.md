# Matrix production ceiling: 128 — 2026-12-05

The default Matrix admitted-node cap and runtime encoding/weight ceiling are now
128. Governance cannot raise the cap to 129. The score-vector bound follows the
runtime ceiling. Matrix's existing slot reservations scale with that ceiling;
submission and slot weight formulas were not recalibrated by this change.

The [preceding campaign](../matrix-active-queue-2026-12-05/README.md) tested complete
128-node hooks with empty and full 64-node queues before adopting this bound.
This campaign validates submissions using the actual 128-node production runtime,
including maximum metadata, pending removals and resume-state guards.

## Validation

- 127 Matrix-related pallet tests passed, including full-width commit/reveal and
  settlement at 128 nodes, admission rejection above the ceiling, and full-queue hooks.
- 88 runtime unit tests, one runtime integration test, and 46 collective tests passed.
  Runtime tests confirm the default is 128, governance accepts 128 and rejects 129,
  129-entry score vectors exceed the bounded type, and signed Matrix
  transactions plus the next hook fit runtime limits.
- The initial full pallet suite passed 1,402 tests and failed one stale test that
  asserted a 64-node cap. That test was updated to the configured ceiling and passed
  in the 127-test Matrix rerun. Two opt-in research tests were ignored initially.
- Three Python capacity-runner tests passed; the runner now reads the production
  ceiling instead of assuming 64.
- Compiled optimized Wasm ran 160 timing samples and eight storage samples, with
  verification enabled. All four submission cases fit the existing declared
  29.15 ms / 131,072-byte allowance in both dimensions.

| Submission case | Maximum execution + DB cost (ms) | Estimated proof bytes |
| --- | ---: | ---: |
| `capacity_matrix_commit` | 1.076469 | 12,778 |
| `capacity_matrix_reveal` | 1.166027 | 14,339 |
| `capacity_matrix_commit_loaded` | 1.383765 | 17,702 |
| `capacity_matrix_reveal_loaded` | 1.329501 | 19,263 |

`manifest.json` records source, runtime and benchmark executable hashes; `command.json` records the invocation. Raw results, logs and generated research weights are retained. Generated research weights are not installed as production weights.
