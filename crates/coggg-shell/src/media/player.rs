//! One film or sound being played: decodes a little ahead, and says which
//! picture is due. The sound is the clock, as an ear hears a gap of a few
//! thousandths of a second and an eye doesn't see it.

use super::{News, Packed};
use coggg_browser::wire::Bytes;
use coggg_media::system::{Picture, Pictures, Sounds, Speaker};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const SECOND: f64 = 1_000_000.0;
/// Pictures that are kept ready. Those of a large film take 8 MB each.
const READY: usize = 5;
/// Pictures that are on their way to the page at most.
const ON_THE_WAY: u32 = 2;
/// Sound that is decoded ahead, in millionths of a second.
const SOUND_AHEAD: i64 = 400_000;
/// Sound that has to be there before it begins to play.
const SOUND_FIRST: i64 = 120_000;
/// Packets that are wanted ahead.
const PACKETS_AHEAD: i64 = 1_000_000;
/// How often the page hears where the film is.
const TELL: Duration = Duration::from_millis(200);
/// Most packets that wait. More are refused: the page's process doesn't
/// keep to what was agreed.
const MOST_PACKETS: usize = 20_000;

/// A track's packets, as far as they have come.
struct Line<T> {
    /// With what is needed from a packet on, if it is packed in another way
    /// than those before it.
    packets: VecDeque<(Packed, Option<T>)>,
    /// There are no more after these.
    last: bool,
    /// More were asked for.
    asked: bool,
}

impl<T> Line<T> {
    fn new() -> Line<T> {
        Line {
            packets: VecDeque::new(),
            last: false,
            asked: false,
        }
    }

    /// How much time the packets are for.
    fn long(&self) -> i64 {
        match (self.packets.front(), self.packets.back()) {
            (Some((a, _)), Some((b, _))) => b.dts + b.length - a.dts,
            _ => 0,
        }
    }

    fn done(&self) -> bool {
        self.last && self.packets.is_empty()
    }

    fn add(&mut self, packets: Vec<Packed>, last: bool, mut new: Option<T>) -> Result<(), String> {
        if self.packets.len() + packets.len() > MOST_PACKETS {
            return Err("too many packets at once".into());
        }
        let each = packets.into_iter().map(|p| (p, new.take()));
        self.packets.extend(each);
        (self.last, self.asked) = (last, false);
        Ok(())
    }
}

struct Video {
    decoder: Box<dyn Pictures>,
    /// The size its pictures should come in, if it isn't their own.
    size: Option<(u32, u32)>,
    line: Line<VideoParts>,
    /// Decoded pictures in the order they are shown, with how long each is.
    ready: Vec<(Picture, i64)>,
    /// When packets that have been decoded are shown, and how long.
    times: VecDeque<(i64, i64)>,
    /// All that is shown before this has been decoded.
    until: i64,
    on_the_way: u32,
    /// The picture that was sent last.
    sent: Option<i64>,
    /// The decoder was told that nothing more comes.
    finished: bool,
}

impl Video {
    /// Put decoded pictures where they belong, but for those over before
    /// `from`.
    fn take(&mut self, pictures: Vec<Picture>, from: i64) {
        for picture in pictures {
            let length = self.times.iter().find(|t| t.0 == picture.pts);
            let length = length.map_or(0, |t| t.1);
            if picture.pts + length <= from && length > 0 {
                continue;
            }
            let i = self.ready.partition_point(|r| r.0.pts <= picture.pts);
            self.ready.insert(i, (picture, length));
        }
    }
}

struct Audio {
    decoder: Box<dyn Sounds>,
    speaker: Box<dyn Speaker>,
    line: Line<AudioParts>,
    rate: f64,
    channels: usize,
    /// What was given to the loudspeaker: from this moment on, which time of
    /// the film it is.
    parts: VecDeque<(f64, i64)>,
    given: f64,
    /// When the sound that was decoded last ends.
    until: Option<i64>,
}

pub struct Player {
    id: u64,
    turn: u32,
    video: Option<Video>,
    audio: Option<Audio>,
    play: bool,
    speed: f32,
    volume: f32,
    same_pitch: bool,
    /// The time of the film at a moment, while it moves without sound.
    at: i64,
    since: Option<Instant>,
    /// Where it was asked to go: what is before it is decoded, not shown.
    from: i64,
    /// It is moving on: it should, and nothing is missing.
    moves: bool,
    told: Option<(Instant, bool)>,
    ended: bool,
}

/// What a track needs to be decoded and heard.
pub type VideoParts = Box<dyn Pictures>;
pub type AudioParts = (Box<dyn Sounds>, Box<dyn Speaker>, u32, u16);

