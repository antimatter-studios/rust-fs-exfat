use crate::support;

use fs_exfat::metadata::{checksum32, UpcaseTable};
use fs_exfat::path::Node;
use fs_exfat::volume::Volume;
use fs_exfat::Error;
use support::{edit8, file_set, metadata_volume, put16, put32, put64, seal_set, FileVolume, Patch};

fn image() -> FileVolume {
    let mut data = metadata_volume();
    edit8(&mut data, 33 * 512, |byte| byte | 8);
    let mut root = file_set("Sub", 0x10, 5, 512, true);
    root.extend(file_set("MixedCase.TXT", 0x20, 0, 0, false));
    root.extend(file_set("é.txt", 0x20, 0, 0, false));
    data.set(32 * 512 + 96, &root);
    let child = file_set("Child.txt", 0x20, 0, 0, false);
    data.set(35 * 512, &child);
    data
}

#[test]
fn root_empty_relative_and_repeated_separators_resolve() {
    let data = image();
    let volume = Volume::open(data.read_only()).unwrap();
    for path in ["", "/", "////", ".", "./", "..", "../../", "/Sub/../"] {
        assert!(matches!(volume.lookup(path).unwrap(), Node::Root), "{path}");
    }
    assert_eq!(
        volume
            .lookup("//sUb///ChIlD.TxT")
            .unwrap()
            .entry()
            .unwrap()
            .name(),
        "Child.txt"
    );
    assert_eq!(volume.read_directory_path("/").unwrap().len(), 3);
    assert_eq!(
        volume.read_directory_path("sub/").unwrap()[0].name(),
        "Child.txt"
    );
}

#[test]
fn missing_components_are_not_lexically_cancelled_by_parent_navigation() {
    let data = image();
    let volume = Volume::open(data.read_only()).unwrap();
    for path in [
        "missing",
        "Sub/missing",
        "missing/../MixedCase.TXT",
        "Sub/missing/../../MixedCase.TXT",
    ] {
        assert!(
            matches!(volume.lookup(path), Err(Error::NotFound)),
            "{path}"
        );
    }
    assert_eq!(
        volume
            .lookup("Sub/../mixedcase.txt")
            .unwrap()
            .entry()
            .unwrap()
            .name(),
        "MixedCase.TXT"
    );
}

#[test]
fn files_cannot_be_traversed_or_used_with_a_trailing_separator() {
    let data = image();
    let volume = Volume::open(data.read_only()).unwrap();
    for path in [
        "MixedCase.TXT/child",
        "MixedCase.TXT/",
        "MixedCase.TXT/.",
        "MixedCase.TXT/..",
    ] {
        assert!(
            matches!(volume.lookup(path), Err(Error::NotDirectory)),
            "{path}"
        );
    }
    assert!(matches!(
        volume.read_directory_path("mixedcase.txt"),
        Err(Error::NotDirectory)
    ));
}

#[test]
fn volume_specific_non_ascii_mappings_override_host_case_rules() {
    let mut data = metadata_volume();
    let mut words = vec![0xffffu16, 97];
    words.extend(65..=90);
    words.extend([0xffff, 9731 - 123, 9730, 0xffff, u16::MAX - 9731]);
    let upcase: Vec<_> = words.into_iter().flat_map(u16::to_le_bytes).collect();
    put32(&mut data, 32 * 512 + 36, checksum32(&upcase));
    put64(&mut data, 32 * 512 + 56, upcase.len() as u64);
    data.set(34 * 512, &upcase);
    let table = UpcaseTable::parse(&upcase, checksum32(&upcase)).unwrap();
    let mut set = file_set("☃.txt", 0x20, 0, 0, false);
    put16(
        &mut set,
        36,
        table.name_hash(&"☃.txt".encode_utf16().collect::<Vec<_>>()),
    );
    seal_set(&mut set);
    data.set(32 * 512 + 96, &set);
    let volume = Volume::open(data.read_only()).unwrap();
    assert_eq!(
        volume.lookup("☂.TXT").unwrap().entry().unwrap().name(),
        "☃.txt"
    );
}

#[test]
fn query_names_are_not_unicode_normalized_or_expanded() {
    let data = image();
    let volume = Volume::open(data.read_only()).unwrap();
    assert!(volume.lookup("é.TXT").is_ok());
    assert!(matches!(
        volume.lookup("e\u{301}.txt"),
        Err(Error::NotFound)
    ));
    for path in [
        "bad\0name",
        "bad:name",
        "bad\\name",
        &"a".repeat(256),
        &"😀".repeat(128),
    ] {
        assert!(
            matches!(volume.lookup(path), Err(Error::Invalid(_))),
            "{path}"
        );
    }
}

#[test]
fn directory_ancestor_cycles_are_refused_and_component_work_is_bounded() {
    let mut data = image();
    let loop_entry = file_set("Loop", 0x10, 5, 512, true);
    data.set(35 * 512, &loop_entry);
    let volume = Volume::open(data.read_only()).unwrap();
    assert!(matches!(volume.lookup("Sub/Loop"), Err(Error::Invalid(_))));
    assert!(matches!(
        volume.lookup(&"./".repeat(1025)),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn lookup_failure_messages_are_distinct_and_actionable() {
    assert_eq!(Error::NotFound.to_string(), "exFAT path not found");
    assert_eq!(
        Error::NotDirectory.to_string(),
        "exFAT path component is not a directory"
    );
}
