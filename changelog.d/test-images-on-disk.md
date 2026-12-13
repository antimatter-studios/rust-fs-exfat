### Added

- With `test-support`, `conformance::SourceDriver`, `conformance::DamagedSource` and `conformance::run_sources` run the legacy conformance set over sources to read, such as image files and overlays of damage on them, so no image is held in memory. `conformance::run` is unchanged, and derived sources no longer copy the healthy image.
