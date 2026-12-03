### Fixed

- Salvage's damage report reserved up to 288 MiB for a root directory that a damaged cluster size or FAT places past the end of the source. It now reports the same unreadable range without holding any memory for it.
- `fsck` and the spec-deviation listing held two bitmaps of one bit per cluster of the whole volume, 1 GiB at the format's maximum, however little was used. They now hold only the parts where used and free clusters mix. The audit memory budget and every result are unchanged.
