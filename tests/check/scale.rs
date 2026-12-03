#[path = "../scale_support/mod.rs"]
mod support;

use crate::interface_support::base;
use crate::memory_support::{peak_heap, refuse_allocation};
use fs_core::{BlockRead, FileDevice};
use std::alloc::Layout;
use std::os::unix::fs::FileExt;
use support::{clean, Image, MAX_CLUSTERS, OLD_CAP};

#[test]
fn a_sparse_volume_above_the_old_cluster_cap_checks_clean() {
    let image = Image::sparse(OLD_CAP + 4096, 0);
    image.high_file(0, OLD_CAP + 17);
    let report = clean(image.check());
    assert_eq!(report["files"], 1);
    assert_eq!(report["allocated_clusters"], image.allocated + 1);
}

#[test]
fn large_and_format_maximum_cluster_sizes_use_the_same_bounded_audit() {
    the_audit_holds_no_whole_cluster();
    for (clusters, cluster_size) in [(4_506_872, 128 * 1024), (OLD_CAP + 4096, 32 * 1024 * 1024)] {
        let image = Image::with_cluster_size(clusters, 0, cluster_size);
        image.high_file(0, OLD_CAP + 17);
        let report = fs_exfat::check::check_device(&image).unwrap();
        assert!(report.healthy());
        assert_eq!(report.files, 1);
        assert_eq!(report.allocated_clusters, image.allocated + 1);
        assert_eq!(report.referenced_clusters, image.allocated + 1);
    }
}

/// A cluster may be 32 MiB. The listing reads it in pieces.
fn the_audit_holds_no_whole_cluster() {
    let image = Image::with_cluster_size(64, 0, 32 * 1024 * 1024);
    image.high_file(0, 60);
    let (report, peak) = peak_heap(|| fs_exfat::check::check_device(&image).unwrap());
    assert!(report.healthy());
    assert!(report.deviations.skipped.is_empty());
    assert!(peak < 1 << 20, "the audit held {peak} bytes");
}

/// A bitmap stream of 262,144 clusters, each one link of the same chain.
fn a_long_unbroken_chain_is_not_held_one_number_per_cluster() {
    let image = Image::sparse(1 << 30, 0);
    let (report, peak) = peak_heap(|| fs_exfat::check::spec_deviations(&image));
    assert!(report.skipped.is_empty());
    assert!(peak < 1 << 20, "the listing held {peak} bytes");
}

/// The names of 200,000 files, 1.6 million characters in all.
fn the_listing_holds_names_packed_together() {
    use fs_exfat::primitives::{DeviationReport, DirectoryRules, Rule, VolumeRules};
    const FILES: u32 = 200_000;
    let upcase: Vec<u16> = (0..=u16::MAX)
        .map(|unit| match unit {
            0x61..=0x7a => unit - 32,
            _ => unit,
        })
        .collect();
    let mut set = base::file_set("f0000000", 0x20, 0, 0, false);
    let mut out = DeviationReport::default();
    let ((), peak) = peak_heap(|| {
        let mut rules = DirectoryRules::new(
            VolumeRules {
                cluster_count: 1 << 20,
                cluster_size: 512,
                number_of_fats: 1,
                revision: 0x100,
                upcase: Some(&upcase),
            },
            false,
        );
        for index in 0..=FILES {
            // The last name repeats the first in upper case.
            let name = match index {
                FILES => "F0000000".to_owned(),
                _ => format!("f{index:07x}"),
            };
            for (position, byte) in name.bytes().enumerate() {
                base::put16(&mut set, 66 + position * 2, u16::from(byte));
            }
            for (entry, bytes) in set.chunks_exact(32).enumerate() {
                let offset = u64::from(index) * 96 + entry as u64 * 32;
                rules.entry(offset, bytes.try_into().unwrap(), &mut out);
            }
        }
        assert!(!rules.finish(&mut out).names_skipped);
    });
    assert_eq!(out.count(Rule::NameDuplicate), 1);
    assert!(peak < 8 << 20, "the listing held {peak} bytes");
}

