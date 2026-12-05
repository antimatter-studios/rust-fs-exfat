### Fixed

- Salvage's damage report reserved up to 288 MiB for a root directory that a damaged cluster size or FAT places past the end of the source. It now reports the same unreadable range without holding any memory for it.
- `fsck` and the spec-deviation listing held two bitmaps of one bit per cluster of the whole volume, 1 GiB at the format's maximum, however little was used. They now hold only the parts where used and free clusters mix. The audit memory budget and every result are unchanged.
- `fsck` and the spec-deviation listing read a whole cluster into memory, 32 MiB at the format's maximum cluster size. They now read it in 64 KiB pieces.
- Opening a file with a FAT chain, and listing spec deviations, held one number for each cluster of the chain. They now pack the parts of a chain that are in order. The read limits are unchanged, and the memory a chain holds never passes them.
- The spec-deviation listing held each name of a directory in an allocation of its own. It now holds the names packed together, under the unchanged name budget. Memory the machine refuses is a named skip.
- `fsck` and the spec-deviation listing reported a truncated entry set in a directory that could not be read to its end. They now name only the part that could not be read.
