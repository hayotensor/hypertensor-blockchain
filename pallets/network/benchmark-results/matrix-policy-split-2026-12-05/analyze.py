#!/usr/bin/env python3
"""Check calibrated submission weights and independent policy storage reads."""
import json
from pathlib import Path
import re

HERE = Path(__file__).resolve().parent
NETWORK = HERE.parents[1]
raw = json.loads((HERE / 'results.json').read_text())
installed = (NETWORK / 'src/matrix_weights.rs').read_text()
methods = dict(re.findall(r'\tfn (\w+)\(\) -> Weight \{(.*?)\n\t\}', installed, re.S))
paths = []
for row in raw:
    body = methods[row['benchmark']]
    execution, proof = map(lambda s: int(s.replace('_', '')), re.search(
        r'Weight::from_parts\(([\d_]+), ([\d_]+)\)', body).groups())
    reads = int(re.search(r'\.reads\((\d+)_u64\)', body)[1])
    write_charge = re.search(r'\.writes\((\d+)_u64\)', body)
    writes = int(write_charge[1]) if write_charge else 0
    maximum = max(sample['extrinsic_time'] for sample in row['time_results'])
    assert execution >= maximum * 1200, row['benchmark']
    for sample in row['db_results']:
        assert sample['reads'] <= reads and sample['writes'] <= writes
        assert sample['proof_size'] <= proof
    # Runtime uses RocksDbWeight: 25 microseconds/read, 100 microseconds/write.
    ref_time = execution + reads * 25_000_000 + writes * 100_000_000
    paths.append(dict(benchmark=row['benchmark'], largest_sample_ns=maximum,
                      installed_execution_ps=execution, reads=reads, writes=writes,
                      charged_ref_time=ref_time, charged_proof_bytes=proof))

dispatch = {}
for operation in ('commit', 'reveal'):
    alternatives = [p for p in paths if p['benchmark'].startswith(operation)]
    dispatch[operation] = dict(
        ref_time=max(p['charged_ref_time'] for p in alternatives),
        proof_size=max(p['charged_proof_bytes'] for p in alternatives))

policy_source = (HERE / 'policy-weights.rs').read_text()
policy_raw = json.loads((HERE / 'policy-results.json').read_text())
policy = {}
for docs, name, body in re.findall(
        r'((?:\t///[^\n]*\n)+)\tfn (snapshot_\w+)\(\) -> Weight \{(.*?)\n\t\}',
        policy_source, re.S):
    keys = sorted(set(re.findall(r'Storage: `([^`]+)`', docs)))
    sample = next(r for r in policy_raw if r['benchmark'] == name)['db_results'][0]
    assert sample['writes'] == 0 and sample['repeat_writes'] == 0
    assert sample['repeat_reads'] == 0
    assert len(keys) == sample['reads']
    policy[name] = dict(reads=sample['reads'], writes=sample['writes'], storage=keys)

matrix_keys = set(policy['snapshot_matrix_policy']['storage'])
attestation_keys = set(policy['snapshot_attestation_policy']['storage'])
expected_matrix = {
    'SubnetOwnerPercentage', 'SubnetDelegateStakeRewardsPercentage',
    'PendingSubnetDelegateStakeRewardsPercentage', 'InConsensusSubnetReputationFactor',
    'MinSubnetNodes', 'MinSubnetNodeReputation', 'PendingMinSubnetNodeReputation',
    'SubnetNodeMinWeightDecreaseReputationThreshold',
    'PendingSubnetNodeMinWeightDecreaseReputationThreshold', 'ProbationRounds',
    'PendingProbationRounds', 'SubnetReputationFactorSchedules',
}
assert matrix_keys == {'Network::' + key for key in expected_matrix}
assert matrix_keys < attestation_keys
assert not {'Network::SubnetsData', 'Network::MatrixConfig'} & attestation_keys

summary = dict(paths=paths, dispatch=dispatch, policy=policy,
               validated_timing_samples=sum(len(r['time_results']) for r in raw),
               validated_storage_samples=sum(len(r['db_results']) for r in raw))
(HERE / 'weight-summary.json').write_text(json.dumps(summary, indent=2) + '\n')
print(json.dumps(dict(dispatch=dispatch, policy_reads={k: v['reads'] for k, v in policy.items()}), indent=2))
