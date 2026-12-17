#!/usr/bin/env python3
"""Analyze DukkanGames Port benchmark sweep outputs (Python 3 stdlib only)."""

from __future__ import annotations

import argparse
import csv
import json
import math
import os
import re
import sys
from typing import Any, Optional

try:
    from PIL import Image as _PilImage
except ImportError:
    _PilImage = None

ANSI_RE = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")
FATAL_RE = re.compile(
    r"0x887A0005|0xC0000409|os error 1455|missing pipeline|device reset|panic",
    re.IGNORECASE,
)
VRAM_RE = re.compile(
    r"larp_gpu::host.*?\bin use\s+([0-9][0-9,]*(?:\.[0-9]+)?)\s*MB"
    r"\s+of\s+a\s+budget\s+of\s+([0-9][0-9,]*(?:\.[0-9]+)?)\s*MB",
    re.IGNORECASE,
)
NUMBER_RE = re.compile(r"([0-9]+(?:\.[0-9]+)?)")

IMAGE_EXTENSIONS = frozenset({".png", ".bmp", ".jpg", ".jpeg", ".webp", ".tga"})

UPSCALER_MODE_RANK = {
    "dlaa": 6,
    "native": 6,
    "ultra_quality": 5,
    "ultra quality": 5,
    "quality": 4,
    "balanced": 3,
    "performance": 2,
    "ultra_performance": 1,
}


def percentile(sorted_vals: list[float], pct: float) -> Optional[float]:
    if not sorted_vals:
        return None
    n = len(sorted_vals)
    if n == 1:
        return sorted_vals[0]
    pos = (n - 1) * (pct / 100.0)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return sorted_vals[lo]
    return sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * (pos - lo)


def r2(val: Optional[float]) -> Optional[float]:
    return None if val is None else round(val, 2)


def parse_draw_scale(raw: Any) -> Optional[float]:
    if raw is None:
        return None
    if isinstance(raw, (int, float)):
        return float(raw)
    match = NUMBER_RE.search(str(raw))
    return float(match.group(1)) if match else None


def resolve_run_path(manifest_val: Any, fallback_path: str) -> str:
    if isinstance(manifest_val, str) and manifest_val.strip():
        if os.path.exists(manifest_val):
            return manifest_val
    return fallback_path


