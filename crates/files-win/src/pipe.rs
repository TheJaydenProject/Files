//! Named pipes between Files' processes (DESIGN §7.3): a server only this user can open,
//! which fails loudly when another program took the name first, and the process at each
//! end, for the identity checks (§7.4).

use std::fs::{File, OpenOptions};
use std::io;
use std::iter::once;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};

use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX,
    SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    NAMED_PIPE_MODE, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    PeekNamedPipe,
};
use windows_core::PCWSTR;

use crate::process::user_sid;

/// Each direction's buffer.
const BUFFER: u32 = 64 * 1024;

/// The server end of a pipe, before its one client connects.
pub struct PipeListener(File);

impl PipeListener {
    /// Waits for the client; the connected pipe then reads and writes as a file.
    pub fn accept(self) -> io::Result<File> {
        // SAFETY: the pipe handle is open; no OVERLAPPED, so the call waits.
        match unsafe { ConnectNamedPipe(HANDLE(self.0.as_raw_handle()), None) } {
            Ok(()) => Ok(self.0),
            // The client came between creation and this call: connected all the same.
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(self.0),
            Err(e) => Err(e.into()),
        }
    }
}

/// Frees a security descriptor ConvertStringSecurityDescriptorToSecurityDescriptorW made.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated for LocalFree and is freed once, here.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

/// Makes the pipe `name` (`\\.\pipe\…`): one instance, open to this user's SID alone,
/// never to another computer.
pub fn pipe_server(name: &str) -> io::Result<PipeListener> {
    // A protected DACL: full access for this user, nobody else.
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{})", user_sid()?)
        .encode_utf16()
        .chain(once(0))
        .collect();
    let mut raw = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `sddl` is NUL-terminated; the descriptor is written through a valid pointer
    // and freed by `Descriptor`.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut raw,
            None,
        )
    }?;
    let descriptor = Descriptor(raw);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0.0,
        bInheritHandle: false.into(),
    };
    let wide: Vec<u16> = name.encode_utf16().chain(once(0)).collect();
    // SAFETY: `wide` and `attributes` (with the descriptor it points to) outlive the call.
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_DUPLEX.0 | FILE_FLAG_FIRST_PIPE_INSTANCE.0),
            NAMED_PIPE_MODE(
                PIPE_TYPE_BYTE.0
                    | PIPE_READMODE_BYTE.0
                    | PIPE_WAIT.0
                    | PIPE_REJECT_REMOTE_CLIENTS.0,
            ),
            1,
            BUFFER,
            BUFFER,
            0,
            Some(&attributes),
        )
    };
    if handle.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh, valid handle, owned from here by the File.
    Ok(PipeListener(unsafe { File::from_raw_handle(handle.0) }))
}

/// Opens the pipe `name` as its client. The server may identify this process but never
/// act as it, so an elevated client lends its rights to nobody.
pub fn pipe_client(name: &str) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(name)
}

/// Connects to `name` and lets go at once, which ends a listener's wait.
pub fn pipe_wake(name: &str) {
    drop(pipe_client(name));
}

/// How many bytes wait to be read on `pipe`, without waiting for any. Windows lets one
/// synchronous call at a time use a pipe handle, so an end that must also write reads
/// only what's already there.
pub fn pipe_waiting_bytes(pipe: &File) -> io::Result<u32> {
    let mut waiting = 0u32;
    // SAFETY: the pipe handle is open; only the count is written, through a valid pointer.
    unsafe {
        PeekNamedPipe(
            HANDLE(pipe.as_raw_handle()),
            None,
            0,
            None,
            Some(&mut waiting),
            None,
        )
    }?;
    Ok(waiting)
}

/// The process that made the pipe `pipe` is a client of.
pub fn pipe_server_pid(pipe: &File) -> io::Result<u32> {
    let mut pid = 0u32;
    // SAFETY: the pipe handle is open; the id is written through a valid pointer.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) }?;
    Ok(pid)
}

/// The process connected to the pipe `pipe` serves.
pub fn pipe_client_pid(pipe: &File) -> io::Result<u32> {
    let mut pid = 0u32;
    // SAFETY: the pipe handle is open; the id is written through a valid pointer.
    unsafe { GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) }?;
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::thread;

    fn unique_name(test: &str) -> String {
        format!(
            r"\\.\pipe\io.github.thejaydenproject.files.test-{test}-{}",
            std::process::id()
        )
    }

    #[test]
    fn both_ends_name_their_process_and_carry_bytes() {
        let name = unique_name("ends");
        let listener = pipe_server(&name).unwrap();
        let client_name = name.clone();
        let client = thread::spawn(move || {
            let mut pipe = pipe_client(&client_name).unwrap();
            pipe.write_all(b"ping").unwrap();
            pipe_server_pid(&pipe).unwrap()
        });
        let mut server = listener.accept().unwrap();
        let mut got = [0u8; 4];
        server.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        assert_eq!(pipe_client_pid(&server).unwrap(), std::process::id());
        assert_eq!(client.join().unwrap(), std::process::id());
    }

    #[test]
    fn a_name_already_taken_is_refused() {
        let name = unique_name("taken");
        let _first = pipe_server(&name).unwrap();
        assert!(pipe_server(&name).is_err());
    }

    #[test]
    fn a_listener_woken_without_a_client_returns() {
        let name = unique_name("wake");
        let listener = pipe_server(&name).unwrap();
        let waiting = thread::spawn(move || listener.accept().is_ok());
        thread::sleep(std::time::Duration::from_millis(100));
        pipe_wake(&name);
        assert!(waiting.join().unwrap());
    }
}
