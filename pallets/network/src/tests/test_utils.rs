use super::mock::*;
use crate::Event;
pub use crate::NetworkBytes;
use crate::{
    multiaddr::*, AccountSubnetDelegateStakeShares, ActiveOverwatchEpochLengthMultiplier,
    AttestEntry, BootnodePeerIdSubnetNodeId, ClientPeerIdSubnetNodeId, ColdkeyValidatorId,
    ConsensusData, CurrentOverwatchEpoch, DelegateAccount, HotkeyValidatorId, InitialValidatorData,
    MaxAttestationSubnetNodes, MaxMaxRegisteredNodes, MaxOverwatchNodes, MaxSubnets,
    MinSubnetMinStake, MinSubnetNodes, MinSubnetRegistrationEpochs, MultiaddrSubnetNodeId,
    NetworkMaxStakeBalance, NodeSubnetStake, OverwatchCommitCutoffPercent,
    OverwatchEpochLengthMultiplier, OverwatchEpochSnapshot, OverwatchEpochSnapshots,
    OverwatchEpochStartBlock, OverwatchMinStakeBalance, OverwatchNodeIdHotkey,
    OverwatchNodeStakeBalance, OverwatchNodeStakeSnapshot, OverwatchNodeValidatorId,
    OverwatchNodes, OverwatchReveals, OverwatchStakeWeightFactor, OverwatchValidatorWhitelist,
    PeerIdSubnetNodeId, PeerInfo, PendingOverwatchSettlement, PendingOverwatchSettlementData,
    QueuedSubnetNodesData, RegistrationSubnetData, StakeCooldownEpochs, StakeUnbondingLedger,
    SubnetConsensusSubmission, SubnetData, SubnetElectedValidator, SubnetIdFriendlyUid,
    SubnetMaxStakeBalance, SubnetMinStakeBalance, SubnetName, SubnetNode, SubnetNodeClass,
    SubnetNodeClassification, SubnetNodeConsensusData, SubnetNodeElectionSlots, SubnetNodeIdHotkey,
    SubnetNodeQueue, SubnetNodeReputation, SubnetNodeValidatorId, SubnetNodesData, SubnetOwner,
    SubnetRegistrationEpoch, SubnetRegistrationEpochs, SubnetReputation, SubnetSlot, SubnetState,
    SubnetsData, TotalActiveSubnets, TotalAdmittedNodes, TotalAdmittedSubnetNodes, TotalNodes,
    TotalOverwatchNodeStakeBalance, TotalOverwatchNodeUids, TotalOverwatchNodes, TotalStake,
    TotalSubnetDelegateStakeBalance, TotalSubnetNodeUids, TotalSubnetNodes, TotalSubnetStake,
    TotalSubnetUids, TotalValidatorDelegateStakeBalance, TotalValidatorNodes,
    UniqueParamSubnetNodeId, ValidatorColdkey, ValidatorColdkeyHotkey, ValidatorData,
    ValidatorDelegateStakeBalance, ValidatorIdHotkey, ValidatorOverwatchNodeId,
    ValidatorSubnetNodes, ValidatorsData,
};
use crate::{NodeMetadata, SubnetNodeMetadata};
use frame_support::assert_ok;
use frame_support::storage::bounded_vec::BoundedVec;
use frame_support::traits::{Currency, ExistenceRequirement, Hooks};
use frame_support::weights::WeightMeter;
use frame_support::BoundedBTreeMap;
use sp_core::OpaquePeerId as PeerId;
use sp_io::hashing::blake2_128;
use sp_io::hashing::keccak_256;
use sp_runtime::traits::Hash;
use sp_runtime::AccountId32;
use sp_std::collections::btree_map::BTreeMap;
use sp_std::collections::btree_set::BTreeSet;

pub type AccountIdOf<Test> = <Test as frame_system::Config>::AccountId;
pub const PERCENTAGE_FACTOR: u128 = 1_000_000_000_000_000_000_u128;
pub const DEFAULT_SCORE: u128 = PERCENTAGE_FACTOR / 2;
// pub const MAX_SUBNET_NODES: u32 = 254;
pub const DEFAULT_REGISTRATION_BLOCKS: u32 = 130_000;

/// Fund fixture registration separately from the balances reserved for later operations.
pub fn fund_validator_registration(coldkey: &AccountId) {
    let fee = TestEconomics::get().validator_registration_burn;
    let keep_alive = EXISTENTIAL_DEPOSIT.saturating_sub(Balances::free_balance(coldkey));
    let _ = Balances::deposit_creating(coldkey, fee.checked_add(keep_alive).unwrap());
}

pub fn get_elected_subnet_node_id(subnet_id: u32, subnet_epoch: u32) -> Option<u32> {
    SubnetElectedValidator::<Test>::get(subnet_id, subnet_epoch)
        .map(|round| round.validator_subnet_node_id)
}

pub fn insert_elected_subnet_node(subnet_id: u32, subnet_epoch: u32, subnet_node_id: u32) {
    let validator_id =
        SubnetNodeValidatorId::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();

    let round = crate::ElectedConsensusRound {
        validator_subnet_node_id: subnet_node_id,
        validator_id,

        eligible_subnet_node_ids: vec![subnet_node_id],
        eligible_validator_identity_ids: BTreeMap::from([(subnet_node_id, validator_id)]),
        validator_node_stake_balance: NodeSubnetStake::<Test>::get(subnet_node_id, subnet_id),
        policy: Network::attestation_policy_snapshot(subnet_id),
    };
    let weights = Network::snapshot_consensus_voting_weights(
        subnet_id,
        &round.policy,
        &round.eligible_validator_identity_ids,
    );
    crate::SubnetConsensusAttestorWeights::<Test>::insert(subnet_id, subnet_epoch, weights);
    SubnetElectedValidator::<Test>::insert(subnet_id, subnet_epoch, round);
}
pub const DEFAULT_DELEGATE_REWARD_RATE: u128 = PERCENTAGE_FACTOR / 10; // 10%
pub const ALICE_EXPECTED_BALANCE: u128 = 1000000000000000000000000; // 1,000,000
pub fn test_percent(numerator: u128, denominator: u128) -> u128 {
    assert_ne!(denominator, 0);
    Network::percent_div(numerator, denominator)
}

pub fn seed_equal_validator_delegate_stake_for_subnet(subnet_id: u32) {
    let mut validator_ids = BTreeSet::new();

    for subnet_node_id in 1..=TotalSubnetNodes::<Test>::get(subnet_id) {
        if let Some(validator_id) = SubnetNodeValidatorId::<Test>::get(subnet_id, subnet_node_id) {
            validator_ids.insert(validator_id);
        }
    }

    for validator_id in validator_ids {
        let current_stake = ValidatorDelegateStakeBalance::<Test>::get(validator_id);
        if current_stake == 0 {
            ValidatorDelegateStakeBalance::<Test>::insert(validator_id, 1);
            TotalValidatorDelegateStakeBalance::<Test>::mutate(|total| {
                *total = total.saturating_add(1);
            });
        }
    }

    // Real hooks cannot elect before this local marker, so move preparing fixtures to their
    // first live assigned slot. This seeds balances only: it never refreshes an elected round's
    // immutable voting weights, and calls during an already-live round do not move the block.
    if let Some(consensus_eligible_from_subnet_epoch) = SubnetsData::<Test>::get(subnet_id)
        .and_then(|subnet| subnet.consensus_eligible_from_subnet_epoch)
    {
        if Network::get_current_subnet_epoch_as_u32(subnet_id)
            < consensus_eligible_from_subnet_epoch
        {
            set_block_to_subnet_slot_epoch(consensus_eligible_from_subnet_epoch, subnet_id);
        }
    }
}

pub fn account(id: u32) -> AccountIdOf<Test> {
    let hash = keccak_256(&id.to_le_bytes());
    AccountId32::from(hash)
}

pub fn get_alice() -> AccountIdOf<Test> {
    let alice = &account(0);
    let block_number = System::block_number();
    let cost = Network::get_current_registration_cost(block_number);
    if Balances::free_balance(alice) < cost {
        let _ = Balances::deposit_creating(&alice, cost + 500);
    }
    alice.clone()
}

pub fn get_coldkey_n(subnets: u32, max_subnet_nodes: u32, n: u32) -> u32 {
    subnets * max_subnet_nodes + n
}

pub fn get_coldkey(subnets: u32, max_subnet_nodes: u32, n: u32) -> AccountIdOf<Test> {
    account(get_coldkey_n(subnets, max_subnet_nodes, n))
}

pub fn get_hotkey_n(subnets: u32, max_subnet_nodes: u32, max_subnets: u32, n: u32) -> u32 {
    max_subnets * max_subnet_nodes + (subnets * max_subnet_nodes) + n
}

pub fn get_hotkey(
    subnets: u32,
    max_subnet_nodes: u32,
    max_subnets: u32,
    n: u32,
) -> AccountIdOf<Test> {
    account(get_hotkey_n(subnets, max_subnet_nodes, max_subnets, n))
}

pub fn get_peer_id(subnets: u32, max_subnet_nodes: u32, max_subnets: u32, n: u32) -> PeerId {
    peer(max_subnets * max_subnet_nodes + (subnets * max_subnet_nodes) + n)
}

pub fn get_bootnode_peer_id(
    subnets: u32,
    max_subnet_nodes: u32,
    max_subnets: u32,
    n: u32,
) -> PeerId {
    peer(
        (max_subnets * max_subnet_nodes * 2)
            + (max_subnets * max_subnet_nodes + (subnets * max_subnet_nodes) + n),
    )
}

pub fn get_client_peer_id(subnets: u32, max_subnet_nodes: u32, max_subnets: u32, n: u32) -> PeerId {
    peer(
        (max_subnets * max_subnet_nodes * 3)
            + (max_subnets * max_subnet_nodes + (subnets * max_subnet_nodes) + n),
    )
}

pub fn get_overwatch_coldkey(
    max_subnet_nodes: u32,
    max_subnets: u32,
    max_onodes: u32,
    n: u32,
) -> AccountIdOf<Test> {
    // account(max_subnet_nodes*max_subnets*max_subnet_nodes+n)
    account(max_subnets * max_subnet_nodes + max_subnets * max_subnet_nodes + n)
}

pub fn get_overwatch_hotkey(
    max_subnet_nodes: u32,
    max_subnets: u32,
    max_onodes: u32,
    n: u32,
) -> AccountIdOf<Test> {
    // account(max_subnets*max_subnets*max_subnet_nodes+max_subnets+max_subnet_nodes+n)
    account(max_subnets * max_subnet_nodes + max_subnets * max_subnet_nodes + max_onodes + n)
}