impl Player {
    pub fn new(id: u64, video: Option<VideoParts>, audio: Option<AudioParts>) -> Player {
        Player {
            id,
            turn: 0,
            video: video.map(|decoder| Video {
                decoder,
                size: None,
                line: Line::new(),
                ready: Vec::new(),
                times: VecDeque::new(),
                until: i64::MIN,
                on_the_way: 0,
                sent: None,
                finished: false,
            }),
            audio: audio.map(|(decoder, speaker, rate, channels)| Audio {
                decoder,
                speaker,
                line: Line::new(),
                rate: f64::from(rate.max(1)),
                channels: usize::from(channels.max(1)),
                parts: VecDeque::new(),
                given: 0.0,
                until: None,
            }),
            play: false,
            speed: 1.0,
            volume: 1.0,
            same_pitch: true,
            at: 0,
            since: None,
            from: 0,
            moves: false,
            told: None,
            ended: false,
        }
    }

    pub fn feed_video(
        &mut self,
        packets: Vec<Packed>,
        last: bool,
        new: Option<VideoParts>,
    ) -> Result<(), String> {
        let v = self.video.as_mut();
        v.map_or(Ok(()), |v| v.line.add(packets, last, new))
    }

    pub fn feed_audio(
        &mut self,
        packets: Vec<Packed>,
        last: bool,
        new: Option<AudioParts>,
    ) -> Result<(), String> {
        let a = self.audio.as_mut();
        a.map_or(Ok(()), |a| a.line.add(packets, last, new))
    }

    pub fn seek(&mut self, at: i64, turn: u32) {
        (self.turn, self.from, self.at) = (turn, at, at);
        (self.since, self.ended, self.moves, self.told) = (None, false, false, None);
        if let Some(v) = &mut self.video {
            v.decoder.reset();
            v.line = Line::new();
            v.ready.clear();
            v.times.clear();
            (v.until, v.sent, v.finished) = (i64::MIN, None, false);
        }
        if let Some(a) = &mut self.audio {
            a.decoder.reset();
            a.speaker.pause(true);
            a.speaker.clear();
            a.parts.clear();
            a.given = 0.0;
            a.line = Line::new();
            a.until = None;
        }
    }

    pub fn play(&mut self, play: bool) {
        self.play = play;
    }

    pub fn sound(&mut self, volume: f32, speed: f32, same_pitch: bool, now: Instant) {
        self.at = self.time(now);
        self.since = self.since.map(|_| now);
        self.speed = if speed.is_finite() {
            speed.clamp(0.0625, 16.0)
        } else {
            1.0
        };
        (self.volume, self.same_pitch) = (volume, same_pitch);
        if let Some(a) = &mut self.audio {
            a.speaker.volume(volume);
            a.speaker.speed(self.speed, same_pitch);
        }
    }

    pub fn size(&mut self, w: u32, h: u32) {
        if let Some(v) = &mut self.video {
            let size = (w.min(8192), h.min(8192));
            v.size = Some(size);
            v.decoder.scale(size.0, size.1);
        }
    }

    pub fn seen(&mut self) {
        if let Some(v) = &mut self.video {
            v.on_the_way = v.on_the_way.saturating_sub(1);
        }
    }

    /// The time of the film now.
    fn time(&self, now: Instant) -> i64 {
        if let Some(t) = self.heard() {
            return t.max(self.from);
        }
        let since = self.since.map_or(Duration::ZERO, |s| now - s);
        self.at + (since.as_secs_f64() * SECOND * f64::from(self.speed)) as i64
    }

    /// The time of the film by its sound, while there is any.
    fn heard(&self) -> Option<i64> {
        let a = self.audio.as_ref()?;
        if a.line.done() && a.speaker.waiting() == 0 {
            return None;
        }
        let heard = a.speaker.heard();
        let part = a.parts.iter().rev().find(|p| p.0 <= heard)?;
        Some(part.1 + ((heard - part.0) / a.rate * SECOND) as i64)
    }

    /// Do what is due. Returns when to come again at the latest.
    pub fn work(&mut self, now: Instant, out: &mut Vec<News>) -> Result<Duration, String> {
        self.decode_sound()?;
        self.decode_pictures()?;
        fn wants<T>(l: &mut Line<T>) -> bool {
            let wants = !l.last && !l.asked && l.long() < PACKETS_AHEAD;
            l.asked |= wants;
            wants
        }
        let video = self.video.as_mut().is_some_and(|v| wants(&mut v.line));
        let audio = self.audio.as_mut().is_some_and(|a| wants(&mut a.line));
        for (video, _) in [(true, video), (false, audio)].into_iter().filter(|w| w.1) {
            out.push(News::Want {
                player: self.id,
                turn: self.turn,
                video,
            });
        }
        self.go_on(now);
        let t = self.time(now);
        self.show(t, out);
        self.tell(now, t, out);
        Ok(self.until_next(t))
    }

