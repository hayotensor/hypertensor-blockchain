//! Signed-transaction overhead used alongside the opt-in Matrix Wasm capacity probes.
use crate::*;
use frame_support::{
    assert_ok,
    dispatch::{DispatchClass, GetDispatchInfo},
    traits::{Get, Hooks},
};
use pallet_revive::evm::runtime::EthExtra;

/// Read production declarations for capacity planning, including signed-extension,
/// base-extrinsic and encoded-length charges. No transactions are submitted here.
#[test]
#[ignore = "opt-in twelve-subnet transaction capacity report"]
fn twelve_subnet_extrinsic_weight_report() {
    use pallet_network as n;
    super::npos::ext().execute_with(|| {
        let limits = BlockWeights::get();
        for (label, weight) in [
            ("block", limits.max_block),
            (
                "normal",
                limits.get(DispatchClass::Normal).max_total.unwrap(),
            ),
            ("base_block", limits.base_block),
            ("network_hook", MaximumHooksWeight::get()),
        ] {
            println!(
                "capacity_limit,{label},{},{}",
                weight.ref_time(),
                weight.proof_size()
            );
        }
        println!(
            "capacity_length,{}",
            BlockLength::get().max.get(DispatchClass::Normal)
        );
        println!(
            "capacity_epoch,{}",
            <Runtime as n::Config>::EpochLength::get()
        );
        let scores = (1..=128)
            .map(|subnet_node_id| n::SubnetNodeConsensusData {
                subnet_node_id,
                score: n::PERCENTAGE_FACTOR_U128,
            })
            .collect::<Vec<_>>();
        let mut calls: Vec<(&str, RuntimeCall)> = vec![
            (
                "transfer",
                pallet_balances::Call::transfer_keep_alive {
                    dest: AccountId::new([2; 32]),
                    value: TENSOR,
                }
                .into(),
            ),
            (
                "node_stake",
                n::Call::add_node_stake {
                    subnet_id: 1,
                    subnet_node_id: 1,
                    stake_to_be_added: TENSOR,
                }
                .into(),
            ),
            (
                "subnet_delegate_stake",
                n::Call::add_subnet_delegate_stake {
                    subnet_id: 1,
                    stake_to_be_added: TENSOR,
                    min_shares_out: 1,
                }
                .into(),
            ),
            (
                "validator_delegate_stake",
                n::Call::add_validator_delegate_stake {
                    validator_id: 1,
                    delegate_stake_to_be_added: TENSOR,
                    min_shares_out: 1,
                }
                .into(),
            ),
            (
                "matrix_commit",
                n::Call::commit_matrix_scores {
                    subnet_id: 1,
                    subnet_epoch: 1,
                    subnet_node_id: 1,
                    commitment: Default::default(),
                }
                .into(),
            ),
            (
                "matrix_reveal",
                n::Call::reveal_matrix_scores {
                    subnet_id: 1,
                    subnet_epoch: 1,
                    subnet_node_id: 1,
                    scores: scores[1..].to_vec().try_into().unwrap(),
                    salt: [27; 32],
                }
                .into(),
            ),
            (
                "attestation_proposal",
                n::Call::propose_attestation {
                    subnet_id: 1,
                    data: scores,
                    prioritize_queue_node_id: None,
                    remove_queue_node_id: None,
                    args: None,
                    attest_data: None,
                }
                .into(),
            ),
            (
                "attest",
                n::Call::attest {
                    subnet_id: 1,
                    subnet_node_id: 1,
                    data: None,
                }
                .into(),
            ),
        ];
        let proof_args: n::ValidatorArgs<Runtime> = vec![0; 4096].try_into().unwrap();
        calls.push((
            "attest_4k",
            n::Call::attest {
                subnet_id: 1,
                subnet_node_id: 1,
                data: Some(proof_args),
            }
            .into(),
        ));
        for (label, call) in calls {
            let mut extra = EthExtraImpl::get_eth_extension(1_000_000, 0);
            extra.9 = Default::default();
            let signature: Signature = sp_core::sr25519::Signature::from_raw([0; 64]).into();
            let extrinsic: UncheckedExtrinsic = generic::UncheckedExtrinsic::new_signed(
                call,
                AccountId::new([1; 32]),
                signature,
                extra,
            )
            .into();
            let info = extrinsic.get_dispatch_info();
            assert_eq!(info.class, DispatchClass::Normal);
            let length = extrinsic.encoded_size();
            let weight = info
                .total_weight()
                .saturating_add(limits.get(info.class).base_extrinsic)
                .saturating_add_proof_size(length as u64);
            println!(
                "capacity_call,{label},{},{},{length}",
                weight.ref_time(),
                weight.proof_size()
            );
        }
    });
}

