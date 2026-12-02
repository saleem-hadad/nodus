#!/usr/bin/env python3
"""Reads talk --log CSVs and prints the spike's numbers.

  analyze.py run/*.csv [--context]

Delay: `recv` rows carry arrival - send (the relay trip, exact when both
clients share a clock); `play` rows carry output callback - send and
output callback - arrival (time in the jitter buffer).
Gaps: a gap is a run of consecutive non-normal frames (plc, fec, skip)
between normally played frames of one sender.
Catch-up: after each stall_end, the time until a frame plays with its
send→play delay back within the p95 of the 10 s before the stall + 20 ms.
"""
import csv
import statistics
import sys


def pct(xs, p):
    if not xs:
        return float("nan")
    xs = sorted(xs)
    return xs[min(len(xs) - 1, len(xs) * p // 100)]


def analyze(path, context=False):
    rows = list(csv.DictReader(open(path)))
    if not rows:
        print(f"{path}: empty")
        return
    t0, t1 = int(rows[0]["t_us"]), int(rows[-1]["t_us"])
    minutes = (t1 - t0) / 60e6
    recv = [r for r in rows if r["kind"] == "recv"]
    plays = [r for r in rows if r["kind"] == "play"]
    net = [int(r["a"]) / 1000 for r in recv]
    send_play = [int(r["a"]) / 1000 for r in plays]
    wait = [int(r["b"]) / 1000 for r in plays]
    kinds = {}
    for r in rows:
        kinds[r["kind"]] = kinds.get(r["kind"], 0) + 1
    skipped = sum(int(r["seq"]) for r in rows if r["kind"] == "skip")
    late = sum(1 for r in recv if r["b"] == "late")
    # Gaps per sender: a gap starts at a non-normal frame (plc, fec, skip)
    # after a normally played one and lasts until the next normal frame.
    gap_lens, gap_times = [], []
    by_sender = {}
    for r in rows:
        if r["kind"] in ("play", "plc", "fec", "skip"):
            by_sender.setdefault(r["sender"], []).append(r)
    for sender, events in by_sender.items():
        run = 0
        for r in events + [None]:
            if r is None or r["kind"] == "play":
                if run:
                    gap_lens.append(run)
                run = 0
                continue
            if not run:
                gap_times.append(int(r["t_us"]))
            run += int(r["seq"]) if r["kind"] == "skip" else 1
    gaps = len(gap_lens)
    print(f"== {path}: {minutes:.2f} min")
    print(f"  relay trip (arrival - send) ms: p50 {pct(net, 50):.0f}  p95 {pct(net, 95):.0f}  p99 {pct(net, 99):.0f}  max {max(net, default=0):.0f}  (n={len(net)})")
    print(f"  send→play ms: p50 {pct(send_play, 50):.0f}  p95 {pct(send_play, 95):.0f}  p99 {pct(send_play, 99):.0f}")
    print(f"  in jitter buffer ms: p50 {pct(wait, 50):.0f}  p95 {pct(wait, 95):.0f}")
    targets = [int(r["c"]) * 20 for r in plays if r["c"]]
    if targets:
        print(f"  buffer target ms: min {min(targets)} median {statistics.median(targets):.0f} max {max(targets)}")
    print(f"  frames: played {kinds.get('play', 0)}  plc {kinds.get('plc', 0)}  fec {kinds.get('fec', 0)}  skipped {skipped}  late {late}")
    print(f"  gaps: {gaps} ({gaps / minutes:.2f}/min); lengths in frames {sorted(gap_lens)[-10:] if gap_lens else []} (largest 10)")
    # By length: a lone concealed 20 ms frame is hard to hear; 40 ms and
    # more is a dropout you notice.
    for label, lo, hi in (("20 ms", 1, 1), ("40-80 ms", 2, 4), ("100-480 ms", 5, 24), ("500 ms+", 25, 10**9)):
        n = sum(1 for g in gap_lens if lo <= g <= hi)
        print(f"    {label:>10}: {n} ({n / minutes:.2f}/min)")
    audible = sum(1 for g in gap_lens if g >= 2)
    print(f"  audible gaps (40 ms or longer): {audible} ({audible / minutes:.2f}/min)")
    if gap_times and minutes >= 2:
        per_minute = {}
        for t, g in zip(gap_times, gap_lens):
            if g >= 2:
                m = (t - t0) // 60_000_000
                per_minute[m] = per_minute.get(m, 0) + 1
        print(f"  audible gaps in each minute: {[per_minute.get(m, 0) for m in range(int(minutes) + 1)]}")
    # Natural stalls: a talking sender's frames stopping for 300 ms or more
    # (Wi-Fi, TCP retransmission), then arriving in a clump.
    stalls = []
    for sender in {r["sender"] for r in recv}:
        frames = [r for r in recv if r["sender"] == sender]
        for a, b in zip(frames, frames[1:]):
            if int(b["seq"]) == int(a["seq"]) + 1 and int(b["t_us"]) - int(a["t_us"]) >= 300_000:
                stalls.append((int(b["t_us"]) - int(a["t_us"])) / 1000)
    if stalls:
        print(f"  natural stalls (no arrivals for 300 ms+ mid-speech): {len(stalls)} ({len(stalls) / minutes:.2f}/min), longest {max(stalls):.0f} ms, largest {sorted(round(x) for x in stalls)[-8:]}")
    # What-if: an ideal fixed playout at send + P. A frame is late when its
    # relay trip exceeds P; a gap is a run of consecutive late frames.
    if net:
        by_seq = {}
        for r in recv:
            by_seq.setdefault(r["sender"], []).append((int(r["seq"]), int(r["a"]) / 1000))
        table = []
        for p in (150, 175, 200, 225, 250, 275, 300, 350, 400):
            runs = 0
            for frames in by_seq.values():
                frames.sort()
                was_late = False
                for _, d in frames:
                    late_now = d > p
                    if late_now and not was_late:
                        runs += 1
                    was_late = late_now
            table.append(f"{p}:{runs / minutes:.1f}")
        print(f"  what-if fixed playout P ms (send→play) → gaps/min: {'  '.join(table)}")
    # Catch-up after stalls.
    starts = [int(r["t_us"]) for r in rows if r["kind"] == "stall_start"]
    ends = [int(r["t_us"]) for r in rows if r["kind"] == "stall_end"]
    for start, end in zip(starts, ends):
        before = [int(r["a"]) / 1000 for r in plays if start - 10_000_000 <= int(r["t_us"]) < start]
        live_bound = pct(before, 95) + 20
        after = [r for r in plays if int(r["t_us"]) >= end]
        stale = 0
        for r in after:
            if int(r["a"]) / 1000 <= live_bound:
                print(f"  stall ended: live again after {(int(r['t_us']) - end) / 1000:.0f} ms (send→play {int(r['a']) / 1000:.0f} ms ≤ {live_bound:.0f}); {stale} stale frames played first")
                break
            stale += 1
        else:
            print(f"  stall ended: never live again within the run (bound {live_bound:.0f} ms)")
        skips = [int(r["seq"]) for r in rows if r["kind"] == "skip" and end <= int(r["t_us"]) <= end + 3_000_000]
        print(f"    frames skipped to catch up: {sum(skips)}")
    if context:
        first = next((i for i, r in enumerate(rows) if r["kind"] in ("skip", "plc", "fec")), None)
        if first is not None:
            for r in rows[max(0, first - 25): first + 5]:
                print("   ", ",".join((r.get(k) or "") for k in ("t_us", "kind", "sender", "seq", "a", "b", "c")))


if __name__ == "__main__":
    context = "--context" in sys.argv
    for path in [a for a in sys.argv[1:] if not a.startswith("--")]:
        analyze(path, context)
