//! Runtime pedestrian and vehicle population density multipliers.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const MIN_SCALE: f32 = 0.0;
const MAX_SCALE: f32 = 1.5;

static PED_SCALE: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());
static VEHICLE_SCALE: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

static PED_DESIRED_ORIG: AtomicUsize = AtomicUsize::new(0);
static PED_DENSITY_ORIG: AtomicUsize = AtomicUsize::new(0);
static PED_SCENARIO_DENSITY_ORIG: AtomicUsize = AtomicUsize::new(0);
static VEHICLE_DENSITY_ORIG: AtomicUsize = AtomicUsize::new(0);
static VEHICLE_PARKED_DENSITY_ORIG: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static PED_DESIRED_STACK: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

fn clamp_scale(v: f32) -> f32 {
    if v.is_nan() {
        1.0
    } else {
        v.clamp(MIN_SCALE, MAX_SCALE)
    }
}

/// Parses a density scale from an env var string.
///
/// Accepts `"default"`, `"off"`, `"100%"` -> `Some(1.0)`, any `"<n>%"` -> `(n / 100.0).clamp(0.0, 1.5)`,
/// or a finite float clamped to `0.0..=1.5`. Returns `None` for empty or unparseable values.
pub fn parse_density(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case("default") || s.eq_ignore_ascii_case("off") || s == "100%" {
        return Some(1.0);
    }
    if let Some(pct) = s.strip_suffix('%') {
        let n: f32 = pct.trim().parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        return Some((n / 100.0).clamp(MIN_SCALE, MAX_SCALE));
    }
    let v: f32 = s.parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some(v.clamp(MIN_SCALE, MAX_SCALE))
}

pub fn set_ped_density(scale: Option<f32>) {
    let v = scale.map_or(1.0, clamp_scale);
    PED_SCALE.store(v.to_bits(), Ordering::Release);
}

pub fn set_vehicle_density(scale: Option<f32>) {
    let v = scale.map_or(1.0, clamp_scale);
    VEHICLE_SCALE.store(v.to_bits(), Ordering::Release);
}

pub fn set_population_density(scale: Option<f32>) {
    set_ped_density(scale);
    set_vehicle_density(scale);
}

pub fn ped_density() -> f32 {
    f32::from_bits(PED_SCALE.load(Ordering::Acquire))
}

pub fn vehicle_density() -> f32 {
    f32::from_bits(VEHICLE_SCALE.load(Ordering::Acquire))
}

/// Applies `LARP_POPULATION_DENSITY`, then overrides individually with
/// `LARP_PED_DENSITY` and `LARP_VEHICLE_DENSITY`.
pub fn apply_env() {
    if let Ok(raw) = std::env::var("LARP_POPULATION_DENSITY")
        && let Some(v) = parse_density(&raw)
    {
        set_population_density(Some(v));
    }
    if let Ok(raw) = std::env::var("LARP_PED_DENSITY")
        && let Some(v) = parse_density(&raw)
    {
        set_ped_density(Some(v));
    }
    if let Ok(raw) = std::env::var("LARP_VEHICLE_DENSITY")
        && let Some(v) = parse_density(&raw)
    {
        set_vehicle_density(Some(v));
    }
}

extern "C" fn ped_desired_enter(ret_addr: usize) -> usize {
    PED_DESIRED_STACK.with_borrow_mut(|stack| stack.push(ret_addr));
    PED_DESIRED_ORIG.load(Ordering::Acquire)
}

extern "C" fn ped_desired_leave(val: *mut f32) -> usize {
    let ret_addr = PED_DESIRED_STACK
        .with_borrow_mut(|stack| stack.pop())
        .expect("ped_desired_scale return address");
    // SAFETY: `val` points to a valid `f32` slot on the trampoline stack.
    unsafe {
        *val *= ped_density();
    }
    ret_addr
}

unsafe extern "C" {
    fn larp_ped_desired_hook();
}

std::arch::global_asm!(
    "
    .globl larp_ped_desired_hook
    .def larp_ped_desired_hook; .scl 2; .type 32; .endef
larp_ped_desired_hook:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x68
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    mov [rsp + 0x60], r10
    mov rcx, [rsp + 0x88]
    call {enter}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    mov r10, [rsp + 0x60]
    add rsp, 0x68
    pop r9
    pop r8
    pop rdx
    pop rcx
    lea r11, [rip + 2f]
    mov [rsp], r11
    jmp rax
2:
    sub rsp, 0x30
    lea rcx, [rsp + 0x20]
    movss [rcx], xmm0
    call {leave}
    mov r11, rax
    movss xmm0, [rsp + 0x20]
    add rsp, 0x30
    jmp r11
    ",
    enter = sym ped_desired_enter,
    leave = sym ped_desired_leave,
);

extern "C" fn ped_density_hook() -> f32 {
    let orig: extern "C" fn() -> f32 =
        // SAFETY: `PED_DENSITY_ORIG` is populated by `larp_loader::detour` before calls arrive.
        unsafe { std::mem::transmute(PED_DENSITY_ORIG.load(Ordering::Acquire)) };
    orig() * ped_density()
}

extern "C" fn ped_scenario_density_hook() -> f32 {
    let orig: extern "C" fn() -> f32 =
        // SAFETY: `PED_SCENARIO_DENSITY_ORIG` is populated by `larp_loader::detour` before calls arrive.
        unsafe { std::mem::transmute(PED_SCENARIO_DENSITY_ORIG.load(Ordering::Acquire)) };
    orig() * ped_density()
}

