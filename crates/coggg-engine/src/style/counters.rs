//! The ready-made counter styles of CSS Counter Styles 3 that `list-style-type`
//! names, beyond the few that have their own `ListStyle`: how each writes a
//! list item's number.

/// How a style writes a number.
enum System {
    /// Positional digits, from the first one's code point up.
    Numeric(char),
    /// Like a, b, … z, aa, ab: one symbol per char. Starts at 1.
    Alphabetic(&'static str),
    /// Sums of symbols, largest first, up to the given largest number.
    Additive(&'static [(usize, &'static str)], usize),
    /// Chinese, Japanese and Korean longhand numbers, below 10,000.
    Longhand(&'static Longhand),
}

struct Longhand {
    /// The ten digits, zero first.
    digits: [&'static str; 10],
    /// Tens, hundreds and thousands.
    marks: [&'static str; 3],
    /// Which digit 1s are left out before a mark: none, only a leading 1 before
    /// tens (Chinese), or every one (Japanese, Korean hanja).
    ones: Ones,
    /// Whether a zero inside the number is written once (Chinese) or not at all.
    zero_inside: bool,
}

#[derive(PartialEq)]
enum Ones {
    Kept,
    LeadingTen,
    All,
}

struct Style {
    name: &'static str,
    system: System,
    suffix: &'static str,
}

const CJK: &str = "、";

const fn numeric(name: &'static str, zero: char) -> Style {
    Style {
        name,
        system: System::Numeric(zero),
        suffix: ".",
    }
}

static STYLES: &[Style] = &[
    numeric("arabic-indic", '\u{660}'),
    numeric("persian", '\u{6F0}'),
    numeric("urdu", '\u{6F0}'),
    numeric("devanagari", '\u{966}'),
    numeric("bengali", '\u{9E6}'),
    numeric("gurmukhi", '\u{A66}'),
    numeric("gujarati", '\u{AE6}'),
    numeric("oriya", '\u{B66}'),
    numeric("tamil", '\u{BE6}'),
    numeric("telugu", '\u{C66}'),
    numeric("kannada", '\u{CE6}'),
    numeric("malayalam", '\u{D66}'),
    numeric("thai", '\u{E50}'),
    numeric("lao", '\u{ED0}'),
    numeric("tibetan", '\u{F20}'),
    numeric("myanmar", '\u{1040}'),
    numeric("khmer", '\u{17E0}'),
    numeric("mongolian", '\u{1810}'),
    Style { name: "cjk-decimal", system: System::Numeric('\u{0}'), suffix: CJK },
    Style {
        name: "lower-greek",
        system: System::Alphabetic("αβγδεζηθικλμνξοπρστυφχψω"),
        suffix: ".",
    },
    Style {
        name: "hiragana",
        system: System::Alphabetic(
            "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん",
        ),
        suffix: CJK,
    },
    Style {
        name: "katakana",
        system: System::Alphabetic(
            "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン",
        ),
        suffix: CJK,
    },
    Style {
        name: "hiragana-iroha",
        system: System::Alphabetic(
            "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす",
        ),
        suffix: CJK,
    },
    Style {
        name: "katakana-iroha",
        system: System::Alphabetic(
            "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス",
        ),
        suffix: CJK,
    },
    Style {
        name: "hangul",
        system: System::Alphabetic("가나다라마바사아자차카타파하"),
        suffix: ".",
    },
    Style {
        name: "hangul-consonant",
        system: System::Alphabetic("ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ"),
        suffix: ".",
    },
    Style {
        name: "cjk-earthly-branch",
        system: System::Alphabetic("子丑寅卯辰巳午未申酉戌亥"),
        suffix: CJK,
    },
    Style {
        name: "cjk-heavenly-stem",
        system: System::Alphabetic("甲乙丙丁戊己庚辛壬癸"),
        suffix: CJK,
    },
    Style {
        name: "hebrew",
        system: System::Additive(
            &[
                (10000, "י׳"),
                (9000, "ט׳"),
                (8000, "ח׳"),
                (7000, "ז׳"),
                (6000, "ו׳"),
                (5000, "ה׳"),
                (4000, "ד׳"),
                (3000, "ג׳"),
                (2000, "ב׳"),
                (1000, "א׳"),
                (400, "ת"),
                (300, "ש"),
                (200, "ר"),
                (100, "ק"),
                (90, "צ"),
                (80, "פ"),
                (70, "ע"),
                (60, "ס"),
                (50, "נ"),
                (40, "מ"),
                (30, "ל"),
                (20, "כ"),
                (19, "יט"),
                (18, "יח"),
                (17, "יז"),
                (16, "טז"),
                (15, "טו"),
                (10, "י"),
                (9, "ט"),
                (8, "ח"),
                (7, "ז"),
                (6, "ו"),
                (5, "ה"),
                (4, "ד"),
                (3, "ג"),
                (2, "ב"),
                (1, "א"),
            ],
            10999,
        ),
        suffix: ".",
    },
    Style { name: "armenian", system: System::Additive(UPPER_ARMENIAN, 9999), suffix: "." },
    Style { name: "upper-armenian", system: System::Additive(UPPER_ARMENIAN, 9999), suffix: "." },
    Style { name: "lower-armenian", system: System::Additive(LOWER_ARMENIAN, 9999), suffix: "." },
    Style {
        name: "georgian",
        system: System::Additive(
            &[
                (10000, "ჵ"),
                (9000, "ჰ"),
                (8000, "ჯ"),
                (7000, "ჴ"),
                (6000, "ხ"),
                (5000, "ჭ"),
                (4000, "წ"),
                (3000, "ძ"),
                (2000, "ც"),
                (1000, "ჩ"),
                (900, "შ"),
                (800, "ყ"),
                (700, "ღ"),
                (600, "ქ"),
                (500, "ფ"),
                (400, "ჳ"),
                (300, "ტ"),
                (200, "ს"),
                (100, "რ"),
                (90, "ჟ"),
                (80, "პ"),
                (70, "ო"),
                (60, "ჲ"),
                (50, "ნ"),
                (40, "მ"),
                (30, "ლ"),
                (20, "კ"),
                (10, "ი"),
                (9, "თ"),
                (8, "ჱ"),
                (7, "ზ"),
                (6, "ვ"),
                (5, "ე"),
                (4, "დ"),
                (3, "გ"),
                (2, "ბ"),
                (1, "ა"),
            ],
            19999,
        ),
        suffix: ".",
    },
    Style {
        name: "japanese-informal",
        system: System::Longhand(&Longhand {
            digits: ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
            marks: ["十", "百", "千"],
            ones: Ones::All,
            zero_inside: false,
        }),
        suffix: CJK,
    },
    Style {
        name: "japanese-formal",
        system: System::Longhand(&Longhand {
            digits: ["零", "壱", "弐", "参", "四", "伍", "六", "七", "八", "九"],
            marks: ["拾", "百", "阡"],
            ones: Ones::Kept,
            zero_inside: false,
        }),
        suffix: CJK,
    },
    Style {
        name: "korean-hangul-formal",
        system: System::Longhand(&Longhand {
            digits: ["영", "일", "이", "삼", "사", "오", "육", "칠", "팔", "구"],
            marks: ["십", "백", "천"],
            ones: Ones::Kept,
            zero_inside: false,
        }),
        suffix: ", ",
    },
    Style {
        name: "korean-hanja-informal",
        system: System::Longhand(&Longhand {
            digits: ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
            marks: ["十", "百", "千"],
            ones: Ones::All,
            zero_inside: false,
        }),
        suffix: ", ",
    },
    Style {
        name: "korean-hanja-formal",
        system: System::Longhand(&Longhand {
            digits: ["零", "壹", "貳", "參", "四", "五", "六", "七", "八", "九"],
            marks: ["拾", "百", "仟"],
            ones: Ones::Kept,
            zero_inside: false,
        }),
        suffix: ", ",
    },
    Style {
        name: "simp-chinese-informal",
        system: System::Longhand(&Longhand {
            digits: ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
            marks: ["十", "百", "千"],
            ones: Ones::LeadingTen,
            zero_inside: true,
        }),
        suffix: CJK,
    },
    Style {
        name: "simp-chinese-formal",
        system: System::Longhand(&Longhand {
            digits: ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"],
            marks: ["拾", "佰", "仟"],
            ones: Ones::Kept,
            zero_inside: true,
        }),
        suffix: CJK,
    },
    Style {
        name: "trad-chinese-informal",
        system: System::Longhand(&Longhand {
            digits: ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"],
            marks: ["十", "百", "千"],
            ones: Ones::LeadingTen,
            zero_inside: true,
        }),
        suffix: CJK,
    },
    Style {
        name: "trad-chinese-formal",
        system: System::Longhand(&Longhand {
            digits: ["零", "壹", "貳", "參", "肆", "伍", "陸", "柒", "捌", "玖"],
            marks: ["拾", "佰", "仟"],
            ones: Ones::Kept,
            zero_inside: true,
        }),
        suffix: CJK,
    },
];

static UPPER_ARMENIAN: &[(usize, &str)] = &[
    (9000, "Ք"),
    (8000, "Փ"),
    (7000, "Ւ"),
    (6000, "Ց"),
    (5000, "Ր"),
    (4000, "Տ"),
    (3000, "Վ"),
    (2000, "Ս"),
    (1000, "Ռ"),
    (900, "Ջ"),
    (800, "Պ"),
    (700, "Չ"),
    (600, "Ո"),
    (500, "Շ"),
    (400, "Ն"),
    (300, "Յ"),
    (200, "Մ"),
    (100, "Ճ"),
    (90, "Ղ"),
    (80, "Ձ"),
    (70, "Հ"),
    (60, "Կ"),
    (50, "Ծ"),
    (40, "Խ"),
    (30, "Լ"),
    (20, "Ի"),
    (10, "Ժ"),
    (9, "Թ"),
    (8, "Ը"),
    (7, "Է"),
    (6, "Զ"),
    (5, "Ե"),
    (4, "Դ"),
    (3, "Գ"),
    (2, "Բ"),
    (1, "Ա"),
];

static LOWER_ARMENIAN: &[(usize, &str)] = &[
    (9000, "ք"),
    (8000, "փ"),
    (7000, "ւ"),
    (6000, "ց"),
    (5000, "ր"),
    (4000, "տ"),
    (3000, "վ"),
    (2000, "ս"),
    (1000, "ռ"),
    (900, "ջ"),
    (800, "պ"),
    (700, "չ"),
    (600, "ո"),
    (500, "շ"),
    (400, "ն"),
    (300, "յ"),
    (200, "մ"),
    (100, "ճ"),
    (90, "ղ"),
    (80, "ձ"),
    (70, "հ"),
    (60, "կ"),
    (50, "ծ"),
    (40, "խ"),
    (30, "լ"),
    (20, "ի"),
    (10, "ժ"),
    (9, "թ"),
    (8, "ը"),
    (7, "է"),
    (6, "զ"),
    (5, "ե"),
    (4, "դ"),
    (3, "գ"),
    (2, "բ"),
    (1, "ա"),
];

/// The style a `list-style-type` name stands for.
pub fn find(name: &str) -> Option<u8> {
    STYLES
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(name))
        .map(|i| i as u8)
}

pub fn name(style: u8) -> &'static str {
    STYLES.get(style as usize).map_or("decimal", |s| s.name)
}

