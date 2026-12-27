//! Pictures and sound from one form to another: what the decoders of some
//! systems give, and what they want. Plain Rust, so that it is tested
//! everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use super::Picture;
use crate::film::Codec;

/// The parameter sets of an `avcC` or `hvcC`, with start codes, and how
/// many bytes the length of each part of a sample has.
pub fn parameter_sets(c: Codec, config: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut add = |b: &[u8], at: &mut usize| -> Option<()> {
        let n = usize::from(u16::from_be_bytes([*b.get(*at)?, *b.get(*at + 1)?]));
        let nal = b.get(*at + 2..*at + 2 + n)?;
        out.extend([0, 0, 0, 1]);
        out.extend(nal);
        *at += 2 + n;
        Some(())
    };
    let mut length = 4;
    match c {
        Codec::H264 if config.len() > 6 => {
            length = usize::from(config[4] & 3) + 1;
            let mut at = 6;
            for _ in 0..config[5] & 31 {
                if add(config, &mut at).is_none() {
                    break;
                }
            }
            let pps = config.get(at).copied().unwrap_or(0);
            at += 1;
            for _ in 0..pps {
                if add(config, &mut at).is_none() {
                    break;
                }
            }
        }
        Codec::H265 if config.len() > 23 => {
            length = usize::from(config[21] & 3) + 1;
            let mut at = 23;
            for _ in 0..config[22] {
                let Some(n) = config.get(at + 1..at + 3) else {
                    break;
                };
                let n = u16::from_be_bytes([n[0], n[1]]);
                at += 3;
                for _ in 0..n {
                    if add(config, &mut at).is_none() {
                        break;
                    }
                }
            }
        }
        _ => {}
    }
    (out, length)
}

/// A sample whose parts each have their length before them, with start
/// codes instead.
pub fn start_codes(b: &[u8], length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + 16);
    let mut at = 0;
    while at + length <= b.len() {
        let n = b[at..at + length]
            .iter()
            .fold(0usize, |n, x| n << 8 | usize::from(*x));
        at += length;
        let end = (at + n).min(b.len());
        out.extend([0, 0, 0, 1]);
        out.extend(&b[at..end]);
        at = end;
    }
    out
}

/// RGBA of NV12: a plane of brightness, then one of colour at half the
/// size. Colours as television has them, in the old way below 720 lines.
pub fn nv12(all: &[u8], pitch: usize, plane_h: usize, w: usize, h: usize) -> Vec<u8> {
    let uv_at = pitch * plane_h;
    if all.len() < uv_at + pitch * h.div_ceil(2) || pitch < w {
        return Vec::new();
    }
    let (kr, kb) = if h < 720 {
        (0.299, 0.114)
    } else {
        (0.2126, 0.0722)
    };
    let kg = 1.0 - kr - kb;
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let l = (f32::from(all[y * pitch + x]) - 16.0) * (255.0 / 219.0);
            let c = uv_at + (y / 2) * pitch + (x & !1);
            let u = (f32::from(all[c]) - 128.0) * (255.0 / 224.0);
            let v = (f32::from(all[c + 1]) - 128.0) * (255.0 / 224.0);
            let r = l + 2.0 * (1.0 - kr) * v;
            let b = l + 2.0 * (1.0 - kb) * u;
            let g = (l - kr * r - kb * b) / kg;
            out.extend([r, g, b].map(|c| c.round().clamp(0.0, 255.0) as u8));
            out.push(255);
        }
    }
    out
}

