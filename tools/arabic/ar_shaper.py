# SPDX-License-Identifier: GPL-3.0-or-later
# Clean-room Arabic contextual shaper, visual-to-logical normalizer,
# GTA VI tag/bidi formatter, and logical word-wrapper (stdlib only).

from __future__ import annotations

import re
import unicodedata
from dataclasses import dataclass

# ---------------------------------------------------------------------------
# Unicode Character Classes & Presentation Forms Tables
# ---------------------------------------------------------------------------

# Combining marks that attach transparently to the preceding base letter.
_TRANSPARENT_MARKS: frozenset[int] = frozenset(
    list(range(0x0610, 0x061B))
    + list(range(0x064B, 0x0660))
    + [0x0670]
    + list(range(0x06D6, 0x06ED))
)

# Arabic letters (base block + extended letters) mapped to:
# (isolated, final, initial, medial) — None if a form does not exist.
# Right-joining only letters have initial=None, medial=None.
# Dual-joining letters have all 4 forms.
# Non-joining letters (hamza U+0621) have isolated only.
_FORMS: dict[str, tuple[str, str | None, str | None, str | None]] = {
    "\u0621": ("\ufe80", None, None, None),  # ء HAMZA
    "\u0622": ("\ufe81", "\ufe82", None, None),  # آ ALEF MADDA
    "\u0623": ("\ufe83", "\ufe84", None, None),  # أ ALEF HAMZA ABOVE
    "\u0624": ("\ufe85", "\ufe86", None, None),  # ؤ WAW HAMZA ABOVE
    "\u0625": ("\ufe87", "\ufe88", None, None),  # إ ALEF HAMZA BELOW
    "\u0626": ("\ufe89", "\ufe8a", "\ufe8b", "\ufe8c"),  # ئ YEH HAMZA ABOVE
    "\u0627": ("\ufe8d", "\ufe8e", None, None),  # ا ALEF
    "\u0628": ("\ufe8f", "\ufe90", "\ufe91", "\ufe92"),  # ب BEH
    "\u0629": ("\ufe93", "\ufe94", None, None),  # ة TEH MARBUTA
    "\u062a": ("\ufe95", "\ufe96", "\ufe97", "\ufe98"),  # ت TEH
    "\u062b": ("\ufe99", "\ufe9a", "\ufe9b", "\ufe9c"),  # ث THEH
    "\u062c": ("\ufe9d", "\ufe9e", "\ufe9f", "\ufea0"),  # ج JEEM
    "\u062d": ("\ufea1", "\ufea2", "\ufea3", "\ufea4"),  # ح HAH
    "\u062e": ("\ufea5", "\ufea6", "\ufea7", "\ufea8"),  # خ KHAH
    "\u062f": ("\ufea9", "\ufeaa", None, None),  # د DAL
    "\u0630": ("\ufeab", "\ufeac", None, None),  # ذ THAL
    "\u0631": ("\ufead", "\ufeae", None, None),  # ر REH
    "\u0632": ("\ufeaf", "\ufeb0", None, None),  # ز ZAIN
    "\u0633": ("\ufeb1", "\ufeb2", "\ufeb3", "\ufeb4"),  # س SEEN
    "\u0634": ("\ufeb5", "\ufeb6", "\ufeb7", "\ufeb8"),  # ش SHEEN
    "\u0635": ("\ufeb9", "\ufeba", "\ufebb", "\ufebc"),  # ص SAD
    "\u0636": ("\ufebd", "\ufebe", "\ufebf", "\ufec0"),  # ض DAD
    "\u0637": ("\ufec1", "\ufec2", "\ufec3", "\ufec4"),  # ط TAH
    "\u0638": ("\ufec5", "\ufec6", "\ufec7", "\ufec8"),  # ظ ZAH
    "\u0639": ("\ufec9", "\ufeca", "\ufecb", "\ufecc"),  # ع AIN
    "\u063a": ("\ufecd", "\ufece", "\ufecf", "\ufed0"),  # غ GHAIN
    "\u0640": ("\u0640", "\u0640", "\u0640", "\u0640"),  # ـ TATWEEL (dual-joining)
    "\u0641": ("\ufed1", "\ufed2", "\ufed3", "\ufed4"),  # ف FEH
    "\u0642": ("\ufed5", "\ufed6", "\ufed7", "\ufed8"),  # ق QAF
    "\u0643": ("\ufed9", "\ufeda", "\ufedb", "\ufedc"),  # ك KAF
    "\u0644": ("\ufedd", "\ufede", "\ufedf", "\ufee0"),  # ل LAM
    "\u0645": ("\ufee1", "\ufee2", "\ufee3", "\ufee4"),  # م MEEM
    "\u0646": ("\ufee5", "\ufee6", "\ufee7", "\ufee8"),  # ن NOON
    "\u0647": ("\ufee9", "\ufeea", "\ufeeb", "\ufeec"),  # ه HEH
    "\u0648": ("\ufeed", "\ufeee", None, None),  # و WAW
    "\u0649": ("\ufeef", "\ufef0", None, None),  # ى ALEF MAKSURA (right-joining only; avoid Uighur U+FBE8/U+FBE9)
    "\u064a": ("\ufef1", "\ufef2", "\ufef3", "\ufef4"),  # ي YEH
    # Extended Arabic letters observed or valid in MSA/loanwords
    "\u0671": ("\ufb50", "\ufb51", None, None),  # ٱ ALEF WASLA
    "\u067e": ("\ufb56", "\ufb57", "\ufb58", "\ufb59"),  # پ PEH
    "\u0686": ("\ufb7a", "\ufb7b", "\ufb7c", "\ufb7d"),  # چ TCHEH
    "\u0698": ("\ufb8a", "\ufb8b", None, None),  # ژ JEH
    "\u06a4": ("\ufb6a", "\ufb6b", "\ufb6c", "\ufb6d"),  # ڤ VEH
    "\u06a9": ("\ufb8e", "\ufb8f", "\ufb90", "\ufb91"),  # ک KEHEH
    "\u06af": ("\ufb92", "\ufb93", "\ufb94", "\ufb95"),  # گ GAF
    "\u06cc": ("\ufbfc", "\ufbfd", "\ufbfe", "\ufbff"),  # ی FARSI YEH
    "\u06d5": ("\u06d5", "\u06d5", None, None),  # ە AE (kept as-is if unshaped range excludes)
}

