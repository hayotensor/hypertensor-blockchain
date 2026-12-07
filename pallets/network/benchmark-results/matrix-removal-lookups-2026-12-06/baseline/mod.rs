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
    }

    /// Full 128-node snapshots and maximum score rows bound smaller submissions.
    /// Duplicate rows and late validation failures have their own proof samples.
    pub fn matrix_reveal_weight() -> Weight {
        T::MatrixWeightInfo::reveal_matrix_scores()
            .max(T::MatrixWeightInfo::reveal_matrix_scores_override())
            .max(T::MatrixWeightInfo::reveal_matrix_scores_repeated())
            .max(T::MatrixWeightInfo::reveal_matrix_scores_mismatch())
            .max(T::MatrixWeightInfo::reveal_matrix_scores_invalid())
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
        let Some(reputation) = Self::matrix_reputation_for_epoch(subnet_id, epoch) else {
            return;
        };
        if !parameters.is_valid() {
            return;
        }
        let Some(commit_blocks) = parameters.commit_blocks(T::EpochLength::get()) else {
            return;
        };
        let pending = Self::pending_subnet_node_removal_ids(subnet_id);
        // Admitted storage is bounded by the same capacity enforced during registration/admission.
        let mut nodes: Vec<_> = SubnetNodesData::<T>::iter_prefix(subnet_id)
            .map(|(_, node)| node)
            .filter(|node| {
                node.classification.node_class != SubnetNodeClass::Queued
                    && !pending.contains(&node.id)
            })
            .take(T::MaxMatrixSubnetNodesUpperBound::get() as usize + 1)
            .collect();
        if nodes.len() < MinSubnetNodes::<T>::get() as usize
            || nodes.len() > T::MaxMatrixSubnetNodesUpperBound::get() as usize
        {
            return;
        }
        nodes.sort_by_key(|node| node.id);
        let eligible = Self::effective_consensus_validator_ids(subnet_id);
        let identities: BTreeMap<_, _> = nodes
            .iter()
            .filter(|n| {
                n.classification.node_class == SubnetNodeClass::Active
                    && eligible.binary_search(&n.id).is_ok()
            })
            .map(|n| (n.id, n.validator_id))
            .collect();
        if identities.is_empty() {
            return;
        }
        let policy = Self::matrix_policy_snapshot(subnet_id, epoch);
        let stake = Self::snapshot_consensus_voting_weights(subnet_id, &parameters, &identities);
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
            identities,
            stake,
            policy,
            parameters,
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
            round.identities.get(&node) == Some(&owned.validator_id),
            Error::<T>::InvalidValidatorId
        );
        ensure!(
            !Self::pending_subnet_node_removal_ids(subnet_id).contains(&node),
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
