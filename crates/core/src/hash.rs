use std::io::{ErrorKind, Read};

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

const BLOCK: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHash {
    pub name: &'static str,
    pub value: String,
}

pub fn hash_reader(mut reader: impl Read) -> std::io::Result<Vec<FileHash>> {
    let table = crc32_table();
    let mut crc = u32::MAX;
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut sha384 = Sha384::new();
    let mut sha512 = Sha512::new();
    let mut block = vec![0_u8; BLOCK];
    loop {
        let read = match reader.read(&mut block) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let data = &block[..read];
        for byte in data {
            crc = table[usize::from((crc as u8) ^ byte)] ^ (crc >> 8);
        }
        md5.update(data);
        sha1.update(data);
        sha256.update(data);
        sha384.update(data);
        sha512.update(data);
    }
    Ok(vec![
        FileHash {
            name: "CRC32",
            value: format!("{:08x}", !crc),
        },
        FileHash {
            name: "MD5",
            value: hex(&md5.finalize()),
        },
        FileHash {
            name: "SHA-1",
            value: hex(&sha1.finalize()),
        },
        FileHash {
            name: "SHA-256",
            value: hex(&sha256.finalize()),
        },
        FileHash {
            name: "SHA-384",
            value: hex(&sha384.finalize()),
        },
        FileHash {
            name: "SHA-512",
            value: hex(&sha512.finalize()),
        },
    ])
}

pub fn normalise(expected: &str) -> String {
    expected
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase()
}

pub fn matching<'a>(hashes: &'a [FileHash], expected: &str) -> Option<&'a FileHash> {
    let wanted = normalise(expected);
    hashes.iter().find(|hash| hash.value == wanted)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn crc32_table() -> [u32; 256] {
    let mut table = [0_u32; 256];
    for (index, entry) in (0_u32..).zip(table.iter_mut()) {
        let mut value = index;
        for _ in 0..8 {
            value = if value & 1 == 1 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
        }
        *entry = value;
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(hashes: &[FileHash], name: &str) -> String {
        hashes
            .iter()
            .find(|hash| hash.name == name)
            .map(|hash| hash.value.clone())
            .unwrap()
    }

    #[test]
    fn known_vectors_for_abc() {
        let hashes = hash_reader(&b"abc"[..]).unwrap();
        assert_eq!(value(&hashes, "CRC32"), "352441c2");
        assert_eq!(value(&hashes, "MD5"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            value(&hashes, "SHA-1"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            value(&hashes, "SHA-256"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(value(&hashes, "SHA-384").len(), 96);
        assert_eq!(value(&hashes, "SHA-512").len(), 128);
    }

    #[test]
    fn input_longer_than_a_block_is_hashed_whole() {
        let data = vec![7_u8; BLOCK * 2 + 5];
        let whole = hash_reader(data.as_slice()).unwrap();
        let split = hash_reader((&data[..BLOCK + 1]).chain(&data[BLOCK + 1..])).unwrap();
        assert_eq!(whole, split);
    }

    #[test]
    fn expected_values_ignore_case_and_spaces() {
        let hashes = hash_reader(&b"abc"[..]).unwrap();
        let found = matching(&hashes, " 9001 5098 3CD24FB0D6963F7D28E17F72\n").unwrap();
        assert_eq!(found.name, "MD5");
        assert!(matching(&hashes, "900150").is_none());
        assert!(matching(&hashes, "").is_none());
    }
}
