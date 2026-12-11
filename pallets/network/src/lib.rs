//! # Network Pallet
//!
//! Manages Hypertensor subnets, node registration, staking, and consensus.
//!
//! Run `cargo doc --package pallet-network --open` to view this pallet's documentation.

// We make sure this pallet uses `no_std` for compiling to Wasm.
#![cfg_attr(not(feature = "std"), no_std)]
#![recursion_limit = "512"]

// extern crate alloc;

// Re-export pallet items so that they can be accessed from the crate namespace.
use codec::{Decode, Encode};
use frame_support::{
    dispatch::DispatchResult,
    ensure,
    storage::bounded_vec::BoundedVec,
    traits::{
        tokens::WithdrawReasons, Currency, EnsureOrigin, ExistenceRequirement, Get, Randomness,
        ReservableCurrency,
    },
    weights::WeightMeter,
    PalletId,
};
use frame_system::pallet_prelude::OriginFor;
use frame_system::{self as system, ensure_signed};
pub use pallet::*;
use scale_info::prelude::vec::Vec;
use sp_core::{OpaquePeerId as PeerId, U256};
use sp_runtime::traits::TrailingZeroInput;
use sp_runtime::Saturating;
use sp_std::collections::{btree_map::BTreeMap, btree_set::BTreeSet};
use strum_macros::{EnumIter, FromRepr};

// FRAME pallets require their own "mock runtimes" to be able to run unit tests. This module
// contains a mock runtime specific for testing this pallet's functionality.
// #[cfg(test)]
// mod mock;

// This module contains the unit tests for this pallet.
// Learn about pallet unit testing here: https://docs.substrate.io/test/unit-testing/
#[cfg(test)]
mod tests;

// ./target/release/hypertensor-node --dev
// Every callable function or "dispatchable" a pallet exposes must have weight values that correctly
// estimate a dispatchable's execution time. The benchmarking module is used to calculate weights
// for each dispatchable and generates this pallet's weight.rs file. Learn more about benchmarking here: https://docs.substrate.io/test/benchmark/
#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
pub mod economics;
pub use economics::NetworkEconomics;
pub mod weights;
pub use weights::*;
pub mod matrix_weights;

pub mod utilities;
pub use utilities::*;
pub mod stake;
pub use stake::*;
pub mod rpc_info;
pub use rpc_info::*;
pub mod admin;
pub use admin::*;
pub mod supply;
pub use supply::*;
pub mod consensus;
pub use consensus::attestation::policy::AttestationPolicySnapshot;
pub use consensus::matrix::types::*;
pub mod overwatch_nodes;
pub use overwatch_nodes::*;
pub mod bank;
pub use bank::*;

/// General epoch slot for Overwatch rollover and network epoch preliminaries.
pub const NETWORK_EPOCH_PRELIMINARIES_SLOT: u32 = 0;

/// General epoch slot for finalizing a previously queued Overwatch settlement.
pub const NETWORK_OVERWATCH_SETTLEMENT_SLOT: u32 = NETWORK_EPOCH_PRELIMINARIES_SLOT + 1;

/// Atomic units per whole native unit used to express the net-flow softmax parameter K.
pub const NET_FLOW_ATOMIC_UNITS_PER_UNIT: u128 = 1_000_000_000_000_000_000;

/// General epoch slot for calculating global subnet-emission allocations.
pub const NETWORK_SUBNET_EMISSION_SLOT: u32 = NETWORK_OVERWATCH_SETTLEMENT_SLOT + 1;

/// Number of general epoch slots reserved before subnet-specific work begins.
pub const NETWORK_DESIGNATED_EPOCH_SLOTS: u32 = NETWORK_SUBNET_EMISSION_SLOT + 1;

/// Temporary physical subnet admitted while rotation selects and removes the weakest subnet.
pub const SUBNET_ROTATION_ALLOWANCE: u32 = 1;

/// Fixed-point scale used for all Q18 percentages and normalized weights.
pub const PERCENTAGE_FACTOR_U128: u128 = 1_000_000_000_000_000_000;

/// Governance ceiling for the subnet owner's share of emissions.
pub const MAX_SUBNET_OWNER_PERCENTAGE: u128 = PERCENTAGE_FACTOR_U128 / 2;

/// Permanent lower bound for the governance-configurable delegate deposit.
pub const MIN_DELEGATE_STAKE_DEPOSIT_LOWER_BOUND: u128 = 1_000;

/// Permanent lower bound for Overwatch stake-weight dampening.
pub const MIN_OVERWATCH_STAKE_WEIGHT_FACTOR: u128 = PERCENTAGE_FACTOR_U128.saturating_mul(9) / 10;

/// Churn cadence must be nonzero because it is used as a modulo divisor.
pub const MIN_CHURN_LIMIT_MULTIPLIER: u32 = 1;

/// Every Overwatch phase must contain at least this many blocks.
pub const MIN_OVERWATCH_PHASE_BLOCKS: u32 = 1;

/// Owner parameter changes take effect on the next subnet epoch.
pub const OWNER_PARAMETER_ACTIVATION_DELAY_EPOCHS: u32 = 1;

/// Each initial validator allowance must admit at least one registration.
pub const MIN_INITIAL_VALIDATOR_REGISTRATIONS: u32 = 1;

/// Smallest validator-identity set that can participate in ordinary consensus.
pub const MIN_CONSENSUS_VALIDATOR_IDENTITIES: u32 = 3;

/// Reputation-factor changes must have a nonzero owner cooldown.
pub const MIN_OWNER_FACTOR_COOLDOWN_EPOCHS: u32 = 1;

/// Largest physical-subnet cardinality covered by the generated benchmark domains and weights.
///
/// Changing this value requires updating the corresponding benchmark component ranges and
/// regenerating the pallet weights.
pub const MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN: u32 = 17;

/// Largest active-subnet cardinality covered by the generated benchmark weights.
pub const MAX_SUBNET_NODES_BENCHMARK_DOMAIN: u32 = 512;

/// Largest validator-wide node cardinality covered by the generated benchmark weights.
pub const MAX_VALIDATOR_NODES_BENCHMARK_DOMAIN: u32 = 512;

/// Largest accepted-round set that can remain outside the minimum attesting identity set.
pub const MAX_NON_ATTESTING_VALIDATORS_BENCHMARK_DOMAIN: u32 =
    MAX_SUBNET_NODES_BENCHMARK_DOMAIN - MIN_CONSENSUS_VALIDATOR_IDENTITIES;

/// Largest queued-node cardinality covered by the generated benchmark weights.
pub const MAX_REGISTERED_NODES_BENCHMARK_DOMAIN: u32 = 64;

/// Largest Overwatch committee cardinality covered by the generated benchmark weights.
pub const MAX_OVERWATCH_NODES_BENCHMARK_DOMAIN: u32 = 64;

/// Shared endpoint of the small and large admitted-node-removal benchmark models.
///
/// This is a fitted-model boundary, not a runtime policy setting. Changing it requires
/// regenerating both admitted-node-removal models.
pub const ADMITTED_REMOVAL_ELECTION_MODEL_SPLIT: u32 = 64;

/// Largest swap queue/call cardinality covered by the generated benchmark weights.
pub const MAX_SWAP_QUEUE_BENCHMARK_DOMAIN: u32 = 1_000;

/// Smallest mixed-branch swap prefix covered by the generated benchmark weights.
pub const MIN_MIXED_SWAP_BENCHMARK_DOMAIN: u32 = 3;

/// Largest reachable Overwatch reveal-record matrix covered by generated benchmark weights.
pub const MAX_OVERWATCH_REVEAL_RECORDS_BENCHMARK_DOMAIN: u32 =
    MAX_OVERWATCH_NODES_BENCHMARK_DOMAIN * MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN;

/// Return the largest physical-subnet bound supported by an epoch layout and the generated
/// benchmark domains.
///
/// The bound includes the temporary [`SUBNET_ROTATION_ALLOWANCE`] used during rotation.
pub const fn physical_subnet_upper_bound(epoch_length: u32) -> u32 {
    let available_slots = epoch_length.saturating_sub(NETWORK_DESIGNATED_EPOCH_SLOTS);
    if available_slots < MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN {
        available_slots
    } else {
        MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN
    }
}

// All pallet logic is defined in its own module and must be annotated by the `pallet` attribute.
#[frame_support::pallet]
pub mod pallet {
    // Import various useful types required by all FRAME pallets.
    use super::*;
    use frame_support::pallet_prelude::*;
    use frame_support::DebugNoBound;
    use frame_system::pallet_prelude::*;
    use sp_std::vec::Vec;

    #[pallet::pallet]
    #[pallet::without_storage_info]
    pub struct Pallet<T>(_);

    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        #[serde(skip)]
        pub _config: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            // Epoch zero cannot register Overwatch nodes, but still has an explicit snapshot.
            OverwatchEpochSnapshots::<T>::insert(
                0,
                OverwatchEpochSnapshot::<T> {
                    stake_weight_factor: OverwatchStakeWeightFactor::<T>::get(),
                    reward_budget: T::OverwatchEpochEmissions::get()
                        .saturating_mul(ActiveOverwatchEpochLengthMultiplier::<T>::get() as u128),
                    nodes: BoundedBTreeMap::new(),
                },
            );
        }
    }

    /// The pallet's configuration trait.
    ///
    /// All our types and constants a pallet depends on must be declared here.
    /// These types are defined generically and made concrete when the pallet is declared in the
    /// `runtime/src/lib.rs` file of your chain.
    #[pallet::config]
    pub trait Config: frame_system::Config {
        /// The overarching runtime event type.
        type RuntimeEvent: From<Event<Self>> + IsType<<Self as frame_system::Config>::RuntimeEvent>;

        /// A type representing the weights required by the dispatchables of this pallet.
        type WeightInfo: WeightInfo;

        /// Independently generated Matrix commit/reveal weights.
        type MatrixWeightInfo: matrix_weights::WeightInfo;

        type Currency: Currency<Self::AccountId> + ReservableCurrency<Self::AccountId> + Send + Sync;

        /// Majority council 2/3s
        type MajorityCollectiveOrigin: EnsureOrigin<Self::RuntimeOrigin>;

        /// Majority council 4/5s - Used in functions that include tokenization
        type SuperMajorityCollectiveOrigin: EnsureOrigin<Self::RuntimeOrigin>;

        /// Number of blocks in an epoch
        #[pallet::constant]
        type EpochLength: Get<u32>;

        /// Time allowed to retry a failed consensus financial operation, measured in blocks.
        #[pallet::constant]
        type ConsensusOperationRetryPeriod: Get<BlockNumberFor<Self>>;

        /// Number of epochs per year
        #[pallet::constant]
        type EpochsPerYear: Get<u32>;

        /// Initial transaction rate limit.
        #[pallet::constant]
        type InitialTxRateLimit: Get<u32>;

        /// Supply-derived monetary defaults and annual emission policy.
        /// Governance may override the corresponding mutable storage values.
        #[pallet::constant]
        type Economics: Get<NetworkEconomics>;

        /// Domain identifier for Network randomness and pallet accounts.
        #[pallet::constant]
        type PalletId: Get<PalletId>;

        /// Runtime randomness provider; production uses the BABE-backed
        /// `pallet-randomness`. Its cutoff is not a substitute for freezing the
        /// candidate pool before the underlying entropy becomes known.
        type Randomness: Randomness<Self::Hash, BlockNumberFor<Self>>;

        #[pallet::constant]
        type TreasuryAccount: Get<Self::AccountId>;

        /// Overwatch emissions budget per general blockchain epoch.
        ///
        /// A completed Overwatch epoch spans `OverwatchEpochLengthMultiplier` general epochs, so
        /// rollover multiplies this value by the completed epoch's active multiplier and stores
        /// the exact result in that epoch's settlement snapshot.
        #[pallet::constant]
        type OverwatchEpochEmissions: Get<u128>;

        /// Maximum weight to consume in hooks functions
        #[pallet::constant]
        type MaximumHooksWeight: Get<Weight>;

        /// Protocol-level minimum attestation ratio required to form consensus.
        #[pallet::constant]
        type MinAttestationPercentage: Get<u128>;

        /// Protocol-level attestation ratio required for super-majority decisions.
        #[pallet::constant]
        type SuperMajorityAttestationRatio: Get<u128>;

        /// Initial subnet UID counter; the first allocated subnet receives the next value.
        #[pallet::constant]
        type InitialSubnetUid: Get<u32>;

        /// Hard ceiling on simultaneously registered physical subnets, including the temporary
        /// `MaxSubnets + 1` rotation subnet. All subnet-cardinality benchmark domains rely on
        /// this bound rather than on a particular epoch length.
        #[pallet::constant]
        type MaxPhysicalSubnetsUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable bootnode count.
        #[pallet::constant]
        type MaxBootnodesUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable bootnode access count.
        #[pallet::constant]
        type MaxSubnetBootnodeAccessUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable subnet churn limit.
        #[pallet::constant]
        type MaxChurnLimitUpperBound: Get<u32>;

        /// Runtime ceiling for registration-queue length and bootstrap validator inputs.
        #[pallet::constant]
        type MaxRegisteredNodesUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable unbonding-entry limit.
        #[pallet::constant]
        type MaxUnbondingsUpperBound: Get<u32>;

        /// Runtime ceiling for governance-configurable swap executions per block.
        #[pallet::constant]
        type MaxSwapCallsPerBlockUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable maximum admitted nodes in each subnet.
        #[pallet::constant]
        type MaxSubnetNodesUpperBound: Get<u32>;

        /// Stable encoding and benchmark ceiling for Matrix rosters and score rows.
        /// Governance changes the operational cap through MaxMatrixSubnetNodes.
        #[pallet::constant]
        type MaxMatrixSubnetNodesUpperBound: Get<u32>;

        /// Inclusive owner-configurable bounds for Matrix node removal immunity.
        #[pallet::constant]
        type MinMatrixNodeImmunityEpochs: Get<u32>;
        #[pallet::constant]
        type MaxMatrixNodeImmunityEpochs: Get<u32>;

        /// Hard cumulative ceiling on all subnet nodes owned by one validator identity.
        ///
        /// Besides limiting protocol concentration, this bounds validator-wide storage values and
        /// the work performed by validator RPC queries.
        #[pallet::constant]
        type MaxValidatorNodesUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable Overwatch committee size.
        #[pallet::constant]
        type MaxOverwatchNodesUpperBound: Get<u32>;

        /// Runtime ceiling for the governance-configurable Overwatch commit-phase cutoff.
        #[pallet::constant]
        type MaxOverwatchCommitCutoffPercent: Get<u128>;

        /// Epoch slots (see `on_initialize`)
        #[pallet::constant]
        type DesignatedEpochSlots: Get<u32>;

        /// Maximum bytes for general network metadata fields.
        #[pallet::constant]
        type MaxVectorLength: Get<u32>;

        /// Maximum bytes for URL metadata fields.
        #[pallet::constant]
        type MaxUrlLength: Get<u32>;

        /// Maximum bytes for social identity metadata fields.
        #[pallet::constant]
        type MaxSocialIdLength: Get<u32>;

        /// Maximum bytes for validator-provided consensus metadata.
        #[pallet::constant]
        type ValidatorArgsLimit: Get<u32>;

        /// Maximum bytes accepted for an Overwatch commit-reveal salt.
        #[pallet::constant]
        type MaxOverwatchRevealSaltLength: Get<u32>;

        /// Maximum number of queued swap call IDs.
        #[pallet::constant]
        type MaxSwapQueueLength: Get<u32>;
    }

    pub type NetworkBytes<T> = BoundedVec<u8, <T as Config>::MaxVectorLength>;
    pub type NetworkUrl<T> = BoundedVec<u8, <T as Config>::MaxUrlLength>;
    pub type NetworkSocialId<T> = BoundedVec<u8, <T as Config>::MaxSocialIdLength>;
    pub type ValidatorArgs<T> = BoundedVec<u8, <T as Config>::ValidatorArgsLimit>;
    pub type OverwatchRevealSalt<T> = BoundedVec<u8, <T as Config>::MaxOverwatchRevealSaltLength>;
    pub type SwapQueueIds<T> = BoundedVec<u32, <T as Config>::MaxSwapQueueLength>;

    /// Events that functions in this pallet can emit.
    ///
    /// Events are a simple means of indicating to the outside world (such as dApps, chain explorers
    /// or other users) that some notable update in the runtime has occurred. In a FRAME pallet, the
    /// documentation for each event field and its parameters is added to a node's metadata so it
    /// can be used by external interfaces or tools.
    ///
    ///	The `generate_deposit` macro generates a function on `Pallet` called `deposit_event` which
    /// will convert the event type of your pallet into `RuntimeEvent` (declared in the pallet's
    /// [`Config`] trait) and deposit it using [`frame_system::Pallet::deposit_event`].
    /// Events for the pallet.
    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        ValidatorRegistered {
            validator_id: u32,
            coldkey: T::AccountId,
            hotkey: T::AccountId,
            delegate_reward_rate: u128,
            delegate_account: Option<DelegateAccount<T::AccountId>>,
            burn_amount: u128,
        },
        // Subnets
        SubnetRegistered {
            owner: T::AccountId,
            name: Vec<u8>,
            subnet_id: u32,
        },
        SubnetActivated {
            subnet_id: u32,
        },
        SubnetDeactivated {
            subnet_id: u32,
            reason: SubnetRemovalReason,
        },

        // Subnet Nodes
        SubnetNodeRegistered {
            subnet_id: u32,
            subnet_node_id: u32,
            validator_id: u32,
            coldkey: T::AccountId,
            /// Optional node override; `None` uses the validator's hotkey.
            hotkey: Option<T::AccountId>,
            stake: u128,
            burn_amount: u128,
        },
        SubnetNodeAdmitted {
            subnet_id: u32,
            subnet_node_id: u32,
        },
        SubnetNodeRemoved {
            subnet_id: u32,
            subnet_node_id: u32,
        },
        SubnetNodesPendingRemoval {
            subnet_id: u32,
            admitted_subnet_node_ids: BoundedVec<u32, T::MaxSubnetNodesUpperBound>,
            queued_subnet_node_ids: BoundedVec<u32, T::MaxRegisteredNodesUpperBound>,
        },
        ValidatorUpdateDelegateRewardRate {
            validator_id: u32,
            delegate_reward_rate: u128,
        },
        SubnetNodeUpdatePeerInfo {
            subnet_id: u32,
            subnet_node_id: u32,
            peer_info: Option<PeerInfo<T>>,
        },
        SubnetNodeUpdateBootnodePeerInfo {
            subnet_id: u32,
            subnet_node_id: u32,
            bootnode_peer_info: Option<PeerInfo<T>>,
        },
        SubnetNodeUpdateClientPeerInfo {
            subnet_id: u32,
            subnet_node_id: u32,
            client_peer_info: Option<PeerInfo<T>>,
        },
        SubnetNodeUpdateUnique {
            subnet_id: u32,
            subnet_node_id: u32,
            unique: Option<NetworkBytes<T>>,
        },
        SubnetNodeUpdateNonUnique {
            subnet_id: u32,
            subnet_node_id: u32,
            non_unique: Option<NetworkBytes<T>>,
        },
        UpdateColdkey {
            validator_id: u32,
            coldkey: T::AccountId,
            new_coldkey: T::AccountId,
        },
        UpdateHotkey {
            validator_id: u32,
            hotkey: T::AccountId,
            new_hotkey: T::AccountId,
        },
        NodeHotkeyUpdated {
            subnet_id: u32,
            subnet_node_id: u32,
            hotkey: Option<T::AccountId>,
        },
        ValidatorDelegateAccountUpdated {
            validator_id: u32,
            delegate_account: DelegateAccount<T::AccountId>,
        },
        SubnetDelegateStakeTransferred {
            subnet_id: u32,
            from_account: T::AccountId,
            to_account: T::AccountId,
            shares: u128,
        },
        ValidatorDelegateStakeTransferred {
            validator_id: u32,
            from_account: T::AccountId,
            to_account: T::AccountId,
            shares: u128,
        },
        /// One matured ledger entry was credited in full to the coldkey's wallet.
        UnbondingClaimed {
            coldkey: T::AccountId,
            claim_block: u32,
            network_amount: u128,
            overwatch_amount: u128,
        },
        /// The account's queued-swap refund was credited in full to its wallet.
        SwapRefundClaimed {
            account_id: T::AccountId,
            amount: u128,
        },
        OverwatchNodeRegistered {
            overwatch_node_id: u32,
            validator_id: u32,
            coldkey: T::AccountId,
            stake: u128,
        },
        /// Voluntary exit removed active membership; historical ownership and stake remain.
        OverwatchNodeRemoved {
            overwatch_node_id: u32,
            validator_id: u32,
        },
        OverwatchNodeHotkeyUpdated {
            overwatch_node_id: u32,
            hotkey: Option<T::AccountId>,
        },
        OverwatchNodePeerIdUpdated {
            subnet_id: u32,
            overwatch_node_id: u32,
            peer_id: PeerId,
        },
        /// Only the filtered commitments accepted by this call are included.
        OverwatchWeightsCommitted {
            overwatch_node_id: u32,
            overwatch_epoch: u32,
            commits: Vec<OverwatchCommit<T::Hash>>,
        },
        /// Accepted subnet weights, deduplicated by subnet ID. Salts are omitted.
        OverwatchWeightsRevealed {
            overwatch_node_id: u32,
            overwatch_epoch: u32,
            weights: Vec<(u32, u128)>,
        },
        SubnetRegistrationWhitelistRequired {
            required: bool,
        },
        SubnetRegistrantUpdated {
            coldkey: T::AccountId,
            subnet_id: u32,
            approved: bool,
        },
        ConsensusValidatorElected {
            subnet_id: u32,
            subnet_epoch: u32,
            subnet_node_id: u32,
            validator_id: u32,
        },
        NodeBurnRateUpdated {
            subnet_id: u32,
            previous_rate: u128,
            new_rate: u128,
        },
        /// The allocation is available in `FinalSubnetEmissionWeights(epoch)`, even when empty.
        SubnetEmissionWeightsFinalized {
            epoch: u32,
            subnets_emissions: u128,
            subnet_count: u32,
        },
        QueuedNodePrioritized {
            subnet_id: u32,
            subnet_node_id: u32,
        },
        QueuedNodeRemoved {
            subnet_id: u32,
            subnet_node_id: u32,
        },
        SubnetNodePromoted {
            subnet_id: u32,
            subnet_node_id: u32,
            classification: SubnetNodeClassification,
        },

        // Stake
        /// The coldkey added native balance to a subnet node's direct stake.
        StakeAdded {
            subnet_id: u32,
            subnet_node_id: u32,
            coldkey: T::AccountId,
            amount: u128,
        },
        /// Direct node stake moved to the coldkey's unbonding ledger, not its wallet.
        StakeRemoved {
            subnet_id: u32,
            subnet_node_id: u32,
            coldkey: T::AccountId,
            amount: u128,
        },
        /// The coldkey added native balance to an Overwatch node's direct stake.
        OverwatchNodeStakeAdded {
            overwatch_node_id: u32,
            coldkey: T::AccountId,
            amount: u128,
        },
        /// Overwatch stake moved to the coldkey's unbonding ledger, not its wallet.
        OverwatchNodeStakeRemoved {
            overwatch_node_id: u32,
            coldkey: T::AccountId,
            amount: u128,
        },
        SubnetDelegateStakeAdded {
            subnet_id: u32,
            account_id: T::AccountId,
            balance: u128,
            shares_minted: u128,
        },
        SubnetDelegateStakeRemoved {
            subnet_id: u32,
            account_id: T::AccountId,
            balance: u128,
            shares_burned: u128,
        },
        DelegateBalanceRemoved {
            account_id: T::AccountId,
            amount: u128,
        },
        ValidatorDelegateStakeAdded {
            validator_id: u32,
            account_id: T::AccountId,
            balance: u128,
            shares_minted: u128,
        },
        ValidatorDelegateStakeRemoved {
            validator_id: u32,
            account_id: T::AccountId,
            balance: u128,
            shares_burned: u128,
        },
        SetValidatorNodeDelegateStakeWeights {
            validator_id: u32,
            total_weight: u128,
        },
        // Admin
        SetMaxSubnets(u32),
        SetMaxBootnodes(u32),
        SetMaxSubnetBootnodeAccess(u32),
        SetSubnetEnactmentEpochs(u32),
        SetMinRegistrationCost(u128),
        SetRegistrationCostDecayBlocks(u32),
        SetRegistrationCostAlpha(u128),
        SetNewRegistrationCostMultiplier(u128),
        SetMinSubnetDelegateStakeBalance(u128),
        SetChurnLimits(u32, u32),
        SetChurnLimitMultipliers(u32, u32),
        SetQueueEpochs(u32, u32),
        SetProbationRounds(u32, u32),
        SetSubnetStakesLimits(u128, u128),
        SetDelegateStakePercentages(u128, u128),
        SetMinMaxRegisteredNodes(u32, u32),
        SetMaxSubnetDelegateStakeRewardsPercentageChange(u128),
        SetSubnetDelegateStakeRewardsUpdatePeriod(u32),
        SetBaseValidatorReward(u128),
        SetBaseSlashPercentage(u128),
        SetMaxSlashAmount(u128),
        SetStrongRejectionThreshold {
            threshold: u128,
        },
        SetNetworkMaxStakeBalance(u128),
        SetMinActiveNodeStakeEpochs(u32),
        SetMinDelegateStakeDeposit(u128),
        SetNodeRewardRateUpdatePeriod(u32),
        SetMaxRewardRateDecrease(u128),
        SetSubnetDistributionPower(u128),
        SetDelegateStakeWeightFactor(u128),
        SetConsensusValidatorNodeCountDecayUpdateInterval(u32),
        SetMinMaxConsensusValidatorStakeWeightPower(u128, u128),
        SetConsensusValidatorStakeWeightPowerUpdateInterval(u32),
        SetConsensusValidatorIdentityAttestationPercentage(u128),
        SetValidatorNodeDelegateStakeWeightUpdateInterval(u32),
        SetBaseNodeBurnAmount(u128),
        SetNodeBurnRates(u128, u128),
        SetDelegateStakeSubnetRemovalInterval(u32),
        /// Excess-subnet removal schedule updated as
        /// `(activation_cooldown_epochs, check_interval_epochs)`.
        SetSubnetRemovalIntervals(u32, u32),
        SetMaxSwapQueueCallsPerBlock(u32),
        SetMaxSubnetNodeMinWeightDecreaseReputationThreshold(u128),
        SetValidatorRewardK(u64),
        SetAttestorRewardExponent(u64),
        SetAttestorMinRewardFactor(u128),
        SetNodeReputationLimits(u128, u128),
        SetNodeReputationFactors(u128, u128),
        SetMinSubnetReputation(u128),
        SetNotInConsensusSubnetReputationFactor(u128),
        SetLessThanMinNodesSubnetReputationFactor(u128),
        SetValidatorAbsentSubnetReputationFactor(u128),
        SetInConsensusSubnetReputationFactor(u128),
        SetOverwatchWeightFactor(u128),
        SetOverwatchStakeWeightFactor(u128),
        SetSubnetWeightFactors(SubnetWeightFactorsData),
        SetSubnetDelegateStakeSmoothingAlpha(u128),
        SetSubnetNetFlowSmoothingAlpha(u128),
        SetSubnetNetFlowK(u128),
        SetDefaultOverwatchSubnetWeight(u128),
        SetOverwatchValidatorWhitelist(u32, bool),
        SetValidatorRewardMidpoint(u128),
        SetMaxOverwatchNodes(u32),
        SetOverwatchEpochLengthMultiplier(u32),
        SetOverwatchCommitCutoffPercent(u128),
        SetOverwatchMinStakeBalance(u128),
        SetTxPause(),
        SetTxUnpause(),
        OverwatchEpochResumed {
            epoch: u32,
            start_block: u32,
        },
        SetSubnetOwnerPercentage(u128),
        SetSubnetRewardCapacitorReleasePercentage(u128),
        SetMaxSubnetNodeConsensusWeight(u128),
        SetDelegateStakeCooldownEpochs(u32),
        SetNodeDelegateStakeCooldownEpochs(u32),
        SetStakeCooldownEpochs(u32),
        SetMaxUnbondings(u32),
        CollectiveRemoveSubnetNode(u32, u32),
        CollectiveRemoveOverwatchNode(u32),
        SetMinSubnetRegistrationEpochs(u32),
        SetSubnetRegistrationEpochs(u32),
        SubnetNodeLimitsUpdated {
            min: u32,
            max_attestation: u32,
            max_matrix: u32,
        },
        MaxAttestationSubnetNodesUpdated {
            value: u32,
        },
        MaxMatrixSubnetNodesUpdated {
            value: u32,
        },
        SetTxRateLimit(u32),

        // Consensus / Validation and Attestation
        ValidatorSubmission {
            subnet_id: u32,
            account_id: T::AccountId,
            epoch: u32,
        },
        Attestation {
            subnet_id: u32,
            subnet_node_id: u32,
            epoch: u32,
        },
        /// Resume or unusable historical evidence cancelled this round without rewards or penalties.
        ConsensusRoundCancelled {
            subnet_id: u32,
            subnet_epoch: u32,
        },
        /// A consensus penalty deducted from one subnet node's direct stake.
        SubnetNodeSlashApplied {
            subnet_id: u32,
            subnet_node_id: u32,
            attestation_percentage: u128,
            node_stake_amount: u128,
        },
        /// The node slash was rolled back. Its financial deduction can be queued independently.
        SubnetNodeSlashFailed {
            subnet_id: u32,
            subnet_node_id: u32,
            error: sp_runtime::DispatchError,
        },
        /// Financial work is retained for retry without keeping its consensus round open.
        ConsensusOperationsQueued {
            subnet_id: u32,
            /// FIFO IDs wrap with u64::wrapping_add, just like the queue cursors.
            first_operation_id: u64,
            operation_count: u32,
            expires_at: BlockNumberFor<T>,
        },
        ConsensusOperationApplied {
            operation: ConsensusOperation<T::AccountId>,
        },
        ConsensusOperationExpired {
            operation: ConsensusOperation<T::AccountId>,
        },
        /// A delegate pool was emptied by withdrawal. Old shares are invalidated before reuse.
        ValidatorDelegatePoolReset {
            validator_id: u32,
            old_generation: u64,
            new_generation: u64,
            invalidated_shares: u128,
        },
        /// A subnet delegate pool returned to its empty shape after losing its final asset unit.
        SubnetDelegatePoolReset {
            subnet_id: u32,
            old_generation: u64,
            new_generation: u64,
            invalidated_shares: u128,
        },

        // Rewards data
        SubnetRewards {
            subnet_id: u32,
            node_rewards: Vec<(u32, u128)>,
            delegate_stake_reward: u128,
            node_delegate_stake_rewards: Vec<(u32, u128)>,
            node_delegate_account_allocations: Vec<(u32, (T::AccountId, u128))>,
        },
        OverwatchEpochStarted {
            epoch: u32,
            start_block: u32,
            epoch_length_multiplier: u32,
            commit_cutoff_percent: u128,
        },
        OverwatchEpochFinalized {
            epoch: u32,
            node_rewards: Vec<(u32, u128)>,
        },
        /// The latest-only Overwatch signal used by future emission allocations changed.
        EffectiveOverwatchSignalUpdated {
            source_epoch: u32,
            revision: u64,
            valid: bool,
        },
        SubnetReputationUpdate {
            subnet_id: u32,
            prev_reputation: u128,
            new_reputation: u128,
        },
        /// One final change per node per settlement: intermediate adjustments are calculated
        /// locally. No event is emitted when the final reputation equals the starting value.
        NodeReputationUpdate {
            subnet_id: u32,
            subnet_node_id: u32,
            prev_reputation: u128,
            new_reputation: u128,
        },

        // Subnet owners
        SubnetNameUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            prev_value: Vec<u8>,
            value: Vec<u8>,
        },
        SubnetRepoUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            prev_value: Vec<u8>,
            value: Vec<u8>,
        },
        SubnetDescriptionUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            prev_value: Vec<u8>,
            value: Vec<u8>,
        },
        SubnetMiscUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            prev_value: Vec<u8>,
            value: Vec<u8>,
        },
        ChurnLimitUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
        },
        ChurnLimitMultiplierUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
        },
        RegistrationQueueEpochsUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
            effective_subnet_epoch: u32,
        },
        ProbationRoundsUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
            effective_subnet_epoch: u32,
        },
        BootnodesUpdated {
            subnet_id: u32,
            added: BTreeMap<PeerId, NetworkBytes<T>>,
            removed: BTreeSet<PeerId>,
        },
        AddSubnetRegistrationInitialValidators {
            subnet_id: u32,
            owner: T::AccountId,
            validators: BTreeMap<u32, u32>,
        },
        RemoveSubnetRegistrationInitialValidators {
            subnet_id: u32,
            owner: T::AccountId,
            validators: BTreeSet<u32>,
        },
        SubnetMinMaxStakeBalanceUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            min: u128,
            max: u128,
        },
        SubnetDelegateStakeRewardsPercentageUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
            effective_subnet_epoch: u32,
        },
        MaxRegisteredNodesUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
        },
        TransferPendingSubnetOwner {
            subnet_id: u32,
            owner: T::AccountId,
            new_owner: T::AccountId,
        },
        CancelPendingSubnetOwner {
            subnet_id: u32,
            owner: T::AccountId,
        },
        AcceptPendingSubnetOwner {
            subnet_id: u32,
            new_owner: T::AccountId,
        },
        AddSubnetBootnodeAccess {
            subnet_id: u32,
            owner: T::AccountId,
            new_account: T::AccountId,
        },
        RemoveSubnetBootnodeAccess {
            subnet_id: u32,
            owner: T::AccountId,
            remove_account: T::AccountId,
        },
        TargetNodeRegistrationsPerEpochUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
        },
        NodeBurnRateAlphaUpdate {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
        },
        QueueImmunityEpochsUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
            effective_subnet_epoch: u32,
        },
        ConsensusValidatorNodeCountDecayUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
            effective_subnet_epoch: u32,
        },
        ConsensusValidatorStakeWeightPowerUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
            effective_subnet_epoch: u32,
        },
        SubnetNodeMinWeightDecreaseReputationThresholdUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
            effective_subnet_epoch: u32,
        },
        MinSubnetNodeReputationUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
            effective_subnet_epoch: u32,
        },
        SubnetReputationFactorsUpdateScheduled {
            subnet_id: u32,
            owner: T::AccountId,
            factors: SubnetReputationFactors,
            effective_subnet_epoch: u32,
        },
        IdentityUpdated {
            validator_id: u32,
            identity: Option<IdentityData<T>>,
        },
        /// Validator pool shares were burned and their balance queued for a subnet pool.
        /// `id` links to the queue lifecycle events; destination shares are not yet credited.
        ValidatorToSubnetQueuedSwapCall {
            id: u32,
            account_id: T::AccountId,
            from_validator_id: u32,
            to_subnet_id: u32,
            balance: u128,
            shares_burned: u128,
        },
        /// Subnet pool shares were burned and their balance queued for a validator pool.
        /// `id` links to the queue lifecycle events; destination shares are not yet credited.
        SubnetToValidatorQueuedSwapCall {
            id: u32,
            account_id: T::AccountId,
            from_subnet_id: u32,
            to_validator_id: u32,
            balance: u128,
            shares_burned: u128,
        },
        /// Subnet pool shares were burned and their balance queued for a subnet pool.
        /// `id` links to the queue lifecycle events; destination shares are not yet credited.
        SubnetToSubnetQueuedSwapCall {
            id: u32,
            account_id: T::AccountId,
            from_subnet_id: u32,
            to_subnet_id: u32,
            balance: u128,
            shares_burned: u128,
        },
        /// Validator pool shares were burned and their balance queued for a validator pool.
        /// `id` links to the queue lifecycle events; destination shares are not yet credited.
        ValidatorToValidatorQueuedSwapCall {
            id: u32,
            account_id: T::AccountId,
            from_validator_id: u32,
            to_validator_id: u32,
            balance: u128,
            shares_burned: u128,
        },
        SwapCallQueued {
            id: u32,
            account_id: T::AccountId,
            call: QueuedSwapCall<T::AccountId>,
        },
        SwapCallQueueUpdated {
            id: u32,
            account_id: T::AccountId,
            call: QueuedSwapCall<T::AccountId>,
        },
        /// A queued swap credited its complete escrowed balance to destination stake.
        SwapCallCredited {
            id: u32,
            account_id: T::AccountId,
            balance: u128,
            shares: u128,
        },
        /// A queued swap could not credit destination shares and moved its complete escrowed
        /// balance to the account's dedicated, immediately claimable swap-refund balance.
        SwapCallRefunded {
            id: u32,
            account_id: T::AccountId,
            balance: u128,
            reason: SwapRefundReason,
        },
        MatrixConfigUpdated {
            parameters: MatrixParameters,
        },
        MatrixVotingBoundsUpdated {
            bounds: MatrixVotingBounds,
        },
        MatrixVotingParametersUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            parameters: MatrixVotingParameters,
        },
        MatrixReputationBoundsUpdated {
            bounds: MatrixReputationBounds,
        },
        MatrixReputationUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            reputation: MatrixReputation,
        },
        MatrixRoundOpened {
            subnet_id: u32,
            subnet_epoch: u32,
        },
        MatrixScoresCommitted {
            subnet_id: u32,
            subnet_epoch: u32,
            subnet_node_id: u32,
            commitment: T::Hash,
        },
        MatrixScoresRevealed {
            subnet_id: u32,
            subnet_epoch: u32,
            subnet_node_id: u32,
            abstained: bool,
        },
        MatrixRoundSettled {
            subnet_id: u32,
            subnet_epoch: u32,
            outcome: MatrixOutcome,
        },
        MatrixNodeImmunityEpochsUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            value: u32,
        },
        MatrixMinSubnetNodeReputationUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
        },
        MatrixMinWeightReputationThresholdUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
        },
        MatrixDelegateStakeRewardsPercentageUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            value: u128,
        },
        MatrixServiceReputationFactorsUpdated {
            subnet_id: u32,
            owner: T::AccountId,
            factors: MatrixServiceReputationFactors,
        },
    }

    /// Errors that can be returned by this pallet.
    ///
    /// Errors tell users that something went wrong so it's important that their naming is
    /// informative. Similar to events, error documentation is added to a node's metadata so it's
    /// equally important that they have helpful documentation associated with them.
    ///
    /// This type of runtime error can be up to 4 bytes in size should you want to return additional
    /// information.
    #[pallet::error]
    pub enum Error<T> {
        InvalidChurnLimit,
        InvalidChurnLimitMultiplier,
        InvalidRegistrationQueueEpochs,
        InvalidProbationRounds,
        InvalidOverwatchEpochLengthMultiplier,
        /// Subnet must be registering or activated, this error usually occurs during the enactment period
        SubnetMustBeRegisteringOrActivated,
        /// Subnet must be registering to perform this action
        SubnetMustBeRegistering,
        /// Maximum subnets reached
        MaxSubnets,
        /// Account has subnet peer under subnet already
        InvalidSubnetNodeId,
        /// The monotonically increasing subnet-node identifier space is exhausted.
        SubnetNodeIdExhausted,
        /// The next subnet-node identifier already has ownership, stake, or node data.
        SubnetNodeIdOccupied,
        /// Validator identity is missing or invalid.
        InvalidValidatorId,
        InvalidSubnetNodeClassification,
        /// Not subnet owner
        NotSubnetOwner,
        /// Not pending subnet owner
        NotPendingSubnetOwner,
        /// No pending subnet owner exists
        NoPendingSubnetOwner,
        /// Pending subnet owner cannot be the zero account
        InvalidPendingSubnetOwner,
        /// Must be less than maximum registrations per epoch
        InvalidTargetNodeRegistrationsPerEpoch,
        /// Peer ID already in use in subnet, peer, client, and bootnode peer ID must be unique
        PeerIdExist,
        /// Max subnet nodes reached
        MaxSubnetNodes,
        /// Bootnode already in use in subnet
        MultiaddrExist,
        /// Subnet name already exists
        SubnetNameExist,
        /// Subnet repository already exists
        SubnetRepoExist,
        /// Subnet doesn't exist
        InvalidSubnetId,
        /// Transaction rate limiter exceeded
        TxRateLimitExceeded,
        /// PeerId format invalid
        InvalidPeerId,
        /// PeerId format invalid
        InvalidBootnodePeerId,
        InvalidMultiaddr,
        /// Coldkey not whitelisted to register
        ColdkeyRegistrationWhitelist,
        ValidatorIdNotInWhitelist,
        MaxRegisteredNodes,
        MaxQueuedNodes,
        /// A validator identity already owns the maximum cumulative number of subnet nodes.
        MaxValidatorNodes,
        /// Wallet doesn't have enough balance to register subnet
        NotEnoughBalanceToRegisterSubnet,
        UniqueParameterTaken,
        /// Conditions to activate subnet no reached, see documentation
        SubnetActivationConditionsNotMetYet,
        /// Subnet registration cost is greater than max cost value
        CostGreaterThanMaxCost,
        /// Activation opens passed the MinSubnetRegistrationEpochs from the time of registration
        MinSubnetRegistrationEpochsNotMet,
        InvalidMaxRegisteredNodes,
        /// The number of initial coldkeys must be greater than or equal to the minimum nodes requirement
        InvalidSubnetRegistrationInitialColdkeys,
        /// Bootnodes is empty
        BootnodesEmpty,
        /// Subnet name exceeds configured metadata byte limit.
        SubnetNameTooLong,
        /// Subnet repository exceeds configured URL byte limit.
        SubnetRepoTooLong,
        /// Subnet description exceeds configured metadata byte limit.
        SubnetDescriptionTooLong,
        /// Subnet misc metadata exceeds configured metadata byte limit.
        SubnetMiscTooLong,
        /// Subnet bootnode multiaddress exceeds configured URL byte limit.
        SubnetBootnodeTooLong,
        InvalidSubnetMinStake,
        InvalidSubnetMaxStake,
        // Min stake must be lesser than the max stake
        InvalidSubnetStakeParameters,
        InvalidMinDelegateStakePercentage,
        InvalidDelegateStakePercentage,
        InvalidQueueImmunityEpochs,
        InvalidMatrixNodeImmunityEpochs,
        DelegateStakePercentageUpdateTooSoon,
        ValidatorNodeDelegateStakeWeightUpdateTooSoon,
        ConsensusValidatorNodeCountDecayUpdateTooSoon,
        ConsensusValidatorStakeWeightPowerUpdateTooSoon,
        /// A pending owner parameter update is active this subnet epoch and cannot be replaced until the next subnet epoch.
        OwnerParameterUpdatePendingActivation,
        ValidatorNodeDelegateStakeWeightsLengthMismatch,
        DuplicateValidatorNodeDelegateStakeWeight,
        InvalidValidatorNodeDelegateStakeWeightTotal,
        /// The distance between the current rate and new rate is too large, see MaxSubnetDelegateStakeRewardsPercentageChange
        DelegateStakePercentageAbsDiffTooLarge,

        // Admin
        /// Invalid maximimum subnets, must not exceed maximum allowable
        InvalidMaxSubnets,
        InvalidMinDelegateStakeDeposit,
        InvalidMaxBootnodes,
        InvalidMaxSubnetBootnodeAccess,
        NoAvailableSlots,
        /// The monotonically increasing subnet identifier space has been exhausted.
        SubnetIdExhausted,
        /// Invalid maximimum subnet nodes, must not exceed maximimum allowable
        InvalidMaxSubnetNodes,
        /// Invalid percent number, must be in 1e18 format. Used for elements that only require correct format
        InvalidPercent,
        InvalidSubnetNetFlowK,
        MinSubnetNodeReputation,
        InvalidAbsentDecreaseReputationFactor,
        InvalidIncludedIncreaseReputationFactor,
        InvalidNonConsensusAttestorDecreaseReputationFactor,
        InvalidNonValidatorAbsentDecreaseReputationFactor,
        InvalidValidatorNonConsensusSubnetNodeReputationFactor,
        InvalidBelowMinWeightDecreaseReputationFactor,
        InvalidNonAttestorDecreaseReputationFactor,
        InvalidValidatorRewardK,
        InvalidAttestorRewardExponent,
        InvalidStrongRejectionThreshold,
        /// Invalid values
        InvalidValues,
        /// Global unpause discarded this round; wait for the next assigned-slot election.
        ConsensusRoundCancelled,
        InvalidDelegateStakeSubnetRemovalInterval,
        InvalidSubnetRemovalCheckInterval,
        InvalidMinSubnetRegistrationEpochs,
        InvalidSubnetRegistrationEpochs,
        InvalidStakeCooldownEpochs,
        InvalidMaxUnbondings,
        InvalidDelegateStakeCooldownEpochs,
        InvalidNodeDelegateStakeCooldownEpochs,

        // Staking
        /// u128 -> BalanceOf conversion error
        CouldNotConvertToBalance,
        InvalidAmount,
        /// Not enough balance on Account to stake and keep alive
        NotEnoughBalanceToStake,
        /// Amount will kill account
        BalanceWithdrawalError,
        /// Burn failed, amount will kill account
        BalanceBurnError,
        /// Not enough stake to withdraw
        NotEnoughStakeToWithdraw,
        TransferToSelfNotAllowed,
        MaxStakeReached,
        MinDelegateStakeDepositNotReached,
        // if min stake not met on both stake and unstake
        MinStakeNotReached,
        // delegate staking
        CouldNotConvertToShares,
        /// A deposit or redemption must provide a non-zero caller-defined minimum output.
        InvalidStakeMinimumOutput,
        /// The current exchange rate would return less than the caller's minimum output.
        StakeSlippageExceeded,
        /// Delegate-pool assets exist without any corresponding real shares.
        DelegatePoolInvariantViolation,
        ConsensusOperationPoolGenerationMismatch,
        NodeStakeReservedForPendingSlash,
        PendingNodeSlashReservationLimit,
        PendingNodeSlashReservationMissing,
        /// Rewards may only enter a pool with delegator-owned circulating shares.
        DelegatePoolNotActive,
        // Maximum unlockings reached for the unbonding ledger, see MaxUnbondings
        MaxUnlockingsReached,
        /// Maximum queued swap calls reached.
        SwapQueueFull,
        /// The monotonic queued-swap identifier has no remaining value that can be allocated.
        SwapQueueIdExhausted,
        /// A queued swap must escrow a non-zero amount of source principal.
        ZeroSwapBalance,
        /// The caller's minimum destination-share constraint must be non-zero.
        InvalidSwapMinimumShares,
        /// The execution deadline must include the complete mandatory queue delay.
        InvalidSwapDeadline,
        NoStakeUnbondingsOrCooldownNotMet,
        /// Elected validator on current epoch cannot remove to ensure they are able to be rewarded or penalized
        ElectedValidatorCannotRemove,
        /// Shares entered is zero, must be greater than
        SharesZero,
        /// Amount entered is zero, must be greater than
        AmountZero,

        /// Consensus submission doesn't exist on this epoch
        InvalidSubnetConsensusSubmission,
        SubnetActivatedAlready,

        // Validation and Attestation
        /// Subnet rewards data already submitted by validator
        SubnetRewardsAlreadySubmitted,
        SubnetEpochDataIsNone,
        /// Not epoch validator
        InvalidValidator,
        /// Validator not elected on subnet epoch
        NoElectedValidator,
        /// Already attested validator data
        AlreadyAttested,
        /// Score overflow
        ScoreOverflow,
        /// A node's normalized Q18 score exceeds the network consensus weight cap.
        MaxSubnetNodeConsensusWeightExceeded,
        /// Election-time voting weights are missing or inconsistent with the elected round.
        InvalidConsensusAttestorWeightSnapshot,
        ElectionSlotInsertFail,
        /// Not the key owner
        NotKeyOwner,
        /// Subnet Node param A must be unique
        SubnetNodeUniqueParamTaken,
        /// Burn amount exceeds maximum burn amount allowable
        MaxBurnAmountExceeded,
        /// No change between current and new delegate reward rate, make sure to increase or decrease it
        NoDelegateRewardRateChange,
        /// Invalid delegate reward rate above 100%
        InvalidDelegateRewardRate,
        /// Invalid delegate account rate above 100%, if setting to 0, set both account_id and rate to None
        InvalidDelegateAccountRate,
        InvalidDelegateAccountParameters,
        DelegateAccountIdIsNone,
        DelegateAccountRateIsNone,
        DelegateAccountCannotBeHotkey,
        DelegateAccountCannotBeColdkey,
        /// Rate of change to great for decreasing reward rate, see MaxRewardRateDecrease
        SurpassesMaxRewardRateDecrease,
        /// Too many updates to reward rate in the NodeRewardRateUpdatePeriod
        MaxRewardRateUpdates,
        /// Transactions are paused
        Paused,

        // Keys
        /// Hotkey has an owner and hotkeys must be unique to each node. If you're the owner, use a fresh hotkey
        HotkeyHasOwner,
        ColdkeyMatchesHotkey,
        NoCommitFound,
        /// Reveal doesn't match commit or no commit
        RevealMismatch,
        /// Commits vector is empty
        CommitsEmpty,
        /// Reveals vector is empty
        RevealsEmpty,
        /// This Overwatch node already submitted its commitment batch for the epoch.
        AlreadyCommitted,
        /// This Overwatch node already submitted its complete reveal batch for the epoch.
        AlreadyRevealed,
        /// An Overwatch commit or reveal batch contains a duplicate subnet ID.
        DuplicateOverwatchSubnetId,
        /// Reveal subnet IDs must exactly match the node's complete commitment set.
        RevealSetMismatch,
        /// Invalid subnet weight, must be below percentage factor 1e18
        InvalidWeight,
        /// Maximum overwatch nodes reached
        MaxOverwatchNodes,
        /// The active Overwatch epoch already contains the maximum number of distinct subnets.
        MaxOverwatchRevealSubnets,
        /// The active Overwatch epoch already contains the maximum number of unique reveal records.
        MaxOverwatchRevealRecords,
        /// Overwatch registration is disabled during the bootstrap Overwatch epoch (epoch zero)
        OverwatchEpochIsZero,
        MissingOverwatchEpochSnapshot,
        OverwatchNodeNotEligibleForEpoch,
        /// Account already in bootnode access list
        InBootnodeAccessList,
        /// Account not in bootnode access list
        NotInAccessList,
        /// Maximum bootnodes reached, see MaxBootnodes
        TooManyBootnodes,
        /// Caller cannot access this function
        InvalidAccess,
        /// Not in the commit period of the epoch
        NotCommitPeriod,
        /// Not in the reveal period of the epoch
        NotRevealPeriod,
        /// Overwatch node ID doesn't exist
        InvalidOverwatchNodeId,
        /// Validator already owns an active Overwatch node
        ValidatorAlreadyHasOverwatchNode,
        /// No further monotonic Overwatch node ID can be allocated
        OverwatchNodeIdExhausted,
        /// Maximum number of accounts for bootnode update access
        MaxSubnetBootnodeAccess,
        /// Swap call not found under ID
        SwapCallNotFound,
        /// Validator identity is not authorized to operate an Overwatch node.
        ValidatorNotOverwatchWhitelisted,
        /// Whitelist approval cannot be revoked while the validator owns an active Overwatch node.
        ActiveOverwatchNodeCannotBeUnwhitelisted,
        MultiaddrInvalidVarint,
        MultiaddrInvalidProtocol,
        MultiaddrInvalidAddress,
        MultiaddrTruncated,
        /// Queued swap principal is below the minimum queued swap balance.
        SwapBalanceBelowMinimum,
        /// The active node election index is missing or disagrees with its slot vector.
        InvalidNodeElectionSlotIndex,
        InvalidConsensusMechanism,
        InvalidMatrixVotingBounds,
        MatrixVotingParametersOutOfBounds,
        InvalidMatrixReputationBounds,
        MatrixReputationOutOfBounds,
        InvalidMatrixEpochLength,
        InvalidMatrixScores,
        MatrixRoundNotFound,
        MatrixRoundClosed,
        MatrixNodeQuarantined,
        /// The immediately preceding subnet epoch has no usable Matrix result.
        MatrixPreviousEpochWeightsUnavailable,
        /// No live node with a previous-epoch weight is outside Matrix immunity.
        NoMatrixNodeEligibleForReplacement,
    }

    /// Consensus mechanism used by a subnet.
    ///
    /// New variants must be appended with an explicit, previously unused SCALE codec index.
    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub enum ConsensusMechanism {
        #[codec(index = 0)]
        Attestation,
        #[codec(index = 1)]
        Matrix,
    }

    impl Default for ConsensusMechanism {
        fn default() -> Self {
            Self::Attestation
        }
    }

    /// Subnet identity, metadata, and lifecycle state. Activation sets the first local
    /// consensus epoch; registered subnets have no consensus eligibility yet.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    pub struct SubnetData {
        pub id: u32,
        pub friendly_id: u32,
        pub name: Vec<u8>,
        pub repo: Vec<u8>,
        pub description: Vec<u8>,
        pub misc: Vec<u8>,
        pub consensus_mechanism: ConsensusMechanism,
        pub state: SubnetState,
        pub consensus_eligible_from_subnet_epoch: Option<u32>,
    }

    /// Operational states of a subnet in its lifecycle.
    ///
    /// This enum tracks a subnet from registration through activation. Subnets progress through
    /// these states based on time, owner actions, and network conditions.
    ///
    /// # Variants
    ///
    /// * `Registered` - The subnet has been registered but not yet activated. During this
    ///   state, the subnet is in its enactment period where only whitelisted coldkeys from
    ///   `initial_coldkeys` can register nodes and users can delegate stake before the
    ///   enactment period.
    ///
    /// * `Active` - The subnet can perform preparation maintenance. It participates in
    ///   consensus once its `consensus_eligible_from_subnet_epoch` has been reached.
    ///
    /// # State Transitions
    ///
    /// The typical lifecycle is:
    /// ```text
    /// Registered → Active
    ///     ↓           ↓
    /// Removed (terminal state, not in enum)
    /// ```
    #[derive(
        Default,
        EnumIter,
        FromRepr,
        Copy,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub enum SubnetState {
        #[default]
        Registered,
        Active,
    }

    /// Configuration data for a subnet during its registration phase before activation.
    ///
    /// This struct contains all the parameters and metadata needed to register a new subnet.
    /// Once the subnet completes its enactment period and becomes active, this data is used
    /// to initialize the operational subnet configuration.
    ///
    /// # Fields
    ///
    /// ## Identity (Unique)
    ///
    /// * `name` - Unique name of the subnet. No two subnets can share the same name.
    /// * `repo` - Unique repository URL pointing to the open-source subnet codebase.
    ///   Must be distinct from all other subnet repositories.
    /// * `description` - Text description explaining the subnet's purpose, goals, and
    ///   functionality. Multiple subnets can have similar descriptions.
    /// * `misc` - Miscellaneous metadata or additional information that doesn't fit
    ///   other categories. Non-unique across subnets.
    /// * `min_stake` - Minimum stake balance required for a subnet node to register and
    ///   participate in this subnet. Creates an economic barrier to entry.
    /// * `max_stake` - Maximum stake balance a single subnet node can hold. Promotes
    ///   decentralization by preventing excessive stake concentration.
    /// * `delegate_stake_percentage` - Percentage of subnet emissions allocated to delegate
    ///   stakers rather than node operators, represented as a fixed-point number (where
    ///   1e18 = 100%). Balances rewards between operators and supporters.
    /// * `initial_validators` - Set of coldkey accounts with the maximum number of nodes they can register
    //    while subnet is registering, granted permission to register nodes.
    ///   during the subnet's registration phase. After activation, registration typically
    ///   opens to all eligible participants.
    /// * `bootnodes` - Set of multiaddresses or connection information for official bootnodes
    ///   that help new nodes discover and connect to the subnet network. Can be updated by
    ///   the subnet owner and whitelisted accounts. This is informational metadata for
    ///   network coordination.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct RegistrationSubnetData<T: Config> {
        pub name: Vec<u8>,
        pub repo: Vec<u8>,
        pub description: Vec<u8>,
        pub misc: Vec<u8>,
        pub min_stake: u128,
        pub max_stake: u128,
        pub delegate_stake_percentage: u128,
        pub initial_validators: BTreeMap<u32, u32>,
        pub bootnodes: BTreeMap<PeerId, NetworkBytes<T>>,
        /// Required registration choice: Attestation (0) or Matrix (1).
        pub consensus_mechanism: ConsensusMechanism,
    }

    /// Complete subnet information aggregated for RPC queries.
    ///
    /// This struct provides a comprehensive view of a subnet's configuration, state, and
    /// statistics. It is designed as an RPC helper to allow external clients to query all
    /// relevant subnet data in a single call, avoiding multiple separate queries.
    ///
    /// # Fields
    ///
    /// * `id` - The unique subnet ID assigned at registration.
    /// * `name` - The human-readable name of the subnet.
    /// * `repo` - Repository URL where the subnet's code or documentation is hosted.
    /// * `description` - A text description explaining the subnet's purpose and functionality.
    /// * `misc` - Miscellaneous metadata that doesn't fit other categories.
    /// * `consensus_mechanism` - Consensus mechanism assigned to the subnet.
    /// * `state` - The current operational state of the subnet (registered or active).
    ///   See `SubnetState` for possible values.
    /// * `consensus_eligible_from_subnet_epoch` - First subnet-local epoch in which an active subnet
    ///   may elect a validator. This is absent for registered subnets.
    /// * `churn_limit` - Maximum Queued nodes admitted as Probation per eligible subnet epoch.
    ///   This does not limit Probation-to-Active promotions or node removals.
    /// * `churn_limit_multiplier` - The multiplier for the ChurnLimit
    /// * `min_stake` - Minimum stake required for a node to register and participate in this subnet.
    /// * `max_stake` - Maximum stake a single node can hold in this subnet, promoting
    ///   decentralization.
    /// * `queue_immunity_epochs` - Number of epochs a newly queued node is protected from
    ///   removal, giving them time to establish themselves.
    /// * `target_node_registrations_per_epoch` - Target number of new node registrations per
    ///   epoch, used to dynamically adjust burn rates.
    /// * `subnet_node_queue_epochs` - Number of epochs nodes spend in the queue before being
    ///   eligible for admission as Probation.
    /// * `pending_subnet_node_queue_epochs` - A scheduled queue-duration update and the subnet
    ///   epoch when it becomes effective.
    /// * `probation_rounds` - Consecutive qualifying inclusions required for promotion to Active,
    ///   together with full reputation. Non-qualifying rounds do not advance the counter.
    /// * `delegate_stake_percentage` - Percentage of subnet rewards allocated to delegate stakers,
    ///   represented as a fixed-point number (where 1e18 = 100%).
    /// * `node_burn_rate_alpha` - Smoothing factor (alpha) used in the exponential moving average
    ///   calculation for dynamic burn rate adjustments. Must be <= 1e18 (100%).
    /// * `max_registered_nodes` - Maximum registration-queue length, separate from the
    ///   network-wide cap on admitted Probation and Active nodes in each subnet.
    /// * `owner` - Optional account ID of the subnet owner who created and manages the subnet.
    /// * `pending_owner` - Optional account ID of a pending new owner during ownership transfer.
    /// * `registration_epoch` - Optional logical registration epoch, shifted forward on global
    ///   resume. Present throughout registration and enactment; removed on activation.
    /// * `slot_index` - Optional slot index if the subnet is scheduled for consensus operations
    ///   in a specific slot rotation.
    /// * `bootnode_access` - Set of coldkey accounts that are authorized to register and operate
    ///   bootnodes for this subnet.
    /// * `bootnodes` - Set of [{peer_id: multiaddress}] pairs or connection information for the subnet's bootnodes,
    ///   allowing new nodes to discover and join the network.
    /// * `total_nodes` - Total count of all registered nodes in the subnet, regardless of
    ///   classification or activity status.
    /// * `total_admitted_nodes` - Population occupying subnet capacity: Probation and Active.
    /// * `total_electable_nodes` - Count of nodes eligible to be elected as validators
    ///   (physical Active election slots; effective eligibility excludes pending removals).
    /// * `current_min_delegate_stake` - The governance-configured base delegate balance for all subnets.
    pub const DEFAULT_ABSENT_DECREASE_REPUTATION_FACTOR: u128 = 100000000000000000;
    pub const DEFAULT_INCLUDED_INCREASE_REPUTATION_FACTOR: u128 = 100000000000000000;
    pub const DEFAULT_BELOW_MIN_WEIGHT_DECREASE_REPUTATION_FACTOR: u128 = 100000000000000000;
    pub const DEFAULT_NON_ATTESTOR_DECREASE_REPUTATION_FACTOR: u128 = 100000000000000000;
    pub const DEFAULT_NON_CONSENSUS_ATTESTOR_DECREASE_REPUTATION_FACTOR: u128 = 100000000000000000;
    pub const DEFAULT_VALIDATOR_ABSENT_DECREASE_REPUTATION_FACTOR: u128 = 50000000000000000;
    pub const DEFAULT_VALIDATOR_NON_CONSENSUS_SUBNET_NODE_REPUTATION_FACTOR: u128 =
        50000000000000000;

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct SubnetReputationFactors {
        pub absent_decrease: u128,
        pub included_increase: u128,
        pub below_min_weight_decrease: u128,
        pub non_attestor_decrease: u128,
        pub non_consensus_attestor_decrease: u128,
        pub validator_absent_decrease: u128,
        pub validator_non_consensus_decrease: u128,
    }

    impl Default for SubnetReputationFactors {
        fn default() -> Self {
            Self {
                absent_decrease: DEFAULT_ABSENT_DECREASE_REPUTATION_FACTOR,
                included_increase: DEFAULT_INCLUDED_INCREASE_REPUTATION_FACTOR,
                below_min_weight_decrease: DEFAULT_BELOW_MIN_WEIGHT_DECREASE_REPUTATION_FACTOR,
                non_attestor_decrease: DEFAULT_NON_ATTESTOR_DECREASE_REPUTATION_FACTOR,
                non_consensus_attestor_decrease:
                    DEFAULT_NON_CONSENSUS_ATTESTOR_DECREASE_REPUTATION_FACTOR,
                validator_absent_decrease: DEFAULT_VALIDATOR_ABSENT_DECREASE_REPUTATION_FACTOR,
                validator_non_consensus_decrease:
                    DEFAULT_VALIDATOR_NON_CONSENSUS_SUBNET_NODE_REPUTATION_FACTOR,
            }
        }
    }

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct PendingSubnetReputationFactors {
        pub effective_subnet_epoch: u32,
        pub factors: SubnetReputationFactors,
    }

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct SubnetReputationFactorSchedule {
        pub current: SubnetReputationFactors,
        pub pending: Option<PendingSubnetReputationFactors>,
    }

    impl Default for SubnetReputationFactorSchedule {
        fn default() -> Self {
            Self {
                current: SubnetReputationFactors::default(),
                pending: None,
            }
        }
    }

    impl SubnetReputationFactorSchedule {
        pub fn factors_for_epoch(&self, evaluated_subnet_epoch: u32) -> SubnetReputationFactors {
            match self.pending {
                Some(pending) if pending.effective_subnet_epoch <= evaluated_subnet_epoch => {
                    pending.factors
                }
                _ => self.current,
            }
        }

        pub fn pending_after(
            &self,
            current_subnet_epoch: u32,
        ) -> Option<PendingSubnetReputationFactors> {
            self.pending
                .filter(|pending| pending.effective_subnet_epoch > current_subnet_epoch)
        }
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct SubnetReputationFactorUpdates {
        pub absent_decrease: Option<u128>,
        pub included_increase: Option<u128>,
        pub below_min_weight_decrease: Option<u128>,
        pub non_attestor_decrease: Option<u128>,
        pub non_consensus_attestor_decrease: Option<u128>,
        pub validator_absent_decrease: Option<u128>,
        pub validator_non_consensus_decrease: Option<u128>,
    }

    impl SubnetReputationFactorUpdates {
        pub fn has_update(&self) -> bool {
            self.absent_decrease.is_some()
                || self.included_increase.is_some()
                || self.below_min_weight_decrease.is_some()
                || self.non_attestor_decrease.is_some()
                || self.non_consensus_attestor_decrease.is_some()
                || self.validator_absent_decrease.is_some()
                || self.validator_non_consensus_decrease.is_some()
        }
    }

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct SubnetInfo<T: Config> {
        pub id: u32,
        pub friendly_id: Option<u32>,
        pub name: Vec<u8>,
        pub repo: Vec<u8>,
        pub description: Vec<u8>,
        pub misc: Vec<u8>,
        pub consensus_mechanism: ConsensusMechanism,
        pub state: SubnetState,
        pub consensus_eligible_from_subnet_epoch: Option<u32>,
        pub churn_limit: u32,
        pub churn_limit_multiplier: u32,
        pub min_stake: u128,
        pub max_stake: u128,
        pub queue_immunity_epochs: u32,
        pub pending_queue_immunity_epochs: Option<PendingU32Update<T>>,
        pub matrix_node_immunity_epochs: Option<u32>,
        pub target_node_registrations_per_epoch: u32,
        pub node_registrations_this_epoch: u32,
        pub subnet_node_queue_epochs: u32,
        pub pending_subnet_node_queue_epochs: Option<PendingU32Update<T>>,
        pub probation_rounds: u32,
        pub pending_probation_rounds: Option<PendingU32Update<T>>,
        pub delegate_stake_percentage: u128,
        pub pending_delegate_stake_percentage:
            Option<PendingSubnetDelegateStakeRewardsPercentageUpdate<T>>,
        pub last_delegate_stake_rewards_update: u32,
        pub consensus_validator_node_count_decay: u128,
        pub pending_consensus_validator_node_count_decay: Option<PendingU128Update<T>>,
        pub last_consensus_validator_node_count_decay_update: Option<u32>,
        pub consensus_validator_stake_weight_power: u128,
        pub pending_consensus_validator_stake_weight_power: Option<PendingU128Update<T>>,
        pub last_consensus_validator_stake_weight_power_update: Option<u32>,
        pub node_burn_rate_alpha: u128,
        pub current_node_burn_rate: u128,
        pub max_registered_nodes: u32,
        pub owner: Option<T::AccountId>,
        pub pending_owner: Option<T::AccountId>,
        pub registration_epoch: Option<u32>,
        pub slot_index: Option<u32>,
        pub subnet_node_min_weight_decrease_reputation_threshold: u128,
        pub pending_subnet_node_min_weight_decrease_reputation_threshold:
            Option<PendingU128Update<T>>,
        pub reputation: u128,
        pub min_subnet_node_reputation: u128,
        pub pending_min_subnet_node_reputation: Option<PendingU128Update<T>>,
        pub absent_decrease_reputation_factor: u128,
        pub included_increase_reputation_factor: u128,
        pub below_min_weight_decrease_reputation_factor: u128,
        pub non_attestor_decrease_reputation_factor: u128,
        pub non_consensus_attestor_decrease_reputation_factor: u128,
        pub validator_absent_subnet_node_reputation_factor: u128,
        pub validator_non_consensus_subnet_node_reputation_factor: u128,
        pub pending_reputation_factors: Option<PendingSubnetReputationFactors>,
        pub bootnode_access: BTreeSet<T::AccountId>,
        pub bootnodes: BTreeMap<PeerId, NetworkBytes<T>>,
        pub total_nodes: u32,
        pub total_admitted_nodes: u32,
        pub total_electable_nodes: u32,
        pub current_min_delegate_stake: u128,
        pub total_subnet_stake: u128,
        pub total_subnet_delegate_stake_shares: u128,
        pub total_subnet_delegate_stake_balance: u128,
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Ord,
        PartialOrd,
        scale_info::TypeInfo,
    )]
    pub struct DelegateAccount<AccountId> {
        pub account_id: AccountId,
        pub rate: u128,
    }

    impl<AccountId> core::fmt::Debug for DelegateAccount<AccountId> {
        fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            fmt.debug_struct("DelegateAccount")
                .field("account_id", &"<opaque>")
                .field("rate", &self.rate)
                .finish()
        }
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct PeerInfo<T: Config> {
        pub peer_id: PeerId,
        pub multiaddr: Option<NetworkBytes<T>>,
    }

    /// Live operational state shared by admitted storage, queued storage, and the queue.
    /// Matrix uses Active as its sole admitted state; start_epoch marks first scoring eligibility.
    /// Networking/descriptive payloads belong to `SubnetNodeMetadata`.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct SubnetNode {
        pub id: u32,
        pub validator_id: u32,
        pub classification: SubnetNodeClassification,
    }

    /// Optional metadata, keyed by (subnet ID, node ID) across admission and deferred cleanup.
    #[derive(
        frame_support::DefaultNoBound,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct NodeMetadata<T: Config> {
        pub peer_info: Option<PeerInfo<T>>,
        pub bootnode_peer_info: Option<PeerInfo<T>>,
        pub client_peer_info: Option<PeerInfo<T>>,
        pub unique: Option<NetworkBytes<T>>,
        pub non_unique: Option<NetworkBytes<T>>,
    }

    impl<T: Config> NodeMetadata<T> {
        pub fn is_empty(&self) -> bool {
            self.peer_info.is_none()
                && self.bootnode_peer_info.is_none()
                && self.client_peer_info.is_none()
                && self.unique.is_none()
                && self.non_unique.is_none()
        }
    }

    /// Subnet Node Info
    /// RPC helper
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct SubnetNodeInfo<T: Config> {
        pub validator_id: Option<u32>,
        pub subnet_id: u32,
        pub subnet_node_id: u32,
        pub coldkey: T::AccountId,
        pub hotkey: T::AccountId,
        pub peer_info: Option<PeerInfo<T>>,
        pub bootnode_peer_info: Option<PeerInfo<T>>,
        pub client_peer_info: Option<PeerInfo<T>>,
        pub classification: SubnetNodeClassification,
        pub unique: Option<NetworkBytes<T>>,
        pub non_unique: Option<NetworkBytes<T>>,
        pub stake_balance: u128,
        pub subnet_node_reputation: Option<u128>,
        pub node_slot_index: Option<u32>,
        pub probation_progress: u32,
    }

    /// RPC helper for node stakes
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct SubnetNodeStakeInfo<AccountId> {
        pub subnet_id: Option<u32>,
        pub subnet_node_id: Option<u32>,
        pub hotkey: AccountId,
        pub balance: u128,
    }

    impl<AccountId> core::fmt::Debug for SubnetNodeStakeInfo<AccountId> {
        fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            fmt.debug_struct("SubnetNodeStakeInfo")
                .field("subnet_id", &self.subnet_id)
                .field("subnet_node_id", &self.subnet_node_id)
                .field("hotkey", &"<opaque>")
                .field("balance", &self.balance)
                .finish()
        }
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct NodeStakeInfo {
        pub subnet_id: Option<u32>,
        pub subnet_node_id: Option<u32>,
        pub balance: u128,
    }

    /// Ordered node lifecycle: Queued -> Probation -> Active.
    /// Queued nodes await capacity and queue maturity. Admitted Probation nodes can be scored
    /// but cannot vote, propose, or earn node rewards. Ordinary strongly endorsed inclusions
    /// advance probation; promotion also requires full reputation. Active nodes can participate
    /// in consensus and earn rewards. Bootstrap registrations enter Active directly.
    /// The order supports minimum-class checks; SCALE and precompile codes are 0, 1, and 2.
    #[derive(
        Default,
        EnumIter,
        FromRepr,
        Copy,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        Debug,
        Ord,
        scale_info::TypeInfo,
    )]
    pub enum SubnetNodeClass {
        #[default]
        Queued = 0,
        Probation = 1,
        Active = 2,
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        Ord,
        PartialOrd,
        scale_info::TypeInfo,
    )]
    pub struct SubnetNodeClassification {
        pub node_class: SubnetNodeClass,
        /// Queued: first logical queue epoch, excluding all global paused blocks.
        /// Probation/Active: first ordinary subnet-local epoch for this classification.
        /// Admission replaces the queued timestamp with the ordinary subnet epoch.
        /// Probation progress is tracked separately as qualifying inclusions, not elapsed time.
        pub start_epoch: u32,
    }

    impl SubnetNode {
        /// Supply a logical queue epoch for Queued nodes and an ordinary subnet epoch for
        /// admitted nodes, matching the clock of this node's stored classification.
        pub fn has_classification(&self, required: &SubnetNodeClass, subnet_epoch: u32) -> bool {
            self.classification.node_class >= *required
                && self.classification.start_epoch <= subnet_epoch
        }
    }

    /// Compact proposal-time node snapshot used by on-chain consensus settlement.
    ///
    /// Networking metadata and arbitrary node payloads are intentionally excluded: settlement
    /// only needs the node ID, validator identity, and proposal-time classification. Keeping the
    /// hot historical submission compact prevents unrelated RPC payload size from dominating the
    /// proof charged to `on_initialize`.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        scale_info::TypeInfo,
    )]
    pub struct ConsensusSubnetNode {
        pub id: u32,
        pub validator_id: u32,
        pub classification: SubnetNodeClassification,
    }

    impl From<&SubnetNode> for ConsensusSubnetNode {
        fn from(node: &SubnetNode) -> Self {
            Self {
                id: node.id,
                validator_id: node.validator_id,
                classification: node.classification.clone(),
            }
        }
    }

    /// Incentives protocol format
    ///
    /// Scoring is calculated off-chain between subnet nodes hosting AI subnets together
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    pub struct SubnetNodeConsensusData {
        pub subnet_node_id: u32,
        pub score: u128,
    }

    /// Identity data associated with a coldkey account.
    ///
    /// This struct stores public identity information that coldkey holders can set to
    /// identify themselves. It provides a standardized way for subnet
    /// owners, validators, and other participants to share contact information and
    /// branding with the community.
    ///
    /// # Fields
    ///
    /// * `name` - The display name or project name associated with this coldkey.
    ///   Limited to `T::MaxVectorLength` bytes.
    /// * `url` - A website URL for the project or entity. This could be a personal
    ///   website, project homepage, or documentation site. Limited to `T::MaxUrlLength` bytes.
    /// * `image` - A URL to an avatar, logo, or profile image. Limited to
    ///   `T::MaxUrlLength` bytes.
    /// * `discord` - Discord username or server identifier for community contact.
    ///   Limited to `T::MaxSocialIdLength` bytes.
    /// * `x` - X (formerly Twitter) handle or profile URL for social media presence.
    ///   Limited to `T::MaxSocialIdLength` bytes.
    /// * `telegram` - Telegram username or group identifier for direct communication.
    ///   Limited to `T::MaxSocialIdLength` bytes.
    /// * `github` - GitHub username or repository URL for open source projects and code.
    ///   Limited to `T::MaxUrlLength` bytes.
    /// * `hugging_face` - Hugging Face profile or model repository URL for AI/ML projects.
    ///   Limited to `T::MaxUrlLength` bytes.
    /// * `description` - A text description of the project, entity, or purpose of this coldkey.
    ///   Limited to `T::MaxVectorLength` bytes.
    /// * `misc` - Miscellaneous additional information that doesn't fit other categories.
    ///   Can be used for custom metadata or supplementary details. Limited to
    ///   `T::MaxVectorLength` bytes.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct IdentityData<T: Config> {
        pub name: Option<NetworkBytes<T>>,
        pub url: Option<NetworkUrl<T>>,
        pub image: Option<NetworkUrl<T>>,
        pub discord: Option<NetworkSocialId<T>>,
        pub x: Option<NetworkSocialId<T>>,
        pub telegram: Option<NetworkSocialId<T>>,
        pub github: Option<NetworkUrl<T>>,
        pub hugging_face: Option<NetworkUrl<T>>,
        pub description: Option<NetworkBytes<T>>,
        pub misc: Option<NetworkBytes<T>>,
    }

    /// Attestation entry for validator consensus submissions.
    ///
    /// This struct records when a validator attested to a consensus submission and
    /// allows them to include optional arbitrary data. It is stored in the `attests`
    /// map of `ConsensusData` to track which validators have reviewed and approved
    /// the consensus data.
    ///
    /// # Fields
    ///
    /// * `block` - The block number at which this attestation was made. This provides
    ///   a timestamp for when the validator attested and can be used to track attestation
    ///   timing relative to the consensus submission.
    /// * `attestor_progress` - The percentage progress from the validator proposal to when attestor attests
    /// * `reward_factor` - The percentage factor against the reward the attestor receives
    /// * `data` - Optional arbitrary attestation data that the validator can include.
    ///   This data is not used in any onchain logic but allows validators to attach
    ///   metadata, signatures, or other information for off-chain verification or
    ///   coordination purposes.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct AttestEntry<T: Config> {
        pub block: u32,
        pub attestor_progress: u128,
        pub reward_factor: u128,
        pub data: Option<ValidatorArgs<T>>,
    }

    /// Snapshotted attestor weights for a subnet consensus submission.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        scale_info::TypeInfo,
    )]
    pub struct ConsensusAttestorWeightSnapshot {
        pub weights: BTreeMap<u32, u128>,
        pub total_weight: u128,
    }

    /// Validator identity, candidate set, and immutable policy selected for a subnet epoch.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        scale_info::TypeInfo,
    )]
    pub struct ElectedConsensusRound {
        pub validator_subnet_node_id: u32,
        pub validator_id: u32,
        pub eligible_subnet_node_ids: Vec<u32>,
        pub eligible_validator_identity_ids: BTreeMap<u32, u32>,
        /// Direct node principal exposed to penalties for this round. Later stake additions must
        /// not inherit liability for conduct that predates them.
        pub validator_node_stake_balance: u128,
        pub policy: AttestationPolicySnapshot,
    }

    /// This struct represents the processed consensus submission. It is generated
    /// during the `precheck_subnet_consensus_submission` process and contains all
    /// the information needed for reward distribution and subnet state updates.
    ///
    /// # Fields
    ///
    /// * `validator_subnet_node_id` - The subnet node ID of the validator who originally
    ///   proposed this consensus data.
    /// * `validator_node_stake_balance` - Direct node principal snapshotted at election and
    ///   therefore exposed to this round's node penalty.
    /// * `validator_epoch_progress` - The percent process of the epoch when the validator submitted
    ///   consensus data, represented as 1e18.
    /// * `validator_reward_factor` - The reward factor of the validator.
    /// * `attestation_ratio` - The snapshotted attestor-weight ratio that has attested to this
    ///   consensus submission, represented as a fixed-point number (where 1e18 = 100%). This
    ///   indicates the stake-weighted level of agreement among validators for this submission.
    /// * `identity_attestation_ratio` - The ratio of eligible validator identities that attested.
    /// * `identity_attestation_count` - The number of unique eligible validator identities that attested.
    /// * `eligible_validator_identity_count` - The number of unique eligible validator identities
    ///   in the proposal snapshot.
    /// * `weight_sum` - The total sum of all scores in the consensus data. This is used
    ///   for normalization during reward distribution and helps prevent overflow issues.
    /// * `data_length` - The number of peers included in the consensus data. This provides
    ///   quick access to the size of the consensus without iterating through the data vector.
    /// * `data` - A vector of consensus data entries, where each entry contains a subnet
    ///   node ID and their corresponding score. Only Probation and Active peers
    ///   are present in this vector.
    /// * `attests` - A map of subnet node IDs to their attestation entries. Each entry
    ///   contains the block number when the attestation was made and optional attestation
    ///   data. This tracks which validators have attested to this consensus submission.
    /// * `subnet_nodes` - Admitted Probation and Active nodes captured at proposal time
    ///   for settlement. Only nodes captured as Active can attest and earn node rewards.
    /// * `prioritize_queue_node_id` - Optional node ID from the registration queue to
    ///   move to the front of the queue. This is set by the proposing validator and
    ///   executed during consensus finalization if the submission is accepted.
    /// * `remove_queue_node_id` - Optional node ID from the registration queue to remove.
    ///   This is set by the proposing validator and executed during consensus finalization
    ///   if the submission is accepted and the node has passed its immunity period.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct ConsensusSubmissionData<T: Config> {
        pub policy: AttestationPolicySnapshot,
        pub validator_subnet_node_id: u32,
        /// Direct node principal snapshotted when this round's validator was elected.
        pub validator_node_stake_balance: u128,
        pub validator_epoch_progress: u128,
        pub validator_reward_factor: u128,
        pub attestation_ratio: u128,
        pub identity_attestation_ratio: u128,
        pub identity_attestation_count: u32,
        pub eligible_validator_identity_count: u32,
        pub weight_sum: u128,
        pub data_length: u32,
        pub data: Vec<SubnetNodeConsensusData>,
        pub attests: BTreeMap<u32, AttestEntry<T>>, // subnet_node_id: AttestEntry
        pub subnet_nodes: Vec<ConsensusSubnetNode>,
        pub prioritize_queue_node_id: Option<u32>,
        pub remove_queue_node_id: Option<u32>,
    }

    /// Reasons for a subnet's removal from the network.
    ///
    /// This enum tracks why a subnet was removed, which is important for
    /// transparency and debugging. The reason is recorded when a subnet is
    /// deactivated or removed from the network.
    ///
    /// # Variants
    ///
    /// * `MinReputation` - The subnet has went below the minimum reputation value
    ///   allowed and is being removed as a consequence of repeated violations or failures.
    /// * `MinSubnetNodes` - The subnet's admitted node count has fallen below the minimum
    ///   required threshold, making it unable to maintain consensus and operation.
    /// * `MinSubnetDelegateStake` - The subnet's delegate stake balance has fallen below
    ///   the minimum required supply, indicating insufficient economic support to continue.
    /// * `Council` - The subnet was manually removed by council governance decision,
    ///   typically for policy violations or network health reasons.
    /// * `EnactmentPeriod` - The subnet was registered but never activated within the
    ///   required enactment period, indicating abandonment or inability to launch.
    /// * `MaxSubnets` - The network has reached maximum subnet capacity, and this subnet
    ///   was removed as the lowest-rated subnet to make room for new registrations.
    /// * `Owner` - The subnet owner voluntarily removed their own subnet.
    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        scale_info::TypeInfo,
    )]
    pub enum SubnetRemovalReason {
        MinReputation,
        MinSubnetNodes,
        MinSubnetDelegateStake,
        Council,
        EnactmentPeriod,
        MaxSubnets,
        Owner,
        /// Attestation activation requires three distinct eligible validator identities.
        MinValidatorIdentities,
    }

    /// Internal result of a weight-guarded preliminary subnet-removal attempt.
    #[must_use]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum SubnetRemovalOutcome {
        /// The subnet was removed and its reserved cleanup weight was consumed.
        Removed,
        /// The subnet remains because the hook did not have enough weight for this attempt.
        Deferred,
    }

    /// Consensus data for a subnet epoch, storing the validator's submission and attestations.
    ///
    /// This struct represents the complete consensus state for a subnet during a specific epoch.
    /// It is initially created and stored in `propose_attestation` when the elected validator
    /// submits their consensus data, and is subsequently updated in `attest` as other validators
    /// attest to the submission.
    ///
    /// # Fields
    ///
    /// * `validator_id` - The subnet node ID of the elected validator for this epoch who
    ///   proposed the consensus data. This validator is responsible for submitting the initial
    ///   scores and queue management decisions.
    /// * `block` - Block proposed.
    /// * `validator_epoch_progress` - The percent process of the epoch when the validator submitted
    ///   consensus data, represented as 1e18.
    /// * `validator_reward_factor` - The reward factor of the validator for this epoch, represented as 1e18.
    /// * `validator_ids` - A vector of all subnet node IDs that are eligible to attest consensus (and be validators)
    /// * `validator_identity_ids` - The proposal-time mapping from each eligible subnet node ID
    ///   to its validator identity, used to count independent attestors.
    /// * `attests` - A map of subnet node IDs to their attestation entries, tracking which
    ///   validators have attested to this consensus submission. Each entry contains the block
    ///   number when the attestation was made and optional attestation data. The proposer is added
    ///   automatically when it submits the consensus data.
    /// * `subnet_nodes` - Admitted Probation and Active nodes captured at proposal time
    ///   for settlement. Only nodes captured as Active can attest and earn node rewards.
    /// * `prioritize_queue_node_id` - Optional node ID from the registration queue to move
    ///   to the front of the queue. Set by the proposing validator and executed during consensus
    ///   finalization if the submission achieves sufficient attestation. The node must exist
    ///   in the queue for this operation to be applied.
    /// * `remove_queue_node_id` - Optional node ID from the registration queue to remove.
    ///   Set by the proposing validator and executed during consensus finalization if the
    ///   submission achieves sufficient attestation and the node has passed its immunity period.
    /// * `data` - A vector of consensus data entries submitted by the elected validator,
    ///   where each entry contains a subnet node ID and their corresponding performance score.
    ///   Only Probation and Active peers are retained, and duplicates are automatically
    ///   removed based on subnet node ID.
    /// * `args` - Optional arbitrary arguments for subnet-specific validation and coordination.
    ///   This data is not used in any onchain logic but allows subnets to pass custom parameters
    ///   that validators can use for off-chain validation or coordination purposes.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct ConsensusData<T: Config> {
        pub validator_id: u32, // Chosen validator of the epoch
        pub block: u32,
        pub validator_epoch_progress: u128,
        pub validator_reward_factor: u128,
        pub validator_ids: Vec<u32>, // All validator subnet node IDs of the epoch
        pub validator_identity_ids: BTreeMap<u32, u32>, // subnet node ID -> validator ID, snapshotted at proposal time
        pub attests: BTreeMap<u32, AttestEntry<T>>, // Count of attestations of the submitted data (node ID, (block, data))
        pub subnet_nodes: Vec<ConsensusSubnetNode>,
        pub prioritize_queue_node_id: Option<u32>,
        pub remove_queue_node_id: Option<u32>,
        pub data: Vec<SubnetNodeConsensusData>, // Data submitted by chosen validator
        pub args: Option<ValidatorArgs<T>>, // Optional arguements to pass for subnet to validate
        /// Checked total of the canonical proposal scores; immutable after proposal creation.
        pub weight_sum: u128,
        /// Distinct identities in `validator_identity_ids`, after proposal-time quarantine filtering.
        /// This denominator is immutable; the number of actual attesting identities is not.
        pub eligible_validator_identity_count: u32,
    }

    /// Subnet epoch data
    ///
    /// # Fields
    ///
    /// * `subnet_epoch` - The subnet epoch
    /// * `subnet_epoch_progression` - The subnet epoch progression as a percentage using 1e18 as 1.0
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    pub struct SubnetEpochData {
        pub subnet_epoch: u32,
        pub subnet_epoch_progression: u128,
    }

    /// This struct represents the breakdown of how total subnet rewards are allocated
    /// across different participants in the subnet ecosystem. It is generated during
    /// the `calculate_rewards_with_policy` process and provides a complete view of reward distribution
    /// for a single epoch.
    ///
    /// # Fields
    ///
    /// * `overall_subnet_reward` - The total rewards allocated to the entire subnet for
    ///   this epoch. This is the sum of all other reward components and represents the
    ///   complete reward pool before any distribution.
    /// * `subnet_owner_reward` - The portion of rewards allocated to the subnet owner.
    ///   This is calculated first and taken from the overall subnet reward as compensation
    ///   for creating and maintaining the subnet.
    /// * `subnet_rewards` - The remaining rewards for the subnet after the owner's portion
    ///   has been deducted. This amount is further divided between delegate stakers and
    ///   subnet nodes. Equals `overall_subnet_reward - subnet_owner_reward`.
    /// * `delegate_stake_rewards` - The portion of subnet rewards designated for distribution
    ///   to delegate stakers. These are participants who have staked tokens to support the
    ///   subnet and share in its rewards.
    /// * `subnet_node_rewards` - The portion of subnet rewards allocated for distribution
    ///   among eligible historical Active nodes based on their consensus scores. This represents
    ///   the reward pool that will be split according to node performance.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
    )]
    pub struct RewardsData {
        pub overall_subnet_reward: u128,
        pub subnet_owner_reward: u128,
        pub subnet_rewards: u128,
        pub delegate_stake_rewards: u128,
        pub subnet_node_rewards: u128,
    }

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct PendingSubnetDelegateStakeRewardsPercentageUpdate<T: Config> {
        pub value: u128,
        pub effective_subnet_epoch: u32,
        pub owner: T::AccountId,
    }

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct PendingU32Update<T: Config> {
        pub value: u32,
        pub effective_subnet_epoch: u32,
        pub owner: T::AccountId,
    }

    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct PendingU128Update<T: Config> {
        pub value: u128,
        pub effective_subnet_epoch: u32,
        pub owner: T::AccountId,
    }

    // Overwatch nodes

    /// A closed Overwatch epoch waiting to be finalized.
    ///
    /// This compact header records reveal cardinalities used for hook weight selection. Opening
    /// membership and economic inputs remain in the separately keyed epoch snapshot.
    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct PendingOverwatchSettlementData {
        pub epoch: u32,
        pub reveal_records: u32,
    }

    /// Opening stake for one eligible Overwatch node.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Copy,
        Clone,
        PartialOrd,
        PartialEq,
        Eq,
        DebugNoBound,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct OverwatchNodeStakeSnapshot {
        pub stake: u128,
    }

    /// Economic and membership inputs captured before an Overwatch epoch opens.
    ///
    /// This remains separate from [`PendingOverwatchSettlementData`] so the pending header stays
    /// compact enough for hook weight selection. Stake, factor, and budget stay fixed. Only
    /// governance disqualification can remove eligibility; voluntary exit retains accepted work.
    /// An empty cohort is valid and is distinct from a missing snapshot.
    #[derive(Encode, Decode, codec::DecodeWithMemTracking, DebugNoBound, scale_info::TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct OverwatchEpochSnapshot<T: Config> {
        pub stake_weight_factor: u128,
        pub reward_budget: u128,
        pub nodes: BoundedBTreeMap<u32, OverwatchNodeStakeSnapshot, T::MaxOverwatchNodesUpperBound>,
    }

    impl<T: Config> Default for OverwatchEpochSnapshot<T> {
        fn default() -> Self {
            Self {
                stake_weight_factor: 0,
                reward_budget: 0,
                nodes: BoundedBTreeMap::new(),
            }
        }
    }

    impl<T: Config> Clone for OverwatchEpochSnapshot<T> {
        fn clone(&self) -> Self {
            Self {
                stake_weight_factor: self.stake_weight_factor,
                reward_budget: self.reward_budget,
                nodes: self.nodes.clone(),
            }
        }
    }

    impl<T: Config> PartialEq for OverwatchEpochSnapshot<T> {
        fn eq(&self, other: &Self) -> bool {
            self.stake_weight_factor == other.stake_weight_factor
                && self.reward_budget == other.reward_budget
                && self.nodes == other.nodes
        }
    }

    impl<T: Config> Eq for OverwatchEpochSnapshot<T> {}

    /// Cardinalities accumulated while an Overwatch epoch is accepting reveals.
    ///
    /// Reveal rows identify participating nodes directly. Per-subnet counts retain only the
    /// bounded information needed to update the global record count when a node is removed.
    #[derive(Encode, Decode, codec::DecodeWithMemTracking, DebugNoBound, scale_info::TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct OverwatchRevealStats<T: Config> {
        pub records: u32,
        pub subnet_revealer_counts: BoundedBTreeMap<u32, u32, T::MaxPhysicalSubnetsUpperBound>,
    }

    impl<T: Config> Default for OverwatchRevealStats<T> {
        fn default() -> Self {
            Self {
                records: 0,
                subnet_revealer_counts: BoundedBTreeMap::new(),
            }
        }
    }

    impl<T: Config> Clone for OverwatchRevealStats<T> {
        fn clone(&self) -> Self {
            Self {
                records: self.records,
                subnet_revealer_counts: self.subnet_revealer_counts.clone(),
            }
        }
    }

    impl<T: Config> PartialEq for OverwatchRevealStats<T> {
        fn eq(&self, other: &Self) -> bool {
            self.records == other.records
                && self.subnet_revealer_counts == other.subnet_revealer_counts
        }
    }

    impl<T: Config> Eq for OverwatchRevealStats<T> {}

    /// Opening stake and accepted reveals retained for the latest effective Overwatch signal.
    /// Governance disqualification may purge a node before this signal is superseded.
    #[derive(Encode, Decode, codec::DecodeWithMemTracking, DebugNoBound, scale_info::TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct LatestOverwatchNodeSignalInput<T: Config> {
        pub stake: u128,
        pub reveals: BoundedBTreeMap<u32, u128, T::MaxPhysicalSubnetsUpperBound>,
    }

    impl<T: Config> Clone for LatestOverwatchNodeSignalInput<T> {
        fn clone(&self) -> Self {
            Self {
                stake: self.stake,
                reveals: self.reveals.clone(),
            }
        }
    }

    impl<T: Config> PartialEq for LatestOverwatchNodeSignalInput<T> {
        fn eq(&self, other: &Self) -> bool {
            self.stake == other.stake && self.reveals == other.reveals
        }
    }

    impl<T: Config> Eq for LatestOverwatchNodeSignalInput<T> {}

    /// Opening stake and accepted reveals retained for the latest effective Overwatch signal.
    /// Its node map is purge-only between finalizations.
    #[derive(Encode, Decode, codec::DecodeWithMemTracking, DebugNoBound, scale_info::TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct LatestFinalizedOverwatchSignalInput<T: Config> {
        pub source_epoch: u32,
        pub stake_weight_factor: u128,
        pub nodes:
            BoundedBTreeMap<u32, LatestOverwatchNodeSignalInput<T>, T::MaxOverwatchNodesUpperBound>,
    }

    impl<T: Config> Clone for LatestFinalizedOverwatchSignalInput<T> {
        fn clone(&self) -> Self {
            Self {
                source_epoch: self.source_epoch,
                stake_weight_factor: self.stake_weight_factor,
                nodes: self.nodes.clone(),
            }
        }
    }

    impl<T: Config> PartialEq for LatestFinalizedOverwatchSignalInput<T> {
        fn eq(&self, other: &Self) -> bool {
            self.source_epoch == other.source_epoch
                && self.stake_weight_factor == other.stake_weight_factor
                && self.nodes == other.nodes
        }
    }

    impl<T: Config> Eq for LatestFinalizedOverwatchSignalInput<T> {}

    /// Latest-only raw Overwatch subnet weights used by future emission allocations.
    #[derive(Encode, Decode, codec::DecodeWithMemTracking, DebugNoBound, scale_info::TypeInfo)]
    #[scale_info(skip_type_params(T))]
    pub struct EffectiveOverwatchSignal<T: Config> {
        pub source_epoch: u32,
        pub valid: bool,
        pub subnet_weights: BoundedBTreeMap<u32, u128, T::MaxPhysicalSubnetsUpperBound>,
    }

    impl<T: Config> Clone for EffectiveOverwatchSignal<T> {
        fn clone(&self) -> Self {
            Self {
                source_epoch: self.source_epoch,
                valid: self.valid,
                subnet_weights: self.subnet_weights.clone(),
            }
        }
    }

    impl<T: Config> PartialEq for EffectiveOverwatchSignal<T> {
        fn eq(&self, other: &Self) -> bool {
            self.source_epoch == other.source_epoch
                && self.valid == other.valid
                && self.subnet_weights == other.subnet_weights
        }
    }

    impl<T: Config> Eq for EffectiveOverwatchSignal<T> {}

    /// Deterministic outputs derived from retained opening stakes and accepted reveals.
    pub(crate) struct DerivedOverwatchSignal<T: Config> {
        pub subnet_weights: BoundedBTreeMap<u32, u128, T::MaxPhysicalSubnetsUpperBound>,
        pub node_scores: BTreeMap<u32, u128>,
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct OverwatchCommit<Hash> {
        pub subnet_id: u32,
        pub weight: Hash,
    }

    impl<Hash> core::fmt::Debug for OverwatchCommit<Hash> {
        fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            fmt.debug_struct("OverwatchCommit")
                .field("subnet_id", &self.subnet_id)
                .field("weight", &"<opaque>")
                .finish()
        }
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct OverwatchReveal<T: Config> {
        pub subnet_id: u32,
        pub weight: u128,
        pub salt: OverwatchRevealSalt<T>,
    }

    struct WeightAccumulator<T: Config> {
        total_reads: u64,
        total_writes: u64,
        _phantom: core::marker::PhantomData<T>,
    }

    impl<T: Config> WeightAccumulator<T> {
        fn new() -> Self {
            Self {
                total_reads: 0,
                total_writes: 0,
                _phantom: Default::default(),
            }
        }

        fn add_clear_prefix(&mut self, removed_count: u32) {
            self.total_writes += removed_count as u64;
        }

        fn add_remove(&mut self) {
            self.total_writes += 1;
        }

        fn add_take(&mut self) {
            self.total_reads += 1;
            self.total_writes += 1;
        }

        fn add_mutate(&mut self) {
            self.total_reads += 1;
            self.total_writes += 1;
        }

        fn finalize(self) -> Weight {
            let mut weight = Weight::zero();
            weight = weight.saturating_add(T::DbWeight::get().reads(self.total_reads));
            weight = weight.saturating_add(T::DbWeight::get().writes(self.total_writes));
            weight
        }
    }

    /// Data for distributing emissions to a subnet
    ///
    /// subnets_emissions: Total emissions for all subnets
    /// subnet_weights: Map of subnet ids to their weights
    ///
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        Debug,
        scale_info::TypeInfo,
    )]
    pub struct DistributionData {
        pub subnets_emissions: u128,
        pub subnet_weights: BTreeMap<u32, u128>,
    }

    /// Principal scheduled to leave pallet-managed staking storage at a claim block.
    ///
    /// Network principal remains part of locked non-Overwatch TVL accounting while it cools down.
    /// Overwatch principal shares the same claim schedule but is excluded from that TVL.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Debug,
        TypeInfo,
        MaxEncodedLen,
    )]
    pub struct UnbondingEntry {
        pub network: u128,
        pub overwatch: u128,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum UnbondingSource {
        Network,
        Overwatch,
    }

    /// This type value is referenced in:
    /// - PrevSubnetActivationEpoch
    /// - TotalNodes
    /// - TotalAdmittedNodes
    /// - LastSubnetDelegateStakeRewardsUpdate
    /// - SubnetNodeProbationProgress
    /// - PeerIdSubnetNodeId
    /// - BootnodePeerIdSubnetNodeId
    /// - ClientPeerIdSubnetNodeId
    /// - MultiaddrSubnetNodeId
    /// - UniqueParamSubnetNodeId
    /// - TotalOverwatchNodes
    /// - TotalOverwatchNodeUids
    /// - PeerIdOverwatchNodeId
    /// - LastTxBlock
    #[pallet::type_value]
    pub fn DefaultZeroU32() -> u32 {
        0
    }
    #[pallet::type_value]
    pub fn DefaultZeroU64() -> u64 {
        0
    }
    /// This type value is referenced in:
    /// - SubnetNodeMinWeightDecreaseReputationThreshold
    /// - NodeSubnetStake
    /// - AccountSubnetDelegateStakeShares
    #[pallet::type_value]
    pub fn DefaultZeroU128() -> u128 {
        0
    }
    #[pallet::type_value]
    pub fn DefaultFalse() -> bool {
        false
    }
    /// This type value is referenced in:
    /// - SubnetNodeReputation
    #[pallet::type_value]
    pub fn DefaultPercentageFactorU128<T: Config>() -> u128 {
        Pallet::<T>::PERCENTAGE_FACTOR_U128
    }
    #[pallet::type_value]
    pub fn DefaultHalfPercentageFactorU128<T: Config>() -> u128 {
        Pallet::<T>::PERCENTAGE_FACTOR_U128 / 2
    }
    /// This type value is referenced in:
    /// - HotkeyOwner
    #[pallet::type_value]
    pub fn DefaultAccountId<T: Config>() -> T::AccountId {
        T::AccountId::decode(&mut TrailingZeroInput::zeroes()).unwrap()
    }
    #[pallet::type_value]
    pub fn DefaultEmptyVec() -> Vec<u8> {
        Vec::new()
    }
    #[pallet::type_value]
    pub fn DefaultPeerId() -> PeerId {
        PeerId(Vec::new())
    }
    /// This type value is referenced in:
    /// - TxRateLimit
    #[pallet::type_value]
    pub fn DefaultTxRateLimit<T: Config>() -> u32 {
        T::InitialTxRateLimit::get()
    }
    #[pallet::type_value]
    pub fn DefaultBoolTrue() -> bool {
        true
    }
    /// This type value is referenced in:
    /// - NetworkPaused
    #[pallet::type_value]
    pub fn DefaultBoolFalse() -> bool {
        false
    }
    /// This type value is referenced in:
    /// - SubnetNodesData
    /// - QueuedSubnetNodesData
    #[pallet::type_value]
    pub fn DefaultSubnetNode() -> SubnetNode {
        return SubnetNode {
            id: 0,
            validator_id: 0,
            classification: SubnetNodeClassification {
                node_class: SubnetNodeClass::Queued,
                start_epoch: 0,
            },
        };
    }

    /// This type value is referenced in:
    /// - MaxAttestationSubnetNodes
    #[pallet::type_value]
    pub fn DefaultMaxAttestationSubnetNodes() -> u32 {
        256
    }
    #[pallet::type_value]
    pub fn DefaultMaxMatrixSubnetNodes() -> u32 {
        128
    }
    /// This type value is referenced in:
    /// - SubnetMinStakeBalance
    #[pallet::type_value]
    pub fn DefaultSubnetMinStakeBalance<T: Config>() -> u128 {
        T::Economics::get().subnet_min_stake
    }
    /// This type value is referenced in:
    /// - NetworkMaxStakeBalance
    /// - SubnetMaxStakeBalance
    #[pallet::type_value]
    pub fn DefaultNetworkMaxStakeBalance<T: Config>() -> u128 {
        T::Economics::get().max_stake
    }
    /// This type value is referenced in:
    /// - MinActiveNodeStakeEpochs
    #[pallet::type_value]
    pub fn DefaultMinActiveNodeStakeEpochs<T: Config>() -> u32 {
        // 1 day
        T::EpochsPerYear::get() / 365
    }
    /// This type value is referenced in:
    /// - MinSubnetDelegateStakeBalance
    #[pallet::type_value]
    pub fn DefaultMinSubnetDelegateStakeBalance<T: Config>() -> u128 {
        T::Economics::get().min_subnet_delegate_stake
    }
    /// This type value is referenced in:
    /// - MinDelegateStakeDeposit
    #[pallet::type_value]
    pub fn DefaultMinDelegateStakeDeposit() -> u128 {
        MIN_DELEGATE_STAKE_DEPOSIT_LOWER_BOUND
    }
    /// This type value is referenced in:
    /// - SubnetDelegateStakeRewardsPercentage
    #[pallet::type_value]
    pub fn DefaultDelegateStakeRewardsPercentage() -> u128 {
        // 10.0%
        100000000000000000
    }
    /// This type value is referenced in:
    /// - MaxSubnetDelegateStakeRewardsPercentageChange
    #[pallet::type_value]
    pub fn DefaultMaxSubnetDelegateStakeRewardsPercentageChange() -> u128 {
        // 2%
        20000000000000000
    }
    /// This type value is referenced in:
    /// - SubnetDelegateStakeRewardsUpdatePeriod
    #[pallet::type_value]
    pub fn DefaultSubnetDelegateStakeRewardsUpdatePeriod() -> u32 {
        // 1 day at 6 seconds a block (86,000s per day)
        14400
    }
    /// This type value is referenced in:
    /// - StakeUnbondingLedger
    #[pallet::type_value]
    pub fn DefaultStakeUnbondingLedger() -> BTreeMap<u32, UnbondingEntry> {
        // {
        // 	block: u32, // cooldown begin epoch (+ cooldown duration for unlock)
        // 	principal split by network/Overwatch origin,
        // }
        BTreeMap::new()
    }
    /// This type value is referenced in:
    /// - BaseValidatorReward
    #[pallet::type_value]
    pub fn DefaultBaseValidatorReward<T: Config>() -> u128 {
        T::Economics::get().base_validator_reward
    }
    /// This type value is referenced in:
    /// - ValidatorRewardK
    #[pallet::type_value]
    pub fn DefaultValidatorRewardK() -> u64 {
        20
    }
    #[pallet::type_value]
    pub fn DefaultValidatorRewardMidpoint() -> u128 {
        // 50.0%
        500000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultAttestorRewardExponent() -> u64 {
        10
    }
    #[pallet::type_value]
    pub fn DefaultAttestorMinRewardFactor() -> u128 {
        // 33.0%
        330000000000000000
    }
    /// This type value is referenced in:
    /// - BaseSlashPercentage
    #[pallet::type_value]
    pub fn DefaultBaseSlashPercentage() -> u128 {
        // 3.125%
        31250000000000000
    }
    /// This type value is referenced in:
    /// - MaxSlashAmount
    #[pallet::type_value]
    pub fn DefaultMaxSlashAmount<T: Config>() -> u128 {
        T::Economics::get().max_slash
    }
    /// This type value is referenced in:
    /// - StrongRejectionThreshold
    #[pallet::type_value]
    pub fn DefaultStrongRejectionThreshold() -> u128 {
        // Fixed-point representation of one third, rounded down.
        333333333333333333
    }
    /// This type value is referenced in:
    /// - ConsensusValidatorIdentityAttestationPercentage
    #[pallet::type_value]
    pub fn DefaultConsensusValidatorIdentityAttestationPercentage() -> u128 {
        // 10%
        100000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultSubnetOwnerFactorCooldownEpochs() -> u32 {
        MIN_OWNER_FACTOR_COOLDOWN_EPOCHS
    }
    /// This type value is referenced in:
    /// - MinSubnetNodes
    #[pallet::type_value]
    pub fn DefaultMinSubnetNodes() -> u32 {
        3
    }
    /// This type value is referenced in:
    /// - SubnetRegistrationEpochs
    #[pallet::type_value]
    pub fn DefaultSubnetRegistrationEpochs<T: Config>() -> u32 {
        T::EpochsPerYear::get() / 52
    }
    /// This type value is referenced in:
    /// - MinSubnetRegistrationEpochs
    #[pallet::type_value]
    pub fn DefaultMinSubnetRegistrationEpochs<T: Config>() -> u32 {
        T::EpochsPerYear::get() / 365
    }
    /// This type value is referenced in:
    /// - SubnetEnactmentEpochs
    #[pallet::type_value]
    pub fn DefaultSubnetEnactmentEpochs<T: Config>() -> u32 {
        T::EpochsPerYear::get() / 104
    }
    /// This type value is referenced in:
    /// - MaxSubnets
    #[pallet::type_value]
    pub fn DefaultMaxSubnets<T: Config>() -> u32 {
        // `do_register_subnet` intentionally permits `MaxSubnets + 1` live records so a new
        // subnet can enter before the weakest subnet is rotated out. Reserve that extra physical
        // epoch slot in the default as well as in the collective setter.
        let available_slots = T::EpochLength::get().saturating_sub(T::DesignatedEpochSlots::get());
        T::MaxPhysicalSubnetsUpperBound::get()
            .min(available_slots)
            .saturating_sub(SUBNET_ROTATION_ALLOWANCE)
    }
    /// This type value is referenced in:
    /// - MaxBootnodes
    #[pallet::type_value]
    pub fn DefaultMaxBootnodes() -> u32 {
        32
    }
    /// This type value is referenced in:
    /// - MaxSubnetBootnodeAccess
    #[pallet::type_value]
    pub fn DefaultMaxSubnetBootnodeAccess() -> u32 {
        21
    }
    /// This type value is referenced in:
    /// - SubnetOwnerPercentage
    #[pallet::type_value]
    pub fn DefaultSubnetOwnerPercentage() -> u128 {
        // 23%
        230000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultSubnetRewardCapacitorReleasePercentage() -> u128 {
        // 10%, in Q18.
        100_000_000_000_000_000
    }
    #[pallet::type_value]
    pub fn DefaultMaxSubnetNodeConsensusWeight() -> u128 {
        // 50%, in Q18.
        500_000_000_000_000_000
    }
    /// This type value is referenced in:
    /// - ChurnLimit
    #[pallet::type_value]
    pub fn DefaultChurnLimit() -> u32 {
        4
    }
    #[pallet::type_value]
    pub fn DefaultChurnLimitMultiplier() -> u32 {
        MIN_CHURN_LIMIT_MULTIPLIER
    }
    /// This type value is referenced in:
    /// - MinChurnLimit
    #[pallet::type_value]
    pub fn DefaultMinChurnLimit() -> u32 {
        // Must allow at least one node admission per eligible epoch
        1
    }
    /// This type value is referenced in:
    /// - MaxChurnLimit
    #[pallet::type_value]
    pub fn DefaultMaxChurnLimit() -> u32 {
        // Must only enable up to 64 node admissions per eligible epoch
        64
    }
    #[pallet::type_value]
    pub fn DefaultMinChurnLimitMultiplier() -> u32 {
        MIN_CHURN_LIMIT_MULTIPLIER
    }
    #[pallet::type_value]
    pub fn DefaultMaxChurnLimitMultiplier<T: Config>() -> u32 {
        // Multiplier must allow at least one node per week
        T::EpochsPerYear::get() / 52
    }
    /// This type value is referenced in:
    /// - MinQueueEpochs
    /// - SubnetNodeQueueEpochs
    /// - QueueImmunityEpochs
    #[pallet::type_value]
    pub fn DefaultMinRegistrationQueueEpochs() -> u32 {
        // Default queue maturity threshold: three subnet epochs.
        3
    }
    /// This type value is referenced in:
    /// - MaxQueueEpochs
    #[pallet::type_value]
    pub fn DefaultMaxRegistrationQueueEpochs<T: Config>() -> u32 {
        // Max queue of 1 month
        T::EpochsPerYear::get() / 12
    }

    /// This type value is referenced in:
    /// - MinProbationRounds
    #[pallet::type_value]
    pub fn DefaultMinProbationRounds() -> u32 {
        // Require at least one qualifying inclusion before promotion.
        1
    }
    /// This type value is referenced in:
    /// - MaxProbationRounds
    #[pallet::type_value]
    pub fn DefaultMaxProbationRounds<T: Config>() -> u32 {
        // Bound qualifying inclusions by one nominal week of subnet rounds.
        T::EpochsPerYear::get() / 52
    }

    /// This type value is referenced in:
    /// - MinSubnetMinStake
    #[pallet::type_value]
    pub fn DefaultMinSubnetMinStake<T: Config>() -> u128 {
        T::Economics::get().subnet_min_stake
    }
    /// This type value is referenced in:
    /// - MaxSubnetMinStake
    #[pallet::type_value]
    pub fn DefaultMaxSubnetMinStake<T: Config>() -> u128 {
        T::Economics::get().max_subnet_min_stake
    }
    /// This type value is referenced in:
    /// - MinDelegateStakePercentage
    #[pallet::type_value]
    pub fn DefaultMinDelegateStakePercentage() -> u128 {
        // 5.0%
        50000000000000000
    }
    /// This type value is referenced in:
    /// - MaxDelegateStakePercentage
    #[pallet::type_value]
    pub fn DefaultMaxDelegateStakePercentage() -> u128 {
        // 95.0%
        950000000000000000
    }
    /// This type value is referenced in:
    /// - MinMaxRegisteredNodes
    #[pallet::type_value]
    pub fn DefaultMinMaxRegisteredNodes() -> u32 {
        1
    }
    /// This type value is referenced in:
    /// - MaxMaxRegisteredNodes
    #[pallet::type_value]
    pub fn DefaultMaxMaxRegisteredNodes() -> u32 {
        64
    }

    /// This type value is referenced in:
    /// - ProbationRounds
    #[pallet::type_value]
    pub fn DefaultProbationRounds() -> u32 {
        2
    }

    #[pallet::type_value]
    pub fn DefaultMatrixNodeImmunityEpochs() -> u32 {
        10
    }
    /// This type value is referenced in:
    /// - NodeRewardRateUpdatePeriod
    #[pallet::type_value]
    pub fn DefaultNodeRewardRateUpdatePeriod() -> u32 {
        // 1 day at 6 seconds a block (86,000s per day)
        14400
    }
    /// This type value is referenced in:
    /// - MaxRewardRateDecrease
    #[pallet::type_value]
    pub fn DefaultMaxRewardRateDecrease() -> u128 {
        // 1%
        10000000000000000
    }
    /// This type value is referenced in:
    /// - SubnetDistributionPower
    #[pallet::type_value]
    pub fn DefaultSubnetDistributionPower() -> u128 {
        // 0.75
        750000000000000000
    }
    /// This type value is referenced in:
    /// - ConsensusValidatorNodeCountDecay
    #[pallet::type_value]
    pub fn DefaultConsensusValidatorNodeCountDecay() -> u128 {
        // 1.0, no node-count decay
        1000000000000000000
    }
    /// This type value is referenced in:
    /// - ConsensusValidatorNodeCountDecayUpdateInterval
    #[pallet::type_value]
    pub fn DefaultConsensusValidatorNodeCountDecayUpdateInterval() -> u32 {
        // One global epoch between subnet owner decay updates.
        1
    }
    /// This type value is referenced in:
    /// - ConsensusValidatorStakeWeightPower
    /// - MaxConsensusValidatorStakeWeightPower
    #[pallet::type_value]
    pub fn DefaultConsensusValidatorStakeWeightPower() -> u128 {
        // 1.0, leaving each node's allocated stake weight unchanged.
        1_000_000_000_000_000_000
    }
    /// This type value is referenced in:
    /// - MinConsensusValidatorStakeWeightPower
    #[pallet::type_value]
    pub fn DefaultMinConsensusValidatorStakeWeightPower() -> u128 {
        0
    }
    /// This type value is referenced in:
    /// - ConsensusValidatorStakeWeightPowerUpdateInterval
    #[pallet::type_value]
    pub fn DefaultConsensusValidatorStakeWeightPowerUpdateInterval() -> u32 {
        // One global epoch between subnet owner stake-weight power updates.
        1
    }
    /// This type value is referenced in:
    /// - ValidatorNodeDelegateStakeWeightUpdateInterval
    #[pallet::type_value]
    pub fn DefaultValidatorNodeDelegateStakeWeightUpdateInterval() -> u32 {
        // One global epoch between explicit validator allocation updates.
        1
    }
    #[pallet::type_value]
    pub fn DefaultMinSubnetNodeReputation() -> u128 {
        // 10%
        100000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultAbsentDecreaseReputationFactor() -> u128 {
        DEFAULT_ABSENT_DECREASE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultIncludedIncreaseReputationFactor() -> u128 {
        DEFAULT_INCLUDED_INCREASE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultBelowMinWeightDecreaseReputationFactor() -> u128 {
        DEFAULT_BELOW_MIN_WEIGHT_DECREASE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultNonAttestorDecreaseReputationFactor() -> u128 {
        DEFAULT_NON_ATTESTOR_DECREASE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultNonConsensusAttestorDecreaseReputationFactor() -> u128 {
        DEFAULT_NON_CONSENSUS_ATTESTOR_DECREASE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultValidatorAbsentDecreaseReputationFactor() -> u128 {
        DEFAULT_VALIDATOR_ABSENT_DECREASE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultValidatorNonConsensusSubnetNodeReputationFactor() -> u128 {
        DEFAULT_VALIDATOR_NON_CONSENSUS_SUBNET_NODE_REPUTATION_FACTOR
    }
    #[pallet::type_value]
    pub fn DefaultSubnetReputationFactorSchedule() -> SubnetReputationFactorSchedule {
        SubnetReputationFactorSchedule::default()
    }
    #[pallet::type_value]
    pub fn DefaultMinNodeReputationFactor() -> u128 {
        // 5.0%
        50000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultMaxNodeReputationFactor() -> u128 {
        // 50%
        500000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultMinMinSubnetNodeReputation() -> u128 {
        // 5.0%
        50000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultMinNonConsensusAttestorDecreaseReputationFactorn() -> u128 {
        // 50%
        500000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultMaxNonConsensusAttestorDecreaseReputationFactor() -> u128 {
        // 5.0%
        50000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultMaxMinSubnetNodeReputation() -> u128 {
        // 50%
        500000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultMinSubnetReputation() -> u128 {
        // 10%
        100000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultNotInConsensusSubnetReputationFactor() -> u128 {
        // 12.5%
        125000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultLessThanMinNodesSubnetReputationFactor() -> u128 {
        // 12.5%
        125000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultValidatorAbsentSubnetReputationFactor() -> u128 {
        // 5.0%
        50000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultInConsensusSubnetReputationFactor() -> u128 {
        // 12.5%
        125000000000000000
    }
    /// This type value is referenced in:
    /// - SubnetRemovalCheckInterval
    #[pallet::type_value]
    pub fn DefaultSubnetRemovalCheckInterval() -> u32 {
        10
    }
    /// This type value is referenced in:
    /// - SubnetRemovalActivationCooldown
    #[pallet::type_value]
    pub fn DefaultSubnetRemovalActivationCooldown() -> u32 {
        10
    }
    /// This type value is referenced in:
    /// - DelegateStakeSubnetRemovalInterval
    #[pallet::type_value]
    pub fn DefaultDelegateStakeSubnetRemovalInterval() -> u32 {
        2
    }
    /// This type value is referenced in:
    /// - MaxOverwatchNodes
    #[pallet::type_value]
    pub fn DefaultMaxOverwatchNodes() -> u32 {
        64
    }
    /// This type value is referenced in:
    /// - OverwatchEpochLengthMultiplier
    #[pallet::type_value]
    pub fn DefaultOverwatchEpochLengthMultiplier() -> u32 {
        16
    }
    /// This type value is referenced in:
    /// - OverwatchCommitCutoffPercent
    #[pallet::type_value]
    pub fn DefaultOverwatchCommitCutoffPercent() -> u128 {
        // 80%
        800000000000000000
    }
    /// This type value is referenced in:
    /// - OverwatchStakeWeightFactor
    #[pallet::type_value]
    pub fn DefaultOverwatchStakeWeightFactor() -> u128 {
        MIN_OVERWATCH_STAKE_WEIGHT_FACTOR
    }
    /// This type value is referenced in:
    /// - OverwatchMinStakeBalance
    #[pallet::type_value]
    pub fn DefaultOverwatchMinStakeBalance<T: Config>() -> u128 {
        T::Economics::get().overwatch_min_stake
    }
    /// This type value is referenced in:
    /// - DelegateStakeWeightFactor
    #[pallet::type_value]
    pub fn DefaultDelegateStakeWeightFactor() -> u128 {
        // 40.0%
        400000000000000000
    }
    /// This type value is referenced in:
    /// - DelegateStakeCooldownEpochs
    #[pallet::type_value]
    pub fn DefaultDelegateStakeCooldownEpochs() -> u32 {
        1
    }
    /// This type value is referenced in:
    /// - NodeDelegateStakeCooldownEpochs
    #[pallet::type_value]
    pub fn DefaultNodeDelegateStakeCooldownEpochs() -> u32 {
        1
    }
    /// This type value is referenced in:
    /// - StakeCooldownEpochs
    #[pallet::type_value]
    pub fn DefaultStakeCooldownEpochs() -> u32 {
        4
    }
    /// This type value is referenced in:
    /// - MaxUnbondings
    #[pallet::type_value]
    pub fn DefaultMaxUnbondings() -> u32 {
        32
    }
    /// This type value is referenced in:
    /// - CurrentNodeBurnRate
    /// - MinNodeBurnRate
    #[pallet::type_value]
    pub fn DefaultCurrentNodeBurnRate() -> u128 {
        // 100%
        1000000000000000000
    }
    /// This type value is referenced in:
    /// - MaxNodeBurnRate
    #[pallet::type_value]
    pub fn DefaultMaxNodeBurnRate() -> u128 {
        // 500%
        5_000_000_000_000_000_000
    }
    /// This type value is referenced in:
    /// - BaseNodeBurnAmount
    #[pallet::type_value]
    pub fn DefaulBaseNodeBurnAmount<T: Config>() -> u128 {
        T::Economics::get().base_node_burn
    }
    /// This type value is referenced in:
    /// - NodeBurnRateAlpha
    #[pallet::type_value]
    pub fn DefaultNodeBurnRateAlpha() -> u128 {
        // 50%
        500_000_000_000_000_000
    }
    /// This type value is referenced in:
    /// - LastRegistrationCost
    #[pallet::type_value]
    pub fn DefaultLastRegistrationCost<T: Config>() -> u128 {
        T::Economics::get().initial_registration_cost
    }
    /// This type value is referenced in:
    /// - MinRegistrationCost
    #[pallet::type_value]
    pub fn DefaultMinRegistrationCost<T: Config>() -> u128 {
        T::Economics::get().min_registration_cost
    }
    /// This type value is referenced in:
    /// - RegistrationCostDecayBlocks
    #[pallet::type_value]
    pub fn DefaultRegistrationCostDecayBlocks() -> u32 {
        // 3 months
        // 1314871
        // 1 months
        438290
    }
    /// This type value is referenced in:
    /// - RegistrationCostAlpha
    #[pallet::type_value]
    pub fn DefaultRegistrationCostAlpha() -> u128 {
        // 50%
        500000000000000000
    }
    /// This type value is referenced in:
    /// - NewRegistrationCostMultiplier
    #[pallet::type_value]
    pub fn DefaultNewRegistrationCostMultiplier() -> u128 {
        // 200%
        2000000000000000000
    }
    /// This type value is referenced in:
    /// - MaxSwapQueueCallsPerBlock
    #[pallet::type_value]
    pub fn DefaultMaxSwapQueueCallsPerBlock() -> u32 {
        16
    }
    /// This type value is referenced in:
    /// - MaxSubnetNodeMinWeightDecreaseReputationThreshold
    #[pallet::type_value]
    pub fn DefaultMaxSubnetNodeMinWeightDecreaseReputationThreshold() -> u128 {
        100000000000000000
    }
    #[pallet::type_value]
    pub fn DefaultSubnetWeightFactors() -> SubnetWeightFactorsData {
        return SubnetWeightFactorsData {
            delegate_stake: 400000000000000000,
            node_count: 400000000000000000,
            net_flow: 200000000000000000,
        };
    }
    /// Approximately ten general epochs of half-life: 1 - 2^(-1/10), in Q18.
    #[pallet::type_value]
    pub fn DefaultSubnetNetFlowSmoothingAlpha() -> u128 {
        66_967_008_463_192_584
    }
    /// Initial softmax sensitivity K, in whole native units.
    #[pallet::type_value]
    pub fn DefaultSubnetNetFlowK() -> u128 {
        500
    }
    /// Per-block EMA response: approximately 63% of a balance gap over ten general epochs.
    #[pallet::type_value]
    pub fn DefaultSubnetDelegateStakeSmoothingAlpha<T: Config>() -> u128 {
        PERCENTAGE_FACTOR_U128 / (10 * u128::from(T::EpochLength::get().max(1)))
    }
    #[pallet::type_value]
    pub fn DefaultOverwatchSubnetWeightValue() -> u128 {
        500000000000000000
    }

    //
    // Subnet elements
    //

    /// Count of subnets
    #[pallet::storage]
    pub type TotalSubnetUids<T: Config> =
        StorageValue<_, u32, ValueQuery, <T as Config>::InitialSubnetUid>;

    /// Signed Q18-scaled atomic token amount. Magnitude supports the full u128 balance range.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        Copy,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
        MaxEncodedLen,
    )]
    pub struct SignedNetFlow {
        pub negative: bool,
        pub magnitude: U256,
    }

    /// Pending external flow for `epoch` and the EMA through the preceding completed epoch.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        Copy,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
        MaxEncodedLen,
    )]
    pub struct SubnetNetFlow {
        pub epoch: u32,
        pub flow: SignedNetFlow,
        pub ema: SignedNetFlow,
    }

    #[pallet::storage]
    pub type SubnetNetFlows<T: Config> = StorageMap<_, Identity, u32, SubnetNetFlow, OptionQuery>;

    /// Per-general-epoch Q18 EMA response: 0 < alpha <= 1e18.
    #[pallet::storage]
    pub type SubnetNetFlowSmoothingAlpha<T: Config> =
        StorageValue<_, u128, ValueQuery, DefaultSubnetNetFlowSmoothingAlpha>;

    /// Positive softmax sensitivity K, in whole native units; never relative to pool balance.
    #[pallet::storage]
    pub type SubnetNetFlowK<T: Config> = StorageValue<_, u128, ValueQuery, DefaultSubnetNetFlowK>;

    /// Q18-scaled pool balance at `last_updated_block`, exclusively for `delegate_stake`.
    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        Copy,
        PartialEq,
        Eq,
        DebugNoBound,
        scale_info::TypeInfo,
        MaxEncodedLen,
    )]
    pub struct SubnetDelegateStakeEma {
        pub balance: U256,
        pub last_updated_block: u32,
    }

    #[pallet::storage]
    pub type SubnetDelegateStakeEmas<T: Config> =
        StorageMap<_, Identity, u32, SubnetDelegateStakeEma, OptionQuery>;

    /// Per-block Q18 EMA coefficient, strictly between zero and one. Smaller means smoother.
    #[pallet::storage]
    pub type SubnetDelegateStakeSmoothingAlpha<T: Config> =
        StorageValue<_, u128, ValueQuery, DefaultSubnetDelegateStakeSmoothingAlpha<T>>;

    /// For informational purposes only, not used in conditinal logic
    /// Subnet Id -> Friendly UID
    #[pallet::storage] // subnet_id => count
    pub type SubnetIdFriendlyUid<T> = StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// For informational purposes only, not used in conditinal logic
    /// Friendly UID -> Subnet Id
    #[pallet::storage] // subnet_id => count
    pub type FriendlyUidSubnetId<T> = StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// Count of all registered and active subnets.
    #[pallet::storage]
    pub type TotalSubnets<T> = StorageValue<_, u32, ValueQuery>;

    /// Count of active subnets.
    #[pallet::storage]
    pub type TotalActiveSubnets<T> = StorageValue<_, u32, ValueQuery>;

    /// Mapping of each subnet stored by ID, uniqued by `SubnetName`
    /// Stores subnet data by a unique id
    #[pallet::storage] // subnet_id => data struct
    pub type SubnetsData<T> = StorageMap<_, Identity, u32, SubnetData>;

    /// Logical registration epoch for a pending subnet. Global unpause shifts this anchor
    /// by the number of general epoch boundaries crossed while paused plus one extra epoch,
    /// extending the minimum activation wait and both registration/enactment windows.
    /// Same-block pause/unpause also grants the extra epoch. Removed on activation.
    #[pallet::storage] // subnet_id => epoch
    pub type SubnetRegistrationEpoch<T> = StorageMap<_, Identity, u32, u32>;

    /// Owner of subnet (defaulted to registerer of subnet)
    #[pallet::storage] // subnet_id => AccountId
    pub type SubnetOwner<T: Config> = StorageMap<_, Identity, u32, T::AccountId>;

    /// Logical epoch of the most recent subnet activation, used for the capacity-removal cooldown.
    /// Global unpause shifts it by the crossed general epoch boundaries plus one grace epoch.
    #[pallet::storage]
    pub type PrevSubnetActivationEpoch<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    //
    // Registration fees
    //

    /// The last fee paid to register a subnet
    /// The initial price comes from the runtime's supply-derived monetary policy.
    #[pallet::storage]
    pub type LastRegistrationCost<T> =
        StorageValue<_, u128, ValueQuery, DefaultLastRegistrationCost<T>>;

    /// The minimum subnet registration fee
    #[pallet::storage]
    pub type MinRegistrationCost<T> =
        StorageValue<_, u128, ValueQuery, DefaultMinRegistrationCost<T>>;

    /// Last block the price was updated
    #[pallet::storage]
    pub type LastSubnetRegistrationBlock<T> = StorageValue<_, u32, ValueQuery>;

    //
    // Registration Whitelist
    //

    #[pallet::storage]
    pub type RequireSubnetRegistrationWhitelist<T> =
        StorageValue<_, bool, ValueQuery, DefaultFalse>;

    /// Temporary whitelist mechanis for regitering subnets
    /// Governance will whitelist coldkeys and a corresponding subnet ID
    #[pallet::storage]
    pub type SubnetRegistrationWhitelist<T: Config> = StorageDoubleMap<
        _,
        Blake2_128Concat,
        T::AccountId,
        Identity,
        u32,
        bool,
        ValueQuery,
        DefaultFalse,
    >;

    //
    // Subnet slots
    //

    /// Maps subnet_id => slot (block offset in epoch)
    #[pallet::storage]
    pub type SubnetSlot<T> = StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// Reverse: slot => subnet_id (to track occupied slots)
    #[pallet::storage]
    pub type SlotAssignment<T> = StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// Keep track of currently assigned slots for quick lookup
    #[pallet::storage]
    pub type AssignedSlots<T> = StorageValue<_, BTreeSet<u32>, ValueQuery>;

    //
    // Subnet node elements
    //

    /// Attestation election candidates (Active classification only).
    /// Matrix membership is stored in SubnetNodesData and has no election slots.
    #[pallet::storage]
    pub type SubnetNodeElectionSlots<T> = StorageMap<_, Identity, u32, Vec<u32>, ValueQuery>;

    /// Physical Active Attestation candidate count; pending removals are filtered at election.
    #[pallet::storage]
    pub type TotalSubnetElectableNodes<T> = StorageMap<_, Identity, u32, u32, ValueQuery>;

    /// Network-wide physical Active Attestation candidate count.
    #[pallet::storage]
    pub type TotalElectableNodes<T> = StorageValue<_, u32, ValueQuery>;

    /// Track election slots to avoid iterating
    #[pallet::storage]
    pub type NodeElectionSlotIndex<T> = StorageDoubleMap<
        _,
        Identity,
        u32, // subnet_id
        Identity,
        u32, // node_id
        u32, // index in slot vec
        OptionQuery,
    >;

    /// Count of retained queued and admitted nodes in the network.
    #[pallet::storage]
    pub type TotalNodes<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// Count of admitted Probation and Active nodes in the network
    #[pallet::storage]
    pub type TotalAdmittedNodes<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// Count of total nodes in a subnet
    #[pallet::storage] // subnet_uid --> u32
    #[pallet::getter(fn total_subnet_nodes)]
    pub type TotalSubnetNodes<T> = StorageMap<_, Identity, u32, u32, ValueQuery>;

    /// Count of admitted Probation and Active nodes in a subnet
    #[pallet::storage] // subnet_uid --> u32
    pub type TotalAdmittedSubnetNodes<T> = StorageMap<_, Identity, u32, u32, ValueQuery>;

    // ============================================
    // Collective
    // ============================================

    /// The blocks until the fee decays to `MinRegistrationCost`
    #[pallet::storage]
    pub type RegistrationCostDecayBlocks<T> =
        StorageValue<_, u32, ValueQuery, DefaultRegistrationCostDecayBlocks>;

    #[pallet::storage]
    pub type RegistrationCostAlpha<T> =
        StorageValue<_, u128, ValueQuery, DefaultRegistrationCostAlpha>;

    /// The multiplier applied to the next subnet registration fee from the current fee
    #[pallet::storage]
    pub type NewRegistrationCostMultiplier<T> =
        StorageValue<_, u128, ValueQuery, DefaultNewRegistrationCostMultiplier>;

    /// Number of epochs after `PrevSubnetActivationEpoch` before excess-subnet removal is allowed.
    /// Allows newly activated subnets time to increase delegate stake. Zero disables the cooldown.
    #[pallet::storage]
    pub type SubnetRemovalActivationCooldown<T> =
        StorageValue<_, u32, ValueQuery, DefaultSubnetRemovalActivationCooldown>;

    /// Epoch cadence for attempting removal when there are more than `MaxSubnets` subnets.
    /// Checks are anchored to global epoch zero: `epoch % interval == 0`.
    /// Must be nonzero because it is used as a modulo divisor.
    #[pallet::storage]
    pub type SubnetRemovalCheckInterval<T> =
        StorageValue<_, u32, ValueQuery, DefaultSubnetRemovalCheckInterval>;

    /// Count of every epochs we attempt to remove a subnet if there are > max subnets
    #[pallet::storage]
    pub type DelegateStakeSubnetRemovalInterval<T> =
        StorageValue<_, u32, ValueQuery, DefaultDelegateStakeSubnetRemovalInterval>;

    /// Subnet registration epochs
    /// This is the total epochs in the registration period before the enactment period
    /// In this period, users can register subnet nodes and delegate stake
    #[pallet::storage]
    pub type SubnetRegistrationEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultSubnetRegistrationEpochs<T>>;

    /// The minimum epochs a subnet much be registered for
    #[pallet::storage]
    pub type MinSubnetRegistrationEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultMinSubnetRegistrationEpochs<T>>;

    /// Time period allowable for subnet activation following registration period
    /// In this period, users can no longer register subnet nodes (and can continue to delegate stake)
    #[pallet::storage]
    pub type SubnetEnactmentEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultSubnetEnactmentEpochs<T>>;

    /// Max number of accounts that can access updating the main bootnodes for a subnet
    #[pallet::storage]
    pub type MaxSubnetBootnodeAccess<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxSubnetBootnodeAccess>;

    /// Max subnets in the network
    #[pallet::storage]
    #[pallet::getter(fn max_subnets)]
    pub type MaxSubnets<T> = StorageValue<_, u32, ValueQuery, DefaultMaxSubnets<T>>;

    /// Max bootnodes for a subnet to manage
    #[pallet::storage]
    pub type MaxBootnodes<T> = StorageValue<_, u32, ValueQuery, DefaultMaxBootnodes>;

    /// Minimum amount of nodes required per subnet
    /// required for subnet activity
    #[pallet::storage]
    pub type MinSubnetNodes<T> = StorageValue<_, u32, ValueQuery, DefaultMinSubnetNodes>;

    /// Maximum admitted nodes in an Attestation subnet; queued nodes have a separate limit.
    #[pallet::storage]
    #[pallet::getter(fn max_attestation_subnet_nodes)]
    pub type MaxAttestationSubnetNodes<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxAttestationSubnetNodes>;

    /// Maximum admitted nodes in a Matrix subnet; queued nodes have a separate limit.
    #[pallet::storage]
    #[pallet::getter(fn max_matrix_subnet_nodes)]
    pub type MaxMatrixSubnetNodes<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxMatrixSubnetNodes>;

    /// Min ChurnLimit a subnet can set
    #[pallet::storage]
    pub type MinChurnLimit<T> = StorageValue<_, u32, ValueQuery, DefaultMinChurnLimit>;

    /// Max ChurnLimit a subnet can set
    #[pallet::storage]
    pub type MaxChurnLimit<T> = StorageValue<_, u32, ValueQuery, DefaultMaxChurnLimit>;

    #[pallet::storage]
    pub type MinChurnLimitMultiplier<T> =
        StorageValue<_, u32, ValueQuery, DefaultMinChurnLimitMultiplier>;

    #[pallet::storage]
    pub type MaxChurnLimitMultiplier<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxChurnLimitMultiplier<T>>;

    //
    // Queued classification
    //

    /// Min SubnetNodeQueueEpochs a subnet can set
    #[pallet::storage]
    pub type MinQueueEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultMinRegistrationQueueEpochs>;

    /// Max SubnetNodeQueueEpochs a subnet can set
    #[pallet::storage]
    pub type MaxQueueEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxRegistrationQueueEpochs<T>>;

    //
    // Probation classification
    //

    /// Min ProbationRounds a subnet can set
    #[pallet::storage]
    pub type MinProbationRounds<T> = StorageValue<_, u32, ValueQuery, DefaultMinProbationRounds>;

    /// Max ProbationRounds a subnet can set
    #[pallet::storage]
    pub type MaxProbationRounds<T> = StorageValue<_, u32, ValueQuery, DefaultMaxProbationRounds<T>>;

    #[pallet::storage]
    pub type MaxSubnetNodeMinWeightDecreaseReputationThreshold<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxSubnetNodeMinWeightDecreaseReputationThreshold>;

    //
    // Subnet stake parameters
    //

    /// Min value the SubnetMinStake a subnet can set
    #[pallet::storage]
    pub type MinSubnetMinStake<T> = StorageValue<_, u128, ValueQuery, DefaultMinSubnetMinStake<T>>;

    /// Max value the SubnetMinStake a subnet can set
    #[pallet::storage]
    pub type MaxSubnetMinStake<T> = StorageValue<_, u128, ValueQuery, DefaultMaxSubnetMinStake<T>>;

    /// Network maximum stake balance per Subnet Node
    /// A subnet staker can have greater than the max stake balance.
    /// Subnets can't set max stake above this value
    #[pallet::storage]
    pub type NetworkMaxStakeBalance<T> =
        StorageValue<_, u128, ValueQuery, DefaultNetworkMaxStakeBalance<T>>;

    /// The MinDelegateStakePercentage a subnet can set
    #[pallet::storage]
    pub type MinDelegateStakePercentage<T> =
        StorageValue<_, u128, ValueQuery, DefaultMinDelegateStakePercentage>;

    /// The maximum value the delegate stake percentage can be
    /// i.e., the percentage of rewards that can go to delegate stakers
    /// This is used universally for subnet delegate stake (updated by owners), and node delegate stake (updated by nodes)
    #[pallet::storage]
    pub type MaxDelegateStakePercentage<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxDelegateStakePercentage>;

    /// Minimum MaxRegisteredNodes for a given subnet (controlled by owner)
    #[pallet::storage]
    pub type MinMaxRegisteredNodes<T> =
        StorageValue<_, u32, ValueQuery, DefaultMinMaxRegisteredNodes>;

    /// Maximum MaxRegisteredNodes for a given subnet (controlled by owner)
    #[pallet::storage]
    pub type MaxMaxRegisteredNodes<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxMaxRegisteredNodes>;

    /// Maximum delegate stake rate change bidirectionally, by subnet owner
    #[pallet::storage]
    pub type MaxSubnetDelegateStakeRewardsPercentageChange<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxSubnetDelegateStakeRewardsPercentageChange>;

    /// Minimum blocks between delegate stake reward updates
    #[pallet::storage]
    pub type SubnetDelegateStakeRewardsUpdatePeriod<T> =
        StorageValue<_, u32, ValueQuery, DefaultSubnetDelegateStakeRewardsUpdatePeriod>;

    /// Cooldown epochs for unstaking from a delegate stake position to unstake from the unbonding ledger
    #[pallet::storage]
    pub type DelegateStakeCooldownEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultDelegateStakeCooldownEpochs>;

    /// Cooldown epochs for unstaking from a node delegate stake position to unstake from the unbonding ledger
    #[pallet::storage]
    pub type NodeDelegateStakeCooldownEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultNodeDelegateStakeCooldownEpochs>;

    /// Cooldown epochs for unstaking as a node to unstake from the unbonding ledger
    #[pallet::storage]
    pub type StakeCooldownEpochs<T> = StorageValue<_, u32, ValueQuery, DefaultStakeCooldownEpochs>;

    /// Maximum unbondings in the unbonding ledger per account
    #[pallet::storage]
    pub type MaxUnbondings<T> = StorageValue<_, u32, ValueQuery, DefaultMaxUnbondings>;

    //
    // Rewards (validator, incentives)
    //

    /// Base reward per epoch for validators
    /// This is the base reward to subnet validators on successful attestation
    #[pallet::storage]
    pub type BaseValidatorReward<T> =
        StorageValue<_, u128, ValueQuery, DefaultBaseValidatorReward<T>>;

    /// Sigmoid steepness for getting factor of what percentage of the base reward a validator receives
    /// Used in `get_validator_reward_multiplier`
    #[pallet::storage]
    pub type ValidatorRewardK<T> = StorageValue<_, u64, ValueQuery, DefaultValidatorRewardK>;

    /// Sigmoid midpoint for getting factor of what percentage of the base reward a validator receives
    /// Used in `get_validator_reward_multiplier`
    #[pallet::storage]
    pub type ValidatorRewardMidpoint<T> =
        StorageValue<_, u128, ValueQuery, DefaultValidatorRewardMidpoint>;

    #[pallet::storage]
    pub type AttestorRewardExponent<T> =
        StorageValue<_, u64, ValueQuery, DefaultAttestorRewardExponent>;

    #[pallet::storage]
    pub type AttestorMinRewardFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultAttestorMinRewardFactor>;

    /// Base percentage slash is based off of
    #[pallet::storage]
    pub type BaseSlashPercentage<T> = StorageValue<_, u128, ValueQuery, DefaultBaseSlashPercentage>;

    /// Maximum amount any validator can be slashed
    #[pallet::storage]
    pub type MaxSlashAmount<T> = StorageValue<_, u128, ValueQuery, DefaultMaxSlashAmount<T>>;

    /// Distinct-identity support below which rejected proposals incur reputation penalties.
    #[pallet::storage]
    pub type StrongRejectionThreshold<T> =
        StorageValue<_, u128, ValueQuery, DefaultStrongRejectionThreshold>;

    /// Network-wide percentage of eligible validator identities required to attest. The value is
    /// snapshotted into each elected consensus round and is controlled by the admin collective.
    #[pallet::storage]
    pub type ConsensusValidatorIdentityAttestationPercentage<T> =
        StorageValue<_, u128, ValueQuery, DefaultConsensusValidatorIdentityAttestationPercentage>;

    //
    // Weight helpers
    //

    /// The power before normalizing subnet weights for distributing emissions to subnets
    #[pallet::storage]
    pub type SubnetDistributionPower<T> =
        StorageValue<_, u128, ValueQuery, DefaultSubnetDistributionPower>;

    /// Factor used (0-1.0) for getting a subnet weight between delegate stake and electable node count
    /// see `calculate_subnet_weights`
    #[pallet::storage]
    pub type DelegateStakeWeightFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultDelegateStakeWeightFactor>;

    /// Per-subnet factor used to diminish a validator's consensus weight for multiple eligible nodes.
    /// subnet_id => percentage in 1e18 format. A default of 1e18 applies no node-count decay.
    #[pallet::storage]
    pub type ConsensusValidatorNodeCountDecay<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultConsensusValidatorNodeCountDecay>;

    /// A subnet owner's node-count decay update scheduled for a future subnet epoch.
    #[pallet::storage]
    pub type PendingConsensusValidatorNodeCountDecay<T: Config> =
        StorageMap<_, Identity, u32, PendingU128Update<T>, OptionQuery>;

    /// Last global epoch a subnet owner updated the subnet's consensus validator node count decay.
    #[pallet::storage]
    pub type LastConsensusValidatorNodeCountDecayUpdate<T> =
        StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// Minimum global epochs between subnet owner consensus validator node count decay updates.
    #[pallet::storage]
    pub type ConsensusValidatorNodeCountDecayUpdateInterval<T> =
        StorageValue<_, u32, ValueQuery, DefaultConsensusValidatorNodeCountDecayUpdateInterval>;

    /// Per-subnet exponent applied to each eligible node's allocated validator stake weight.
    /// subnet_id => fixed-point exponent in 1e18 format. A default of 1e18 is the identity.
    #[pallet::storage]
    pub type ConsensusValidatorStakeWeightPower<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultConsensusValidatorStakeWeightPower>;

    /// A subnet owner's stake-weight power update scheduled for a future subnet epoch.
    #[pallet::storage]
    pub type PendingConsensusValidatorStakeWeightPower<T: Config> =
        StorageMap<_, Identity, u32, PendingU128Update<T>, OptionQuery>;

    /// Network lower bound for subnet owner stake-weight power updates.
    #[pallet::storage]
    pub type MinConsensusValidatorStakeWeightPower<T> =
        StorageValue<_, u128, ValueQuery, DefaultMinConsensusValidatorStakeWeightPower>;

    /// Network upper bound for subnet owner stake-weight power updates.
    #[pallet::storage]
    pub type MaxConsensusValidatorStakeWeightPower<T> =
        StorageValue<_, u128, ValueQuery, DefaultConsensusValidatorStakeWeightPower>;

    /// Last global epoch a subnet owner updated the subnet's stake-weight power.
    #[pallet::storage]
    pub type LastConsensusValidatorStakeWeightPowerUpdate<T> =
        StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// Minimum global epochs between subnet owner stake-weight power updates.
    #[pallet::storage]
    pub type ConsensusValidatorStakeWeightPowerUpdateInterval<T> =
        StorageValue<_, u32, ValueQuery, DefaultConsensusValidatorStakeWeightPowerUpdateInterval>;

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    pub struct SubnetWeightFactorsData {
        pub delegate_stake: u128,
        pub node_count: u128,
        pub net_flow: u128,
    }

    #[pallet::storage]
    pub type SubnetWeightFactors<T: Config> =
        StorageValue<_, SubnetWeightFactorsData, ValueQuery, DefaultSubnetWeightFactors>;

    //
    // Subnet owner
    //

    /// Percentage of rewards that allocates to subnet owners
    #[pallet::storage] // subnet_id => AccountId
    pub type SubnetOwnerPercentage<T> =
        StorageValue<_, u128, ValueQuery, DefaultSubnetOwnerPercentage>;

    // ============================================
    // Owner
    // ============================================

    /// Pending owner of subnet
    #[pallet::storage] // subnet_id => AccountId
    pub type PendingSubnetOwner<T: Config> = StorageMap<_, Identity, u32, T::AccountId>;

    #[pallet::storage]
    pub type SubnetBootnodes<T> =
        StorageMap<_, Identity, u32, BTreeMap<PeerId, NetworkBytes<T>>, ValueQuery>;

    /// Set of accounts that have access to add bootnodes
    #[pallet::storage]
    pub type SubnetBootnodeAccess<T: Config> =
        StorageMap<_, Identity, u32, BTreeSet<T::AccountId>, ValueQuery>;

    /// Ensures no duplicate subnet paths within the network at one time
    /// If a subnet name is voted out, it can be voted up later on and any
    /// stakes attached to the subnet_id won't impact the re-initialization
    /// of the subnet name.
    #[pallet::storage]
    #[pallet::getter(fn subnet_name)]
    pub type SubnetName<T> = StorageMap<_, Blake2_128Concat, Vec<u8>, u32>;

    /// Repository to subnet codebase
    #[pallet::storage]
    #[pallet::getter(fn subnet_repo)]
    pub type SubnetRepo<T> = StorageMap<_, Blake2_128Concat, Vec<u8>, u32>;

    /// Maximum nodes that can be admitted from the queue per eligible epoch.
    #[pallet::storage] // subnet_uid --> u32
    pub type ChurnLimit<T> = StorageMap<_, Identity, u32, u32, ValueQuery, DefaultChurnLimit>;

    /// The epoch multiplier for the ChurnLimit
    /// If the churn limit is 4 and the multiplier is 2, up to 4 nodes can be admitted every 2 epochs
    /// If the churn limit is 4 and the multiplier is 1, 4 nodes can be admitted every 1 epoch
    #[pallet::storage]
    pub type ChurnLimitMultiplier<T> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultChurnLimitMultiplier>;

    /// Queue maturity in subnet epochs before admission into Probation.
    #[pallet::storage] // subnet_uid --> u32
    pub type SubnetNodeQueueEpochs<T> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultMinRegistrationQueueEpochs>;

    #[pallet::storage]
    pub type PendingSubnetNodeQueueEpochs<T: Config> =
        StorageMap<_, Identity, u32, PendingU32Update<T>, OptionQuery>;

    /// Consecutive qualifying inclusions required for Probation -> Active promotion.
    /// Promotion also requires full reputation; this is a round count, not a waiting timer.
    #[pallet::storage] // subnet_uid --> u32
    pub type ProbationRounds<T> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultProbationRounds>;

    #[pallet::storage]
    pub type PendingProbationRounds<T: Config> =
        StorageMap<_, Identity, u32, PendingU32Update<T>, OptionQuery>;

    /// Consecutive qualifying inclusions for each admitted Probation node.
    /// Only ordinary accepted nonzero-total-score rounds with identity supermajority change it.
    /// Endorsed omission clears it; promotion and physical removal delete it.
    #[pallet::storage]
    pub type SubnetNodeProbationProgress<T> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, u32, ValueQuery, DefaultZeroU32>;

    /// Immunity period for queued nodes to not be removed from queue
    /// See `remove_queue_node_id` parameter in `propose_attestation`
    #[pallet::storage]
    pub type QueueImmunityEpochs<T: Config> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultMinRegistrationQueueEpochs>;

    #[pallet::storage]
    pub type PendingQueueImmunityEpochs<T: Config> =
        StorageMap<_, Identity, u32, PendingU32Update<T>, OptionQuery>;

    /// First eligible subnet epochs protected from automatic Matrix node removal.
    /// Owner changes apply to future round snapshots; collective removal and voluntary exits bypass immunity.
    #[pallet::storage]
    pub type SubnetMatrixNodeImmunityEpochs<T: Config> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultMatrixNodeImmunityEpochs>;

    /// Min required stake balance for a Subnet Node in a specified subnet
    #[pallet::storage]
    pub type SubnetMinStakeBalance<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultSubnetMinStakeBalance<T>>;

    /// Max stake balance for a Subnet Node in a specified subnet
    /// A node can go over this amount as a balance but cannot add more above it
    #[pallet::storage]
    pub type SubnetMaxStakeBalance<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultNetworkMaxStakeBalance<T>>;

    #[pallet::storage]
    pub type SubnetDelegateStakeRewardsPercentage<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultDelegateStakeRewardsPercentage>;

    #[pallet::storage]
    pub type PendingSubnetDelegateStakeRewardsPercentage<T: Config> = StorageMap<
        _,
        Identity,
        u32,
        PendingSubnetDelegateStakeRewardsPercentageUpdate<T>,
        OptionQuery,
    >;

    /// The last block the subent set SubnetDelegateStakeRewardsPercentage
    #[pallet::storage]
    pub type LastSubnetDelegateStakeRewardsUpdate<T> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultZeroU32>;

    /// Owner-configured maximum registration-queue length; excludes admitted nodes.
    #[pallet::storage] // subnet_uid --> u32
    pub type MaxRegisteredNodes<T> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultMaxMaxRegisteredNodes>;

    /// The subnet node weight (score ratio) threshold where a node will get its reputation decreased
    /// i.e. if the nodes score (and in consensus) is under this value, it will decresae their reputation
    /// This is updated by the owner
    /// This can be logically unused if value is 0_u128
    #[pallet::storage]
    pub type SubnetNodeMinWeightDecreaseReputationThreshold<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultZeroU128>;

    #[pallet::storage]
    pub type PendingSubnetNodeMinWeightDecreaseReputationThreshold<T: Config> =
        StorageMap<_, Identity, u32, PendingU128Update<T>, OptionQuery>;

    /// Total subnet UIDs. Used to get each nodes UID
    #[pallet::storage] // subnet_id --> u32
    pub type TotalSubnetNodeUids<T> = StorageMap<_, Identity, u32, u32, ValueQuery>;

    // ====================
    // Nodes
    // ====================

    /// Mapping of each subnet node ID's hotkey
    /// Subnet ID => Subnet Node ID => Hotkey
    #[pallet::storage]
    pub type SubnetNodeIdHotkey<T: Config> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, T::AccountId, OptionQuery>;

    /// Optional networking/descriptive fields for admitted and queued nodes.
    /// All-absent metadata has no entry; `Some(empty_bytes)` remains present.
    /// Removed nodes may retain this record until their bounded idle cleanup runs.
    #[pallet::storage]
    pub type SubnetNodeMetadata<T: Config> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, NodeMetadata<T>, OptionQuery>;

    /// Residual metadata, hotkey overrides and probation progress for removed nodes.
    /// A full queue falls back to synchronous cleanup, so idle starvation cannot grow unbounded state.
    #[pallet::storage]
    pub type NodeMetadataCleanupQueue<T: Config> =
        StorageValue<_, BoundedVec<(u32, u32), ConstU32<64>>, ValueQuery>;

    /// Admitted Probation and Active nodes, including quarantined nodes until physical cleanup.
    /// subnet_id --> uid --> data
    #[pallet::storage]
    pub type SubnetNodesData<T: Config> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Identity,
        u32,
        SubnetNode,
        ValueQuery,
        DefaultSubnetNode,
    >;

    /// Queued nodes, including quarantined entries already removed from SubnetNodeQueue.
    #[pallet::storage]
    pub type QueuedSubnetNodesData<T: Config> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Identity,
        u32,
        SubnetNode,
        ValueQuery,
        DefaultSubnetNode,
    >;

    /// Logically quarantined admitted nodes awaiting metered physical cleanup.
    #[pallet::storage]
    pub type PendingAdmittedNodeRemovals<T: Config> =
        StorageMap<_, Identity, u32, BoundedBTreeSet<u32, T::MaxSubnetNodesUpperBound>, ValueQuery>;

    /// Logically quarantined queued nodes awaiting metered physical cleanup.
    #[pallet::storage]
    pub type PendingQueuedNodeRemovals<T: Config> = StorageMap<
        _,
        Identity,
        u32,
        BoundedBTreeSet<u32, T::MaxRegisteredNodesUpperBound>,
        ValueQuery,
    >;

    #[pallet::storage]
    pub type SubnetNodeQueue<T: Config> = StorageMap<_, Identity, u32, Vec<SubnetNode>, ValueQuery>;

    /// Each subnet nodes peer_id, conditions uniqueness
    /// subnet_id --> peer_id --> subnet_node_id
    #[pallet::storage]
    pub type PeerIdSubnetNodeId<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Blake2_128Concat,
        PeerId,
        u32,
        ValueQuery,
        DefaultZeroU32,
    >;

    /// Each subnet nodes bootnode peer_id, conditions uniqueness
    /// subnet_id --> bootnode_peer_id --> subnet_node_id
    #[pallet::storage]
    pub type BootnodePeerIdSubnetNodeId<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Blake2_128Concat,
        PeerId,
        u32,
        ValueQuery,
        DefaultZeroU32,
    >;

    /// Each subnet nodes client peer_id, conditions uniqueness
    /// subnet_id --> client_peer_id --> subnet_node_id
    #[pallet::storage]
    pub type ClientPeerIdSubnetNodeId<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Blake2_128Concat,
        PeerId,
        u32,
        ValueQuery,
        DefaultZeroU32,
    >;

    /// Each subnet nodes bootnode peer_id, conditions uniqueness
    /// subnet_id --> bootnode --> subnet_node_id
    #[pallet::storage]
    pub type MultiaddrSubnetNodeId<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Blake2_128Concat,
        NetworkBytes<T>,
        u32,
        ValueQuery,
        DefaultZeroU32,
    >;

    /// Used for unique parameters
    #[pallet::storage] // subnet_id --> param --> node ID
    pub type UniqueParamSubnetNodeId<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Blake2_128Concat,
        NetworkBytes<T>,
        u32,
        ValueQuery,
        DefaultZeroU32,
    >;

    //
    // Validator
    //

    /// A whitelist of all validator IDs that can start one overwatch node
    #[pallet::storage]
    pub type OverwatchValidatorWhitelist<T: Config> =
        StorageMap<_, Blake2_128Concat, u32, (), OptionQuery>;

    /// Validator-wide subnet-node ownership. Production registration keeps the cumulative number
    /// of nested node IDs at or below `T::MaxValidatorNodesUpperBound`.
    #[pallet::storage]
    pub type ValidatorSubnetNodes<T: Config> =
        StorageMap<_, Blake2_128Concat, u32, BTreeMap<u32, BTreeSet<u32>>, ValueQuery>;

    /// Cumulative number of subnet nodes owned by a validator identity.
    ///
    /// This mirrors the nested cardinality of `ValidatorSubnetNodes` so hook and dispatch weight
    /// selection never has to decode that variable-sized value before reserving removal weight.
    #[pallet::storage]
    pub type TotalValidatorNodes<T> =
        StorageMap<_, Blake2_128Concat, u32, u32, ValueQuery, DefaultZeroU32>;

    /// Whitelist of coldkeys that nodes can register to a subnet during its registration period
    /// Afterwards on subnet activation, this list is deleted and the subnet is now public
    /// Because all subnets are expected to be P2P, each subnet starts as a blockchain would with
    /// trusting nodes to ensure no malicious nodes can enter at the start.
    /// u32 is the number of nodes the coldkey can register while subnet is in registration
    /// Verified via InitialValidatorData
    /// subnet_id => { AccountId, max registrations}
    #[pallet::storage]
    pub type NodeRegistrationInitialValidatorIds<T: Config> =
        StorageMap<_, Identity, u32, BTreeMap<u32, u32>>;

    /// The initial whitelisted validators that can register to a subnet during its registration period
    /// Afterwards on subnet activation, this list is deleted and the subnet is now public
    /// Because all subnets are expected to be P2P, each subnet starts as a blockchain would with trusting nodes to ensure no malicious nodes can enter at the start.
    /// u32 is the number of nodes the validator can register while subnet is in registration
    /// Verified via InitialValidatorDataEntry
    /// subnet_id => { Validator ID, total registrations}
    #[pallet::storage]
    pub type InitialValidatorData<T: Config> = StorageMap<_, Identity, u32, BTreeMap<u32, u32>>;

    #[pallet::storage]
    pub type TotalValidatorIds<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// Mapping of each validator ID's hotkey
    /// Subnet ID => Validator ID => Hotkey
    #[pallet::storage]
    pub type ValidatorIdHotkey<T: Config> =
        StorageMap<_, Blake2_128Concat, u32, T::AccountId, OptionQuery>;

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct ValidatorData<T: Config> {
        pub id: u32,
        pub hotkey: T::AccountId,
        pub delegate_reward_rate: u128,
        pub last_delegate_reward_rate_update: u32,
        pub delegate_account: Option<DelegateAccount<T::AccountId>>,
    }

    #[derive(
        Default,
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        PartialEq,
        Eq,
        DebugNoBound,
        PartialOrd,
        Ord,
        scale_info::TypeInfo,
    )]
    #[scale_info(skip_type_params(T))]
    pub struct ValidatorInfo<T: Config> {
        pub id: u32,
        pub coldkey: Option<T::AccountId>,
        pub hotkey: T::AccountId,
        pub delegate_reward_rate: u128,
        pub last_delegate_reward_rate_update: u32,
        pub delegate_account: Option<DelegateAccount<T::AccountId>>,
        pub identity: Option<IdentityData<T>>,
    }

    #[pallet::type_value]
    pub fn DefaultValidatorData<T: Config>() -> ValidatorData<T> {
        return ValidatorData {
            id: 0,
            hotkey: T::AccountId::decode(&mut TrailingZeroInput::zeroes()).unwrap(),
            delegate_reward_rate: 0,
            last_delegate_reward_rate_update: 0,
            delegate_account: None,
        };
    }

    #[pallet::storage]
    pub type ValidatorsData<T: Config> =
        StorageMap<_, Identity, u32, ValidatorData<T>, ValueQuery, DefaultValidatorData<T>>;

    /// Optional public identity, separate from the operational record read during rewards.
    /// Absence means no identity; an explicitly empty identity remains a stored value.
    #[pallet::storage]
    pub type ValidatorMetadata<T: Config> =
        StorageMap<_, Identity, u32, IdentityData<T>, OptionQuery>;

    #[pallet::storage]
    pub type ColdkeyValidatorId<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, u32, OptionQuery>;

    /// The validators coldkey
    /// This never gets deleted to always allow for removing stake
    #[pallet::storage]
    pub type ValidatorColdkey<T: Config> =
        StorageMap<_, Blake2_128Concat, u32, T::AccountId, OptionQuery>;

    #[pallet::storage]
    pub type ValidatorColdkeyHotkey<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, T::AccountId, OptionQuery>;

    /// Mapping of each hotkeys subnet node ID in each subnet
    /// Subnet ID => Hotkey => Subnet Node ID
    #[pallet::storage]
    pub type HotkeyValidatorId<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, u32, OptionQuery>;

    /// The subnet nodes validator ID
    /// This never gets deleted to always allow for removing stake
    #[pallet::storage] // subnet_id --> subnet node id --> validator ID
    pub type SubnetNodeValidatorId<T> = StorageDoubleMap<
        _,
        Identity,
        u32, // subnet id
        Identity,
        u32, // subnet node id
        u32, // validator id
        OptionQuery,
    >;

    /// An node itselves stake per subnet
    #[pallet::storage] // account--> subnet_id --> u128
    pub type NodeSubnetStake<T: Config> = StorageDoubleMap<
        _,
        Blake2_128Concat,
        u32, // validator_id
        Identity,
        u32, // subnet_id
        u128,
        ValueQuery,
        DefaultZeroU128,
    >;

    //
    // Validator staking
    //

    /// Total stake sum of all nodes in specified validator
    #[pallet::storage] // validator_id --> u128
    pub type ValidatorDelegateStakeShares<T> = StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// Shares in the current validator-pool generation that are owned by accounts. Total shares
    /// may be larger because initialization and conversion remainders are permanently locked.
    #[pallet::storage]
    pub type ValidatorDelegateStakeCirculatingShares<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// Generation of a validator delegate pool. A total-loss reset advances this value so old
    /// account positions can be invalidated without an unbounded account iteration.
    #[pallet::storage]
    pub type ValidatorDelegatePoolGeneration<T> = StorageMap<_, Identity, u32, u64, ValueQuery>;

    /// Total stake sum of all nodes in specified validator
    #[pallet::storage] // validator_id --> u128
    pub type ValidatorDelegateStakeBalance<T> = StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// Validator-defined percentage allocation of validator delegate stake across all owned subnet nodes.
    /// validator_id => {(subnet_id, subnet_node_id) => percentage in 1e18 format}
    /// The ownership invariant bounds this map by `T::MaxValidatorNodesUpperBound` entries.
    #[pallet::storage]
    pub type ValidatorNodeDelegateStakeWeights<T> =
        StorageMap<_, Identity, u32, BTreeMap<(u32, u32), u128>, ValueQuery>;

    /// Last global epoch a validator explicitly updated node delegate stake allocations.
    #[pallet::storage]
    pub type LastValidatorNodeDelegateStakeWeightUpdate<T> =
        StorageMap<_, Identity, u32, u32, OptionQuery>;

    /// Minimum global epochs between explicit validator node delegate stake allocation updates.
    #[pallet::storage]
    pub type ValidatorNodeDelegateStakeWeightUpdateInterval<T> =
        StorageValue<_, u32, ValueQuery, DefaultValidatorNodeDelegateStakeWeightUpdateInterval>;

    /// An accounts delegate stake sharesper validator
    #[pallet::storage] // account --> validator_id --> u128
    pub type AccountValidatorDelegateStakeShares<T: Config> = StorageDoubleMap<
        _,
        Blake2_128Concat,
        T::AccountId,
        Identity,
        u32,
        u128,
        ValueQuery,
        DefaultZeroU128,
    >;

    /// Pool generation in which an account's stored validator-delegate shares are valid.
    #[pallet::storage]
    pub type AccountValidatorDelegateStakeGeneration<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, T::AccountId, Identity, u32, u64, ValueQuery>;

    #[pallet::storage]
    pub type TotalValidatorDelegateStakeBalance<T> = StorageValue<_, u128, ValueQuery>;

    //
    // Node burn
    //

    /// Subnet ID => current rate
    /// Set each epoch
    #[pallet::storage]
    pub type CurrentNodeBurnRate<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultCurrentNodeBurnRate>;

    /// Base network burn amount
    /// Base burn amount (what 100% rate represents)
    #[pallet::storage]
    #[pallet::getter(fn base_burn_amount)]
    pub type BaseNodeBurnAmount<T: Config> =
        StorageValue<_, u128, ValueQuery, DefaulBaseNodeBurnAmount<T>>;

    /// Minimum burn rate as a percentage (using 1e18 precision)
    /// e.g., 1e18 = 100% minimum rate
    #[pallet::storage]
    pub type MinNodeBurnRate<T: Config> =
        StorageValue<_, u128, ValueQuery, DefaultCurrentNodeBurnRate>;

    /// Maximum burn rate as a percentage (using 1e18 precision)  
    /// e.g., 5e18 = 500% maximum rate
    #[pallet::storage]
    pub type MaxNodeBurnRate<T: Config> = StorageValue<_, u128, ValueQuery, DefaultMaxNodeBurnRate>;

    /// Alpha value for burn rate adjustment (using 1e18 precision)
    /// Higher alpha = faster adjustment to target
    /// Subnet ID => alpha (set by subnet owner)
    #[pallet::storage]
    pub type NodeBurnRateAlpha<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultNodeBurnRateAlpha>;

    /// Target number of registrations per epoch
    /// Subnet ID => alpha (set by subnet owner)
    #[pallet::storage]
    pub type TargetNodeRegistrationsPerEpoch<T> =
        StorageMap<_, Identity, u32, u32, ValueQuery, DefaultMaxMaxRegisteredNodes>;

    /// Count of registrations in current epoch
    #[pallet::storage]
    pub type NodeRegistrationsThisEpoch<T> = StorageMap<_, Identity, u32, u32, ValueQuery>;

    //
    // Network utility elements
    //

    #[pallet::storage] // ( tx_rate_limit )
    pub type TxRateLimit<T> = StorageValue<_, u32, ValueQuery, DefaultTxRateLimit<T>>;

    /// Last transaction on rate limited functions
    #[pallet::storage] // key --> last_block
    pub type LastTxBlock<T: Config> =
        StorageMap<_, Identity, T::AccountId, u32, ValueQuery, DefaultZeroU32>;

    /// Pause the network
    #[pallet::storage]
    pub type NetworkPaused<T> = StorageValue<_, bool, ValueQuery, DefaultBoolFalse>;

    /// First block of the current global pause. Repeated pause calls preserve this marker.
    /// Resume uses it to shift pending subnet windows and the active Overwatch epoch.
    #[pallet::storage]
    pub type NetworkPauseStartBlock<T> = StorageValue<_, u32, OptionQuery>;

    /// Actual blocks elapsed in completed global pauses. The queue clock subtracts this
    /// counter and freezes at NetworkPauseStartBlock during an ongoing pause. No grace epochs
    /// are added here, so the clock never moves backwards when the network resumes.
    #[pallet::storage]
    pub type TotalNetworkPausedBlocks<T> = StorageValue<_, u32, ValueQuery>;

    /// Latest real global unpause. Rounds elected at or before this block cannot accept new
    /// proposals/attestations. The preceding epoch is cancelled at the next subnet slot;
    /// older skipped rounds expire with consensus history and never block elections.
    /// Keeping one cutoff makes consensus invalidation O(1), independently of node counts.
    #[pallet::storage]
    pub type LastNetworkUnpauseBlock<T> = StorageValue<_, u32, OptionQuery>;

    //
    // Validate / Attestation
    //

    // subnet ID => epoch => elected validator and immutable round policy
    #[pallet::storage]
    pub type SubnetElectedValidator<T> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, ElectedConsensusRound, OptionQuery>;

    /// Exact-once settlement fence for each elected round.
    ///
    /// `false` means elected; `true` means its economic outcome was processed. An unfinished
    /// outcome never blocks subsequent elections. `None` means no tracked settlement.
    #[pallet::storage]
    pub type ConsensusRoundSettlementStatus<T> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, bool, OptionQuery>;

    #[pallet::storage] // subnet ID => epoch  => data
    pub type SubnetConsensusSubmission<T: Config> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, ConsensusData<T>>;

    /// Maximum length of any collection in a historical elected round or consensus submission.
    ///
    /// Used for block weight calculations.
    ///
    /// This compact index lets the hook reserve settlement weight without decoding the much
    /// larger historical submission merely to discover its benchmark component.
    #[pallet::storage]
    pub type SubnetConsensusSubmissionMaxItems<T> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, u32, ValueQuery>;

    /// Arbitrary proposal payload kept off the settlement-critical storage path.
    #[pallet::storage]
    pub type SubnetConsensusProposalArgs<T: Config> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, ValidatorArgs<T>, OptionQuery>;

    /// Arbitrary attestation payloads stored per participant so `attest` never rewrites the
    /// aggregate bytes submitted by earlier attestors.
    #[pallet::storage]
    pub type SubnetConsensusAttestationData<T: Config> = StorageNMap<
        _,
        (
            NMapKey<Identity, u32>,
            NMapKey<Identity, u32>,
            NMapKey<Identity, u32>,
        ),
        ValidatorArgs<T>,
        OptionQuery,
    >;

    /// Immutable election-time weights for every eligible node. Proposal quarantine determines
    /// the subset used for quorum, without changing this map or its full-election total.
    #[pallet::storage]
    pub type SubnetConsensusAttestorWeights<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Identity,
        u32,
        ConsensusAttestorWeightSnapshot,
        OptionQuery,
    >;

    #[pallet::type_value]
    pub fn DefaultMatrixConfig<T: Config>() -> MatrixParameters {
        MatrixParameters {
            accuracy_weight: PERCENTAGE_FACTOR_U128 / 2,
            accuracy_error_threshold: PERCENTAGE_FACTOR_U128 / 2,
            commit_phase_percentage: PERCENTAGE_FACTOR_U128 / 2,
        }
    }
    /// Network-wide Matrix algorithm. Governance writes immediately; rounds snapshot at opening.
    #[pallet::storage]
    pub type MatrixConfig<T: Config> =
        StorageValue<_, MatrixParameters, ValueQuery, DefaultMatrixConfig<T>>;

    #[pallet::type_value]
    pub fn DefaultMatrixVotingBounds() -> MatrixVotingBounds {
        MatrixVotingBounds::default()
    }
    /// Inclusive collective limits for both owner-controlled Matrix voting parameters.
    #[pallet::storage]
    pub type MatrixVotingLimits<T> =
        StorageValue<_, MatrixVotingBounds, ValueQuery, DefaultMatrixVotingBounds>;

    /// Current owner request. New rounds clamp it to collective limits and freeze the result.
    #[pallet::storage]
    pub type SubnetMatrixVotingParameters<T> =
        StorageMap<_, Identity, u32, MatrixVotingParameters, ValueQuery>;

    #[pallet::type_value]
    pub fn DefaultMatrixReputationBounds() -> MatrixReputationBounds {
        MatrixReputationBounds::default()
    }
    /// Collective limits, enforced for owner updates and each newly opened round.
    #[pallet::storage]
    pub type MatrixReputationLimits<T> =
        StorageValue<_, MatrixReputationBounds, ValueQuery, DefaultMatrixReputationBounds>;

    /// Current owner policy. Updates are immediate; round opening clamps to collective limits.
    #[pallet::storage]
    pub type SubnetMatrixReputation<T> = StorageMap<_, Identity, u32, MatrixReputation, ValueQuery>;

    /// Current Matrix service factors, frozen by each round when it opens.
    #[pallet::storage]
    pub type SubnetMatrixServiceReputationFactors<T> =
        StorageMap<_, Identity, u32, MatrixServiceReputationFactors, ValueQuery>;

    #[pallet::storage]
    pub type MatrixRounds<T: Config> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, MatrixRound<T::Hash>, OptionQuery>;
    #[pallet::storage]
    pub type MatrixResults<T> =
        StorageDoubleMap<_, Identity, u32, Identity, u32, MatrixResult, OptionQuery>;
    #[pallet::storage]
    pub type MatrixCommitments<T: Config> = StorageNMap<
        _,
        (
            NMapKey<Identity, u32>,
            NMapKey<Identity, u32>,
            NMapKey<Identity, u32>,
        ),
        T::Hash,
        OptionQuery,
    >;
    #[pallet::storage]
    pub type MatrixRows<T> = StorageNMap<
        _,
        (
            NMapKey<Identity, u32>,
            NMapKey<Identity, u32>,
            NMapKey<Identity, u32>,
        ),
        MatrixScores<T>,
        OptionQuery,
    >;

    /// Next subnet epoch whose consensus history is to be pruned.
    #[pallet::storage]
    pub type ConsensusHistoryPruneCursor<T> = StorageMap<_, Identity, u32, u32, OptionQuery>;

    #[derive(
        Encode,
        Decode,
        DecodeWithMemTracking,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Debug,
        TypeInfo,
        MaxEncodedLen,
    )]
    pub enum ConsensusHistoryCleanupStage {
        Attestations,
        Submissions,
        SubmissionMaxItems,
        ProposalArgs,
        AttestorWeights,
        SettlementStatus,
        Elections,
        Matrix,
    }

    /// One small work record per removed subnet, recording the next history prefix to clear.
    /// Idle cleanup selects a single record without decoding the complete backlog.
    #[pallet::storage]
    pub type ConsensusHistoryCleanupQueue<T> =
        StorageMap<_, Identity, u32, ConsensusHistoryCleanupStage, OptionQuery>;

    /// Last removed subnet visited by idle cleanup, in storage-key order.
    #[pallet::storage]
    pub type ConsensusHistoryCleanupLastSubnet<T> = StorageValue<_, u32, OptionQuery>;

    /// Last assigned slot visited by idle pruning, in storage-key order.
    #[pallet::storage]
    pub type ConsensusHistoryPruneLastSlot<T> = StorageValue<_, u32, OptionQuery>;

    /// Epoch -> {total_issuance, (subnet_id, weight)}
    /// Set each epoch
    #[pallet::storage]
    pub type FinalSubnetEmissionWeights<T> =
        StorageMap<_, Identity, u32, DistributionData, ValueQuery>;

    /// Scheduled rewards retained after failed consensus. Successful nonzero-score rounds
    /// release the configured percentage of their normal allocation through the reward split.
    #[pallet::storage]
    pub type SubnetRewardCapacitor<T> = StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// Q18 fraction of the normal round allocation released from the capacitor at settlement.
    /// Defaults to 10%; zero disables releases.
    #[pallet::storage]
    pub type SubnetRewardCapacitorReleasePercentage<T> =
        StorageValue<_, u128, ValueQuery, DefaultSubnetRewardCapacitorReleasePercentage>;

    /// Maximum normalized Q18 score of one node in a proposal, across all subnets.
    /// Defaults to 50%. Checked after filtering and deduplication at submission time;
    /// updates do not change already accepted proposals. Empty/zero-score proposals are valid.
    #[pallet::storage]
    pub type MaxSubnetNodeConsensusWeight<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxSubnetNodeConsensusWeight>;

    #[derive(
        Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
    )]
    pub struct PendingConsensusOperation<AccountId, BlockNumber> {
        pub operation: ConsensusOperation<AccountId>,
        pub expires_at: BlockNumber,
    }

    /// Frozen validator-pool routing for one node reward. Generation prevents paying a reset pool.
    #[derive(
        Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
    )]
    pub struct ConsensusValidatorPoolAllocation {
        pub validator_id: u32,
        pub generation: u64,
        pub rate: u128,
    }

    /// Financial operations retry independently of reputation, membership, and round finalization.
    #[derive(
        Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
    )]
    pub enum ConsensusOperation<AccountId> {
        #[codec(index = 0)]
        OwnerReward { recipient: AccountId, amount: u128 },
        #[codec(index = 1)]
        NodeReward {
            subnet_id: u32,
            subnet_node_id: u32,
            amount: u128,
            validator_pool: Option<ConsensusValidatorPoolAllocation>,
            delegate_account: Option<(AccountId, u128)>,
        },
        #[codec(index = 2)]
        ValidatorReward {
            subnet_id: u32,
            subnet_node_id: u32,
            amount: u128,
        },
        #[codec(index = 3)]
        SubnetDelegateReward {
            subnet_id: u32,
            generation: u64,
            amount: u128,
        },
        #[codec(index = 4)]
        NodeSlash {
            subnet_id: u32,
            subnet_node_id: u32,
            amount: u128,
            attestation_percentage: u128,
        },
    }

    /// Positions form a wrapping FIFO sequence; tail is the next insertion position.
    #[derive(
        Encode,
        Decode,
        DecodeWithMemTracking,
        Clone,
        Copy,
        Default,
        PartialEq,
        Eq,
        Debug,
        TypeInfo,
        MaxEncodedLen,
    )]
    pub struct ConsensusOperationQueueState {
        pub head: u64,
        pub tail: u64,
    }

    /// One global FIFO of failed consensus financial operations, with frozen payment inputs.
    #[pallet::storage]
    pub type PendingConsensusOperations<T: Config> = StorageMap<
        _,
        Identity,
        u64,
        PendingConsensusOperation<T::AccountId, BlockNumberFor<T>>,
        OptionQuery,
    >;

    /// Small FIFO index; processing never decodes the complete pending-reward backlog.
    #[pallet::storage]
    pub type PendingConsensusOperationsQueue<T> =
        StorageValue<_, ConsensusOperationQueueState, ValueQuery>;

    #[derive(
        Encode, Decode, DecodeWithMemTracking, Clone, PartialEq, Eq, Debug, TypeInfo, MaxEncodedLen,
    )]
    pub struct PendingNodeSlashReservation<BlockNumber> {
        pub expires_at: BlockNumber,
        pub amount: u128,
    }

    /// A node can acquire at most one new slash deadline per subnet epoch. Two spare entries
    /// cover the endpoints of the retry window; same-block liabilities share one deadline.
    pub struct MaxPendingNodeSlashReservations<T>(core::marker::PhantomData<T>);
    impl<T: Config> Get<u32> for MaxPendingNodeSlashReservations<T> {
        fn get() -> u32 {
            use sp_runtime::SaturatedConversion;
            T::ConsensusOperationRetryPeriod::get()
                .saturated_into::<u32>()
                .saturating_div(T::EpochLength::get().max(1))
                .saturating_add(2)
        }
    }

    /// Withdrawal lookup for active slash reservations. Expired entries never lock stake,
    /// even if the global retry queue has not yet had idle time to remove them.
    #[pallet::storage]
    pub type PendingNodeSlashReservations<T: Config> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Identity,
        u32,
        BoundedVec<
            PendingNodeSlashReservation<BlockNumberFor<T>>,
            MaxPendingNodeSlashReservations<T>,
        >,
        ValueQuery,
    >;

    //
    // Reputation
    //

    // Node Reputation

    /// Maximum value for the factor that decreases or increases a nodes reputation (set by collective)
    #[pallet::storage]
    pub type MinNodeReputationFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultMinNodeReputationFactor>;

    /// Maximum value for the factor that decreases or increases a nodes reputation (set by collective)
    #[pallet::storage]
    pub type MaxNodeReputationFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxNodeReputationFactor>;

    /// Maximum value for a node to be removed based on its `SubnetNodeReputation` (set by collective)
    #[pallet::storage]
    pub type MinMinSubnetNodeReputation<T> =
        StorageValue<_, u128, ValueQuery, DefaultMinMinSubnetNodeReputation>;

    /// Maximum value for a node to be removed based on its `SubnetNodeReputation` (set by collective)
    #[pallet::storage]
    pub type MaxMinSubnetNodeReputation<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxMinSubnetNodeReputation>;

    /// Node reputation factor when a node is absent for decreasing node reputation (set by subnet owner)
    #[pallet::storage]
    pub type MinSubnetNodeReputation<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultMinSubnetNodeReputation>;

    #[pallet::storage]
    pub type PendingMinSubnetNodeReputation<T: Config> =
        StorageMap<_, Identity, u32, PendingU128Update<T>, OptionQuery>;

    #[pallet::storage]
    pub type SubnetNodeReputation<T> = StorageDoubleMap<
        _,
        Identity,
        u32, // subnet ID
        Identity,
        u32,  // subnet node ID
        u128, // Reputation
        OptionQuery,
    >;

    #[pallet::storage]
    pub type SubnetOwnerFactorCooldownEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultSubnetOwnerFactorCooldownEpochs>;

    /// Owner-configurable node reputation factors for a subnet, with one pending epoch snapshot.
    #[pallet::storage]
    pub type SubnetReputationFactorSchedules<T> = StorageMap<
        _,
        Identity,
        u32,
        SubnetReputationFactorSchedule,
        ValueQuery,
        DefaultSubnetReputationFactorSchedule,
    >;

    // Subnet Reputation

    #[pallet::storage]
    pub type SubnetReputation<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery, DefaultPercentageFactorU128<T>>;

    #[pallet::storage]
    pub type MinSubnetReputation<T> = StorageValue<_, u128, ValueQuery, DefaultMinSubnetReputation>;

    /// Subnet reputation factor when a subnet is not in consensus (set by collective)
    #[pallet::storage]
    pub type NotInConsensusSubnetReputationFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultNotInConsensusSubnetReputationFactor>;

    /// Subnet reputation factor when a subnet has less than the required minimum electable nodes (set by collective)
    #[pallet::storage]
    pub type LessThanMinNodesSubnetReputationFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultLessThanMinNodesSubnetReputationFactor>;

    /// Subnet reputation factor when a subnet validator node doesn't submit consensus data (set by collective)
    #[pallet::storage]
    pub type ValidatorAbsentSubnetReputationFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultValidatorAbsentSubnetReputationFactor>;

    /// Subnet reputation increase factor for accepted proposals endorsed by an identity
    /// supermajority (set by collective).
    #[pallet::storage]
    pub type InConsensusSubnetReputationFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultInConsensusSubnetReputationFactor>;

    //
    // Staking
    //

    #[pallet::storage] // ( total_stake )
    #[pallet::getter(fn total_stake)]
    pub type TotalStake<T> = StorageValue<_, u128, ValueQuery>;

    /// Total stake sum of all nodes in specified subnet
    #[pallet::storage] // subnet_uid --> peer_data
    #[pallet::getter(fn total_subnet_stake)]
    pub type TotalSubnetStake<T> = StorageMap<_, Identity, u32, u128, ValueQuery>;

    #[pallet::storage]
    #[pallet::getter(fn total_account_delegate_stake)]
    pub type TotalAccountDelegateStake<T> = StorageValue<_, u128, ValueQuery>;

    /// An validators delegate account
    /// This the the account a nodes rewards can optionally be sent to
    #[pallet::storage] // account--> subnet_id --> u128
    #[pallet::getter(fn account_delegate_stake)]
    pub type DelegateAccountStake<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, u128, ValueQuery, DefaultZeroU128>;

    /// account => { claim block: principal split by network/Overwatch origin }
    #[pallet::storage]
    pub type StakeUnbondingLedger<T: Config> = StorageMap<
        _,
        Blake2_128Concat,
        T::AccountId,
        BTreeMap<u32, UnbondingEntry>,
        ValueQuery,
        DefaultStakeUnbondingLedger,
    >;

    /// Total non-Overwatch principal in the unbonding ledger.
    #[pallet::storage]
    pub type TotalNetworkUnbondingBalance<T> = StorageValue<_, u128, ValueQuery>;

    /// The number of epochs a node must stay staked as a node from its start_epoch
    /// This only applies to activated nodes
    /// If a node never activates, they can unstake under the standard cooldown period
    #[pallet::storage]
    pub type MinActiveNodeStakeEpochs<T> =
        StorageValue<_, u32, ValueQuery, DefaultMinActiveNodeStakeEpochs<T>>;

    //
    // Delegate Staking
    //

    /// Network-wide base delegate balance required for activation and live-subnet survival.
    #[pallet::storage]
    pub type MinSubnetDelegateStakeBalance<T: Config> =
        StorageValue<_, u128, ValueQuery, DefaultMinSubnetDelegateStakeBalance<T>>;

    /// Min delegate stake deposit amount
    /// Mitigates against inflation attacks
    #[pallet::storage]
    pub type MinDelegateStakeDeposit<T> =
        StorageValue<_, u128, ValueQuery, DefaultMinDelegateStakeDeposit>;

    /// Total network delegate stake balance
    #[pallet::storage]
    #[pallet::getter(fn total_delegate_stake)]
    pub type TotalDelegateStake<T> = StorageValue<_, u128, ValueQuery>;

    /// Total stake sum of all nodes in specified subnet
    #[pallet::storage] // subnet_uid --> u128
    pub type TotalSubnetDelegateStakeShares<T> = StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// Shares in the current subnet-pool generation that are owned by accounts. The difference
    /// from total shares is non-circulating liquidity that receives rounding value but can never
    /// be redeemed by an account.
    #[pallet::storage]
    pub type TotalSubnetDelegateStakeCirculatingShares<T> =
        StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// Generation of a subnet delegate pool. Kept symmetric with validator pools so the shared
    /// accounting remains safe if subnet-pool losses are introduced later.
    #[pallet::storage]
    pub type SubnetDelegatePoolGeneration<T> = StorageMap<_, Identity, u32, u64, ValueQuery>;

    /// Total stake sum of all nodes in specified subnet
    #[pallet::storage] // subnet_uid --> u128
    pub type TotalSubnetDelegateStakeBalance<T> = StorageMap<_, Identity, u32, u128, ValueQuery>;

    /// An accounts delegate stake shares per subnet
    #[pallet::storage] // account --> subnet_id --> u128
    pub type AccountSubnetDelegateStakeShares<T: Config> = StorageDoubleMap<
        _,
        Blake2_128Concat,
        T::AccountId,
        Identity,
        u32,
        u128,
        ValueQuery,
        DefaultZeroU128,
    >;

    /// Pool generation in which an account's stored subnet-delegate shares are valid.
    #[pallet::storage]
    pub type AccountSubnetDelegateStakeGeneration<T: Config> =
        StorageDoubleMap<_, Blake2_128Concat, T::AccountId, Identity, u32, u64, ValueQuery>;

    //
    // Node Delegate Stake
    //

    /// Time between Subnet Node updating node delegate staking rate
    #[pallet::storage]
    pub type NodeRewardRateUpdatePeriod<T> =
        StorageValue<_, u32, ValueQuery, DefaultNodeRewardRateUpdatePeriod>;

    /// Max nominal percentage decrease of Subnet Node delegate reward rate
    #[pallet::storage]
    pub type MaxRewardRateDecrease<T> =
        StorageValue<_, u128, ValueQuery, DefaultMaxRewardRateDecrease>;

    //
    // Overwatch Nodes
    //

    #[pallet::storage]
    pub type MaxOverwatchNodes<T> = StorageValue<_, u32, ValueQuery, DefaultMaxOverwatchNodes>;

    #[pallet::storage]
    pub type TotalOverwatchNodes<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    #[pallet::storage]
    pub type TotalOverwatchNodeUids<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// Configured Overwatch epoch multiplier relative to `T::EpochLength`.
    /// Collective updates are adopted by `ActiveOverwatchEpochLengthMultiplier` at rollover.
    #[pallet::storage]
    pub type OverwatchEpochLengthMultiplier<T> =
        StorageValue<_, u32, ValueQuery, DefaultOverwatchEpochLengthMultiplier>;

    /// Epoch-length multiplier snapshotted when the active Overwatch epoch started.
    /// Configuration updates are written to `OverwatchEpochLengthMultiplier` and are
    /// adopted here only when the next epoch begins.
    #[pallet::storage]
    pub type ActiveOverwatchEpochLengthMultiplier<T> =
        StorageValue<_, u32, ValueQuery, DefaultOverwatchEpochLengthMultiplier>;

    /// The percent progress of the current Overwatch interval where the node can:
    /// - no longer commit
    /// - can reveal
    /// i.e. Node can commit for 80% of the period, and reveal in the latter 20% of the period
    #[pallet::storage]
    pub type OverwatchCommitCutoffPercent<T> =
        StorageValue<_, u128, ValueQuery, DefaultOverwatchCommitCutoffPercent>;

    /// Commit cutoff snapshotted when the active Overwatch epoch started.
    /// This cannot change phase while an epoch is already in progress.
    #[pallet::storage]
    pub type ActiveOverwatchCommitCutoffPercent<T> =
        StorageValue<_, u128, ValueQuery, DefaultOverwatchCommitCutoffPercent>;

    /// Monotonically increasing active Overwatch epoch identifier.
    #[pallet::storage]
    pub type CurrentOverwatchEpoch<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// Logical start block of the active Overwatch epoch.
    /// Global transaction pause shifts this anchor forward to freeze elapsed round time.
    #[pallet::storage]
    pub type OverwatchEpochStartBlock<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// The closed epoch awaiting reward and score finalization.
    #[pallet::storage]
    pub type PendingOverwatchSettlement<T> =
        StorageValue<_, PendingOverwatchSettlementData, OptionQuery>;

    /// Opening economic and membership snapshots keyed by Overwatch epoch.
    ///
    /// Contains at most the active epoch and one pending epoch. Rollover preserves the completed
    /// snapshot and creates the next one; successful settlement consumes only its pending entry.
    /// Governance may disqualify entries, but deposits, withdrawals and voluntary exits cannot
    /// change a captured balance or accepted assessment.
    #[pallet::storage]
    pub type OverwatchEpochSnapshots<T: Config> =
        StorageMap<_, Identity, u32, OverwatchEpochSnapshot<T>, OptionQuery>;

    /// Nodes that revealed every commitment in the closed epoch, captured before commit cleanup.
    /// Missing eligibility blocks settlement; an explicit empty set finalizes an empty result.
    #[pallet::storage]
    pub type OverwatchEpochRevealEligibility<T: Config> = StorageMap<
        _,
        Identity,
        u32,
        BoundedBTreeSet<u32, T::MaxOverwatchNodesUpperBound>,
        OptionQuery,
    >;

    /// Reveal cardinalities for the active Overwatch epoch.
    #[pallet::storage]
    pub type ActiveOverwatchRevealStats<T: Config> =
        StorageValue<_, OverwatchRevealStats<T>, ValueQuery>;

    /// Most recent Overwatch epoch that has been finalized, including an empty epoch.
    #[pallet::storage]
    pub type LastFinalizedOverwatchEpoch<T> = StorageValue<_, u32, OptionQuery>;

    // Active Overwatch node IDs. All node metadata lives in canonical indexes below.
    #[pallet::storage]
    pub type OverwatchNodes<T: Config> = StorageMap<_, Identity, u32, (), OptionQuery>;

    /// Mapping overwatch node ID to hotkey
    /// Overwatch node ID => Hotkey
    #[pallet::storage]
    pub type OverwatchNodeIdHotkey<T: Config> =
        StorageMap<_, Identity, u32, T::AccountId, OptionQuery>;

    /// Mapping overwatch node peer IDs for each subnet
    /// subnet_id --> peer_id --> overwatch_node_id
    #[pallet::storage]
    pub type PeerIdOverwatchNodeId<T> = StorageDoubleMap<
        _,
        Identity,
        u32,
        Blake2_128Concat,
        PeerId,
        u32,
        ValueQuery,
        DefaultZeroU32,
    >;

    /// Overwatch node peer Ids mapping {subnet ID: PeerId}
    #[pallet::storage]
    pub type OverwatchNodeIndex<T> = StorageMap<
        _,
        Identity,
        u32, // overwatch_node_id
        BTreeMap<u32, PeerId>,
        ValueQuery,
    >;

    #[pallet::storage]
    pub type OverwatchCommits<T: Config> = StorageDoubleMap<
        _,
        Identity,
        u32, // Monotonic Overwatch epoch ID
        Identity,
        u32, // Overwatch ID
        BoundedBTreeMap<u32, T::Hash, T::MaxPhysicalSubnetsUpperBound>,
        ValueQuery,
    >;

    #[pallet::storage]
    pub type OverwatchReveals<T: Config> = StorageDoubleMap<
        _,
        Identity,
        u32, // Monotonic Overwatch epoch ID
        Identity,
        u32, // Overwatch ID
        BoundedBTreeMap<u32, u128, T::MaxPhysicalSubnetsUpperBound>,
        ValueQuery,
    >;

    /// Percentage factor applied to a valid latest-effective raw subnet weight during future
    /// emission allocation. Historical finalized weights remain unchanged.
    #[pallet::storage]
    pub type OverwatchWeightFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultHalfPercentageFactorU128<T>>;

    #[pallet::storage]
    pub type OverwatchStakeWeightFactor<T> =
        StorageValue<_, u128, ValueQuery, DefaultOverwatchStakeWeightFactor>;

    /// Finalized calculated subnet weights from Overwatch nodes.
    /// Monotonic Overwatch epoch ID => Subnet ID => Weight.
    #[pallet::storage]
    pub type OverwatchSubnetWeights<T> = StorageDoubleMap<
        _,
        Identity,
        u32, // Monotonic Overwatch epoch ID
        Identity,
        u32,  // Subnet ID
        u128, // Weight
        OptionQuery,
    >;

    /// Finalized Overwatch node scores.
    #[pallet::storage]
    pub type OverwatchNodeWeights<T> = StorageDoubleMap<
        _,
        Identity,
        u32, // Monotonic Overwatch epoch ID
        Identity,
        u32,  // Node ID
        u128, // Weight
        OptionQuery,
    >;

    /// Opening stakes and accepted reveals retained for the latest effective Overwatch signal.
    /// Approved removal may purge a node without rewriting finalized history.
    #[pallet::storage]
    pub type LatestFinalizedOverwatchSignalInputs<T: Config> =
        StorageValue<_, LatestFinalizedOverwatchSignalInput<T>, OptionQuery>;

    /// Latest-only raw Overwatch signal consumed by future emission allocations.
    #[pallet::storage]
    pub type LatestEffectiveOverwatchSignal<T: Config> =
        StorageValue<_, EffectiveOverwatchSignal<T>, OptionQuery>;

    /// Authoritative monotonic revision for the latest effective Overwatch signal.
    #[pallet::storage]
    pub type LatestOverwatchSignalRevision<T> = StorageValue<_, u64, ValueQuery, DefaultZeroU64>;

    /// This never gets deleted to always allow for removing stake
    #[pallet::storage]
    pub type OverwatchNodeValidatorId<T> = StorageMap<
        _,
        Identity,
        u32, // overwatch_node_id
        u32, // validator_id
        OptionQuery,
    >;

    /// The single active Overwatch node owned by each validator identity.
    ///
    /// Unlike `OverwatchNodeValidatorId`, this ownership index is removed when the Overwatch node
    /// becomes inactive. It is the authoritative one-to-one registration guard and is keyed only
    /// by validator ID; subnet-node identities never participate in Overwatch ownership.
    #[pallet::storage]
    pub type ValidatorOverwatchNodeId<T> = StorageMap<
        _,
        Blake2_128Concat,
        u32, // validator_id
        u32, // active overwatch_node_id
        OptionQuery,
    >;

    #[pallet::storage] // overwatch_node_id --> stake
    pub type OverwatchNodeStakeBalance<T: Config> =
        StorageMap<_, Blake2_128Concat, u32, u128, ValueQuery, DefaultZeroU128>;

    //
    // Overwatch staking
    //

    #[pallet::storage]
    pub type TotalOverwatchNodeStakeBalance<T> = StorageValue<_, u128, ValueQuery>;

    #[pallet::storage]
    pub type OverwatchMinStakeBalance<T> =
        StorageValue<_, u128, ValueQuery, DefaultOverwatchMinStakeBalance<T>>;

    /// The default overwatch node weight submission if submission is absent from
    /// a node.
    #[pallet::storage]
    pub type DefaultOverwatchSubnetWeight<T> =
        StorageValue<_, u128, ValueQuery, DefaultOverwatchSubnetWeightValue>;

    //
    // Swap queue
    //

    /// Why escrowed queued-swap principal was returned instead of credited to destination shares.
    #[derive(
        Encode,
        Decode,
        codec::DecodeWithMemTracking,
        Clone,
        Copy,
        PartialEq,
        Eq,
        Debug,
        TypeInfo,
        MaxEncodedLen,
    )]
    pub enum SwapRefundReason {
        Expired,
        MinimumSharesNotMet,
        DestinationMissing,
        ZeroDestinationShares,
        DestinationCreditOverflow,
        MinimumDepositNotMet,
    }

    /// Internal disposition of one queue item inspected by the bounded executor.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum SwapExecutionOutcome {
        Completed,
        NotReady,
        PermanentFailure,
    }

    /// Delegate pool whose principal was removed to create a queued swap.
    ///
    /// The source determines the cooldown that is snapshotted into the queue item. Keeping this
    /// explicit prevents a swap (including its refund path) from shortening the source pool's
    /// configured withdrawal delay.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum QueuedSwapSource {
        SubnetDelegate,
        ValidatorDelegate,
    }

    /// Terminal settlement details used to emit the corresponding queue event.
    pub(crate) enum CompletedSwapOutcome {
        Credited {
            balance: u128,
            shares: u128,
        },
        Refunded {
            balance: u128,
            reason: SwapRefundReason,
        },
    }

    #[derive(Encode, Decode, codec::DecodeWithMemTracking, Clone, PartialEq, Eq, TypeInfo)]
    /// Swap deadlines are inclusive running-block timestamps, excluding global pauses.
    pub enum QueuedSwapCall<AccountId> {
        // swap_from_subnet_to_subnet
        SwapToSubnetDelegateStake {
            account_id: AccountId,
            to_subnet_id: u32,
            balance: u128,
            min_shares_out: u128,
            execute_before_running_block: u32,
        },
        // swap_from_validator_to_validator
        SwapToValidatorDelegateStake {
            account_id: AccountId,
            to_validator_id: u32,
            balance: u128,
            min_shares_out: u128,
            execute_before_running_block: u32,
        },
    }

    impl<AccountId> core::fmt::Debug for QueuedSwapCall<AccountId> {
        fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self {
                Self::SwapToSubnetDelegateStake {
                    to_subnet_id,
                    balance,
                    min_shares_out,
                    execute_before_running_block,
                    ..
                } => fmt
                    .debug_struct("QueuedSwapCall::SwapToSubnetDelegateStake")
                    .field("account_id", &"<opaque>")
                    .field("to_subnet_id", to_subnet_id)
                    .field("balance", balance)
                    .field("min_shares_out", min_shares_out)
                    .field("execute_before_running_block", execute_before_running_block)
                    .finish(),
                Self::SwapToValidatorDelegateStake {
                    to_validator_id,
                    balance,
                    min_shares_out,
                    execute_before_running_block,
                    ..
                } => fmt
                    .debug_struct("QueuedSwapCall::SwapToValidatorDelegateStake")
                    .field("account_id", &"<opaque>")
                    .field("to_validator_id", to_validator_id)
                    .field("balance", balance)
                    .field("min_shares_out", min_shares_out)
                    .field("execute_before_running_block", execute_before_running_block)
                    .finish(),
            }
        }
    }

    #[derive(Encode, Decode, codec::DecodeWithMemTracking, Clone, PartialEq, Eq, TypeInfo)]
    pub struct QueuedSwapItem<AccountId> {
        pub id: u32,
        pub call: QueuedSwapCall<AccountId>,
        /// Queue entry time on the shared running-block clock, excluding global pauses.
        pub queued_at_running_block: u32,
        /// Snapshotted source-pool cooldown in running blocks (with a one-epoch minimum).
        pub execute_after_blocks: u32,
    }

    impl<AccountId> core::fmt::Debug for QueuedSwapItem<AccountId> {
        fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            fmt.debug_struct("QueuedSwapItem")
                .field("id", &self.id)
                .field("call", &self.call)
                .field("queued_at_running_block", &self.queued_at_running_block)
                .field("execute_after_blocks", &self.execute_after_blocks)
                .finish()
        }
    }

    impl<AccountId> QueuedSwapCall<AccountId> {
        pub fn get_queue_balance(&self) -> u128 {
            match self {
                QueuedSwapCall::SwapToSubnetDelegateStake { balance, .. } => *balance,
                QueuedSwapCall::SwapToValidatorDelegateStake { balance, .. } => *balance,
            }
        }

        pub fn get_queue_account(&self) -> &AccountId {
            match self {
                QueuedSwapCall::SwapToSubnetDelegateStake { account_id, .. } => account_id,
                QueuedSwapCall::SwapToValidatorDelegateStake { account_id, .. } => account_id,
            }
        }

        pub fn get_min_shares_out(&self) -> u128 {
            match self {
                QueuedSwapCall::SwapToSubnetDelegateStake { min_shares_out, .. }
                | QueuedSwapCall::SwapToValidatorDelegateStake { min_shares_out, .. } => {
                    *min_shares_out
                }
            }
        }

        pub fn get_execute_before_running_block(&self) -> u32 {
            match self {
                QueuedSwapCall::SwapToSubnetDelegateStake {
                    execute_before_running_block,
                    ..
                }
                | QueuedSwapCall::SwapToValidatorDelegateStake {
                    execute_before_running_block,
                    ..
                } => *execute_before_running_block,
            }
        }
    }

    /// List of current swaps in order
    #[pallet::storage]
    pub type SwapQueueOrder<T: Config> = StorageValue<_, SwapQueueIds<T>, ValueQuery>;

    /// Number of IDs in `SwapQueueOrder`.
    ///
    /// The hook uses this scalar to reserve the queue's decode and rewrite cost before accessing
    /// the bounded vector itself.
    #[pallet::storage]
    pub type SwapQueueCount<T> = StorageValue<_, u32, ValueQuery, DefaultZeroU32>;

    /// Queue to swap between nodes and subnet delegate staking
    #[pallet::storage]
    pub type SwapCallQueue<T: Config> = StorageMap<
        _,
        Identity,
        u32, // queue_id
        QueuedSwapItem<T::AccountId>,
        OptionQuery,
    >;

    /// Exact non-Overwatch principal escrowed by `SwapCallQueue`.
    #[pallet::storage]
    pub type TotalQueuedSwapPrincipal<T> = StorageValue<_, u128, ValueQuery>;

    /// Default minimum queued swap principal: the economics minimum subnet delegate stake.
    #[pallet::type_value]
    pub fn DefaultMinQueuedSwapBalance<T: Config>() -> u128 {
        T::Economics::get().min_subnet_delegate_stake
    }

    /// Minimum principal one `SwapCallQueue` item must escrow, so that holding queue slots
    /// costs capital that scales with the denial. Root can change it with `System::set_storage`.
    #[pallet::storage]
    pub type MinQueuedSwapBalance<T: Config> =
        StorageValue<_, u128, ValueQuery, DefaultMinQueuedSwapBalance<T>>;

    /// Immediately claimable principal from queued swaps that expired or could not satisfy their
    /// destination constraints. A scalar per account makes settlement independent of the bounded
    /// delegate-stake unbonding ledger.
    #[pallet::storage]
    pub type QueuedSwapRefundBalance<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, u128, ValueQuery>;

    /// Exact aggregate principal held in `QueuedSwapRefundBalance`.
    #[pallet::storage]
    pub type TotalQueuedSwapRefundBalance<T> = StorageValue<_, u128, ValueQuery>;

    /// Tracks queue swap IDs
    #[pallet::storage]
    pub type NextSwapQueueId<T> = StorageValue<_, u32, ValueQuery>;

    /// Maximum number of queued swap executions per block
    #[pallet::storage]
    pub type MaxSwapQueueCallsPerBlock<T> =
        StorageValue<_, u32, ValueQuery, DefaultMaxSwapQueueCallsPerBlock>;

    impl<T: Config> Pallet<T> {
        pub fn ensure_canonical_validator_coldkey(
            coldkey: &T::AccountId,
            validator_id: u32,
        ) -> DispatchResult {
            ensure!(
                ColdkeyValidatorId::<T>::get(coldkey) == Some(validator_id),
                Error::<T>::NotKeyOwner
            );

            ensure!(
                ValidatorColdkey::<T>::get(validator_id).as_ref() == Some(coldkey),
                Error::<T>::NotKeyOwner
            );

            Ok(())
        }

        pub fn get_canonical_validator_id_for_coldkey(
            coldkey: &T::AccountId,
        ) -> Result<u32, DispatchError> {
            let validator_id =
                ColdkeyValidatorId::<T>::get(coldkey).ok_or(Error::<T>::NotKeyOwner)?;
            Self::ensure_canonical_validator_coldkey(coldkey, validator_id)?;
            Ok(validator_id)
        }

        pub fn collect_validator_subnet_nodes(validator_id: u32) -> BTreeSet<(u32, u32)> {
            let mut owned_nodes = BTreeSet::new();

            for (subnet_id, subnet_node_ids) in ValidatorSubnetNodes::<T>::get(validator_id) {
                for subnet_node_id in subnet_node_ids {
                    owned_nodes.insert((subnet_id, subnet_node_id));
                }
            }

            owned_nodes
        }

        pub fn set_default_validator_node_delegate_stake_weight_for_registration(
            validator_id: u32,
            subnet_id: u32,
            subnet_node_id: u32,
            has_existing_nodes: bool,
        ) {
            let default_weight = if has_existing_nodes {
                0
            } else {
                Self::percentage_factor_as_u128()
            };

            ValidatorNodeDelegateStakeWeights::<T>::mutate(validator_id, |weights| {
                weights.insert((subnet_id, subnet_node_id), default_weight);
            });
        }

        fn equal_validator_node_delegate_stake_weights(
            owned_nodes: &BTreeSet<(u32, u32)>,
        ) -> BTreeMap<(u32, u32), u128> {
            let mut weights = BTreeMap::new();
            let node_count = owned_nodes.len() as u128;
            if node_count == 0 {
                return weights;
            }

            let percentage_factor = Self::percentage_factor_as_u128();
            let base_weight = percentage_factor / node_count;
            let remainder = percentage_factor % node_count;

            for (index, node_key) in owned_nodes.iter().copied().enumerate() {
                let mut weight = base_weight;
                if (index as u128) < remainder {
                    weight = weight.saturating_add(1);
                }
                weights.insert(node_key, weight);
            }

            weights
        }

        pub fn normalize_validator_node_delegate_stake_weights(validator_id: u32) {
            let owned_nodes = Self::collect_validator_subnet_nodes(validator_id);
            if owned_nodes.is_empty() {
                ValidatorNodeDelegateStakeWeights::<T>::remove(validator_id);
                return;
            }

            let percentage_factor = Self::percentage_factor_as_u128();
            let stored_weights = ValidatorNodeDelegateStakeWeights::<T>::get(validator_id);
            let mut current_weights = BTreeMap::new();
            let mut total_weight = 0u128;

            for node_key in owned_nodes.iter().copied() {
                let weight = stored_weights
                    .get(&node_key)
                    .copied()
                    .unwrap_or(0)
                    .min(percentage_factor);

                let Some(next_total_weight) = total_weight.checked_add(weight) else {
                    ValidatorNodeDelegateStakeWeights::<T>::insert(
                        validator_id,
                        Self::equal_validator_node_delegate_stake_weights(&owned_nodes),
                    );
                    return;
                };

                total_weight = next_total_weight;
                current_weights.insert(node_key, weight);
            }

            if total_weight == 0 {
                ValidatorNodeDelegateStakeWeights::<T>::insert(
                    validator_id,
                    Self::equal_validator_node_delegate_stake_weights(&owned_nodes),
                );
                return;
            }

            if total_weight == percentage_factor {
                ValidatorNodeDelegateStakeWeights::<T>::insert(validator_id, current_weights);
                return;
            }

            let mut normalized_weights = BTreeMap::new();
            let mut normalized_total = 0u128;

            for node_key in owned_nodes.iter().copied() {
                let weight = current_weights.get(&node_key).copied().unwrap_or(0);
                let normalized_weight = Self::percent_div(weight, total_weight);

                let Some(next_normalized_total) = normalized_total.checked_add(normalized_weight)
                else {
                    ValidatorNodeDelegateStakeWeights::<T>::insert(
                        validator_id,
                        Self::equal_validator_node_delegate_stake_weights(&owned_nodes),
                    );
                    return;
                };

                normalized_total = next_normalized_total;
                normalized_weights.insert(node_key, normalized_weight);
            }

            if normalized_total > percentage_factor {
                ValidatorNodeDelegateStakeWeights::<T>::insert(
                    validator_id,
                    Self::equal_validator_node_delegate_stake_weights(&owned_nodes),
                );
                return;
            }

            let remainder = percentage_factor.saturating_sub(normalized_total);
            if remainder > 0 {
                let node_count = owned_nodes.len() as u128;
                let base_remainder = remainder / node_count;
                let extra_remainder = remainder % node_count;

                for (index, node_key) in owned_nodes.iter().copied().enumerate() {
                    let mut extra_weight = base_remainder;
                    if (index as u128) < extra_remainder {
                        extra_weight = extra_weight.saturating_add(1);
                    }
                    normalized_weights
                        .entry(node_key)
                        .and_modify(|weight| *weight = weight.saturating_add(extra_weight));
                }
            }

            ValidatorNodeDelegateStakeWeights::<T>::insert(validator_id, normalized_weights);
        }

        pub fn remove_validator_node_delegate_stake_weight(
            validator_id: u32,
            subnet_id: u32,
            subnet_node_id: u32,
        ) {
            let mut weights = ValidatorNodeDelegateStakeWeights::<T>::take(validator_id);
            weights.remove(&(subnet_id, subnet_node_id));

            if !weights.is_empty() {
                ValidatorNodeDelegateStakeWeights::<T>::insert(validator_id, weights);
            }

            Self::normalize_validator_node_delegate_stake_weights(validator_id);
        }

        pub fn do_set_validator_node_delegate_stake_weights(
            coldkey: T::AccountId,
            updates: Vec<(u32, u32, u128)>,
        ) -> DispatchResult {
            ensure!(
                updates.len() as u32 <= T::MaxValidatorNodesUpperBound::get(),
                Error::<T>::MaxValidatorNodes
            );
            let validator_id = Self::get_canonical_validator_id_for_coldkey(&coldkey)?;

            let owned_node_count = TotalValidatorNodes::<T>::get(validator_id);
            ensure!(
                updates.len() as u32 == owned_node_count,
                Error::<T>::ValidatorNodeDelegateStakeWeightsLengthMismatch
            );

            let owned_nodes = Self::collect_validator_subnet_nodes(validator_id);
            ensure!(
                owned_nodes.len() as u32 == owned_node_count,
                Error::<T>::ValidatorNodeDelegateStakeWeightsLengthMismatch
            );

            let update_interval = ValidatorNodeDelegateStakeWeightUpdateInterval::<T>::get();
            if update_interval > 0 {
                if let Some(last_update_epoch) =
                    LastValidatorNodeDelegateStakeWeightUpdate::<T>::get(validator_id)
                {
                    let current_epoch = Self::get_current_epoch_as_u32();
                    ensure!(
                        current_epoch >= last_update_epoch.saturating_add(update_interval),
                        Error::<T>::ValidatorNodeDelegateStakeWeightUpdateTooSoon
                    );
                }
            }

            let percentage_factor = Self::percentage_factor_as_u128();
            let mut seen_nodes = BTreeSet::new();
            let mut weights = BTreeMap::new();
            let mut total_weight = 0u128;

            for (subnet_id, subnet_node_id, weight) in updates {
                ensure!(weight <= percentage_factor, Error::<T>::InvalidPercent);
                ensure!(
                    owned_nodes.contains(&(subnet_id, subnet_node_id)),
                    Error::<T>::NotKeyOwner
                );
                ensure!(
                    seen_nodes.insert((subnet_id, subnet_node_id)),
                    Error::<T>::DuplicateValidatorNodeDelegateStakeWeight
                );

                total_weight = total_weight
                    .checked_add(weight)
                    .ok_or(Error::<T>::InvalidValidatorNodeDelegateStakeWeightTotal)?;
                weights.insert((subnet_id, subnet_node_id), weight);
            }

            ensure!(
                seen_nodes.len() == owned_nodes.len(),
                Error::<T>::ValidatorNodeDelegateStakeWeightsLengthMismatch
            );
            ensure!(
                total_weight == percentage_factor,
                Error::<T>::InvalidValidatorNodeDelegateStakeWeightTotal
            );

            ValidatorNodeDelegateStakeWeights::<T>::insert(validator_id, weights);
            LastValidatorNodeDelegateStakeWeightUpdate::<T>::insert(
                validator_id,
                Self::get_current_epoch_as_u32(),
            );

            Self::deposit_event(Event::SetValidatorNodeDelegateStakeWeights {
                validator_id,
                total_weight,
            });

            Ok(())
        }

        pub fn ensure_canonical_validator_hotkey(
            validator_id: u32,
            coldkey: &T::AccountId,
            hotkey: &T::AccountId,
        ) -> DispatchResult {
            Self::ensure_canonical_validator_coldkey(coldkey, validator_id)?;

            ensure!(
                ValidatorIdHotkey::<T>::get(validator_id).as_ref() == Some(hotkey),
                Error::<T>::NotKeyOwner
            );
            ensure!(
                ValidatorColdkeyHotkey::<T>::get(coldkey).as_ref() == Some(hotkey),
                Error::<T>::NotKeyOwner
            );
            ensure!(
                ValidatorsData::<T>::contains_key(validator_id),
                Error::<T>::InvalidValidatorId
            );
            ensure!(
                ValidatorsData::<T>::get(validator_id).hotkey == *hotkey,
                Error::<T>::NotKeyOwner
            );
            ensure!(
                HotkeyValidatorId::<T>::get(hotkey) == Some(validator_id),
                Error::<T>::NotKeyOwner
            );

            Ok(())
        }

        pub fn get_canonical_validator_hotkey(
            validator_id: u32,
            coldkey: &T::AccountId,
        ) -> Result<T::AccountId, DispatchError> {
            Self::ensure_canonical_validator_coldkey(coldkey, validator_id)?;
            let hotkey = ValidatorIdHotkey::<T>::try_get(validator_id)
                .map_err(|_| Error::<T>::InvalidValidatorId)?;
            Self::ensure_canonical_validator_hotkey(validator_id, coldkey, &hotkey)?;
            Ok(hotkey)
        }
    }

    /// The pallet's dispatchable functions ([`Call`]s).
    ///
    /// Dispatchable functions allows users to interact with the pallet and invoke state changes.
    /// These functions materialize as "extrinsics", which are often compared to transactions.
    /// They must always return a `DispatchResult` and be annotated with a weight and call index.
    ///
    /// The [`call_index`] macro is used to explicitly
    /// define an index for calls in the [`Call`] enum. This is useful for pallets that may
    /// introduce new dispatchables over time. Without an explicit index, changing a dispatchable's
    /// order would also change its encoded call identifier.
    ///
    /// The [`weight`] macro is used to assign a weight to each call.
    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Create a validator identity, burning `Economics::validator_registration_burn`
        /// from the signing coldkey in addition to the transaction fee.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::register_validator())]
        pub fn register_validator(
            origin: OriginFor<T>,
            hotkey: T::AccountId,
            delegate_reward_rate: u128,
            delegate_account: Option<DelegateAccount<T::AccountId>>,
            identity: Option<IdentityData<T>>,
        ) -> DispatchResult {
            Self::is_paused()?;

            Self::do_register_validator(
                origin,
                hotkey,
                delegate_reward_rate,
                delegate_account,
                identity,
            )
        }

        #[pallet::call_index(1)]
        #[pallet::weight(T::WeightInfo::update_validator_coldkey())]
        #[frame_support::transactional]
        pub fn update_validator_coldkey(
            origin: OriginFor<T>,
            validator_id: u32,
            new_coldkey: T::AccountId,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::ensure_canonical_validator_coldkey(&coldkey, validator_id)?;

            ensure!(new_coldkey != coldkey, Error::<T>::NotKeyOwner);

            let current_hotkey = ValidatorIdHotkey::<T>::try_get(validator_id)
                .map_err(|_| Error::<T>::InvalidValidatorId)?;

            ensure!(
                new_coldkey != current_hotkey,
                Error::<T>::ColdkeyMatchesHotkey
            );

            ensure!(
                !ColdkeyValidatorId::<T>::contains_key(&new_coldkey),
                Error::<T>::NotKeyOwner
            );
            ensure!(
                !ValidatorColdkeyHotkey::<T>::contains_key(&new_coldkey),
                Error::<T>::NotKeyOwner
            );
            ensure!(
                !HotkeyValidatorId::<T>::contains_key(&new_coldkey),
                Error::<T>::NotKeyOwner
            );

            ColdkeyValidatorId::<T>::remove(&coldkey);
            ValidatorColdkeyHotkey::<T>::remove(&coldkey);
            ColdkeyValidatorId::<T>::insert(new_coldkey.clone(), validator_id);
            ValidatorColdkey::<T>::insert(validator_id, new_coldkey.clone());
            ValidatorColdkeyHotkey::<T>::insert(&new_coldkey, current_hotkey);

            Self::deposit_event(Event::UpdateColdkey {
                validator_id,
                coldkey,
                new_coldkey,
            });

            Ok(())
        }

        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::update_validator_hotkey())]
        #[frame_support::transactional]
        pub fn update_validator_hotkey(
            origin: OriginFor<T>,
            validator_id: u32,
            new_hotkey: T::AccountId,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let current_hotkey = Self::get_canonical_validator_hotkey(validator_id, &coldkey)?;

            ensure!(new_hotkey != coldkey, Error::<T>::ColdkeyMatchesHotkey);

            if new_hotkey == current_hotkey {
                return Ok(());
            }

            ensure!(
                !ColdkeyValidatorId::<T>::contains_key(&new_hotkey),
                Error::<T>::HotkeyHasOwner
            );
            ensure!(
                !ValidatorColdkeyHotkey::<T>::contains_key(&new_hotkey),
                Error::<T>::HotkeyHasOwner
            );
            ensure!(
                !HotkeyValidatorId::<T>::contains_key(&new_hotkey),
                Error::<T>::HotkeyHasOwner
            );

            HotkeyValidatorId::<T>::remove(&current_hotkey);
            ValidatorIdHotkey::<T>::insert(validator_id, new_hotkey.clone());
            ValidatorColdkeyHotkey::<T>::insert(coldkey.clone(), new_hotkey.clone());
            ValidatorsData::<T>::try_mutate_exists(
                validator_id,
                |maybe_params| -> DispatchResult {
                    let params = maybe_params
                        .as_mut()
                        .ok_or(Error::<T>::InvalidValidatorId)?;
                    params.hotkey = new_hotkey.clone();
                    Ok(())
                },
            )?;
            HotkeyValidatorId::<T>::insert(&new_hotkey, validator_id);

            Self::deposit_event(Event::UpdateHotkey {
                validator_id,
                hotkey: current_hotkey,
                new_hotkey,
            });

            Ok(())
        }

        #[pallet::call_index(3)]
        #[pallet::weight(T::WeightInfo::update_validator_delegate_reward_rate())]
        pub fn update_validator_delegate_reward_rate(
            origin: OriginFor<T>,
            validator_id: u32,
            new_delegate_reward_rate: u128,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::ensure_canonical_validator_coldkey(&coldkey, validator_id)?;

            Self::do_update_validator_delegate_reward_rate(validator_id, new_delegate_reward_rate)
        }

        #[pallet::call_index(4)]
        #[pallet::weight(T::WeightInfo::update_validator_delegate_account())]
        pub fn update_validator_delegate_account(
            origin: OriginFor<T>,
            validator_id: u32,
            delegate_account_id: Option<T::AccountId>,
            delegate_rate: Option<u128>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::ensure_canonical_validator_coldkey(&coldkey, validator_id)?;

            Self::do_update_validator_delegate_account(
                validator_id,
                coldkey,
                delegate_account_id,
                delegate_rate,
            )
        }

        #[pallet::call_index(5)]
        #[pallet::weight(
            T::WeightInfo::update_validator_identity()
                .max(T::WeightInfo::update_validator_identity_create())
                .max(T::WeightInfo::update_validator_identity_clear())
        )]
        pub fn update_validator_identity(
            origin: OriginFor<T>,
            validator_id: u32,
            identity: Option<IdentityData<T>>,
        ) -> DispatchResult {
            Self::is_paused()?;

            Self::do_update_validator_identity(origin, validator_id, identity)
        }

        /// Register a new subnet.
        ///
        /// # Arguments
        ///
        /// * `subnet_data` - Registration data including the required consensus mechanism.
        ///
        #[pallet::call_index(6)]
        #[pallet::weight(T::WeightInfo::register_subnet()
            .saturating_add(T::DbWeight::get().reads(2))
            .saturating_add(Weight::from_parts(0, 2 * 4_096)))]
        pub fn register_subnet(
            origin: OriginFor<T>,
            max_cost: u128,
            subnet_data: RegistrationSubnetData<T>,
        ) -> DispatchResult {
            let owner: T::AccountId = ensure_signed(origin)?;

            Self::is_paused()?;

            Self::do_register_subnet(owner, max_cost, subnet_data)
        }

        /// Try activation a registered subnet.
        ///
        /// # Requirements
        ///
        /// * Can be either the coldkey or hotkey of the owner
        /// - The owner is responsible for activating to ensure all subnet functionalities are a-go
        ///
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID assigned on registration.
        /// * `subnet_node_id` - Subnet node ID of activator.
        ///
        #[pallet::call_index(7)]
        #[pallet::weight(
            T::WeightInfo::activate_subnet()
                .saturating_add(Pallet::<T>::matrix_configuration_cleanup_weight())
                // Bound the distinct-identity readiness scan by the full election envelope.
                .saturating_add(Pallet::<T>::attestation_election_weight(T::MaxSubnetNodesUpperBound::get()))
                .saturating_add(Pallet::<T>::subnet_residual_metadata_cleanup_weight(*subnet_id))
                .saturating_add(
                Pallet::<T>::pending_node_removal_marker_clear_weight()
            )
        )]
        pub fn activate_subnet(origin: OriginFor<T>, subnet_id: u32) -> DispatchResultWithPostInfo {
            let coldkey: T::AccountId = ensure_signed(origin)?;

            Self::is_paused()?;

            ensure!(
                Self::is_subnet_owner(&coldkey, subnet_id).unwrap_or(false),
                Error::<T>::NotSubnetOwner
            );

            Self::do_activate_subnet(subnet_id)
        }

        #[pallet::call_index(10)]
        #[pallet::weight(
            T::WeightInfo::owner_deactivate_subnet()
                .saturating_add(Pallet::<T>::matrix_configuration_cleanup_weight())
                .saturating_add(Pallet::<T>::subnet_residual_metadata_cleanup_weight(*subnet_id))
                .saturating_add(
                T::WeightInfo::do_remove_registered_subnet_initial_validator_cleanup()
            ).saturating_add(Pallet::<T>::pending_node_removal_marker_clear_weight())
        )]
        pub fn owner_deactivate_subnet(origin: OriginFor<T>, subnet_id: u32) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_deactivate_subnet(origin, subnet_id)
        }

        #[pallet::call_index(11)]
        #[pallet::weight(T::WeightInfo::owner_update_name())]
        pub fn owner_update_name(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: Vec<u8>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_name(origin, subnet_id, value)
        }

        #[pallet::call_index(12)]
        #[pallet::weight(T::WeightInfo::owner_update_repo())]
        pub fn owner_update_repo(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: Vec<u8>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_repo(origin, subnet_id, value)
        }

        #[pallet::call_index(13)]
        #[pallet::weight(T::WeightInfo::owner_update_description())]
        pub fn owner_update_description(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: Vec<u8>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_description(origin, subnet_id, value)
        }

        #[pallet::call_index(14)]
        #[pallet::weight(T::WeightInfo::owner_update_misc())]
        pub fn owner_update_misc(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: Vec<u8>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_misc(origin, subnet_id, value)
        }

        #[pallet::call_index(15)]
        #[pallet::weight(T::WeightInfo::owner_update_churn_limit())]
        pub fn owner_update_churn_limit(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_churn_limit(origin, subnet_id, value)
        }

        #[pallet::call_index(16)]
        #[pallet::weight(T::WeightInfo::owner_update_churn_limit_multiplier())]
        pub fn owner_update_churn_limit_multiplier(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_churn_limit_multiplier(origin, subnet_id, value)
        }

        #[pallet::call_index(17)]
        #[pallet::weight(T::WeightInfo::owner_update_registration_queue_epochs())]
        pub fn owner_update_registration_queue_epochs(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_registration_queue_epochs(origin, subnet_id, value)
        }

        #[pallet::call_index(19)]
        #[pallet::weight(T::WeightInfo::owner_update_probation_rounds()
            .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight()))]
        pub fn owner_update_probation_rounds(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_probation_rounds(origin, subnet_id, value)
        }

        #[pallet::call_index(27)]
        #[pallet::weight(
            T::WeightInfo::owner_update_subnet_node_min_weight_decrease_reputation_threshold()
                .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight())
        )]
        pub fn owner_update_subnet_node_min_weight_decrease_reputation_threshold(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_subnet_node_min_weight_decrease_reputation_threshold(
                origin, subnet_id, value,
            )
        }

        #[pallet::call_index(28)]
        #[pallet::weight(T::WeightInfo::owner_update_min_subnet_node_reputation()
            .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight()))]
        pub fn owner_update_min_subnet_node_reputation(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_min_subnet_node_reputation(origin, subnet_id, value)
        }

        #[pallet::call_index(29)]
        #[pallet::weight(T::WeightInfo::owner_add_or_update_initial_validators())]
        pub fn owner_add_or_update_initial_validators(
            origin: OriginFor<T>,
            subnet_id: u32,
            validators: BTreeMap<u32, u32>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_add_or_update_initial_validators(origin, subnet_id, validators)
        }

        #[pallet::call_index(30)]
        #[pallet::weight(T::WeightInfo::owner_remove_initial_validators())]
        pub fn owner_remove_initial_validators(
            origin: OriginFor<T>,
            subnet_id: u32,
            validators: BTreeSet<u32>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_remove_initial_validators(origin, subnet_id, validators)
        }

        #[pallet::call_index(33)]
        #[pallet::weight(T::WeightInfo::owner_update_min_max_stake())]
        pub fn owner_update_min_max_stake(
            origin: OriginFor<T>,
            subnet_id: u32,
            min: u128,
            max: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_min_max_stake(origin, subnet_id, min, max)
        }

        #[pallet::call_index(34)]
        #[pallet::weight(T::WeightInfo::owner_update_delegate_stake_percentage()
            .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight()))]
        pub fn owner_update_delegate_stake_percentage(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_delegate_stake_percentage(origin, subnet_id, value)
        }

        #[pallet::call_index(35)]
        #[pallet::weight(T::WeightInfo::owner_update_max_registered_nodes())]
        pub fn owner_update_max_registered_nodes(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_max_registered_nodes(origin, subnet_id, value)
        }

        /// Swap subnet owner
        ///
        /// - First step in a 2 step owner transfer, see `accept_subnet_ownership` for 2nd step
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID.
        /// * `new_owner` - Account of new owner.
        ///
        /// # Requirements
        ///
        /// * Must be owner
        ///
        #[pallet::call_index(36)]
        #[pallet::weight(T::WeightInfo::transfer_subnet_ownership())]
        pub fn transfer_subnet_ownership(
            origin: OriginFor<T>,
            subnet_id: u32,
            new_owner: T::AccountId,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_transfer_subnet_ownership(origin, subnet_id, new_owner)
        }

        /// Accept subnet owner transfer
        ///
        /// - Step 2 in subnet owner transfer, see `transfer_subnet_ownership` for step 1.
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID.
        ///
        /// # Requirements
        ///
        /// * Must be pending owner
        ///
        #[pallet::call_index(37)]
        #[pallet::weight(T::WeightInfo::accept_subnet_ownership())]
        pub fn accept_subnet_ownership(origin: OriginFor<T>, subnet_id: u32) -> DispatchResult {
            Self::is_paused()?;
            Self::do_accept_subnet_ownership(origin, subnet_id)
        }

        /// Cancel a pending subnet owner transfer.
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID.
        ///
        /// # Requirements
        ///
        /// * Must be current owner
        /// * Pending owner must exist
        ///
        #[pallet::call_index(178)]
        #[pallet::weight(T::WeightInfo::cancel_subnet_ownership_transfer())]
        pub fn cancel_subnet_ownership_transfer(
            origin: OriginFor<T>,
            subnet_id: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_cancel_subnet_ownership_transfer(origin, subnet_id)
        }

        #[pallet::call_index(38)]
        #[pallet::weight(T::WeightInfo::owner_add_bootnode_access())]
        pub fn owner_add_bootnode_access(
            origin: OriginFor<T>,
            subnet_id: u32,
            new_account: T::AccountId,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_add_bootnode_access(origin, subnet_id, new_account)
        }

        #[pallet::call_index(39)]
        #[pallet::weight(T::WeightInfo::owner_remove_bootnode_access())]
        pub fn owner_remove_bootnode_access(
            origin: OriginFor<T>,
            subnet_id: u32,
            remove_account: T::AccountId,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_remove_bootnode_access(origin, subnet_id, remove_account)
        }

        #[pallet::call_index(40)]
        #[pallet::weight(T::WeightInfo::owner_update_target_node_registrations_per_epoch())]
        pub fn owner_update_target_node_registrations_per_epoch(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_target_node_registrations_per_epoch(origin, subnet_id, value)
        }

        #[pallet::call_index(41)]
        #[pallet::weight(T::WeightInfo::owner_update_node_burn_rate_alpha())]
        pub fn owner_update_node_burn_rate_alpha(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_node_burn_rate_alpha(origin, subnet_id, value)
        }

        #[pallet::call_index(42)]
        #[pallet::weight(T::WeightInfo::owner_update_queue_immunity_epochs())]
        pub fn owner_update_queue_immunity_epochs(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_queue_immunity_epochs(origin, subnet_id, value)
        }

        #[pallet::call_index(43)]
        #[pallet::weight(T::WeightInfo::update_bootnodes())]
        pub fn update_bootnodes(
            origin: OriginFor<T>,
            subnet_id: u32,
            add: BTreeMap<PeerId, NetworkBytes<T>>,
            remove: BTreeSet<PeerId>,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_update_bootnodes(origin, subnet_id, add, remove)
        }

        // ===========================================
        // Subnet node
        // ===========================================

        #[pallet::call_index(44)]
        #[pallet::weight(
            T::WeightInfo::register_subnet_node()
                .saturating_add(Pallet::<T>::admission_capacity_read_weight())
                .max(T::WeightInfo::register_subnet_node_immediate())
                .saturating_add(T::WeightInfo::clean_validator_subnet_nodes())
                .saturating_add(Pallet::<T>::matrix_registration_replacement_weight(*subnet_id))
        )]
        pub fn register_subnet_node(
            origin: OriginFor<T>,
            validator_id: u32,
            subnet_id: u32,
            hotkey: Option<T::AccountId>,
            peer_info: Option<PeerInfo<T>>,
            bootnode_peer_info: Option<PeerInfo<T>>,
            client_peer_info: Option<PeerInfo<T>>,
            stake_to_be_added: u128,
            unique: Option<NetworkBytes<T>>,
            non_unique: Option<NetworkBytes<T>>,
            max_burn_amount: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_register_subnet_node(
                origin,
                validator_id,
                subnet_id,
                hotkey,
                peer_info,
                bootnode_peer_info,
                client_peer_info,
                stake_to_be_added,
                unique,
                non_unique,
                max_burn_amount,
            )
        }

        /// Update a subnet node hotkey.
        ///
        /// # Requirements
        ///
        /// * The owning validator's coldkey must sign.
        /// * The node must still be admitted or queued. Retained stake ownership alone is
        ///   insufficient. A pending removal is finalized without setting a hotkey.
        ///
        /// # Note
        ///
        /// This only updates node related storage elements and not user elements like node/delegating staking keys
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - The node's subnet.
        /// * `subnet_node_id` - The admitted or queued node to update.
        /// * `new_hotkey` - Override hotkey, or `None` to use the validator's hotkey.
        ///
        /// Make an update to a validator subnet node's hotkey
        /// By updating this hotkey, this will supersede all hotkey based logic
        /// - Proposing attestation
        /// - Attesting
        /// When a subnet node has a hotkey, the validator hotkey cannot be used
        /// as the hotkey for the subnet node.
        ///
        /// This is an extra security feature to allow for unique hotkeys for each subnet
        #[pallet::call_index(45)]
        #[pallet::weight(
            T::WeightInfo::update_node_hotkey().saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn update_node_hotkey(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            new_hotkey: Option<T::AccountId>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let node_coldkey = Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;

            ensure!(coldkey == node_coldkey, Error::<T>::InvalidValidator);

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                return Ok(());
            }

            // Ownership survives removal for stake withdrawals. Hotkey updates require live
            // membership; residual overrides are frozen and accounted for by the cleanup queue.
            ensure!(
                SubnetNodesData::<T>::contains_key(subnet_id, subnet_node_id)
                    || QueuedSubnetNodesData::<T>::contains_key(subnet_id, subnet_node_id),
                Error::<T>::InvalidSubnetNodeId
            );

            if let Some(new_hotkey) = &new_hotkey {
                SubnetNodeIdHotkey::<T>::insert(subnet_id, subnet_node_id, new_hotkey);
            } else {
                SubnetNodeIdHotkey::<T>::remove(subnet_id, subnet_node_id);
            }

            Self::deposit_event(Event::NodeHotkeyUpdated {
                subnet_id,
                subnet_node_id,
                hotkey: new_hotkey,
            });

            Ok(())
        }

        #[pallet::call_index(46)]
        #[pallet::weight(
            T::WeightInfo::update_node_peer_info()
                .max(T::WeightInfo::update_node_peer_info_create())
                .max(T::WeightInfo::update_node_peer_info_clear())
                .max(T::WeightInfo::update_node_peer_info_queued())
                .max(T::WeightInfo::update_node_peer_info_queued_create())
                .max(T::WeightInfo::update_node_peer_info_queued_clear()).saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn update_node_peer_info(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            new_peer_info: Option<PeerInfo<T>>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let node_coldkey = Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;

            ensure!(node_coldkey == coldkey, Error::<T>::NotKeyOwner);

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                return Ok(());
            }

            Self::do_update_node_peer_info(subnet_id, subnet_node_id, new_peer_info)
        }

        #[pallet::call_index(47)]
        #[pallet::weight(
            T::WeightInfo::update_node_bootnode_peer_info()
                .max(T::WeightInfo::update_node_bootnode_peer_info_create())
                .max(T::WeightInfo::update_node_bootnode_peer_info_clear())
                .max(T::WeightInfo::update_node_bootnode_peer_info_queued())
                .max(T::WeightInfo::update_node_bootnode_peer_info_queued_create())
                .max(T::WeightInfo::update_node_bootnode_peer_info_queued_clear()).saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn update_node_bootnode_peer_info(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            new_peer_info: Option<PeerInfo<T>>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let node_coldkey = Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;

            ensure!(node_coldkey == coldkey, Error::<T>::NotKeyOwner);

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                return Ok(());
            }

            Self::do_update_node_bootnode_peer_info(subnet_id, subnet_node_id, new_peer_info)
        }

        #[pallet::call_index(48)]
        #[pallet::weight(
            T::WeightInfo::update_node_client_peer_info()
                .max(T::WeightInfo::update_node_client_peer_info_create())
                .max(T::WeightInfo::update_node_client_peer_info_clear())
                .max(T::WeightInfo::update_node_client_peer_info_queued())
                .max(T::WeightInfo::update_node_client_peer_info_queued_create())
                .max(T::WeightInfo::update_node_client_peer_info_queued_clear()).saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn update_node_client_peer_info(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            new_peer_info: Option<PeerInfo<T>>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let node_coldkey = Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;

            ensure!(node_coldkey == coldkey, Error::<T>::NotKeyOwner);

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                return Ok(());
            }

            Self::do_update_node_client_peer_info(subnet_id, subnet_node_id, new_peer_info)
        }

        #[pallet::call_index(49)]
        #[pallet::weight(
            T::WeightInfo::update_node_unique()
                .max(T::WeightInfo::update_node_unique_create())
                .max(T::WeightInfo::update_node_unique_clear())
                .max(T::WeightInfo::update_node_unique_queued())
                .max(T::WeightInfo::update_node_unique_queued_create())
                .max(T::WeightInfo::update_node_unique_queued_clear()).saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn update_node_unique(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            unique: Option<NetworkBytes<T>>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let node_coldkey = Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;

            ensure!(node_coldkey == coldkey, Error::<T>::NotKeyOwner);

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                return Ok(());
            }

            Self::do_update_node_unique(subnet_id, subnet_node_id, unique)
        }

        #[pallet::call_index(50)]
        #[pallet::weight(
            T::WeightInfo::update_node_non_unique()
                .max(T::WeightInfo::update_node_non_unique_create())
                .max(T::WeightInfo::update_node_non_unique_clear())
                .max(T::WeightInfo::update_node_non_unique_queued())
                .max(T::WeightInfo::update_node_non_unique_queued_create())
                .max(T::WeightInfo::update_node_non_unique_queued_clear()).saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn update_node_non_unique(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            non_unique: Option<NetworkBytes<T>>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let node_coldkey = Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;

            ensure!(node_coldkey == coldkey, Error::<T>::NotKeyOwner);

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                return Ok(());
            }

            Self::do_update_node_non_unique(subnet_id, subnet_node_id, non_unique)
        }

        /// Self-remove a subnet node
        /// Only the owner of the subnet node can call this function via its validator coldkey
        #[pallet::call_index(51)]
        #[pallet::weight(
            T::WeightInfo::remove_subnet_node().saturating_add(
                Pallet::<T>::remove_subnet_node_branch_weight(*subnet_id, *subnet_node_id)
            ).saturating_add(T::WeightInfo::clean_validator_subnet_nodes())
                .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight())
                .saturating_add(Pallet::<T>::pending_node_removal_marker_clear_weight())
                .saturating_add(
                    Pallet::<T>::pending_node_cleanup_dispatch_weight(
                        *subnet_id,
                        *subnet_node_id,
                    )
                )
        )]
        pub fn remove_subnet_node(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let validator_id = Self::get_canonical_validator_id_for_coldkey(&coldkey)?;

            // Ensure caller is a validator
            ensure!(
                SubnetNodeValidatorId::<T>::get(subnet_id, subnet_node_id) == Some(validator_id),
                Error::<T>::NotKeyOwner
            );

            if Self::finalize_pending_subnet_node_removal(subnet_id, subnet_node_id)? {
                Self::clean_validator_subnet_nodes(validator_id);
                return Ok(());
            }

            if Self::subnet_exists(subnet_id) {
                // Elected validators cannot leave a live subnet mid-round. A removed subnet has
                // no live consensus role, so its retained ownership index can be cleaned below.
                let subnet_epoch = Self::get_current_subnet_epoch_as_u32(subnet_id);
                let is_chosen_validator: bool =
                    Self::is_chosen_validator(subnet_id, subnet_node_id, subnet_epoch);
                ensure!(
                    !is_chosen_validator,
                    Error::<T>::ElectedValidatorCannotRemove
                );
            }

            // Whole-subnet removal leaves this validator's forward indexes intact. Repair only
            // this owner's bounded state when they next remove one of their own nodes.
            Self::clean_validator_subnet_nodes(validator_id);
            Self::do_remove_subnet_node(subnet_id, subnet_node_id)
        }

        // ==============================================
        // Staking
        // ==============================================

        // ==============================================
        // Subnet Node Staking
        // ==============================================

        #[pallet::call_index(52)]
        #[pallet::weight(
            T::WeightInfo::add_node_stake().saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn add_node_stake(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            stake_to_be_added: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            // Keep the ordinary staking path's existing single ownership lookup. Only perform
            // the wrapper-level authentication when logical quarantine requires cleanup.
            if Self::has_pending_subnet_node_removal(subnet_id, subnet_node_id) {
                let coldkey = ensure_signed(origin.clone())?;
                let node_coldkey =
                    Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;
                ensure!(coldkey == node_coldkey, Error::<T>::NotKeyOwner);

                Self::perform_remove_subnet_node(subnet_id, subnet_node_id)?;
                return Ok(());
            }

            Self::do_add_node_stake(origin.clone(), subnet_id, subnet_node_id, stake_to_be_added)
        }

        #[pallet::call_index(53)]
        #[pallet::weight(
            T::WeightInfo::remove_node_stake()
                .saturating_add(T::WeightInfo::pending_node_slash_lock_read())
                .saturating_add(
                Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
            )
        )]
        pub fn remove_node_stake(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            stake_to_be_removed: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            // A pending call authenticates before cleanup and intentionally leaves the retained
            // stake untouched. A later call follows the ordinary withdrawal path.
            if Self::has_pending_subnet_node_removal(subnet_id, subnet_node_id) {
                let coldkey: T::AccountId = ensure_signed(origin.clone())?;
                let node_coldkey =
                    Self::get_subnet_node_associated_coldkey(subnet_id, subnet_node_id)?;
                ensure!(coldkey == node_coldkey, Error::<T>::NotKeyOwner);

                Self::perform_remove_subnet_node(subnet_id, subnet_node_id)?;
                return Ok(());
            }

            Self::do_remove_node_stake(
                origin.clone(),
                subnet_id,
                subnet_node_id,
                stake_to_be_removed,
            )
        }

        // ==============================================
        // Subnet Delegate Staking
        // ==============================================

        /// Increase subnet delegate stake
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID.
        /// * `stake_to_be_added` - Amount of add to delegate stake
        /// * `min_shares_out` - Minimum user-owned shares that must be minted.
        ///
        /// # Requirements
        ///
        /// * Subnet must exist
        ///
        #[pallet::call_index(54)]
        #[pallet::weight(T::WeightInfo::add_subnet_delegate_stake())]
        pub fn add_subnet_delegate_stake(
            origin: OriginFor<T>,
            subnet_id: u32,
            stake_to_be_added: u128,
            min_shares_out: u128,
        ) -> DispatchResult {
            ensure_signed(origin.clone())?;

            Self::is_paused()?;

            // --- Ensure subnet exists
            ensure!(
                SubnetsData::<T>::contains_key(subnet_id),
                Error::<T>::InvalidSubnetId
            );

            Self::do_add_subnet_delegate_stake(origin, subnet_id, stake_to_be_added, min_shares_out)
        }

        /// Swap subnet delegate stake
        ///
        /// * Swaps delegate stake from one subnet to another subnet in one call
        ///
        /// # Arguments
        ///
        /// * `from_subnet_id` - from subnet ID.
        /// * `to_subnet_id` - To subnet ID
        /// * `delegate_stake_shares_to_swap` - Shares of `from_subnet_id` to swap to `to_subnet_id`
        /// * `min_balance_out` - Minimum source principal the redeemed shares must produce.
        /// * `min_shares_out` - Minimum destination shares that must be minted.
        /// * `execute_before_running_block` - Inclusive deadline on the shared running-block clock.
        ///
        /// # Requirements
        ///
        /// * `to_subnet_id` subnet must exist
        ///
        #[pallet::call_index(55)]
        #[pallet::weight(T::WeightInfo::swap_from_subnet_to_subnet())]
        pub fn swap_from_subnet_to_subnet(
            origin: OriginFor<T>,
            from_subnet_id: u32,
            to_subnet_id: u32,
            delegate_stake_shares_to_swap: u128,
            min_balance_out: u128,
            min_shares_out: u128,
            execute_before_running_block: u32,
        ) -> DispatchResult {
            Self::is_paused()?;

            // --- Ensure ``to`` subnet exists
            ensure!(
                SubnetsData::<T>::contains_key(to_subnet_id),
                Error::<T>::InvalidSubnetId
            );

            // Handles ``ensure_signed``
            Self::do_swap_from_subnet_to_subnet(
                origin,
                from_subnet_id,
                to_subnet_id,
                delegate_stake_shares_to_swap,
                min_balance_out,
                min_shares_out,
                execute_before_running_block,
            )
        }

        /// Transfer delegate stake balance (via shares) to a new account
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID staked to
        /// * `to_account_id` - Account ID to transfer shares to
        /// * `delegate_stake_shares_to_transfer` - Shares to transfer
        ///
        /// # Requirements
        ///
        /// * `to_subnet_id` subnet must exist
        ///
        #[pallet::call_index(56)]
        #[pallet::weight(T::WeightInfo::transfer_delegate_stake())]
        pub fn transfer_delegate_stake(
            origin: OriginFor<T>,
            subnet_id: u32,
            to_account_id: T::AccountId,
            delegate_stake_shares_to_transfer: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            // Handles ``ensure_signed``
            Self::do_transfer_delegate_stake(
                origin,
                subnet_id,
                to_account_id,
                delegate_stake_shares_to_transfer,
            )
        }

        /// Remove subnet delegate stake balance and add to unstaking ledger.
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID.
        /// * `shares_to_be_removed` - Shares to remove
        /// * `min_balance_out` - Minimum principal that must enter the unbonding ledger.
        ///
        /// # Requirements
        ///
        /// * Must have balance
        ///
        #[pallet::call_index(57)]
        #[pallet::weight(T::WeightInfo::remove_delegate_stake())]
        pub fn remove_delegate_stake(
            origin: OriginFor<T>,
            subnet_id: u32,
            shares_to_be_removed: u128,
            min_balance_out: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            Self::do_remove_delegate_stake(origin, subnet_id, shares_to_be_removed, min_balance_out)
        }

        // ==============================================
        // Validator Delegate Staking
        // ==============================================

        #[pallet::call_index(59)]
        #[pallet::weight(T::WeightInfo::add_validator_delegate_stake())]
        pub fn add_validator_delegate_stake(
            origin: OriginFor<T>,
            validator_id: u32,
            delegate_stake_to_be_added: u128,
            min_shares_out: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            ensure!(
                ValidatorsData::<T>::contains_key(validator_id),
                Error::<T>::InvalidValidatorId
            );

            Self::do_add_validator_delegate_stake(
                origin,
                validator_id,
                delegate_stake_to_be_added,
                min_shares_out,
            )
        }

        #[pallet::call_index(60)]
        #[pallet::weight(T::WeightInfo::transfer_validator_delegate_stake())]
        pub fn transfer_validator_delegate_stake(
            origin: OriginFor<T>,
            validator_id: u32,
            to_account_id: T::AccountId,
            validator_delegate_stake_shares_to_transfer: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            Self::do_transfer_validator_delegate_stake(
                origin,
                validator_id,
                to_account_id,
                validator_delegate_stake_shares_to_transfer,
            )
        }

        #[pallet::call_index(61)]
        #[pallet::weight(T::WeightInfo::remove_validator_delegate_stake())]
        pub fn remove_validator_delegate_stake(
            origin: OriginFor<T>,
            validator_id: u32,
            validator_delegate_stake_shares_to_be_removed: u128,
            min_balance_out: u128,
        ) -> DispatchResult {
            Self::is_paused()?;

            Self::do_remove_validator_delegate_stake(
                origin,
                validator_id,
                validator_delegate_stake_shares_to_be_removed,
                min_balance_out,
            )
        }

        #[pallet::call_index(62)]
        #[pallet::weight(T::WeightInfo::swap_from_validator_to_validator())]
        pub fn swap_from_validator_to_validator(
            origin: OriginFor<T>,
            from_validator_id: u32,
            to_validator_id: u32,
            stake_to_be_removed: u128,
            min_balance_out: u128,
            min_shares_out: u128,
            execute_before_running_block: u32,
        ) -> DispatchResult {
            Self::is_paused()?;

            Self::do_swap_from_validator_to_validator(
                origin.clone(),
                from_validator_id,
                to_validator_id,
                stake_to_be_removed,
                min_balance_out,
                min_shares_out,
                execute_before_running_block,
            )
        }

        // ==============================================
        // Swap staking (validator | subnet)
        // ==============================================

        #[pallet::call_index(64)]
        #[pallet::weight(T::WeightInfo::swap_from_validator_to_subnet())]
        pub fn swap_from_validator_to_subnet(
            origin: OriginFor<T>,
            from_validator_id: u32,
            to_subnet_id: u32,
            node_delegate_stake_shares_to_swap: u128,
            min_balance_out: u128,
            min_shares_out: u128,
            execute_before_running_block: u32,
        ) -> DispatchResult {
            Self::is_paused()?;

            ensure!(
                SubnetsData::<T>::contains_key(to_subnet_id),
                Error::<T>::InvalidSubnetId
            );

            Self::do_swap_from_validator_to_subnet(
                origin,
                from_validator_id,
                to_subnet_id,
                node_delegate_stake_shares_to_swap,
                min_balance_out,
                min_shares_out,
                execute_before_running_block,
            )
        }

        #[pallet::call_index(65)]
        #[pallet::weight(T::WeightInfo::swap_from_subnet_to_validator())]
        pub fn swap_from_subnet_to_validator(
            origin: OriginFor<T>,
            from_subnet_id: u32,
            to_validator_id: u32,
            subnet_delegate_stake_shares_to_swap: u128,
            min_balance_out: u128,
            min_shares_out: u128,
            execute_before_running_block: u32,
        ) -> DispatchResult {
            Self::is_paused()?;

            ensure!(
                ValidatorsData::<T>::contains_key(to_validator_id),
                Error::<T>::InvalidValidatorId
            );

            Self::do_swap_from_subnet_to_validator(
                origin,
                from_subnet_id,
                to_validator_id,
                subnet_delegate_stake_shares_to_swap,
                min_balance_out,
                min_shares_out,
                execute_before_running_block,
            )
        }

        #[pallet::call_index(66)]
        #[pallet::weight(T::WeightInfo::update_swap_queue())]
        pub fn update_swap_queue(
            origin: OriginFor<T>,
            id: u32,
            new_call: QueuedSwapCall<T::AccountId>,
        ) -> DispatchResult {
            let account_id: T::AccountId = ensure_signed(origin)?;
            Self::do_update_swap_queue(account_id, id, new_call)
        }

        #[pallet::call_index(67)]
        #[pallet::weight(T::WeightInfo::remove_delegate_account_balance())]
        pub fn remove_delegate_account_balance(
            origin: OriginFor<T>,
            amount_to_remove: u128,
        ) -> DispatchResult {
            ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::do_remove_delegate_account_balance(origin, amount_to_remove)
        }

        /// Transfer unstaking ledger balance to coldkey
        ///
        /// # Requirements
        ///
        /// * Coldkey caller only
        /// * Must be owner of stake balance
        ///
        #[pallet::call_index(68)]
        #[pallet::weight(T::WeightInfo::claim_unbondings())]
        pub fn claim_unbondings(origin: OriginFor<T>) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin)?;

            Self::is_paused()?;

            let successful_unbondings: u32 = Self::do_claim_unbondings(&coldkey);

            // Give error if there is no unbondings
            ensure!(
                successful_unbondings > 0,
                Error::<T>::NoStakeUnbondingsOrCooldownNotMet
            );
            Ok(())
        }

        // ==============================================
        // Consensus
        // ==============================================

        /// Submit the elected validator's node scores for consensus and emissions.
        /// After filtering and deduplication, each normalized Q18 score must be at most
        /// `MaxSubnetNodeConsensusWeight` (50% by default). Empty/all-zero scores are valid.
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID to increase delegate pool balance of.
        /// * `data` - Vector of SubnetNodeConsensusData on each Subnet Node for scoring each
        /// * `args` (Optional) - Data that can be used by the subnet
        ///
        /// Returns Ok(Pays::No.into()) on success
        ///
        #[pallet::call_index(69)]
        #[pallet::weight(
            T::WeightInfo::propose_attestation()
                .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight())
                .saturating_add(Pallet::<T>::maximum_pending_admitted_cleanup_dispatch_weight())
        )]
        pub fn propose_attestation(
            origin: OriginFor<T>,
            subnet_id: u32,
            data: Vec<SubnetNodeConsensusData>,
            prioritize_queue_node_id: Option<u32>,
            remove_queue_node_id: Option<u32>,
            args: Option<ValidatorArgs<T>>,
            attest_data: Option<ValidatorArgs<T>>,
        ) -> DispatchResultWithPostInfo {
            let hotkey: T::AccountId = ensure_signed(origin)?;

            Self::is_paused()?;

            Self::do_propose_attestation(
                hotkey,
                subnet_id,
                data,
                prioritize_queue_node_id,
                remove_queue_node_id,
                args,
                attest_data,
            )
        }

        #[pallet::call_index(70)]
        #[pallet::weight(
            T::WeightInfo::attest()
                .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight().saturating_mul(2))
                .saturating_add(
                    Pallet::<T>::pending_node_cleanup_dispatch_weight(*subnet_id, *subnet_node_id)
                )
        )]
        pub fn attest(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
            data: Option<ValidatorArgs<T>>,
        ) -> DispatchResultWithPostInfo {
            let hotkey: T::AccountId = ensure_signed(origin)?;

            Self::is_paused()?;

            Self::do_attest(hotkey, subnet_id, subnet_node_id, data)
        }

        // ===========================================
        // Overwatch node
        // ===========================================

        #[pallet::call_index(71)]
        #[pallet::weight(T::WeightInfo::register_overwatch_node())]
        pub fn register_overwatch_node(
            origin: OriginFor<T>,
            stake_to_be_added: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_register_overwatch_node(origin, stake_to_be_added)
        }

        #[pallet::call_index(72)]
        #[pallet::weight(T::WeightInfo::remove_overwatch_node())]
        pub fn remove_overwatch_node(
            origin: OriginFor<T>,
            overwatch_node_id: u32,
        ) -> DispatchResult {
            ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::do_remove_overwatch_node(origin.clone(), overwatch_node_id)
        }

        #[pallet::call_index(73)]
        #[pallet::weight(T::WeightInfo::update_overwatch_hotkey())]
        pub fn update_overwatch_hotkey(
            origin: OriginFor<T>,
            overwatch_node_id: u32,
            new_hotkey: Option<T::AccountId>,
        ) -> DispatchResult {
            ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::do_update_overwatch_hotkey(origin, overwatch_node_id, new_hotkey)
        }

        /// Set an Overwatch node's peer ID for a subnet.
        ///
        /// # Requirements
        ///
        /// * Must be overwatch node
        /// * Subnet ID must exist
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - Subnet ID.
        /// * `overwatch_node_id` - Overwatch node ID of caller.
        /// * `peer_id` - New peer ID for subnet.
        ///
        #[pallet::call_index(74)]
        #[pallet::weight(T::WeightInfo::set_overwatch_node_peer_id())]
        pub fn set_overwatch_node_peer_id(
            origin: OriginFor<T>,
            subnet_id: u32,
            overwatch_node_id: u32,
            peer_id: PeerId,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_set_overwatch_node_peer_id(origin, subnet_id, overwatch_node_id, peer_id)
        }

        /// Commit the complete set of Overwatch subnet assessments for this epoch.
        ///
        /// # Requirements
        ///
        /// * Must be an overwatch node
        /// * Must be in the commit period/phase of the overwatch epoch
        ///
        /// # Note
        ///
        /// Each node may submit one successful batch per epoch. Unknown or duplicate subnet
        /// IDs reject the entire batch; failed calls may be corrected and retried.
        ///
        /// # Arguments
        ///
        /// * `overwatch_node_id` - Caller Overwatch Node ID.
        /// * `commit_weights` - Complete vector of hashed subnet commits, see `OverwatchCommit`.
        ///
        /// Returns Ok(Pays::No.into()) on success
        ///
        #[pallet::call_index(75)]
        #[pallet::weight(T::WeightInfo::commit_overwatch_subnet_weights(
            (commit_weights.len() as u32).max(1)
        ))]
        pub fn commit_overwatch_subnet_weights(
            origin: OriginFor<T>,
            overwatch_node_id: u32,
            commit_weights: Vec<OverwatchCommit<T::Hash>>,
        ) -> DispatchResultWithPostInfo {
            Self::is_paused()?;
            Self::do_commit_overwatch_subnet_weights(origin, overwatch_node_id, commit_weights)
        }

        /// Reveal every accepted Overwatch commitment in one batch.
        ///
        /// # Requirements
        ///
        /// * Must be an overwatch node
        /// * Every committed subnet must appear exactly once with its matching weight and salt
        ///
        /// # Note
        ///
        /// Each node may submit one successful reveal batch per epoch, including commitments
        /// to removed subnets. Failed calls write nothing and may be corrected and retried.
        ///
        /// # Arguments
        ///
        /// * `overwatch_node_id` - Caller Overwatch Node ID.
        /// * `reveals` - Vector of commit reveals, see `OverwatchReveal`.
        ///
        /// Returns Ok(Pays::No.into()) on success
        ///
        #[pallet::call_index(76)]
        #[pallet::weight(T::WeightInfo::reveal_overwatch_subnet_weights(
            (reveals.len() as u32).max(1)
        ))]
        pub fn reveal_overwatch_subnet_weights(
            origin: OriginFor<T>,
            overwatch_node_id: u32,
            reveals: Vec<OverwatchReveal<T>>,
        ) -> DispatchResultWithPostInfo {
            Self::is_paused()?;
            Self::do_reveal_overwatch_subnet_weights(origin, overwatch_node_id, reveals)
        }

        /// Add to Overwatch Node stake
        ///
        /// # Arguments
        ///
        /// * `overwatch_node_id` - Overwatch Node ID assigned during registration
        /// * `stake_to_be_added` - Amount to add to stake
        ///
        /// # Requirements
        ///
        /// * Coldkey caller only
        /// * Must have amount free in wallet
        ///
        #[pallet::call_index(77)]
        #[pallet::weight(T::WeightInfo::add_overwatch_node_stake())]
        pub fn add_overwatch_node_stake(
            origin: T::RuntimeOrigin,
            overwatch_node_id: u32,
            stake_to_be_added: u128,
        ) -> DispatchResult {
            ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::do_add_overwatch_node_stake(origin, overwatch_node_id, stake_to_be_added)
        }

        #[pallet::call_index(78)]
        #[pallet::weight(T::WeightInfo::remove_overwatch_node_stake())]
        pub fn remove_overwatch_node_stake(
            origin: T::RuntimeOrigin,
            overwatch_node_id: u32,
            stake_to_be_removed: u128,
        ) -> DispatchResult {
            ensure_signed(origin.clone())?;

            Self::is_paused()?;

            let is_overwatch_node = OverwatchNodes::<T>::contains_key(overwatch_node_id);

            Self::do_remove_overwatch_node_stake(
                origin,
                overwatch_node_id,
                is_overwatch_node,
                stake_to_be_removed,
            )
        }

        /// Collective functions
        ///
        /// These are a set of functions designated for the collective to manage the network
        ///

        /// Pause network
        ///
        /// # Requirements
        ///
        /// Requires majority vote
        ///
        #[pallet::call_index(79)]
        #[pallet::weight(T::WeightInfo::pause())]
        pub fn pause(origin: OriginFor<T>) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_pause()
        }

        /// Unpause network
        ///
        /// # Requirements
        ///
        /// Requires majority vote
        ///
        #[pallet::call_index(80)]
        #[pallet::weight(T::WeightInfo::unpause())]
        pub fn unpause(origin: OriginFor<T>) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_unpause()
        }

        #[pallet::call_index(81)]
        #[pallet::weight(
            T::WeightInfo::collective_remove_subnet()
                .saturating_add(Pallet::<T>::matrix_configuration_cleanup_weight())
                .saturating_add(Pallet::<T>::subnet_residual_metadata_cleanup_weight(*subnet_id))
                .saturating_add(
                T::WeightInfo::do_remove_registered_subnet_initial_validator_cleanup()
            ).saturating_add(Pallet::<T>::pending_node_removal_marker_clear_weight())
        )]
        pub fn collective_remove_subnet(
            origin: OriginFor<T>,
            subnet_id: u32,
        ) -> DispatchResultWithPostInfo {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_collective_remove_subnet(subnet_id)
        }

        #[pallet::call_index(82)]
        #[pallet::weight(
            T::WeightInfo::collective_remove_subnet_node().saturating_add(
                Pallet::<T>::remove_subnet_node_branch_weight(*subnet_id, *subnet_node_id)
            ).saturating_add(Pallet::<T>::pending_node_removal_marker_clear_weight())
        )]
        pub fn collective_remove_subnet_node(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_node_id: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_collective_remove_subnet_node(subnet_id, subnet_node_id)
        }

        #[pallet::call_index(83)]
        #[pallet::weight(T::WeightInfo::collective_remove_overwatch_node())]
        pub fn collective_remove_overwatch_node(
            origin: OriginFor<T>,
            overwatch_node_id: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_collective_remove_overwatch_node(overwatch_node_id)
        }

        /// Set new subnet owner percentage of emissions
        ///
        /// # Requirements
        ///
        /// Requires super majority vote
        ///
        #[pallet::call_index(85)]
        #[pallet::weight(T::WeightInfo::set_subnet_owner_percentage())]
        pub fn set_subnet_owner_percentage(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_owner_percentage(value)
        }

        #[pallet::call_index(86)]
        #[pallet::weight(T::WeightInfo::set_max_subnets())]
        pub fn set_max_subnets(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_subnets(value)
        }

        #[pallet::call_index(87)]
        #[pallet::weight(T::WeightInfo::set_max_bootnodes())]
        pub fn set_max_bootnodes(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_bootnodes(value)
        }

        #[pallet::call_index(88)]
        #[pallet::weight(T::WeightInfo::set_max_subnet_bootnodes_access())]
        pub fn set_max_subnet_bootnodes_access(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_subnet_bootnodes_access(value)
        }

        #[pallet::call_index(90)]
        #[pallet::weight(T::WeightInfo::set_delegate_stake_subnet_removal_interval())]
        pub fn set_delegate_stake_subnet_removal_interval(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_delegate_stake_subnet_removal_interval(value)
        }

        /// Set the activation cooldown and global-epoch cadence for excess-subnet removal.
        #[pallet::call_index(91)]
        #[pallet::weight(T::WeightInfo::set_subnet_removal_intervals())]
        pub fn set_subnet_removal_intervals(
            origin: OriginFor<T>,
            activation_cooldown_epochs: u32,
            check_interval_epochs: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_removal_intervals(activation_cooldown_epochs, check_interval_epochs)
        }

        #[pallet::call_index(93)]
        #[pallet::weight(T::WeightInfo::set_min_registration_cost())]
        pub fn set_min_registration_cost(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_registration_cost(value)
        }

        #[pallet::call_index(94)]
        #[pallet::weight(T::WeightInfo::set_registration_cost_delay_blocks())]
        pub fn set_registration_cost_delay_blocks(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_registration_cost_delay_blocks(value)
        }

        #[pallet::call_index(95)]
        #[pallet::weight(T::WeightInfo::set_registration_cost_alpha())]
        pub fn set_registration_cost_alpha(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_registration_cost_alpha(value)
        }

        #[pallet::call_index(96)]
        #[pallet::weight(T::WeightInfo::set_new_registration_cost_multiplier())]
        pub fn set_new_registration_cost_multiplier(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_new_registration_cost_multiplier(value)
        }

        /// Set the absolute delegate-stake balance required for subnet survival.
        #[pallet::call_index(97)]
        #[pallet::weight(T::WeightInfo::set_min_subnet_delegate_stake_balance())]
        pub fn set_min_subnet_delegate_stake_balance(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_subnet_delegate_stake_balance(value)
        }

        #[pallet::call_index(98)]
        #[pallet::weight(T::WeightInfo::set_churn_limits())]
        pub fn set_churn_limits(origin: OriginFor<T>, min: u32, max: u32) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_churn_limits(min, max)
        }

        #[pallet::call_index(99)]
        #[pallet::weight(T::WeightInfo::set_queue_epochs())]
        pub fn set_queue_epochs(origin: OriginFor<T>, min: u32, max: u32) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_queue_epochs(min, max)
        }

        #[pallet::call_index(100)]
        #[pallet::weight(T::WeightInfo::set_max_swap_queue_calls_per_block())]
        pub fn set_max_swap_queue_calls_per_block(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_swap_queue_calls_per_block(value)
        }

        #[pallet::call_index(103)]
        #[pallet::weight(T::WeightInfo::set_subnet_activation_enactment_epochs())]
        pub fn set_subnet_activation_enactment_epochs(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            // Shortening the window removes Registered subnets past the new deadline, a bulk
            // removal that needs the same SuperMajority as `collective_remove_subnet`.
            if value < SubnetEnactmentEpochs::<T>::get() {
                T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            } else {
                T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            }
            Self::do_set_subnet_activation_enactment_epochs(value)
        }

        #[pallet::call_index(104)]
        #[pallet::weight(T::WeightInfo::set_probation_rounds())]
        pub fn set_probation_rounds(origin: OriginFor<T>, min: u32, max: u32) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_probation_rounds(min, max)
        }

        #[pallet::call_index(105)]
        #[pallet::weight(T::WeightInfo::set_subnet_stakes())]
        pub fn set_subnet_stakes(origin: OriginFor<T>, min: u128, max: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_stakes(min, max)
        }

        #[pallet::call_index(106)]
        #[pallet::weight(T::WeightInfo::set_delegate_stake_percentages())]
        pub fn set_delegate_stake_percentages(
            origin: OriginFor<T>,
            min: u128,
            max: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_delegate_stake_percentages(min, max)
        }

        #[pallet::call_index(107)]
        #[pallet::weight(T::WeightInfo::set_min_max_registered_nodes())]
        pub fn set_min_max_registered_nodes(
            origin: OriginFor<T>,
            min: u32,
            max: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_max_registered_nodes(min, max)
        }

        #[pallet::call_index(108)]
        #[pallet::weight(T::WeightInfo::set_max_subnet_delegate_stake_rewards_percentage_change())]
        pub fn set_max_subnet_delegate_stake_rewards_percentage_change(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_subnet_delegate_stake_rewards_percentage_change(value)
        }

        #[pallet::call_index(109)]
        #[pallet::weight(T::WeightInfo::set_subnet_delegate_stake_rewards_update_period())]
        pub fn set_subnet_delegate_stake_rewards_update_period(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_delegate_stake_rewards_update_period(value)
        }

        #[pallet::call_index(112)]
        #[pallet::weight(T::WeightInfo::set_base_validator_reward())]
        pub fn set_base_validator_reward(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_base_validator_reward(value)
        }

        #[pallet::call_index(113)]
        #[pallet::weight(T::WeightInfo::set_base_slash_percentage())]
        pub fn set_base_slash_percentage(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_base_slash_percentage(value)
        }

        #[pallet::call_index(114)]
        #[pallet::weight(T::WeightInfo::set_max_slash_amount())]
        pub fn set_max_slash_amount(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_slash_amount(value)
        }

        #[pallet::call_index(117)]
        #[pallet::weight(T::WeightInfo::set_network_max_stake_balance())]
        pub fn set_network_max_stake_balance(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_network_max_stake_balance(value)
        }

        #[pallet::call_index(118)]
        #[pallet::weight(T::WeightInfo::set_min_delegate_stake_deposit())]
        pub fn set_min_delegate_stake_deposit(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_delegate_stake_deposit(value)
        }

        #[pallet::call_index(119)]
        #[pallet::weight(T::WeightInfo::set_node_reward_rate_update_period())]
        pub fn set_node_reward_rate_update_period(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_node_reward_rate_update_period(value)
        }

        #[pallet::call_index(120)]
        #[pallet::weight(T::WeightInfo::set_max_reward_rate_decrease())]
        pub fn set_max_reward_rate_decrease(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_reward_rate_decrease(value)
        }

        #[pallet::call_index(121)]
        #[pallet::weight(T::WeightInfo::set_subnet_distribution_power())]
        pub fn set_subnet_distribution_power(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_distribution_power(value)
        }

        #[pallet::call_index(122)]
        #[pallet::weight(T::WeightInfo::set_delegate_stake_weight_factor())]
        pub fn set_delegate_stake_weight_factor(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_delegate_stake_weight_factor(value)
        }

        #[pallet::call_index(124)]
        #[pallet::weight(T::WeightInfo::set_max_overwatch_nodes())]
        pub fn set_max_overwatch_nodes(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_overwatch_nodes(value)
        }

        #[pallet::call_index(125)]
        #[pallet::weight(T::WeightInfo::set_overwatch_epoch_length_multiplier())]
        /// Configure the Overwatch epoch-length multiplier for the next epoch.
        /// The active epoch retains the multiplier snapshotted when it started.
        pub fn set_overwatch_epoch_length_multiplier(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_overwatch_epoch_length_multiplier(value)
        }

        #[pallet::call_index(126)]
        #[pallet::weight(T::WeightInfo::set_overwatch_commit_cutoff_percent())]
        /// Configure the Overwatch commit cutoff for the next epoch.
        /// The active epoch retains its snapshotted commit/reveal boundary.
        pub fn set_overwatch_commit_cutoff_percent(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_overwatch_commit_cutoff_percent(value)
        }

        #[pallet::call_index(131)]
        #[pallet::weight(T::WeightInfo::set_overwatch_min_stake_balance())]
        pub fn set_overwatch_min_stake_balance(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_overwatch_min_stake_balance(value)
        }

        /// Set the shared node minimum and each mechanism's independent admission cap.
        /// The minimum is at least three and no greater than either cap. Existing nodes
        /// and open rounds remain valid when a cap is lowered.
        #[pallet::call_index(132)]
        #[pallet::weight(T::WeightInfo::set_subnet_node_limits())]
        pub fn set_subnet_node_limits(
            origin: OriginFor<T>,
            min: u32,
            max_attestation: u32,
            max_matrix: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_node_limits(min, max_attestation, max_matrix)
        }

        #[pallet::call_index(133)]
        #[pallet::weight(T::WeightInfo::set_tx_rate_limit())]
        pub fn set_tx_rate_limit(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_tx_rate_limit(value)
        }

        #[pallet::call_index(135)]
        #[pallet::weight(T::WeightInfo::set_min_subnet_registration_epochs())]
        pub fn set_min_subnet_registration_epochs(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_subnet_registration_epochs(value)
        }

        #[pallet::call_index(136)]
        #[pallet::weight(T::WeightInfo::set_subnet_registration_epochs())]
        pub fn set_subnet_registration_epochs(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_registration_epochs(value)
        }

        #[pallet::call_index(137)]
        #[pallet::weight(T::WeightInfo::set_min_active_node_stake_epochs())]
        pub fn set_min_active_node_stake_epochs(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_active_node_stake_epochs(value)
        }

        #[pallet::call_index(138)]
        #[pallet::weight(T::WeightInfo::set_delegate_stake_cooldown_epochs())]
        pub fn set_delegate_stake_cooldown_epochs(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_delegate_stake_cooldown_epochs(value)
        }

        #[pallet::call_index(139)]
        #[pallet::weight(T::WeightInfo::set_node_delegate_stake_cooldown_epochs())]
        pub fn set_node_delegate_stake_cooldown_epochs(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_node_delegate_stake_cooldown_epochs(value)
        }

        #[pallet::call_index(140)]
        #[pallet::weight(T::WeightInfo::set_min_stake_cooldown_epochs())]
        pub fn set_min_stake_cooldown_epochs(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_stake_cooldown_epochs(value)
        }

        #[pallet::call_index(141)]
        #[pallet::weight(T::WeightInfo::set_max_unbondings())]
        pub fn set_max_unbondings(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_unbondings(value)
        }

        #[pallet::call_index(144)]
        #[pallet::weight(T::WeightInfo::set_base_node_burn_amount())]
        pub fn set_base_node_burn_amount(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_base_node_burn_amount(value)
        }

        #[pallet::call_index(145)]
        #[pallet::weight(T::WeightInfo::set_node_burn_rates())]
        pub fn set_node_burn_rates(origin: OriginFor<T>, min: u128, max: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_node_burn_rates(min, max)
        }

        #[pallet::call_index(146)]
        #[pallet::weight(
            T::WeightInfo::set_max_subnet_node_min_weight_decrease_reputation_threshold()
        )]
        pub fn set_max_subnet_node_min_weight_decrease_reputation_threshold(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_subnet_node_min_weight_decrease_reputation_threshold(value)
        }

        #[pallet::call_index(147)]
        #[pallet::weight(T::WeightInfo::set_validator_reward_k())]
        pub fn set_validator_reward_k(origin: OriginFor<T>, value: u64) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_validator_reward_k(value)
        }

        #[pallet::call_index(148)]
        #[pallet::weight(T::WeightInfo::set_validator_reward_midpoint())]
        pub fn set_validator_reward_midpoint(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_validator_reward_midpoint(value)
        }

        #[pallet::call_index(149)]
        #[pallet::weight(T::WeightInfo::set_attestor_reward_exponent())]
        pub fn set_attestor_reward_exponent(origin: OriginFor<T>, value: u64) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_attestor_reward_exponent(value)
        }

        #[pallet::call_index(150)]
        #[pallet::weight(T::WeightInfo::set_attestor_min_reward_factor())]
        pub fn set_attestor_min_reward_factor(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_attestor_min_reward_factor(value)
        }

        #[pallet::call_index(151)]
        #[pallet::weight(T::WeightInfo::set_min_max_node_reputation())]
        pub fn set_min_max_node_reputation(
            origin: OriginFor<T>,
            min: u128,
            max: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_max_node_reputation(min, max)
        }

        #[pallet::call_index(152)]
        #[pallet::weight(T::WeightInfo::set_min_max_node_reputation_factor())]
        pub fn set_min_max_node_reputation_factor(
            origin: OriginFor<T>,
            min: u128,
            max: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_max_node_reputation_factor(min, max)
        }

        #[pallet::call_index(153)]
        #[pallet::weight(T::WeightInfo::set_min_subnet_reputation())]
        pub fn set_min_subnet_reputation(origin: OriginFor<T>, value: u128) -> DispatchResult {
            // Raising the threshold removes every live subnet below it at the next epoch
            // preliminaries, which is a bulk subnet removal. That effect requires the same
            // SuperMajority as `collective_remove_subnet`; lowering it stays Majority-gated.
            if value > MinSubnetReputation::<T>::get() {
                T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            } else {
                T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            }
            Self::do_set_min_subnet_reputation(value)
        }

        #[pallet::call_index(154)]
        #[pallet::weight(T::WeightInfo::set_not_in_consensus_subnet_reputation_factor())]
        pub fn set_not_in_consensus_subnet_reputation_factor(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_not_in_consensus_subnet_reputation_factor(value)
        }

        #[pallet::call_index(156)]
        #[pallet::weight(T::WeightInfo::set_less_than_min_nodes_subnet_reputation_factor())]
        pub fn set_less_than_min_nodes_subnet_reputation_factor(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_less_than_min_nodes_subnet_reputation_factor(value)
        }

        #[pallet::call_index(157)]
        #[pallet::weight(T::WeightInfo::set_validator_proposal_absent_subnet_reputation_factor())]
        pub fn set_validator_proposal_absent_subnet_reputation_factor(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_validator_proposal_absent_subnet_reputation_factor(value)
        }

        #[pallet::call_index(158)]
        #[pallet::weight(T::WeightInfo::set_in_consensus_subnet_reputation_factor())]
        pub fn set_in_consensus_subnet_reputation_factor(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_in_consensus_subnet_reputation_factor(value)
        }

        #[pallet::call_index(159)]
        #[pallet::weight(T::WeightInfo::set_overwatch_weight_factor())]
        pub fn set_overwatch_weight_factor(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_overwatch_weight_factor(value)
        }

        #[pallet::call_index(162)]
        #[pallet::weight(T::WeightInfo::set_overwatch_stake_weight_factor())]
        pub fn set_overwatch_stake_weight_factor(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_overwatch_stake_weight_factor(value)
        }

        #[pallet::call_index(163)]
        #[pallet::weight(T::WeightInfo::set_subnet_weight_factors())]
        pub fn set_subnet_weight_factors(
            origin: OriginFor<T>,
            value: SubnetWeightFactorsData,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_weight_factors(value)
        }

        #[pallet::call_index(164)]
        #[pallet::weight(T::WeightInfo::set_churn_limit_multipliers())]
        pub fn set_churn_limit_multipliers(
            origin: OriginFor<T>,
            min: u32,
            max: u32,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_churn_limit_multipliers(min, max)
        }

        #[pallet::call_index(165)]
        #[pallet::weight(T::WeightInfo::set_default_overwatch_subnet_weight())]
        pub fn set_default_overwatch_subnet_weight(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_default_overwatch_subnet_weight(value)
        }

        #[pallet::call_index(166)]
        #[pallet::weight(T::WeightInfo::set_overwatch_validator_whitelist())]
        pub fn set_overwatch_validator_whitelist(
            origin: OriginFor<T>,
            validator_id: u32,
            value: bool,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_overwatch_validator_whitelist(validator_id, value)
        }

        #[pallet::call_index(167)]
        #[pallet::weight(T::WeightInfo::update_require_subnet_registration_whitelist())]
        pub fn update_require_subnet_registration_whitelist(
            origin: OriginFor<T>,
            value: bool,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            RequireSubnetRegistrationWhitelist::<T>::set(value);
            Self::deposit_event(Event::SubnetRegistrationWhitelistRequired { required: value });

            Ok(())
        }

        #[pallet::call_index(168)]
        #[pallet::weight(T::WeightInfo::update_subnet_registrant())]
        pub fn update_subnet_registrant(
            origin: OriginFor<T>,
            coldkey: T::AccountId,
            subnet_id: u32,
            value: bool,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            SubnetRegistrationWhitelist::<T>::insert(&coldkey, subnet_id, value);
            Self::deposit_event(Event::SubnetRegistrantUpdated {
                coldkey,
                subnet_id,
                approved: value,
            });

            Ok(())
        }

        #[pallet::call_index(169)]
        #[pallet::weight(T::WeightInfo::owner_update_reputation_factors()
            .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight()))]
        pub fn owner_update_reputation_factors(
            origin: OriginFor<T>,
            subnet_id: u32,
            updates: SubnetReputationFactorUpdates,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_reputation_factors(origin, subnet_id, updates)
        }

        #[pallet::call_index(170)]
        #[pallet::weight(T::WeightInfo::owner_update_consensus_validator_node_count_decay()
            .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight()))]
        pub fn owner_update_consensus_validator_node_count_decay(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_consensus_validator_node_count_decay(origin, subnet_id, value)
        }

        #[pallet::call_index(172)]
        #[pallet::weight(T::WeightInfo::set_validator_node_delegate_stake_weights(
            (updates.len() as u32).max(1)
        ))]
        pub fn set_validator_node_delegate_stake_weights(
            origin: OriginFor<T>,
            updates: Vec<(u32, u32, u128)>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::is_paused()?;

            Self::do_set_validator_node_delegate_stake_weights(coldkey, updates)
        }

        #[pallet::call_index(173)]
        #[pallet::weight(T::WeightInfo::set_validator_node_delegate_stake_weight_update_interval())]
        pub fn set_validator_node_delegate_stake_weight_update_interval(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_validator_node_delegate_stake_weight_update_interval(value)
        }

        #[pallet::call_index(174)]
        #[pallet::weight(T::WeightInfo::set_consensus_validator_node_count_decay_update_interval())]
        pub fn set_consensus_validator_node_count_decay_update_interval(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_consensus_validator_node_count_decay_update_interval(value)
        }

        // Call index 175 is intentionally unused: net-flow smoothing was removed.

        #[pallet::call_index(176)]
        #[pallet::weight(T::WeightInfo::set_consensus_validator_identity_attestation_percentage())]
        pub fn set_consensus_validator_identity_attestation_percentage(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_consensus_validator_identity_attestation_percentage(value)
        }

        #[pallet::call_index(179)]
        #[pallet::weight(T::WeightInfo::owner_update_consensus_validator_stake_weight_power()
            .saturating_add(Pallet::<T>::subnet_lifecycle_read_weight()))]
        pub fn owner_update_consensus_validator_stake_weight_power(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u128,
        ) -> DispatchResult {
            Self::is_paused()?;
            Self::do_owner_update_consensus_validator_stake_weight_power(origin, subnet_id, value)
        }

        #[pallet::call_index(180)]
        #[pallet::weight(
            T::WeightInfo::set_consensus_validator_stake_weight_power_update_interval()
        )]
        pub fn set_consensus_validator_stake_weight_power_update_interval(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_consensus_validator_stake_weight_power_update_interval(value)
        }

        #[pallet::call_index(181)]
        #[pallet::weight(T::WeightInfo::set_min_max_consensus_validator_stake_weight_power())]
        pub fn set_min_max_consensus_validator_stake_weight_power(
            origin: OriginFor<T>,
            min: u128,
            max: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_min_max_consensus_validator_stake_weight_power(min, max)
        }

        #[pallet::call_index(182)]
        #[pallet::weight(T::WeightInfo::set_strong_rejection_threshold())]
        pub fn set_strong_rejection_threshold(
            origin: OriginFor<T>,
            threshold: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_strong_rejection_threshold(threshold)
        }

        /// Set the Q18 capacitor release percentage (0–100%), effective at the next settlement.
        #[pallet::call_index(183)]
        #[pallet::weight(T::WeightInfo::set_subnet_reward_capacitor_release_percentage())]
        pub fn set_subnet_reward_capacitor_release_percentage(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_reward_capacitor_release_percentage(value)
        }

        /// Set the maximum Q18 score weight per node (0 < value <= 1e18).
        /// Effective for subsequent proposals, including rounds already elected.
        #[pallet::call_index(184)]
        #[pallet::weight(T::WeightInfo::set_max_subnet_node_consensus_weight())]
        pub fn set_max_subnet_node_consensus_weight(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_subnet_node_consensus_weight(value)
        }

        /// Change the delegate-stake EMA speed prospectively, checkpointing under the old alpha.
        #[pallet::call_index(185)]
        #[pallet::weight(T::WeightInfo::set_subnet_delegate_stake_smoothing_alpha(
            T::MaxPhysicalSubnetsUpperBound::get()
        ))]
        pub fn set_subnet_delegate_stake_smoothing_alpha(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_delegate_stake_smoothing_alpha(value)
        }

        /// Set the per-epoch Q18 net-flow EMA alpha (0 < value <= 1e18).
        /// Completed epochs are checkpointed under the old alpha; the open epoch uses the new one.
        #[pallet::call_index(186)]
        #[pallet::weight(T::WeightInfo::set_subnet_net_flow_smoothing_alpha(
            T::MaxPhysicalSubnetsUpperBound::get()
        ))]
        pub fn set_subnet_net_flow_smoothing_alpha(
            origin: OriginFor<T>,
            value: u128,
        ) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_net_flow_smoothing_alpha(value)
        }

        /// Set positive net-flow softmax sensitivity K, in whole native units.
        /// Effective at the next allocation; existing finalized allocations stay unchanged.
        #[pallet::call_index(187)]
        #[pallet::weight(T::WeightInfo::set_subnet_net_flow_k())]
        pub fn set_subnet_net_flow_k(origin: OriginFor<T>, value: u128) -> DispatchResult {
            T::MajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_subnet_net_flow_k(value)
        }

        /// Set network-wide Matrix algorithm parameters. Open rounds retain their snapshots.
        #[pallet::call_index(189)]
        #[pallet::weight(Pallet::<T>::matrix_admin_weight())]
        pub fn set_matrix_config(
            origin: OriginFor<T>,
            parameters: MatrixParameters,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_matrix_config(parameters)
        }

        #[pallet::call_index(190)]
        #[pallet::weight(Pallet::<T>::matrix_commit_weight())]
        pub fn commit_matrix_scores(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_epoch: u32,
            subnet_node_id: u32,
            commitment: T::Hash,
        ) -> DispatchResultWithPostInfo {
            let hotkey = ensure_signed(origin)?;
            Self::is_paused()?;
            Self::do_commit_matrix_scores(
                hotkey,
                subnet_id,
                subnet_epoch,
                subnet_node_id,
                commitment,
            )
        }

        /// Reveal a sorted subset of other roster nodes with scores in 0..=u128::MAX.
        /// Omission is not a zero assessment; an empty list is an abstention.
        #[pallet::call_index(191)]
        #[pallet::weight(Pallet::<T>::matrix_reveal_weight())]
        pub fn reveal_matrix_scores(
            origin: OriginFor<T>,
            subnet_id: u32,
            subnet_epoch: u32,
            subnet_node_id: u32,
            scores: MatrixScores<T>,
            salt: [u8; 32],
        ) -> DispatchResultWithPostInfo {
            let hotkey = ensure_signed(origin)?;
            Self::is_paused()?;
            Self::do_reveal_matrix_scores(
                hotkey,
                subnet_id,
                subnet_epoch,
                subnet_node_id,
                scores,
                salt,
            )
        }

        /// Update this subnet's Matrix reputation policy immediately within collective limits.
        /// Open rounds retain their existing snapshot.
        #[pallet::call_index(192)]
        #[pallet::weight(Pallet::<T>::matrix_admin_weight())]
        pub fn owner_set_matrix_reputation(
            origin: OriginFor<T>,
            subnet_id: u32,
            reputation: MatrixReputation,
        ) -> DispatchResult {
            let owner = ensure_signed(origin)?;
            Self::is_paused()?;
            Self::do_owner_set_matrix_reputation(owner, subnet_id, reputation)
        }

        /// Set inclusive owner-policy limits. New rounds enforce them; open rounds stay frozen.
        #[pallet::call_index(193)]
        #[pallet::weight(Pallet::<T>::matrix_admin_weight())]
        pub fn set_matrix_reputation_bounds(
            origin: OriginFor<T>,
            bounds: MatrixReputationBounds,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_matrix_reputation_bounds(bounds)
        }

        /// Set only the Attestation admission cap, between the shared minimum and runtime ceiling.
        #[pallet::call_index(194)]
        #[pallet::weight(T::WeightInfo::set_subnet_node_limits()
            .saturating_add(T::DbWeight::get().reads(1))
            .saturating_add(Weight::from_parts(0, 4_096)))]
        pub fn set_max_attestation_subnet_nodes(
            origin: OriginFor<T>,
            value: u32,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_attestation_subnet_nodes(value)
        }

        /// Set only the Matrix admission cap, between the shared minimum and runtime ceiling.
        #[pallet::call_index(195)]
        #[pallet::weight(T::WeightInfo::set_subnet_node_limits()
            .saturating_add(T::DbWeight::get().reads(1))
            .saturating_add(Weight::from_parts(0, 4_096)))]
        pub fn set_max_matrix_subnet_nodes(origin: OriginFor<T>, value: u32) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_max_matrix_subnet_nodes(value)
        }

        /// Update Matrix node immunity for future rounds, within the runtime's inclusive bounds.
        #[pallet::call_index(196)]
        #[pallet::weight(Pallet::<T>::matrix_admin_weight())]
        pub fn owner_set_matrix_node_immunity_epochs(
            origin: OriginFor<T>,
            subnet_id: u32,
            value: u32,
        ) -> DispatchResult {
            let owner = ensure_signed(origin)?;
            Self::is_paused()?;
            Self::do_owner_set_matrix_node_immunity_epochs(owner, subnet_id, value)
        }

        /// Update this subnet's Matrix voting parameters within collective limits.
        /// Writes immediately; open rounds retain their voting and stake snapshots.
        #[pallet::call_index(197)]
        #[pallet::weight(Pallet::<T>::matrix_admin_weight())]
        pub fn owner_set_matrix_voting_parameters(
            origin: OriginFor<T>,
            subnet_id: u32,
            parameters: MatrixVotingParameters,
        ) -> DispatchResult {
            let owner = ensure_signed(origin)?;
            Self::is_paused()?;
            Self::do_owner_set_matrix_voting_parameters(owner, subnet_id, parameters)
        }

        /// Set inclusive Matrix voting limits. New rounds enforce them; open rounds stay frozen.
        #[pallet::call_index(198)]
        #[pallet::weight(Pallet::<T>::matrix_admin_weight())]
        pub fn set_matrix_voting_bounds(
            origin: OriginFor<T>,
            bounds: MatrixVotingBounds,
        ) -> DispatchResult {
            T::SuperMajorityCollectiveOrigin::ensure_origin(origin)?;
            Self::do_set_matrix_voting_bounds(bounds)
        }
    }

    impl<T: Config> Pallet<T> {
        /// Register a new subnet on the network
        ///
        /// This function creates a new subnet and enters it into the registration phase.
        /// After registration, the subnet must accumulate sufficient nodes and delegate stake
        /// before it can be activated (see `do_activate_subnet`).
        ///
        /// # Arguments
        ///
        /// * `owner` - The account that owns and controls the subnet
        /// * `max_cost` - Maximum registration cost the owner is willing to pay (slippage protection)
        /// * `subnet_registration_data` - Subnet configuration data (see `RegistrationSubnetData`)
        ///
        /// # Registration Requirements
        ///
        /// ## 1. Uniqueness Constraints
        ///
        /// - **Unique Name**: Subnet name must not already exist in `SubnetName` storage
        /// - **Unique Repository**: Repository URL must not already exist in `SubnetRepo` storage
        ///
        /// ## 2. Network Capacity
        ///
        /// - **Max Subnets**: Total registered subnets must be less than `MaxSubnets + 1`
        ///   - Network allows one extra subnet (n+1) to facilitate subnet rotation
        ///   - If exceeded, subnets are removed during epoch preliminaries (see `do_epoch_preliminaries`)
        ///
        /// ## 3. Bootnode Configuration
        ///
        /// - **Non-Empty**: At least one bootnode must be provided
        /// - **Count Limit**: Number of bootnodes must not exceed `MaxBootnodes`
        /// - Bootnodes are P2P network entry points for subnet nodes and overwatchers
        ///
        /// ## 4. Stake Balance Configuration
        ///
        /// ### Minimum Stake Per Node
        /// - Must be >= `MinSubnetMinStake` (network-wide minimum)
        /// - Must be <= `MaxSubnetMinStake` (network-wide maximum)
        /// - This is the minimum stake required for each subnet node
        ///
        /// ### Maximum Stake Per Node
        /// - Must be <= `NetworkMaxStakeBalance` (prevents stake concentration)
        /// - Must be >= minimum stake (logical consistency)
        ///
        /// ## 5. Delegate Stake Rewards Configuration
        ///
        /// - **Percentage Range**: Must be between `MinDelegateStakePercentage` and `MaxDelegateStakePercentage`
        /// - **Percentage Cap**: Must not exceed 100% (`percentage_factor_as_u128()`)
        /// - Determines what percentage of subnet emissions go to delegate stakers vs node operators
        ///
        /// ## 6. Initial Node Operators (Whitelist)
        ///
        /// - **Minimum Count**: Attestation requires three validator identities and enough node allowances;
        ///   Matrix requires enough node allowances for `MinSubnetNodes` nodes,
        ///   which may belong to a single validator identity
        /// - **Registration Slots**: Each coldkey must be allocated at least 1 registration slot
        /// - During registration period, only these coldkeys can register nodes
        /// - Removed upon activation (see `do_activate_subnet`)
        ///
        /// ## 7. Registration Cost (Dynamic Pricing)
        ///
        /// - **Cost Calculation**: Uses `get_current_registration_cost(block)` with:
        ///   - Exponential decay based on time since last registration
        ///   - Alpha parameter for concave decay curve
        ///   - Minimum floor price `MinRegistrationCost`
        /// - **Slippage Protection**: Actual cost must be <= `max_cost` parameter
        /// - **Cost Update**: New cost multiplied by `NewRegistrationCostMultiplier` for next registration
        /// - **Payment**: Cost sent to Treasury, reverts on failure
        ///
        /// # Slot Assignment
        ///
        /// - **Unique Slot**: Each subnet is assigned a unique slot in the epoch schedule using `get_available_subnet_slot()` and `insert_subnet_slot_assignment()`
        /// - **Friendly UID**: Human-readable ID calculated as: `slot - DesignatedEpochSlots + 1`
        /// - **Designated Slots**: The first `NETWORK_DESIGNATED_EPOCH_SLOTS` slots are reserved for:
        ///   - `NETWORK_EPOCH_PRELIMINARIES_SLOT`: Overwatch rollover and epoch preliminaries
        ///   - `NETWORK_OVERWATCH_SETTLEMENT_SLOT`: Pending Overwatch settlement
        ///   - `NETWORK_SUBNET_EMISSION_SLOT`: Global subnet-emission allocation
        ///
        /// # Storage Updates
        ///
        /// The following storage items are initialized:
        ///
        /// - `SubnetsData` - Core subnet metadata (name, repo, description, state, etc.)
        /// - `SubnetOwner` - Owner account
        /// - `SubnetMinStakeBalance` / `SubnetMaxStakeBalance` - Stake limits
        /// - `SubnetDelegateStakeRewardsPercentage` - Reward split configuration
        /// - `NodeRegistrationInitialValidatorIds` - Whitelisted node operators (temporary)
        /// - `SubnetBootnodes` - P2P network entry points
        /// - `SubnetName` / `SubnetRepo` - Reverse lookups for uniqueness
        /// - `SubnetRegistrationEpoch` - Registration timestamp (temporary, removed on activation)
        /// - `TotalSubnetUids` - Incremented to generate unique subnet ID
        ///
        /// # Post-Registration Flow
        ///
        /// After registration, the subnet enters the **Registration Period**:
        ///
        /// 1. **Registration Phase** (`SubnetRegistrationEpochs` duration):
        ///    - Whitelisted coldkeys register nodes
        ///    - Users delegate stake to the subnet
        ///    - Must wait at least `MinSubnetRegistrationEpochs` before activation attempt, but can
        ///      activate after the `MinSubnetRegistrationEpochs` in the registration phase.
        ///
        /// 2. **Enactment Phase** (`SubnetEnactmentEpochs` duration):
        ///    - Grace period after registration phase
        ///    - No new node registrations allowed
        ///    - Delegate staking continues
        ///    - Subnet must activate before this period ends
        ///
        /// 3. **Activation** (see `do_activate_subnet`):
        ///    - Must meet minimum requirements:
        ///      - Sufficient delegate stake (`MinSubnetDelegateStakeBalance`)
        ///      - Minimum node count (`MinSubnetNodes`)
        ///      - Minimum reputation (`MinSubnetReputation`)
        ///    - If requirements not met by end of enactment period, subnet is removed
        ///
        /// # Events
        ///
        /// Emits `SubnetRegistered` event with:
        /// - `owner` - Subnet owner account
        /// - `name` - Subnet name
        /// - `subnet_id` - Unique subnet identifier
        ///
        /// # Errors
        ///
        /// - `SubnetNameExist` - Name already taken
        /// - `SubnetRepoExist` - Repository URL already taken
        /// - `MaxSubnets` - Network at capacity (> MaxSubnets + 1)
        /// - `BootnodesEmpty` - No bootnodes provided
        /// - `TooManyBootnodes` - Exceeds `MaxBootnodes`
        /// - `InvalidSubnetMinStake` - Min stake outside allowed range
        /// - `InvalidSubnetMaxStake` - Max stake exceeds network maximum
        /// - `InvalidSubnetStakeParameters` - Min stake > max stake
        /// - `InvalidMinDelegateStakePercentage` - Delegate percentage out of range
        /// - `InvalidSubnetRegistrationInitialColdkeys` - Invalid whitelist (too few coldkeys or invalid slot counts)
        /// - `CostGreaterThanMaxCost` - Registration cost exceeds slippage tolerance
        /// - `NotEnoughBalanceToRegisterSubnet` - Owner lacks funds
        /// - `CouldNotConvertToBalance` - Balance conversion overflow
        /// - `NoAvailableSlots` - No epoch slots available for assignment
        ///
        #[frame_support::transactional]
        pub fn do_register_subnet(
            owner: T::AccountId,
            max_cost: u128,
            subnet_registration_data: RegistrationSubnetData<T>,
        ) -> DispatchResult {
            // Get total subnets ever
            let subnet_uids: u32 = TotalSubnetUids::<T>::get();

            // Start subnet IDs at one and fail closed once the identifier space is exhausted.
            // Saturation here would reuse `u32::MAX`, overwrite its forward slot lookup, and
            // leave the former reverse slot assignment behind.
            let subnet_id = subnet_uids
                .checked_add(1)
                .ok_or(Error::<T>::SubnetIdExhausted)?;

            Self::ensure_subnet_registration_allowed(&owner, subnet_id)?;
            Self::ensure_subnet_registration_metadata_bounded(&subnet_registration_data)?;
            Self::ensure_consensus_mechanism_supported(
                subnet_registration_data.consensus_mechanism,
            )?;

            // Ensure name is unique
            ensure!(
                !SubnetName::<T>::contains_key(&subnet_registration_data.name),
                Error::<T>::SubnetNameExist
            );

            // Ensure there aren't max+1 subnets already registered
            // Network allows n+1 subnets
            // See `do_epoch_preliminaries` to learn how subnets are removed if
            // maximum subnets is exceeded
            ensure!(
                TotalSubnets::<T>::get()
                    < MaxSubnets::<T>::get().saturating_add(SUBNET_ROTATION_ALLOWANCE),
                Error::<T>::MaxSubnets
            );

            // Ensure name is unique
            ensure!(
                !SubnetRepo::<T>::contains_key(&subnet_registration_data.repo),
                Error::<T>::SubnetRepoExist
            );

            // Ensure bootnodes is not empty
            ensure!(
                !subnet_registration_data.bootnodes.is_empty(),
                Error::<T>::BootnodesEmpty
            );

            ensure!(
                subnet_registration_data.bootnodes.len() as u32 <= MaxBootnodes::<T>::get(),
                Error::<T>::TooManyBootnodes
            );

            for bootnode in &subnet_registration_data.bootnodes {
                let multiaddr: &[u8] = &bootnode.1;

                Self::do_verify_multiaddr(multiaddr)?;

                let peer_id = &bootnode.0;
                ensure!(
                    Self::validate_peer_id(&peer_id),
                    Error::<T>::InvalidBootnodePeerId
                );
            }

            // Min stake must be between min-max min stake allowable
            ensure!(
                subnet_registration_data.min_stake >= MinSubnetMinStake::<T>::get()
                    && subnet_registration_data.min_stake <= MaxSubnetMinStake::<T>::get(),
                Error::<T>::InvalidSubnetMinStake
            );

            // Max stake must be below the network max
            ensure!(
                subnet_registration_data.max_stake <= NetworkMaxStakeBalance::<T>::get(),
                Error::<T>::InvalidSubnetMaxStake
            );

            // Min stake must be less than or equal to max stake
            ensure!(
                subnet_registration_data.min_stake <= subnet_registration_data.max_stake,
                Error::<T>::InvalidSubnetStakeParameters
            );

            ensure!(
                subnet_registration_data.delegate_stake_percentage
                    >= MinDelegateStakePercentage::<T>::get()
                    && subnet_registration_data.delegate_stake_percentage
                        <= MaxDelegateStakePercentage::<T>::get()
                    && subnet_registration_data.delegate_stake_percentage
                        <= Self::percentage_factor_as_u128(),
                Error::<T>::InvalidMinDelegateStakePercentage
            );

            // Node population and Attestation identity quorum are separate requirements.
            let initial_node_slots = subnet_registration_data
                .initial_validators
                .values()
                .fold(0u32, |total, slots| total.saturating_add(*slots));
            let enough_identities = subnet_registration_data.consensus_mechanism
                == ConsensusMechanism::Matrix
                || Self::has_minimum_consensus_validator_identity_set(
                    subnet_registration_data.initial_validators.len() as u32,
                );
            ensure!(
                subnet_registration_data
                    .initial_validators
                    .values()
                    .all(|&value| value >= 1)
                    && initial_node_slots >= MinSubnetNodes::<T>::get()
                    && enough_identities,
                Error::<T>::InvalidSubnetRegistrationInitialColdkeys
            );

            let block: u32 = Self::get_current_block_as_u32();
            let cost = Self::get_current_registration_cost(block);

            ensure!(max_cost >= cost, Error::<T>::CostGreaterThanMaxCost);

            let cost_as_balance = if cost > 0 {
                let cost_as_balance = match Self::u128_to_balance(cost) {
                    Some(balance) => balance,
                    None => return Err(Error::<T>::CouldNotConvertToBalance.into()),
                };

                // Ensure user has the funds, give accurate information on errors
                ensure!(
                    Self::can_remove_balance_from_coldkey_account(&owner, cost_as_balance),
                    Error::<T>::NotEnoughBalanceToRegisterSubnet
                );

                Some(cost_as_balance)
            } else {
                None
            };

            let slot = Self::get_available_subnet_slot()?;
            let friendly_uid = slot.saturating_sub(T::DesignatedEpochSlots::get()) + 1;

            if let Some(cost_as_balance) = cost_as_balance {
                // Send funds to Treasury and revert if failed
                Self::send_to_treasury(&owner, cost_as_balance)?;
            }

            Self::update_last_registration_cost(cost, block);

            // Increase total subnets. This is used for unique Subnet IDs
            TotalSubnetUids::<T>::put(subnet_id);

            Self::insert_subnet_slot_assignment(subnet_id, slot);

            SubnetIdFriendlyUid::<T>::insert(subnet_id, friendly_uid);
            FriendlyUidSubnetId::<T>::insert(friendly_uid, subnet_id);

            let subnet_data = SubnetData {
                id: subnet_id,
                friendly_id: friendly_uid,
                name: subnet_registration_data.name,
                repo: subnet_registration_data.repo,
                description: subnet_registration_data.description,
                misc: subnet_registration_data.misc,
                consensus_mechanism: subnet_registration_data.consensus_mechanism,
                state: SubnetState::Registered,
                consensus_eligible_from_subnet_epoch: None,
            };

            // Store subnet data
            SubnetsData::<T>::insert(subnet_id, &subnet_data);
            SubnetNetFlows::<T>::insert(
                subnet_id,
                SubnetNetFlow {
                    epoch: Self::get_current_block_as_u32() / T::EpochLength::get().max(1),
                    ..Default::default()
                },
            );
            SubnetDelegateStakeEmas::<T>::insert(
                subnet_id,
                SubnetDelegateStakeEma {
                    last_updated_block: Self::get_current_block_as_u32(),
                    ..Default::default()
                },
            );

            // Store owner
            SubnetOwner::<T>::insert(subnet_id, &owner);

            // Store the stake balance range
            SubnetMinStakeBalance::<T>::insert(subnet_id, subnet_registration_data.min_stake);
            SubnetMaxStakeBalance::<T>::insert(subnet_id, subnet_registration_data.max_stake);

            // Add delegate state ratio
            SubnetDelegateStakeRewardsPercentage::<T>::insert(
                subnet_id,
                subnet_registration_data.delegate_stake_percentage,
            );

            // Store whitelisted coldkeys for registration period
            NodeRegistrationInitialValidatorIds::<T>::insert(
                subnet_id,
                subnet_registration_data.initial_validators,
            );

            // Add bootnodes
            SubnetBootnodes::<T>::insert(subnet_id, subnet_registration_data.bootnodes);

            // Store unique name
            SubnetName::<T>::insert(&subnet_data.name, subnet_id);
            SubnetRepo::<T>::insert(&subnet_data.repo, subnet_id);
            // Update latest registration epoch for all subnets
            // This is used for one subnet per registration phase

            // Store registration epoch temporarily
            // This is removed on activation
            SubnetRegistrationEpoch::<T>::insert(subnet_id, Self::get_current_epoch_as_u32());

            TotalSubnets::<T>::mutate(|total| *total = total.saturating_add(1));

            Self::deposit_event(Event::SubnetRegistered {
                owner: owner,
                name: subnet_data.name,
                subnet_id: subnet_id,
            });

            Ok(())
        }

        pub fn do_activate_subnet(subnet_id: u32) -> DispatchResultWithPostInfo {
            let mut weight = Weight::zero();
            let db_weight = T::DbWeight::get();

            let subnet = match SubnetsData::<T>::try_get(subnet_id) {
                Ok(subnet) => subnet,
                Err(()) => return Err(Error::<T>::InvalidSubnetId.into()),
            };
            weight = weight.saturating_add(db_weight.reads(1));

            ensure!(
                subnet.state == SubnetState::Registered,
                Error::<T>::SubnetActivatedAlready
            );

            let epoch: u32 = Self::get_current_epoch_as_u32();

            // SubnetRegistrationEpoch
            weight = weight.saturating_add(db_weight.reads(1));

            let past_min_registration_epochs =
                if let Ok(registered_epoch) = SubnetRegistrationEpoch::<T>::try_get(subnet_id) {
                    let min_epochs = MinSubnetRegistrationEpochs::<T>::get();
                    // MinSubnetRegistrationEpochs
                    weight = weight.saturating_add(db_weight.reads(1));
                    let min_registration_epoch = registered_epoch.saturating_add(min_epochs);
                    min_registration_epoch <= epoch
                } else {
                    false
                };

            // --- Minimum registration epochs not met yet
            // This is the period within the registration period where the subnet CANNOT attempt to activate yet
            // Note: There can be a minimum registration epochs that must be met before the subnet can attempt to activate
            //       This is always less than the registration phase period (see `is_subnet_registering`)
            ensure!(
                past_min_registration_epochs,
                Error::<T>::MinSubnetRegistrationEpochsNotMet
            );

            // If in the registration period
            let in_registration_period =
                Self::is_subnet_registering(subnet_id, subnet.state, epoch);

            // Can subnet activate:
            // - Min delegate stake
            // - Min node count
            let (can_subnet_be_active, reason) = Self::can_subnet_be_active(subnet_id);

            // If in the enactment period
            let in_enactment_period = Self::is_subnet_in_enactment(subnet_id, subnet.state, epoch);

            // Case 1: Outside all valid periods (passed enactment period)
            if !in_registration_period && !in_enactment_period {
                weight = weight.saturating_add(Self::do_remove_subnet(
                    subnet_id,
                    SubnetRemovalReason::EnactmentPeriod,
                ));
                // The declared benchmark covers this worst-case removal branch. Do not refund to
                // the manual accumulator, which omits proof-size and variable-prefix costs.
                return Ok(None.into());
            }

            // Case 2: Can't activate while in registration period
            // We allow them to attempt to activate without removing the subnet
            if !can_subnet_be_active && in_registration_period {
                return Err(Error::<T>::SubnetActivationConditionsNotMetYet.into());
            }

            // Case 3: During enactment, only a delegate-stake shortfall is retryable.
            if let (true, Some(removal_reason)) =
                (!can_subnet_be_active && in_enactment_period, reason.clone())
            {
                // Reputation and node count are checked before delegation, so this reason
                // means only funding is missing. Delegators can still fund the subnet here.
                if removal_reason == SubnetRemovalReason::MinSubnetDelegateStake {
                    return Err(Error::<T>::SubnetActivationConditionsNotMetYet.into());
                }
                weight = weight.saturating_add(Self::do_remove_subnet(subnet_id, removal_reason));
                return Ok(None.into());
            }

            // Case 4: Can activate (implicit: can_subnet_be_active = true, in valid period)

            // ===============
            // Gauntlet passed
            // ===============

            // --- Activate subnet
            SubnetsData::<T>::try_mutate(subnet_id, |maybe_params| -> DispatchResult {
                let params = maybe_params.as_mut().ok_or(Error::<T>::InvalidSubnetId)?;
                params.state = SubnetState::Active;
                // Preserve the activation policy of starting at the subnet slot in the next
                // general epoch. At that assigned slot the phase-aware subnet label is identical.
                params.consensus_eligible_from_subnet_epoch = Some(epoch.saturating_add(1));
                Ok(())
            })?;

            TotalActiveSubnets::<T>::mutate(|n: &mut u32| *n += 1);

            // --- Remove SubnetRegistrationEpoch as it is no longer required
            // Used in:
            //  - do_epoch_preliminaries
            //  - is_subnet_registering
            //  - is_subnet_in_enactment
            SubnetRegistrationEpoch::<T>::remove(subnet_id);

            // --- Remove registration whitelist
            NodeRegistrationInitialValidatorIds::<T>::remove(subnet_id);
            InitialValidatorData::<T>::remove(subnet_id);

            // --- Set most recent block
            LastSubnetDelegateStakeRewardsUpdate::<T>::insert(
                subnet_id,
                Self::get_current_block_as_u32(),
            );

            // --- Set most recent activation epoch
            PrevSubnetActivationEpoch::<T>::set(epoch);

            // SubnetsData | TotalActiveSubnets | SubnetRegistrationEpoch |
            // NodeRegistrationInitialValidatorIds | InitialValidatorData |
            // LastSubnetDelegateStakeRewardsUpdate | PrevSubnetActivationEpoch
            weight = weight.saturating_add(db_weight.writes(7));
            // SubnetsData | TotalActiveSubnets
            weight = weight.saturating_add(db_weight.reads(2));

            Self::deposit_event(Event::SubnetActivated {
                subnet_id: subnet_id,
            });

            Ok(None.into())
        }

        /// Try to remove a subnet from an immutable `SubnetsData` snapshot.
        ///
        /// This is called only by `do_epoch_preliminaries`. Snapshot IDs are unique and remain
        /// present until their own removal attempt, so a fully admitted call removes exactly one
        /// subnet. A weight-admission failure leaves the subnet unchanged for a later pass.
        pub(crate) fn try_do_remove_subnet(
            weight_meter: &mut WeightMeter,
            subnet_id: u32,
            reason: SubnetRemovalReason,
        ) -> SubnetRemovalOutcome {
            // Scalar counters bound live-node prefixes. Reserve the bounded residual queue scan
            // separately before selecting the additional metadata cleanup weight.
            let selector_weight = T::DbWeight::get()
                .reads(3)
                .saturating_add(Self::node_metadata_cleanup_queue_weight());
            if !weight_meter.can_consume(selector_weight) {
                return SubnetRemovalOutcome::Deferred;
            }
            weight_meter.consume(selector_weight);

            let admitted_nodes = TotalAdmittedSubnetNodes::<T>::get(subnet_id);
            let target_nodes = TotalSubnetNodes::<T>::get(subnet_id);
            let overwatch_nodes = TotalOverwatchNodes::<T>::get();

            let a = admitted_nodes.clamp(1, T::MaxSubnetNodesUpperBound::get());
            let r = target_nodes
                .saturating_sub(admitted_nodes)
                .clamp(1, T::MaxRegisteredNodesUpperBound::get());
            let o = overwatch_nodes.clamp(1, T::MaxOverwatchNodesUpperBound::get());
            let step_weight = T::WeightInfo::do_remove_subnet(a, r, o)
                .saturating_add(Self::matrix_configuration_cleanup_weight())
                .saturating_add(Self::subnet_residual_metadata_cleanup_weight(subnet_id))
                .saturating_add(
                    T::WeightInfo::do_remove_registered_subnet_initial_validator_cleanup(),
                )
                .saturating_add(Self::pending_node_removal_marker_clear_weight());

            if !weight_meter.can_consume(step_weight) {
                return SubnetRemovalOutcome::Deferred;
            }

            let _ = Self::do_remove_subnet(subnet_id, reason);
            // Consume the same generated reservation used for admission. The manual cleanup
            // accumulator does not model proof size and must never replace benchmarked weight.
            weight_meter.consume(step_weight);
            SubnetRemovalOutcome::Removed
        }

        /// Remove a subnet and clean up its subnet-keyed storage.
        ///
        /// This function permanently removes a subnet from the network. Subnet-keyed records are
        /// removed immediately with bounded prefix clears. Validator and Overwatch forward indexes
        /// are repaired lazily by their owner on the next relevant node operation, avoiding global
        /// scans in the removal path.
        ///
        /// # Arguments
        ///
        /// * `subnet_id` - The unique identifier of the subnet to remove
        /// * `reason` - The reason for removal (see `SubnetRemovalReason`)
        ///
        /// # Removal Reasons
        ///
        /// ## Activation-Related Removals
        ///
        /// - **`EnactmentPeriod`**: Subnet owner missed the activation deadline (passed enactment period end)
        /// - **`MinReputation`**: Subnet failed to maintain minimum reputation requirement
        /// - **`MinSubnetNodes`**: Subnet failed to meet minimum node count (typically 3)
        ///
        /// Delegate-stake shortfalls alone are retryable until the enactment deadline.
        ///
        /// ## Operational Removals
        ///
        /// - **`NotInConsensus`**: Subnet consistently failed to achieve consensus
        /// - **`LessThanMinNodes`**: Admitted node count dropped below minimum threshold
        /// - **`ValidatorProposalAbsent`**: Validator failed to submit proposals consistently
        ///
        /// ## Governance Removals
        ///
        /// - **`Owner`**: Subnet owner chose to remove their subnet
        /// - **`Collective`**: Governance collective voted to remove the subnet
        ///
        /// # Removal Process
        ///
        /// The subnet is removed in the following order:
        ///
        /// ## 1. Core Subnet Data (6 items)
        ///
        /// - `SubnetsData` - Core metadata (name, repo, description, state, etc.)
        /// - `SubnetName` - Reverse lookup by name (uniqueness constraint)
        /// - `SubnetRepo` - Reverse lookup by repository URL (uniqueness constraint)
        /// - `SubnetOwner` - Subnet owner account
        /// - `PendingSubnetOwner` - Pending ownership transfer (if any)
        /// - `SubnetRegistrationEpoch` - Registration timestamp (if still registered)
        ///
        /// ## 2. Subnet Configuration Parameters (28 items)
        ///
        /// ### Operational Parameters
        /// - `ChurnLimit` - Maximum nodes that can enter/exit per epoch
        /// - `ChurnLimitMultiplier` - Churn limit scaling factor
        /// - `SubnetNodeQueueEpochs` - Epochs nodes must wait in queue
        /// - `PendingSubnetNodeQueueEpochs` - Scheduled queue-duration update
        /// - `ProbationRounds` - Qualifying inclusions required for promotion
        /// - `QueueImmunityEpochs` - Protection period for queued nodes
        /// - `MaxRegisteredNodes` - Maximum registration-queue length
        /// - `TargetNodeRegistrationsPerEpoch` - Target registration rate
        /// - `NodeBurnRateAlpha` - Registration cost decay parameter
        /// - `CurrentNodeBurnRate` - Current dynamic registration cost
        /// - `NodeRegistrationsThisEpoch` - Tracking counter for this epoch
        ///
        /// ### Stake Configuration
        /// - `SubnetMinStakeBalance` - Minimum stake per node
        /// - `SubnetMaxStakeBalance` - Maximum stake per node
        /// - `SubnetDelegateStakeRewardsPercentage` - Delegate reward split
        /// - `LastSubnetDelegateStakeRewardsUpdate` - Last reward distribution timestamp
        /// - `SubnetRewardCapacitor` - Undistributed consensus reward allocation
        ///
        /// ### Registration Data (Temporary)
        /// - `NodeRegistrationInitialValidatorIds` - Whitelisted node operators
        /// - `InitialValidatorData` - Registration tracking data
        ///
        /// ### Network Configuration
        /// - `SubnetBootnodes` - P2P network entry points
        /// - `SubnetBootnodeAccess` - Accounts allowed to update bootnodes
        ///
        /// ### Reputation System
        /// - `SubnetReputation` - Overall subnet reputation score
        /// - `MinSubnetNodeReputation` - Minimum required node reputation
        /// - `SubnetNodeMinWeightDecreaseReputationThreshold` - Weight threshold for penalties
        /// - `SubnetReputationFactorSchedules` - Current and pending node reputation factors
        ///
        /// ## 3. Subnet Identifiers (2 items)
        ///
        /// - `SubnetIdFriendlyUid` - Human-readable ID mapping
        /// - `FriendlyUidSubnetId` - Reverse lookup for friendly ID
        ///
        /// ## 4. Slot Assignment (3 items via `free_slot_of_subnet`)
        ///
        /// - `SubnetSlot` - Assigned epoch slot
        /// - `SlotAssignment` - Reverse lookup (slot → subnet)
        /// - `AssignedSlots` - Set of currently assigned slots (freed for reuse)
        ///
        /// ## 5. Active Subnet Counter
        ///
        /// - `TotalActiveSubnets` - Decremented if subnet was in Active state
        ///
        /// ## 6. All Node Data (via `clean_subnet_nodes`)
        ///
        /// Removes all subnet node data including:
        /// - `SubnetNodesData` - All node metadata (cleared via prefix)
        /// - `QueuedSubnetNodesData` - Registration data (cleared via prefix)
        /// - `TotalAdmittedSubnetNodes` - Admitted node counter
        /// - `TotalSubnetNodes` - Total node counter
        /// - `TotalSubnetNodeUids` - Node ID counter
        /// - `TotalAdmittedNodes` - Global admitted node counter (decremented)
        /// - `PeerIdSubnetNodeId` - Peer ID mappings (cleared via prefix)
        /// - `BootnodePeerIdSubnetNodeId` - Bootnode peer mappings (cleared via prefix)
        /// - `ClientPeerIdSubnetNodeId` - Client peer mappings (cleared via prefix)
        /// - `MultiaddrSubnetNodeId` - Bootnode node mappings (cleared via prefix)
        /// - `UniqueParamSubnetNodeId` - Unique parameter tracking (cleared via prefix)
        /// - `SubnetNodeIdHotkey` - Reverse hotkey mappings (cleared via prefix)
        /// - `SubnetNodeReputation` - Individual node reputations (cleared via prefix)
        /// - `SubnetNodeProbationProgress` - Inclusion streaks (cleared via prefix)
        /// - `SubnetElectedValidator` - Historical validator election results are preserved
        /// - `NodeElectionSlotIndex` - Slot index mappings (cleared via prefix)
        /// - `SubnetNodeElectionSlots` - Election slot arrays
        /// - `SubnetNodeQueue` - Node queue
        /// - `TotalElectableNodes` - Global electable node counter (decremented)
        /// - `TotalSubnetElectableNodes` - Subnet electable node counter
        ///
        /// # Important: Data NOT Removed
        ///
        /// ## Consensus Submission Data (Preserved)
        ///
        /// - **`SubnetConsensusSubmission` and `SubnetElectedValidator`**: Historical consensus
        ///   and election data are **NOT** removed
        ///   - Preserves consensus history for auditing and analysis
        ///   - Does not impact blockchain logic for active subnets
        ///   - Can be queried for historical subnet performance
        ///
        /// ## Stake Data (Preserved - User Action Required)
        ///
        /// - **Node Stake Balances**: Individual node stakes are NOT automatically removed
        ///   - Node operators must call `remove_stake()` to reclaim stake
        ///   - Stake remains locked until manually unstaked
        ///   - Enters unbonding period upon unstaking
        ///
        /// - **Delegate Stake Balances**: Delegate stakes are NOT automatically removed
        ///   - Delegate stakers must call `remove_account_delegate_stake()` to reclaim stake
        ///   - Important: No rewards will be earned after subnet removal
        ///   - Users should monitor for subnet removals and unstake promptly
        ///
        /// ## Owner-Local Forward Indexes (Lazily Repaired)
        ///
        /// - `ValidatorSubnetNodes`, `TotalValidatorNodes`, and validator allocation weights are
        ///   repaired when that validator next registers or manually removes one of their nodes.
        /// - `OverwatchNodeIndex` is repaired when that Overwatch node next updates a peer ID.
        /// - Their subnet-keyed reverse indexes are removed immediately above, so retained forward
        ///   entries cannot participate in live subnet logic.
        ///
        /// - **Account Mappings**: Some account-related storage persists
        ///   - `HotkeyOwner` - Hotkey ownership records
        ///   - `NodeSubnetStake` - Stake balances by account
        ///   - `TotalSubnetStake` - Total stake counters
        ///   - Cleaned up when stake is removed to zero
        ///
        /// # Weight Calculation
        ///
        /// This function carefully accounts for database operations:
        ///
        /// - **Lifecycle Lookup**: 1 read (`SubnetsData`)
        /// - **Keyed Cleanup**: +1 read, +50 writes (49 removals plus
        ///   `SubnetIdFriendlyUid::take`)
        /// - **Conditional Writes**: +1 (`FriendlyUidSubnetId` if a friendly ID exists)
        /// - **Slot Cleanup**: +2 reads, +3 writes (via `free_slot_of_subnet`)
        /// - **Active Counter**: +1 read, +1 write (if subnet was active)
        /// - **Total Counter**: +1 read, +1 write (`TotalSubnets`)
        /// - **Node Cleanup**: Variable (see `clean_subnet_nodes` - scales with node count)
        ///
        /// Fixed storage weight before event and node cleanup is 5 reads and 54 writes, plus the
        /// conditional friendly-ID write and, for active subnets, 1 read and 1 write.
        ///
        /// # Events
        ///
        /// Emits `SubnetDeactivated` event with:
        /// - `subnet_id` - The removed subnet identifier
        /// - `reason` - The reason for removal (see `SubnetRemovalReason`)
        ///
        /// # Errors
        ///
        /// This function does not return errors. If the subnet doesn't exist, it returns
        /// early with minimal weight accounting (1 read). This is safe because:
        /// - Called from contexts that already validated subnet existence
        /// - Idempotent - safe to call multiple times
        /// - Weight is always returned for proper accounting
        ///
        /// # Usage Contexts
        ///
        /// This function is called from several contexts:
        ///
        /// ## Manual Removal (Immediate)
        ///
        /// ### 1. Owner Removal
        /// - **Path**: `owner_deactivate_subnet` extrinsic → `do_owner_deactivate_subnet` → `do_remove_subnet`
        /// - **Who**: Subnet owner only
        /// - **Reason**: `SubnetRemovalReason::Owner`
        /// - **When**: Any time owner chooses to shut down their subnet
        ///
        /// ### 2. Collective/Governance Removal
        /// - **Path**: `collective_remove_subnet` extrinsic → `do_collective_remove_subnet` → `do_remove_subnet`
        /// - **Who**: Governance collective (requires vote/approval)
        /// - **Reason**: `SubnetRemovalReason::Collective`
        /// - **When**: Governance decides subnet should be removed (e.g., malicious behavior, policy violation)
        ///
        /// ## Automatic Removal via Activation Process
        ///
        /// ### 3. Activation Failure During Enactment
        /// - **Path**: `activate_subnet` extrinsic → `do_activate_subnet` → `do_remove_subnet`
        /// - **Who**: Called by owner attempting to activate
        /// - **Reason**: `SubnetRemovalReason::MinReputation` or `MinSubnetNodes`
        /// - **When**: Owner attempts activation during enactment but reputation or node count is insufficient
        /// - **Exception**: A delegate-stake shortfall alone returns `SubnetActivationConditionsNotMetYet`
        ///   and preserves the subnet for funding and retry before expiry.
        ///
        /// ### 4. Missed Activation Deadline
        /// - **Path**: `activate_subnet` extrinsic → `do_activate_subnet` → `do_remove_subnet`
        /// - **Who**: Called by owner attempting to activate
        /// - **Reason**: `SubnetRemovalReason::EnactmentPeriod`
        /// - **When**: Owner attempts activation after enactment period has expired
        ///
        /// ## Automatic Removal via Epoch Preliminaries
        ///
        /// The `do_epoch_preliminaries` function runs at the start of each epoch and performs
        /// several health checks. Removal is triggered via `try_do_remove_subnet` (which calls
        /// this function with weight metering) in the following scenarios:
        ///
        /// ### 5. Enactment Period - Insufficient Nodes
        /// - **State**: Subnet in `Registered` state, within enactment period
        /// - **Condition**: `TotalAdmittedSubnetNodes < MinSubnetNodes` (typically < 3 nodes)
        /// - **Reason**: `SubnetRemovalReason::MinSubnetNodes`
        /// - **Rationale**: Even in grace period, must maintain minimum node count
        /// - **Note**: Delegate stake is NOT checked during enactment (users can still stake)
        ///
        /// ### 6. Failed to Activate (Post-Enactment)
        /// - **State**: Subnet in `Registered` state, past enactment period
        /// - **Condition**: `epoch > registered_epoch + SubnetRegistrationEpochs + SubnetEnactmentEpochs`
        /// - **Reason**: `SubnetRemovalReason::EnactmentPeriod`
        /// - **Rationale**: Owner failed to activate subnet within allowed time window
        ///
        /// ### 7. Insufficient Delegate Stake (Active Subnets)
        /// - **State**: Subnet in `Active` state
        /// - **Condition**:
        ///   1. `TotalSubnetDelegateStakeBalance` is below `MinSubnetDelegateStakeBalance`
        ///   2. `epoch % DelegateStakeSubnetRemovalInterval == 0` (only on designated epochs)
        /// - **Reason**: `SubnetRemovalReason::MinSubnetDelegateStake`
        /// - **Rationale**: Insufficient community stake support, checked periodically to give time to recover
        /// - **Note**: Not checked every epoch - only on interval epochs to allow recovery time
        ///
        /// ### 8. Low Reputation (Active Subnets)
        /// - **State**: Subnet in `Active` state
        /// - **Condition**: `SubnetReputation < MinSubnetReputation`
        /// - **Reason**: `SubnetRemovalReason::MinReputation`
        /// - **Rationale**: Subnet consistently underperforming or failing health checks
        /// - **Note**: Reputation can be decreased by multiple factors:
        ///   - Low electable node count (decreases reputation but doesn't immediately remove)
        ///   - Consensus failures
        ///   - Validator absence
        ///   - Other runtime logic
        ///
        /// ### 9. Excess Subnets (Lowest Stake Removal)
        /// - **State**: Subnet in `Active` state
        /// - **Condition**:
        ///   1. The immutable pass snapshot initially contains more than `MaxSubnets`, so
        ///      capacity candidates are collected
        ///   2. `epoch % SubnetRemovalCheckInterval == 0` (designated removal epochs)
        ///   3. `epoch >= PrevSubnetActivationEpoch + SubnetRemovalActivationCooldown` (cooldown period)
        ///   4. Successful health removals still leave more than `MaxSubnets`
        ///   5. Subnet has lowest `TotalSubnetDelegateStakeBalance` among all eligible active subnets
        /// - **Reason**: `SubnetRemovalReason::MaxSubnets`
        /// - **Rationale**: Network at capacity, least-supported subnet removed
        /// - **Note**: At most one capacity subnet is removed per eligible pass. A successful
        ///   health removal can make that eviction unnecessary.
        ///
        /// ## Epoch Preliminaries Removal Logic Summary
        ///
        /// ```text
        /// For each subnet:
        ///   IF state == Registered:
        ///     IF in registration period → Skip (no checks)
        ///     IF in enactment period:
        ///       IF admitted_nodes < min → Remove (MinSubnetNodes)
        ///     IF past enactment period → Remove (EnactmentPeriod)
        ///   
        ///   IF state == Active:
        ///     IF delegate_stake < min AND is_dstake_epoch → Remove (MinSubnetDelegateStake)
        ///     IF electable_nodes < min → Decrease reputation (NOT removed)
        ///     IF reputation < min → Remove (MinReputation)
        ///     IF initially_over_capacity AND is_removal_epoch AND can_remove → Track candidate
        ///
        /// IF successful health removals still leave current_count > MaxSubnets:
        ///   Remove at most one tracked subnet with the lowest delegate stake (MaxSubnets)
        /// ```
        ///
        /// # Post-Removal Actions Required
        ///
        /// After a subnet is removed, users must take action:
        ///
        /// 1. **Node Operators**: Call `remove_stake()` to unstake and reclaim funds
        /// 2. **Delegate Stakers**: Call `remove_account_delegate_stake()` to reclaim delegate stake
        /// 3. **Owner**: Can re-register subnet (must pay registration cost again)
        ///
        /// # Notes
        ///
        /// - Removal is **permanent** and **immediate** (no grace period)
        /// - Removed subnet IDs are not reused
        /// - Epoch slot is freed for assignment to new subnets
        /// - Historical consensus data is preserved for analysis
        /// - Total subnet count is decremented; active removals also decrement the active count
        /// - Removal during registration period returns all registration costs (governance decision)
        ///
        pub fn do_remove_subnet(subnet_id: u32, reason: SubnetRemovalReason) -> Weight {
            let mut weight = Weight::zero();
            let db_weight = T::DbWeight::get();

            weight = weight.saturating_add(db_weight.reads(1));
            let subnet = match SubnetsData::<T>::try_get(subnet_id) {
                Ok(subnet) => subnet,
                Err(()) => return weight,
            };

            // Remove unique name
            SubnetName::<T>::remove(&subnet.name);
            SubnetRepo::<T>::remove(&subnet.repo);
            // Remove subnet data
            SubnetsData::<T>::remove(subnet_id);

            // Remove owner elements
            SubnetOwner::<T>::remove(subnet_id);
            PendingSubnetOwner::<T>::remove(subnet_id);

            SubnetRegistrationEpoch::<T>::remove(subnet_id);

            // Subnet parameters
            ChurnLimit::<T>::remove(subnet_id);
            ChurnLimitMultiplier::<T>::remove(subnet_id);
            SubnetNodeQueueEpochs::<T>::remove(subnet_id);
            PendingSubnetNodeQueueEpochs::<T>::remove(subnet_id);

            ProbationRounds::<T>::remove(subnet_id);
            PendingProbationRounds::<T>::remove(subnet_id);
            SubnetMinStakeBalance::<T>::remove(subnet_id);
            SubnetMaxStakeBalance::<T>::remove(subnet_id);
            SubnetDelegateStakeRewardsPercentage::<T>::remove(subnet_id);
            PendingSubnetDelegateStakeRewardsPercentage::<T>::remove(subnet_id);
            LastSubnetDelegateStakeRewardsUpdate::<T>::remove(subnet_id);
            NodeRegistrationInitialValidatorIds::<T>::remove(subnet_id);
            InitialValidatorData::<T>::remove(subnet_id);
            MaxRegisteredNodes::<T>::remove(subnet_id);
            TargetNodeRegistrationsPerEpoch::<T>::remove(subnet_id);
            NodeBurnRateAlpha::<T>::remove(subnet_id);
            CurrentNodeBurnRate::<T>::remove(subnet_id);
            QueueImmunityEpochs::<T>::remove(subnet_id);
            PendingQueueImmunityEpochs::<T>::remove(subnet_id);
            SubnetMatrixNodeImmunityEpochs::<T>::remove(subnet_id);
            weight = weight.saturating_add(T::DbWeight::get().writes(1));
            ConsensusValidatorNodeCountDecay::<T>::remove(subnet_id);
            PendingConsensusValidatorNodeCountDecay::<T>::remove(subnet_id);
            LastConsensusValidatorNodeCountDecayUpdate::<T>::remove(subnet_id);
            ConsensusValidatorStakeWeightPower::<T>::remove(subnet_id);
            PendingConsensusValidatorStakeWeightPower::<T>::remove(subnet_id);
            LastConsensusValidatorStakeWeightPowerUpdate::<T>::remove(subnet_id);
            SubnetBootnodeAccess::<T>::remove(subnet_id);
            SubnetBootnodes::<T>::remove(subnet_id);
            SubnetReputation::<T>::remove(subnet_id);
            MinSubnetNodeReputation::<T>::remove(subnet_id);
            PendingMinSubnetNodeReputation::<T>::remove(subnet_id);
            NodeRegistrationsThisEpoch::<T>::remove(subnet_id);
            SubnetNodeMinWeightDecreaseReputationThreshold::<T>::remove(subnet_id);
            PendingSubnetNodeMinWeightDecreaseReputationThreshold::<T>::remove(subnet_id);
            SubnetReputationFactorSchedules::<T>::remove(subnet_id);
            SubnetMatrixReputation::<T>::remove(subnet_id);
            SubnetMatrixVotingParameters::<T>::remove(subnet_id);
            weight = weight.saturating_add(
                T::DbWeight::get()
                    .writes(1)
                    .saturating_add(Weight::from_parts(0, 4_096)),
            );
            if subnet.consensus_mechanism == ConsensusMechanism::Matrix {
                SubnetMatrixServiceReputationFactors::<T>::remove(subnet_id);
                weight = weight.saturating_add(db_weight.writes(1));
            }
            SubnetNetFlows::<T>::remove(subnet_id);
            SubnetDelegateStakeEmas::<T>::remove(subnet_id);
            SubnetRewardCapacitor::<T>::remove(subnet_id);

            if let Some(friendly_uid) = SubnetIdFriendlyUid::<T>::take(subnet_id) {
                FriendlyUidSubnetId::<T>::remove(friendly_uid);
                weight = weight.saturating_add(T::DbWeight::get().writes(1));
            }

            // The cleanup above removes 50 common keyed values, plus Matrix service factors when applicable. `take` additionally reads and removes
            // SubnetIdFriendlyUid; the reverse FriendlyUidSubnetId write remains conditional.
            weight = weight.saturating_add(T::DbWeight::get().reads_writes(1, 51));

            // Remove from slot
            Self::free_slot_of_subnet(subnet_id);
            // Add weight here of `free_slot_of_subnet`
            // reads:
            // AssignedSlots | SubnetSlot (`take`)
            // writes:
            // SubnetSlot | SlotAssignment | AssignedSlots
            weight = weight.saturating_add(T::DbWeight::get().reads_writes(2, 3));

            if subnet.state != SubnetState::Registered {
                // Decrement the active count when removing an activated subnet.
                TotalActiveSubnets::<T>::mutate(|n: &mut u32| n.saturating_dec());
                weight = weight.saturating_add(T::DbWeight::get().reads_writes(1, 1));
            }

            TotalSubnets::<T>::mutate(|total| *total = total.saturating_sub(1));
            weight = weight.saturating_add(T::DbWeight::get().reads_writes(1, 1));

            // Clear the remaining subnet-keyed node and reverse-index state.
            weight = weight.saturating_add(Self::clean_subnet_nodes(subnet_id));

            // Per-epoch consensus history is cleared incrementally with leftover block weight.
            weight = weight.saturating_add(Self::queue_removed_subnet_consensus_history(subnet_id));
            if subnet.consensus_mechanism == ConsensusMechanism::Matrix {
                ConsensusHistoryCleanupQueue::<T>::insert(
                    subnet_id,
                    ConsensusHistoryCleanupStage::Matrix,
                );
                weight = weight.saturating_add(T::DbWeight::get().writes(3));
            }

            Self::deposit_event(Event::SubnetDeactivated {
                subnet_id: subnet_id,
                reason: reason,
            });

            weight
        }

        /// Clear storage whose first key is the removed subnet ID.
        ///
        /// Validator-wide ownership/allocation maps and Overwatch-wide peer maps are deliberately
        /// not scanned here. Validator cleanup runs when that validator next registers or
        /// self-removes a node. `SubnetNodeValidatorId` and node stake remain so owners can
        /// withdraw stake after subnet removal.
        pub fn clean_subnet_nodes(subnet_id: u32) -> Weight {
            // Residual records are not included in live-node counts. Drain and account for
            // them separately before the ordinary bounded prefix clears.
            let residual_weight = Self::cleanup_subnet_residual_metadata(subnet_id);
            let mut weight_acc = WeightAccumulator::<T>::new();

            let removed_subnet_nodes_data =
                SubnetNodesData::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(removed_subnet_nodes_data.unique);

            let queued_subnet_nodes_data_removed =
                QueuedSubnetNodesData::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(queued_subnet_nodes_data_removed.unique);

            let removed_metadata = SubnetNodeMetadata::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(removed_metadata.unique);

            let total_nodes = TotalAdmittedSubnetNodes::<T>::take(subnet_id);
            weight_acc.add_take();

            TotalAdmittedNodes::<T>::mutate(|n: &mut u32| n.saturating_reduce(total_nodes));
            weight_acc.add_mutate();

            let total_subnet_nodes = TotalSubnetNodes::<T>::take(subnet_id);
            weight_acc.add_take();

            TotalNodes::<T>::mutate(|n: &mut u32| n.saturating_reduce(total_subnet_nodes));
            weight_acc.add_mutate();

            let _ = TotalSubnetNodeUids::<T>::remove(subnet_id);
            weight_acc.add_remove();

            let peer_id_subnet_node_id_removed =
                PeerIdSubnetNodeId::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(peer_id_subnet_node_id_removed.unique);

            let bootnode_peer_id_subnet_node_id_removed =
                BootnodePeerIdSubnetNodeId::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(bootnode_peer_id_subnet_node_id_removed.unique);

            let client_peer_id_subnet_node_id_removed =
                ClientPeerIdSubnetNodeId::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(client_peer_id_subnet_node_id_removed.unique);

            let bootnode_subnet_node_id_removed =
                MultiaddrSubnetNodeId::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(bootnode_subnet_node_id_removed.unique);

            let subnet_node_unique_param_removed =
                UniqueParamSubnetNodeId::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(subnet_node_unique_param_removed.unique);

            let subnet_node_is_hotkey_removed =
                SubnetNodeIdHotkey::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(subnet_node_is_hotkey_removed.unique);

            let subnet_node_reputations =
                SubnetNodeReputation::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(subnet_node_reputations.unique);

            let subnet_node_probation_progress_removed =
                SubnetNodeProbationProgress::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(subnet_node_probation_progress_removed.unique);

            let peer_id_overwatch_node_id_removed =
                PeerIdOverwatchNodeId::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(peer_id_overwatch_node_id_removed.unique);

            let node_slot_index_removed =
                NodeElectionSlotIndex::<T>::clear_prefix(subnet_id, u32::MAX, None);
            weight_acc.add_clear_prefix(node_slot_index_removed.unique);

            let electable_nodes = SubnetNodeElectionSlots::<T>::take(subnet_id).len() as u32;
            weight_acc.add_take();

            let _ = SubnetNodeQueue::<T>::take(subnet_id);
            weight_acc.add_take();

            PendingAdmittedNodeRemovals::<T>::remove(subnet_id);
            weight_acc.add_remove();

            PendingQueuedNodeRemovals::<T>::remove(subnet_id);
            weight_acc.add_remove();

            TotalSubnetElectableNodes::<T>::remove(subnet_id);
            weight_acc.add_remove();

            // Sub total electable nodes network wide
            TotalElectableNodes::<T>::mutate(|n| *n = n.saturating_sub(electable_nodes));
            weight_acc.add_mutate();

            let final_weight = weight_acc.finalize().saturating_add(residual_weight);
            final_weight
        }

        pub fn do_remove_subnet_node(subnet_id: u32, subnet_node_id: u32) -> DispatchResult {
            Self::perform_remove_subnet_node(subnet_id, subnet_node_id)?;
            Ok(())
        }

        #[frame_support::transactional]
        pub fn do_register_validator(
            origin: OriginFor<T>,
            hotkey: T::AccountId,
            delegate_reward_rate: u128,
            delegate_account: Option<DelegateAccount<T::AccountId>>,
            identity: Option<IdentityData<T>>,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            ensure!(&coldkey != &hotkey, Error::<T>::ColdkeyMatchesHotkey);

            // Ensure coldkey isn't already registered
            ensure!(
                !ValidatorColdkeyHotkey::<T>::contains_key(coldkey.clone()),
                Error::<T>::NotKeyOwner
            );

            // Ensure hotkey isn't already registered
            ensure!(
                !HotkeyValidatorId::<T>::contains_key(&hotkey),
                Error::<T>::NotKeyOwner
            );

            // The delegate allocation is a split of this validator's already-budgeted node
            // reward. Accepting a rate above 100% (or the configured protocol cap) would let the
            // pool mint more stake than the reward being split.
            ensure!(
                delegate_reward_rate <= Self::percentage_factor_as_u128()
                    && delegate_reward_rate <= MaxDelegateStakePercentage::<T>::get(),
                Error::<T>::InvalidDelegateRewardRate
            );

            if let Some(delegate_account) = &delegate_account {
                // Verify delegate account
                Self::validate_validator_delegate_account(&delegate_account, &hotkey, &coldkey)?;
            }

            let validator_id = TotalValidatorIds::<T>::get()
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;

            // Charge only after validation. KeepAlive preserves the coldkey account;
            // dropping the withdrawal imbalance burns the fee from total issuance.
            let burn_amount =
                Self::u128_to_balance(T::Economics::get().validator_registration_burn)
                    .ok_or(Error::<T>::CouldNotConvertToBalance)?;
            ensure!(
                Self::burn(coldkey.clone(), burn_amount),
                Error::<T>::BalanceBurnError
            );

            TotalValidatorIds::<T>::put(validator_id);

            let validator_data: ValidatorData<T> = ValidatorData {
                id: validator_id,
                hotkey: hotkey.clone(),
                delegate_reward_rate: delegate_reward_rate,
                last_delegate_reward_rate_update: 0,
                delegate_account: delegate_account.clone(),
            };

            ValidatorIdHotkey::<T>::insert(validator_id, hotkey.clone());
            ValidatorsData::<T>::insert(validator_id, validator_data);
            if let Some(identity) = identity {
                ValidatorMetadata::<T>::insert(validator_id, identity);
            }
            ColdkeyValidatorId::<T>::insert(coldkey.clone(), validator_id);
            ValidatorColdkey::<T>::insert(validator_id, coldkey.clone());
            ValidatorColdkeyHotkey::<T>::insert(coldkey.clone(), hotkey.clone());
            HotkeyValidatorId::<T>::insert(hotkey.clone(), validator_id);

            Self::deposit_event(Event::ValidatorRegistered {
                validator_id,
                coldkey,
                hotkey,
                delegate_reward_rate,
                delegate_account,
                burn_amount: T::Economics::get().validator_registration_burn,
            });

            Ok(())
        }

        /// Register a subnet node with the network
        ///
        /// # Arguments
        /// * `origin` - The origin of the transaction
        /// * `validator_id` - The ID of the validator registering the subnet node
        /// * `subnet_id` - The ID of the subnet to register the subnet node to
        /// * `peer_info` - The peer info of the subnet node (optional)
        /// * `bootnode_peer_info` - The bootnode peer info of the subnet node (optional)
        /// * `client_peer_info` - The client peer info of the subnet node (optional)
        /// * `stake_to_be_added` - The amount of stake to be added to the subnet node
        /// * `unique` - The unique identifier of the subnet node (optional)
        /// * `non_unique` - The non-unique identifier of the subnet node (optional)
        /// * `max_burn_amount` - The maximum burn amount of the subnet node
        #[frame_support::transactional]
        pub fn do_register_subnet_node(
            origin: OriginFor<T>,
            validator_id: u32,
            subnet_id: u32,
            hotkey: Option<T::AccountId>,
            peer_info: Option<PeerInfo<T>>,
            bootnode_peer_info: Option<PeerInfo<T>>,
            client_peer_info: Option<PeerInfo<T>>,
            stake_to_be_added: u128,
            unique: Option<NetworkBytes<T>>,
            non_unique: Option<NetworkBytes<T>>,
            max_burn_amount: u128,
        ) -> DispatchResult {
            let coldkey: T::AccountId = ensure_signed(origin.clone())?;

            Self::ensure_canonical_validator_coldkey(&coldkey, validator_id)?;

            // Subnet verifications
            let subnet = match SubnetsData::<T>::try_get(subnet_id) {
                Ok(subnet) => subnet,
                Err(()) => return Err(Error::<T>::InvalidSubnetId.into()),
            };

            // - Get standard epoch to check if subnet can accept registrations
            let epoch: u32 = Self::get_current_epoch_as_u32();

            // If in enactment period, registering is disabled
            // Nodes must enter in the registration period or activation period
            // Once we are in the enactment period, only delegate staking is enabled to reach the qualifications
            ensure!(
                !Self::is_subnet_in_enactment(subnet_id, subnet.state, epoch),
                Error::<T>::SubnetMustBeRegisteringOrActivated
            );

            // - Get subnet epoch to check against node start_epochs
            let subnet_epoch: u32 = Self::get_current_subnet_epoch_as_u32(subnet_id);

            // --- If in registration period, check if there is a whitelist and validator_id is in the whitelist
            //     and if the validator_id hasn't registered too many nodes
            // There must be InitialValidatorData if not active
            // `InitialValidatorData` is removed on activation
            // Note: `InitialValidatorData` is removed on activation
            if subnet.state == SubnetState::Registered {
                // Registered subnets are never open-registration. Treat a removed/empty
                // whitelist as denying registration; otherwise an owner could remove every
                // entry and let arbitrary identities grow `InitialValidatorData` beyond its
                // bounded cleanup domain.
                let initial_validator_data_map =
                    NodeRegistrationInitialValidatorIds::<T>::get(subnet_id)
                        .ok_or(Error::<T>::ValidatorIdNotInWhitelist)?;
                if let Some(&max_registrations) = initial_validator_data_map.get(&validator_id) {
                    let current_registrations = InitialValidatorData::<T>::get(subnet_id)
                        .and_then(|map| map.get(&validator_id).copied())
                        .unwrap_or(0);

                    ensure!(
                        current_registrations < max_registrations,
                        Error::<T>::MaxRegisteredNodes
                    );
                } else {
                    // Validator ID doesn't exist in the mapping
                    return Err(Error::<T>::ValidatorIdNotInWhitelist.into());
                }
            }

            let is_matrix = subnet.consensus_mechanism == ConsensusMechanism::Matrix;
            // Only Attestation uses the registration queue. Matrix admission is bounded
            // by admitted capacity.
            let queued_nodes = if is_matrix {
                Vec::new()
            } else {
                let queued_nodes = SubnetNodeQueue::<T>::get(subnet_id);
                ensure!(
                    (queued_nodes.len() as u32) < MaxRegisteredNodes::<T>::get(subnet_id),
                    Error::<T>::MaxQueuedNodes
                );
                queued_nodes
            };

            if is_matrix && subnet.state == SubnetState::Active {
                let limit = Self::consensus_node_capacity(subnet.consensus_mechanism);
                let admitted = TotalAdmittedSubnetNodes::<T>::get(subnet_id);
                if admitted >= limit {
                    // One replacement must create a slot. A lowered cap below the existing
                    // population does not authorize evicting several nodes per registration.
                    ensure!(admitted == limit, Error::<T>::MaxSubnetNodes);
                    Self::remove_lowest_weight_matrix_node(subnet_id, &subnet, subnet_epoch)?;
                }
            }

            // Replacement must precede ownership/counter reads: the evicted node may belong
            // to this same validator. The enclosing transaction rolls removal back if any
            // later registration check, currency operation or admission fails.
            // Whole-subnet removal leaves validator-wide indexes for owner-local cleanup so it
            // never scans every affected validator from `on_initialize`.
            Self::clean_validator_subnet_nodes(validator_id);

            // Keep every validator-wide ownership/allocation value protocol-bounded.
            let mut validator_subnet_nodes = ValidatorSubnetNodes::<T>::get(validator_id);
            let validator_node_count = TotalValidatorNodes::<T>::get(validator_id);
            ensure!(
                validator_node_count < T::MaxValidatorNodesUpperBound::get(),
                Error::<T>::MaxValidatorNodes
            );
            let validator_has_existing_subnet_nodes = validator_node_count > 0;
            let next_validator_node_count = validator_node_count
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;

            // --- Get node ID without committing it yet
            let subnet_node_id = TotalSubnetNodeUids::<T>::get(subnet_id)
                .checked_add(1)
                .ok_or(Error::<T>::SubnetNodeIdExhausted)?;

            // IDs are monotonic and must never be reused. Check every authoritative position
            // index before accepting funds so a corrupt/regressed counter cannot overwrite a
            // historical owner, stake balance, admitted/queued node, or election-slot entry.
            ensure!(
                !SubnetNodeValidatorId::<T>::contains_key(subnet_id, subnet_node_id)
                    && !NodeSubnetStake::<T>::contains_key(subnet_node_id, subnet_id)
                    && !SubnetNodesData::<T>::contains_key(subnet_id, subnet_node_id)
                    && (is_matrix
                        || !QueuedSubnetNodesData::<T>::contains_key(subnet_id, subnet_node_id))
                    && !SubnetNodeMetadata::<T>::contains_key(subnet_id, subnet_node_id)
                    && !SubnetNodeIdHotkey::<T>::contains_key(subnet_id, subnet_node_id)
                    && !SubnetNodeReputation::<T>::contains_key(subnet_id, subnet_node_id)
                    && (is_matrix
                        || !NodeElectionSlotIndex::<T>::contains_key(subnet_id, subnet_node_id))
                    && !validator_subnet_nodes
                        .get(&subnet_id)
                        .map(|node_ids| node_ids.contains(&subnet_node_id))
                        .unwrap_or(false)
                    && !queued_nodes.iter().any(|node| node.id == subnet_node_id),
                Error::<T>::SubnetNodeIdOccupied
            );

            Self::validate_registration_peer_infos(
                subnet_id,
                &peer_info,
                &bootnode_peer_info,
                &client_peer_info,
            )?;

            // Unique ``unique``
            // [here]
            if let Some(unique_param) = unique.clone() {
                ensure!(
                    !UniqueParamSubnetNodeId::<T>::contains_key(subnet_id, &unique_param),
                    Error::<T>::SubnetNodeUniqueParamTaken
                );
            }

            //
            // Burn fee
            //
            let burn_amount = Self::calculate_burn_amount(subnet_id);
            ensure!(
                burn_amount <= max_burn_amount,
                Error::<T>::MaxBurnAmountExceeded
            );

            ensure!(stake_to_be_added != 0, Error::<T>::InvalidAmount);

            let stake_as_balance = match Self::u128_to_balance(stake_to_be_added) {
                Some(b) => b,
                None => return Err(Error::<T>::CouldNotConvertToBalance.into()),
            };

            let burn_amount_as_balance = match Self::u128_to_balance(burn_amount) {
                Some(b) => b,
                None => return Err(Error::<T>::CouldNotConvertToBalance.into()),
            };

            let node_stake_balance: u128 = NodeSubnetStake::<T>::get(subnet_node_id, subnet_id);
            let next_node_stake_balance = node_stake_balance
                .checked_add(stake_to_be_added)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;

            ensure!(
                next_node_stake_balance >= SubnetMinStakeBalance::<T>::get(subnet_id),
                Error::<T>::MinStakeNotReached
            );

            ensure!(
                next_node_stake_balance <= SubnetMaxStakeBalance::<T>::get(subnet_id),
                Error::<T>::MaxStakeReached
            );

            let total_withdrawal = burn_amount
                .checked_add(stake_to_be_added)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;
            let total_withdrawal_as_balance = match Self::u128_to_balance(total_withdrawal) {
                Some(b) => b,
                None => return Err(Error::<T>::CouldNotConvertToBalance.into()),
            };

            // Precompute every fallible counter/epoch transition before touching currency.
            let classification_epoch = if subnet.state == SubnetState::Registered || is_matrix {
                // Bootstrap admission immediately replaces this with the ordinary subnet epoch.
                // Matrix newcomers can score and earn rewards in the next ordinary subnet epoch.
                subnet_epoch
            } else {
                Self::queue_epoch_at(subnet_id, Self::get_current_block_as_u32())
            };
            let classification_start_epoch = classification_epoch
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;
            let next_total_subnet_nodes = TotalSubnetNodes::<T>::get(subnet_id)
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;
            let next_total_nodes = TotalNodes::<T>::get()
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;
            let next_registrations_this_epoch = NodeRegistrationsThisEpoch::<T>::get(subnet_id)
                .checked_add(1)
                .ok_or(sp_runtime::ArithmeticError::Overflow)?;

            ensure!(
                Self::can_remove_balance_from_coldkey_account(
                    &coldkey,
                    total_withdrawal_as_balance,
                ),
                Error::<T>::NotEnoughBalanceToStake
            );

            let remaining_balance =
                Self::get_coldkey_balance(&coldkey) - total_withdrawal_as_balance;
            ensure!(
                remaining_balance >= T::Currency::minimum_balance(),
                Error::<T>::NotEnoughBalanceToStake
            );

            let block: u32 = Self::get_current_block_as_u32();
            ensure!(
                !Self::exceeds_tx_rate_limit(Self::get_last_tx_block(&coldkey), block),
                Error::<T>::TxRateLimitExceeded
            );

            if subnet.state == SubnetState::Registered {
                // Bootstrap registration keeps its original capacity and validation order.
                ensure!(
                    TotalAdmittedSubnetNodes::<T>::get(subnet_id)
                        < Self::consensus_node_capacity(subnet.consensus_mechanism),
                    Error::<T>::MaxSubnetNodes
                );
            }

            if subnet.state == SubnetState::Registered && !is_matrix {
                ensure!(
                    Self::can_insert_node_into_election_slot(subnet_id, subnet_node_id),
                    Error::<T>::ElectionSlotInsertFail
                );
            }

            // --- Record node registration on this epoch for burn fee calculations
            if burn_amount > 0 {
                ensure!(
                    Self::burn(coldkey.clone(), burn_amount_as_balance),
                    Error::<T>::BalanceBurnError
                );
            }

            ensure!(
                Self::remove_balance_from_coldkey_account(&coldkey, stake_as_balance) == true,
                Error::<T>::BalanceWithdrawalError
            );

            TotalSubnetNodeUids::<T>::insert(subnet_id, subnet_node_id);

            if let Some(peer_info) = &peer_info {
                PeerIdSubnetNodeId::<T>::insert(subnet_id, &peer_info.peer_id, subnet_node_id);

                if let Some(peer_multiaddr) = &peer_info.multiaddr {
                    // Validated in `validate_registration_peer_infos`
                    MultiaddrSubnetNodeId::<T>::insert(subnet_id, &peer_multiaddr, subnet_node_id);
                }
            }

            if let Some(bootnode_peer_info) = &bootnode_peer_info {
                BootnodePeerIdSubnetNodeId::<T>::insert(
                    subnet_id,
                    &bootnode_peer_info.peer_id,
                    subnet_node_id,
                );

                if let Some(bootnode_multiaddr) = bootnode_peer_info.multiaddr.clone() {
                    // Validated in `validate_registration_peer_infos`
                    MultiaddrSubnetNodeId::<T>::insert(
                        subnet_id,
                        &bootnode_multiaddr,
                        subnet_node_id,
                    );
                }
            }

            if let Some(client_peer_info) = &client_peer_info {
                ClientPeerIdSubnetNodeId::<T>::insert(
                    subnet_id,
                    &client_peer_info.peer_id,
                    subnet_node_id,
                );

                if let Some(client_multiaddr) = client_peer_info.multiaddr.clone() {
                    // Validated in `validate_registration_peer_infos`
                    MultiaddrSubnetNodeId::<T>::insert(
                        subnet_id,
                        &client_multiaddr,
                        subnet_node_id,
                    );
                }
            }

            if let Some(unique_param) = unique.clone() {
                UniqueParamSubnetNodeId::<T>::insert(subnet_id, &unique_param, subnet_node_id);
            }

            NodeRegistrationsThisEpoch::<T>::insert(subnet_id, next_registrations_this_epoch);

            SubnetNodeReputation::<T>::insert(
                subnet_id,
                subnet_node_id,
                Self::percentage_factor_as_u128(),
            );

            // --- Register subnet node
            let classification: SubnetNodeClassification = SubnetNodeClassification {
                node_class: if is_matrix {
                    SubnetNodeClass::Active
                } else {
                    SubnetNodeClass::Queued
                },
                start_epoch: classification_start_epoch,
            };

            let subnet_node = SubnetNode {
                id: subnet_node_id,
                validator_id,
                classification,
            };
            let metadata = NodeMetadata::<T> {
                peer_info,
                bootnode_peer_info,
                client_peer_info,
                unique,
                non_unique,
            };
            if !metadata.is_empty() {
                SubnetNodeMetadata::<T>::insert(subnet_id, subnet_node_id, metadata);
            }

            // Increase total subnet nodes
            TotalSubnetNodes::<T>::insert(subnet_id, next_total_subnet_nodes);
            TotalNodes::<T>::put(next_total_nodes);

            SubnetNodeValidatorId::<T>::insert(subnet_id, subnet_node_id, validator_id);
            Self::set_default_validator_node_delegate_stake_weight_for_registration(
                validator_id,
                subnet_id,
                subnet_node_id,
                validator_has_existing_subnet_nodes,
            );

            Self::increase_node_stake(subnet_node_id, subnet_id, stake_to_be_added)?;
            Self::set_last_tx_block(&coldkey, block);

            if subnet.state == SubnetState::Registered {
                // Track the initial validator ID data (number of nodes a validator can register while the subnet
                // is in the registered state)
                InitialValidatorData::<T>::mutate(subnet_id, |maybe_map| {
                    let map = maybe_map.get_or_insert_with(BTreeMap::new);
                    map.entry(validator_id)
                        .and_modify(|count| *count += 1)
                        .or_insert(1);
                });

                Self::perform_admit_subnet_node(subnet_id, subnet.state, subnet_node, subnet_epoch)
                    .map_err(|e| e)?;
            } else if is_matrix {
                // Matrix membership needs no election index. The next round enables
                // scoring, assessment and rewards together from admitted storage.
                SubnetNodesData::<T>::insert(subnet_id, subnet_node_id, &subnet_node);
                TotalAdmittedSubnetNodes::<T>::mutate(subnet_id, |n| *n += 1);
                TotalAdmittedNodes::<T>::mutate(|n| *n += 1);
                Self::deposit_event(Event::SubnetNodeAdmitted {
                    subnet_id,
                    subnet_node_id,
                });
            } else {
                // Insert QueuedSubnetNodesData
                QueuedSubnetNodesData::<T>::insert(subnet_id, subnet_node_id, &subnet_node);

                // Update the queue to include the node
                SubnetNodeQueue::<T>::mutate(subnet_id, |nodes| {
                    nodes.push(subnet_node.clone());
                });
            }

            validator_subnet_nodes
                .entry(subnet_id)
                .or_insert_with(BTreeSet::new)
                .insert(subnet_node_id);
            ValidatorSubnetNodes::<T>::insert(validator_id, validator_subnet_nodes);
            TotalValidatorNodes::<T>::insert(validator_id, next_validator_node_count);

            if let Some(node_hotkey) = &hotkey {
                SubnetNodeIdHotkey::<T>::insert(subnet_id, subnet_node_id, node_hotkey);
            }

            Self::deposit_event(Event::SubnetNodeRegistered {
                subnet_id,
                subnet_node_id,
                validator_id,
                coldkey,
                hotkey,
                stake: stake_to_be_added,
                burn_amount,
            });

            Ok(())
        }

        pub fn perform_admit_subnet_node(
            subnet_id: u32,
            subnet_state: SubnetState,
            mut subnet_node: SubnetNode,
            subnet_epoch: u32,
        ) -> DispatchResult {
            // Both mechanisms enforce their admitted-node capacity.
            ensure!(
                TotalAdmittedSubnetNodes::<T>::get(subnet_id)
                    < Self::subnet_node_capacity(subnet_id),
                Error::<T>::MaxSubnetNodes
            );

            // Admission validates capacity and lifecycle, plus Attestation election insertion.
            ensure!(
                Self::do_admit_subnet_node(
                    &mut WeightMeter::new(),
                    subnet_id,
                    subnet_state,
                    subnet_node,
                    subnet_epoch,
                    false
                ),
                Error::<T>::ElectionSlotInsertFail
            );

            Ok(())
        }

        /// Admit a queued node into subnet capacity as Probation, or a bootstrap registration
        /// directly as Active. Only Attestation bootstrap admission inserts an election slot here.
        /// Queue admission preserves maturity/churn controls in the caller and respects quarantine.
        /// Increments admitted-population counters and emits SubnetNodeAdmitted.
        /// Returns false when the operation cannot be admitted or the lifecycle is invalid.
        pub fn do_admit_subnet_node(
            weight_meter: &mut WeightMeter,
            subnet_id: u32,
            subnet_state: SubnetState,
            mut subnet_node: SubnetNode,
            subnet_epoch: u32,
            queue: bool,
        ) -> bool {
            let db_weight = T::DbWeight::get();
            if weight_meter
                .try_consume(Self::admission_capacity_read_weight())
                .is_err()
            {
                return false;
            }
            let Some(subnet) = SubnetsData::<T>::get(subnet_id) else {
                return false;
            };
            if subnet.state != subnet_state
                || TotalAdmittedSubnetNodes::<T>::get(subnet_id)
                    >= Self::consensus_node_capacity(subnet.consensus_mechanism)
            {
                return false;
            }

            // Admission is valid only for bootstrap registration in a Registered subnet
            // or queue processing in an Active subnet.
            if subnet_state == SubnetState::Registered && queue
                || subnet_state == SubnetState::Active && !queue
                || queue && subnet.consensus_mechanism == ConsensusMechanism::Matrix
            {
                return false;
            }

            // Logical quarantine is sufficient to prevent admission even when physical cleanup
            // did not fit in this subnet's slot. The queue settlement path normally dequeues the
            // node immediately; this guard keeps the invariant explicit for every caller.
            if queue {
                let pending_lookup_weight = db_weight
                    .reads(1)
                    .saturating_add(Self::pending_subnet_node_removal_proof_weight());
                if !weight_meter.can_consume(pending_lookup_weight) {
                    return false;
                }
                weight_meter.consume(pending_lookup_weight);
                if PendingQueuedNodeRemovals::<T>::get(subnet_id).contains(&subnet_node.id) {
                    return false;
                }
            }

            // Total reads: 4, Total writes: 4
            // Reads/Writes: QueuedSubnetNodesData(take), TotalAdmittedSubnetNodes(mutate), TotalAdmittedNodes(mutate)
            // Writes: SubnetNodesData(insert)
            // Reads: (get)
            if !weight_meter.can_consume(db_weight.reads_writes(4, 4)) {
                return false;
            }

            if queue && subnet_node.classification.node_class != SubnetNodeClass::Queued {
                // Because each queued node is always `SubnetNodeClass::Queued`
                // return true and pop them out of the queue
                return true;
            }

            // Consume the necessary weight
            weight_meter.consume(db_weight.reads_writes(4, 4));

            // Try to take the QueuedSubnetNodesData
            QueuedSubnetNodesData::<T>::take(subnet_id, subnet_node.id);

            // Ordinary queue admission starts Probation. A later proposal may score this node,
            // but the already-elected round's voting membership remains immutable.
            subnet_node.classification.node_class = SubnetNodeClass::Probation;
            subnet_node.classification.start_epoch = subnet_epoch;

            // Logic ran if subnet is registering and node is registering
            // Bootstrap nodes enter Active for their mechanism's first consensus round.
            if subnet_state == SubnetState::Registered && !queue {
                // Bootstrap admission bypasses probation.
                subnet_node.classification.node_class = SubnetNodeClass::Active;
                // Only Attestation elects proposers. Its ordinary nodes enter election
                // slots later through probation promotion.
                if subnet.consensus_mechanism == ConsensusMechanism::Attestation
                    && !Self::insert_node_into_election_slot(subnet_id, subnet_node.id)
                {
                    return false;
                }
            }

            // --- Insert the admitted Probation or bootstrap Active node
            SubnetNodesData::<T>::insert(subnet_id, subnet_node.id, &subnet_node);
            // Increase total admitted nodes in subnet
            TotalAdmittedSubnetNodes::<T>::mutate(subnet_id, |n: &mut u32| *n += 1);

            // Increase total admitted nodes
            TotalAdmittedNodes::<T>::mutate(|n: &mut u32| *n += 1);

            Self::deposit_event(Event::SubnetNodeAdmitted {
                subnet_id: subnet_id,
                subnet_node_id: subnet_node.id,
            });

            true
        }
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn integrity_test() {
            T::Economics::get().validate();
            let percentage_factor = DefaultPercentageFactorU128::<T>::get();
            let weight_factors = DefaultSubnetWeightFactors::get();
            assert_eq!(
                weight_factors
                    .delegate_stake
                    .saturating_add(weight_factors.node_count)
                    .saturating_add(weight_factors.net_flow),
                percentage_factor,
                "default subnet emission weight factors must total exactly 100%"
            );

            assert_eq!(
                T::DesignatedEpochSlots::get(),
                NETWORK_DESIGNATED_EPOCH_SLOTS,
                "runtime designated slots must match the network hook schedule"
            );
            assert!(
                T::EpochLength::get() > NETWORK_DESIGNATED_EPOCH_SLOTS,
                "network epoch must contain at least one subnet-specific slot"
            );
            assert!(
                T::InitialSubnetUid::get() < u32::MAX,
                "initial subnet UID counter must leave room for the first allocated subnet"
            );
            assert!(
                DefaultMaxAttestationSubnetNodes::get() <= T::MaxSubnetNodesUpperBound::get(),
                "default Attestation node cap must not exceed the runtime upper bound"
            );
            assert!(
                DefaultMinSubnetNodes::get() >= 3
                    && DefaultMinSubnetNodes::get() <= DefaultMaxAttestationSubnetNodes::get()
                    && DefaultMinSubnetNodes::get() <= DefaultMaxMatrixSubnetNodes::get()
                    && DefaultMaxMatrixSubnetNodes::get()
                        <= T::MaxMatrixSubnetNodesUpperBound::get()
                    && T::MaxMatrixSubnetNodesUpperBound::get()
                        <= T::MaxSubnetNodesUpperBound::get(),
                "node limits must respect the universal minimum and runtime encoding ceilings"
            );
            assert!(
                T::MaxMatrixSubnetNodesUpperBound::get() <= 128
                    && T::MaxRegisteredNodesUpperBound::get() <= 64
                    && T::MaxVectorLength::get() <= 1024
                    && T::MaxUrlLength::get() <= 1024,
                "Matrix submission weights must be regenerated before increasing their benchmarked bounds"
            );
            assert!(
                T::MinMatrixNodeImmunityEpochs::get() > 0
                    && T::MinMatrixNodeImmunityEpochs::get() <= DefaultMatrixNodeImmunityEpochs::get()
                    && DefaultMatrixNodeImmunityEpochs::get() <= T::MaxMatrixNodeImmunityEpochs::get(),
                "Matrix immunity bounds must be positive and include the default duration"
            );
            assert!(
                T::MaximumHooksWeight::get() != Weight::zero()
                    && T::MaximumHooksWeight::get()
                        .all_lte(T::BlockWeights::get().max_block),
                "maximum hooks weight must be non-zero and no greater than the maximum block weight"
            );
            assert!(
                T::MinAttestationPercentage::get() > DefaultHalfPercentageFactorU128::<T>::get()
                    && T::MinAttestationPercentage::get() <= percentage_factor,
                "minimum attestation percentage must be greater than 50% and at most 100%"
            );
            assert!(
                T::SuperMajorityAttestationRatio::get()
                    >= T::MinAttestationPercentage::get()
                    && T::SuperMajorityAttestationRatio::get() <= percentage_factor,
                "super-majority ratio must be at least the minimum attestation percentage and at most 100%"
            );
            assert!(
                DefaultSubnetOwnerPercentage::get() <= MAX_SUBNET_OWNER_PERCENTAGE
                    && MAX_SUBNET_OWNER_PERCENTAGE <= percentage_factor,
                "default and maximum subnet-owner percentages must be ordered and no greater than 100%"
            );
            assert!(
                Self::min_identity_attestors_for_ratio(
                    Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES,
                    T::SuperMajorityAttestationRatio::get(),
                ) == Self::MIN_CONSENSUS_VALIDATOR_IDENTITIES,
                "super-majority ratio must require all identities in the minimum three-identity set; regenerate accepted-emission weights before relaxing this bound"
            );
            assert!(
                DefaultMaxBootnodes::get() <= T::MaxBootnodesUpperBound::get(),
                "default max bootnodes must not exceed the runtime upper bound"
            );
            assert!(
                DefaultMaxSubnetBootnodeAccess::get()
                    <= T::MaxSubnetBootnodeAccessUpperBound::get(),
                "default max subnet bootnode access must not exceed the runtime upper bound"
            );
            assert!(
                DefaultMaxChurnLimit::get() <= T::MaxChurnLimitUpperBound::get(),
                "default max churn limit must not exceed the runtime upper bound"
            );
            assert!(
                DefaultMinChurnLimitMultiplier::get() >= MIN_CHURN_LIMIT_MULTIPLIER
                    && DefaultChurnLimitMultiplier::get() >= DefaultMinChurnLimitMultiplier::get()
                    && DefaultMinChurnLimitMultiplier::get()
                        < DefaultMaxChurnLimitMultiplier::<T>::get(),
                "churn multipliers must be nonzero and have an ordered default range"
            );
            assert!(
                DefaultMinDelegateStakeDeposit::get() >= MIN_DELEGATE_STAKE_DEPOSIT_LOWER_BOUND,
                "default delegate deposit must satisfy its permanent lower bound"
            );
            assert!(
                DefaultMaxMaxRegisteredNodes::get() <= T::MaxRegisteredNodesUpperBound::get(),
                "default max registered nodes must not exceed the runtime upper bound"
            );
            assert!(
                DefaultMaxUnbondings::get() <= T::MaxUnbondingsUpperBound::get(),
                "default max unbondings must not exceed the runtime upper bound"
            );
            assert!(
                DefaultMaxSwapQueueCallsPerBlock::get() <= T::MaxSwapCallsPerBlockUpperBound::get(),
                "default max swap calls per block must not exceed the runtime upper bound"
            );
            assert!(
                T::MaxSwapCallsPerBlockUpperBound::get() <= T::MaxSwapQueueLength::get(),
                "max swap calls per block upper bound must not exceed the swap queue capacity"
            );
            assert!(
                T::MaxChurnLimitUpperBound::get() <= T::MaxSubnetNodesUpperBound::get()
                    && T::MaxRegisteredNodesUpperBound::get() <= T::MaxSubnetNodesUpperBound::get(),
                "node-count upper bounds must not exceed the subnet-node upper bound"
            );
            assert!(
                T::MaxOverwatchNodesUpperBound::get() > 0
                    && T::MaxValidatorNodesUpperBound::get() > 0
                    && T::MaxSubnetNodesUpperBound::get()
                        <= MAX_SUBNET_NODES_BENCHMARK_DOMAIN
                    && T::MaxValidatorNodesUpperBound::get()
                        <= MAX_VALIDATOR_NODES_BENCHMARK_DOMAIN
                    && T::MaxRegisteredNodesUpperBound::get()
                        <= MAX_REGISTERED_NODES_BENCHMARK_DOMAIN
                    && T::MaxOverwatchNodesUpperBound::get()
                        <= MAX_OVERWATCH_NODES_BENCHMARK_DOMAIN,
                "runtime node-count bounds must be non-zero where required and remain inside the generated benchmark domains"
            );

            // Each consensus mechanism must fit its own complete mandatory slot reservation.
            // The dispatcher never combines Matrix and Attestation execution weights.
            assert!(
                Self::attestation_mandatory_hook_weight().all_lte(T::MaximumHooksWeight::get()),
                "maximum Attestation settlement and election must fit the configured hook budget"
            );
            assert!(
                Self::matrix_mandatory_hook_weight().all_lte(T::MaximumHooksWeight::get()),
                "maximum Matrix settlement and round opening must fit the configured hook budget"
            );
            assert!(
                DefaultMaxOverwatchNodes::get() <= T::MaxOverwatchNodesUpperBound::get(),
                "default max Overwatch nodes must not exceed the runtime upper bound"
            );
            assert!(
                Self::is_usable_overwatch_commit_cutoff_percent(
                    DefaultOverwatchCommitCutoffPercent::get(),
                ) && Self::is_usable_overwatch_commit_cutoff_percent(
                    T::MaxOverwatchCommitCutoffPercent::get(),
                ),
                "Overwatch cutoff bounds must leave at least one commit and one reveal block"
            );
            assert!(
                DefaultOverwatchStakeWeightFactor::get() >= MIN_OVERWATCH_STAKE_WEIGHT_FACTOR
                    && DefaultOverwatchStakeWeightFactor::get() <= percentage_factor,
                "default Overwatch stake-weight factor must remain inside its policy bounds"
            );
            assert!(
                T::MaxPhysicalSubnetsUpperBound::get() > 0
                    && T::MaxPhysicalSubnetsUpperBound::get()
                        <= MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN,
                "physical subnet bound must be non-zero and remain inside the generated benchmark domain"
            );
            assert!(
                T::MaxPhysicalSubnetsUpperBound::get()
                    <= T::EpochLength::get().saturating_sub(T::DesignatedEpochSlots::get()),
                "physical subnet bound must not exceed the subnet slots available in each epoch"
            );
            assert!(
                T::MaxSwapQueueLength::get() <= MAX_SWAP_QUEUE_BENCHMARK_DOMAIN
                    && T::MaxSwapCallsPerBlockUpperBound::get() <= MAX_SWAP_QUEUE_BENCHMARK_DOMAIN,
                "runtime swap bounds must remain inside the generated benchmark domains"
            );
            assert!(
                T::MaxOverwatchNodesUpperBound::get()
                    .saturating_mul(T::MaxPhysicalSubnetsUpperBound::get())
                    <= MAX_OVERWATCH_REVEAL_RECORDS_BENCHMARK_DOMAIN,
                "runtime Overwatch reveal matrix must remain inside the generated benchmark domain"
            );
        }

        /// Run the network's scheduled work for the current block.
        ///
        /// # Flow
        ///
        /// 1. Start the hook.
        ///    1. Create a meter limited by `MaximumHooksWeight`.
        ///    2. Stop immediately when the network is paused.
        ///    3. Advance the Overwatch epoch when its rollover is due.
        ///
        /// 2. Run the one scheduled branch for this epoch slot.
        ///    1. At `NETWORK_EPOCH_PRELIMINARIES_SLOT`:
        ///       1. Freeze an elapsed Overwatch epoch for later settlement.
        ///       2. Run subnet epoch preliminaries, including subnet penalties or removals.
        ///    2. At `NETWORK_OVERWATCH_SETTLEMENT_SLOT`:
        ///       1. Settle the previously frozen Overwatch epoch when its complete weight fits.
        ///    3. At `NETWORK_SUBNET_EMISSION_SLOT`:
        ///       1. Calculate subnet emission allocations from the latest effective Overwatch
        ///          signal, or configured defaults when that signal is missing or invalid.
        ///    4. At a subnet's assigned slot:
        ///       1. Select the subnet's consensus mechanism and reserve its complete mandatory
        ///          work before mutating round state. Settle the preceding round under that mechanism.
        ///       2. Attestation elects a proposer; Matrix opens its next commit/reveal snapshot.
        ///          Each path uses its own weights and excludes nodes pending removal.
        ///       3. Use only the remaining weight to physically remove pending admitted nodes, then
        ///          pending queued nodes. Anything that does not fit remains pending for retry.
        ///       4. Run registration-queue and burn-rate maintenance last when weight remains.
        ///
        /// 3. After the scheduled branch, execute ready stake-swap queue entries with any remaining
        ///    hook weight.
        ///
        /// # Arguments
        ///
        /// * `block_number` - Current block number.
        ///
        fn on_initialize(block_number: BlockNumberFor<T>) -> Weight {
            let db_weight = T::DbWeight::get();

            let mut weight_meter = WeightMeter::with_limit(T::MaximumHooksWeight::get());
            // Keep the full reservation inside the hook so a refund cannot change optional
            // cleanup/swap admission. Return the unused enqueue allowance to the block only.
            let mut enqueue_refund = Weight::zero();

            // Admit every fixed selector read before touching storage so even paused/no-step
            // blocks carry generated trie-proof weight.
            let base_weight = T::WeightInfo::on_initialize_base();
            if !weight_meter.can_consume(base_weight) {
                return weight_meter.consumed();
            }
            weight_meter.consume(base_weight);

            if Self::is_paused().is_err() {
                return weight_meter.consumed();
            }

            // General epochs
            let block: u32 = Self::convert_block_as_u32(block_number);
            let epoch_length: u32 = T::EpochLength::get();
            let epoch_slot = block % epoch_length;
            let current_epoch = block.saturating_div(epoch_length);

            // Only settle an epoch that was already pending when this block began. A rollover
            // created below is therefore finalized no earlier than the following block, preserving
            // the hook's staggered workload and reserved slot ordering.
            let pending_overwatch_settlement = PendingOverwatchSettlement::<T>::get();

            // Select the mutating rollover path from compact state before reserving it. Ordinary
            // blocks use a separately measured no-op path instead of paying the rollover writes.
            // The helper deliberately re-reads this state; its generated branch covers those
            // internal accesses while `on_initialize_base` covers the outer selectors below.
            let overwatch_epoch_start = OverwatchEpochStartBlock::<T>::get();
            let overwatch_multiplier = ActiveOverwatchEpochLengthMultiplier::<T>::get();
            let rollover_due = epoch_length
                .checked_mul(overwatch_multiplier)
                .map(|overwatch_epoch_length| {
                    block >= overwatch_epoch_start.saturating_add(overwatch_epoch_length)
                        && epoch_length != 0
                        && epoch_slot == NETWORK_EPOCH_PRELIMINARIES_SLOT
                        && pending_overwatch_settlement.is_none()
                })
                .unwrap_or(false);
            let advance_overwatch_weight = if rollover_due {
                T::WeightInfo::advance_overwatch_epoch()
            } else {
                T::WeightInfo::advance_overwatch_epoch_noop()
            };
            if !weight_meter.can_consume(advance_overwatch_weight) {
                return weight_meter.consumed();
            }
            Self::advance_overwatch_epoch(block);
            // Charge the generated reservation, including measured proof size. The helper's
            // manual DB accumulator is diagnostic only and cannot replace benchmarked weight.
            weight_meter.consume(advance_overwatch_weight);

            if block >= epoch_length && epoch_slot == NETWORK_EPOCH_PRELIMINARIES_SLOT {
                let selector_weight = T::WeightInfo::total_subnets_selector();
                if !weight_meter.can_consume(selector_weight) {
                    return weight_meter.consumed();
                }
                weight_meter.consume(selector_weight);
                let subnet_count = TotalSubnets::<T>::get();
                // The generated domain includes the empty network, while every non-empty sample
                // scales with the exact compact subnet count.
                let step_weight = T::WeightInfo::do_epoch_preliminaries(
                    subnet_count.min(T::MaxPhysicalSubnetsUpperBound::get()),
                );
                if weight_meter.can_consume(step_weight) {
                    weight_meter.consume(step_weight);
                    // The generated weight covers the scan and all non-removal checks. Passing
                    // the outer meter keeps every variable subnet removal separately guarded by
                    // `do_remove_subnet(n)` before it mutates state.
                    Self::do_epoch_preliminaries(&mut weight_meter, block, current_epoch);
                }
            } else if let Some(settlement) = pending_overwatch_settlement
                .filter(|_| epoch_slot == NETWORK_OVERWATCH_SETTLEMENT_SLOT)
            {
                // Reveal records, distinct revealers and distinct subnets cannot vary
                // independently. Select the reachable worst-case fixture for each record region:
                // grow both cardinalities through 17, then grow revealers through 64, then fill
                // the remaining 64-by-17 record matrix. At shared endpoints take the
                // componentwise maximum because independently fitted models may cross there.
                let max_runtime_reveal_records = T::MaxOverwatchNodesUpperBound::get()
                    .saturating_mul(T::MaxPhysicalSubnetsUpperBound::get());
                let reveal_records = settlement.reveal_records.min(max_runtime_reveal_records);
                let step_weight = if reveal_records == 0 {
                    T::WeightInfo::calculate_overwatch_rewards_empty()
                } else if reveal_records < MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN {
                    T::WeightInfo::calculate_overwatch_rewards_small(reveal_records)
                } else if reveal_records == MAX_PHYSICAL_SUBNETS_BENCHMARK_DOMAIN {
                    T::WeightInfo::calculate_overwatch_rewards_small(reveal_records).max(
                        T::WeightInfo::calculate_overwatch_rewards_medium(reveal_records),
                    )
                } else if reveal_records < MAX_OVERWATCH_NODES_BENCHMARK_DOMAIN {
                    T::WeightInfo::calculate_overwatch_rewards_medium(reveal_records)
                } else if reveal_records == MAX_OVERWATCH_NODES_BENCHMARK_DOMAIN {
                    T::WeightInfo::calculate_overwatch_rewards_medium(reveal_records)
                        .max(T::WeightInfo::calculate_overwatch_rewards(reveal_records))
                } else {
                    T::WeightInfo::calculate_overwatch_rewards(reveal_records)
                };
                if weight_meter.can_consume(step_weight) {
                    Self::calculate_overwatch_rewards();
                    weight_meter.consume(step_weight);
                }
            } else if block >= epoch_length.saturating_add(NETWORK_SUBNET_EMISSION_SLOT)
                && epoch_slot == NETWORK_SUBNET_EMISSION_SLOT
            {
                let selector_weight = T::WeightInfo::total_subnets_selector();
                if !weight_meter.can_consume(selector_weight) {
                    return weight_meter.consumed();
                }
                weight_meter.consume(selector_weight);
                let subnet_count = TotalSubnets::<T>::get();
                let step_weight = if subnet_count == 0 {
                    T::WeightInfo::handle_subnet_emission_weights_empty()
                } else {
                    T::WeightInfo::handle_subnet_emission_weights(
                        subnet_count.min(T::MaxPhysicalSubnetsUpperBound::get()),
                    )
                };
                // Matrix may require one additional bounded round read per subnet.
                // Keep this provisional allowance separate from generated benchmark weights.
                let step_weight = step_weight.saturating_add(
                    T::DbWeight::get()
                        .reads(subnet_count as u64)
                        .saturating_add(Weight::from_parts(0, 16_384 * subnet_count as u64)),
                );
                if weight_meter.can_consume(step_weight) {
                    Self::handle_subnet_emission_weights(current_epoch);
                    weight_meter.consume(step_weight);
                }
            } else {
                // Slot assignment is read even when no subnet step exists. Admit its generated
                // proof before touching the key.
                let slot_selector_weight = T::WeightInfo::emission_slot_selector();
                if !weight_meter.can_consume(slot_selector_weight) {
                    return weight_meter.consumed();
                }
                weight_meter.consume(slot_selector_weight);

                if let Some(subnet_id) = SlotAssignment::<T>::get(epoch_slot) {
                    // Dispatch by consensus mechanism; its handler reserves settlement and
                    // the next round together using only that mechanism's weights.
                    // The resolved assignment determines the epoch without a redundant timing
                    // lookup. Optional maintenance uses only the unreserved remainder.
                    let current_subnet_epoch = block
                        .saturating_sub(epoch_slot)
                        .saturating_div(epoch_length);
                    let Some(refund) = Self::run_assigned_subnet_slot(
                        &mut weight_meter,
                        current_subnet_epoch,
                        subnet_id,
                    ) else {
                        return weight_meter.consumed();
                    };
                    enqueue_refund = refund;
                }
            }

            // Attempt stake swap queue on every block. The scalar count avoids decoding the
            // bounded queue before its q-dependent weight has been reserved.
            let swap_selector_weight = T::WeightInfo::execute_ready_swap_selectors();
            if !weight_meter.can_consume(swap_selector_weight) {
                return weight_meter.consumed().saturating_sub(enqueue_refund);
            }
            weight_meter.consume(swap_selector_weight);
            let max_swap_executions = MaxSwapQueueCallsPerBlock::<T>::get();
            let queued_swap_count = SwapQueueCount::<T>::get()
                .min(T::MaxSwapQueueLength::get())
                .min(MAX_SWAP_QUEUE_BENCHMARK_DOMAIN);
            if queued_swap_count > 0 {
                let queue_weight = T::WeightInfo::execute_ready_swap_queue(queued_swap_count);
                if weight_meter.can_consume(queue_weight) {
                    // Select the largest affordable ready prefix. The q-cost is paid once. The base
                    // envelope covers every successful-credit, missing-destination refund, and
                    // mixed prefix. An existing destination can additionally fail to mint a share
                    // and then execute the refund path in the same item. Conservatively compose one
                    // complete refund allowance per call so this combined path and its proof union
                    // remain covered without multiplying the mixed-branch benchmark surface.
                    let homogeneous_item_weight = |calls: u32| {
                        T::WeightInfo::execute_ready_swap_calls(calls)
                            .max(T::WeightInfo::execute_ready_swap_subnet_calls(calls))
                            .max(T::WeightInfo::execute_ready_swap_refunds(calls))
                    };
                    let base_ready_prefix_weight = |calls: u32| {
                        let homogeneous = homogeneous_item_weight(calls);
                        if calls < MIN_MIXED_SWAP_BENCHMARK_DOMAIN.saturating_sub(1) {
                            return homogeneous;
                        }

                        let mixed_component =
                            calls.saturating_add(1).min(MAX_SWAP_QUEUE_BENCHMARK_DOMAIN);
                        let mut mixed =
                            T::WeightInfo::execute_ready_swap_mixed_validator(mixed_component)
                                .max(T::WeightInfo::execute_ready_swap_mixed_subnet(
                                    mixed_component,
                                ))
                                .max(T::WeightInfo::execute_ready_swap_mixed_refund(
                                    mixed_component,
                                ));
                        if calls == MAX_SWAP_QUEUE_BENCHMARK_DOMAIN {
                            mixed = mixed.saturating_add(homogeneous_item_weight(1));
                        }
                        homogeneous.max(mixed)
                    };
                    let ready_prefix_weight = |calls: u32| {
                        base_ready_prefix_weight(calls)
                            .saturating_add(T::WeightInfo::execute_ready_swap_refunds(calls))
                    };

                    let mut low = 0u32;
                    let mut high = max_swap_executions
                        .min(T::MaxSwapCallsPerBlockUpperBound::get())
                        .min(queued_swap_count)
                        .min(MAX_SWAP_QUEUE_BENCHMARK_DOMAIN);
                    while low < high {
                        let candidate = low.saturating_add(high).saturating_add(1) / 2;
                        let candidate_weight =
                            queue_weight.saturating_add(ready_prefix_weight(candidate));
                        if weight_meter.can_consume(candidate_weight) {
                            low = candidate;
                        } else {
                            high = candidate.saturating_sub(1);
                        }
                    }

                    let item_weight = if low == 0 {
                        Weight::zero()
                    } else {
                        ready_prefix_weight(low)
                    };
                    let step_weight = queue_weight.saturating_add(item_weight);
                    Self::execute_ready_swap_calls_with_limit(block, low, &mut WeightMeter::new());
                    weight_meter.consume(step_weight);
                }
            }

            weight_meter.consumed().saturating_sub(enqueue_refund)
        }

        fn on_finalize(block_number: BlockNumberFor<T>) {}

        fn on_idle(block_number: BlockNumberFor<T>, remaining_weight: Weight) -> Weight {
            let mut weight_meter = WeightMeter::with_limit(remaining_weight);
            Self::retry_pending_consensus_operations(block_number, &mut weight_meter);
            Self::cleanup_deferred_node_metadata(&mut weight_meter);
            Self::cleanup_consensus_history_on_idle(
                &mut weight_meter,
                Self::convert_block_as_u32(block_number),
            );
            weight_meter.consumed()
        }
    }

    impl<T: Config> Pallet<T> {
        // Execute multiple calls at once (for block hooks)
        pub fn execute_ready_swap_calls(block_number: u32, weight_meter: &mut WeightMeter) {
            let max_executions = MaxSwapQueueCallsPerBlock::<T>::get()
                .min(T::MaxSwapCallsPerBlockUpperBound::get())
                .min(MAX_SWAP_QUEUE_BENCHMARK_DOMAIN);
            weight_meter.consume(T::WeightInfo::execute_ready_swap_selectors());
            Self::execute_ready_swap_calls_with_limit(block_number, max_executions, weight_meter);
        }

        pub(crate) fn execute_ready_swap_calls_with_limit(
            block_number: u32,
            max_attempts: u32,
            weight_meter: &mut WeightMeter,
        ) {
            // The caller reserves these two reads in execute_ready_swap_selectors. Convert once
            // per batch; all item readiness and expiry checks use the same running-block value.
            let running_block = Self::running_block_at(block_number);
            // Decode/take the queue once and inspect only original queue positions. Rotated IDs
            // are collected separately so no blocked item can be retried during this invocation.
            let queue = Self::take_swap_queue(weight_meter);
            let mut scanned = 0usize;
            let attempt_limit = (max_attempts as usize).min(queue.len());
            let mut rotated = SwapQueueIds::<T>::default();

            while scanned < attempt_limit {
                let queue_id = queue[scanned];
                match Self::execute_ready_swap_call_item(queue_id, running_block, weight_meter) {
                    SwapExecutionOutcome::Completed => {
                        // A terminal item (or a stale order ID) is omitted from the rebuild.
                        scanned += 1;
                    }
                    SwapExecutionOutcome::NotReady => {
                        // Preserve this item and the remaining FIFO suffix in place.
                        break;
                    }
                    SwapExecutionOutcome::PermanentFailure => {
                        rotated
                            .try_push(queue_id)
                            .expect("rotated IDs are a subset of the bounded queue");
                        scanned += 1;
                    }
                }
            }

            Self::finish_swap_queue(queue, scanned, rotated, weight_meter);
        }

        pub(crate) fn take_swap_queue(weight_meter: &mut WeightMeter) -> SwapQueueIds<T> {
            weight_meter.consume(T::DbWeight::get().reads_writes(1, 1));
            SwapQueueOrder::<T>::take()
        }

        pub(crate) fn finish_swap_queue(
            queue: SwapQueueIds<T>,
            scanned: usize,
            rotated: SwapQueueIds<T>,
            weight_meter: &mut WeightMeter,
        ) {
            // Rebuild exactly once as the untouched suffix followed by retained blocked items.
            // Both inputs came from the original bounded queue, so their retained union fits.
            let split_index = scanned.min(queue.len());
            let mut queue = queue.into_inner();
            let mut remaining_queue = queue.split_off(split_index);
            remaining_queue.extend(rotated);
            let remaining_queue: SwapQueueIds<T> = remaining_queue
                .try_into()
                .expect("rebuilt queue retains at most the original bounded queue");
            let remaining = remaining_queue.len() as u32;
            if !remaining_queue.is_empty() {
                SwapQueueOrder::<T>::put(remaining_queue);
                weight_meter.consume(T::DbWeight::get().writes(1));
            }
            SwapQueueCount::<T>::put(remaining);
            weight_meter.consume(T::DbWeight::get().writes(1));
        }

        pub(crate) fn execute_ready_swap_call_item(
            queue_id: u32,
            running_block: u32,
            weight_meter: &mut WeightMeter,
        ) -> SwapExecutionOutcome {
            weight_meter.consume(T::DbWeight::get().reads(1));
            let Some(item) = SwapCallQueue::<T>::get(queue_id) else {
                // The order entry is stale. Prune it without touching principal accounting.
                return SwapExecutionOutcome::Completed;
            };

            let blocks_passed = running_block.saturating_sub(item.queued_at_running_block);
            if blocks_passed < item.execute_after_blocks {
                return SwapExecutionOutcome::NotReady;
            }

            weight_meter.consume(T::DbWeight::get().reads(1));
            let Some(remaining_queued_principal) =
                TotalQueuedSwapPrincipal::<T>::get().checked_sub(item.call.get_queue_balance())
            else {
                // Do not touch either side of the escrow if aggregate accounting is corrupt.
                return SwapExecutionOutcome::PermanentFailure;
            };

            let completed =
                match Self::execute_swap_call_internal(&item.call, running_block, weight_meter) {
                    Ok(completed) => completed,
                    Err(outcome) => return outcome,
                };

            // Principal and the map item are deleted only after exact destination credit or refund.
            TotalQueuedSwapPrincipal::<T>::put(remaining_queued_principal);
            SwapCallQueue::<T>::remove(queue_id);
            weight_meter.consume(T::DbWeight::get().writes(2));

            match completed {
                CompletedSwapOutcome::Credited { balance, shares } => {
                    Self::deposit_event(Event::SwapCallCredited {
                        id: queue_id,
                        account_id: item.call.get_queue_account().clone(),
                        balance,
                        shares,
                    });
                }
                CompletedSwapOutcome::Refunded { balance, reason } => {
                    Self::deposit_event(Event::SwapCallRefunded {
                        id: queue_id,
                        account_id: item.call.get_queue_account().clone(),
                        balance,
                        reason,
                    });
                }
            }
            SwapExecutionOutcome::Completed
        }

        pub(crate) fn execute_swap_call_internal(
            queued_call: &QueuedSwapCall<T::AccountId>,
            running_block: u32,
            weight_meter: &mut WeightMeter,
        ) -> Result<CompletedSwapOutcome, SwapExecutionOutcome> {
            if running_block > queued_call.get_execute_before_running_block() {
                return Self::refund_queued_swap(
                    queued_call.get_queue_account(),
                    queued_call.get_queue_balance(),
                    SwapRefundReason::Expired,
                    weight_meter,
                );
            }

            match queued_call {
                QueuedSwapCall::SwapToSubnetDelegateStake {
                    account_id,
                    to_subnet_id,
                    balance,
                    min_shares_out,
                    execute_before_running_block: _,
                } => {
                    if !SubnetsData::<T>::contains_key(to_subnet_id) {
                        return Self::refund_queued_swap(
                            account_id,
                            *balance,
                            SwapRefundReason::DestinationMissing,
                            weight_meter,
                        );
                    }

                    let credit_weight = T::WeightInfo::handle_increase_account_delegate_stake();
                    let refund_weight = Self::queued_swap_refund_weight();
                    if !weight_meter.can_consume(credit_weight.saturating_add(refund_weight)) {
                        return Err(SwapExecutionOutcome::NotReady);
                    }

                    weight_meter.consume(credit_weight);
                    match Self::handle_increase_account_delegate_stake_with_limit(
                        account_id,
                        *to_subnet_id,
                        *balance,
                        *min_shares_out,
                    ) {
                        Ok((credited_balance, shares)) => {
                            debug_assert_eq!(credited_balance, *balance);
                            debug_assert!(shares >= *min_shares_out);
                            return Ok(CompletedSwapOutcome::Credited {
                                balance: credited_balance,
                                shares,
                            });
                        }
                        Err(error) => {
                            let reason = if error
                                == DispatchError::from(
                                    Error::<T>::MinDelegateStakeDepositNotReached,
                                ) {
                                SwapRefundReason::MinimumDepositNotMet
                            } else if error
                                == DispatchError::from(Error::<T>::StakeSlippageExceeded)
                            {
                                SwapRefundReason::MinimumSharesNotMet
                            } else if error
                                == DispatchError::from(Error::<T>::CouldNotConvertToShares)
                            {
                                SwapRefundReason::ZeroDestinationShares
                            } else {
                                SwapRefundReason::DestinationCreditOverflow
                            };
                            return Self::refund_queued_swap(
                                account_id,
                                *balance,
                                reason,
                                weight_meter,
                            );
                        }
                    }
                }
                QueuedSwapCall::SwapToValidatorDelegateStake {
                    account_id,
                    to_validator_id,
                    balance,
                    min_shares_out,
                    execute_before_running_block: _,
                } => {
                    if !ValidatorsData::<T>::contains_key(to_validator_id) {
                        return Self::refund_queued_swap(
                            account_id,
                            *balance,
                            SwapRefundReason::DestinationMissing,
                            weight_meter,
                        );
                    }

                    let credit_weight =
                        T::WeightInfo::handle_increase_account_validator_delegate_stake();
                    let refund_weight = Self::queued_swap_refund_weight();
                    if !weight_meter.can_consume(credit_weight.saturating_add(refund_weight)) {
                        return Err(SwapExecutionOutcome::NotReady);
                    }

                    weight_meter.consume(credit_weight);
                    match Self::handle_increase_account_validator_delegate_stake_with_limit(
                        account_id,
                        *to_validator_id,
                        *balance,
                        *min_shares_out,
                    ) {
                        Ok((credited_balance, shares)) => {
                            debug_assert_eq!(credited_balance, *balance);
                            debug_assert!(shares >= *min_shares_out);
                            return Ok(CompletedSwapOutcome::Credited {
                                balance: credited_balance,
                                shares,
                            });
                        }
                        Err(error) => {
                            let reason = if error
                                == DispatchError::from(
                                    Error::<T>::MinDelegateStakeDepositNotReached,
                                ) {
                                SwapRefundReason::MinimumDepositNotMet
                            } else if error
                                == DispatchError::from(Error::<T>::StakeSlippageExceeded)
                            {
                                SwapRefundReason::MinimumSharesNotMet
                            } else if error
                                == DispatchError::from(Error::<T>::CouldNotConvertToShares)
                            {
                                SwapRefundReason::ZeroDestinationShares
                            } else {
                                SwapRefundReason::DestinationCreditOverflow
                            };
                            return Self::refund_queued_swap(
                                account_id,
                                *balance,
                                reason,
                                weight_meter,
                            );
                        }
                    }
                }
            }
        }

        fn queued_swap_refund_weight() -> Weight {
            T::DbWeight::get().reads_writes(2, 2)
        }

        fn refund_queued_swap(
            account_id: &T::AccountId,
            balance: u128,
            reason: SwapRefundReason,
            weight_meter: &mut WeightMeter,
        ) -> Result<CompletedSwapOutcome, SwapExecutionOutcome> {
            let refund_weight = Self::queued_swap_refund_weight();
            if !weight_meter.can_consume(refund_weight) {
                return Err(SwapExecutionOutcome::NotReady);
            }
            weight_meter.consume(refund_weight);

            let Some(account_refund) =
                QueuedSwapRefundBalance::<T>::get(account_id).checked_add(balance)
            else {
                return Err(SwapExecutionOutcome::PermanentFailure);
            };
            let Some(total_refunds) = TotalQueuedSwapRefundBalance::<T>::get().checked_add(balance)
            else {
                return Err(SwapExecutionOutcome::PermanentFailure);
            };

            QueuedSwapRefundBalance::<T>::insert(account_id, account_refund);
            TotalQueuedSwapRefundBalance::<T>::put(total_refunds);
            Ok(CompletedSwapOutcome::Refunded { balance, reason })
        }
    }
}