# Lam-Alef ligatures: alef char -> (isolated, final)
_LAM_ALEF_LIGATURES: dict[str, tuple[str, str]] = {
    "\u0622": ("\ufef5", "\ufef6"),  # لآ -> ﻵ / ﻶ
    "\u0623": ("\ufef7", "\ufef8"),  # لأ -> ﻷ / ﻸ
    "\u0625": ("\ufef9", "\ufefa"),  # لإ -> ﻹ / ﻺ
    "\u0627": ("\ufefb", "\ufefc"),  # لا -> ﻻ / ﻼ
}

# Precomputed Presentation Forms A/B -> logical standard Arabic lookup.
# Built strictly over Presentation Forms ranges so non-Arabic symbols (™, ², ½) stay untouched.
_PF_TO_LOGICAL: dict[str, str] = {}
for _cp in list(range(0xFB50, 0xFE00)) + list(range(0xFE70, 0xFEFD)):
    _ch = chr(_cp)
    _norm = unicodedata.normalize("NFKC", _ch)
    if _norm and _norm != _ch:
        _PF_TO_LOGICAL[_ch] = _norm
# Explicit Lam-Alef safety guarantees
_PF_TO_LOGICAL.update(
    {
        "\ufef5": "\u0644\u0622",
        "\ufef6": "\u0644\u0622",
        "\ufef7": "\u0644\u0623",
        "\ufef8": "\u0644\u0623",
        "\ufef9": "\u0644\u0625",
        "\ufefa": "\u0644\u0625",
        "\ufefb": "\u0644\u0627",
        "\ufefc": "\u0644\u0627",
    }
)

# Any character considered strong Arabic (logical or presentation form, excluding digits/punctuation)
def _is_arabic_letter_or_pf(ch: str) -> bool:
    o = ord(ch)
    return (
        (0x0621 <= o <= 0x063A)
        or (0x0641 <= o <= 0x064A)
        or (0x066E <= o <= 0x06D5)
        or (0xFB50 <= o <= 0xFDFF)
        or (0xFE70 <= o <= 0xFEFC)
    )


def _is_transparent(ch: str) -> bool:
    return ord(ch) in _TRANSPARENT_MARKS


def _can_join_right(ch: str) -> bool:
    forms = _FORMS.get(ch)
    return forms is not None and forms[1] is not None


def _can_join_left(ch: str) -> bool:
    forms = _FORMS.get(ch)
    return forms is not None and forms[2] is not None


def _is_rtl_strong(ch: str) -> bool:
    if _is_arabic_letter_or_pf(ch):
        return True
    o = ord(ch)
    return o in (0x060C, 0x061B, 0x061F, 0x0640)


