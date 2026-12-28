//! `coggg --media`: reads [`Order`]s on its standard input and writes
//! [`News`] on its standard output.

use super::player::{AudioParts, Player, VideoParts};
use super::{News, Order, WireTrack, CODECS};
use coggg_browser::wire::{from_bytes, read_frame, to_bytes, write_frame};
use coggg_media::film::Kind;
use coggg_media::system;
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Sound that comes as it is played.
struct Live {
    speaker: Box<dyn system::Speaker>,
    begun: bool,
    /// Moments that came, and how many of them the page knows were heard.
    given: f64,
    told: f64,
    /// When it last told the page of more.
    moved: Instant,
}

/// How long to look for news of sound that is on its way out already. A
/// loudspeaker may stand still for a while.
const LAST_SOUND: Duration = Duration::from_secs(5);

/// What must be there before it begins, in moments.
const LIVE_FIRST: usize = 1024;

/// A sound that is being unpacked.
struct Unpacking {
    decoder: Box<dyn system::Sounds>,
    rate: u32,
    channels: u16,
    /// Values that were sent.
    sent: usize,
}

/// Most values one unpacked sound may have: 1 GB.
const MOST_VALUES: usize = 256 << 20;

/// What isn't a film.
#[derive(Default)]
struct Others {
    live: HashMap<u64, Live>,
    unpacking: HashMap<u64, Unpacking>,
}

impl Others {
    fn tell(&mut self, news: &mut Vec<News>) -> Duration {
        for (id, l) in &mut self.live {
            let moments = l.speaker.heard();
            if moments != l.told {
                (l.told, l.moved) = (moments, Instant::now());
                news.push(News::Heard {
                    player: *id,
                    moments,
                });
            }
        }
        // The page gives more once it knows what was heard: also of what no
        // longer waits here, but is with the system and wasn't heard yet.
        let sounds = self.live.values().any(|l| {
            let left = l.told + 1.0 < l.given && l.moved.elapsed() < LAST_SOUND;
            l.begun && (l.speaker.waiting() > 0 || left)
        });
        Duration::from_millis(if sounds { 5 } else { 60_000 })
    }

    fn unpack(
        &mut self,
        ask: u64,
        track: Option<WireTrack>,
        packets: Vec<super::Packed>,
        last: bool,
        news: &mut Vec<News>,
    ) {
        if let Some(t) = track {
            let read = t.track().ok_or("a track that makes no sense".to_string());
            let made = read.and_then(|t| match t.kind {
                Kind::Audio { rate, channels } => Ok((system::sounds(&t)?, rate, channels)),
                Kind::Video { .. } => Err("not a sound".into()),
            });
            match made {
                Ok((decoder, rate, channels)) => {
                    let u = Unpacking {
                        decoder,
                        rate,
                        channels,
                        sent: 0,
                    };
                    self.unpacking.insert(ask, u);
                }
                Err(why) => news.push(News::Failed { player: ask, why }),
            }
        }
        let Some(u) = self.unpacking.get_mut(&ask) else {
            return;
        };
        let mut values: Vec<f32> = Vec::new();
        let mut parts = Vec::new();
        for p in packets {
            // A damaged one leaves a gap.
            let _ = u.decoder.feed(&p.bytes.0, &mut values);
            if values.len() > 1 << 20 {
                parts.push(std::mem::take(&mut values));
            }
        }
        parts.push(values);
        u.sent += parts.iter().map(Vec::len).sum::<usize>();
        if u.sent > MOST_VALUES {
            self.unpacking.remove(&ask);
            let why = "the sound is too long".into();
            return news.push(News::Failed { player: ask, why });
        }
        let n = parts.len();
        for (i, p) in parts.into_iter().enumerate() {
            let sound = p.iter().flat_map(|v| v.to_ne_bytes()).collect();
            news.push(News::Unpacked {
                ask,
                rate: u.rate,
                channels: u.channels.into(),
                sound: coggg_browser::wire::Bytes(sound),
                last: last && i + 1 == n,
            });
        }
        if last {
            self.unpacking.remove(&ask);
        }
    }
}

