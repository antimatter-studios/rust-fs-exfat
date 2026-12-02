mod interface_support;

#[path = "support/image.rs"]
mod image_support;

use image_support::{Image, Snapshot};

use serde_json::Value;
use std::process::{Command, Output};

fn run(image: &std::path::Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fs")
        .arg(image)
        .args(arguments)
        .output()
        .unwrap()
}

#[test]
fn listing_stat_and_cat_preserve_metadata_and_zero_filling() {
    let fixture = interface_support::Temp::new();
    let listing = run(&fixture.image, &["ls", "/"]);
    assert!(
        listing.status.success(),
        "{}",
        String::from_utf8_lossy(&listing.stderr)
    );
    let entries: Value = serde_json::from_slice(&listing.stdout).unwrap();
    assert_eq!(entries.as_array().unwrap().len(), 3);
    let metadata = run(&fixture.image, &["stat", "/eXAMPLE.TXT"]);
    let metadata: Value = serde_json::from_slice(&metadata.stdout).unwrap();
    assert_eq!(metadata["size"], 1030);
    assert_eq!(metadata["valid_data_length"], 513);
    assert_eq!(metadata["created"]["year"], 2026);
    let contents = run(&fixture.image, &["cat", "Example.txt"]);
    assert!(contents.status.success());
    assert_eq!(contents.stdout, interface_support::expected());
    assert!(run(&fixture.image, &["cat", "Empty.bin"]).stdout.is_empty());
    assert_eq!(
        run(&fixture.image, &["cat", "Sub/Child.bin"]).stdout,
        b"nested\n"
    );
}

#[test]
fn verified_export_reports_digest_and_never_replaces_the_source() {
    let fixture = interface_support::Temp::new();
    let original = Snapshot::new(&fixture.image);
    let destination = fixture.directory.join("result.bin");
    let output = run(
        &fixture.image,
        &[
            "export",
            "Example.txt",
            destination.to_str().unwrap(),
            "--verify",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["verified"], true);
    image_support::assert_bytes(&destination, &interface_support::expected());
    assert!(!run(
        &fixture.image,
        &[
            "export",
            "Example.txt",
            destination.to_str().unwrap(),
            "--verify"
        ]
    )
    .status
    .success());
    assert!(run(
        &fixture.image,
        &[
            "export",
            "Example.txt",
            destination.to_str().unwrap(),
            "--verify",
            "--replace"
        ]
    )
    .status
    .success());
    assert!(!run(
        &fixture.image,
        &[
            "export",
            "Example.txt",
            fixture.image.to_str().unwrap(),
            "--replace",
            "--verify"
        ]
    )
    .status
    .success());
    assert_eq!(
        run(&fixture.image, &["export", "Example.txt", "-", "--verify"])
            .status
            .code(),
        Some(2)
    );
    original.assert_unchanged(&fixture.image);
}

#[test]
fn errors_are_structured_and_read_only_modes_are_explicit() {
    let fixture = interface_support::Temp::new();
    let missing = run(&fixture.image, &["stat", "absent"]);
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
    let error: Value = serde_json::from_slice(&missing.stderr).unwrap();
    assert_eq!(error["kind"], "not_found");
    assert!(!run(&fixture.image, &["cat", "/"]).status.success());
    assert!(!run(&fixture.image, &["ls", "Example.txt"]).status.success());
    assert_eq!(
        run(&fixture.image, &["--offset", "1", "ls"]).status.code(),
        Some(2)
    );
    for name in ["fs.exfat", "fsck.exfat"] {
        let output = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
            .args([name, "--version"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout).unwrap().contains(name));
    }
    let help = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .args(["fsck", "--help"])
        .output()
        .unwrap();
    assert!(String::from_utf8(help.stdout)
        .unwrap()
        .contains("never repairs"));
}

#[test]
fn check_only_checker_reports_clean_and_dirty_without_changing_bytes() {
    let fixture = interface_support::Temp::new();
    let image = Image::open(&fixture.image);
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
            .arg("fsck")
            .arg(&fixture.image)
            .arg("-n")
            .output()
            .unwrap()
    };
    let output = check();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["check_only"], true);
    assert_eq!(report["files"], 3);
    image.patch(106, &[image.byte(106) | 2]);
    let dirty_snapshot = Snapshot::new(&fixture.image);
    let dirty = check();
    assert_eq!(dirty.status.code(), Some(4));
    assert_eq!(
        serde_json::from_slice::<Value>(&dirty.stdout).unwrap()["dirty"],
        true
    );
    let repair = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fsck")
        .arg(&fixture.image)
        .arg("--repair")
        .output()
        .unwrap();
    assert_eq!(repair.status.code(), Some(16));
    dirty_snapshot.assert_unchanged(&fixture.image);
}

