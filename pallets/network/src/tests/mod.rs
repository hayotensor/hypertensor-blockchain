mod admin;
mod capacity;
mod consensus_history;
mod consensus_liveness;
mod delegate_account;
mod delegate_stake_ema;
mod delegate_staking;
mod election_weights;
mod era;
mod events;
mod failed_round_progress;
mod global_pause;
mod hook_maintenance_liveness;
mod incentives_protocol;
mod inflation;
mod keys;
mod mandatory_slot;
mod math;
mod min_subnet_delegate_stake;
pub mod mock;
mod multiaddr;
mod net_flow;
mod node_classifications;
mod node_consensus_weight;
mod node_metadata;
mod node_staking;
mod on_initialize;
mod overwatch_counterfactual;
mod overwatch_epoch_opening;
mod overwatch_nodes;
mod overwatch_nodes_commit_reveal;
mod owner;
mod pending_consensus_operations;
mod pending_removals;
mod queue_clock;
mod queue_maturity;
mod randomization;
mod registration_queue;
mod reputation;
mod reward_capacitor;
mod reward_failure_liveness;
mod rpc;
mod sigmoid_rewards;
mod slot;
mod slot_mechanisms;
mod staking_queue;
mod staking_utils;
mod steps;
mod subnet;
mod subnet_cleanup;
mod subnet_cost;
mod subnet_node;
mod test_utils;
mod unbonding;
mod validator;
mod validator_delegate_staking;
mod validator_metadata;
mod validator_registration_burn;

#[test]
fn physical_subnet_upper_bound_respects_epoch_capacity_and_benchmark_domain() {
    assert_eq!(crate::physical_subnet_upper_bound(3), 0);
    assert_eq!(crate::physical_subnet_upper_bound(4), 1);
    assert_eq!(crate::physical_subnet_upper_bound(10), 7);
    assert_eq!(crate::physical_subnet_upper_bound(20), 17);
    assert_eq!(crate::physical_subnet_upper_bound(100), 17);
}

mod matrix;
mod matrix_immunity;
mod matrix_registration;

mod registration_consensus;

mod consensus_mechanism_gates;
