use crate::{FEATURE_BYTES, Frame, encode_volatile_frame};
use std::ffi::c_void;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::Instant;

const VID: u16 = 0x03f0;
const PID: u16 = 0x0591;
const REVISION: u16 = 0x2122;
const USAGE_PAGE: u16 = 0xff90;
const USAGE: u16 = 0xff00;
const PREFIX: &str = r"\\?\hid#vid_03f0&pid_0591&mi_03#";
const HID_SUFFIX: &str = "#{4d1e55b2-f16f-11cf-88cb-001111000030}";
const PARENT_PREFIX: &str = "USB\\VID_03F0&PID_0591\\";
const HARDWARE_REVISION: &str = r"USB\VID_03F0&PID_0591&REV_2122";
const INVALID_HANDLE: Handle = -1isize as Handle;
const ERROR_NO_MORE_FILES: u32 = 18;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;
const COMPETITORS: &[&str] = &[
    "ngenuity2.exe",
    "ngenuity2helper.exe",
    "ngenuity.exe",
    "openrgb.exe",
    "hyperx-studio.exe",
    "signalrgb.exe",
    "whirlwindfx.exe",
    "omenlightstudio.exe",
];

type Handle = *mut c_void;

#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

#[repr(C)]
struct DevPropKey {
    guid: Guid,
    pid: u32,
}

const HARDWARE_IDS: DevPropKey = DevPropKey {
    guid: Guid {
        a: 0xa45c254e,
        b: 0xdf1c,
        c: 0x4efd,
        d: [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0],
    },
    pid: 3,
};

#[repr(C)]
struct InterfaceData {
    size: u32,
    class_guid: Guid,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
struct DeviceData {
    size: u32,
    class_guid: Guid,
    devinst: u32,
    reserved: usize,
}

#[repr(C)]
struct Attributes {
    size: u32,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
struct Caps {
    usage: u16,
    usage_page: u16,
    input_bytes: u16,
    output_bytes: u16,
    feature_bytes: u16,
    reserved: [u16; 17],
    counts: [u16; 10],
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    default_heap: usize,
    module: u32,
    threads: u32,
    parent_pid: u32,
    base_priority: i32,
    flags: u32,
    image: [u16; 260],
}

#[link(name = "setupapi")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        guid: *const Guid,
        enumerator: *const u16,
        parent: Handle,
        flags: u32,
    ) -> Handle;
    fn SetupDiDestroyDeviceInfoList(devices: Handle) -> i32;
    fn SetupDiEnumDeviceInterfaces(
        devices: Handle,
        device: *const DeviceData,
        guid: *const Guid,
        index: u32,
        interface: *mut InterfaceData,
    ) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(
        devices: Handle,
        interface: *const InterfaceData,
        detail: Handle,
        detail_size: u32,
        bytes_needed: *mut u32,
        device: *mut DeviceData,
    ) -> i32;
}

#[link(name = "cfgmgr32")]
unsafe extern "system" {
    fn CM_Get_Parent(parent: *mut u32, inst: u32, flags: u32) -> u32;
    fn CM_Get_Device_IDW(inst: u32, output: *mut u16, chars: u32, flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(
        inst: u32,
        key: *const DevPropKey,
        property_type: *mut u32,
        output: *mut u8,
        byte_count: *mut u32,
        flags: u32,
    ) -> u32;
}

#[link(name = "hid")]
unsafe extern "system" {
    fn HidD_GetHidGuid(guid: *mut Guid);
    fn HidD_GetAttributes(device: Handle, attrs: *mut Attributes) -> u8;
    fn HidD_GetPreparsedData(device: Handle, data: *mut Handle) -> u8;
    fn HidD_FreePreparsedData(data: Handle) -> u8;
    fn HidP_GetCaps(data: Handle, caps: *mut Caps) -> i32;
    fn HidD_SetFeature(device: Handle, report: Handle, length: u32) -> u8;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: Handle,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry) -> i32;
}

struct DeviceSet(Handle);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        // SAFETY: the device set was opened successfully exactly once.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    pub vendor: u16,
    pub product: u16,
    pub revision: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub input_bytes: u16,
    pub output_bytes: u16,
    pub feature_bytes: u16,
}

const APPROVED_METADATA: Metadata = Metadata {
    vendor: VID,
    product: PID,
    revision: REVISION,
    usage_page: USAGE_PAGE,
    usage: USAGE,
    input_bytes: FEATURE_BYTES as u16,
    output_bytes: FEATURE_BYTES as u16,
    feature_bytes: FEATURE_BYTES as u16,
};

fn target_path(wide: &[u16]) -> bool {
    let path = String::from_utf16_lossy(wide).to_ascii_lowercase();
    if let Some(rest) = path
        .strip_prefix(PREFIX)
        .and_then(|path| path.strip_suffix(HID_SUFFIX))
    {
        return !rest.is_empty() && !rest.contains(['#', '\\']);
    }
    false
}

