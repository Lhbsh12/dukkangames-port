#![allow(clippy::needless_range_loop)]

//! Zero-allocation stack Arabic contextual shaper and visual RTL BiDi reorderer.

pub const MAX_CHARS: usize = 384;

#[derive(Clone, Copy, Debug)]
pub struct ShapedRun {
    buf: [char; MAX_CHARS],
    len: usize,
}

impl ShapedRun {
    pub const fn empty() -> Self {
        Self {
            buf: ['\0'; MAX_CHARS],
            len: 0,
        }
    }

    pub fn as_slice(&self) -> &[char] {
        &self.buf[..self.len]
    }

    pub fn iter(&self) -> std::slice::Iter<'_, char> {
        self.as_slice().iter()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn push(&mut self, c: char) {
        if self.len < MAX_CHARS {
            self.buf[self.len] = c;
            self.len += 1;
        }
    }
}

/// Fast UTF-8 byte gate: skips shaping/BiDi completely on pure ASCII and
/// Latin-1 strings (whose UTF-8 leading bytes stay `< 0xD8`).
#[inline]
pub fn needs_shaping(s: &str) -> bool {
    s.bytes().any(|b| b >= 0xD8)
}

#[inline]
pub fn is_tashkeel(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}')
}

#[inline]
fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

#[inline]
pub fn is_rtl_char(c: char) -> bool {
    matches!(
        c,
        '\u{0600}'..='\u{065F}'
            | '\u{066E}'..='\u{06D5}'
            | '\u{0750}'..='\u{077F}'
            | '\u{08A0}'..='\u{08FF}'
            | '\u{FB50}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFC}'
    )
}

