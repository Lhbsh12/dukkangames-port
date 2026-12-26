#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Clean-room QA validator for GTA VI Arabic localization & mod menu locales."""

from __future__ import annotations

import argparse
import csv
import json
import re
import struct
import sys
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any

# Safe printf regex: intentionally excludes the space (' ') flag and 't' length modifier
# so English prose like "100% is..." or "+40% top speed" is never misclassified, while supporting
# positional (%1$s) and MSVC integer (I64d/I32u/Id) specifiers.
PRINTF_RE = re.compile(
    r"%(?:[1-9]\d*\$)?[-+#0]*(?:\d+|\*)?(?:\.(?:\d+|\*))?(?:hh|h|ll|l|j|z|L|I64|I32|I)?[diuoxXfFeEgGcspn%]"
)
TAG_RE = re.compile(r"~BLIP_~[^~]+~~|~[^~]+~")
PINYIN_ALIAS_RE = re.compile(r"^'\d{2}[A-Za-z0-9-]+ '[A-Za-z0-9]+$")
# Unshaped Arabic letters (excluding punctuation \u060c/\u061b/\u061f/\u0640 and harakat \u064b-\u065f)
UNSHAPED_ARABIC_RE = re.compile(r"[\u0621-\u063a\u0641-\u064a\u0671-\u06d3]")
# Arabic Presentation Forms (U+FB50..U+FEFC)
PRESENTATION_FORMS_RE = re.compile(r"[\uFB50-\uFEFC]")
# C0/DEL control characters (excluding \t=0x09, \n=0x0a, \r=0x0d)
CONTROL_CHAR_RE = re.compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")
# Missing space after ':' between two Arabic characters (logical or shaped Presentation Forms)
ARABIC_COLON_NOSPACE_RE = re.compile(
    r"[\u0621-\u064a\u066e-\u06d5\uFB50-\uFEFC]:[\u0621-\u064a\u066e-\u06d5\uFB50-\uFEFC]"
)
FLAT_HEX_KEY_RE = re.compile(r"^0x[0-9A-Fa-f]{1,8}$")
ASCII_LETTERS_4_RE = re.compile(r"[A-Za-z]{4,}")
COLOR_OPENER_RE = re.compile(r"~(?:[rgbyopqwcmfdetulhv]|HC_[A-Z0-9_]+|COLOR_[A-Z0-9_]+|case_lower)~")
SLOT_TAG_RE = re.compile(r"~[1-9]~")
UIGHUR_BAD_RE = re.compile(r"[\ufbe8\ufbe9]")
DYNAMIC_INDICATOR_QA_RE = re.compile(
    r"~[1-9]~[0-9A-Za-z]*~s~(?:~(?:COLOR|HC)_[A-Z0-9_]+~\s*/\s*~s~~[1-9]~[0-9A-Za-z]*~s~)+"
)
MOJIBAKE_RE = re.compile(
    r"\ufffd|[\u0080-\u009f]|(?:Ã[\u0080-\u00bf])|"
    r"(?:[ØÙ][\u0080-\u00bf\u2018-\u2022\u2026\u2030\u2039\u203a\u20ac\u0152\u0153\u0160\u0161\u0178\u017d\u017e\u0192\u02c6\u02dc\u2122])"
)


def _matching_style_closer(opener: str, tok: str) -> bool:
    if opener == "~case_lower~":
        return tok == "~case_end~"
    if tok == "~s~":
        return True
    if opener == tok and COLOR_OPENER_RE.fullmatch(opener):
        return True
    return False


def _has_inverted_style_closer(text: str) -> bool:
    """Return True if a ~s~/~case_end~ closer appears with no open color/style/slot tag."""
    masked = DYNAMIC_INDICATOR_QA_RE.sub("", text)
    stack: list[str] = []
    # Also track unpaired ~1~..~9~ slots seen since last closer/opener at stack depth 0
    seen_slot_at_root = False
    for tok in TAG_RE.findall(masked):
        if tok == "~n~":
            continue
        if stack and _matching_style_closer(stack[-1], tok):
            stack.pop()
            if not stack:
                seen_slot_at_root = False
        elif tok == "~s~":
            if seen_slot_at_root:
                seen_slot_at_root = False
            else:
                return True
        elif tok == "~case_end~":
            return True
        elif COLOR_OPENER_RE.fullmatch(tok):
            stack.append(tok)
        elif SLOT_TAG_RE.fullmatch(tok) and not stack:
            seen_slot_at_root = True
    return False


def _has_paired_color_span(text: str) -> bool:
    masked = DYNAMIC_INDICATOR_QA_RE.sub("", text)
    stack: list[str] = []
    for tok in TAG_RE.findall(masked):
        if stack and _matching_style_closer(stack[-1], tok):
            return True
        elif COLOR_OPENER_RE.fullmatch(tok):
            stack.append(tok)
    return False


def _has_split_singleline_color_span(text: str) -> bool:
    """Return True if a color/style opener stays open across a ~n~ line break."""
    if "~n~" not in text:
        return False
    masked = DYNAMIC_INDICATOR_QA_RE.sub("", text)
    stack: list[str] = []
    for line in masked.split("~n~"):
        for tok in TAG_RE.findall(line):
            if stack and _matching_style_closer(stack[-1], tok):
                stack.pop()
            elif COLOR_OPENER_RE.fullmatch(tok):
                stack.append(tok)
        if stack:
            return True
    return False

MAX_LAR1_BYTES = 96 * 1024 * 1024
MANGO_EXPECTED_KEYS = 20355
VISE_BASELINE_KEYS = 4382
VISE_EXPECTED_KEYS = 10956
LAR1_FULL_EXPECTED = 575038
LAR1_SUBS_EXPECTED = 490370

VISE_REL_PATH = Path("presets/standard-mods/companions/vise-menu/locales/ar.json")
MANGO_AR_REL_PATH = Path("presets/standard-mods/companions/mango-menu/MangoMenu/locales/ar-SA.ini")
MANGO_EN_REL_PATH = Path("presets/standard-mods/companions/mango-menu/MangoMenu/locales/en-US.ini")