fn check_parent(mut instance: u32) -> io::Result<()> {
    // The collection is below its USB HID transport and the physical USB composite node.
    for _ in 0..4 {
        let mut identity = [0u16; 512];
        // SAFETY: fixed buffers are sized in units expected by Configuration Manager.
        let result =
            unsafe { CM_Get_Device_IDW(instance, identity.as_mut_ptr(), identity.len() as u32, 0) };
        if result != 0 {
            return Err(io::Error::other(format!("CM_Get_Device_IDW: {result}")));
        }
        let id = String::from_utf16_lossy(&identity[..nul(&identity)]).to_ascii_uppercase();
        if id.starts_with(PARENT_PREFIX) {
            let mut property = [0u16; 256];
            let mut length = size_of::<[u16; 256]>() as u32;
            let mut property_type = 0;
            // SAFETY: writable buffer holds exactly the advertised byte count.
            let result = unsafe {
                CM_Get_DevNode_PropertyW(
                    instance,
                    &HARDWARE_IDS,
                    &mut property_type,
                    property.as_mut_ptr().cast(),
                    &mut length,
                    0,
                )
            };
            if result != 0
                || property_type != 0x2012
                || length as usize > size_of::<[u16; 256]>()
                || !length.is_multiple_of(2)
            {
                return Err(io::Error::other(format!(
                    "Cannot verify composite hardware IDs: {result}"
                )));
            }
            if !revision_list_matches(&property[..length as usize / 2]) {
                return Err(io::Error::other("USB revision does not match REV_2122"));
            }
            return Ok(());
        }
        let mut parent = 0;
        // SAFETY: parent is an out parameter for a local scalar devnode ID.
        let result = unsafe { CM_Get_Parent(&mut parent, instance, 0) };
        if result != 0 || parent == instance {
            break;
        }
        instance = parent;
    }
    Err(io::Error::other(
        "Physical HyperX USB composite parent was not found",
    ))
}

fn revision_list_matches(values: &[u16]) -> bool {
    // Windows returns a MULTI_SZ, a sequence of terminated strings with an empty terminator.
    if !values.ends_with(&[0, 0]) {
        return false;
    }
    values
        .split(|c| *c == 0)
        .take_while(|value| !value.is_empty())
        .any(|value| String::from_utf16_lossy(value).eq_ignore_ascii_case(HARDWARE_REVISION))
}

fn nul(wide: &[u16]) -> usize {
    wide.iter().position(|x| *x == 0).unwrap_or(wide.len())
}

fn find_collection() -> io::Result<Vec<u16>> {
    // SAFETY: HidD_GetHidGuid initializes a GUID out parameter.
    let mut guid: Guid = unsafe { zeroed() };
    unsafe { HidD_GetHidGuid(&mut guid) };
    // SAFETY: the GUID and NULL parameters have the documented lifetimes.
    let set = unsafe { SetupDiGetClassDevsW(&guid, null(), null_mut(), 0x12) };
    if set == INVALID_HANDLE {
        return Err(io::Error::last_os_error());
    }
    let set = DeviceSet(set);
    let mut found = None;
    for index in 0..1024 {
        // SAFETY: both Windows ABI records accept zero initialization except cbSize.
        let mut interface: InterfaceData = unsafe { zeroed() };
        interface.size = size_of::<InterfaceData>() as u32;
        if unsafe { SetupDiEnumDeviceInterfaces(set.0, null(), &guid, index, &mut interface) } == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                return found
                    .ok_or_else(|| io::Error::other("Matching HyperX MI_03 collection not found"));
            }
            return Err(error);
        }

        let mut bytes = 0;
        // SAFETY: a NULL detail output is the documented size-query path.
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &interface,
                null_mut(),
                0,
                &mut bytes,
                null_mut(),
            )
        };
        if io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
            || !(8..=8192).contains(&bytes)
        {
            return Err(io::Error::other(
                "SetupAPI returned an invalid interface detail size",
            ));
        }
        let mut detail = vec![0u32; (bytes as usize).div_ceil(4)];
        // On x64 SP_DEVICE_INTERFACE_DETAIL_DATA_W has size 8, with DevicePath at byte offset 4.
        detail[0] = 8;
        let mut device: DeviceData = unsafe { zeroed() };
        device.size = size_of::<DeviceData>() as u32;
        // SAFETY: detail capacity is at least the requested byte count and aligned for its DWORD field.
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &interface,
                detail.as_mut_ptr().cast(),
                bytes,
                null_mut(),
                &mut device,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the path starts after the first DWORD and is confined to the initialized buffer.
        let path = unsafe {
            std::slice::from_raw_parts(
                detail.as_ptr().add(1).cast::<u16>(),
                (bytes as usize - 4) / 2,
            )
        };
        let end = nul(path);
        if end == path.len() || !target_path(&path[..end]) {
            continue;
        }
        check_parent(device.devinst)?;
        if found.is_some() {
            return Err(io::Error::other(
                "More than one matching HyperX MI_03 collection",
            ));
        }
        found = Some(path[..=end].to_vec());
    }
    Err(io::Error::other(
        "SetupAPI interface enumeration limit exceeded",
    ))
}