#[test]
fn virtual_scale_reads_zero_fill_only_within_the_logical_volume() {
    let image = Image::sparse(64, 0);
    let end = image.file.metadata().unwrap().len();
    image.file.write_all_at(&[1, 2, 3, 4], end - 8).unwrap();
    image.file.set_len(end - 4).unwrap();
    let mut output = [0xff; 8];
    image.read_at(end - 8, &mut output).unwrap();
    assert_eq!(output, [1, 2, 3, 4, 0, 0, 0, 0]);
    image.read_at(end - 4, &mut output[..4]).unwrap();
    assert_eq!(&output[..4], &[0; 4]);
    assert!(image.read_at(end - 4, &mut output).is_err());
    assert!(image.read_at(u64::MAX, &mut output).is_err());
    image.read_at(end, &mut []).unwrap();
    assert!(image.read_at(end + 1, &mut []).is_err());
    assert_eq!(image.size_bytes(), end);
}

#[test]
fn cross_links_above_the_old_cluster_cap_are_not_hidden_by_limits() {
    let image = Image::sparse(OLD_CAP + 4096, 0);
    image.high_file(0, OLD_CAP + 17);
    image.high_file(1, OLD_CAP + 17);
    let output = image.check();
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cross-linked"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("\"healthy\":true"));
}

#[test]
fn unreferenced_allocations_above_the_old_cluster_cap_are_counted() {
    let image = Image::sparse(OLD_CAP + 4096, 0);
    image.allocate(OLD_CAP + 29);
    let output = image.check();
    assert_eq!(output.status.code(), Some(4));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["unreferenced_clusters"], 1);
    assert_eq!(report["healthy"], false);
}

#[test]
fn more_than_a_million_entries_and_a_large_root_are_fully_audited() {
    the_listing_holds_names_packed_together();
    let image = Image::sparse(OLD_CAP + 4096, OLD_CAP + 1);
    let report = clean(image.check());
    assert_eq!(report["files"], u64::from(OLD_CAP) + 1);
    assert_eq!(report["directories"], 1);
    assert_eq!(report["unreferenced_clusters"], 0);
    image.high_file(u64::from(OLD_CAP) - 1, OLD_CAP + 17);
    image.high_file(u64::from(OLD_CAP), OLD_CAP + 17);
    let output = image.check();
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cross-linked"));
}

#[test]
fn the_format_maximum_and_512_mib_bitmap_fit_the_default_audit_budget() {
    the_audit_holds_memory_for_used_clusters_not_for_every_cluster();
    a_long_unbroken_chain_is_not_held_one_number_per_cluster();
    a_refused_page_is_an_error_and_never_an_abort();
    let image = Image::sparse(MAX_CLUSTERS, 0);
    let report = clean(image.check());
    assert_eq!(report["allocated_clusters"], image.allocated);
    assert_eq!(report["referenced_clusters"], image.allocated);
}

/// Two bitmaps of 16 MiB each describe this volume, and almost all of it is
/// free: the audit and the deviation scan hold a small part of either.
fn the_audit_holds_memory_for_used_clusters_not_for_every_cluster() {
    let image = Image::sparse(1 << 27, 0);
    image.high_file(0, (1 << 27) - 1);
    let (report, peak) = peak_heap(|| fs_exfat::check::check_device(&image).unwrap());
    assert!(report.healthy());
    assert_eq!(report.allocated_clusters, image.allocated + 1);
    assert!(peak < 4 << 20, "the audit held {peak} bytes");
}

