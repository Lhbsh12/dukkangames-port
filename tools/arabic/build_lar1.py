# SPDX-License-Identifier: GPL-3.0-or-later
# Clean-room LAR1 builder & deterministic shard preparer for GTA VI Arabic localization.
# Pure Python stdlib only.

from __future__ import annotations

import argparse
import csv
import json
import os
import re
import struct
import sys
from collections import defaultdict
from dataclasses import dataclass
from collections import Counter
from typing import Iterable

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from ar_shaper import (
    format_lar1_entry,
    unshape_visual_to_logical,
    wrap_logical_arabic,
)

LAR1_MAGIC = b"LAR1"
LAR1_VERSION = 1
MAX_LAR1_BYTES = 96 * 1024 * 1024
DEFAULT_OVERRIDES_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)), "lar1_overrides.json")

CATEGORY_PRIORITY: dict[str, int] = {
    "dialogue": 0,
    "ui": 1,
    "social": 2,
    "speaker_name": 3,
}

# Line-wrap widths by category
WRAP_WIDTH_BY_CATEGORY: dict[str, int] = {
    "dialogue": 62,
    "speaker_name": 62,
    "ui": 44,
    "social": 40,
}

TAG_RE = re.compile(r"~BLIP_~[^~]+~~|~[^~]+~")
PRINTF_RE = re.compile(
    r"%(?:[1-9]\d*\$)?[-+#0]*(?:\d+|\*)?(?:\.(?:\d+|\*))?(?:hh|h|ll|l|j|z|L|I64|I32|I)?[diuoxXfFeEgGcspn%]"
)
FLAT_HEX_KEY_RE = re.compile(r"^0x[0-9A-Fa-f]{1,8}$")
PRESENTATION_FORMS_RE = re.compile(r"[\uFB50-\uFEFC]")
DYNAMIC_INDICATOR_RE = re.compile(
    r"~[1-9]~[0-9A-Za-z]*~s~(?:~(?:COLOR|HC)_[A-Z0-9_]+~\s*/\s*~s~~[1-9]~[0-9A-Za-z]*~s~)+"
)
_TRANSPARENT_MARK_RE = re.compile(r"[\u0610-\u061a\u064b-\u065f\u0670\u06d6-\u06ec]")


def _visible_len(text: str) -> int:
    stripped = TAG_RE.sub("", text)
    stripped = _TRANSPARENT_MARK_RE.sub("", stripped)
    return len(stripped)


@dataclass(frozen=True)
class EnEntry:
    hash_u32: int
    category: str
    group: str
    table: str
    label: str
    text: str
    all_categories: frozenset[str]

    @property
    def hash_hex(self) -> str:
        return f"0x{self.hash_u32:08x}"


def load_en_tsv(
    tsv_path: str,
) -> tuple[dict[int, EnEntry], dict[int, list[tuple[str, str]]]]:
    """Load psviethoa en-US.tsv with deterministic tie-breaking:
    dialogue > ui > social > speaker_name, first non-empty row within highest tier.

    Returns:
      - entries: {hash_u32: EnEntry} (575,038 unique non-empty hashes on 1.0.2.1)
      - all_rows_by_hash: {hash_u32: [(category, text), ...]} for collision/tag audits
    """
    best: dict[int, tuple[int, str, str, str, str, str]] = {}
    cats_by_hash: dict[int, set[str]] = defaultdict(set)
    all_rows_by_hash: dict[int, list[tuple[str, str]]] = defaultdict(list)

    with open(tsv_path, "r", encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f, delimiter="\t")
        for row in reader:
            text = row.get("text", "")
            if not text:
                continue
            cat = row.get("category", "")
            if cat not in CATEGORY_PRIORITY:
                raise ValueError(f"Unknown category {cat!r} in {tsv_path}")
            h = int(row["hash"], 16)
            cats_by_hash[h].add(cat)
            all_rows_by_hash[h].append((cat, text))
            prio = CATEGORY_PRIORITY[cat]
            cur = best.get(h)
            if cur is None or prio < cur[0]:
                best[h] = (
                    prio,
                    cat,
                    row.get("group", ""),
                    row.get("table", ""),
                    row.get("label", ""),
                    text,
                )

    entries: dict[int, EnEntry] = {}
    for h, (_prio, cat, grp, tbl, lbl, text) in best.items():
        entries[h] = EnEntry(
            hash_u32=h,
            category=cat,
            group=grp,
            table=tbl,
            label=lbl,
            text=text,
            all_categories=frozenset(cats_by_hash[h]),
        )
    return entries, dict(all_rows_by_hash)