def joaat32(text: str) -> int:
    """Compute GTA/Jenkins one-at-a-time 32-bit hash on ASCII/UTF-8 lowercased label."""
    h = 0
    for b in text.lower().encode("utf-8"):
        h = (h + b) & 0xFFFFFFFF
        h = (h + (h << 10)) & 0xFFFFFFFF
        h ^= h >> 6
    h = (h + (h << 3)) & 0xFFFFFFFF
    h ^= h >> 11
    h = (h + (h << 15)) & 0xFFFFFFFF
    return h


def extract_printf_specifiers(text: str) -> Counter[str]:
    """Extract printf format specifiers as a multiset Counter."""
    return Counter(PRINTF_RE.findall(text))


def extract_tags(text: str, *, include_newline_tag: bool = True) -> Counter[str]:
    """Extract ~...~ GTA tags as a multiset Counter."""
    tags = TAG_RE.findall(text)
    if not include_newline_tag:
        tags = [t for t in tags if t != "~n~"]
    return Counter(tags)


def has_mojibake(text: str) -> bool:
    """Return True if replacement char, C1 controls, or UTF-8-as-Latin1/CP1252 mojibake appears."""
    return bool(MOJIBAKE_RE.search(text))


def check_utf8_no_bom(raw: bytes) -> tuple[bool, str | None]:
    """Verify bytes decode cleanly as UTF-8 and do not start with a UTF-8 BOM."""
    if raw.startswith(b"\xef\xbb\xbf"):
        return False, "UTF-8 BOM present (must be UTF-8 without BOM)"
    try:
        raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        return False, f"Invalid UTF-8: {exc}"
    return True, None


def check_crlf(raw: bytes) -> tuple[bool, str | None]:
    """Verify CRLF line endings (contains \\r\\n and zero bare \\n or bare \\r)."""
    if b"\r\n" not in raw:
        return False, "Missing CRLF (\\r\\n) line endings"
    stripped = raw.replace(b"\r\n", b"")
    if b"\n" in stripped or b"\r" in stripped:
        return False, "Mixed line endings (bare LF or CR found alongside CRLF)"
    return True, None


def parse_ini_text(text: str) -> tuple[list[tuple[str, str]], list[str]]:
    """Parse key=value lines from an .ini string, ignoring blanks and # comments."""
    items: list[tuple[str, str]] = []
    seen: set[str] = set()
    duplicates: list[str] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if "=" not in line:
            duplicates.append(f"line {lineno}: missing '='")
            continue
        k, v = line.split("=", 1)
        if k in seen:
            duplicates.append(k)
        seen.add(k)
        items.append((k, v))
    return items, duplicates


def validate_mango_ini(
    ar_ini_path: Path,
    en_ini_path: Path,
    *,
    allow_legacy_missing: bool = False,
) -> dict[str, Any]:
    """Validate MangoMenu ar-SA.ini against en-US.ini."""
    errors: list[str] = []
    warnings: list[str] = []

    if not ar_ini_path.is_file():
        return {"ok": False, "errors": [f"Missing file: {ar_ini_path}"], "warnings": [], "metrics": {}}
    if not en_ini_path.is_file():
        return {"ok": False, "errors": [f"Missing reference file: {en_ini_path}"], "warnings": [], "metrics": {}}

    ar_raw = ar_ini_path.read_bytes()
    en_raw = en_ini_path.read_bytes()

    ok_bom, err_bom = check_utf8_no_bom(ar_raw)
    if not ok_bom and err_bom:
        errors.append(f"ar-SA.ini: {err_bom}")
    ok_crlf, err_crlf = check_crlf(ar_raw)
    if not ok_crlf and err_crlf:
        errors.append(f"ar-SA.ini: {err_crlf}")

    ok_en_bom, err_en_bom = check_utf8_no_bom(en_raw)
    if not ok_en_bom and err_en_bom:
        errors.append(f"en-US.ini: {err_en_bom}")

    ar_text = ar_raw.decode("utf-8-sig" if ar_raw.startswith(b"\xef\xbb\xbf") else "utf-8", errors="replace")
    en_text = en_raw.decode("utf-8-sig" if en_raw.startswith(b"\xef\xbb\xbf") else "utf-8", errors="replace")

    en_items, en_dups = parse_ini_text(en_text)
    ar_items, ar_dups = parse_ini_text(ar_text)

    if en_dups:
        errors.append(f"en-US.ini has {len(en_dups)} duplicate/malformed lines (sample: {en_dups[:5]})")
    if ar_dups:
        errors.append(f"ar-SA.ini has {len(ar_dups)} duplicate/malformed lines (sample: {ar_dups[:5]})")

    en_map = dict(en_items)
    ar_map = dict(ar_items)
    en_keys = [k for k, _ in en_items]
    ar_keys = [k for k, _ in ar_items]

    empty_keys = [k for k, v in ar_items if not v.strip()]
    mojibake_keys = [k for k, v in ar_items if has_mojibake(v)]
    unknown_keys = [k for k in ar_keys if k not in en_map]
    printf_mismatches: list[str] = []
    tag_mismatches: list[str] = []
    ctrl_keys: list[str] = []
    for k, ar_v in ar_items:
        if CONTROL_CHAR_RE.search(ar_v):
            ctrl_keys.append(k)
        if k in en_map:
            if extract_printf_specifiers(en_map[k]) != extract_printf_specifiers(ar_v):
                printf_mismatches.append(k)
            if extract_tags(en_map[k]) != extract_tags(ar_v):
                tag_mismatches.append(k)

    if empty_keys:
        errors.append(f"ar-SA.ini has {len(empty_keys)} empty values (sample: {empty_keys[:5]})")
    if mojibake_keys:
        errors.append(f"ar-SA.ini has {len(mojibake_keys)} mojibake/U+FFFD values (sample: {mojibake_keys[:5]})")
    if ctrl_keys:
        errors.append(f"ar-SA.ini has {len(ctrl_keys)} control-char values (sample: {ctrl_keys[:5]})")
    if unknown_keys:
        errors.append(f"ar-SA.ini has {len(unknown_keys)} keys absent from en-US.ini (sample: {unknown_keys[:5]})")
    if printf_mismatches:
        errors.append(f"ar-SA.ini has {len(printf_mismatches)} printf specifier mismatches (sample: {printf_mismatches[:5]})")
    if tag_mismatches:
        errors.append(f"ar-SA.ini has {len(tag_mismatches)} ~...~ tag mismatches (sample: {tag_mismatches[:5]})")

    missing_keys = [k for k in en_keys if k not in ar_map]
    order_exact = ar_keys == en_keys

    if len(en_keys) != MANGO_EXPECTED_KEYS:
        warnings.append(f"en-US.ini key count is {len(en_keys)} (expected {MANGO_EXPECTED_KEYS})")

    if not allow_legacy_missing:
        if len(ar_keys) != len(en_keys):
            errors.append(f"ar-SA.ini key count {len(ar_keys)} != en-US.ini key count {len(en_keys)}")
        if not order_exact:
            first_diff = next(
                (i for i, (ak, ek) in enumerate(zip(ar_keys, en_keys)) if ak != ek),
                min(len(ar_keys), len(en_keys)),
            )
            errors.append(f"ar-SA.ini key order does not match en-US.ini 1:1 (first mismatch at index {first_diff})")
    else:
        if missing_keys:
            warnings.append(f"legacy-missing allowed: {len(missing_keys)} keys missing from ar-SA.ini")

    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "warnings": warnings,
        "metrics": {
            "en_keys": len(en_keys),
            "ar_keys": len(ar_keys),
            "missing_keys": len(missing_keys),
            "unknown_keys": len(unknown_keys),
            "empty_values": len(empty_keys),
            "mojibake_values": len(mojibake_keys),
            "printf_mismatches": len(printf_mismatches),
            "order_exact": order_exact,
        },
    }


