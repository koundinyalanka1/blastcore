//! Sega CD image lists and libretro disk control. The tray state belongs to
//! the emulated CDD, so BIOS commands and frontend actions see the same tray.
use super::{abi::*, boundary, core, environment, lifecycle};
use crate::machine::{Machine, Setup, read_disc};
use crate::scd::cd::{CD_OPEN, Cd, Disc};
use std::ffi::{CStr, c_char, c_uint};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"BCDISC\0\x01";
pub(super) const HEADER: usize = MAGIC.len() + 4 + 8;
const EMPTY: u32 = u32::MAX;

struct Entry {
    path: PathBuf,
    label: String,
    disc: Disc,
    id: u64,
}

impl Entry {
    fn open(path: PathBuf, title: Option<&str>) -> Option<Self> {
        let label = title
            .filter(|s| !s.is_empty())
            .unwrap_or(path.file_stem()?.to_str()?)
            .to_owned();
        let disc = read_disc(&path)?;
        // Independent of the path, file wrapper and playlist labels. Sample
        // once at open, never read the image during a rewind snapshot.
        let mut id = 0xcbf2_9ce4_8422_2325u64;
        disc.fingerprint(&mut |bytes| {
            for &b in bytes {
                id = (id ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        });
        Some(Self {
            path,
            label,
            disc,
            id,
        })
    }
}

pub(super) fn is_playlist(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u"))
}

pub(super) struct List {
    // add_image_index reserves a vacant slot until replace_image_index fills it.
    entries: Vec<Option<Entry>>,
    index: Option<usize>,
    // Only an original, directly loaded CUE/ISO can accept a pre-playlist state.
    original: Option<u64>,
}

impl List {
    pub(super) fn open(path: &str, initial: Option<(u32, String)>) -> Option<Self> {
        let mut entries = Vec::new();
        let mut original = None;
        if is_playlist(path) {
            let dir = Path::new(path).parent()?;
            let text = std::fs::read_to_string(path).ok()?;
            let mut label = None;
            for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
                if let Some(meta) = line.strip_prefix("#EXTINF:") {
                    label = meta.split_once(',').map(|(_, name)| name.trim());
                } else if !line.is_empty() && !line.starts_with('#') {
                    let path = dir.join(line.replace('\\', "/"));
                    entries.push(Some(Entry::open(path, label.take())?));
                }
            }
            if entries.is_empty() || entries.len() >= EMPTY as usize {
                return None;
            }
        } else {
            let entry = Entry::open(path.into(), None)?;
            original = Some(entry.id);
            entries.push(Some(entry));
        }
        // An invalid or stale frontend bookmark always starts at disc one.
        let index = initial
            .and_then(|(i, path)| {
                (entries.get(i as usize)?.as_ref()?.path == Path::new(&path)).then_some(i as usize)
            })
            .unwrap_or(0);
        Some(Self {
            entries,
            index: Some(index),
            original,
        })
    }

    fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)?.as_ref()
    }

    pub(super) fn boot(&self, dir: &Path, setup: Setup, open: bool) -> Option<Machine> {
        let disc = self
            .index
            .and_then(|i| self.entry(i))
            .map(|e| e.disc.clone());
        let mut machine = Machine::boot_disc(disc, dir, setup)?;
        if open {
            drive(&mut machine)?.set_tray_open(true);
        }
        Some(machine)
    }

    pub(super) fn header(&self) -> [u8; HEADER] {
        let mut h = [0; HEADER];
        h[..8].copy_from_slice(MAGIC);
        let index = self.index.map_or(EMPTY, |i| i as u32);
        h[8..12].copy_from_slice(&index.to_le_bytes());
        let id = self.index.and_then(|i| self.entry(i)).map_or(0, |e| e.id);
        h[12..].copy_from_slice(&id.to_le_bytes());
        h
    }

    pub(super) fn restore(&mut self, machine: &mut Machine, bytes: &[u8]) -> bool {
        let Some(body) = bytes.strip_prefix(MAGIC) else {
            // Legacy single-disc snapshots had no selection information.
            return self.original.is_some_and(|id| {
                self.index
                    .and_then(|i| self.entry(i))
                    .is_some_and(|e| e.id == id)
            }) && machine.load_state_padded(bytes);
        };
        if body.len() < 12 {
            return false;
        }
        let index = u32::from_le_bytes(body[..4].try_into().unwrap());
        let id = u64::from_le_bytes(body[4..12].try_into().unwrap());
        let (index, disc) = if index == EMPTY && id == 0 {
            (None, None)
        } else {
            let Some(entry) = self.entry(index as usize).filter(|e| e.id == id) else {
                return false;
            };
            (Some(index as usize), Some(entry.disc.clone()))
        };
        // Machine state validation checks the track number against the TOC.
        // Supply the target TOC and undo just this change if validation fails.
        let Some(cd) = drive(machine) else {
            return false;
        };
        let old = std::mem::replace(&mut cd.disc, disc);
        if !machine.load_state_padded(&body[12..]) {
            drive(machine).unwrap().disc = old;
            return false;
        }
        self.index = index;
        true
    }

    fn select(&mut self, cd: &mut Cd, i: usize) -> bool {
        if cd.status != CD_OPEN {
            return false;
        }
        if i >= self.entries.len() {
            self.index = None;
            cd.disc = None;
        } else if let Some(entry) = self.entry(i) {
            cd.disc = Some(entry.disc.clone());
            self.index = Some(i);
        } else {
            return false;
        }
        true
    }

    fn replace(&mut self, cd: &mut Cd, i: usize, path: Option<&str>) -> bool {
        if cd.status != CD_OPEN || i >= self.entries.len() {
            return false;
        }
        if let Some(path) = path {
            let Some(entry) = Entry::open(path.into(), None) else {
                return false;
            };
            if self.index == Some(i) {
                cd.disc = Some(entry.disc.clone());
            }
            self.entries[i] = Some(entry);
        } else {
            self.entries.remove(i);
            if let Some(selected) = self.index {
                if selected == i {
                    self.index = None;
                    cd.disc = None;
                } else if selected > i {
                    self.index = Some(selected - 1);
                }
            }
        }
        true
    }
}

