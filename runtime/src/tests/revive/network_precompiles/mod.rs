//! Tests enter through the real Revive engine and runtime dispatch filter.
use super::*;
use ::network_precompiles::{abi, addresses, convert};
use pallet_network as n;
use pallet_revive::{
    precompiles::alloy::sol_types::{SolCall, SolValue},
    TransactionLimits,
};

fn address(id: u16) -> H160 {
    H160(addresses::address(id))
}
fn setup() -> AccountId {
    initialize_block();
    map_alice();
    AccountId::from(alice().public())
}
fn read<C: SolCall>(id: u16, call: C) -> C::Return {
    let result = Revive::bare_call(
        RuntimeOrigin::signed(AccountId::from(alice().public())),
        address(id),
        U256::zero(),
        TransactionLimits::WeightAndDeposit {
            weight_limit: CONTRACT_WEIGHT,
            deposit_limit: TENSOR,
        },
        call.abi_encode(),
        &Default::default(),
    );
    let output = result.result.expect("query executes");
    assert!(!output.did_revert(), "query reverted: {:?}", output.data);
    C::abi_decode_returns(&output.data).expect("valid Solidity return ABI")
}
fn registration(hotkey: u8) -> abi::IValidators::registerValidatorCall {
    abi::IValidators::registerValidatorCall {
        hotkey: [hotkey; 32].into(),
        delegateRewardRate: 0,
        delegateAccount: Default::default(),
        identity: Default::default(),
    }
}
fn invoke<C: SolCall>(id: u16, call: C) -> sp_runtime::DispatchOutcome {
    native_call(contract_call(address(id), 0, call.abi_encode()))
}

fn fund_identity_registration(coldkey: &AccountId) {
    assert_ok!(native_call(
        pallet_balances::Call::transfer_keep_alive {
            dest: coldkey.clone(),
            value: crate::tokenomics::POLICY
                .network
                .validator_registration_burn
                + EXISTENTIAL_DEPOSIT,
        }
        .into()
    ));
}

fn maximum_validator_identity() -> abi::OptionalIdentity {
    let bytes = abi::OptionalBytes {
        present: true,
        value: vec![1; <Runtime as n::Config>::MaxVectorLength::get() as usize].into(),
    };
    let url = abi::OptionalBytes {
        present: true,
        value: vec![2; <Runtime as n::Config>::MaxUrlLength::get() as usize].into(),
    };
    let social = abi::OptionalBytes {
        present: true,
        value: vec![3; <Runtime as n::Config>::MaxSocialIdLength::get() as usize].into(),
    };
    abi::OptionalIdentity {
        present: true,
        value: abi::Identity {
            name: bytes.clone(),
            url: url.clone(),
            image: url.clone(),
            discord: social.clone(),
            x: social.clone(),
            telegram: social,
            github: url.clone(),
            huggingFace: url,
            description: bytes.clone(),
            misc: bytes,
        },
    }
}

#[test]
fn validator_identity_registration_burns_the_same_amount_natively_and_through_precompile() {
    for precompile in [false, true] {
        crate::tests::npos::ext().execute_with(|| {
            let coldkey = setup();
            let balance_before = Balances::free_balance(&coldkey);
            let issuance_before = Balances::total_issuance();
            let burn = crate::tokenomics::POLICY
                .network
                .validator_registration_burn;
            assert!(burn > 0);

            if precompile {
                // Call the real engine without an outer transaction fee so the identity
                // burn can be checked exactly, independently of dispatch weight pricing.
                let result = Revive::bare_call(
                    RuntimeOrigin::signed(coldkey.clone()),
                    address(addresses::VALIDATORS),
                    U256::zero(),
                    TransactionLimits::WeightAndDeposit {
                        weight_limit: CONTRACT_WEIGHT,
                        deposit_limit: TENSOR,
                    },
                    registration(42).abi_encode(),
                    &Default::default(),
                );
                assert!(!result.result.expect("precompile executes").did_revert());
            } else {
                assert_ok!(Network::register_validator(
                    RuntimeOrigin::signed(coldkey.clone()),
                    AccountId::new([42; 32]),
                    0,
                    None,
                    None,
                ));
            }

            assert_eq!(Balances::free_balance(&coldkey), balance_before - burn);
            assert_eq!(Balances::total_issuance(), issuance_before - burn);
            assert!(n::ColdkeyValidatorId::<Runtime>::contains_key(&coldkey));
        });
    }
}

#[test]
fn direct_native_and_precompile_registration_have_identical_network_state_and_events() {
    let execute = |precompile: bool| {
        crate::tests::npos::ext().execute_with(|| {
            let who = setup();
            let identity = maximum_validator_identity();
            if precompile {
                let mut call = registration(42);
                call.identity = identity.clone();
                assert_ok!(invoke(addresses::VALIDATORS, call));
            } else {
                assert_ok!(Network::register_validator(
                    RuntimeOrigin::signed(who.clone()),
                    AccountId::new([42; 32]),
                    0,
                    None,
                    convert::identity::<Runtime>(&identity).unwrap()
                ));
            }
            let id = n::ColdkeyValidatorId::<Runtime>::get(&who).unwrap();
            let events: Vec<_> = System::events()
                .into_iter()
                .filter_map(|e| match e.event {
                    RuntimeEvent::Network(event) => Some(event.encode()),
                    _ => None,
                })
                .collect();
            (
                id,
                n::ValidatorsData::<Runtime>::get(id).encode(),
                n::ValidatorMetadata::<Runtime>::get(id).encode(),
                n::ValidatorColdkey::<Runtime>::get(id),
                events,
            )
        })
    };
    assert_eq!(execute(false), execute(true));
}

#[test]
fn validator_metadata_contract_updates_and_reads_preserve_optional_identity() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        assert_ok!(invoke(addresses::VALIDATORS, registration(42)));
        let id = n::ColdkeyValidatorId::<Runtime>::get(&who).unwrap();
        let core = n::ValidatorsData::<Runtime>::get(id).encode();
        for identity in [
            maximum_validator_identity(),
            abi::OptionalIdentity {
                present: true,
                value: Default::default(),
            },
            Default::default(),
        ] {
            assert_ok!(invoke(
                addresses::VALIDATORS,
                abi::IValidators::updateValidatorIdentityCall {
                    validatorId: id,
                    identity: identity.clone()
                }
            ));
            assert_eq!(n::ValidatorsData::<Runtime>::get(id).encode(), core);
            assert_eq!(
                n::ValidatorMetadata::<Runtime>::get(id),
                convert::identity::<Runtime>(&identity).unwrap()
            );
            let by_id = read(
                addresses::VALIDATORS,
                abi::IValidators::getValidatorCall { validatorId: id },
            );
            let by_coldkey = read(
                addresses::VALIDATORS,
                abi::IValidators::getValidatorByColdkeyCall {
                    accountId: convert::account_out(who.clone()),
                },
            );
            let by_hotkey = read(
                addresses::VALIDATORS,
                abi::IValidators::getValidatorByHotkeyCall {
                    accountId: [42; 32].into(),
                },
            );
            assert!(by_id.exists && by_coldkey.exists && by_hotkey.exists);
            for returned in [
                by_id.info.identity,
                by_coldkey.info.identity,
                by_hotkey.info.identity,
            ] {
                assert_eq!(returned.abi_encode_params(), identity.abi_encode_params());
            }
        }
    });
}

