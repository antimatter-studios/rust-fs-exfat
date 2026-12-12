#!/usr/bin/env python3
import collections
import pathlib
import re
import sys

NOT_AN_IMAGE = "Not a disk image: "

# Block devices a test defines, and large zeroed buffers, may not hold a disk
# image in memory: disk images belong on disk (fs_core::test_support::FileVolume).
# Every block device type under tests/ and fuzz/shared/ is listed in
# tests/image-devices.allow with what it holds, and so is every zeroed buffer of
# 64 KiB or more whose size is written out. "No files: " is for a target with no
# filesystem at all (the browser build), where nothing else can hold a volume.
DEVICE_REASONS = ("On disk: ", "Toy: ", "Not a disk image: ", "No files: ")
DEVICE = re.compile(
    r"\bimpl\b(?:\s*<[^>{]*>)?\s+(?:[\w:]*::)?(?:BlockRead|BlockDevice)\s+for\s+"
    r"(?:[\w:]*::)?([A-Za-z_]\w*)"
)
ZEROED = re.compile(r"vec!\[\s*0(?:u8)?\s*;\s*([^\]]+?)\s*\]")
TOY_LIMIT = 64 * 1024


def check(root):
    allow = {}
    for number, line in enumerate((root / "tests/image-reads.allow").read_text().splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        path, pattern, count, reason = line.split("\t")
        key = (path, pattern)
        if key in allow or not reason.startswith(NOT_AN_IMAGE) or int(count) < 1:
            raise ValueError(
                f"invalid allow-list entry {number}: only files that are not disk images may be "
                f"read whole, and the reason must start with {NOT_AN_IMAGE!r}"
            )
        allow[key] = (int(count), reason)
    pattern = re.compile(
        r"\b(?:std\s*::\s*)?fs\s*::\s*(?:read|read_to_string)\s*\("
        r"|\.\s*(?:read_to_end|read_to_string)\s*\("
        r"|\buse\s+(?:std\s*::\s*)?fs\s*::\s*(?:read\b|\{[^}]*\bread\b)"
    )
    found = collections.Counter()
    problems = []
    tests = root / "tests"
    paths = sorted(tests.rglob("*.rs"))
    if not paths:
        raise ValueError("no Rust test sources found")
    for path in paths:
        source = path.read_text()
        name = path.relative_to(root).as_posix()
        for match in pattern.finditer(source):
            line = source.count("\n", 0, match.start()) + 1
            text = source.splitlines()[line - 1].strip()
            key = (name, text)
            found[key] += 1
            if key not in allow or found[key] > allow[key][0]:
                problems.append(
                    f"{name}:{line}: unbounded read: {text} (stream disk images through "
                    "tests/support/image.rs; a file that is not a disk image needs an entry in "
                    "tests/image-reads.allow saying what it is)"
                )
    for key, (count, _) in allow.items():
        if found[key] != count:
            problems.append(f"stale allow-list entry: {key[0]}: {key[1]}")
    problems.extend(check_devices(root))
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    return 0


def size_of(expression):
    """The value of a zeroed buffer's size when it is written out in numbers,
    or None when it names something (a layout, a constant, a length)."""
    text = re.sub(r"\bas\s+(?:usize|u64|u32)\b", "", expression).replace("_", "")
    if not re.fullmatch(r"[\d\s*+<()-]+", text):
        return None
    try:
        return eval(text, {"__builtins__": {}}, {})  # digits and operators only
    except (SyntaxError, TypeError, ValueError, ZeroDivisionError):
        return None


def check_devices(root):
    allow = {}
    path = root / "tests/image-devices.allow"
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        source, text, count, reason = line.split("\t")
        key = (source, text)
        if key in allow or not reason.startswith(DEVICE_REASONS) or int(count) < 1:
            raise ValueError(
                f"invalid device allow-list entry {number}: the reason must start with one of "
                f"{DEVICE_REASONS!r}"
            )
        allow[key] = int(count)
    found = collections.Counter()
    problems = []
    paths = sorted((root / "tests").rglob("*.rs"))
    shared = root / "fuzz/shared"
    if shared.is_dir():
        paths += sorted(shared.rglob("*.rs"))
    for path in paths:
        source = path.read_text()
        name = path.relative_to(root).as_posix()
        for match in DEVICE.finditer(source):
            line = source.count("\n", 0, match.start()) + 1
            key = (name, match.group(1))
            found[key] += 1
            if key not in allow or found[key] > allow[key]:
                problems.append(
                    f"{name}:{line}: block device {match.group(1)}: a test's volume is a "
                    "FileVolume on disk, never bytes in memory (a device that is not an "
                    "image in memory needs an entry in tests/image-devices.allow saying what "
                    "it holds)"
                )
        for match in ZEROED.finditer(source):
            size = size_of(match.group(1))
            if size is None or size < TOY_LIMIT:
                continue
            line = source.count("\n", 0, match.start()) + 1
            text = source.splitlines()[line - 1].strip()
            key = (name, text)
            found[key] += 1
            if key not in allow or found[key] > allow[key]:
                problems.append(
                    f"{name}:{line}: a {size}-byte buffer in memory: {text} (build the "
                    "volume on disk with a FileVolume; a buffer that is not an image needs "
                    "an entry in tests/image-devices.allow saying what it is)"
                )
    for key, count in allow.items():
        if found[key] != count:
            problems.append(f"stale device allow-list entry: {key[0]}: {key[1]}")
    return problems


if __name__ == "__main__":
    try:
        sys.exit(check(pathlib.Path(sys.argv[1])))
    except (OSError, ValueError) as error:
        print(f"test image reads: cannot check: {error}", file=sys.stderr)
        sys.exit(1)
