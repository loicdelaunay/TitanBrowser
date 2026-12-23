//! Vidéo MJPEG dans un fichier AVI : une suite d'images JPEG, sans encodeur.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

/// Images par seconde du fichier.
const RATE: u32 = 25;
/// Au-delà, beaucoup de lecteurs refusent un AVI simple.
const MAX_SIZE: u32 = 2_000_000_000;
const KEY_FRAME: u32 = 0x10;

pub struct Avi {
    out: BufWriter<File>,
    /// Position et taille de chaque image, pour l'index final.
    index: Vec<(u32, u32)>,
    /// Octets écrits après l'en-tête.
    written: u32,
    last: Vec<u8>,
}

impl Avi {
    pub fn new(file: File) -> std::io::Result<Self> {
        let mut out = BufWriter::new(file);
        // La place de l'en-tête, écrit à la fin quand tout est connu.
        out.write_all(&header((0, 0), 0, 0))?;
        Ok(Self { out, index: Vec::new(), written: 0, last: Vec::new() })
    }

    /// Ajoute une image affichée `time` secondes après la première. Les images
    /// arrivent quand la page change : entre-temps, la précédente reste.
    pub fn add(&mut self, time: f64, jpeg: Vec<u8>) -> std::io::Result<()> {
        self.hold_until(time)?;
        // Deux images pour le même instant : la première est déjà écrite.
        self.write(&jpeg)?;
        self.last = jpeg;
        Ok(())
    }

    fn hold_until(&mut self, time: f64) -> std::io::Result<()> {
        // Une image vide veut dire « la même que la précédente ».
        while !self.index.is_empty() && (self.index.len() as f64) < time * f64::from(RATE) {
            self.write(&[])?;
        }
        Ok(())
    }

    fn write(&mut self, jpeg: &[u8]) -> std::io::Result<()> {
        if self.written + jpeg.len() as u32 > MAX_SIZE {
            return Ok(());
        }
        let size = jpeg.len() as u32;
        self.index.push((self.written + 4, size));
        self.out.write_all(b"00dc")?;
        self.out.write_all(&size.to_le_bytes())?;
        self.out.write_all(jpeg)?;
        // Les blocs commencent à une position paire.
        self.out.write_all(&[0][..jpeg.len() % 2])?;
        self.written += 8 + size + size % 2;
        Ok(())
    }

    /// Termine le fichier après `duration` secondes ; rend le nombre d'images.
    pub fn finish(mut self, duration: f64) -> std::io::Result<usize> {
        self.hold_until(duration)?;
        let last = std::mem::take(&mut self.last);
        if !last.is_empty() {
            // Une vraie image à la fin : certains lecteurs s'arrêtent à la dernière.
            self.write(&last)?;
        }
        self.out.write_all(b"idx1")?;
        self.out.write_all(&(self.index.len() as u32 * 16).to_le_bytes())?;
        for (offset, size) in &self.index {
            let flags = if *size > 0 { KEY_FRAME } else { 0 };
            self.out.write_all(b"00dc")?;
            for value in [flags, *offset, *size] {
                self.out.write_all(&value.to_le_bytes())?;
            }
        }
        self.out.seek(SeekFrom::Start(0))?;
        self.out.write_all(&header(dimensions(&last).unwrap_or((640, 480)), self.index.len() as u32, self.written))?;
        self.out.flush()?;
        Ok(self.index.len())
    }
}

/// En-tête, de taille fixe : fichier, flux vidéo, début de la liste d'images.
fn header((width, height): (u32, u32), frames: u32, written: u32) -> Vec<u8> {
    let list = |kind: &[u8; 4], content: Vec<u8>| {
        let mut bytes = b"LIST".to_vec();
        bytes.extend((content.len() as u32 + 4).to_le_bytes());
        bytes.extend(kind);
        bytes.extend(content);
        bytes
    };
    let block = |kind: &[u8; 4], content: Vec<u8>| {
        let mut bytes = kind.to_vec();
        bytes.extend((content.len() as u32).to_le_bytes());
        bytes.extend(content);
        bytes
    };
    let words = |values: &[u32]| values.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>();
    let largest = width * height * 3;

    // AVIH : durée d'une image (µs), débit, alignement, « a un index », images,
    // …, flux, tampon, taille, quatre mots réservés.
    let main = words(&[1_000_000 / RATE, 0, 0, 0x10, frames, 0, 1, largest, width, height, 0, 0, 0, 0]);
    // STRH : échelle et cadence, début, durée, tampon, qualité, puis le cadre.
    let mut stream = b"vidsMJPG".to_vec();
    stream.extend(words(&[0, 0, 0, 1, RATE, 0, frames, largest, u32::MAX, 0]));
    stream.extend([0, 0, 0, 0]);
    stream.extend((width as u16).to_le_bytes());
    stream.extend((height as u16).to_le_bytes());
    // STRF : BITMAPINFOHEADER.
    let mut format = words(&[40, width, height]);
    format.extend([1, 0, 24, 0]);
    format.extend(b"MJPG");
    format.extend(words(&[largest, 0, 0, 0, 0]));

    let stream = list(b"strl", [block(b"strh", stream), block(b"strf", format)].concat());
    let headers = list(b"hdrl", [block(b"avih", main), stream].concat());
    let index = 8 + frames * 16;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((4 + headers.len() as u32 + 12 + written + index).to_le_bytes());
    bytes.extend(b"AVI ");
    bytes.extend(headers);
    bytes.extend(b"LIST");
    bytes.extend((written + 4).to_le_bytes());
    bytes.extend(b"movi");
    bytes
}

/// Largeur et hauteur d'une image JPEG, lues dans son segment « SOF ».
fn dimensions(jpeg: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        let segment = jpeg.get(at..at + 9)?;
        let length = u16::from_be_bytes([segment[2], segment[3]]) as usize;
        if segment[0] != 0xff {
            return None;
        }
        if matches!(segment[1], 0xc0..=0xc2) {
            let read = |n: usize| u32::from(u16::from_be_bytes([segment[n], segment[n + 1]]));
            return Some((read(7), read(5)));
        }
        at += 2 + length;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_frames_keep_the_duration() {
        let path = std::env::temp_dir().join(format!("titanfox-avi-{}.avi", std::process::id()));
        let jpeg = [0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 48, 0, 64, 1, 1, 0x11, 0, 0xff, 0xd9].to_vec();
        let mut avi = Avi::new(File::create(&path).unwrap()).unwrap();
        avi.add(0., jpeg.clone()).unwrap();
        avi.add(1., jpeg).unwrap();
        assert_eq!(avi.finish(2.).unwrap(), 51);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(word(4) + 8, bytes.len(), "taille annoncée");
        assert_eq!((word(48), word(64), word(68)), (51, 64, 48), "images, largeur, hauteur");
        // Le premier bloc de l'index pointe bien sur la première image.
        let movi = bytes.windows(4).position(|window| window == b"movi").unwrap();
        let index = bytes.windows(4).position(|window| window == b"idx1").unwrap();
        assert_eq!(&bytes[movi + word(index + 16)..][..4], b"00dc");
        assert_eq!(word(index + 4), 51 * 16);
    }
}
