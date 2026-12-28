//! Text to bytes and back, random bytes, digests: what the prelude's
//! `TextDecoder`, `atob`, `crypto` and the rest ask of the browser.

use crate::{arg_str, host, s};
use coggg_engine::objects;
use coggg_js::heap::Args;
use coggg_js::value::Value;
use coggg_js::vm::{Res, Vm};
use ring::rand::SecureRandom;
use url::{form_urlencoded, quirks, Url};

/// The bytes of an argument: a buffer or a view on one.
fn arg_bytes(vm: &mut Vm, a: Args, i: usize) -> Res<Vec<u8>> {
    let v = vm.arg(a, i);
    match vm.source_bytes(&v) {
        Some(b) => Ok(b),
        None => vm.type_error("the value is not made of bytes"),
    }
}

/// UTF-8 and how many bytes at the end are the beginning of a character;
/// `None` if there is anything else wrong and `fatal` is asked for.
fn utf8(mut b: &[u8], last: bool, fatal: bool) -> Option<(String, usize)> {
    let mut out = String::with_capacity(b.len());
    loop {
        match std::str::from_utf8(b) {
            Ok(t) => {
                out.push_str(t);
                return Some((out, 0));
            }
            Err(e) => {
                let (good, bad) = b.split_at(e.valid_up_to());
                out.push_str(&String::from_utf8_lossy(good));
                match e.error_len() {
                    None if !last => return Some((out, bad.len())),
                    _ if fatal => return None,
                    None => {
                        out.push('\u{fffd}');
                        return Some((out, 0));
                    }
                    Some(n) => {
                        out.push('\u{fffd}');
                        b = &bad[n..];
                    }
                }
            }
        }
    }
}

fn decode(name: &str, b: &[u8], last: bool, fatal: bool) -> Option<(String, usize)> {
    if name == "utf-8" {
        return utf8(b, last, fatal);
    }
    let encoding = encoding_rs::Encoding::for_label(name.as_bytes())?;
    let held = match (last, encoding.is_single_byte()) {
        (true, _) | (_, true) => 0,
        // Two bytes to a unit: an odd one, or half of a pair of units, waits.
        _ if name.starts_with("utf-16") => {
            let odd = b.len() % 2;
            let even = &b[..b.len() - odd];
            let high = usize::from(name == "utf-16le");
            let pair = even.len() >= 2 && even[even.len() - 2 + high] & 0xfc == 0xd8;
            odd + if pair { 2 } else { 0 }
        }
        // Others change their mind in the middle: all waits for the end.
        _ => b.len(),
    };
    let (text, wrong) = encoding.decode_without_bom_handling(&b[..b.len() - held]);
    if wrong && fatal {
        return None;
    }
    Some((text.into_owned(), held))
}

fn digest(name: &str) -> Option<&'static ring::digest::Algorithm> {
    Some(match name {
        "SHA-1" => &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        "SHA-256" => &ring::digest::SHA256,
        "SHA-384" => &ring::digest::SHA384,
        "SHA-512" => &ring::digest::SHA512,
        _ => return None,
    })
}

fn signing(name: &str) -> Option<ring::hmac::Algorithm> {
    Some(match name {
        "SHA-1" => ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        "SHA-256" => ring::hmac::HMAC_SHA256,
        "SHA-384" => ring::hmac::HMAC_SHA384,
        "SHA-512" => ring::hmac::HMAC_SHA512,
        _ => return None,
    })
}

/// What scripts see of an address: its href and then each part.
fn parts_of(vm: &mut Vm, u: &Url) -> Value {
    // Extensions are sites as well.
    let site = match u.host_str() {
        Some(h) if u.scheme() == "chrome-extension" => format!("chrome-extension://{h}"),
        _ => quirks::origin(u),
    };
    let parts = [
        quirks::href(u),
        quirks::protocol(u),
        quirks::username(u),
        quirks::password(u),
        quirks::host(u),
        quirks::hostname(u),
        quirks::port(u),
        quirks::pathname(u),
        quirks::search(u),
        quirks::hash(u),
        &site,
    ];
    let parts = parts.map(s).to_vec();
    Value::Obj(vm.new_array(parts))
}

