//! The graphics card puts the window's picture and a page's picture together
//! as the processor does (3.7). Runs where there is a card or a driver that
//! draws with the processor (Mesa's llvmpipe); elsewhere it says so and
//! passes.

use coggg_shell::gpu::{Gpu, Layer};

/// The window's picture over the page's, by the processor: what the card
/// must give.
fn by_hand(w: u32, h: u32, window: &[u8], page: &Layer) -> Vec<u8> {
    let mut out = vec![255u8; (w * h * 4) as usize];
    for y in 0..page.height {
        for x in 0..page.width.min(w) {
            let (dy, dx) = (page.y + y, page.x + x);
            if dy >= h {
                continue;
            }
            let s = ((y * page.width + x) * 4) as usize;
            let d = ((dy * w + dx) * 4) as usize;
            out[d..d + 4].copy_from_slice(&page.pixels[s..s + 4]);
        }
    }
    for (o, src) in out.chunks_exact_mut(4).zip(window.chunks_exact(4)) {
        let rest = 255 - src[3] as u32;
        for k in 0..4 {
            o[k] = (src[k] as u32 + (o[k] as u32 * rest + 127) / 255).min(255) as u8;
        }
    }
    out
}

/// The page: 70 by 30 pixels, 10 from the top.
fn layer(pixels: &[u8], id: u64, changed: Option<(u32, u32)>) -> Layer<'_> {
    Layer {
        id,
        x: 0,
        y: 10,
        width: 70,
        height: 30,
        pixels,
        changed,
    }
}

fn worst(a: &[u8], b: &[u8]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

#[test]
fn the_card_puts_the_pictures_together_as_the_processor_does() {
    let mut gpu = match Gpu::offscreen() {
        Ok(g) => g,
        Err(why) => {
            eprintln!("no graphics card here, nothing tried: {why}");
            return;
        }
    };
    let (w, h) = (70u32, 50u32);
    // The window: colours that change from pixel to pixel, clear where the
    // page goes, and a shadow half over the page.
    let mut window = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let px = if (10..40).contains(&y) {
                if x > 50 {
                    [20, 0, 0, 128]
                } else {
                    [0, 0, 0, 0]
                }
            } else {
                [(x * 3) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255]
            };
            window[i..i + 4].copy_from_slice(&px);
        }
    }
    let mut page: Vec<u8> = (0..w * 30 * 4)
        .map(|i| if i % 4 == 3 { 255 } else { (i * 7 % 251) as u8 })
        .collect();
    let got = gpu
        .picture((w, h, &window), Some(layer(&page, 1, None)))
        .expect("a picture");
    let want = by_hand(w, h, &window, &layer(&page, 1, None));
    assert!(worst(&got, &want) <= 1, "the card's picture differs");
    // Only some rows of the page change: only those are sent, and the rest
    // stays.
    for b in &mut page[5 * w as usize * 4..7 * w as usize * 4] {
        *b = b.wrapping_add(90) | 3;
    }
    let got = gpu
        .picture((w, h, &window), Some(layer(&page, 1, Some((5, 7)))))
        .expect("a picture");
    let want = by_hand(w, h, &window, &layer(&page, 1, None));
    assert!(
        worst(&got, &want) <= 1,
        "the rows that changed weren't sent"
    );
    // A row of the window changes.
    window[0..4].copy_from_slice(&[1, 2, 3, 255]);
    let got = gpu
        .picture((w, h, &window), Some(layer(&page, 1, Some((0, 0)))))
        .expect("a picture");
    assert_eq!(&got[0..4], &[1, 2, 3, 255]);
    // Without a page, the window alone, over white.
    let got = gpu.picture((w, h, &window), None).expect("a picture");
    let mut want = window.clone();
    for px in want.chunks_exact_mut(4) {
        let rest = 255 - px[3] as u32;
        for c in px.iter_mut() {
            *c = (*c as u32 + rest).min(255) as u8;
        }
    }
    assert!(worst(&got, &want) <= 1, "the window alone differs");
    assert!(!gpu.broken());
}
