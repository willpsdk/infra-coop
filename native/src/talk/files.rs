//! Reads the game's files the way the game finds them: loose ones first, then
//! what the map carries with it, then the game's archives.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

// Where a file is inside a larger one, after a few bytes kept in the index.
#[derive(Clone)]
struct Place {
    archive: usize,
    start: u64,
    length: usize,
    ahead: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct Files {
    folders: Vec<PathBuf>,
    archives: Vec<PathBuf>,
    places: HashMap<String, Place>,
}

/// A file, or the part of an archive that is one.
pub(crate) struct Part {
    file: File,
    start: u64,
    pub length: usize,
}

impl Part {
    pub fn read(&mut self, at: usize, length: usize) -> Option<Vec<u8>> {
        if at.checked_add(length)? > self.length {
            return None;
        }
        self.file
            .seek(SeekFrom::Start(self.start + at as u64))
            .ok()?;
        let mut data = vec![0; length];
        self.file.read_exact(&mut data).ok()?;
        Some(data)
    }
}

pub(crate) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

pub(crate) fn i32_at(data: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

pub(crate) fn f32_at(data: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn word<'a>(data: &'a [u8], at: &mut usize) -> Option<&'a str> {
    let rest = data.get(*at..)?;
    let end = rest.iter().position(|&byte| byte == 0)?;
    *at += end + 1;
    std::str::from_utf8(&rest[..end]).ok()
}

impl Files {
    // Only files with these endings are looked up in the archives.
    pub fn open(folders: Vec<PathBuf>, endings: &[&str]) -> Self {
        let mut files = Self {
            folders,
            ..Self::default()
        };
        for folder in files.folders.clone() {
            let Ok(list) = std::fs::read_dir(&folder) else {
                continue;
            };
            let mut found: Vec<PathBuf> = list
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.to_string_lossy().ends_with("_dir.vpk"))
                .collect();
            found.sort();
            for path in found {
                files.index(&path, endings);
            }
        }
        files
    }

    fn index(&mut self, path: &Path, endings: &[&str]) -> Option<()> {
        let data = std::fs::read(path).ok()?;
        if i32_at(&data, 0)? as u32 != 0x55AA_1234 {
            return None;
        }
        let head = if i32_at(&data, 4)? == 2 { 28 } else { 12 };
        let own = (head + i32_at(&data, 8)? as usize) as u64;
        let name = path.to_string_lossy().into_owned();
        let stem = name.strip_suffix("_dir.vpk")?;
        // Its parts are numbered, and the index can hold files as well.
        let first = self.archives.len();
        self.archives.push(path.to_path_buf());
        let mut at = head;
        loop {
            let ending = word(&data, &mut at)?;
            if ending.is_empty() {
                return Some(());
            }
            let wanted = endings.contains(&ending);
            loop {
                let folder = word(&data, &mut at)?;
                if folder.is_empty() {
                    break;
                }
                loop {
                    let file = word(&data, &mut at)?;
                    if file.is_empty() {
                        break;
                    }
                    let ahead = usize::from(u16_at(&data, at + 4)?);
                    let part = usize::from(u16_at(&data, at + 6)?);
                    let start = i32_at(&data, at + 8)? as u32;
                    let length = i32_at(&data, at + 12)? as u32 as usize;
                    at += 18;
                    if wanted {
                        let archive = if part == 0x7FFF { 0 } else { part + 1 };
                        while self.archives.len() <= first + archive {
                            let next = self.archives.len() - first - 1;
                            self.archives.push(format!("{stem}_{next:03}.vpk").into());
                        }
                        let base = if part == 0x7FFF { own } else { 0 };
                        let key = format!("{folder}/{file}.{ending}").to_ascii_lowercase();
                        self.places.entry(key).or_insert_with(|| Place {
                            archive: first + archive,
                            start: base + u64::from(start),
                            length,
                            ahead: data.get(at..at + ahead).unwrap_or_default().to_vec(),
                        });
                    }
                    at += ahead;
                }
            }
        }
    }

    pub fn part(&self, name: &str) -> Option<Part> {
        let name = name.replace('\\', "/").to_ascii_lowercase();
        for folder in &self.folders {
            if let Ok(file) = File::open(folder.join(&name)) {
                let length = file.metadata().ok()?.len() as usize;
                return Some(Part {
                    file,
                    start: 0,
                    length,
                });
            }
        }
        let place = self
            .places
            .get(&name)
            .filter(|place| place.ahead.is_empty())?;
        Some(Part {
            file: File::open(&self.archives[place.archive]).ok()?,
            start: place.start,
            length: place.length,
        })
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(mut part) = self.part(name) {
            let length = part.length;
            return part.read(0, length);
        }
        let place = self
            .places
            .get(&name.replace('\\', "/").to_ascii_lowercase())?;
        let mut data = place.ahead.clone();
        if place.length > 0 {
            let mut part = Part {
                file: File::open(&self.archives[place.archive]).ok()?,
                start: place.start,
                length: place.length,
            };
            data.extend(part.read(0, place.length)?);
        }
        Some(data)
    }