def is_subtitle_entry(entry: EnEntry) -> bool:
    """True for dialogue | speaker_name excluding dialogue & ui collisions."""
    cats = entry.all_categories
    if "dialogue" in cats and "ui" in cats:
        return False
    return "dialogue" in cats or "speaker_name" in cats


def read_lar1(path: str) -> tuple[int, int, dict[int, str]]:
    """Read a LAR1 binary pack into (version, flags, {hash_u32: text})."""
    with open(path, "rb") as f:
        data = f.read()

    if len(data) < 16:
        raise ValueError(f"LAR1 file too small: {path}")
    magic, version, count, flags = struct.unpack_from("<4sIII", data, 0)
    if magic != LAR1_MAGIC:
        raise ValueError(f"Invalid LAR1 magic {magic!r} in {path}")
    if version != LAR1_VERSION:
        raise ValueError(f"Unsupported LAR1 version {version} in {path}")
    if count == 0:
        raise ValueError(f"Empty LAR1 table (count == 0) in {path}")
    if flags not in (0, 1):
        raise ValueError(f"Unsupported LAR1 flags {flags} in {path}")
    if len(data) > 96 * 1024 * 1024:
        raise ValueError(f"LAR1 file exceeds 96 MiB limit ({len(data)} bytes): {path}")

    blob_start = 16 + count * 12
    if len(data) < blob_start:
        raise ValueError(f"Truncated LAR1 index table in {path}")

    entries: dict[int, str] = {}
    prev_h = -1
    max_end = blob_start
    for i in range(count):
        h, off, ln = struct.unpack_from("<III", data, 16 + i * 12)
        if h <= prev_h:
            raise ValueError(f"LAR1 hashes not strictly ascending at index {i}: 0x{h:08x} <= 0x{prev_h:08x}")
        prev_h = h
        start = blob_start + off
        end = start + ln
        if end >= len(data):
            raise ValueError(f"LAR1 entry out of bounds at index {i} (hash 0x{h:08x})")
        if data[end] != 0:
            raise ValueError(f"LAR1 entry missing NUL terminator at index {i} (hash 0x{h:08x})")
        if end + 1 > max_end:
            max_end = end + 1
        entries[h] = data[start:end].decode("utf-8")

    if max_end != len(data):
        raise ValueError(f"LAR1 has {len(data) - max_end} trailing unreferenced bytes in {path}")

    return version, flags, entries


def write_lar1(path: str, entries: dict[int, str], *, flags: int = 1) -> int:
    """Write entries {hash_u32: str} to a valid NUL-terminated LAR1 v1 pack.

    Returns total written byte size.
    """
    if flags not in (0, 1):
        raise ValueError(f"Invalid flags={flags}")
    if not entries:
        raise ValueError("Cannot write empty LAR1 pack")

    sorted_hashes = sorted(entries.keys())
    if sorted_hashes[0] < 0 or sorted_hashes[-1] > 0xFFFFFFFF:
        raise ValueError("Hash out of u32 range")

    count = len(sorted_hashes)
    blob_parts: list[bytes] = []
    seen_payloads: dict[bytes, tuple[int, int]] = {}
    blob_cursor = 0
    index_bytes = bytearray(count * 12)

    for idx, h in enumerate(sorted_hashes):
        raw = entries[h].encode("utf-8")
        if b"\x00" in raw:
            raise ValueError(f"Embedded NUL byte in entry 0x{h:08x}")
        cached = seen_payloads.get(raw)
        if cached is None:
            off = blob_cursor
            ln = len(raw)
            seen_payloads[raw] = (off, ln)
            blob_parts.append(raw)
            blob_parts.append(b"\x00")
            blob_cursor += ln + 1
        else:
            off, ln = cached
        struct.pack_into("<III", index_bytes, idx * 12, h, off, ln)

    header = struct.pack("<4sIII", LAR1_MAGIC, LAR1_VERSION, count, flags)
    total_size = len(header) + len(index_bytes) + blob_cursor
    if total_size > MAX_LAR1_BYTES:
        raise ValueError(f"LAR1 output {total_size} B exceeds MAX_MEMBER {MAX_LAR1_BYTES} B")

    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    tmp_path = f"{path}.tmp"
    with open(tmp_path, "wb") as f:
        f.write(header)
        f.write(index_bytes)
        for chunk in blob_parts:
            f.write(chunk)
    os.replace(tmp_path, path)
    return total_size