// it is possible to use `use libp2p::PeerId;` with `PeerId::random()`
// https://github.com/paritytech/substrate/blob/033d4e86cc7eff0066cd376b9375f815761d653c/frame/node-authorization/src/mock.rs#L90
pub fn peer(id: u32) -> PeerId {
    // let peer_id = format!("12D3KooWD3eckifWpRn9wQpMG9R9hX3sD158z7EqHWmweQAJU5SA{id}");
    let peer_id = format!("QmYyQSo1c1Ym7orWxLYvCrM2EmxFTANf8wXmmE7DWjhx5N{id}");
    PeerId(peer_id.into())
}

pub fn get_min_stake_balance() -> u128 {
    MinSubnetMinStake::<Test>::get()
}

pub fn get_min_overwatch_stake_balance() -> u128 {
    OverwatchMinStakeBalance::<Test>::get()
}

pub fn make_commit(
    node_id: u32,
    subnet_id: u32,
    epoch: u32,
    weight: u128,
    salt: Vec<u8>,
) -> sp_core::H256 {
    Hashing::hash_of(&(
        b"overwatch/subnet-weight/v1",
        node_id,
        subnet_id,
        epoch,
        weight,
        salt,
    ))
}

pub fn get_subnet_id_key_offset(active_subnets: u32) -> u32 {
    active_subnets - <Test as crate::Config>::InitialSubnetUid::get()
}

pub fn get_multiaddr(
    subnet_id: Option<u32>,
    subnet_node_id: Option<u32>,
    offset: Option<u8>,
) -> Option<NetworkBytes<Test>> {
    let ip_append = if let Some(subnet_id) = subnet_id {
        &[127, 0, offset.unwrap_or(0), subnet_id as u8]
    } else {
        &[127, 0, 0, 1]
    };

    let port_append = if let Some(subnet_node_id) = subnet_node_id {
        (30303u16 + subnet_node_id as u16).to_be_bytes()
    } else {
        30303u16.to_be_bytes()
    };

    let peer = PeerId::new([1u8; 32].to_vec());
    let mut bytes = vec![];
    encode_varint(IP4, &mut bytes);
    bytes.extend_from_slice(ip_append);
    encode_varint(TCP, &mut bytes);
    bytes.extend_from_slice(&port_append);
    encode_varint(P2P, &mut bytes);
    encode_varint(peer.0.len() as u64, &mut bytes);
    bytes.extend_from_slice(&peer.0);

    crate::multiaddr::verify(&bytes).unwrap();

    Some(bytes.try_into().expect("bootnode too long"))
}

pub fn build_activated_subnet(
    subnet_name: Vec<u8>,
    start: u32,
    mut end: u32,
    deposit_amount: u128,
    amount: u128,
) {
    let alice = account(0);
    if Balances::free_balance(&alice) == 0 {
        let _ = Balances::deposit_creating(&alice.clone(), ALICE_EXPECTED_BALANCE);
    }

    let epoch_length = EpochLength::get();
    let block_number = System::block_number();
    let epoch = System::block_number().saturating_div(epoch_length);

    let subnets = TotalSubnetUids::<Test>::get() + 1;
    let subnet_id_key_offset = get_subnet_id_key_offset(subnets);
    let max_subnets = MaxSubnets::<Test>::get();
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    let owner_coldkey = account(subnet_id_key_offset * max_subnets * max_subnet_nodes);
    let owner_hotkey = account(subnet_id_key_offset * max_subnets * max_subnet_nodes + 1);

    let cost = Network::get_current_registration_cost(block_number);
    let alice_balance = Balances::free_balance(&alice.clone());
    if alice_balance < cost {
        let _ = Balances::deposit_creating(&alice.clone(), cost + 500);
    }
    assert_ok!(Balances::transfer(
        &alice.clone(),
        &owner_coldkey.clone(),
        cost + 500,
        ExistenceRequirement::KeepAlive,
    ));

    let min_nodes = MinSubnetNodes::<Test>::get();

    if end == 0 {
        end = min_nodes;
    }
    let initial_end = start.saturating_add(
        end.saturating_sub(start)
            .min(<Test as crate::Config>::MaxRegisteredNodesUpperBound::get()),
    );

    let add_subnet_data: RegistrationSubnetData<Test> = default_registration_subnet_data(
        subnet_id_key_offset,
        max_subnet_nodes,
        subnet_name.clone().into(),
        start,
        initial_end,
    );

    // --- Register subnet for activation
    assert_ok!(Network::register_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        100000000000000000000000,
        add_subnet_data,
    ));

    let subnet_id = SubnetName::<Test>::get(subnet_name.clone()).unwrap();
    assert!(subnet_id > 0);
    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();
    assert_eq!(subnet.state, SubnetState::Registered);
    let owner = SubnetOwner::<Test>::get(subnet_id).unwrap();
    assert_eq!(owner, owner_coldkey.clone());

    let friendly_subnet_id = SubnetIdFriendlyUid::<Test>::get(subnet_id).unwrap();
    assert_ne!(friendly_subnet_id, 0);
    assert_eq!(friendly_subnet_id, subnet.friendly_id);

    let epoch_length = EpochLength::get();
    let epoch = System::block_number() / epoch_length;

    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);

    // --- Add subnet nodes
    let block_number = System::block_number();
    let mut amount_staked = 0;
    let burn_amount = Network::calculate_burn_amount(subnet_id);
    for n in start..initial_end {
        let _n = n + 1;

        // Register or get validator first
        let expected_validator_id = _n;
        let coldkey = if let Some(v_coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id)
        {
            v_coldkey
        } else {
            let coldkey = get_coldkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                expected_validator_id,
            );
            let hotkey = get_hotkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );
            let v_reward_rate = test_percent(1, 20); // 5%

            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                v_reward_rate,
                None,
                None
            ));

            coldkey
        };

        let validator_id = ColdkeyValidatorId::<Test>::get(coldkey.clone()).unwrap();

        let peer_id = get_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let bootnode_peer_id =
            get_bootnode_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let client_peer_id =
            get_client_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);

        if Balances::free_balance(&alice.clone()) <= amount {
            let _ = Balances::deposit_creating(&alice.clone(), amount + 500);
        }

        assert_ok!(Balances::transfer(
            &alice.clone(), // alice
            &coldkey.clone(),
            amount + burn_amount + 500,
            ExistenceRequirement::KeepAlive,
        ));
        amount_staked += amount;
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey.clone()),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);

        assert_eq!(
            SubnetNodeValidatorId::<Test>::get(subnet_id, subnet_node_id),
            Some(validator_id)
        );

        // Is activated, registered element is removed
        assert_eq!(
            QueuedSubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id),
            Err(())
        );

        let subnet_node_data = SubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id).unwrap();
        let subnet_node_data_metadata =
            crate::SubnetNodeMetadata::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();
        assert_eq!(subnet_node_data.validator_id, validator_id);

        assert_eq!(
            subnet_node_data_metadata
                .peer_info
                .as_ref()
                .unwrap()
                .peer_id,
            peer_id.clone()
        );

        let multiaddr_subnet_node_id = MultiaddrSubnetNodeId::<Test>::get(
            subnet_id,
            get_multiaddr(Some(subnet_id), Some(subnet_node_id), None).unwrap(),
        );
        assert_eq!(multiaddr_subnet_node_id, subnet_node_id);
        assert_eq!(
            subnet_node_data_metadata.peer_info,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            })
        );

        let bootnode_multiaddr_subnet_node_id = MultiaddrSubnetNodeId::<Test>::get(
            subnet_id,
            get_multiaddr(Some(subnet_id), Some(subnet_node_id), Some(1)).unwrap(),
        );
        assert_eq!(bootnode_multiaddr_subnet_node_id, subnet_node_id);
        assert_eq!(
            subnet_node_data_metadata.bootnode_peer_info,
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            })
        );

        let client_multiaddr_subnet_node_id = MultiaddrSubnetNodeId::<Test>::get(
            subnet_id,
            get_multiaddr(Some(subnet_id), Some(subnet_node_id), Some(2)).unwrap(),
        );
        assert_eq!(client_multiaddr_subnet_node_id, subnet_node_id);
        assert_eq!(
            subnet_node_data_metadata.client_peer_info,
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            })
        );

        // --- Bootstrap nodes are Active before subnet activation
        assert_eq!(
            subnet_node_data.classification.node_class,
            SubnetNodeClass::Active
        );
        assert!(subnet_node_data.has_classification(&SubnetNodeClass::Active, subnet_epoch));

        let subnet_node_account = PeerIdSubnetNodeId::<Test>::get(subnet_id, peer_id.clone());
        assert_eq!(subnet_node_account, subnet_node_id);

        let account_subnet_stake = NodeSubnetStake::<Test>::get(subnet_node_id, subnet_id);
        assert_eq!(account_subnet_stake, amount);

        let mut is_electable = false;
        for node_id in SubnetNodeElectionSlots::<Test>::get(subnet_id).iter() {
            if *node_id == subnet_node_id {
                is_electable = true;
            }
        }
        assert!(is_electable);

        let validator_subnet_nodes = ValidatorSubnetNodes::<Test>::get(validator_id);
        assert!(validator_subnet_nodes
            .get(&subnet_id)
            .unwrap()
            .contains(&subnet_node_id))
    }

    let total_nodes = TotalAdmittedSubnetNodes::<Test>::get(subnet_id);
    assert_eq!(total_nodes, initial_end.saturating_sub(start));

    let slot_list = SubnetNodeElectionSlots::<Test>::get(subnet_id);
    assert_eq!(slot_list.len(), total_nodes as usize);

    let total_subnet_stake = TotalSubnetStake::<Test>::get(subnet_id);
    assert_eq!(total_subnet_stake, amount_staked);

    let total_stake = TotalStake::<Test>::get();
    assert_eq!(total_subnet_stake, amount_staked);

    let delegate_staker_account = 1;
    // Fund above the configured base for the fixture
    let mut min_subnet_delegate_stake = crate::MinSubnetDelegateStakeBalance::<Test>::get();
    min_subnet_delegate_stake = min_subnet_delegate_stake
        + Network::percent_mul(min_subnet_delegate_stake, 10000000000000000);

    if Balances::free_balance(&alice.clone()) <= min_subnet_delegate_stake {
        let _ = Balances::deposit_creating(&alice, min_subnet_delegate_stake + 500);
    }

    assert_ok!(Balances::transfer(
        &alice.clone(), // alice
        &account(delegate_staker_account),
        min_subnet_delegate_stake + 500,
        ExistenceRequirement::KeepAlive,
    ));

    assert_ne!(min_subnet_delegate_stake, u128::MAX);
    // --- Add the minimum required delegate stake balance to activate the subnet
    assert_ok!(Network::add_subnet_delegate_stake(
        RuntimeOrigin::signed(account(delegate_staker_account)),
        subnet_id,
        min_subnet_delegate_stake,
        1,
    ));

    let total_delegate_stake_balance = TotalSubnetDelegateStakeBalance::<Test>::get(subnet_id);
    assert_eq!(total_delegate_stake_balance, min_subnet_delegate_stake);

    let min_registration_epochs = MinSubnetRegistrationEpochs::<Test>::get();
    increase_epochs(min_registration_epochs + 1);

    assert_ok!(Network::activate_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        subnet_id,
    ));

    assert_eq!(
        *network_events().last().unwrap(),
        Event::SubnetActivated {
            subnet_id: subnet_id,
        }
    );

    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();
    assert_eq!(subnet.state, SubnetState::Active);

    // Registration may whitelist at most 64 identities, but an Active subnet can later grow to
    // its full node bound with distinct validators. Build that reachable suffix after activation
    // instead of folding every node onto the initial identities: reward and consensus tests rely
    // on the live validator-identity cardinality, not merely the node count.
    for n in initial_end..end {
        let node_index = n.saturating_add(1);
        let expected_validator_id = node_index;
        let coldkey = if let Some(coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id) {
            coldkey
        } else {
            let coldkey = get_coldkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                expected_validator_id,
            );
            let hotkey = get_hotkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );
            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey,
                test_percent(1, 20),
                None,
                None,
            ));
            coldkey
        };
        let validator_id = ColdkeyValidatorId::<Test>::get(&coldkey).unwrap();
        assert_eq!(validator_id, expected_validator_id);

        let peer_id = get_peer_id(
            subnet_id_key_offset,
            max_subnet_nodes,
            max_subnets,
            node_index,
        );
        let bootnode_peer_id = get_bootnode_peer_id(
            subnet_id_key_offset,
            max_subnet_nodes,
            max_subnets,
            node_index,
        );
        let client_peer_id = get_client_peer_id(
            subnet_id_key_offset,
            max_subnet_nodes,
            max_subnets,
            node_index,
        );
        if Balances::free_balance(&alice) <= amount {
            let _ = Balances::deposit_creating(&alice, amount + 500);
        }
        assert_ok!(Balances::transfer(
            &alice,
            &coldkey,
            amount + burn_amount + 500,
            ExistenceRequirement::KeepAlive,
        ));
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id,
                multiaddr: get_multiaddr(Some(subnet_id), Some(node_index), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id,
                multiaddr: get_multiaddr(Some(subnet_id), Some(node_index), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id,
                multiaddr: get_multiaddr(Some(subnet_id), Some(node_index), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        amount_staked = amount_staked.saturating_add(amount);

        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);
        assert_eq!(subnet_node_id, node_index);
        let queued_node = QueuedSubnetNodesData::<Test>::get(subnet_id, subnet_node_id);
        let current_subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);
        assert!(Network::do_admit_subnet_node(
            &mut WeightMeter::new(),
            subnet_id,
            SubnetState::Active,
            queued_node,
            current_subnet_epoch,
            true,
        ));
        SubnetNodeQueue::<Test>::mutate(subnet_id, |queue| {
            queue.retain(|node| node.id != subnet_node_id)
        });
        assert!(Network::promote_probation_node_to_active(
            subnet_id,
            subnet_node_id,
            current_subnet_epoch,
            &Default::default(),
        ));
    }

    assert_eq!(
        TotalAdmittedSubnetNodes::<Test>::get(subnet_id),
        end.saturating_sub(start)
    );
    assert_eq!(
        TotalSubnetNodes::<Test>::get(subnet_id),
        end.saturating_sub(start)
    );
    assert_eq!(SubnetNodeQueue::<Test>::get(subnet_id).len(), 0);
    assert_eq!(TotalSubnetStake::<Test>::get(subnet_id), amount_staked);
}

