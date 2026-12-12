// Copyright (C) Hypertensor.
// SPDX-License-Identifier: Apache-2.0

// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// 	http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate as pallet_network;
use crate::*;
use frame_support::weights::constants::WEIGHT_REF_TIME_PER_MILLIS;
use frame_support::{
    derive_impl, parameter_types,
    traits::{
        tokens::{PayFromAccount, UnityAssetBalanceConversion},
        Everything,
    },
    weights::Weight,
    PalletId,
};
use frame_system as system;
pub use frame_system::{EnsureRoot, EnsureRootWithSuccess};
use sp_core::{ConstU128, ConstU32, ConstU64, H256, U256};
use sp_runtime::traits::{AccountIdLookup, BlakeTwo256, IdentifyAccount, IdentityLookup, Verify};
use sp_runtime::BuildStorage;
use sp_runtime::MultiSignature;
use sp_runtime::Perbill;
use sp_runtime::Permill;

type UncheckedExtrinsic = frame_system::mocking::MockUncheckedExtrinsic<Test>;
type Block = frame_system::mocking::MockBlockU32<Test>;

frame_support::construct_runtime!(
    pub enum Test
    {
    System: system,
    Timestamp: pallet_timestamp,
    Babe: pallet_babe,
    BabeRandomness: pallet_randomness,
    Balances: pallet_balances,
    Network: pallet_network,
    Collective: pallet_collective::<Instance1>,
    Treasury: pallet_treasury,
    }
);

/// A hash of some data used by the chain.
pub type Hash = H256;

/// The hashing algorithm used by the chain.
pub type Hashing = BlakeTwo256;

// An index to a block.
pub type BlockNumber = u32;

pub type BalanceCall = pallet_balances::Call<Test>;

pub const MILLISECS_PER_BLOCK: u64 = 6000;

// NOTE: Currently it is not possible to change the slot duration after the chain has started.
//       Attempting to do so will brick block production.
pub const SLOT_DURATION: u64 = MILLISECS_PER_BLOCK;

// Time is measured by number of blocks.
pub const MINUTES: BlockNumber = 60_000 / (MILLISECS_PER_BLOCK as BlockNumber);
pub const HOURS: BlockNumber = MINUTES * 60;
pub const DAYS: BlockNumber = HOURS * 24;
pub const YEAR: BlockNumber = DAYS * 365;
pub const BLOCKS_PER_HALVING: BlockNumber = YEAR * 2;
pub const TARGET_MAX_TOTAL_SUPPLY: u128 = 2_800_000_000_000_000_000_000_000;
pub const INITIAL_REWARD_PER_BLOCK: u128 =
    (TARGET_MAX_TOTAL_SUPPLY / 2) / BLOCKS_PER_HALVING as u128;

pub const EPOCH_LENGTH: u32 = 100;
pub const EPOCHS_PER_YEAR: u32 = (YEAR as u32) / EPOCH_LENGTH;

pub const OVERWATCH_YEARLY_EMISSIONS: u128 = 10_000_000_000_000_000_000_000; // 10,000
pub const OVERWATCH_EPOCH_EMISSIONS: u128 = OVERWATCH_YEARLY_EMISSIONS / (EPOCHS_PER_YEAR as u128);

const NORMAL_DISPATCH_RATIO: Perbill = Perbill::from_percent(75);
/// We allow for 2000ms of compute with a 6 second average block time.
pub const WEIGHT_MILLISECS_PER_BLOCK: u64 = 2000;
pub const MAXIMUM_BLOCK_WEIGHT: Weight = Weight::from_parts(
    WEIGHT_MILLISECS_PER_BLOCK * WEIGHT_REF_TIME_PER_MILLIS,
    u64::MAX,
);

parameter_types! {
    pub BlockWeights: frame_system::limits::BlockWeights = frame_system::limits::BlockWeights
        ::with_sensible_defaults(MAXIMUM_BLOCK_WEIGHT, NORMAL_DISPATCH_RATIO);
}

parameter_types! {
  pub const BlockHashCount: BlockNumber = 250;
  pub const SS58Prefix: u8 = 42;
  pub static TestDbWeight: frame_support::weights::RuntimeDbWeight =
      frame_support::weights::RuntimeDbWeight { read: 0, write: 0 };
}

pub type Signature = MultiSignature;

pub type AccountPublic = <Signature as Verify>::Signer;

