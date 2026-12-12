use super::{matrix, mock::*};
use crate::{
    Event, MatrixOutcome, MatrixResults, MatrixRounds, SubnetReputation, PERCENTAGE_FACTOR_U128,
};

const Q: u128 = PERCENTAGE_FACTOR_U128;
const SUBNET: u32 = 17;

#[test]
fn unchanged_subnet_reputation_increases_do_not_write_or_emit_events() {
    for (previous, factor_1, factor_2) in [
        (Some(Q), Q / 10, Q), // Already capped.
        (None, Q / 10, Q),    // The absent key defaults to the cap.
        (Some(0), Q / 10, Q),
        (Some(Q / 2), 0, Q),
        (Some(Q / 2), Q / 10, 0),
        (Some(Q / 2), 1, 1), // The combined factor rounds to zero.
        (Some(Q / 2), 1, Q), // The computed increase rounds away.
    ] {
        let mut ext = new_test_ext();
        ext.execute_with(|| {
            System::set_block_number(1);
            if let Some(previous) = previous {
                SubnetReputation::<Test>::insert(SUBNET, previous);
            }
        });
        ext.commit_all().unwrap();
        ext.execute_with(|| {
            Network::increase_subnet_reputation(SUBNET, factor_1, factor_2);
            assert_eq!(SubnetReputation::<Test>::get(SUBNET), previous.unwrap_or(Q));
            assert_eq!(
                SubnetReputation::<Test>::contains_key(SUBNET),
                previous.is_some()
            );
            assert!(System::events().is_empty());
        });
        // State-root equality alone would miss a write of the same encoded value.
        assert!(ext.overlayed_changes().changes().next().is_none());
    }
}

#[test]
fn unchanged_subnet_reputation_decreases_do_not_write_or_emit_events() {
    for (previous, factor_1, factor_2) in [
        (Some(0), Q / 10, None), // Already at the floor.
        (None, 0, None),
        (Some(Q / 2), 0, None),
        (Some(Q / 2), Q / 10, Some(0)),
        (Some(1), Q / 2, None), // A sub-unit decrease rounds to zero.
    ] {
        let mut ext = new_test_ext();
        ext.execute_with(|| {
            System::set_block_number(1);
            if let Some(previous) = previous {
                SubnetReputation::<Test>::insert(SUBNET, previous);
            }
        });
        ext.commit_all().unwrap();
        ext.execute_with(|| {
            Network::decrease_subnet_reputation(SUBNET, factor_1, factor_2);
            assert_eq!(SubnetReputation::<Test>::get(SUBNET), previous.unwrap_or(Q));
            assert_eq!(
                SubnetReputation::<Test>::contains_key(SUBNET),
                previous.is_some()
            );
            assert!(System::events().is_empty());
        });
        assert!(ext.overlayed_changes().changes().next().is_none());
    }
}

#[test]
fn changed_subnet_reputation_is_persisted_with_one_accurate_event() {
    for (previous, increase, factor_1, factor_2) in [
        (Some(Q / 2), true, Q / 10, Q / 2),
        (Some(9 * Q / 10), true, Q, Q), // An increase reaching the cap still writes.
        (Some(Q / 2), false, Q / 10, Q / 2),
        (Some(Q / 2), false, Q, Q), // A decrease reaching zero still writes.
        (None, false, Q / 10, Q),   // Preserve ValueQuery semantics for actual changes.
    ] {
        let mut ext = new_test_ext();
        let previous_value = previous.unwrap_or(Q);
        let current = if increase {
            Network::increase_rep(previous_value, factor_1, Some(factor_2))
        } else {
            Network::decrease_rep(previous_value, factor_1, Some(factor_2))
        };
        assert_ne!(current, previous_value);
        ext.execute_with(|| {
            System::set_block_number(1);
            if let Some(previous) = previous {
                SubnetReputation::<Test>::insert(SUBNET, previous);
            }
        });
        ext.commit_all().unwrap();
        ext.execute_with(|| {
            if increase {
                Network::increase_subnet_reputation(SUBNET, factor_1, factor_2);
            } else {
                Network::decrease_subnet_reputation(SUBNET, factor_1, Some(factor_2));
            }
            assert_eq!(SubnetReputation::<Test>::get(SUBNET), current);
            assert_eq!(
                network_events(),
                vec![Event::SubnetReputationUpdate {
                    subnet_id: SUBNET,
                    prev_reputation: previous_value,
                    new_reputation: current,
                }]
            );
        });
        let key = SubnetReputation::<Test>::hashed_key_for(SUBNET);
        assert!(ext
            .overlayed_changes()
            .changes()
            .any(|(changed, _)| changed == &key));
    }
}

#[test]
fn matrix_settlement_only_persists_changed_subnet_reputation() {
    for (previous, factor) in [(Q, Q / 10), (Q / 2, 0), (Q / 2, Q / 10)] {
        let mut ext = new_test_ext();
        let (subnet, epoch) = ext.execute_with(|| {
            let (subnet, epoch) = matrix::fixture();
            MatrixRounds::<Test>::mutate(subnet, epoch, |round| {
                round
                    .as_mut()
                    .unwrap()
                    .policy
                    .in_consensus_subnet_reputation_factor = factor;
            });
            matrix::submit(subnet, epoch, &[1, 2, 3, 4]);
            SubnetReputation::<Test>::insert(subnet, previous);
            System::reset_events();
            (subnet, epoch)
        });
        ext.commit_all().unwrap();
        let current = Network::increase_rep(previous, factor, Some(Q));
        ext.execute_with(|| {
            Network::settle_matrix_round(subnet, epoch + 1);
            assert_eq!(
                MatrixResults::<Test>::get(subnet, epoch).unwrap().outcome,
                MatrixOutcome::Accepted
            );
            assert_eq!(SubnetReputation::<Test>::get(subnet), current);
            let events: Vec<_> = network_events()
                .into_iter()
                .filter(|event| matches!(event, Event::SubnetReputationUpdate { .. }))
                .collect();
            assert_eq!(
                events,
                if previous == current {
                    vec![]
                } else {
                    vec![Event::SubnetReputationUpdate {
                        subnet_id: subnet,
                        prev_reputation: previous,
                        new_reputation: current,
                    }]
                }
            );
        });
        let key = SubnetReputation::<Test>::hashed_key_for(subnet);
        let written = ext
            .overlayed_changes()
            .changes()
            .any(|(changed, _)| changed == &key);
        assert_eq!(written, previous != current);
    }
}