    // What a map carries with it is a plain zip archive at its end.
    pub fn carried(&mut self, map: &Part, path: &str, at: usize, length: usize, endings: &[&str]) {
        let _ = self.carry(map, path, at, length, endings);
    }

    fn carry(
        &mut self,
        map: &Part,
        path: &str,
        at: usize,
        length: usize,
        endings: &[&str],
    ) -> Option<()> {
        let mut file = map.file.try_clone().ok()?;
        let start = map.start + at as u64;
        let mut read = |from: u64, count: usize| {
            file.seek(SeekFrom::Start(start + from)).ok()?;
            let mut data = vec![0; count];
            file.read_exact(&mut data).ok()?;
            Some(data)
        };
        let tail = length.min(66_000);
        let end = read((length - tail) as u64, tail)?;
        let mark = end.windows(4).rposition(|bytes| bytes == b"PK\x05\x06")?;
        let (size, first) = (i32_at(&end, mark + 12)?, i32_at(&end, mark + 16)?);
        let list = read(u64::from(first as u32), size as usize)?;
        let archive = self.archives.len();
        // The archive the map is in, or the map itself.
        let holder = self
            .places
            .get(&path.to_ascii_lowercase())
            .filter(|_| map.start != 0)
            .map(|place| self.archives[place.archive].clone())
            .or_else(|| {
                let mut loose = self.folders.iter().map(|folder| folder.join(path));
                loose.find(|path| path.is_file())
            })?;
        self.archives.push(holder);
        let mut at = 0;
        while list.get(at..at + 4) == Some(b"PK\x01\x02") {
            let packed = u16_at(&list, at + 10)? != 0;
            let length = i32_at(&list, at + 20)? as usize;
            let [name, more, note] =
                [28, 30, 32].map(|k| u16_at(&list, at + k).map_or(0, usize::from));
            let from = u64::from(i32_at(&list, at + 42)? as u32);
            let file = String::from_utf8_lossy(list.get(at + 46..at + 46 + name)?).to_lowercase();
            at += 46 + name + more + note;
            if packed
                || !endings
                    .iter()
                    .any(|ending| file.ends_with(&format!(".{ending}")))
            {
                continue;
            }
            let head = read(from, 30)?;
            let skip = 30 + u64::from(u16_at(&head, 26)?) + u64::from(u16_at(&head, 28)?);
            let place = Place {
                archive,
                start: start + from + skip,
                length,
                ahead: Vec::new(),
            };
            self.places.insert(file.replace('\\', "/"), place);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("infra_mp_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn an_archive_gives_its_files() {
        let folder = folder("files");
        let mut index = Vec::new();
        let entry = |archive: u16, start: u32, length: u32, ahead: &[u8]| {
            let mut data = vec![0; 4];
            data.extend((ahead.len() as u16).to_le_bytes());
            data.extend(archive.to_le_bytes());
            data.extend(start.to_le_bytes());
            data.extend(length.to_le_bytes());
            data.extend([0xFF, 0xFF]);
            data.extend(ahead);
            data
        };
        index.extend(b"phy\0models/a\0one\0");
        index.extend(entry(1, 2, 3, b""));
        index.extend(b"two\0");
        index.extend(entry(0, 0, 0, b"xyz"));
        index.extend(b"\0\0txt\0a\0b\0");
        index.extend(entry(0, 0, 1, b""));
        index.extend(b"\0\0\0");
        let mut data = Vec::new();
        for value in [0x55AA_1234u32, 1, index.len() as u32] {
            data.extend(value.to_le_bytes());
        }
        data.extend(index);
        std::fs::write(folder.join("pak_dir.vpk"), data).unwrap();
        std::fs::write(folder.join("pak_001.vpk"), b"..abc..").unwrap();
        std::fs::write(folder.join("loose.phy"), b"loose").unwrap();
        let files = Files::open(vec![folder.clone()], &["phy"]);
        assert_eq!(files.read("models\\A/one.phy").unwrap(), b"abc");
        assert_eq!(files.read("models/a/two.phy").unwrap(), b"xyz");
        assert_eq!(files.read("loose.phy").unwrap(), b"loose");
        assert!(files.read("a/b.txt").is_none());
        let mut part = files.part("models/a/one.phy").unwrap();
        assert_eq!(part.read(1, 2).unwrap(), b"bc");
        assert!(part.read(2, 2).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
