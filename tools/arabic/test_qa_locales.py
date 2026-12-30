#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Unit tests for tools/arabic/glossary.json and tools/arabic/qa_locales.py."""

from __future__ import annotations

import json
import re
import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import qa_locales as qa


def build_synthetic_lar1(
    entries: list[tuple[int, str]],
    *,
    magic: bytes = b"LAR1",
    version: int = 1,
    flags: int = 1,
    nul_terminate: bool = True,
) -> bytes:
    """Build a synthetic LAR1 binary blob from (hash, utf8_text) pairs."""
    blob = bytearray()
    index = bytearray()
    for h, text in entries:
        encoded = text.encode("utf-8")
        off = len(blob)
        blob.extend(encoded)
        if nul_terminate:
            blob.append(0)
        index.extend(struct.pack("<III", h, off, len(encoded)))
    header = struct.pack("<4sIII", magic, version, len(entries), flags)
    return bytes(header + index + blob)


class TestGlossaryAndRegex(unittest.TestCase):
    def test_glossary_structure_and_regexes(self) -> None:
        glossary_path = Path(__file__).resolve().parent / "glossary.json"
        raw = glossary_path.read_bytes()
        self.assertFalse(raw.startswith(b"\xef\xbb\xbf"), "glossary.json must not have UTF-8 BOM")
        data = json.loads(raw.decode("utf-8"))

        for section in (
            "meta",
            "characters",
            "locations",
            "organizations_and_brands",
            "gaming_terms",
            "do_not_translate_regex",
            "gender_rules",
        ):
            self.assertIn(section, data)

        self.assertEqual(data["meta"]["license"], "GPL-3.0-or-later")
        self.assertEqual(data["meta"]["register"], "MSA-Gaming")
        self.assertEqual(data["characters"]["Jason"], "جيسون")
        self.assertEqual(data["characters"]["Lucia"], "لوسيا")
        self.assertEqual(data["characters"]["Kordell"], "كورديل")
        self.assertEqual(data["locations"]["Vice City"], "فايس سيتي")
        self.assertEqual(data["locations"]["Leonida"], "ليونيدا")
        self.assertEqual(data["locations"]["Port Gellhorn"], "ميناء غيلهورن")
        self.assertEqual(data["organizations_and_brands"]["NOOSE"], "NOOSE")

        for pattern in data["do_not_translate_regex"]:
            compiled = re.compile(pattern)
            self.assertIsNotNone(compiled)

        # First regex in do_not_translate_regex must be the safe printf regex
        printf_rx = re.compile(data["do_not_translate_regex"][0])
        self.assertEqual(printf_rx.findall("100% is ready"), [])
        self.assertEqual(printf_rx.findall("+40% top speed"), [])
        self.assertEqual(
            printf_rx.findall("Addr %016llX size %zu ratio %% %+.1f %d %s"),
            ["%016llX", "%zu", "%%", "%+.1f", "%d", "%s"],
        )

    def test_safe_printf_specifier_extraction(self) -> None:
        self.assertEqual(qa.extract_printf_specifiers("100% is complete"), {})
        self.assertEqual(qa.extract_printf_specifiers("+40% top speed boost"), {})
        self.assertEqual(
            dict(qa.extract_printf_specifiers("Ptr %016llX len %zu rate 100%% diff %+.2f")),
            {"%016llX": 1, "%zu": 1, "%%": 1, "%+.2f": 1},
        )


