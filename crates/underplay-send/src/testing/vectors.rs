use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub(crate) struct Block {
    pub(crate) line: usize,
    pub(crate) entries: Vec<(String, String)>,
}

impl Block {
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
    pub(crate) fn str(&self, key: &str) -> &str {
        self.get(key)
            .unwrap_or_else(|| panic!("vector block at line {}: missing key {key:?}", self.line))
    }
    pub(crate) fn hex(&self, key: &str) -> Vec<u8> {
        decode(self.str(key))
            .unwrap_or_else(|e| panic!("vector block at line {}: key {key:?}: {e}", self.line))
    }
    pub(crate) fn parse<T: std::str::FromStr>(&self, key: &str) -> T {
        self.str(key)
            .parse()
            .unwrap_or_else(|_| panic!("vector block at line {}: bad value for {key:?}", self.line))
    }
    pub(crate) fn name(&self) -> String {
        self.get("name")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("line {}", self.line))
    }
}

pub(crate) fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cur = Block::default();
    for (idx, raw) in text.lines().enumerate() {
        let lineno = idx + 1;
        if raw.trim().is_empty() {
            if !cur.entries.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if raw.trim_start().starts_with('#') {
            continue;
        }
        if raw.starts_with(char::is_whitespace) {
            let (_, v) = cur
                .entries
                .last_mut()
                .unwrap_or_else(|| panic!("vectors line {lineno}: continuation without key"));
            v.push_str(raw.trim());
            continue;
        }
        let (k, v) = raw
            .split_once('=')
            .unwrap_or_else(|| panic!("vectors line {lineno}: expected 'key = value'"));
        if cur.entries.is_empty() {
            cur.line = lineno;
        }
        cur.entries.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    if !cur.entries.is_empty() {
        blocks.push(cur);
    }
    blocks
}
pub(crate) fn path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}
pub(crate) fn load(rel: &str) -> Vec<Block> {
    let p = path("tests/vectors").join(rel);
    let text = std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("cannot read vectors {}: {e}", p.display()));
    parse(&text)
}
pub(crate) fn fixture(rel: &str) -> Vec<u8> {
    let p = path("tests/fixtures").join(rel);
    std::fs::read(&p).unwrap_or_else(|e| panic!("cannot read fixture {}: {e}", p.display()))
}

pub(crate) fn decode(text: &str) -> Result<Vec<u8>, std::num::ParseIntError> {
    let digits: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let byte = |pair: &[char]| u8::from_str_radix(&pair.iter().collect::<String>(), 16);
    digits.chunks(2).map(byte).collect()
}

pub(crate) fn captured_packets() -> Vec<(std::net::IpAddr, Vec<u8>)> {
    let text = String::from_utf8(fixture("net/lan-airplay.txt")).unwrap();
    let blocks = parse(&text);
    blocks
        .iter()
        .map(|b| (b.parse("from"), b.hex("msg")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks() {
        let blocks = parse("# header\nname = one\nkey = 00 01\n  02\n\n\nname = two\nv = 5\n");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].hex("key"), [0, 1, 2]);
        assert_eq!(blocks[0].line, 2);
        assert_eq!(blocks[1].name(), "two");
        assert_eq!(blocks[1].parse::<u32>("v"), 5);
    }

    #[test]
    fn sample_file() {
        let blocks = load("sample.txt");
        assert_eq!(blocks[0].hex("data"), b"tvpipe");
    }
}