# ---------------------------------------------------------------------------
# GTA VI Tag & Placeholder Tokenizer
# ---------------------------------------------------------------------------

# Matches:
# - contiguous dynamic color/slot indicator sequences (e.g. ~1~1~s~~COLOR_GREY~ / ~s~~2~2~s~)
# - nested ~BLIP_~1~~ tags
# - ~sl:...~ timing prefixes
# - ~...~ tags (excluding ~n~ when lines are already split)
# - printf specifiers (no space flag and no 't' modifier; supports positional & MSVC I64/I32/I)
# - {placeholder} tokens
_DYNAMIC_INDICATOR_SEQ_RE = (
    r"~[1-9]~[0-9A-Za-z]*~s~(?:~(?:COLOR|HC)_[A-Z0-9_]+~\s*/\s*~s~~[1-9]~[0-9A-Za-z]*~s~)+"
)
_SLOT_TAG_RE = re.compile(r"^~[1-9]~$")

_ATOMIC_TOKEN_RE = re.compile(
    _DYNAMIC_INDICATOR_SEQ_RE
    + r"|~BLIP_~[^~]+~~"
    + r"|~[^~]+~"
    + r"|%(?:[1-9]\d*\$)?[-+#0]*(?:\d+|\*)?(?:\.(?:\d+|\*))?(?:hh|h|ll|l|j|z|L|I64|I32|I)?[diuoxXfFeEgGcspn%]"
    + r"|\{[^}]+\}"
)

_SL_SPLIT_RE = re.compile(r"(~sl:[^~]*~)")

# Paired color/style openers & closers
_COLOR_OPENERS: frozenset[str] = frozenset(
    {
        "~r~",
        "~g~",
        "~b~",
        "~y~",
        "~o~",
        "~p~",
        "~q~",
        "~w~",
        "~c~",
        "~m~",
        "~f~",
        "~d~",
        "~e~",
        "~t~",
        "~u~",
        "~l~",
        "~h~",
        "~v~",
    }
)

_MIRROR_PAIRS: dict[str, str] = {
    "(": ")",
    ")": "(",
    "[": "]",
    "]": "[",
    "{": "}",
    "}": "{",
    "<": ">",
    ">": "<",
    "«": "»",
    "»": "«",
    "‹": "›",
    "›": "‹",
}


def _is_color_opener(tok: str) -> bool:
    if tok in _COLOR_OPENERS:
        return True
    if tok.startswith("~HC_") or tok.startswith("~COLOR_"):
        return True
    return False


def _is_style_closer(tok: str) -> bool:
    return tok in ("~s~", "~case_end~")


def _matching_closer(opener: str, tok: str) -> bool:
    if opener == "~case_lower~":
        return tok == "~case_end~"
    if tok == "~s~":
        return True
    # Rockstar frequently toggles ~b~...~b~, ~m~...~m~, ~r~...~r~
    if opener == tok and _is_color_opener(opener):
        return True
    return False


# ---------------------------------------------------------------------------
# 1. Contextual Arabic Shaper (Logical -> Presentation Forms)
# ---------------------------------------------------------------------------

def shape_arabic_logical(text: str) -> str:
    """Shape logical Arabic text into contextual Presentation Forms A/B.

    - Handles harakat/diacritics transparently so letters join across marks.
    - Applies the 4 Lam-Alef ligatures (لا, لأ, لإ, لآ) even if harakat
      appear between Lam and Alef.
    - Leaves GTA ~...~ tags, printf specifiers, {...}, Latin, digits, and
      punctuation untouched.
    """
    if not text:
        return text

    out: list[str] = []
    pos = 0
    for m in _ATOMIC_TOKEN_RE.finditer(text):
        if m.start() > pos:
            out.append(_shape_plain_segment(text[pos : m.start()]))
        out.append(m.group(0))
        pos = m.end()
    if pos < len(text):
        out.append(_shape_plain_segment(text[pos:]))
    return "".join(out)


