//! WinAPI wrappers: SetDynamicTimeZoneInformation, GetLocalSystemTime and
//! the admin / elevation probes. Thin conversions only - all policy lives
//! above.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID, SYSTEMTIME};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeValueW, TokenElevation,
    SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::Time::{
    GetDynamicTimeZoneInformation, SetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;

use crate::error::ApplyError;
use crate::sys::time::SystemDate;
use crate::timezone::TimezoneValue;
use crate::traits::{AdminCheck, WinTzSetter, ZoneData};

fn wide_buf(s: &str, len: usize) -> Vec<u16> {
    // Truncate to len-1 so a NUL terminator always fits; never panic on a
    // long display name (review point 4 of the spec).
    let mut out: Vec<u16> = s.encode_utf16().take(len - 1).collect();
    out.resize(len, 0);
    out
}

fn wide_c_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Enable `SeTimeZonePrivilege` on the current process token.
///
/// Admin tokens usually *contain* the privilege but leave it disabled;
/// `SetDynamicTimeZoneInformation` then fails with ERROR_PRIVILEGE_NOT_HELD
/// (0x80070522) even when IsUserAnAdmin is true.
fn enable_se_time_zone_privilege() -> Result<(), ApplyError> {
    // SAFETY: GetCurrentProcess returns a pseudo-handle that must not be closed.
    let process = unsafe { GetCurrentProcess() };
    let mut token = HANDLE::default();
    // SAFETY: process is a valid process handle; token is an out-param.
    unsafe {
        windows::Win32::System::Threading::OpenProcessToken(
            process,
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    }
    .map_err(|e| {
        ApplyError::SetTzFailed(std::io::Error::other(format!("OpenProcessToken: {e}")))
    })?;

    let name = wide_c_str("SeTimeZonePrivilege");
    let mut luid = LUID::default();
    // SAFETY: name is NUL-terminated; luid is an out-param.
    let lookup = unsafe { LookupPrivilegeValueW(None, PCWSTR(name.as_ptr()), &mut luid) };
    if let Err(e) = lookup {
        // SAFETY: token was opened above and is exclusive to us.
        unsafe {
            let _ = CloseHandle(token);
        }
        return Err(ApplyError::SetTzFailed(std::io::Error::other(format!(
            "LookupPrivilegeValue(SeTimeZonePrivilege): {e}"
        ))));
    }

    let mut tp = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [windows::Win32::Security::LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: token is valid; tp describes one privilege; DisableAllPrivileges=false.
    let adjust = unsafe {
        AdjustTokenPrivileges(
            token,
            false,
            Some(&tp),
            0,
            None,
            None,
        )
    };
    // SAFETY: close the real handle we opened.
    unsafe {
        let _ = CloseHandle(token);
    }
    adjust.map_err(|e| {
        ApplyError::SetTzFailed(std::io::Error::other(format!("AdjustTokenPrivileges: {e}")))
    })?;
    // AdjustTokenPrivileges can return Ok even when not all privileges were
    // applied; GetLastError distinguishes that. The windows crate surfaces
    // ERROR_NOT_ALL_ASSIGNED as Err in recent versions; if Ok, we proceed.
    let _ = tp;
    Ok(())
}

/// Real-timezone writer + reader backed by WinAPI.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsTzSetter;

impl WinTzSetter for WindowsTzSetter {
    fn set_dynamic(&self, value: &TimezoneValue, data: &ZoneData) -> Result<(), ApplyError> {
        enable_se_time_zone_privilege()?;

        let dtzi = DYNAMIC_TIME_ZONE_INFORMATION {
            Bias: data.rules.bias_minutes,
            StandardBias: data.rules.standard_bias_minutes,
            DaylightBias: data.rules.daylight_bias_minutes,
            StandardDate: systemtime_from(&data.rules.standard_date),
            DaylightDate: systemtime_from(&data.rules.daylight_date),
            StandardName: wide_buf(&data.names.std, 32).try_into().expect("32 u16s"),
            DaylightName: wide_buf(&data.names.dlt, 32).try_into().expect("32 u16s"),
            TimeZoneKeyName: wide_buf(&value.key_name, 128).try_into().expect("128 u16s"),
            DynamicDaylightTimeDisabled: value.dst_disabled,
        };

        // SAFETY: dtzi is a fully initialized caller-allocated struct of the
        // exact expected type; the API only reads it.
        let result = unsafe { SetDynamicTimeZoneInformation(&dtzi) };
        result.map_err(|e| {
            ApplyError::SetTzFailed(std::io::Error::other(format!(
                "SetDynamicTimeZoneInformation failed: {e}"
            )))
        })
    }

    fn read_current(&self) -> Result<TimezoneValue, ApplyError> {
        let mut dtzi = DYNAMIC_TIME_ZONE_INFORMATION::default();
        // SAFETY: dtzi is a caller-allocated out-struct of the exact type.
        let result = unsafe { GetDynamicTimeZoneInformation(&mut dtzi) };
        if result == 0xffffffffu32 {
            return Err(ApplyError::SetTzFailed(std::io::Error::other(
                "GetDynamicTimeZoneInformation failed",
            )));
        }
        let from_wide = |buf: &[u16]| -> String {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        };
        Ok(TimezoneValue {
            key_name: from_wide(&dtzi.TimeZoneKeyName),
            dst_disabled: dtzi.DynamicDaylightTimeDisabled,
            service_state: None,
        })
    }
}

fn systemtime_from(d: &SystemDate) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: d.year,
        wMonth: d.month,
        wDayOfWeek: d.day_of_week,
        wDay: d.day,
        wHour: d.hour,
        wMinute: d.minute,
        wSecond: d.second,
        wMilliseconds: d.millis,
    }
}

pub fn get_local_systemtime() -> SYSTEMTIME {
    // SAFETY: no parameters; the API returns the time by value.
    unsafe { GetLocalTime() }
}

fn token_is_elevated() -> Option<bool> {
    // SAFETY: pseudo-handle, do not close.
    let process = unsafe { GetCurrentProcess() };
    let mut token = HANDLE::default();
    // SAFETY: out-param token.
    if unsafe {
        windows::Win32::System::Threading::OpenProcessToken(process, TOKEN_QUERY, &mut token)
    }
    .is_err()
    {
        return None;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: token valid; elevation is the out buffer for TokenElevation.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    // SAFETY: close the real handle.
    unsafe {
        let _ = CloseHandle(token);
    }
    if ok.is_err() {
        return None;
    }
    Some(elevation.TokenIsElevated != 0)
}

/// Admin / elevation probe. Prefers TokenElevation (real high-integrity
/// token after UAC); falls back to IsUserAnAdmin.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsAdminCheck;

impl AdminCheck for WindowsAdminCheck {
    fn is_admin(&self) -> bool {
        if let Some(elevated) = token_is_elevated() {
            return elevated;
        }
        // SAFETY: no parameters; shell32 reads the process token.
        let admin = unsafe { IsUserAnAdmin() };
        admin.as_bool()
    }
}