fn owned(handle: Handle) -> io::Result<OwnedHandle> {
    if handle == INVALID_HANDLE || handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the supplied handle is newly acquired and is transferred exactly once.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn open_collection(path: &[u16], write_exclusive: bool) -> io::Result<OwnedHandle> {
    let (access, share) = if write_exclusive {
        (0x4000_0000, 0)
    } else {
        (0, 3)
    };
    // SAFETY: find_collection returns a NUL-terminated SetupAPI interface path.
    owned(unsafe { CreateFileW(path.as_ptr(), access, share, null_mut(), 3, 0, null_mut()) })
}

fn metadata(handle: &OwnedHandle) -> io::Result<Metadata> {
    let mut attrs = Attributes {
        size: size_of::<Attributes>() as u32,
        vendor: 0,
        product: 0,
        version: 0,
    };
    let mut descriptors = null_mut();
    let handle = handle.as_raw_handle();
    // SAFETY: the fields are documented out parameters and the owning file handle remains open.
    if unsafe { HidD_GetAttributes(handle, &mut attrs) } == 0
        || unsafe { HidD_GetPreparsedData(handle, &mut descriptors) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if descriptors.is_null() {
        return Err(io::Error::other("HID preparsed-data handle was null"));
    }
    let mut caps: Caps = unsafe { zeroed() };
    // SAFETY: descriptors was obtained from HidD_GetPreparsedData and must be freed with its matching API.
    let status = unsafe { HidP_GetCaps(descriptors, &mut caps) };
    unsafe { HidD_FreePreparsedData(descriptors) };
    if status != HIDP_STATUS_SUCCESS {
        return Err(io::Error::other(format!(
            "HidP_GetCaps failed: 0x{status:08x}"
        )));
    }
    let actual = Metadata {
        vendor: attrs.vendor,
        product: attrs.product,
        revision: attrs.version,
        usage_page: caps.usage_page,
        usage: caps.usage,
        input_bytes: caps.input_bytes,
        output_bytes: caps.output_bytes,
        feature_bytes: caps.feature_bytes,
    };
    if actual != APPROVED_METADATA {
        return Err(io::Error::other(format!(
            "Unexpected HyperX collection capabilities: {actual:?}"
        )));
    }
    Ok(actual)
}

pub fn probe() -> io::Result<Metadata> {
    let collection = find_collection()?;
    metadata(&open_collection(&collection, false)?)
}

fn no_competing_processes() -> io::Result<()> {
    // SAFETY: a system-wide process snapshot supplies names only and runs without opening processes.
    let snapshot = owned(unsafe { CreateToolhelp32Snapshot(2, 0) })?;
    let mut entry: ProcessEntry = unsafe { zeroed() };
    entry.size = size_of::<ProcessEntry>() as u32;
    if unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        let image = String::from_utf16_lossy(&entry.image[..nul(&entry.image)]);
        if let Some(name) = COMPETITORS
            .iter()
            .find(|name| image.eq_ignore_ascii_case(name))
        {
            return Err(io::Error::other(format!(
                "Exit the competing controller {name} before writing RGB"
            )));
        }
        if unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                return Ok(());
            }
            return Err(error);
        }
    }
}

pub struct LiveOutput {
    handle: OwnedHandle,
}

impl LiveOutput {
    pub fn open_exclusive() -> io::Result<Self> {
        no_competing_processes()?;
        let path = find_collection()?;
        let handle = open_collection(&path, true)?;
        metadata(&handle)?;
        no_competing_processes()?;
        Ok(Self { handle })
    }

    pub fn ensure_known_controllers_closed(&self) -> io::Result<()> {
        no_competing_processes()
    }

    pub fn send_frame(&mut self, frame: &Frame, deadline: Instant) -> io::Result<()> {
        for mut report in encode_volatile_frame(frame) {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "RGB motion deadline reached",
                ));
            }
            // SAFETY: report is one 65-byte feature report generated by encode_volatile_frame.
            if unsafe {
                HidD_SetFeature(
                    self.handle.as_raw_handle(),
                    report.as_mut_ptr().cast(),
                    FEATURE_BYTES as u32,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_only_the_exact_native_hid_collection() {
        let target = format!("{PREFIX}parent-instance{HID_SUFFIX}");
        let wide: Vec<_> = target.encode_utf16().collect();
        assert!(target_path(&wide));
        for alternate in [
            target.replace("mi_03", "mi_00"),
            target.replace("pid_0591", "pid_0590"),
            target.replace("parent-instance", "nested#instance"),
            format!("{target}\\kbd"),
        ] {
            assert!(!target_path(&alternate.encode_utf16().collect::<Vec<_>>()));
        }
    }

    #[test]
    fn requires_the_exact_revision_from_a_complete_multisz() {
        let exact = format!("{HARDWARE_REVISION}\0USB\\VID_03F0&PID_0591\0\0");
        assert!(revision_list_matches(
            &exact.encode_utf16().collect::<Vec<_>>()
        ));
        let alternate = exact.replace("REV_2122", "REV_2121");
        assert!(!revision_list_matches(
            &alternate.encode_utf16().collect::<Vec<_>>()
        ));
        assert!(!revision_list_matches(
            &exact[..exact.len() - 1].encode_utf16().collect::<Vec<_>>()
        ));
    }
}