def _shape_plain_segment(seg: str) -> str:
    # Collect base characters and transparent marks; check joining only across base chars.
    chars = list(seg)
    n = len(chars)
    # Map each index to its previous non-transparent char index and next non-transparent char index
    prev_base: list[int] = [-1] * n
    last = -1
    for i, ch in enumerate(chars):
        prev_base[i] = last
        if not _is_transparent(ch):
            last = i

    next_base: list[int] = [-1] * n
    nxt = -1
    for i in range(n - 1, -1, -1):
        next_base[i] = nxt
        if not _is_transparent(chars[i]):
            nxt = i

    result: list[str] = []
    i = 0
    while i < n:
        ch = chars[i]
        if _is_transparent(ch):
            result.append(ch)
            i += 1
            continue

        # Check Lam-Alef ligature: Lam followed (skipping transparent marks) by Alef variant
        if ch == "\u0644":
            nb = next_base[i]
            if nb != -1 and chars[nb] in _LAM_ALEF_LIGATURES:
                pb = prev_base[i]
                join_prev = pb != -1 and _can_join_left(chars[pb])
                iso_lig, fin_lig = _LAM_ALEF_LIGATURES[chars[nb]]
                result.append(fin_lig if join_prev else iso_lig)
                # Preserve any harakat between Lam and Alef right after the ligature
                for k in range(i + 1, nb):
                    result.append(chars[k])
                i = nb + 1
                continue

        forms = _FORMS.get(ch)
        if forms is None:
            result.append(ch)
            i += 1
            continue

        iso, fin, ini, med = forms
        pb = prev_base[i]
        nb = next_base[i]

        join_prev = (
            fin is not None
            and pb != -1
            and _can_join_left(chars[pb])
        )
        join_next = (
            ini is not None
            and nb != -1
            and _can_join_right(chars[nb])
        )

        if join_prev and join_next and med is not None:
            result.append(med)
        elif join_prev and fin is not None:
            result.append(fin)
        elif join_next and ini is not None:
            result.append(ini)
        else:
            result.append(iso)
        i += 1

    return "".join(result)


# ---------------------------------------------------------------------------
# 2. Grapheme & Inline Run Parser for Visual <-> Logical Conversion
# ---------------------------------------------------------------------------

def _split_clusters(text: str) -> list[str]:
    """Group each base character with its following transparent combining marks."""
    clusters: list[str] = []
    for ch in text:
        if clusters and (_is_transparent(ch) or unicodedata.combining(ch) != 0):
            clusters[-1] += ch
        else:
            clusters.append(ch)
    return clusters


def _is_ltr_word_char(ch: str) -> bool:
    o = ord(ch)
    if (0x0041 <= o <= 0x005A) or (0x0061 <= o <= 0x007A):
        return True
    if (0x00C0 <= o <= 0x024F) or (0x1E00 <= o <= 0x1EFF):
        return True
    if (0x0030 <= o <= 0x0039) or (0x0660 <= o <= 0x0669):
        return True
    return False


def _is_digit(ch: str) -> bool:
    o = ord(ch)
    return (0x0030 <= o <= 0x0039) or (0x0660 <= o <= 0x0669)


_PLAIN_LTR_TOKEN_RE = re.compile(
    r"[#@][A-Za-z0-9_\u00C0-\u024F\u0660-\u0669]+"
    r"|(?:[$€£+]|-(?=[A-Za-z0-9\u00C0-\u024F\u0660-\u0669]))[A-Za-z0-9\u00C0-\u024F\u0660-\u0669]+(?:[.,:/\-_'&+][A-Za-z0-9\u00C0-\u024F\u0660-\u0669]+)*[%°]?"
    r"|[A-Za-z0-9\u00C0-\u024F\u0660-\u0669]+(?:[.,:/\-_'&+][A-Za-z0-9\u00C0-\u024F\u0660-\u0669]+)*[%°](?![A-Za-z0-9])"
    r"|[A-Za-z0-9\u00C0-\u024F\u0660-\u0669]+(?:(?:[.,:/\-_'&+]+|\s+[-/&\u2013\u2014]?\s*(?![A-Za-z0-9.,:/\-_'&+]*[%°]))[A-Za-z0-9\u00C0-\u024F\u0660-\u0669]+)*"
)


@dataclass
class _Node:
    kind: str  # "rtl_text", "ltr", "tag", "space", "neutral", "span"
    text: str = ""
    opener: str = ""
    closer: str = ""
    children: list[_Node] | None = None


