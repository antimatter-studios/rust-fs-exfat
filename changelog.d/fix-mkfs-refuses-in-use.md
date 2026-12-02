### Fixed

- **`mkfs.exfat` and `fs_exfat_mkfs` refuse a target that is in use** before anything is written: mounted under any name, attached to a loop device over the same bytes, held by the kernel (swap, LVM, RAID), or locked. A disk nothing can be found out about is refused too. The C call fails with `EBUSY`.
- On Windows, and on a Unix that is not Linux or macOS, whether a disk or a volume is in use is not checked: it is formatted as before, and `mkfs.exfat` says so.
- A new image file is given its size only after it is claimed.
