## Interfaces

| CLI atomic write refusal | `write --atomic` exits 3 before opening the image or reading stdin because exFAT has no journal. Plain `write` and `write --at` write in place. Verified on a synthetic image. | Unreleased (#295) | #295 | `tests/cli_write.rs` |
