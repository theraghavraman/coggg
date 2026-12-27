//! Unpack a film with the system's decoders: `decode FILE OUT` writes all
//! pictures (RGBA) to `OUT.rgba` and all sound (values of 32 bits) to `OUT.f32`.

use coggg_media::{data::Data, system};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let d = Data::whole(&std::fs::read(&args[1]).expect("the file"));
    let mut film = coggg_media::open(&d).expect("a film");
    for i in 0..film.tracks.len() {
        let t = film.tracks[i].clone();
        let mut c = film.seek(&d, 0, &[i]).expect("a beginning");
        let begun = std::time::Instant::now();
        if t.is_video() {
            let mut v = match system::pictures(&t) {
                Ok(v) => v,
                Err(e) => {
                    println!("{:?}: {e}", t.codec);
                    continue;
                }
            };
            let mut all = Vec::new();
            while let Ok(Some(p)) = film.next(&d, &mut c, i) {
                if let Err(e) = v.feed(&p.bytes, p.sample.pts, true, &mut all) {
                    println!("{:?} at {}: {e}", t.codec, p.sample.pts);
                }
            }
            v.finish(&mut all);
            all.sort_by_key(|p| p.pts);
            let mut f = std::fs::File::create(format!("{}.rgba", args[2])).unwrap();
            for p in &all {
                f.write_all(&p.pixels).unwrap();
            }
            let (w, h) = all.first().map_or((0, 0), |p| (p.width, p.height));
            println!(
                "{:?}: {} pictures {w}x{h} in {:?}",
                t.codec,
                all.len(),
                begun.elapsed()
            );
        } else {
            let mut s = match system::sounds(&t) {
                Ok(s) => s,
                Err(e) => {
                    println!("{:?}: {e}", t.codec);
                    continue;
                }
            };
            let mut all = Vec::new();
            while let Ok(Some(p)) = film.next(&d, &mut c, i) {
                if let Err(e) = s.feed(&p.bytes, &mut all) {
                    println!("{:?} at {}: {e}", t.codec, p.sample.pts);
                }
            }
            let mut f = std::fs::File::create(format!("{}.f32", args[2])).unwrap();
            let b: Vec<u8> = all.iter().flat_map(|v| v.to_le_bytes()).collect();
            f.write_all(&b).unwrap();
            println!(
                "{:?}: {} values {:?} in {:?}",
                t.codec,
                all.len(),
                t.kind,
                begun.elapsed()
            );
        }
    }
}
