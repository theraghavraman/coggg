//! Print what is in a film: `packets FILE [SECONDS]`, from that time on.

use coggg_media::data::Data;

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("a file");
    let from: Option<f64> = args.next().and_then(|t| t.parse().ok());
    let d = Data::whole(&std::fs::read(file).expect("the file"));
    let mut film = match coggg_media::open(&d) {
        Ok(f) => f,
        Err(e) => {
            println!("no: {e:?}");
            return;
        }
    };
    for (i, t) in film.tracks.iter().enumerate() {
        println!(
            "track {i} {:?} {:?} config {} {}",
            t.kind,
            t.codec,
            t.config.len(),
            t.language
        );
    }
    let t = (from.unwrap_or(0.0) * 1e6) as i64;
    for i in 0..film.tracks.len() {
        let mut c = match film.seek(&d, t, &[i]) {
            Ok(c) => c,
            Err(e) => {
                println!("seek: {e:?}");
                continue;
            }
        };
        loop {
            match film.next(&d, &mut c, i) {
                Ok(Some(p)) => {
                    let s = p.sample;
                    println!(
                        "p {i} {} {} {} {} {}",
                        s.pts,
                        s.dts,
                        s.length,
                        p.bytes.len(),
                        u8::from(s.key)
                    );
                }
                Ok(None) => break,
                Err(e) => {
                    println!("stop: {e:?}");
                    break;
                }
            }
        }
    }
    println!("duration {:?}", film.duration(&d));
    println!("buffered {:?}", film.buffered(&d, &[0]));
}
