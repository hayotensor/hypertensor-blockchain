#!/usr/bin/env python3
"""Rebuild the Matrix README's static figures with Matplotlib.

Documentation examples only: this is not runtime or benchmark code. Formula sources:
../math.rs (normalization, accuracy, reputation_rates) and ../settlement.rs.
Run from any directory; --preview-dir additionally writes PNGs for visual inspection.
"""
from __future__ import annotations

import argparse
import json
from fractions import Fraction
from pathlib import Path

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.ticker import PercentFormatter
import numpy as np

Q = 10**18
ACCURACY_ERROR_THRESHOLD = Q // 2
GAIN_MIN_ACCURACY = 9 * Q // 10
GAIN_PEER_FACTOR = 95 * Q // 100
ACCURACY_TOLERANCE = Q // 10
MAX_GAIN = Q // 20
MAX_LOSS = Q // 10
MIN_REPUTATION = Q // 10
ROOT = Path(__file__).resolve().parent
COLORS = {"gain": "#047857", "loss": "#c2410c", "blue": "#2563eb", "purple": "#7c3aed", "ink": "#172033"}
plt.rcParams.update({
    "font.family": "DejaVu Sans", "font.size": 12, "axes.titlesize": 15,
    "axes.labelsize": 12, "figure.facecolor": "white", "axes.facecolor": "white",
    "text.color": COLORS["ink"], "axes.labelcolor": COLORS["ink"],
    "axes.spines.top": False, "axes.spines.right": False,
    "svg.fonttype": "none", "svg.hashsalt": "matrix-consensus-guide",
})