/// Most films one page's process plays at once.
const MOST_PLAYERS: usize = 32;

pub fn run() -> i32 {
    let quiet = std::env::args().any(|a| a == "--no-sound");
    system::prepare();
    let sandbox = match std::env::args().any(|a| a == "--no-sandbox") {
        true => "no sandbox (asked for)".into(),
        false => crate::room::sandbox::enter_media(),
    };
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("orders".into())
        .spawn(move || {
            let mut input = std::io::stdin().lock();
            while let Ok(Some(b)) = read_frame(&mut input) {
                // A page's process that says nonsense is not trusted.
                let Ok(o) = from_bytes::<Order>(&b) else {
                    break;
                };
                if tx.send(o).is_err() {
                    break;
                }
            }
        });
    let mut players: HashMap<u64, Player> = HashMap::new();
    let mut others = Others::default();
    let mut news = vec![News::Hello { sandbox }];
    if let Some(what) = system::missing() {
        news.push(News::Missing { what: what.into() });
    }
    let mut wait = Duration::ZERO;
    loop {
        let mut order = match rx.recv_timeout(wait) {
            Ok(o) => Some(o),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return 0,
        };
        while let Some(o) = order {
            obey(o, &mut players, &mut others, &mut news, quiet);
            order = rx.try_recv().ok();
        }
        wait = others.tell(&mut news);
        players.retain(|id, p| match p.work(Instant::now(), &mut news) {
            Ok(w) => {
                wait = wait.min(w);
                true
            }
            Err(why) => {
                news.push(News::Failed { player: *id, why });
                false
            }
        });
        let mut out = std::io::stdout().lock();
        for n in news.drain(..) {
            if write_frame(&mut out, &to_bytes(&n)).is_err() {
                return 0;
            }
        }
    }
}

fn obey(
    o: Order,
    players: &mut HashMap<u64, Player>,
    others: &mut Others,
    news: &mut Vec<News>,
    quiet: bool,
) {
    let now = Instant::now();
    match o {
        Order::Open {
            player,
            video,
            audio,
            size,
        } => {
            if players.len() >= MOST_PLAYERS {
                let why = "too many films at once".into();
                return news.push(News::Failed { player, why });
            }
            match open(video, audio, quiet) {
                Ok((v, a)) => {
                    let mut p = Player::new(player, v, a);
                    if size.0 > 0 && size.1 > 0 {
                        p.size(size.0, size.1);
                    }
                    players.insert(player, p);
                }
                Err(why) => news.push(News::Failed { player, why }),
            }
        }
        Order::Can { ask, codec, config } => {
            let codec = CODECS.get(usize::from(codec));
            let can = codec.is_some_and(|c| system::can(*c, &config.0));
            news.push(News::Answer { ask, can });
        }
        Order::Close { player } => {
            players.remove(&player);
            others.live.remove(&player);
            others.unpacking.remove(&player);
        }
        Order::Live { player, rate } => {
            if others.live.len() >= MOST_PLAYERS {
                let why = "too many sounds at once".into();
                return news.push(News::Failed { player, why });
            }
            let rate = rate.clamp(1000, 768_000);
            let live = Live {
                speaker: speaker(rate, 2, quiet),
                begun: false,
                given: 0.0,
                told: -1.0,
                moved: Instant::now(),
            };
            others.live.insert(player, live);
        }
        Order::Pour { player, sound } => {
            if let Some(l) = others.live.get_mut(&player) {
                let one = |c: &[u8; 4]| f32::from_ne_bytes(*c);
                let values: Vec<f32> = sound.0.as_chunks().0.iter().map(one).collect();
                l.speaker.put(&values);
                l.given += (values.len() / 2) as f64;
                if !l.begun && l.speaker.waiting() >= LIVE_FIRST {
                    l.begun = true;
                    l.speaker.volume(1.0);
                    l.speaker.pause(false);
                }
            }
        }
        Order::Unpack {
            ask,
            track,
            packets,
            last,
        } => others.unpack(ask, track, packets, last, news),
        Order::Feed {
            player,
            video,
            track,
            packets,
            last,
        } => {
            let Some(p) = players.get_mut(&player) else {
                return;
            };
            let fed = match video {
                true => open(track, None, quiet).and_then(|n| p.feed_video(packets, last, n.0)),
                false => open(None, track, quiet).and_then(|n| p.feed_audio(packets, last, n.1)),
            };
            if let Err(why) = fed {
                players.remove(&player);
                news.push(News::Failed { player, why });
            }
        }
        Order::Seek { player, at, turn } => {
            if let Some(p) = players.get_mut(&player) {
                p.seek(at, turn);
            }
        }
        Order::Play { player, play } => {
            if let Some(p) = players.get_mut(&player) {
                p.play(play);
            }
        }
        Order::Sound {
            player,
            volume,
            speed,
            same_pitch,
        } => {
            if let Some(p) = players.get_mut(&player) {
                p.sound(volume, speed, same_pitch, now);
            }
        }
        Order::Size { player, size } => {
            if let Some(p) = players.get_mut(&player) {
                p.size(size.0, size.1);
            }
        }
        Order::Seen { player } => {
            if let Some(p) = players.get_mut(&player) {
                p.seen();
            }
        }
    }
}

