//! Core options. A key is `blastcore_` plus the Genesis Plus GX option suffix,
//! with GPGX's value strings, so a frontend's GPGX settings carry over one to
//! one (docs/RETROPAL.md). The options are offered with `SET_CORE_OPTIONS_V2`
//! when the frontend reports options version 2 or later, otherwise with
//! `SET_VARIABLES`; the v1 call is never made.

use super::abi::*;
use super::environment;
use super::ntsc::Ntsc;
use crate::machine::Setup;
use crate::sms::Console;
use std::ffi::{CStr, CString, c_uint, c_void};
use std::ptr;
use std::sync::OnceLock;

struct Def {
    key: &'static CStr,
    desc: &'static CStr,
    info: &'static CStr,
    category: &'static CStr,
    /// Value and label pairs.
    values: &'static [(&'static CStr, &'static CStr)],
    default: &'static CStr,
}

const OFF_ON: &[(&CStr, &CStr)] = &[(c"disabled", c"Disabled"), (c"enabled", c"Enabled")];

const CATEGORIES: [(&CStr, &CStr, &CStr); 5] = [
    (
        c"system",
        c"System",
        c"Console model, region and video timing.",
    ),
    (
        c"video",
        c"Video",
        c"Aspect ratio, visible area, filters and frameskip.",
    ),
    (c"input", c"Input", c"Light guns and Mega Mouse."),
    (c"audio", c"Audio", c"Sound hardware."),
    (
        c"hacks",
        c"Emulation Hacks",
        c"Changes that depart from the original hardware.",
    ),
];

