# Separate Matrix and Attestation policy snapshots — 2026-12-05

Matrix rounds now contain `MatrixPolicySnapshot`, built by
`matrix_policy_snapshot`. Attestation elections and submissions contain
`AttestationPolicySnapshot`, built by `attestation_policy_snapshot`. The combined
policy type and reader are removed. Each assigned slot dispatches to its mechanism
and creates the next policy after settling the preceding round under its frozen
policy.

Matrix keeps reward percentages, minimum node count/reputation, subnet reputation
gain, the minimum reward-weight threshold, probation rounds, and the three shared
service-reputation factors. It excludes Attestation quorum, proposer rewards,
reward curves, slashing, queue actions and participation penalties. Matrix voting
transformations are already frozen in `MatrixParameters` and are no longer copied
into its policy.

Shared voting arithmetic lives in `consensus/voting.rs` and accepts the selected
mechanism's frozen voting parameters. Shared reward arithmetic uses only the two
reward percentages through `RewardPolicy`. Neither helper constructs a policy or
reads the other mechanism's settings. The three common service factors still come
from the shared owner reputation schedule; its storage schema is unchanged.

## Measured policy separation

| Property | Matrix | Attestation |
| --- | ---: | ---: |
| Encoded policy size | 136 bytes | 428 bytes |
| Policy-reader storage keys | 12 | 29 |
| Policy-reader writes | 0 | 0 |
| Repeated policy-reader storage reads | 0 | 0 |

The former Matrix policy was 428 bytes. The split saves **292 bytes per stored
Matrix round**, and therefore in each proof that reads that round. The standalone
policy benchmarks verify both readers independently. `weight-summary.json`
enumerates their storage keys; `analyze.py` checks that Matrix touches only its
12 required keys. The Attestation reader no longer checks the mechanism twice
when reading its voting settings, so its election wrapper reserves one mechanism
lookup instead of three.

## Refreshed Matrix submission weights

All eight submission cases were rerun against optimized compiled Wasm at the
unchanged 128-node ceiling, with 50 timing samples and one storage sample per
case. The fixtures retain maximum metadata, pending removals, both hotkey paths,
dense score rows, duplicate calls and late reveal rejection paths. Two additional
policy-reader cases use 20 timing samples and one storage sample each.

| Dispatch charge | Commit | Reveal |
| --- | ---: | ---: |
| Reference time, including database allowance | 1.4006696 ms | 1.3455092 ms |
| Proof allowance | 18,221 bytes | 18,973 bytes |
| Previous proof allowance | 18,513 bytes | 19,265 bytes |
| Proof reduction | 292 bytes | 292 bytes |

These are dispatch declarations, before signed transaction extensions and block
overhead. Each dispatch takes the componentwise maximum of its alternative paths,
not their sum. Execution estimates retain the existing floor of 120% of the largest
timing sample; generated proof and database charges are preserved. Timing samples
vary between campaigns; the proof reduction follows directly from the new layout.
`analyze.py` checks every submission timing/storage sample against the installed
declarations. `matrix_weights.rs` remains separate from Attestation weights.

Matrix settlement/opening reservations remain unchanged and conservative. This
campaign does not recalibrate their full hook envelopes or rerun the multi-subnet
capacity study. `policy-weights.rs` is measurement evidence, not an additional
weight charged on top of the slot's existing opening/election reservation.

## Reproduction

Run from the repository root:

```sh
python3 .maintain/benchmark-matrix-submissions.py \
  pallets/network/benchmark-results/matrix-policy-split-2026-12-05 \
  --node /path/to/hypertensor-node
python3 .maintain/install-matrix-submission-weights.py \
  pallets/network/benchmark-results/matrix-policy-split-2026-12-05
```

`commands.jsonl` records the exact submission and policy-reader benchmark commands.
For the independent policy probe, use the captured runtime with
`--extrinsic snapshot_matrix_policy,snapshot_attestation_policy --extra --repeat 20`
and save `policy-weights.rs`/`policy-results.json`. Then run:

```sh
python3 .maintain/install-matrix-submission-weights.py \
  pallets/network/benchmark-results/matrix-policy-split-2026-12-05 --check
python3 pallets/network/benchmark-results/matrix-policy-split-2026-12-05/analyze.py
```

The manifest identifies the optimized Wasm input and its source hashes. The
captured Wasm is ignored locally; raw JSON, generated partial weights, manifests
and command logs are retained. `final-manifest.json` identifies the subsequent
optimized runtime build containing the installed submission weights. The generated
CLI header uses the host's UTC date;
this report uses the session's December 5 date in America/New_York.

## Validation

Regression checks cover independent configuration, unchanged shared voting
arithmetic, identical shared reward splits, scheduled policy adoption, immutable
previous rounds, correct slot routing, and insufficient time/proof without partial
settlement. `validation-commands.jsonl` records the pallet, runtime, precompile and
native capacity checks.

All 1,416 pallet tests pass; two opt-in research reports are ignored by the normal
suite. This includes both standalone policy-reader benchmark checks and all eight
submission benchmark checks.

All 88 runtime unit tests and the runtime integration test pass. The final
optimized runtime builds successfully with the installed weights; its captured
source hashes match the measured input except for the generated weight module.
All 10 standalone precompile tests and the opt-in native capacity report also
pass. The latter confirms the new dispatch weights plus signed-extension,
base-extrinsic and encoded-length overhead; see `signed-weight-summary.json`.
`validation.json` summarizes the completed checks.

The initial suite identified two new fixture setup errors: the standalone
Attestation benchmark had not elected a round, and the slot test ran before the
subnet's consensus eligibility marker. Both fixtures were corrected. The initial
log is retained separately from the final validation logs.

Changed policy modules and focused tests pass rustfmt checks. The workspace-wide
format check still reports pre-existing formatting differences in unrelated code;
`workspace-fmt-check.log` records that check. No repository-wide reformat was made.