pub type AccountId = <<Signature as Verify>::Signer as IdentifyAccount>::AccountId;

// The address format for describing accounts.
pub type Address = AccountId;

// Balance of an account.
pub type Balance = u128;

pub const EXISTENTIAL_DEPOSIT: u128 = 500;

impl pallet_timestamp::Config for Test {
    type Moment = u64;
    type OnTimestampSet = Babe;
    type MinimumPeriod = ConstU64<{ SLOT_DURATION / 2 }>;
    type WeightInfo = ();
}

impl pallet_babe::Config for Test {
    type EpochDuration = ConstU64<20>;
    type ExpectedBlockTime = ConstU64<MILLISECS_PER_BLOCK>;
    type EpochChangeTrigger = pallet_babe::SameAuthoritiesForever;
    type DisabledValidators = ();
    type WeightInfo = ();
    type MaxAuthorities = ConstU32<32>;
    type MaxNominators = ConstU32<256>;
    type KeyOwnerProof = sp_session::MembershipProof;
    type EquivocationReportSystem = ();
}

impl pallet_randomness::Config for Test {}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Test {
    type ExistentialDeposit = ConstU128<EXISTENTIAL_DEPOSIT>;
    type AccountStore = System;
    type Balance = Balance;
}

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type BaseCallFilter = Everything;
    type BlockWeights = BlockWeights;
    type BlockLength = ();
    type Block = Block;
    type DbWeight = TestDbWeight;
    type RuntimeOrigin = RuntimeOrigin;
    type RuntimeCall = RuntimeCall;
    type Nonce = u32;
    type Hash = H256;
    type Hashing = BlakeTwo256;
    type AccountId = AccountId;
    type Lookup = AccountIdLookup<AccountId, ()>;
    type RuntimeEvent = RuntimeEvent;
    type BlockHashCount = BlockHashCount;
    type Version = ();
    type PalletInfo = PalletInfo;
    type AccountData = pallet_balances::AccountData<u128>;
    type OnNewAccount = ();
    type OnKilledAccount = ();
    type SystemWeightInfo = ();
    type SS58Prefix = SS58Prefix;
    type OnSetCode = ();
    type MaxConsumers = frame_support::traits::ConstU32<16>;
}

parameter_types! {
    pub const CouncilMotionDuration: BlockNumber = 5 * DAYS;
    pub const CouncilMaxProposals: u32 = 100;
    pub const CouncilMaxMembers: u32 = 100;
    pub MaxCollectivesProposalWeight: Weight = Perbill::from_percent(50) * BlockWeights::get().max_block;
}

type CouncilCollective = pallet_collective::Instance1;
impl pallet_collective::Config<CouncilCollective> for Test {
    type RuntimeOrigin = RuntimeOrigin;
    type Proposal = RuntimeCall;
    type RuntimeEvent = RuntimeEvent;
    type MotionDuration = CouncilMotionDuration;
    type MaxProposals = CouncilMaxProposals;
    type MaxMembers = CouncilMaxMembers;
    type DefaultVote = pallet_collective::PrimeDefaultVote;
    type WeightInfo = ();
    type SetMembersOrigin = EnsureRoot<AccountId>;
    type MaxProposalWeight = MaxCollectivesProposalWeight;
}

parameter_types! {
    pub const Burn: Permill = Permill::from_percent(50);
    pub const TreasuryPalletId: PalletId = PalletId(*b"py/trsry");
    pub const SpendLimit: Balance = u128::MAX;
    pub TreasuryAccount: AccountId = Treasury::account_id();
}

impl pallet_treasury::Config for Test {
    type PalletId = TreasuryPalletId;
    type Currency = Balances;
    type RejectOrigin = EnsureRoot<AccountId>;
    type RuntimeEvent = RuntimeEvent;
    type SpendPeriod = ConstU32<2>;
    type Burn = Burn;
    type BurnDestination = (); // Just gets burned.
    type WeightInfo = ();
    type SpendFunds = ();
    type MaxApprovals = ConstU32<100>;
    type SpendOrigin = EnsureRootWithSuccess<AccountId, SpendLimit>;
    type AssetKind = ();
    type Beneficiary = AccountId;
    type BeneficiaryLookup = IdentityLookup<Self::Beneficiary>;
    type Paymaster = PayFromAccount<Balances, TreasuryAccount>;
    type BalanceConverter = UnityAssetBalanceConversion;
    type PayoutPeriod = ConstU32<10>;
    // #[cfg(feature = "runtime-benchmarks")]
    // type BenchmarkHelper = ();
    type BlockNumberProvider = ();
}

