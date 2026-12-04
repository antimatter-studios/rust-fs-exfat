### Added

- `fs.exfat write --atomic` requires replacement in one step. exFAT has no journal, so the option exits with status 3 and leaves the image untouched.

### Changed

- The README and CLI help warn that a crash or power loss can leave a `write --at` range half written.
