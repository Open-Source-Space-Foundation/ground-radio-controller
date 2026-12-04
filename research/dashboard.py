"""Write research/dashboard.html from research/results.csv.

Run: python research/dashboard.py. The page is self-contained (inline CSS and
SVG, no network, no scripts) and is never edited by hand.
"""

import csv
import html
from pathlib import Path

HERE = Path(__file__).parent
W, H, PAD = 560, 180, 36

# Air-time ceiling for a 248-byte payload: a 252-byte LoRa packet at SF7, 125 kHz,
# CR 4/5, CRC on, 8-symbol preamble is 394.5 ms on air, so 248 / 0.3945 s.
MAX_BPS = 628.6
BOUNDS = {"link_one_to_two_Bps": MAX_BPS, "link_two_to_one_Bps": MAX_BPS}

CSS = """
:root{--bg:#fff;--fg:#1a1a1a;--mute:#666;--line:#ddd;--keep:#1a7f37;--rev:#c0392b;--base:#888;--band:#1a7f3722}
@media(prefers-color-scheme:dark){:root{--bg:#14171a;--fg:#e8e8e8;--mute:#9aa0a6;--line:#333;--keep:#4cc26b;--rev:#ff6b5e;--base:#999;--band:#4cc26b33}}
body{background:var(--bg);color:var(--fg);font:15px/1.4 system-ui,sans-serif;margin:0 auto;padding:16px;max-width:760px}
h1{font-size:1.3rem}h2{font-size:1.1rem;margin-top:2rem}h3{font-size:1rem;margin:1.2rem 0 .2rem}
svg{width:100%;height:auto}.mute{color:var(--mute)}
table{border-collapse:collapse;width:100%;font-size:.85rem}
th,td{border-bottom:1px solid var(--line);padding:4px 6px;text-align:right}
th:first-child,td:first-child,td.s,th.s{text-align:left}
a{color:inherit}.bad{color:var(--rev);font-weight:600}
"""


def load() -> list[dict]:
    with open(HERE / "results.csv", newline="") as f:
        return list(csv.DictReader(f))


def chart(rows: list[dict], bound: float | None = None) -> str:
    vals = [float(r["candidate_val"]) for r in rows]
    base = float(rows[0]["baseline_val"])
    ends = vals + [base] + ([bound] if bound else [])
    lo, hi = min(ends) * 0.99, max(ends) * 1.01
    n = max(len(rows) - 1, 1)

    def x(i: int) -> float:
        return PAD + i * (W - 2 * PAD) / n

    def y(v: float) -> float:
        return H - PAD - (v - lo) / (hi - lo or 1) * (H - 2 * PAD)

    out = [
        f'<svg viewBox="0 0 {W} {H}" role="img" aria-label="metric over iterations">'
    ]
    out.append(
        f'<line x1="{PAD}" x2="{W - PAD}" y1="{y(base):.1f}" y2="{y(base):.1f}" stroke="var(--base)" stroke-dasharray="4"/>'
    )
    out.append(
        f'<text x="{W - PAD}" y="{y(base) - 4:.1f}" text-anchor="end" font-size="10" fill="var(--mute)">baseline {base:g}</text>'
    )
    if bound:
        out.append(
            f'<line x1="{PAD}" x2="{W - PAD}" y1="{y(bound):.1f}" y2="{y(bound):.1f}" stroke="var(--fg)" stroke-dasharray="2 3"/>'
        )
        out.append(
            f'<text x="{W - PAD}" y="{y(bound) - 4:.1f}" text-anchor="end" font-size="10" fill="var(--fg)">air-time max {bound:g}</text>'
        )
    for i, r in enumerate(rows):
        v, iqr = float(r["candidate_val"]), float(r["iqr"])
        kept = r["verdict"] in ("kept", "baseline", "checkpoint")
        c = "var(--keep)" if kept else "var(--rev)"
        out.append(
            f'<rect x="{x(i) - 6:.1f}" y="{y(v + iqr):.1f}" width="12" height="{max(y(v - iqr) - y(v + iqr), 1):.1f}" fill="var(--band)"/>'
        )
        shape = (
            f'<circle cx="{x(i):.1f}" cy="{y(v):.1f}" r="4" fill="{c}"/>'
            if kept
            else f'<path d="M{x(i) - 4:.1f} {y(v) - 4:.1f}l8 8m0-8l-8 8" stroke="{c}" stroke-width="2"/>'
        )
        out.append(shape)
        out.append(
            f'<text x="{x(i):.1f}" y="{H - PAD + 14}" text-anchor="middle" font-size="10" fill="var(--mute)">{html.escape(r["iter"])}</text>'
        )
        out.append(
            f'<text x="{x(i):.1f}" y="{y(v) - 8:.1f}" text-anchor="middle" font-size="10" fill="var(--fg)">{v:g}</text>'
        )
    out.append("</svg>")
    return "".join(out)


