//! Integer-only Matrix scoring. Stake transformations remain in the shared snapshot helper.
use super::*;
use sp_std::vec;

/// Largest-remainder normalization, preserving input positions. IDs explicitly break
/// equal-remainder ties, so callers need not use contiguous IDs or sorted inputs.
/// Performance inputs may reach u128::MAX; accuracy inputs are at most Q and
/// blended inputs at most Q^2. Their sums and products with Q fit in U256.
pub(crate) fn normalize(values: &[(u32, U256)]) -> Vec<u128> {
    let total = values
        .iter()
        .fold(U256::zero(), |sum, (_, value)| sum + *value);
    if total.is_zero() {
        return vec![0; values.len()];
    }
    let mut result = Vec::with_capacity(values.len());
    let mut remainders = Vec::with_capacity(values.len());
    let mut assigned = 0u128;
    for (index, &(id, value)) in values.iter().enumerate() {
        let product = value * U256::from(PERCENTAGE_FACTOR_U128);
        let share = (product / total).as_u128();
        assigned += share;
        result.push(share);
        remainders.push((product % total, id, index));
    }
    remainders.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, _, index) in remainders
        .into_iter()
        .take((PERCENTAGE_FACTOR_U128 - assigned) as usize)
    {
        result[index] += 1;
    }
    result
}

#[derive(Clone, Default)]
struct TargetTotals {
    weighted_sum: U256,
    assessed_weight: u128,
}

/// Scores stay borrowed from the loaded rows. Only roster positions are cached.
struct ScoringRow<'a> {
    scorer: usize,
    weight: u128,
    scores: &'a [SubnetNodeConsensusData],
    targets_start: usize,
}

/// Settlement validates the sorted roster, row membership, unique sorted targets,
/// and frozen voting-weight total before calling this pure calculation.
pub(crate) fn calculate<S: Get<u32>, Hash>(
    round: &MatrixRound<Hash>,
    rows: &BTreeMap<u32, BoundedVec<SubnetNodeConsensusData, S>>,
) -> MatrixResult {
    let q = PERCENTAGE_FACTOR_U128;
    let mut informative = Vec::with_capacity(rows.len().min(round.nodes.len()));
    let mut scorer = 0;
    let mut entries = 0;
    // Both inputs are ordered by node ID. Match scorers once, retaining zero-weight
    // nonempty rows as participants and excluding abstentions.
    for (&id, row) in rows {
        if row.is_empty() {
            continue;
        }
        while scorer < round.nodes.len() && round.nodes[scorer].id < id {
            scorer += 1;
        }
        if scorer == round.nodes.len() {
            break;
        }
        if round.nodes[scorer].id != id {
            continue;
        }
        informative.push(ScoringRow {
            scorer,
            weight: round.stake.weights.get(&id).copied().unwrap_or(0),
            scores: row,
            targets_start: entries,
        });
        entries += row.len();
    }
    let revealed_nodes = informative.len() as u32;
    let has_scores = !informative.is_empty();
    let mut totals = vec![TargetTotals::default(); round.nodes.len()];
    // One u32 per submitted entry, not a dense matrix or an array sized by node ID.
    // Unique u32 IDs guarantee every roster position fits in u32, including in
    // arithmetic tests that simulate populations above the runtime admission cap.
    let mut targets = Vec::with_capacity(entries);
    let mut total = 0u128;
    // Settlement verifies sum(stake.weights) == stake.total_weight <= u128::MAX
    // and unique targets per row. Thus each column is bounded by
    // u128::MAX * sum(stake.weights) <= u128::MAX^2, which fits U256 regardless
    // of the number of assessors. Full-width scores must never be narrowed early.
    for row in &informative {
        total += row.weight;
        let mut target = 0;
        for score in row.scores {
            // Each row's cursor only advances; gaps and omitted targets are allowed.
            while round.nodes[target].id < score.subnet_node_id {
                target += 1;
            }
            debug_assert_eq!(round.nodes[target].id, score.subnet_node_id);
            targets.push(u32::try_from(target).expect("validated unique u32 roster"));
            let column = &mut totals[target];
            column.weighted_sum += U256::from(row.weight) * U256::from(score.score);
            column.assessed_weight += row.weight;
        }
    }
    let mut nodes: Vec<_> = totals
        .iter()
        .map(|column| MatrixNodeResult {
            performance: if column.assessed_weight == 0 {
                0
            } else {
                (column.weighted_sum / U256::from(column.assessed_weight)).as_u128()
            },
            has_received_assessment: column.assessed_weight > 0,
            ..Default::default()
        })
        .collect();
    let tau = round.parameters.accuracy_error_threshold;
    let tau_squared = U256::from(tau) * U256::from(tau);
    for row in &informative {
        let mut quality_sum = 0u128;
        let mut comparable = 0u128;
        let positions = &targets[row.targets_start..row.targets_start + row.scores.len()];
        for (&target, score) in positions.iter().zip(row.scores) {
            let column = &totals[target as usize];
            let denominator = column.assessed_weight - row.weight;
            // Omitted targets supply no evidence. A scorer cannot define its own
            // reference; other nodes (including siblings) supply weighted evidence.
            if denominator == 0 {
                continue;
            }
            let sum = column.weighted_sum - U256::from(row.weight) * U256::from(score.score);
            let reference = (sum / U256::from(denominator)).as_u128();
            let error = score.score.abs_diff(reference);
            if error < tau {
                // floor(Q * max(0, 1 - (error / tau)^2)), with one division.
                // Only errors below tau <= Q are squared, even for full-width scores.
                // Q * tau^2 <= Q^3 fits U256; a u32-sized roster's quality sum fits u128.
                let error_squared = U256::from(error) * U256::from(error);
                quality_sum +=
                    (U256::from(q) * (tau_squared - error_squared) / tau_squared).as_u128();
            }
            comparable += 1;
        }
        // Apply the curve and zero cutoff per target before averaging. Targets
        // beyond the cutoff still count in the mean; omitted/uncomparable targets
        // do not. A zero reference is meaningful, as with any weighted assessment.
        let has_accuracy_reference = comparable > 0;
        let metrics = &mut nodes[row.scorer];
        metrics.accuracy = if has_accuracy_reference {
            quality_sum / comparable
        } else {
            0
        };
        metrics.has_accuracy_reference = has_accuracy_reference;
    }
    // Release the row-index cache before allocating normalization scratch space.
    drop(targets);
    drop(informative);
    drop(totals);
    if has_scores {
        // Being assessed enables rewards. Scoring is optional: workers have zero
        // accuracy but still contribute received performance to the reward blend.
        // An explicit zero assessment remains eligible for accuracy rewards.
        let eligible: Vec<_> = nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| node.has_received_assessment.then_some(index))
            .collect();
        let mut values: Vec<_> = eligible
            .iter()
            .map(|&index| (round.nodes[index].id, U256::from(nodes[index].accuracy)))
            .collect();
        let a = normalize(&values);
        for (value, &index) in values.iter_mut().zip(&eligible) {
            value.1 = U256::from(nodes[index].performance);
        }
        let p = normalize(&values);
        for ((value, accuracy), performance) in values.iter_mut().zip(a).zip(p) {
            value.1 = U256::from(round.parameters.accuracy_weight) * U256::from(accuracy)
                + U256::from(q - round.parameters.accuracy_weight) * U256::from(performance);
        }
        for (index, weight) in eligible.into_iter().zip(normalize(&values)) {
            nodes[index].weight = weight;
        }
    }
    MatrixResult {
        outcome: if has_scores {
            MatrixOutcome::Accepted
        } else {
            MatrixOutcome::NoScores
        },
        revealed_weight: total,
        revealed_nodes,
        nodes: round
            .nodes
            .iter()
            .zip(nodes)
            .map(|(node, metrics)| (node.id, metrics))
            .collect(),
    }
}

