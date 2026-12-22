const PNG_SIGNATURE: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
const MOST_FIELDS: usize = 200;
const LONGEST_VALUE: usize = 300;
const EXIF_POINTER: u16 = 0x8769;
const GPS_POINTER: u16 = 0x8825;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Image,
    Exif,
    Gps,
}

pub fn read(bytes: &[u8]) -> Vec<Field> {
    let mut fields = Vec::new();
    if bytes.starts_with(PNG_SIGNATURE) {
        png(bytes, &mut fields);
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        jpeg(bytes, &mut fields);
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(bytes, &mut fields);
    }
    fields
}

fn push(fields: &mut Vec<Field>, name: impl Into<String>, value: impl AsRef<str>) {
    if fields.len() >= MOST_FIELDS {
        return;
    }
    let value: String = value
        .as_ref()
        .chars()
        .filter(|character| !character.is_control() || *character == ' ')
        .take(LONGEST_VALUE)
        .collect();
    fields.push(Field {
        name: name.into(),
        value: value.trim().to_owned(),
    });
}

fn be32(bytes: &[u8], at: usize) -> Option<usize> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(word.try_into().ok()?) as usize)
}

fn png(bytes: &[u8], fields: &mut Vec<Field>) {
    let mut at = PNG_SIGNATURE.len();
    while let Some(length) = be32(bytes, at) {
        let Some(kind) = bytes.get(at + 4..at + 8) else {
            return;
        };
        let start = at + 8;
        let Some(data) = start
            .checked_add(length)
            .and_then(|end| bytes.get(start..end))
        else {
            return;
        };
        match kind {
            b"tEXt" => text_chunk(data, fields),
            b"iTXt" => international_chunk(data, fields),
            b"zTXt" => {
                if let Some(end) = data.iter().position(|byte| *byte == 0) {
                    push(fields, latin1(&data[..end]), "(compressed text)");
                }
            }
            b"eXIf" => tiff(data, fields),
            b"IEND" => return,
            _ => {}
        }
        at = start + length + 4;
    }
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

fn text_chunk(data: &[u8], fields: &mut Vec<Field>) {
    if let Some(end) = data.iter().position(|byte| *byte == 0) {
        push(fields, latin1(&data[..end]), latin1(&data[end + 1..]));
    }
}

fn international_chunk(data: &[u8], fields: &mut Vec<Field>) {
    let mut parts = data.splitn(2, |byte| *byte == 0);
    let (Some(key), Some(rest)) = (parts.next(), parts.next()) else {
        return;
    };
    let compressed = rest.first() != Some(&0);
    let value = rest
        .get(2..)
        .and_then(|tail| tail.splitn(3, |byte| *byte == 0).nth(2));
    match value {
        Some(value) if !compressed => push(fields, latin1(key), String::from_utf8_lossy(value)),
        _ => push(fields, latin1(key), "(compressed text)"),
    }
}

fn jpeg(bytes: &[u8], fields: &mut Vec<Field>) {
    let mut at = 2;
    while bytes.get(at) == Some(&0xFF) {
        let Some(&marker) = bytes.get(at + 1) else {
            return;
        };
        if marker == 0xDA || marker == 0xD9 {
            return;
        }
        let Some(size) = bytes.get(at + 2..at + 4) else {
            return;
        };
        let length = usize::from(u16::from_be_bytes([size[0], size[1]]));
        let Some(data) = bytes.get(at + 4..at + 2 + length) else {
            return;
        };
        if marker == 0xE1 {
            if let Some(exif) = data.strip_prefix(b"Exif\0\0") {
                tiff(exif, fields);
            } else if data.starts_with(b"http://ns.adobe.com/xap/1.0/\0") {
                push(fields, "XMP", "Present");
            }
        } else if marker == 0xFE {
            push(fields, "Comment", String::from_utf8_lossy(data));
        }
        at += 2 + length;
    }
}

fn webp(bytes: &[u8], fields: &mut Vec<Field>) {
    let mut at: usize = 12;
    while let Some(header) = bytes.get(at..at.saturating_add(8)) {
        let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let start = at + 8;
        let Some(data) = start
            .checked_add(length)
            .and_then(|end| bytes.get(start..end))
        else {
            return;
        };
        match &header[..4] {
            b"EXIF" => tiff(data.strip_prefix(b"Exif\0\0").unwrap_or(data), fields),
            b"XMP " => push(fields, "XMP", "Present"),
            _ => {}
        }
        at = start + length + (length & 1);
    }
}

struct Tiff<'a> {
    bytes: &'a [u8],
    little: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let word: [u8; 2] = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(word)
        } else {
            u16::from_be_bytes(word)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let word: [u8; 4] = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(word)
        } else {
            u32::from_be_bytes(word)
        })
    }

    fn value(&self, entry: usize) -> Option<String> {
        let kind = self.u16(entry + 2)?;
        let count = self.u32(entry + 4)? as usize;
        let width = match kind {
            1 | 2 | 7 => 1,
            3 => 2,
            4 | 9 => 4,
            5 | 10 => 8,
            _ => return None,
        };
        let total = count.checked_mul(width)?;
        let at = if total <= 4 {
            entry + 8
        } else {
            self.u32(entry + 8)? as usize
        };
        let data = self.bytes.get(at..at.checked_add(total)?)?;
        if kind == 2 {
            return Some(String::from_utf8_lossy(data).replace('\0', " "));
        }
        if kind == 7 {
            return Some(format!("{total} bytes"));
        }
        let numbers: Vec<String> = (0..count.min(8))
            .filter_map(|index| {
                let at = at + index * width;
                match kind {
                    1 => self.bytes.get(at).map(u8::to_string),
                    3 => self.u16(at).map(|value| value.to_string()),
                    4 => self.u32(at).map(|value| value.to_string()),
                    9 => self.u32(at).map(|value| (value as i32).to_string()),
                    _ => Some(format!("{}/{}", self.u32(at)?, self.u32(at + 4)?)),
                }
            })
            .collect();
        Some(numbers.join(", "))
    }

    fn directory(&self, at: usize, group: Group, fields: &mut Vec<Field>) {
        let Some(count) = self.u16(at) else {
            return;
        };
        for index in 0..usize::from(count) {
            let entry = at + 2 + index * 12;
            let Some(tag) = self.u16(entry) else {
                return;
            };
            if group == Group::Image && (tag == EXIF_POINTER || tag == GPS_POINTER) {
                let next = if tag == GPS_POINTER {
                    Group::Gps
                } else {
                    Group::Exif
                };
                if let Some(offset) = self.u32(entry + 8) {
                    self.directory(offset as usize, next, fields);
                }
                continue;
            }
            if let Some(value) = self.value(entry) {
                push(fields, tag_name(group, tag), value);
            }
        }
    }
}

