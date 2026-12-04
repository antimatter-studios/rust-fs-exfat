//! The CLI's writing verbs, on a spec-built volume in a scratch file.

mod write_support;

#[path = "support/image.rs"]
mod image_support;

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use write_support::{format, Geometry, Layout};

struct Scratch {
    directory: PathBuf,
    geometry: Geometry,
}

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tmp")
            .join(format!(
                "cli-write-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&directory).unwrap();
        let (bytes, geometry) = format(&Layout::default());
        image_support::sparse_copy_bytes(&bytes, &directory.join("volume.img"));
        Self {
            directory,
            geometry,
        }
    }

    fn image(&self) -> PathBuf {
        self.directory.join("volume.img")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn run(image: &Path, arguments: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fs")
        .arg(image)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A refusal may come before the input has been read.
    if let Err(problem) = child.stdin.take().unwrap().write_all(input) {
        assert_eq!(problem.kind(), std::io::ErrorKind::BrokenPipe);
    }
    child.wait_with_output().unwrap()
}

fn json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn atomic_write_refuses_without_changing_the_image() {
    let scratch = Scratch::new();
    let image = scratch.image();
    json(&run(&image, &["write", "/existing"], b"original"));
    let original = image_support::Snapshot::new(&image);
    let missing_image = image.with_file_name("missing.img");
    let message =
        "--atomic: exFAT has no journal, so a file cannot be replaced in one step; nothing was written";
    for (target, args) in [
        (image.as_path(), &["write", "--atomic", "/existing"][..]),
        (image.as_path(), &["write", "--atomic", "/missing"][..]),
        (
            image.as_path(),
            &["write", "--atomic", "--at", "1", "/existing"][..],
        ),
        (
            missing_image.as_path(),
            &["write", "--atomic", "/existing"][..],
        ),
    ] {
        let output = run(target, args, b"");
        assert_eq!(output.status.code(), Some(3), "{args:?}: {output:?}");
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"], message);
        assert!(output.stdout.is_empty());
        original.assert_unchanged(&image);
    }
    assert!(!missing_image.exists());
}

#[test]
fn write_help_lists_atomic_and_warns_about_range_writes() {
    let output = run(Path::new("unused.img"), &["write", "--help"], b"");
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(help
        .lines()
        .any(|line| line.trim_start().starts_with("--atomic")));
    assert!(help.contains("can leave that range half written: part old bytes, part new"));
}

#[test]
fn plain_write_preserves_the_directory_entry() {
    let scratch = Scratch::new();
    let image = scratch.image();
    let disk = image_support::Image::open(&image);
    let root = scratch.geometry.cluster_offset(scratch.geometry.root);
    let entry = (root..root + scratch.geometry.cluster)
        .step_by(32)
        .find(|&offset| disk.byte(offset) == 0)
        .unwrap();

    json(&run(&image, &["write", "/existing"], b"original"));
    json(&run(
        &image,
        &["touch", "--created", "1700000000120", "/existing"],
        b"",
    ));
    assert_eq!(disk.byte(entry), 0x85);
    let created = disk.word(entry + 8);
    let name = disk.read(entry + 64..entry + 96);
    assert_eq!(name[0], 0xc1);

    json(&run(&image, &["write", "/existing"], b"new"));
    assert_eq!(disk.byte(entry), 0x85);
    assert_eq!(disk.word(entry + 8), created);
    assert_eq!(disk.read(entry + 64..entry + 96), name);
    assert_eq!(run(&image, &["cat", "/existing"], b"").stdout, b"new");
}

#[test]
fn mkdir_and_write_change_the_image_and_leave_it_clean() {
    let scratch = Scratch::new();
    let image = scratch.image();
    let made = json(&run(&image, &["mkdir", "-p", "/a/b/c"], b""));
    assert_eq!(made["created"], serde_json::json!(["/a", "/a/b", "/a/b/c"]));
    let again = json(&run(&image, &["mkdir", "-p", "/a/b"], b""));
    assert_eq!(again["created"], serde_json::json!([]));
    let refused = run(&image, &["mkdir", "/a"], b"");
    assert!(!refused.status.success());
    let body: Vec<u8> = (0..300_000u32).map(|index| index as u8).collect();
    let written = json(&run(&image, &["write", "/a/b/c/data.bin"], &body));
    assert_eq!(written["written"], 300_000);
    json(&run(
        &image,
        &["write", "--at", "5", "/a/b/c/data.bin"],
        b"XY",
    ));
    let mut expected = body.clone();
    expected[5..7].copy_from_slice(b"XY");
    let cat = run(&image, &["cat", "/a/b/c/data.bin"], b"");
    assert!(cat.status.success());
    assert_eq!(cat.stdout, expected);
    json(&run(&image, &["write", "/a/b/c/data.bin"], b"short"));
    assert_eq!(
        run(&image, &["cat", "/a/b/c/data.bin"], b"").stdout,
        b"short"
    );
    let missing = run(&image, &["write", "--at", "0", "/absent"], b"x");
    let error: Value = serde_json::from_slice(&missing.stderr).unwrap();
    assert_eq!(error["kind"], "not_found");
    json(&run(
        &image,
        &["truncate", "--size", "2", "/a/b/c/data.bin"],
        b"",
    ));
    assert_eq!(run(&image, &["cat", "/a/b/c/data.bin"], b"").stdout, b"sh");
    assert!(!run(&image, &["rmdir", "/a/b/c"], b"").status.success());
    json(&run(&image, &["rm", "/a/b/c/data.bin"], b""));
    let removed = json(&run(&image, &["rmdir", "/a/b/c"], b""));
    assert_eq!(removed["removed"], "/a/b/c");
    json(&run(&image, &["write", "/kept.txt"], b"kept"));
    json(&run(&image, &["mv", "/kept.txt", "/a/moved.txt"], b""));
    assert_eq!(run(&image, &["cat", "/a/moved.txt"], b"").stdout, b"kept");
    json(&run(
        &image,
        &[
            "touch",
            "--modified",
            "1700000000120",
            "--utc-offset",
            "-300",
            "/a/moved.txt",
        ],
        b"",
    ));
    let stat = json(&run(&image, &["stat", "/a/moved.txt"], b""));
    assert_eq!(stat["modified"]["unix_milliseconds"], 1_700_000_000_120i64);
    assert_eq!(stat["modified"]["utc_offset_minutes"], -300);
    json(&run(&image, &["touch", "/a/new-empty"], b""));
    assert_eq!(
        json(&run(&image, &["stat", "/a/new-empty"], b""))["size"],
        0
    );
    json(&run(
        &image,
        &["attributes", "--set", "hidden,read-only", "/a/moved.txt"],
        b"",
    ));
    assert_eq!(
        json(&run(&image, &["stat", "/a/moved.txt"], b""))["attributes"],
        3
    );
    assert!(!run(
        &image,
        &["attributes", "--set", "bogus", "/a/moved.txt"],
        b""
    )
    .status
    .success());
    assert_eq!(json(&run(&image, &["label", "CLI"], b""))["label"], "CLI");
    assert!(!run(&image, &["label", "far too long a label"], b"")
        .status
        .success());
    let bytes = image_support::Image::open(&image);
    assert_eq!(bytes.byte(106) & 2, 0, "the volume is left clean");
    let check = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .args(["fsck", "-n"])
        .arg(&image)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["healthy"], true, "{report}");
    assert_eq!(report["unreferenced_clusters"], 0);
}

/// A volume with `/kept` and 40 clusters free.
fn nearly_full(scratch: &Scratch) -> (PathBuf, Vec<u8>) {
    let image = scratch.image();
    let mut volume = fs_exfat::write::open_path(&image, 0).unwrap();
    volume.mkdir("/dir").unwrap();
    volume.write_file("/kept", &[7; 100_000]).unwrap();
    let cluster = volume.reader().boot().cluster_size();
    let room = volume.free_clusters() - 40;
    volume.create("/filler").unwrap();
    volume.truncate("/filler", room * cluster).unwrap();
    volume.unmount().unwrap();
    let bytes = std::fs::read(&image).unwrap();
    (image, bytes)
}

fn changes_nothing(image: &Path, before: &[u8], arguments: &[&str], input: &[u8]) {
    let output = run(image, arguments, input);
    assert!(!output.status.success(), "{arguments:?}");
    assert!(
        std::fs::read(image).unwrap() == before,
        "{arguments:?} changed the image"
    );
}

#[test]
fn a_write_there_is_no_room_for_changes_nothing() {
    let scratch = Scratch::new();
    let (image, before) = nearly_full(&scratch);
    // Longer than any buffer the pipe is read through.
    let data = vec![9; 3 << 20];
    changes_nothing(&image, &before, &["write", "/kept"], &data);
    changes_nothing(&image, &before, &["write", "/new"], &data);
    changes_nothing(&image, &before, &["write", "--at", "0", "/kept"], &data);
    changes_nothing(&image, &before, &["write", "--at", "0", "/none"], &data);
    let end = u64::MAX.to_string();
    changes_nothing(&image, &before, &["write", "--at", &end, "/kept"], b"xx");
    changes_nothing(&image, &before, &["write", "/dir"], b"x");
    // From a file, whose length is known before it is read.
    let source = scratch.directory.join("source");
    std::fs::write(&source, &data).unwrap();
    let from = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
            .arg("fs")
            .arg(&image)
            .args(arguments)
            .stdin(std::fs::File::open(&source).unwrap())
            .output()
            .unwrap()
    };
    assert!(!from(&["write", "/kept"]).status.success());
    assert!(std::fs::read(&image).unwrap() == before);
    std::fs::write(&source, &data[..200_000]).unwrap();
    assert_eq!(json(&from(&["write", "/kept"]))["written"], 200_000);
    assert_eq!(run(&image, &["cat", "/kept"], b"").stdout, &data[..200_000]);
}