const DEFS: &[Def] = &[
    Def {
        key: c"blastcore_system_hw",
        desc: c"System Hardware",
        info: c"Console to emulate. Auto picks it from the file extension. Master System content can also run as an SG-1000, Mark III (a Japanese console) or Game Gear. Mega Drive content always runs on a Mega Drive, and Master System content on a Master System when 'Mega Drive / Genesis' is chosen.",
        category: c"system",
        values: &[
            (c"auto", c"Auto"),
            (c"sg-1000", c"SG-1000"),
            (c"sg-1000 II", c"SG-1000 II"),
            (c"mark-III", c"Mark III"),
            (c"master system", c"Master System"),
            (c"master system II", c"Master System II"),
            (c"game gear", c"Game Gear"),
            (c"mega drive / genesis", c"Mega Drive / Genesis"),
        ],
        default: c"auto",
    },
    Def {
        key: c"blastcore_region_detect",
        desc: c"System Region",
        info: c"Console region. Auto follows the cartridge header. Changing it restarts the game and keeps its battery save.",
        category: c"system",
        values: &[
            (c"auto", c"Auto"),
            (c"ntsc-u", c"NTSC-U"),
            (c"pal", c"PAL"),
            (c"ntsc-j", c"NTSC-J"),
        ],
        default: c"auto",
    },
    Def {
        key: c"blastcore_vdp_mode",
        desc: c"Force VDP Mode",
        info: c"Run at 60 Hz (NTSC) or 50 Hz (PAL) timing whatever the region. Changing it restarts the game and keeps its battery save.",
        category: c"system",
        values: &[
            (c"auto", c"Disabled"),
            (c"60hz", c"NTSC (60 Hz)"),
            (c"50hz", c"PAL (50 Hz)"),
        ],
        default: c"auto",
    },
    Def {
        key: c"blastcore_aspect_ratio",
        desc: c"Core-Provided Aspect Ratio",
        info: c"Display aspect ratio. Auto uses the pixel aspect of the console's region (NTSC or PAL); Uncorrected shows square pixels.",
        category: c"video",
        values: &[
            (c"auto", c"Auto"),
            (c"NTSC PAR", c"NTSC PAR"),
            (c"PAL PAR", c"PAL PAR"),
            (c"4:3", c"4:3"),
            (c"Uncorrected", c"Uncorrected"),
        ],
        default: c"auto",
    },
    Def {
        key: c"blastcore_left_border",
        desc: c"Hide Master System Side Borders",
        info: c"When a Master System game blanks the leftmost 8 pixels, hide that column, or 8 pixels on both sides to keep the picture centred.",
        category: c"video",
        values: &[
            (c"disabled", c"Disabled"),
            (c"left border", c"Left Border Only"),
            (c"left & right borders", c"Left & Right Borders"),
        ],
        default: c"disabled",
    },
    Def {
        key: c"blastcore_gg_extra",
        desc: c"Game Gear Extended Screen",
        info: c"Show the full 256x192 picture the Game Gear renders instead of its 160x144 screen. The extra area often shows unfinished graphics.",
        category: c"video",
        values: OFF_ON,
        default: c"disabled",
    },
    Def {
        key: c"blastcore_ym2413",
        desc: c"Master System FM (YM2413)",
        info: c"Auto enables FM on Japanese NTSC Master Systems and known FM cartridges.",
        category: c"audio",
        values: &[(c"auto", c"Auto"), (c"disabled", c"Disabled"), (c"enabled", c"Enabled")],
        default: c"auto",
    },
    Def {
        key: c"blastcore_blargg_ntsc_filter",
        desc: c"NTSC Video Filter",
        info: c"Simulate the colour and horizontal resolution of an analog video connection.",
        category: c"video",
        values: &[
            (c"disabled", c"Disabled"),
            (c"monochrome", c"Monochrome"),
            (c"composite", c"Composite"),
            (c"svideo", c"S-Video"),
            (c"rgb", c"RGB"),
        ],
        default: c"disabled",
    },
    Def {
        key: c"blastcore_lcd_filter",
        desc: c"LCD Ghosting Filter",
        info: c"Mimic the slow pixel response of the Game Gear and Genesis Nomad LCD panels.",
        category: c"video",
        values: OFF_ON,
        default: c"disabled",
    },
    Def {
        key: c"blastcore_render",
        desc: c"Interlaced Mode 2 Output",
        info: c"Output format for interlaced Mega Drive video. Single Field outputs one field per frame; Double Field weaves successive even and odd fields into a 448- or 480-line frame.",
        category: c"video",
        values: &[
            (c"single field", c"Single Field"),
            (c"double field", c"Double Field"),
        ],
        default: c"single field",
    },
    Def {
        key: c"blastcore_frameskip",
        desc: c"Frameskip",
        info: c"Skip drawing frames when the frontend's audio buffer runs low. Auto skips when an underrun is likely; Manual skips below the threshold below. Emulation itself is unchanged.",
        category: c"video",
        values: &[
            (c"disabled", c"Disabled"),
            (c"auto", c"Auto"),
            (c"manual", c"Manual"),
        ],
        default: c"disabled",
    },
    Def {
        key: c"blastcore_frameskip_threshold",
        desc: c"Frameskip Threshold (%)",
        info: c"With Manual frameskip, the audio buffer occupancy below which frames are skipped.",
        category: c"video",
        values: &[
            (c"15", c"15"),
            (c"18", c"18"),
            (c"21", c"21"),
            (c"24", c"24"),
            (c"27", c"27"),
            (c"30", c"30"),
            (c"33", c"33"),
            (c"36", c"36"),
            (c"39", c"39"),
            (c"42", c"42"),
            (c"45", c"45"),
            (c"48", c"48"),
            (c"51", c"51"),
            (c"54", c"54"),
            (c"57", c"57"),
            (c"60", c"60"),
        ],
        default: c"33",
    },
    Def {
        key: c"blastcore_gun_input",
        desc: c"Light Gun Input",
        info: c"Select the input device used to aim and fire a light gun.",
        category: c"input",
        values: &[(c"lightgun", c"Light Gun"), (c"touchscreen", c"Touchscreen")],
        default: c"lightgun",
    },
    Def {
        key: c"blastcore_gun_cursor",
        desc: c"Show Light Gun Crosshair",
        info: c"Mark each connected light gun's aim point on the screen.",
        category: c"input",
        values: OFF_ON,
        default: c"disabled",
    },
    Def {
        key: c"blastcore_invert_mouse",
        desc: c"Invert Mouse Y-Axis",
        info: c"Reverse vertical motion for the Mega Mouse.",
        category: c"input",
        values: OFF_ON,
        default: c"disabled",
    },
    Def {
        key: c"blastcore_no_sprite_limit",
        desc: c"Remove Per-Line Sprite Limit",
        info: c"Draw every sprite on a line, which removes flicker. Sprite overflow and collision flags still follow the hardware, so games behave the same.",
        category: c"hacks",
        values: OFF_ON,
        default: c"disabled",
    },
];

