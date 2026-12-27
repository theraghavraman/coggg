//! Document types, and which of them say that a page is from the time when
//! every browser had its own rules.

use super::tokenizer::Doctype;

/// As the tree has it: `html PUBLIC "…" "…"`.
pub fn written(d: &Doctype) -> String {
    let mut s = d.name.clone().unwrap_or_default();
    if d.public.is_none() && d.system.is_some() {
        s.push_str(" SYSTEM");
    }
    for (word, id) in [(" PUBLIC", &d.public), ("", &d.system)] {
        if let Some(id) = id {
            let quote = if id.contains('"') { '\'' } else { '"' };
            s.push_str(word);
            s.extend([' ', quote]);
            s.push_str(id);
            s.push(quote);
        }
    }
    s
}

/// The parts of a document type as the tree has it.
pub fn parts(written: &str) -> Doctype {
    let space = |c: char| c.is_ascii_whitespace();
    let s = written.trim_matches(space);
    let (name, rest) = s.split_at(s.find(space).unwrap_or(s.len()));
    let mut rest = rest.trim_start_matches(space);
    let word = rest.get(..6).unwrap_or("").to_ascii_lowercase();
    let mut d = Doctype {
        name: Some(name.to_string()),
        ..Doctype::default()
    };
    if !matches!(word.as_str(), "public" | "system") {
        return d;
    }
    rest = &rest[6..];
    let mut quoted = || {
        let s = rest.trim_start_matches(space);
        let quote = s.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (id, after) = s[1..].split_once(quote)?;
        rest = after;
        Some(id.to_string())
    };
    if word == "public" {
        d.public = quoted();
    }
    d.system = quoted();
    d
}

/// Whether a page with this document type is shown by the old rules.
pub fn quirky(d: &Doctype) -> bool {
    let is_html = |n: &String| n.eq_ignore_ascii_case("html");
    if d.force_quirks || !d.name.as_ref().is_some_and(is_html) {
        return true;
    }
    let small = |id: &Option<String>| id.as_deref().unwrap_or("").to_ascii_lowercase();
    let (public, system) = (small(&d.public), small(&d.system));
    let begins = |list: &[&str]| list.iter().any(|p| public.starts_with(p));
    WHOLE.contains(&public.as_str())
        || system == "http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd"
        || begins(BEGIN)
        || (d.system.is_none() && begins(WITHOUT_SYSTEM))
}

const WHOLE: &[&str] = &[
    "-//w3o//dtd w3 html strict 3.0//en//",
    "-/w3c/dtd html 4.0 transitional/en",
    "html",
];

/// Only old if there is no address after it.
const WITHOUT_SYSTEM: &[&str] = &[
    "-//w3c//dtd html 4.01 frameset//",
    "-//w3c//dtd html 4.01 transitional//",
];

const BEGIN: &[&str] = &[
    "+//silmaril//dtd html pro v0r11 19970101//",
    "-//as//dtd html 3.0 aswedit + extensions//",
    "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
    "-//ietf//dtd html 2.0 level 1//",
    "-//ietf//dtd html 2.0 level 2//",
    "-//ietf//dtd html 2.0 strict level 1//",
    "-//ietf//dtd html 2.0 strict level 2//",
    "-//ietf//dtd html 2.0 strict//",
    "-//ietf//dtd html 2.0//",
    "-//ietf//dtd html 2.1e//",
    "-//ietf//dtd html 3.0//",
    "-//ietf//dtd html 3.2 final//",
    "-//ietf//dtd html 3.2//",
    "-//ietf//dtd html 3//",
    "-//ietf//dtd html level 0//",
    "-//ietf//dtd html level 1//",
    "-//ietf//dtd html level 2//",
    "-//ietf//dtd html level 3//",
    "-//ietf//dtd html strict level 0//",
    "-//ietf//dtd html strict level 1//",
    "-//ietf//dtd html strict level 2//",
    "-//ietf//dtd html strict level 3//",
    "-//ietf//dtd html strict//",
    "-//ietf//dtd html//",
    "-//metrius//dtd metrius presentational//",
    "-//microsoft//dtd internet explorer 2.0 html strict//",
    "-//microsoft//dtd internet explorer 2.0 html//",
    "-//microsoft//dtd internet explorer 2.0 tables//",
    "-//microsoft//dtd internet explorer 3.0 html strict//",
    "-//microsoft//dtd internet explorer 3.0 html//",
    "-//microsoft//dtd internet explorer 3.0 tables//",
    "-//netscape comm. corp.//dtd html//",
    "-//netscape comm. corp.//dtd strict html//",
    "-//o'reilly and associates//dtd html 2.0//",
    "-//o'reilly and associates//dtd html extended 1.0//",
    "-//o'reilly and associates//dtd html extended relaxed 1.0//",
    "-//sq//dtd html 2.0 hotmetal + extensions//",
    "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
    "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
    "-//spyglass//dtd html 2.0 extended//",
    "-//sun microsystems corp.//dtd hotjava html//",
    "-//sun microsystems corp.//dtd hotjava strict html//",
    "-//w3c//dtd html 3 1995-03-24//",
    "-//w3c//dtd html 3.2 draft//",
    "-//w3c//dtd html 3.2 final//",
    "-//w3c//dtd html 3.2//",
    "-//w3c//dtd html 3.2s draft//",
    "-//w3c//dtd html 4.0 frameset//",
    "-//w3c//dtd html 4.0 transitional//",
    "-//w3c//dtd html experimental 19960712//",
    "-//w3c//dtd html experimental 970421//",
    "-//w3c//dtd w3 html//",
    "-//w3o//dtd w3 html 3.0//",
    "-//webtechs//dtd mozilla html 2.0//",
    "-//webtechs//dtd mozilla html//",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_reads_the_same() {
        for s in [
            "html",
            "html PUBLIC \"\"",
            "html SYSTEM \"about:legacy-compat\"",
            "html PUBLIC \"a\" 'say \"b\"'",
            "",
        ] {
            assert_eq!(written(&parts(s)), s);
        }
        let d = parts("HTML public \"-//W3C//DTD HTML 4.01 Transitional//EN\"");
        assert!(quirky(&d));
        let system = Some("http://www.w3.org/TR/html4/loose.dtd".into());
        assert!(!quirky(&Doctype { system, ..d }));
        assert!(!quirky(&parts("html")));
        assert!(quirky(&parts("svg")));
    }
}
