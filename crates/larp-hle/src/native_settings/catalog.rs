//! The settings catalog and storage used when native rows are bound to LMB settings.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::LazyLock;

use larp_ingame_ui::settings::Control;
use larp_ingame_ui::SettingId;

use super::joaat_lower;
use crate::ui_text;

pub const CONTROLS_TAB: u32 = 0x1b24_3adf;
pub const DISPLAY_TAB: u32 = 0x8cb1_18f1;
// FUN_14324a230 maps this tab hash to GraphicsSetting for either input tab.
pub const GRAPHICS_TAB: u32 = 0x7a62_ca2d;
pub const UI_TAB: u32 = 0xe1fa_e40b;
pub const GRAPHICS_LABEL_KEY: u32 = joaat_lower("LARP_TAB_GRAPHICS");

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum NativeRowId {
    LivePreview,
    GraphicsPreset,
    Setting(SettingId),
}

impl std::fmt::Debug for NativeRowId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LivePreview => f.write_str("LivePreview"),
            Self::GraphicsPreset => f.write_str("GraphicsPreset"),
            Self::Setting(id) => id.fmt(f),
        }
    }
}

pub(super) const PREVIEW_INDEX: usize = 0;
#[cfg(test)]
pub(super) const PRESET_INDEX: usize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Group {
    Display,
    Presets,
    Upscaling,
    Quality,
    PostProcessing,
    Advanced,
    KeyboardMouse,
    Controllers,
    Interface,
}

impl Group {
    pub const ALL: [Self; 9] = [
        Self::Display,
        Self::Presets,
        Self::Upscaling,
        Self::Quality,
        Self::PostProcessing,
        Self::Advanced,
        Self::KeyboardMouse,
        Self::Controllers,
        Self::Interface,
    ];

    pub const fn tab(self) -> u32 {
        match self {
            Self::Display => DISPLAY_TAB,
            Self::Presets | Self::Upscaling | Self::Quality | Self::PostProcessing | Self::Advanced => GRAPHICS_TAB,
            Self::KeyboardMouse | Self::Controllers => CONTROLS_TAB,
            Self::Interface => UI_TAB,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Display => "Display & HDR",
            Self::Presets => "Preset",
            Self::Upscaling => "Upscaling & Frame Generation",
            Self::Quality => "Quality & Ray Tracing",
            Self::PostProcessing => "Post-Processing",
            Self::Advanced => "Advanced",
            Self::KeyboardMouse => "Keyboard & Mouse",
            Self::Controllers => "Controllers",
            Self::Interface => "Performance Overlay",
        }
    }

    pub const fn text_key(self) -> u32 {
        match self {
            Self::Display => joaat_lower("LARP_SETTINGS_GROUP_DISPLAY"),
            Self::Presets => joaat_lower("LARP_SETTINGS_GROUP_PRESETS"),
            Self::Upscaling => joaat_lower("LARP_SETTINGS_GROUP_UPSCALING"),
            Self::Quality => joaat_lower("LARP_SETTINGS_GROUP_QUALITY"),
            Self::PostProcessing => joaat_lower("LARP_SETTINGS_GROUP_POST_PROCESSING"),
            Self::Advanced => joaat_lower("LARP_SETTINGS_GROUP_ADVANCED"),
            Self::KeyboardMouse => joaat_lower("LARP_SETTINGS_GROUP_KEYBOARD_MOUSE"),
            Self::Controllers => joaat_lower("LARP_SETTINGS_GROUP_CONTROLLERS"),
            Self::Interface => joaat_lower("LARP_SETTINGS_GROUP_INTERFACE"),
        }
    }
}

pub struct NativeRow {
    pub id: NativeRowId,
    pub group: Group,
    pub label: &'static str,
}

macro_rules! rows {
    ($($group:ident { $($id:ident => $label:literal),+ $(,)? })+) => {
        pub const ROWS: &[NativeRow] = &[
            NativeRow { id: NativeRowId::LivePreview, group: Group::Display, label: ui_text::LIVE_PREVIEW_LABEL },
            NativeRow { id: NativeRowId::GraphicsPreset, group: Group::Presets, label: ui_text::GRAPHICS_PRESET_LABEL },
            $($(NativeRow { id: NativeRowId::Setting(SettingId::$id), group: Group::$group, label: $label }),+),+
        ];
    };
}