/// Refuses each page-sized allocation in turn. The audit fails with an error
/// and the deviation scan skips what it cannot hold; neither aborts.
fn a_refused_page_is_an_error_and_never_an_abort() {
    let image = Image::sparse(OLD_CAP + 4096, 0);
    image.high_file(0, OLD_CAP + 17);
    // Allocated and owned by nothing, in a page no file uses.
    image.allocate(OLD_CAP / 2 + 29);
    let (mut failed, mut skipped) = (0, 0);
    for nth in 0.. {
        let (result, refused) =
            refuse_allocation(Layout::array::<u8>(64 * 1024).unwrap(), nth, || {
                fs_exfat::check::check_device(&image)
            });
        match result {
            Err(error) => {
                assert!(error.to_string().contains("allocation failed"), "{error}");
                failed += 1;
            }
            Ok(report) if refused => {
                assert_eq!(report.unreferenced_clusters, 1);
                assert!(!report.deviations.skipped.is_empty());
                skipped += 1;
            }
            Ok(_) => break,
        }
    }
    assert!(
        failed >= 3 && skipped >= 2,
        "{failed} failed, {skipped} skipped"
    );
}

#[test]
fn fat_linked_and_contiguous_files_can_exceed_the_extraction_chain_limit() {
    for contiguous in [false, true] {
        let image = Image::sparse(OLD_CAP + 4096, 0);
        image.long_file(OLD_CAP + 1, contiguous);
        let report = clean(image.check());
        assert_eq!(report["files"], 1);
        assert_eq!(
            report["referenced_clusters"],
            image.allocated + u64::from(OLD_CAP) + 1
        );
        if !contiguous {
            let last = image.allocated + 2 + u64::from(OLD_CAP);
            image
                .file
                .write_all_at(&[0; 4], 24 * 512 + last * 4)
                .unwrap();
            let output = image.check();
            assert_eq!(output.status.code(), Some(4));
            assert!(String::from_utf8_lossy(&output.stderr).contains("free or bad cluster"));
        }
    }
}

#[test]
fn duplicate_names_across_streamed_entry_sets_are_rejected() {
    a_cut_chain_needs_no_memory();
    an_unread_piece_is_not_a_directory_end();
    an_unread_link_is_not_a_directory_end();
    a_held_directory_ends_though_more_memory_is_refused();
    refused_memory_for_names_is_named();
    an_unreadable_part_of_a_system_cluster_is_never_complete();
    let image = Image::sparse(OLD_CAP + 4096, 1000);
    let mut entry = [0; 96];
    image
        .file
        .read_exact_at(&mut entry, image.heap + 64)
        .unwrap();
    image
        .file
        .write_all_at(&entry, image.heap + 64 + 999 * 96)
        .unwrap();
    let output = image.check();
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("duplicate case-insensitive"));
}

/// A directory of 1,023 clusters whose chain has one more: the list of its
/// clusters is cut, and the cut cannot need memory.
fn a_cut_chain_needs_no_memory() {
    let image = Image::sparse(4096, 0);
    image.long_file(1024, false);
    let first = image.allocated as u32 + 2;
    image
        .file
        .write_all_at(
            &base::file_set("long", 0x10, first, 1023 * 512, false),
            image.heap + 64,
        )
        .unwrap();
    let cut = Layout::array::<u32>(1023).unwrap();
    let (report, _) = refuse_allocation(cut, 0, || fs_exfat::check::spec_deviations(&image));
    assert_eq!(report.count(fs_exfat::check::Rule::DirectoryLength), 1);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
}

/// Fails each read that touches the byte at `bad`.
struct BadByte<'image> {
    image: &'image Image,
    bad: u64,
}

impl BlockRead for BadByte<'_> {
    fn read_at(&self, offset: u64, output: &mut [u8]) -> fs_core::Result<()> {
        if (offset..offset + output.len() as u64).contains(&self.bad) {
            return Err(fs_core::Error::Custom("unreadable sector".into()));
        }
        self.image.read_at(offset, output)
    }

    fn size_bytes(&self) -> u64 {
        self.image.size_bytes()
    }
}

