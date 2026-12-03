## Reading

| Salvage damage reports on truncated or damaged geometry | Experimental; a root directory or Up-case Table run that a damaged cluster size or FAT places past the end of the source is reported unreadable with no memory held for it; synthetic evidence only, since no oracle reports salvage memory | Unreleased (#269) | #269 | `src/salvage_exfat.rs`, `tests/salvage.rs` |

## Interfaces

| Audit memory on large volumes | Experimental; `fsck` and the spec-deviation listing hold cluster bitmaps in 64 KiB pages and pack a page whose bytes are equal, under the unchanged memory budget; a refused page is an error, or a named skip in the listing; synthetic evidence only | Unreleased (#269) | #269 | `src/check_bits.rs`, `src/check_audit.rs`, `src/check_deviations.rs`, `tests/check/scale.rs` |
