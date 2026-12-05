"""Median and IQR of each metric in a set of bench runs.

Usage: python research/summary.py <runs.txt>...

Each file holds `METRIC <name> <value>` lines (the output of measurement
runs). Prints one line per metric: `<name> <runs> <median> <iqr>`, where the IQR
is the half-width (Q3 - Q1) / 2, the `±` the write-ups quote.
"""

import statistics
import sys


def read(paths: list[str]) -> dict[str, list[float]]:
    values: dict[str, list[float]] = {}
    for path in paths:
        with open(path) as f:
            for line in f:
                parts = line.split()
                if len(parts) == 3 and parts[0] == "METRIC":
                    values.setdefault(parts[1], []).append(float(parts[2]))
    return values


def main() -> None:
    values = read(sys.argv[1:])
    if not values:
        raise SystemExit("no METRIC lines found")
    for name, runs in values.items():
        q1, _, q3 = statistics.quantiles(runs, n=4) if len(runs) > 1 else (0, 0, 0)
        print(f"{name} {len(runs)} {statistics.median(runs):.4g} {(q3 - q1) / 2:.2g}")


if __name__ == "__main__":
    main()