/// A file's first entry is the last of one piece, and the next piece cannot
/// be read.
fn an_unread_piece_is_not_a_directory_end() {
    use fs_exfat::check::{spec_deviations, Rule};
    const PIECE: u64 = 64 * 1024;
    let image = Image::with_cluster_size(64, 0, 128 * 1024);
    let unused = [5; PIECE as usize - 96];
    image.file.write_all_at(&unused, image.heap + 64).unwrap();
    let set = base::file_set("f", 0x20, 0, 0, false);
    image
        .file
        .write_all_at(&set, image.heap + PIECE - 32)
        .unwrap();
    let healthy = spec_deviations(&image);
    assert!(healthy.complete && healthy.count(Rule::SetTruncated) == 0);
    let report = spec_deviations(BadByte {
        image: &image,
        bad: image.heap + PIECE,
    });
    assert!(report
        .skipped
        .iter()
        .any(|skip| skip.contains("cannot be read")));
    assert_eq!(report.count(Rule::SetTruncated), 0, "{:?}", report.found);
    // The directory does end here.
    image
        .file
        .write_all_at(&[5; PIECE as usize], image.heap + PIECE)
        .unwrap();
    image
        .file
        .write_all_at(&set[..32], image.heap + 2 * PIECE - 32)
        .unwrap();
    assert_eq!(spec_deviations(&image).count(Rule::SetTruncated), 1);
}

/// A directory of two clusters, a set that crosses them, and a FAT entry
/// between them that cannot be read.
fn an_unread_link_is_not_a_directory_end() {
    use fs_exfat::check::{spec_deviations, Rule};
    let image = Image::sparse(OLD_CAP + 4096, 0);
    let first = OLD_CAP + 17;
    let directory = base::file_set("d", 0x10, first, 1024, false);
    image
        .file
        .write_all_at(&directory, image.heap + 64)
        .unwrap();
    let link = 24 * 512 + u64::from(first) * 4;
    for (offset, value) in [(link, first + 1), (link + 4, u32::MAX)] {
        image
            .file
            .write_all_at(&value.to_le_bytes(), offset)
            .unwrap();
    }
    let entries = image.heap + u64::from(first - 2) * 512;
    let set = base::file_set("f", 0x20, 0, 0, false);
    image.file.write_all_at(&[5; 480], entries).unwrap();
    image.file.write_all_at(&set, entries + 480).unwrap();
    assert_eq!(spec_deviations(&image).count(Rule::SetTruncated), 0);
    let report = spec_deviations(BadByte {
        image: &image,
        bad: link,
    });
    assert!(report.skipped.iter().any(|skip| skip.contains("FAT entry")));
    assert_eq!(report.count(Rule::SetTruncated), 0, "{:?}", report.found);
    // A link that is read and is wrong does end the directory.
    image.file.write_all_at(&[0; 4], link).unwrap();
    assert_eq!(spec_deviations(&image).count(Rule::SetTruncated), 1);
}

/// A directory of 64 scattered clusters whose chain has one more, and no
/// memory for that one: the directory's own end is known.
fn a_held_directory_ends_though_more_memory_is_refused() {
    let image = Image::sparse(4096, 0);
    image.long_file(65, false);
    let low = image.allocated as u32 + 2;
    let first = low + 64;
    for cluster in low..=first {
        let next = if cluster == low {
            u32::MAX
        } else {
            cluster - 1
        };
        image
            .file
            .write_all_at(&next.to_le_bytes(), 24 * 512 + u64::from(cluster) * 4)
            .unwrap();
        image
            .file
            .write_all_at(&[5; 512], image.heap + u64::from(cluster - 2) * 512)
            .unwrap();
    }
    let directory = base::file_set("long", 0x10, first, 64 * 512, false);
    image
        .file
        .write_all_at(&directory, image.heap + 64)
        .unwrap();
    let set = base::file_set("f", 0x20, 0, 0, false);
    let last = image.heap + u64::from(low + 1 - 2) * 512;
    image.file.write_all_at(&set[..32], last + 480).unwrap();
    let more = Layout::array::<u32>(128).unwrap();
    let (report, refused) = refuse_allocation(more, 0, || fs_exfat::check::spec_deviations(&image));
    assert!(refused);
    assert!(report.skipped.iter().any(|skip| skip.contains("chain")));
    let truncated = fs_exfat::check::Rule::SetTruncated;
    assert_eq!(report.count(truncated), 1, "{:?}", report.found);
}

