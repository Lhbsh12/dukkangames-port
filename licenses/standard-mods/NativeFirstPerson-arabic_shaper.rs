//! Self-contained Arabic contextual shaper + minimal BiDi visual reorderer for
//! GTA VI RetainedUI / Scaleform LTR text drawing (Presentation Forms-B).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy)]
struct Forms {
    iso: u32,
    fin: u32,
    ini: u32,
    med: u32,
}

fn lookup_forms(cp: u32) -> Option<Forms> {
    let (iso, fin, ini, med) = match cp {
        0x0621 => (0xFE80, 0, 0, 0),
        0x0622 => (0xFE81, 0xFE82, 0, 0),
        0x0623 => (0xFE83, 0xFE84, 0, 0),
        0x0624 => (0xFE85, 0xFE86, 0, 0),
        0x0625 => (0xFE87, 0xFE88, 0, 0),
        0x0626 => (0xFE89, 0xFE8A, 0xFE8B, 0xFE8C),
        0x0627 => (0xFE8D, 0xFE8E, 0, 0),
        0x0628 => (0xFE8F, 0xFE90, 0xFE91, 0xFE92),
        0x0629 => (0xFE93, 0xFE94, 0, 0),
        0x062A => (0xFE95, 0xFE96, 0xFE97, 0xFE98),
        0x062B => (0xFE99, 0xFE9A, 0xFE9B, 0xFE9C),
        0x062C => (0xFE9D, 0xFE9E, 0xFE9F, 0xFEA0),
        0x062D => (0xFEA1, 0xFEA2, 0xFEA3, 0xFEA4),
        0x062E => (0xFEA5, 0xFEA6, 0xFEA7, 0xFEA8),
        0x062F => (0xFEA9, 0xFEAA, 0, 0),
        0x0630 => (0xFEAB, 0xFEAC, 0, 0),
        0x0631 => (0xFEAD, 0xFEAE, 0, 0),
        0x0632 => (0xFEAF, 0xFEB0, 0, 0),
        0x0633 => (0xFEB1, 0xFEB2, 0xFEB3, 0xFEB4),
        0x0634 => (0xFEB5, 0xFEB6, 0xFEB7, 0xFEB8),
        0x0635 => (0xFEB9, 0xFEBA, 0xFEBB, 0xFEBC),
        0x0636 => (0xFEBD, 0xFEBE, 0xFEBF, 0xFEC0),
        0x0637 => (0xFEC1, 0xFEC2, 0xFEC3, 0xFEC4),
        0x0638 => (0xFEC5, 0xFEC6, 0xFEC7, 0xFEC8),
        0x0639 => (0xFEC9, 0xFECA, 0xFECB, 0xFECC),
        0x063A => (0xFECD, 0xFECE, 0xFECF, 0xFED0),
        0x0640 => (0x0640, 0x0640, 0x0640, 0x0640),
        0x0641 => (0xFED1, 0xFED2, 0xFED3, 0xFED4),
        0x0642 => (0xFED5, 0xFED6, 0xFED7, 0xFED8),
        0x0643 => (0xFED9, 0xFEDA, 0xFEDB, 0xFEDC),
        0x0644 => (0xFEDD, 0xFEDE, 0xFEDF, 0xFEE0),
        0x0645 => (0xFEE1, 0xFEE2, 0xFEE3, 0xFEE4),
        0x0646 => (0xFEE5, 0xFEE6, 0xFEE7, 0xFEE8),
        0x0647 => (0xFEE9, 0xFEEA, 0xFEEB, 0xFEEC),
        0x0648 => (0xFEED, 0xFEEE, 0, 0),
        0x0649 => (0xFEEF, 0xFEF0, 0, 0),
        0x064A => (0xFEF1, 0xFEF2, 0xFEF3, 0xFEF4),
        _ => return None,
    };
    Some(Forms { iso, fin, ini, med })
}

#[inline]
fn is_diacritic(cp: u32) -> bool {
    (0x064B..=0x065F).contains(&cp) || cp == 0x0670
}

#[inline]
fn is_shaped_arabic(cp: u32) -> bool {
    (0xFB50..=0xFDFF).contains(&cp) || (0xFE70..=0xFEFC).contains(&cp)
}

#[inline]
fn is_rtl_cp(cp: u32) -> bool {
    (0x0600..=0x06FF).contains(&cp) || is_shaped_arabic(cp)
}

#[inline]
fn is_alef_for_lam(cp: u32) -> Option<(u32, u32)> {
    match cp {
        0x0622 => Some((0xFEF5, 0xFEF6)),
        0x0623 => Some((0xFEF7, 0xFEF8)),
        0x0625 => Some((0xFEF9, 0xFEFA)),
        0x0627 => Some((0xFEFB, 0xFEFC)),
        _ => None,
    }
}