pub fn build_activated_subnet_new_excess_subnets(
    subnet_name: Vec<u8>,
    start: u32,
    mut end: u32,
    deposit_amount: u128,
    amount: u128,
    excess: u32,
) {
    let alice = account(0);
    if Balances::free_balance(&alice) == 0 {
        let _ = Balances::deposit_creating(&alice.clone(), ALICE_EXPECTED_BALANCE);
    }

    let epoch_length = EpochLength::get();
    let block_number = System::block_number();
    let epoch = System::block_number().saturating_div(epoch_length);

    let subnets = TotalSubnetUids::<Test>::get() + 1;
    let subnet_id_key_offset = get_subnet_id_key_offset(subnets);
    let max_subnets = MaxSubnets::<Test>::get().saturating_add(excess);
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    let owner_coldkey = account(subnet_id_key_offset * max_subnets * max_subnet_nodes);
    let owner_hotkey = account(subnet_id_key_offset * max_subnets * max_subnet_nodes + 1);

    let cost = Network::get_current_registration_cost(block_number);

    let alice_balance = Balances::free_balance(&alice.clone());
    if alice_balance < cost {
        let _ = Balances::deposit_creating(&alice.clone(), cost + 500);
    }
    assert_ok!(Balances::transfer(
        &alice.clone(),
        &owner_coldkey.clone(),
        cost + 500,
        ExistenceRequirement::KeepAlive,
    ));

    let min_nodes = MinSubnetNodes::<Test>::get();

    if end == 0 {
        end = min_nodes;
    }

    let add_subnet_data: RegistrationSubnetData<Test> = default_registration_subnet_data(
        subnet_id_key_offset,
        max_subnet_nodes,
        subnet_name.clone().into(),
        start,
        end,
    );

    // --- Register subnet for activation
    assert_ok!(Network::register_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        100000000000000000000000,
        add_subnet_data,
    ));

    let subnet_id = SubnetName::<Test>::get(subnet_name.clone()).unwrap();
    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();

    assert_eq!(subnet.state, SubnetState::Registered);
    let owner = SubnetOwner::<Test>::get(subnet_id).unwrap();
    assert_eq!(owner, owner_coldkey.clone());

    let epoch_length = EpochLength::get();
    let epoch = System::block_number() / epoch_length;

    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);

    // --- Add subnet nodes
    let block_number = System::block_number();
    let mut amount_staked = 0;
    let burn_amount = Network::calculate_burn_amount(subnet_id);
    for n in start..end {
        let _n = n + 1;
        let expected_validator_id = bounded_initial_validator_id(start, end, n);
        let coldkey = if let Some(v_coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id)
        {
            v_coldkey
        } else {
            let coldkey = get_coldkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                expected_validator_id,
            );
            let hotkey = get_hotkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );
            let v_reward_rate = test_percent(1, 20); // 5%

            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                v_reward_rate,
                None,
                None
            ));

            coldkey
        };

        let validator_id = ColdkeyValidatorId::<Test>::get(coldkey.clone()).unwrap();

        let peer_id = get_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let bootnode_peer_id =
            get_bootnode_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let client_peer_id =
            get_client_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);

        if Balances::free_balance(&alice.clone()) <= amount {
            let _ = Balances::deposit_creating(&alice.clone(), amount + 500);
        }

        assert_ok!(Balances::transfer(
            &alice.clone(), // alice
            &coldkey.clone(),
            amount + burn_amount + 500,
            ExistenceRequirement::KeepAlive,
        ));
        amount_staked += amount;
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey.clone()),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);

        // Is activated, registered element is removed
        assert_eq!(
            QueuedSubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id),
            Err(())
        );

        let subnet_node_data = SubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id).unwrap();
        let subnet_node_data_metadata =
            crate::SubnetNodeMetadata::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();
        assert_eq!(subnet_node_data.validator_id, validator_id);

        assert_eq!(
            subnet_node_data_metadata
                .peer_info
                .as_ref()
                .unwrap()
                .peer_id,
            peer_id.clone()
        );

        // --- Bootstrap nodes are Active before subnet activation
        assert_eq!(
            subnet_node_data.classification.node_class,
            SubnetNodeClass::Active
        );
        assert!(subnet_node_data.has_classification(&SubnetNodeClass::Active, subnet_epoch));

        let subnet_node_account = PeerIdSubnetNodeId::<Test>::get(subnet_id, peer_id.clone());
        assert_eq!(subnet_node_account, subnet_node_id);

        let account_subnet_stake = NodeSubnetStake::<Test>::get(subnet_node_id, subnet_id);
        assert_eq!(account_subnet_stake, amount);

        let mut is_electable = false;
        for node_id in SubnetNodeElectionSlots::<Test>::get(subnet_id).iter() {
            if *node_id == subnet_node_id {
                is_electable = true;
            }
        }
        assert!(is_electable);

        let validator_subnet_nodes = ValidatorSubnetNodes::<Test>::get(subnet_node_id);
        assert!(validator_subnet_nodes
            .get(&subnet_id)
            .unwrap()
            .contains(&subnet_node_id))
    }

    let total_nodes = TotalAdmittedSubnetNodes::<Test>::get(subnet_id);
    assert_eq!(total_nodes, end);

    let slot_list = SubnetNodeElectionSlots::<Test>::get(subnet_id);
    assert_eq!(slot_list.len(), total_nodes as usize);

    let total_subnet_stake = TotalSubnetStake::<Test>::get(subnet_id);
    assert_eq!(total_subnet_stake, amount_staked);

    let total_stake = TotalStake::<Test>::get();
    assert_eq!(total_subnet_stake, amount_staked);

    let delegate_staker_account = 1;
    // Fund above the configured base for the fixture
    let mut min_subnet_delegate_stake = crate::MinSubnetDelegateStakeBalance::<Test>::get();
    min_subnet_delegate_stake = min_subnet_delegate_stake
        + Network::percent_mul(min_subnet_delegate_stake, 10000000000000000);

    if Balances::free_balance(&alice.clone()) <= min_subnet_delegate_stake {
        let _ = Balances::deposit_creating(&alice, min_subnet_delegate_stake + 500);
    }

    assert_ok!(Balances::transfer(
        &alice.clone(), // alice
        &account(delegate_staker_account),
        min_subnet_delegate_stake + 500,
        ExistenceRequirement::KeepAlive,
    ));

    assert_ne!(min_subnet_delegate_stake, u128::MAX);
    // --- Add the minimum required delegate stake balance to activate the subnet
    assert_ok!(Network::add_subnet_delegate_stake(
        RuntimeOrigin::signed(account(delegate_staker_account)),
        subnet_id,
        min_subnet_delegate_stake,
        1,
    ));

    let total_delegate_stake_balance = TotalSubnetDelegateStakeBalance::<Test>::get(subnet_id);
    assert_eq!(total_delegate_stake_balance, min_subnet_delegate_stake);

    let min_registration_epochs = MinSubnetRegistrationEpochs::<Test>::get();
    increase_epochs(min_registration_epochs + 1);

    assert_ok!(Network::activate_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        subnet_id,
    ));

    assert_eq!(
        *network_events().last().unwrap(),
        Event::SubnetActivated {
            subnet_id: subnet_id,
        }
    );

    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();
    assert_eq!(subnet.state, SubnetState::Active);
}