#[test]
fn matrix_node_ceiling_accepts_128_and_rejects_129() {
    use frame_support::{assert_noop, instances::Instance1};
    super::npos::ext().execute_with(|| {
        assert_eq!(NetworkMaxMatrixSubnetNodesUpperBound::get(), 128);
        assert_eq!(pallet_network::MaxMatrixSubnetNodes::<Runtime>::get(), 128);
        let council = || {
            RuntimeOrigin::from(pallet_collective::RawOrigin::<AccountId, Instance1>::Members(4, 5))
        };
        assert_ok!(Network::set_max_matrix_subnet_nodes(council(), 128));
        assert_noop!(
            Network::set_max_matrix_subnet_nodes(council(), 129),
            pallet_network::Error::<Runtime>::InvalidMaxSubnetNodes
        );
        assert_eq!(
            pallet_network::MaxAttestationSubnetNodes::<Runtime>::get(),
            256
        );
        let row = vec![
            pallet_network::SubnetNodeConsensusData {
                subnet_node_id: 1,
                score: 1,
            };
            129
        ];
        assert!(pallet_network::MatrixScores::<Runtime>::try_from(row).is_err());
    });
}

#[test]
fn matrix_signed_transaction_overhead() {
    super::npos::ext().execute_with(|| {
        let limits = BlockWeights::get();
        for (name, weight) in [
            ("block", limits.max_block),
            ("network_hook", MaximumHooksWeight::get()),
            (
                "normal",
                limits.get(DispatchClass::Normal).max_total.unwrap(),
            ),
            ("base_block", limits.base_block),
        ] {
            println!(
                "matrix_weight_limit,{name},{},{}",
                weight.ref_time(),
                weight.proof_size()
            );
        }
        println!(
            "matrix_normal_length,{}",
            BlockLength::get().max.get(DispatchClass::Normal)
        );
        println!("matrix_epoch_length,{}", EpochLength::get());
        let scores: pallet_network::MatrixScores<Runtime> = (2
            ..=NetworkMaxMatrixSubnetNodesUpperBound::get())
            .map(|subnet_node_id| pallet_network::SubnetNodeConsensusData {
                subnet_node_id,
                score: pallet_network::PERCENTAGE_FACTOR_U128,
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let calls = [
            (
                "commit",
                pallet_network::Call::commit_matrix_scores {
                    subnet_id: 128001,
                    subnet_epoch: 100,
                    subnet_node_id: 1,
                    commitment: Default::default(),
                },
            ),
            (
                "reveal",
                pallet_network::Call::reveal_matrix_scores {
                    subnet_id: 128001,
                    subnet_epoch: 100,
                    subnet_node_id: 1,
                    scores,
                    salt: [27; 32],
                },
            ),
        ];
        for (name, call) in calls {
            let call = RuntimeCall::Network(call);
            let mut extra = EthExtraImpl::get_eth_extension(0, 0);
            extra.9 = Default::default();
            // Encoding/declared-weight inspection only; this signature is never dispatched.
            let signature: Signature = sp_core::sr25519::Signature::from_raw([0; 64]).into();
            let extrinsic: UncheckedExtrinsic = generic::UncheckedExtrinsic::new_signed(
                call,
                AccountId::new([1; 32]),
                signature,
                extra,
            )
            .into();
            let info = extrinsic.get_dispatch_info();
            let overhead = info
                .extension_weight
                .saturating_add(BlockWeights::get().get(info.class).base_extrinsic);
            assert!(overhead.ref_time() > 0);
            println!(
                "matrix_signed_overhead,{name},{},{},{}",
                overhead.ref_time(),
                overhead.proof_size(),
                extrinsic.encoded_size()
            );
            let booked = info
                .total_weight()
                .saturating_add(limits.get(info.class).base_extrinsic)
                .saturating_add_proof_size(extrinsic.encoded_size() as u64);
            println!(
                "matrix_current_declared,{name},{},{},{}",
                booked.ref_time(),
                booked.proof_size(),
                extrinsic.encoded_size()
            );
        }
    });
}

/// Exercise actual signed admission with the generated Matrix submission weights.
/// This measures charged weight, independently of the Wasm execution benchmarks.
#[test]
fn matrix_current_signed_block_capacity() {
    use pallet_network as n;
    use sp_core::Pair;
    use sp_runtime::{
        traits::{Hash as _, Header as _},
        transaction_validity::{InvalidTransaction, TransactionValidityError},
    };

    for reveal in [false, true] {
        super::npos::ext().execute_with(|| {
            let signer = sp_core::sr25519::Pair::from_string("//Alice", None).unwrap();
            let who = AccountId::from(signer.public());
            let block = n::NETWORK_DESIGNATED_EPOCH_SLOTS;
            let mut parent = H256::repeat_byte(1);
            for number in 1..=block {
                let digest = sp_consensus_babe::digests::PreDigest::SecondaryPlain(
                    sp_consensus_babe::digests::SecondaryPlainPreDigest {
                        authority_index: 0,
                        slot: u64::from(number).into(),
                    },
                );
                Executive::initialize_block(&Header::new(
                    number,
                    H256::zero(),
                    H256::zero(),
                    parent,
                    generic::Digest {
                        logs: vec![DigestItem::PreRuntime(
                            sp_consensus_babe::BABE_ENGINE_ID,
                            digest.encode(),
                        )],
                    },
                ));
                assert_ok!(Executive::apply_extrinsic(
                    generic::UncheckedExtrinsic::new_bare(RuntimeCall::Timestamp(
                        pallet_timestamp::Call::set {
                            now: u64::from(number) * SLOT_DURATION
                        },
                    ))
                    .into(),
                )
                .unwrap());
                if number < block {
                    parent = Executive::finalize_block().hash();
                }
            }
            // Retain actual base/hooks/inherent charges and reserve the complete Network cap.
            System::register_extra_weight_unchecked(
                MaximumHooksWeight::get(),
                DispatchClass::Mandatory,
            );
            let before = System::block_weight().total();
            let subnet = 1;
            let nodes = n::MaxMatrixSubnetNodes::<Runtime>::get();
            n::SubnetsData::<Runtime>::insert(
                subnet,
                n::SubnetData {
                    id: subnet,
                    consensus_mechanism: n::ConsensusMechanism::Matrix,
                    state: n::SubnetState::Active,
                    consensus_eligible_from_subnet_epoch: Some(0),
                    ..Default::default()
                },
            );
            n::SubnetSlot::<Runtime>::insert(subnet, block);
            let members: Vec<_> = (1..=nodes)
                .map(|id| n::SubnetNode {
                    id,
                    validator_id: id,
                    classification: n::SubnetNodeClassification {
                        node_class: n::SubnetNodeClass::Active,
                        start_epoch: 0,
                    },
                })
                .collect();
            let matrix_nodes: Vec<_> = members
                .iter()
                .map(|node| n::MatrixNode {
                    id: node.id,
                    validator_id: node.validator_id,
                })
                .collect();
            let round = n::MatrixRound {
                reputation: n::MatrixReputation::default(),
                voting: n::MatrixVotingParameters::default(),
                start_block: 0,
                reveal_block: if reveal { block } else { block + 10 },
                end_block: block + 20,
                roster_hash: <Runtime as frame_system::Config>::Hashing::hash_of(&matrix_nodes),
                nodes: matrix_nodes,
                immune_nodes: Default::default(),
                stake: n::ConsensusAttestorWeightSnapshot {
                    weights: (1..=nodes).map(|id| (id, 1)).collect(),
                    total_weight: nodes.into(),
                },
                policy: Default::default(),
                parameters: n::MatrixParameters {
                    accuracy_weight: n::PERCENTAGE_FACTOR_U128 / 2,
                    ..n::DefaultMatrixConfig::<Runtime>::get()
                },
            };
            n::MatrixRounds::<Runtime>::insert(subnet, 0, &round);
            for node in members {
                n::SubnetNodesData::<Runtime>::insert(subnet, node.id, &node);
                n::SubnetNodeValidatorId::<Runtime>::insert(subnet, node.id, node.validator_id);
                n::SubnetNodeIdHotkey::<Runtime>::insert(subnet, node.id, &who);
            }
            let mut accepted = 0;
            let mut rejected = false;
            for node in 1..=nodes {
                let scores: n::MatrixScores<Runtime> = (1..=nodes)
                    .filter(|id| *id != node)
                    .map(|subnet_node_id| n::SubnetNodeConsensusData {
                        subnet_node_id,
                        score: n::PERCENTAGE_FACTOR_U128 / 2,
                    })
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap();
                let commitment =
                    Network::matrix_commitment(subnet, 0, node, &round, &scores, &[27; 32]);
                let call = if reveal {
                    n::MatrixCommitments::<Runtime>::insert((subnet, 0, node), commitment);
                    n::Call::reveal_matrix_scores {
                        subnet_id: subnet,
                        subnet_epoch: 0,
                        subnet_node_id: node,
                        scores,
                        salt: [27; 32],
                    }
                } else {
                    n::Call::commit_matrix_scores {
                        subnet_id: subnet,
                        subnet_epoch: 0,
                        subnet_node_id: node,
                        commitment,
                    }
                };
                let call = RuntimeCall::Network(call);
                let mut extra = EthExtraImpl::get_eth_extension(System::account_nonce(&who), 0);
                extra.9 = Default::default();
                let payload = SignedPayload::new(call.clone(), extra.clone()).unwrap();
                let signature = payload.using_encoded(|bytes| signer.sign(bytes));
                let extrinsic: UncheckedExtrinsic = generic::UncheckedExtrinsic::new_signed(
                    call,
                    who.clone(),
                    signature.into(),
                    extra,
                )
                .into();
                // A block builder rolls back runtime API storage changes when it rejects
                // an invalid transaction. Reproduce that boundary for direct Executive calls.
                let result =
                    frame_support::storage::transactional::with_transaction_opaque_err(|| {
                        let result = Executive::apply_extrinsic(extrinsic);
                        if result.is_ok() {
                            frame_support::storage::TransactionOutcome::Commit(result)
                        } else {
                            frame_support::storage::TransactionOutcome::Rollback(result)
                        }
                    })
                    .expect("test transaction layer is available");
                match result {
                    Ok(result) => {
                        assert_ok!(result);
                        accepted += 1;
                    }
                    Err(TransactionValidityError::Invalid(
                        InvalidTransaction::ExhaustsResources,
                    )) => {
                        assert!(!n::MatrixRows::<Runtime>::contains_key((subnet, 0, node)));
                        if !reveal {
                            assert!(!n::MatrixCommitments::<Runtime>::contains_key((
                                subnet, 0, node
                            )));
                        }
                        rejected = true;
                        break;
                    }
                    Err(error) => panic!("unexpected signed Matrix failure: {error:?}"),
                }
            }
            assert!(
                !rejected,
                "one full Matrix round must fit alongside the Network hook reserve"
            );
            assert_eq!(accepted, nodes);
            let after = System::block_weight().total();
            let normal = *System::block_weight().get(DispatchClass::Normal);
            assert!(after.all_lte(BlockWeights::get().max_block));
            assert!(normal.all_lte(
                BlockWeights::get()
                    .get(DispatchClass::Normal)
                    .max_total
                    .unwrap()
            ));
            assert_eq!(System::account_nonce(&who), accepted);
            assert_eq!(
                if reveal {
                    n::MatrixRows::<Runtime>::iter_prefix((subnet, 0)).count()
                } else {
                    n::MatrixCommitments::<Runtime>::iter_prefix((subnet, 0)).count()
                },
                accepted as usize
            );
            println!(
                "matrix_signed_block,{},{accepted},{},{},{},{}",
                if reveal { "reveal" } else { "commit" },
                before.ref_time(),
                before.proof_size(),
                after.ref_time(),
                after.proof_size()
            );
            if reveal {
                n::SlotAssignment::<Runtime>::insert(block, subnet);
                n::TotalSubnetNodes::<Runtime>::insert(subnet, nodes);
                n::TotalAdmittedSubnetNodes::<Runtime>::insert(subnet, nodes);
                let next_block = block + <Runtime as n::Config>::EpochLength::get();
                System::set_block_number(next_block);
                let charged = Network::on_initialize(next_block);
                assert!(charged.all_lte(MaximumHooksWeight::get()));
                assert_eq!(
                    n::MatrixResults::<Runtime>::get(subnet, 0).unwrap().outcome,
                    n::MatrixOutcome::Accepted
                );
                assert_eq!(
                    n::MatrixRounds::<Runtime>::get(subnet, 1)
                        .unwrap()
                        .nodes
                        .len(),
                    nodes as usize
                );
                assert!(n::SubnetNodeElectionSlots::<Runtime>::get(subnet).is_empty());
                assert_eq!(n::TotalSubnetElectableNodes::<Runtime>::get(subnet), 0);
                assert!(n::SubnetNodeQueue::<Runtime>::get(subnet).is_empty());
                // Fixed reservation plus Matrix burn maintenance, not a timed Wasm sample.
                println!(
                    "matrix_current_hook_charge,{nodes},{},{}",
                    charged.ref_time(),
                    charged.proof_size()
                );
            }
        });
    }
}