    /// Begin, stop, or go on without the sound where that has ended.
    fn go_on(&mut self, now: Instant) {
        let t = self.time(now);
        let sound = self.audio.as_ref().is_none_or(|a| {
            let waits = a.speaker.waiting() as f64 / a.rate * SECOND;
            let enough = if self.moves { 1.0 } else { SOUND_FIRST as f64 };
            waits >= enough || a.line.done()
        });
        let picture = self.video.as_ref().is_none_or(|v| {
            // The picture for now, or the next one; the last one stays.
            v.line.done() || v.sent.is_some() && self.moves && v.until > t || !v.ready.is_empty()
        });
        let should = self.play && sound && picture && !self.ended;
        if should == self.moves {
            // The sound ended before the pictures: a plain clock goes on.
            if self.moves && self.since.is_none() && self.heard().is_none() {
                self.since = Some(now);
            }
            if let (Some(_), Some(h)) = (self.since, self.heard()) {
                (self.at, self.since) = (h, None);
            }
            if self.moves {
                self.at = if self.since.is_some() { self.at } else { t };
            }
            return;
        }
        self.at = t;
        self.moves = should;
        self.since = (should && self.heard().is_none()).then_some(now);
        if let Some(a) = &mut self.audio {
            a.speaker.pause(!should);
        }
    }

    fn decode_sound(&mut self) -> Result<(), String> {
        let from = self.from;
        let (speed, volume, same_pitch) = (self.speed, self.volume, self.same_pitch);
        let runs = self.moves;
        let Some(a) = &mut self.audio else {
            return Ok(());
        };
        while a.speaker.waiting() < (SOUND_AHEAD as f64 / SECOND * a.rate) as usize {
            // Another loudspeaker has to wait until this one is done.
            if let Some((_, Some((_, _, rate, channels)))) = a.line.packets.front() {
                let same = (f64::from(*rate), usize::from(*channels)) == (a.rate, a.channels);
                if !same && a.speaker.waiting() > 0 {
                    break;
                }
            }
            let Some((p, new)) = a.line.packets.pop_front() else {
                break;
            };
            if let Some((decoder, mut speaker, rate, channels)) = new {
                a.decoder = decoder;
                let (rate, channels) = (f64::from(rate.max(1)), usize::from(channels.max(1)));
                if (rate, channels) != (a.rate, a.channels) {
                    speaker.volume(volume);
                    speaker.speed(speed, same_pitch);
                    speaker.pause(!runs);
                    (a.speaker, a.rate, a.channels) = (speaker, rate, channels);
                    a.parts.clear();
                    a.given = 0.0;
                }
            }
            let mut values = Vec::new();
            // A damaged packet is a short silence, not the end of the sound.
            if a.decoder.feed(&p.bytes.0, &mut values).is_err() {
                let n = (p.length.max(0) as f64 / SECOND * a.rate) as usize;
                values = vec![0.0; n.min(a.rate as usize) * a.channels];
            }
            let mut moments = values.len() / a.channels;
            if moments == 0 {
                continue;
            }
            let of = |m: usize| (m as f64 / a.rate * SECOND) as i64;
            // Decoders give the sound a little later than they are given it,
            // so its time goes on from what was before, if that is near.
            let mut pts = match a.until {
                Some(u) if (u - p.pts).abs() < 150_000 => u,
                _ => p.pts,
            };
            a.until = Some(pts + of(moments));
            // What is before the beginning isn't heard.
            let mut skip = 0;
            if pts < from {
                skip = (((from - pts) as f64 / SECOND * a.rate) as usize).min(moments);
                pts += of(skip);
                moments -= skip;
            }
            if moments == 0 {
                continue;
            }
            // A gap in the film is one in the sound.
            let end = a
                .parts
                .back()
                .map(|p| p.1 + of_moments(a.given - p.0, a.rate));
            if end.is_none_or(|e| (e - pts).abs() > 2000) {
                a.parts.push_back((a.given, pts));
            }
            a.speaker.put(&values[skip * a.channels..]);
            a.given += moments as f64;
        }
        // Parts that are over aren't needed any more.
        let heard = a.speaker.heard();
        while a.parts.len() > 1 && a.parts[1].0 <= heard {
            a.parts.pop_front();
        }
        Ok(())
    }