class TestMangoIniValidation(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.en_path = self.dir / "en-US.ini"
        self.ar_path = self.dir / "ar-SA.ini"
        en_lines = [
            "# Test en-US.ini",
            "text.A=100% is ready",
            "text.B=+40% top speed for %s",
            "text.C=Ptr %016llX size %zu rate 50%% (%d)",
            "name.vehicle.COMET=Comet",
        ]
        self.en_path.write_bytes(("\r\n".join(en_lines) + "\r\n").encode("utf-8"))

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_valid_mango_ini(self) -> None:
        ar_lines = [
            "# Test ar-SA.ini",
            "text.A=جاهز بنسبة 100%",
            "text.B=سرعة قصوى +40% لـ %s",
            "text.C=المؤشر %016llX الحجم %zu النسبة 50%% (%d)",
            "name.vehicle.COMET=كوميت",
        ]
        self.ar_path.write_bytes(("\r\n".join(ar_lines) + "\r\n").encode("utf-8"))
        res = qa.validate_mango_ini(self.ar_path, self.en_path)
        self.assertTrue(res["ok"], res["errors"])
        self.assertEqual(res["metrics"]["ar_keys"], 4)
        self.assertTrue(res["metrics"]["order_exact"])

    def test_mango_ini_rejects_bom_lf_order_and_printf(self) -> None:
        # BOM + LF + swapped order + printf mismatch
        ar_lines = [
            "text.B=سرعة قصوى +40%",
            "text.A=جاهز",
            "text.C=%016llX %zu %% %d",
            "name.vehicle.COMET=كوميت",
        ]
        self.ar_path.write_bytes(b"\xef\xbb\xbf" + ("\n".join(ar_lines) + "\n").encode("utf-8"))
        res = qa.validate_mango_ini(self.ar_path, self.en_path)
        self.assertFalse(res["ok"])
        joined = " | ".join(res["errors"])
        self.assertIn("BOM", joined)
        self.assertIn("CRLF", joined)
        self.assertIn("printf", joined)
        self.assertIn("order", joined)

    def test_mango_ini_missing_key_strict_vs_legacy(self) -> None:
        ar_lines = [
            "text.A=جاهز بنسبة 100%",
            "text.B=سرعة قصوى +40% لـ %s",
        ]
        self.ar_path.write_bytes(("\r\n".join(ar_lines) + "\r\n").encode("utf-8"))
        self.assertFalse(qa.validate_mango_ini(self.ar_path, self.en_path, allow_legacy_missing=False)["ok"])
        self.assertTrue(qa.validate_mango_ini(self.ar_path, self.en_path, allow_legacy_missing=True)["ok"])


class TestViseJsonValidation(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.ar_path = self.dir / "ar.json"
        self.asi_path = self.dir / "vise_keys.json"
        asi_data = {
            "pinyin_alias_regex": r"^'\d{2}[A-Za-z0-9-]+ '[A-Za-z0-9]+$",
            "string_view_pairs": [
                {"en": "100% is active", "zh": "100%"},
                {"en": "Boost %+.1f%% (~g~READY~s~)", "zh": "加速"},
                {"en": "'07mengniu 'mn", "zh": "蒙牛"},
            ],
            "curated_inline_missing": [" (Default)"],
            "extra_in_ar_json": ["Extra %08X"],
        }
        self.asi_path.write_text(json.dumps(asi_data), encoding="utf-8")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_valid_vise_json(self) -> None:
        ar_data = {
            "_name": "العربية",
            "100% is active": "نشط بنسبة 100%",
            "Boost %+.1f%% (~g~READY~s~)": "تعزيز %+.1f%% (~g~جاهز~s~)",
            " (Default)": " (الافتراضي)",
            "Extra %08X": "إضافي %08X",
        }
        self.ar_path.write_text(json.dumps(ar_data, ensure_ascii=False, indent=2), encoding="utf-8", newline="\n")
        res = qa.validate_vise_json(self.ar_path, self.asi_path, expected_total_keys=5)
        self.assertTrue(res["ok"], res["errors"])

    def test_vise_json_catches_tag_printf_bom_and_missing(self) -> None:
        ar_data = {
            "_name": "Arabic",
            "100% is active": "نشط \ufffd",
            "Boost %+.1f%% (~g~READY~s~)": "تعزيز ~g~جاهز",
        }
        self.ar_path.write_bytes(b"\xef\xbb\xbf" + json.dumps(ar_data, ensure_ascii=False).encode("utf-8"))
        res = qa.validate_vise_json(self.ar_path, self.asi_path, expected_total_keys=5)
        self.assertFalse(res["ok"])
        joined = " | ".join(res["errors"])
        self.assertIn("BOM", joined)
        self.assertIn("_name", joined)
        self.assertIn("mojibake", joined)
        self.assertIn("printf", joined)
        self.assertIn("tag mismatches", joined)
        self.assertIn("curated_inline_missing", joined)


class TestLar1Validation(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.tsv_path = self.dir / "en-US.tsv"
        self.h1 = qa.joaat32("dlg_one")
        self.h2 = qa.joaat32("ui_only")
        self.h3 = qa.joaat32("spk_one")
        rows = [
            "id\tgroup\ttable\thash\tlabel\tcategory\ttext\tvariants",
            f"core/0/{self.h1:08x}\tcore\t0\t{self.h1:08x}\tdlg_one\tdialogue\t~sl:0:1.2~Hello ~g~Jason~s~!\t",
            f"core/0/{self.h2:08x}\tcore\t0\t{self.h2:08x}\tui_only\tui\tMenu Header\t",
            f"core/0/{self.h3:08x}\tcore\t0\t{self.h3:08x}\tspk_one\tspeaker_name\tJason\t",
        ]
        self.tsv_path.write_text("\n".join(rows) + "\n", encoding="utf-8")
        self.tsv_info = qa.load_en_tsv(self.tsv_path)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_valid_lar1_full_and_subs(self) -> None:
        # Shaped Presentation Forms B sample ("مرحبا" shaped -> "\ufe92\ufe98..." or ASCII/shaped)
        shaped_hello = "\ufe9f\ufef4\ufeb4\ufeee\ufee5"
        full_entries = sorted(
            [
                (self.h1, f"~sl:0:1.2~!~g~{shaped_hello}~s~"),
                (self.h2, "\ufee4\ufe9f\ufee3\ufeee\ufecb\ufe94"),
                (self.h3, shaped_hello),
            ],
            key=lambda x: x[0],
        )
        subs_entries = sorted(
            [
                (self.h1, f"~sl:0:1.2~!~g~{shaped_hello}~s~"),
                (self.h3, shaped_hello),
            ],
            key=lambda x: x[0],
        )
        full_path = self.dir / "ar_strings_packed.bin"
        subs_path = self.dir / "ar_subtitles_only.bin"
        full_path.write_bytes(build_synthetic_lar1(full_entries))
        subs_path.write_bytes(build_synthetic_lar1(subs_entries))

        res_full = qa.validate_lar1_pack(
            full_path, expected_role="full", tsv_info=self.tsv_info, expected_count=3
        )
        self.assertTrue(res_full["ok"], res_full["errors"])

        res_subs = qa.validate_lar1_pack(
            subs_path, expected_role="subs", tsv_info=self.tsv_info, expected_count=2
        )
        self.assertTrue(res_subs["ok"], res_subs["errors"])

    def test_lar1_rejects_unsorted_non_nul_unshaped_and_ui_leak(self) -> None:
        # 1. Unsorted hashes
        p_unsorted = self.dir / "unsorted.bin"
        p_unsorted.write_bytes(build_synthetic_lar1([(0x200, "abc"), (0x100, "def")]))
        self.assertIn("unsorted", " ".join(qa.validate_lar1_pack(p_unsorted)["errors"]))

        # 2. Missing NUL terminator
        p_nonnul = self.dir / "nonnul.bin"
        p_nonnul.write_bytes(build_synthetic_lar1([(0x100, "abc")], nul_terminate=False))
        res_nonnul = qa.validate_lar1_pack(p_nonnul)
        self.assertFalse(res_nonnul["ok"])

        # 3. Unshaped Arabic letter
        p_unshaped = self.dir / "unshaped.bin"
        p_unshaped.write_bytes(build_synthetic_lar1([(0x100, "جيسون")]))
        res_unshaped = qa.validate_lar1_pack(p_unshaped)
        self.assertFalse(res_unshaped["ok"])
        self.assertIn("unshaped", " ".join(res_unshaped["errors"]))

        # 4. UI leak in ar_subtitles_only.bin + non-~n~ tag mismatch
        subs_entries = sorted(
            [
                (self.h1, "\ufe9f\ufef4\ufeb4\ufeee\ufee5"),  # missing ~sl:0:1.2~, ~g~, ~s~
                (self.h2, "\ufee4\ufe9f\ufee3\ufeee\ufecb\ufe94"),  # UI leak!
            ],
            key=lambda x: x[0],
        )
        p_leak = self.dir / "ar_subtitles_only.bin"
        p_leak.write_bytes(build_synthetic_lar1(subs_entries))
        res_leak = qa.validate_lar1_pack(
            p_leak, expected_role="subs", tsv_info=self.tsv_info, expected_count=2
        )
        self.assertFalse(res_leak["ok"])
        joined = " | ".join(res_leak["errors"])
        self.assertIn("ui-colliding", joined)
        self.assertIn("non-~n~ tag mismatches", joined)

    def test_lar1_catches_printf_empty_control_and_colon_nospace(self) -> None:
        h_pf = qa.joaat32("fmt_one")
        tsv = self.dir / "en_fmt.tsv"
        tsv.write_text(
            "\n".join([
                "id\tgroup\ttable\thash\tlabel\tcategory\ttext\tvariants",
                f"core/0/{h_pf:08x}\tcore\t0\t{h_pf:08x}\tfmt_one\tdialogue\tSpeed %d mph\t",
                f"core/0/{self.h1:08x}\tcore\t0\t{self.h1:08x}\tdlg_one\tdialogue\tHello World\t",
                f"core/0/{self.h2:08x}\tcore\t0\t{self.h2:08x}\tui_only\tui\tMenu\t",
                f"core/0/{self.h3:08x}\tcore\t0\t{self.h3:08x}\tspk_one\tspeaker_name\tJason\t",
            ]) + "\n",
            encoding="utf-8",
        )
        tsv_info = qa.load_en_tsv(tsv)

        # Shaped Arabic-to-Arabic missing space after ':'
        colon_bad = "\ufe91\ufe8e\ufef7:\ufe97\ufea7"
        entries = sorted(
            [
                (h_pf, "Speed %s mph"),  # printf mismatch
                (self.h1, "   "),  # empty/whitespace-only
                (self.h2, "abc\x07def"),  # C0 control char
                (self.h3, colon_bad),  # missing space after ':'
            ],
            key=lambda x: x[0],
        )
        p_bad = self.dir / "bad_checks.bin"
        p_bad.write_bytes(build_synthetic_lar1(entries))
        res = qa.validate_lar1_pack(p_bad, expected_role="full", tsv_info=tsv_info, expected_count=4)
        self.assertFalse(res["ok"])
        joined = " | ".join(res["errors"])
        self.assertIn("printf mismatches", joined)
        self.assertIn("empty/whitespace-only", joined)
        self.assertIn("C0/DEL control", joined)
        self.assertIn("missing space after ':'", joined)

    def test_lar1_reports_long_line_warning_and_identical_en_ascii(self) -> None:
        h_long = qa.joaat32("long_line")
        tsv = self.dir / "en_long.tsv"
        tsv.write_text(
            "\n".join([
                "id\tgroup\ttable\thash\tlabel\tcategory\ttext\tvariants",
                f"core/0/{h_long:08x}\tcore\t0\t{h_long:08x}\tlong_line\tdialogue\tBrandName\t",
            ]) + "\n",
            encoding="utf-8",
        )
        tsv_info = qa.load_en_tsv(tsv)
        p_long = self.dir / "long.bin"
        p_long.write_bytes(build_synthetic_lar1([(h_long, "A" * 105)]))
        res = qa.validate_lar1_pack(p_long, tsv_info=tsv_info)
        self.assertTrue(res["ok"], res["errors"])
        self.assertEqual(res["metrics"]["long_lines_gt_100"], 1)
        self.assertTrue(any("100 visible" in w for w in res["warnings"]))

        p_same = self.dir / "same.bin"
        p_same.write_bytes(build_synthetic_lar1([(h_long, "BrandName")]))
        res_same = qa.validate_lar1_pack(p_same, tsv_info=tsv_info)
        self.assertTrue(res_same["ok"], res_same["errors"])
        self.assertEqual(res_same["metrics"]["identical_to_en_ascii"], 1)

    def test_challenger_regressions_blip_dups_crlf_ctrl_and_read_lar1(self) -> None:
        import build_lar1

        # Nested ~BLIP_~1~~ tag extraction
        self.assertEqual(qa.extract_tags("~BLIP_~1~~ go ~BLIP_~2~~"), qa.Counter(["~BLIP_~1~~", "~BLIP_~2~~"]))
        self.assertIn("%1$s", qa.extract_printf_specifiers("Item %1$s %I64d"))
        self.assertIn("%I64d", qa.extract_printf_specifiers("Item %1$s %I64d"))

        # validate_vise_json catches CRLF, duplicate keys, control chars, PF, colon_nospace, brace mismatch
        bad_vise = self.dir / "bad_vise.json"
        raw_bad = (
            '{\r\n'
            '"_name": "العربية",\r\n'
            '"Dup": "أ",\r\n'
            '"Dup": "ب",\r\n'
            '"Ctrl": "نص\\u0007",\r\n'
            '"PF": "ﺎﺒﺣﺮﻣ",\r\n'
            '"Colon": "نص:تجربة",\r\n'
            '"Brace {name}": "الاسم"\r\n'
            '}\r\n'
        )
        bad_vise.write_bytes(raw_bad.encode("utf-8"))
        res_v = qa.validate_vise_json(bad_vise, allow_legacy_missing=True)
        joined_v = " | ".join(res_v["errors"])
        for needle in ["LF line endings", "duplicate JSON keys", "control-char", "Presentation Forms", "missing space after ':'", "brace placeholder"]:
            self.assertIn(needle, joined_v, f"Missing {needle!r} in {joined_v!r}")

        # Case-variant duplicate override hex keys rejected in both qa_locales and build_lar1
        dup_ov = self.dir / "dup_ov.json"
        dup_ov.write_text('{"0x1DC1044D": "نص 1", "0x1dc1044d": "نص 2"}', encoding="utf-8")
        res_ov = qa.validate_overrides(dup_ov)
        self.assertFalse(res_ov["ok"])
        self.assertIn("duplicate", " ".join(res_ov["errors"]).lower())
        with self.assertRaises(ValueError):
            build_lar1.load_overrides([str(dup_ov)])

        # build_lar1.read_lar1 rejects count==0 and trailing bytes
        empty_lar1 = self.dir / "empty.bin"
        empty_lar1.write_bytes(struct.pack("<4sIII", b"LAR1", 1, 0, 1))
        with self.assertRaises(ValueError):
            build_lar1.read_lar1(str(empty_lar1))

        trailing_lar1 = self.dir / "trailing.bin"
        trailing_lar1.write_bytes(build_synthetic_lar1([(0x100, "abc")]) + b"\x00\x00")
        with self.assertRaises(ValueError):
            build_lar1.read_lar1(str(trailing_lar1))

    def test_lar1_catches_inverted_s_double_s_split_span_tetn_and_uighur(self) -> None:
        h_cam = 0x25BFB294
        h_sell = 0x10315B86
        h_obj = 0x7FBA8EB5
        h_lang = 0xB65A6CF1
        h_uigh = 0x00000042
        h_perk = 0xA753905C
        tsv = self.dir / "en_tags.tsv"
        tsv.write_text(
            "\n".join([
                "id\tgroup\ttable\thash\tlabel\tcategory\ttext\tvariants",
                f"core/0/{h_cam:08x}\tcore\t0\t{h_cam:08x}\tcam\tui\tCamera  ~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~~COLOR_GREY~ / ~s~~3~3~s~\t",
                f"core/0/{h_sell:08x}\tcore\t0\t{h_sell:08x}\tsell\tui\tSell ~1~~s~ Card for $~2~?\t",
                f"core/0/{h_obj:08x}\tcore\t0\t{h_obj:08x}\tobj\tui\tDrive to the ~o~gym~s~\t",
                f"core/0/{h_lang:08x}\tcore\t0\t{h_lang:08x}\tlang\tui\tEnglish\t",
                f"core/0/{h_uigh:08x}\tcore\t0\t{h_uigh:08x}\tuigh\tui\tUntil\t",
                f"core/0/{h_perk:08x}\tcore\t0\t{h_perk:08x}\tperk\tui\tBoost ~b~XP~b~~n~~1~% > ~2~%\t",
            ]) + "\n",
            encoding="utf-8",
        )
        tsv_info = qa.load_en_tsv(tsv)

        bad_entries = sorted(
            [
                (h_cam, "/ ~COLOR_GREY~~s~2~2~~COLOR_GREY~ / ~s~~s~1~1~ \ufe8d\ufeae\ufef4\ufee3\ufe8e\ufedb~n~~s~~3~3~s~"),
                (h_sell, "\ufeb9\ufecc\ufef4\ufe90 ~s~~1~ \ufe91\ufec4\ufe8e\ufed7\ufe94"),
                (h_obj, "\ufe94\ufedf\ufe8e\ufebb\ufe8d~o~ \ufe8d\ufee0\ufef0~n~\ufe8d\ufedf\ufeae\ufef4\ufe8e\ufebf\ufef4\ufe94~s~"),
                (h_lang, "(Tetn_5 :\ufe90\ufef4\ufeae\ufecc\ufe96) \ufe94\ufef4\ufe92\ufeae\ufecc\ufedf\ufe8d"),
                (h_uigh, "\ufea3\ufe98\ufbe8"),
                (h_perk, "~b~\ufea7\ufe92\ufeae\ufe93~b~~n~~1~% > ~2~%"),
            ],
            key=lambda x: x[0],
        )
        p_bad = self.dir / "bad_v083.bin"
        p_bad.write_bytes(build_synthetic_lar1(bad_entries))
        res_bad = qa.validate_lar1_pack(p_bad, expected_role="full", tsv_info=tsv_info, expected_count=6)
        self.assertFalse(res_bad["ok"])
        joined = " | ".join(res_bad["errors"])
        for needle in [
            "double_s_introduced",
            "inverted_style_closer",
            "split_singleline_color_span",
            "Tetn_5/Tetn5 watermark",
            "Uighur glyphs",
        ]:
            self.assertIn(needle, joined, f"Missing {needle!r} in {joined!r}")

        good_entries = sorted(
            [
                (h_cam, "~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~~COLOR_GREY~ / ~s~~3~3~s~ \ufe8d\ufeae\ufef4\ufee3\ufe8e\ufedb\ufedf\ufe8d"),
                (h_sell, "?\ufe24~2~ \ufe91\ufec4\ufe8e\ufed7\ufe94 ~1~~s~ \ufe90\ufef4\ufeca"),
                (h_obj, "~o~\ufe94\ufef4\ufebf\ufe8e\ufef4\ufeae\ufedf\ufe8d \ufe94\ufedf\ufe8e\ufebb\ufedf\ufe8d~s~ \ufe8d\ufee0\ufef0"),
                (h_lang, "\ufe94\ufef4\ufe92\ufeae\ufecc\ufedf\ufe8d"),
                (h_uigh, "\ufea3\ufe98\ufef0"),
                (h_perk, "~b~\ufea7\ufe92\ufeae\ufe93~b~~n~~1~% > ~2~%"),
            ],
            key=lambda x: x[0],
        )
        p_good = self.dir / "good_v083.bin"
        p_good.write_bytes(build_synthetic_lar1(good_entries))
        res_good = qa.validate_lar1_pack(p_good, expected_role="full", tsv_info=tsv_info, expected_count=6)
        self.assertTrue(res_good["ok"], res_good["errors"])



class TestOverridesValidation(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.h1 = qa.joaat32("ov_one")
        self.tsv = self.dir / "en.tsv"
        self.tsv.write_text(
            "\n".join([
                "id\tgroup\ttable\thash\tlabel\tcategory\ttext\tvariants",
                f"core/0/{self.h1:08x}\tcore\t0\t{self.h1:08x}\tov_one\tdialogue\t~t~Hi %d!\t",
            ]) + "\n",
            encoding="utf-8",
        )
        self.tsv_info = qa.load_en_tsv(self.tsv)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_valid_overrides(self) -> None:
        p = self.dir / "ov.json"
        p.write_text(
            json.dumps({f"0x{self.h1:08X}": "~t~مرحبا %d!"}, ensure_ascii=False),
            encoding="utf-8",
        )
        res = qa.validate_overrides(p, tsv_info=self.tsv_info)
        self.assertTrue(res["ok"], res["errors"])
        self.assertEqual(res["metrics"]["entries"], 1)

    def test_rejects_bad_keys_presentation_forms_and_parity(self) -> None:
        p = self.dir / "ov_bad.json"
        p.write_text(
            json.dumps(
                {
                    "not_hex": "مرحبا",
                    f"0x{self.h1:08X}": "\ufe91\ufe8e",  # PF + missing tag & printf
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        res = qa.validate_overrides(p, tsv_info=self.tsv_info)
        self.assertFalse(res["ok"])
        joined = " | ".join(res["errors"])
        self.assertIn("invalid hex keys", joined)
        self.assertIn("Presentation Forms", joined)
        self.assertIn("non-~n~ tag mismatches", joined)
        self.assertIn("printf mismatches", joined)


class TestFragmentValidation(unittest.TestCase):
    def test_check_fragment_json_and_jsonl(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            frag_json = d / "wave1.json"
            frag_json.write_text(
                json.dumps({"God Mode": "وضع الخلود", "Speed %+.1f": "السرعة %+.1f"}, ensure_ascii=False),
                encoding="utf-8",
            )
            self.assertTrue(qa.validate_fragment(frag_json)["ok"])

            frag_jsonl = d / "wave1.jsonl"
            frag_jsonl.write_text(
                json.dumps({"hash": "0x1", "en": "Hi ~g~Jason~s~", "ar": "مرحبا ~g~جيسون~s~"}, ensure_ascii=False)
                + "\n",
                encoding="utf-8",
            )
            self.assertTrue(qa.validate_fragment(frag_jsonl)["ok"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