/// Separate accuracy cutoffs leave a neutral band between losses and gains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReputationThresholds {
    pub gain: u128,
    pub loss: u128,
}

/// Freeze each scorer's thresholds from round evidence before any reputation
/// updates. All scorers with a usable reference count equally, including
/// zero accuracy, zero voting stake and siblings. Live removal state is irrelevant.
pub(crate) fn reputation_thresholds<Hash>(
    round: &MatrixRound<Hash>,
    result: &MatrixResult,
) -> BTreeMap<u32, ReputationThresholds> {
    let mut scorers: Vec<_> = round
        .nodes
        .iter()
        .filter_map(|node| {
            result
                .nodes
                .get(&node.id)
                .filter(|metrics| metrics.has_accuracy_reference)
                .map(|metrics| (metrics.accuracy, node.id))
        })
        .collect();
    scorers.sort_unstable(); // Accuracy, then node ID: one deterministic sort for all medians.
    let peers = scorers.len().saturating_sub(1);
    scorers
        .iter()
        .enumerate()
        .map(|(index, &(_, id))| {
            // Index into the sorted peer list without copying or sorting it per node.
            let peer = |rank: usize| scorers[rank + usize::from(rank >= index)].0;
            let median = if peers == 0 {
                0 // No peer accuracy: no accuracy loss; gains still require high accuracy.
            } else if peers % 2 == 1 {
                peer(peers / 2)
            } else {
                (peer(peers / 2 - 1) + peer(peers / 2)) / 2
            };
            let relative = (U256::from(round.reputation.reputation_gain_peer_factor)
                * U256::from(median)
                / U256::from(PERCENTAGE_FACTOR_U128))
            .as_u128();
            let loss = median.saturating_sub(round.reputation.reputation_accuracy_tolerance);
            let gain = round
                .reputation
                .reputation_gain_min_accuracy
                .max(relative)
                .max(loss);
            (id, ReputationThresholds { gain, loss })
        })
        .collect()
}

/// Linear Q18 (increase, decrease) rates outside the neutral band. Only divide
/// when the numerator is positive: zero loss and full-scale gain cutoffs are safe.
pub(crate) fn reputation_rates(
    parameters: &MatrixReputation,
    accuracy: u128,
    thresholds: ReputationThresholds,
) -> (u128, u128) {
    let q = PERCENTAGE_FACTOR_U128;
    if accuracy > thresholds.gain {
        (
            (U256::from(parameters.max_reputation_increase)
                * U256::from(accuracy - thresholds.gain)
                / U256::from(q - thresholds.gain))
            .as_u128(),
            0,
        )
    } else if accuracy < thresholds.loss {
        (
            0,
            (U256::from(parameters.max_reputation_decrease)
                * U256::from(thresholds.loss - accuracy)
                / U256::from(thresholds.loss))
            .as_u128(),
        )
    } else {
        (0, 0)
    }
}
