"""Sample a launched application's process tree. PID is mandatory."""
import argparse
import subprocess
import time
import csv
import sys

parser = argparse.ArgumentParser()
parser.add_argument("pid", type=int)
parser.add_argument("--seconds", type=int, default=60)
args = parser.parse_args()
out = csv.writer(sys.stdout)
out.writerow(("seconds", "processes", "rss_kib", "cpu_seconds", "cpu_one_core_percent"))
start = time.monotonic()
previous = {}
last_time = 0

def cpu_seconds(value):
    total = 0.0
    for part in value.split(":"):
        total = 60 * total + float(part)
    return total

for sample in range(args.seconds + 1):
    time.sleep(max(0, start + sample - time.monotonic()))
    rows = subprocess.check_output(["ps", "-axo", "pid=,ppid=,rss=,time="], text=True)
    table = {}
    for line in rows.splitlines():
        pid, parent, rss, cpu = line.split()
        table[int(pid)] = int(parent), int(rss), cpu_seconds(cpu)
    if args.pid not in table:
        sys.exit("Application exited")
    tree = {args.pid}
    while children := {pid for pid, row in table.items() if row[0] in tree} - tree:
        tree.update(children)
    elapsed = time.monotonic() - start
    current = {pid: table[pid][2] for pid in tree}
    delta = sum(current[pid] - previous.get(pid, 0) for pid in tree)
    percent = 100 * delta / (elapsed - last_time) if sample else ""
    out.writerow((elapsed, len(tree), sum(table[pid][1] for pid in tree), sum(current.values()), percent))
    sys.stdout.flush()
    previous = current
    last_time = elapsed