def section(track: str, rows: list[dict]) -> str:
    parts = [f"<h2>{html.escape(track)}</h2>"]
    for metric in dict.fromkeys(r["metric"] for r in rows):
        mr = [r for r in rows if r["metric"] == metric]
        first = float(mr[0]["baseline_val"])
        kept = [float(r["candidate_val"]) for r in mr if r["verdict"] == "kept"]
        higher = mr[0]["direction"] == "higher"
        best = (max if higher else min)(kept) if kept else first
        cur = float(
            [r for r in mr if r["verdict"] in ("kept", "baseline", "checkpoint")][-1][
                "candidate_val"
            ]
        )
        bound = BOUNDS.get(metric)
        bound_note = (
            f" · {best / bound * 100:.1f}% of air-time max {bound:g}" if bound else ""
        )
        parts.append(
            f'<h3>{html.escape(metric)} <span class="mute">({html.escape(mr[0]["unit"])}, {mr[0]["direction"]} is better)</span></h3>'
        )
        parts.append(
            f'<p class="mute">first baseline {first:g} · best kept {best:g}{bound_note} · latest {cur:g} · vs first baseline {(cur - first) / first * 100:+.2f}%</p>'
        )
        parts.append(chart(mr, BOUNDS.get(metric)))
        parts.append(
            '<table><tr><th>iter</th><th>value</th><th>delta</th><th>IQR</th><th>runs</th><th>lost</th><th>reboots</th><th class="s">verdict</th><th class="s">write-up</th></tr>'
        )
        for r in mr:
            bad = (
                ' class="bad"' if r["lost_frames"] != "0" or r["reboots"] != "0" else ""
            )
            link = f'<a href="{html.escape(r["writeup"])}">{html.escape(r["writeup"].split("/")[-1])}</a>'
            parts.append(
                f"<tr><td>{r['iter']}</td><td>{r['candidate_val']}</td><td>{r['delta_pct']}%</td><td>{r['iqr']}</td><td>{r['runs']}</td>"
                f'<td{bad}>{r["lost_frames"]}</td><td{bad}>{r["reboots"]}</td><td class="s">{r["verdict"]}</td><td class="s">{link}</td></tr>'
            )
        parts.append("</table>")
    return "".join(parts)


def main() -> None:
    rows = load()
    body = "".join(
        section(t, [r for r in rows if r["track"] == t])
        for t in dict.fromkeys(r["track"] for r in rows)
    )
    page = (
        f'<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'
        f"<title>GRC autoresearch</title><style>{CSS}</style></head><body><h1>Ground Radio Controller autoresearch</h1>"
        f'<p class="mute">Generated from results.csv by dashboard.py. Green dot: kept or baseline. Red cross: reverted. Band: IQR.</p>{body}</body></html>'
    )
    (HERE / "dashboard.html").write_text(page + "\n")


if __name__ == "__main__":
    main()
