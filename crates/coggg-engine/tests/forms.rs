//! Form controls: types, values, form data, defaults, and layout as
//! replaced elements.

use coggg_engine::forms::{self, ControlType, FormDefaults, Method};
use coggg_engine::html::parse;
use coggg_engine::{FixedMeasurer, StyledDocument};

const FORM: &str = r#"<form id=f action="/go" method=post>
  <input id=t name=q value="a b">
  <input id=p type=password name=pw value=s3>
  <input id=c1 type=checkbox name=c value=x checked>
  <input id=c2 type=checkbox name=c value=y>
  <input id=r1 type=radio name=r value=1 checked><input id=r2 type=radio name=r value=2>
  <select id=s name=s><option>One</option><option value=2 selected>Two</option><option disabled>Three</option></select>
  <select id=m name=m multiple><option selected>A</option><option>B</option><option selected>C</option></select>
  <textarea id=ta name=ta>
line one
line two</textarea>
  <input id=h type=hidden name=h value=hid>
  <input id=d name=d value=off disabled>
  <input id=go type=submit name=act value=Save>
  <input id=go2 type=submit name=act value=Delete>
  <button id=rs type=reset>Reset</button>
</form>
<input id=outside form=f name=o value=1>"#;

#[test]
fn control_types_and_values() {
    let d = parse(FORM);
    let id = |s| d.get_element_by_id(s).unwrap();
    assert_eq!(forms::control_type(&d, id("t")), Some(ControlType::Text));
    assert_eq!(forms::control_type(&d, id("rs")), Some(ControlType::Reset));
    assert_eq!(forms::value(&d, id("s")), "2");
    assert_eq!(forms::value(&d, id("ta")), "line one\nline two");
    assert_eq!(forms::form_owner(&d, id("outside")), Some(id("f")));
    assert!(forms::is_disabled(&d, id("d")));
}

#[test]
fn form_data_follows_the_html_rules() {
    let d = parse(FORM);
    let id = |s| d.get_element_by_id(s).unwrap();
    let sub = forms::submission(&d, id("f"), Some(id("go2")));
    assert_eq!(sub.method, Method::Post);
    assert_eq!(sub.action, "/go");
    let names: Vec<String> = sub.pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    assert_eq!(
        names,
        [
            "q=a b",
            "pw=s3",
            "c=x",
            "r=1",
            "s=2",
            "m=A",
            "m=C",
            "ta=line one\r\nline two",
            "h=hid",
            "act=Delete",
            "o=1"
        ]
    );
    assert_eq!(forms::urlencode(&sub.pairs[..1]), "q=a+b");
    assert_eq!(forms::urlencode(&[("k&", "é=1")]), "k%26=%C3%A9%3D1");
}

#[test]
fn radios_checkboxes_options_and_reset() {
    let mut d = parse(FORM);
    let id = |d: &coggg_engine::Document, s| d.get_element_by_id(s).unwrap();
    let defaults = FormDefaults::snapshot(&d);
    let (r1, r2, c2, s, t) = (
        id(&d, "r1"),
        id(&d, "r2"),
        id(&d, "c2"),
        id(&d, "s"),
        id(&d, "t"),
    );
    forms::set_checked(&mut d, r2, true);
    assert!(!forms::is_checked(&d, r1));
    forms::set_checked(&mut d, c2, true);
    forms::choose_option(&mut d, s, 0);
    assert_eq!(forms::value(&d, s), "One");
    forms::choose_option(&mut d, s, 2); // disabled: ignored
    assert_eq!(forms::value(&d, s), "One");
    forms::set_value(&mut d, t, "typed");
    let f = id(&d, "f");
    defaults.reset(&mut d, f);
    assert!(forms::is_checked(&d, r1) && !forms::is_checked(&d, r2));
    assert!(!forms::is_checked(&d, c2));
    assert_eq!(forms::value(&d, s), "2");
    assert_eq!(forms::value(&d, t), "a b");
}

#[test]
fn controls_lay_out_as_replaced_boxes() {
    let s = StyledDocument::from_html(
        r#"<p>Name <input id=t size=10 placeholder="Your name"> <input id=c type=checkbox checked>
        <select id=s><option>Short</option><option>A much longer option</option></select>
        <button id=b>Go now</button> <input id=h type=hidden></p>
        <textarea id=ta cols=10 rows=3>hello world, this wraps</textarea>
        <input id=w style="width: 200px">"#,
    );
    let r = s.render(800.0, &FixedMeasurer);
    let info = |n: &str| {
        let node = s.doc.get_element_by_id(n).unwrap();
        r.layout.images.get(&node).cloned()
    };
    // Text: size × the width of "0" (13.333px font → 6.67px a character).
    let t = info("t").unwrap();
    assert!((t.width - 66.67).abs() < 0.1, "{}", t.width);
    let tc = t.control.as_ref().unwrap();
    assert!(tc.placeholder);
    assert_eq!(tc.lines[0].0, "Your name");
    assert_eq!(info("c").unwrap().width, 13.0);
    assert!(info("c").unwrap().control.as_ref().unwrap().checked);
    let sel = info("s").unwrap();
    assert_eq!(sel.control.as_ref().unwrap().lines[0].0, "Short");
    assert!(sel.width > 20.0 * 6.66, "widest option sets the width");
    // A button is a box around whatever is in it.
    assert!(info("b").is_none());
    let b = r
        .layout
        .find(s.doc.get_element_by_id("b").unwrap())
        .unwrap();
    assert_eq!(b.lines[0].fragments[0].text, "Go now");
    assert!(info("h").is_none(), "hidden inputs make no box");
    let ta = info("ta").unwrap();
    assert!(
        ta.control.as_ref().unwrap().lines.len() >= 2,
        "text area wraps"
    );
    assert_eq!(info("w").unwrap().width, 200.0);
    // Options are not laid out as text of their own.
    assert!(!r.display.items.iter().any(
        |i| matches!(&i.paint, coggg_engine::Paint::Text { text, .. } if text.contains("longer"))
    ));
}

#[test]
fn checked_and_placeholder_selectors_follow_live_state() {
    let mut s = StyledDocument::from_html(
        r#"<style>input:checked { margin-left: 30px } input:placeholder-shown { margin-left: 50px }</style>
        <input id=c type=checkbox><input id=t placeholder=x>"#,
    );
    let c = s.doc.get_element_by_id("c").unwrap();
    let t = s.doc.get_element_by_id("t").unwrap();
    let ml = |s: &StyledDocument, n| s.styles.get(n).unwrap().margin[3].clone();
    assert_eq!(format!("{:?}", ml(&s, t)), "Px(50.0)");
    forms::set_checked(&mut s.doc, c, true);
    forms::set_value(&mut s.doc, t, "typed");
    s.restyle();
    assert_eq!(format!("{:?}", ml(&s, c)), "Px(30.0)");
    assert_ne!(format!("{:?}", ml(&s, t)), "Px(50.0)");
}
