# rust-fs-exfat

An exFAT filesystem driver that reads and writes, with safe Rust decoders and a
read-only salvage adapter, licensed under MIT.

**Status: experimental and unreleased.** Boot-region reports, system metadata,
directory iteration, file reads, timestamps, volume-upcase path lookup, a
C ABI and command-line tools are implemented, which completes
[Milestone 1](https://github.com/antimatter-studios/rust-fs-exfat/issues/1).
Writing is implemented through a separate API ([#135](https://github.com/antimatter-studios/rust-fs-exfat/issues/135)):
a volume can be mounted for writing, files and directories created and written,
truncated, removed and renamed, and times, attributes and the label set. A
formatter creates new, empty volumes. Linux exfatprogs, the Linux kernel and
the pinned relan/exfat implementation check supported write operations in both
directions at both sector sizes; a block-cut matrix checks interrupted writes.
Two-FAT interoperability and repair are not supported. The formatter is also
checked on macOS.

The evidence is limited. Listings and every file's SHA-256 are compared with the
macOS driver on images macOS formatted and populated, at 512 and 4096 bytes per
sector, and `fsck_exfat -n` agrees on them. The raw and block device nodes of
such images, at both sector sizes, give the same file hashes as the macOS driver.
Nothing has been compared with an image Windows formatted
([#22](https://github.com/antimatter-studios/rust-fs-exfat/issues/22)), or with a
real disk. Known limits:

- The macOS driver keeps original bytes up to the next sector boundary past an
  unaligned ValidDataLength. This reader returns zeros from the exact length, as the
  specification requires, so the two differ on such a file.

## API layers

The crate is read in three layers, the shared traits of `fs_core::layers`:
`VolumeAPI`, `PrimitiveAPI` and `FileAPI`. `layers::ExfatVolume` implements all
three over the exFAT modules below. Every layer takes `fs_core::BlockRead` only,
so none of them can write to a source by type.

`OpenVolume::open` refuses what the strict reader refuses.
`OpenVolume::open_for_salvage` needs only a usable geometry from either boot
region, and offers files only when the strict reader accepts the volume. Through
the traits, VolumeAPI gives bounded volume-relative reads, geometry, both boot
regions and a health verdict; PrimitiveAPI gives the located structures and the
salvage verbs through `ExfatSalvage`; FileAPI gives the strict namespace. The
exFAT-specific surface of each layer is:

- **VolumeAPI** reads the bytes of a volume and opens it as a strict exFAT
  volume. `interface::open_device` and `interface::open_path` build a
  `volume::Volume`; `Volume::open` (or `open_with_limits`, with `ReadLimits`)
  accepts a volume only when its main boot region, root directory, allocation
  bitmap and up-case table check out, and then offers `boot()`, `metadata()`,
  `bitmap()`, `upcase()`, `fat_entry` and `cluster_chain`. Below it, the raw
  part works on any source: `device::Reader` makes bounded, positioned reads of
  any byte range (aligned to 512 bytes inside, `Error::Bounds` past the end),
  and `boot::BootRegions::read` reads the main and backup boot regions with
  their checksums and differences, and `strict()` demands a valid one.
- **PrimitiveAPI** is `fs_exfat::primitives`: decoders that keep damaged values
  and validity flags instead of refusing them. It decodes boot sectors and
  regions, FAT words and windows, entry sets (`RawEntrySet`, `parse_set`,
  `find_sets`, the set checksum and name hash), the allocation bitmap
  (`RawAllocationBitmap`), the up-case table (`RawUpcaseTable`) and root system
  entries (`RawRootMetadata`), and walks FAT chains best-effort: it stops at
  broken links, special values, loops and caller-supplied limits
  (`walk_fat_chain`, `chain_islands`, `stale_chains`, `StreamCursor`). It also
  compares the two FATs and bitmaps of a TexFAT volume and lists entries the
  driver does not interpret. The strict readers delegate their decoding to it
  and keep their rejection policy.
- **FileAPI** lists valid directories and opens files for bounded random-access
  reads: `Volume::root_directory`, `read_directory`, `read_directory_path`,
  `lookup` and `open_file`, giving `directory::DirectoryEntry` and
  `file::File` (`len`, `valid_data_length`, `read_at`, which returns zeros past
  the ValidDataLength). It lists only valid entry sets and skips deleted ones.
  The recovery counterpart, which does not need a strict mount, is
  [`salvage`](docs/convention.md): candidates, extent walks, parent claims and
  plans, built on the primitives alone.

The shared layers, on a volume that may be damaged:

```rust
use fs_core::layers::{FileAPI, OpenVolume, PrimitiveAPI, VolumeAPI};
use fs_core::{BlockRead, FileDevice};
use fs_exfat::layers::ExfatVolume;
use std::sync::Arc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source: Arc<dyn BlockRead> = Arc::new(FileDevice::open("disk.img")?);
    let volume = ExfatVolume::open_for_salvage(source)?;
    // VolumeAPI: what the volume says about itself.
    println!("{} bytes, {:?}", volume.size_bytes(), volume.health()?);
    // PrimitiveAPI: where the format's structures are.
    for structure in volume.structures()? {
        println!("{} {:?}", structure.name, structure.location);
    }
    // FileAPI: only when the strict reader accepts the volume.
    if volume.support()?.files {
        for entry in volume.read_dir(&volume.root()?)? {
            println!("{} ({} bytes)", entry.name, entry.size);
        }
    }
    Ok(())
}
```

The exFAT modules directly:

```rust
use fs_core::FileDevice;
use fs_exfat::boot::BootRegions;
use fs_exfat::device::Reader;
use fs_exfat::interface::open_path;
use fs_exfat::primitives::{find_sets, Limits};
use std::path::Path;

fn main() -> fs_exfat::Result<()> {
    let path = Path::new("disk.img");
    // VolumeAPI and FileAPI, strict.
    let volume = open_path(path, 0)?;
    for entry in volume.root_directory()? {
        println!("{} {}", entry.name(), entry.stream().data_length());
        if !entry.is_directory() {
            let file = volume.open_file(&entry)?;
            let mut head = vec![0u8; 16.min(file.len() as usize)];
            file.read_at(0, &mut head)?;
        }
    }
    // The raw part of VolumeAPI: bounded reads and both boot regions, even when the main one is damaged.
    let reader = Reader::new(FileDevice::open(path)?);
    let regions = BootRegions::read(&reader)?;
    let _boot = regions.strict()?;
    // PrimitiveAPI: entry sets found in bytes the caller read, damaged or not.
    let mut sector = vec![0u8; 4096];
    reader.read_at(0, &mut sector)?;
    let _sets = find_sets(&sector, sector.len(), Limits { cluster_count: 1000, cluster_size: 4096 });
    Ok(())
}
```

**Source-write policy.** The strict reader, the primitives and the salvage
adapter take `BlockRead` and nothing else, and hold their source behind
`fs_core::ReadOnlyDevice`, which has no way to write it. Writing is a different module,
`write::WriteVolume` (and the formatter `mkfs`), over a writable `BlockDevice`;
`scripts/check-read-only.sh` keeps writable device types out of every other
module. A caller recovering from a damaged disk uses the three layers above and
cannot reach the writer.

**Gaps.** There is no `RawVolume` as in `rust-fs-fat`: `Volume::open` refuses a
volume whose main boot region is invalid, so a damaged volume is read through
`device::Reader`, `boot::BootRegions` and the primitives, or through `salvage`.

## Architecture

The library is `fs_exfat`. Strict entry points accept `fs_core::BlockRead` only;
devices are held behind `ReadOnlyDevice`, never a writable device trait or a
runtime writable flag. Reads passed to a device are aligned to 512 bytes. When a
device refuses a read as `InvalidInput`, the alignment doubles, so raw devices
with 512-byte and 4096-byte sectors are both read.

Writing is a separate API, `fs_exfat::write`, over rust-fs-core's `BlockDevice`.
The salvage adapter and the strict reader cannot reach it: they take
`BlockRead`, and `scripts/check-read-only.sh` keeps every writable device type
out of every module but the writer and the C ABI. `WriteVolume::mount` checks
the volume with the strict reader, refuses one already marked dirty or
reporting media failures, and sets VolumeDirty in the Main Boot Sector before
it writes anything else; `unmount` clears it last. The Backup Boot region is
left alone, as Section 3.2 of the specification asks and the macOS driver does.
PercentInUse is kept current, and the boot checksum is recomputed when either
field changes. Metadata writes are held in a sector cache and written at
barriers, so each operation updates the Allocation Bitmap and FAT before the
directory entry that refers to new clusters, and the directory entry before
the clusters it released. `WriteVolume::reader` is the strict reader over the
mount, seeing the writes made so far. Allocation keeps a stream contiguous
(NoFatChain) when it can, converts it to a FAT chain when it cannot grow in
place, never takes a cluster the FAT marks bad, and writes both FATs and both
Allocation Bitmaps of a two-FAT volume.

`create`, `mkdir`, `pwrite` and `write_file` make files and directories and
write their data. New names are checked as Section 7.7.3 requires and compared
with existing ones through the volume's Up-case Table; each entry set carries
its SetChecksum and a NameHash over the up-cased name. A directory that runs
out of entries grows by a zeroed cluster, and its parent records the new
length. Writes allocate as a file grows, keep it contiguous (NoFatChain) while
they can, and zero any gap between the old ValidDataLength and the write, so
DataLength and ValidDataLength stay equal. New entries take the current time
in UTC unless `create_with` and `mkdir_with` give times, with hundredths and
UTC offsets, and ReadOnly, Hidden, System or Archive. On the macOS reference
volumes, a tree written beside macOS's own files (large, fragmented and
non-ASCII-named files, directories grown past a cluster, gaps and given times)
passes `fsck_exfat -n`, and the read-only macOS driver lists the same names,
sizes, times and SHA-256s.

`truncate` shrinks a file, recording the new length before it frees the
clusters past it, or grows it with bytes that read as zeros: ValidDataLength
stays where it was and the rest of its cluster is zeroed on the device, since
some readers return what a cluster holds past it. A shrunk FAT chain whose
remaining clusters are consecutive is recorded as NoFatChain. `unlink` and
`rmdir` clear InUse on every entry of the set before they free its clusters;
`rmdir` refuses a directory holding any entry in use, and `unlink` a
directory. On the macOS reference volumes, files macOS made and files this
crate made are truncated both ways and removed, named through the volume's
case mapping, and the result passes `fsck_exfat -n` and reads back through the
read-only macOS driver as this crate records it.

`rename` moves an entry within or across directories by writing the set under
its new name, then removing the old one after a barrier, so a move that stops
partway leaves two names for one stream rather than none. It replaces a file
with a file and an empty directory with a directory as POSIX rename(2) does,
refuses to move a directory below itself, and rewrites a change of case in
place. `set_times` sets Create, LastModified and LastAccessed with their
hundredths and UTC offsets, `set_attributes` sets ReadOnly, Hidden, System and
Archive, and `set_label` writes the Volume Label entry, an empty label being
one with no characters as the macOS formatter writes. On the macOS reference
volumes, renames and moves between macOS's directories and this crate's,
replacements, times, attributes on files and a directory, and a non-ASCII label
pass `fsck_exfat -n`; the read-only macOS driver shows the same names, sizes,
SHA-256s, times and flags (ReadOnly as UF_IMMUTABLE, Hidden as UF_HIDDEN, a
file's clear Archive bit as SF_ARCHIVED), and `fsck_exfat` names the label.

The formatter, `fs_exfat::mkfs`, also takes a `BlockDevice`. It lays down a
new volume from nothing, so it writes the device directly rather than through
the writer, and `scripts/check-read-only.sh` admits its three files alongside
the writer's.
See [features](docs/features.md) and [provenance](PROVENANCE.md).
Directory entry types, primary/stream/name fields, UTF-16 names, entry-set
checksums and name hashes are decoded by `fs_exfat::primitives`. Its
`RawEntrySet` retains damaged values and validity flags; strict directory
validation and recovery's `parse_set`/`find_sets` apply their distinct policies
to the same decoded fields.
`fs_exfat::primitives` exposes raw bitmap, upcase-table and root-system-entry
decoders with independent validity observations. Strict metadata APIs delegate
decoding to these primitives and retain rejection policy and diagnostics.
Strict FAT lookups, chain traversal and cluster read mapping delegate to
`fs_exfat::primitives`. Its lazy chain reports retain raw FAT words and damage
flags without requiring a full FAT snapshot. Volume and file APIs retain
allocation, system-stream overlap, read-budget and ValidDataLength policy.
The allocation audit also uses primitive FAT windows, constant-memory stream
walks, entry framing and bitmap operations. Audit verdicts, ownership rejection,
directory workspace budgeting and the complete-report requirement stay in
`check.rs` and its `check_audit.rs` implementation.
`fs_exfat::salvage` defines the format-neutral salvage adapter trait of the
[driver convention](docs/convention.md) and implements it for exFAT on the
primitives alone. It needs no strict mount, takes sources only as `BlockRead`,
and returns candidates, extent walks, parent claims and damage as serializable
evidence rather than trusted files. A file entry set that runs past its
cluster into a distant one, as in a directory that grew after other data was
written, is read across the clusters the FAT links. Plans materialize into a
caller's `io::Write`, never into the source. A plan names source extents, zeros,
literal bytes and cluster runs, which map through the adapter's `cluster_layout`,
and may declare a final length, a valid length past which output is zeros, and
the file's name and times. `plan_reader` executes a plan as a positioned reader,
so any offset of the output can be read on demand. `Plan::digest` is a stable
SHA-256 of a plan's documented canonical encoding, so a caller knows when a file
must be materialized again. On the macOS reference images, every verb agrees
with the read-only macOS driver's listing, hierarchy and file contents. As an
exFAT extension outside the common trait, `ExfatSalvage::stale_chains` lists
free clusters whose FAT entries are non-zero, which the specification allows,
with the chains they still link. `ExfatSalvage::uninterpreted_entries`, another
such extension, lists the
directory entries the driver does not interpret, Vendor Extension and Vendor
Allocation entries and unknown primary and secondary types, which the
specification lets a reader skip, with each one's offset, type, InUse bit and
whether it lies in a valid entry set. `ExfatSalvage::upcase_table` reads the
volume's Up-case Table, compressed or not, so salvage compares names by the
volume's own case mappings. On a two-FAT (TexFAT) volume,
`ExfatSalvage::fat_copies` lists every cluster the two FATs or the two
Allocation Bitmaps record differently, with its byte offset in each copy, and
`ExfatSalvage::with_fat` walks claims through the inactive pair, which the
specification calls stale rather than invalid.
`ExfatSalvage::cross_links` lists each cluster that two or more FAT entries name,
or that two or more of the caller's candidates claim, with the FAT entries and
their chains' heads, and the candidate records, that reach it.

`fs_exfat::layers` puts the driver on rust-fs-core's three shared API layers.
`ExfatVolume` implements `VolumeAPI` and `OpenVolume` (bytes, geometry, both
boot regions with their checksums, and a quick health verdict from the boot
regions, VolumeDirty and the strict reader), `PrimitiveAPI` (the boot regions,
FATs, allocation bitmaps, Up-case Table and root directory as located
structures, and the salvage verbs bound to the volume's own source through
`ExfatSalvage`) and `FileAPI` (the strict reader's namespace, with names
compared through the volume's Up-case Table). `OpenVolume::open` refuses what
the strict reader refuses; `open_for_salvage` needs only a usable geometry
from either boot region, and offers files only when the strict reader accepts
the volume. rust-fs-core's conformance helpers pass on volumes this crate
formats at 512 and 4096 bytes per sector and on every kernel-made fixture,
where the shared layers also list the same paths, sizes, times and SHA-256s
as the Linux kernel.
Pointer conversion is confined to the C ABI module; the decoders and command-line
implementation deny unsafe Rust. The header and ownership rules are documented
in [the C ABI guide](docs/C-ABI.md).

File reads and chain walks are bounded by the volume's cluster count, not a fixed
million-cluster cap. Contiguous streams retain only their cluster range; opening
them still validates every allocation bit and rejects system-cluster overlap.
FAT-linked streams retain a four-byte index per cluster and use constant-space
cycle detection. `ReadLimits::max_metadata_bytes` bounds each metadata buffer and
each chain index independently, including reserved vector capacity; its default
64 MiB permits up to 16,777,216 FAT-linked clusters, further bounded by the volume
and any explicit `max_chain_clusters`. The default cluster cap is the volume's
cluster count (`usize::MAX` before opening). Memory or cluster limits and
allocation failures return explicit errors, never truncated files or chains.
These are per-allocation limits, not a total process-memory ceiling. Simultaneously
open files retain separate indexes; the allocation audit has its own total budget.
Both stream layouts above 1,048,576 clusters are checked with macOS `fsck_exfat -n`
and complete streamed SHA-256 comparisons against its read-only filesystem driver.

## Command-line tools

The optional `cli` feature builds the family multi-call binary. These commands
use it without relying on tool names installed elsewhere on PATH:

```sh
cargo build --locked --release --features cli
target/release/rust-fs-exfat fs image.dmg ls /
target/release/rust-fs-exfat fs image.dmg stat /file.txt
target/release/rust-fs-exfat fs image.dmg cat /file.txt
target/release/rust-fs-exfat fs image.dmg export /file.txt output.txt --verify
target/release/rust-fs-exfat fs image.dmg mkdir -p /backup/2026
target/release/rust-fs-exfat fs image.dmg write /backup/2026/notes.txt < notes.txt
target/release/rust-fs-exfat fs image.dmg truncate --size 0 /backup/2026/notes.txt
target/release/rust-fs-exfat fs image.dmg rm /backup/2026/notes.txt
target/release/rust-fs-exfat fs image.dmg rmdir /backup/2026
target/release/rust-fs-exfat fs image.dmg mv /notes.txt /backup/notes.txt
target/release/rust-fs-exfat fs image.dmg touch --modified 1700000000120 /backup/notes.txt
target/release/rust-fs-exfat fs image.dmg attributes --set hidden /backup/notes.txt
target/release/rust-fs-exfat fs image.dmg label BACKUP
target/release/rust-fs-exfat fsck image.dmg -n
target/release/rust-fs-exfat mkfs --size 64M --label BACKUP new.img
```

The corresponding dotted names are `fs.exfat`, `fsck.exfat` and `mkfs.exfat`; packaging may
link those names to the same binary. Metadata is JSON by default, with `--text`
for people; `cat` writes raw bytes. `--offset BYTES` selects a filesystem within
an image and must be 512-byte aligned. Export uses `fs_core::cli::transfer`:
it stages locally, refuses source aliases and existing destinations by default,
and verifies staged length and SHA-256 before publication when `--verify` is set.
Only the destination is written; the source always stays read-only. `mkdir`,
`write`, `truncate`, `rm`, `rmdir`, `mv`, `touch`, `attributes` and `label`
are the only verbs that open the image for writing: the volume is
marked dirty while they run and clean when they finish, and one already marked
dirty is refused.

Plain `write` creates a missing file or empties the existing file and writes to it
in place. A crash or power loss can leave the file empty or partly written.
`write --atomic` requires replacement in one step. exFAT has no journal, so the
command refuses with exit status 3 before opening the image or reading stdin.

`write --at` changes the file in place. A crash or power loss part-way through can leave that range half written: part old bytes, part new. `--atomic` does not apply to it.

`fsck.exfat` is check-only, with no repair mode. It checks boot copies, metadata,
entry sets, chain allocation, cross-links and unreferenced allocated clusters.
Dirty/media-failure flags are reported without clearing them. Vendor and unknown
directory entries the audit does not interpret are counted by kind in
`uninterpreted_entries`; they never change the verdict. The audit supports
every valid exFAT cluster count, without a fixed cluster or entry cap. Allocation
and ownership bitmaps use 1/4 byte per cluster together; FAT and directories are
streamed in 64 KiB chunks. The total audit memory ceiling is 1,537 MiB, including
budgeted directory workspace. Insufficient memory, exhausted workspace or an
incomplete read fails explicitly, never with a partial clean bill. See the
[audit memory contract](docs/fsck-memory.md) for exact bounds and library APIs.
Exit statuses are 0 clean, 4 uncorrected
inconsistencies, 8 I/O or unsupported audit limits, and 16 usage errors.

`mkfs.exfat` writes only to its target, replacing any volume there. It
formats an existing image file or device, or creates an image file of `--size`
bytes first, and reports the layout as the strict reader reads it back;
`--dry-run` reports the layout and writes nothing. Sectors are 512 bytes unless
`--sector-size` says otherwise. The cluster size follows the volume size: 4 KiB
below 256 MiB, 32 KiB below 32 GiB and 128 KiB from there, the defaults
Microsoft documents for Windows, then doubled while the volume would hold more
than the 2^24 - 2 clusters the specification recommends. The FAT and the cluster
heap start on a multiple of the cluster size unless `--alignment` gives another.
`--fats 2` makes a TexFAT volume, `--label`, `--serial`, `--guid` and
`--partition-offset` fill those fields, and OEM parameters of an exFAT volume
already on the target are kept, as the specification requires.

## Building and testing

Rust 1.95.0 is pinned. Install `chore` 0.19.0, then let it check out the
siblings and the host tools:

```sh
export FLTH_ENGINE=qemu
chore siblings   # ../rust-fs-core and ../fs-linux-test-harness at their pinned refs
chore tools      # ripgrep, python3 with PyYAML, and the VM (QEMU and KVM or HVF)
chore fixtures   # the kernel-made test-disks/*.img, built in the harness VM
chore build
chore lint
chore test
chore package
chore staticlib
chore artifact
chore fuzz -- 30
```

The library's rust-fs-core dependency comes from crates.io; the checkout beside
this one provides the shared development scripts. exfatprogs is never installed
on the host: it, the Linux kernel's exfat driver and relan/exfat run in the
[fs-linux-test-harness](https://github.com/antimatter-studios/fs-linux-test-harness)
guest, a Debian 12 VM that `scripts/vm-setup.sh` provisions.

### Tiers and oracles

| Tier | Needs | What it checks |
|---|---|---|
| `chore test:unit` | nothing | the library, synthetic images, the C ABI and CLI, and `tests/test_contract.rs`, which fails the suite if a test runs a Linux tool on the host |
| `chore test:images` | the fixtures | the strict reader, the allocation audit and salvage on every kernel-made image, against the kernel's own listing captured when it was built |
| `chore test:oracle` | the VM | exfatprogs in the guest: `fsck.exfat -n` accepts every undamaged fixture and this crate's newly formatted volumes and refuses structural damage; `dump.exfat` agrees with this crate field for field |
| `chore test:kernel` | the VM | the Linux kernel loop-mounts every fixture read-only, and its walk agrees with the strict reader on every path, size, attribute, time and SHA-256; salvage rebuilds every file it reads; the kernel writes files and a directory to this crate's newly formatted volumes, then exfatprogs and this crate check them and the strict reader returns every byte |
| `chore test:third` | the VM | pinned relan/exfat reads every fixture and this crate's writes; this crate reads relan's writes, comparing complete trees, hashes and supported metadata at both sector sizes |
| `chore test:oracle-macos` | a Mac | macOS `newfs_exfat`, `fsck_exfat -n` and the read-only macOS driver on newly created images |
| `chore test:vm` | the VM | every Linux tier above, compiled and run inside the guest; a developer's own run, not a CI job |
| `chore test:package`, `chore test:scripts` | nothing | the packaged crate, and the repository's own shell scripts |

`chore test` runs everything: on Linux natively (`test:native`), with each
exfatprogs, kernel and relan/exfat call made in the guest; on a Mac, `test:vm` for
the Linux tiers, then the macOS oracle and the host-only tiers. In CI, one
`vm` job on x86_64 KVM builds the fixtures, publishes the sparse artifact and
runs the Linux oracles. `test:images` also runs on aarch64 Linux and macOS
runners.

CI does not run the in-guest suite (`chore test:vm`): every test it runs
already runs in CI's own jobs, so a second in-guest run repeated them. Its
`guest-smoke` job boots the guest and checks that the guest tooling answers,
and a developer on a Mac runs the whole suite in the guest themselves.

Tests never silently skip: a missing fixture, tool or VM fails, naming the task
that provides it. Test output is retained in `tmp/logs/`, through rust-fs-core's
shared budgeted runner. `chore fuzz -- 30` runs every decoder's
[fuzz target](fuzz/README.md) for 30 seconds and needs nightly Rust and cargo-fuzz.

## Validation contract

Synthetic images test malformed inputs, not format correctness. Reference
fixtures must be generated by macOS `newfs_exfat` on newly created disk images,
checked with `fsck_exfat -n`, and compared with the macOS filesystem driver
mounted read-only, including every path and file's SHA-256. Those oracle tests
belong on a macOS CI job. Boot and metadata formatter/checker tests and read-only
mounted label/GUID, complete directory-listing and every-file SHA-256/timestamp
comparisons are implemented. Windows formatting is
additional evidence if a suitable harness is available. The oracle also checks
[spec-built Windows-layout fixtures](docs/windows-oracle.md), not images produced
by Windows, at both sector sizes against the read-only macOS driver and checker.
Volumes the formatter creates, from 1 MiB to 40 GiB at both platform sector sizes,
must pass `fsck_exfat -n`, mount under the macOS driver, take its writes and pass
again; at `newfs_exfat`'s 64 KiB alignment a 64 MiB volume must equal its bytes.
That macOS contract needs no Linux VM.

The Linux side needs the harness VM. Fixtures are formatted by exfatprogs and
written by the Linux kernel's exfat driver in the guest, at 512- and 4096-byte
sectors and 4 KiB to 32 MiB clusters, with damaged copies whose every changed byte
is recorded. `fsck.exfat -n` must accept every undamaged fixture and `dump.exfat`
must agree with this crate's boot and metadata parse. The kernel must read every
fixture as the strict reader does: every path, size, attribute, time and file
SHA-256. relan/exfat, built in the guest at a pinned commit, must read them the
same way. Where relan departs from the specification, as `tests/third.rs` lists,
the kernel and this crate agree.

Fresh single-FAT images also check both write directions through relan: allocation,
creation and data writes, truncation and removal, renames, times, four attribute
flags and labels. Every path and file hash is compared after each operation family,
without attribute sampling on these writer images. relan's FUSE interface exposes
whole-second modification/access times and no birth time; its CLI tools supply all
four flags and the label. A separate exact assertion records the Linux 6.1
truncate-growth divergence (#207): the kernel returns only the ValidDataLength
prefix, while relan and this crate agree on the complete DataLength and zero-filled
extension. These checks do not independently verify TexFAT.

The formatter's Linux checks create sparse volumes from 1 MiB to 40 GiB at
512- and 4096-byte sectors, covering the 4, 32 and 128 KiB default cluster
sizes. exfatprogs checks each before use; the kernel tier attaches each image
with its actual logical sector size, mounts it read-write, creates files and
a directory, and unmounts it. exfatprogs must still find it clean, the strict
reader must return the kernel-written bytes, and this crate's check must stay
healthy. As with macOS, the Linux kernel can leave PercentInUse stale after
writes; only that advisory warning is allowed after unmounting (#175), not an
unhealthy audit. These tests use only `tests/guest_support` to reach the guest.

Only Microsoft's public specification and black-box reference tools are format
sources. Never use the source code of Linux exFAT, exfatprogs or relan/exfat: they
run as oracles in the guest, never linked or read.