def parse_frame_times(csv_path: str, min_draws: int, warmup: int) -> dict[str, Any]:
    if not os.path.isfile(csv_path):
        return {
            "csv_exists": False,
            "total_rows": 0,
            "skipped_rows": 0,
            "gameplay_frames": 0,
            "fps": None,
            "p50_ms": None,
            "p95_ms": None,
            "p99_ms": None,
            "max_ms": None,
            "hitch_33": None,
            "hitch_40": None,
            "hitch_50": None,
            "avg_draws": None,
            "p99_draws": None,
            "menu_frames": 0,
            "menu_max_ms": None,
            "menu_p95_ms": None,
            "warmup_frames": 0,
            "warmup_max_ms": None,
            "warmup_p95_ms": None,
            "transition_max_ms": None,
        }

    idx_us = 1
    idx_ms = 2
    idx_draws = 3
    skipped_rows = 0
    total_rows = 0
    gameplay_seen = 0

    steady_ms: list[float] = []
    steady_draws: list[float] = []
    menu_ms: list[float] = []
    warmup_ms: list[float] = []
    hitch_33 = 0
    hitch_40 = 0
    hitch_50 = 0
    sum_ms = 0.0
    sum_draws = 0.0

    with open(csv_path, "r", encoding="utf-8-sig", newline="") as f:
        reader = csv.reader(f)
        first_row = next(reader, None)
        if first_row is not None:
            lowered = [c.strip().lower() for c in first_row]
            if "interval_ms" in lowered and "draws" in lowered:
                idx_ms = lowered.index("interval_ms")
                idx_draws = lowered.index("draws")
                idx_us = lowered.index("interval_us") if "interval_us" in lowered else -1
                rows_iter = reader
            else:
                rows_iter = (r for r in (first_row, *reader))
        else:
            rows_iter = ()

        for row in rows_iter:
            if not row or len(row) <= max(idx_ms, idx_draws):
                if any(c.strip() for c in row):
                    skipped_rows += 1
                continue
            try:
                raw_ms = row[idx_ms].strip()
                if raw_ms:
                    ms = float(raw_ms)
                elif idx_us >= 0 and len(row) > idx_us and row[idx_us].strip():
                    ms = float(row[idx_us].strip()) / 1000.0
                else:
                    skipped_rows += 1
                    continue
                draws = int(float(row[idx_draws].strip()))
            except ValueError:
                skipped_rows += 1
                continue

            if not math.isfinite(ms) or ms <= 0.0:
                skipped_rows += 1
                continue

            total_rows += 1
            if draws < min_draws:
                menu_ms.append(ms)
                continue

            gameplay_seen += 1
            if gameplay_seen <= warmup:
                warmup_ms.append(ms)
                continue

            steady_ms.append(ms)
            steady_draws.append(float(draws))
            sum_ms += ms
            sum_draws += draws
            if ms > 33.4:
                hitch_33 += 1
            if ms > 40.0:
                hitch_40 += 1
            if ms > 50.0:
                hitch_50 += 1

    steady_ms.sort()
    steady_draws.sort()
    menu_ms.sort()
    warmup_ms.sort()

    n_steady = len(steady_ms)
    mean_ms = (sum_ms / n_steady) if n_steady > 0 else None
    fps = (1000.0 / mean_ms) if (mean_ms is not None and mean_ms > 0.0) else None
    menu_max = menu_ms[-1] if menu_ms else None
    warmup_max = warmup_ms[-1] if warmup_ms else None
    trans_candidates = [v for v in (menu_max, warmup_max) if v is not None]

    return {
        "csv_exists": True,
        "total_rows": total_rows,
        "skipped_rows": skipped_rows,
        "gameplay_frames": n_steady,
        "fps": fps,
        "p50_ms": percentile(steady_ms, 50.0),
        "p95_ms": percentile(steady_ms, 95.0),
        "p99_ms": percentile(steady_ms, 99.0),
        "max_ms": steady_ms[-1] if steady_ms else None,
        "hitch_33": hitch_33 if n_steady > 0 else None,
        "hitch_40": hitch_40 if n_steady > 0 else None,
        "hitch_50": hitch_50 if n_steady > 0 else None,
        "avg_draws": (sum_draws / n_steady) if n_steady > 0 else None,
        "p99_draws": percentile(steady_draws, 99.0),
        "menu_frames": len(menu_ms),
        "menu_max_ms": menu_max,
        "menu_p95_ms": percentile(menu_ms, 95.0),
        "warmup_frames": len(warmup_ms),
        "warmup_max_ms": warmup_max,
        "warmup_p95_ms": percentile(warmup_ms, 95.0),
        "transition_max_ms": max(trans_candidates) if trans_candidates else None,
    }


def parse_stderr_log(stderr_path: str) -> dict[str, Any]:
    if not os.path.isfile(stderr_path):
        return {
            "stderr_exists": False,
            "fatal_count": None,
            "fatal_samples": [],
            "peak_vram_mb": None,
            "vram_budget_mb": None,
        }

    fatal_count = 0
    fatal_samples: list[str] = []
    peak_vram: Optional[float] = None
    vram_budget: Optional[float] = None

    with open(stderr_path, "r", encoding="utf-8", errors="replace") as f:
        for raw_line in f:
            line = ANSI_RE.sub("", raw_line) if "\x1b" in raw_line else raw_line
            if FATAL_RE.search(line):
                fatal_count += 1
                if len(fatal_samples) < 5:
                    fatal_samples.append(line.strip()[:220])
            vram_match = VRAM_RE.search(line)
            if vram_match:
                used = float(vram_match.group(1).replace(",", ""))
                budget = float(vram_match.group(2).replace(",", ""))
                if peak_vram is None or used > peak_vram:
                    peak_vram = used
                vram_budget = budget

    return {
        "stderr_exists": True,
        "fatal_count": fatal_count,
        "fatal_samples": fatal_samples,
        "peak_vram_mb": peak_vram,
        "vram_budget_mb": vram_budget,
    }