extern "C" fn vehicle_density_hook() -> f32 {
    let orig: extern "C" fn() -> f32 =
        // SAFETY: `VEHICLE_DENSITY_ORIG` is populated by `larp_loader::detour` before calls arrive.
        unsafe { std::mem::transmute(VEHICLE_DENSITY_ORIG.load(Ordering::Acquire)) };
    orig() * vehicle_density()
}

extern "C" fn vehicle_parked_density_hook() -> f32 {
    let orig: extern "C" fn() -> f32 =
        // SAFETY: `VEHICLE_PARKED_DENSITY_ORIG` is populated by `larp_loader::detour` before calls arrive.
        unsafe { std::mem::transmute(VEHICLE_PARKED_DENSITY_ORIG.load(Ordering::Acquire)) };
    orig() * vehicle_density()
}

/// Installs the population density detours. Returns `true` if at least one installed.
pub fn install(base: usize, table: &larp_game::hooks::Population) -> bool {
    let sites: [(&str, larp_game::hooks::Function, usize, &AtomicUsize); 5] = [
        (
            "ped_desired_scale",
            table.ped_desired_scale,
            larp_ped_desired_hook as *const () as usize,
            &PED_DESIRED_ORIG,
        ),
        (
            "ped_density",
            table.ped_density,
            ped_density_hook as *const () as usize,
            &PED_DENSITY_ORIG,
        ),
        (
            "ped_scenario_density",
            table.ped_scenario_density,
            ped_scenario_density_hook as *const () as usize,
            &PED_SCENARIO_DENSITY_ORIG,
        ),
        (
            "vehicle_density",
            table.vehicle_density,
            vehicle_density_hook as *const () as usize,
            &VEHICLE_DENSITY_ORIG,
        ),
        (
            "vehicle_parked_density",
            table.vehicle_parked_density,
            vehicle_parked_density_hook as *const () as usize,
            &VEHICLE_PARKED_DENSITY_ORIG,
        ),
    ];

    let mut installed = false;
    for (name, f, hook, slot) in sites {
        // SAFETY: `base + f.rva` is verified against `f.entry` by `larp_loader::detour`.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, hook, slot) } {
            Ok(()) => installed = true,
            Err(err) => tracing::warn!(hook = name, rva = format_args!("{:#x}", f.rva), ?err, "population detour failed"),
        }
    }
    installed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static STATE_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn parse_density_accepts_keywords_percentages_and_floats() {
        assert_eq!(parse_density("default"), Some(1.0));
        assert_eq!(parse_density(" OFF "), Some(1.0));
        assert_eq!(parse_density("100%"), Some(1.0));
        assert_eq!(parse_density("50%"), Some(0.5));
        assert_eq!(parse_density("200%"), Some(1.5));
        assert_eq!(parse_density("-10%"), Some(0.0));
        assert_eq!(parse_density("0.75"), Some(0.75));
        assert_eq!(parse_density("2.5"), Some(1.5));
        assert_eq!(parse_density("-0.2"), Some(0.0));
        assert_eq!(parse_density(""), None);
        assert_eq!(parse_density("   "), None);
        assert_eq!(parse_density("abc"), None);
        assert_eq!(parse_density("NaN"), None);
        assert_eq!(parse_density("inf"), None);
        assert_eq!(parse_density("NaN%"), None);
    }

    #[test]
    fn setters_clamp_and_reset_safely() {
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_population_density(None);
        assert_eq!(ped_density(), 1.0);
        assert_eq!(vehicle_density(), 1.0);

        set_ped_density(Some(2.0));
        set_vehicle_density(Some(-1.0));
        assert_eq!(ped_density(), 1.5);
        assert_eq!(vehicle_density(), 0.0);

        set_ped_density(Some(f32::NAN));
        assert_eq!(ped_density(), 1.0);

        set_population_density(Some(0.6));
        assert_eq!(ped_density(), 0.6);
        assert_eq!(vehicle_density(), 0.6);

        set_population_density(None);
    }

    #[test]
    fn apply_env_applies_global_then_individual_overrides() {
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let saved_pop = std::env::var_os("LARP_POPULATION_DENSITY");
        let saved_ped = std::env::var_os("LARP_PED_DENSITY");
        let saved_veh = std::env::var_os("LARP_VEHICLE_DENSITY");

        unsafe {
            std::env::set_var("LARP_POPULATION_DENSITY", "50%");
            std::env::set_var("LARP_PED_DENSITY", "0.25");
            std::env::remove_var("LARP_VEHICLE_DENSITY");
        }
        apply_env();
        assert_eq!(ped_density(), 0.25);
        assert_eq!(vehicle_density(), 0.5);

        unsafe {
            match saved_pop {
                Some(v) => std::env::set_var("LARP_POPULATION_DENSITY", v),
                None => std::env::remove_var("LARP_POPULATION_DENSITY"),
            }
            match saved_ped {
                Some(v) => std::env::set_var("LARP_PED_DENSITY", v),
                None => std::env::remove_var("LARP_PED_DENSITY"),
            }
            match saved_veh {
                Some(v) => std::env::set_var("LARP_VEHICLE_DENSITY", v),
                None => std::env::remove_var("LARP_VEHICLE_DENSITY"),
            }
        }
        set_population_density(None);
    }
}
