use crate::Image;
use std::ffi::{OsString, c_void};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

const TH32CS_SNAPPROCESS: u32 = 2;
const PROCESS_TERMINATE: u32 = 1;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const TOKEN_QUERY: u32 = 8;
const TOKEN_USER: u32 = 1;
const TOKEN_SESSION_ID: u32 = 12;
const ERROR_NO_MORE_FILES: i32 = 18;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const PROGRAM_FILES_X64: Guid = Guid(
    0x6d809377,
    0x6af0,
    0x444b,
    [0x89, 0x57, 0xa3, 0x77, 0x3f, 0x02, 0x20, 0x0e],
);

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_pid: u32,
    priority: i32,
    flags: u32,
    executable: [u16; 260],
}

#[repr(C)]
struct TokenUser {
    sid: *const c_void,
    attributes: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> RawHandle;
    fn Process32FirstW(snapshot: RawHandle, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(snapshot: RawHandle, entry: *mut ProcessEntry) -> i32;
    fn GetCurrentProcess() -> RawHandle;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
    fn GetProcessId(process: RawHandle) -> u32;
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    fn QueryFullProcessImageNameW(
        process: RawHandle,
        flags: u32,
        path: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn CompareStringOrdinal(
        first: *const u16,
        first_len: i32,
        second: *const u16,
        second_len: i32,
        ignore_case: i32,
    ) -> i32;
    fn WaitForSingleObject(handle: RawHandle, milliseconds: u32) -> u32;
    fn TerminateProcess(process: RawHandle, exit_code: u32) -> i32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: RawHandle, access: u32, token: *mut RawHandle) -> i32;
    fn GetTokenInformation(
        token: RawHandle,
        class: u32,
        information: *mut c_void,
        size: u32,
        required: *mut u32,
    ) -> i32;
    fn EqualSid(first: *const c_void, second: *const c_void) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetKnownFolderPath(
        folder: *const Guid,
        flags: u32,
        token: RawHandle,
        path: *mut *mut u16,
    ) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoTaskMemFree(memory: *mut c_void);
}

pub fn program_files() -> io::Result<PathBuf> {
    let mut path = null_mut();
    // The shell allocates a NUL-terminated string, released after copying.
    unsafe {
        let init = CoInitializeEx(null(), 0);
        if init < 0 {
            return Err(io::Error::other(format!("CoInitializeEx 0x{init:08x}")));
        }
        let result = SHGetKnownFolderPath(&PROGRAM_FILES_X64, 0, null_mut(), &mut path);
        let folder = if result >= 0 && !path.is_null() {
            let length = (0..).take_while(|offset| *path.add(*offset) != 0).count();
            let slice = std::slice::from_raw_parts(path, length);
            Ok(PathBuf::from(OsString::from_wide(slice)))
        } else {
            Err(io::Error::other(format!(
                "SHGetKnownFolderPath 0x{result:08x}"
            )))
        };
        CoTaskMemFree(path.cast());
        CoUninitialize();
        folder
    }
}

pub fn same_path(expected: &Path, actual: &Path) -> bool {
    let expected: Vec<_> = expected.as_os_str().encode_wide().collect();
    let actual: Vec<_> = actual.as_os_str().encode_wide().collect();
    // The explicit lengths compare the entire paths without prefix matching.
    unsafe {
        CompareStringOrdinal(
            expected.as_ptr(),
            expected.len() as i32,
            actual.as_ptr(),
            actual.len() as i32,
            1,
        ) == 2
    }
}

pub struct Identity {
    session: u32,
    // TOKEN_USER references the SID inside the same Windows-filled buffer.
    user: Vec<usize>,
}

impl Identity {
    pub fn current() -> io::Result<Self> {
        // The process pseudo-handle stays valid without ownership or closing.
        Self::read(unsafe { GetCurrentProcess() })
    }

    fn read(process: RawHandle) -> io::Result<Self> {
        let mut token = null_mut();
        // The process is either an owned handle or the current pseudo-handle.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // OpenProcessToken returned a new, independently owned handle.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let raw = token.as_raw_handle();
        let mut session = 0u32;
        let mut required = 0u32;
        // TokenSessionId writes a DWORD; TokenUser first reports its buffer size.
        unsafe {
            if GetTokenInformation(
                raw,
                TOKEN_SESSION_ID,
                (&mut session as *mut u32).cast(),
                size_of::<u32>() as u32,
                &mut required,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            if GetTokenInformation(raw, TOKEN_USER, null_mut(), 0, &mut required) != 0
                || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER)
            {
                return Err(io::Error::other("TOKEN_USER size unavailable"));
            }
        }
        if !(size_of::<TokenUser>()..=1024).contains(&(required as usize)) {
            return Err(io::Error::other("TOKEN_USER size invalid"));
        }
        let mut user = vec![0usize; (required as usize).div_ceil(size_of::<usize>())];
        // The allocation has pointer alignment and at least the requested capacity.
        let success = unsafe {
            GetTokenInformation(
                raw,
                TOKEN_USER,
                user.as_mut_ptr().cast(),
                required,
                &mut required,
            )
        };
        if success == 0 {
            return Err(io::Error::last_os_error());
        }
        let identity = Self { session, user };
        if identity.sid().is_null() {
            return Err(io::Error::other("TOKEN_USER SID missing"));
        }
        Ok(identity)
    }

