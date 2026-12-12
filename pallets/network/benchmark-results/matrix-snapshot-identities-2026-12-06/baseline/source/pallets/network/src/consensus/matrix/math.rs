//! Integer-only Matrix scoring. Stake transformations remain in the shared snapshot helper.
use super::*;

/// Largest-remainder normalization for reward shares. Performance inputs may reach
/// u128::MAX; accuracy inputs are at most Q and blended inputs at most Q^2.
/// Even a u32-sized roster's sum, and each value times Q, fit in U256.
pub(crate) fn normalize(values: &BTreeMap<u32, U256>) -> BTreeMap<u32, u128> {
    let total = values.values().fold(U256::zero(), |a, b| a + *b);
    let mut result = BTreeMap::new();
    if total.is_zero() {
        return values.keys().map(|id| (*id, 0)).collect();
    }
    let mut remainders = Vec::new();
    let mut assigned = 0u128;
    for (&id, &value) in values {
        let product = value * U256::from(PERCENTAGE_FACTOR_U128);
        let share = (product / total).as_u128();
        assigned += share;
        result.insert(id, share);
        remainders.push((product % total, id));
    }
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, id) in remainders
        .into_iter()
        .take((PERCENTAGE_FACTOR_U128 - assigned) as usize)
    {
        *result.get_mut(&id).expect("input key exists") += 1;
    }
    result
}

pub(crate) fn calculate<S: Get<u32>, Hash>(
    round: &MatrixRound<Hash>,
    rows: &BTreeMap<u32, BoundedVec<SubnetNodeConsensusData, S>>,
) -> MatrixResult {
    let q = PERCENTAGE_FACTOR_U128;
    let informative: BTreeMap<_, _> = rows
        .iter()
        .filter(|(_, row)| !row.is_empty())
        .filter(|(id, _)| round.identities.contains_key(id))
        .map(|(&id, row)| (id, row))
        .collect();
    let mut columns: BTreeMap<u32, U256> =
        round.nodes.iter().map(|n| (n.id, U256::zero())).collect();
    let mut assessed_weight: BTreeMap<u32, u128> = round.nodes.iter().map(|n| (n.id, 0)).collect();
    let mut total = 0u128;
    // Settlement verifies sum(stake.weights) == stake.total_weight <= u128::MAX
    // and unique targets per row. Thus each column is bounded by
    // u128::MAX * sum(stake.weights) <= u128::MAX^2, which fits U256 regardless
    // of the number of assessors. Full-width scores must never be narrowed early.
    for (&id, row) in &informative {
        let weight = round.stake.weights.get(&id).copied().unwrap_or(0);
        total += weight;
        for score in *row {
            let contribution = U256::from(weight) * U256::from(score.score);
            *columns.entry(score.subnet_node_id).or_default() += contribution;
            *assessed_weight.entry(score.subnet_node_id).or_default() += weight;
        }
    }
    // Every nonempty reveal is usable, regardless of turnout, identity count,
    // or its share of the frozen voting total. Zero voting weight remains zero
    // influence; accepting a row does not guarantee a positive emission weight.
    let has_scores = !informative.is_empty();
    let mut nodes = BTreeMap::new();
    for node in &round.nodes {
        let denominator = assessed_weight[&node.id];
        let performance = if denominator == 0 {
            0
        } else {
            (columns[&node.id] / U256::from(denominator)).as_u128()
        };
        nodes.insert(
            node.id,
            MatrixNodeResult {
                performance,
                has_received_assessment: denominator > 0,
                ..Default::default()
            },
        );
    }
    let tau = round.parameters.accuracy_error_threshold;
    let tau_squared = U256::from(tau) * U256::from(tau);
    for (&id, row) in &informative {
        let scorer_weight = round.stake.weights.get(&id).copied().unwrap_or(0);
        let mut quality_sum = 0u128;
        let mut comparable = 0u128;
        for score in *row {
            let target = score.subnet_node_id;
            let denominator = assessed_weight[&target] - scorer_weight;
            // Omitted targets supply no evidence. A scorer cannot define its own
            // reference; other nodes (including siblings) supply weighted evidence.
            if denominator == 0 {
                continue;
            }
            let sum = columns[&target] - U256::from(scorer_weight) * U256::from(score.score);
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
        let accuracy = if has_accuracy_reference {
            quality_sum / comparable
        } else {
            0
        };
        let metrics = nodes.get_mut(&id).expect("submitter is a target");
        metrics.accuracy = accuracy;
        metrics.has_accuracy_reference = has_accuracy_reference;
    }
    if has_scores {
        // Being assessed enables rewards. Scoring is optional: workers have zero
        // accuracy but still contribute received performance to the reward blend.
        // An explicit zero assessment remains eligible for accuracy rewards.
        let eligible: Vec<_> = round
            .nodes
            .iter()
            .filter(|node| nodes[&node.id].has_received_assessment)
            .map(|node| node.id)
            .collect();
        let accuracies = eligible
            .iter()
            .map(|id| (*id, U256::from(nodes[id].accuracy)))
            .collect();
        let performances = eligible
            .iter()
            .map(|id| (*id, U256::from(nodes[id].performance)))
            .collect();
        let a = normalize(&accuracies);
        let p = normalize(&performances);
        let blend = a
            .iter()
            .map(|(&id, &accuracy)| {
                (
                    id,
                    U256::from(round.parameters.accuracy_weight) * U256::from(accuracy)
                        + U256::from(q - round.parameters.accuracy_weight) * U256::from(p[&id]),
                )
            })
            .collect();
        for (id, weight) in normalize(&blend) {
            nodes.get_mut(&id).expect("reward cohort exists").weight = weight;
        }
    }
    MatrixResult {
        outcome: if has_scores {
            MatrixOutcome::Accepted
        } else {
            MatrixOutcome::NoScores
        },
        revealed_weight: total,
        revealed_nodes: informative.len() as u32,
        nodes,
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