/// Every key, for tests and frontends that list them.
#[cfg(test)]
pub(super) fn keys() -> impl Iterator<Item = &'static CStr> {
    DEFS.iter().map(|d| d.key)
}

/// Every value of `key`, default first.
#[cfg(test)]
pub(super) fn values(key: &CStr) -> Vec<&'static CStr> {
    DEFS.iter()
        .filter(|d| d.key == key)
        .flat_map(|d| {
            std::iter::once(d.default).chain(
                d.values
                    .iter()
                    .map(|&(v, _)| v)
                    .filter(move |&v| v != d.default),
            )
        })
        .collect()
}

struct Categories([CoreOptionV2Category; CATEGORIES.len() + 1]);
// SAFETY: these immutable category definitions point exclusively at static strings.
unsafe impl Sync for Categories {}
static V2_CATEGORIES: Categories = {
    const EMPTY: CoreOptionV2Category = CoreOptionV2Category {
        key: ptr::null(),
        desc: ptr::null(),
        info: ptr::null(),
    };
    let mut cats = [EMPTY; CATEGORIES.len() + 1];
    let mut i = 0;
    while i < CATEGORIES.len() {
        let (key, desc, info) = CATEGORIES[i];
        cats[i] = CoreOptionV2Category {
            key: key.as_ptr(),
            desc: desc.as_ptr(),
            info: info.as_ptr(),
        };
        i += 1;
    }
    Categories(cats)
};

// Keep the actual ABI definitions in the binary. RetroPal reads them from
// ELF relocations during its option-contract tests on the build host, using
// the standard libretro options_intl -> retro_core_options_v2 -> definitions
// pointer chain.
struct Definitions([CoreOptionV2Definition; DEFS.len() + 1]);
// SAFETY: these immutable definitions point exclusively at static strings.
unsafe impl Sync for Definitions {}
static V2: Definitions = {
    const EMPTY: CoreOptionV2Definition = CoreOptionV2Definition {
        key: ptr::null(),
        desc: ptr::null(),
        desc_categorized: ptr::null(),
        info: ptr::null(),
        info_categorized: ptr::null(),
        category_key: ptr::null(),
        values: [CoreOptionValue {
            value: ptr::null(),
            label: ptr::null(),
        }; NUM_CORE_OPTION_VALUES_MAX],
        default_value: ptr::null(),
    };
    let mut defs = [const { EMPTY }; DEFS.len() + 1];
    let mut i = 0;
    while i < DEFS.len() {
        let d = &DEFS[i];
        let entry = &mut defs[i];
        entry.key = d.key.as_ptr();
        entry.desc = d.desc.as_ptr();
        entry.info = d.info.as_ptr();
        entry.category_key = d.category.as_ptr();
        entry.default_value = d.default.as_ptr();
        let mut j = 0;
        while j < d.values.len() {
            let (value, label) = d.values[j];
            entry.values[j] = CoreOptionValue {
                value: value.as_ptr(),
                label: label.as_ptr(),
            };
            j += 1;
        }
        i += 1;
    }
    Definitions(defs)
};

struct SyncOptionsV2(CoreOptionsV2);
// SAFETY: points exclusively at immutable static category and option tables.
unsafe impl Sync for SyncOptionsV2 {}
static V2_OPTIONS: SyncOptionsV2 = SyncOptionsV2(CoreOptionsV2 {
    categories: V2_CATEGORIES.0.as_ptr(),
    definitions: V2.0.as_ptr(),
});

