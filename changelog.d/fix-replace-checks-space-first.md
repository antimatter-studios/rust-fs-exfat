### Fixed

- **`write_file` on a nearly full volume keeps the old contents.** It emptied the file, then found no room for the new contents, took no more writes and left the volume marked dirty. It now refuses first and the mount goes on.
- Growing a file when the only free clusters are ones the FAT marks bad is refused before anything changes.
