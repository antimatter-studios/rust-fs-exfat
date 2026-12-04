### Added

- `chore prove` runs every task the Linux CI jobs run (build, unit, lint, the image, oracle, kernel, VM and package tiers, semver, MSRV, wasm, the staged CLI, provenance, the script tests and image safety) one after another, keeps going after a failure, and ends with a verdict naming each task and its log. A script test fails when a Linux CI command has no task in `prove`.
