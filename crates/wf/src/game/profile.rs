//! Profile (profile.h): the game's settings file, the portable equivalent
//! of wf.ini. The same [Section] / Key=Value text, read and written by
//! the game itself instead of GetPrivateProfileString, so it works the
//! same everywhere. Values keep the original's sections and keys. As with
//! WritePrivateProfileString, a write changes its own line only: comments,
//! other lines and text in other encodings (the original's is Shift-JIS)
//! stay byte for byte. As with those calls too, the file is read again
//! before every write, so what others changed in it meanwhile stays, and a
//! UTF-16 file (Notepad's "Unicode") is read and stays one.

use super::text;
use std::path::PathBuf;

/// The byte order of a UTF-16 file.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Utf16 {
    Little,
    Big,
}

#[derive(Default, Debug, Clone)]
pub struct Profile {
    path: Option<PathBuf>,
    /// The file's lines, without their line ends.
    lines: Vec<Vec<u8>>,
    /// The file's line ends are CRLF.
    crlf: bool,
    /// The file is UTF-16 (the lines are then UTF-8).
    utf16: Option<Utf16>,
    section: String,
}

/// The name in a [section] line. As Windows does, what follows the last
/// bracket is ignored.
fn section_name(line: &[u8]) -> Option<&[u8]> {
    let name = line.trim_ascii().strip_prefix(b"[")?;
    let end = name.iter().rposition(|&c| c == b']')?;
    Some(name[..end].trim_ascii())
}

/// A Key=Value line's key, and where its value starts.
fn key(line: &[u8]) -> Option<(&[u8], usize)> {
    if line.trim_ascii_start().starts_with(b";") {
        return None;
    }
    let eq = line.iter().position(|&c| c == b'=')?;
    Some((line[..eq].trim_ascii(), eq + 1))
}

impl Profile {
    /// Profile::Open: uses `path` (created on the first write).
    pub fn open(path: PathBuf) -> Self {
        let mut p = Profile { path: Some(path), ..Default::default() };
        p.reload();
        p
    }

    /// Takes the file as it is now. One that cannot be read stays as last
    /// read, unless it is gone.
    fn reload(&mut self) {
        let Some(path) = &self.path else { return };
        match wf_engine::fs::read(path) {
            Ok(text) => self.parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.parse(b""),
            Err(e) => crate::log::warn(&format!("cannot read {}: {e}", path.display())),
        }
    }

    fn parse(&mut self, text: &[u8]) {
        self.utf16 = match text {
            [0xff, 0xfe, ..] => Some(Utf16::Little),
            [0xfe, 0xff, ..] => Some(Utf16::Big),
            _ => None,
        };
        let decoded;
        let text = match self.utf16 {
            None => text,
            Some(order) => {
                let unit = |&b: &[u8; 2]| match order {
                    Utf16::Little => u16::from_le_bytes(b),
                    Utf16::Big => u16::from_be_bytes(b),
                };
                let units: Vec<u16> = text[2..].as_chunks().0.iter().map(unit).collect();
                decoded = String::from_utf16_lossy(&units);
                decoded.as_bytes()
            }
        };
        self.crlf = text.windows(2).any(|w| w == b"\r\n");
        self.lines = text.split(|&c| c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l).to_vec()).collect();
        // What follows the last line end, not a line.
        if self.lines.last().is_some_and(|l| l.is_empty()) {
            self.lines.pop();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let end: &[u8] = if self.crlf { b"\r\n" } else { b"\n" };
        let mut out = Vec::new();
        for line in &self.lines {
            out.extend_from_slice(line);
            out.extend_from_slice(end);
        }
        if let Some(order) = self.utf16 {
            let text = String::from_utf8_lossy(&out);
            let units = std::iter::once(0xfeff).chain(text.encode_utf16());
            out = match order {
                Utf16::Little => units.flat_map(u16::to_le_bytes).collect(),
                Utf16::Big => units.flat_map(u16::to_be_bytes).collect(),
            };
        }
        if let Err(e) = wf_engine::fs::write(path, out) {
            crate::log::warn(&format!("cannot write {}: {e}", path.display()));
        }
    }