/// Forward calldata to a precompile, propagating revert data. No Solidity compiler required.
fn forwarder(id: u16, opcode: u8, revert_after: bool) -> Vec<u8> {
    let mut code = vec![
        0x36, 0x60, 0, 0x60, 0, 0x37, 0x60, 0, 0x60, 0, 0x36, 0x60, 0,
    ];
    if opcode == 0xf1 {
        code.extend([0x60, 0]);
    }
    code.push(0x73);
    code.extend(addresses::address(id));
    code.extend([0x5a, opcode, 0x15, 0x60, 0, 0x57]);
    let jump_pos = code.len() - 2;
    code.extend([
        0x3d,
        0x60,
        0,
        0x60,
        0,
        0x3e,
        0x3d,
        0x60,
        0,
        if revert_after { 0xfd } else { 0xf3 },
    ]);
    code[jump_pos] = code.len() as u8;
    code.extend([0x5b, 0x3d, 0x60, 0, 0x60, 0, 0x3e, 0x3d, 0x60, 0, 0xfd]);
    evm_init(&code)
}

#[test]
fn contract_is_the_network_caller_and_outer_reverts_undo_network_changes() {
    for revert_after in [false, true] {
        crate::tests::npos::ext().execute_with(|| {
            let who = setup();
            let contract = deploy(forwarder(addresses::VALIDATORS, 0xf1, revert_after));
            let account = Mapper::to_account_id(&contract);
            fund_identity_registration(&account);
            let balance_before = Balances::free_balance(&account);
            let result = native_call(contract_call(contract, 0, registration(43).abi_encode()));
            assert_eq!(result.is_ok(), !revert_after);
            let expected_burn = if revert_after {
                0
            } else {
                crate::tokenomics::POLICY
                    .network
                    .validator_registration_burn
            };
            assert_eq!(
                Balances::free_balance(&account),
                balance_before - expected_burn
            );
            assert_eq!(
                n::ColdkeyValidatorId::<Runtime>::contains_key(&account),
                !revert_after
            );
            assert!(!n::ColdkeyValidatorId::<Runtime>::contains_key(&who));
            assert_eq!(
                n::HotkeyValidatorId::<Runtime>::contains_key(AccountId::new([43; 32])),
                !revert_after
            );
        });
    }
}

#[test]
fn static_delegate_nonpayable_malformed_and_unknown_calls_cannot_mutate() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        for opcode in [0xfa, 0xf4] {
            let contract = deploy(forwarder(addresses::VALIDATORS, opcode, false));
            fund_identity_registration(&Mapper::to_account_id(&contract));
            assert!(
                native_call(contract_call(contract, 0, registration(44).abi_encode())).is_err()
            );
            assert!(!n::ColdkeyValidatorId::<Runtime>::contains_key(
                Mapper::to_account_id(&contract)
            ));
        }
        assert!(native_call(contract_call(
            address(addresses::VALIDATORS),
            TENSOR,
            registration(44).abi_encode()
        ))
        .is_err());
        for data in [
            vec![],
            vec![0xff; 4],
            registration(44).abi_encode()[..15].to_vec(),
        ] {
            assert!(native_call(contract_call(address(addresses::VALIDATORS), 0, data)).is_err());
        }
        assert!(!n::ColdkeyValidatorId::<Runtime>::contains_key(who));
    });
}

#[test]
fn both_pause_mechanisms_and_low_gas_block_network_dispatch() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        n::NetworkPaused::<Runtime>::put(true);
        assert!(invoke(addresses::VALIDATORS, registration(45)).is_err());
        n::NetworkPaused::<Runtime>::put(false);
        assert_ok!(TxPause::pause(
            RuntimeOrigin::root(),
            (
                b"Network".to_vec().try_into().unwrap(),
                b"register_validator".to_vec().try_into().unwrap()
            )
        ));
        assert!(invoke(addresses::VALIDATORS, registration(45)).is_err());
        assert_ok!(TxPause::unpause(
            RuntimeOrigin::root(),
            (
                b"Network".to_vec().try_into().unwrap(),
                b"register_validator".to_vec().try_into().unwrap()
            )
        ));
        let result = Revive::bare_call(
            RuntimeOrigin::signed(who.clone()),
            address(addresses::VALIDATORS),
            U256::zero(),
            TransactionLimits::WeightAndDeposit {
                weight_limit: Weight::from_parts(1, 1),
                deposit_limit: TENSOR,
            },
            registration(45).abi_encode(),
            &Default::default(),
        );
        assert!(result.result.is_err());
        assert!(!n::ColdkeyValidatorId::<Runtime>::contains_key(who));
        assert_ok!(invoke(addresses::VALIDATORS, registration(45)));
    });
}

#[test]
fn read_abis_preserve_missing_records_retained_stake_and_pool_generations() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        assert!(
            !read(
                addresses::VALIDATORS,
                abi::IValidators::getValidatorCall { validatorId: 42 }
            )
            .exists
        );
        assert!(
            !read(
                addresses::SUBNETS,
                abi::ISubnets::getSubnetCall { subnetId: 42 }
            )
            .exists
        );
        assert!(
            !read(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::getSubnetNodeCall {
                    subnetId: 42,
                    subnetNodeId: 7
                }
            )
            .exists
        );
        assert!(
            !read(
                addresses::CONSENSUS,
                abi::IConsensus::getConsensusRoundCall {
                    subnetId: 42,
                    subnetEpoch: 0
                }
            )
            .exists
        );
        assert!(
            !read(
                addresses::CONSENSUS,
                abi::IConsensus::getEpochStatusCall { subnetId: 42 }
            )
            .exists
        );
        assert!(
            !read(
                addresses::OVERWATCH,
                abi::IOverwatch::getOverwatchNodeCall {
                    overwatchNodeId: 42
                }
            )
            .exists
        );
        n::NodeSubnetStake::<Runtime>::insert(7, 42, 123u128);
        assert_eq!(
            read(
                addresses::STAKING,
                abi::IStaking::getNodeStakeCall {
                    subnetId: 42,
                    subnetNodeId: 7
                }
            ),
            123
        );
        n::AccountSubnetDelegateStakeShares::<Runtime>::insert(&who, 42, 987u128);
        n::AccountSubnetDelegateStakeGeneration::<Runtime>::insert(&who, 42, 1u64);
        n::SubnetDelegatePoolGeneration::<Runtime>::insert(42, 2u64);
        let call = abi::IStaking::getSubnetPoolCall {
            subnetId: 42,
            accountId: convert::account_out(who.clone()),
        };
        assert_eq!(read(addresses::STAKING, call.clone()).accountShares, 0);
        n::AccountSubnetDelegateStakeGeneration::<Runtime>::insert(&who, 42, 2u64);
        assert_eq!(read(addresses::STAKING, call).accountShares, 987);
        assert_ok!(invoke(addresses::VALIDATORS, registration(46)));
        let info = read(
            addresses::VALIDATORS,
            abi::IValidators::getValidatorByColdkeyCall {
                accountId: convert::account_out(who.clone()),
            },
        );
        assert!(info.exists);
        assert_eq!(info.info.coldkey, convert::account_out(who));
    });
}

#[test]
fn collection_limits_and_duplicate_maps_fail_before_dispatch() {
    assert!(convert::validators::<Runtime>(&[
        abi::U32Entry { key: 1, value: 2 },
        abi::U32Entry { key: 1, value: 3 }
    ])
    .is_err());
    assert!(
        convert::metadata::<Runtime>(&vec![0; NetworkMaxVectorLength::get() as usize + 1]).is_err()
    );
    assert!(convert::validator_args::<Runtime>(&abi::OptionalBytes {
        present: true,
        value: vec![0; NetworkValidatorArgsLimit::get() as usize + 1].into()
    })
    .is_err());
}

