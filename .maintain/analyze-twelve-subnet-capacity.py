#!/usr/bin/env python3
"""Reproduce declared-weight projections and an optimistic 12-subnet scheduler.

Input: twelve_subnet_extrinsic_weight_report output. This is capacity accounting,
not a timing benchmark or a network load test. No production configuration changes.
"""
import argparse
import csv
from collections import deque
import json
from pathlib import Path
import re
import random


def add(a, b):
    return tuple(x + y for x, y in zip(a, b))


def scale(a, n):
    return tuple(x * n for x in a)


def subtract(a, b):
    return tuple(x - y for x, y in zip(a, b))


def fit(budget, cost):
    return max(0, min(int(b // c) for b, c in zip(budget, cost) if c))


def simulate(calls, block, normal, matrix, users, current_matrix=False, epochs=60):
    """Consensus-first EDF, evenly interleaved Matrix assignments, FIFO users.

    Matrix commits/reveals are separate jobs. Only zero-deadline-miss schedules
    can establish that all commits precede their reveals. Overloaded schedules
    are demand probes, not predictions of the resulting valid chain state.
    Attestation proposals must fit on election blocks; attestations arrive one
    block later. User latency ignores pool priority, finality and networking.
    """
    matrix_slots = {4 + i * 12 // matrix for i in range(matrix)} if matrix else set()
    jobs, user_queue = [], deque()
    missed, proposed, user_included = 0, 0, 0
    wait_max, backlog_start, backlog_end, backlog_max = 0, 0, 0, 0
    measured_blocks, available = 0, (0, 0, 0)
    warmup = 20 * 20
    for height in range(epochs * 20):
        phase = height % 20
        if phase < 4:
            hook = (block[0] // 2, block[1] // 2, 0)
        elif phase < 16:
            if phase in matrix_slots and current_matrix:
                hook = (609_715_670_399, 8_548_404, 0)
            else:
                percentage = 40 if phase in matrix_slots else 20
                hook = (block[0] * percentage // 100, block[1] * percentage // 100, 0)
        else:
            hook = (0, 0, 0)
        remaining = subtract(block, add(hook, (100_000_000_000, 1024 * 1024, 1024)))
        remaining = tuple(min(a, b) for a, b in zip(remaining, normal))
        if height >= warmup:
            available = add(available, remaining)
            measured_blocks += 1
        if height == warmup:
            backlog_start = sum(j[2] for j in user_queue)

        keep = []
        for deadline, kind, count in jobs:
            if deadline <= height:
                if height >= warmup:
                    missed += count
            else:
                keep.append([deadline, kind, count])
        jobs = keep

        for slot in range(4, 16):
            age = (phase - slot) % 20
            if slot in matrix_slots:
                if age in (0, 10):
                    jobs.append([height + 10, 'matrix_commit' if age == 0 else 'matrix_reveal', 128])
            elif age == 0:
                assert fit(remaining, calls['attestation_proposal']) >= 1
                remaining = subtract(remaining, calls['attestation_proposal'])
                if height >= warmup:
                    proposed += 1
            elif age == 1:
                jobs.append([height + 19, 'attest', 127])

        # Low-rate 30-tx blocks alternate which delegate pool gets the odd call.
        transfers = users * 9 // 10
        delegates = users - transfers
        subnet = delegates // 2 + (delegates % 2 if height % 2 == 0 else 0)
        for kind, count in [('transfer', transfers), ('subnet_delegate_stake', subnet),
                            ('validator_delegate_stake', delegates - subnet)]:
            if count:
                user_queue.append([height, kind, count])
        jobs.sort(key=lambda j: (j[0], j[1]))
        for job in jobs:
            count = min(job[2], fit(remaining, calls[job[1]]))
            remaining = subtract(remaining, scale(calls[job[1]], count))
            job[2] -= count
        jobs = [j for j in jobs if j[2]]
        while user_queue:
            arrival, kind, count = user_queue[0]
            accepted = min(count, fit(remaining, calls[kind]))
            if not accepted:
                break
            remaining = subtract(remaining, scale(calls[kind], accepted))
            if height >= warmup:
                user_included += accepted
                wait_max = max(wait_max, height - arrival)
            if accepted == count:
                user_queue.popleft()
            else:
                user_queue[0][2] -= accepted
        if height >= warmup:
            backlog_max = max(backlog_max, sum(j[2] for j in user_queue))
    backlog_end = sum(j[2] for j in user_queue)
    return dict(matrix_subnets=matrix, attestation_subnets=12 - matrix,
        user_txs_per_block=users, hook_model='current_matrix' if current_matrix else '40_percent_matrix',
        missed_consensus_jobs=missed, user_backlog_growth=backlog_end - backlog_start,
        maximum_user_backlog=backlog_max, maximum_observed_user_wait_blocks=wait_max,
        user_txs_included_per_block=user_included / measured_blocks,
        average_normal_budget_ms=available[0] / measured_blocks / 1e9,
        average_normal_proof_bytes=available[1] / measured_blocks,
        stable_in_this_model=missed == 0 and backlog_end <= backlog_start)


def paced_plan(calls, block, normal, matrix, users, current_matrix=False):
    """Construct an integer periodic schedule; failure to find one is not infeasibility.

    Reserve users in every block, then place consensus calls within valid windows
    to balance time and proof. Successful plans check every individual block and
    place all required calls. This assumes off-chain workers follow the plan.
    """
    slots = {4 + i * 12 // matrix for i in range(matrix)} if matrix else set()
    limits, base, initial_counts, groups = [], [], [], []
    for phase in range(20):
        if phase < 4:
            hook = (block[0] // 2, block[1] // 2, 0)
        elif phase in slots and current_matrix:
            hook = (609_715_670_399, 8_548_404, 0)
        elif phase < 16:
            percent = 40 if phase in slots else 20
            hook = (block[0] * percent // 100, block[1] * percent // 100, 0)
        else:
            hook = (0, 0, 0)
        limits.append(tuple(min(a, b) for a, b in zip(normal,
            subtract(block, add(hook, (100_000_000_000, 1024 * 1024, 1024))))))
        transfers = users * 9 // 10
        delegates = users - transfers
        sub = delegates // 2 + (delegates % 2 if phase % 2 == 0 else 0)
        counts = dict(transfer=transfers, subnet_delegate_stake=sub,
                      validator_delegate_stake=delegates - sub)
        if 4 <= phase < 16 and phase not in slots:
            counts['attestation_proposal'] = 1
        initial_counts.append(counts)
        used = (0, 0, 0)
        for kind, count in counts.items():
            used = add(used, scale(calls[kind], count))
        base.append(used)
    for slot in range(4, 16):
        if slot in slots:
            for offset, kind in [(0, 'matrix_commit'), (10, 'matrix_reveal')]:
                groups.append((slot, kind, 128, [(slot + offset + i) % 20 for i in range(10)]))
        else:
            groups.append((slot, 'attest', 127, [(slot + i) % 20 for i in range(1, 20)]))
    for trial in range(20):
        used = list(base)
        counts = [dict(c) for c in initial_counts]
        work, allocation = [], []
        for slot, kind, count, allowed in groups:
            work.extend([(slot, kind, allowed)] * count)
        random.Random(trial).shuffle(work)
        work.sort(key=lambda job: job[1] == 'attest')
        failed = False
        for slot, kind, allowed in work:
            choices = []
            for phase in allowed:
                new = add(used[phase], calls[kind])
                if all(a <= b for a, b in zip(new, limits[phase])):
                    delta = sum((new[d]/limits[phase][d])**2 -
                                (used[phase][d]/limits[phase][d])**2 for d in range(2))
                    choices.append((delta, phase, new))
            if not choices:
                failed = True
                break
            _, phase, new = min(choices)
            used[phase] = new
            counts[phase][kind] = counts[phase].get(kind, 0) + 1
            allocation.append(dict(subnet_slot=slot, call=kind, block_phase=phase))
        if failed:
            continue
        for phase in range(20):
            assert all(a <= b for a, b in zip(used[phase], limits[phase]))
        assert len(allocation) == sum(g[2] for g in groups)
        return dict(found=True, matrix_subnets=matrix, user_txs_per_block=users,
            current_matrix=current_matrix, trial=trial, assignments=allocation,
            blocks=[dict(phase=b, is_matrix_slot=b in slots, calls=counts[b],
                used_ref_time=used[b][0], used_proof_bytes=used[b][1],
                remaining_ref_time=limits[b][0]-used[b][0],
                remaining_proof_bytes=limits[b][1]-used[b][1]) for b in range(20)])
    return dict(found=False, matrix_subnets=matrix, user_txs_per_block=users,
                current_matrix=current_matrix)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    args = parser.parse_args()
    out = args.directory
    log = (out / 'runtime-weights.log').read_text()
    calls = {name: tuple(map(int, (time, proof, length))) for name, time, proof, length in
             re.findall(r'capacity_call,(\w+),(\d+),(\d+),(\d+)', log)}
    limits = {name: (int(time), int(proof)) for name, time, proof in
              re.findall(r'capacity_limit,(\w+),(\d+),(\d+)', log)}
    assert int(re.search(r'capacity_epoch,(\d+)', log)[1]) == 20
    normal_length = int(re.search(r'capacity_length,(\d+)', log)[1])
    assert len(calls) == 9
    block = (*limits['block'], normal_length)
    normal = (*limits['normal'], normal_length)
    user = add(scale(calls['transfer'], .9), add(scale(calls['subnet_delegate_stake'], .05),
                                                scale(calls['validator_delegate_stake'], .05)))
    matrix_epoch = scale(add(calls['matrix_commit'], calls['matrix_reveal']), 128)
    attestation_epoch = add(calls['attestation_proposal'], scale(calls['attest'], 127))
    call_rows = [dict(call=k, ref_time=v[0], time_ms=v[0] / 1e9, proof_bytes=v[1], encoded_bytes=v[2])
                 for k, v in calls.items()]
    budgets = {}
    for label, hook in [('matrix_40_percent', (block[0] * 40 // 100, block[1] * 40 // 100, 0)),
                        ('attestation_20_percent', (block[0] * 20 // 100, block[1] * 20 // 100, 0)),
                        ('matrix_current_full_queue', (609_715_670_399, 8_548_404, 0))]:
        budget = tuple(min(a, b) for a, b in zip(subtract(block,
            add(hook, (100_000_000_000, 1024 * 1024, 1024))), normal))
        budgets[label] = dict(time_ms=budget[0]/1e9, proof_bytes=budget[1],
            maximum_single_type={k: fit(budget, v) for k, v in calls.items()})
    scenarios = [(0, 300), (1, 300), (2, 30), (2, 300), (3, 30), (3, 300), (4, 0),
                 (6, 300), (12, 300), (0, 1000), (1, 1000)]
    rows, simulations = [], []
    for matrix, users in scenarios:
        consensus = scale(add(scale(matrix_epoch, matrix), scale(attestation_epoch, 12 - matrix)), 1/20)
        demand = add(consensus, scale(user, users))
        rows.append(dict(matrix_subnets=matrix, attestation_subnets=12-matrix,
            user_txs_per_block=users, consensus_ms_per_block=consensus[0]/1e9,
            user_ms_per_block=user[0]*users/1e9, demand_ms_per_block=demand[0]/1e9,
            demand_proof_bytes_per_block=demand[1],
            matrix_slot_time_left_ms=budgets['matrix_40_percent']['time_ms']-demand[0]/1e9,
            attestation_slot_time_left_ms=budgets['attestation_20_percent']['time_ms']-demand[0]/1e9))
        for current in (False, True):
            simulations.append(simulate(calls, block, normal, matrix, users, current))
    for name, data in [('calls.csv', call_rows), ('projections.csv', rows), ('simulation.csv', simulations)]:
        with (out / name).open('w') as f:
            writer = csv.DictWriter(f, fieldnames=data[0].keys())
            writer.writeheader(); writer.writerows(data)
    paced = []
    for matrix, users in [(0, 300), (1, 300), (2, 300), (2, 30), (3, 0), (3, 30),
                          (3, 300), (6, 300), (12, 300)]:
        for current in (False, True):
            plan = paced_plan(calls, block, normal, matrix, users, current)
            filename = f'paced-m{matrix}-users{users}-{"current" if current else "stress"}.json'
            (out / filename).write_text(json.dumps(plan, indent=2)+'\n')
            paced.append(dict(matrix_subnets=matrix, users_per_block=users,
                              current_matrix=current, found=plan['found'], file=filename))
    summary = dict(limits=limits, normal_length=normal_length, epoch_blocks=20,
        user_average_ms=user[0]/1e9, matrix_subnet_ms_per_epoch=matrix_epoch[0]/1e9,
        attestation_subnet_ms_per_epoch=attestation_epoch[0]/1e9,
        budgets=budgets, projections=rows, simulation=simulations, paced_plans=paced)
    (out / 'summary.json').write_text(json.dumps(summary, indent=2)+'\n')
    print(json.dumps(summary, indent=2))


if __name__ == '__main__':
    main()