pub fn build_registered_subnet(
    subnet_name: Vec<u8>,
    start: u32,
    mut end: u32,
    deposit_amount: u128,
    amount: u128,
    delegate_stake_conditional: bool,
    add_subnet_data: Option<RegistrationSubnetData<Test>>,
) {
    let alice = account(0);
    if Balances::free_balance(&alice) == 0 {
        let _ = Balances::deposit_creating(&alice.clone(), ALICE_EXPECTED_BALANCE);
    }

    let epoch_length = EpochLength::get();
    let block_number = System::block_number();
    let epoch = System::block_number().saturating_div(epoch_length);

    // let subnets = TotalActiveSubnets::<Test>::get() + 1;
    let subnets = TotalSubnetUids::<Test>::get() + 1;
    let subnet_id_key_offset = get_subnet_id_key_offset(subnets);

    let max_subnets = MaxSubnets::<Test>::get();
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    let owner_coldkey = account(subnet_id_key_offset * max_subnets * max_subnet_nodes);
    let owner_hotkey = account(subnet_id_key_offset * max_subnets * max_subnet_nodes + 1);

    let cost = Network::get_current_registration_cost(block_number);

    let alice_balance = Balances::free_balance(&alice.clone());
    if alice_balance < cost {
        let _ = Balances::deposit_creating(&alice.clone(), cost + 500);
    }
    assert_ok!(Balances::transfer(
        &alice.clone(),
        &owner_coldkey.clone(),
        cost + 500,
        ExistenceRequirement::KeepAlive,
    ));

    let min_nodes = MinSubnetNodes::<Test>::get();
    let mut initial_coldkeys_end = end;
    if end < min_nodes {
        initial_coldkeys_end = min_nodes;
    }

    let add_subnet_data = if add_subnet_data.is_none() {
        default_registration_subnet_data(
            subnet_id_key_offset,
            max_subnet_nodes,
            subnet_name.clone().into(),
            start,
            initial_coldkeys_end,
        )
    } else {
        add_subnet_data.unwrap()
    };

    // --- Register subnet for activation
    assert_ok!(Network::register_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        100000000000000000000000,
        add_subnet_data,
    ));

    let subnet_id = SubnetName::<Test>::get(subnet_name.clone()).unwrap();
    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();
    assert_eq!(subnet.state, SubnetState::Registered);
    let owner = SubnetOwner::<Test>::get(subnet_id).unwrap();
    assert_eq!(owner, owner_coldkey.clone());

    let epoch_length = EpochLength::get();
    let epoch = System::block_number() / epoch_length;

    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);

    // --- Add subnet nodes
    let block_number = System::block_number();
    let mut amount_staked = 0;
    let burn_amount = Network::calculate_burn_amount(subnet_id);
    for n in start..end {
        let _n = n + 1;

        // Register or get validator first
        let expected_validator_id = bounded_initial_validator_id(start, end, n);
        let coldkey = if let Some(v_coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id)
        {
            v_coldkey
        } else {
            let coldkey = get_coldkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                expected_validator_id,
            );
            let hotkey = get_hotkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );
            let v_reward_rate = test_percent(1, 20); // 5%

            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                v_reward_rate,
                None,
                None
            ));

            coldkey
        };

        let validator_id = ColdkeyValidatorId::<Test>::get(coldkey.clone()).unwrap();

        let peer_id = get_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let bootnode_peer_id =
            get_bootnode_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let client_peer_id =
            get_client_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        if Balances::free_balance(&alice.clone()) <= amount {
            let _ = Balances::deposit_creating(&alice.clone(), amount + 500);
        }

        assert_ok!(Balances::transfer(
            &alice.clone(), // alice
            &coldkey.clone(),
            amount + burn_amount + 500,
            ExistenceRequirement::KeepAlive,
        ));

        amount_staked += amount;
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey.clone()),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);

        assert_eq!(
            SubnetNodeValidatorId::<Test>::get(subnet_id, subnet_node_id),
            Some(validator_id)
        );

        // Is activated, registered element is removed
        assert_eq!(
            QueuedSubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id),
            Err(())
        );

        let subnet_node_data = SubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id).unwrap();
        let subnet_node_data_metadata =
            crate::SubnetNodeMetadata::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();
        assert_eq!(subnet_node_data.validator_id, validator_id);

        assert_eq!(
            subnet_node_data_metadata
                .peer_info
                .as_ref()
                .unwrap()
                .peer_id,
            peer_id.clone()
        );

        // --- Bootstrap nodes are Active before subnet activation
        assert_eq!(
            subnet_node_data.classification.node_class,
            SubnetNodeClass::Active
        );
        assert!(subnet_node_data.has_classification(&SubnetNodeClass::Active, subnet_epoch));

        let subnet_node_account = PeerIdSubnetNodeId::<Test>::get(subnet_id, peer_id.clone());
        assert_eq!(subnet_node_account, subnet_node_id);

        let account_subnet_stake = NodeSubnetStake::<Test>::get(validator_id, subnet_id);
        assert_eq!(account_subnet_stake, amount);

        assert_eq!(
            SubnetNodeElectionSlots::<Test>::get(subnet_id).contains(&subnet_node_id),
            subnet.consensus_mechanism == crate::ConsensusMechanism::Attestation
        );

        let validator_subnet_nodes = ValidatorSubnetNodes::<Test>::get(validator_id);
        assert!(validator_subnet_nodes
            .get(&subnet_id)
            .unwrap()
            .contains(&subnet_node_id))
    }

    let total_nodes = TotalAdmittedSubnetNodes::<Test>::get(subnet_id);
    assert_eq!(total_nodes, end);

    let total_subnet_stake = TotalSubnetStake::<Test>::get(subnet_id);
    assert_eq!(total_subnet_stake, amount_staked);

    let total_stake = TotalStake::<Test>::get();
    assert_eq!(total_subnet_stake, amount_staked);

    if delegate_stake_conditional {
        let delegate_staker_account = 1;
        // Fund above the configured base for the fixture
        let mut min_subnet_delegate_stake = crate::MinSubnetDelegateStakeBalance::<Test>::get();
        min_subnet_delegate_stake = min_subnet_delegate_stake
            + Network::percent_mul(min_subnet_delegate_stake, 10000000000000000);
        if Balances::free_balance(&alice.clone()) <= min_subnet_delegate_stake {
            let _ = Balances::deposit_creating(&alice, min_subnet_delegate_stake + 500);
        }

        assert_ok!(Balances::transfer(
            &alice.clone(), // alice
            &account(delegate_staker_account),
            min_subnet_delegate_stake + 500,
            ExistenceRequirement::KeepAlive,
        ));

        assert_ne!(min_subnet_delegate_stake, u128::MAX);
        // --- Add the minimum required delegate stake balance to activate the subnet
        assert_ok!(Network::add_subnet_delegate_stake(
            RuntimeOrigin::signed(account(delegate_staker_account)),
            subnet_id,
            min_subnet_delegate_stake,
            1,
        ));

        let total_delegate_stake_balance = TotalSubnetDelegateStakeBalance::<Test>::get(subnet_id);
        assert_eq!(total_delegate_stake_balance, min_subnet_delegate_stake);
    }

    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();
    assert_eq!(subnet.state, SubnetState::Registered);
}

pub fn insert_subnet_node(
    validator_id: u32,
    subnet_id: u32,
    coldkey_n: u32,
    hotkey_n: u32,
    peer_n: u32,
    class: SubnetNodeClass,
    start_epoch: u32,
) {
    ensure_test_subnet(subnet_id);
    TotalSubnetNodeUids::<Test>::mutate(subnet_id, |n: &mut u32| *n += 1);
    let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);

    let coldkey = account(coldkey_n);
    let hotkey = account(hotkey_n);
    let peer_id = peer(peer_n);
    let client_peer_id = peer(peer_n);
    let bootnode_peer_id = peer(peer_n);

    if ValidatorColdkey::<Test>::get(validator_id).is_none() {
        manual_insert_validator(validator_id, coldkey_n, hotkey_n);
    }

    // Maintain the validator ownership index used by node allocation and bounded cleanup.
    ValidatorSubnetNodes::<Test>::mutate(validator_id, |node_map| {
        node_map
            .entry(subnet_id)
            .or_insert_with(BTreeSet::new)
            .insert(subnet_node_id);
    });
    TotalValidatorNodes::<Test>::mutate(validator_id, |count| *count = count.saturating_add(1));

    PeerIdSubnetNodeId::<Test>::insert(subnet_id, &peer_id, subnet_node_id);
    BootnodePeerIdSubnetNodeId::<Test>::insert(subnet_id, &bootnode_peer_id, subnet_node_id);
    ClientPeerIdSubnetNodeId::<Test>::insert(subnet_id, &client_peer_id, subnet_node_id);

    let classification: SubnetNodeClassification = SubnetNodeClassification {
        node_class: class,
        start_epoch: start_epoch,
    };

    SubnetNodeMetadata::<Test>::insert(
        subnet_id,
        subnet_node_id,
        NodeMetadata {
            peer_info: Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: None,
            }),
            bootnode_peer_info: None,
            client_peer_info: None,
            unique: None,
            non_unique: None,
        },
    );
    let subnet_node: SubnetNode = SubnetNode {
        id: subnet_node_id,
        validator_id: validator_id,
        classification: classification,
    };

    TotalSubnetNodes::<Test>::mutate(subnet_id, |n: &mut u32| *n += 1);
    TotalNodes::<Test>::mutate(|n: &mut u32| *n += 1);

    SubnetNodeValidatorId::<Test>::insert(subnet_id, subnet_node_id, validator_id);

    if class == SubnetNodeClass::Queued {
        QueuedSubnetNodesData::<Test>::insert(subnet_id, subnet_node_id, &subnet_node);

        SubnetNodeQueue::<Test>::mutate(subnet_id, |nodes| {
            nodes.push(subnet_node.clone());
        });
    } else {
        SubnetNodesData::<Test>::insert(subnet_id, subnet_node.id, &subnet_node);
        // Increase total admitted nodes in subnet
        TotalAdmittedSubnetNodes::<Test>::mutate(subnet_id, |n: &mut u32| *n += 1);

        // Increase total admitted nodes
        TotalAdmittedNodes::<Test>::mutate(|n: &mut u32| *n += 1);

        InitialValidatorData::<Test>::mutate(subnet_id, |maybe_map| {
            let map = maybe_map.get_or_insert_with(BTreeMap::new);
            map.entry(validator_id)
                .and_modify(|count| *count += 1)
                .or_insert(1);
        });
    }
}