    fn sid(&self) -> *const c_void {
        // The successfully read TOKEN_USER remains at the front of its aligned allocation.
        unsafe { (*self.user.as_ptr().cast::<TokenUser>()).sid }
    }

    fn same_user_session(&self, other: &Self) -> bool {
        // Both Windows-provided SID buffers remain allocated for the comparison.
        self.session == other.session && unsafe { EqualSid(self.sid(), other.sid()) != 0 }
    }
}

pub struct Process {
    pub pid: u32,
    handle: OwnedHandle,
}

impl Process {
    fn open(pid: u32, access: u32) -> io::Result<Self> {
        // The returned process handle is owned and cannot be inherited.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            pid,
            handle: unsafe { OwnedHandle::from_raw_handle(handle) },
        })
    }

    fn path(&self) -> io::Result<PathBuf> {
        let mut buffer = vec![0u16; 32768];
        let mut size = buffer.len() as u32;
        // QueryFullProcessImageNameW fills at most the supplied UTF-16 buffer size.
        if unsafe {
            QueryFullProcessImageNameW(
                self.handle.as_raw_handle(),
                0,
                buffer.as_mut_ptr(),
                &mut size,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(PathBuf::from(OsString::from_wide(&buffer[..size as usize])))
    }

    pub fn has_exited(&self) -> io::Result<bool> {
        self.wait(0)
    }

    fn wait(&self, milliseconds: u32) -> io::Result<bool> {
        // Every process handle created here includes SYNCHRONIZE.
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), milliseconds) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn verify_for_close(&self, package: &Path, own: &Identity) -> io::Result<VerifiedHelper> {
        // The original handle stays open, retaining the process object and its PID.
        let process = Self::open(
            self.pid,
            PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE | PROCESS_TERMINATE,
        )?;
        let raw = process.handle.as_raw_handle();
        if unsafe { GetProcessId(raw) } != self.pid
            || !Image::Helper.matches(package, &process.path()?)
            || !own.same_user_session(&Identity::read(raw)?)
        {
            return Err(io::Error::other("Helper identity changed"));
        }
        Ok(VerifiedHelper(process))
    }
}

pub struct VerifiedHelper(Process);

impl VerifiedHelper {
    pub fn close_helper(self) -> io::Result<()> {
        if self.0.has_exited()? {
            return Ok(());
        }
        // The retained handle has termination rights only after the pinned helper check.
        if unsafe { TerminateProcess(self.0.handle.as_raw_handle(), 0) } == 0 {
            let error = io::Error::last_os_error();
            return if self.0.has_exited()? {
                Ok(())
            } else {
                Err(error)
            };
        }
        if self.0.wait(5_000)? {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Helper exit not observed",
            ))
        }
    }
}

#[derive(Default)]
pub struct Selection {
    pub app_running: bool,
    pub helpers: Vec<Process>,
    pub unverified: Vec<(u32, String)>,
}

impl Selection {
    pub fn helper_pids(&self) -> Vec<u32> {
        self.helpers.iter().map(|helper| helper.pid).collect()
    }

    pub fn scan(package: &Path, own: &Identity) -> io::Result<Self> {
        let mut selected = Self::default();
        for (image, pid) in candidates()? {
            let mut session = 0;
            // Use the snapshot PID only to skip definite candidates from other sessions.
            if unsafe { ProcessIdToSessionId(pid, &mut session) } == 0 {
                selected
                    .unverified
                    .push((pid, io::Error::last_os_error().to_string()));
            } else if session == own.session {
                match Self::verify(image, pid, package, own) {
                    Ok(Some(process)) if image == Image::Helper => selected.helpers.push(process),
                    Ok(Some(_)) => selected.app_running = true,
                    Ok(None) => {}
                    Err(error) => selected.unverified.push((pid, error.to_string())),
                }
            }
        }
        Ok(selected)
    }

    fn verify(
        image: Image,
        pid: u32,
        package: &Path,
        own: &Identity,
    ) -> io::Result<Option<Process>> {
        let process = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE)?;
        let identity = Identity::read(process.handle.as_raw_handle())?;
        if !own.same_user_session(&identity) || process.has_exited()? {
            return Ok(None);
        }
        if !image.matches(package, &process.path()?) {
            return Err(io::Error::other("Путь образа не совпал с пакетом 5.39.0.0"));
        }
        Ok(Some(process))
    }
}

fn candidates() -> io::Result<Vec<(Image, u32)>> {
    let mut found = Vec::new();
    // Process-only Toolhelp snapshot, with no foreign memory or module reads.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // All fields are integers or the executable-name buffer.
    let mut entry: ProcessEntry = unsafe { std::mem::zeroed() };
    entry.size = size_of::<ProcessEntry>() as u32;
    let mut success = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while success != 0 {
        let length = entry
            .executable
            .iter()
            .position(|&character| character == 0)
            .unwrap_or(entry.executable.len());
        let name = String::from_utf16_lossy(&entry.executable[..length]);
        if let Some(image) = Image::from_name(&name) {
            found.push((image, entry.pid));
        }
        success = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NO_MORE_FILES) {
        Ok(found)
    } else {
        Err(error)
    }
}
