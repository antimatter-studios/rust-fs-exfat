### Fixed

- The cargo-fuzz targets build again. `tests/write_support/mod.rs` names the volume wrapper through the sibling `support` module, so it compiles wherever it is included, and the write support module is declared once under `shared` (and at the library's root) instead of inside `shared::writer`, which has no `support` module of its own.
