//! Support bundle: one anonymized text report a tester can paste when asking
//! for help (version, hardware, launcher settings, `LARP_*` values and the
//! last game session: its key lines, each warning and error once with a count,
//! and the end of the log without the periodic counters). The user folder and name
//! become `<USER>`, other personal paths are cut down to their file name, and
//! anything that looks like a token, webhook or password is replaced by `<REDACTED>`.

use std::{fmt::Write as _, fs, path::Path};

use anyhow::{Context, Result};

use crate::{config::Config, hardware::Hardware, native};

pub const LOG_TAIL_LINES: usize = 300;
const LOG_READ_BYTES: usize = 24 << 20;
const PERIODIC: usize = 10;
const MOST_WARNINGS: usize = 80;
const MOST_KEY_LINES: usize = 120;
const NATIVE_TAIL_LINES: usize = 100;
const MOST_NATIVE_LOGS: usize = 4;
const LINE_CUT: usize = 400;
const SESSION_START: &str = "[launcher] Play \u{2022} ";
const KEY_MARKERS: &[&str] = &[
    "[launcher] ",
    "dukkan-port build",
    "tequila build version",
    "options set:",
    "host device: selected hardware adapter",
    "settings       menu:",
    "thread policy:",
    "HDR mode:",
    "DLSS: NGX core",
    "frame generation by",
    "neural rendering:",
    "panicked",
    "crash",
    "device removed",
    "exit code",
    "mods:",
    "mod loaded",
    "mod failed",
    "mod left to",
    "this version:",
    "the PC: ",
    "PC renderer: the card:",
    "recording threads:",
    "threads: the processors",
    "upscaler: ",
    "frame generation: ",
    "HDR: ",
    "Reflex: low latency",
    "settings: ",
    "the game begins",
];
const REDACTED: &str = "<REDACTED>";
const SECRET_WORDS: &[&str] = &[
    "token", "secret", "password", "passwd", "pwd", "webhook", "apikey", "api_key", "auth",
    "cookie", "session", "bearer", "private",
];

/// Replaces the user's identity and secrets in `text`.
pub struct Anonymizer {
    profiles: Vec<String>,
    names: Vec<String>,
}

impl Anonymizer {
    pub fn from_env() -> Self {
        let var = |key| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
        let profile = var("USERPROFILE").or_else(|| var("HOME"));
        let name = var("USERNAME").or_else(|| var("USER")).or_else(|| {
            profile
                .as_deref()
                .and_then(|p| Path::new(p).file_name())
                .map(|n| n.to_string_lossy().into_owned())
        });
        Self::new(profile.as_deref(), name.as_deref())
    }

    pub fn new(profile: Option<&str>, name: Option<&str>) -> Self {
        let mut profiles = Vec::new();
        if let Some(profile) = profile {
            let back = profile.trim_end_matches(['\\', '/']).replace('/', "\\");
            if back.len() > 3 {
                profiles.push(back.to_lowercase());
                profiles.push(back.replace('\\', "/").to_lowercase());
                profiles.push(back.replace('\\', "\\\\").to_lowercase());
            }
        }
        let names = name
            .map(str::trim)
            .filter(|n| n.chars().count() >= 2)
            .map(|n| vec![n.to_lowercase()])
            .unwrap_or_default();
        Self { profiles, names }
    }

