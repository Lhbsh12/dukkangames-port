# SPDX-License-Identifier: GPL-3.0-or-later
# Unit tests for tools/arabic/ar_shaper.py

from __future__ import annotations

import os
import re
import struct
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from ar_shaper import (
    format_lar1_entry,
    shape_arabic_logical,
    unshape_visual_to_logical,
    wrap_logical_arabic,
)

# Exact unshaped Arabic letter check matching qa_locales.py spec
# Excludes punctuation (\u060c, \u061b, \u061f, \u0640) and harakat (\u064b-\u065f)
UNSHAPED_AR_RE = re.compile(r"[\u0621-\u063a\u0641-\u064a\u0671-\u06d3]")

DEFAULT_LAR1_PATH = r"G:\GTA 6\DukkanGames Port\mods\arabic_data\ar_strings_packed.bin"


class TestArabicShaper(unittest.TestCase):
    def test_contextual_forms_isolated_initial_medial_final(self) -> None:
        # س (dual): isolated ﺱ, initial ﺳ, medial ﺴ, final ﺲ
        self.assertEqual(shape_arabic_logical("س"), "\ufeb1")
        self.assertEqual(shape_arabic_logical("سس"), "\ufeb3\ufeb2")
        self.assertEqual(shape_arabic_logical("سسس"), "\ufeb3\ufeb4\ufeb2")
        # Non-left-joining letters (د, ر, و, ا) break joining to next letter
        # درس -> د (iso ﺩ \ufea9) ر (iso ﺭ \ufead) س (iso ﺱ \ufeb1)
        self.assertEqual(shape_arabic_logical("درس"), "\ufea9\ufead\ufeb1")
        # كتب -> ك (init ﻛ) ت (med ﺘ) ب (fin ﺐ)
        self.assertEqual(shape_arabic_logical("كتب"), "\ufedb\ufe98\ufe90")
        # محمد -> م (init ﻣ) ح (med ﺤ) م (med ﻤ) د (fin ﺪ)
        self.assertEqual(shape_arabic_logical("محمد"), "\ufee3\ufea4\ufee4\ufeaa")
        self.assertFalse(UNSHAPED_AR_RE.search(shape_arabic_logical("محمد كتب درس سسس")))

    def test_lam_alef_ligatures(self) -> None:
        # Isolated forms: لا -> ﻻ, لأ -> ﻷ, لإ -> ﻹ, لآ -> ﻵ
        self.assertEqual(shape_arabic_logical("لا"), "\ufefb")
        self.assertEqual(shape_arabic_logical("لأ"), "\ufef7")
        self.assertEqual(shape_arabic_logical("لإ"), "\ufef9")
        self.assertEqual(shape_arabic_logical("لآ"), "\ufef5")
        # Final (connected to preceding dual-joining letter ب):
        # بلا -> ﺑ + ﻼ, بلأ -> ﺑ + ﻸ, بلإ -> ﺑ + ﻺ, بلآ -> ﺑ + ﻶ
        self.assertEqual(shape_arabic_logical("بلا"), "\ufe91\ufefc")
        self.assertEqual(shape_arabic_logical("بلأ"), "\ufe91\ufef8")
        self.assertEqual(shape_arabic_logical("بلإ"), "\ufe91\ufefa")
        self.assertEqual(shape_arabic_logical("بلآ"), "\ufe91\ufef6")
        self.assertFalse(UNSHAPED_AR_RE.search(shape_arabic_logical("لا لأ لإ لآ بلا بلأ بلإ بلآ")))

    def test_harakat_transparency_and_visual_clusters(self) -> None:
        # Harakat must NOT break contextual joining or Lam-Alef ligatures
        shaped = shape_arabic_logical("مَرْحَبًا")
        self.assertEqual(shaped, "\ufee3\u064e\ufeae\u0652\ufea3\u064e\ufe92\u064b\ufe8e")
        self.assertFalse(UNSHAPED_AR_RE.search(shaped))

        # Lam + fatha + Alef -> Lam-Alef ligature + fatha
        la_haraka = shape_arabic_logical("لَا")
        self.assertEqual(la_haraka, "\ufefb\u064e")
        self.assertFalse(UNSHAPED_AR_RE.search(la_haraka))

        # Visual formatting + unshape round-trip must keep diacritics on their exact base letter
        vis = format_lar1_entry("مَرْحَبًا بِكُمْ")
        self.assertFalse(UNSHAPED_AR_RE.search(vis))
        # Each diacritic stays right after its Presentation Form base letter
        self.assertIn("\ufee3\u064e", vis)  # مَ
        self.assertIn("\ufe92\u064b", vis)  # بً
        self.assertEqual(unshape_visual_to_logical(vis), "مَرْحَبًا بِكُمْ")

    def test_masking_tags_printf_braces_and_ltr(self) -> None:
        samples = [
            "~sl:1200~مرحبا بكم في Vice City 2026!",
            "اضغط ~INPUT_CONTEXT~ للتفاعل مع ~r~الهدف~s~",
            "نسبة الإنجاز: 100% في GTA VI (%s)",
            "تعزيز (~f~~1~x~s~ لمدة ~f~~2~s~s~) {0} %.1f",
            "شتت الشرطة ~BLIP_~1~~ الآن",
            "#جدران_Stockyard #CleonPeterson @boomazoom #Boomazoom",
            "رطوبة 56% -MH",
        ]
        for s in samples:
            vis = format_lar1_entry(s)
            self.assertFalse(UNSHAPED_AR_RE.search(vis), f"Unshaped Arabic left in: {vis!r}")
            # Ensure critical tokens stayed intact and un-reversed
            for tok in re.findall(r"~BLIP_~[^~]+~~|~[^~]+~|%\.?\d*[sf]|\{\d+\}|Vice City 2026|GTA VI|100%", s):
                self.assertIn(tok, vis, f"Token {tok!r} corrupted in {vis!r}")
            # Round-trip back to logical
            rt = unshape_visual_to_logical(vis)
            self.assertEqual(rt, s)

        # Verify LTR colored spans (~f~~1~x~s~, ~f~~2~s~s~) keep LTR internal order
        boost = format_lar1_entry("تعزيز (~f~~1~x~s~ لمدة ~f~~2~s~s~)")
        self.assertIn("~f~~1~x~s~", boost)
        self.assertIn("~f~~2~s~s~", boost)
        self.assertEqual(unshape_visual_to_logical(boost), "تعزيز (~f~~1~x~s~ لمدة ~f~~2~s~s~)")

    def test_paired_color_tags_left_to_right_order(self) -> None:
        logical = "اضغط ~r~هذا الزر~s~ للبدء"
        vis = format_lar1_entry(logical)
        # Opener ~r~ MUST precede ~s~ in left-to-right visual string
        idx_open = vis.index("~r~")
        idx_close = vis.index("~s~")
        self.assertLess(idx_open, idx_close)
        # The Arabic text inside ~r~...~s~ must be the shaped visual form of "هذا الزر"
        inner = vis[idx_open + 3 : idx_close]
        self.assertEqual(unshape_visual_to_logical(inner), "هذا الزر")
        self.assertEqual(unshape_visual_to_logical(vis), logical)

    def test_sl_prefix_and_top_to_bottom_lines(self) -> None:
        logical = "~sl:0:1.5~السطر الأول هنا~n~السطر الثاني هناك~sl:0.2~السطر الثالث"
        vis = format_lar1_entry(logical)
        self.assertTrue(vis.startswith("~sl:0:1.5~"))
        self.assertIn("~sl:0.2~", vis)
        # Segment 1 lines stay top-to-bottom
        seg1 = vis[len("~sl:0:1.5~") : vis.index("~sl:0.2~")]
        l0, l1 = seg1.split("~n~")
        self.assertEqual(unshape_visual_to_logical(l0), "السطر الأول هنا")
        self.assertEqual(unshape_visual_to_logical(l1), "السطر الثاني هناك")
        seg2 = vis[vis.index("~sl:0.2~") + len("~sl:0.2~") :]
        self.assertEqual(unshape_visual_to_logical(seg2), "السطر الثالث")
        self.assertEqual(unshape_visual_to_logical(vis), logical)

    def test_wrap_logical_arabic(self) -> None:
        # Tight ~35-char breaks should unwrap and rewrap cleanly to ~62 chars
        tight = (
            "~sl:0:2.5~تعلمت ذلك في موعد غرامي~n~قديم في مدينة فايس سيتي"
            "~n~ذات ليلة صيفية دافئة"
        )
        wrapped_62 = wrap_logical_arabic(tight, max_width=62)
        self.assertTrue(wrapped_62.startswith("~sl:0:2.5~"))
        lines_62 = wrapped_62[len("~sl:0:2.5~") :].split("~n~")
        self.assertLessEqual(len(lines_62), 2)
        for ln in lines_62:
            self.assertLessEqual(len(ln), 62)

        # Tags like ~INPUT_JUMP~ and %s must never be split across ~n~
        tagged = "اضغط على ~INPUT_OPEN_WHEEL_MENU~ لعرض نسبة %s في ~r~القائمة الرئيسية~s~ الآن"
        wrapped_30 = wrap_logical_arabic(tagged, max_width=30)
        self.assertIn("~INPUT_OPEN_WHEEL_MENU~", wrapped_30)
        self.assertIn("%s", wrapped_30)
        self.assertIn("~r~القائمة الرئيسية~s~", wrapped_30)
        # Paragraph breaks ~n~~n~ preserved
        para = "الفقرة الأولى القصيرة~n~~n~الفقرة الثانية القصيرة"
        self.assertEqual(wrap_logical_arabic(para, max_width=62), para)

    def test_alef_maksura_never_emits_uighur_forms(self) -> None:
        vis = format_lar1_entry("حتى على ىب إلى")
        self.assertNotIn("\ufbe8", vis)
        self.assertNotIn("\ufbe9", vis)

    def test_dynamic_color_indicators_and_slot_spans(self) -> None:
        cases = [
            "الكاميرا ~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~~COLOR_GREY~ / ~s~~3~3~s~",
            "الكاميرا ~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~",
            "الكاميرا ~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~~COLOR_GREY~ / ~s~~3~3~s~~COLOR_GREY~ / ~s~~4~4~s~",
            "السرعة ~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~~COLOR_GREY~ / ~s~~3~3~s~",
        ]
        for s in cases:
            vis = format_lar1_entry(s, max_width=44)
            self.assertNotIn("~n~", vis)
            self.assertNotIn("~s~~s~", vis)
            seq = s.split(" ", 1)[1]
            self.assertIn(seq, vis)
            self.assertEqual(unshape_visual_to_logical(vis), s)

        # Standalone ~1~~s~ slot span must stay ~1~~s~ and not reverse to ~s~~1~
        sell = "بيع بطاقة ~1~~s~ مقابل ~2~$؟"
        vis_sell = format_lar1_entry(sell)
        self.assertIn("~1~~s~", vis_sell)
        self.assertNotIn("~s~~1~", vis_sell)
        self.assertEqual(unshape_visual_to_logical(vis_sell), sell)

        # Split single-line objective ~o~...~s~ must merge and stay unsplit
        obj_split = "القيادة إلى ~o~الصالة~n~الرياضية~s~"
        wrapped_obj = wrap_logical_arabic(obj_split, max_width=44, rewrap=True)
        self.assertNotIn("~n~", wrapped_obj)
        self.assertIn("~o~الصالة الرياضية~s~", wrapped_obj)
        vis_obj = format_lar1_entry(wrapped_obj)
        self.assertLess(vis_obj.index("~o~"), vis_obj.index("~s~"))

        # Longer objective with ~o~...~s~ should keep ~o~...~s~ together on one line
        ckpt = "مر عبر ~o~نقطة تفتيش~s~ لمحاولة أخرى"
        vis_ckpt = format_lar1_entry(ckpt, max_width=44)
        self.assertLess(vis_ckpt.index("~o~"), vis_ckpt.index("~s~"))
        self.assertEqual(unshape_visual_to_logical(vis_ckpt), ckpt)

        # Multi-line perk card should keep explicit ~n~ when rewrap=False
        perk = "زيادة دائمة في ~b~نقاط الخبرة~b~ من القتل~n~~1~% > ~2~%"
        wrapped_perk = wrap_logical_arabic(perk, max_width=44, rewrap=False)
        self.assertEqual(wrapped_perk.count("~n~"), 1)
        self.assertIn("~n~~1~% > ~2~%", wrapped_perk)

        # Positional and MSVC printf specifiers preserved
        pf = "عنصر %1$s بحجم %I64d"
        vis_pf = format_lar1_entry(pf)
        self.assertIn("%1$s", vis_pf)
        self.assertIn("%I64d", vis_pf)
        self.assertEqual(unshape_visual_to_logical(vis_pf), pf)

        # Unpaired leading ~s~ before paired color span must stay at visual start (no ~s~~s~)
        lead_s = "~s~~o~رفاقك~s~"
        vis_lead_s = format_lar1_entry(lead_s)
        self.assertTrue(vis_lead_s.startswith("~s~~o~"), f"Unexpected prefix in {vis_lead_s!r}")
        self.assertNotIn("~s~~s~", vis_lead_s)
        self.assertEqual(unshape_visual_to_logical(vis_lead_s), lead_s)


    @unittest.skipUnless(os.path.isfile(DEFAULT_LAR1_PATH), "Local LAR1 pack not present")
    def test_roundtrip_real_lar1_samples(self) -> None:
        with open(DEFAULT_LAR1_PATH, "rb") as f:
            data = f.read()
        magic, ver, count, flags = struct.unpack_from("<4sIII", data, 0)
        self.assertEqual(magic, b"LAR1")
        self.assertEqual(ver, 1)
        self.assertEqual(flags, 1)
        blob_start = 16 + count * 12

        # Sample across the whole file deterministically (every 500th entry -> ~1,137 real entries)
        # plus known tricky hashes (0x00019a54, 0x000798b0, 0x0013cece, 0x0098a935, 0x046db7ba)
        target_hashes = {0x00019A54, 0x000798B0, 0x0013CECE, 0x0098A935, 0x046DB7BA}
        sampled: list[tuple[int, str]] = []
        for i in range(count):
            h, off, ln = struct.unpack_from("<III", data, 16 + i * 12)
            if i % 500 == 0 or h in target_hashes:
                s = data[blob_start + off : blob_start + off + ln].decode("utf-8")
                sampled.append((h, s))

        self.assertGreater(len(sampled), 1000)
        for h, orig_vis in sampled:
            logical = unshape_visual_to_logical(orig_vis)
            self.assertNotIn("\ufffd", logical, f"Replacement char in 0x{h:08x}")
            # Re-wrap and re-format
            reshaped = format_lar1_entry(logical, max_width=62)
            self.assertNotIn("\ufffd", reshaped, f"Replacement char after format in 0x{h:08x}")
            self.assertFalse(
                UNSHAPED_AR_RE.search(reshaped),
                f"Unshaped Arabic remained in 0x{h:08x}: {reshaped!r}",
            )
            # Re-unshape must recover exact logical wrapped text
            logical_wrapped = wrap_logical_arabic(logical, max_width=62)
            rt_logical = unshape_visual_to_logical(reshaped)
            self.assertEqual(
                rt_logical,
                logical_wrapped,
                f"Round-trip mismatch on 0x{h:08x}:\n  expected: {logical_wrapped!r}\n  got:      {rt_logical!r}",
            )


if __name__ == "__main__":
    unittest.main(verbosity=2)
