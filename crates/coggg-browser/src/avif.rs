//! AVIF pictures (3.9). The container is read here; the AV1 frame in it is
//! decoded by `re_rav1d`, in Rust and without its assembly, so that building
//! CoGgg needs no assembler. Covers still pictures, also those made of a grid
//! of tiles, their transparency and the way they are turned. Of an animated
//! one the first picture is shown.

use crate::images::ImageLimits;

/// Pixels, RGBA, rows top to bottom.
pub(crate) struct Still {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Whether `bytes` begin like an AVIF.
pub(crate) fn is_avif(bytes: &[u8]) -> bool {
    let Some((kind, body, _)) = next_box(bytes) else {
        return false;
    };
    kind == *b"ftyp"
        && body
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            // The second word is a version, not a brand.
            .any(|(i, b)| i != 1 && (b == b"avif" || b == b"avis"))
}

type Kind = [u8; 4];

/// The box `b` begins with: its kind, what is in it, and what follows. A
/// box that is cut off ends where the file does.
fn next_box(b: &[u8]) -> Option<(Kind, &[u8], &[u8])> {
    let size = u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as u64;
    let kind: Kind = b.get(4..8)?.try_into().ok()?;
    let (head, size) = match size {
        0 => (8, b.len() as u64),
        1 => (16, u64::from_be_bytes(b.get(8..16)?.try_into().ok()?)),
        n => (8, n),
    };
    let end = size.min(b.len() as u64) as usize;
    (end >= head).then(|| (kind, &b[head..end], &b[end..]))
}

fn boxes(mut b: &[u8]) -> Vec<(Kind, &[u8])> {
    let mut out = Vec::new();
    while let Some((kind, body, rest)) = next_box(b) {
        out.push((kind, body));
        b = rest;
        if out.len() >= 4096 {
            break;
        }
    }
    out
}

/// Reads numbers one after the other.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    /// A number of `n` bytes, 0 to 8.
    fn num(&mut self, n: usize) -> Option<u64> {
        (n <= 8).then_some(())?;
        Some(self.take(n)?.iter().fold(0, |v, b| v << 8 | *b as u64))
    }
    /// The version and flags that many boxes begin with.
    fn version(&mut self) -> Option<(u8, u32)> {
        let v = self.num(4)? as u32;
        Some(((v >> 24) as u8, v & 0xff_ffff))
    }
}

/// How brightness and colour are written.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Colours {
    matrix: u8,
    full: bool,
}

#[derive(Default)]
struct Item {
    kind: Kind,
    /// Where its data is: in the file, or in the `idat` box.
    in_idat: bool,
    extents: Vec<(u64, u64)>,
    /// Its properties, by their place in the list, from 1.
    properties: Vec<usize>,
}

/// The `meta` box.
struct Meta<'a> {
    file: &'a [u8],
    idat: &'a [u8],
    primary: u32,
    items: std::collections::HashMap<u32, Item>,
    properties: Vec<(Kind, &'a [u8])>,
    /// Kind, from, to.
    references: Vec<(Kind, u32, Vec<u32>)>,
}

const MOST_ITEMS: usize = 4096;