def inspect_captures(capture_dir: str) -> dict[str, Any]:
    if not os.path.isdir(capture_dir):
        return {
            "capture_count": 0,
            "capture_dims": None,
            "capture_blank_count": None,
            "capture_corrupt_count": None,
        }

    image_paths: list[str] = []
    with os.scandir(capture_dir) as it:
        for entry in it:
            if not entry.is_file():
                continue
            _, ext = os.path.splitext(entry.name)
            if ext.lower() in IMAGE_EXTENSIONS:
                image_paths.append(entry.path)

    if _PilImage is None:
        return {
            "capture_count": len(image_paths),
            "capture_dims": None,
            "capture_blank_count": None,
            "capture_corrupt_count": None,
        }

    dims: Optional[str] = None
    blank_count = 0
    corrupt_count = 0
    for path in image_paths:
        try:
            with _PilImage.open(path) as img:
                if dims is None:
                    dims = f"{img.width}x{img.height}"
                extrema = img.getextrema()
                if extrema and isinstance(extrema[0], tuple):
                    if all(lo == hi for lo, hi in extrema[:3]):
                        blank_count += 1
                elif extrema and extrema[0] == extrema[1]:
                    blank_count += 1
        except Exception:
            corrupt_count += 1

    return {
        "capture_count": len(image_paths),
        "capture_dims": dims,
        "capture_blank_count": blank_count,
        "capture_corrupt_count": corrupt_count,
    }


def analyze_run(run_dir: str, min_draws: int, warmup: int) -> dict[str, Any]:
    manifest_path = os.path.join(run_dir, "manifest.json")
    manifest: dict[str, Any] = {}
    if os.path.isfile(manifest_path):
        try:
            with open(manifest_path, "r", encoding="utf-8-sig") as f:
                loaded = json.load(f)
                if isinstance(loaded, dict):
                    manifest = loaded
        except (OSError, json.JSONDecodeError):
            manifest = {}

    name = str(manifest.get("name") or os.path.basename(run_dir))
    stage = str(manifest.get("stage") or "-")
    upscaler = str(manifest.get("upscaler") or "-")
    upscaler_mode = str(manifest.get("upscaler_mode") or "-")
    draw_scale_num = parse_draw_scale(manifest.get("draw_scale"))
    upscaler_mode_rank = UPSCALER_MODE_RANK.get(upscaler_mode.strip().lower(), 0)

    csv_path = resolve_run_path(
        manifest.get("FrameTimes"), os.path.join(run_dir, "frame-times.csv")
    )
    stderr_path = resolve_run_path(
        manifest.get("StderrLog"), os.path.join(run_dir, "stderr.log")
    )
    capture_dir = resolve_run_path(
        manifest.get("CaptureDir"), os.path.join(run_dir, "captures")
    )

    ft = parse_frame_times(csv_path, min_draws=min_draws, warmup=warmup)
    log = parse_stderr_log(stderr_path)
    caps = inspect_captures(capture_dir)

    return {
        "name": name,
        "stage": stage,
        "upscaler": upscaler,
        "upscaler_mode": upscaler_mode,
        "upscaler_mode_rank": upscaler_mode_rank,
        "draw_scale_num": draw_scale_num,
        "duration_s": manifest.get("DurationS"),
        "exit_code": manifest.get("ExitCode"),
        "forced_kill": manifest.get("ForcedKill"),
        "exited_early": manifest.get("ExitedEarly"),
        **ft,
        **log,
        **caps,
    }


