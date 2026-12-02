### Fixed

- **`mkfs.exfat` and `fs_exfat_mkfs` refuse a target that is in use** before anything is written: mounted under any name, attached to a loop device over the same bytes, held by the kernel (swap, LVM, RAID), or locked. A disk nothing can be found out about is refused too. The C call fails with `EBUSY`.