def validate_vise_json(
    ar_json_path: Path,
    vise_asi_keys_path: Path | None = None,
    *,
    allow_legacy_missing: bool = False,
    expected_total_keys: int | None = VISE_EXPECTED_KEYS,
) -> dict[str, Any]:
    """Validate vise-menu locales/ar.json."""
    errors: list[str] = []
    warnings: list[str] = []

    if not ar_json_path.is_file():
        return {"ok": False, "errors": [f"Missing file: {ar_json_path}"], "warnings": [], "metrics": {}}

    raw = ar_json_path.read_bytes()
    ok_bom, err_bom = check_utf8_no_bom(raw)
    if not ok_bom and err_bom:
        errors.append(f"ar.json: {err_bom}")
    if b"\r" in raw:
        errors.append("ar.json: must use LF line endings (found CR bytes)")

    dup_keys: list[str] = []

    def _no_dup_json_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
        d: dict[str, Any] = {}
        for k, v in pairs:
            if k in d:
                dup_keys.append(k)
            d[k] = v
        return d

    try:
        decoded = raw.decode("utf-8-sig" if raw.startswith(b"\xef\xbb\xbf") else "utf-8", errors="replace")
        data = json.loads(decoded, object_pairs_hook=_no_dup_json_keys)
    except json.JSONDecodeError as exc:
        errors.append(f"ar.json invalid JSON: {exc}")
        return {"ok": False, "errors": errors, "warnings": [], "metrics": {}}
    if dup_keys:
        errors.append(f"ar.json has {len(dup_keys)} duplicate JSON keys (sample: {dup_keys[:5]})")

    if not isinstance(data, dict):
        return {"ok": False, "errors": ["ar.json root must be a JSON object"], "warnings": [], "metrics": {}}

    if data.get("_name") != "العربية":
        errors.append(f"ar.json _name must equal 'العربية', got {data.get('_name')!r}")

    empty_keys: list[str] = []
    mojibake_keys: list[str] = []
    ctrl_keys: list[str] = []
    pf_keys: list[str] = []
    colon_keys: list[str] = []
    brace_mismatches: list[str] = []
    printf_mismatches: list[str] = []
    tag_mismatches: list[str] = []
    brace_re = re.compile(r"\{[A-Za-z0-9_]+\}")

    for k, v in data.items():
        if not isinstance(v, str) or not v.strip():
            empty_keys.append(k)
            continue
        if has_mojibake(v):
            mojibake_keys.append(k)
        if CONTROL_CHAR_RE.search(v):
            ctrl_keys.append(k)
        if PRESENTATION_FORMS_RE.search(v):
            pf_keys.append(k)
        if ARABIC_COLON_NOSPACE_RE.search(v):
            colon_keys.append(k)
        if k == "_name":
            continue
        if extract_printf_specifiers(k) != extract_printf_specifiers(v):
            printf_mismatches.append(k)
        if extract_tags(k) != extract_tags(v):
            tag_mismatches.append(k)
        if Counter(brace_re.findall(k)) != Counter(brace_re.findall(v)):
            brace_mismatches.append(k)

    if empty_keys:
        errors.append(f"ar.json has {len(empty_keys)} empty/non-string values (sample: {empty_keys[:5]})")
    if mojibake_keys:
        errors.append(f"ar.json has {len(mojibake_keys)} mojibake/U+FFFD values (sample: {mojibake_keys[:5]})")
    if ctrl_keys:
        errors.append(f"ar.json has {len(ctrl_keys)} control-char values (sample: {ctrl_keys[:5]})")
    if pf_keys:
        errors.append(f"ar.json has {len(pf_keys)} Presentation Forms values (sample: {pf_keys[:5]})")
    if colon_keys:
        errors.append(f"ar.json has {len(colon_keys)} missing space after ':' values (sample: {colon_keys[:5]})")
    if brace_mismatches:
        errors.append(f"ar.json has {len(brace_mismatches)} brace placeholder mismatches (sample: {brace_mismatches[:5]})")
    if printf_mismatches:
        errors.append(f"ar.json has {len(printf_mismatches)} printf mismatches (sample: {printf_mismatches[:5]})")
    if tag_mismatches:
        errors.append(f"ar.json has {len(tag_mismatches)} ~...~ tag mismatches (sample: {tag_mismatches[:5]})")

    metrics: dict[str, Any] = {
        "total_keys": len(data),
        "empty_values": len(empty_keys),
        "mojibake_values": len(mojibake_keys),
        "control_chars": len(ctrl_keys),
        "presentation_forms": len(pf_keys),
        "colon_nospace": len(colon_keys),
        "brace_mismatches": len(brace_mismatches),
        "printf_mismatches": len(printf_mismatches),
        "tag_mismatches": len(tag_mismatches),
    }

    if vise_asi_keys_path is not None:
        if not vise_asi_keys_path.is_file():
            errors.append(f"Missing --vise-asi-keys file: {vise_asi_keys_path}")
        else:
            vk = json.loads(vise_asi_keys_path.read_text(encoding="utf-8"))
            pinyin_rx = re.compile(vk.get("pinyin_alias_regex", PINYIN_ALIAS_RE.pattern))
            sv_non_pinyin = {
                p["en"] for p in vk.get("string_view_pairs", []) if not pinyin_rx.match(p["en"])
            }
            curated = set(vk.get("curated_inline_missing", []))
            baseline_extra = set(vk.get("extra_in_ar_json", []))

            ar_non_name = set(data.keys()) - {"_name"}
            missing_sv = sorted(sv_non_pinyin - ar_non_name)
            missing_curated = sorted(curated - ar_non_name)
            missing_extra = sorted(baseline_extra - ar_non_name)

            expected_target = len(sv_non_pinyin | curated | baseline_extra) + 1
            metrics.update(
                {
                    "sv_non_pinyin_count": len(sv_non_pinyin),
                    "curated_inline_count": len(curated),
                    "baseline_extra_count": len(baseline_extra),
                    "missing_sv": len(missing_sv),
                    "missing_curated": len(missing_curated),
                    "missing_baseline_extra": len(missing_extra),
                    "expected_total_keys": expected_target,
                }
            )

            if not allow_legacy_missing:
                if missing_sv:
                    errors.append(f"ar.json missing {len(missing_sv)} non-pinyin string_view keys (sample: {missing_sv[:5]})")
                if missing_curated:
                    errors.append(f"ar.json missing {len(missing_curated)} curated_inline_missing keys (sample: {missing_curated[:5]})")
                if missing_extra:
                    errors.append(f"ar.json missing {len(missing_extra)} baseline extra keys (sample: {missing_extra[:5]})")
                if expected_total_keys is not None and len(data) != expected_total_keys:
                    errors.append(f"ar.json total keys {len(data)} != expected {expected_total_keys}")
                elif expected_total_keys is None and len(data) != expected_target:
                    errors.append(f"ar.json total keys {len(data)} != expected_target {expected_target}")
            else:
                if missing_sv or missing_curated:
                    warnings.append(
                        f"legacy-missing allowed: missing {len(missing_sv)} string_view + {len(missing_curated)} curated keys"
                    )
    else:
        if not allow_legacy_missing and len(data) < VISE_BASELINE_KEYS:
            errors.append(f"ar.json total keys {len(data)} < baseline {VISE_BASELINE_KEYS}")

    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "warnings": warnings,
        "metrics": metrics,
    }


