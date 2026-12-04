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
    child.stdin.take().unwrap().write_all(input).unwrap();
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