#[test]
fn pvm_contract_can_call_a_network_precompile_as_its_own_account() {
    use polkavm_common::{
        program::{asm, InstructionSetKind, Reg},
        writer::ProgramBlobBuilder,
    };
    crate::tests::npos::ext().execute_with(|| {
        setup();
        let input = registration(47).abi_encode();
        let base = 0x10000u64; // PolkaVM's read-only data starts after its guard page.
        let mut data = addresses::address(addresses::VALIDATORS).to_vec();
        data.extend([0xff; 32]);
        data.extend([0; 32]);
        data.extend(&input);
        let mut blob = ProgramBlobBuilder::new(InstructionSetKind::ReviveV1);
        blob.add_import(b"call");
        blob.add_export_by_basic_block(0, b"deploy");
        blob.add_export_by_basic_block(1, b"call");
        blob.set_ro_data_size(data.len() as u32);
        blob.set_ro_data(data);
        blob.set_code(
            &[
                asm::ret(),
                asm::load_imm64(Reg::A0, base),
                asm::load_imm64(Reg::A1, u64::MAX),
                asm::load_imm64(Reg::A2, u64::MAX),
                asm::load_imm64(Reg::A3, ((base + 20) << 32) | (base + 52)),
                asm::load_imm64(Reg::A4, ((input.len() as u64) << 32) | (base + 84)),
                asm::load_imm64(Reg::A5, u64::MAX),
                asm::ecalli(0),
                asm::ret(),
            ],
            &[],
        );
        let contract = deploy(blob.into_vec().unwrap());
        fund_identity_registration(&Mapper::to_account_id(&contract));
        assert_ok!(native_call(contract_call(contract, 0, vec![])));
        let id = n::ColdkeyValidatorId::<Runtime>::get(Mapper::to_account_id(&contract))
            .expect("PVM caller owns validator");
        assert_eq!(
            n::ValidatorsData::<Runtime>::get(id).hotkey,
            AccountId::new([47; 32])
        );
    });
}

#[test]
fn permission_failures_do_not_reassign_validator_ownership() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        assert_ok!(invoke(addresses::VALIDATORS, registration(48)));
        let id = n::ColdkeyValidatorId::<Runtime>::get(&who).unwrap();
        let contract = deploy(forwarder(addresses::VALIDATORS, 0xf1, false));
        let update = abi::IValidators::updateValidatorColdkeyCall {
            validatorId: id,
            newColdkey: [49; 32].into(),
        };
        assert!(native_call(contract_call(contract, 0, update.abi_encode())).is_err());
        assert_eq!(n::ValidatorColdkey::<Runtime>::get(id), Some(who));
        assert_eq!(
            n::ColdkeyValidatorId::<Runtime>::get(AccountId::new([49; 32])),
            None
        );
    });
}

#[test]
fn every_mutation_selector_routes_to_its_declared_native_call_index() {
    macro_rules! routes {
        ($domain:ident, $interface:ident, $calls:ident; $($call:ident => $index:expr),+ $(,)?) => {
            $( {
                use pallet_revive::precompiles::alloy::sol_types::SolInterface;
                let wire=abi::$interface::$call::default().abi_encode();
                let decoded=abi::$interface::$calls::abi_decode_validate(&wire).unwrap();
                let call=::network_precompiles::$domain::to_call::<Runtime>(&decoded).unwrap().expect("mutation");
                assert_eq!(call.encode()[0],$index,stringify!($call));
            } )+
        };
    }
    routes!(validators, IValidators, IValidatorsCalls;
        registerValidatorCall => 0,
        updateValidatorColdkeyCall => 1,
        updateValidatorHotkeyCall => 2,
        updateValidatorDelegateRewardRateCall => 3,
        updateValidatorDelegateAccountCall => 4,
        updateValidatorIdentityCall => 5,
        setValidatorNodeDelegateStakeWeightsCall => 172,
    );
    routes!(subnets, ISubnets, ISubnetsCalls;
        ownerSetMatrixVotingParametersCall => 197,
        ownerSetMatrixReputationCall => 192,
        ownerSetMatrixNodeImmunityEpochsCall => 196,
        registerSubnetCall => 6,
        activateSubnetCall => 7,
        ownerDeactivateSubnetCall => 10,
        ownerUpdateNameCall => 11,
        ownerUpdateRepoCall => 12,
        ownerUpdateDescriptionCall => 13,
        ownerUpdateMiscCall => 14,
        ownerUpdateChurnLimitCall => 15,
        ownerUpdateChurnLimitMultiplierCall => 16,
        ownerUpdateRegistrationQueueEpochsCall => 17,
        ownerUpdateProbationRoundsCall => 19,
        ownerUpdateSubnetNodeMinWeightDecreaseReputationThresholdCall => 27,
        ownerUpdateMinSubnetNodeReputationCall => 28,
        ownerAddOrUpdateInitialValidatorsCall => 29,
        ownerRemoveInitialValidatorsCall => 30,
        ownerUpdateMinMaxStakeCall => 33,
        ownerUpdateDelegateStakePercentageCall => 34,
        ownerUpdateMaxRegisteredNodesCall => 35,
        transferSubnetOwnershipCall => 36,
        acceptSubnetOwnershipCall => 37,
        ownerAddBootnodeAccessCall => 38,
        ownerRemoveBootnodeAccessCall => 39,
        ownerUpdateTargetNodeRegistrationsPerEpochCall => 40,
        ownerUpdateNodeBurnRateAlphaCall => 41,
        ownerUpdateQueueImmunityEpochsCall => 42,
        updateBootnodesCall => 43,
        ownerUpdateReputationFactorsCall => 169,
        ownerUpdateConsensusValidatorNodeCountDecayCall => 170,
        cancelSubnetOwnershipTransferCall => 178,
        ownerUpdateConsensusValidatorStakeWeightPowerCall => 179,
    );
    routes!(subnet_nodes, ISubnetNodes, ISubnetNodesCalls;
        registerSubnetNodeCall => 44,
        updateNodeHotkeyCall => 45,
        updateNodePeerInfoCall => 46,
        updateNodeBootnodePeerInfoCall => 47,
        updateNodeClientPeerInfoCall => 48,
        updateNodeUniqueCall => 49,
        updateNodeNonUniqueCall => 50,
        removeSubnetNodeCall => 51,
    );
    routes!(staking, IStaking, IStakingCalls;
        addNodeStakeCall => 52,
        removeNodeStakeCall => 53,
        addSubnetDelegateStakeCall => 54,
        swapFromSubnetToSubnetCall => 55,
        transferDelegateStakeCall => 56,
        removeDelegateStakeCall => 57,
        addValidatorDelegateStakeCall => 59,
        transferValidatorDelegateStakeCall => 60,
        removeValidatorDelegateStakeCall => 61,
        swapFromValidatorToValidatorCall => 62,
        swapFromValidatorToSubnetCall => 64,
        swapFromSubnetToValidatorCall => 65,
        updateSwapQueueCall => 66,
        removeDelegateAccountBalanceCall => 67,
        claimUnbondingsCall => 68,
        addOverwatchNodeStakeCall => 77,
        removeOverwatchNodeStakeCall => 78,
    );
    routes!(consensus, IConsensus, IConsensusCalls;
        proposeAttestationCall => 69,
        attestCall => 70,
    );
    routes!(overwatch, IOverwatch, IOverwatchCalls;
        registerOverwatchNodeCall => 71,
        removeOverwatchNodeCall => 72,
        updateOverwatchHotkeyCall => 73,
        setOverwatchNodePeerIdCall => 74,
        commitOverwatchSubnetWeightsCall => 75,
        revealOverwatchSubnetWeightsCall => 76,
    );
}

