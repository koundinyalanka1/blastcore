//! Minimal independent declarations of the libretro v1 C ABI, referenced from
//! https://github.com/libretro/libretro-common/blob/master/include/libretro.h.
//! No external headers or crates are needed. C enums here use `c_int`.

use std::ffi::{c_char, c_int, c_uint, c_void};

pub type Environment = unsafe extern "C" fn(c_uint, *mut c_void) -> bool;
pub type Video = unsafe extern "C" fn(*const c_void, c_uint, c_uint, usize);
pub type Audio = unsafe extern "C" fn(i16, i16);
pub type AudioBatch = unsafe extern "C" fn(*const i16, usize) -> usize;
pub type InputPoll = unsafe extern "C" fn();
pub type InputState = unsafe extern "C" fn(c_uint, c_uint, c_uint, c_uint) -> i16;

pub const SET_PIXEL_FORMAT: c_uint = 10;
pub const GET_SYSTEM_DIRECTORY: c_uint = 9;
pub const SET_SUPPORT_NO_GAME: c_uint = 18;
pub const SET_INPUT_DESCRIPTORS: c_uint = 11;
pub const SET_SUPPORT_ACHIEVEMENTS: c_uint = 0x1002a;
pub const SET_MEMORY_MAPS: c_uint = 0x10024;
pub const SET_CONTENT_INFO_OVERRIDE: c_uint = 65;
pub const SET_DISK_CONTROL_INTERFACE: c_uint = 13;
pub const GET_DISK_CONTROL_INTERFACE_VERSION: c_uint = 57;
pub const SET_DISK_CONTROL_EXT_INTERFACE: c_uint = 58;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskControl {
    pub set_eject_state: extern "C" fn(bool) -> bool,
    pub get_eject_state: extern "C" fn() -> bool,
    pub get_image_index: extern "C" fn() -> c_uint,
    pub set_image_index: extern "C" fn(c_uint) -> bool,
    pub get_num_images: extern "C" fn() -> c_uint,
    pub replace_image_index: unsafe extern "C" fn(c_uint, *const GameInfo) -> bool,
    pub add_image_index: extern "C" fn() -> bool,
}

/// The extended interface begins with the same seven function pointers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskControlExt {
    pub basic: DiskControl,
    pub set_initial_image: unsafe extern "C" fn(c_uint, *const c_char) -> bool,
    pub get_image_path: unsafe extern "C" fn(c_uint, *mut c_char, usize) -> bool,
    pub get_image_label: unsafe extern "C" fn(c_uint, *mut c_char, usize) -> bool,
}
pub const MEMDESC_SYSTEM_RAM: u64 = 1 << 2;
pub const DEVICE_NONE: c_uint = 0;
pub const DEVICE_JOYPAD: c_uint = 1;
pub const GET_INPUT_BITMASKS: c_uint = 0x10033;
pub const JOYPAD_MASK: c_uint = 256;
pub const DEVICE_POINTER: c_uint = 6;
pub const DEVICE_MOUSE: c_uint = 2;
/// `RETRO_DEVICE_SUBCLASS(JOYPAD, 0)` and `(MOUSE, 0)`.
pub const DEVICE_PAD3: c_uint = 0x101;
pub const DEVICE_MEGA_MOUSE: c_uint = 0x102;
pub const DEVICE_TEAM_PLAYER: c_uint = 0x201;
pub const DEVICE_WAYPLAY: c_uint = 0x301;
pub const DEVICE_ACTIVATOR: c_uint = 0x401;
pub const DEVICE_PAD6: c_uint = 0x501;
pub const DEVICE_LIGHTGUN: c_uint = 4;
pub const DEVICE_ANALOG: c_uint = 5;
pub const DEVICE_PHASER: c_uint = 0x104;
pub const DEVICE_PADDLE: c_uint = 0x105;
pub const DEVICE_SPORTSPAD: c_uint = 0x205;
pub const DEVICE_GRAPHIC_BOARD: c_uint = 0x106;
pub const DEVICE_XE_1AP: c_uint = 0x305;
pub const DEVICE_MASTER_TAP: c_uint = 0x801;
pub const DEVICE_MENACER: c_uint = 0x204;
pub const DEVICE_JUSTIFIERS: c_uint = 0x304;
pub const SET_CONTROLLER_INFO: c_uint = 35;
pub const FORMAT_0RGB1555: c_int = 0;
pub const FORMAT_XRGB8888: c_int = 1;
pub const FORMAT_RGB565: c_int = 2;