struct SyncOptionsV2Intl([*const CoreOptionsV2; 2]);
// SAFETY: points exclusively at immutable static `V2_OPTIONS` and null.
unsafe impl Sync for SyncOptionsV2Intl {}
static V2_OPTIONS_INTL: SyncOptionsV2Intl = SyncOptionsV2Intl([&V2_OPTIONS.0, ptr::null()]);

struct Tables {
    variables: Vec<Variable>,
    _strings: Vec<CString>,
}

// SAFETY: the tables are immutable after construction and every pointer in
// them refers to 'static data or to the owned strings kept alongside.
unsafe impl Send for Tables {}
unsafe impl Sync for Tables {}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        // SET_VARIABLES: "Description; default|other|...".
        let strings: Vec<CString> = DEFS
            .iter()
            .map(|d| {
                let mut s = format!(
                    "{}; {}",
                    d.desc.to_string_lossy(),
                    d.default.to_string_lossy()
                );
                for &(v, _) in d.values.iter().filter(|&&(v, _)| v != d.default) {
                    s.push('|');
                    s.push_str(&v.to_string_lossy());
                }
                CString::new(s).unwrap_or_default()
            })
            .collect();
        let mut variables: Vec<_> = DEFS
            .iter()
            .zip(&strings)
            .map(|(d, s)| Variable {
                key: d.key.as_ptr(),
                value: s.as_ptr(),
            })
            .collect();
        variables.push(Variable {
            key: ptr::null(),
            value: ptr::null(),
        });
        Tables {
            variables,
            _strings: strings,
        }
    })
}

/// Declare the options to the frontend (from `retro_set_environment`).
pub(super) fn declare(callback: Option<Environment>) {
    let Some(env) = callback else {
        return;
    };
    let t = tables();
    let mut version: c_uint = 0;
    if environment(callback, GET_CORE_OPTIONS_VERSION, &mut version) && version >= 2 {
        // SAFETY: `V2_OPTIONS_INTL.0[0]` is a valid static pointer to `V2_OPTIONS.0`.
        // The volatile load keeps the `V2_OPTIONS_INTL -> V2_OPTIONS -> V2` chain
        // live in `.data.rel.ro` for ELF option-table auditors.
        let v2 = unsafe { &*ptr::read_volatile(&V2_OPTIONS_INTL.0[0]) };
        let mut options = CoreOptionsV2 {
            categories: v2.categories,
            definitions: v2.definitions,
        };
        if environment(callback, SET_CORE_OPTIONS_V2, &mut options) {
            return;
        }
    }
    // SAFETY: SET_VARIABLES takes a pointer to a null-terminated array that
    // the frontend only reads; the tables live for the whole process.
    unsafe {
        env(
            SET_VARIABLES,
            t.variables.as_ptr().cast_mut().cast::<c_void>(),
        )
    };
}

fn get(callback: Option<Environment>, key: &CStr) -> Option<String> {
    let mut var = Variable {
        key: key.as_ptr(),
        value: ptr::null(),
    };
    if !environment(callback, GET_VARIABLE, &mut var) || var.value.is_null() {
        return None;
    }
    // SAFETY: the frontend returns a NUL-terminated string valid until its next call.
    Some(
        unsafe { CStr::from_ptr(var.value) }
            .to_string_lossy()
            .into_owned(),
    )
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Aspect {
    #[default]
    Auto,
    NtscPar,
    PalPar,
    FourThree,
    Uncorrected,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Frameskip {
    #[default]
    Disabled,
    Auto,
    Manual,
}

/// The option values a running game uses.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Settings {
    /// Model and region overrides; a change rebuilds the machine.
    pub(super) setup: Setup,
    pub(super) aspect: Aspect,
    /// Master System left column: 0 shown, 1 hidden, 2 hidden with 8 pixels on the right.
    pub(super) left_border: u8,
    pub(super) gg_extra: bool,
    pub(super) lcd: bool,
    pub(super) double_field: bool,
    pub(super) ntsc: Ntsc,
    pub(super) fm: Option<bool>,
    pub(super) frameskip: Frameskip,
    /// Audio buffer occupancy (percent) below which Manual frameskip skips.
    pub(super) frameskip_threshold: c_uint,
    pub(super) no_sprite_limit: bool,
    pub(super) gun_touchscreen: bool,
    pub(super) gun_cursor: bool,
    pub(super) invert_mouse: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            setup: Setup::default(),
            aspect: Aspect::Auto,
            left_border: 0,
            gg_extra: false,
            lcd: false,
            double_field: false,
            ntsc: Ntsc::Disabled,
            fm: None,
            frameskip: Frameskip::Disabled,
            frameskip_threshold: 33,
            no_sprite_limit: false,
            gun_touchscreen: false,
            gun_cursor: false,
            invert_mouse: false,
        }
    }
}

