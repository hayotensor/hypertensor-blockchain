//! Owner-controlled Matrix reputation policy, separate from consensus scoring parameters.
use crate::*;
use codec::{Decode, DecodeWithMemTracking, Encode};
use scale_info::TypeInfo;

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixReputation {
    /// Q18 minimum raw accuracy for gains, strictly between zero and Q.
    pub reputation_gain_min_accuracy: u128,
    /// Q18 fraction of the peer median used for gains, strictly below Q.
    pub reputation_gain_peer_factor: u128,
    /// Q18 absolute accuracy gap tolerated below the peer median before losses.
    pub reputation_accuracy_tolerance: u128,
    /// Maximum fraction of starting reputation lost across accuracy and service penalties.
    pub max_reputation_decrease: u128,
    /// Maximum accuracy gain as a fraction of starting reputation, before service penalties.
    pub max_reputation_increase: u128,
    /// Received performance must strictly exceed this threshold to qualify as positive work.
    pub performance_threshold: u128,
    pub probation_promotion_reputation: u128,
}

impl Default for MatrixReputation {
    fn default() -> Self {
        let q = PERCENTAGE_FACTOR_U128;
        Self {
            reputation_gain_min_accuracy: 9 * q / 10,
            reputation_gain_peer_factor: 95 * q / 100,
            reputation_accuracy_tolerance: q / 10,
            max_reputation_decrease: q / 10,
            max_reputation_increase: q / 20,
            performance_threshold: 0,
            probation_promotion_reputation: q,
        }
    }
}

impl MatrixReputation {
    pub(crate) fn is_valid(&self) -> bool {
        let q = PERCENTAGE_FACTOR_U128;
        self.reputation_gain_min_accuracy > 0
            && self.reputation_gain_min_accuracy < q
            && self.reputation_gain_peer_factor < q
            && self.reputation_accuracy_tolerance <= q
            && self.max_reputation_decrease <= q
            && self.max_reputation_increase <= q
            && self.performance_threshold < q
            && self.probation_promotion_reputation <= q
    }

    fn values(&self) -> [u128; 7] {
        [
            self.reputation_gain_min_accuracy,
            self.reputation_gain_peer_factor,
            self.reputation_accuracy_tolerance,
            self.max_reputation_decrease,
            self.max_reputation_increase,
            self.performance_threshold,
            self.probation_promotion_reputation,
        ]
    }
}

/// Inclusive per-field limits. The collective may narrow a field to a single value.
#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct MatrixReputationBounds {
    pub min: MatrixReputation,
    pub max: MatrixReputation,
}

impl Default for MatrixReputationBounds {
    fn default() -> Self {
        let q = PERCENTAGE_FACTOR_U128;
        Self {
            min: MatrixReputation {
                reputation_gain_min_accuracy: 80 * q / 100,
                reputation_gain_peer_factor: 90 * q / 100,
                reputation_accuracy_tolerance: 5 * q / 100,
                max_reputation_decrease: q / 100,
                max_reputation_increase: 0,
                performance_threshold: 0,
                probation_promotion_reputation: 80 * q / 100,
            },
            max: MatrixReputation {
                reputation_gain_min_accuracy: 95 * q / 100,
                reputation_gain_peer_factor: 99 * q / 100,
                reputation_accuracy_tolerance: 20 * q / 100,
                max_reputation_decrease: q / 10,
                max_reputation_increase: 7 * q / 100,
                performance_threshold: q / 2,
                probation_promotion_reputation: q,
            },
        }
    }
}

impl MatrixReputationBounds {
    pub(crate) fn is_valid(&self) -> bool {
        self.min.is_valid()
            && self.max.is_valid()
            && self
                .min
                .values()
                .iter()
                .zip(self.max.values())
                .all(|(min, max)| *min <= max)
    }

    pub(crate) fn contains(&self, value: &MatrixReputation) -> bool {
        self.is_valid()
            && value.is_valid()
            && value
                .values()
                .iter()
                .zip(self.min.values())
                .zip(self.max.values())
                .all(|((value, min), max)| min <= *value && *value <= max)
    }

    /// Tightening limits constrains old owner requests and defaults without a subnet scan.
    /// Malformed policy or limits supply no usable snapshot.
    pub(crate) fn clamp(&self, value: MatrixReputation) -> Option<MatrixReputation> {
        if !self.is_valid() || !value.is_valid() {
            return None;
        }
        Some(MatrixReputation {
            reputation_gain_min_accuracy: value.reputation_gain_min_accuracy.clamp(
                self.min.reputation_gain_min_accuracy,
                self.max.reputation_gain_min_accuracy,
            ),
            reputation_gain_peer_factor: value.reputation_gain_peer_factor.clamp(
                self.min.reputation_gain_peer_factor,
                self.max.reputation_gain_peer_factor,
            ),
            reputation_accuracy_tolerance: value.reputation_accuracy_tolerance.clamp(
                self.min.reputation_accuracy_tolerance,
                self.max.reputation_accuracy_tolerance,
            ),
            max_reputation_decrease: value.max_reputation_decrease.clamp(
                self.min.max_reputation_decrease,
                self.max.max_reputation_decrease,
            ),
            max_reputation_increase: value.max_reputation_increase.clamp(
                self.min.max_reputation_increase,
                self.max.max_reputation_increase,
            ),
            performance_threshold: value.performance_threshold.clamp(
                self.min.performance_threshold,
                self.max.performance_threshold,
            ),
            probation_promotion_reputation: value.probation_promotion_reputation.clamp(
                self.min.probation_promotion_reputation,
                self.max.probation_promotion_reputation,
            ),
        })
    }
}

#[derive(Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo)]
pub struct PendingMatrixReputation {
    pub effective_subnet_epoch: u32,
    pub reputation: MatrixReputation,
}

#[derive(
    Default, Encode, Decode, DecodeWithMemTracking, Clone, Copy, PartialEq, Eq, Debug, TypeInfo,
)]
pub struct MatrixReputationSchedule {
    pub current: MatrixReputation,
    pub pending: Option<PendingMatrixReputation>,
}

impl MatrixReputationSchedule {
    pub fn for_epoch(&self, epoch: u32) -> MatrixReputation {
        match self.pending {
            Some(pending) if epoch >= pending.effective_subnet_epoch => pending.reputation,
            _ => self.current,
        }
    }
}

impl<T: Config> Pallet<T> {
    /// Resolve requested policy for a subnet epoch under the current collective limits.
    /// Existing rounds use their stored reputation snapshot instead.
    pub fn matrix_reputation_for_epoch(subnet_id: u32, epoch: u32) -> Option<MatrixReputation> {
        MatrixReputationLimits::<T>::get()
            .clamp(SubnetMatrixReputation::<T>::get(subnet_id).for_epoch(epoch))
    }
}