    pub fn clean(&self, text: &str) -> String {
        text.lines()
            .map(|line| self.clean_line(line))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn clean_line(&self, line: &str) -> String {
        let mut out = line.to_owned();
        for prefix in &self.profiles {
            out = replace_ci(&out, prefix, "<USER>");
        }
        for name in &self.names {
            out = replace_word_ci(&out, name, "<USER>");
        }
        redact_secrets(&out)
    }
}

fn replace_ci(text: &str, needle: &str, with: &str) -> String {
    if needle.is_empty() {
        return text.to_owned();
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return text.replace(needle, with);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (at, _) in lower.match_indices(needle) {
        if at < last {
            continue;
        }
        out.push_str(&text[last..at]);
        out.push_str(with);
        last = at + needle.len();
    }
    out.push_str(&text[last..]);
    out
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'
}

fn replace_word_ci(text: &str, needle: &str, with: &str) -> String {
    let lower = text.to_lowercase();
    if needle.is_empty() || lower.len() != text.len() {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (at, _) in lower.match_indices(needle) {
        let end = at + needle.len();
        let before = at == 0 || !is_word_byte(bytes[at - 1]);
        let after = end == bytes.len() || !is_word_byte(bytes[end]);
        if at < last || !before || !after {
            continue;
        }
        out.push_str(&text[last..at]);
        out.push_str(with);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

fn looks_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|word| key.contains(word))
}

fn redact_secrets(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    if ["/api/webhooks/", "/webhooks/", "hooks.slack.com"]
        .iter()
        .any(|m| lower.contains(m))
    {
        return format!("{REDACTED} (line with a webhook URL removed)");
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find(['=', ':']) {
        let (head, tail) = rest.split_at(pos);
        let sep = &tail[..1];
        let after = &tail[1..];
        let key = head
            .trim_end_matches(['"', '\''])
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .next()
            .unwrap_or("");
        out.push_str(head);
        out.push_str(sep);
        let is_pair = !key.is_empty() && !after.starts_with("//") && !after.starts_with('\\');
        if is_pair && looks_secret(key.trim_matches('"')) {
            let trimmed = after.trim_start();
            let skipped = after.len() - trimmed.len();
            let value_len = if let Some(inner) = trimmed.strip_prefix('"') {
                inner.find('"').map_or(trimmed.len(), |end| end + 2)
            } else {
                let scheme = if trimmed.to_ascii_lowercase().starts_with("bearer ") {
                    "bearer ".len()
                } else {
                    0
                };
                scheme
                    + trimmed[scheme..]
                        .find(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '}')
                        .unwrap_or(trimmed.len() - scheme)
            };
            if value_len > 0 {
                out.push_str(&after[..skipped]);
                out.push_str(REDACTED);
                rest = &trimmed[value_len..];
                continue;
            }
        }
        rest = after;
    }
    out.push_str(rest);
    redact_bearer(&out)
}

fn redact_bearer(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    match lower.find("bearer ") {
        Some(at) => {
            let start = at + "bearer ".len();
            let end = line[start..]
                .find(char::is_whitespace)
                .map_or(line.len(), |e| start + e);
            format!("{}{REDACTED}{}", &line[..start], &line[end..])
        }
        None => line.to_owned(),
    }
}

fn read_end(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let start = bytes.len().saturating_sub(LOG_READ_BYTES);
    let text = String::from_utf8_lossy(&bytes[start..]);
    let text = match (start > 0, text.find('\n')) {
        (true, Some(at)) => &text[at + 1..],
        _ => &text[..],
    };
    Some(text.to_owned())
}

pub fn last_session(log: &str) -> &str {
    match log.rfind(SESSION_START) {
        Some(at) => &log[log[..at].rfind('\n').map_or(0, |n| n + 1)..],
        None => log,
    }
}

fn body(line: &str) -> &str {
    let rest = line.strip_prefix("[stderr] ").or_else(|| line.strip_prefix("[stdout] ")).unwrap_or(line);
    match rest.split_once(' ') {
        Some((stamp, after)) if stamp.len() >= 20 && stamp.ends_with('Z') && stamp.as_bytes()[0].is_ascii_digit() => {
            after.trim_start()
        }
        _ => rest,
    }
}

fn shape(line: &str) -> String {
    let mut out = String::with_capacity(120);
    let mut digits = false;
    for c in body(line).chars().take(160) {
        if c.is_ascii_digit() {
            if !digits {
                out.push('#');
            }
            digits = true;
        } else {
            out.push(c);
            digits = false;
        }
    }
    out
}

fn level(line: &str) -> Option<&'static str> {
    let b = body(line);
    if b.starts_with("ERROR ") {
        Some("ERROR")
    } else if b.starts_with("WARN ") {
        Some("WARN")
    } else {
        None
    }
}

fn cut(line: &str) -> String {
    if line.chars().count() <= LINE_CUT {
        return line.to_owned();
    }
    let mut out: String = line.chars().take(LINE_CUT).collect();
    out.push_str(" [...]");
    out
}

pub struct LogDigest {
    pub key_lines: Vec<String>,
    pub warnings: Vec<(usize, String)>,
    pub warning_kinds: usize,
    pub lines: usize,
    pub periodic_left_out: usize,
    pub tail: String,
}

pub fn digest(log: &str, tail_lines: usize) -> LogDigest {
    use std::collections::HashMap;
    let session = last_session(log);
    let lines: Vec<&str> = session.lines().collect();
    let mut shapes: HashMap<String, usize> = HashMap::new();
    for line in &lines {
        *shapes.entry(shape(line)).or_default() += 1;
    }
    let mut key_lines = Vec::new();
    let mut seen_key: HashMap<String, ()> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut first: HashMap<String, (usize, String)> = HashMap::new();
    for line in &lines {
        let lower = line.to_ascii_lowercase();
        let key = KEY_MARKERS.iter().any(|m| lower.contains(&m.to_ascii_lowercase()));
        if let Some(level) = level(line) {
            let k = shape(line);
            match first.get_mut(&k) {
                Some(entry) => entry.0 += 1,
                None => {
                    let _ = level;
                    first.insert(k.clone(), (1, cut(line)));
                    order.push(k);
                }
            }
        } else if key && key_lines.len() < MOST_KEY_LINES && seen_key.insert(shape(line), ()).is_none()
            || key && line.contains("settings       menu:") && key_lines.len() < MOST_KEY_LINES
        {
            key_lines.push(cut(line));
        }
    }
    let warning_kinds = order.len();
    let mut warnings: Vec<(usize, String)> = order.iter().map(|k| first[k].clone()).collect();
    warnings.sort_by_key(|(count, line)| (level(line) != Some("ERROR"), std::cmp::Reverse(*count)));
    warnings.truncate(MOST_WARNINGS);
    let mut kept: Vec<&str> = Vec::new();
    let mut periodic_left_out = 0;
    for line in lines.iter().rev() {
        if kept.len() == tail_lines {
            break;
        }
        if level(line).is_none() && shapes.get(&shape(line)).is_some_and(|n| *n >= PERIODIC) {
            periodic_left_out += 1;
            continue;
        }
        kept.push(line);
    }
    kept.reverse();
    LogDigest {
        key_lines,
        warnings,
        warning_kinds,
        lines: lines.len(),
        periodic_left_out,
        tail: kept.iter().map(|l| cut(l)).collect::<Vec<_>>().join("\n"),
    }
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}

pub struct Inputs<'a> {
    pub version: &'a str,
    pub build_id: &'a str,
    pub hardware: &'a Hardware,
    pub config: Option<&'a Config>,
    pub config_error: Option<String>,
    pub last_launch_env: &'a [(String, String)],
    pub inherited_env: &'a [(String, String)],
    pub log_name: &'a str,
    pub log: Option<LogDigest>,
}

pub fn build(inputs: &Inputs, anonymizer: &Anonymizer) -> String {
    let mut s = String::new();
    let hw = inputs.hardware;
    let _ = writeln!(s, "DukkanGames Port support bundle");
    let _ = writeln!(s, "Version: {}", inputs.version);
    let _ = writeln!(s, "Build id: {}", inputs.build_id);
    let _ = writeln!(s);

    let _ = writeln!(s, "== System ==");
    let _ = writeln!(s, "OS: {}", hw.os);
    let hybrid = match hw.cpu_info.hybrid {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    let _ = writeln!(
        s,
        "CPU: {} ({} threads, hybrid: {hybrid}, X3D: {})",
        hw.cpu.as_deref().unwrap_or("unknown"),
        hw.logical_cores,
        if hw.cpu_info.x3d { "yes" } else { "no" },
    );
    let _ = writeln!(s, "GPU: {}", hw.gpu.as_deref().unwrap_or("unknown"));
    let vram = hw.vram_bytes.map(|b| gib(b as u64));
    let budget = hw.vram_budget_bytes.map(gib);
    let _ = writeln!(
        s,
        "VRAM: {} (budget {})",
        vram.as_deref().unwrap_or("unknown"),
        budget.as_deref().unwrap_or("unknown"),
    );
    let _ = writeln!(
        s,
        "RAM: {}",
        hw.ram_bytes.map(gib).as_deref().unwrap_or("unknown")
    );
    let _ = writeln!(s, "CPU Profile (Auto): {}", hw.cpu_auto.reason);
    let _ = writeln!(s);

    let _ = writeln!(s, "== Launcher settings ==");
    match (inputs.config, &inputs.config_error) {
        (Some(config), _) => {
            let json = serde_json::to_string_pretty(&serde_json::json!({
                "launch": &config.launch,
                "theme": &config.theme,
                "paths": {
                    "gameDir": file_name_only(&config.paths.game_dir),
                    "engineExe": file_name_only(&config.paths.larp_exe),
                    "dataDirSet": !config.paths.data_dir.as_os_str().is_empty(),
                    "cacheDirSet": !config.paths.cache_dir.as_os_str().is_empty(),
                    "customBindings": !config.paths.bindings.as_os_str().is_empty(),
                    "customShaderReplace": !config.paths.shader_replace.as_os_str().is_empty(),
                },
            }))
            .unwrap_or_default();
            let _ = writeln!(s, "{json}");
        }
        (None, Some(error)) => {
            let _ = writeln!(s, "Could not read launcher-config.json: {error}");
        }
        (None, None) => {
            let _ = writeln!(s, "No launcher-config.json yet.");
        }
    }
    let _ = writeln!(s);

    let _ = writeln!(s, "== LARP_* set by the launcher (last Play this session) ==");
    write_env(&mut s, inputs.last_launch_env, "No game launched since the launcher opened.");
    let _ = writeln!(s, "== LARP_* inherited from the environment ==");
    write_env(&mut s, inputs.inherited_env, "None.");

    write_log(&mut s, inputs.log_name, inputs.log.as_ref(), LOG_TAIL_LINES);
    anonymizer.clean(&s) + "\n"
}

fn write_log(s: &mut String, name: &str, log: Option<&LogDigest>, tail_lines: usize) {
    match log {
        Some(log) if log.lines > 0 => {
            let _ = writeln!(
                s,
                "== {name}: last game session ({} lines) ==",
                log.lines
            );
            for line in &log.key_lines {
                let _ = writeln!(s, "{line}");
            }
            let _ = writeln!(s);
            let _ = writeln!(
                s,
                "== Warnings and errors of the session ({} kinds, each once with its count) ==",
                log.warning_kinds
            );
            if log.warnings.is_empty() {
                let _ = writeln!(s, "None.");
            }
            for (count, line) in &log.warnings {
                let _ = writeln!(s, "{count:>6}x {line}");
            }
            let _ = writeln!(s);
            let _ = writeln!(
                s,
                "== {name} (last {tail_lines} lines; {} periodic counter lines left out) ==",
                log.periodic_left_out
            );
            let _ = writeln!(s, "{}", log.tail);
        }
        _ => {
            let _ = writeln!(s, "== {name} ==");
            let _ = writeln!(s, "No session log found.");
        }
    }
}

fn native_section(config: &Config, logs: &Path) -> Option<String> {
    let folder = native::folder(&config.paths.larp_exe)?;
    let start_log = std::env::var_os("LARP_LOG_FILE").filter(|v| !v.is_empty()).map_or_else(|| logs.join(native::START_LOG), Into::into);
    let found = native::logs(&native::log_beside(&start_log));
    if !folder.is_dir() && found.is_empty() {
        return None;
    }
    let mut s = String::new();
    let _ = writeln!(s, "\n== Native version ==");
    if let Ok(state) = native::state(config) {
        let free = |bytes: Option<u64>| bytes.map_or_else(|| "unknown".into(), gib);
        let _ = writeln!(s, "Engine: native");
        let _ = writeln!(s, "Files missing: {}", if state.missing.is_empty() { "none".into() } else { state.missing.join(", ") });
        let _ = writeln!(s, "Pack made: {}", if state.made { "yes" } else { "no" });
        let _ = writeln!(s, "Made files: {}, pipelines: {}", gib(state.made_bytes), gib(state.pipeline_bytes));
        let _ = writeln!(s, "Free: {} (native folder), {} (cache)", free(state.free_bytes), free(state.cache_free_bytes));
    }
    let list = read_end(&folder.join(native::MISSING_LIST));
    let lines: Vec<&str> = list.iter().flat_map(|text| text.lines()).collect();
    let _ = writeln!(s, "\n== {} ({} lines, the first {NATIVE_TAIL_LINES}) ==", native::MISSING_LIST, lines.len());
    match lines.is_empty() {
        true => _ = writeln!(s, "None."),
        false => lines.iter().take(NATIVE_TAIL_LINES).for_each(|line| _ = writeln!(s, "{}", cut(line))),
    }
    for log in found.into_iter().take(MOST_NATIVE_LOGS) {
        let name = log.file_name().unwrap_or_default().to_string_lossy();
        let _ = writeln!(s);
        write_log(&mut s, &name, read_end(&log).map(|text| digest(&text, NATIVE_TAIL_LINES)).as_ref(), NATIVE_TAIL_LINES);
    }
    Some(s)
}

fn write_env(s: &mut String, env: &[(String, String)], empty: &str) {
    if env.is_empty() {
        let _ = writeln!(s, "{empty}");
    }
    for (key, value) in env {
        let value = if looks_secret(key) {
            REDACTED.to_owned()
        } else if Path::new(value).is_absolute() {
            file_name_only(Path::new(value))
        } else {
            value.clone()
        };
        let _ = writeln!(s, "{key}={value}");
    }
    let _ = writeln!(s);
}

fn file_name_only(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return String::new();
    }
    match path.file_name() {
        Some(name) => format!("<path>\\{}", name.to_string_lossy()),
        None => "<path>".to_owned(),
    }
}

pub fn inherited_larp_env() -> Vec<(String, String)> {
    let mut env: Vec<_> = std::env::vars()
        .filter(|(key, _)| key.to_ascii_uppercase().starts_with("LARP_"))
        .collect();
    env.sort();
    env
}

pub fn collect(
    base: &Path,
    hardware: &Hardware,
    last_launch_env: &[(String, String)],
    build_id: &str,
) -> Result<(String, String)> {
    let (config, config_error) = if base.join("launcher-config.json").is_file() {
        match Config::load(base) {
            Ok(config) => (Some(config), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        }
    } else {
        (None, None)
    };
    let logs = base.join("logs");
    let inherited = inherited_larp_env();
    let inputs = Inputs {
        version: env!("CARGO_PKG_VERSION"),
        build_id,
        hardware,
        config: config.as_ref(),
        config_error,
        last_launch_env,
        inherited_env: &inherited,
        log_name: "launcher.log",
        log: read_end(&logs.join("launcher.log")).map(|log| digest(&log, LOG_TAIL_LINES)),
    };
    let anonymizer = Anonymizer::from_env();
    let mut text = build(&inputs, &anonymizer);
    if let Some(native) = config.as_ref().and_then(|config| native_section(config, &logs)) {
        text += &(anonymizer.clean(&native) + "\n");
    }
    fs::create_dir_all(&logs).context("Creating the logs folder")?;
    let path = logs.join("support-bundle.txt");
    fs::write(&path, &text).context("Saving support-bundle.txt")?;
    let shown = anonymizer.clean(&path.display().to_string());
    Ok((text, shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anon() -> Anonymizer {
        Anonymizer::new(Some(r"C:\Users\Jane.Doe"), Some("Jane.Doe"))
    }

    #[test]
    fn the_native_version_is_told_by_its_logs_and_never_by_its_pack() {
        let temp = tempfile::tempdir().unwrap();
        let logs = temp.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        let mut config = Config::default();
        config.paths.larp_exe = temp.path().join("DukkanGamesEngine.exe");
        assert!(native_section(&config, &logs).is_none());
        let folder = temp.path().join("native");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("render.pack"), b"OF-THE-GAME\n").unwrap();
        fs::write(folder.join(native::PROGRAM), b"OF-THE-GAME-EXE\n").unwrap();
        fs::write(folder.join(native::MISSING_LIST), "0123456789abcdef pixel\n").unwrap();
        fs::write(logs.join("dukkan-native.log"), "2026-12-24T01:00:00.000000Z  INFO x: everything is in place; the game begins\n2026-12-24T01:00:01.000000Z ERROR x: gone\n").unwrap();
        let long: String = (0..400).map(|n| format!("2026-12-24T01:00:02.000000Z  INFO x: line {}\n", ["a", "b", "c", "d"][n % 4].repeat(n + 1))).collect();
        fs::write(logs.join("dukkan-native-again3.log"), format!("2026-12-24T01:00:00.000000Z  INFO x: the PC: of some kind\n{long}")).unwrap();
        fs::write(logs.join("dukkan-native-again2.log"), "2026-12-24T01:00:00.000000Z  INFO x: a second time\n").unwrap();
        fs::write(logs.join("dukkan-native-pipelines.log"), "2026-12-24T01:00:00.000000Z  INFO x: compiled 12\n").unwrap();
        let text = native_section(&config, &logs).unwrap();
        for part in ["the PC: of some kind", "Pack made: yes", "0123456789abcdef pixel", "the game begins", "a second time", "compiled 12", "1x 2026-12-24T01:00:01.000000Z ERROR"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("OF-THE-GAME"));
    }

    #[test]
    fn user_folder_and_name_become_user_in_both_slash_styles() {
        let a = anon();
        assert_eq!(
            a.clean(r"C:\Users\jane.doe\AppData\Roaming\x.log"),
            r"<USER>\AppData\Roaming\x.log"
        );
        assert_eq!(a.clean("c:/users/JANE.DOE/Desktop"), "<USER>/Desktop");
        assert_eq!(
            a.clean(r#"{"p":"C:\\Users\\Jane.Doe\\x"}"#),
            r#"{"p":"<USER>\\x"}"#
        );
        assert_eq!(a.clean("logged in as Jane.Doe today"), "logged in as <USER> today");
        assert_eq!(a.clean(r"D:\Games\jane.doe\x"), r"D:\Games\<USER>\x");
    }

    #[test]
    fn user_name_is_replaced_only_as_a_whole_word() {
        let a = Anonymizer::new(None, Some("al"));
        assert_eq!(a.clean("normal value al"), "normal value <USER>");
    }

    #[test]
    fn secrets_are_redacted() {
        let a = anon();
        assert_eq!(a.clean("token=abc123 next=1"), "token=<REDACTED> next=1");
        assert_eq!(
            a.clean(r#"{"apiKey": "zzz", "ok": "yes"}"#),
            r#"{"apiKey": <REDACTED>, "ok": "yes"}"#
        );
        assert_eq!(a.clean("Authorization: Bearer abc.def"), "Authorization: <REDACTED>");
        assert_eq!(a.clean("header Bearer xyz end"), "header Bearer <REDACTED> end");
        assert!(
            !a.clean("posting to https://discord.com/api/webhooks/1/abc")
                .contains("abc")
        );
        assert_eq!(a.clean("LARP_PASSWORD=hunter2"), "LARP_PASSWORD=<REDACTED>");
    }

    #[test]
    fn ordinary_lines_are_untouched() {
        let a = anon();
        for line in [
            r"D:\Games\GTA\DukkanGamesEngine.exe",
            "fps: 60 frame time: 16.6 ms",
            "https://github.com/Lhbsh12/dukkangames-port",
            "LARP_SUBRENDER_WORKERS=5",
        ] {
            assert_eq!(a.clean(line), line);
        }
    }

    #[test]
    fn the_digest_covers_the_last_session_only() {
        let mut log = String::from("[launcher] Play \u{2022} D:\\old\\DukkanGamesEngine.exe\n[stderr] 2026-12-18T10:00:00.000000Z  WARN a: old warning\n");
        log.push_str("[launcher] Play \u{2022} D:\\new\\DukkanGamesEngine.exe\n");
        log.push_str("[stderr] 2026-12-19T01:28:44.550079Z  INFO tequila: tequila build version=\"0.4.3\"\n");
        for i in 0..30 {
            log.push_str(&format!("[stderr] 2026-12-19T01:30:{:02}.000000Z  INFO larp_gpu::t4: P78 counters n={i}\n", i % 60));
        }
        for i in 0..5 {
            log.push_str(&format!("[stderr] 2026-12-19T01:31:0{i}.000000Z  WARN larp_gpu::host: hitch: dt_ms={}.2\n", 60 + i));
        }
        log.push_str("[stderr] 2026-12-19T01:32:00.000000Z ERROR larp_gpu::streamline: missing tag\n");
        log.push_str("[stdout] settings       menu: neural_rendering off -> on, at once\n");
        log.push_str("[launcher] Play finished\n");
        let d = digest(&log, 300);
        assert!(!d.warnings.iter().any(|(_, l)| l.contains("old warning")));
        assert_eq!(d.warnings[0].0, 1);
        assert!(d.warnings[0].1.contains("missing tag"));
        assert_eq!(d.warnings[1].0, 5);
        assert!(d.key_lines.iter().any(|l| l.contains("build version")));
        assert!(d.key_lines.iter().any(|l| l.contains("neural_rendering off -> on")));
        assert!(d.key_lines.iter().any(|l| l.contains("Play finished")));
        assert_eq!(d.periodic_left_out, 30);
        assert!(!d.tail.contains("P78"));
        assert!(d.tail.contains("hitch"));
    }

    #[test]
    fn shapes_ignore_numbers_and_the_time() {
        assert_eq!(
            shape("[stderr] 2026-12-19T01:31:01.000000Z  WARN larp_gpu::host: hitch: dt_ms=61.2"),
            shape("[stderr] 2026-12-19T01:39:55.123456Z  WARN larp_gpu::host: hitch: dt_ms=79.8")
        );
    }

    #[test]
    fn env_values_drop_personal_paths_and_secrets() {
        let mut s = String::new();
        write_env(
            &mut s,
            &[
                ("LARP_CACHE_DIR".into(), r"D:\Somewhere\cache".into()),
                ("LARP_TOKEN".into(), "x".into()),
                ("LARP_ASYNC_COMPUTE".into(), "0".into()),
            ],
            "",
        );
        assert!(s.contains(r"LARP_CACHE_DIR=<path>\cache"));
        assert!(s.contains("LARP_TOKEN=<REDACTED>"));
        assert!(s.contains("LARP_ASYNC_COMPUTE=0"));
        assert!(!s.contains("Somewhere"));
    }
}