    /// The lines of the selected section (the first of its name), without
    /// its [section] line.
    fn section_lines(&self) -> Option<std::ops::Range<usize>> {
        let named = |l: &Vec<u8>| section_name(l).is_some_and(|n| n.eq_ignore_ascii_case(self.section.as_bytes()));
        let start = self.lines.iter().position(named)? + 1;
        let len = self.lines[start..].iter().position(|l| section_name(l).is_some());
        Some(start..len.map_or(self.lines.len(), |n| start + n))
    }

    /// `name`'s line in the section `range`, and where its value starts.
    fn find(&self, range: std::ops::Range<usize>, name: &str) -> Option<(usize, usize)> {
        range.into_iter().find_map(|i| {
            let (k, value) = key(&self.lines[i])?;
            k.eq_ignore_ascii_case(name.as_bytes()).then_some((i, value))
        })
    }

    /// Selects the [section] later reads and writes use, of the file as it
    /// is now.
    pub fn set_section(&mut self, section: &str) {
        self.reload();
        self.section = section.to_string();
    }

    /// GetPrivateProfileString: section and key names ignore case, and
    /// quotes around the value are dropped.
    fn get(&self, key: &str) -> Option<String> {
        Some(String::from_utf8_lossy(self.get_bytes(key)?).into_owned())
    }

    /// The value as the file has it (the original's text is Shift-JIS).
    fn get_bytes(&self, key: &str) -> Option<&[u8]> {
        if self.path.is_none() || self.section.is_empty() {
            return None;
        }
        let (line, value) = self.find(self.section_lines()?, key)?;
        let mut v = self.lines[line][value..].trim_ascii();
        if let [q @ (b'"' | b'\''), inner @ .., end] = v
            && q == end
        {
            v = inner;
        }
        Some(v)
    }

    /// The value in Shift-JIS, as the original gets it.
    pub fn get_ansi(&self, key: &str) -> Option<Vec<u8>> {
        let v = self.get_bytes(key)?;
        Some(if self.utf16.is_some() { text::ansi(&String::from_utf8_lossy(v)) } else { v.to_vec() })
    }

    pub fn get_string(&self, key: &str, def: &str) -> String {
        self.get(key).unwrap_or_else(|| def.to_string())
    }

    /// GetInt: any base strtol takes (0x.., 0..), else `def`.
    pub fn get_int(&self, key: &str, def: i32) -> i32 {
        match self.get(key) {
            Some(v) if !v.is_empty() => strtol(&v),
            _ => def,
        }
    }

    /// GetBool: anything but "0" is set.
    pub fn get_bool(&self, key: &str, def: bool) -> bool {
        match self.get(key) {
            Some(v) if !v.is_empty() => !v.starts_with('0'),
            _ => def,
        }
    }

    /// WritePrivateProfileString (written through at once).
    pub fn write_string(&mut self, key: &str, value: &str) {
        if self.path.is_none() || self.section.is_empty() {
            return;
        }
        self.reload();
        let range = self.section_lines().unwrap_or_else(|| {
            self.lines.push(format!("[{}]", self.section).into_bytes());
            self.lines.len()..self.lines.len()
        });
        if let Some((line, at)) = self.find(range.clone(), key) {
            self.lines[line].truncate(at);
            self.lines[line].extend_from_slice(value.as_bytes());
        } else {
            // After the section's last line, before the blank ones.
            let used = self.lines[range.clone()].iter().rposition(|l| !l.trim_ascii().is_empty());
            let at = range.start + used.map_or(0, |n| n + 1);
            self.lines.insert(at, format!("{key}={value}").into_bytes());
        }
        self.save();
    }