#[test]
fn fsck_counts_uninterpreted_entries_apart_from_its_verdict() {
    let fixture = interface_support::Temp::new();
    let image = Image::open(&fixture.image);
    // A Vendor Extension entry (specification section 7.8) after the name
    // entry of Sub/Child.bin, which a reader may ignore.
    let mut child = interface_support::base::file_set("Child.bin", 0x20, 9, 7, true);
    child[1] += 1;
    let mut vendor = vec![0u8; 32];
    vendor[0] = 0xE0;
    vendor[2..18].fill(0x5A);
    child.extend_from_slice(&vendor);
    interface_support::base::seal_set(&mut child);
    let sub = 38 * 512;
    image.patch(sub, &child);
    let output = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fsck")
        .arg(&fixture.image)
        .arg("-n")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["healthy"], true);
    let counts = &report["uninterpreted_entries"];
    assert_eq!(counts["vendor_extension"], 1);
    for kind in [
        "vendor_allocation",
        "unknown_benign_primary",
        "unknown_critical_primary",
        "unknown_critical_secondary",
        "unknown_benign_secondary",
    ] {
        assert_eq!(counts[kind], 0, "{kind}");
    }
}

#[test]
fn fsck_lists_spec_deviations_apart_from_its_verdict() {
    // The fixture's ClusterCount (100) is less than the 4064 clusters its
    // VolumeLength holds (specification section 3.1.9), in both boot sectors,
    // and its PercentInUse is 0 with 8 of 100 clusters allocated (3.1.18).
    let fixture = interface_support::Temp::new();
    let output = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("fsck")
        .arg(&fixture.image)
        .arg("-n")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["healthy"], true);
    let deviations = &report["deviations"];
    let found: Vec<_> = deviations["found"]
        .as_array()
        .unwrap()
        .iter()
        .map(|deviation| {
            (
                deviation["rule"].as_str().unwrap(),
                deviation["section"].as_str().unwrap(),
                deviation["severity"].as_str().unwrap(),
                deviation["offset"].as_u64().unwrap(),
                deviation["length"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("cluster-count", "3.1.9", "warning", 92, 4),
            ("cluster-count", "3.1.9", "warning", 6236, 4),
            ("percent-in-use", "3.1.18", "warning", 112, 1),
        ]
    );
    assert!(deviations["found"][0]["detail"]
        .as_str()
        .unwrap()
        .contains("4064"));
    assert_eq!(deviations["omitted"], serde_json::json!({}));
    assert_eq!(deviations["complete"], true);
    assert_eq!(deviations["skipped"], serde_json::json!([]));
    assert_eq!(deviations["skipped_omitted"], 0);
}

/// The `cli` tier (tests/cli/*.sh) runs the installed tools on
/// tests/cli/sample.img.gz, and checks the decompressed bytes against
/// tests/cli/sample.img.sha256. This holds that digest to the volume this
/// file's tests build, so both suites test the same bytes and a change to
/// the builder that leaves the shell suite's copy stale fails here.
#[test]
fn the_cli_tiers_sample_volume_is_the_one_these_tests_build() {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(interface_support::image())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/cli/sample.img.sha256");
    let expected = format!("{digest}\n");
    let recorded = std::fs::File::open(path).unwrap();
    let length = recorded.metadata().unwrap().len();
    image_support::compare(recorded, expected.as_bytes(), length, expected.len() as u64)
        .unwrap_or_else(|error| {
            panic!(
                "tests/cli/sample.img.gz and its .sha256 are stale ({error}): regenerate them \
                 from tests/interface_support::image()"
            )
        });
}

fn mkfs(arguments: &[&str], target: &std::path::Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .arg("mkfs")
        .args(arguments)
        .arg(target)
        .output()
        .unwrap()
}

#[test]
fn mkfs_creates_a_volume_the_reader_and_checker_accept() {
    let fixture = interface_support::Temp::new();
    let target = fixture.directory.join("formatted.img");
    let output = mkfs(
        &[
            "--size", "64M", "-L", "Backup", "--serial", "1234abcd", "-S", "4096",
        ],
        &target,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["dry_run"], false);
    assert_eq!(report["label"], "Backup");
    assert_eq!(report["bytes_per_sector"], 4096);
    assert_eq!(report["cluster_size"], 4096);
    assert_eq!(report["volume_serial"], "1234abcd");
    assert_eq!(std::fs::metadata(&target).unwrap().len(), 64 << 20);
    let check = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .args(["fsck", "-n"])
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stdout)
    );
    let check: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(check["healthy"], true);
    assert_eq!(check["deviations"]["found"], Value::Array(Vec::new()));
    let listing = run(&target, &["ls", "/"]);
    assert_eq!(listing.stdout, b"[]\n");
    // A second format of the existing file, with another layout.
    let output = mkfs(
        &[
            "--cluster-size",
            "16K",
            "--fats",
            "2",
            "--guid",
            "00112233-4455-6677-8899-aabbccddeeff",
        ],
        &target,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["cluster_size"], 16384);
    assert_eq!(report["number_of_fats"], 2);
    assert_eq!(report["label"], Value::Null);
    assert_eq!(report["guid"], "00112233445566778899aabbccddeeff");
}