#[cfg(feature = "runtime-benchmarks")]
#[test]
fn network_precompile_benchmarks_with_production_bounds() {
    struct Timer {
        start: Option<std::time::Instant>,
        elapsed: std::time::Duration,
    }
    impl frame_benchmarking::Recording for Timer {
        fn start(&mut self) {
            self.start = Some(std::time::Instant::now());
        }
        fn stop(&mut self) {
            self.elapsed = self.start.take().unwrap().elapsed();
        }
    }
    for name in [
        "abi_identity",
        "abi_registration",
        "abi_attestation",
        "dispatch_weight_selection",
        "staking_read",
        "validator_read",
        "allocation_read",
        "subnet_read",
        "node_read",
        "consensus_read",
        "overwatch_read",
    ] {
        crate::tests::npos::ext().execute_with(|| {
            let mut timer = Timer {
                start: None,
                elapsed: Default::default(),
            };
            ::network_precompiles::benchmarking::run_case::<Runtime>(name, &mut timer).unwrap();
            println!("network precompile benchmark {name}: {:?}", timer.elapsed);
        });
    }
}

#[test]
fn delegation_enforces_balance_slippage_and_unbonding_maturity() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        assert_ok!(invoke(addresses::VALIDATORS, registration(50)));
        let id = n::ColdkeyValidatorId::<Runtime>::get(&who).unwrap();
        let amount = n::MinDelegateStakeDeposit::<Runtime>::get().max(10 * TENSOR);
        let deposit = abi::IStaking::addValidatorDelegateStakeCall {
            validatorId: id,
            delegateStakeToBeAdded: amount,
            minSharesOut: 1,
        };
        let mut impossible = deposit.clone();
        impossible.minSharesOut = u128::MAX;
        assert!(invoke(addresses::STAKING, impossible).is_err());
        let mut unaffordable = deposit.clone();
        unaffordable.delegateStakeToBeAdded = Balances::free_balance(&who) + TENSOR;
        assert!(invoke(addresses::STAKING, unaffordable).is_err());
        assert_eq!(n::ValidatorDelegateStakeBalance::<Runtime>::get(id), 0);
        assert_ok!(invoke(addresses::STAKING, deposit));
        let shares = Network::current_account_validator_delegate_stake_shares(&who, id);
        assert!(shares > 0);
        assert_ok!(invoke(
            addresses::STAKING,
            abi::IStaking::removeValidatorDelegateStakeCall {
                validatorId: id,
                validatorDelegateStakeSharesToBeRemoved: shares,
                minBalanceOut: 1
            }
        ));
        let ledger = n::StakeUnbondingLedger::<Runtime>::get(&who);
        assert!(!ledger.is_empty());
        assert!(invoke(addresses::STAKING, abi::IStaking::claimUnbondingsCall {}).is_err());
        assert_eq!(n::StakeUnbondingLedger::<Runtime>::get(&who), ledger);
        System::set_block_number(*ledger.keys().max().unwrap());
        assert_ok!(invoke(
            addresses::STAKING,
            abi::IStaking::claimUnbondingsCall {}
        ));
        assert!(n::StakeUnbondingLedger::<Runtime>::get(who).is_empty());
    });
}

#[test]
fn overwatch_contract_hotkey_obeys_commit_reveal_and_pays_for_pays_no_calls() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        let contract = deploy(forwarder(addresses::OVERWATCH, 0xf1, false));
        let mut reg = registration(51);
        reg.hotkey = convert::account_out(Mapper::to_account_id(&contract));
        assert_ok!(invoke(addresses::VALIDATORS, reg));
        let validator_id = n::ColdkeyValidatorId::<Runtime>::get(&who).unwrap();
        n::OverwatchValidatorWhitelist::<Runtime>::insert(validator_id, ());
        n::OverwatchEpochLengthMultiplier::<Runtime>::put(1);
        n::ActiveOverwatchEpochLengthMultiplier::<Runtime>::put(1);
        n::OverwatchCommitCutoffPercent::<Runtime>::put(TENSOR / 2);
        n::OverwatchMinStakeBalance::<Runtime>::put(TENSOR);
        System::set_block_number(EpochLength::get());
        Network::advance_overwatch_epoch(System::block_number());
        Network::calculate_overwatch_rewards();
        assert_eq!(n::CurrentOverwatchEpoch::<Runtime>::get(), 1);
        assert_ok!(invoke(
            addresses::OVERWATCH,
            abi::IOverwatch::registerOverwatchNodeCall {
                stakeToBeAdded: TENSOR
            }
        ));
        let id = n::ValidatorOverwatchNodeId::<Runtime>::get(validator_id).unwrap();
        for subnet_id in 1..=2 {
            n::SubnetsData::<Runtime>::insert(
                subnet_id,
                n::SubnetData {
                    id: subnet_id,
                    ..Default::default()
                },
            );
        }
        let salt: n::OverwatchRevealSalt<Runtime> = vec![1, 2, 3].try_into().unwrap();
        let eligible_epoch = 2;
        let commit = abi::IOverwatch::commitOverwatchSubnetWeightsCall {
            overwatchNodeId: id,
            commitWeights: (1..=2)
                .map(|subnet_id| abi::OverwatchCommit {
                    subnetId: subnet_id,
                    weight: Network::hash_overwatch_commitment(
                        id,
                        subnet_id,
                        eligible_epoch,
                        123,
                        &salt,
                    )
                    .0
                    .into(),
                })
                .collect(),
        };
        let reveal = abi::IOverwatch::revealOverwatchSubnetWeightsCall {
            overwatchNodeId: id,
            reveals: (1..=2)
                .map(|subnet_id| abi::OverwatchReveal {
                    subnetId: subnet_id,
                    weight: 123,
                    salt: vec![1, 2, 3].into(),
                })
                .collect(),
        };
        assert!(native_call(contract_call(contract, 0, reveal.abi_encode())).is_err());
        // The transaction origin is the coldkey, so only the contract hotkey can commit.
        assert!(invoke(addresses::OVERWATCH, commit.clone()).is_err());
        // The contract hotkey is authenticated, but this epoch opened before registration.
        assert!(native_call(contract_call(contract, 0, commit.abi_encode())).is_err());
        System::set_block_number(2 * EpochLength::get());
        Network::advance_overwatch_epoch(System::block_number());
        assert_eq!(n::CurrentOverwatchEpoch::<Runtime>::get(), eligible_epoch);
        assert!(n::OverwatchEpochSnapshots::<Runtime>::get(eligible_epoch)
            .unwrap()
            .nodes
            .contains_key(&id));
        let before = Balances::free_balance(&who);
        assert_ok!(native_call(contract_call(contract, 0, commit.abi_encode())));
        assert!(
            Balances::free_balance(&who) < before,
            "Pays::No must not refund contract gas"
        );
        // A second commit in the correct phase is rejected through the precompile too.
        assert!(native_call(contract_call(contract, 0, commit.abi_encode())).is_err());
        System::set_block_number(2 * EpochLength::get() + EpochLength::get() / 2);
        assert!(native_call(contract_call(contract, 0, commit.abi_encode())).is_err());
        let mut partial = reveal.clone();
        partial.reveals.truncate(1);
        assert!(native_call(contract_call(contract, 0, partial.abi_encode())).is_err());
        assert!(n::OverwatchReveals::<Runtime>::get(eligible_epoch, id).is_empty());
        let mut wrong = reveal.clone();
        wrong.reveals[1].weight = 124;
        assert!(native_call(contract_call(contract, 0, wrong.abi_encode())).is_err());
        assert!(n::OverwatchReveals::<Runtime>::get(eligible_epoch, id).is_empty());
        let before_reveal = Balances::free_balance(&who);
        assert_ok!(native_call(contract_call(contract, 0, reveal.abi_encode())));
        assert!(
            Balances::free_balance(&who) < before_reveal,
            "successful reveal still pays contract gas"
        );
        assert!(native_call(contract_call(contract, 0, reveal.abi_encode())).is_err());
        assert_eq!(
            n::OverwatchReveals::<Runtime>::get(eligible_epoch, id).len(),
            2
        );
        assert_eq!(
            n::OverwatchReveals::<Runtime>::get(eligible_epoch, id).get(&1),
            Some(&123)
        );
    });
}

