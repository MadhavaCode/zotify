//! AndroidX DataStore's Preferences file (what the Kotlin app saved the login in): a protobuf
//! `PreferenceMap { map<string, Value> preferences = 1; }`. Only string values are used here;
//! entries of other types are kept as they are, so nothing the file holds is lost.

/// One entry: its key and the raw `Value` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub value: Vec<u8>,
}

fn read_varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Reads the fields of one message: (field number, wire type, payload for length-delimited).
fn fields(bytes: &[u8]) -> Option<Vec<(u32, u8, Vec<u8>)>> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < bytes.len() {
        let tag = read_varint(bytes, &mut at)?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 7) as u8;
        match wire {
            0 => {
                let v = read_varint(bytes, &mut at)?;
                let mut raw = Vec::new();
                write_varint(&mut raw, v);
                out.push((field, wire, raw));
            }
            1 => {
                let raw = bytes.get(at..at + 8)?.to_vec();
                at += 8;
                out.push((field, wire, raw));
            }
            2 => {
                let len = read_varint(bytes, &mut at)? as usize;
                let raw = bytes.get(at..at.checked_add(len)?)?.to_vec();
                at += len;
                out.push((field, wire, raw));
            }
            5 => {
                let raw = bytes.get(at..at + 4)?.to_vec();
                at += 4;
                out.push((field, wire, raw));
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Decodes the file. None if it isn't a valid preferences file.
pub fn decode(bytes: &[u8]) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    for (field, wire, payload) in fields(bytes)? {
        if field != 1 || wire != 2 {
            continue;
        }
        let mut key = None;
        let mut value = Vec::new();
        for (f, w, p) in fields(&payload)? {
            match (f, w) {
                (1, 2) => key = Some(String::from_utf8(p).ok()?),
                (2, 2) => value = p,
                _ => {}
            }
        }
        if let Some(key) = key {
            entries.push(Entry { key, value });
        }
    }
    Some(entries)
}

/// The string inside a `Value` message (field 5), if it is one.
pub fn string_value(value: &[u8]) -> Option<String> {
    fields(value)?.into_iter().find(|(f, w, _)| *f == 5 && *w == 2).and_then(|(_, _, p)| String::from_utf8(p).ok())
}

/// A `Value` message holding [text].
pub fn string_message(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, (5 << 3) | 2);
    write_varint(&mut out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
    out
}

/// Encodes [entries] as a preferences file.
pub fn encode(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let mut inner = Vec::new();
        write_varint(&mut inner, (1 << 3) | 2);
        write_varint(&mut inner, entry.key.len() as u64);
        inner.extend_from_slice(entry.key.as_bytes());
        write_varint(&mut inner, (2 << 3) | 2);
        write_varint(&mut inner, entry.value.len() as u64);
        inner.extend_from_slice(&entry.value);
        write_varint(&mut out, (1 << 3) | 2);
        write_varint(&mut out, inner.len() as u64);
        out.extend_from_slice(&inner);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let entries =
            vec![Entry { key: "server_url".into(), value: string_message("http://h:1") }, Entry { key: "username".into(), value: string_message("me") }];
        let bytes = encode(&entries);
        let back = decode(&bytes).unwrap();
        assert_eq!(back, entries);
        assert_eq!(string_value(&back[1].value).as_deref(), Some("me"));
        // A hand-made message: map entry { key "k", value { string "v" } }.
        let raw = [0x0a, 0x08, 0x0a, 0x01, b'k', 0x12, 0x03, 0x2a, 0x01, b'v'];
        let parsed = decode(&raw).unwrap();
        assert_eq!(parsed[0].key, "k");
        assert_eq!(string_value(&parsed[0].value).as_deref(), Some("v"));
        assert_eq!(encode(&parsed), raw);
    }
}