rows! {
    Display {
        WindowMode => "Window Mode",
        Resolution => "Resolution",
        Refresh => "Frame Rate Limit",
        Vsync => "VSync",
        Hdr => "HDR Output",
        HdrPeak => "HDR Peak Brightness",
        HdrPaperWhite => "HDR Paper White",
        HdrBrightness => "HDR Brightness",
    }
    Upscaling {
        Upscaler => "Upscaler",
        UpscaleQuality => "Upscaling Quality",
        FrameGen => "Frame Generation",
        SharpenMode => "Sharpening Mode",
        Sharpening => "Sharpening",
        Reflex => "NVIDIA Reflex",
        RayReconstruction => "DLSS Ray Reconstruction",
    }
    Quality {
        TextureDetail => "Texture Detail",
        RtQuality => "Ray Tracing Quality",
        RtGiUltra => "Ultra Ray-Traced GI",
    }
    PostProcessing {
        MotionBlur => "Motion Blur",
        DepthOfField => "Depth of Field",
        HeatHaze => "Heat Haze",
        Vignette => "Vignette",
    }
    Advanced {
        DlssPreset => "DLSS Model Preset",
        RrMode => "Ray Reconstruction Quality",
        StreamlineFg => "Frame Gen Backend",
        FrameWarp => "Reflex 2 Frame Warp",
        DlssNr => "DLSS 5 Neural Rendering",
    }
    KeyboardMouse {
        KbmEnabled => "Mouse & Keyboard",
        ControlPreset => "Keyboard & Mouse Preset",
        KeyboardDriving => "Keyboard Driving",
        FirstPerson => "First-Person View",
    }
    Controllers {
        Prompts => "Button Prompts",
        PadFirstPerson => "First-Person Shortcut",
        DsTriggers => "DualSense Adaptive Triggers",
        DsHaptics => "DualSense Haptics",
        TouchpadMap => "DualSense Touchpad Map",
    }
    Interface {
        PerfHud => "Performance Overlay",
    }
}

pub const OVERLAY_ONLY: [SettingId; 5] =
    [SettingId::ReduceMotion, SettingId::PadChord, SettingId::BootHint, SettingId::MenuStyle, SettingId::Language];

const DLSS_PRESET_CHOICES: [u8; 5] = [0, 2, 4, 3, 1];
const PROMPT_CHOICES: [u8; 5] = [0, 1, 2, 4, 3];
const CONTROL_PRESET_CHOICES: [u8; 3] = [0, 1, 2];

impl NativeRow {
    pub(super) fn in_group(&self, group: Group, preview_enabled: bool) -> bool {
        match self.id {
            NativeRowId::LivePreview => preview_enabled && matches!(group, Group::Display | Group::Presets),
            NativeRowId::GraphicsPreset => self.group == group,
            NativeRowId::Setting(id) => self.group == group && id.listed(),
        }
    }

    pub(super) const fn control(&self) -> Control {
        match self.id {
            NativeRowId::LivePreview => Control::Toggle,
            NativeRowId::GraphicsPreset => Control::Choice,
            NativeRowId::Setting(id) => id.spec().control,
        }
    }