impl Settings {
    /// Read every option; a missing or unknown value keeps the default.
    pub(super) fn read(callback: Option<Environment>) -> Self {
        Self::parse(|key| get(callback, key))
    }

    pub(super) fn parse(get: impl Fn(&CStr) -> Option<String>) -> Self {
        let mut s = Self::default();
        let on = |key| get(key).as_deref() == Some("enabled");
        let hw = get(c"blastcore_system_hw");
        s.setup.console = match hw.as_deref() {
            Some("sg-1000") => Some(Console::Sg1000),
            Some("sg-1000 II") => Some(Console::Sg1000II),
            Some("mark-III") => Some(Console::MarkIII),
            Some("master system") => Some(Console::MasterSystem),
            Some("master system II") => Some(Console::MasterSystem2),
            Some("game gear") => Some(Console::GameGear),
            _ => None,
        };
        let (japan, pal) = match get(c"blastcore_region_detect").as_deref() {
            Some("ntsc-u") => (Some(false), Some(false)),
            Some("pal") => (Some(false), Some(true)),
            Some("ntsc-j") => (Some(true), Some(false)),
            _ => (None, None),
        };
        // The Mark III is a Japanese console.
        s.setup.japan = japan.or((hw.as_deref() == Some("mark-III")).then_some(true));
        s.setup.pal = match get(c"blastcore_vdp_mode").as_deref() {
            Some("60hz") => Some(false),
            Some("50hz") => Some(true),
            _ => pal,
        };
        s.aspect = match get(c"blastcore_aspect_ratio").as_deref() {
            Some("NTSC PAR") => Aspect::NtscPar,
            Some("PAL PAR") => Aspect::PalPar,
            Some("4:3") => Aspect::FourThree,
            Some("Uncorrected") => Aspect::Uncorrected,
            _ => Aspect::Auto,
        };
        s.left_border = match get(c"blastcore_left_border").as_deref() {
            Some("left border") => 1,
            Some("left & right borders") => 2,
            _ => 0,
        };
        // GPGX falls back to pointer input on frontends without core options.
        s.gun_touchscreen = matches!(
            get(c"blastcore_gun_input").as_deref(),
            None | Some("touchscreen")
        );
        s.gun_cursor = on(c"blastcore_gun_cursor");
        s.invert_mouse = on(c"blastcore_invert_mouse");
        s.gg_extra = on(c"blastcore_gg_extra");
        s.fm = match get(c"blastcore_ym2413").as_deref() {
            Some("enabled") => Some(true),
            Some("disabled") => Some(false),
            _ => None,
        };
        s.ntsc = match get(c"blastcore_blargg_ntsc_filter").as_deref() {
            Some("monochrome") => Ntsc::Monochrome,
            Some("composite") => Ntsc::Composite,
            Some("svideo") => Ntsc::Svideo,
            Some("rgb") => Ntsc::Rgb,
            _ => Ntsc::Disabled,
        };
        s.lcd = on(c"blastcore_lcd_filter");
        s.double_field = get(c"blastcore_render").as_deref() == Some("double field");
        s.frameskip = match get(c"blastcore_frameskip").as_deref() {
            Some("auto") => Frameskip::Auto,
            Some("manual") => Frameskip::Manual,
            _ => Frameskip::Disabled,
        };
        if let Some(t) = get(c"blastcore_frameskip_threshold").and_then(|v| v.parse().ok()) {
            s.frameskip_threshold = t;
        }
        s.no_sprite_limit = on(c"blastcore_no_sprite_limit");
        s
    }
}