def _tokenize_plain_to_nodes(plain: str) -> list[_Node]:
    """Split plain text (without GTA/printf/brace tags) into rtl_text, ltr, space, neutral."""
    nodes: list[_Node] = []
    pos = 0
    for m in _PLAIN_LTR_TOKEN_RE.finditer(plain):
        # Verify prefix sign/currency isn't glued awkwardly: regex already checks following alnum
        if m.start() > pos:
            _append_rtl_or_neutral(nodes, plain[pos : m.start()])
        ltr_text = m.group(0)
        # Keep trailing % or ° only if preceded by a digit (e.g. 100%, 90°)
        if ltr_text.endswith(("%", "°")) and len(ltr_text) >= 2 and not _is_digit(ltr_text[-2]):
            nodes.append(_Node("ltr", text=ltr_text[:-1]))
            _append_rtl_or_neutral(nodes, ltr_text[-1])
        else:
            nodes.append(_Node("ltr", text=ltr_text))
        pos = m.end()
    if pos < len(plain):
        _append_rtl_or_neutral(nodes, plain[pos:])
    return nodes


def _append_rtl_or_neutral(nodes: list[_Node], s: str) -> None:
    if not s:
        return
    # Split whitespace runs so spaces stay clean boundaries
    parts = re.split(r"(\s+)", s)
    for part in parts:
        if not part:
            continue
        if part.isspace():
            nodes.append(_Node("space", text=part))
        else:
            nodes.append(_Node("rtl_text", text=part))


def _parse_inline_ast(line: str) -> list[_Node]:
    """Parse a single line (inside one ~sl:...~ segment) into an AST.

    Paired color/style spans (~r~...~s~, ~b~...~b~, ~case_lower~...~case_end~)
    on the same line become `_Node("span", opener=..., children=..., closer=...)`.
    """
    # First tokenize into raw flat items: ("tag", s) or ("plain", s)
    flat: list[tuple[str, str]] = []
    pos = 0
    for m in _ATOMIC_TOKEN_RE.finditer(line):
        if m.start() > pos:
            flat.append(("plain", line[pos : m.start()]))
        flat.append(("tag", m.group(0)))
        pos = m.end()
    if pos < len(line):
        flat.append(("plain", line[pos:]))

    # Match paired color/style tags via a stack
    stack: list[tuple[str, list[_Node]]] = [("", [])]
    for kind, val in flat:
        if kind == "plain":
            stack[-1][1].extend(_tokenize_plain_to_nodes(val))
            continue

        # Tag token
        if len(stack) > 1 and _matching_closer(stack[-1][0], val):
            opener, children = stack.pop()
            stack[-1][1].append(
                _Node("span", opener=opener, closer=val, children=children)
            )
        elif val == "~s~" and stack[-1][1]:
            # Unpaired ~s~ closing a dynamic slot ~1~..~9~ (e.g. ~1~~s~ in "Sell ~1~~s~ Card")
            cur_nodes = stack[-1][1]
            slot_idx = -1
            for k in range(len(cur_nodes) - 1, -1, -1):
                nd = cur_nodes[k]
                if nd.kind == "tag" and _SLOT_TAG_RE.match(nd.text):
                    slot_idx = k
                    break
                if nd.kind == "tag" and (_is_style_closer(nd.text) or _is_color_opener(nd.text)):
                    break
            if slot_idx != -1:
                slot_tok = cur_nodes[slot_idx].text
                inner = cur_nodes[slot_idx + 1 :]
                del cur_nodes[slot_idx:]
                cur_nodes.append(_Node("span", opener=slot_tok, closer=val, children=inner))
            else:
                cur_nodes.append(_Node("tag", text=val))
        elif _is_color_opener(val) or val == "~case_lower~":
            stack.append((val, []))
        else:
            stack[-1][1].append(_Node("tag", text=val))

    # Flush any unclosed openers left on stack (e.g. multi-line ~m~...~n~...~s~)
    while len(stack) > 1:
        opener, children = stack.pop()
        stack[-1][1].append(_Node("tag", text=opener))
        stack[-1][1].extend(children)

    return stack[0][1]


def _has_strong_rtl(nodes: list[_Node]) -> bool:
    for nd in nodes:
        if nd.kind == "rtl_text":
            if any(_is_rtl_strong(c) for c in nd.text):
                return True
        elif nd.kind == "span" and nd.children:
            if _has_strong_rtl(nd.children):
                return True
    return False


def _reverse_rtl_clusters(text: str, mirror: bool = True) -> str:
    clusters = _split_clusters(text)
    out: list[str] = []
    for cl in reversed(clusters):
        if mirror and len(cl) == 1 and cl in _MIRROR_PAIRS:
            out.append(_MIRROR_PAIRS[cl])
        else:
            out.append(cl)
    return "".join(out)