    fn cached(&self) -> Option<&'static RowCache> {
        let base = ROWS.as_ptr() as usize;
        let ptr = (self as *const NativeRow) as usize;
        let stride = size_of::<NativeRow>();
        if ptr >= base && (ptr - base) % stride == 0 {
            let idx = (ptr - base) / stride;
            if idx < ROWS.len() {
                return Some(&ROW_CACHE[idx]);
            }
        }
        None
    }

    pub fn label_key(&self) -> u32 {
        self.cached()
            .map_or_else(|| joaat_lower(&format!("LARP_SETTINGS_{:?}_NAME", self.id)), |c| c.label_key)
    }

    pub fn description_key(&self) -> u32 {
        self.cached().map_or_else(
            || joaat_lower(&format!("LARP_SETTINGS_{:?}_DESC", self.id)),
            |c| c.description_key,
        )
    }

    pub fn restart_key(&self) -> u32 {
        self.cached().map_or_else(
            || joaat_lower(&format!("LARP_SETTINGS_{:?}_DESC_RESTART", self.id)),
            |c| c.restart_key,
        )
    }

    pub(super) fn rr_body(&self) -> Option<(u32, &'static str)> {
        match self.id {
            NativeRowId::Setting(SettingId::UpscaleQuality) => Some((joaat_lower("LARP_SR_QUALITY_RR_BODY"),
                "Controlled by Ray Reconstruction Quality while DLSS Ray Reconstruction is active.")),
            NativeRowId::Setting(SettingId::DlssPreset) => Some((joaat_lower("LARP_SR_MODEL_RR_BODY"),
                "Uses the Ray Reconstruction model while DLSS Ray Reconstruction is active.")),
            _ => None,
        }
    }

    pub fn option_key(&self, index: u32) -> u32 {
        if let Some(cache) = self.cached() {
            if let Some(&key) = cache.option_keys.get(index as usize) {
                return key;
            }
        }
        joaat_lower(&format!("LARP_SETTINGS_{:?}_VALUE_{index}", self.id))
    }

    pub(super) fn choice_name_key(&self, index: u32) -> u32 {
        if let Some(cache) = self.cached() {
            if let Some(&key) = cache.choice_name_keys.get(index as usize) {
                return key;
            }
        }
        joaat_lower(&format!("LARP_SETTINGS_{:?}_CAPTION_{index}", self.id))
    }

    pub fn option_count(&self) -> u32 {
        self.cached().map_or_else(
            || (0..).take_while(|&index| self.option_label(index).is_some()).count() as u32,
            |c| c.option_count,
        )
    }

    fn description(&self) -> String {
        match self.id {
            NativeRowId::LivePreview => ui_text::LIVE_PREVIEW_DESCRIPTION.to_owned(),
            NativeRowId::GraphicsPreset => ui_text::GRAPHICS_PRESET_DESCRIPTION.to_owned(),
            NativeRowId::Setting(id) => id.spec().blurb.join(" "),
        }
    }

    fn restart_description(&self) -> String {
        if self.id == NativeRowId::Setting(SettingId::Resolution) {
            return "Sets the title display size at startup. Restart the game to apply the new resolution.".to_owned();
        }
        let restart = match self.id {
            NativeRowId::GraphicsPreset => ui_text::GRAPHICS_PRESET_RESTART,
            _ => "Restart the game to apply the new value.",
        };
        format!("{} {restart}", self.description())
    }

    /// Lowest stop, highest stop and the smallest gap between stops of a FLOAT row.
    pub fn float_range(&self) -> Option<(f32, f32, f32)> {
        if let Some(cache) = self.cached() {
            return cache.float_range;
        }
        let last = self.option_count().checked_sub(1)?;
        let stops: Vec<f32> = (0..=last).map(|index| self.parse_float_stop(index)).collect::<Option<_>>()?;
        let step = stops
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .min_by(f32::total_cmp)?;
        Some((stops[0], stops[stops.len() - 1], step))
    }

    pub fn option_label(&self, index: u32) -> Option<&'static str> {
        let choice = usize::from(self.overlay_choice(index)?);
        match self.id {
            NativeRowId::LivePreview => None,
            NativeRowId::GraphicsPreset => Some(ui_text::GRAPHICS_PRESET_OPTIONS[choice]),
            NativeRowId::Setting(id) => Some(id.spec().options[choice]),
        }
    }

    fn native_choices(&self) -> Option<&'static [u8]> {
        match self.id {
            NativeRowId::Setting(SettingId::DlssPreset) => Some(&DLSS_PRESET_CHOICES),
            NativeRowId::Setting(SettingId::Prompts) => Some(&PROMPT_CHOICES),
            NativeRowId::Setting(SettingId::ControlPreset) => Some(&CONTROL_PRESET_CHOICES),
            _ => None,
        }
    }

    fn overlay_choice(&self, index: u32) -> Option<u8> {
        let index = usize::try_from(index).ok()?;
        if let Some(choices) = self.native_choices() {
            return choices.get(index).copied();
        }
        match self.id {
            NativeRowId::LivePreview => (index <= 1).then_some(index as u8),
            NativeRowId::GraphicsPreset => ui_text::GRAPHICS_PRESET_OPTIONS.get(index).map(|_| index as u8),
            NativeRowId::Setting(id) => id.spec().options.get(index).map(|_| index as u8),
        }
    }

    fn native_index(&self, choice: u8) -> Option<u32> {
        if let Some(choices) = self.native_choices() {
            return choices.iter().position(|&value| value == choice).map(|index| index as u32);
        }
        self.overlay_choice(u32::from(choice)).map(u32::from)
    }

    fn parse_float_stop(&self, index: u32) -> Option<f32> {
        if self.control() != Control::Slider {
            return None;
        }
        let label = self.option_label(index)?;
        if label == "Off" {
            return Some(0.0);
        }
        label.split_ascii_whitespace().next()?.parse().ok()
    }

    /// Physical units for a FLOAT row, using the existing menu's supported stops.
    pub fn float_stop(&self, index: u32) -> Option<f32> {
        if let Some(cache) = self.cached() {
            return cache.float_stops.get(index as usize).copied();
        }
        self.parse_float_stop(index)
    }

    fn nearest_stop(&self, value: f32) -> Option<u32> {
        let last = self.option_count().checked_sub(1)?;
        if !(self.float_stop(0)?..=self.float_stop(last)?).contains(&value) {
            return None;
        }
        (0..=last)
            .filter_map(|i| Some((i, (value - self.float_stop(i)?).abs())))
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i)
    }
}