pub fn register_queued_subnet_nodes(
    subnet_id: u32,
    start: u32,
    mut end: u32,
    deposit_amount: u128,
    amount: u128,
    use_unique_coldkey: bool, // if to use unique coldkeys for each subnet
) {
    let alice = get_alice();

    let subnet_id_key_offset = get_subnet_id_key_offset(subnet_id);

    let epoch_length = EpochLength::get();
    let block_number = System::block_number();
    let epoch = block_number.saturating_div(epoch_length);

    let min_nodes = MinSubnetNodes::<Test>::get();
    let max_subnets = MaxSubnets::<Test>::get();
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    if end == 0 {
        end = min_nodes;
    }

    let deposit_amount: u128 = MinSubnetMinStake::<Test>::get() + 10000;

    // --- Add subnet nodes
    let block_number = Network::get_current_block_as_u32();
    let mut amount_staked = 0;
    let burn_amount = Network::calculate_burn_amount(subnet_id);
    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);
    for n in start..end {
        let _n = n + 1;
        let expected_validator_id = _n;
        let coldkey = if let Some(v_coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id)
        {
            v_coldkey
        } else {
            let coldkey = get_coldkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                expected_validator_id,
            );
            let hotkey = get_hotkey(
                subnet_id_key_offset,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );
            let v_reward_rate = test_percent(1, 20); // 5%

            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                v_reward_rate,
                None,
                None
            ));

            coldkey
        };

        let validator_id = ColdkeyValidatorId::<Test>::get(coldkey.clone()).unwrap();

        let peer_id = get_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let bootnode_peer_id =
            get_bootnode_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let client_peer_id =
            get_client_peer_id(subnet_id_key_offset, max_subnet_nodes, max_subnets, _n);
        let alice = get_alice();
        assert_ok!(Balances::transfer(
            &alice, // alice
            &coldkey.clone(),
            (deposit_amount + amount + burn_amount + 500)
                .try_into()
                .ok()
                .expect("REASON"),
            ExistenceRequirement::KeepAlive,
        ));

        amount_staked += amount;

        let multiaddr = get_multiaddr(Some(subnet_id), Some(_n), None);
        let unique: Option<NetworkBytes<Test>> = {
            let bytes: Vec<u8> = format!("unique-{}-{}", subnet_id, _n).into();
            Some(bytes.try_into().expect("unique too long"))
        };
        // For non_unique (if applicable)
        let non_unique: Option<NetworkBytes<Test>> = {
            let bytes: Vec<u8> = format!("non-unique-{}-{}", subnet_id, _n).into();
            Some(bytes.try_into().expect("non_unique too long"))
        };

        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey.clone()),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);

        assert_eq!(
            SubnetNodeValidatorId::<Test>::get(subnet_id, subnet_node_id),
            Some(validator_id)
        );

        let subnet_node_data =
            QueuedSubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id).unwrap();
        let subnet_node_data_metadata =
            crate::SubnetNodeMetadata::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();
        assert_eq!(subnet_node_data.validator_id, validator_id);

        assert_eq!(
            subnet_node_data_metadata
                .peer_info
                .as_ref()
                .unwrap()
                .peer_id,
            peer_id.clone()
        );

        // --- Newcomers remain Queued until admission
        assert_eq!(
            subnet_node_data.classification.node_class,
            SubnetNodeClass::Queued
        );
        assert!(subnet_node_data.has_classification(&SubnetNodeClass::Queued, subnet_epoch + 1));

        let peer_subnet_node_account = PeerIdSubnetNodeId::<Test>::get(subnet_id, peer_id.clone());
        assert_eq!(peer_subnet_node_account, subnet_node_id);

        let account_subnet_stake = NodeSubnetStake::<Test>::get(subnet_node_id, subnet_id);
        assert_eq!(account_subnet_stake, amount);

        let mut is_electable = false;
        for node_id in SubnetNodeElectionSlots::<Test>::get(subnet_id).iter() {
            if *node_id == subnet_node_id {
                is_electable = true;
            }
        }
        assert!(!is_electable);

        let validator_subnet_nodes = ValidatorSubnetNodes::<Test>::get(validator_id);
        assert!(validator_subnet_nodes
            .get(&subnet_id)
            .unwrap()
            .contains(&subnet_node_id))
    }
}

pub fn build_queued_subnet_nodes(
    subnet_id: u32,
    start: u32,
    mut end: u32,
    deposit_amount: u128,
    amount: u128,
) {
    let max_subnets = MaxSubnets::<Test>::get();
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();
    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);

    let mut amount_staked = 0;
    let burn_amount = Network::calculate_burn_amount(subnet_id);
    for n in start..end {
        let _n = n + 1;
        let expected_validator_id = _n;
        let coldkey = if let Some(v_coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id)
        {
            v_coldkey
        } else {
            let coldkey = get_coldkey(subnet_id, max_subnet_nodes, expected_validator_id);
            let hotkey = get_hotkey(
                subnet_id,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );
            let v_reward_rate = test_percent(1, 20); // 5%

            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                v_reward_rate,
                None,
                None
            ));

            coldkey
        };

        let validator_id = ColdkeyValidatorId::<Test>::get(coldkey.clone()).unwrap();
        let hotkey = get_hotkey(subnet_id, max_subnet_nodes, max_subnets, _n);
        let peer_id = get_peer_id(subnet_id, max_subnet_nodes, max_subnets, _n);
        let bootnode_peer_id = get_bootnode_peer_id(subnet_id, max_subnet_nodes, max_subnets, _n);
        let client_peer_id = get_client_peer_id(subnet_id, max_subnet_nodes, max_subnets, _n);
        assert_ok!(Balances::transfer(
            &account(0), // alice
            &coldkey.clone(),
            amount + burn_amount + 500,
            ExistenceRequirement::KeepAlive,
        ));
        amount_staked += amount;
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey.clone()),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);
        log::error!("subnet_node_id {:?}", subnet_node_id);

        // Is activated, registered element is removed
        assert_eq!(
            SubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id),
            Err(())
        );

        let subnet_node_data =
            QueuedSubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id).unwrap();
        let subnet_node_data_metadata =
            crate::SubnetNodeMetadata::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();
        assert_eq!(subnet_node_data.validator_id, validator_id);

        assert_eq!(
            subnet_node_data_metadata
                .peer_info
                .as_ref()
                .unwrap()
                .peer_id,
            peer_id.clone()
        );

        // --- Queued while awaiting admission to the active subnet
        assert_eq!(
            subnet_node_data.classification.node_class,
            SubnetNodeClass::Queued
        );
        assert!(subnet_node_data.has_classification(&SubnetNodeClass::Queued, u32::MAX));
        // Check other classifications
        assert!(!subnet_node_data.has_classification(&SubnetNodeClass::Active, u32::MAX));
        assert!(!subnet_node_data.has_classification(&SubnetNodeClass::Probation, u32::MAX));

        let subnet_node_account = PeerIdSubnetNodeId::<Test>::get(subnet_id, peer_id.clone());
        assert_eq!(subnet_node_account, subnet_node_id);

        let account_subnet_stake = NodeSubnetStake::<Test>::get(subnet_node_id, subnet_id);
        assert_eq!(account_subnet_stake, amount);

        let validator_subnet_nodes = ValidatorSubnetNodes::<Test>::get(subnet_node_id);
        assert!(validator_subnet_nodes
            .get(&subnet_id)
            .unwrap()
            .contains(&subnet_node_id))
    }
}

pub fn build_activated_subnet_with_delegator_rewards(
    subnet_name: Vec<u8>,
    start: u32,
    mut end: u32,
    deposit_amount: u128,
    amount: u128,
    delegate_reward_rate: u128,
) {
    let epoch_length = EpochLength::get();
    let block_number = System::block_number();
    let epoch = System::block_number().saturating_div(epoch_length);

    let subnets = TotalActiveSubnets::<Test>::get() + 1;
    let max_subnets = MaxSubnets::<Test>::get();
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    let owner_coldkey = account(subnets * max_subnets * max_subnet_nodes);
    let owner_hotkey = account(subnets * max_subnets * max_subnet_nodes + 1);

    let cost = Network::get_current_registration_cost(block_number);
    let _ = Balances::deposit_creating(&owner_coldkey.clone(), cost + 1000);

    let min_nodes = MinSubnetNodes::<Test>::get();

    if end == 0 {
        end = min_nodes;
    }

    let add_subnet_data: RegistrationSubnetData<Test> = default_registration_subnet_data(
        subnets,
        max_subnet_nodes,
        subnet_name.clone().into(),
        start,
        end,
    );

    // --- Register subnet for activation
    assert_ok!(Network::register_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        100000000000000000000000,
        add_subnet_data,
    ));

    let subnet_id = SubnetName::<Test>::get(subnet_name.clone()).unwrap();
    let subnet = SubnetsData::<Test>::get(subnet_id).unwrap();
    let owner = SubnetOwner::<Test>::get(subnet_id).unwrap();
    assert_eq!(owner, owner_coldkey.clone());

    let epoch_length = EpochLength::get();
    let epoch = System::block_number() / epoch_length;
    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);

    // --- Add subnet nodes
    let block_number = System::block_number();
    let mut amount_staked = 0;
    let burn_amount = Network::calculate_burn_amount(subnet_id);
    for n in start..end {
        let _n = n + 1;
        let expected_validator_id = bounded_initial_validator_id(start, end, n);
        let coldkey = if let Some(v_coldkey) = ValidatorColdkey::<Test>::get(expected_validator_id)
        {
            v_coldkey
        } else {
            let coldkey = get_coldkey(subnets, max_subnet_nodes, expected_validator_id);
            let hotkey = get_hotkey(
                subnets,
                max_subnet_nodes,
                max_subnets,
                expected_validator_id,
            );

            fund_validator_registration(&coldkey);
            assert_ok!(Network::register_validator(
                RuntimeOrigin::signed(coldkey.clone()),
                hotkey.clone(),
                delegate_reward_rate,
                None,
                None
            ));

            coldkey
        };

        let validator_id = ColdkeyValidatorId::<Test>::get(coldkey.clone()).unwrap();

        let peer_id = get_peer_id(subnets, max_subnet_nodes, max_subnets, _n);
        let bootnode_peer_id = get_bootnode_peer_id(subnets, max_subnet_nodes, max_subnets, _n);
        let client_peer_id = get_client_peer_id(subnets, max_subnet_nodes, max_subnets, _n);

        let _ = Balances::deposit_creating(&coldkey.clone(), deposit_amount + burn_amount);
        amount_staked += amount;
        assert_ok!(Network::register_subnet_node(
            RuntimeOrigin::signed(coldkey.clone()),
            validator_id,
            subnet_id,
            None,
            Some(PeerInfo::<Test> {
                peer_id: peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), None),
            }),
            Some(PeerInfo::<Test> {
                peer_id: bootnode_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(1)),
            }),
            Some(PeerInfo::<Test> {
                peer_id: client_peer_id.clone(),
                multiaddr: get_multiaddr(Some(subnet_id), Some(_n), Some(2)),
            }),
            amount,
            None,
            None,
            u128::MAX,
        ));
        let subnet_node_id = TotalSubnetNodeUids::<Test>::get(subnet_id);

        let subnet_node_data = SubnetNodesData::<Test>::try_get(subnet_id, subnet_node_id).unwrap();
        let subnet_node_data_metadata =
            crate::SubnetNodeMetadata::<Test>::get(subnet_id, subnet_node_id).unwrap_or_default();
        assert_eq!(subnet_node_data.validator_id, validator_id);

        assert_eq!(
            subnet_node_data_metadata
                .peer_info
                .as_ref()
                .unwrap()
                .peer_id,
            peer_id.clone()
        );

        // --- Bootstrap nodes are Active before subnet activation
        assert_eq!(
            subnet_node_data.classification.node_class,
            SubnetNodeClass::Active
        );
        assert!(subnet_node_data.has_classification(&SubnetNodeClass::Active, subnet_epoch));

        let subnet_node_account = PeerIdSubnetNodeId::<Test>::get(subnet_id, peer_id.clone());
        assert_eq!(subnet_node_account, subnet_node_id);

        let account_subnet_stake = NodeSubnetStake::<Test>::get(subnet_node_id, subnet_id);
        assert_eq!(account_subnet_stake, amount);
    }

    let total_subnet_stake = TotalSubnetStake::<Test>::get(subnet_id);
    assert_eq!(total_subnet_stake, amount_staked);

    let total_stake = TotalStake::<Test>::get();
    assert_eq!(total_subnet_stake, amount_staked);

    let delegate_staker_account = 1000;
    // Fund above the configured base for the fixture
    let min_subnet_delegate_stake =
        crate::MinSubnetDelegateStakeBalance::<Test>::get() + 100e+18 as u128;

    let _ = Balances::deposit_creating(
        &account(delegate_staker_account),
        min_subnet_delegate_stake + 500,
    );
    // --- Add the minimum required delegate stake balance to activate the subnet
    assert_ok!(Network::add_subnet_delegate_stake(
        RuntimeOrigin::signed(account(delegate_staker_account)),
        subnet_id,
        min_subnet_delegate_stake,
        1,
    ));

    let total_delegate_stake_balance = TotalSubnetDelegateStakeBalance::<Test>::get(subnet_id);
    assert_eq!(total_delegate_stake_balance, min_subnet_delegate_stake);

    let delegate_shares =
        AccountSubnetDelegateStakeShares::<Test>::get(account(delegate_staker_account), subnet_id);
    // 1000 is for inflation attack mitigation
    // assert_eq!(min_subnet_delegate_stake - 1000, delegate_shares);

    // --- Increase epochs to max registration epoch
    let epochs = SubnetRegistrationEpochs::<Test>::get();
    increase_epochs(epochs + 1);

    assert_ok!(Network::activate_subnet(
        RuntimeOrigin::signed(owner_coldkey.clone()),
        subnet_id,
    ));

    increase_epochs(2);

    assert_eq!(
        *network_events().last().unwrap(),
        Event::SubnetActivated {
            subnet_id: subnet_id,
        }
    );
}