fn speaker(rate: u32, channels: u16, quiet: bool) -> Box<dyn system::Speaker> {
    let silent = || Box::new(Silent::new(rate, channels));
    match quiet {
        true => silent(),
        // A computer without a loudspeaker plays films all the same.
        false => system::speaker(rate, channels).unwrap_or_else(|_| silent()),
    }
}

type Parts = (Option<VideoParts>, Option<AudioParts>);

fn open(video: Option<WireTrack>, audio: Option<WireTrack>, quiet: bool) -> Result<Parts, String> {
    let read = |t: WireTrack| t.track().ok_or("a track that makes no sense");
    let video = match video {
        Some(t) => Some(system::pictures(&read(t)?)?),
        None => None,
    };
    let audio = match audio {
        Some(t) => {
            let t = read(t)?;
            let Kind::Audio { rate, channels } = t.kind else {
                return Err("a sound without a rate".into());
            };
            let speaker = speaker(rate, channels, quiet);
            Some((system::sounds(&t)?, speaker, rate, channels))
        }
        None => None,
    };
    Ok((video, audio))
}

/// A loudspeaker that nobody hears: it only takes its time.
struct Silent {
    rate: f64,
    speed: f64,
    /// Moments that were given, and heard before `since`.
    given: f64,
    heard: f64,
    since: Option<Instant>,
    channels: usize,
}

impl Silent {
    fn new(rate: u32, channels: u16) -> Silent {
        Silent {
            rate: rate.into(),
            speed: 1.0,
            given: 0.0,
            heard: 0.0,
            since: None,
            channels: usize::from(channels.max(1)),
        }
    }
}

impl system::Speaker for Silent {
    fn put(&mut self, values: &[f32]) {
        let heard = system::Speaker::heard(self);
        // It didn't go on while it had nothing.
        (self.heard, self.since) = (heard, self.since.map(|_| Instant::now()));
        self.given += (values.len() / self.channels) as f64;
    }

    fn waiting(&self) -> usize {
        (self.given - system::Speaker::heard(self)).max(0.0) as usize
    }

    fn heard(&self) -> f64 {
        let t = self.since.map_or(0.0, |s| s.elapsed().as_secs_f64());
        (self.heard + t * self.rate * self.speed).min(self.given)
    }

    fn pause(&mut self, pause: bool) {
        self.heard = system::Speaker::heard(self);
        self.since = (!pause).then(Instant::now);
    }

    fn volume(&mut self, _: f32) {}

    fn speed(&mut self, speed: f32, _: bool) {
        self.heard = system::Speaker::heard(self);
        self.since = self.since.map(|_| Instant::now());
        self.speed = speed.into();
    }

    fn clear(&mut self) {
        (self.given, self.heard, self.since) = (0.0, 0.0, None);
    }
}