def _render_nodes_visual_rtl(nodes: list[_Node], base_rtl: bool) -> str:
    """Render parsed inline AST nodes into visual string order.

    When `base_rtl` is True, top-level nodes are ordered right-to-left (i.e.
    reversed in left-to-right output string), with `rtl_text` reversed by
    grapheme cluster (and brackets mirrored), `ltr` kept LTR, `tag` kept intact,
    and paired `span` emitted left-to-right as `opener + inner_visual + closer`.
    """
    if not base_rtl:
        parts: list[str] = []
        for nd in nodes:
            if nd.kind == "span" and nd.children is not None:
                inner_rtl = _has_strong_rtl(nd.children)
                parts.append(nd.opener + _render_nodes_visual_rtl(nd.children, inner_rtl) + nd.closer)
            else:
                parts.append(nd.text)
        return "".join(parts)

    # Check boundary unpaired color opener at index 0 or closer at index -1
    # so multi-line color spans (~m~...~n~...~s~) keep ~m~ at visual start and ~s~ at visual end.
    prefix = ""
    suffix = ""
    work = list(nodes)
    if work and work[0].kind == "tag" and (_is_color_opener(work[0].text) or _is_style_closer(work[0].text) or work[0].text == "~case_lower~"):
        prefix = work.pop(0).text
    if work and work[-1].kind == "tag" and _is_style_closer(work[-1].text):
        suffix = work.pop().text

    parts = []
    for nd in reversed(work):
        if nd.kind == "rtl_text":
            parts.append(_reverse_rtl_clusters(nd.text, mirror=True))
        elif nd.kind in ("ltr", "tag", "space"):
            parts.append(nd.text)
        elif nd.kind == "span" and nd.children is not None:
            inner_rtl = _has_strong_rtl(nd.children)
            parts.append(nd.opener + _render_nodes_visual_rtl(nd.children, inner_rtl) + nd.closer)
    return prefix + "".join(parts) + suffix


def _unshape_plain_chars(text: str) -> str:
    """Convert Presentation Forms A/B in `text` back to standard logical Arabic."""
    out: list[str] = []
    for ch in text:
        mapped = _PF_TO_LOGICAL.get(ch)
        if mapped is not None:
            out.append(mapped)
        else:
            out.append(ch)
    return "".join(out)


def _render_nodes_visual_to_logical(nodes: list[_Node], base_rtl: bool) -> str:
    """Convert visual-order AST nodes back into logical order and standard Arabic."""
    if not base_rtl:
        parts: list[str] = []
        for nd in nodes:
            if nd.kind == "span" and nd.children is not None:
                inner_rtl = _has_strong_rtl(nd.children)
                parts.append(
                    nd.opener + _render_nodes_visual_to_logical(nd.children, inner_rtl) + nd.closer
                )
            elif nd.kind == "rtl_text":
                parts.append(_unshape_plain_chars(nd.text))
            else:
                parts.append(nd.text)
        return "".join(parts)

    prefix = ""
    suffix = ""
    work = list(nodes)
    if work and work[0].kind == "tag" and (_is_color_opener(work[0].text) or _is_style_closer(work[0].text) or work[0].text == "~case_lower~"):
        prefix = work.pop(0).text
    if work and work[-1].kind == "tag" and _is_style_closer(work[-1].text):
        suffix = work.pop().text

    parts = []
    for nd in reversed(work):
        if nd.kind == "rtl_text":
            rev = _reverse_rtl_clusters(nd.text, mirror=True)
            parts.append(_unshape_plain_chars(rev))
        elif nd.kind in ("ltr", "tag", "space"):
            parts.append(nd.text)
        elif nd.kind == "span" and nd.children is not None:
            inner_rtl = _has_strong_rtl(nd.children)
            parts.append(
                nd.opener + _render_nodes_visual_to_logical(nd.children, inner_rtl) + nd.closer
            )
    return prefix + "".join(parts) + suffix


# ---------------------------------------------------------------------------
# 3. Public API: unshape_visual_to_logical, wrap_logical_arabic, format_lar1_entry
# ---------------------------------------------------------------------------