// DelegateStakeCooldownEpochs and NodeDelegateStakeCooldownEpochs must be > 1 epochs due to subnet slots
// This ensures users can not arbitrage subnet rewards on slots
parameter_types! {
    pub const EpochLength: u32 = EPOCH_LENGTH; // Testnet 600 blocks per erpoch / 69 mins per epoch, Local 10
    // Mutable only in tests to exercise zero-epoch checkpoint recovery.
    pub static NetworkEpochLength: u32 = EPOCH_LENGTH;
    pub const EpochsPerYear: u32 = EPOCHS_PER_YEAR; // Testnet 600 blocks per erpoch / 69 mins per epoch, Local 10
    pub const NetworkPalletId: PalletId = PalletId(*b"/network");
    pub const OverwatchEpochEmissions: u128 = OVERWATCH_EPOCH_EMISSIONS;
    pub MaximumHooksWeight: Weight = Perbill::from_percent(50) *
        BlockWeights::get().max_block;
    pub const NetworkMinAttestationPercentage: u128 = 666_666_666_666_666_666;
    pub const NetworkSuperMajorityAttestationRatio: u128 = 875_000_000_000_000_000;
    pub const NetworkInitialSubnetUid: u32 = 128_000;
    pub const NetworkMaxPhysicalSubnetsUpperBound: u32 =
        crate::physical_subnet_upper_bound(EPOCH_LENGTH);
    pub const NetworkMaxSubnetNodesUpperBound: u32 = 512;
    // Mutable for opt-in Matrix capacity reports; ordinary tests retain the production ceiling.
    pub static NetworkMaxMatrixSubnetNodesUpperBound: u32 = 128;
    pub const NetworkMinMatrixNodeImmunityEpochs: u32 = 1;
    pub const NetworkMaxMatrixNodeImmunityEpochs: u32 = 100;
    pub const NetworkMaxValidatorNodesUpperBound: u32 = 512;
    pub const NetworkMaxOverwatchNodesUpperBound: u32 = 64;
    pub const NetworkMaxOverwatchCommitCutoffPercent: u128 = 950_000_000_000_000_000;
    pub const NetworkMaxBootnodesUpperBound: u32 = 256;
    pub const NetworkMaxSubnetBootnodeAccessUpperBound: u32 = 256;
    pub const NetworkMaxChurnLimitUpperBound: u32 = 64;
    pub const NetworkMaxRegisteredNodesUpperBound: u32 = 64;
    pub const NetworkMaxUnbondingsUpperBound: u32 = 256;
    pub const NetworkMaxSwapCallsPerBlockUpperBound: u32 = 1_000;

    pub const DesignatedEpochSlots: u32 = crate::NETWORK_DESIGNATED_EPOCH_SLOTS;
    pub const NetworkMaxVectorLength: u32 = 1024;
    pub const NetworkMaxUrlLength: u32 = 1024;
    pub const NetworkMaxSocialIdLength: u32 = 255;
    pub const NetworkValidatorArgsLimit: u32 = 4096;
    pub const NetworkMaxOverwatchRevealSaltLength: u32 = 64;
    pub const NetworkMaxSwapQueueLength: u32 = 1000;
    pub const ConsensusOperationRetryPeriod: BlockNumber = 7 * DAYS;
}