fn tiff(bytes: &[u8], fields: &mut Vec<Field>) {
    let little = match bytes.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return,
    };
    let reader = Tiff { bytes, little };
    if let Some(offset) = reader.u32(4) {
        reader.directory(offset as usize, Group::Image, fields);
    }
}

fn tag_name(group: Group, tag: u16) -> String {
    let name = match (group, tag) {
        (Group::Image, 0x010E) => "Description",
        (Group::Image, 0x010F) => "Camera make",
        (Group::Image, 0x0110) => "Camera model",
        (Group::Image, 0x0112) => "Orientation",
        (Group::Image, 0x0131) => "Software",
        (Group::Image, 0x0132) => "Modified",
        (Group::Image, 0x013B) => "Artist",
        (Group::Image, 0x8298) => "Copyright",
        (Group::Exif, 0x829A) => "Exposure time",
        (Group::Exif, 0x829D) => "F-number",
        (Group::Exif, 0x8827) => "ISO",
        (Group::Exif, 0x9003) => "Taken",
        (Group::Exif, 0x920A) => "Focal length",
        (Group::Exif, 0x9286) => "User comment",
        (Group::Gps, 0x0001) => "GPS latitude ref",
        (Group::Gps, 0x0002) => "GPS latitude",
        (Group::Gps, 0x0003) => "GPS longitude ref",
        (Group::Gps, 0x0004) => "GPS longitude",
        (Group::Gps, 0x0006) => "GPS altitude",
        _ => {
            let prefix = match group {
                Group::Image => "Image",
                Group::Exif => "EXIF",
                Group::Gps => "GPS",
            };
            return format!("{prefix} tag 0x{tag:04X}");
        }
    };
    name.to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
        out
    }

    fn exif() -> Vec<u8> {
        let mut out = b"II*\0\x08\0\0\0\x01\0".to_vec();
        out.extend_from_slice(&[0x10, 0x01, 2, 0, 4, 0, 0, 0]);
        out.extend_from_slice(b"Cam\0");
        out.extend_from_slice(&[0; 4]);
        out
    }

    #[test]
    fn png_text_and_exif_are_listed() {
        let mut file = PNG_SIGNATURE.to_vec();
        file.extend(chunk(b"tEXt", b"Author\0Sam"));
        file.extend(chunk(b"eXIf", &exif()));
        let fields = read(&file);
        assert_eq!(fields[0].name, "Author");
        assert_eq!(fields[0].value, "Sam");
        assert_eq!(fields[1].name, "Camera model");
        assert_eq!(fields[1].value, "Cam");
    }

    #[test]
    fn jpeg_exif_is_listed() {
        let mut body = b"Exif\0\0".to_vec();
        body.extend(exif());
        let mut file = vec![0xFF, 0xD8, 0xFF, 0xE1];
        file.extend_from_slice(&u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        file.extend(body);
        assert_eq!(read(&file)[0].value, "Cam");
    }

    #[test]
    fn broken_input_is_safe() {
        let mut file = PNG_SIGNATURE.to_vec();
        file.extend_from_slice(&[0xFF; 8]);
        assert!(read(&file).is_empty());
        assert!(read(&[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF]).is_empty());
        for length in 0..exif().len() {
            let mut fields = Vec::new();
            tiff(&exif()[..length], &mut fields);
        }
    }
}
