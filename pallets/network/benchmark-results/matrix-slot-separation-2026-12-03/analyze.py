import csv, importlib.util, json, math, statistics
from pathlib import Path
out=Path(__file__).resolve().parent
root=out.parents[3]
spec=importlib.util.spec_from_file_location('models',root/'.maintain/capacity-generated-model.py')
models=importlib.util.module_from_spec(spec); spec.loader.exec_module(models)
fitted=models.models(out/'weights.rs')
rows=[]
for batch in json.loads((out/'results.json').read_text()):
    ts=batch['time_results']; ds=batch['db_results']
    assert len(ts)==40 and len(ds)==2
    assert all(s['components'] in ([['n',128]],[['n',129]]) for s in ts+ds)
    times=sorted(s['extrinsic_time']/1e6 for s in ts)
    reads=max(s['reads'] for s in ds); writes=max(s['writes'] for s in ds)
    model=fitted[batch['benchmark']]
    proof=max(model['base'][1]+model['slopes'].get('n',[0,0])[1]*n for n in (128,129))
    total=max(times)+reads*.025+writes*.1
    rows.append(dict(benchmark=batch['benchmark'],nodes=64,timing_samples=len(ts),storage_samples=len(ds),median_ms=statistics.median(times),p95_ms=times[math.ceil(.95*len(times))-1],maximum_ms=max(times),reads=reads,writes=writes,weight_ms=total,estimated_proof_bytes=proof,recorded_proof_bytes=max(s['proof_size'] for s in ts+ds),hook_time_pct=total/10,hook_proof_pct=proof/16777216*100))
hooks=[r for r in rows if r['benchmark'].startswith('matrix_slot_')]
summary={'limits':{'block_ref_time':2000000000000,'block_proof_size':33554432,'network_hook_ref_time':1000000000000,'network_hook_proof_size':16777216},'worst_hook':max(hooks,key=lambda r:r['weight_ms']),'largest_hook_proof':max(hooks,key=lambda r:r['estimated_proof_bytes']),'measurements':rows}
(out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
with (out/'measurements.csv').open('w') as f:
    w=csv.DictWriter(f,fieldnames=rows[0].keys()); w.writeheader(); w.writerows(rows)
print(json.dumps({k:v for k,v in summary.items() if k!='measurements'},indent=2))