#[test]
fn static_reads_work_and_nonzero_swap_arguments_survive_abi_conversion() {
    use pallet_revive::precompiles::alloy::sol_types::SolInterface;
    let wire = abi::IStaking::swapFromSubnetToValidatorCall {
        fromSubnetId: 17,
        toValidatorId: 29,
        subnetDelegateStakeSharesToSwap: 123456789123456789,
        minBalanceOut: 10,
        minSharesOut: 11,
        executeBeforeRunningBlock: 900,
    }
    .abi_encode();
    let decoded = abi::IStaking::IStakingCalls::abi_decode_validate(&wire).unwrap();
    let call = ::network_precompiles::staking::to_call::<Runtime>(&decoded)
        .unwrap()
        .unwrap();
    let expected = n::Call::<Runtime>::swap_from_subnet_to_validator {
        from_subnet_id: 17,
        to_validator_id: 29,
        subnet_delegate_stake_shares_to_swap: 123456789123456789,
        min_balance_out: 10,
        min_shares_out: 11,
        execute_before_running_block: 900,
    };
    assert_eq!(call.encode(), expected.encode());
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        n::NodeSubnetStake::<Runtime>::insert(7, 42, 321u128);
        let contract = deploy(forwarder(addresses::STAKING, 0xfa, false));
        let data = abi::IStaking::getNodeStakeCall {
            subnetId: 42,
            subnetNodeId: 7,
        }
        .abi_encode();
        let result = Revive::bare_call(
            RuntimeOrigin::signed(who),
            contract,
            U256::zero(),
            TransactionLimits::WeightAndDeposit {
                weight_limit: CONTRACT_WEIGHT,
                deposit_limit: TENSOR,
            },
            data,
            &Default::default(),
        )
        .result
        .unwrap();
        assert!(!result.did_revert());
        assert_eq!(
            abi::IStaking::getNodeStakeCall::abi_decode_returns(&result.data).unwrap(),
            321
        );
    });
}

#[test]
fn swap_running_clock_and_queue_reads_match_native_storage_across_pause() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        System::set_block_number(1_000);
        n::TotalNetworkPausedBlocks::<Runtime>::put(17);
        let clock = read(addresses::STAKING, abi::IStaking::getRunningBlockCall {});
        assert_eq!(clock, 983);
        let id = n::NextSwapQueueId::<Runtime>::get();
        let balance = n::MinQueuedSwapBalance::<Runtime>::get().max(1);
        n::SwapCallQueue::<Runtime>::insert(
            id,
            n::QueuedSwapItem {
                id,
                call: n::QueuedSwapCall::SwapToSubnetDelegateStake {
                    account_id: who.clone(),
                    to_subnet_id: 7,
                    balance,
                    min_shares_out: 11,
                    execute_before_running_block: u32::MAX,
                },
                queued_at_running_block: clock,
                execute_after_blocks: 20,
            },
        );
        let item = n::SwapCallQueue::<Runtime>::get(id).unwrap();
        let info = read(addresses::STAKING, abi::IStaking::getQueuedSwapCall { id });
        assert!(info.exists);
        assert_eq!(info.info.queuedAtRunningBlock, clock);
        assert_eq!(info.info.executeAfterBlocks, item.execute_after_blocks);
        assert_eq!(convert::queued_swap(&info.info.call).unwrap(), item.call);

        assert_ok!(Network::do_pause());
        System::set_block_number(2_000);
        // Query through STATICCALL to verify that the clock remains a read-only view while paused.
        let contract = deploy(forwarder(addresses::STAKING, 0xfa, false));
        let result = Revive::bare_call(
            RuntimeOrigin::signed(who),
            contract,
            U256::zero(),
            TransactionLimits::WeightAndDeposit {
                weight_limit: CONTRACT_WEIGHT,
                deposit_limit: TENSOR,
            },
            abi::IStaking::getRunningBlockCall {}.abi_encode(),
            &Default::default(),
        )
        .result
        .unwrap();
        assert!(!result.did_revert());
        assert_eq!(
            abi::IStaking::getRunningBlockCall::abi_decode_returns(&result.data).unwrap(),
            clock
        );
        assert_ok!(Network::do_unpause());
        assert_eq!(
            read(addresses::STAKING, abi::IStaking::getRunningBlockCall {}),
            clock
        );
        assert_eq!(n::SwapCallQueue::<Runtime>::get(id), Some(item));
        System::set_block_number(2_001);
        assert_eq!(
            read(addresses::STAKING, abi::IStaking::getRunningBlockCall {}),
            clock + 1
        );
    });
}

mod arguments;

#[test]
fn invalid_abi_is_metered_and_returns_shared_revert_strings() {
    use pallet_revive::precompiles::alloy::sol_types::{Revert, SolError};
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        let call = |data| {
            Revive::bare_call(
                RuntimeOrigin::signed(who.clone()),
                address(addresses::VALIDATORS),
                U256::zero(),
                TransactionLimits::WeightAndDeposit {
                    weight_limit: CONTRACT_WEIGHT,
                    deposit_limit: TENSOR,
                },
                data,
                &Default::default(),
            )
        };
        let small = call(vec![0xff; 4]);
        let large = call(vec![0xff; 4096]);
        assert!(large.weight_consumed.ref_time() > small.weight_consumed.ref_time());
        for (result, reason) in [
            (small, "Network: unknown selector"),
            (large, "Network: unknown selector"),
            (call(vec![]), "Network: malformed ABI"),
            (
                call(registration(42).abi_encode()[..15].to_vec()),
                "Network: malformed ABI",
            ),
        ] {
            let output = result.result.unwrap();
            assert!(output.did_revert());
            assert_eq!(Revert::abi_decode(&output.data).unwrap().reason, reason);
        }
    });
}

#[test]
fn scalar_reads_do_not_pay_for_unrelated_collection_decoding() {
    crate::tests::npos::ext().execute_with(|| {
        let who = setup();
        let measure = |data| {
            let result = Revive::bare_call(
                RuntimeOrigin::signed(who.clone()),
                address(addresses::STAKING),
                U256::zero(),
                TransactionLimits::WeightAndDeposit {
                    weight_limit: CONTRACT_WEIGHT,
                    deposit_limit: TENSOR,
                },
                data,
                &Default::default(),
            );
            assert!(!result.result.unwrap().did_revert());
            result.weight_consumed
        };
        let scalar = measure(
            abi::IStaking::getNodeStakeCall {
                subnetId: 1,
                subnetNodeId: 1,
            }
            .abi_encode(),
        );
        let ledger = measure(
            abi::IStaking::getUnbondingsCall {
                accountId: convert::account_out(who.clone()),
            }
            .abi_encode(),
        );
        assert!(scalar.ref_time() < ledger.ref_time());
        assert!(scalar.proof_size() < ledger.proof_size());
    });
}