/// The site as `blob:` addresses name it.
fn site_of(origin: &str) -> &str {
    if origin.is_empty() {
        "null"
    } else {
        origin
    }
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_encode", 1, |vm, a| {
        let t = arg_str(vm, a, 0)?;
        vm.bytes_value(t.as_bytes())
    });
    native!(vm, "__c_encoding", 1, |vm, a| {
        let label = arg_str(vm, a, 0)?;
        let e = encoding_rs::Encoding::for_label_no_replacement(label.as_bytes());
        Ok(e.map_or(Value::Null, |e| s(&e.name().to_ascii_lowercase())))
    });
    native!(vm, "__c_decode", 4, |vm, a| {
        // decode(name, bytes, last, fatal): [text, bytes to bring again] or null
        let name = arg_str(vm, a, 0)?;
        let b = arg_bytes(vm, a, 1)?;
        let (last, fatal) = (vm.arg(a, 2).truthy(), vm.arg(a, 3).truthy());
        Ok(match decode(&name, &b, last, fatal) {
            Some((text, held)) => {
                let both = vec![s(&text), Value::from(held as f64)];
                Value::Obj(vm.new_array(both))
            }
            None => Value::Null,
        })
    });
    native!(vm, "__c_latin", 1, |vm, a| {
        // One character for each byte.
        let b = arg_bytes(vm, a, 0)?;
        Ok(s(&b.iter().map(|c| *c as char).collect::<String>()))
    });
    native!(vm, "__c_fromLatin", 1, |vm, a| {
        let t = arg_str(vm, a, 0)?;
        let b: Option<Vec<u8>> = t.chars().map(|c| u8::try_from(c as u32).ok()).collect();
        match b {
            Some(b) => vm.bytes_value(&b),
            None => Ok(Value::Null),
        }
    });
    native!(vm, "__c_random", 1, |vm, a| {
        let n = vm.arg(a, 0).num().unwrap_or(0.0).clamp(0.0, 65536.0) as usize;
        let mut b = vec![0; n];
        if ring::rand::SystemRandom::new().fill(&mut b).is_err() {
            return vm.type_error("the system has no random numbers");
        }
        vm.bytes_value(&b)
    });
    // `URL.createObjectURL`: object(type, bytes), the address.
    native!(vm, "__c_object", 2, |vm, a| {
        let (kind, bytes) = (arg_str(vm, a, 0)?, arg_bytes(vm, a, 1)?);
        let mut b = [0; 16];
        if ring::rand::SystemRandom::new().fill(&mut b).is_err() {
            return vm.type_error("the system has no random numbers");
        }
        b[6] = b[6] & 0x0f | 0x40;
        b[8] = b[8] & 0x3f | 0x80;
        let mut name = String::new();
        for (i, b) in b.iter().enumerate() {
            let dash = if matches!(i, 4 | 6 | 8 | 10) { "-" } else { "" };
            name += &format!("{dash}{b:02x}");
        }
        let bytes = std::sync::Arc::new(bytes);
        let object = objects::Object { kind, bytes };
        host(vm, |h| {
            let origin = site_of(&h.env.origin);
            Ok(s(&objects::keep(h.objects, origin, &name, object)))
        })
    });
    // Whether something is at an address of the page's own site.
    native!(vm, "__c_isObject", 1, |vm, a| {
        let u = arg_str(vm, a, 0)?;
        host(vm, |h| {
            let there = objects::is_there(&u, site_of(&h.env.origin));
            Ok(Value::from(there))
        })
    });
    native!(vm, "__c_dropObject", 1, |vm, a| {
        let u = arg_str(vm, a, 0)?;
        host(vm, |h| {
            objects::take_back(&u, site_of(&h.env.origin));
            Ok(Value::Undefined)
        })
    });
    native!(vm, "__c_digest", 2, |vm, a| {
        let name = arg_str(vm, a, 0)?;
        let b = arg_bytes(vm, a, 1)?;
        match digest(&name) {
            Some(d) => vm.bytes_value(ring::digest::digest(d, &b).as_ref()),
            None => vm.type_error("unknown digest"),
        }
    });
    native!(vm, "__c_hmac", 3, |vm, a| {
        let name = arg_str(vm, a, 0)?;
        let (key, b) = (arg_bytes(vm, a, 1)?, arg_bytes(vm, a, 2)?);
        match signing(&name) {
            Some(d) => {
                let key = ring::hmac::Key::new(d, &key);
                vm.bytes_value(ring::hmac::sign(&key, &b).as_ref())
            }
            None => vm.type_error("unknown digest"),
        }
    });
    native!(vm, "__c_url", 2, |vm, a| {
        // url(text, base or null): the parts, or null
        let text = arg_str(vm, a, 0)?;
        let base = match vm.arg(a, 1) {
            v if v.is_nullish() => None,
            _ => match Url::parse(&arg_str(vm, a, 1)?) {
                Ok(u) => Some(u),
                Err(_) => return Ok(Value::Null),
            },
        };
        Ok(match Url::options().base_url(base.as_ref()).parse(&text) {
            Ok(u) => parts_of(vm, &u),
            Err(_) => Value::Null,
        })
    });
    native!(vm, "__c_urlSet", 3, |vm, a| {
        let Ok(mut u) = Url::parse(&arg_str(vm, a, 0)?) else {
            return Ok(Value::Null);
        };
        let (part, v) = (arg_str(vm, a, 1)?, arg_str(vm, a, 2)?);
        let set = match part.as_str() {
            "href" => quirks::set_href(&mut u, &v).is_ok(),
            "protocol" => quirks::set_protocol(&mut u, &v).is_ok(),
            "username" => quirks::set_username(&mut u, &v).is_ok(),
            "password" => quirks::set_password(&mut u, &v).is_ok(),
            "host" => quirks::set_host(&mut u, &v).is_ok(),
            "hostname" => quirks::set_hostname(&mut u, &v).is_ok(),
            "port" => quirks::set_port(&mut u, &v).is_ok(),
            other => {
                match other {
                    "pathname" => quirks::set_pathname(&mut u, &v),
                    "search" => quirks::set_search(&mut u, &v),
                    _ => quirks::set_hash(&mut u, &v),
                }
                true
            }
        };
        Ok(if set { parts_of(vm, &u) } else { Value::Null })
    });
    native!(vm, "__c_form", 1, |vm, a| {
        // `a=1&b=2` as names and values in turn.
        let t = arg_str(vm, a, 0)?;
        let all = form_urlencoded::parse(t.as_bytes());
        let flat = all.flat_map(|(k, v)| [s(&k), s(&v)]).collect();
        Ok(Value::Obj(vm.new_array(flat)))
    });
    native!(vm, "__c_formText", 1, |vm, a| {
        let mut out = form_urlencoded::Serializer::new(String::new());
        if let Value::Obj(o) = vm.arg(a, 0) {
            let len = vm.length_of(o)? as u32;
            for i in (0..len.saturating_sub(1)).step_by(2) {
                let (k, v) = (vm.get(o, i)?, vm.get(o, i + 1)?);
                out.append_pair(&vm.to_str(&k)?.to_rust(), &vm.to_str(&v)?.to_rust());
            }
        }
        Ok(s(&out.finish()))
    });
}
