//! Windows networking for SMB shares (DESIGN 10 "SMB share"): signing in and mapping with
//! WNetAddConnection2W, disconnecting with WNetCancelConnection2W, listing a server's disk
//! shares with NetShareEnum, and the drive letters in use. Errors come back as Win32
//! codes for files-net to word.

use windows::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_TEMPORARY, NET_CONNECT_FLAGS, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection2W,
    WNetCancelConnection2W,
};
use windows::Win32::Storage::FileSystem::{
    GetLogicalDrives, NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL,
};
use windows_core::{PCWSTR, PWSTR};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The drive letters in use: bit 0 is A:, bit 25 is Z:.
pub fn logical_drives() -> u32 {
    // SAFETY: GetLogicalDrives takes nothing and returns a bit mask.
    unsafe { GetLogicalDrives() }
}

/// Connects to `remote` (`\\server\share`), as `local` (`M:`) when given, with `user` and
/// `password` when given (else Windows' own saved or current sign-in). The connection
/// lasts while you're signed in to Windows; it isn't remembered at the next sign-in.
pub fn wnet_add_connection(
    remote: &str,
    local: Option<&str>,
    user: Option<&str>,
    password: Option<&str>,
) -> Result<(), u32> {
    let mut remote_w = wide(remote);
    let mut local_w = local.map(wide);
    let user_w = user.map(wide);
    let password_w = password.map(wide);
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpLocalName: local_w
            .as_mut()
            .map_or(PWSTR::null(), |l| PWSTR(l.as_mut_ptr())),
        lpRemoteName: PWSTR(remote_w.as_mut_ptr()),
        ..Default::default()
    };
    let as_pcwstr =
        |w: &Option<Vec<u16>>| w.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
    // SAFETY: every string is NUL-terminated and outlives the call; WNetAddConnection2W
    // copies what it keeps.
    let result = unsafe {
        WNetAddConnection2W(
            &resource,
            as_pcwstr(&password_w),
            as_pcwstr(&user_w),
            CONNECT_TEMPORARY,
        )
    };
    if result.0 == 0 { Ok(()) } else { Err(result.0) }
}

/// Ends the connection `name` (`M:`); `force` ends it with files open.
pub fn wnet_cancel_connection(name: &str, force: bool) -> Result<(), u32> {
    let name_w = wide(name);
    // SAFETY: the name is NUL-terminated and lives for the call.
    let result =
        unsafe { WNetCancelConnection2W(PCWSTR(name_w.as_ptr()), NET_CONNECT_FLAGS(0), force) };
    if result.0 == 0 { Ok(()) } else { Err(result.0) }
}

/// `server`'s disk shares by name, special ones (C$, ADMIN$, IPC$) left out.
pub fn net_share_names(server: &str) -> Result<Vec<String>, u32> {
    let server_w = wide(&format!(r"\\{}", server.trim_start_matches('\\')));
    let mut buffer: *mut u8 = std::ptr::null_mut();
    let (mut read, mut total) = (0u32, 0u32);
    // SAFETY: the server name is NUL-terminated; on success NetShareEnum hands back one
    // allocation of `read` SHARE_INFO_1 records, freed below with NetApiBufferFree.
    let status = unsafe {
        NetShareEnum(
            PCWSTR(server_w.as_ptr()),
            1,
            &mut buffer,
            MAX_PREFERRED_LENGTH,
            &mut read,
            &mut total,
            None,
        )
    };
    if status != 0 {
        if !buffer.is_null() {
            // SAFETY: a buffer handed back is freed once, here.
            unsafe { NetApiBufferFree(Some(buffer.cast())) };
        }
        return Err(status);
    }
    let mut names = Vec::new();
    if !buffer.is_null() {
        // SAFETY: NetShareEnum succeeded, so `buffer` holds `read` SHARE_INFO_1 records,
        // each name NUL-terminated, all valid until NetApiBufferFree below.
        unsafe {
            let infos = std::slice::from_raw_parts(buffer.cast::<SHARE_INFO_1>(), read as usize);
            for info in infos {
                let kind = info.shi1_type.0;
                let is_disk = kind & STYPE_MASK.0 == STYPE_DISKTREE.0;
                if is_disk && kind & STYPE_SPECIAL.0 == 0 && !info.shi1_netname.is_null() {
                    names.push(info.shi1_netname.to_string().unwrap_or_default());
                }
            }
            NetApiBufferFree(Some(buffer.cast()));
        }
    }
    Ok(names)
}
