"""Print CI wall-clock seconds per successful run of the ci workflow.

Run: python research/ci_times.py [limit]. Needs the gh CLI. One line per run:
`<event> <run id> <seconds>`, where seconds run from the first job start to the
last job end (queue time excluded). Pipe a set of lines to `grep` by event and
feed the numbers to research/stats.py as `METRIC ci_pr_s <value>` lines.
"""

import json
import subprocess
import sys
from datetime import datetime

LIMIT = int(sys.argv[1]) if len(sys.argv) > 1 else 40


def gh(*args: str) -> object:
    out = subprocess.run(["gh", *args], check=True, capture_output=True, text=True)
    return json.loads(out.stdout)


def ts(s: str) -> datetime:
    return datetime.fromisoformat(s.replace("Z", "+00:00"))


runs = gh(
    "run",
    "list",
    "--workflow",
    "ci",
    "--limit",
    str(LIMIT),
    "--json",
    "databaseId,event,conclusion",
)
for run in runs:
    if run["conclusion"] != "success":
        continue
    jobs = gh("run", "view", str(run["databaseId"]), "--json", "jobs")["jobs"]
    starts = [ts(j["startedAt"]) for j in jobs]
    ends = [ts(j["completedAt"]) for j in jobs]
    print(
        run["event"], run["databaseId"], int((max(ends) - min(starts)).total_seconds())
    )