#[repr(C)]
pub struct SystemInfo {
    pub library_name: *const c_char,
    pub library_version: *const c_char,
    pub valid_extensions: *const c_char,
    pub need_fullpath: bool,
    pub block_extract: bool,
}

#[repr(C)]
pub struct Geometry {
    pub base_width: c_uint,
    pub base_height: c_uint,
    pub max_width: c_uint,
    pub max_height: c_uint,
    pub aspect_ratio: f32,
}

#[repr(C)]
pub struct Timing {
    pub fps: f64,
    pub sample_rate: f64,
}

#[repr(C)]
pub struct AvInfo {
    pub geometry: Geometry,
    pub timing: Timing,
}

#[repr(C)]
pub struct ControllerDescription {
    pub desc: *const c_char,
    pub id: c_uint,
}

#[repr(C)]
pub struct ControllerInfo {
    pub types: *const ControllerDescription,
    pub num_types: c_uint,
}

#[repr(C)]
pub struct MemoryDescriptor {
    pub flags: u64,
    pub ptr: *mut c_void,
    pub offset: usize,
    pub start: usize,
    pub select: usize,
    pub disconnect: usize,
    pub len: usize,
    pub addrspace: *const c_char,
}

#[repr(C)]
pub struct MemoryMap {
    pub descriptors: *const MemoryDescriptor,
    pub num_descriptors: c_uint,
}

/// One entry of the `SET_CONTENT_INFO_OVERRIDE` array, which ends with a
/// null `extensions`.
#[repr(C)]
pub struct ContentInfoOverride {
    pub extensions: *const c_char,
    pub need_fullpath: bool,
    pub persistent_data: bool,
}

#[repr(C)]
pub struct GameInfo {
    pub path: *const c_char,
    pub data: *const c_void,
    pub size: usize,
    pub meta: *const c_char,
}

#[repr(C)]
pub struct InputDescriptor {
    pub port: c_uint,
    pub device: c_uint,
    pub index: c_uint,
    pub id: c_uint,
    pub description: *const c_char,
}

pub const SET_SYSTEM_AV_INFO: c_uint = 32;
pub const SET_GEOMETRY: c_uint = 37;
pub const GET_VARIABLE: c_uint = 15;
pub const SET_VARIABLES: c_uint = 16;
pub const GET_VARIABLE_UPDATE: c_uint = 17;
pub const GET_CORE_OPTIONS_VERSION: c_uint = 52;
pub const SET_CORE_OPTIONS_V2: c_uint = 67;
pub const SET_AUDIO_BUFFER_STATUS_CALLBACK: c_uint = 62;
pub const SET_MINIMUM_AUDIO_LATENCY: c_uint = 63;
pub const GET_AUDIO_VIDEO_ENABLE: c_uint = 0x1002f;
pub const NUM_CORE_OPTION_VALUES_MAX: usize = 128;

#[repr(C)]
pub struct Variable {
    pub key: *const c_char,
    pub value: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CoreOptionValue {
    pub value: *const c_char,
    pub label: *const c_char,
}

#[repr(C)]
pub struct CoreOptionV2Category {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub info: *const c_char,
}

#[repr(C)]
pub struct CoreOptionV2Definition {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub desc_categorized: *const c_char,
    pub info: *const c_char,
    pub info_categorized: *const c_char,
    pub category_key: *const c_char,
    pub values: [CoreOptionValue; NUM_CORE_OPTION_VALUES_MAX],
    pub default_value: *const c_char,
}

#[repr(C)]
pub struct CoreOptionsV2 {
    pub categories: *const CoreOptionV2Category,
    pub definitions: *const CoreOptionV2Definition,
}

/// `retro_audio_buffer_status_callback_t`: active, occupancy (0-100), underrun likely.
pub type AudioBufferStatus = unsafe extern "C" fn(bool, c_uint, bool);

#[repr(C)]
pub struct AudioBufferStatusCallback {
    pub callback: Option<AudioBufferStatus>,
}