def _parse_hash_field(obj: dict) -> int:
    if "hash_hex" in obj:
        return int(str(obj["hash_hex"]), 16)
    if "hash" in obj:
        val = obj["hash"]
        return int(val, 16) if isinstance(val, str) else int(val)
    raise ValueError(f"Override object missing hash_hex/hash: {obj!r}")


def _validate_logical_override_text(h: int, ar: str, source: str) -> None:
    if not isinstance(ar, str) or not ar.strip():
        raise ValueError(f"Empty override text for hash 0x{h:08x} in {source}")
    if PRESENTATION_FORMS_RE.search(ar):
        raise ValueError(
            f"Override for hash 0x{h:08x} in {source} contains Arabic Presentation Forms (U+FB50..U+FEFC); use logical Arabic only"
        )


def _is_flat_override_dict(obj: object) -> bool:
    if not isinstance(obj, dict) or not obj:
        return False
    if any(k in obj for k in ("hash_hex", "hash", "ar_text", "ar", "text")):
        return False
    return all(isinstance(k, str) and FLAT_HEX_KEY_RE.match(k) for k in obj.keys())


def load_overrides(paths: Iterable[str]) -> dict[int, str]:
    """Load logical Arabic JSONL/JSON override files (including flat {"0xHASH": "Arabic"} dicts)."""
    overrides: dict[int, str] = {}
    for p in paths:
        if not p:
            continue
        with open(p, "r", encoding="utf-8") as f:
            stripped = f.read().lstrip()
            if not stripped:
                continue
            parsed_flat = False
            if stripped.startswith("{"):
                def _no_dup_override_keys(pairs: list[tuple[str, object]]) -> dict[str, object]:
                    d: dict[str, object] = {}
                    seen_hex: set[int] = set()
                    for k, v in pairs:
                        if k in d:
                            raise ValueError(f"Duplicate JSON override key {k!r} in {p}")
                        if isinstance(k, str) and FLAT_HEX_KEY_RE.match(k):
                            hi = int(k, 16)
                            if hi in seen_hex:
                                raise ValueError(f"Duplicate hex override key {k!r} in {p}")
                            seen_hex.add(hi)
                        d[k] = v
                    return d

                try:
                    parsed_obj = json.loads(stripped, object_pairs_hook=_no_dup_override_keys)
                except json.JSONDecodeError:
                    parsed_obj = None
                if isinstance(parsed_obj, dict):
                    if _is_flat_override_dict(parsed_obj):
                        for k, v in parsed_obj.items():
                            h = int(k, 16)
                            _validate_logical_override_text(h, v, p)
                            overrides[h] = v
                        parsed_flat = True
                    elif any(k in parsed_obj for k in ("hash_hex", "hash")):
                        items = [parsed_obj]
                    else:
                        bad_keys = [k for k in parsed_obj.keys() if not (isinstance(k, str) and FLAT_HEX_KEY_RE.match(k))]
                        raise ValueError(f"Invalid flat override keys in {p}: {bad_keys[:5]}")
                else:
                    items = [json.loads(line) for line in stripped.splitlines() if line.strip()]
            elif stripped.startswith("["):
                items = json.loads(stripped)
            else:
                items = [json.loads(line) for line in stripped.splitlines() if line.strip()]

            if parsed_flat:
                continue

            for obj in items:
                h = _parse_hash_field(obj)
                ar = obj.get("ar_text")
                if ar is None:
                    ar = obj.get("ar")
                if ar is None:
                    ar = obj.get("text")
                _validate_logical_override_text(h, ar, p)
                overrides[h] = ar
    return overrides


