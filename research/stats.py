"""Decide KEEP or REVERT for one metric from two sets of bench runs.

Usage: python research/stats.py <metric> <baseline.txt> <candidate.txt> [floor_pct]

Each file holds `METRIC <name> <value>` lines (the output of a measurement run).
Prints the median delta, a 95% bootstrap interval on the difference of
medians, and a verdict. KEEP needs both: the interval's lower bound above zero
(the gain is not noise) and a median gain above the effect floor (the gain is
worth a patch). The floor is max(MIN_FLOOR_PCT, SPREAD_MULT x BETWEEN_SESSION_PCT).
"""

import random
import statistics
import sys

MIN_FLOOR_PCT = 1.0
SPREAD_MULT = 5.0
# Median shift seen between fresh flashes of the same image (iteration 001: 0.07%).
BETWEEN_SESSION_PCT = 0.1
RESAMPLES = 10_000
SEED = 1


def read(path: str, metric: str) -> list[float]:
    values = []
    with open(path) as f:
        for line in f:
            parts = line.split()
            if len(parts) == 3 and parts[0] == "METRIC" and parts[1] == metric:
                values.append(float(parts[2]))
    if len(values) < 10:
        raise SystemExit(f"{path}: {len(values)} runs of {metric}, need at least 10")
    return values


def median_diff_ci(base: list[float], cand: list[float]) -> tuple[float, float]:
    rng = random.Random(SEED)
    diffs = sorted(
        statistics.median(rng.choices(cand, k=len(cand)))
        - statistics.median(rng.choices(base, k=len(base)))
        for _ in range(RESAMPLES)
    )
    return diffs[int(0.025 * RESAMPLES)], diffs[int(0.975 * RESAMPLES)]


def main() -> None:
    metric, base_path, cand_path = sys.argv[1:4]
    floor = (
        float(sys.argv[4])
        if len(sys.argv) > 4
        else max(MIN_FLOOR_PCT, SPREAD_MULT * BETWEEN_SESSION_PCT)
    )
    base, cand = read(base_path, metric), read(cand_path, metric)
    base_med, cand_med = statistics.median(base), statistics.median(cand)
    # A metric whose name ends in _s is a duration: lower is better, so a
    # gain is the baseline minus the candidate.
    gain = base_med - cand_med if metric.endswith("_s") else cand_med - base_med
    delta_pct = gain / base_med * 100
    lo, hi = (
        median_diff_ci(cand, base)
        if metric.endswith("_s")
        else median_diff_ci(base, cand)
    )
    significant = lo > 0
    material = delta_pct > floor
    print(
        f"{metric}: {base_med:g} -> {cand_med:g} (gain {delta_pct:+.2f}%), "
        f"95% CI of the gain [{lo:+.2f}, {hi:+.2f}], floor {floor:g}%, "
        f"runs {len(base)}/{len(cand)}: "
        + (
            "KEEP-eligible"
            if significant and material
            else "REVERT (not significant)"
            if not significant
            else "REVERT (below floor)"
        )
    )


if __name__ == "__main__":
    main()