/// Returns `(isolated, final, initial, medial)` Arabic Presentation Forms-B codepoints.
#[inline]
fn letter_forms(c: char) -> Option<(char, Option<char>, Option<char>, Option<char>)> {
    Some(match c {
        '\u{0621}' => ('\u{FE80}', None, None, None),
        '\u{0622}' => ('\u{FE81}', Some('\u{FE82}'), None, None),
        '\u{0623}' => ('\u{FE83}', Some('\u{FE84}'), None, None),
        '\u{0624}' => ('\u{FE85}', Some('\u{FE86}'), None, None),
        '\u{0625}' => ('\u{FE87}', Some('\u{FE88}'), None, None),
        '\u{0626}' => ('\u{FE89}', Some('\u{FE8A}'), Some('\u{FE8B}'), Some('\u{FE8C}')),
        '\u{0627}' => ('\u{FE8D}', Some('\u{FE8E}'), None, None),
        '\u{0628}' => ('\u{FE8F}', Some('\u{FE90}'), Some('\u{FE91}'), Some('\u{FE92}')),
        '\u{0629}' => ('\u{FE93}', Some('\u{FE94}'), None, None),
        '\u{062A}' => ('\u{FE95}', Some('\u{FE96}'), Some('\u{FE97}'), Some('\u{FE98}')),
        '\u{062B}' => ('\u{FE99}', Some('\u{FE9A}'), Some('\u{FE9B}'), Some('\u{FE9C}')),
        '\u{062C}' => ('\u{FE9D}', Some('\u{FE9E}'), Some('\u{FE9F}'), Some('\u{FEA0}')),
        '\u{062D}' => ('\u{FEA1}', Some('\u{FEA2}'), Some('\u{FEA3}'), Some('\u{FEA4}')),
        '\u{062E}' => ('\u{FEA5}', Some('\u{FEA6}'), Some('\u{FEA7}'), Some('\u{FEA8}')),
        '\u{062F}' => ('\u{FEA9}', Some('\u{FEAA}'), None, None),
        '\u{0630}' => ('\u{FEAB}', Some('\u{FEAC}'), None, None),
        '\u{0631}' => ('\u{FEAD}', Some('\u{FEAE}'), None, None),
        '\u{0632}' => ('\u{FEAF}', Some('\u{FEB0}'), None, None),
        '\u{0633}' => ('\u{FEB1}', Some('\u{FEB2}'), Some('\u{FEB3}'), Some('\u{FEB4}')),
        '\u{0634}' => ('\u{FEB5}', Some('\u{FEB6}'), Some('\u{FEB7}'), Some('\u{FEB8}')),
        '\u{0635}' => ('\u{FEB9}', Some('\u{FEBA}'), Some('\u{FEBB}'), Some('\u{FEBC}')),
        '\u{0636}' => ('\u{FEBD}', Some('\u{FEBE}'), Some('\u{FEBF}'), Some('\u{FEC0}')),
        '\u{0637}' => ('\u{FEC1}', Some('\u{FEC2}'), Some('\u{FEC3}'), Some('\u{FEC4}')),
        '\u{0638}' => ('\u{FEC5}', Some('\u{FEC6}'), Some('\u{FEC7}'), Some('\u{FEC8}')),
        '\u{0639}' => ('\u{FEC9}', Some('\u{FECA}'), Some('\u{FECB}'), Some('\u{FECC}')),
        '\u{063A}' => ('\u{FECD}', Some('\u{FECE}'), Some('\u{FECF}'), Some('\u{FED0}')),
        '\u{0640}' => ('\u{0640}', Some('\u{0640}'), Some('\u{0640}'), Some('\u{0640}')),
        '\u{0641}' => ('\u{FED1}', Some('\u{FED2}'), Some('\u{FED3}'), Some('\u{FED4}')),
        '\u{0642}' => ('\u{FED5}', Some('\u{FED6}'), Some('\u{FED7}'), Some('\u{FED8}')),
        '\u{0643}' => ('\u{FED9}', Some('\u{FEDA}'), Some('\u{FEDB}'), Some('\u{FEDC}')),
        '\u{0644}' => ('\u{FEDD}', Some('\u{FEDE}'), Some('\u{FEDF}'), Some('\u{FEE0}')),
        '\u{0645}' => ('\u{FEE1}', Some('\u{FEE2}'), Some('\u{FEE3}'), Some('\u{FEE4}')),
        '\u{0646}' => ('\u{FEE5}', Some('\u{FEE6}'), Some('\u{FEE7}'), Some('\u{FEE8}')),
        '\u{0647}' => ('\u{FEE9}', Some('\u{FEEA}'), Some('\u{FEEB}'), Some('\u{FEEC}')),
        '\u{0648}' => ('\u{FEED}', Some('\u{FEEE}'), None, None),
        '\u{0649}' => ('\u{FEEF}', Some('\u{FEF0}'), None, None),
        '\u{064A}' => ('\u{FEF1}', Some('\u{FEF2}'), Some('\u{FEF3}'), Some('\u{FEF4}')),
        _ => return None,
    })
}

#[inline]
fn lam_alef_ligature(alef: char, joins_right: bool) -> Option<char> {
    Some(match (alef, joins_right) {
        ('\u{0622}', false) => '\u{FEF5}',
        ('\u{0622}', true) => '\u{FEF6}',
        ('\u{0623}', false) => '\u{FEF7}',
        ('\u{0623}', true) => '\u{FEF8}',
        ('\u{0625}', false) => '\u{FEF9}',
        ('\u{0625}', true) => '\u{FEFA}',
        ('\u{0627}', false) => '\u{FEFB}',
        ('\u{0627}', true) => '\u{FEFC}',
        _ => return None,
    })
}

#[inline]
fn joins_left(c: char) -> bool {
    letter_forms(c).is_some_and(|(_, _, initial, _)| initial.is_some())
}

#[inline]
fn joins_right(c: char) -> bool {
    letter_forms(c).is_some_and(|(_, final_, _, _)| final_.is_some())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cls {
    R,
    L,
    En,
    N,
}

#[inline]
fn char_class(c: char) -> Cls {
    if is_rtl_char(c) {
        Cls::R
    } else if c.is_ascii_digit() || ('\u{0660}'..='\u{0669}').contains(&c) {
        Cls::En
    } else if matches!(c, 'A'..='Z' | 'a'..='z' | '_')
        || (c.is_alphabetic() && !is_rtl_char(c))
    {
        Cls::L
    } else {
        Cls::N
    }
}

#[inline]
fn mirror_bidi_char(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        _ => c,
    }
}

