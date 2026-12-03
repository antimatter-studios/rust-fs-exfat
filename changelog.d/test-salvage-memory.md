### Fixed

- Salvage's damage report reserved up to 288 MiB for a root directory that a damaged cluster size or FAT places past the end of the source. It now reports the same unreadable range without holding any memory for it.