#[test]
fn mkfs_dry_runs_and_refusals_write_nothing() {
    let fixture = interface_support::Temp::new();
    let target = fixture.directory.join("absent.img");
    let output = mkfs(&["--size", "40G", "-n"], &target);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["dry_run"], true);
    assert_eq!(report["cluster_size"], 128 << 10);
    assert_eq!(report["notes"], serde_json::json!([]));
    assert!(!target.exists());
    for arguments in [
        &["--size", "64M", "-L", "a label too long"][..],
        &["--size", "64M", "-S", "8192"],
        &["--size", "64M", "--cluster-size", "3000"],
        &["--size", "512K"],
        &["--size", "64M", "--fats", "3"],
        &["--size", "64Q"],
        &[],
    ] {
        let output = mkfs(arguments, &target);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(!target.exists(), "{arguments:?}");
        // Nothing but the error is there.
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["code"], 2, "{arguments:?}");
    }
    let original = Snapshot::new(&fixture.image);
    let output = mkfs(&["-n"], &fixture.image);
    assert!(output.status.success());
    let output = mkfs(&["--size", "1T"], &fixture.image);
    assert_eq!(output.status.code(), Some(2));
    original.assert_unchanged(&fixture.image);
    let help = Command::new(env!("CARGO_BIN_EXE_rust-fs-exfat"))
        .args(["mkfs.exfat", "--version"])
        .output()
        .unwrap();
    assert!(String::from_utf8(help.stdout)
        .unwrap()
        .contains("mkfs.exfat"));
}

/// Who else counts as a user of a target is src/write_claim.rs's tests.
#[test]
fn mkfs_refuses_a_target_in_use_and_writes_nothing() {
    let fixture = interface_support::Temp::new();
    let before = image_support::Snapshot::new(&fixture.image);
    let lock = std::fs::File::open(&fixture.image).unwrap();
    lock.lock().unwrap();
    let output = mkfs(&[], &fixture.image);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let error = String::from_utf8_lossy(&output.stderr);
    let wanted = format!(
        "{} is in use, so nothing was written: another process holds a lock on it; \
         unmount, detach or close it, and run again",
        fixture.image.display()
    );
    assert!(error.contains(&wanted), "{error}");
    before.assert_unchanged(&fixture.image);
    // A dry run only reads.
    assert!(mkfs(&["-n"], &fixture.image).status.success());
    drop(lock);
    let output = mkfs(&[], &fixture.image);
    assert!(output.status.success(), "{output:?}");
}

/// A note is in the report, and the other stream has nothing.
#[test]
fn mkfs_puts_its_notes_in_the_report() {
    let fixture = interface_support::Temp::new();
    let target = fixture.directory.join("noted.img");
    let output = mkfs(&["--size", "8M"], &target);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report["notes"].is_array(), "{report}");
}