#[inline]
fn is_bridging_neutral(c: char) -> bool {
    !matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>')
}

/// Shapes Arabic text contextually (including Lam-Alef ligatures, right-joining
/// forms, and transparent tashkeel skipping) and reorders mixed RTL/LTR runs into
/// visual left-to-right drawing order without any heap allocation.
pub fn shape_visual(s: &str) -> ShapedRun {
    let mut base = ['\0'; MAX_CHARS];
    let mut base_len = 0usize;
    let mut has_rtl = false;

    for c in s.chars() {
        if is_tashkeel(c) || is_bidi_control(c) {
            continue;
        }
        if is_rtl_char(c) {
            has_rtl = true;
        }
        if base_len < MAX_CHARS {
            base[base_len] = c;
            base_len += 1;
        }
    }

    if !has_rtl {
        let mut out = ShapedRun::empty();
        for i in 0..base_len {
            out.push(base[i]);
        }
        return out;
    }

    let mut shaped = ['\0'; MAX_CHARS];
    let mut len = 0usize;
    let mut prev_joins_left = false;
    let mut i = 0usize;

    while i < base_len {
        let c = base[i];
        if c == '\u{0644}' && i + 1 < base_len {
            if let Some(lig) = lam_alef_ligature(base[i + 1], prev_joins_left) {
                shaped[len] = lig;
                len += 1;
                prev_joins_left = false;
                i += 2;
                continue;
            }
        }
        if let Some((iso, fin, init, med)) = letter_forms(c) {
            let next_joins_right = i + 1 < base_len && joins_right(base[i + 1]);
            let form = match (prev_joins_left, next_joins_right) {
                (true, true) => med.or(fin).unwrap_or(iso),
                (true, false) => fin.unwrap_or(iso),
                (false, true) => init.unwrap_or(iso),
                (false, false) => iso,
            };
            shaped[len] = form;
            len += 1;
            prev_joins_left = joins_left(c);
        } else {
            shaped[len] = c;
            len += 1;
            prev_joins_left = false;
        }
        i += 1;
    }

    // Classify tokens for single-line RTL base BiDi (level 1 = RTL, level 2 = LTR).
    let mut cls = [Cls::N; MAX_CHARS];
    for idx in 0..len {
        cls[idx] = char_class(shaped[idx]);
    }

    // Attach sign prefixes ('~', '+', '-') and numeric terminators ('%', '×') to EN tokens.
    for idx in 0..len {
        if cls[idx] == Cls::N {
            let ch = shaped[idx];
            if matches!(ch, '~' | '+' | '-') && idx + 1 < len && cls[idx + 1] == Cls::En {
                cls[idx] = Cls::En;
            } else if matches!(ch, '%' | '\u{00D7}') && idx > 0 && cls[idx - 1] == Cls::En {
                cls[idx] = Cls::En;
            }
        }
    }

    // Bridge neutrals strictly bounded by L/EN on both sides into LTR.
    let mut levels = [1u8; MAX_CHARS];
    for idx in 0..len {
        if matches!(cls[idx], Cls::L | Cls::En) {
            levels[idx] = 2;
        }
    }
    let mut idx = 0usize;
    while idx < len {
        if cls[idx] == Cls::N && is_bridging_neutral(shaped[idx]) {
            let mut end = idx;
            while end < len && cls[end] == Cls::N && is_bridging_neutral(shaped[end]) {
                end += 1;
            }
            let left_ltr = idx > 0 && levels[idx - 1] == 2;
            let right_ltr = end < len && levels[end] == 2;
            if left_ltr && right_ltr {
                for k in idx..end {
                    levels[k] = 2;
                }
            }
            idx = end;
        } else {
            idx += 1;
        }
    }

    // Bridge paired `(...)` and `[...]` bounded by LTR runs so expressions like
    // `"RTX 4050 (6 GB)"` stay in LTR order inside Arabic sentences.
    for idx in 0..len {
        let close_ch = match shaped[idx] {
            '(' => ')',
            '[' => ']',
            _ => continue,
        };
        let mut depth = 1usize;
        let mut close_idx = None;
        let mut has_rtl = false;
        let mut has_ltr = false;
        for k in (idx + 1)..len {
            let ch = shaped[k];
            if cls[k] == Cls::R {
                has_rtl = true;
                break;
            }
            if levels[k] == 2 {
                has_ltr = true;
            }
            if ch == shaped[idx] {
                depth += 1;
            } else if ch == close_ch {
                depth -= 1;
                if depth == 0 {
                    close_idx = Some(k);
                    break;
                }
            }
        }
        let Some(end) = close_idx else { continue };
        if has_rtl || !has_ltr {
            continue;
        }
        let mut l = idx;
        while l > 0 && cls[l - 1] == Cls::N && is_bridging_neutral(shaped[l - 1]) {
            l -= 1;
        }
        let left_ltr = l > 0 && levels[l - 1] == 2;
        let mut r = end + 1;
        while r < len && cls[r] == Cls::N && is_bridging_neutral(shaped[r]) {
            r += 1;
        }
        let right_ltr = r < len && levels[r] == 2;
        if left_ltr || right_ltr {
            for k in idx..=end {
                if cls[k] != Cls::R {
                    levels[k] = 2;
                }
            }
            if left_ltr {
                for k in l..idx {
                    levels[k] = 2;
                }
            }
            if right_ltr {
                for k in (end + 1)..r {
                    levels[k] = 2;
                }
            }
        }
    }

    // Level 1 reversal across entire RTL line, then restore contiguous level 2 LTR runs.
    shaped[..len].reverse();
    levels[..len].reverse();

    let mut pos = 0usize;
    while pos < len {
        if levels[pos] == 2 {
            let mut end = pos + 1;
            while end < len && levels[end] == 2 {
                end += 1;
            }
            shaped[pos..end].reverse();
            pos = end;
        } else {
            shaped[pos] = mirror_bidi_char(shaped[pos]);
            pos += 1;
        }
    }

    let mut out = ShapedRun::empty();
    for idx in 0..len {
        out.push(shaped[idx]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shaped_string(s: &str) -> String {
        shape_visual(s).iter().copied().collect()
    }

    #[test]
    fn fast_bypass_skips_ascii_and_latin1() {
        assert!(!needs_shaping("60 FPS · 16.6 ms | DLSS 2×"));
        assert!(!needs_shaping("Export Report Ctrl+F12"));
        assert!(needs_shaping("الإطار 60 FPS • DLSS 2×"));
        assert!(needs_shaping("العربية"));
    }

    #[test]
    fn non_arabic_utf8_passes_through_without_reversal() {
        assert_eq!(shaped_string("Base → Shown"), "Base → Shown");
        assert_eq!(shaped_string("60 FPS — Auto"), "60 FPS — Auto");
    }

    #[test]
    fn contextual_joining_handles_dual_and_right_joining_only_letters() {
        // ك + ت + ا + ب: ك(init) ت(med) ا(fin) ب(iso), reversed visually
        assert_eq!(
            shaped_string("كتاب"),
            "\u{FE8F}\u{FE8E}\u{FE98}\u{FEDB}"
        );
        // س + ع + ي + د -> س(init) ع(med) ي(med) د(fin)
        assert_eq!(
            shaped_string("سعيد"),
            "\u{FEAA}\u{FEF4}\u{FECC}\u{FEB3}"
        );
        // Non-left-joining after د ذ ر ز و ؤ ة ى ا أ إ آ
        // دكان: د(iso) ك(init) ا(fin) ن(iso)
        assert_eq!(
            shaped_string("دكان"),
            "\u{FEE5}\u{FE8E}\u{FEDB}\u{FEA9}"
        );
        // ضوء: ض(init) و(fin) ء(iso)
        assert_eq!(
            shaped_string("ضوء"),
            "\u{FE80}\u{FEEE}\u{FEBF}"
        );
        // قائمة: ق(init) ا(fin) ئ(init) م(med) ة(fin)
        assert_eq!(
            shaped_string("قائمة"),
            "\u{FE94}\u{FEE4}\u{FE8B}\u{FE8E}\u{FED7}"
        );
        // أعلى: أ(iso) ع(init) ل(med) ى(fin)
        assert_eq!(
            shaped_string("أعلى"),
            "\u{FEF0}\u{FEE0}\u{FECB}\u{FE83}"
        );
    }

    #[test]
    fn transparent_tashkeel_does_not_break_joining() {
        assert_eq!(shaped_string("دُكَّان"), shaped_string("دكان"));
        assert_eq!(shaped_string("مُحَرِّك"), shaped_string("محرك"));
        assert_eq!(shaped_string("بِلَا"), shaped_string("بلا"));
    }

    #[test]
    fn all_four_lam_alef_ligatures_emit_isolated_and_final_forms() {
        // Isolated Lam-Alef
        assert_eq!(shaped_string("لا"), "\u{FEFB}");
        assert_eq!(shaped_string("لأ"), "\u{FEF7}");
        assert_eq!(shaped_string("لإ"), "\u{FEF9}");
        assert_eq!(shaped_string("لآ"), "\u{FEF5}");

        // Connected Final Lam-Alef preceded by left-joining letter ب / م
        assert_eq!(shaped_string("بلا"), "\u{FEFC}\u{FE91}");
        assert_eq!(shaped_string("ملأ"), "\u{FEF8}\u{FEE3}");
        assert_eq!(shaped_string("بلإ"), "\u{FEFA}\u{FE91}");
        assert_eq!(shaped_string("ملآ"), "\u{FEF6}\u{FEE3}");

        // Trailing letter after Lam-Alef must NOT join to it: بلاد -> د + لا + ب
        assert_eq!(
            shaped_string("بلاد"),
            "\u{FEA9}\u{FEFC}\u{FE91}"
        );
    }

    #[test]
    fn mixed_arabic_and_ltr_preserves_embedded_ltr_runs() {
        let visual = shaped_string("الإطار 60 FPS • DLSS 2×");
        assert!(
            visual.starts_with("60 FPS • DLSS 2× "),
            "expected LTR telemetry left-to-right, got {visual:?}"
        );
        assert!(
            visual.ends_with("\u{FEAD}\u{FE8E}\u{FEC3}\u{FEF9}\u{FE8D}"),
            "expected shaped RTL الإطار on the right, got {visual:?}"
        );

        let vram = shaped_string("الذاكرة 6.1/7.8 GB");
        assert!(vram.starts_with("6.1/7.8 GB "), "{vram:?}");

        let res = shaped_string("الدقة 1920 × 1080 إلى 60 FPS");
        assert!(res.starts_with("60 FPS "), "{res:?}");
        assert!(res.contains(" 1920 × 1080 "), "{res:?}");

        let pct = shaped_string("نسبة التجهيز 37%");
        assert!(pct.starts_with("37% "), "{pct:?}");

        let wrapped = shaped_string("الوضع (DLSS 2×)");
        assert!(wrapped.starts_with("(DLSS 2×) "), "{wrapped:?}");

        let gpu = shaped_string("البطاقة RTX 4050 (6 GB)");
        assert!(
            gpu.starts_with("RTX 4050 (6 GB) "),
            "expected paired brackets bounded by LTR run to stay intact, got {gpu:?}"
        );

        let bracketed = shaped_string("البطاقة RTX 4050 [6 GB]");
        assert!(
            bracketed.starts_with("RTX 4050 [6 GB] "),
            "expected square brackets bounded by LTR run to stay intact, got {bracketed:?}"
        );
    }

    #[test]
    fn zwnj_and_zwj_are_stripped_without_breaking_output() {
        assert_eq!(shaped_string("دُك\u{200C}ان"), shaped_string("دكان"));
        assert_eq!(shaped_string("د\u{200D}ك\u{200D}ان"), shaped_string("دكان"));
    }
}