/// A marker: the number `n` in the style, and the style's suffix.
pub fn marker(style: u8, n: usize) -> String {
    let Some(s) = STYLES.get(style as usize) else {
        return format!("{n}.");
    };
    let body = write(&s.system, n).unwrap_or_else(|| {
        // Out of the style's range: Chinese, Japanese and Korean fall back to
        // CJK digits, the rest to plain ones.
        match s.system {
            System::Longhand(_) => write(&System::Numeric('\u{0}'), n).unwrap_or_default(),
            _ => n.to_string(),
        }
    });
    format!("{body}{}", s.suffix)
}

const CJK_DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

fn write(system: &System, n: usize) -> Option<String> {
    match system {
        System::Numeric(zero) => Some(
            n.to_string()
                .bytes()
                .map(|b| {
                    let d = (b - b'0') as u32;
                    if *zero == '\u{0}' {
                        CJK_DIGITS[d as usize]
                    } else {
                        char::from_u32(*zero as u32 + d).unwrap_or('?')
                    }
                })
                .collect(),
        ),
        System::Alphabetic(symbols) => {
            let symbols: Vec<char> = symbols.chars().collect();
            if n == 0 {
                return None;
            }
            let mut n = n;
            let mut out = Vec::new();
            while n > 0 {
                n -= 1;
                out.push(symbols[n % symbols.len()]);
                n /= symbols.len();
            }
            Some(out.iter().rev().collect())
        }
        System::Additive(symbols, max) => {
            if n == 0 || n > *max {
                return None;
            }
            let mut n = n;
            let mut out = String::new();
            for &(v, s) in symbols.iter() {
                while n >= v {
                    out.push_str(s);
                    n -= v;
                }
            }
            Some(out)
        }
        System::Longhand(l) => longhand(l, n),
    }
}