impl<'a> Meta<'a> {
    fn read(file: &'a [u8]) -> Option<Meta<'a>> {
        let meta = boxes(file).into_iter().find(|b| b.0 == *b"meta")?.1;
        let mut m = Meta {
            file,
            idat: &[],
            primary: 0,
            items: Default::default(),
            properties: Vec::new(),
            references: Vec::new(),
        };
        for (kind, body) in boxes(meta.get(4..)?) {
            let mut r = Reader(body);
            match &kind {
                b"pitm" => {
                    let wide = r.version()?.0 > 0;
                    m.primary = r.num(if wide { 4 } else { 2 })? as u32;
                }
                b"iinf" => {
                    let wide = r.version()?.0 > 0;
                    r.num(if wide { 4 } else { 2 })?;
                    for (kind, body) in boxes(r.0) {
                        let mut r = Reader(body);
                        let version = r.version()?.0;
                        if kind != *b"infe" || version < 2 {
                            continue;
                        }
                        let id = r.num(if version == 2 { 2 } else { 4 })? as u32;
                        r.num(2)?;
                        m.item(id)?.kind = r.take(4)?.try_into().ok()?;
                    }
                }
                b"iloc" => m.places(r)?,
                b"idat" => m.idat = body,
                b"iref" => {
                    let n = if r.version()?.0 > 0 { 4 } else { 2 };
                    for (kind, body) in boxes(r.0) {
                        let mut r = Reader(body);
                        let from = r.num(n)? as u32;
                        let count = r.num(2)?;
                        let to = (0..count).map(|_| r.num(n).map(|v| v as u32));
                        m.references.push((kind, from, to.collect::<Option<_>>()?));
                    }
                }
                b"iprp" => {
                    for (kind, body) in boxes(body) {
                        match &kind {
                            b"ipco" => m.properties = boxes(body),
                            b"ipma" => m.belongings(Reader(body))?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Some(m)
    }

    fn item(&mut self, id: u32) -> Option<&mut Item> {
        (self.items.len() < MOST_ITEMS || self.items.contains_key(&id)).then_some(())?;
        Some(self.items.entry(id).or_default())
    }

    /// `iloc`.
    fn places(&mut self, mut r: Reader) -> Option<()> {
        let version = r.version()?.0;
        let (a, b) = (r.num(1)? as usize, r.num(1)? as usize);
        let (offset, length, base, index) = (a >> 4, a & 15, b >> 4, b & 15);
        let wide = if version < 2 { 2 } else { 4 };
        for _ in 0..r.num(wide)? {
            let id = r.num(wide)? as u32;
            let method = if version > 0 { r.num(2)? & 15 } else { 0 };
            // Data in another file is not looked for.
            let here = r.num(2)? == 0 && method < 2;
            let from = r.num(base)?;
            let mut extents = Vec::new();
            for _ in 0..r.num(2)? {
                if version > 0 {
                    r.num(index)?;
                }
                let at = r.num(offset)?;
                let n = r.num(length)?;
                if here {
                    extents.push((from.checked_add(at)?, n));
                }
            }
            let i = self.item(id)?;
            (i.in_idat, i.extents) = (method == 1, extents);
        }
        Some(())
    }

    /// `ipma`.
    fn belongings(&mut self, mut r: Reader) -> Option<()> {
        let (version, flags) = r.version()?;
        for _ in 0..r.num(4)? {
            let id = r.num(if version == 0 { 2 } else { 4 })? as u32;
            for _ in 0..r.num(1)? {
                let p = match flags & 1 {
                    0 => r.num(1)? & 0x7f,
                    _ => r.num(2)? & 0x7fff,
                };
                self.item(id)?.properties.push(p as usize);
            }
        }
        Some(())
    }

    fn data(&self, id: u32, most: u64) -> Option<Vec<u8>> {
        let i = self.items.get(&id)?;
        let from = if i.in_idat { self.idat } else { self.file };
        let mut out = Vec::new();
        for (at, n) in &i.extents {
            let rest = from.get(usize::try_from(*at).ok()?..)?;
            let n = match n {
                0 => rest.len(),
                n => (*n).min(rest.len() as u64) as usize,
            };
            // Overlapping parts could make a small file large.
            ((out.len() + n) as u64 <= most).then_some(())?;
            out.extend_from_slice(&rest[..n]);
        }
        Some(out)
    }

    fn properties(&self, id: u32) -> impl Iterator<Item = (Kind, &'a [u8])> + '_ {
        let list = self.items.get(&id).map_or(&[][..], |i| &i.properties);
        list.iter()
            .filter_map(|p| self.properties.get(p.checked_sub(1)?).copied())
    }

    fn size(&self, id: u32) -> Option<(u32, u32)> {
        let p = self.properties(id).find(|p| p.0 == *b"ispe")?.1;
        let mut r = Reader(p);
        r.version()?;
        Some((r.num(4)? as u32, r.num(4)? as u32))
    }

    fn colours(&self, id: u32) -> Option<Colours> {
        let mut all = self.properties(id).filter(|p| p.0 == *b"colr");
        let p = all.find_map(|p| p.1.strip_prefix(b"nclx"))?;
        Some(Colours {
            matrix: *p.get(5)?,
            full: p.get(6)? >> 7 == 1,
        })
    }

    /// The item with the transparency of the picture.
    fn alpha(&self) -> Option<u32> {
        let mut to = self
            .references
            .iter()
            .filter(|r| r.0 == *b"auxl" && r.2.contains(&self.primary));
        to.find(|r| {
            self.properties(r.1).any(|p| {
                p.0 == *b"auxC"
                    && p.1.get(4..).is_some_and(|t| {
                        t.starts_with(b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0")
                            || t.starts_with(b"urn:mpeg:hevc:2015:auxid:1\0")
                    })
            })
        })
        .map(|r| r.1)
    }
}

const DAMAGED: &str = "the file starts like an AVIF, but its data is damaged and can't be decoded";

pub(crate) fn decode(
    bytes: &[u8],
    limits: &ImageLimits,
    check: &dyn Fn(u32, u32) -> Result<(), String>,
) -> Result<Still, String> {
    let m = Meta::read(bytes).ok_or(DAMAGED)?;
    if let Some((w, h)) = m.size(m.primary) {
        check(w, h)?;
    }
    let mut out = item(&m, m.primary, false, limits, check)?;
    if let Some(a) = m.alpha() {
        let mask = item(&m, a, true, limits, check)?;
        let premultiplied = m
            .references
            .iter()
            .any(|r| r.0 == *b"prem" && r.1 == m.primary && r.2.contains(&a));
        lay_alpha(&mut out, &mask, premultiplied);
    }
    for (kind, p) in m.properties(m.primary) {
        match (&kind, p.first()) {
            (b"irot", Some(n)) => (0..n & 3).for_each(|_| turn_left(&mut out)),
            (b"imir", Some(n)) => mirror(&mut out, n & 1 == 1),
            _ => {}
        }
    }
    Ok(out)
}

/// One item: a frame, or tiles that make one.
fn item(
    m: &Meta,
    id: u32,
    grey: bool,
    limits: &ImageLimits,
    check: &dyn Fn(u32, u32) -> Result<(), String>,
) -> Result<Still, String> {
    let data = m.data(id, limits.max_bytes).ok_or(DAMAGED)?;
    match &m.items.get(&id).ok_or(DAMAGED)?.kind {
        b"av01" => av1::decode(&data, m.colours(id), grey, limits, check),
        b"grid" => {
            let mut r = Reader(&data);
            let mut head = || -> Option<[u32; 4]> {
                r.num(1)?;
                let n = if r.num(1)? & 1 == 1 { 4 } else { 2 };
                let (rows, columns) = (r.num(1)? + 1, r.num(1)? + 1);
                let (w, h) = (r.num(n)?, r.num(n)?);
                Some([rows, columns, w, h].map(|v| v as u32))
            };
            let [rows, columns, width, height] = head().ok_or(DAMAGED)?;
            check(width, height)?;
            let tiles = m.references.iter();
            let tiles = tiles
                .filter(|r| r.0 == *b"dimg" && r.1 == id)
                .flat_map(|r| r.2.iter().copied());
            let tiles: Vec<u32> = tiles.take((rows * columns) as usize).collect();
            if tiles.len() < (rows * columns) as usize {
                return Err(DAMAGED.into());
            }
            let mut out = Still {
                width,
                height,
                rgba: vec![0; width as usize * height as usize * 4],
            };
            let mut size = None;
            for (i, t) in tiles.into_iter().enumerate() {
                if m.items.get(&t).is_none_or(|t| t.kind != *b"av01") {
                    return Err(DAMAGED.into());
                }
                let data = m.data(t, limits.max_bytes).ok_or(DAMAGED)?;
                // The tiles say how their colours are written, or the whole.
                let colours = m.colours(t).or_else(|| m.colours(id));
                let tile = av1::decode(&data, colours, grey, limits, check)?;
                let (w, h) = *size.get_or_insert((tile.width, tile.height));
                if (tile.width, tile.height) != (w, h) {
                    return Err(DAMAGED.into());
                }
                let (x, y) = (i as u32 % columns * w, i as u32 / columns * h);
                if x >= width || y >= height {
                    continue;
                }
                let n = w.min(width - x) as usize * 4;
                for row in 0..h.min(height - y) {
                    let from = (row * w) as usize * 4;
                    let to = ((y + row) as usize * width as usize + x as usize) * 4;
                    out.rgba[to..to + n].copy_from_slice(&tile.rgba[from..from + n]);
                }
            }
            Ok(out)
        }
        _ => Err("this kind of AVIF is not supported".into()),
    }
}

fn lay_alpha(out: &mut Still, mask: &Still, premultiplied: bool) {
    for y in 0..out.height {
        let my = (y as u64 * mask.height as u64 / out.height as u64) as usize;
        for x in 0..out.width {
            let mx = (x as u64 * mask.width as u64 / out.width as u64) as usize;
            let a = mask.rgba[(my * mask.width as usize + mx) * 4];
            let at = (y as usize * out.width as usize + x as usize) * 4;
            let px = &mut out.rgba[at..at + 4];
            if premultiplied && a > 0 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
                }
            }
            px[3] = a;
        }
    }
}

fn turn_left(s: &mut Still) {
    let (w, h) = (s.width as usize, s.height as usize);
    let mut out = Vec::with_capacity(s.rgba.len());
    for x in (0..w).rev() {
        for y in 0..h {
            let at = (y * w + x) * 4;
            out.extend_from_slice(&s.rgba[at..at + 4]);
        }
    }
    (s.width, s.height, s.rgba) = (s.height, s.width, out);
}

/// Swap left and right, or top and bottom.
fn mirror(s: &mut Still, sideways: bool) {
    let row = s.width as usize * 4;
    if sideways {
        for r in s.rgba.chunks_exact_mut(row) {
            r.as_chunks_mut::<4>().0.reverse();
        }
    } else {
        s.rgba = s.rgba.chunks_exact(row).rev().flatten().copied().collect();
    }
}

/// The decoder of the frames.
#[allow(unsafe_code)]
mod av1 {
    use super::{Colours, Still, DAMAGED};
    use crate::images::ImageLimits;
    use re_rav1d::include::dav1d::data::Dav1dData;
    use re_rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dLogger, Dav1dSettings};
    use re_rav1d::include::dav1d::headers::{
        DAV1D_PIXEL_LAYOUT_I400, DAV1D_PIXEL_LAYOUT_I420, DAV1D_PIXEL_LAYOUT_I422,
    };
    use re_rav1d::include::dav1d::picture::Dav1dPicture;
    use re_rav1d::src::lib::{
        dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings,
        dav1d_get_picture, dav1d_open, dav1d_picture_unref, dav1d_send_data,
    };
    use std::mem::MaybeUninit;
    use std::ptr::NonNull;

    struct Decoder(Option<Dav1dContext>);

    impl Drop for Decoder {
        fn drop(&mut self) {
            // SAFETY: the context is the one `dav1d_open` gave.
            unsafe { dav1d_close(Some(NonNull::from(&mut self.0))) }
        }
    }

    struct Picture(Dav1dPicture);

    impl Drop for Picture {
        fn drop(&mut self) {
            // SAFETY: a picture of the decoder's, or an empty one.
            unsafe { dav1d_picture_unref(Some(NonNull::from(&mut self.0))) }
        }
    }

    /// The last picture in `data`: the ones before it are drafts of it.
    fn picture(data: &[u8], limits: &ImageLimits) -> Result<Picture, String> {
        let damaged = || DAMAGED.to_string();
        // SAFETY: each call is given what `dav1d.h` asks for: places to write
        // to that live as long as the call, and a buffer of the size it made.
        unsafe {
            let mut settings = MaybeUninit::<Dav1dSettings>::uninit();
            dav1d_default_settings(NonNull::from(&mut settings).cast());
            let mut settings = settings.assume_init();
            settings.n_threads = 1;
            settings.max_frame_delay = 1;
            settings.all_layers = 0;
            // What is wrong with a file is not for the terminal.
            settings.logger = Dav1dLogger::new(None, None);
            settings.frame_size_limit = limits.max_pixels.min(u32::MAX as u64) as _;
            let mut d = Decoder(None);
            let opened = dav1d_open(
                Some(NonNull::from(&mut d.0)),
                Some(NonNull::from(&mut settings)),
            );
            if opened.0 != 0 {
                return Err("the AVIF decoder could not start".into());
            }
            let mut input = Dav1dData::default();
            let buf = dav1d_data_create(Some(NonNull::from(&mut input)), data.len());
            let buf = NonNull::new(buf).ok_or_else(damaged)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), buf.as_ptr(), data.len());
            let mut last = None;
            let mut next = || {
                let mut p = Picture(Dav1dPicture::default());
                let got = dav1d_get_picture(d.0, Some(NonNull::from(&mut p.0))).0 == 0;
                if got {
                    last = Some(p);
                }
                got
            };
            // It takes no more before a picture it has is fetched.
            while dav1d_send_data(d.0, Some(NonNull::from(&mut input))).0 != 0 && next() {}
            dav1d_data_unref(Some(NonNull::from(&mut input)));
            while next() {}
            last.ok_or_else(damaged)
        }
    }

    pub(super) fn decode(
        data: &[u8],
        colours: Option<Colours>,
        grey: bool,
        limits: &ImageLimits,
        check: &dyn Fn(u32, u32) -> Result<(), String>,
    ) -> Result<Still, String> {
        if data.is_empty() {
            return Err(DAMAGED.into());
        }
        let p = &picture(data, limits)?.0;
        let (w, h) = (p.p.w.max(0) as u32, p.p.h.max(0) as u32);
        check(w, h)?;
        let (w, h) = (w as usize, h as usize);
        let deep = p.p.bpc > 8;
        // SAFETY: a picture that was decoded has its header.
        let own = p.seq_hdr.map(|s| unsafe { s.as_ref() });
        let own = own.map(|s| Colours {
            matrix: s.mtrx as u8,
            full: s.color_range != 0,
        });
        let c = colours.or(own).unwrap_or(Colours {
            matrix: 2,
            full: false,
        });
        let grey = grey || p.p.layout == DAV1D_PIXEL_LAYOUT_I400;
        // How many steps the colours are smaller, across and down.
        let (sx, sy) = match p.p.layout {
            DAV1D_PIXEL_LAYOUT_I420 => (1, 1),
            DAV1D_PIXEL_LAYOUT_I422 => (1, 0),
            _ => (0, 0),
        };
        let (cw, ch) = ((w + sx) >> sx, (h + sy) >> sy);
        // One row of a plane, as numbers from 0 to 65535 whatever its depth.
        let row = |plane: usize, y: usize, out: &mut [u16]| -> Option<()> {
            let start = p.data[plane]?.as_ptr() as *const u8;
            let stride = p.stride[plane.min(1)];
            let n = out.len();
            (stride.unsigned_abs() >= n * if deep { 2 } else { 1 }).then_some(())?;
            // SAFETY: the decoder's planes have `h` (or `ch`) rows, `stride`
            // bytes apart, of at least `w` (or `cw`) pixels of this depth.
            unsafe {
                let at = start.offset(stride * y as isize);
                if deep {
                    let r = std::slice::from_raw_parts(at.cast::<u16>(), n);
                    out.copy_from_slice(r);
                } else {
                    let r = std::slice::from_raw_parts(at, n);
                    out.iter_mut().zip(r).for_each(|(o, v)| *o = *v as u16);
                }
            }
            Some(())
        };
        let up = 1u32 << (p.p.bpc.clamp(8, 16) - 8);
        let most = (256 * up - 1) as f32;
        let (low, high, wide) = match c.full {
            true => (0.0, most, most),
            false => (16.0 * up as f32, 219.0 * up as f32, 224.0 * up as f32),
        };
        let middle = 128.0 * up as f32;
        // The weights of red and blue in the brightness (ITU-T H.273).
        let (kr, kb) = match c.matrix {
            1 => (0.2126, 0.0722),
            4 => (0.30, 0.11),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let kg = 1.0 - kr - kb;
        let mut luma = vec![0u16; w];
        let mut near = [vec![0u16; cw], vec![0u16; cw]];
        let mut far = near.clone();
        let mut rgba = Vec::with_capacity(w * h * 4);
        let byte = |v: f32| (v * 255.0 + 0.5) as u8;
        for y in 0..h {
            row(0, y, &mut luma).ok_or(DAMAGED)?;
            if grey {
                for v in &luma {
                    let v = byte((*v as f32 - low) / high);
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
                continue;
            }
            // Colours lie between the pixels they are for: three parts of the
            // nearest and one of the next.
            let cy = y >> sy;
            let beside = |i: usize, n: usize, s: usize| match (s, i & 1) {
                (0, _) => i,
                (_, 0) => (i >> 1).saturating_sub(1),
                _ => ((i >> 1) + 1).min(n - 1),
            };
            for i in 0..2 {
                row(i + 1, cy, &mut near[i]).ok_or(DAMAGED)?;
                row(i + 1, beside(y, ch, sy), &mut far[i]).ok_or(DAMAGED)?;
            }
            for (x, l) in luma.iter().enumerate() {
                let (a, b) = (x >> sx, beside(x, cw, sx));
                let colour = |i: usize| {
                    let near = near[i][a] as f32 * 3.0 + near[i][b] as f32;
                    let far = far[i][a] as f32 * 3.0 + far[i][b] as f32;
                    (near * 3.0 + far) / 16.0
                };
                let l = (*l as f32 - low) / high;
                let (r, g, b) = match c.matrix {
                    // Green, blue and red themselves.
                    0 => ((colour(1) - low) / high, l, (colour(0) - low) / high),
                    8 => {
                        let (cg, co) = ((colour(0) - middle) / wide, (colour(1) - middle) / wide);
                        (l - cg + co, l + cg, l - cg - co)
                    }
                    _ => {
                        let (u, v) = ((colour(0) - middle) / wide, (colour(1) - middle) / wide);
                        let r = l + 2.0 * (1.0 - kr) * v;
                        let b = l + 2.0 * (1.0 - kb) * u;
                        (r, (l - kr * r - kb * b) / kg, b)
                    }
                };
                rgba.extend_from_slice(&[byte(r), byte(g), byte(b), 255]);
            }
        }
        Ok(Still {
            width: w as u32,
            height: h as u32,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::images::{decode, ImageLimits};
    use coggg_engine::image::ImageFormat;

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 200, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    /// The pixels at some places of a picture: colour, then transparency.
    fn at(bytes: &[u8], places: &[(u32, u32)]) -> (u32, u32, Vec<[u8; 4]>) {
        let i = decode(bytes, &ImageLimits::default()).unwrap();
        assert_eq!(i.format, ImageFormat::Avif);
        let px = |&(x, y): &(u32, u32)| {
            let a = ((y * i.width + x) * 4) as usize;
            i.pixels[a..a + 4].try_into().unwrap()
        };
        (i.width, i.height, places.iter().map(px).collect())
    }

    fn close(got: [u8; 4], want: [u8; 3], alpha: u8) {
        let far = |a: u8, b: u8| a.abs_diff(b) > 12;
        let off = (0..3).any(|i| far(got[i], want[i])) || far(got[3], alpha);
        assert!(!off, "{got:?} is not {want:?} at {alpha}");
    }

    /// Three upright bands: red, green and blue.
    fn bands(bytes: &[u8]) {
        let (w, h, p) = at(bytes, &[(5, 9), (24, 25), (42, 9)]);
        assert_eq!((w, h), (48, 32));
        for (p, c) in p.into_iter().zip([RED, GREEN, BLUE]) {
            close(p, c, 255);
        }
    }

    #[test]
    fn colours_come_out_whatever_way_they_are_written() {
        bands(include_bytes!("../tests/data/420.avif"));
        bands(include_bytes!("../tests/data/444.avif"));
        bands(include_bytes!("../tests/data/full422.avif"));
        bands(include_bytes!("../tests/data/deep.avif"));
        let grey = include_bytes!("../tests/data/grey.avif");
        let (_, _, p) = at(grey, &[(5, 5), (24, 5), (42, 5)]);
        close(p[0], [76; 3], 255);
        close(p[1], [117; 3], 255);
        close(p[2], [29; 3], 255);
    }

    #[test]
    fn transparency_and_turning() {
        for f in [
            &include_bytes!("../tests/data/alpha.avif")[..],
            include_bytes!("../tests/data/prem.avif"),
        ] {
            let (_, _, p) = at(f, &[(5, 5), (24, 5), (42, 28)]);
            close(p[0], RED, 64);
            close(p[1], GREEN, 64);
            close(p[2], BLUE, 255);
        }
        // Turned to the right: red is at the top.
        let turned = include_bytes!("../tests/data/turned.avif");
        let (w, h, p) = at(turned, &[(10, 5), (10, 24), (10, 42)]);
        assert_eq!((w, h), (32, 48));
        for (p, c) in p.into_iter().zip([RED, GREEN, BLUE]) {
            close(p, c, 255);
        }
    }

    fn a_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let n = (body.len() as u32 + 8).to_be_bytes();
        [&n[..], kind, body].concat()
    }

    /// The same picture twice, one above the other, cut to 40 by 50.
    fn grid() -> Vec<u8> {
        let one = include_bytes!("../tests/data/444.avif");
        let m = super::Meta::read(one).unwrap();
        let tile = m.data(m.primary, 1 << 20).unwrap();
        let entry = |id: u8, kind: &[u8; 4]| {
            a_box(
                b"infe",
                &[&[2, 0, 0, 0, 0, id, 0, 0], &kind[..], &[0]].concat(),
            )
        };
        let list = [entry(1, b"grid"), entry(2, b"av01"), entry(3, b"av01")].concat();
        let plan = [0u8, 0, 1, 0, 0, 40, 0, 50];
        let n = (tile.len() as u16).to_be_bytes();
        // Two-byte places and lengths, all in `idat`.
        let place = |id: u8, at: u8, n: [u8; 2]| vec![0, id, 0, 1, 0, 0, 0, 1, 0, at, n[0], n[1]];
        let places = [
            vec![1, 0, 0, 0, 0x22, 0, 0, 3],
            place(1, 0, [0, 8]),
            place(2, 8, n),
            place(3, 8, n),
        ];
        let made_of = a_box(b"dimg", &[0, 1, 0, 2, 0, 2, 0, 3]);
        let size = a_box(b"ispe", &[0, 0, 0, 0, 0, 0, 0, 40, 0, 0, 0, 50]);
        let props = [
            a_box(b"ipco", &size),
            a_box(b"ipma", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1]),
        ];
        let meta = [
            vec![0; 4],
            a_box(b"pitm", &[0, 0, 0, 0, 0, 1]),
            a_box(b"iinf", &[&[0, 0, 0, 0, 0, 3], &list[..]].concat()),
            a_box(b"iloc", &places.concat()),
            a_box(b"iref", &[&[0; 4], &made_of[..]].concat()),
            a_box(b"iprp", &props.concat()),
            a_box(b"idat", &[&plan[..], &tile].concat()),
        ];
        let kind = a_box(b"ftyp", b"mif1\0\0\0\0avifmif1");
        [kind, a_box(b"meta", &meta.concat())].concat()
    }

    #[test]
    fn a_grid_is_put_together() {
        let (w, h, p) = at(&grid(), &[(5, 5), (24, 30), (39, 33), (5, 49)]);
        assert_eq!((w, h), (40, 50));
        for (p, c) in p.into_iter().zip([RED, GREEN, BLUE, RED]) {
            close(p, c, 255);
        }
    }

    #[test]
    fn damaged_ones_are_refused_not_followed() {
        let limits = ImageLimits::default();
        for whole in [include_bytes!("../tests/data/alpha.avif").to_vec(), grid()] {
            // Cut short anywhere, or with any byte of its frame changed.
            for n in 0..whole.len() {
                let _ = decode(&whole[..n], &limits);
            }
            for i in 12..whole.len() {
                let mut b = whole.clone();
                b[i] ^= 0xff;
                let _ = decode(&b, &limits);
            }
        }
        let small = ImageLimits {
            max_dimension: 40,
            ..limits
        };
        let why = decode(include_bytes!("../tests/data/420.avif"), &small).unwrap_err();
        assert!(why.contains("48×32"), "{why}");
    }
}
