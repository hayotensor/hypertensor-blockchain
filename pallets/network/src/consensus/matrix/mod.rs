//! Matrix consensus: frozen stake, committed score rows, independent accuracy references.
use crate::matrix_weights::WeightInfo as MatrixWeightInfo;
use crate::*;
use frame_support::{
    dispatch::{DispatchResultWithPostInfo, Pays},
    weights::Weight,
};
use sp_runtime::traits::Hash;

pub mod types;
pub use types::*;
mod history;
pub(crate) mod math;
mod policy;
mod registration;
mod settlement;
mod slot;

impl<T: Config> Pallet<T> {
    /// Conservative allowance for Matrix configuration calls. Submission weights
    /// are independently benchmarked below; this allowance is not used by them.
    pub fn matrix_admin_weight() -> Weight {
        Weight::from_parts(25_000_000_000, 128 * 1024)
            .saturating_add(T::DbWeight::get().reads_writes(150, 4))
    }

    /// A commit executes one path. Reserve the largest benchmarked time and proof
    /// independently, including the populated-key duplicate rejection.
    pub fn matrix_commit_weight() -> Weight {
        T::MatrixWeightInfo::commit_matrix_scores()
            .max(T::MatrixWeightInfo::commit_matrix_scores_override())
            .max(T::MatrixWeightInfo::commit_matrix_scores_repeated())
            .saturating_add(Self::matrix_immunity_snapshot_overhead())
    }

    /// Full 128-node snapshots and maximum score rows bound smaller submissions.
    /// Duplicate rows and late validation failures have their own proof samples.
    pub fn matrix_reveal_weight() -> Weight {
        T::MatrixWeightInfo::reveal_matrix_scores()
            .max(T::MatrixWeightInfo::reveal_matrix_scores_override())
            .max(T::MatrixWeightInfo::reveal_matrix_scores_repeated())
            .max(T::MatrixWeightInfo::reveal_matrix_scores_mismatch())
            .max(T::MatrixWeightInfo::reveal_matrix_scores_invalid())
            .saturating_add(Self::matrix_immunity_snapshot_overhead())
    }

    /// Allow decoding a full immunity set until submission weights are recalibrated.
    /// Four bytes of policy, up to two compact-length bytes and one u32 per node.
    fn matrix_immunity_snapshot_overhead() -> Weight {
        Weight::from_parts(
            1_000_000_000,
            6 + 4 * u64::from(T::MaxMatrixSubnetNodesUpperBound::get()),
        )
    }

    pub(crate) fn is_matrix_subnet(subnet_id: u32) -> bool {
        Self::subnet_uses_consensus(subnet_id, ConsensusMechanism::Matrix)
    }

    pub(crate) fn open_matrix_round(subnet_id: u32, epoch: u32) {
        if MatrixRounds::<T>::contains_key(subnet_id, epoch) {
            return;
        }
        let Some(subnet) = SubnetsData::<T>::get(subnet_id) else {
            return;
        };
        if subnet.consensus_mechanism != ConsensusMechanism::Matrix
            || subnet.state != SubnetState::Active
            || !Self::_is_subnet_active_and_live(&subnet, epoch)
            || T::EpochLength::get() < 2
        {
            return;
        }
        let parameters = MatrixConfig::<T>::get();
        let Some(voting) = Self::matrix_voting_parameters(subnet_id) else {
            return;
        };
        let Some(reputation) = Self::matrix_reputation(subnet_id) else {
            return;
        };
        if !parameters.is_valid() {
            return;
        }
        let Some(commit_blocks) = parameters.commit_blocks(T::EpochLength::get()) else {
            return;
        };
        let pending = PendingAdmittedNodeRemovals::<T>::get(subnet_id);
        let policy = Self::matrix_policy_snapshot(subnet_id);
        let Some(first_subnet_epoch) = subnet.consensus_eligible_from_subnet_epoch else {
            return;
        };
        let mut immune_nodes = BTreeSet::new();
        // Admitted storage is bounded by the same capacity enforced during registration/admission.
        let mut nodes: Vec<_> = SubnetNodesData::<T>::iter_prefix(subnet_id)
            .map(|(_, node)| node)
            .filter(|node| node.classification.start_epoch <= epoch && !pending.contains(&node.id))
            .map(|node| {
                // Bootstrap nodes receive their full window starting with subnet consensus.
                if Self::matrix_node_is_immune(
                    node.classification.start_epoch,
                    first_subnet_epoch,
                    epoch,
                    policy.node_immunity_epochs,
                ) {
                    immune_nodes.insert(node.id);
                }
                MatrixNode {
                    id: node.id,
                    validator_id: node.validator_id,
                }
            })
            .take(T::MaxMatrixSubnetNodesUpperBound::get() as usize + 1)
            .collect();
        if nodes.len() < MinSubnetNodes::<T>::get() as usize
            || nodes.len() > T::MaxMatrixSubnetNodesUpperBound::get() as usize
        {
            return;
        }
        nodes.sort_by_key(|node| node.id);
        // Every admitted, epoch-eligible node can score. Attestation election
        // membership and node classifications do not select Matrix participants.
        // The shared voting helper consumes this temporary map; only the roster is persisted.
        let identities: BTreeMap<_, _> = nodes.iter().map(|n| (n.id, n.validator_id)).collect();
        let stake = Self::snapshot_consensus_voting_weights(subnet_id, &voting, &identities);
        let Some(slot) = SubnetSlot::<T>::get(subnet_id) else {
            return;
        };
        let Some(start_block) = epoch
            .checked_mul(T::EpochLength::get())
            .and_then(|b| b.checked_add(slot))
        else {
            return;
        };
        let Some(end_block) = start_block.checked_add(T::EpochLength::get()) else {
            return;
        };
        let round = MatrixRound {
            start_block,
            reveal_block: start_block + commit_blocks,
            end_block,
            roster_hash: T::Hashing::hash_of(&nodes),
            nodes,
            immune_nodes,
            stake,
            policy,
            parameters,
            voting,
            reputation,
        };
        MatrixRounds::<T>::insert(subnet_id, epoch, round);
        ConsensusRoundSettlementStatus::<T>::insert(subnet_id, epoch, false);
        Self::deposit_event(Event::MatrixRoundOpened {
            subnet_id,
            subnet_epoch: epoch,
        });
    }