    pub fn write_int(&mut self, key: &str, value: i32) {
        self.write_string(key, &value.to_string());
    }

    pub fn write_bool(&mut self, key: &str, value: bool) {
        self.write_string(key, if value { "1" } else { "0" });
    }
}

/// The numbers of sscanf's "%d %d ...": stops at the first thing that is
/// no number, and wraps at 32 bits.
pub fn scan_ints(mut s: &[u8]) -> impl Iterator<Item = i32> + '_ {
    std::iter::from_fn(move || {
        // isspace, which includes the vertical tab.
        while let [b' ' | b'\t'..=b'\r', rest @ ..] = s {
            s = rest;
        }
        let (neg, digits) = match s {
            [b'-', rest @ ..] => (true, rest),
            [b'+', rest @ ..] => (false, rest),
            _ => (false, s),
        };
        let n = digits.iter().take_while(|c| c.is_ascii_digit()).count();
        s = &digits[n..];
        if n == 0 {
            s = &[];
            return None;
        }
        let v = digits[..n].iter().fold(0i32, |v, c| v.wrapping_mul(10).wrapping_add((c - b'0') as i32));
        Some(if neg { v.wrapping_neg() } else { v })
    })
}

/// strtol(s, NULL, 0): leading sign, 0x hex, 0 octal, stops at junk.
fn strtol(s: &str) -> i32 {
    let s = s.trim_start();
    let (neg, s) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let (radix, digits) = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (16, h)
    } else if s.len() > 1 && s.starts_with('0') {
        (8, &s[1..])
    } else {
        (10, s)
    };
    let mut v: i64 = 0;
    for c in digits.chars() {
        let Some(d) = c.to_digit(radix) else { break };
        v = (v * radix as i64 + d as i64).min(i64::from(u32::MAX) + 1);
    }
    let v = if neg { -v } else { v };
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile that read `text`, with no file behind it.
    fn with_text(text: &[u8]) -> Profile {
        let mut p = Profile { path: Some("wf.ini".into()), ..Default::default() };
        p.parse(text);
        p
    }

    #[test]
    fn numbers_as_sscanf_reads_them() {
        let read = |s: &str| scan_ints(s.as_bytes()).collect::<Vec<_>>();
        assert_eq!(read(" 7\t-8 +9"), [7, -8, 9]);
        assert_eq!(read("junk 2 2"), [0i32; 0]);
        assert_eq!(read("7,8,9"), [7]);
        assert_eq!(read("0x10 1 1"), [0]);
        assert_eq!(read("4294967297"), [1]);
    }

    /// A file of its own for one test.
    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("wf-profile-{name}-{}.ini", std::process::id()))
    }

    #[test]
    fn keeps_what_others_wrote_meanwhile() {
        let path = temp("live");
        std::fs::write(&path, "[Option]\nBGMVolume=3\n[Score]\nNote=old\n").unwrap();
        let mut p = Profile::open(path.clone());
        p.set_section("Option");
        std::fs::write(&path, "[Option]\nBGMVolume=4\n[Score]\nNote=new\n").unwrap();
        p.write_int("SEVolume", 5);
        let got = std::fs::read_to_string(&path).unwrap();
        assert_eq!(got, "[Option]\nBGMVolume=4\nSEVolume=5\n[Score]\nNote=new\n");
        // Gone: a new file with what is written.
        std::fs::remove_file(&path).unwrap();
        p.write_int("SEVolume", 6);
        let got = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(got, "[Option]\nSEVolume=6\n");
    }

    #[test]
    fn a_utf16_file_is_read_and_stays_one() {
        let path = temp("utf16");
        let file = |volume: &str, le: bool| -> Vec<u8> {
            let text = format!("\u{feff}; \u{97f3}\u{91cf} \u{1f680}\r\n[Option]\r\nBGMVolume={volume}\r\n");
            text.encode_utf16().flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() }).collect()
        };
        for le in [true, false] {
            std::fs::write(&path, file("3", le)).unwrap();
            let mut p = Profile::open(path.clone());
            p.set_section("Option");
            assert_eq!(p.get_int("BGMVolume", 8), 3);
            p.write_int("BGMVolume", 5);
            assert_eq!(std::fs::read(&path).unwrap(), file("5", le));
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn quotes_around_a_value_are_dropped() {
        let mut p = with_text(b"[Option]\nA=\"5\"\nB='0'\nC=\"x\nD=\"\nE=\"\"\n");
        p.section = "Option".into();
        assert_eq!(p.get_int("A", 9), 5);
        assert!(!p.get_bool("B", true));
        assert_eq!((p.get_string("C", ""), p.get_string("D", "")), ("\"x".into(), "\"".into()));
        assert_eq!(p.get_int("E", 9), 9);
    }

    #[test]
    fn text_after_a_section_name_is_ignored() {
        let mut p = with_text(b"[Option] ; my settings\nBGMVolume=3\n[Other]x\nBGMVolume=4\n[open\nSEVolume=2\n");
        p.section = "Option".into();
        assert_eq!(p.get_int("BGMVolume", 8), 3);
        assert_eq!(p.get_int("SEVolume", 8), 8);
        p.section = "Other".into();
        assert_eq!(p.get_int("SEVolume", 8), 2);
    }

    #[test]
    fn reads_and_writes_sections() {
        let dir = std::env::temp_dir().join(format!("wf-profile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wf.ini");
        std::fs::write(&path, "[Option]\nBGMVolume=3\nRecAllStage=1\n[Other]\nX=0x10\n").unwrap();
        let mut p = Profile::open(path.clone());
        p.set_section("option");
        assert_eq!(p.get_int("bgmvolume", 8), 3);
        assert_eq!(p.get_int("SEVolume", 8), 8);
        assert!(p.get_bool("RecAllStage", false));
        p.set_section("Other");
        assert_eq!(p.get_int("X", 0), 16);
        p.set_section("Option");
        p.write_int("SEVolume", 5);
        let again = Profile::open(path);
        let mut again = again;
        again.set_section("Option");
        assert_eq!(again.get_int("SEVolume", 8), 5);
        assert_eq!(again.get_int("BGMVolume", 8), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A write changes its own line only: the original's Shift-JIS names,
    /// comments, blank lines and CRLF stay.
    #[test]
    fn keeps_the_rest_of_the_file() {
        let path = temp("keep");
        let pad = b"\x83Q\x81[\x83\x80\x83p\x83b\x83h=0 1 2\r\n";
        let file = |volume: &str, new: &str| {
            let mut f = format!("; notes = mine\r\n[Option]\r\nBGMVolume = {volume}\r\n{new}\r\n[TriggerMap]\r\n").into_bytes();
            f.extend_from_slice(pad);
            f.extend_from_slice(b"loose line\r\n");
            f
        };
        std::fs::write(&path, file("3", "")).unwrap();
        let mut p = Profile::open(path.clone());
        p.set_section("Option");
        assert_eq!(p.get_int("BGMVolume", 8), 3);
        p.write_int("bgmvolume", 5);
        p.write_int("SEVolume", 7);
        let got = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let want = file("5", "SEVolume=7\r\n");
        // The value is written right after the '='.
        let want = String::from_utf8_lossy(&want).replace("BGMVolume = 5", "BGMVolume =5");
        assert_eq!(String::from_utf8_lossy(&got), want);
        assert!(got.windows(pad.len()).any(|w| w == pad));
    }

    #[test]
    fn strtol_bases() {
        assert_eq!(strtol("12abc"), 12);
        assert_eq!(strtol("-7"), -7);
        assert_eq!(strtol("010"), 8);
        assert_eq!(strtol("0x1F"), 31);
    }
}