def _non_n_tags(text: str) -> list[str]:
    return sorted(t for t in TAG_RE.findall(text) if t != "~n~")


def _printf_counter(text: str) -> Counter[str]:
    return Counter(PRINTF_RE.findall(text))


def build_packs(
    *,
    en_tsv: str,
    baseline_lar1: str,
    out_dir: str,
    override_paths: list[str] | None = None,
    stub_missing: bool = False,
) -> dict[str, int]:
    """Build ar_strings_packed.bin (575,038) and ar_subtitles_only.bin (490,370)."""
    en_entries, _ = load_en_tsv(en_tsv)
    _ver, base_flags, base_entries = read_lar1(baseline_lar1)
    overrides = load_overrides(override_paths or [])

    for h, logical in overrides.items():
        if h not in en_entries:
            raise KeyError(f"Override hash 0x{h:08x} not found in en-US.tsv")
        en_text = en_entries[h].text
        en_tags = _non_n_tags(en_text)
        ar_tags = _non_n_tags(logical)
        if en_tags != ar_tags:
            raise ValueError(
                f"Override 0x{h:08x} non-~n~ tag mismatch: expected {en_tags}, got {ar_tags}"
            )
        en_printf = _printf_counter(en_text)
        ar_printf = _printf_counter(logical)
        if en_printf != ar_printf:
            raise ValueError(
                f"Override 0x{h:08x} printf mismatch: expected {dict(en_printf)}, got {dict(ar_printf)}"
            )

    full_out: dict[int, str] = {}
    subs_out: dict[int, str] = {}
    stats = {
        "en_unique": len(en_entries),
        "baseline_count": len(base_entries),
        "override_applied": 0,
        "baseline_reformatted": 0,
        "stubbed_missing": 0,
    }

    for h, entry in en_entries.items():
        max_w = WRAP_WIDTH_BY_CATEGORY.get(entry.category, 62)
        en_has_breaks = "~n~" in entry.text
        has_dynamic_indicator = bool(DYNAMIC_INDICATOR_RE.search(entry.text))
        is_settings_short = (
            entry.category == "ui"
            and entry.group == "core"
            and entry.table == "1090"
            and len(entry.text) <= 45
        )
        if h in overrides:
            logical = overrides[h]
            is_short_ui = (
                entry.category == "ui"
                and not en_has_breaks
                and "~n~" not in logical
                and (has_dynamic_indicator or is_settings_short or _visible_len(logical) <= 48)
            )
            wrapped = logical if is_short_ui else wrap_logical_arabic(logical, max_width=max_w, rewrap=False)
            formatted = format_lar1_entry(wrapped)
            stats["override_applied"] += 1
        elif h in base_entries:
            raw_base = base_entries[h]
            logical = unshape_visual_to_logical(raw_base) if base_flags == 1 else raw_base
            if entry.category == "ui" and not en_has_breaks:
                single_line = re.sub(r"\s+", " ", logical.replace("~n~", " ")).strip()
                if has_dynamic_indicator or is_settings_short or _visible_len(single_line) <= 48:
                    wrapped = single_line
                else:
                    wrapped = wrap_logical_arabic(logical, max_width=max_w, rewrap=True)
            else:
                wrapped = wrap_logical_arabic(logical, max_width=max_w, rewrap=not en_has_breaks)
            formatted = format_lar1_entry(wrapped)
            stats["baseline_reformatted"] += 1
        elif stub_missing:
            wrapped = wrap_logical_arabic(entry.text, max_width=max_w, rewrap=False)
            formatted = format_lar1_entry(wrapped)
            stats["stubbed_missing"] += 1
        else:
            raise KeyError(
                f"Missing translation for 0x{h:08x} ({entry.category}): {entry.text[:60]!r}. "
                "Provide override JSONL shards or pass --stub-missing for baseline dry runs."
            )

        full_out[h] = formatted
        if is_subtitle_entry(entry):
            subs_out[h] = formatted

    full_path = os.path.join(out_dir, "ar_strings_packed.bin")
    subs_path = os.path.join(out_dir, "ar_subtitles_only.bin")
    full_bytes = write_lar1(full_path, full_out, flags=1)
    subs_bytes = write_lar1(subs_path, subs_out, flags=1)

    stats["full_count"] = len(full_out)
    stats["subs_count"] = len(subs_out)
    stats["full_bytes"] = full_bytes
    stats["subs_bytes"] = subs_bytes
    return stats


