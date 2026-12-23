use std::io::Read;

use flate2::read::DeflateDecoder;

const END: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const MAX_ENTRIES: usize = 2_000;
pub(super) const MAX_TOTAL: u64 = 100_000_000;

pub(super) struct Entry {
    pub name: String,
    pub bytes: Vec<u8>,
}

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes(bytes.try_into().ok()?)))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn size_at(data: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32_at(data, at)?).ok()
}

pub(super) fn read(data: &[u8], wanted: impl Fn(&str) -> bool) -> Option<Vec<Entry>> {
    let end = (0..=data.len().checked_sub(22)?)
        .rev()
        .take(70_000)
        .find(|&at| u32_at(data, at) == Some(END))?;
    let count = u16_at(data, end + 10)?;
    if count > MAX_ENTRIES {
        return None;
    }
    let mut at = size_at(data, end + 16)?;
    let mut entries = Vec::new();
    let mut total = 0_u64;
    for _ in 0..count {
        if u32_at(data, at)? != CENTRAL {
            return None;
        }
        let method = u16_at(data, at + 10)?;
        let packed = size_at(data, at + 20)?;
        let name_length = u16_at(data, at + 28)?;
        let skip = u16_at(data, at + 30)? + u16_at(data, at + 32)?;
        let local = size_at(data, at + 42)?;
        let name = data.get(at + 46..at + 46 + name_length)?;
        let name = String::from_utf8_lossy(name).replace('\\', "/");
        at += 46 + name_length + skip;
        if name.ends_with('/') || !wanted(&name) {
            continue;
        }
        if u32_at(data, local)? != LOCAL {
            return None;
        }
        let start = local + 30 + u16_at(data, local + 26)? + u16_at(data, local + 28)?;
        let body = data.get(start..start.checked_add(packed)?)?;
        let left = MAX_TOTAL - total;
        let mut bytes = Vec::new();
        match method {
            0 => bytes.extend_from_slice(body),
            8 => {
                DeflateDecoder::new(body)
                    .take(left + 1)
                    .read_to_end(&mut bytes)
                    .ok()?;
            }
            _ => return None,
        }
        total += bytes.len() as u64;
        if total > MAX_TOTAL {
            return None;
        }
        entries.push(Entry { name, bytes });
    }
    Some(entries)
}
