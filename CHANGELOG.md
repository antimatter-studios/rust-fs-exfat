# Changelog

No releases yet. Pending changes live in changelog.d/.

## [0.4.1] — 2026-12-21

### Changed

- **The C ABI is behind an `ffi` feature, off by default** (#641). `capi`
  and rust-fs-core's `ffi` module beneath it compile only with
  `features = ["ffi"]`, so a Rust crate depending on this one no longer
  links a second copy of core's `fs_core_*` symbols. A consumer of the C
  ABI (the static library and `include/fs_exfat.h`) must now ask for
  `ffi`; `chore staticlib` does. The crate adopts rust-fs-core 0.7.1, and
  the OS calls `write_claim` needs live in `src/system.rs`, outside the C
  ABI.

## [0.4.0] — 2026-12-16

### Added

- A read-only device boundary accepting only BlockRead and aligning device reads to 512 bytes.
- Pinned development gates and Linux/macOS CI for the initial, not-yet-usable reader scaffold.

- `chore prove` runs every task the Linux CI jobs run (build, unit, lint, the image, oracle, kernel, VM and package tiers, semver, MSRV, wasm, the staged CLI, provenance, the script tests and image safety) one after another, keeps going after a failure, and ends with a verdict naming each task and its log. A script test fails when a Linux CI command has no task in `prove`.

- `fs.exfat write --atomic` requires replacement in one step. exFAT has no journal, so the option exits with status 3 and leaves the image untouched.

- `ExfatSalvage::upcase_table` reads the volume's Up-case Table, compressed or not, into an `UpcaseReport` whose `same_name` and `upcase` compare names by the volume's own mappings, or by Table 24 alone when the table is damaged.
- `primitives::RawUpcaseTable` reports whether a table uses the compressed form, the byte offset of a faulty identity run or of the first word after the mapping of FFFFh, the bytes that encode the first 128 mappings, and `usable()`; `primitives::mandatory_upcase` applies Table 24 alone.
- The spec deviation report's new `upcase-run` rule (section 7.2.5) places a compressed table's run with no count, a count of 0 or a count past FFFFh at its FFFFh.

- The `test-support` feature exposes a format-neutral driver conformance set that runs any driver's salvage adapter and strict API through the convention's five rules and reports each violation with the rule it breaks.
- The exFAT salvage adapter and strict volume API pass the conformance set.

- `CheckReport::deviations` lists every place the bytes break a rule of the exFAT specification, each with its volume byte offset, length, specification section and severity, apart from the healthy verdict, the exit status and the strict accept or reject decision, which it never changes.
- `check::spec_deviations` lists the same deviations for any volume, including one the strict check rejects, and never fails: what it cannot read or hold is named in `skipped`.
- The fsck report's new `deviations` object holds the listed deviations, per-rule counts past the listing limit, and whether every part was checked.
- `docs/spec-rules.md` lists the rules, one per row with its section and severity, what the strict reader does with each, and what macOS `fsck_exfat` does.

- `WriteVolume::create`, `mkdir`, `create_with` and `mkdir_with` make files and directories, with names checked as Section 7.7.3 requires, refused when they collide through the volume's Up-case Table, and recorded with SetChecksum and NameHash; `NewEntry` gives attributes (ReadOnly, Hidden, System, Archive) and times, which otherwise are the current time in UTC.
- `WriteVolume::pwrite` writes into a file at any offset and `write_file` creates a file or replaces its contents; files grow cluster by cluster, stay NoFatChain while contiguous, and read a gap past the old valid length as zeros. A directory that runs out of entries grows by a zeroed cluster.
- `Timestamp::from_unix_milliseconds`, `Timestamp::now` and `Timestamp::encode` build and encode exFAT timestamps with their 10 ms parts and UTC offsets.
- The C ABI gains `fs_exfat_create`, `fs_exfat_mkdir`, `fs_exfat_pwrite`, `fs_exfat_write_file` and `fs_exfat_last_errno`.
- `fs.exfat IMAGE mkdir [-p] PATH` and `fs.exfat IMAGE write [--at BYTES] PATH` (bytes from stdin) write to an image.

- The optional, default-off `test-support` feature exposes in-memory exFAT boot, FAT, bitmap, upcase, live/deleted entry-set and data-placement encoders plus four complete synthetic volume scenarios through `fs_exfat::fixtures`.
- Fixture byte compatibility is pinned to 18 independently captured lengths and SHA-256 digests; healthy encoder forms are checked against macOS formatter/checker images at both sector sizes.

- `ExfatSalvage::stale_chains` lists free clusters whose FAT entries are non-zero, as exFAT allows, grouped into the chains they link, with each chain's end classified as the end marker, a break at a free, bad or out-of-heap target, or a join with an allocated cluster or an earlier chain.
- `primitives::stale_chains` groups and classifies those entries over caller-supplied bitmap and FAT records, without a full FAT or bitmap slice.

- `ExfatSalvage::cross_links` lists every cluster that two or more FAT entries name, or that two or more of the caller's candidates claim, with the cluster's byte offset and its claimants: each FAT entry that names it with the head of that entry's chain, and the record offset of each candidate whose claim includes it. `CrossLink`, `FatLink` and `CrossLinkReport` carry the results; before this, salvage gave cross-links only as a count in `AllocationStats::cross_links`.

- Strict boot-region validation, independent main and backup reports, and byte-level difference reporting.
- macOS formatter/checker oracles on fresh images with 512-byte and 4096-byte sectors.

- Validated directory entry sets, UTF-16 names, volume-upcase NameHash checks and case-insensitive duplicate detection.
- FAT-linked and contiguous directory iteration across cluster boundaries, compared with read-only macOS listings.

- Read-only contiguous and fragmented file reads with ValidDataLength zero filling, allocation checks and system-stream overlap rejection.
- Validated Gregorian timestamps, ten-millisecond increments and signed UTC offsets with explicit unknown-offset handling.
- Complete read-only macOS file SHA-256, length and timestamp comparisons on newly created images.

- A read-only C ABI with file and callback mounts, stat, directory iteration and positioned file reads.
- The optional fs.exfat CLI with ls, stat, cat and verified atomic export through rust-fs-core.
- A check-only fsck.exfat allocation audit with no repair mode.

- FAT-linked volume metadata, authoritative allocation bitmaps, validated upcase tables, labels and optional Volume GUIDs.
- Active-FAT selection, bounded cycle-checked chains and read-only macOS metadata comparisons.

- Case-insensitive path lookup using only the volume upcase table, with distinct missing-path and non-directory errors.
- Root-relative navigation, parent components, trailing-separator checks, bounded component work and ancestor-cycle rejection.
- Read-only macOS path-lookup comparisons including non-ASCII casing and failure behavior.

- `mkfs::format` lays down a new, empty exFAT volume on a `fs_core::BlockDevice`: both boot regions with their extended boot sectors, OEM parameters and checksum, the FAT (two for TexFAT), the Allocation Bitmap, the recommended compressed Up-case Table of section 7.2.5.1 and a root directory with an optional Volume Label and Volume GUID; `mkfs::plan` returns the same layout without a device.
- The cluster size defaults by volume size (4 KiB below 256 MiB, 32 KiB below 32 GiB, then 128 KiB, raised beyond 2^24 - 2 clusters), the FAT and cluster heap start on the cluster size, and sector size, cluster size, alignment, FAT count, label, serial number, GUID, partition offset and size can each be overridden through `mkfs::FormatOptions`.
- A later format keeps the OEM Parameters of a valid exFAT boot region already on the device, as section 3.3 requires, and writes the main boot sector last, after a flush.
- `mkfs.exfat` (`rust-fs-exfat mkfs`) formats an image file or device, creating an image file of `--size` bytes first, and reports the layout the strict reader reads back; `--dry-run` writes nothing.
- The C ABI's `fs_exfat_mkfs` and `fs_exfat_mkfs_with_callbacks` format a path or a read/write/flush callback device with `fs_exfat_format_options`.
- `mkfs::FormatError` says why a format did not happen: `Refused` names a layout the specification or the device does not allow, and nothing is written; `Device` carries a failed read, write or flush.

- `Plan::digest` gives a materialization plan a stable identity: the SHA-256 of `Plan::canonical_bytes`, a documented, versioned encoding of every step, length and metadata field, the same on every platform and release, so a consumer knows when a file must be materialized again.

- Materialization plans can name cluster runs (`PlanStep::Clusters`), which map onto the source through the adapter's new `cluster_layout`, and the exFAT adapter maps them onto the Cluster Heap.
- Plans can declare a final length, which may cut off part of the last step, and a valid length, past which the output reads as zeros without the source being read.
- Plans carry the rebuilt file's name and times as `PlanMetadata`.
- `SalvageError::Plan` names a plan whose clusters lie outside the layout or whose declared lengths disagree with its steps, before anything is read or written.

- `SalvageAdapter::plan_reader` executes a materialization plan as a `PlanReader`, whose `read_at` reads any output offset on demand, reading only the source bytes the request covers, and returns a `PlanRead` with the provenance and unreadable spans of the bytes read; `source_of` names the source byte behind any output byte without reading.

- `SalvageAdapter::check_plan` checks a materialization plan against a source size without reading: it refuses extents past the source, cluster runs outside the cluster layout and declared lengths that disagree with the steps, and returns a `PlanCheck` with the output and valid lengths and every pair of steps that read the same source bytes, as findings.

- Permissive FAT, cluster-chain, allocation-class, predecessor, island and allocation-statistics primitives over borrowed geometry and slices, with boot-copy checks and macOS oracle coverage.

- The primitive layer exposes permissive boot-sector parsing and accessors, boot and entry-set checksums, timestamp and UTC-offset decoding, allocation-bitmap lookup, raw little-endian helpers, and the complete entry-set metadata and camelCase serialization contract.
- macOS formatter, checker and read-only driver differentials cover healthy primitive parsing at 512- and 4096-byte sector sizes without changing the strict reader's validation rules.

- `WriteVolume::rename` renames and moves files and directories within and across directories, replacing a file with a file or an empty directory with a directory as POSIX rename(2) does, refusing to move a directory below itself, and rewriting a change of case in place.
- `WriteVolume::set_times` (with `SetTimes`) sets Create, LastModified and LastAccessed with their hundredths and UTC offsets, `set_attributes` sets ReadOnly, Hidden, System and Archive, and `set_label` sets or clears the volume label.
- The C ABI gains `fs_exfat_rename`, `fs_exfat_utimens`, `fs_exfat_set_attributes` and `fs_exfat_set_volume_label`.
- `fs.exfat IMAGE mv FROM TO`, `touch [--created|--modified|--accessed UNIX_MS] [--utc-offset MINUTES] PATH`, `attributes --set LIST PATH` and `label LABEL` change an image.

- A format-neutral salvage adapter trait finds candidates, walks extents, rebuilds trees, reports damage, reads by extent and materializes plans, taking sources only as `BlockRead` and reporting missing capabilities as `Unsupported` with the feature named.
- The exFAT salvage adapter implements it on the permissive primitives, keeping deleted and damaged records, broken chains, orphans and conflicting parents as evidence.
- Permissive root-directory entries report their byte offsets.

- The primitive layer finds file entry sets in raw bytes, live and deleted, validating deleted sets with InUse restored before the checksum.

- Permissive fixed-sector structure loading and saved-copy inspection expose raw boot regions, FAT, root directory, bitmap geometry and damage diagnostics without strict-reader rejection.
- Checked raw FAT and bitmap accessors return absent-word and clear-bit results for incomplete snapshots without imposing volume geometry.
- Optional test-support fixtures name allocation-bitmap entries and boot-sector filesystem-name, VolumeFlags and boot-signature mutations without resealing checksums.

- `ExfatSalvage::fat_copies` compares a TexFAT volume's First and Second FAT entry by entry and its First and Second Allocation Bitmap bit by bit, passing each heap cluster they record differently, with its value and byte offset in each copy, to a sink, and returns a `CopyReport` naming the active pair and how many clusters were compared.
- `ExfatSalvage::with_fat` gives the adapter over either FAT and its Allocation Bitmap, so extent walks, tree rebuilds and stale-chain listings can be taken from the inactive pair as evidence; `ExfatSalvage::fat` says which pair an adapter uses.
- `primitives::FatLayout` locates the First and Second FAT and names the active `FatCopy`; `primitives::fat_differences` and `primitives::bitmap_differences` compare two copies' heap clusters without judging either.

- `fs_exfat::layers::ExfatVolume` implements rust-fs-core's shared `VolumeAPI`, `OpenVolume`, `PrimitiveAPI` and `FileAPI` layers: a volume opens strictly for files or with only a usable boot geometry for salvage, reports its geometry, both boot regions and a quick health verdict, lists its on-disk structures, binds the salvage verbs to its source, and browses and reads files with names compared through the volume's Up-case Table.

- `WriteVolume::truncate` shrinks a file, freeing the clusters past its new end after the entry set records it, or grows it with bytes that read as zeros; a shrunk FAT chain whose clusters are consecutive becomes NoFatChain.
- `WriteVolume::unlink` removes a file and `rmdir` an empty directory, clearing InUse on every entry of the set before freeing its clusters; `Error::NotEmpty` reports a directory that still holds an entry.
- The C ABI gains `fs_exfat_truncate`, `fs_exfat_unlink` and `fs_exfat_rmdir`, with ENOTEMPTY from `fs_exfat_last_errno`.
- `fs.exfat IMAGE truncate --size BYTES PATH`, `rm PATH` and `rmdir PATH` change an image.

- `ExfatSalvage::uninterpreted_entries` lists every directory entry the driver does not interpret, Vendor Extension and Vendor Allocation entries and unknown primary and secondary types, in the root and every directory candidate, with each entry's location, raw type, InUse bit and whether it lies in a valid entry set.
- `primitives::uninterpreted_entries` walks directory bytes for those entries, and `UninterpretedKind` classifies an EntryType by the specification's type ranges.
- `CheckReport::uninterpreted` and the fsck report's `uninterpreted_entries` object count them by kind without changing the verdict or exit status.

- `fs.exfat` and `fsck.exfat` ship for Windows as well: a
  `windows-x86_64.zip` and a `windows-arm64.zip` beside the tarball,
  statically linked, with every name in each zip answering `--help` and
  `--version`. CI builds and tests both zips on Windows before a release
  is tagged.

- `fs_exfat::write::WriteVolume` mounts a volume for writing over rust-fs-core's `BlockDevice`, with `open_path` and `open_device` for images, devices and offsets. Mounting checks the volume with the strict reader, refuses one marked dirty or reporting media failures, and sets VolumeDirty in the Main Boot Sector until `unmount` clears it; `flush` writes pending changes and keeps PercentInUse current.
- `WriteVolume::allocate`, `extend`, `shrink`, `free` and `clusters` allocate and free stream clusters in the Allocation Bitmap and FAT, keep a stream contiguous (NoFatChain) when they can, convert it to a FAT chain when it cannot grow in place, never take a cluster the FAT marks bad, and keep both FATs and both bitmaps of a two-FAT volume in step.
- The C ABI gains `fs_exfat_mount_rw`, `fs_exfat_mount_rw_with_callbacks` (with `fs_exfat_rw_callbacks`), `fs_exfat_flush` and `fs_exfat_umount_checked`; every read call works on a writable mount.

- Permissive boot headers and complete boot-region diagnostics expose raw fields and identity, checksum-repetition, and extended-signature validity without rejecting damaged structures.

- Permissive single-entry FAT reports, lazy chain steps, contiguous claims and cluster read mappings support strict reads without a full FAT snapshot; strict rejection, diagnostics and read budgets are unchanged.

- Permissive bitmap, upcase-table and root-system-entry primitives preserve damaged values and report validity independently of strict metadata rejection policy.

- With `test-support`, `conformance::SourceDriver`, `conformance::DamagedSource` and `conformance::run_sources` run the legacy conformance set over sources to read, such as image files and overlays of damage on them, so no image is held in memory. `conformance::run` is unchanged, and derived sources no longer copy the healthy image.

### Changed

- The crate depends on rust-fs-core 0.4.5, whose `FileDevice` flushes macOS raw character nodes with `fsync` when they refuse `F_FULLFSYNC`. `write::open_path` on a `/dev/rdiskN` node now mounts, writes and unmounts cleanly, as the macOS raw-node oracle shows.

- Linux oracle tiers use fs-linux-test-harness v0.7.0's shared guest without an opt-in directory export; ending a tier or fixture build leaves the guest running, and fixture and `test:vm` timeouts reap unfinished boots without stopping other consumers. CI jobs that boot the guest stop it with `chore vm:down` before checking that it is down.

- The README and CLI help warn that a crash or power loss can leave a `write --at` range half written.

- Words after the mapping of FFFFh are reported at the first of them, and an Up-case Table's Table 24 deviation spans the words that encode the first 128 mappings, fewer than 256 bytes in a compressed table.

- **The salvage adapter trait, its evidence and plan types, and the
  conformance set come from rust-fs-core 0.5.0.** They are `fs_core::layers`,
  shared by every rust-fs driver. The old `fs_exfat::salvage` and
  `fs_exfat::conformance` APIs keep their original shapes and are deprecated
  for one release. New callers should import from `fs_core::layers`.
  In the shared API:
  - `ExtentWalk::extents` holds `WalkExtent`s with file offsets. A cluster
    chain's walk is `ExtentWalk::contiguous`, and `walk.sources()` gives the
    plain extents.
  - A tree node's parents are `ParentClaim`s, each carrying the entry set's
    name and state.

  Plan digests are unchanged.

- Image safety checks enforce fresh attachment ownership and permit only the exact read-only metadata query on the current image device.

- `sha2` is a dependency of the library rather than only of its tests.

- `Plan` has new public fields, so a struct literal of it needs `Plan::new(steps)` or `..Plan::default()`; `PlanStep`, `Feature` and `SalvageError` have new variants. Plans without the new fields serialize as before.

- A failed source read during materialization is retried in 512-byte spans aligned on the source rather than on the plan step, so an unreadable sector is flagged as exactly that sector's bytes wherever a read starts.

- `ExfatSalvage::stale_chains` reads the Allocation Bitmap paired with the adapter's FAT, which is the active one unless `with_fat` chose the other; on an unchanged adapter it reads the same bitmap as before.

- The crate is a read/write driver. The strict reader and the salvage adapter still take `BlockRead` only and cannot write.

- `EntrySetDetail` gains `continuation`, the extents of a split set's entries past its first cluster in directory order; the candidate's location then covers only the entries in that first cluster, and the list is empty for a set in one piece.

- Strict boot parsing delegates all on-disk decoding and checksum arithmetic to primitives while preserving validation order, error messages, and accepted inputs.

- Strict directory entry-set parsing and recovery share permissive primitive decoders for entry types, file/stream/name fields, UTF-16 names and checksums; strict rejection rules and diagnostics are unchanged.

### Fixed

- **`mkfs.exfat` and `fs_exfat_mkfs` refuse a target that is in use** before anything is written: mounted under any name, attached to a loop device over the same bytes, held by the kernel (swap, LVM, RAID), or locked. A disk nothing can be found out about is refused too. The C call fails with `EBUSY`.
- On Windows, and on a Unix that is not Linux or macOS, whether a disk or a volume is in use is not checked: it is formatted as before, and the `notes` list in `mkfs.exfat`'s report says so.
- A new image file is given its size only after it is claimed.
- A new image file that cannot be claimed is removed only if its name still belongs to the file that was made; if the name was swapped for another file, that file is left alone and the error says so. Where that cannot be told (not Unix) the empty file is left, and the error says so.
- A new image is no longer made through a symbolic link that leads nowhere: `mkfs.exfat` stops with "PATH: it is a symbolic link to a file that is not there, and a new image is not made through a link: remove the link, or name the file itself", and leaves the link and the name it points to as they were. Before, it made the file the link named.
- A name that needs more directory clusters than are free is refused before the directory grows.
- `mkdir` is refused before it takes a cluster when its parent has no room for the name.
- A new file whose contents there is no room for is not created. An empty file was left, and the volume was marked dirty.
- The root directory no longer grows longer than the mount's read limit (64 MiB by default), which left a volume that would not mount again.
- A rename over an existing file keeps that file when there is no room for the new name. The file was lost.
- A rename that would need more than 255 secondary entries is refused. It wrote a set nothing could read, and the volume no longer mounted.
- A file whose stream covers the Allocation Bitmap, the Up-case Table or the root directory is refused before anything changes. Writing or removing it destroyed the volume.
- A two-FAT volume whose second Allocation Bitmap is too short is refused at mount. An allocation failed partway.
- A directory with old entries after its end marker takes no name that would overwrite the marker: the old entries came back, naming clusters they no longer own.
- Clusters a file holds but the Allocation Bitmap calls free are never allocated to another. The other file was overwritten. The first change of a mount reads every directory once to find them.
- A file or directory that shares clusters with another is not written, shortened, replaced or removed. The other's contents were overwritten or freed.
- Formatting a device with a sector smaller than its blocks is refused before the old volume is overwritten.
- The command line's `write` keeps the old file, and makes no new one, when the new bytes do not fit. It emptied the file first, and `write --at` left part of the bytes written. The target is checked and the first block is read before the volume is mounted for writing, so a failed first read leaves the old file. Only a pipe or other input that is not a regular file is copied to a temporary file, in a directory only the user can enter, and copying stops when the bytes cannot fit in the cluster heap. On Windows every input is copied. A read that fails later, or an output error, can still leave a partial file.
- `mkdir -p` makes none of its directories when one of them cannot be made.
- A write mount refuses changes when too many cluster claims overlap for its allocation scan to finish within its work limit.
- A replacement rename flushes newly reserved root directory space before removing the destination entry.

- Salvage's damage report reserved up to 288 MiB for a root directory that a damaged cluster size or FAT places past the end of the source. It now reports the same unreadable range without holding any memory for it.
- `fsck` and the spec-deviation listing held two bitmaps of one bit per cluster of the whole volume, 1 GiB at the format's maximum, however little was used. They now hold only the parts where used and free clusters mix. The audit memory budget and every result are unchanged.
- `fsck` and the spec-deviation listing read a whole cluster into memory, 32 MiB at the format's maximum cluster size. They now read it in 64 KiB pieces.
- Opening a file with a FAT chain, and listing spec deviations, held one number for each cluster of the chain. They now pack the parts of a chain that are in order. The read limits are unchanged, and the memory a chain holds never passes them.
- The spec-deviation listing held each name of a directory in an allocation of its own. It now holds the names packed together, under the unchanged name budget. Memory the machine refuses is a named skip.
- `fsck` and the spec-deviation listing reported a truncated entry set in a directory that could not be read to its end. They now name only the part that could not be read.

- A compressed Up-case Table whose last identity run covers FFFFh alone, FFFFh followed by a count of 1, was refused as having extra mappings; section 7.2.5 allows it, and macOS fsck_exfat accepts it.

- `primitives::BootSector::last_cluster_exclusive`, and the public `valid_cluster`, `decode_fat`, `root_chain`, `clusters_for`, `compute_predecessors`, `compute_stats` and `chain_islands` built on it, panicked in debug builds and gave wrong bounds in release builds for a parsed boot sector with a cluster count of `FFFFFFFEh` or more; the heap's end is now worked out in `u64`, so cluster `FFFFFFFFh` is in the heap for those counts, and an end-of-chain FAT entry is still never a link (#117).
- `BootSector::bytes_per_sector`, `cluster_size` and `heap_offset`, `primitives::cluster_offset` and `FatLayout::from_boot` overflowed for shifts whose sizes pass `u64::MAX`; each now saturates at `u64::MAX`, and `last_cluster_exclusive` saturates at `u32::MAX` (#117).

- One unreadable sector in a 64 KiB stretch of the FAT failed every FAT word in that stretch, so salvage's walks, damage report, rebuilt tree, uninterpreted entries and Up-case Table named a readable FAT word unreadable and lost the chain behind it; `primitives::FatWindow` now retries a failed chunk read per 512-byte sector and fails only the words whose own sector does not read, which the strict allocation audit and deviation checks share (#107).

- Check-only fsck audits every valid exFAT cluster count without fixed cluster or directory-entry caps, using budgeted bitmaps and streamed FAT/directory reads instead of extraction limits.
- Incomplete audits and exhausted memory budgets fail explicitly without a partial clean report; exit statuses and read-only operation are unchanged.

- The cargo-fuzz targets build again. `tests/write_support/mod.rs` names the volume wrapper through the sibling `support` module, so it compiles wherever it is included, and the write support module is declared once under `shared` (and at the library's root) instead of inside `shared::writer`, which has no `support` module of its own.

- Salvage missed any file whose entry set has more than 18 secondary entries, because `parse_set` capped SecondaryCount at 18 and the candidate scan read only 19 entries per set; section 6.3.2 allows 255 and section 7.8 lets Vendor Extension entries fill a set to that limit, and the strict reader already accepted such files, so salvage now finds them too.

- `check` counted the clusters a Vendor Allocation (EntryType E1h, section 7.9) owns as unreferenced and exited 4, while macOS fsck_exfat accepts the volume; a valid, unshared cluster allocation of a File set's benign secondary with AllocationPossible set now counts as referenced. An invalid one is left unclaimed as before and does not make `check` reject the volume.

- `check` counted an allocated cluster that the active FAT marks bad (FFFFFFF7h) and no allocation consumes as unreferenced, and exited 4; section 7.1.5.1 names a bad cluster as a reason for a set bitmap bit and macOS fsck_exfat accepts it, so such clusters are now reported as `bad_clusters` and do not make the volume unhealthy.

- The strict reader and `check` refused FileSystemRevision 1.01 to 1.99 and an Allocation Bitmap longer than ClusterCount needs, and salvage reported the longer bitmap as damage; section 3.1.12 says implementations should mount any minor revision of major revision 1, and section 7.1.5 (Table 22) makes the bits past ClusterCount Reserved, so both volumes are now accepted, as macOS fsck_exfat accepts them. Another major revision, a minor revision past 99 and a bitmap too short for the heap are still refused.

- A compressed Up-case Table identity run with a count of 0 was refused as running outside the Unicode range; section 7.2.5 does not require a count of at least one and macOS accepts it, so the primitive decoder, the strict reader, salvage and the `upcase-run` deviation rule now read it as no mappings.

- The strict reader, the allocation audit and the deviation report refused any Up-case Table longer than 128 KiB; sections 7.2.4, 7.2.5 and 7.2.5.1 set no maximum DataLength, and a compressed table with short identity runs can be longer than an uncompressed one, so such a table is now read when it maps exactly 0000h to FFFFh. The read stays bounded by the cluster chain, `max_metadata_bytes` and the audit memory budget, and an empty or odd DataLength is still refused. Salvage reads such a table too (#91).

- Salvage's damage report missed an Up-case Table whose TableChecksum matches and whose encoding is sound but which maps fewer than the 65536 characters section 7.2.5.1 requires, or whose first 128 mappings differ from Table 24 (section 7.2.5); the deviation report already flagged both, and salvage now reports them as malformed damage while still reading the table.

- When the main boot region failed its checksum, salvage took ActiveFat, VolumeDirty and MediaFailure from the backup boot sector, whose VolumeFlags section 3.1.13.1 calls stale; section 4 makes only the Main Boot Sector's VolumeFlags current and the checksum skips VolumeFlags, so salvage now reads them from the main sector whenever it is readable and valid, and reports when it has to fall back on the backup's copy.

- Salvage reported a compressed Up-case Table longer than 128 KiB as malformed and did not read it for name lookups; sections 7.2.4, 7.2.5 and 7.2.5.1 set no maximum DataLength, so such a table is now read, checked and used like any other. Salvage reads at most 256 MiB of it, its directory limit, and checks a longer table's chain only that far, without reporting its length as damage.

- Salvage's entry-set finder returned bytes whose set checksum fails as a damaged candidate even when the File entry's reserved bytes 6-7 or 25-31 (section 7.4) or the Stream Extension's reserved bytes 2, 6-7 or 16-19 (section 7.6) were not zero; `parse_set`, `find_sets` and salvage's candidate scan now reject such bytes as noise, while a set whose checksum matches is still kept as written.

- Salvage's candidate scan missed a file entry set whose entries cross from one directory cluster into the next cluster of the directory's FAT chain when that cluster is not physically adjacent, so files in a directory that grew after other data was written were dropped without a trace; the scan now follows the FAT from a set that runs past its cluster and reports a checksum-valid set found that way.

- The job memory report stops its sampler on a runner where the sampler is still
  in its `sleep`. The sampler is started under `setsid`, so its pid is also its
  process group's, and a `SIGTERM` sent to the shell alone is handled only when
  that `sleep` returns: the report sometimes left the sampler alive, and `chore
  test:scripts` failed with "the sampler N outlived the report" on a pull request
  that changed nothing in the sampler. The report now terms the process group, and
  falls back to the process on its own where `setsid` made no new group.

- Files and FAT chain walks can exceed 1,048,576 clusters under volume-derived bounds and the explicit metadata-memory budget. Contiguous files no longer allocate a cluster index; FAT indexes remain bounded and failures never return partial chains or truncated files.

- `primitives::parse_set` and `find_sets` panicked in debug builds, and in release builds wrongly refused sets, when a set's checksum failed and the `Limits` given held a cluster count of `FFFFFFFEh` or more, or a cluster count and cluster size whose product passes `u64::MAX`; the plausibility filter now works out the heap's last cluster and its size without overflow, so every `Limits` value gets a defined answer (#112).

- The macOS oracle runner retries transient busy detaches on its receipt-owned image device up to five times before failing, retaining the private receipt and image evidence when retries are exhausted (#176).

- The macOS scale oracle retries only ordinary, receipt-owned detaches and retains its image and receipt when the bounded retry window expires.
- Exhausted shell-runner detaches report process holders of only the current receipt's block and raw nodes, preserving failure and image evidence even when holder lookup fails.

- A volume with 1024, 2048 or 4096-byte sectors is read by `fs_exfat::primitives::read_structures` and `inspect_structures`, which refused it with `unsupported sector size`; the boot regions, FAT, root directory and bitmap are placed from the sector size in the boot sector, not from 512 bytes.

- Raw devices with larger logical sectors, including 4096-byte sectors, are read through aligned, read-only transfers before volume offsets are applied, without changing 512-byte image results.

- **`write_file` on a nearly full volume keeps the old contents.** It emptied the file, then found no room for the new contents, took no more writes and left the volume marked dirty. It now refuses first and the mount goes on.
- Growing a file when the only free clusters are ones the FAT marks bad is refused before anything changes.

- A write mount no longer re-reads every directory on a path, walks a file's whole cluster chain or re-reads the root directory on each call: directories and cluster chains are checked once and cached, and every write updates them, so streaming a large file in small `pwrite` calls or creating many files in one directory costs time linear in the work.

- A volume mounts for writing on a raw device whose blocks are larger than the volume's sectors, such as a 512-byte-sector volume on a device that accepts only 4096-byte transfers: the write path widens its transfers to the device's block, reading the rest of a block it only partly covers, as the strict reader already did for reads.

- Creating, removing and renaming an entry sets the containing directory's LastModified and LastAccessed, as it does for a file whose data changes; a move sets them on both directories.
