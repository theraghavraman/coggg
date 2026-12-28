use coggg_media::data::Data;
#[test]
fn diag() {
    for name in ["film", "t64x36", "t64x48", "t64x64", "t128x72", "t320x180", "t640x360", "tusual"] {
        let b = std::fs::read(format!("tests/data/{name}.mp4")).unwrap();
        let d = Data::whole(&b);
        let mut film = coggg_media::open(&d).unwrap();
        let t = film.tracks.iter().position(|t| t.is_video()).unwrap();
        let track = film.tracks[t].clone();
        let mut c = film.seek(&d, 0, &[t]).unwrap();
        let mut dec = match coggg_media::system::pictures(&track) { Ok(d) => d, Err(e) => { println!("{name}: NO DECODER {e}"); continue } };
        let mut line = String::new();
        let (mut n, mut bytes) = (0, 0);
        while let Some(p) = film.next(&d, &mut c, t).unwrap() {
            let mut out = Vec::new();
            let r = dec.feed(&p.bytes, p.sample.pts, true, &mut out);
            n += out.len();
            bytes = out.last().map_or(bytes, |p| p.pixels.len());
            line += &match r { Ok(()) => format!("{} ", out.len()), Err(e) => format!("[{e}] ") };
        }
        let mut out = Vec::new();
        dec.finish(&mut out);
        println!("{name}: {line}| end {} | all {} bytes {bytes} sizes {:?}", out.len(), n + out.len(), out.last().map(|p| (p.width, p.height, p.pixels.len())));
    }
}