# ---------------------------------------------------------------------------
# Deterministic Shard Preparation (--prepare-shards)
# ---------------------------------------------------------------------------

def _write_shards(
    out_dir: str,
    prefix: str,
    items: list[dict],
    shard_size: int = 200,
) -> list[str]:
    files: list[str] = []
    for idx in range(0, len(items), shard_size):
        chunk = items[idx : idx + shard_size]
        fname = f"{prefix}_{idx // shard_size:03d}.jsonl"
        fpath = os.path.join(out_dir, fname)
        with open(fpath, "w", encoding="utf-8", newline="\n") as f:
            for item in chunk:
                f.write(json.dumps(item, ensure_ascii=False) + "\n")
        files.append(fname)
    return files


def prepare_shards(
    *,
    en_tsv: str,
    baseline_lar1: str,
    out_dir: str,
    shard_size: int = 200,
    max_total_shards: int = 55,
    tier1_ui_cap: int = 1800,
    tier1_dialogue_cap: int = 1800,
) -> dict:
    """Deterministically prepare bounded translation/repair shards in `out_dir`.

    Includes:
      1. All 6,238 missing 1.0.2.1 entries
      2. All 7 strict non-~n~ tag mismatch entries (+ 4 tie-break duplicate-row mismatches)
      3. Bounded Tier 1 priority batch: all 109 speaker_name + high-visibility HUD/settings UI
         + opening-prologue / main-story dialogue, capped so total shards <= max_total_shards.
    """
    os.makedirs(out_dir, exist_ok=True)
    # Clean any stale shard files from previous runs inside out_dir
    for existing in os.listdir(out_dir):
        if existing.endswith(".jsonl") or existing == "manifest.json":
            os.remove(os.path.join(out_dir, existing))

    en_entries, all_rows_by_hash = load_en_tsv(en_tsv)
    _ver, _flags, base_entries = read_lar1(baseline_lar1)

    # 1. Missing entries (sorted deterministically by category priority, group, table, hash)
    missing_items: list[dict] = []
    missing_hashes: set[int] = set()
    for h in sorted(
        (h for h in en_entries if h not in base_entries),
        key=lambda x: (
            CATEGORY_PRIORITY[en_entries[x].category],
            en_entries[x].group,
            en_entries[x].table,
            x,
        ),
    ):
        e = en_entries[h]
        missing_hashes.add(h)
        missing_items.append(
            {
                "hash_hex": e.hash_hex,
                "category": e.category,
                "group": e.group,
                "table": e.table,
                "max_width": WRAP_WIDTH_BY_CATEGORY[e.category],
                "en_text": e.text,
            }
        )

    # 2. Tag mismatch repairs
    repair_items: list[dict] = []
    repair_hashes: set[int] = set()
    strict_mismatch_count = 0
    tiebreak_mismatch_count = 0

    for h in sorted(en_entries):
        if h not in base_entries:
            continue
        e = en_entries[h]
        ar_tags = _non_n_tags(base_entries[h])
        win_tags = _non_n_tags(e.text)
        if ar_tags != win_tags:
            matches_any_row = any(_non_n_tags(row_txt) == ar_tags for _c, row_txt in all_rows_by_hash[h])
            reason = "duplicate_hash_tiebreak" if matches_any_row else "non_n_tag_mismatch"
            if matches_any_row:
                tiebreak_mismatch_count += 1
            else:
                strict_mismatch_count += 1
            repair_hashes.add(h)
            repair_items.append(
                {
                    "hash_hex": e.hash_hex,
                    "category": e.category,
                    "group": e.group,
                    "table": e.table,
                    "max_width": WRAP_WIDTH_BY_CATEGORY[e.category],
                    "repair_reason": reason,
                    "en_text": e.text,
                }
            )

    excluded = missing_hashes | repair_hashes

    # 3. Bounded Tier 1 priority batch
    # 3a. All speaker_name entries (109)
    tier1_speakers: list[dict] = []
    for h in sorted(en_entries):
        e = en_entries[h]
        if e.category == "speaker_name" and h not in excluded:
            excluded.add(h)
            tier1_speakers.append(
                {
                    "hash_hex": e.hash_hex,
                    "category": e.category,
                    "group": e.group,
                    "table": e.table,
                    "max_width": WRAP_WIDTH_BY_CATEGORY[e.category],
                    "tier1_bucket": "speaker_name",
                    "en_text": e.text,
                }
            )

    # 3b. High-visibility Pause/Settings/HUD/Prompt UI entries
    # Priority order: core/1090 (Settings/HUD/Controls) > core/0676..0681 > core/0898 ~INPUT_/menu labels
    ui_candidates: list[tuple[int, int, EnEntry]] = []
    for h, e in en_entries.items():
        if e.category != "ui" or h in excluded:
            continue
        if (e.group, e.table) == ("core", "1090"):
            rank = 0
        elif e.group == "core" and e.table in ("0676", "0677", "0679", "0680", "0681"):
            rank = 1
        elif (e.group, e.table) == ("core", "0898") and (
            "~INPUT_" in e.text or len(e.text) <= 42
        ):
            rank = 2
        else:
            continue
        ui_candidates.append((rank, h, e))

    ui_candidates.sort(key=lambda item: (item[0], item[1]))
    tier1_ui: list[dict] = []
    for _rank, h, e in ui_candidates[:tier1_ui_cap]:
        excluded.add(h)
        tier1_ui.append(
            {
                "hash_hex": e.hash_hex,
                "category": e.category,
                "group": e.group,
                "table": e.table,
                "max_width": WRAP_WIDTH_BY_CATEGORY[e.category],
                "tier1_bucket": "ui_menu_hud",
                "en_text": e.text,
            }
        )

    # 3c. Opening-prologue & main-story dialogue entries
    # Rank story tables by presence of main-story opening cues (PROLO, Jason, Lucia) then low table order
    story_prolo_tables = {
        "0567", "0187", "0842", "0415", "0390", "0404", "0361", "0120",
        "0077", "0386", "0357", "0358", "0824", "0838", "0105", "0391",
        "0401", "0127", "0355", "0356",
    }
    dlg_candidates: list[tuple[int, str, int, EnEntry]] = []
    for h, e in en_entries.items():
        if e.category != "dialogue" or h in excluded:
            continue
        if e.group != "story":
            continue
        if "PROLO" in e.text or e.table in ("0567", "0187", "0077", "0120"):
            rank = 0
        elif e.table in story_prolo_tables:
            rank = 1
        elif "Jason" in e.text or "Lucia" in e.text:
            rank = 2
        else:
            continue
        dlg_candidates.append((rank, e.table, h, e))

    dlg_candidates.sort(key=lambda item: (item[0], item[1], item[2]))

    # Enforce hard ceiling: total shards <= max_total_shards
    missing_shards = _write_shards(out_dir, "missing", missing_items, shard_size)
    repair_shards = _write_shards(out_dir, "repairs", repair_items, shard_size)
    remaining_shard_budget = max(0, max_total_shards - len(missing_shards) - len(repair_shards))
    max_tier1_items = remaining_shard_budget * shard_size

    # Trim dialogue cap if needed to respect max_total_shards strictly
    avail_for_dlg = max(0, max_tier1_items - len(tier1_speakers) - len(tier1_ui))
    effective_dlg_cap = min(tier1_dialogue_cap, avail_for_dlg)

    tier1_dialogue: list[dict] = []
    for _rank, _tbl, h, e in dlg_candidates[:effective_dlg_cap]:
        excluded.add(h)
        tier1_dialogue.append(
            {
                "hash_hex": e.hash_hex,
                "category": e.category,
                "group": e.group,
                "table": e.table,
                "max_width": WRAP_WIDTH_BY_CATEGORY[e.category],
                "tier1_bucket": "story_opening_dialogue",
                "en_text": e.text,
            }
        )

    tier1_all = tier1_speakers + tier1_ui + tier1_dialogue
    tier1_shards = _write_shards(out_dir, "tier1", tier1_all, shard_size)

    total_shards = len(missing_shards) + len(repair_shards) + len(tier1_shards)
    if total_shards > max_total_shards:
        raise RuntimeError(f"Total shards {total_shards} exceeded ceiling {max_total_shards}")

    manifest = {
        "shard_size": shard_size,
        "max_total_shards": max_total_shards,
        "total_shards": total_shards,
        "counts": {
            "missing": len(missing_items),
            "repairs_total": len(repair_items),
            "repairs_strict_non_n_tag_mismatch": strict_mismatch_count,
            "repairs_duplicate_hash_tiebreak": tiebreak_mismatch_count,
            "tier1_total": len(tier1_all),
            "tier1_speaker_name": len(tier1_speakers),
            "tier1_ui_menu_hud": len(tier1_ui),
            "tier1_story_opening_dialogue": len(tier1_dialogue),
            "grand_total_items": len(missing_items) + len(repair_items) + len(tier1_all),
        },
        "shards": {
            "missing": missing_shards,
            "repairs": repair_shards,
            "tier1": tier1_shards,
        },
    }
    with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(manifest, f, indent=2, ensure_ascii=False)
        f.write("\n")

    return manifest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Clean-room GTA VI LAR1 Arabic pack builder & shard preparer")
    parser.add_argument("--en-tsv", required=True, help="Path to en-US.tsv (1.0.2.1)")
    parser.add_argument("--baseline-lar1", required=True, help="Path to baseline ar_strings_packed.bin")
    parser.add_argument("--prepare-shards", metavar="OUT_DIR", help="Prepare bounded JSONL shards in OUT_DIR")
    parser.add_argument("--build-out", metavar="OUT_DIR", help="Output directory for built LAR1 .bin packs")
    parser.add_argument("--overrides", nargs="*", default=[], help="JSONL/JSON logical Arabic override files")
    parser.add_argument("--stub-missing", action="store_true", help="Stub missing EN strings (scratch dry-run check only)")
    parser.add_argument("--shard-size", type=int, default=200)
    parser.add_argument("--max-shards", type=int, default=55)
    args = parser.parse_args(argv)

    if not args.prepare_shards and not args.build_out:
        parser.error("Specify --prepare-shards OUT_DIR and/or --build-out OUT_DIR")

    if args.prepare_shards:
        manifest = prepare_shards(
            en_tsv=args.en_tsv,
            baseline_lar1=args.baseline_lar1,
            out_dir=args.prepare_shards,
            shard_size=args.shard_size,
            max_total_shards=args.max_shards,
        )
        print(json.dumps({"prepare_shards": manifest["counts"], "total_shards": manifest["total_shards"]}, indent=2))

    if args.build_out:
        override_paths = list(args.overrides)
        if not override_paths and os.path.isfile(DEFAULT_OVERRIDES_PATH):
            override_paths = [DEFAULT_OVERRIDES_PATH]
        stats = build_packs(
            en_tsv=args.en_tsv,
            baseline_lar1=args.baseline_lar1,
            out_dir=args.build_out,
            override_paths=override_paths,
            stub_missing=args.stub_missing,
        )
        print(json.dumps({"build_packs": stats}, indent=2))

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