#[test]
fn initial_validator_removal_uses_the_registered_node_bound() {
    let max = <Runtime as n::Config>::MaxRegisteredNodesUpperBound::get();
    assert!(convert::validator_set::<Runtime>(&(0..max).collect::<Vec<_>>()).is_ok());
    assert!(convert::validator_set::<Runtime>(&(0..=max).collect::<Vec<_>>()).is_err());
}

fn node_metadata_contract_fixture(immediate: bool) -> (AccountId, u32) {
    let who = setup();
    assert_ok!(Network::register_validator(
        RuntimeOrigin::signed(who.clone()),
        AccountId::new([42; 32]),
        0,
        None,
        None
    ));
    let validator = n::ColdkeyValidatorId::<Runtime>::get(&who).unwrap();
    n::SubnetsData::<Runtime>::insert(
        1,
        n::SubnetData {
            id: 1,
            state: if immediate {
                n::SubnetState::Registered
            } else {
                n::SubnetState::Active
            },
            ..Default::default()
        },
    );
    n::SubnetSlot::<Runtime>::insert(1, 3);
    n::SubnetOwner::<Runtime>::insert(1, &who);
    if immediate {
        n::NodeRegistrationInitialValidatorIds::<Runtime>::insert(
            1,
            std::collections::BTreeMap::from([(validator, 1)]),
        );
    }
    (who, validator)
}

fn contract_node_metadata(seed: u8) -> (abi::OptionalPeerInfo, abi::OptionalBytes) {
    use n::utilities::multiaddr::{encode_varint, DNS4, P2P};
    let mut id = vec![b'a'; 128];
    id[..2].copy_from_slice(b"Qm");
    id[2] = seed;
    let mut address = Vec::new();
    encode_varint(DNS4, &mut address);
    encode_varint(889, &mut address);
    address.extend(vec![b'a'; 889]);
    encode_varint(P2P, &mut address);
    encode_varint(128, &mut address);
    address.extend(&id);
    (
        abi::OptionalPeerInfo {
            present: true,
            value: abi::PeerInfo {
                peerId: id.into(),
                multiaddr: abi::OptionalBytes {
                    present: true,
                    value: address.into(),
                },
            },
        },
        abi::OptionalBytes {
            present: true,
            value: vec![seed; 1024].into(),
        },
    )
}

#[test]
fn node_metadata_native_and_contract_registration_and_reads_agree() {
    for immediate in [false, true] {
        let execute = |contract: bool| {
            crate::tests::npos::ext().execute_with(|| {
                let (who, validator) = node_metadata_contract_fixture(immediate);
                let (peer, unique) = contract_node_metadata(61);
                let (bootnode, _) = contract_node_metadata(62);
                let (client, _) = contract_node_metadata(63);
                let call = abi::ISubnetNodes::registerSubnetNodeCall {
                    validatorId: validator,
                    subnetId: 1,
                    hotkey: Default::default(),
                    peerInfo: peer.clone(),
                    bootnodePeerInfo: bootnode.clone(),
                    clientPeerInfo: client.clone(),
                    stakeToBeAdded: n::MinSubnetMinStake::<Runtime>::get(),
                    unique: unique.clone(),
                    nonUnique: unique.clone(),
                    maxBurnAmount: u128::MAX,
                };
                if contract {
                    assert_ok!(invoke(addresses::SUBNET_NODES, call));
                } else {
                    assert_ok!(Network::register_subnet_node(
                        RuntimeOrigin::signed(who),
                        validator,
                        1,
                        None,
                        convert::peer_info::<Runtime>(&peer).unwrap(),
                        convert::peer_info::<Runtime>(&bootnode).unwrap(),
                        convert::peer_info::<Runtime>(&client).unwrap(),
                        n::MinSubnetMinStake::<Runtime>::get(),
                        convert::network_bytes::<Runtime>(&unique).unwrap(),
                        convert::network_bytes::<Runtime>(&unique).unwrap(),
                        u128::MAX
                    ));
                }
                let node = n::TotalSubnetNodeUids::<Runtime>::get(1);
                let info = read(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::getSubnetNodeCall {
                        subnetId: 1,
                        subnetNodeId: node,
                    },
                );
                assert!(info.exists);
                assert_eq!(
                    info.info.peerInfo.abi_encode_params(),
                    peer.abi_encode_params()
                );
                assert_eq!(
                    info.info.bootnodePeerInfo.abi_encode_params(),
                    bootnode.abi_encode_params()
                );
                assert_eq!(
                    info.info.clientPeerInfo.abi_encode_params(),
                    client.abi_encode_params()
                );
                assert_eq!(
                    info.info.unique.abi_encode_params(),
                    unique.abi_encode_params()
                );
                let associated = read(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::getAssociatedValidatorCall {
                        subnetId: 1,
                        subnetNodeId: node,
                    },
                );
                assert!(associated.present);
                assert_eq!(associated.value, validator);
                let events: Vec<_> = System::events()
                    .into_iter()
                    .filter_map(|e| match e.event {
                        RuntimeEvent::Network(event) => Some(event.encode()),
                        _ => None,
                    })
                    .collect();
                (
                    n::SubnetNodesData::<Runtime>::try_get(1, node)
                        .ok()
                        .encode(),
                    n::QueuedSubnetNodesData::<Runtime>::try_get(1, node)
                        .ok()
                        .encode(),
                    n::SubnetNodeMetadata::<Runtime>::get(1, node).encode(),
                    n::SubnetNodeQueue::<Runtime>::get(1).encode(),
                    events,
                )
            })
        };
        assert_eq!(execute(false), execute(true));
    }
}

#[test]
fn contract_node_metadata_updates_preserve_optional_values_and_operational_state() {
    for immediate in [false, true] {
        crate::tests::npos::ext().execute_with(|| {
            let (_, validator) = node_metadata_contract_fixture(immediate);
            assert_ok!(invoke(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::registerSubnetNodeCall {
                    validatorId: validator,
                    subnetId: 1,
                    stakeToBeAdded: n::MinSubnetMinStake::<Runtime>::get(),
                    maxBurnAmount: u128::MAX,
                    ..Default::default()
                }
            ));
            let node = n::TotalSubnetNodeUids::<Runtime>::get(1);
            let before = (
                n::SubnetNodesData::<Runtime>::get(1, node),
                n::QueuedSubnetNodesData::<Runtime>::get(1, node),
                n::SubnetNodeQueue::<Runtime>::get(1),
            );
            for seed in [61, 71] {
                let (peer, bytes) = contract_node_metadata(seed);
                let (bootnode, _) = contract_node_metadata(seed + 1);
                let (client, _) = contract_node_metadata(seed + 2);
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodePeerInfoCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        newPeerInfo: peer.clone()
                    }
                ));
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodeBootnodePeerInfoCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        newPeerInfo: bootnode.clone()
                    }
                ));
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodeClientPeerInfoCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        newPeerInfo: client.clone()
                    }
                ));
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodeUniqueCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        unique: bytes.clone()
                    }
                ));
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodeNonUniqueCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        nonUnique: bytes.clone()
                    }
                ));
                let result = read(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::getSubnetNodeCall {
                        subnetId: 1,
                        subnetNodeId: node,
                    },
                );
                assert_eq!(
                    result.info.peerInfo.abi_encode_params(),
                    peer.abi_encode_params()
                );
                assert_eq!(
                    result.info.bootnodePeerInfo.abi_encode_params(),
                    bootnode.abi_encode_params()
                );
                assert_eq!(
                    result.info.clientPeerInfo.abi_encode_params(),
                    client.abi_encode_params()
                );
                assert_eq!(
                    result.info.unique.abi_encode_params(),
                    bytes.abi_encode_params()
                );
                assert_eq!(
                    result.info.nonUnique.abi_encode_params(),
                    bytes.abi_encode_params()
                );
            }
            assert_ok!(invoke(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::updateNodePeerInfoCall {
                    subnetId: 1,
                    subnetNodeId: node,
                    newPeerInfo: Default::default()
                }
            ));
            assert_ok!(invoke(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::updateNodeBootnodePeerInfoCall {
                    subnetId: 1,
                    subnetNodeId: node,
                    newPeerInfo: Default::default()
                }
            ));
            assert_ok!(invoke(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::updateNodeClientPeerInfoCall {
                    subnetId: 1,
                    subnetNodeId: node,
                    newPeerInfo: Default::default()
                }
            ));
            for value in [
                abi::OptionalBytes {
                    present: true,
                    value: Default::default(),
                },
                Default::default(),
            ] {
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodeUniqueCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        unique: value.clone()
                    }
                ));
                assert_ok!(invoke(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::updateNodeNonUniqueCall {
                        subnetId: 1,
                        subnetNodeId: node,
                        nonUnique: value.clone()
                    }
                ));
                let result = read(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::getSubnetNodeCall {
                        subnetId: 1,
                        subnetNodeId: node,
                    },
                );
                assert!(result.exists);
                assert_eq!(
                    result.info.unique.abi_encode_params(),
                    value.abi_encode_params()
                );
            }
            assert!(!n::SubnetNodeMetadata::<Runtime>::contains_key(1, node));
            assert_eq!(
                (
                    n::SubnetNodesData::<Runtime>::get(1, node),
                    n::QueuedSubnetNodesData::<Runtime>::get(1, node),
                    n::SubnetNodeQueue::<Runtime>::get(1)
                ),
                before
            );
        });
    }
}