def unshape_visual_to_logical(text: str) -> str:
    """Normalize a Tetn5 flags=1 visual Presentation Forms string back to logical Arabic.

    - Preserves ~sl:...~ segment prefixes and segment order.
    - Preserves ~n~ top-to-bottom line order while reversing each visual RTL line
      back to logical order.
    - Preserves ~...~ tags, paired ~<color>~...~s~ tags, %... printf specifiers,
      {...} placeholders, and embedded LTR runs (Latin/numbers).
    - Converts Presentation Forms U+FB50..U+FDFF and U+FE70..U+FEFC (including
      Lam-Alef ligatures ﻵ/ﻷ/ﻹ/ﻻ) back to standard Unicode Arabic U+0621..U+064A.
    """
    if not text:
        return text

    segments = _SL_SPLIT_RE.split(text)
    out_parts: list[str] = []
    for part in segments:
        if not part:
            continue
        if _SL_SPLIT_RE.fullmatch(part):
            out_parts.append(part)
            continue
        lines = part.split("~n~")
        logical_lines: list[str] = []
        for line in lines:
            if not line:
                logical_lines.append("")
                continue
            nodes = _parse_inline_ast(line)
            base_rtl = _has_strong_rtl(nodes)
            logical_lines.append(_render_nodes_visual_to_logical(nodes, base_rtl))
        out_parts.append("~n~".join(logical_lines))
    return "".join(out_parts)


def _visible_token_len(token: str) -> int:
    """Estimate visible display width of a logical word/token (ignoring invisible ~...~ tags)."""
    stripped = _ATOMIC_TOKEN_RE.sub(
        lambda m: " " if m.group(0).startswith(("%", "{")) else "",
        token,
    )
    # Combining marks do not add horizontal advance width
    return sum(1 for ch in stripped if not _is_transparent(ch))


def _has_unclosed_opener(line: str) -> bool:
    """Return True if a single logical line opens a color/style span without closing it."""
    stack: list[str] = []
    for m in _ATOMIC_TOKEN_RE.finditer(line):
        tok = m.group(0)
        if tok.startswith("~") and re.match(_DYNAMIC_INDICATOR_SEQ_RE + r"$", tok):
            continue
        if stack and _matching_closer(stack[-1], tok):
            stack.pop()
        elif _is_color_opener(tok) or tok == "~case_lower~":
            stack.append(tok)
    return bool(stack)


def _split_wrap_tokens(line: str, max_width: int = 62) -> list[str]:
    """Split a logical line into space-delimited wrap units without breaking inside tags or paired color spans."""
    units: list[str] = []
    i = 0
    n = len(line)
    buf: list[str] = []

    while i < n:
        ch = line[i]
        # Atomic GTA/printf/brace/dynamic-indicator token (may contain internal spaces)
        m = _ATOMIC_TOKEN_RE.match(line, i)
        if m:
            tok = m.group(0)
            buf.append(tok)
            i = m.end()
            continue
        if ch.isspace():
            if buf:
                units.append("".join(buf))
                buf.clear()
            i += 1
            continue
        buf.append(ch)
        i += 1
    if buf:
        units.append("".join(buf))

    # Merge paired color/style spans (~r~...~s~, ~o~...~s~, ~b~...~b~) up to max_width
    # so short/medium objectives and labels never split an active color span across ~n~.
    merged: list[str] = []
    idx = 0
    while idx < len(units):
        u = units[idx]
        stack: list[str] = []
        for tm in _ATOMIC_TOKEN_RE.finditer(u):
            t = tm.group(0)
            if t.startswith("~") and re.match(_DYNAMIC_INDICATOR_SEQ_RE + r"$", t):
                continue
            if stack and _matching_closer(stack[-1], t):
                stack.pop()
            elif _is_color_opener(t) or t == "~case_lower~":
                stack.append(t)
        if stack:
            span_parts = [u]
            found_close = False
            vis = _visible_token_len(u)
            for j in range(idx + 1, min(len(units), idx + 16)):
                span_parts.append(units[j])
                vis += 1 + _visible_token_len(units[j])
                for tm in _ATOMIC_TOKEN_RE.finditer(units[j]):
                    t = tm.group(0)
                    if t.startswith("~") and re.match(_DYNAMIC_INDICATOR_SEQ_RE + r"$", t):
                        continue
                    if stack and _matching_closer(stack[-1], t):
                        stack.pop()
                    elif _is_color_opener(t) or t == "~case_lower~":
                        stack.append(t)
                if not stack:
                    found_close = vis <= max_width
                    if found_close:
                        merged.append(" ".join(span_parts))
                        idx = j + 1
                    break
            if found_close:
                continue
        merged.append(u)
        idx += 1

    return merged


