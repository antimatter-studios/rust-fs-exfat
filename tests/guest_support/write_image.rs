//! Fresh, independently formatted images for the write-direction oracles.
//! Tools and loop devices stay in the guest; only a detached image crosses
//! the share. Other write tests can reuse the producer and the checker.

use super::{guest, guest_path, quote, repo, stage_image};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct WriteImage {
    directory: PathBuf,
    pub path: PathBuf,
}

impl WriteImage {
    pub fn new(tier: &str, sector: u32, cluster: u32) -> Self {
        Self::with_size(tier, sector, cluster, "64M")
    }

    /// A fresh image of `size` (a `truncate -s` size) formatted and seeded
    /// in the guest as [`WriteImage::new`] does.
    pub fn with_size(tier: &str, sector: u32, cluster: u32, size: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let scratch = repo().join("tmp");
        std::fs::create_dir_all(&scratch).unwrap();
        let directory = scratch.join(format!(
            "linux-write-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join(format!("allocation-s{sector}-c{cluster}.img"));
        let script = format!(
            r#"
for tool in mkfs.exfat fsck.exfat losetup mount umount mountpoint modprobe python3 truncate cp mktemp mkdir rm realpath flock mv; do
    command -v "$tool" >/dev/null || {{ echo "missing $tool; run 'chore vm:provision'" >&2; exit 1; }}
done
scratch="$(mktemp -d /var/tmp/exfat-write.XXXXXX)"
loop=''
cleanup() {{
    status=$?
    trap - EXIT
    if mountpoint -q "$scratch/mnt"; then
        umount "$scratch/mnt" || exit 1
    fi
    [ -z "$loop" ] || losetup -d "$loop" || exit 1
    rm -rf "$scratch"
    exit "$status"
}}
trap cleanup EXIT
destination={destination}
image="$scratch/new.img"
seed_dir=''
seed=''
if [ "${{EXFAT_GUEST_SCRATCH:-}}" = /repo/tmp ]; then
    # guest-suite owns this mount and all the directories in it. The image
    # destination must be a new regular file in this run's test directory.
    parent="$(realpath -e "$(dirname "$destination")")"
    case "$parent" in /repo/tmp/linux-write-*) ;; *) exit 1 ;; esac
    [ "$parent" = "$(dirname "$destination")" ] &&
        [ ! -e "$destination" ] && [ ! -L "$destination" ] &&
        mountpoint -q /repo/tmp && [ "$(realpath -e /repo/tmp/.write-seeds)" = /repo/tmp/.write-seeds ] ||
        exit 1
    image="$destination"
    seed_dir=/repo/tmp/.write-seeds
elif [ "${{FLTH_GUEST:-}}" = 1 ] && [ "${{TMPDIR:-}}" = /var/tmp/flth-tmp ] &&
    mountpoint -q /var/tmp && [ "$(realpath -e "$TMPDIR")" = "$TMPDIR" ]; then
    # In a host-led session the harness gives each run its own guest /var/tmp.
    seed_dir="$TMPDIR/exfat-write-seeds"
    mkdir -p -m 700 -- "$seed_dir"
    [ "$(realpath -e "$seed_dir")" = "$seed_dir" ] || exit 1
fi
if [ -n "$seed_dir" ]; then
    seed="$seed_dir/s{sector}-c{cluster}-"{size}".img"
    exec 9>"$seed.lock"
    flock 9
    if [ -f "$seed" ] && [ ! -L "$seed" ]; then
        cp --reflink=auto --sparse=always "$seed" "$image"
    fi
fi
if [ ! -f "$image" ]; then
    truncate -s {size} "$image"
    loop="$(losetup -f --show -b {sector} "$image")"
    mkfs.exfat -c {cluster} -L ALLOCATION "$loop" >/dev/null
    modprobe exfat || {{ echo "missing exfat module; run 'chore vm:provision'" >&2; exit 1; }}
    mkdir "$scratch/mnt"
    mount -t exfat "$loop" "$scratch/mnt"
    mkdir "$scratch/mnt/keep"
python3 - "$scratch/mnt/keep/sentinel.bin" {cluster} <<'PY'
import os, sys
with open(sys.argv[1], 'wb') as output:
    output.write(bytes(range(256)) * (int(sys.argv[2]) // 256 * 3) + b'preserve this tail')
os.utime(sys.argv[1], (1700000000, 1700000000))
os.utime(os.path.dirname(sys.argv[1]), (1700000000, 1700000000))
PY
    umount "$scratch/mnt"
fi
if [ -z "$loop" ]; then
    loop="$(losetup -f --show -b {sector} "$image")"
fi
fsck.exfat -n "$loop"
losetup -d "$loop"
loop=''
if [ -n "$seed" ] && [ ! -f "$seed" ]; then
    partial="$(mktemp "${{seed}}.XXXXXX")"
    cp --reflink=auto --sparse=always "$image" "$partial"
    mv -T -- "$partial" "$seed"
fi
if [ "$image" != "$destination" ]; then
    cp --reflink=auto --sparse=always "$image" "$destination"
fi
"#,
            destination = quote(&guest_path(&path)),
            size = quote(size),
        );
        guest(tier, &format!("prepare seed s{sector}/c{cluster}"), &script)
            .success("fresh write image (run `chore vm:provision` for guest tools)");
        assert!(
            path.is_file(),
            "the guest did not return its detached image"
        );
        Self { directory, path }
    }

    /// Check-only, on a private guest-disk copy of the image the crate wrote.
    pub fn fsck(&self, tier: &str) {
        let script = format!(
            "command -v fsck.exfat >/dev/null || {{ echo \"missing fsck.exfat; run 'chore vm:provision'\" >&2; exit 1; }}\n\
             {stage}fsck.exfat -n \"$image\"\n",
            stage = stage_image(&self.path),
        );
        guest(tier, "fsck.exfat -n after allocation/free", &script)
            .success("fsck.exfat -n on the crate-written image");
    }
}

impl WriteImage {
    /// The directory this image and its evidence live in, retained when a
    /// test fails.
    pub fn directory(&self) -> &std::path::Path {
        &self.directory
    }

    /// Where the checkpoint after `kind` is kept: beside the image, named
    /// for the operation, and retained with it when a check fails.
    pub fn checkpoint_path(&self, kind: &str) -> PathBuf {
        let stem = self.path.file_stem().unwrap().to_string_lossy();
        self.directory.join(format!("{stem}-checkpoint-{kind}.img"))
    }

    /// Check-only, one guest call for every checkpoint in `kinds`, each on a
    /// private guest-disk copy. Every checkpoint must be clean; a refused one
    /// is named with fsck.exfat's report and its retained image.
    pub fn fsck_checkpoints(&self, tier: &str, kinds: &[&str]) {
        let mut script = String::from(
            r#"command -v fsck.exfat >/dev/null || { echo "missing fsck.exfat; run 'chore vm:provision'" >&2; exit 1; }
scratch="$(mktemp -d /var/tmp/exfat-oracle.XXXXXX)"
trap 'rm -rf "$scratch"' EXIT
check() {
    local image="$scratch/image"
    if [ "${EXFAT_GUEST_SCRATCH:-}" = /repo/tmp ] &&
        [[ "$2" == /repo/tmp/linux-write-*/* ]] &&
        [ -f "$2" ] && [ "$(realpath -e "$2")" = "$2" ] &&
        mountpoint -q /repo/tmp; then
        image="$2"
    else
        cp --reflink=auto --sparse=always "$2" "$image"
    fi
    if fsck.exfat -n "$image" > "$scratch/out" 2>&1; then
        echo "checkpoint clean: $1"
    else
        echo "checkpoint refused: $1 (status $?)"
        cat "$scratch/out"
    fi
    rm -f "$scratch/image"
}
"#,
        );
        for kind in kinds {
            script.push_str(&format!(
                "check {} {}\n",
                quote(kind),
                quote(&guest_path(&self.checkpoint_path(kind)))
            ));
        }
        let name = self
            .path
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let out = guest(
            tier,
            &format!(
                "fsck.exfat -n on {} write-kind checkpoints of {name}",
                kinds.len()
            ),
            &script,
        )
        .success("fsck.exfat -n on the write-kind checkpoints");
        let refused: Vec<String> = kinds
            .iter()
            .filter(|kind| {
                !out.stdout
                    .lines()
                    .any(|line| line == format!("checkpoint clean: {kind}"))
            })
            .map(|kind| format!("{kind} ({})", self.checkpoint_path(kind).display()))
            .collect();
        assert!(
            refused.is_empty(),
            "fsck.exfat -n refuses the checkpoint after: {}\n{}{}",
            refused.join(", "),
            out.stdout,
            out.stderr
        );
        println!(
            "[{tier} vm] fsck.exfat -n accepted every checkpoint of {name}: {}",
            kinds.join(" ")
        );
    }
}

impl Drop for WriteImage {
    fn drop(&mut self) {
        // Preserve failed runs for diagnosis; remove only this test's files.
        if !std::thread::panicking() {
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
    }
}