struct RowCache {
    label_key: u32,
    description_key: u32,
    restart_key: u32,
    option_count: u32,
    option_keys: Vec<u32>,
    choice_name_keys: Vec<u32>,
    float_stops: Vec<f32>,
    float_range: Option<(f32, f32, f32)>,
}

static ROW_CACHE: LazyLock<Vec<RowCache>> = LazyLock::new(|| {
    ROWS.iter()
        .map(|row| {
            let label_key = joaat_lower(&format!("LARP_SETTINGS_{:?}_NAME", row.id));
            let description_key = joaat_lower(&format!("LARP_SETTINGS_{:?}_DESC", row.id));
            let restart_key = joaat_lower(&format!("LARP_SETTINGS_{:?}_DESC_RESTART", row.id));
            let option_count =
                (0..).take_while(|&index| row.option_label(index).is_some()).count() as u32;
            let option_keys: Vec<u32> = (0..option_count)
                .map(|i| joaat_lower(&format!("LARP_SETTINGS_{:?}_VALUE_{i}", row.id)))
                .collect();
            let choice_name_keys: Vec<u32> = if row.control() == Control::Choice {
                (0..option_count)
                    .map(|i| joaat_lower(&format!("LARP_SETTINGS_{:?}_CAPTION_{i}", row.id)))
                    .collect()
            } else {
                Vec::new()
            };
            let float_stops: Vec<f32> = if row.control() == Control::Slider {
                (0..option_count)
                    .filter_map(|i| row.parse_float_stop(i))
                    .collect()
            } else {
                Vec::new()
            };
            let float_range = if float_stops.len() >= 2 && float_stops.len() == option_count as usize {
                float_stops
                    .windows(2)
                    .map(|pair| pair[1] - pair[0])
                    .min_by(f32::total_cmp)
                    .map(|step| (float_stops[0], float_stops[float_stops.len() - 1], step))
            } else {
                None
            };
            RowCache {
                label_key,
                description_key,
                restart_key,
                option_count,
                option_keys,
                choice_name_keys,
                float_stops,
                float_range,
            }
        })
        .collect()
});

fn for_each_text(
    mut f: impl FnMut(u32, &str) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    f(GRAPHICS_LABEL_KEY, "Graphics")?;
    for group in Group::ALL {
        f(group.text_key(), group.title())?;
    }
    for row in ROWS {
        f(row.label_key(), row.label)?;
        if let Some((key, body)) = row.rr_body() {
            f(key, body)?;
        }
        f(row.description_key(), &row.description())?;
        if row.id != NativeRowId::LivePreview {
            f(row.restart_key(), &row.restart_description())?;
        }
        for (index, label) in (0..).map_while(|index| row.option_label(index)).enumerate() {
            f(row.option_key(index as u32), label)?;
            if row.control() == Control::Choice {
                f(row.choice_name_key(index as u32), &format!("{}: {label}", row.label))?;
            }
        }
    }
    Ok(())
}

pub(super) fn register_text() -> Result<(), &'static str> {
    for_each_text(ui_text::register_static)
}

enum CellStorage {
    Bool(UnsafeCell<u8>),
    UintDisplayValue(UnsafeCell<u32>),
    FloatSlider(UnsafeCell<f32>),
}

// SAFETY: no safe API reads or writes these cells. Title access and the unsafe Rust
// accessors must be serialized on the UI thread while rows point into the registry.
unsafe impl Sync for CellStorage {}

impl CellStorage {
    const fn new(control: Control) -> Self {
        match control {
            Control::Toggle => Self::Bool(UnsafeCell::new(0)),
            Control::Choice => Self::UintDisplayValue(UnsafeCell::new(0)),
            Control::Slider => Self::FloatSlider(UnsafeCell::new(0.0)),
        }
    }

