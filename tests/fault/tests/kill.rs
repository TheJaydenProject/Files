//! Kills at random points (Task 3.13, NFR-12): a copy killed mid-way never leaves a part
//! under the real name, and a settings save killed mid-way never leaves config.toml
//! unreadable. Heavy (2 GB, 1,000 kills), so the everyday run skips them: CI runs them
//! with --include-ignored, and the nightly job with 10,000 kills. FAULT_COPY_MB and
//! FAULT_SAVE_KILLS change the sizes.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use fault_tests::{env_number, random_below};
use files_settings::{DataDir, Settings};

/// A source of `mb` MiB, each MiB a different byte, so a misplaced block would show.
fn big_file(path: &Path, mb: u64) {
    let mut file = File::create(path).unwrap();
    let mut block = vec![0u8; 1 << 20];
    for at in 0..mb {
        block.fill((at % 251) as u8);
        file.write_all(&block).unwrap();
    }
    file.sync_all().unwrap();
}

/// The byte at the start of the file's last MiB.
fn last_block_byte(path: &Path, mb: u64) -> u8 {
    let mut file = File::open(path).unwrap();
    file.seek(SeekFrom::Start((mb - 1) << 20)).unwrap();
    let mut byte = [0u8];
    file.read_exact(&mut byte).unwrap();
    byte[0]
}

fn copy(source: &Path, target: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_copier"))
        .arg(source)
        .arg(target)
        .spawn()
        .unwrap()
}

#[test]
#[ignore = "fault injection: a 2 GB copy killed 20 times; CI runs it"]
fn kill_mid_copy_leaves_no_real_named_partial() {
    let mb = env_number("FAULT_COPY_MB", 2048).max(1);
    let size = mb << 20;
    let place = tempfile::tempdir().unwrap();
    let source = place.path().join("big.bin");
    big_file(&source, mb);

    // One whole copy says how long a copy takes, so the kills land inside it.
    let whole = place.path().join("whole");
    fs::create_dir(&whole).unwrap();
    let started = Instant::now();
    assert!(copy(&source, &whole).wait().unwrap().success());
    let span = started.elapsed().as_millis() as u64;
    fs::remove_dir_all(&whole).unwrap();

    for run in 0..20 {
        let target = place.path().join(format!("run{run}"));
        fs::create_dir(&target).unwrap();
        let mut copier = copy(&source, &target);
        std::thread::sleep(Duration::from_millis(random_below(span)));
        let _ = copier.kill();
        let _ = copier.wait();
        let real = target.join("big.bin");
        if let Ok(meta) = fs::metadata(&real) {
            assert_eq!(meta.len(), size, "run {run}: the real name holds a part");
            assert_eq!(last_block_byte(&real, mb), ((mb - 1) % 251) as u8);
        }
        assert_eq!(fs::metadata(&source).unwrap().len(), size, "run {run}");
        // A leftover .files-partial is allowed: the next start lists it.
        fs::remove_dir_all(&target).unwrap();
    }
}

#[test]
#[ignore = "fault injection: 1,000 saves killed mid-way; CI runs it, the nightly job 10,000"]
fn settings_save_survives_kills() {
    let kills = env_number("FAULT_SAVE_KILLS", 1000);
    let home = tempfile::tempdir().unwrap();
    for kill in 0..kills {
        let mut saver = Command::new(env!("CARGO_BIN_EXE_saver"))
            .arg(home.path())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(1 + random_below(30)));
        let _ = saver.kill();
        let _ = saver.wait();
        let settings = Settings::load(DataDir::at(home.path()));
        assert!(
            settings.problems().is_empty(),
            "kill {kill}: {:?}",
            settings.problems()
        );
        let scale = settings.config().look.scale;
        assert!(scale == 1.0 || scale == 1.25, "kill {kill}: scale {scale}");
    }
}
