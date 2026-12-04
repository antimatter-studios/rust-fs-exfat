### Fixed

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
