use std::io::{Seek, SeekFrom, Write};

const SECTOR_SIZE: usize = 512;

/// The ROM's BOOT command reads LBA 0-59 into `$0800-$7FFF` and jumps to
/// `$0800`; WBOOT writes that memory range back to LBA 0-59.
pub const BOOT_LOAD_ADDR: u32 = 0x0800;
pub const BOOT_END_ADDR: u32 = 0x8000;

/// Raw flat disk image for XT-IDE sector transfers.
///
/// The whole image is held in memory. With write-back on (see
/// `set_write_back`), every sector the guest writes is also written to the
/// backing file at once, so saved files survive the emulator exiting -- as
/// on the real CF card. Write-back is off by default so tests that load the
/// shipped DOS65_6502PC.IMG can never modify it.
pub struct DiskImage {
    data: Vec<u8>,
    path: Option<String>,
    write_back: bool,
}

impl DiskImage {
    /// Load a flat binary disk image from a file.
    pub fn load(path: &str) -> std::io::Result<Self> {
        let data = std::fs::read(path)?;
        Ok(DiskImage { data, path: Some(path.to_string()), write_back: false })
    }

    /// Create an empty (zero-filled) image of the given sector count.
    pub fn blank(sectors: u32) -> Self {
        DiskImage {
            data: vec![0u8; sectors as usize * SECTOR_SIZE],
            path: None,
            write_back: false,
        }
    }

    /// Persist each written sector to the backing file immediately.
    /// No effect for an image without a file.
    pub fn set_write_back(&mut self, on: bool) {
        self.write_back = on;
    }

    pub fn write_back(&self) -> bool {
        self.write_back && self.path.is_some()
    }

    /// Read one 512-byte sector by LBA index.
    pub fn read_sector(&self, lba: u32) -> [u8; 512] {
        let offset = lba as usize * SECTOR_SIZE;
        let mut sector = [0u8; 512];
        if offset + SECTOR_SIZE <= self.data.len() {
            sector.copy_from_slice(&self.data[offset..offset + SECTOR_SIZE]);
        }
        sector
    }

    /// Write one 512-byte sector, and to the backing file when write-back
    /// is on. A failed file write is reported on stderr; the in-memory copy
    /// is still updated so the running guest sees consistent data.
    pub fn write_sector(&mut self, lba: u32, data: &[u8; 512]) {
        let offset = lba as usize * SECTOR_SIZE;
        if offset + SECTOR_SIZE > self.data.len() {
            self.data.resize(offset + SECTOR_SIZE, 0);
        }
        self.data[offset..offset + SECTOR_SIZE].copy_from_slice(data);
        if self.write_back {
            if let Some(p) = &self.path {
                if let Err(e) = write_at(p, offset as u64, data) {
                    // \r\n: the console may be in raw mode.
                    eprint!("Disk: ERROR writing LBA {lba} to {p}: {e}\r\n");
                }
            }
        }
    }

    /// Write the whole in-memory image to the backing file, if one is set.
    pub fn flush(&self) -> std::io::Result<()> {
        if let Some(ref p) = self.path {
            std::fs::write(p, &self.data)?;
        }
        Ok(())
    }

    pub fn sector_count(&self) -> u32 {
        (self.data.len() / SECTOR_SIZE) as u32
    }

    /// Put a boot image (S-records for `$0800-$7FFF`, e.g. `pcdos65.s19`)
    /// into the boot region, as loading it and running WBOOT does on the
    /// real machine. Only the in-memory copy changes: the image file is not
    /// touched, even with write-back on. Bytes the S-records don't cover
    /// keep their old contents. Returns the number of bytes placed.
    pub fn install_boot_image(&mut self, srec_text: &str) -> Result<usize, String> {
        let bytes = parse_srec(srec_text)?;
        let mut placed = 0;
        for (addr, val) in bytes {
            if !(BOOT_LOAD_ADDR..BOOT_END_ADDR).contains(&addr) {
                return Err(format!("address ${addr:04X} is outside the boot region $0800-$7FFF"));
            }
            let offset = (addr - BOOT_LOAD_ADDR) as usize;
            if offset >= self.data.len() {
                return Err("disk image is smaller than the boot region".to_string());
            }
            self.data[offset] = val;
            placed += 1;
        }
        Ok(placed)
    }
}