impl Config for Test {
    type WeightInfo = ();
    type MatrixWeightInfo = crate::matrix_weights::SubstrateWeight<Test>;
    type RuntimeEvent = RuntimeEvent;
    type Currency = Balances;
    type MajorityCollectiveOrigin =
        pallet_collective::EnsureProportionAtLeast<AccountId, CouncilCollective, 2, 3>;
    type SuperMajorityCollectiveOrigin =
        pallet_collective::EnsureProportionAtLeast<AccountId, CouncilCollective, 4, 5>;
    type EpochLength = NetworkEpochLength;
    type ConsensusOperationRetryPeriod = ConsensusOperationRetryPeriod;
    type EpochsPerYear = EpochsPerYear;
    type InitialTxRateLimit = ConstU32<0>;
    type Economics = TestEconomics;
    type Randomness = BabeRandomness;
    type PalletId = NetworkPalletId;
    type TreasuryAccount = TreasuryAccount;
    type OverwatchEpochEmissions = OverwatchEpochEmissions;
    type MaximumHooksWeight = MaximumHooksWeight;
    type MinAttestationPercentage = NetworkMinAttestationPercentage;
    type SuperMajorityAttestationRatio = NetworkSuperMajorityAttestationRatio;
    type InitialSubnetUid = NetworkInitialSubnetUid;
    type MaxPhysicalSubnetsUpperBound = NetworkMaxPhysicalSubnetsUpperBound;
    type MaxSubnetNodesUpperBound = NetworkMaxSubnetNodesUpperBound;
    type MaxMatrixSubnetNodesUpperBound = NetworkMaxMatrixSubnetNodesUpperBound;
    type MinMatrixNodeImmunityEpochs = NetworkMinMatrixNodeImmunityEpochs;
    type MaxMatrixNodeImmunityEpochs = NetworkMaxMatrixNodeImmunityEpochs;
    type MaxValidatorNodesUpperBound = NetworkMaxValidatorNodesUpperBound;
    type MaxOverwatchNodesUpperBound = NetworkMaxOverwatchNodesUpperBound;
    type MaxOverwatchCommitCutoffPercent = NetworkMaxOverwatchCommitCutoffPercent;
    type MaxBootnodesUpperBound = NetworkMaxBootnodesUpperBound;
    type MaxSubnetBootnodeAccessUpperBound = NetworkMaxSubnetBootnodeAccessUpperBound;
    type MaxChurnLimitUpperBound = NetworkMaxChurnLimitUpperBound;
    type MaxRegisteredNodesUpperBound = NetworkMaxRegisteredNodesUpperBound;
    type MaxUnbondingsUpperBound = NetworkMaxUnbondingsUpperBound;
    type MaxSwapCallsPerBlockUpperBound = NetworkMaxSwapCallsPerBlockUpperBound;

    type DesignatedEpochSlots = DesignatedEpochSlots;
    type MaxVectorLength = NetworkMaxVectorLength;
    type MaxUrlLength = NetworkMaxUrlLength;
    type MaxSocialIdLength = NetworkMaxSocialIdLength;
    type ValidatorArgsLimit = NetworkValidatorArgsLimit;
    type MaxOverwatchRevealSaltLength = NetworkMaxOverwatchRevealSaltLength;
    type MaxSwapQueueLength = NetworkMaxSwapQueueLength;
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    let mut storage = frame_system::GenesisConfig::<Test>::default()
        .build_storage()
        .unwrap();
    crate::GenesisConfig::<Test>::default()
        .assimilate_storage(&mut storage)
        .unwrap();
    // Tests queue small swap principals; the runtime floor is tested in staking_queue.
    storage.top.insert(
        crate::MinQueuedSwapBalance::<Test>::hashed_key().to_vec(),
        1u128.encode(),
    );
    storage.into()
}

pub(crate) fn network_events() -> Vec<crate::Event<Test>> {
    System::events()
        .into_iter()
        .map(|r| r.event)
        .filter_map(|e| {
            if let RuntimeEvent::Network(inner) = e {
                Some(inner)
            } else {
                None
            }
        })
        .collect()
}

parameter_types! {
    pub const TestEconomics: crate::NetworkEconomics = crate::NetworkEconomics {
        initial_annual_emissions: 100_000 * 1_000_000_000_000_000_000,
        terminal_annual_emissions: 75_000 * 1_000_000_000_000_000_000,
        annual_retention_percent: 90,
        foundation_share_percent: 5,
        subnet_min_stake: 100 * 1_000_000_000_000_000_000,
        max_stake: 1000 * 1_000_000_000_000_000_000,
        max_subnet_min_stake: 250 * 1_000_000_000_000_000_000,
        min_subnet_delegate_stake: 100 * 1_000_000_000_000_000_000,
        overwatch_min_stake: 100 * 1_000_000_000_000_000_000,
        base_validator_reward: 1_000_000_000_000_000_000,
        max_slash: 1_000_000_000_000_000_000,
        base_node_burn: 10_000_000_000_000,
        validator_registration_burn: 1_000_000_000_000_000_000,
        initial_registration_cost: 1_000_000_000_000_000_000,
        min_registration_cost: 100_000_000_000_000_000,
    };
}
