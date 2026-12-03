## Reading

| Chains of large files | Experimental; a file open packs the parts of its FAT chain that are in order, under the unchanged read limits; synthetic evidence only, since no oracle reports memory | Unreleased (#269) | #269 | `src/cluster_list.rs`, `src/volume.rs`, `tests/file/scale.rs` |

## Interfaces

| Spec-deviation listing on large clusters, chains and directories | Experimental; the listing reads clusters in 64 KiB pieces, packs chains that are in order and holds a directory's names in one buffer, under unchanged budgets; synthetic evidence only, since no oracle reports memory | Unreleased (#269) | #269 | `src/check_deviations.rs`, `src/primitive_deviations.rs`, `tests/check/scale.rs` |
