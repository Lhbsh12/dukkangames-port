use std::collections::BTreeSet;

use super::*;
use crate::ui_text::{Served, TextEvent, TextPath};

const MAX_TEXT_KEYS: usize = 8192;
const MAX_COMMITS: usize = 2048;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static TRACE: Mutex<Capture> = Mutex::new(Capture::Pending);

enum Capture {
    Pending,
    Active(Trace),
    Finished,
}

struct Trace {
    base: usize,
    stamp: u64,
    deadline: Instant,
    text_keys: BTreeSet<u32>,
    text_events: BTreeSet<TextEvent>,
    posts: Vec<usize>,
    applies: Vec<usize>,
    text_capped: bool,
    posts_capped: bool,
    applies_capped: bool,
}

impl Trace {
    fn new(base: usize, stamp: u64, now: Instant) -> Self {
        Self {
            base,
            stamp,
            deadline: now + PHASE2_DURATION,
            text_keys: BTreeSet::new(),
            text_events: BTreeSet::new(),
            posts: Vec::new(),
            applies: Vec::new(),
            text_capped: false,
            posts_capped: false,
            applies_capped: false,
        }
    }

    fn json(&self) -> String {
        let mut out = format!(
            "{{\"build_sha256_prefix\":\"{SHA_PREFIX}\",\"window_seconds\":{},\n",
            PHASE2_DURATION.as_secs()
        );
        out.push_str("\"text_keys\":[");
        addresses(&mut out, self.text_keys.iter().map(|&key| key as usize));
        out.push_str("],\n\"text_events\":[");
        for (i, event) in self.text_events.iter().enumerate() {
            comma(&mut out, i);
            let path = match event.path {
                TextPath::Lookup => "lookup",
                TextPath::Entry => "entry",
            };
            let served = match event.served {
                Served::Larp => "larp",
                Served::Stock => "stock",
                Served::Missing => "missing",
            };
            write!(
                out,
                "{{\"key\":\"{:#x}\",\"policy\":{},\"path\":\"{path}\",\"served\":\"{served}\"}}",
                event.key, event.policy
            )
            .unwrap();
        }
        out.push_str("],\n\"commit_data_ptrs\":[");
        addresses(&mut out, self.posts.iter().copied());
        out.push_str("],\n\"apply_data_ptrs\":[");
        addresses(&mut out, self.applies.iter().copied());
        writeln!(out, "],\n\"text_capped\":{},\"commits_capped\":{},\"applies_capped\":{},\"runtime_dwords\":{{",
            self.text_capped, self.posts_capped, self.applies_capped).unwrap();
        let dwords = offsets::ROW_ATTRIBUTE_KEYS
            .into_iter()
            .chain([offsets::ROW_CLASS_ID]);
        for (i, rva) in dwords.enumerate() {
            comma(&mut out, i);
            let value = read_at::<4>(self.base, rva).map(u32::from_le_bytes);
            write!(
                out,
                "\"DAT_{:09x}\":{}",
                0x140000000usize + rva,
                hex(value.map(|v| v as usize))
            )
            .unwrap();
        }
        out.push_str("}}\n");
        out
    }
}

fn addresses(out: &mut String, values: impl Iterator<Item = usize>) {
    for (i, value) in values.enumerate() {
        comma(out, i);
        write!(out, "\"{value:#x}\"").unwrap();
    }
}

pub(super) fn start(base: usize, stamp: u64, now: Instant) {
    let mut trace = TRACE.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(*trace, Capture::Pending) {
        *trace = Capture::Active(Trace::new(base, stamp, now));
        ACTIVE.store(true, Ordering::Release);
    }
}

pub(super) fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

fn record(f: impl FnOnce(&mut Trace)) {
    if !active() {
        return;
    }
    let mut trace = TRACE.lock().unwrap_or_else(|e| e.into_inner());
    if let Capture::Active(trace) = &mut *trace
        && Instant::now() < trace.deadline
    {
        f(trace);
    }
}

pub(super) fn text(event: TextEvent) {
    record(|trace| {
        if trace.text_keys.len() < MAX_TEXT_KEYS {
            trace.text_keys.insert(event.key);
        } else {
            trace.text_capped |= !trace.text_keys.contains(&event.key);
        }
        if trace.text_events.len() < MAX_TEXT_KEYS {
            trace.text_events.insert(event);
        } else {
            trace.text_capped |= !trace.text_events.contains(&event);
        }
    });
}

fn push(values: &mut Vec<usize>, capped: &mut bool, ptr: usize) {
    if values.len() < MAX_COMMITS {
        values.push(ptr);
    } else {
        *capped = true;
    }
}

pub(super) fn post(ptr: usize) {
    record(|trace| push(&mut trace.posts, &mut trace.posts_capped, ptr));
}

pub(super) fn apply(ptr: usize) {
    record(|trace| push(&mut trace.applies, &mut trace.applies_capped, ptr));
}

pub(super) fn finish_if_due(dir: &Path, now: Instant) {
    if !active() {
        return;
    }
    let trace = {
        let mut trace = TRACE.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(&*trace, Capture::Active(trace) if now >= trace.deadline) {
            return;
        }
        ACTIVE.store(false, Ordering::Release);
        let Capture::Active(trace) = std::mem::replace(&mut *trace, Capture::Finished) else {
            unreachable!("deadline check required an active trace");
        };
        trace
    };
    let path = dir.join(format!("ui_dump_phase2_{}.json", trace.stamp));
    write_dump(&path, &trace.json());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase2_serializes_unique_keys_and_caps_commit_traffic() {
        let mut trace = Trace::new(0, 42, Instant::now());
        trace.text_keys.extend([0x20, 0x10, 0x20]);
        trace.text_events.insert(TextEvent {
            key: 0x10,
            policy: 0,
            path: TextPath::Entry,
            served: Served::Larp,
        });
        for ptr in 0..MAX_COMMITS + 10 {
            push(&mut trace.posts, &mut trace.posts_capped, ptr);
        }
        assert_eq!(trace.posts.len(), MAX_COMMITS);
        trace.applies.push(0xa10);
        let json = trace.json();
        assert!(json.contains("\"text_keys\":[\"0x10\",\"0x20\"]"));
        assert!(json.contains(
            "\"text_events\":[{\"key\":\"0x10\",\"policy\":0,\"path\":\"entry\",\"served\":\"larp\"}]"
        ));
        assert!(json.contains("\"apply_data_ptrs\":[\"0xa10\"]"));
        assert!(json.contains("\"commits_capped\":true"));
        for global in [
            "1498d5374",
            "1498d5378",
            "1498d5380",
            "1498d537c",
            "1498d4ab8",
            "1498cbba0",
            "14687e218",
        ] {
            assert!(json.contains(&format!("\"DAT_{global}\":null")));
        }
    }
}
