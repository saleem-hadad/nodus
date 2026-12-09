//! The pairing QR's picture (27 MOB-058): black modules on white in both
//! themes, since a QR has to be dark on light to scan, each module whole
//! device pixels so its edges stay sharp, with at least the four-module
//! quiet zone a camera needs round it.

use std::sync::Arc;

use gpui::RenderImage;
use qrcode::{Color, EcLevel, QrCode};

/// The quiet zone a QR needs on every side, in modules.
const QUIET: usize = 4;

/// The link's modules, dark ones true, row by row, and how many there are
/// to a side: medium error correction, or low for a link too long for it.
fn modules(link: &str) -> Option<(Vec<bool>, usize)> {
    let code = QrCode::with_error_correction_level(link, EcLevel::M)
        .or_else(|_| QrCode::with_error_correction_level(link, EcLevel::L))
        .ok()?;
    let dark = code.to_colors().into_iter().map(|c| c == Color::Dark).collect();
    Some((dark, code.width()))
}

/// The QR for `link`, `side` device pixels square: the modules centred,
/// all of a size, in whole pixels, with what's left over as white round
/// them. Pixels are BGRA, as GPUI takes them. None when the link won't fit
/// in a QR, or the modules wouldn't be a pixel wide.
pub(super) fn pixels(link: &str, side: u32) -> Option<Vec<u8>> {
    let (dark, width) = modules(link)?;
    let side = side as usize;
    let module = side / (width + 2 * QUIET);
    if module == 0 {
        return None;
    }
    let margin = (side - module * width) / 2;
    let mut out = vec![0xff; side * side * 4];
    for (at, _) in dark.iter().enumerate().filter(|(_, dark)| **dark) {
        let (row, col) = (at / width, at % width);
        for y in margin + row * module..margin + (row + 1) * module {
            let start = (y * side + margin + col * module) * 4;
            for pixel in out[start..start + module * 4].as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&[0, 0, 0, 0xff]);
            }
        }
    }
    Some(out)
}

/// [`pixels`] as a picture GPUI draws.
pub(super) fn image(link: &str, side: u32) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(side, side, pixels(link, side)?)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a camera reads off the picture.
    fn read(pixels: &[u8], side: usize) -> String {
        let mut picture =
            rqrr::PreparedImage::prepare_from_greyscale(side, side, |x, y| pixels[(y * side + x) * 4 + 1]);
        let grids = picture.detect_grids();
        assert_eq!(grids.len(), 1);
        grids[0].decode().unwrap().1
    }

    /// MOB-011, MOB-058: a pairing link with a Mac and two servers reads
    /// back whole, at the tile's 200 points on a Retina screen and on a
    /// plain one, black on white with the quiet zone clear.
    #[test]
    fn a_pairing_link_reads_back_from_its_picture() {
        let code = "x".repeat(43);
        let machine = |url: &str, name: &str| nodus_core::hosted::PairMachine {
            url: url.into(),
            name: name.into(),
            code: code.clone(),
        };
        let link = nodus_core::hosted::PairLink {
            v: 1,
            mac: Some(machine("http://100.101.102.103:7421", "Saleem’s MacBook Pro")),
            servers: vec![
                machine("http://box.tail1234.ts.net:7420", "Box"),
                machine("http://studio.tail1234.ts.net:7420", "Studio"),
            ],
        }
        .to_link();
        for side in [400, 200] {
            let pixels = pixels(&link, side).unwrap();
            assert_eq!(read(&pixels, side as usize), link, "at {side}px");
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [0, 0, 0, 0xff] || *p == [0xff; 4])
            );
            let (_, width) = modules(&link).unwrap();
            let edge = (side as usize / (width + 2 * QUIET)) * QUIET;
            let side = side as usize;
            let clear = |x: usize, y: usize| pixels[(y * side + x) * 4] == 0xff;
            assert!((0..side).all(|i| (0..edge).all(|e| clear(i, e) && clear(e, i))));
            assert!((0..side).all(|i| (side - edge..side).all(|e| clear(i, e) && clear(e, i))));
        }
        // Too dense for the pixels: no picture rather than a blurred one.
        assert_eq!(pixels(&link, 40), None);
    }
}
