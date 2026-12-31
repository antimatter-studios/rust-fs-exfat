### Added

- **A TexFAT volume's FAT and boot-region mirrors are listed as alternate
  copies.** `PrimitiveAPI::alternate_copies` on `ExfatVolume` returns the
  other FAT for a range inside the First or Second FAT on a two-FAT volume,
  and the other boot region for a range inside the main or backup boot
  region, with `AlternateCopySource::Mirror` and no sequence or time. Each
  listed copy reads as stored through `Salvage::read_extent`.