#[inline]
fn mirror_paren(cp: u32) -> u32 {
    match cp {
        0x28 => 0x29,
        0x29 => 0x28,
        0x5B => 0x5D,
        0x5D => 0x5B,
        0x7B => 0x7D,
        0x7D => 0x7B,
        0x3C => 0x3E,
        0x3E => 0x3C,
        _ => cp,
    }
}

fn contains_raw_arabic(s: &str) -> bool {
    let mut has_unshaped = false;
    for ch in s.chars() {
        let cp = ch as u32;
        if is_shaped_arabic(cp) {
            return false;
        }
        if (0x0621..=0x063A).contains(&cp) || (0x0641..=0x064A).contains(&cp) {
            has_unshaped = true;
        }
    }
    has_unshaped
}

#[inline]
fn is_strong_ltr(cp: u32) -> bool {
    (0x41..=0x5A).contains(&cp)
        || (0x61..=0x7A).contains(&cp)
        || (0x30..=0x39).contains(&cp)
        || cp == b'%' as u32
}

fn shape_line_rtl(line: &str) -> String {
    if !contains_raw_arabic(line) {
        return line.to_string();
    }
    let clean: Vec<u32> = line
        .chars()
        .map(|c| c as u32)
        .filter(|&cp| !is_diacritic(cp))
        .collect();

    let mut shaped = Vec::with_capacity(clean.len());
    let mut i = 0;
    while i < clean.len() {
        let cp = clean[i];
        let Some(f) = lookup_forms(cp) else {
            shaped.push(cp);
            i += 1;
            continue;
        };
        let join_prev = i > 0
            && lookup_forms(clean[i - 1])
                .map(|pf| pf.ini != 0)
                .unwrap_or(false);
        if cp == 0x0644 && i + 1 < clean.len() {
            if let Some((la_iso, la_fin)) = is_alef_for_lam(clean[i + 1]) {
                shaped.push(if join_prev { la_fin } else { la_iso });
                i += 2;
                continue;
            }
        }
        let join_next = f.ini != 0
            && i + 1 < clean.len()
            && lookup_forms(clean[i + 1])
                .map(|nf| nf.fin != 0)
                .unwrap_or(false);
        let out_cp = if join_prev && join_next && f.med != 0 {
            f.med
        } else if join_prev && f.fin != 0 {
            f.fin
        } else if join_next && f.ini != 0 {
            f.ini
        } else {
            f.iso
        };
        shaped.push(out_cp);
        i += 1;
    }

    let mut cls = vec![0u8; shaped.len()];
    for (idx, &cp) in shaped.iter().enumerate() {
        if is_rtl_cp(cp) {
            cls[idx] = 1;
        } else if is_strong_ltr(cp) {
            cls[idx] = 2;
        }
    }
    for idx in 0..shaped.len() {
        if (0x30..=0x39).contains(&shaped[idx]) {
            let mut j = idx;
            while j > 0 {
                let p = shaped[j - 1];
                if p == b'+' as u32 || p == b'-' as u32 || p == b'/' as u32 {
                    j -= 1;
                    cls[j] = 2;
                } else {
                    break;
                }
            }
        }
    }
    let mut k = 0;
    while k < cls.len() {
        if cls[k] != 0 {
            k += 1;
            continue;
        }
        let mut j = k;
        while j < cls.len() && cls[j] == 0 {
            j += 1;
        }
        let left = if k > 0 { cls[k - 1] } else { 1 };
        let right = if j < cls.len() { cls[j] } else { 1 };
        let resolved = if left == 2 && right == 2 { 2 } else { 1 };
        for slot in &mut cls[k..j] {
            *slot = resolved;
        }
        k = j;
    }

    let mut runs = Vec::new();
    let mut start = 0;
    while start < shaped.len() {
        let mut end = start + 1;
        while end < shaped.len() && cls[end] == cls[start] {
            end += 1;
        }
        runs.push((cls[start] == 2, start, end));
        start = end;
    }
    runs.reverse();

    let mut out = String::with_capacity(line.len() + 32);
    for (ltr, b, e) in runs {
        if ltr {
            for &cp in &shaped[b..e] {
                if let Some(ch) = char::from_u32(cp) {
                    out.push(ch);
                }
            }
        } else {
            for &cp in shaped[b..e].iter().rev() {
                if let Some(ch) = char::from_u32(mirror_paren(cp)) {
                    out.push(ch);
                }
            }
        }
    }
    out
}

pub fn shape_arabic_visual(text: &str) -> String {
    if !contains_raw_arabic(text) {
        return text.to_string();
    }
    text.split('\n')
        .map(shape_line_rtl)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn shape_static(ar: &'static str) -> &'static str {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&s) = guard.get(ar) {
        return s;
    }
    let shaped: &'static str = Box::leak(shape_arabic_visual(ar).into_boxed_str());
    guard.insert(ar, shaped);
    shaped
}
