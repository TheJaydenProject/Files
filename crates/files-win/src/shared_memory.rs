//! A named block of shared memory (a file mapping backed by the paging file): the
//! terminal's integration script reads its script and Files' payloads from one
//! (DESIGN 7.8).

use std::io;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    SetLastError,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows_core::HSTRING;

/// A named block of memory other processes can open by its name.
pub struct SharedMemory {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

// SAFETY: the handle and the view belong to this value alone; writes need `&mut self`,
// and the u32 fields are reached only through atomics.
unsafe impl Send for SharedMemory {}
// SAFETY: as for Send: `&self` methods only read, or store and load atomically.
unsafe impl Sync for SharedMemory {}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: the view and the handle came from MapViewOfFile and CreateFileMappingW
        // and are let go once, here; nothing reaches the view after this.
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

fn out_of_range() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "past the end of the shared memory",
    )
}

impl SharedMemory {
    /// Makes the block `name` (`Local\...`) of `len` bytes, all zero. A name that is
    /// taken already is an error: the block would be someone else's.
    pub fn create(name: &str, len: usize) -> io::Result<SharedMemory> {
        let wide = HSTRING::from(name);
        let size = u64::try_from(len).map_err(|_| out_of_range())?;
        // SAFETY: `wide` outlives the call; the paging file backs the block; default
        // security. The last error is cleared first, so afterwards it says only whether
        // the name was taken.
        let handle = unsafe {
            SetLastError(ERROR_SUCCESS);
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                (size >> 32) as u32,
                size as u32,
                &wide,
            )
        }?;
        // SAFETY: a plain read of this thread's last error, set by the call above.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            // SAFETY: the handle came from CreateFileMappingW and is closed once.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("the shared memory {name} exists already"),
            ));
        }
        // SAFETY: `handle` is a mapping of `len` bytes; the whole of it is viewed.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, len) };
        if view.Value.is_null() {
            let error = io::Error::last_os_error();
            // SAFETY: as above, closed once.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(error);
        }
        Ok(SharedMemory { handle, view, len })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn base(&self) -> *mut u8 {
        self.view.Value.cast()
    }

    fn check(&self, offset: usize, len: usize) -> io::Result<()> {
        match offset.checked_add(len) {
            Some(end) if end <= self.len => Ok(()),
            _ => Err(out_of_range()),
        }
    }

    /// Copies `bytes` in at `offset`.
    pub fn write(&mut self, offset: usize, bytes: &[u8]) -> io::Result<()> {
        self.check(offset, bytes.len())?;
        // SAFETY: the range was checked to lie within the view, which lives as long as
        // `self`; `bytes` is a separate allocation, so the two don't overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base().add(offset), bytes.len());
        }
        Ok(())
    }

    /// `len` bytes from `offset`.
    pub fn read(&self, offset: usize, len: usize) -> io::Result<Vec<u8>> {
        self.check(offset, len)?;
        let mut out = vec![0u8; len];
        // SAFETY: the range was checked to lie within the view; `out` is new.
        unsafe {
            std::ptr::copy_nonoverlapping(self.base().add(offset), out.as_mut_ptr(), len);
        }
        Ok(out)
    }

    fn word(&self, offset: usize) -> io::Result<&AtomicU32> {
        self.check(offset, 4)?;
        if !offset.is_multiple_of(4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a u32 in shared memory sits at a multiple of 4",
            ));
        }
        // SAFETY: in range and 4-aligned (the view starts page-aligned); the view lives as
        // long as `self`, and the word is only reached atomically.
        Ok(unsafe { AtomicU32::from_ptr(self.base().add(offset).cast()) })
    }

    /// Stores a u32 at `offset` (a multiple of 4) so that a reader who sees it also sees
    /// every write made before it.
    pub fn store_u32(&self, offset: usize, value: u32) -> io::Result<()> {
        self.word(offset)?.store(value, Ordering::SeqCst);
        Ok(())
    }

    pub fn load_u32(&self, offset: usize) -> io::Result<u32> {
        Ok(self.word(offset)?.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!(r"Local\files-test-{tag}-{}-{nanos}", std::process::id())
    }

    #[test]
    fn a_block_holds_what_is_written_and_its_name_is_its_own() {
        let name = unique("shm");
        let mut block = SharedMemory::create(&name, 4096).unwrap();
        assert_eq!(block.len(), 4096);
        assert_eq!(block.read(100, 4).unwrap(), [0, 0, 0, 0], "starts zeroed");
        block.write(100, b"hello").unwrap();
        assert_eq!(block.read(100, 5).unwrap(), b"hello");
        block.store_u32(0, 4_294_967_295).unwrap();
        assert_eq!(block.load_u32(0).unwrap(), u32::MAX);
        // Past the end, or a u32 off its alignment, is refused.
        assert!(block.write(4094, b"abc").is_err());
        assert!(block.read(4090, 7).is_err());
        assert!(block.store_u32(2, 1).is_err());
        // The name is taken while the block lives: a second one by it is refused.
        assert!(SharedMemory::create(&name, 4096).is_err());
        drop(block);
        assert!(SharedMemory::create(&name, 4096).is_ok(), "free again");
    }
}