    fn decode_pictures(&mut self) -> Result<(), String> {
        let from = self.from;
        let Some(v) = &mut self.video else {
            return Ok(());
        };
        let (mut bad, mut why) = (0, String::new());
        while v.ready.len() < READY {
            let Some((p, new)) = v.line.packets.pop_front() else {
                break;
            };
            if let Some(mut d) = new {
                if let Some((w, h)) = v.size {
                    d.scale(w, h);
                }
                v.decoder = d;
                v.finished = false;
            }
            let end = p.pts + p.length;
            v.times.push_back((p.pts, p.length));
            if v.times.len() > 256 {
                v.times.pop_front();
            }
            let mut out = Vec::new();
            let shown = end > from || p.length == 0;
            if let Err(e) = v.decoder.feed(&p.bytes.0, p.pts, shown, &mut out) {
                (bad, why) = (bad + 1, e);
                // One picture may be damaged, not all of them.
                if bad > 60 {
                    return Err(why);
                }
            }
            v.take(out, from);
            // Those that are decoded later are shown later than this.
            let next = v.line.packets.front().map(|n| n.0.dts);
            v.until = next.unwrap_or(if v.line.last { i64::MAX } else { p.dts });
        }
        if v.line.done() {
            v.until = i64::MAX;
            if !v.finished {
                v.finished = true;
                let mut out = Vec::new();
                v.decoder.finish(&mut out);
                v.take(out, from);
            }
        }
        // Some decoders keep pictures for a while: none of those comes
        // before the earliest of them.
        if let Some(held) = v.decoder.holds() {
            v.until = v.until.min(held);
        }
        if bad > 0 && v.ready.is_empty() && v.sent.is_none() && v.line.done() {
            return Err(why);
        }
        Ok(())
    }

    /// Send the picture that is due.
    fn show(&mut self, t: i64, out: &mut Vec<News>) {
        let (id, turn) = (self.id, self.turn);
        let Some(v) = &mut self.video else { return };
        // Of those whose time has come only the last one is of use. The
        // first one after a seek is shown in any case.
        let sure = v.ready.iter().filter(|r| r.0.pts < v.until).count();
        let due = v.ready[..sure].iter().filter(|r| r.0.pts <= t).count();
        let i = match (due, v.sent) {
            (0, None) if sure > 0 => 0,
            (0, _) => return,
            (n, _) => n - 1,
        };
        if v.on_the_way >= ON_THE_WAY {
            return;
        }
        v.ready.drain(..i);
        let (p, _) = v.ready.remove(0);
        v.sent = Some(p.pts);
        v.on_the_way += 1;
        out.push(News::Picture {
            player: id,
            turn,
            pts: p.pts,
            size: (p.width, p.height),
            pixels: Bytes(p.pixels),
        });
    }

    fn tell(&mut self, now: Instant, t: i64, out: &mut Vec<News>) {
        let player = self.id;
        let news = |moves| News::Time {
            player,
            turn: self.turn,
            at: t,
            moves,
        };
        let sound = self.audio.as_ref().is_none_or(|a| {
            // Without a loudspeaker's clock the last of it can't be heard.
            a.line.done() && a.speaker.waiting() == 0
        });
        let pictures = self.video.as_ref().is_none_or(|v| {
            let last = v.times.iter().map(|x| x.0 + x.1).max();
            v.line.done() && v.ready.is_empty() && last.is_none_or(|l| t >= l)
        });
        if self.play && self.moves && sound && pictures && !self.ended {
            (self.ended, self.moves) = (true, false);
            (self.at, self.since) = (t, None);
            if let Some(a) = &mut self.audio {
                a.speaker.pause(true);
            }
            out.push(news(false));
            out.push(News::Ended {
                player,
                turn: self.turn,
            });
            return;
        }
        let due = match self.told {
            None => true,
            Some((at, moved)) => moved != self.moves || self.moves && now - at >= TELL,
        };
        if due {
            self.told = Some((now, self.moves));
            out.push(news(self.moves));
        }
    }

    /// How long nothing is due.
    fn until_next(&self, t: i64) -> Duration {
        if !self.moves {
            // Until someone says something.
            return Duration::from_millis(if self.play { 10 } else { 250 });
        }
        let mut wait = 20_000;
        if let Some(v) = &self.video {
            if let Some((p, _)) = v.ready.first() {
                wait = wait.min(((p.pts - t) as f64 / f64::from(self.speed)) as i64);
            }
            if v.ready.len() < READY && !v.line.packets.is_empty() {
                wait = 0;
            }
        }
        Duration::from_micros(wait.max(500) as u64)
    }
}

fn of_moments(m: f64, rate: f64) -> i64 {
    (m / rate * SECOND) as i64
}
