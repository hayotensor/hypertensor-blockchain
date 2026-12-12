import csv, importlib.util, json, math, pathlib, statistics
root=pathlib.Path(__file__).resolve().parents[4]
out=pathlib.Path(__file__).resolve().parent
spec=importlib.util.spec_from_file_location('models',root/'.maintain/capacity-generated-model.py');models=importlib.util.module_from_spec(spec);spec.loader.exec_module(models)
rows=[]
for n in (64,256):
 d=out/f'n-{n}'; fitted=models.models(d/'weights.rs')
 for batch in json.loads((d/'results.json').read_text()):
  ts=batch['time_results']; dbs=batch['db_results']; assert ts and dbs
  assert all(s['components'] in ([['n',2*n]],[['n',2*n+1]]) for s in ts+dbs)
  values=sorted(s['extrinsic_time']/1e6 for s in ts)
  reads=max(s['reads'] for s in dbs);writes=max(s['writes'] for s in dbs)
  model=fitted[batch['benchmark']];proof=max(model['base'][1]+model['slopes'].get('n',[0,0])[1]*i for i in (2*n,2*n+1))
  total=max(values)+reads*.025+writes*.1
  rows.append(dict(nodes=n,benchmark=batch['benchmark'],timing_samples=len(ts),storage_samples=len(dbs),median_ms=statistics.median(values),p95_ms=values[math.ceil(.95*len(values))-1],maximum_ms=max(values),reads=reads,writes=writes,db_ms=reads*.025+writes*.1,weight_ms=total,weight_ref_time=round(total*1e9),estimated_proof_bytes=proof,recorded_proof_bytes=max(s['proof_size'] for s in ts+dbs),hook_time_pct=total/10,hook_proof_pct=proof/16777216*100,block_time_pct=total/20,block_proof_pct=proof/33554432*100))
with (out/'measurements.csv').open('w') as f:
 w=csv.DictWriter(f,fieldnames=rows[0].keys());w.writeheader();w.writerows(rows)
summary=[]
for n in (64,256):
 group=[r for r in rows if r['nodes']==n];hooks=[r for r in group if '_hook_' in r['benchmark']];slots=[r for r in group if r['benchmark'].split('capacity_matrix_')[1] in ('slot','reputation_cap','failed_credits','promotions','sparse_stake','no_scores')]
 worst=max(hooks,key=lambda x:x['weight_ms']);proof=max(hooks,key=lambda x:x['estimated_proof_bytes'])
 combined=max(worst['weight_ms'],max(r['weight_ms'] for r in slots)+1)
 combined_proof=max(proof['estimated_proof_bytes'],max(r['estimated_proof_bytes'] for r in slots)+32768)
 item=dict(nodes=n,worst_full_hook=worst,largest_full_hook_proof=proof,combined_envelope_ms=combined,combined_envelope_proof_bytes=combined_proof,combined_hook_time_pct=combined/10,combined_hook_proof_pct=combined_proof/16777216*100)
 summary.append(item)
 print(json.dumps(item,indent=2))
(out/'summary.json').write_text(json.dumps({'limits':{'block_ref_time':2000000000000,'block_proof_size':33554432,'network_hook_ref_time':1000000000000,'network_hook_proof_size':16777216},'nodes':summary,'measurements':rows},indent=2)+'\n')
