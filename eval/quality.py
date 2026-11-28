"""Same-quality bytes: what a codec setting needs to reach a target score, read off a sweep of (score, bytes) points.

The one interpolation the eval uses (encoders.py, imagereduce_switch.py, bench_thumbs.py): log(bytes) is linear in score
between the two sweep points that bracket the target. Standard library only.
"""

import math
from collections.abc import Iterable
from itertools import pairwise


def bytes_at_score(points: Iterable[tuple[float, float]], target: float) -> tuple[float | None, str]:
    """The bytes at which a sweep reaches `target`.

    points: (score, bytes) pairs from one codec's sweep. Sorted by score, bytes must not fall as the score rises: a sweep
    that does is refused with ValueError, because the interpolation would then pick a wrong bracket.
    Returns (bytes, flag):
    - (None, "") when there are no points;
    - (bytes, "") when the target lies inside the sweep's score range (log-linear in score between the bracketing points);
    - (the largest-score point's bytes, ">") when the target is above every score: the sweep does not reach it;
    - (the smallest-score point's bytes, "<") when the target is below every score.
    The flag is the caller's to print: a flagged value is a bound, not a measurement."""
    pts = sorted(points)
    if not pts:
        return None, ""
    for (s0, b0), (s1, b1) in pairwise(pts):
        if b1 < b0:
            raise ValueError(f"non-monotone sweep: score {s1} gives {b1} bytes, below the {b0} bytes at score {s0}")
    if target > pts[-1][0]:
        return float(pts[-1][1]), ">"
    if target < pts[0][0]:
        return float(pts[0][1]), "<"
    if len(pts) == 1:  # inside the range only at that one point's own score (the range checks above)
        return float(pts[0][1]), ""
    for (s0, b0), (s1, b1) in pairwise(pts):
        # A target on a sweep point is that point's bytes exactly, not the log-space round trip of them.
        if target == s0:
            return float(b0), ""
        if target == s1:
            return float(b1), ""
        if s0 <= target <= s1:
            t = 0.0 if s1 == s0 else (target - s0) / (s1 - s0)
            if b0 <= 0 or b1 <= 0:
                raise ValueError("log interpolation needs positive byte counts")
            return math.exp(math.log(b0) + t * (math.log(b1) - math.log(b0))), ""
    raise AssertionError("a sorted sweep brackets every target inside its range")
