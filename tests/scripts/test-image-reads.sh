#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
python3 -B - <<'PY'
import pathlib
import subprocess
import tempfile

guard = pathlib.Path("scripts/check-test-image-reads.sh").resolve()
subprocess.run(["bash", str(guard)], check=True)
with tempfile.TemporaryDirectory(prefix="exfat-image-read-guard-") as directory:
    root = pathlib.Path(directory)
    tests = root / "tests"
    tests.mkdir()
    allow = tests / "image-reads.allow"
    allow.write_text("")
    devices = tests / "image-devices.allow"
    devices.write_text("")
    source = tests / "planted.rs"
    for read in ('fs::read("disk.img")', 'std::fs::read("disk.img")',
                 'file.read_to_end(&mut bytes)', 'fs ::\nread("disk.img")',
                 'fs::read_to_string("disk.img")', 'file.read_to_string(&mut text)',
                 'use std::fs::read;', 'use std::fs::{File, read};'):
        source.write_text(read + "\n")
        result = subprocess.run(["bash", str(guard), str(root)], capture_output=True, text=True)
        assert result.returncode == 1 and "unbounded read" in result.stderr, result
    source.write_text('fs::read("sector.bin")\n')
    allow.write_text('tests/planted.rs\tfs::read("sector.bin")\t1\t512-byte sector dump\n')
    result = subprocess.run(["bash", str(guard), str(root)], capture_output=True, text=True)
    assert result.returncode == 1 and "not disk images" in result.stderr, result
    source.write_text('fs::read("report.txt")\n')
    allow.write_text('tests/planted.rs\tfs::read("report.txt")\t1\tNot a disk image: a text report\n')
    subprocess.run(["bash", str(guard), str(root)], check=True)
    source.write_text(source.read_text() * 2)
    assert subprocess.run(["bash", str(guard), str(root)], capture_output=True).returncode == 1
    source.write_text("fn no_read() {}\n")
    assert subprocess.run(["bash", str(guard), str(root)], capture_output=True).returncode == 1
    allow.write_text("")
    source.write_text("fn no_read() {}\n")
    subprocess.run(["bash", str(guard), str(root)], check=True)
    for device in ("struct Memory(Vec<u8>);\nimpl BlockRead for Memory {}",
                   "impl fs_core::BlockDevice for Memory {}",
                   "impl<'a> BlockRead for Memory<'a> {}"):
        source.write_text(device + "\n")
        result = subprocess.run(["bash", str(guard), str(root)], capture_output=True, text=True)
        assert result.returncode == 1 and "block device Memory" in result.stderr, result
    for buffer in ("let image = vec![0u8; 2 * 1024 * 1024];", "let image = vec![0; 8 << 20];",
                   "let image = vec![0; 65_536];"):
        source.write_text(buffer + "\n")
        result = subprocess.run(["bash", str(guard), str(root)], capture_output=True, text=True)
        assert result.returncode == 1 and "buffer in memory" in result.stderr, result
    source.write_text("let sector = vec![0u8; 4096];\nlet image = vec![0u8; layout.bytes];\n")
    subprocess.run(["bash", str(guard), str(root)], check=True)
    source.write_text("impl BlockRead for Memory {}\n")
    devices.write_text("tests/planted.rs\tMemory\t1\tsmall enough\n")
    result = subprocess.run(["bash", str(guard), str(root)], capture_output=True, text=True)
    assert result.returncode == 1 and "device allow-list entry" in result.stderr, result
    devices.write_text("tests/planted.rs\tMemory\t1\tOn disk: a FileVolume's device, counting reads\n")
    subprocess.run(["bash", str(guard), str(root)], check=True)
    source.write_text("fn no_device() {}\n")
    result = subprocess.run(["bash", str(guard), str(root)], capture_output=True, text=True)
    assert result.returncode == 1 and "stale device allow-list entry" in result.stderr, result
    devices.unlink()
    assert subprocess.run(["bash", str(guard), str(root)], capture_output=True).returncode == 1
    allow.unlink()
    assert subprocess.run(["bash", str(guard), str(root)], capture_output=True).returncode == 1
print("PASS  disk images are never read whole or held in memory; image allowances fail")
PY