fn longhand(l: &Longhand, n: usize) -> Option<String> {
    if n == 0 {
        return Some(l.digits[0].to_string());
    }
    if n > 9999 {
        return None;
    }
    let ds = [n / 1000, n / 100 % 10, n / 10 % 10, n % 10];
    let lead = ds.iter().position(|&d| d != 0).unwrap_or(3);
    let mut out = String::new();
    let mut zero_pending = false;
    for (i, &d) in ds.iter().enumerate().skip(lead) {
        let place = 3 - i;
        if d == 0 {
            zero_pending = l.zero_inside;
            continue;
        }
        if zero_pending {
            out.push_str(l.digits[0]);
            zero_pending = false;
        }
        let drop_one = d == 1
            && place > 0
            && match l.ones {
                Ones::Kept => false,
                Ones::LeadingTen => place == 1 && i == lead,
                Ones::All => true,
            };
        if !drop_one {
            out.push_str(l.digits[d]);
        }
        if place > 0 {
            out.push_str(l.marks[place - 1]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, n: usize) -> String {
        marker(find(name).unwrap(), n)
    }

    #[test]
    fn styles_write_numbers_their_own_way() {
        assert_eq!(m("devanagari", 120), "१२०.");
        assert_eq!(m("cjk-decimal", 205), "二〇五、");
        assert_eq!(m("lower-greek", 25), "αα.");
        assert_eq!(m("hebrew", 15), "טו.");
        assert_eq!(m("hebrew", 1234), "א׳רלד.");
        assert_eq!(m("upper-armenian", 1999), "ՌՋՂԹ.");
        assert_eq!(m("simp-chinese-informal", 10), "十、");
        assert_eq!(m("simp-chinese-informal", 110), "一百一十、");
        assert_eq!(m("simp-chinese-informal", 1005), "一千零五、");
        assert_eq!(m("trad-chinese-formal", 2030), "貳仟零參拾、");
        assert_eq!(m("japanese-informal", 1111), "千百十一、");
        assert_eq!(m("japanese-informal", 1005), "千五、");
        assert_eq!(m("korean-hangul-formal", 21), "이십일, ");
        // Past the range, a fallback style.
        assert_eq!(m("japanese-formal", 12345), "一二三四五、");
        assert_eq!(m("hebrew", 0), "0.");
        assert_eq!(find("Hiragana"), find("hiragana"));
        assert!(find("klingon").is_none());
    }
}