/// Sound in another rate or number of channels, as the track has it: one
/// channel is put in all, many are made one by their middle.
pub fn convert(v: &[f32], from: (u32, u16), to: (u32, u16)) -> Vec<f32> {
    if from == to {
        return v.to_vec();
    }
    let (fc, tc) = (usize::from(from.1.max(1)), usize::from(to.1.max(1)));
    let frames: Vec<&[f32]> = v.chunks_exact(fc).collect();
    let n = (frames.len() as u64 * u64::from(to.0) / u64::from(from.0.max(1))) as usize;
    let mut out = Vec::with_capacity(n * tc);
    for i in 0..n {
        let src = frames[(i as u64 * u64::from(from.0) / u64::from(to.0.max(1))) as usize
            % frames.len().max(1)];
        for c in 0..tc {
            out.push(match (fc, tc) {
                (1, _) => src[0],
                (_, 1) => src.iter().sum::<f32>() / fc as f32,
                _ => src[c.min(fc - 1)],
            });
        }
    }
    out
}

/// A picture at another size, each pixel the mean of those it covers or
/// between the nearest ones.
pub fn scaled(p: &Picture, w: u32, h: u32) -> Picture {
    let (sw, sh) = (p.width as usize, p.height as usize);
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    if (sw, sh) == (w, h) || sw == 0 || sh == 0 || p.pixels.len() < sw * sh * 4 {
        return p.clone();
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * sh as f32 / h as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * sw as f32 / w as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let at = |x: usize, y: usize, c: usize| f32::from(p.pixels[(y * sw + x) * 4 + c]);
            for c in 0..4 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x1, y0, c) * tx;
                let bottom = at(x0, y1, c) * (1.0 - tx) + at(x1, y1, c) * tx;
                out.push((top * (1.0 - ty) + bottom * ty).round() as u8);
            }
        }
    }
    Picture {
        pts: p.pts,
        width: w as u32,
        height: h as u32,
        pixels: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_sets_and_start_codes() {
        // avcC: version, profile, compatibility, level, 4-byte lengths, one
        // SPS of 2 bytes, one PPS of 1.
        let avcc = [
            1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 2, 0x67, 0x42, 1, 0, 1, 0x68,
        ];
        let (head, length) = parameter_sets(Codec::H264, &avcc);
        assert_eq!(length, 4);
        assert_eq!(head, [0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x68]);
        let sample = [0, 0, 0, 2, 0x65, 0x88, 0, 0, 0, 1, 0x41];
        assert_eq!(
            start_codes(&sample, 4),
            [0, 0, 0, 1, 0x65, 0x88, 0, 0, 0, 1, 0x41]
        );
    }

    #[test]
    fn nv12_colours() {
        // 2 × 2: white, black; grey; and red in the colour plane.
        let w = 2;
        let mut all = vec![235, 16, 126, 126];
        all.extend([128, 128]);
        let p = nv12(&all, w, 2, 2, 2);
        assert_eq!(&p[0..4], &[255, 255, 255, 255]);
        assert_eq!(&p[4..8], &[0, 0, 0, 255]);
        let red = nv12(&[81, 81, 81, 81, 90, 240], 2, 2, 2, 2);
        assert!(red[0] > 240 && red[1] < 10 && red[2] < 10, "{red:?}");
    }

    #[test]
    fn a_picture_at_another_size() {
        let p = Picture {
            pts: 3,
            width: 2,
            height: 1,
            pixels: vec![0, 0, 0, 255, 200, 100, 50, 255],
        };
        let q = scaled(&p, 4, 2);
        assert_eq!((q.width, q.height, q.pts), (4, 2, 3));
        assert_eq!(&q.pixels[0..4], &[0, 0, 0, 255]);
        assert_eq!(&q.pixels[12..16], &[200, 100, 50, 255]);
        assert_eq!(&q.pixels[4..8], &[50, 25, 13, 255]);
    }

    #[test]
    fn sound_of_another_kind() {
        assert_eq!(
            convert(&[0.5, 0.25], (100, 1), (100, 2)),
            [0.5, 0.5, 0.25, 0.25]
        );
        assert_eq!(convert(&[0.5, 0.25], (100, 2), (100, 1)), [0.375]);
        assert_eq!(
            convert(&[1.0, 2.0], (100, 1), (200, 1)),
            [1.0, 1.0, 2.0, 2.0]
        );
    }
}
