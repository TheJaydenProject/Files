//! The integration's shared memory (DESIGN 7.8): the script the shell runs, and the text
//! of Files' next run-a-line or go-to-a-folder, guarded by a write epoch.

use std::io;

use files_win::SharedMemory;

/// Where things sit in the block: the epoch, the script's length, the payload's length,
/// then the script, then the payload.
pub const EPOCH_AT: usize = 0;
pub const SCRIPT_LEN_AT: usize = 4;
pub const PAYLOAD_LEN_AT: usize = 8;
pub const SCRIPT_AT: usize = 16;
pub const SCRIPT_MAX: usize = 64 << 10;
pub const PAYLOAD_AT: usize = SCRIPT_AT + SCRIPT_MAX;
pub const PAYLOAD_MAX: usize = 32 << 10;
const SIZE: usize = PAYLOAD_AT + PAYLOAD_MAX;
/// The epoch while Files writes a payload: a reader who sees it drops what it read.
pub const WRITING: u32 = u32::MAX;

/// A session's shared memory, under a name nobody can guess.
pub struct Payload {
    memory: SharedMemory,
    name: String,
    epoch: u32,
}

fn too_long(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{what} is too long for the terminal's shared memory"),
    )
}

/// A length that was checked against a maximum far below 4 GiB.
fn length(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl Payload {
    /// A new block holding `script`, named `Local\files-terminal-<random>`.
    pub fn create(script: &str) -> io::Result<Payload> {
        if script.len() > SCRIPT_MAX {
            return Err(too_long("The integration script"));
        }
        let name = format!(r"Local\files-terminal-{}", random_hex()?);
        let mut memory = SharedMemory::create(&name, SIZE)?;
        memory.write(SCRIPT_AT, script.as_bytes())?;
        memory.store_u32(SCRIPT_LEN_AT, length(script.len()))?;
        Ok(Payload {
            memory,
            name,
            epoch: 0,
        })
    }

    /// The block's name, for `FILES_TERMINAL`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Puts `text` where the script's next chord reads it: the epoch reads 4294967295
    /// while the text is written, then a new value (never 4294967295 or 0).
    pub fn write(&mut self, text: &str) -> io::Result<()> {
        if text.len() > PAYLOAD_MAX {
            return Err(too_long("The text"));
        }
        self.memory.store_u32(EPOCH_AT, WRITING)?;
        self.memory.write(PAYLOAD_AT, text.as_bytes())?;
        self.memory.store_u32(PAYLOAD_LEN_AT, length(text.len()))?;
        self.epoch = match self.epoch.wrapping_add(1) {
            0 | WRITING => 1,
            next => next,
        };
        self.memory.store_u32(EPOCH_AT, self.epoch)
    }
}

/// Sixteen random bytes as hex: a session's token, or its block's name.
pub fn random_hex() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload_of(block: &Payload) -> String {
        let len = block.memory.load_u32(PAYLOAD_LEN_AT).unwrap() as usize;
        String::from_utf8(block.memory.read(PAYLOAD_AT, len).unwrap()).unwrap()
    }

    #[test]
    fn write_sets_a_new_epoch_after_the_text() {
        let mut block = Payload::create("Write-Host 'hi'").unwrap();
        assert!(block.name().starts_with(r"Local\files-terminal-"));
        assert_eq!(block.name().len(), r"Local\files-terminal-".len() + 32);
        let script_len = block.memory.load_u32(SCRIPT_LEN_AT).unwrap() as usize;
        assert_eq!(
            block.memory.read(SCRIPT_AT, script_len).unwrap(),
            b"Write-Host 'hi'"
        );
        assert_eq!(
            block.memory.load_u32(EPOCH_AT).unwrap(),
            0,
            "nothing to read yet"
        );
        block.write(r"C:\Users\someone\my files").unwrap();
        assert_eq!(block.memory.load_u32(EPOCH_AT).unwrap(), 1);
        assert_eq!(payload_of(&block), r"C:\Users\someone\my files");
        block.write("echo two").unwrap();
        assert_eq!(block.memory.load_u32(EPOCH_AT).unwrap(), 2);
        assert_eq!(payload_of(&block), "echo two");
        // Round the top, the epoch skips 4294967295 (writing) and 0 (never written).
        block.epoch = WRITING - 1;
        block.write("x").unwrap();
        assert_eq!(block.memory.load_u32(EPOCH_AT).unwrap(), 1);
        // Too long a text is refused, and what was there stays.
        assert!(block.write(&"a".repeat(PAYLOAD_MAX + 1)).is_err());
        assert_eq!(payload_of(&block), "x");
        // Two blocks never share a name.
        assert_ne!(Payload::create("").unwrap().name(), block.name());
    }
}