    /// Preserve the commitment encoding while reusing this round's frozen roster hash.
    pub fn matrix_commitment(
        subnet_id: u32,
        epoch: u32,
        node: u32,
        round: &MatrixRound<T::Hash>,
        scores: &MatrixScores<T>,
        salt: &[u8; 32],
    ) -> T::Hash {
        T::Hashing::hash_of(&(
            b"matrix/scores/v1",
            subnet_id,
            epoch,
            node,
            round.roster_hash,
            scores,
            salt,
        ))
    }

    fn matrix_submission_round(
        hotkey: &T::AccountId,
        subnet_id: u32,
        epoch: u32,
        node: u32,
    ) -> Result<MatrixRound<T::Hash>, sp_runtime::DispatchError> {
        ensure!(
            Self::is_matrix_subnet(subnet_id),
            Error::<T>::InvalidConsensusMechanism
        );
        let round =
            MatrixRounds::<T>::get(subnet_id, epoch).ok_or(Error::<T>::MatrixRoundNotFound)?;
        ensure!(
            !Self::is_consensus_round_settled(subnet_id, epoch),
            Error::<T>::MatrixRoundClosed
        );
        ensure!(
            !Self::consensus_round_precedes_network_resume(subnet_id, epoch),
            Error::<T>::ConsensusRoundCancelled
        );
        let owned = Self::ensure_hotkey_owns_subnet_node(subnet_id, node, hotkey)?;
        ensure!(
            round.node(node).map(|entry| entry.validator_id) == Some(owned.validator_id),
            Error::<T>::InvalidValidatorId
        );
        ensure!(
            !PendingAdmittedNodeRemovals::<T>::get(subnet_id).contains(&node),
            Error::<T>::MatrixNodeQuarantined
        );
        Ok(round)
    }

    pub(crate) fn do_commit_matrix_scores(
        hotkey: T::AccountId,
        subnet_id: u32,
        epoch: u32,
        node: u32,
        commitment: T::Hash,
    ) -> DispatchResultWithPostInfo {
        let round = Self::matrix_submission_round(&hotkey, subnet_id, epoch, node)?;
        let block = Self::get_current_block_as_u32();
        ensure!(
            block >= round.start_block && block < round.reveal_block,
            Error::<T>::NotCommitPeriod
        );
        ensure!(
            !MatrixCommitments::<T>::contains_key((subnet_id, epoch, node)),
            Error::<T>::AlreadyCommitted
        );
        MatrixCommitments::<T>::insert((subnet_id, epoch, node), commitment);
        Self::deposit_event(Event::MatrixScoresCommitted {
            subnet_id,
            subnet_epoch: epoch,
            subnet_node_id: node,
            commitment,
        });
        Ok(Pays::No.into())
    }

    pub(crate) fn do_reveal_matrix_scores(
        hotkey: T::AccountId,
        subnet_id: u32,
        epoch: u32,
        node: u32,
        scores: MatrixScores<T>,
        salt: [u8; 32],
    ) -> DispatchResultWithPostInfo {
        let round = Self::matrix_submission_round(&hotkey, subnet_id, epoch, node)?;
        let block = Self::get_current_block_as_u32();
        ensure!(
            block >= round.reveal_block && block < round.end_block,
            Error::<T>::NotRevealPeriod
        );
        ensure!(
            !MatrixRows::<T>::contains_key((subnet_id, epoch, node)),
            Error::<T>::AlreadyRevealed
        );
        ensure!(
            round.valid_scores(node, &scores),
            Error::<T>::InvalidMatrixScores
        );
        let commitment = MatrixCommitments::<T>::get((subnet_id, epoch, node))
            .ok_or(Error::<T>::NoCommitFound)?;
        ensure!(
            commitment == Self::matrix_commitment(subnet_id, epoch, node, &round, &scores, &salt),
            Error::<T>::RevealMismatch
        );
        let abstained = scores.is_empty();
        MatrixRows::<T>::insert((subnet_id, epoch, node), scores);
        Self::deposit_event(Event::MatrixScoresRevealed {
            subnet_id,
            subnet_epoch: epoch,
            subnet_node_id: node,
            abstained,
        });
        Ok(Pays::No.into())
    }
}
