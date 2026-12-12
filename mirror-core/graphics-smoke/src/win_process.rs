use std::error::Error;
use std::mem::size_of_val;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{
    PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY,
    PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY_0,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessMitigationPolicy, ProcessExtensionPointDisablePolicy,
    SetProcessMitigationPolicy,
};
use windows::core::w;

const DISABLE_EXTENSION_POINTS: u32 = 1;

pub fn disable_legacy_extension_points() -> Result<(), Box<dyn Error>> {
    let requested = PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY {
        Anonymous: PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY_0 {
            Flags: DISABLE_EXTENSION_POINTS,
        },
    };
    let mut verified = PROCESS_MITIGATION_EXTENSION_POINT_DISABLE_POLICY::default();
    unsafe {
        SetProcessMitigationPolicy(
            ProcessExtensionPointDisablePolicy,
            (&raw const requested).cast(),
            size_of_val(&requested),
        )?;
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            ProcessExtensionPointDisablePolicy,
            (&raw mut verified).cast(),
            size_of_val(&verified),
        )?;
        if verified.Anonymous.Flags & DISABLE_EXTENSION_POINTS == 0 {
            return Err("legacy extension point policy was not applied".into());
        }
    }
    Ok(())
}

pub fn known_overlay_loaded() -> std::io::Result<bool> {
    let fraps = unsafe { GetModuleHandleW(w!("fraps64.dll")) }.is_ok();
    let rtss = unsafe { GetModuleHandleW(w!("RTSSHooks64.dll")) }.is_ok();
    crate::stage(if fraps {
        "FRAPS_MODULE_PRESENT"
    } else {
        "FRAPS_MODULE_ABSENT"
    })?;
    crate::stage(if rtss {
        "RTSS_MODULE_PRESENT"
    } else {
        "RTSS_MODULE_ABSENT"
    })?;
    Ok(fraps || rtss)
}