/// The listing says that memory was refused, not that the budget was passed.
fn refused_memory_for_names_is_named() {
    let image = Image::sparse(4096, 60);
    let more = Layout::array::<u32>(128).unwrap();
    let (report, refused) = refuse_allocation(more, 0, || fs_exfat::check::spec_deviations(&image));
    assert!(refused && !report.complete);
    let names: Vec<_> = report
        .skipped
        .iter()
        .filter(|skip| skip.starts_with("duplicate names"))
        .collect();
    assert_eq!(names.len(), 1, "{:?}", report.skipped);
    assert!(names[0].contains("refused"), "{names:?}");
}

/// The sector past a table's bytes, in its cluster, cannot be read.
fn an_unreadable_part_of_a_system_cluster_is_never_complete() {
    let image = Image::with_cluster_size(64, 0, 128 * 1024);
    let upcase = image.heap + (image.allocated - 1) * 128 * 1024;
    let report = fs_exfat::check::spec_deviations(BadByte {
        image: &image,
        bad: upcase + 64 * 1024,
    });
    assert!(!report.complete);
    for part in ["cannot be read", "no usable Up-case Table"] {
        assert!(report.skipped.iter().any(|skip| skip.contains(part)));
    }
}

struct BoundedReads {
    file: FileDevice,
    fail_at: Option<u64>,
}

impl BlockRead for BoundedReads {
    fn read_at(&self, offset: u64, output: &mut [u8]) -> fs_core::Result<()> {
        assert!(output.len() <= 64 * 1024);
        if self.fail_at.is_some_and(|position| offset == position) {
            return Err(fs_core::Error::Custom(
                "injected late audit I/O failure".into(),
            ));
        }
        self.file.read_at(offset, output)
    }

    fn size_bytes(&self) -> u64 {
        self.file.size_bytes()
    }
}

#[test]
fn exact_bitmap_budget_and_late_io_failures_never_produce_clean_reports() {
    use fs_exfat::check::{check_device, check_device_with_budget};

    let clusters = OLD_CAP + 4096;
    let image = Image::sparse(clusters, 0);
    let bitmap_budget = 1024 * 1024 + 2 * (clusters as usize).div_ceil(8);
    for (limit, diagnostic) in [
        (1024 * 1024 - 1, "fixed buffers exceed memory budget"),
        (
            1024 * 1024 + (clusters as usize).div_ceil(8) - 1,
            "ownership bitmap exceeds memory budget",
        ),
    ] {
        let refused =
            check_device_with_budget(FileDevice::open(&image.path).unwrap(), limit).unwrap_err();
        assert!(refused.to_string().contains(diagnostic));
    }
    let refused =
        check_device_with_budget(FileDevice::open(&image.path).unwrap(), bitmap_budget - 1)
            .unwrap_err();
    assert!(refused
        .to_string()
        .contains("allocation bitmap exceeds allocation audit memory budget"));
    let refused = check_device_with_budget(FileDevice::open(&image.path).unwrap(), bitmap_budget)
        .unwrap_err();
    assert!(refused
        .to_string()
        .contains("directory workspace exceeds memory budget"));
    let report =
        check_device_with_budget(FileDevice::open(&image.path).unwrap(), bitmap_budget + 4096)
            .unwrap();
    assert!(report.healthy());
    let report = check_device(BoundedReads {
        file: FileDevice::open(&image.path).unwrap(),
        fail_at: None,
    })
    .unwrap();
    assert!(report.healthy());
    let failure = check_device(BoundedReads {
        file: FileDevice::open(&image.path).unwrap(),
        fail_at: Some(image.bitmap + 512),
    })
    .unwrap_err();
    assert!(failure
        .to_string()
        .contains("injected late audit I/O failure"));
}
