use super::*;

impl<T: Config> Pallet<T> {
    /// Incremental deletion, sharing the network's rotating history cursors and idle budget.
    pub(crate) fn prune_matrix_round(meter: &mut WeightMeter, subnet: u32, epoch: u32) -> bool {
        let row_weight = T::DbWeight::get()
            .reads_writes(2, 1)
            .saturating_add(Weight::from_parts(2_000_000, 8_192));
        for commitments in [false, true] {
            // Resume after the last raw key instead of revisiting backend entries
            // already deleted in this block's overlay. Each prefix has its own cursor.
            let mut last_key = None;
            let mut exhausted = false;
            for _ in 0..T::MaxMatrixSubnetNodesUpperBound::get() {
                if !meter.can_consume(row_weight) {
                    return false;
                }
                meter.consume(row_weight);
                let next = if commitments {
                    match last_key.take() {
                        Some(key) => {
                            MatrixCommitments::<T>::iter_key_prefix_from((subnet, epoch), key)
                                .next()
                        }
                        None => MatrixCommitments::<T>::iter_key_prefix((subnet, epoch)).next(),
                    }
                } else {
                    match last_key.take() {
                        Some(key) => {
                            MatrixRows::<T>::iter_key_prefix_from((subnet, epoch), key).next()
                        }
                        None => MatrixRows::<T>::iter_key_prefix((subnet, epoch)).next(),
                    }
                };
                let Some(node) = next else {
                    exhausted = true;
                    break;
                };
                if commitments {
                    last_key = Some(MatrixCommitments::<T>::hashed_key_for((
                        subnet, epoch, node,
                    )));
                    MatrixCommitments::<T>::remove((subnet, epoch, node));
                } else {
                    last_key = Some(MatrixRows::<T>::hashed_key_for((subnet, epoch, node)));
                    MatrixRows::<T>::remove((subnet, epoch, node));
                }
            }
            if !exhausted {
                return false;
            }
        }
        let finish = T::DbWeight::get()
            .writes(3)
            .saturating_add(Weight::from_parts(2_000_000, 32_768));
        if !meter.can_consume(finish) {
            return false;
        }
        meter.consume(finish);
        MatrixResults::<T>::remove(subnet, epoch);
        MatrixRounds::<T>::remove(subnet, epoch);
        ConsensusRoundSettlementStatus::<T>::remove(subnet, epoch);
        true
    }
}