#[test]
fn a_mkdir_of_parents_that_fails_partway_makes_none() {
    let scratch = Scratch::new();
    let (image, before) = nearly_full(&scratch);
    let deep = "/deep".repeat(60);
    changes_nothing(&image, &before, &["mkdir", "-p", "/a/b:c/d"], b"");
    changes_nothing(&image, &before, &["mkdir", "-p", &deep], b"");
    changes_nothing(&image, &before, &["mkdir", "-p", "/kept/a"], b"");
}

#[cfg(unix)]
#[test]
fn an_unreadable_regular_input_keeps_the_old_file() {
    let scratch = Scratch::new();
    let (image, before) = nearly_full(&scratch);
    let source = scratch.directory.join("source");
    std::fs::write(&source, b"replacement").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fs")
        .arg(&image)
        .args(["write", "/kept"])
        .stdin(
            std::fs::OpenOptions::new()
                .append(true)
                .open(source)
                .unwrap(),
        )
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        std::fs::read(&image).unwrap() == before,
        "the old file changed"
    );
}

fn refuses_before_eof(image: &Path, arguments: &[&str], data: &[u8]) {
    let before = std::fs::read(image).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fs")
        .arg(image)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if let Err(problem) = stdin.write_all(data) {
        assert_eq!(problem.kind(), std::io::ErrorKind::BrokenPipe);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("write was still waiting with its input pipe open");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    drop(stdin);
    assert!(!status.success());
    assert!(std::fs::read(image).unwrap() == before);
}

#[test]
fn a_pipe_write_checks_the_path_before_waiting_for_input() {
    let scratch = Scratch::new();
    refuses_before_eof(&scratch.image(), &["write", "/missing/file"], b"");
}

#[test]
fn a_pipe_write_refuses_input_larger_than_the_heap_before_eof() {
    let bytes = Layout::default().bytes as usize;
    let scratch = Scratch::new();
    refuses_before_eof(&scratch.image(), &["write", "/new"], &vec![0; bytes + 1]);
}

#[test]
fn an_empty_positioned_write_beyond_the_heap_succeeds() {
    let scratch = Scratch::new();
    let image = scratch.image();
    json(&run(&image, &["write", "/kept"], b"kept"));
    let offset = u64::MAX.to_string();
    let written = json(&run(&image, &["write", "--at", &offset, "/kept"], b""));
    assert_eq!(written["written"], 0);
    assert_eq!(run(&image, &["cat", "/kept"], b"").stdout, b"kept");
    let missing = run(&image, &["write", "--at", &offset, "/missing"], b"");
    assert!(!missing.status.success());
}

#[cfg(unix)]
#[test]
fn a_leftover_temporary_file_does_not_block_pipe_input() {
    let scratch = Scratch::new();
    let mut child = Command::new("sh")
        .args([
            "-c",
            r#"printf stale > "$TMPDIR/fs-exfat-input-$$-0"; exec "$@""#,
            "sh",
        ])
        .env("TMPDIR", &scratch.directory)
        .arg(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fs")
        .arg(scratch.image())
        .args(["write", "/new"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stale = scratch
        .directory
        .join(format!("fs-exfat-input-{}-0", child.id()));
    let sent = child.stdin.take().unwrap().write_all(b"new");
    let output = child.wait_with_output().unwrap();
    assert_eq!(json(&output)["written"], 3);
    sent.unwrap();
    assert_eq!(std::fs::read(stale).unwrap(), b"stale");
}

#[test]
fn the_volume_stays_clean_while_a_pipe_is_open() {
    let scratch = Scratch::new();
    let image = scratch.image();
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fs")
        .arg(&image)
        .args(["write", "/new"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let data = vec![3; 2 << 20];
    stdin.write_all(&data).unwrap();
    let flags = image_support::Image::open(&image).byte(106);
    drop(stdin);
    assert_eq!(
        json(&child.wait_with_output().unwrap())["written"],
        data.len()
    );
    assert_eq!(flags & 2, 0, "the image was marked dirty before EOF");
}

#[cfg(unix)]
#[test]
fn a_regular_input_makes_no_temporary_file() {
    use std::io::{Seek, SeekFrom};

    let scratch = Scratch::new();
    let image = scratch.image();
    let data: Vec<u8> = (0..3_000_000u32).map(|index| (index >> 4) as u8).collect();
    let source = scratch.directory.join("source");
    std::fs::write(&source, &data).unwrap();
    // No temporary file can be made here.
    let nowhere = scratch.directory.join("absent");
    let write = |arguments: &[&str], input: Stdio| {
        Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
            .env("TMPDIR", &nowhere)
            .arg("fs")
            .arg(&image)
            .args(arguments)
            .stdin(input)
            .output()
            .unwrap()
    };
    let mut input = std::fs::File::open(&source).unwrap();
    input.seek(SeekFrom::Start(1000)).unwrap();
    let output = write(&["write", "/new"], input.into());
    assert_eq!(json(&output)["written"], data.len() - 1000);
    let input = std::fs::File::open(&source).unwrap();
    json(&write(&["write", "--at", "7", "/new"], input.into()));
    let mut expected = data[1000..1007].to_vec();
    expected.extend_from_slice(&data);
    assert!(run(&image, &["cat", "/new"], b"").stdout == expected);
    std::fs::write(&source, b"").unwrap();
    let input = std::fs::File::open(&source).unwrap();
    json(&write(&["write", "/new"], input.into()));
    assert!(run(&image, &["cat", "/new"], b"").stdout.is_empty());
    // The same directory stops a pipe, which is copied.
    let mut pipe = Command::new("echo").stdout(Stdio::piped()).spawn().unwrap();
    let piped = write(&["write", "/new"], pipe.stdout.take().unwrap().into());
    pipe.wait().unwrap();
    assert!(!piped.status.success());
}

#[test]
fn a_dirty_volume_is_refused_before_a_pipe_is_read() {
    let scratch = Scratch::new();
    let image = scratch.image();
    let mut bytes = std::fs::read(&image).unwrap();
    bytes[106] |= 2;
    std::fs::write(&image, &bytes).unwrap();
    refuses_before_eof(&image, &["write", "/new"], b"");
}