pub fn get_initial_coldkeys(
    subnets: u32,
    max_subnet_nodes: u32,
    start: u32,
    end: u32,
) -> BTreeMap<AccountId, u32> {
    let mut whitelist = BTreeMap::new();
    for n in start..end {
        let _n = n + 1;
        let coldkey = get_coldkey(subnets, max_subnet_nodes, _n);
        whitelist.insert(coldkey, 1);
    }
    whitelist
}

pub fn get_initial_validator_ids(
    subnets: u32,
    max_subnet_nodes: u32,
    start: u32,
    end: u32,
) -> BTreeMap<u32, u32> {
    let node_count = end.saturating_sub(start);
    let identity_count =
        node_count.min(<Test as crate::Config>::MaxRegisteredNodesUpperBound::get());
    let mut whitelist = BTreeMap::new();
    for identity_offset in 0..identity_count {
        let registrations = node_count
            .saturating_sub(identity_offset)
            .saturating_add(identity_count.saturating_sub(1))
            / identity_count.max(1);
        whitelist.insert(
            start.saturating_add(identity_offset).saturating_add(1),
            registrations.max(1),
        );
    }
    whitelist
}

fn bounded_initial_validator_id(start: u32, end: u32, node: u32) -> u32 {
    let identity_count = end
        .saturating_sub(start)
        .min(<Test as crate::Config>::MaxRegisteredNodesUpperBound::get());
    assert!(identity_count > 0);
    start
        .saturating_add(node.saturating_sub(start) % identity_count)
        .saturating_add(1)
}

// pub fn get_initial_coldkeys_with_onodes(
//     subnets: u32,
//     max_subnets: u32,
//     max_subnet_nodes: u32,
//     max_onodes: u32,
//     start: u32,
//     end: u32,
//     overwatch_count: u32,
// ) -> BTreeSet<AccountId> {
//     let mut whitelist = BTreeSet::new();
//     for n in start..end + overwatch_count {
//         let _n = n + 1;
//         let mut coldkey = get_coldkey(subnets, max_subnet_nodes, _n);
//         if _n >= end {
//             let o_n = _n - end + 1;
//             coldkey = get_overwatch_coldkey(max_subnet_nodes, max_subnets, max_onodes, o_n);
//         }
//         whitelist.insert(coldkey);
//     }
//     whitelist
// }

pub fn get_initial_coldkeys_with_onodes(
    subnets: u32,
    max_subnets: u32,
    max_subnet_nodes: u32,
    max_onodes: u32,
    start: u32,
    end: u32,
    overwatch_count: u32,
) -> BTreeMap<AccountId, u32> {
    let mut whitelist = BTreeMap::new();
    for n in start..end + overwatch_count {
        let _n = n + 1;
        let mut coldkey = get_coldkey(subnets, max_subnet_nodes, _n);
        if _n >= end {
            let o_n = _n - end + 1;
            coldkey = get_overwatch_coldkey(max_subnet_nodes, max_subnets, max_onodes, o_n);
        }
        whitelist.insert(coldkey, 1);
    }
    whitelist
}

pub fn default_registration_subnet_data(
    subnets: u32,
    max_subnet_nodes: u32,
    name: Vec<u8>,
    start: u32,
    end: u32,
) -> RegistrationSubnetData<Test> {
    let seed_bytes: &[u8] = &name;
    let add_subnet_data = RegistrationSubnetData::<Test> {
        consensus_mechanism: crate::ConsensusMechanism::Attestation,
        name: name.clone(),
        repo: blake2_128(seed_bytes).to_vec(), // must be unique
        description: Vec::new(),
        misc: Vec::new(),
        min_stake: MinSubnetMinStake::<Test>::get(),
        max_stake: NetworkMaxStakeBalance::<Test>::get(),
        delegate_stake_percentage: test_percent(1, 10), // 10%
        initial_validators: get_initial_validator_ids(subnets, max_subnet_nodes, start, end),
        bootnodes: BTreeMap::from([(
            peer(0),
            get_multiaddr(None, None, None).expect("valid multiaddr"),
        )]),
    };
    add_subnet_data
}

pub fn increase_blocks(blocks: u32) {
    let new_block = System::block_number().saturating_add(blocks);
    System::set_block_number(new_block);
    OverwatchEpochStartBlock::<Test>::put(new_block);
}

pub fn increase_epochs(epochs: u32) {
    if epochs == 0 {
        return;
    }

    let block = System::block_number();
    let epoch_length = EpochLength::get();

    let advance_blocks = epoch_length.saturating_mul(epochs);
    let new_block = block.saturating_add(advance_blocks);

    System::set_block_number(new_block);
    // Most unit tests intentionally teleport time without executing each intermediate hook.
    // Re-anchor the unrelated Overwatch clock so the next hook is not treated as a delayed
    // Overwatch rollover. Lifecycle tests drive blocks directly and exercise real rollover.
    OverwatchEpochStartBlock::<Test>::put(new_block);
}

// pub fn increase_subnet_epochs(epochs: u32, subnet_id: u32) {
//   if epochs == 0 {
//       return;
//   }

//   let block = System::block_number();
//   let epoch_length = EpochLength::get();

//   let advance_blocks = epoch_length.saturating_mul(epochs);
//   let new_block = block.saturating_add(advance_blocks);

//   System::set_block_number(new_block);
// }

pub fn set_epoch(epoch: u32, block_offset: u32) {
    let epoch_length = EpochLength::get();
    let block = epoch
        .saturating_mul(epoch_length)
        .saturating_add(block_offset);
    System::set_block_number(block);
    OverwatchEpochStartBlock::<Test>::put(block);
}

pub fn get_epoch() -> u32 {
    let current_block = System::block_number();
    let epoch_length: u32 = EpochLength::get();
    current_block.saturating_div(epoch_length)
}

pub fn set_block_to_subnet_slot_epoch(epoch: u32, subnet_id: u32) {
    let epoch_length = EpochLength::get();
    let slot = SubnetSlot::<Test>::get(subnet_id)
        .expect("SubnetSlot must be assigned before setting block");
    let block = slot + epoch * epoch_length;

    System::set_block_number(block);
    OverwatchEpochStartBlock::<Test>::put(block);
}

/// Establish an anchored Overwatch epoch in fixtures with a static multiplier.
/// Historical epochs with multiplier changes must seed their explicit start block instead.
pub fn set_overwatch_epoch(epoch: u32) {
    let epoch_length = EpochLength::get();
    let multiplier = OverwatchEpochLengthMultiplier::<Test>::get();
    let start_block = epoch
        .saturating_mul(multiplier)
        .saturating_mul(epoch_length);
    System::set_block_number(start_block);
    CurrentOverwatchEpoch::<Test>::put(epoch);
    OverwatchEpochStartBlock::<Test>::put(start_block);
    snapshot_overwatch_epoch();
}

pub fn queue_overwatch_settlement(epoch: u32) {
    let reveal_records = OverwatchReveals::<Test>::iter_prefix(epoch)
        .fold(0u32, |records, (_overwatch_node_id, reveals)| {
            records.saturating_add(reveals.len() as u32)
        });

    seed_overwatch_settlement_snapshot(epoch);
    // These isolated scoring fixtures bypass commit/reveal. Explicitly declare their synthetic
    // submissions complete; lifecycle tests establish eligibility through the actual rollover.
    let eligible = OverwatchEpochSnapshots::<Test>::get(epoch)
        .unwrap()
        .nodes
        .keys()
        .copied()
        .collect::<BTreeSet<_>>();
    crate::OverwatchEpochRevealEligibility::<Test>::insert(
        epoch,
        frame_support::BoundedBTreeSet::<
            u32,
            <Test as crate::Config>::MaxOverwatchNodesUpperBound,
        >::try_from(eligible)
        .unwrap(),
    );
    PendingOverwatchSettlement::<Test>::put(PendingOverwatchSettlementData {
        epoch,
        reveal_records,
    });
}