#[test]
fn contract_node_class_codes_match_queued_probation_and_active() {
    crate::tests::npos::ext().execute_with(|| {
        let (who, validator) = node_metadata_contract_fixture(false);
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(who),
            validator,
            1,
            None,
            None,
            None,
            None,
            n::MinSubnetMinStake::<Runtime>::get(),
            None,
            None,
            u128::MAX,
        ));
        let node = n::TotalSubnetNodeUids::<Runtime>::get(1);
        let assert_code = |expected| {
            let result = read(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::getSubnetNodeCall {
                    subnetId: 1,
                    subnetNodeId: node,
                },
            );
            assert!(result.exists);
            let native = Network::rpc_get_subnet_node_info(1, node).unwrap();
            assert_eq!(result.info.nodeClass, expected);
            assert_eq!(
                result.info.nodeClass,
                native.classification.node_class as u8
            );
            assert_eq!(
                result.info.classStartEpoch,
                native.classification.start_epoch
            );
        };
        assert_code(0);
        let queued = n::QueuedSubnetNodesData::<Runtime>::get(1, node);
        let epoch =
            queued.classification.start_epoch + n::SubnetNodeQueueEpochs::<Runtime>::get(1) + 1;
        n::ChurnLimitMultiplier::<Runtime>::insert(1, 1);
        Network::handle_registration_queue(
            &mut frame_support::weights::WeightMeter::new(),
            1,
            epoch,
        );
        assert_code(1);
        // ABI conversion fixture: settlement/promotion is exercised by pallet lifecycle tests.
        n::SubnetNodesData::<Runtime>::mutate(1, node, |data| {
            data.classification = n::SubnetNodeClassification {
                node_class: n::SubnetNodeClass::Active,
                start_epoch: epoch + 2,
            };
        });
        assert_code(2);
    });
}

#[test]
fn contract_withdrawal_survives_subnet_removal_before_and_after_idle_cleanup() {
    for cleanup in [false, true] {
        crate::tests::npos::ext().execute_with(|| {
            let (who, validator) = node_metadata_contract_fixture(false);
            n::TxRateLimit::<Runtime>::put(0);
            let stake = n::MinSubnetMinStake::<Runtime>::get();
            assert_ok!(Network::register_subnet_node(
                RuntimeOrigin::signed(who.clone()),
                validator,
                1,
                None,
                None,
                None,
                None,
                stake,
                None,
                None,
                u128::MAX,
            ));
            let node = n::TotalSubnetNodeUids::<Runtime>::get(1);
            n::PendingQueuedNodeRemovals::<Runtime>::mutate(1, |ids| {
                ids.try_insert(node).unwrap();
            });
            Network::do_remove_subnet(1, n::SubnetRemovalReason::Owner);
            assert!(n::QueuedSubnetNodesData::<Runtime>::contains_key(1, node));
            assert!(
                !read(
                    addresses::SUBNET_NODES,
                    abi::ISubnetNodes::getSubnetNodeCall {
                        subnetId: 1,
                        subnetNodeId: node,
                    }
                )
                .exists
            );
            if cleanup {
                <Network as frame_support::traits::Hooks<BlockNumber>>::on_idle(
                    System::block_number(),
                    frame_support::weights::Weight::MAX,
                );
                assert!(!n::RemovedSubnetCleanupQueue::<Runtime>::contains_key(1));
            }
            let associated = read(
                addresses::SUBNET_NODES,
                abi::ISubnetNodes::getAssociatedValidatorCall {
                    subnetId: 1,
                    subnetNodeId: node,
                },
            );
            assert!(associated.present);
            assert_eq!(associated.value, validator);
            assert_ok!(invoke(
                addresses::STAKING,
                abi::IStaking::removeNodeStakeCall {
                    subnetId: 1,
                    subnetNodeId: node,
                    stakeToBeRemoved: stake,
                }
            ));
            assert_eq!(n::NodeSubnetStake::<Runtime>::get(node, 1), 0);
            assert_eq!(
                n::StakeUnbondingLedger::<Runtime>::get(&who)
                    .values()
                    .map(|entry| entry.network)
                    .sum::<u128>(),
                stake
            );
        });
    }
}

#[test]
fn matrix_owner_reputation_native_and_precompile_match_and_enforce_limits() {
    let execute = |precompile: bool, invalid: u8| {
        crate::tests::npos::ext().execute_with(|| {
            let owner = setup();
            let q = n::PERCENTAGE_FACTOR_U128;
            n::SubnetsData::<Runtime>::insert(
                1,
                n::SubnetData {
                    id: 1,
                    consensus_mechanism: n::ConsensusMechanism::Matrix,
                    ..Default::default()
                },
            );
            n::SubnetSlot::<Runtime>::insert(1, 0);
            n::SubnetOwner::<Runtime>::insert(
                1,
                if invalid == 1 {
                    AccountId::new([7; 32])
                } else {
                    owner.clone()
                },
            );
            let reputation = abi::MatrixReputation {
                reputationGainMinAccuracy: 85 * q / 100,
                reputationGainPeerFactor: 93 * q / 100,
                reputationAccuracyTolerance: 15 * q / 100,
                maxReputationDecrease: if invalid == 2 {
                    11 * q / 100
                } else {
                    7 * q / 100
                },
                maxReputationIncrease: 3 * q / 100,
            };
            let expected = convert::matrix_reputation(&reputation);
            let original = n::SubnetMatrixReputation::<Runtime>::get(1);
            System::reset_events();
            if precompile {
                let call = abi::ISubnets::ownerSetMatrixReputationCall {
                    subnetId: 1,
                    reputation,
                };
                let result = Revive::bare_call(
                    RuntimeOrigin::signed(owner),
                    address(addresses::SUBNETS),
                    U256::zero(),
                    TransactionLimits::WeightAndDeposit {
                        weight_limit: CONTRACT_WEIGHT,
                        deposit_limit: TENSOR,
                    },
                    call.abi_encode(),
                    &Default::default(),
                );
                assert_eq!(
                    result.result.expect("precompile executes").did_revert(),
                    invalid != 0
                );
            } else {
                let result = Network::owner_set_matrix_reputation(
                    RuntimeOrigin::signed(owner),
                    1,
                    convert::matrix_reputation(&reputation),
                );
                assert_eq!(result.is_err(), invalid != 0);
            }
            let stored = n::SubnetMatrixReputation::<Runtime>::get(1);
            assert_eq!(stored, if invalid == 0 { expected } else { original });
            let events: Vec<_> = System::events()
                .into_iter()
                .filter_map(|event| match event.event {
                    RuntimeEvent::Network(value) => Some(value.encode()),
                    _ => None,
                })
                .collect();
            (stored, events)
        })
    };
    for invalid in 0..=2 {
        assert_eq!(execute(false, invalid), execute(true, invalid));
    }
}

