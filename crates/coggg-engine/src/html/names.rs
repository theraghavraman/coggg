//! The element names the tree builder has rules for, as numbers: they are
//! compared all the time.

macro_rules! names {
    ($($tag:ident $name:literal,)*) => {
        /// An element's name. What the rules don't speak of is `Other`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Tag { $($tag,)* Other }

        /// Every name but `Other`, in order.
        const NAMES: &[(&str, Tag)] = &[$(($name, Tag::$tag),)*];
    };
}

names! {
    A "a",
    Abbr "abbr",
    Address "address",
    AnnotationXml "annotation-xml",
    Applet "applet",
    Area "area",
    Article "article",
    Aside "aside",
    B "b",
    Base "base",
    Basefont "basefont",
    Bgsound "bgsound",
    Big "big",
    Blockquote "blockquote",
    Body "body",
    Br "br",
    Button "button",
    Caption "caption",
    Center "center",
    Code "code",
    Col "col",
    Colgroup "colgroup",
    Dd "dd",
    Desc "desc",
    Details "details",
    Dialog "dialog",
    Dir "dir",
    Div "div",
    Dl "dl",
    Dt "dt",
    Em "em",
    Embed "embed",
    Fieldset "fieldset",
    Figcaption "figcaption",
    Figure "figure",
    Font "font",
    Footer "footer",
    Foreignobject "foreignobject",
    Form "form",
    Frame "frame",
    Frameset "frameset",
    H1 "h1",
    H2 "h2",
    H3 "h3",
    H4 "h4",
    H5 "h5",
    H6 "h6",
    Head "head",
    Header "header",
    Hgroup "hgroup",
    Hr "hr",
    Html "html",
    I "i",
    Iframe "iframe",
    Image "image",
    Img "img",
    Input "input",
    Keygen "keygen",
    Li "li",
    Link "link",
    Listing "listing",
    Main "main",
    Malignmark "malignmark",
    Marquee "marquee",
    Math "math",
    Menu "menu",
    Meta "meta",
    Mglyph "mglyph",
    Mi "mi",
    Mn "mn",
    Mo "mo",
    Ms "ms",
    Mtext "mtext",
    Nav "nav",
    Nobr "nobr",
    Noembed "noembed",
    Noframes "noframes",
    Noscript "noscript",
    Object "object",
    Ol "ol",
    Optgroup "optgroup",
    Option "option",
    P "p",
    Param "param",
    Plaintext "plaintext",
    Pre "pre",
    Rb "rb",
    Rp "rp",
    Rt "rt",
    Rtc "rtc",
    Ruby "ruby",
    S "s",
    Script "script",
    Search "search",
    Section "section",
    Select "select",
    Small "small",
    Source "source",
    Span "span",
    Strike "strike",
    Strong "strong",
    Style "style",
    Sub "sub",
    Summary "summary",
    Sup "sup",
    Svg "svg",
    Table "table",
    Tbody "tbody",
    Td "td",
    Template "template",
    Textarea "textarea",
    Tfoot "tfoot",
    Th "th",
    Thead "thead",
    Title "title",
    Tr "tr",
    Track "track",
    Tt "tt",
    U "u",
    Ul "ul",
    Var "var",
    Wbr "wbr",
    Xmp "xmp",
}

/// Where in the list the names with each first letter begin.
const FIRST: [usize; 27] = {
    let mut first = [NAMES.len(); 27];
    let mut i = NAMES.len();
    while i > 0 {
        i -= 1;
        // Letters without a name begin where the next one does.
        let mut letter = (NAMES[i].0.as_bytes()[0] - b'a') as usize + 1;
        while letter > 0 {
            letter -= 1;
            first[letter] = i;
        }
    }
    first
};

impl Tag {
    /// How many there are.
    pub const COUNT: usize = NAMES.len() + 1;

    pub fn of(name: &str) -> Tag {
        let Some(letter @ b'a'..=b'z') = name.bytes().next() else {
            return Tag::Other;
        };
        let letter = usize::from(letter - b'a');
        let same = &NAMES[FIRST[letter]..FIRST[letter + 1]];
        let found = same.iter().find(|n| n.0 == name);
        found.map_or(Tag::Other, |n| n.1)
    }

    pub fn is_heading(self) -> bool {
        use Tag::*;
        matches!(self, H1 | H2 | H3 | H4 | H5 | H6)
    }

    /// A row, or a group of rows.
    pub fn is_rows(self) -> bool {
        matches!(self, Tag::Tbody | Tag::Tfoot | Tag::Thead)
    }

    pub fn is_cell(self) -> bool {
        matches!(self, Tag::Td | Tag::Th)
    }

    /// Text put right into one of these goes in front of the table.
    pub fn is_table_part(self) -> bool {
        self.is_rows() || matches!(self, Tag::Table | Tag::Tr)
    }

    /// Bold, links and the like: they go on after a misplaced end tag.
    pub fn is_formatting(self) -> bool {
        use Tag::*;
        matches!(
            self,
            A | B | Big | Code | Em | Font | I | Nobr | S | Small | Strike | Strong | Tt | U
        )
    }

    /// Elements that end by themselves when what they are in ends.
    pub fn ends_by_itself(self) -> bool {
        use Tag::*;
        matches!(
            self,
            Dd | Dt | Li | Optgroup | Option | P | Rb | Rp | Rt | Rtc
        )
    }

    /// "Special" elements of the standard: an end tag of another name that
    /// has no rule of its own doesn't get past them.
    pub fn is_special(self) -> bool {
        use Tag::*;
        self.is_heading()
            || self.is_table_part()
            || self.is_cell()
            || self.takes_text()
            || matches!(
                self,
                Address
                    | Applet
                    | Area
                    | Article
                    | Aside
                    | Base
                    | Basefont
                    | Bgsound
                    | Blockquote
                    | Body
                    | Br
                    | Button
                    | Caption
                    | Center
                    | Col
                    | Colgroup
                    | Dd
                    | Details
                    | Dir
                    | Div
                    | Dl
                    | Dt
                    | Embed
                    | Fieldset
                    | Figcaption
                    | Figure
                    | Footer
                    | Form
                    | Frame
                    | Frameset
                    | Head
                    | Header
                    | Hgroup
                    | Hr
                    | Html
                    | Img
                    | Input
                    | Keygen
                    | Li
                    | Link
                    | Listing
                    | Main
                    | Marquee
                    | Menu
                    | Meta
                    | Nav
                    | Object
                    | Ol
                    | P
                    | Param
                    | Pre
                    | Search
                    | Section
                    | Select
                    | Source
                    | Summary
                    | Template
                    | Track
                    | Ul
                    | Wbr
            )
    }

    /// Elements that hold only text.
    fn takes_text(self) -> bool {
        use Tag::*;
        matches!(
            self,
            Iframe
                | Noembed
                | Noframes
                | Noscript
                | Plaintext
                | Script
                | Style
                | Textarea
                | Title
                | Xmp
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_in_order() {
        assert!(NAMES.is_sorted_by_key(|n| n.0));
        assert_eq!(Tag::of("annotation-xml"), Tag::AnnotationXml);
        assert_eq!(Tag::of("blink"), Tag::Other);
        assert_eq!(Tag::of("é"), Tag::Other);
        assert!(NAMES.iter().all(|n| Tag::of(n.0) == n.1));
    }
}
