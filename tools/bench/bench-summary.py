"""Summary of bench.ps1's PresentMon CSVs: per run and the median over runs, for the walking and
spinning parts. Usage: bench-summary.py <dir> <walk_s> <spin_s>"""
import csv
import glob
import os
import re
import statistics
import sys


def col(row, *names):
    for n in names:
        if n in row and row[n] not in ("", "NA"):
            try:
                return float(row[n])
            except ValueError:
                pass
    return None


def stats(frames):
    if len(frames) < 10:
        return None
    ft = [f["ft"] for f in frames]
    n = len(ft)
    total = sum(ft)
    worst = sorted(ft, reverse=True)
    one = worst[: max(1, n // 100)]
    point1 = worst[: max(1, n // 1000)]
    med = lambda k: statistics.median([f[k] for f in frames if f[k] is not None] or [0])
    return {
        "fps": 1000.0 * n / total,
        "low1": 1000.0 / (sum(one) / len(one)),
        "low01": 1000.0 / (sum(point1) / len(point1)),
        "ft_med": statistics.median(ft),
        "cpu_busy": med("cpu"),
        "gpu_busy": med("gpu"),
        "gpu_wait": med("gpuwait"),
        "frames": n,
    }


def load(path):
    rows = []
    with open(path, newline="", encoding="utf-8-sig") as fh:
        for row in csv.DictReader(fh):
            t = col(row, "TimeInMs", "CPUStartTimeInMs", "CPUStartTime", "TimeInSeconds")
            ft = col(row, "FrameTime", "MsBetweenPresents")
            if t is None or ft is None or ft <= 0:
                continue
            ftype = row.get("FrameType", "")
            if ftype and ftype not in ("Application", "NA", ""):
                continue  # generated frames (frame generation is off in bench runs anyway)
            rows.append({
                "t": t, "ft": ft,
                "cpu": col(row, "CPUBusy", "MsCPUBusy"),
                "gpu": col(row, "GPUBusy", "MsGPUActive", "MsGPUBusy"),
                "gpuwait": col(row, "GPUWait", "MsGPUWait"),
            })
    if not rows:
        return rows
    # Times are in ms in 2.x (TimeInMs), seconds in 1.x: the span tells.
    span = rows[-1]["t"] - rows[0]["t"]
    scale = 0.001 if span > 1000 else 1.0
    t0 = rows[0]["t"]
    for r in rows:
        r["t"] = (r["t"] - t0) * scale
    return rows


def fmt(s):
    if not s:
        return "(too few frames)"
    return ("{fps:7.1f} fps  1% {low1:6.1f}  0.1% {low01:6.1f}  med ft {ft_med:5.2f} ms  "
            "CPU busy {cpu_busy:5.2f}  GPU busy {gpu_busy:5.2f}  GPU wait {gpu_wait:5.2f}  n={frames}").format(**s)


def main():
    d, walk, spin = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])
    parts = {"walk": [], "spin": [], "all": []}
    runs_ = [p for p in glob.glob(os.path.join(d, "run*.csv")) if re.fullmatch(r"run\d+\.csv", os.path.basename(p))]
    for path in sorted(runs_, key=lambda p: int(re.findall(r"\d+", os.path.basename(p))[0])):
        rows = load(path)
        wk = [r for r in rows if r["t"] < walk]
        sp = [r for r in rows if walk <= r["t"] < walk + spin]
        name = os.path.basename(path)
        for k, fr in (("walk", wk), ("spin", sp), ("all", rows)):
            s = stats(fr)
            if s:
                parts[k].append(s)
            if fr:
                print(f"{name:10} {k:5} {fmt(s)}")
    print(f"--- median over runs ({os.path.basename(d)}) ---")
    for k, runs in parts.items():
        if runs:
            m = {key: statistics.median(r[key] for r in runs) for key in runs[0]}
            m["frames"] = int(m["frames"])
            print(f"{'median':10} {k:5} {fmt(m)}")


if __name__ == "__main__":
    main()