#[test]
fn matrix_owner_voting_native_and_precompile_match_and_enforce_limits() {
    let execute = |precompile: bool, invalid: u8| {
        crate::tests::npos::ext().execute_with(|| {
            let owner = setup();
            let q = n::PERCENTAGE_FACTOR_U128;
            n::SubnetsData::<Runtime>::insert(
                1,
                n::SubnetData {
                    id: 1,
                    consensus_mechanism: n::ConsensusMechanism::Matrix,
                    ..Default::default()
                },
            );
            n::SubnetSlot::<Runtime>::insert(1, 0);
            n::SubnetOwner::<Runtime>::insert(
                1,
                if invalid == 1 {
                    AccountId::new([7; 32])
                } else {
                    owner.clone()
                },
            );
            let mut limits = n::MatrixVotingBounds::default();
            limits.max.validator_node_count_decay = q / 2;
            n::MatrixVotingLimits::<Runtime>::put(limits);
            let parameters = abi::MatrixVotingParameters {
                validatorNodeCountDecay: if invalid == 2 { q / 2 + 1 } else { q / 3 },
                validatorStakeWeightPower: q / 4,
            };
            let expected = convert::matrix_voting_parameters(&parameters);
            let original = n::SubnetMatrixVotingParameters::<Runtime>::get(1);
            System::reset_events();
            if precompile {
                let call = abi::ISubnets::ownerSetMatrixVotingParametersCall {
                    subnetId: 1,
                    parameters,
                };
                let result = Revive::bare_call(
                    RuntimeOrigin::signed(owner),
                    address(addresses::SUBNETS),
                    U256::zero(),
                    TransactionLimits::WeightAndDeposit {
                        weight_limit: CONTRACT_WEIGHT,
                        deposit_limit: TENSOR,
                    },
                    call.abi_encode(),
                    &Default::default(),
                );
                assert_eq!(
                    result.result.expect("precompile executes").did_revert(),
                    invalid != 0
                );
            } else {
                let result = Network::owner_set_matrix_voting_parameters(
                    RuntimeOrigin::signed(owner),
                    1,
                    convert::matrix_voting_parameters(&parameters),
                );
                assert_eq!(result.is_err(), invalid != 0);
            }
            let stored = n::SubnetMatrixVotingParameters::<Runtime>::get(1);
            assert_eq!(stored, if invalid == 0 { expected } else { original });
            let events: Vec<_> = System::events()
                .into_iter()
                .filter_map(|event| match event.event {
                    RuntimeEvent::Network(value) => Some(value.encode()),
                    _ => None,
                })
                .collect();
            (stored, events)
        })
    };
    for invalid in 0..=2 {
        assert_eq!(execute(false, invalid), execute(true, invalid));
    }
}

#[test]
fn matrix_owner_immunity_native_and_precompile_match_with_runtime_bounds() {
    let execute = |precompile: bool, value: u32, invalid: u8| {
        crate::tests::npos::ext().execute_with(|| {
            let owner = setup();
            n::SubnetsData::<Runtime>::insert(
                1,
                n::SubnetData {
                    id: 1,
                    consensus_mechanism: if invalid == 2 {
                        n::ConsensusMechanism::Attestation
                    } else {
                        n::ConsensusMechanism::Matrix
                    },
                    ..Default::default()
                },
            );
            n::SubnetOwner::<Runtime>::insert(
                1,
                if invalid == 1 {
                    AccountId::new([7; 32])
                } else {
                    owner.clone()
                },
            );
            let succeeds = invalid == 0 && (1..=100).contains(&value);
            assert_eq!(
                <Runtime as n::Config>::MinMatrixNodeImmunityEpochs::get(),
                1
            );
            assert_eq!(
                <Runtime as n::Config>::MaxMatrixNodeImmunityEpochs::get(),
                100
            );
            assert_eq!(n::SubnetMatrixNodeImmunityEpochs::<Runtime>::get(1), 10);
            System::reset_events();
            if precompile {
                let call =
                    abi::ISubnets::ownerSetMatrixNodeImmunityEpochsCall { subnetId: 1, value };
                let result = Revive::bare_call(
                    RuntimeOrigin::signed(owner),
                    address(addresses::SUBNETS),
                    U256::zero(),
                    TransactionLimits::WeightAndDeposit {
                        weight_limit: CONTRACT_WEIGHT,
                        deposit_limit: TENSOR,
                    },
                    call.abi_encode(),
                    &Default::default(),
                );
                assert_eq!(
                    result.result.expect("precompile executes").did_revert(),
                    !succeeds
                );
            } else {
                assert_eq!(
                    Network::owner_set_matrix_node_immunity_epochs(
                        RuntimeOrigin::signed(owner),
                        1,
                        value
                    )
                    .is_ok(),
                    succeeds
                );
            }
            let stored = n::SubnetMatrixNodeImmunityEpochs::<Runtime>::get(1);
            assert_eq!(stored, if succeeds { value } else { 10 });
            let events: Vec<_> = System::events()
                .into_iter()
                .filter_map(|event| match event.event {
                    RuntimeEvent::Network(value) => Some(value.encode()),
                    _ => None,
                })
                .collect();
            (stored, events)
        })
    };
    for (value, invalid) in [
        (0, 0),
        (1, 0),
        (10, 0),
        (100, 0),
        (101, 0),
        (10, 1),
        (10, 2),
    ] {
        assert_eq!(
            execute(false, value, invalid),
            execute(true, value, invalid)
        );
    }
}

#[test]
fn removed_consensus_update_reverts_even_for_a_registered_subnet_owner() {
    crate::tests::npos::ext().execute_with(|| {
        let owner = setup();
        let subnet = n::SubnetData {
            id: 1,
            consensus_mechanism: n::ConsensusMechanism::Matrix,
            ..Default::default()
        };
        n::SubnetsData::<Runtime>::insert(1, &subnet);
        n::SubnetOwner::<Runtime>::insert(1, &owner);
        // Former selector with ABI-encoded subnet ID 1 and Attestation (0).
        let selector = pallet_revive::keccak_256(b"ownerSetConsensusMechanism(uint32,uint8)");
        let mut input = vec![0u8; 68];
        input[..4].copy_from_slice(&selector[..4]);
        input[35] = 1;
        let result = Revive::bare_call(
            RuntimeOrigin::signed(owner),
            address(addresses::SUBNETS),
            U256::zero(),
            TransactionLimits::WeightAndDeposit {
                weight_limit: CONTRACT_WEIGHT,
                deposit_limit: TENSOR,
            },
            input,
            &Default::default(),
        );
        assert!(result.result.expect("precompile executes").did_revert());
        assert_eq!(n::SubnetsData::<Runtime>::get(1), Some(subnet));
    });
}