/// Parse Motorola S-records (S1/S2/S3 data records; others ignored) into
/// `(address, byte)` pairs, checking each record's checksum.
pub fn parse_srec(text: &str) -> Result<Vec<(u32, u8)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let bad = |why: &str| format!("S-record line {}: {why}", n + 1);
        if !line.starts_with('S') || line.len() < 2 {
            return Err(bad("not an S-record"));
        }
        let addr_len = match &line[1..2] {
            "1" => 2,
            "2" => 3,
            "3" => 4,
            // Header, count and start records -- including the bare "S9"
            // the firmware Makefile appends -- carry no data.
            _ => continue,
        };
        if line.len() < 4 {
            return Err(bad("data record too short"));
        }
        let hex = &line[2..];
        if hex.len() % 2 != 0 {
            return Err(bad("odd number of hex digits"));
        }
        let raw: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16))
            .collect::<Result<_, _>>()
            .map_err(|_| bad("bad hex digit"))?;
        let count = raw[0] as usize;
        if raw.len() != count + 1 || count < addr_len + 1 {
            return Err(bad("length does not match its count byte"));
        }
        let sum = raw.iter().fold(0u8, |s, b| s.wrapping_add(*b));
        if sum != 0xFF {
            return Err(bad("checksum mismatch"));
        }
        let addr = raw[1..=addr_len].iter().fold(0u32, |a, b| (a << 8) | *b as u32);
        for (i, b) in raw[1 + addr_len..count].iter().enumerate() {
            out.push((addr + i as u32, *b));
        }
    }
    Ok(out)
}

fn write_at(path: &str, offset: u64, data: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srec_records_parse_and_checksums_are_checked() {
        // $0800: 48 8A (count 05, sum of 05 08 00 48 8A = $DF, checksum $20).
        let bytes = parse_srec("S0030000FC\nS1050800488A20\nS9030000FC\n").unwrap();
        assert_eq!(bytes, vec![(0x0800, 0x48), (0x0801, 0x8A)]);
        // The firmware Makefile ends pcdos65.s19 with a bare "S9".
        assert_eq!(parse_srec("S1050800488A20\nS9\n").unwrap().len(), 2);
        assert!(parse_srec("S1050800488A21").is_err(), "bad checksum");
        assert!(parse_srec("S10508004").is_err(), "truncated");
    }

    #[test]
    fn boot_image_lands_where_the_rom_boot_loader_puts_it() {
        let mut disk = DiskImage::blank(100);
        disk.install_boot_image("S1050800488A20\n").unwrap();
        // $0800 is the first byte of LBA 0.
        assert_eq!(&disk.read_sector(0)[..2], &[0x48, 0x8A]);
        assert!(disk.install_boot_image("S1058000488A20\n").is_err(), "outside $0800-$7FFF");
    }

    /// The repo's pcdos65.s19 carries the current driver: the loader copies
    /// staged $4000 to task 1 $C000, and the dispatcher's table follows its
    /// 27 bytes of code. Function 20 (FC_CHRIN) must be KBD_GETKEY and 37-39
    /// the video console calls, per dos65drv.lst.
    #[test]
    fn repo_boot_image_dispatch_table_matches_driver_listing() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/disk_image/pcdos65.s19");
        let Ok(text) = std::fs::read_to_string(path) else {
            eprintln!("skipping: {path} not present");
            return;
        };
        let mut disk = DiskImage::blank(60);
        disk.install_boot_image(&text).unwrap();
        let entry = |f: usize| -> u16 {
            let off = (0x4000 - BOOT_LOAD_ADDR as usize) + 0x1B + f * 2;
            let s = disk.read_sector((off / 512) as u32);
            let s2 = disk.read_sector(((off + 1) / 512) as u32);
            u16::from_le_bytes([s[off % 512], s2[(off + 1) % 512]])
        };
        assert_eq!(entry(20), 0xCC22, "FC_CHRIN -> KBD_GETKEY");
        assert_eq!(entry(19), 0xD2CB, "WRVID");
        assert_eq!(entry(37), 0xD2C3, "SETXY");
        assert_eq!(entry(38), 0xD279, "CLEARSCREEN");
        assert_eq!(entry(39), 0xD2BC, "SETCOLOR");
    }
}