def load_en_tsv(en_tsv_path: Path) -> dict[str, Any]:
    """Load psviethoa/gta6-text-lang en-US.tsv hashes, categories, non-~n~ tags, and printf specs."""
    all_non_empty_hashes: set[int] = set()
    cats: dict[str, set[int]] = defaultdict(set)
    non_n_tags_by_hash: dict[int, list[Counter[str]]] = defaultdict(list)
    printf_by_hash: dict[int, list[Counter[str]]] = defaultdict(list)
    en_texts_by_hash: dict[int, set[str]] = defaultdict(set)
    label_mismatches = 0
    total_rows = 0
    non_empty_rows = 0

    with en_tsv_path.open("r", encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f, delimiter="\t")
        for row in reader:
            total_rows += 1
            h = int(row["hash"], 16)
            lbl = row.get("label", "")
            if lbl and joaat32(lbl) != h:
                label_mismatches += 1
            txt = row.get("text", "")
            if not txt:
                continue
            non_empty_rows += 1
            all_non_empty_hashes.add(h)
            cats[row.get("category", "")].add(h)
            non_n_tags_by_hash[h].append(extract_tags(txt, include_newline_tag=False))
            printf_by_hash[h].append(extract_printf_specifiers(txt))
            en_texts_by_hash[h].add(txt)

    ui_hashes = cats["ui"]
    subs_allowed_hashes = (cats["dialogue"] | cats["speaker_name"]) - ui_hashes
    return {
        "total_rows": total_rows,
        "non_empty_rows": non_empty_rows,
        "label_mismatches": label_mismatches,
        "all_non_empty_hashes": all_non_empty_hashes,
        "ui_hashes": ui_hashes,
        "subs_allowed_hashes": subs_allowed_hashes,
        "non_n_tags_by_hash": non_n_tags_by_hash,
        "printf_by_hash": printf_by_hash,
        "en_texts_by_hash": en_texts_by_hash,
    }


