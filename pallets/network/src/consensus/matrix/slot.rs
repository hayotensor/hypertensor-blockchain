//! Matrix-only slot admission and conservative resource reservations.
//!
//! The 2026-12-03 compiled-Wasm campaign covers dense rows, full-width close
//! scores, reputation writes, failed credits and the next snapshot.
//! At 256 nodes its largest complete-hook sample is 148.116 ms plus 3,153 reads
//! and 1,043 writes. These provisional allowances retain 450 ms of execution
//! headroom, split between settlement and opening, and independently bound
//! Matrix storage work. They do not import Attestation settlement/election
//! weights or claim to be generated regression coefficients.
use crate::*;
use frame_support::weights::{Weight, WeightMeter};

impl<T: Config> Pallet<T> {
    /// Settlement covers score rows, reputation, credits or durable
    /// failed-credit records, cancellation and the persisted result. Optional
    /// physical removals and registration-burn maintenance are metered separately afterwards.
    pub(crate) fn matrix_settlement_weight() -> Weight {
        let nodes = u64::from(T::MaxMatrixSubnetNodesUpperBound::get());
        // A score entry encodes a u32 target and a u128 score. Per-node proof
        // headroom covers financial/reputation keys in addition to the rows.
        let score_bytes = nodes
            .saturating_mul(nodes.saturating_sub(1))
            .saturating_mul(20);
        let proof = (2_u64 * 1024 * 1024)
            .saturating_add(nodes.saturating_mul(16 * 1024))
            .saturating_add(score_bytes);
        Weight::from_parts(400_000_000_000, proof).saturating_add(T::DbWeight::get().reads_writes(
            nodes.saturating_mul(12).saturating_add(64),
            nodes.saturating_mul(6).saturating_add(32),
        ))
    }

    /// Matrix roster, policy and validator-delegate voting snapshot. This also
    /// bounds direct opening requests that do not settle a preceding round.
    pub(crate) fn matrix_round_open_weight() -> Weight {
        let nodes = u64::from(T::MaxMatrixSubnetNodesUpperBound::get());
        Weight::from_parts(
            50_000_000_000,
            (64_u64 * 1024).saturating_add(nodes.saturating_mul(16 * 1024)),
        )
        .saturating_add(
            T::DbWeight::get().reads_writes(nodes.saturating_mul(4).saturating_add(64), 8),
        )
    }

    pub(crate) fn matrix_slot_weight() -> Weight {
        Self::matrix_settlement_weight().saturating_add(Self::matrix_round_open_weight())
    }

    pub(crate) fn matrix_mandatory_hook_weight() -> Weight {
        Self::subnet_slot_hook_base_weight().saturating_add(Self::matrix_slot_weight())
    }

    /// Conservative allowance for the fixed-size burn update, including its event.
    /// Keep CPU and proof headroom without reserving registration-queue work.
    pub(crate) fn matrix_registration_burn_weight() -> Weight {
        Weight::from_parts(1_000_000_000, 64 * 1024)
            .saturating_add(T::DbWeight::get().reads_writes(9, 2))
    }

    /// Called only after the common dispatcher has selected a Matrix subnet.
    /// Reserve settlement and the next snapshot together before either mutates.
    pub(crate) fn run_matrix_subnet_slot(
        meter: &mut WeightMeter,
        epoch: u32,
        subnet_id: u32,
    ) -> Option<Weight> {
        if meter.try_consume(Self::matrix_slot_weight()).is_err() {
            return None;
        }
        Self::settle_matrix_round(subnet_id, epoch);
        // Opening freezes a MatrixPolicySnapshot after settling the old round.
        Self::open_matrix_round(subnet_id, epoch);
        Some(Weight::zero())
    }

    pub(crate) fn run_matrix_round_open(
        meter: &mut WeightMeter,
        epoch: u32,
        subnet_id: u32,
    ) -> bool {
        if meter.try_consume(Self::matrix_round_open_weight()).is_err() {
            return false;
        }
        Self::open_matrix_round(subnet_id, epoch);
        true
    }
}