/// Seed opening inputs for isolated settlement fixtures that bypass the epoch lifecycle.
/// Lifecycle tests must seed this before submissions, or advance real hooks to open the epoch.
pub fn seed_overwatch_settlement_snapshot(epoch: u32) {
    let mut nodes = BoundedBTreeMap::<
        u32,
        OverwatchNodeStakeSnapshot,
        <Test as crate::Config>::MaxOverwatchNodesUpperBound,
    >::new();

    let revealing_node_ids = OverwatchReveals::<Test>::iter_prefix(epoch)
        .filter_map(|(overwatch_node_id, reveals)| {
            (!reveals.is_empty()).then_some(overwatch_node_id)
        })
        .collect::<BTreeSet<_>>();

    for overwatch_node_id in revealing_node_ids {
        if !OverwatchNodes::<Test>::contains_key(overwatch_node_id) {
            continue;
        }
        let Some(validator_id) = OverwatchNodeValidatorId::<Test>::get(overwatch_node_id) else {
            continue;
        };
        if ValidatorOverwatchNodeId::<Test>::get(validator_id) != Some(overwatch_node_id) {
            continue;
        }

        nodes
            .try_insert(
                overwatch_node_id,
                OverwatchNodeStakeSnapshot {
                    stake: OverwatchNodeStakeBalance::<Test>::get(overwatch_node_id),
                },
            )
            .expect("test Overwatch node snapshot fits the runtime upper bound");
    }

    let multiplier = ActiveOverwatchEpochLengthMultiplier::<Test>::get();
    OverwatchEpochSnapshots::<Test>::insert(
        epoch,
        OverwatchEpochSnapshot::<Test> {
            stake_weight_factor: OverwatchStakeWeightFactor::<Test>::get(),
            reward_budget: OVERWATCH_EPOCH_EMISSIONS.saturating_mul(multiplier as u128),
            nodes,
        },
    );
}

/// Explicitly open the current synthetic fixture epoch using its configured cohort.
pub fn snapshot_overwatch_epoch() {
    let snapshot = Network::capture_overwatch_epoch_snapshot(
        ActiveOverwatchEpochLengthMultiplier::<Test>::get(),
    )
    .unwrap();
    crate::OverwatchEpochSnapshots::<Test>::insert(CurrentOverwatchEpoch::<Test>::get(), snapshot);
}

/// Declare a participant in a low-level commit/reveal fixture without running registration.
pub fn seed_overwatch_epoch_eligibility(node_id: u32) {
    let epoch = CurrentOverwatchEpoch::<Test>::get();
    let mut snapshot = crate::OverwatchEpochSnapshots::<Test>::get(epoch).unwrap_or_else(|| {
        Network::capture_overwatch_epoch_snapshot(
            ActiveOverwatchEpochLengthMultiplier::<Test>::get(),
        )
        .unwrap()
    });
    snapshot
        .nodes
        .try_insert(
            node_id,
            crate::OverwatchNodeStakeSnapshot {
                stake: OverwatchNodeStakeBalance::<Test>::get(node_id),
            },
        )
        .unwrap();
    crate::OverwatchEpochSnapshots::<Test>::insert(epoch, snapshot);
}

pub fn set_block_to_overwatch_reveal_block(epoch: u32) {
    assert_eq!(CurrentOverwatchEpoch::<Test>::get(), epoch);
    let epoch_length = EpochLength::get();
    let multiplier = OverwatchEpochLengthMultiplier::<Test>::get();
    let cutoff_percentage = OverwatchCommitCutoffPercent::<Test>::get();
    let overwatch_epoch_length = epoch_length.saturating_mul(multiplier);
    let block_increase_cutoff =
        Network::percent_mul(overwatch_epoch_length as u128, cutoff_percentage);
    System::set_block_number(
        OverwatchEpochStartBlock::<Test>::get().saturating_add(block_increase_cutoff as u32),
    );
}

pub fn set_block_to_overwatch_commit_block(epoch: u32) {
    assert_eq!(CurrentOverwatchEpoch::<Test>::get(), epoch);
    System::set_block_number(OverwatchEpochStartBlock::<Test>::get());
}

// pub fn get_subnet_node_consensus_data(
//   subnets: u32,
//   max_subnet_nodes: u32,
//   start: u32,
//   end: u32
// ) -> Vec<SubnetNodeConsensusData> {
//   // initialize peer consensus data array
//   let mut subnet_node_data: Vec<SubnetNodeConsensusData> = Vec::new();
//   for n in start+1..end+1 {
//     let peer_subnet_node_data: SubnetNodeConsensusData = SubnetNodeConsensusData {
//       peer_id: peer(subnets*max_subnet_nodes+n),
//       score: DEFAULT_SCORE,
//     };

//     subnet_node_data.push(peer_subnet_node_data);
//   }
//   subnet_node_data
// }

pub fn get_subnet_node_consensus_data(
    subnets: u32,
    max_subnet_nodes: u32,
    start: u32,
    end: u32,
) -> Vec<SubnetNodeConsensusData> {
    // initialize peer consensus data array
    let mut subnet_node_data: Vec<SubnetNodeConsensusData> = Vec::new();
    for n in start..end {
        let peer_subnet_node_data: SubnetNodeConsensusData = SubnetNodeConsensusData {
            subnet_node_id: n + 1,
            score: DEFAULT_SCORE,
        };

        subnet_node_data.push(peer_subnet_node_data);
    }
    subnet_node_data
}

pub fn get_subnet_node_consensus_data_with_custom_score(
    subnets: u32,
    max_subnet_nodes: u32,
    start: u32,
    end: u32,
    score: u128,
) -> Vec<SubnetNodeConsensusData> {
    let mut subnet_node_data: Vec<SubnetNodeConsensusData> = Vec::new();
    for n in start..end {
        let peer_subnet_node_data: SubnetNodeConsensusData = SubnetNodeConsensusData {
            subnet_node_id: n + 1,
            score: score,
        };

        subnet_node_data.push(peer_subnet_node_data);
    }
    subnet_node_data
}

pub fn get_simulated_consensus_data(subnet_id: u32, node_count: u32) -> ConsensusData<Test> {
    let mut attests = BTreeMap::new();
    let mut data = Vec::new();

    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    let block_number = Network::get_current_block_as_u32();
    let epoch_length = EpochLength::get();
    let epoch = Network::get_current_block_as_u32() / epoch_length;

    for n in 0..node_count {
        // let node_id = subnet_id*max_subnet_nodes+n+1;
        let node_id = subnet_id * max_subnet_nodes - max_subnet_nodes + n + 1;

        // Simulate some score and block number
        let score = 1e+18 as u128;

        attests.insert(
            node_id,
            AttestEntry::<Test> {
                block: block_number,
                attestor_progress: 0,
                reward_factor: Network::percentage_factor_as_u128(),
                data: None,
            },
        );
        data.push(SubnetNodeConsensusData {
            subnet_node_id: node_id,
            score,
        });
    }

    let admitted_subnet_nodes: Vec<crate::ConsensusSubnetNode> =
        Network::get_admitted_classified_subnet_nodes(
            subnet_id,
            &SubnetNodeClass::Probation,
            epoch,
        )
        .iter()
        .map(crate::ConsensusSubnetNode::from)
        .collect();

    let validator_ids = Network::effective_consensus_validator_ids(subnet_id);
    let validator_identity_ids: BTreeMap<u32, u32> = validator_ids
        .iter()
        .filter_map(|subnet_node_id| {
            SubnetNodeValidatorId::<Test>::get(subnet_id, *subnet_node_id)
                .map(|validator_id| (*subnet_node_id, validator_id))
        })
        .collect();

    let weight_sum = data.iter().map(|entry| entry.score).sum();
    let eligible_validator_identity_count = validator_identity_ids
        .values()
        .copied()
        .collect::<BTreeSet<_>>()
        .len() as u32;

    ConsensusData::<Test> {
        validator_id: subnet_id * max_subnet_nodes,
        block: block_number,
        validator_epoch_progress: 0,
        validator_reward_factor: Network::percentage_factor_as_u128(),
        validator_ids,
        validator_identity_ids,
        attests,
        data,
        prioritize_queue_node_id: None,
        remove_queue_node_id: None,
        subnet_nodes: admitted_subnet_nodes,
        args: None,
        weight_sum,
        eligible_validator_identity_count,
    }
}

// check data after adding multiple peers
// each peer must have equal staking amount per subnet
pub fn post_successful_add_subnet_nodes_asserts(
    total_peers: u32,
    stake_per_peer: u128,
    subnet_id: u32,
) {
    let amount_staked = total_peers as u128 * stake_per_peer;
    assert_eq!(Network::total_subnet_stake(subnet_id), amount_staked);
}

pub fn post_remove_unstake_ensures(n: u32, subnet_id: u32) {}

pub fn to_bounded<Len: frame_support::traits::Get<u32>>(s: &str) -> BoundedVec<u8, Len> {
    BoundedVec::try_from(s.as_bytes().to_vec()).expect("String too long")
}

/// Insert Overwatch membership with an optional node hotkey override.
/// `None` leaves the override absent so the validator hotkey is used. Seed stake separately.
pub fn insert_overwatch_node(validator_id: u32, hotkey_n: Option<u32>) -> u32 {
    TotalOverwatchNodeUids::<Test>::mutate(|n: &mut u32| *n += 1);
    let current_uid = TotalOverwatchNodeUids::<Test>::get();

    OverwatchNodes::<Test>::insert(current_uid, ());
    if let Some(hotkey_n) = hotkey_n {
        OverwatchNodeIdHotkey::<Test>::insert(current_uid, account(hotkey_n));
    }
    OverwatchNodeValidatorId::<Test>::insert(current_uid, validator_id);
    ValidatorOverwatchNodeId::<Test>::insert(validator_id, current_uid);
    TotalOverwatchNodes::<Test>::mutate(|n: &mut u32| *n += 1);

    current_uid
}

pub fn set_overwatch_node_stake(overwatch_node_id: u32, amount: u128) {
    // -- increase account staking balance
    OverwatchNodeStakeBalance::<Test>::mutate(overwatch_node_id, |mut n| *n += amount);
    // -- increase total stake
    TotalOverwatchNodeStakeBalance::<Test>::mutate(|mut n| *n += amount);
}

/// Seed a completed assessment for synthetic scoring and rollover fixtures.
pub fn submit_weight(epoch: u32, subnet_id: u32, node_id: u32, weight: u128) {
    // Finalization only counts reveals for live subnets.
    if !SubnetsData::<Test>::contains_key(subnet_id) {
        insert_subnet(subnet_id, SubnetState::Active, 0);
    }
    let hash = Network::hash_overwatch_commitment(node_id, subnet_id, epoch, weight, b"fixture");
    crate::OverwatchCommits::<Test>::mutate(epoch, node_id, |commits| {
        commits.try_insert(subnet_id, hash).unwrap();
    });
    let mut reveals = OverwatchReveals::<Test>::get(epoch, node_id);
    let is_new = !reveals.contains_key(&subnet_id);
    reveals
        .try_insert(subnet_id, weight)
        .expect("test reveal row fits the subnet bound");
    OverwatchReveals::<Test>::insert(epoch, node_id, reveals);
    if is_new && epoch == CurrentOverwatchEpoch::<Test>::get() {
        crate::ActiveOverwatchRevealStats::<Test>::mutate(|stats| {
            let max_records = <Test as crate::Config>::MaxOverwatchNodesUpperBound::get()
                .saturating_mul(<Test as crate::Config>::MaxPhysicalSubnetsUpperBound::get());
            stats.records = stats
                .records
                .checked_add(1)
                .filter(|records| *records <= max_records)
                .expect("test reveal count fits the active-epoch bound");
            match stats.subnet_revealer_counts.get_mut(&subnet_id) {
                Some(count) => *count = count.saturating_add(1),
                None => {
                    stats
                        .subnet_revealer_counts
                        .try_insert(subnet_id, 1)
                        .expect("test revealer-count map fits the subnet bound");
                }
            }
        });
    }
}

