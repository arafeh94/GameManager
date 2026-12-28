//! Starts games and notices when they close.
use crate::env::strip;
use crate::{Game, Res};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, FILETIME, HANDLE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::*;

/// Starts the game with the named launch option, or with its default one.
pub fn launch(g: &Game, option: Option<&str>) -> Res<()> {
    let o = crate::launch::options(&g.id)?;
    if let Some(l) = o.pick(option)? {
        return crate::launch::start(l, g);
    }
    match (&g.uri, &g.exe) {
        (Some(u), _) => shell(Path::new(u), "", None),
        (None, Some(e)) => shell(e, "", e.parent()),
        _ => Err("No program to start. Pick the game's exe".into()),
    }
}

/// Opens a program or link the way Explorer does, so the admin prompt shows when one is needed.
pub fn shell(target: &Path, args: &str, dir: Option<&Path>) -> Res<()> {
    shell_as(target, args, dir, false)
}

/// The same; `admin` asks Windows for administrator rights.
pub fn shell_as(target: &Path, args: &str, dir: Option<&Path>, admin: bool) -> Res<()> {
    let wide = |s: &std::ffi::OsStr| -> Vec<u16> { std::os::windows::ffi::OsStrExt::encode_wide(s).chain([0]).collect() };
    let (t, a, d) = (wide(target.as_os_str()), wide(args.as_ref()), dir.map(|d| wide(d.as_os_str())));
    let verb = wide("runas".as_ref());
    let verb = if admin { verb.as_ptr() } else { std::ptr::null() };
    let d = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
    let r = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), verb, t.as_ptr(), a.as_ptr(), d, 1)
    };
    if r as usize > 32 { Ok(()) } else { Err(format!("Windows could not start it (code {})", r as usize)) }
}

pub fn process_paths() -> Vec<PathBuf> {
    let mut out = vec![];
    each_process(|_, _, p| out.push(p));
    out
}

/// Calls `f` with each process's id, handle and program. System ones that cannot be opened are left out.
fn each_process(mut f: impl FnMut(u32, HANDLE, PathBuf)) {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
            if !h.is_null() {
                let mut b = [0u16; 1024];
                let mut n = b.len() as u32;
                if QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) != 0 {
                    f(e.th32ProcessID, h, PathBuf::from(String::from_utf16_lossy(&b[..n as usize])));
                }
                CloseHandle(h);
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
}

/// The running programs `wanted` accepts, as process id and start time: together they name one process for good.
pub fn started(wanted: impl Fn(&Path) -> bool) -> Vec<(u32, u64)> {
    let mut out = vec![];
    each_process(|id, h, p| {
        let mut t: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [at, end, kernel, user] = &mut t;
        if wanted(&p) && unsafe { GetProcessTimes(h, at, end, kernel, user) } != 0 {
            out.push((id, (at.dwHighDateTime as u64) << 32 | at.dwLowDateTime as u64));
        }
    });
    out
}

/// The game's process that uses the most memory: the game itself, not its launcher or crash reporter.
pub fn biggest(g: &Game) -> Option<(u32, PathBuf)> {
    let more = crate::launch::watched(&g.id);
    let mut best = (0, None);
    each_process(|id, h, p| {
        if !running_in(std::slice::from_ref(&p), g, &more) {
            return;
        }
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&m) as u32;
        if unsafe { GetProcessMemoryInfo(h, &mut m, size) } != 0 && m.PagefileUsage > best.0 {
            best = (m.PagefileUsage, Some((id, p)));
        }
    });
    best.1
}

/// Whether only an administrator may change this program, because it runs as one.
pub fn needs_admin(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        CloseHandle(h);
        false
    }
}

pub fn running(g: &Game) -> bool {
    running_in(&process_paths(), g, &crate::launch::watched(&g.id))
}

pub fn running_in(procs: &[PathBuf], g: &Game, more: &[PathBuf]) -> bool {
    procs.iter().any(|p| strip(p, &g.dir).is_some() || more.iter().any(|d| strip(p, d).is_some()))
}

/// Waits for the game to appear, then to close. False when it never appeared.
pub fn wait_closed(g: &Game, appear: Duration) -> bool {
    let start = Instant::now();
    while !running(g) {
        if start.elapsed() > appear {
            return false;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    // A launcher may hand over to the real game, so it must stay gone for a while.
    let mut gone = 0;
    while gone < 4 {
        std::thread::sleep(Duration::from_secs(2));
        gone = if running(g) { 0 } else { gone + 1 };
    }
    true
}