def validate_lar1_pack(
    bin_path: Path,
    *,
    expected_role: str | None = None,
    tsv_info: dict[str, Any] | None = None,
    allow_legacy_missing: bool = False,
    expected_count: int | None = None,
) -> dict[str, Any]:
    """Validate an LAR1 v1 binary string pack."""
    errors: list[str] = []
    warnings: list[str] = []

    if not bin_path.is_file():
        return {"ok": False, "errors": [f"Missing file: {bin_path}"], "warnings": [], "metrics": {}}

    size = bin_path.stat().st_size
    if size < 16:
        return {"ok": False, "errors": [f"{bin_path.name}: file too small ({size} B < 16 B)"], "warnings": [], "metrics": {}}
    if size > MAX_LAR1_BYTES:
        return {"ok": False, "errors": [f"{bin_path.name}: size {size} B > 96 MiB ({MAX_LAR1_BYTES} B)"], "warnings": [], "metrics": {}}

    data = bin_path.read_bytes()
    magic, version, count, flags = struct.unpack_from("<4sIII", data, 0)
    if magic != b"LAR1":
        errors.append(f"{bin_path.name}: bad magic {magic!r} != b'LAR1'")
    if version != 1:
        errors.append(f"{bin_path.name}: bad version {version} != 1")
    if flags != 1:
        errors.append(f"{bin_path.name}: bad flags {flags} != 1")
    if count == 0:
        errors.append(f"{bin_path.name}: count must be > 0")

    blob_start = 16 + count * 12
    if size < blob_start:
        errors.append(f"{bin_path.name}: truncated index table (size {size} < header+index {blob_start})")
        return {"ok": False, "errors": errors, "warnings": warnings, "metrics": {"size": size, "count": count}}

    blob = memoryview(data)[blob_start:]
    blob_len = len(blob)

    prev_h = -1
    unsorted = 0
    bad_bounds = 0
    bad_nul = 0
    decode_errors = 0
    ufffd_count = 0
    mojibake_count = 0
    odd_tilde_count = 0
    unshaped_count = 0
    control_char_count = 0
    empty_value_count = 0
    colon_nospace_count = 0
    long_line_count = 0
    identical_to_en_ascii = 0
    non_n_tag_mismatches = 0
    printf_mismatches = 0
    unknown_hashes = 0
    inverted_style_closer_count = 0
    double_s_introduced_count = 0
    split_singleline_color_span_count = 0
    tetn_watermark_count = 0
    uighur_glyph_count = 0
    pack_hashes: set[int] = set()

    tags_by_hash = tsv_info["non_n_tags_by_hash"] if tsv_info is not None else None
    printf_by_hash = tsv_info.get("printf_by_hash") if tsv_info is not None else None
    en_texts_by_hash = tsv_info.get("en_texts_by_hash") if tsv_info is not None else None

    for i in range(count):
        h, off, ln = struct.unpack_from("<III", data, 16 + i * 12)
        if h <= prev_h:
            unsorted += 1
        prev_h = h
        pack_hashes.add(h)

        if off + ln >= blob_len:
            bad_bounds += 1
            continue
        if blob[off + ln] != 0:
            bad_nul += 1

        raw_str = bytes(blob[off : off + ln])
        try:
            s = raw_str.decode("utf-8")
        except UnicodeDecodeError:
            decode_errors += 1
            s = raw_str.decode("utf-8", errors="replace")

        if "\ufffd" in s:
            ufffd_count += 1
        elif has_mojibake(s):
            mojibake_count += 1
        if CONTROL_CHAR_RE.search(s):
            control_char_count += 1
        if s.count("~") % 2 != 0:
            odd_tilde_count += 1
        if UNSHAPED_ARABIC_RE.search(s):
            unshaped_count += 1
        if ARABIC_COLON_NOSPACE_RE.search(s):
            colon_nospace_count += 1
        if "tetn_5" in s.lower() or "tetn5" in s.lower():
            tetn_watermark_count += 1
        if UIGHUR_BAD_RE.search(s):
            uighur_glyph_count += 1
        if not s.strip():
            empty_value_count += 1
        for line in s.split("~n~"):
            vis = TAG_RE.sub("", line)
            if len(vis) > 100:
                long_line_count += 1
                break

        if tags_by_hash is not None:
            if h not in tags_by_hash:
                unknown_hashes += 1
            else:
                t_ar = extract_tags(s, include_newline_tag=False)
                if not any(t_ar == t_en for t_en in tags_by_hash[h]):
                    non_n_tag_mismatches += 1
                if printf_by_hash is not None:
                    p_ar = extract_printf_specifiers(s)
                    if not any(p_ar == p_en for p_en in printf_by_hash[h]):
                        printf_mismatches += 1
                if en_texts_by_hash is not None:
                    en_set = en_texts_by_hash[h]
                    if s in en_set and ASCII_LETTERS_4_RE.search(s):
                        identical_to_en_ascii += 1
                    if "~s~~s~" in s and not any("~s~~s~" in en_t for en_t in en_set):
                        double_s_introduced_count += 1
                    if _has_inverted_style_closer(s) and not any(_has_inverted_style_closer(en_t) for en_t in en_set):
                        inverted_style_closer_count += 1
                    if (
                        not any("~n~" in en_t for en_t in en_set)
                        and any(_has_paired_color_span(en_t) for en_t in en_set)
                        and _has_split_singleline_color_span(s)
                    ):
                        split_singleline_color_span_count += 1

    if unsorted:
        errors.append(f"{bin_path.name}: {unsorted} unsorted/duplicate joaat32 hashes")
    if bad_bounds:
        errors.append(f"{bin_path.name}: {bad_bounds} out-of-bounds string offsets (offset + len >= blob_len)")
    if bad_nul:
        errors.append(f"{bin_path.name}: {bad_nul} strings missing NUL terminator (blob[offset + len] != 0)")
    if decode_errors:
        errors.append(f"{bin_path.name}: {decode_errors} invalid UTF-8 strings")
    if ufffd_count:
        errors.append(f"{bin_path.name}: {ufffd_count} strings contain U+FFFD")
    if mojibake_count:
        errors.append(f"{bin_path.name}: {mojibake_count} strings contain mojibake")
    if control_char_count:
        errors.append(f"{bin_path.name}: {control_char_count} strings contain C0/DEL control characters")
    if odd_tilde_count:
        errors.append(f"{bin_path.name}: {odd_tilde_count} strings have odd '~' count")
    if unshaped_count:
        errors.append(f"{bin_path.name}: {unshaped_count} strings contain unshaped Arabic letters")
    if colon_nospace_count:
        errors.append(f"{bin_path.name}: {colon_nospace_count} strings have missing space after ':' between Arabic chars")
    if tetn_watermark_count:
        msg = f"{bin_path.name}: {tetn_watermark_count} strings contain Tetn_5/Tetn5 watermark"
        (warnings if allow_legacy_missing else errors).append(msg)
    if uighur_glyph_count:
        msg = f"{bin_path.name}: {uighur_glyph_count} strings contain Uighur glyphs (U+FBE8/U+FBE9)"
        (warnings if allow_legacy_missing else errors).append(msg)
    if empty_value_count:
        errors.append(f"{bin_path.name}: {empty_value_count} empty/whitespace-only strings")
    if long_line_count:
        warnings.append(f"{bin_path.name}: {long_line_count} single lines exceed 100 visible characters")

    metrics: dict[str, Any] = {
        "size": size,
        "magic": magic.decode("ascii", errors="replace"),
        "version": version,
        "flags": flags,
        "count": count,
        "unsorted": unsorted,
        "bad_bounds": bad_bounds,
        "bad_nul": bad_nul,
        "ufffd": ufffd_count,
        "mojibake": mojibake_count,
        "control_chars": control_char_count,
        "empty_values": empty_value_count,
        "odd_tilde": odd_tilde_count,
        "unshaped": unshaped_count,
        "colon_nospace": colon_nospace_count,
        "tetn_watermark": tetn_watermark_count,
        "uighur_glyphs": uighur_glyph_count,
        "long_lines_gt_100": long_line_count,
    }

    if tsv_info is not None:
        metrics["unknown_hashes"] = unknown_hashes
        metrics["non_n_tag_mismatches"] = non_n_tag_mismatches
        metrics["printf_mismatches"] = printf_mismatches
        metrics["identical_to_en_ascii"] = identical_to_en_ascii
        metrics["inverted_style_closer"] = inverted_style_closer_count
        metrics["double_s_introduced"] = double_s_introduced_count
        metrics["split_singleline_color_span"] = split_singleline_color_span_count

        if unknown_hashes:
            errors.append(f"{bin_path.name}: {unknown_hashes} hashes not found in en-US.tsv non-empty entries")

        if expected_role == "full":
            missing_full = len(tsv_info["all_non_empty_hashes"] - pack_hashes)
            target_full = LAR1_FULL_EXPECTED if expected_count is None else expected_count
            metrics["expected_count"] = target_full
            metrics["missing_hashes"] = missing_full
            if not allow_legacy_missing:
                if count != target_full or len(pack_hashes) != len(tsv_info["all_non_empty_hashes"]) or missing_full:
                    errors.append(
                        f"{bin_path.name}: count={count} (missing={missing_full}), expected exact {target_full} unique hashes"
                    )
            elif missing_full:
                warnings.append(f"{bin_path.name}: legacy-missing allowed ({missing_full} TSV hashes missing)")

        elif expected_role == "subs":
            ui_leaks = len(pack_hashes & tsv_info["ui_hashes"])
            missing_subs = len(tsv_info["subs_allowed_hashes"] - pack_hashes)
            extra_subs = len(pack_hashes - tsv_info["subs_allowed_hashes"])
            target_subs = LAR1_SUBS_EXPECTED if expected_count is None else expected_count
            metrics["expected_count"] = target_subs
            metrics["ui_leaks"] = ui_leaks
            metrics["missing_hashes"] = missing_subs
            metrics["extra_non_subs_hashes"] = extra_subs
            if not allow_legacy_missing:
                if ui_leaks:
                    errors.append(f"{bin_path.name}: {ui_leaks} ui-colliding hash leaks detected (must be 0)")
                if count != target_subs or missing_subs or extra_subs:
                    errors.append(
                        f"{bin_path.name}: count={count} (missing={missing_subs}, extra={extra_subs}), expected exact {target_subs} subtitle hashes"
                    )
            else:
                if ui_leaks or missing_subs:
                    warnings.append(
                        f"{bin_path.name}: legacy-missing allowed (ui_leaks={ui_leaks}, missing={missing_subs})"
                    )

        if non_n_tag_mismatches:
            if not allow_legacy_missing:
                errors.append(f"{bin_path.name}: {non_n_tag_mismatches} non-~n~ tag mismatches vs en-US.tsv")
            else:
                warnings.append(f"{bin_path.name}: legacy-missing allowed ({non_n_tag_mismatches} non-~n~ tag mismatches)")
        if printf_mismatches:
            if not allow_legacy_missing:
                errors.append(f"{bin_path.name}: {printf_mismatches} printf mismatches vs en-US.tsv")
            else:
                warnings.append(f"{bin_path.name}: legacy-missing allowed ({printf_mismatches} printf mismatches)")
        if inverted_style_closer_count:
            msg = f"{bin_path.name}: {inverted_style_closer_count} inverted_style_closer errors vs en-US.tsv"
            (warnings if allow_legacy_missing else errors).append(msg)
        if double_s_introduced_count:
            msg = f"{bin_path.name}: {double_s_introduced_count} double_s_introduced errors vs en-US.tsv"
            (warnings if allow_legacy_missing else errors).append(msg)
        if split_singleline_color_span_count:
            msg = f"{bin_path.name}: {split_singleline_color_span_count} split_singleline_color_span errors vs en-US.tsv"
            (warnings if allow_legacy_missing else errors).append(msg)

    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "warnings": warnings,
        "metrics": metrics,
    }