def rank_key(row: dict[str, Any]) -> tuple[Any, ...]:
    no_data = 0 if row["gameplay_frames"] > 0 else 1
    if not row["stderr_exists"]:
        fatal_tier = 1
        fatal_val = 0
    elif (row["fatal_count"] or 0) == 0:
        fatal_tier = 0
        fatal_val = 0
    else:
        fatal_tier = 2
        fatal_val = int(row["fatal_count"])

    h50 = row["hitch_50"] if row["hitch_50"] is not None else float("inf")
    h40 = row["hitch_40"] if row["hitch_40"] is not None else float("inf")
    p99 = row["p99_ms"] if row["p99_ms"] is not None else float("inf")
    fps = row["fps"] if row["fps"] is not None else -1.0
    draw_scale = row["draw_scale_num"] if row["draw_scale_num"] is not None else 0.0
    mode_rank = int(row["upscaler_mode_rank"])

    return (
        no_data,
        fatal_tier,
        fatal_val,
        h50,
        h40,
        p99,
        -fps,
        -draw_scale,
        -mode_rank,
        row["name"],
    )


def fmt_num(val: Optional[float], digits: int = 1) -> str:
    return "-" if val is None else f"{val:.{digits}f}"


def fmt_int(val: Optional[float]) -> str:
    return "-" if val is None else f"{int(round(val))}"


def fmt_tier(row: dict[str, Any]) -> str:
    mode = row["upscaler_mode"].strip().lower()
    short_map = {
        "dlaa": "DLAA",
        "native": "NAT",
        "ultra_quality": "UQ",
        "quality": "Q",
        "balanced": "B",
        "performance": "P",
        "ultra_performance": "UP",
    }
    mode_tag = short_map.get(mode, mode[:4].upper() if mode != "-" else "-")
    ds = row["draw_scale_num"]
    ds_tag = (
        f"{int(ds)}"
        if (ds is not None and ds.is_integer())
        else (f"{ds:.0f}" if ds is not None else "-")
    )
    return f"{mode_tag}/{ds_tag}"


def render_table(rows: list[dict[str, Any]]) -> str:
    headers = [
        "Rk", "Run", "Stg", "Frm", "FPS", "p50", "p95", "p99", "Max",
        "H40", "H50", "AvgD", "p99D", "VRAM", "Fat", "Cap", "Tier", "MMax",
    ]
    align_right = [
        True, False, False, True, True, True, True, True, True,
        True, True, True, True, True, True, True, False, True,
    ]

    body: list[list[str]] = []
    for row in rows:
        fat_str = "?" if not row["stderr_exists"] else str(row["fatal_count"])
        body.append([
            str(row["rank"]),
            row["name"],
            row["stage"],
            str(row["gameplay_frames"]),
            fmt_num(row["fps"], 1),
            fmt_num(row["p50_ms"], 1),
            fmt_num(row["p95_ms"], 1),
            fmt_num(row["p99_ms"], 1),
            fmt_num(row["max_ms"], 1),
            "-" if row["hitch_40"] is None else str(row["hitch_40"]),
            "-" if row["hitch_50"] is None else str(row["hitch_50"]),
            fmt_int(row["avg_draws"]),
            fmt_int(row["p99_draws"]),
            fmt_int(row["peak_vram_mb"]),
            fat_str,
            str(row["capture_count"]),
            fmt_tier(row),
            fmt_num(row["menu_max_ms"], 1),
        ])

    widths = [len(h) for h in headers]
    for r in body:
        for i, cell in enumerate(r):
            if len(cell) > widths[i]:
                widths[i] = len(cell)

    def fmt_line(cells: list[str]) -> str:
        parts = [
            cell.rjust(widths[i]) if align_right[i] else cell.ljust(widths[i])
            for i, cell in enumerate(cells)
        ]
        return "| " + " | ".join(parts) + " |"

    sep = "+-" + "-+-".join("-" * w for w in widths) + "-+"
    lines = [sep, fmt_line(headers), sep]
    for r in body:
        lines.append(fmt_line(r))
    lines.append(sep)
    return "\n".join(lines)


