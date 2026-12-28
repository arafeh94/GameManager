//! Windows folders, drives and the local clock.
use std::path::{Path, PathBuf};
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::*;

#[derive(Clone, Debug)]
pub struct Env {
    pub home: PathBuf,
    pub local: PathBuf,
    pub locallow: PathBuf,
    pub roaming: PathBuf,
    pub docs: PathBuf,
    pub saved: PathBuf,
    pub public: PathBuf,
    pub programdata: PathBuf,
    pub windir: PathBuf,
    pub steam: Option<PathBuf>,
}

fn known(id: &GUID) -> PathBuf {
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p);
        let mut out = PathBuf::new();
        if hr == 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            out = PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
        }
        CoTaskMemFree(p as _);
        out
    }
}

impl Env {
    pub fn load() -> Env {
        let steam = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey("Software\\Valve\\Steam")
            .and_then(|k| k.get_value::<String, _>("SteamPath"))
            .ok()
            .map(|s| PathBuf::from(s.replace('/', "\\")))
            .filter(|p| p.is_dir());
        Env {
            home: known(&FOLDERID_Profile),
            local: known(&FOLDERID_LocalAppData),
            locallow: known(&FOLDERID_LocalAppDataLow),
            roaming: known(&FOLDERID_RoamingAppData),
            docs: known(&FOLDERID_Documents),
            saved: known(&FOLDERID_SavedGames),
            public: known(&FOLDERID_Public),
            programdata: known(&FOLDERID_ProgramData),
            windir: known(&FOLDERID_Windows),
            steam,
        }
    }

    /// Tokens keep backups valid if the user name or a drive letter changes. Longest path first.
    fn tokens(&self) -> [(&'static str, &Path); 9] {
        [
            ("<locallow>", &self.locallow),
            ("<local>", &self.local),
            ("<roaming>", &self.roaming),
            ("<docs>", &self.docs),
            ("<saved>", &self.saved),
            ("<public>", &self.public),
            ("<programdata>", &self.programdata),
            ("<windir>", &self.windir),
            ("<home>", &self.home),
        ]
    }

    pub fn tokenize(&self, p: &Path, base: &Path) -> String {
        let base = ("<base>", base);
        for (t, root) in std::iter::once(base).chain(self.tokens()) {
            if let Some(rest) = strip(p, root) {
                return if rest.is_empty() { t.to_string() } else { format!("{t}\\{rest}") };
            }
        }
        p.display().to_string()
    }

    pub fn expand(&self, s: &str, base: &Path) -> PathBuf {
        for (t, root) in std::iter::once(("<base>", base)).chain(self.tokens()) {
            if let Some(rest) = s.strip_prefix(t) {
                return root.join(rest.trim_start_matches('\\'));
            }
        }
        PathBuf::from(s)
    }

    /// Folders shared by many programs: never a save folder in themselves.
    pub fn is_shared(&self, p: &Path) -> bool {
        p.parent().is_none()
            || self.tokens().iter().any(|(_, r)| same(p, r) || strip(r, p).is_some())
            || same(p, &self.docs.join("My Games"))
            || self.steam.as_ref().is_some_and(|s| strip(s, p).is_some() || same(p, &s.join("userdata")))
    }
}

fn low(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

pub fn same(a: &Path, b: &Path) -> bool {
    low(a) == low(b)
}

/// The part of `p` below `root` ("" when equal), ignoring case; None when outside.
pub fn strip(p: &Path, root: &Path) -> Option<String> {
    if root.as_os_str().is_empty() {
        return None;
    }
    let mut a = p.components();
    for r in root.components() {
        let c = a.next()?;
        if c.as_os_str().to_string_lossy().to_lowercase() != r.as_os_str().to_string_lossy().to_lowercase() {
            return None;
        }
    }
    Some(a.as_path().to_string_lossy().into_owned())
}

/// Roots of the fixed drives (no USB, network or CD drives, which can be slow).
pub fn drives() -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let s = format!("{}:\\", (b'A' + i) as char);
            let w: Vec<u16> = s.encode_utf16().chain([0]).collect();
            (unsafe { GetDriveTypeW(w.as_ptr()) } == 3).then(|| PathBuf::from(s))
        })
        .collect()
}

/// Local time as "2026-12-26 07-30-12-345": sorts by name and is legal in a file name.
pub fn stamp() -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}-{:03}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
}
