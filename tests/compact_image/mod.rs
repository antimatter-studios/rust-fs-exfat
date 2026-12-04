use fs_core::{BlockDevice, BlockRead, Error};
use std::sync::Mutex;

const PAGE_BYTES: usize = 4096;

enum Page {
    Fill(u8),
    Bytes(Box<[u8; PAGE_BYTES]>),
}

impl Page {
    fn read(&self, start: usize, output: &mut [u8]) {
        match self {
            Self::Fill(byte) => output.fill(*byte),
            Self::Bytes(bytes) => output.copy_from_slice(&bytes[start..start + output.len()]),
        }
    }

    fn write(&mut self, start: usize, input: &[u8]) {
        let fill = input[0];
        let uniform = input == &[fill; PAGE_BYTES][..input.len()];
        if uniform && input.len() == PAGE_BYTES {
            *self = Self::Fill(fill);
            return;
        }
        if let Self::Fill(previous) = self {
            if uniform && fill == *previous {
                return;
            }
            *self = Self::Bytes(Box::new([*previous; PAGE_BYTES]));
        }
        if let Self::Bytes(bytes) = self {
            bytes[start..start + input.len()].copy_from_slice(input);
        }
    }
}

/// A zero-initialized RAM device that stores uniform pages as a single byte.
/// Mixed pages retain all their bytes, including those outside partial writes.
pub struct CompactImage {
    length: u64,
    pages: Mutex<Vec<Page>>,
}

impl CompactImage {
    pub fn new(length: u64) -> Self {
        let pages = usize::try_from(length.div_ceil(PAGE_BYTES as u64)).unwrap();
        Self {
            length,
            pages: Mutex::new((0..pages).map(|_| Page::Fill(0)).collect()),
        }
    }

    fn check_range(&self, offset: u64, length: usize) -> fs_core::Result<()> {
        if offset
            .checked_add(length as u64)
            .is_none_or(|end| end > self.length)
        {
            return Err(Error::OutOfBounds {
                offset,
                len: length as u64,
                size: self.length,
            });
        }
        Ok(())
    }
}

impl BlockRead for CompactImage {
    fn read_at(&self, mut offset: u64, mut output: &mut [u8]) -> fs_core::Result<()> {
        self.check_range(offset, output.len())?;
        let pages = self.pages.lock().unwrap();
        while !output.is_empty() {
            let page = (offset / PAGE_BYTES as u64) as usize;
            let start = (offset % PAGE_BYTES as u64) as usize;
            let count = output.len().min(PAGE_BYTES - start);
            let (part, rest) = output.split_at_mut(count);
            pages[page].read(start, part);
            output = rest;
            offset += count as u64;
        }
        Ok(())
    }

    fn size_bytes(&self) -> u64 {
        self.length
    }
}

impl BlockDevice for CompactImage {
    fn write_at(&self, mut offset: u64, mut input: &[u8]) -> fs_core::Result<()> {
        self.check_range(offset, input.len())?;
        let mut pages = self.pages.lock().unwrap();
        while !input.is_empty() {
            let page = (offset / PAGE_BYTES as u64) as usize;
            let start = (offset % PAGE_BYTES as u64) as usize;
            let count = input.len().min(PAGE_BYTES - start);
            let (part, rest) = input.split_at(count);
            pages[page].write(start, part);
            input = rest;
            offset += count as u64;
        }
        Ok(())
    }

    fn is_writable(&self) -> bool {
        true
    }
}