def normalize(values):
    total = sum(values.values())
    if total == 0:
        return dict.fromkeys(values, 0)
    shares = {key: value * Q // total for key, value in values.items()}
    remaining = Q - sum(shares.values())
    order = sorted(values, key=lambda key: (-(values[key] * Q % total), key))
    for key in order[:remaining]:
        shares[key] += 1
    return shares


def thresholds(peer_median):
    loss = max(0, peer_median - ACCURACY_TOLERANCE)
    gain = max(GAIN_MIN_ACCURACY, GAIN_PEER_FACTOR * peer_median // Q, loss)
    return gain, loss


def rates(accuracy, cutoff, maximum_gain=MAX_GAIN, maximum_loss=MAX_LOSS):
    """Linear Q18 rates with one division, matching the runtime's rounding."""
    gain, loss = cutoff
    if accuracy > gain:
        return maximum_gain * (accuracy - gain) // (Q - gain), 0
    if accuracy < loss:
        return 0, maximum_loss * (loss - accuracy) // loss
    return 0, 0


def next_reputation(previous, accuracy, cutoff, penalties=()):
    gain, loss = rates(accuracy, cutoff)
    value = min(Q, previous + previous * gain // Q)
    value -= value * loss // Q
    for penalty in penalties:
        value -= value * penalty // Q
    return max(value, previous - previous * MAX_LOSS // Q)


def worked_example():
    # All three Active nodes reveal and receive assessments. Default stake transforms.
    stake = {"A": 50, "B": 30, "C": 20}
    rows = {
        "A": {"B": 8 * Q // 10, "C": 2 * Q // 10},
        "B": {"A": 6 * Q // 10, "C": 4 * Q // 10},
        "C": {"A": 2 * Q // 10, "B": 8 * Q // 10},
    }
    performance, references, accuracy = {}, {}, {}
    for node in stake:
        voters = [v for v in stake if v != node]
        performance[node] = sum(stake[v] * rows[v][node] for v in voters) // sum(stake[v] for v in voters)
        reference = {}
        for target in rows[node]:
            others = [v for v in stake if v != node and v != target]
            reference[target] = sum(stake[v] * rows[v][target] for v in others) // sum(stake[v] for v in others)
        references[node] = reference
        errors = [abs(value - reference[target]) for target, value in rows[node].items()]
        tau_squared = ACCURACY_ERROR_THRESHOLD**2
        accuracy[node] = sum(Q * max(0, tau_squared - error**2) // tau_squared for error in errors) // len(reference)
    # Every node in this example has an external weighted assessment. The runtime
    # also includes assessed Active workers who do not submit rows (accuracy zero).
    eligible = [node for node in stake if any(stake[v] > 0 for v in rows if v != node)]
    a_share = normalize({node: accuracy[node] for node in eligible})
    p_share = normalize({node: performance[node] for node in eligible})
    weight = normalize({node: (Q // 2) * a_share[node] + (Q // 2) * p_share[node] for node in stake})
    # Independent exact-rational checks for the worked example (within Q18 rounding).
    for node, expected in {"A": Fraction(11, 25), "B": Fraction(4, 5), "C": Fraction(11, 40)}.items():
        assert performance[node] == expected * Q
    for node, expected in {"A": Fraction(23, 25), "B": Fraction(3, 5), "C": Fraction(17, 25)}.items():
        assert abs(Fraction(accuracy[node], Q) - expected) <= Fraction(1, Q)
    assert sum(weight.values()) == Q
    return {"stake": stake, "rows": rows, "references": references, "performance": performance,
            "accuracy": accuracy, "accuracy_share": a_share, "performance_share": p_share, "weight": weight}


def save(fig, name, description, preview_dir):
    fig.savefig(ROOT / f"{name}.svg", bbox_inches="tight", metadata={"Date": None, "Title": name.replace("-", " "), "Description": description})
    if preview_dir:
        preview_dir.mkdir(parents=True, exist_ok=True)
        fig.savefig(preview_dir / f"{name}.png", dpi=140, bbox_inches="tight")
    plt.close(fig)


def scoring_figure(example, preview_dir):
    names = list(example["stake"])
    data = np.full((3, 3), np.nan)
    for row, node in enumerate(names):
        for col, target in enumerate(names):
            if node != target:
                data[row, col] = example["rows"][node][target] / Q
    fig, ax = plt.subplots(figsize=(8.8, 5.4), layout="constrained")
    palette = plt.colormaps["Blues"].copy()
    palette.set_bad("#f1f5f9")
    im = ax.imshow(data, vmin=0, vmax=1, cmap=palette)
    ax.set_xticks(range(3), names)
    ax.set_yticks(range(3), [f"{name}   |   voting weight {example['stake'][name]}" for name in names])
    ax.set_xlabel("Node being scored (column)")
    ax.set_ylabel("Node submitting scores (row)")
    ax.set_title("Absolute scores in a fully assessed example\nPartial rows are allowed; row sums are unrestricted", pad=15)
    for row in range(3):
        for col in range(3):
            value = data[row, col]
            ax.text(col, row, "No self-score" if np.isnan(value) else f"{value:.0%}", ha="center", va="center",
                    color="white" if value >= 0.6 else COLORS["ink"], fontsize=13)
    fig.colorbar(im, ax=ax, format=PercentFormatter(1), label="Absolute score on the subnet scale", shrink=0.85)
    save(fig, "score-matrix", "Three-node absolute score matrix with frozen voting weights 50, 30, 20. Diagonal entries are excluded, not zero votes.", preview_dir)


def emissions_figure(example, preview_dir):
    names = list(example["stake"])
    fig, axes = plt.subplots(1, 2, figsize=(12, 4.9), layout="constrained")
    positions = np.arange(3)
    a = np.array([example["accuracy_share"][n] / Q for n in names])
    p = np.array([example["performance_share"][n] / Q for n in names])
    axes[0].bar(positions - 0.18, a, width=0.36, color=COLORS["blue"], label="Normalized accuracy share")
    axes[0].bar(positions + 0.18, p, width=0.36, color=COLORS["purple"], label="Normalized performance share")
    axes[0].set_title("Normalize each factor separately")
    axes[0].legend(loc="upper left", fontsize=10)
    axes[1].bar(positions, a / 2, color=COLORS["blue"], label="Accuracy contribution (50%)")
    axes[1].bar(positions, p / 2, bottom=a / 2, color=COLORS["purple"], label="Performance contribution (50%)")
    for i, node in enumerate(names):
        axes[1].text(i, example["weight"][node] / Q + 0.015, f"{example['weight'][node] / Q:.2%}", ha="center")
    axes[1].set_title("Blend into the final emission share")
    axes[1].legend(loc="upper left", fontsize=10)
    for ax in axes:
        ax.set_xticks(positions, names)
        ax.set_xlabel("Assessed Active node")
        ax.set_ylim(0, 0.78)
        ax.yaxis.set_major_formatter(PercentFormatter(1))
        ax.grid(axis="y", alpha=0.2)
        ax.set_axisbelow(True)
    axes[0].set_ylabel("Share within the eligible reward cohort")
    save(fig, "emission-weights", "Worked example: each factor normalizes across assessed Active nodes before a 50/50 blend; final shares sum to 100%.", preview_dir)


def rate_figure(preview_dir):
    x = np.linspace(0, 1, 1001)
    fig, axes = plt.subplots(1, 2, figsize=(12.2, 5.1), layout="constrained")
    for median, color in [(Q, COLORS["blue"]), (9 * Q // 10, COLORS["purple"]), (3 * Q // 10, COLORS["loss"])]:
        cutoff = thresholds(median)
        y = np.array([(lambda pair: pair[0] - pair[1])(rates(round(a * Q), cutoff)) / Q for a in x])
        for ax in axes:
            ax.plot(x, y, color=color, linewidth=2.4,
                    label=f"Peer median {median / Q:.0%}; loss < {cutoff[1] / Q:.0%}, gain > {cutoff[0] / Q:.0%}")
            for boundary in cutoff:
                ax.axvline(boundary / Q, color=color, linestyle="--", linewidth=0.8, alpha=0.6)
    for ax in axes:
        ax.axhline(0, color="#64748b", linewidth=0.8)
        ax.xaxis.set_major_formatter(PercentFormatter(1))
        ax.yaxis.set_major_formatter(PercentFormatter(1))
        ax.set_xlabel("Raw scoring accuracy")
        ax.set_ylabel("Rate as a fraction of starting reputation")
        ax.grid(alpha=0.15)
        ax.legend(loc="upper left", fontsize=10)
    axes[0].set_title("Linear accuracy gains and losses")
    axes[0].set_xlim(0, 1)
    axes[0].set_ylim(-0.11, 0.075)
    axes[1].set_title("Close-up around the neutral bands")
    axes[1].set_xlim(0.80, 1.005)
    axes[1].set_ylim(-0.025, 0.075)
    save(fig, "reputation-rates", "Losses start ten percentage points below the peer median. Gains require the greater of 90% accuracy and 95% of the peer median. Linear maximum gain 5%, maximum loss 10%. Service penalties excluded from this rate plot.", preview_dir)


def history_figure(preview_dir):
    fig, ax = plt.subplots(figsize=(11.3, 5.6), layout="constrained")
    cutoff = thresholds(Q)
    cases = [(Q, COLORS["gain"], "100% accuracy: +5% / round"),
             (97 * Q // 100, COLORS["blue"], "97% accuracy: +2% / round"),
             (95 * Q // 100, "#64748b", "95% accuracy: unchanged"),
             (45 * Q // 100, "#d97706", "45% accuracy: −5% / round"),
             (0, COLORS["loss"], "0% accuracy: −10% / round")]
    removals = {}
    for accuracy, color, label in cases:
        history = [4 * Q // 5]
        for _ in range(45):
            if history[-1] < MIN_REPUTATION:
                break
            history.append(next_reputation(history[-1], accuracy, cutoff))
        x = list(range(len(history)))
        y = [v / Q for v in history]
        ax.plot(x, y, color=color, linewidth=2.3, label=label,
                linestyle="--" if cutoff[1] <= accuracy <= cutoff[0] else "-")
        if history[-1] < MIN_REPUTATION:
            ax.plot(x[-1], y[-1], marker="X", markersize=10, color=color)
            ax.annotate(f"Removal scheduled\nafter round {x[-1]}", (x[-1], y[-1]),
                        (x[-1] - 4, y[-1] + 0.17), fontsize=10,
                        arrowprops={"arrowstyle": "->", "color": color})
            removals[str(accuracy)] = x[-1]
    ax.axhline(0.1, color="#64748b", linewidth=1, linestyle=":")
    ax.text(0.4, 0.115, "Default minimum reputation: 10%", fontsize=10, color="#475569")
    ax.set_title("Repeated qualifying rounds, starting at 80% reputation\nFixed perfect peer median; no service penalties; trajectories stop at removal", pad=14)
    ax.set_xlabel("Completed rounds with usable accuracy evidence")
    ax.set_ylabel("Node reputation")
    ax.set_xlim(0, 45)
    ax.set_ylim(0, 1.07)
    ax.yaxis.set_major_formatter(PercentFormatter(1))
    ax.grid(alpha=0.15)
    ax.legend(loc="center right", fontsize=10, framealpha=0.97)
    assert removals[str(0)] == 20
    assert removals[str(45 * Q // 100)] == 41
    save(fig, "reputation-over-rounds", "Illustration with default peer-relative loss tolerance and separate gain policy, fixed perfect peers, and a 10% removal minimum. No service penalties, policy changes or pauses; removal occurs strictly below the minimum.", preview_dir)
    return removals


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview-dir", type=Path)
    args = parser.parse_args()
    cutoff = thresholds(Q)
    assert cutoff == (95 * Q // 100, 90 * Q // 100)
    assert thresholds(0) == (90 * Q // 100, 0)
    assert rates(3 * Q // 10, thresholds(3 * Q // 10)) == (0, 0)
    assert rates(0, thresholds(0)) == (0, 0)
    examples = []
    for accuracy, expected in [(Q, (Q // 20, 0)), (97 * Q // 100, (Q // 50, 0)),
                               (95 * Q // 100, (0, 0)), (45 * Q // 100, (0, Q // 20)), (0, (0, Q // 10))]:
        assert rates(accuracy, cutoff) == expected
        examples.append({"accuracy": accuracy, "gain_rate": expected[0], "loss_rate": expected[1],
                         "reputation_from_80_percent": next_reputation(4 * Q // 5, accuracy, cutoff)})
    assert next_reputation(4 * Q // 5, Q, cutoff, [Q // 10]) == 756 * Q // 1000
    assert next_reputation(4 * Q // 5, Q, cutoff, [Q // 10, Q // 10]) == 72 * Q // 100
    example = worked_example()
    scoring_figure(example, args.preview_dir)
    emissions_figure(example, args.preview_dir)
    rate_figure(args.preview_dir)
    removals = history_figure(args.preview_dir)
    payload = {"description": "Documentation examples, not benchmark measurements", "q18": Q,
               "parameters": {"accuracy_error_threshold": ACCURACY_ERROR_THRESHOLD},
               "reputation": {"reputation_gain_min_accuracy": GAIN_MIN_ACCURACY, "reputation_gain_peer_factor": GAIN_PEER_FACTOR,
                              "reputation_accuracy_tolerance": ACCURACY_TOLERANCE,
                              "max_reputation_increase": MAX_GAIN,
                              "max_reputation_decrease": MAX_LOSS, "minimum_reputation": MIN_REPUTATION},
               "worked_example": example, "reputation_examples_with_perfect_peers": examples,
               "illustrative_removal_rounds_by_accuracy": removals}
    (ROOT / "examples.json").write_text(json.dumps(payload, indent=2) + "\n")
    for node in example["stake"]:
        print(node, {key: round(example[key][node] * 100 / Q, 6) for key in ["performance", "accuracy", "accuracy_share", "performance_share", "weight"]})
    print("Reputation example checks passed; removal rounds:", removals)


if __name__ == "__main__":
    main()