def validate_overrides(
    overrides_path: Path,
    *,
    tsv_info: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Validate clean-room flat JSON override file ({"0xHASH": "logical Arabic"})."""
    errors: list[str] = []
    warnings: list[str] = []
    if not overrides_path.is_file():
        return {"ok": False, "errors": [f"Missing overrides file: {overrides_path}"], "warnings": [], "metrics": {}}

    raw = overrides_path.read_bytes()
    ok_bom, err_bom = check_utf8_no_bom(raw)
    if not ok_bom and err_bom:
        errors.append(f"{overrides_path.name}: {err_bom}")

    dup_keys: list[str] = []
    seen_hex: set[int] = set()

    def _no_dup_override_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
        d: dict[str, Any] = {}
        for k, v in pairs:
            if k in d:
                dup_keys.append(k)
            elif isinstance(k, str) and FLAT_HEX_KEY_RE.match(k):
                hi = int(k, 16)
                if hi in seen_hex:
                    dup_keys.append(k)
                seen_hex.add(hi)
            d[k] = v
        return d

    text = raw.decode("utf-8-sig" if raw.startswith(b"\xef\xbb\xbf") else "utf-8", errors="replace")
    try:
        data = json.loads(text, object_pairs_hook=_no_dup_override_keys)
    except json.JSONDecodeError as exc:
        return {"ok": False, "errors": [f"{overrides_path.name}: invalid JSON: {exc}"], "warnings": [], "metrics": {}}
    if dup_keys:
        errors.append(f"{overrides_path.name}: duplicate override keys: {dup_keys[:5]}")

    if not isinstance(data, dict):
        return {"ok": False, "errors": [f"{overrides_path.name}: root must be a flat JSON object"], "warnings": [], "metrics": {}}

    bad_keys: list[str] = []
    empty_keys: list[str] = []
    pf_keys: list[str] = []
    ctrl_keys: list[str] = []
    colon_keys: list[str] = []
    tag_mm_keys: list[str] = []
    printf_mm_keys: list[str] = []
    unknown_keys: list[str] = []

    tags_by_hash = tsv_info["non_n_tags_by_hash"] if tsv_info is not None else None
    printf_by_hash = tsv_info.get("printf_by_hash") if tsv_info is not None else None

    for k, v in data.items():
        if not isinstance(k, str) or not FLAT_HEX_KEY_RE.match(k):
            bad_keys.append(str(k))
            continue
        if not isinstance(v, str) or not v.strip():
            empty_keys.append(k)
            continue
        if PRESENTATION_FORMS_RE.search(v):
            pf_keys.append(k)
        if CONTROL_CHAR_RE.search(v):
            ctrl_keys.append(k)
        if ARABIC_COLON_NOSPACE_RE.search(v):
            colon_keys.append(k)
        if tags_by_hash is not None:
            h = int(k, 16)
            if h not in tags_by_hash:
                unknown_keys.append(k)
            else:
                t_ar = extract_tags(v, include_newline_tag=False)
                if not any(t_ar == t_en for t_en in tags_by_hash[h]):
                    tag_mm_keys.append(k)
                if printf_by_hash is not None:
                    p_ar = extract_printf_specifiers(v)
                    if not any(p_ar == p_en for p_en in printf_by_hash[h]):
                        printf_mm_keys.append(k)

    if bad_keys:
        errors.append(f"{overrides_path.name}: {len(bad_keys)} invalid hex keys (sample: {bad_keys[:5]})")
    if empty_keys:
        errors.append(f"{overrides_path.name}: {len(empty_keys)} empty values (sample: {empty_keys[:5]})")
    if pf_keys:
        errors.append(f"{overrides_path.name}: {len(pf_keys)} values contain Presentation Forms (U+FB50..U+FEFC) (sample: {pf_keys[:5]})")
    if ctrl_keys:
        errors.append(f"{overrides_path.name}: {len(ctrl_keys)} values contain C0/DEL control chars (sample: {ctrl_keys[:5]})")
    if colon_keys:
        errors.append(f"{overrides_path.name}: {len(colon_keys)} values have missing space after ':' between Arabic chars (sample: {colon_keys[:5]})")
    if unknown_keys:
        errors.append(f"{overrides_path.name}: {len(unknown_keys)} hashes not found in en-US.tsv (sample: {unknown_keys[:5]})")
    if tag_mm_keys:
        errors.append(f"{overrides_path.name}: {len(tag_mm_keys)} non-~n~ tag mismatches vs en-US.tsv (sample: {tag_mm_keys[:5]})")
    if printf_mm_keys:
        errors.append(f"{overrides_path.name}: {len(printf_mm_keys)} printf mismatches vs en-US.tsv (sample: {printf_mm_keys[:5]})")

    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "warnings": warnings,
        "metrics": {
            "entries": len(data),
            "bad_keys": len(bad_keys),
            "empty_values": len(empty_keys),
            "presentation_forms": len(pf_keys),
            "control_chars": len(ctrl_keys),
            "colon_nospace": len(colon_keys),
            "unknown_hashes": len(unknown_keys),
            "non_n_tag_mismatches": len(tag_mm_keys),
            "printf_mismatches": len(printf_mm_keys),
        },
    }


def validate_fragment(
    fragment_path: Path,
    *,
    en_ini_path: Path | None = None,
) -> dict[str, Any]:
    """Validate a per-wave .ini, .json, or .jsonl translation fragment for M2/M3/M5."""
    errors: list[str] = []
    warnings: list[str] = []
    if not fragment_path.is_file():
        return {"ok": False, "errors": [f"Missing fragment: {fragment_path}"], "warnings": [], "metrics": {}}

    raw = fragment_path.read_bytes()
    ok_bom, err_bom = check_utf8_no_bom(raw)
    if not ok_bom and err_bom:
        errors.append(f"{fragment_path.name}: {err_bom}")

    text = raw.decode("utf-8-sig" if raw.startswith(b"\xef\xbb\xbf") else "utf-8", errors="replace")
    suffix = fragment_path.suffix.lower()
    count = 0

    if suffix == ".ini":
        items, dups = parse_ini_text(text)
        if dups:
            errors.append(f"{fragment_path.name}: {len(dups)} duplicate/malformed lines")
        en_map: dict[str, str] | None = None
        if en_ini_path is not None and en_ini_path.is_file():
            en_items, _ = parse_ini_text(en_ini_path.read_text(encoding="utf-8", errors="replace"))
            en_map = dict(en_items)
        empty = [k for k, v in items if not v.strip()]
        moji = [k for k, v in items if has_mojibake(v)]
        unknown = [k for k, _ in items if en_map is not None and k not in en_map]
        pmm = [
            k for k, v in items
            if en_map is not None and k in en_map and extract_printf_specifiers(en_map[k]) != extract_printf_specifiers(v)
        ]
        if empty:
            errors.append(f"{fragment_path.name}: {len(empty)} empty values (sample: {empty[:5]})")
        if moji:
            errors.append(f"{fragment_path.name}: {len(moji)} mojibake values (sample: {moji[:5]})")
        if unknown:
            errors.append(f"{fragment_path.name}: {len(unknown)} unknown keys vs en-US.ini (sample: {unknown[:5]})")
        if pmm:
            errors.append(f"{fragment_path.name}: {len(pmm)} printf mismatches (sample: {pmm[:5]})")
        count = len(items)

    elif suffix == ".json":
        try:
            obj = json.loads(text)
        except json.JSONDecodeError as exc:
            return {"ok": False, "errors": [f"{fragment_path.name}: invalid JSON: {exc}"], "warnings": [], "metrics": {}}
        if not isinstance(obj, dict):
            return {"ok": False, "errors": [f"{fragment_path.name}: JSON root must be an object"], "warnings": [], "metrics": {}}
        empty = [k for k, v in obj.items() if not isinstance(v, str) or not v.strip()]
        moji = [k for k, v in obj.items() if isinstance(v, str) and has_mojibake(v)]
        pmm = [
            k for k, v in obj.items()
            if k != "_name" and isinstance(v, str) and extract_printf_specifiers(k) != extract_printf_specifiers(v)
        ]
        tmm = [
            k for k, v in obj.items()
            if k != "_name" and isinstance(v, str) and extract_tags(k) != extract_tags(v)
        ]
        if empty:
            errors.append(f"{fragment_path.name}: {len(empty)} empty values (sample: {empty[:5]})")
        if moji:
            errors.append(f"{fragment_path.name}: {len(moji)} mojibake values (sample: {moji[:5]})")
        if pmm:
            errors.append(f"{fragment_path.name}: {len(pmm)} printf mismatches (sample: {pmm[:5]})")
        if tmm:
            errors.append(f"{fragment_path.name}: {len(tmm)} tag mismatches (sample: {tmm[:5]})")
        count = len(obj)

    elif suffix == ".jsonl":
        empty_n = 0
        moji_n = 0
        pmm_n = 0
        tmm_n = 0
        for lineno, line in enumerate(text.splitlines(), start=1):
            if not line.strip():
                continue
            try:
                rec = json.loads(line)
            except json.JSONDecodeError as exc:
                errors.append(f"{fragment_path.name} line {lineno}: invalid JSON: {exc}")
                continue
            if not isinstance(rec, dict):
                errors.append(f"{fragment_path.name} line {lineno}: expected JSON object")
                continue
            count += 1
            ar_val = rec.get("ar")
            en_val = rec.get("en", rec.get("text", rec.get("key")))
            if not isinstance(ar_val, str) or not ar_val.strip():
                empty_n += 1
                continue
            if has_mojibake(ar_val):
                moji_n += 1
            if isinstance(en_val, str):
                if extract_printf_specifiers(en_val) != extract_printf_specifiers(ar_val):
                    pmm_n += 1
                if extract_tags(en_val, include_newline_tag=False) != extract_tags(ar_val, include_newline_tag=False):
                    tmm_n += 1
        if empty_n:
            errors.append(f"{fragment_path.name}: {empty_n} empty 'ar' values")
        if moji_n:
            errors.append(f"{fragment_path.name}: {moji_n} mojibake 'ar' values")
        if pmm_n:
            errors.append(f"{fragment_path.name}: {pmm_n} printf mismatches")
        if tmm_n:
            errors.append(f"{fragment_path.name}: {tmm_n} non-~n~ tag mismatches")
    else:
        errors.append(f"{fragment_path.name}: unsupported fragment extension {suffix!r} (use .ini, .json, or .jsonl)")

    return {
        "ok": len(errors) == 0,
        "errors": errors,
        "warnings": warnings,
        "metrics": {"entries": count},
    }


def run_qa(
    *,
    repo: Path,
    vise_asi_keys: Path | None = None,
    lar1_dir: Path | None = None,
    en_tsv: Path | None = None,
    overrides_path: Path | None = None,
    allow_legacy_missing: bool = False,
) -> dict[str, Any]:
    """Run full QA suite across mod menus and optional LAR1 packs / overrides."""
    checks: dict[str, Any] = {}

    mango_ar = repo / MANGO_AR_REL_PATH
    mango_en = repo / MANGO_EN_REL_PATH
    checks["mango_ini"] = validate_mango_ini(
        mango_ar, mango_en, allow_legacy_missing=allow_legacy_missing
    )

    vise_ar = repo / VISE_REL_PATH
    checks["vise_json"] = validate_vise_json(
        vise_ar, vise_asi_keys, allow_legacy_missing=allow_legacy_missing
    )

    tsv_info = load_en_tsv(en_tsv) if en_tsv is not None and (lar1_dir is not None or overrides_path is not None) else None
    if tsv_info is not None and tsv_info["label_mismatches"]:
        checks["en_tsv"] = {
            "ok": False,
            "errors": [f"en-US.tsv had {tsv_info['label_mismatches']} joaat32 label mismatches"],
            "warnings": [],
            "metrics": {},
        }

    if lar1_dir is not None:
        checks["lar1_full"] = validate_lar1_pack(
            lar1_dir / "ar_strings_packed.bin",
            expected_role="full",
            tsv_info=tsv_info,
            allow_legacy_missing=allow_legacy_missing,
        )
        checks["lar1_subs"] = validate_lar1_pack(
            lar1_dir / "ar_subtitles_only.bin",
            expected_role="subs",
            tsv_info=tsv_info,
            allow_legacy_missing=allow_legacy_missing,
        )

    if overrides_path is not None:
        checks["lar1_overrides"] = validate_overrides(
            overrides_path,
            tsv_info=tsv_info,
        )

    overall_ok = all(c["ok"] for c in checks.values())
    return {
        "ok": overall_ok,
        "allow_legacy_missing": allow_legacy_missing,
        "checks": checks,
    }


def _default_repo_root() -> Path:
    return Path(__file__).resolve().parents[2]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="QA validator for GTA VI Arabic localization packs & mod menu locales."
    )
    parser.add_argument(
        "--repo",
        type=Path,
        default=_default_repo_root(),
        help="Path to dukkangames-port-v080-modmenu repository root.",
    )
    parser.add_argument(
        "--vise-asi-keys",
        type=Path,
        default=None,
        help="Path to vise_menu_asi_keys.json for 10,282-key coverage verification.",
    )
    parser.add_argument(
        "--lar1-dir",
        type=Path,
        default=None,
        help="Directory containing ar_strings_packed.bin and ar_subtitles_only.bin.",
    )
    parser.add_argument(
        "--en-tsv",
        type=Path,
        default=None,
        help="Path to psviethoa/gta6-text-lang en-US.tsv (used with --lar1-dir / --overrides).",
    )
    parser.add_argument(
        "--overrides",
        type=Path,
        default=None,
        help="Path to clean-room flat JSON lar1_overrides.json file to validate.",
    )
    parser.add_argument(
        "--allow-legacy-missing",
        action="store_true",
        help="Allow baseline missing keys/hashes/tags while still enforcing encoding & format invariants.",
    )
    parser.add_argument(
        "--check-fragment",
        type=Path,
        action="append",
        default=[],
        help="Validate a per-wave .ini, .json, or .jsonl fragment instead of the full suite.",
    )

    args = parser.parse_args(argv)

    if args.check_fragment:
        en_ini = args.repo / MANGO_EN_REL_PATH
        frag_results = {
            str(fp): validate_fragment(fp, en_ini_path=en_ini) for fp in args.check_fragment
        }
        overall_ok = all(r["ok"] for r in frag_results.values())
        report = {"ok": overall_ok, "fragments": frag_results}
        print(json.dumps(report, ensure_ascii=False, indent=2))
        print(f"SUMMARY: {'PASS' if overall_ok else 'FAIL'} ({len(frag_results)} fragment(s))")
        return 0 if overall_ok else 1

    report = run_qa(
        repo=args.repo,
        vise_asi_keys=args.vise_asi_keys,
        lar1_dir=args.lar1_dir,
        en_tsv=args.en_tsv,
        overrides_path=args.overrides,
        allow_legacy_missing=args.allow_legacy_missing,
    )
    print(json.dumps(report, ensure_ascii=False, indent=2))
    failed = [name for name, res in report["checks"].items() if not res["ok"]]
    summary_status = "PASS" if report["ok"] else f"FAIL ({', '.join(failed)})"
    print(f"SUMMARY: {summary_status}")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