def serialize_run(row: dict[str, Any]) -> dict[str, Any]:
    out = dict(row)
    for k in (
        "fps", "p50_ms", "p95_ms", "p99_ms", "max_ms",
        "avg_draws", "p99_draws",
        "menu_max_ms", "menu_p95_ms",
        "warmup_max_ms", "warmup_p95_ms", "transition_max_ms",
        "peak_vram_mb", "vram_budget_mb",
    ):
        out[k] = r2(out[k])
    return out


def main() -> int:
    default_out = os.path.join(os.environ.get("TEMP", "."), "dukkan-bench-v080")
    parser = argparse.ArgumentParser(
        description="Analyze DukkanGames Port benchmark sweep outputs."
    )
    parser.add_argument(
        "out_root",
        nargs="?",
        default=default_out,
        help="Sweep output root containing per-run subdirectories.",
    )
    parser.add_argument(
        "--warmup",
        type=int,
        default=60,
        help="Initial 3D gameplay frames to skip before steady-state stats (default: 60).",
    )
    parser.add_argument(
        "--min-draws",
        type=int,
        default=500,
        help="Minimum draws per frame to classify as 3D gameplay (default: 500).",
    )
    parser.add_argument(
        "--json",
        dest="json_out",
        default=None,
        help="Optional output path for JSON summary.",
    )
    args = parser.parse_args()

    if args.warmup < 0:
        print("Error: --warmup must be >= 0", file=sys.stderr)
        return 2
    if args.min_draws < 0:
        print("Error: --min-draws must be >= 0", file=sys.stderr)
        return 2
    if not os.path.isdir(args.out_root):
        print(f"Error: out_root does not exist: {args.out_root}", file=sys.stderr)
        return 1

    run_dirs: list[str] = []
    with os.scandir(args.out_root) as it:
        for entry in sorted(it, key=lambda e: e.name.lower()):
            if not entry.is_dir():
                continue
            has_manifest = os.path.isfile(os.path.join(entry.path, "manifest.json"))
            has_csv = os.path.isfile(os.path.join(entry.path, "frame-times.csv"))
            if has_manifest or has_csv:
                run_dirs.append(entry.path)

    if not run_dirs:
        print(
            f"No run directories (with manifest.json or frame-times.csv) found in: {args.out_root}",
            file=sys.stderr,
        )
        return 1

    runs = [analyze_run(d, min_draws=args.min_draws, warmup=args.warmup) for d in run_dirs]
    runs.sort(key=rank_key)
    for idx, row in enumerate(runs, start=1):
        row["rank"] = idx

    print(render_table(runs))
    print(
        f"Filter: draws>={args.min_draws}, warmup={args.warmup} gameplay frames | "
        "Times in ms | H40=>40ms, H50=>50ms | VRAM=peak MB | Fat=? means missing stderr.log | "
        "MMax=max non-gameplay/menu frame ms | PIL="
        + ("on" if _PilImage is not None else "off")
    )

    if args.json_out:
        parent = os.path.dirname(os.path.abspath(args.json_out))
        if parent:
            os.makedirs(parent, exist_ok=True)
        winner = (
            runs[0]["name"]
            if runs and runs[0]["gameplay_frames"] > 0
            else None
        )
        payload = {
            "config": {
                "out_root": os.path.abspath(args.out_root),
                "warmup": args.warmup,
                "min_draws": args.min_draws,
                "pil_available": _PilImage is not None,
            },
            "winner": winner,
            "runs": [serialize_run(r) for r in runs],
        }
        with open(args.json_out, "w", encoding="utf-8") as f:
            json.dump(payload, f, indent=2, ensure_ascii=True)
            f.write("\n")
        print(f"JSON written: {args.json_out}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