    fn address(&self) -> *mut c_void {
        match self {
            Self::Bool(cell) => cell.get().cast(),
            Self::UintDisplayValue(cell) => cell.get().cast(),
            Self::FloatSlider(cell) => cell.get().cast(),
        }
    }

    unsafe fn seed(&self, row: &NativeRow, choice: u8) -> Option<()> {
        let index = row.native_index(choice)?;
        // SAFETY: the caller owns serialized access to the cell; all payloads are initialized.
        unsafe {
            match self {
                Self::Bool(cell) => cell.get().write(u8::try_from(index).ok()?),
                Self::UintDisplayValue(cell) => cell.get().write(index),
                Self::FloatSlider(cell) => cell.get().write(row.float_stop(index)?),
            }
        }
        Some(())
    }

    unsafe fn native(&self) -> NativeValue {
        unsafe {
            match self {
                Self::Bool(cell) => NativeValue::Bool(cell.get().read()),
                Self::UintDisplayValue(cell) => NativeValue::Index(cell.get().read()),
                Self::FloatSlider(cell) => NativeValue::Float(cell.get().read()),
            }
        }
    }

    unsafe fn store(&self, row: &NativeRow, value: NativeValue) -> Option<()> {
        unsafe {
            match (self, value) {
                (Self::Bool(cell), NativeValue::Bool(value)) => cell.get().write(u8::from(value != 0)),
                (Self::UintDisplayValue(cell), NativeValue::Index(index)) => {
                    let count = i64::from(row.option_count());
                    if count == 0 {
                        return None;
                    }
                    cell.get().write(i64::from(index as i32).rem_euclid(count) as u32);
                }
                (Self::FloatSlider(cell), NativeValue::Float(value)) => {
                    let (min, max, _) = row.float_range()?;
                    if value.is_nan() {
                        return None;
                    }
                    let stop = row.nearest_stop(value.clamp(min, max))?;
                    cell.get().write(row.float_stop(stop)?);
                }
                _ => return None,
            }
        }
        Some(())
    }

    unsafe fn choice(&self, row: &NativeRow) -> Option<u8> {
        // SAFETY: the caller owns serialized access to the cell. Reading u8 avoids invalid bool representations.
        let index = unsafe {
            match self {
                Self::Bool(cell) => u32::from(cell.get().read()),
                Self::UintDisplayValue(cell) => cell.get().read(),
                Self::FloatSlider(cell) => row.nearest_stop(cell.get().read())?,
            }
        };
        row.overlay_choice(index)
    }
}

static CELLS: [CellStorage; ROWS.len()] = {
    let mut cells = [const { CellStorage::new(Control::Toggle) }; ROWS.len()];
    let mut i = 0;
    while i < ROWS.len() {
        cells[i] = CellStorage::new(ROWS[i].control());
        i += 1;
    }
    cells
};

/// The value a native row shows, in the row class's own representation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeValue {
    Bool(u8),
    Index(u32),
    Float(f32),
}

#[cfg(test)]
pub(super) fn row_index(id: SettingId) -> usize {
    ROWS.iter()
        .position(|row| row.id == NativeRowId::Setting(id))
        .expect("every native setting has a row")
}

pub(super) fn cell_index(ptr: *const c_void) -> Option<usize> {
    let offset = (ptr as usize).checked_sub(CELLS.as_ptr() as usize)?;
    let index = offset / size_of::<CellStorage>();
    let cell = CELLS.get(index)?;
    std::ptr::eq(ptr, cell.address().cast_const()).then_some(index)
}

/// Accepts only the exact payload address of a native row.
pub fn is_larp_cell(ptr: *const c_void) -> Option<NativeRowId> {
    Some(ROWS[cell_index(ptr)?].id)
}

pub(super) fn cell_address(index: usize) -> *mut c_void {
    CELLS[index].address()
}

///
/// # Safety
pub(super) unsafe fn seed(index: usize, choice: u8) -> Option<()> {
    // SAFETY: serialized cell access is required by the caller.
    unsafe { CELLS[index].seed(&ROWS[index], choice) }
}

///
/// # Safety
pub(super) unsafe fn cell_choice(index: usize) -> Option<u8> {
    unsafe { CELLS[index].choice(&ROWS[index]) }
}

pub(super) unsafe fn native_value(index: usize) -> NativeValue {
    unsafe { CELLS[index].native() }
}