pub(super) fn drive(machine: &mut Machine) -> Option<&mut Cd> {
    let Machine::Md(g) = machine else { return None };
    Some(&mut g.hw.scd.as_mut()?.hw.cd)
}

fn query<T: Default>(f: impl FnOnce(&List, &Cd) -> T) -> T {
    boundary(|| {
        let mut c = core();
        let Some(s) = c.session.as_mut() else {
            return T::default();
        };
        match (&s.disks, drive(&mut s.machine)) {
            (Some(list), Some(cd)) => f(list, cd),
            _ => T::default(),
        }
    })
}

fn change(f: impl FnOnce(&mut List, &mut Cd) -> bool) -> bool {
    boundary(|| {
        lifecycle(|| {
            let mut c = core();
            let Some(s) = c.session.as_mut() else {
                return false;
            };
            match (&mut s.disks, drive(&mut s.machine)) {
                (Some(list), Some(cd)) => f(list, cd),
                _ => false,
            }
        })
    })
}

extern "C" fn set_eject_state(open: bool) -> bool {
    change(|_, cd| {
        if (cd.status == CD_OPEN) != open {
            cd.set_tray_open(open);
        }
        true
    })
}

extern "C" fn get_eject_state() -> bool {
    query(|_, cd| cd.status == CD_OPEN)
}

extern "C" fn get_image_index() -> c_uint {
    query(|list, _| list.index.unwrap_or(list.entries.len()) as c_uint)
}

extern "C" fn set_image_index(index: c_uint) -> bool {
    change(|list, cd| list.select(cd, index as usize))
}

extern "C" fn get_num_images() -> c_uint {
    query(|list, _| list.entries.len() as c_uint)
}

extern "C" fn add_image_index() -> bool {
    change(|list, _| {
        if list.entries.len() >= EMPTY as usize - 1 {
            return false;
        }
        list.entries.push(None);
        true
    })
}

unsafe extern "C" fn replace_image_index(index: c_uint, info: *const GameInfo) -> bool {
    change(|list, cd| {
        // SAFETY: the frontend supplies a live GameInfo, or NULL for removal.
        let path = if let Some(info) = unsafe { info.as_ref() } {
            if info.path.is_null() {
                return false;
            }
            // SAFETY: GameInfo paths are NUL-terminated for this callback.
            let Ok(path) = unsafe { CStr::from_ptr(info.path) }.to_str() else {
                return false;
            };
            Some(path)
        } else {
            None
        };
        list.replace(cd, index as usize, path)
    })
}

unsafe extern "C" fn set_initial_image(index: c_uint, path: *const c_char) -> bool {
    boundary(|| {
        lifecycle(|| {
            let mut c = core();
            c.initial_disk = None;
            if path.is_null() || !c.initialized || c.session.is_some() {
                return false;
            }
            // SAFETY: the frontend passes a NUL-terminated string valid for this call.
            let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
                return false;
            };
            if path.is_empty() {
                return false;
            }
            c.initial_disk = Some((index, path.to_owned()));
            true
        })
    })
}

unsafe fn describe(index: c_uint, out: *mut c_char, len: usize, label: bool) -> bool {
    query(|list, _| {
        let Some(entry) = list.entry(index as usize) else {
            return false;
        };
        let text = if label {
            &entry.label
        } else {
            entry.path.to_str().unwrap()
        };
        if out.is_null() || len <= text.len() || text.contains('\0') {
            return false;
        }
        // SAFETY: the frontend supplies len writable bytes, including room for NUL.
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), text.len());
            out.add(text.len()).write(0);
        }
        true
    })
}

unsafe extern "C" fn get_image_path(index: c_uint, out: *mut c_char, len: usize) -> bool {
    // SAFETY: the disk control callback contract supplies the writable buffer.
    unsafe { describe(index, out, len, false) }
}

unsafe extern "C" fn get_image_label(index: c_uint, out: *mut c_char, len: usize) -> bool {
    // SAFETY: same as get_image_path.
    unsafe { describe(index, out, len, true) }
}

pub(super) fn register(cb: Option<Environment>) {
    let mut basic = DiskControl {
        set_eject_state,
        get_eject_state,
        get_image_index,
        set_image_index,
        get_num_images,
        replace_image_index,
        add_image_index,
    };
    let mut version = 0u32;
    if environment(cb, GET_DISK_CONTROL_INTERFACE_VERSION, &mut version) && version >= 1 {
        let mut ext = DiskControlExt {
            basic,
            set_initial_image,
            get_image_path,
            get_image_label,
        };
        if environment(cb, SET_DISK_CONTROL_EXT_INTERFACE, &mut ext) {
            return;
        }
    }
    environment(cb, SET_DISK_CONTROL_INTERFACE, &mut basic);
}
