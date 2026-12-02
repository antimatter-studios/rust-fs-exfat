### Fixed

- **`mkfs.exfat` and `fs_exfat_mkfs` refuse a target that is in use** before anything is written: mounted under any name, attached to a loop device over the same bytes, held by the kernel (swap, LVM, RAID), or locked. A disk nothing can be found out about is refused too. The C call fails with `EBUSY`.
- On Windows, and on a Unix that is not Linux or macOS, whether a disk or a volume is in use is not checked: it is formatted as before, and the `notes` list in `mkfs.exfat`'s report says so.
- A new image file is given its size only after it is claimed.
- A new image file that cannot be claimed is removed only if its name still belongs to the file that was made; if the name was swapped for another file, that file is left alone and the error says so. Where that cannot be told (not Unix) the empty file is left, and the error says so.
- A new image is no longer made through a symbolic link that leads nowhere: `mkfs.exfat` stops with "PATH: it is a symbolic link to a file that is not there, and a new image is not made through a link: remove the link, or name the file itself", and leaves the link and the name it points to as they were. Before, it made the file the link named.
