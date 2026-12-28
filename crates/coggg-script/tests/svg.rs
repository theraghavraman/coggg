//! What scripts see of the numbers in a drawing (SVG 2). Expected values are
//! what Chrome gives.

use coggg_engine::dom::Document;
use coggg_engine::html;
use coggg_script::{Env, PageScript};

struct Page {
    ps: PageScript,
    doc: Document,
}

impl Page {
    fn new(text: &str) -> Page {
        let mut p = Page {
            ps: PageScript::new(),
            doc: html::parse_scripted(text),
        };
        p.is(
            "var $ = (i) => document.getElementById(i), s = $('s'); 1",
            "1",
        );
        p
    }

    #[track_caller]
    fn is(&mut self, code: &str, want: &str) {
        let env = Env {
            url: "https://example.com/".into(),
            viewport: (1000.0, 800.0),
            ..Default::default()
        };
        let (v, out) = self.ps.eval(&mut self.doc, env, code);
        assert!(out.errors.is_empty(), "{code}: {:?}", out.errors);
        assert_eq!(v, want, "{code}");
    }
}

const DRAWING: &str = "<svg id=s viewBox='0 0 200 100'><defs><linearGradient id=g gradientTransform='rotate(45)'/></defs>
     <g id=o transform='translate(10,20)'><rect id=r x=5 width='50%' height=2em transform='scale(2) rotate(90, 1 2)'/></g>
     <polyline id=p points='1,2 3,4'/><text id=t x='1 2,3px'/></svg>";

#[test]
fn a_transform_is_as_the_attribute_and_the_other_way_round() {
    let mut p = Page::new(DRAWING);
    p.is(
        "var l = $('r').transform.baseVal, all = () => [...l].map((t) => t.type + ':' + t.angle).join();
         [l.numberOfItems, l.length, all(), l === $('r').transform.baseVal, l[0] === l.getItem(0), l[2]].join()",
        "2,2,3:0,4:90,true,true,",
    );
    p.is(
        "l[0].setTranslate(3, 4); $('r').getAttribute('transform')",
        "translate(3 4) rotate(90 1 2)",
    );
    p.is(
        "$('r').setAttribute('transform', 'skewX(10)'); all()",
        "5:10",
    );
    p.is(
        "var t = s.createSVGTransform(), m = t.matrix; var before = [t.type, m.a, m.e].join();
         t.setRotate(30, 0, 0); before + ' ' + [t.type, t.angle, m.a.toFixed(3), m === t.matrix].join()",
        "1,1,0 4,30,0.866,true",
    );
    p.is(
        "var g = $('g').gradientTransform.baseVal; g.initialize(t) === t && t === g[0] && $('g').outerHTML",
        "<linearGradient id=\"g\" gradientTransform=\"rotate(30)\"></linearGradient>",
    );
    // A change of the item or of its matrix reaches the attribute.
    p.is(
        "t.setScale(2, 3); var a = $('g').getAttribute('gradientTransform'); m.e = 7; a + ' ' + $('g').getAttribute('gradientTransform') + t.type",
        "scale(2 3) matrix(2 0 0 3 7 0)1",
    );
    // What belongs to a list already is copied, and what was taken out is free.
    p.is(
        "var c = l.appendItem(t); t.setTranslate(1, 1); [c === t, l.length, c.type, g.removeItem(0) === t, g.length, $('g').getAttribute('gradientTransform')].join()",
        "false,2,1,true,0,",
    );
    p.is(
        "l.clear(); l.appendItem(s.createSVGTransformFromMatrix({ a: 2, d: 2 })); t.setTranslate(5, 6); $('r').getAttribute('transform')",
        "matrix(2 0 0 2 0 0)",
    );
    p.is(
        "l.appendItem(t); var c = l.consolidate(); [l.length, c === l[0], $('r').getAttribute('transform')].join()",
        "1,true,matrix(2 0 0 2 10 12)",
    );
    p.is(
        "$('r').setAttribute('transform', 'rotate(1,2)'); l.length",
        "0",
    );
}

#[test]
fn what_cant_be_done_is_said() {
    let mut p = Page::new(DRAWING);
    p.is(
        "var why = (f) => { try { f(); return 'done'; } catch (e) { return e.name; } }, r = $('r'), t = r.transform;
         [() => t.animVal[0].setScale(1, 1), () => t.animVal.clear(), () => t.baseVal.getItem(9), () => t.baseVal.appendItem({}), () => new SVGTransform(), () => t.baseVal[0].setTranslate(NaN, 1),
          () => { r.x.animVal.value = 2; }, () => { r.x.baseVal.valueAsString = 'wide'; }, () => r.x.baseVal.convertToSpecifiedUnits(0)].map(why).join()",
        "NoModificationAllowedError,NoModificationAllowedError,IndexSizeError,TypeError,TypeError,TypeError,NoModificationAllowedError,SyntaxError,NotSupportedError",
    );
    p.is("r.getAttribute('transform')", "scale(2) rotate(90, 1 2)");
}

#[test]
fn lengths_points_and_the_rest() {
    let mut p = Page::new(DRAWING);
    p.is(
        "var r = $('r'), w = r.width.baseVal, h = r.height.baseVal;
         [r.x.baseVal.value, w.value, w.unitType, w.valueInSpecifiedUnits, h.valueAsString, h.unitType === SVGLength.SVG_LENGTHTYPE_EMS, r.rx.baseVal.value].join()",
        "5,100,2,50,2em,true,0",
    );
    p.is(
        "w.convertToSpecifiedUnits(1); r.x.baseVal.value = 9.5; r.y.baseVal.newValueSpecifiedUnits(8, 1); [r.getAttribute('width'), r.getAttribute('x'), r.getAttribute('y'), r.y.baseVal.value].join()",
        "100,9.5,1in,96",
    );
    p.is(
        "var q = $('p').points, n = s.createSVGPoint(); n.x = 5; n.y = 6; q.appendItem(n); q[0].x = -1; $('p').getAttribute('points') + q.length",
        "-1,2 3,4 5,63",
    );
    p.is(
        "[...$('t').x.baseVal].map((l) => l.value).join() + s.viewBox.baseVal.width + $('g').gradientUnits.baseVal + $('g').x2.baseVal.valueAsString",
        "1,2,32002100%",
    );
    p.is(
        "s.viewBox.baseVal.width = 50; $('g').gradientUnits.baseVal = SVGUnitTypes.SVG_UNIT_TYPE_USERSPACEONUSE; s.className.baseVal = 'k';
         s.preserveAspectRatio.baseVal.align = 1; [s.getAttribute('viewBox'), $('g').getAttribute('gradientUnits'), s.className.animVal, s.getAttribute('preserveAspectRatio')].join()",
        "0 0 50 100,userSpaceOnUse,k,none meet",
    );
    p.is(
        "var m = s.createSVGMatrix().translate(3, 4).scale(2); n.matrixTransform(m).x + s.createSVGRect().width + s.createSVGNumber().value + String(s.createSVGPoint() instanceof DOMPoint)",
        "13true",
    );
    p.is(
        "[$('o').ownerSVGElement === s, s.ownerSVGElement, s.createSVGAngle().unitType].join()",
        "true,,1",
    );
}