def _is_semantic_line_break(prev_line: str, next_line: str) -> bool:
    """Return True when an existing single ~n~ break looks semantically intentional rather than a tight ~35-char wrap."""
    p = prev_line.strip()
    nx = next_line.strip()
    if not p or not nx:
        return True
    if nx.startswith(("•", "-", "*", "♪", "~m~", "~b~", "Image Text:", "نص الصورة:")):
        return True
    # If prev_line opened a color/style span and did not close it, merge so rewrap doesn't leave a split span.
    if _has_unclosed_opener(p):
        return False
    if p.endswith((":", "♪")):
        return True
    # Short lines ending a sentence/clause are usually intentional (lists/headers/poetry)
    if len(_ATOMIC_TOKEN_RE.sub("", p).strip()) < 22:
        return True
    return False


def wrap_logical_arabic(text: str, max_width: int = 62, *, rewrap: bool = True) -> str:
    """Word-wrap logical Arabic lines cleanly while preserving GTA tags and ~sl:...~ prefixes.

    - Processes each ~sl:...~ timed segment independently, keeping ~sl:...~ at the
      start of line 0 of that segment.
    - Preserves explicit paragraph breaks (~n~~n~) and semantic breaks (lists,
      headers, lyrics) while unwrapping tight ~35-char soft breaks when `rewrap=True`.
    - Never splits inside ~...~, %..., or {...} tokens.
    """
    if not text or max_width <= 0:
        return text

    segments = _SL_SPLIT_RE.split(text)
    out_parts: list[str] = []

    for part in segments:
        if not part:
            continue
        if _SL_SPLIT_RE.fullmatch(part):
            out_parts.append(part)
            continue

        # Preserve paragraph breaks (~n~~n~+ runs)
        para_parts = re.split(r"((?:~n~){2,})", part)
        wrapped_paras: list[str] = []
        for pp in para_parts:
            if not pp:
                continue
            if re.fullmatch(r"(?:~n~){2,}", pp):
                wrapped_paras.append(pp)
                continue

            raw_lines = pp.split("~n~")
            if rewrap and len(raw_lines) > 1:
                merged_lines: list[str] = [raw_lines[0].strip()]
                for nxt in raw_lines[1:]:
                    nxt_s = nxt.strip()
                    if _is_semantic_line_break(merged_lines[-1], nxt_s):
                        merged_lines.append(nxt_s)
                    else:
                        merged_lines[-1] = (merged_lines[-1] + " " + nxt_s).strip()
            else:
                merged_lines = [ln.strip() for ln in raw_lines]

            final_lines: list[str] = []
            for ln in merged_lines:
                if not ln:
                    final_lines.append("")
                    continue
                units = _split_wrap_tokens(ln, max_width=max_width)
                if not units:
                    final_lines.append("")
                    continue
                cur_units: list[str] = []
                cur_len = 0
                for u in units:
                    u_len = _visible_token_len(u)
                    if not cur_units:
                        cur_units.append(u)
                        cur_len = u_len
                    elif cur_len + 1 + u_len <= max_width:
                        cur_units.append(u)
                        cur_len += 1 + u_len
                    else:
                        final_lines.append(" ".join(cur_units))
                        cur_units = [u]
                        cur_len = u_len
                if cur_units:
                    final_lines.append(" ".join(cur_units))
            wrapped_paras.append("~n~".join(final_lines))

        out_parts.append("".join(wrapped_paras))

    return "".join(out_parts)


def format_lar1_entry(logical_text: str, max_width: int | None = None) -> str:
    """Wrap (if `max_width` is set), shape Arabic into Presentation Forms, and apply visual RTL ordering.

    - Masks ~sl:...~, ~...~, %..., {...}.
    - Preserves paired ~<color>~...~s~ tags in left-to-right scan order.
    - Shapes Arabic letters (including across harakat and 4 Lam-Alef ligatures).
    - Keeps ~n~ lines top-to-bottom for detour_subtitle_format while reversing
      each RTL line into visual order and keeping embedded LTR runs readable.
    """
    if not logical_text:
        return logical_text

    text = wrap_logical_arabic(logical_text, max_width) if max_width is not None else logical_text
    segments = _SL_SPLIT_RE.split(text)
    out_parts: list[str] = []

    for part in segments:
        if not part:
            continue
        if _SL_SPLIT_RE.fullmatch(part):
            out_parts.append(part)
            continue

        lines = part.split("~n~")
        visual_lines: list[str] = []
        for line in lines:
            if not line:
                visual_lines.append("")
                continue
            shaped_line = shape_arabic_logical(line)
            nodes = _parse_inline_ast(shaped_line)
            base_rtl = _has_strong_rtl(nodes)
            visual_lines.append(_render_nodes_visual_rtl(nodes, base_rtl))
        out_parts.append("~n~".join(visual_lines))

    return "".join(out_parts)