pub fn new_subnet_data(id: u32, state: SubnetState, start_epoch: u32) -> SubnetData {
    let consensus_eligible_from_subnet_epoch =
        (state == SubnetState::Active).then_some(start_epoch);

    SubnetData {
        id,
        friendly_id: id,
        name: vec![],
        repo: vec![],
        description: vec![],
        misc: vec![],
        consensus_mechanism: Default::default(),
        state,
        consensus_eligible_from_subnet_epoch,
    }
}

// Helper to set up a subnet in storage
/// Minimal eligible identity roster for fixtures testing activation independently of registration.
pub fn seed_activation_identities(subnet_id: u32) {
    let nodes: Vec<u32> = (1..=MinSubnetNodes::<Test>::get()).collect();
    SubnetNodeElectionSlots::<Test>::insert(subnet_id, &nodes);
    for id in nodes {
        crate::SubnetNodeValidatorId::<Test>::insert(subnet_id, id, id);
        SubnetNodesData::<Test>::insert(
            subnet_id,
            id,
            crate::SubnetNode {
                id,
                validator_id: id,
                classification: crate::SubnetNodeClassification {
                    node_class: SubnetNodeClass::Active,
                    start_epoch: 0,
                },
            },
        );
    }
}

pub fn insert_subnet(id: u32, state: SubnetState, start_epoch: u32) {
    let data = new_subnet_data(id, state, start_epoch);
    SubnetsData::<Test>::insert(id, data);
    crate::SubnetNetFlows::<Test>::insert(
        id,
        crate::SubnetNetFlow {
            epoch: (System::block_number()) / EpochLength::get(),
            flow: Default::default(),
            ema: Default::default(),
        },
    );
}

pub fn insert_subnet_requirements(id: u32) {
    let delegate_staker_account = 1;
    // Fund above the configured base for the fixture
    let mut min_subnet_delegate_stake = crate::MinSubnetDelegateStakeBalance::<Test>::get();
    min_subnet_delegate_stake = min_subnet_delegate_stake
        + Network::percent_mul(min_subnet_delegate_stake, 10000000000000000);
    // let _ = Balances::deposit_creating(&account(delegate_staker_account), min_subnet_delegate_stake+500);
    assert_ok!(Balances::transfer(
        &account(0), // alice
        &account(delegate_staker_account),
        min_subnet_delegate_stake + 500,
        ExistenceRequirement::KeepAlive,
    ));

    assert_ne!(min_subnet_delegate_stake, u128::MAX);
    // --- Add the minimum required delegate stake balance to activate the subnet
    assert_ok!(Network::add_subnet_delegate_stake(
        RuntimeOrigin::signed(account(delegate_staker_account)),
        id,
        min_subnet_delegate_stake,
        1,
    ));

    let total_delegate_stake_balance = TotalSubnetDelegateStakeBalance::<Test>::get(id);
    assert_eq!(total_delegate_stake_balance, min_subnet_delegate_stake);
}

pub fn manual_insert_subnet_node(
    validator_id: u32,
    subnet_id: u32,
    node_id: u32,
    coldkey_n: u32,
    hotkey_n: u32,
    peer_n: u32,
    class: SubnetNodeClass,
    start_epoch: u32,
) {
    SubnetNodeMetadata::<Test>::insert(
        subnet_id,
        node_id,
        NodeMetadata {
            peer_info: Some(PeerInfo::<Test> {
                peer_id: peer(peer_n),
                multiaddr: get_multiaddr(Some(subnet_id), Some(node_id), None),
            }),
            bootnode_peer_info: None,
            client_peer_info: None,
            unique: Some(BoundedVec::new()),
            non_unique: Some(BoundedVec::new()),
        },
    );
    SubnetNodesData::<Test>::insert(
        subnet_id,
        node_id,
        SubnetNode {
            id: node_id,
            validator_id: validator_id,
            classification: SubnetNodeClassification {
                node_class: class,
                start_epoch: start_epoch,
            },
        },
    );
    SubnetNodeIdHotkey::<Test>::insert(subnet_id, node_id, account(hotkey_n));
    PeerIdSubnetNodeId::<Test>::insert(subnet_id, peer(peer_n), node_id);
    BootnodePeerIdSubnetNodeId::<Test>::insert(subnet_id, peer(peer_n), node_id);
}

pub fn manual_insert_validator(validator_id: u32, coldkey_n: u32, hotkey_n: u32) {
    let validator_data: ValidatorData<Test> = ValidatorData::<Test> {
        id: validator_id,
        hotkey: account(hotkey_n),
        delegate_reward_rate: 0,
        last_delegate_reward_rate_update: 0,
        delegate_account: None,
    };

    ValidatorIdHotkey::<Test>::insert(validator_id, account(hotkey_n));
    ValidatorsData::<Test>::insert(validator_id, validator_data);
    ColdkeyValidatorId::<Test>::insert(account(coldkey_n), validator_id);
    ValidatorColdkey::<Test>::insert(validator_id, account(coldkey_n));
    ValidatorColdkeyHotkey::<Test>::insert(account(coldkey_n), account(hotkey_n));
    HotkeyValidatorId::<Test>::insert(account(hotkey_n), validator_id);
}

// Helper to set registration epoch
pub fn set_registration_epoch(id: u32, epoch: u32) {
    SubnetRegistrationEpoch::<Test>::insert(id, epoch);
}

// Helper to set the admitted node count
pub fn set_admitted_nodes(id: u32, count: u32) {
    TotalAdmittedSubnetNodes::<Test>::insert(id, count);
}

// Helper to set delegate stake balance
pub fn set_delegate_stake(id: u32, stake: u128) {
    TotalSubnetDelegateStakeBalance::<Test>::insert(id, stake);
}

// Helper to set reputation
pub fn set_reputation(id: u32, rep: u128) {
    SubnetReputation::<Test>::insert(id, rep);
}

pub fn run_subnet_consensus_step(
    subnet_id: u32,
    prioritize_queue_node_id: Option<u32>,
    remove_queue_node_id: Option<u32>,
) {
    let max_subnets = MaxSubnets::<Test>::get();
    let max_subnet_nodes = MaxAttestationSubnetNodes::<Test>::get();

    let block_number = Network::get_current_block_as_u32();
    let epoch = Network::get_current_epoch_as_u32();

    let subnet_epoch = Network::get_current_subnet_epoch_as_u32(subnet_id);

    let elected_node_id = get_elected_subnet_node_id(subnet_id, subnet_epoch);
    assert!(elected_node_id != None, "Validator is None");
    assert!(elected_node_id != Some(0), "Validator is 0");

    let mut validator_hotkey =
        Network::get_subnet_node_associated_hotkey(subnet_id, elected_node_id.unwrap()).unwrap();

    let total_subnet_nodes = TotalSubnetNodes::<Test>::get(subnet_id);

    let subnet_node_data_vec =
        get_subnet_node_consensus_data(subnet_id, max_subnet_nodes, 0, total_subnet_nodes);

    assert_ok!(Network::propose_attestation(
        RuntimeOrigin::signed(validator_hotkey.clone()),
        subnet_id,
        subnet_node_data_vec.clone(),
        prioritize_queue_node_id,
        remove_queue_node_id,
        None,
        None,
    ));

    let mut attested_nodes = 0;
    let subnet_id_key_offset = get_subnet_id_key_offset(subnet_id);
    for n in 0..total_subnet_nodes {
        let _n = n + 1;
        // Proposal submission already records the elected node's attestation.
        if Some(_n) == elected_node_id {
            continue;
        }
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet_id, _n).unwrap();

        let is_validator = match SubnetNodesData::<Test>::try_get(subnet_id, _n) {
            Ok(subnet_node) => {
                subnet_node.has_classification(&SubnetNodeClass::Active, subnet_epoch)
            }
            Err(()) => false,
        };
        if !is_validator {
            continue;
        }
        attested_nodes += 1;
        assert_ok!(Network::attest(
            RuntimeOrigin::signed(hotkey.clone()),
            subnet_id,
            _n,
            None,
        ));
    }

    let submission = SubnetConsensusSubmission::<Test>::get(subnet_id, subnet_epoch).unwrap();
    assert_eq!(submission.attests.len(), attested_nodes as usize + 1);
    assert_ne!(submission.attests.len(), 0);

    for n in 0..total_subnet_nodes {
        let _n = n + 1;
        let hotkey = Network::get_subnet_node_associated_hotkey(subnet_id, _n).unwrap();

        let is_validator = match SubnetNodesData::<Test>::try_get(subnet_id, _n) {
            Ok(subnet_node) => {
                subnet_node.has_classification(&SubnetNodeClass::Active, subnet_epoch)
            }
            Err(()) => false,
        };
        if !is_validator {
            continue;
        }

        let subnet_node_id = _n;

        if _n == elected_node_id.unwrap() {
            assert_ne!(submission.attests.get(&(subnet_node_id)), None);
            assert_eq!(
                submission.attests.get(&(subnet_node_id)).unwrap().block,
                System::block_number()
            );
        } else {
            assert_ne!(submission.attests.get(&(subnet_node_id)), None);
            assert_eq!(
                submission.attests.get(&(subnet_node_id)).unwrap().block,
                System::block_number()
            );
        }
    }
}

pub fn prepare_overwatch_validator(validator_id: u32) {
    OverwatchValidatorWhitelist::<Test>::insert(validator_id, ());

    // Tests often advance time directly without running hooks. Establish a live, anchored
    // Overwatch epoch alongside the explicit whitelist fixture.
    if CurrentOverwatchEpoch::<Test>::get() == 0 {
        CurrentOverwatchEpoch::<Test>::put(1);
    }
    OverwatchEpochStartBlock::<Test>::put(System::block_number());
}

/// Complete only removed-subnet garbage collection; unrelated individual-node jobs are untouched.
pub fn drain_removed_subnets() {
    for _ in 0..10_000 {
        if crate::RemovedSubnetCleanupQueue::<Test>::iter_keys()
            .next()
            .is_none()
        {
            return;
        }
        Network::cleanup_removed_subnets(&mut WeightMeter::new());
    }
    panic!("removed-subnet cleanup did not converge");
}

/// Minimal live parent for unit fixtures that construct operational nodes without registration.
pub fn ensure_test_subnet(subnet_id: u32) {
    SubnetsData::<Test>::mutate_exists(subnet_id, |subnet| {
        if subnet.is_none() {
            *subnet = Some(SubnetData {
                id: subnet_id,
                state: SubnetState::Active,
                consensus_eligible_from_subnet_epoch: Some(0),
                ..Default::default()
            });
        }
    });
}
