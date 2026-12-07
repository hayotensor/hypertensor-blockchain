from pathlib import Path
import subprocess, tempfile
root=Path(__file__).resolve().parents[4]
out=Path(__file__).resolve().parent
prefix='\n#![allow(dead_code,unused_imports,unused_parens)]\nmod frame_support {\n    pub mod traits { pub trait Get<T> { fn get() -> T; } }\n    pub mod weights {\n        #[derive(Clone, Copy, Debug)]\n        pub struct Weight { pub time: u64, pub proof: u64 }\n        impl Weight {\n            pub const fn from_parts(time: u64, proof: u64) -> Self { Self { time, proof } }\n            pub fn saturating_add(self, rhs: Self) -> Self { Self::from_parts(self.time.saturating_add(rhs.time), self.proof.saturating_add(rhs.proof)) }\n            pub fn saturating_mul(self, x: u64) -> Self { Self::from_parts(self.time.saturating_mul(x), self.proof.saturating_mul(x)) }\n            pub fn max(self, rhs: Self) -> Self { Self::from_parts(self.time.max(rhs.time), self.proof.max(rhs.proof)) }\n        }\n        pub struct RuntimeDbWeight;\n        impl RuntimeDbWeight {\n            pub fn reads(&self, r: u64) -> Weight { Weight::from_parts(r.saturating_mul(25_000_000), 0) }\n            pub fn writes(&self, w: u64) -> Weight { Weight::from_parts(w.saturating_mul(100_000_000), 0) }\n            pub fn reads_writes(&self, r: u64, w: u64) -> Weight { self.reads(r).saturating_add(self.writes(w)) }\n        }\n        pub mod constants {\n            pub struct RocksDbWeight;\n            impl super::super::traits::Get<super::RuntimeDbWeight> for RocksDbWeight {\n                fn get() -> super::RuntimeDbWeight { super::RuntimeDbWeight }\n            }\n        }\n    }\n}\nmod frame_system {\n    pub trait Config { type DbWeight: super::frame_support::traits::Get<super::frame_support::weights::RuntimeDbWeight>; }\n}\nstruct Runtime;\nimpl frame_system::Config for Runtime { type DbWeight = frame_support::weights::constants::RocksDbWeight; }\n'
weights=(root/'pallets/network/src/weights.rs').read_text()
weights='\n'.join(line for line in weights.splitlines() if not line.startswith('//!') and not line.startswith('#!'))
main=r'''
fn report(label: &str, n: u32, w: Weight) {
    println!("{label},{n},{},{},{:.9},{:.6},{:.6}", w.time, w.proof, w.time as f64/1e9, w.time as f64/1e12*100.0, w.proof as f64/16777216.0*100.0);
}
fn main() {
    type W = SubstrateWeight<Runtime>;
    let db = RocksDbWeight::get();
    let lifecycle = db.reads(1).saturating_add(Weight::from_parts(0,3*1024+1024+1024+4096));
    let base = W::on_initialize_base().saturating_add(W::advance_overwatch_epoch_noop())
        .saturating_add(W::emission_slot_selector()).saturating_add(W::emission_step_selectors())
        .saturating_add(lifecycle);
    for h in [64u32,256] {
        let q=1u32;
        let accepted = W::emission_step(h)
            .saturating_add(W::emission_step_accepted_queue_mutations(q).max(W::emission_step_accepted_queue_mutations_front(q)))
            .saturating_add(W::emission_step_accepted_below_min_weight_reputation(h))
            .saturating_add(W::pending_consensus_operations_enqueue(h+3))
            .saturating_add(W::consensus_node_reward_snapshot().saturating_mul(u64::from(h)))
            .saturating_add(W::emission_step_accepted_non_attestor_reputation(h-3));
        let pending_slash = W::pending_node_slash_lock_read()
            .saturating_add(W::pending_node_slash_reservation_update())
            .saturating_add(W::pending_consensus_operation_enqueue());
        let shared = accepted.max(W::emission_step_rejected(h).saturating_add(pending_slash))
            .max(W::emission_step_cancelled())
            .saturating_add(W::consensus_settlement_recovery()).saturating_add(db.reads_writes(3,3))
            .saturating_add(Weight::from_parts(0,8192+4*(512+64)))
            .saturating_add(W::elect_validator(h)).saturating_add(lifecycle.saturating_mul(9));
        let matrix=shared.saturating_add(lifecycle)
            .saturating_add(Weight::from_parts(450_000_000_000,2*1024*1024))
            .saturating_add(db.reads_writes(603,150));
        let mandatory=base.saturating_add(matrix);
        let maintenance=W::pending_admitted_removal_scan(512)
            .saturating_add(W::pending_queued_removal_scan(64)).saturating_add(db.reads(2))
            .saturating_add(W::emission_step_queue(1)).saturating_add(lifecycle)
            .saturating_add(lifecycle).saturating_add(db.reads(2)).saturating_add(Weight::from_parts(0,8192))
            .saturating_add(W::pending_queued_removal_scan(64)).saturating_add(W::execute_ready_swap_selectors());
        report("mandatory",h,mandatory);
        report("maintenance",h,maintenance);
        report("hook_empty_queues",h,mandatory.saturating_add(maintenance));
    }
}
'''
with tempfile.TemporaryDirectory(prefix='matrix-charged-') as directory:
    temporary = Path(directory)
    (temporary/'charged.rs').write_text(prefix+weights+main)
    subprocess.run(['rustc','--edition=2021','-O',str(temporary/'charged.rs'),'-o',str(temporary/'charged')],check=True)
    with (out/'charged.csv').open('w') as f:
        f.write('scenario,matrix_ceiling,ref_time,proof_bytes,ms,hook_time_percent,hook_proof_percent\n')
        f.flush()
        subprocess.run([str(temporary/'charged')],stdout=f,check=True)
print((out/'charged.csv').read_text())