pub(super) unsafe fn store_native(index: usize, value: NativeValue) -> Option<()> {
    unsafe { CELLS[index].store(&ROWS[index], value) }
}

#[cfg(test)]
pub(crate) fn cell_round_trip(row: &NativeRow, index: u32) -> Option<u8> {
    let cell = CellStorage::new(row.control());
    // SAFETY: the local cell is never shared.
    unsafe {
        cell.seed(row, row.overlay_choice(index)?)?;
        cell.choice(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_places_all_settings_once_and_registers_distinct_text_hashes() {
        let ids: HashSet<_> = ROWS.iter().filter_map(|row| match row.id {
            NativeRowId::Setting(id) => Some(id),
            NativeRowId::LivePreview | NativeRowId::GraphicsPreset => None,
        }).collect();
        assert_eq!(ROWS.len(), ids.len() + 2);
        assert_eq!(ROWS[PREVIEW_INDEX].id, NativeRowId::LivePreview);
        assert_eq!(ROWS[PRESET_INDEX].id, NativeRowId::GraphicsPreset);
        let native: HashSet<_> = SettingId::ALL.into_iter().filter(|id| !OVERLAY_ONLY.contains(id)).collect();
        assert_eq!(ids, native);
        for (tab, expected) in [
            (DISPLAY_TAB, 9),
            (GRAPHICS_TAB, 20),
            (CONTROLS_TAB, 9),
            (UI_TAB, 1),
        ] {
            assert_eq!(
                ROWS.iter().filter(|row| Group::ALL.into_iter().any(|group| group.tab() == tab && row.in_group(group, true))).count(),
                expected
            );
        }
        let mut seen = HashSet::new();
        for_each_text(|key, label| {
            assert!(seen.insert(key), "collision on {label} ({key:#x})");
            assert!(!label.is_empty());
            Ok(())
        })
        .unwrap();
        register_text().unwrap();
        let captions: usize = ROWS.iter().filter(|row| row.control() == Control::Choice)
            .map(|row| row.option_count() as usize).sum();
        assert_eq!(seen.len(), 396 + captions);
    }

    #[test]
    fn the_graphics_preset_row_leads_the_graphics_tab_with_the_launcher_presets() {
        let row = &ROWS[PRESET_INDEX];
        assert_eq!((row.label, row.group, row.control()), ("Graphics Preset", Group::Presets, Control::Choice));
        assert_eq!(Group::ALL.into_iter().find(|group| group.tab() == GRAPHICS_TAB), Some(Group::Presets));
        assert_eq!(
            (0..).map_while(|index| row.option_label(index)).collect::<Vec<_>>(),
            ["Custom", "Low-End PC", "Series S", "Series X", "PS5 Pro", "High-End PC"]
        );
        assert_eq!(row.option_count(), 6);
        for index in 0..6 {
            assert_eq!(cell_round_trip(row, index), Some(index as u8));
            assert_eq!(row.native_index(index as u8), Some(index));
        }
        assert_eq!(row.native_index(6), None);
        assert_eq!(
            row.description(),
            "Applies a balanced graphics preset (Low-End PC, Series S, Series X, PS5 Pro, or High-End PC) matching the launcher. Keeps your resolution, HDR, controls, and visual toggles."
        );
        assert_eq!(
            row.restart_description(),
            format!("{} Restart the game to apply console tier and quality changes.", row.description())
        );
        let keys = [row.label_key(), row.description_key(), row.restart_key()];
        assert_eq!(
            keys,
            [
                joaat_lower("LARP_SETTINGS_GraphicsPreset_NAME"),
                joaat_lower("LARP_SETTINGS_GraphicsPreset_DESC"),
                joaat_lower("LARP_SETTINGS_GraphicsPreset_DESC_RESTART"),
            ]
        );
        assert_eq!(row.option_key(5), joaat_lower("LARP_SETTINGS_GraphicsPreset_VALUE_5"));
        let labels = |preview| -> Vec<_> { ROWS.iter().filter(|row| row.in_group(Group::Presets, preview)).map(|row| row.label).collect() };
        assert_eq!(labels(true), ["Live Preview", "Graphics Preset"]);
        assert_eq!(labels(false), ["Graphics Preset"]);
    }

    fn labels(group: Group) -> Vec<&'static str> {
        ROWS.iter().filter(|row| row.in_group(group, true)).map(|row| row.label).collect()
    }

    fn options(id: SettingId) -> Vec<&'static str> {
        let row = &ROWS[row_index(id)];
        (0..).map_while(|index| row.option_label(index)).collect()
    }

    #[test]
    fn every_tab_reads_like_a_pc_port_without_prefixes_or_overlay_leftovers() {
        assert_eq!(
            Group::ALL.map(Group::title),
            [
                "Display & HDR",
                "Preset",
                "Upscaling & Frame Generation",
                "Quality & Ray Tracing",
                "Post-Processing",
                "Advanced",
                "Keyboard & Mouse",
                "Controllers",
                "Performance Overlay",
            ]
        );
        assert_eq!(
            labels(Group::Display),
            [
                "Live Preview",
                "Window Mode",
                "Resolution",
                "Frame Rate Limit",
                "VSync",
                "HDR Output",
                "HDR Peak Brightness",
                "HDR Paper White",
                "HDR Brightness",
            ]
        );
        assert_eq!(labels(Group::Presets), ["Live Preview", "Graphics Preset"]);
        assert_eq!(
            labels(Group::Upscaling),
            [
                "Upscaler",
                "Upscaling Quality",
                "Frame Generation",
                "Sharpening Mode",
                "Sharpening",
                "NVIDIA Reflex",
                "DLSS Ray Reconstruction",
            ]
        );
        assert_eq!(labels(Group::Quality), ["Texture Detail", "Ray Tracing Quality", "Ultra Ray-Traced GI"]);
        assert_eq!(labels(Group::PostProcessing), ["Motion Blur", "Depth of Field", "Heat Haze", "Vignette"]);
        assert_eq!(
            labels(Group::Advanced),
            [
                "DLSS Model Preset",
                "Ray Reconstruction Quality",
                "Frame Gen Backend",
                "Reflex 2 Frame Warp",
            ]
        );
        assert_eq!(
            labels(Group::KeyboardMouse),
            ["Mouse & Keyboard", "Keyboard & Mouse Preset", "Keyboard Driving", "First-Person View"]
        );
        assert_eq!(
            labels(Group::Controllers),
            [
                "Button Prompts",
                "First-Person Shortcut",
                "DualSense Adaptive Triggers",
                "DualSense Haptics",
                "DualSense Touchpad Map",
            ]
        );
        assert_eq!(labels(Group::Interface), ["Performance Overlay"]);
        assert_eq!(options(SettingId::PerfHud), ["Off", "Compact", "Detailed"]);
        for row in ROWS {
            assert!(!row.label.starts_with("PC "), "{}", row.label);
        }
        for id in OVERLAY_ONLY {
            assert!(ROWS.iter().all(|row| row.id != NativeRowId::Setting(id)), "{id:?}");
        }
        let dlss5 = &ROWS[row_index(SettingId::DlssNr)];
        assert_eq!(dlss5.label, "DLSS 5 Neural Rendering");
        for preview in [false, true] {
            assert!(Group::ALL.into_iter().all(|group| !dlss5.in_group(group, preview)));
        }
    }

    #[test]
    fn choice_rows_show_pc_port_option_labels_in_native_order() {
        assert_eq!(options(SettingId::WindowMode), ["Borderless", "Fullscreen", "Windowed"]);
        assert_eq!(options(SettingId::SharpenMode), ["NVIDIA NIS", "FidelityFX CAS"]);
        assert_eq!(options(SettingId::StreamlineFg), ["Auto", "NVIDIA Streamline"]);
        assert_eq!(options(SettingId::PadFirstPerson), ["Off", "L3 + R3", "Steam Right Grip"]);
        assert_eq!(options(SettingId::ControlPreset), ["Stock", "Vodka", "Classic"]);
        assert_eq!(options(SettingId::Prompts), ["Auto", "Xbox", "PlayStation", "Steam", "Keyboard"]);
        let prompts = &ROWS[row_index(SettingId::Prompts)];
        assert_eq!(cell_round_trip(prompts, 3), Some(larp_ingame_ui::settings::value::PROMPTS_STEAM));
        assert_eq!(cell_round_trip(prompts, 4), Some(larp_ingame_ui::settings::value::PROMPTS_KEYBOARD));
        let preset = &ROWS[row_index(SettingId::ControlPreset)];
        assert_eq!(preset.native_index(2), Some(2));
        assert_eq!(cell_round_trip(preset, 2), Some(2));
    }

    #[test]
    fn slider_steps_are_the_smallest_gap_between_stops() {
        let range = |id| ROWS[row_index(id)].float_range().unwrap();
        assert_eq!(range(SettingId::HdrPeak), (400.0, 10000.0, 100.0));
        assert_eq!(range(SettingId::HdrPaperWhite), (80.0, 500.0, 20.0));
        let (min, max, step) = range(SettingId::Sharpening);
        assert_eq!((min, max), (0.0, 1.0));
        assert!((step - 0.1).abs() < 1e-6);
        let brightness = &ROWS[row_index(SettingId::HdrBrightness)];
        let (min, max, step) = brightness.float_range().unwrap();
        assert_eq!((min, max, brightness.option_count()), (0.5, 2.0, 31));
        assert!((step - 0.05).abs() < 1e-5);
        assert_eq!(brightness.float_stop(u32::from(SettingId::HdrBrightness.spec().default)), Some(1.0));
        assert_eq!(ROWS[row_index(SettingId::Upscaler)].float_range(), None);
    }

    #[test]
    fn edited_native_values_wrap_snap_and_normalize_before_reaching_the_backend() {
        let local = |id| {
            let row = &ROWS[row_index(id)];
            (row, CellStorage::new(row.control()))
        };
        let (blur, cell) = local(SettingId::MotionBlur);
        unsafe {
            cell.store(blur, NativeValue::Index(7)).unwrap();
            assert_eq!(cell.native(), NativeValue::Index(0));
            cell.store(blur, NativeValue::Index(u32::MAX)).unwrap();
            assert_eq!(cell.native(), NativeValue::Index(6));
            assert_eq!(cell.choice(blur), Some(6));
            assert_eq!(cell.store(blur, NativeValue::Float(1.0)), None);
        }
        let (peak, cell) = local(SettingId::HdrPeak);
        unsafe {
            cell.store(peak, NativeValue::Float(1570.0)).unwrap();
            assert_eq!(cell.native(), NativeValue::Float(1600.0));
            cell.store(peak, NativeValue::Float(12000.0)).unwrap();
            assert_eq!(cell.native(), NativeValue::Float(10000.0));
            assert_eq!(cell.store(peak, NativeValue::Float(f32::NAN)), None);
        }
        let (hdr, cell) = local(SettingId::Hdr);
        unsafe {
            cell.store(hdr, NativeValue::Bool(7)).unwrap();
            assert_eq!(cell.native(), NativeValue::Bool(1));
            assert_eq!(cell.choice(hdr), Some(1));
        }
    }

    #[test]
    fn only_exact_cell_addresses_are_owned() {
        assert_eq!(is_larp_cell(std::ptr::null()), None);
        assert_eq!(is_larp_cell(CELLS.as_ptr().cast()), None);
        for (row, cell) in ROWS.iter().zip(&CELLS) {
            let ptr = cell.address().cast_const();
            assert_eq!(is_larp_cell(ptr), Some(row.id));
            assert_eq!(is_larp_cell(ptr.wrapping_byte_add(1)), None);
        }
    }

    #[test]
    fn native_choices_preserve_preset_m_and_all_seven_blur_strengths() {
        let dlss = &ROWS[row_index(SettingId::DlssPreset)];
        let blur = &ROWS[row_index(SettingId::MotionBlur)];
        assert_eq!(
            (0..5)
                .map(|i| dlss.option_label(i).unwrap())
                .collect::<Vec<_>>(),
            ["Auto", "Preset K", "Preset M", "Preset L", "Preset J"]
        );
        assert_eq!(cell_round_trip(dlss, 2), Some(4));
        assert_eq!(dlss.native_index(1), Some(4));
        assert_eq!(cell_round_trip(dlss, 4), Some(1));
        assert_eq!(dlss.option_label(5), None);
        assert_eq!(
            (0..7)
                .map(|i| blur.option_label(i).unwrap())
                .collect::<Vec<_>>(),
            ["Off", "25%", "50%", "75%", "100%", "150%", "200%"]
        );
        assert_eq!(blur.option_label(7), None);
    }

    #[test]
    fn a_float_cell_snaps_within_range_and_rejects_invalid_values() {
        let row = &ROWS[row_index(SettingId::HdrPeak)];
        assert_eq!(row.nearest_stop(1570.0), Some(12));
        assert_eq!(row.nearest_stop(1500.0), Some(11));
        assert_eq!(row.nearest_stop(10000.0), Some(96));
        for value in [399.9, 10000.1, f32::NAN, f32::INFINITY] {
            assert_eq!(row.nearest_stop(value), None);
        }
    }
}
