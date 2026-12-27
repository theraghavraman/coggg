//! Ordinary content, and end tags that are out of order.

use super::*;

/// Elements that end an open paragraph and have no other rules.
fn is_block(tag: Tag) -> bool {
    use Tag::*;
    matches!(
        tag,
        Address
            | Article
            | Aside
            | Blockquote
            | Center
            | Details
            | Dialog
            | Dir
            | Div
            | Dl
            | Fieldset
            | Figcaption
            | Figure
            | Footer
            | Header
            | Hgroup
            | Main
            | Menu
            | Nav
            | Ol
            | Search
            | Section
            | Summary
            | Ul
    )
}

/// Start tags without a meaning outside of a table or a frameset.
fn is_lost(tag: Tag) -> bool {
    use Tag::*;
    tag.is_rows() || tag.is_cell() || matches!(tag, Caption | Col | Colgroup | Frame | Head | Tr)
}

impl Builder<'_> {
    pub(super) fn in_body(&mut self, token: Tok) -> Left {
        match token {
            Tok::Text(t) => self.text_in_body(t),
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Doctype(_) => {}
            Tok::Start(s) => return self.start_in_body(s),
            Tok::End(tag, name) => return self.end_in_body(tag, name),
            Tok::Eof if !self.template_modes.is_empty() => return self.in_template(Tok::Eof),
            Tok::Eof => self.done = true,
        }
        None
    }

    fn text_in_body(&mut self, mut text: String) {
        if text.contains('\0') {
            text.retain(|c| c != '\0');
        }
        if text.is_empty() {
            return;
        }
        self.reopen();
        self.frameset_ok &= text.chars().all(space);
        self.insert_text(text);
    }

    fn start_in_body(&mut self, mut s: Start) -> Left {
        use Tag::*;
        match s.tag {
            Html => {
                if !self.has_template() {
                    self.merge_attrs(self.stack[0].id, s.attrs);
                }
            }
            tag if for_head(tag) => return self.in_head(Tok::Start(s)),
            Body => {
                if let Some(body) = self.open_body().filter(|_| !self.has_template()) {
                    self.frameset_ok = false;
                    self.merge_attrs(body, s.attrs);
                }
            }
            Frameset => self.frameset_for_body(s),
            tag if tag == P || is_block(tag) => {
                self.close_p();
                self.open(s);
            }
            tag if tag.is_heading() => {
                self.close_p();
                if self.stack.last_fits(Tag::is_heading) {
                    self.stack.pop();
                }
                self.open(s);
            }
            Pre | Listing => {
                self.close_p();
                self.open(s);
                self.skip_newline = true;
                self.frameset_ok = false;
            }
            Form => {
                let template = self.has_template();
                if self.form.is_none() || template {
                    self.close_p();
                    let form = self.open(s).0;
                    if !template {
                        self.form = Some(form);
                    }
                }
            }
            Li => self.open_item(s, |t| t == Li),
            Dd | Dt => self.open_item(s, |t| matches!(t, Dd | Dt)),
            Plaintext => {
                self.close_p();
                self.open(s);
                self.tokens.reading = Reading::Plain;
            }
            Button => {
                if let Some(i) = self.stack.find(Button, Scope::Default) {
                    self.stack.truncate(i);
                }
                self.reopen();
                self.open(s);
                self.frameset_ok = false;
            }
            tag if tag.is_formatting() => self.open_formatting(s),
            Applet | Marquee | Object => {
                self.reopen();
                if self.open(s).1 {
                    self.active.push(Active::Marker);
                }
                self.frameset_ok = false;
            }
            Table => {
                if !self.quirks {
                    self.close_p();
                }
                self.open_table(s);
                self.frameset_ok = false;
            }
            Image => {
                // Nobody wrote a page for that name; it means `<img>`.
                s.tag = Img;
                s.name = "img".into();
                return self.start_in_body(s);
            }
            Area | Br | Embed | Img | Keygen | Wbr => {
                self.reopen();
                self.insert_empty(s);
                self.frameset_ok = false;
            }
            Input => {
                if !self.input_ends_select() {
                    return None;
                }
                self.reopen();
                self.frameset_ok &= table::is_hidden(&s.attrs);
                self.insert_empty(s);
            }
            Param | Source | Track => self.insert_empty(s),
            Hr => {
                self.close_p();
                if self.stack.find(Select, Scope::Default).is_some() {
                    self.close_implied(None);
                }
                self.insert_empty(s);
                self.frameset_ok = false;
            }
            Textarea => {
                self.open_text(s);
                self.skip_newline = true;
                self.frameset_ok = false;
            }
            Xmp => {
                self.close_p();
                self.reopen();
                self.frameset_ok = false;
                self.open_text(s);
            }
            Iframe => {
                self.frameset_ok = false;
                self.open_text(s);
            }
            Noembed => self.open_text(s),
            Noscript if self.scripting => self.open_text(s),
            Select => self.open_select(s),
            Option | Optgroup => {
                self.end_option(s.tag);
                self.reopen();
                self.open(s);
            }
            Rb | Rtc | Rp | Rt => {
                if self.stack.find(Ruby, Scope::Default).is_some() {
                    let stays = matches!(s.tag, Rp | Rt).then_some(Rtc);
                    self.close_implied(stays);
                }
                self.open(s);
            }
            Math | Svg => {
                self.reopen();
                let ns = if s.tag == Svg { Ns::Svg } else { Ns::MathMl };
                self.insert_foreign(s, ns);
            }
            tag if is_lost(tag) => {}
            _ => {
                self.reopen();
                self.open(s);
            }
        }
        None
    }

    fn open_body(&self) -> Option<NodeId> {
        let second = (self.stack.len() > 1).then(|| self.stack[1])?;
        second.is(Tag::Body).then_some(second.id)
    }

    /// A page may have frames in place of its body, as long as there is
    /// nothing to be seen in that yet.
    fn frameset_for_body(&mut self, s: Start) {
        let Some(body) = self.open_body().filter(|_| self.frameset_ok) else {
            return;
        };
        self.doc.detach(body);
        self.stack.truncate(1);
        self.open(s);
        self.mode = Mode::InFrameset;
    }

    /// `<li>`, `<dt>` or `<dd>`: the one before it is over.
    fn open_item(&mut self, s: Start, same: impl Fn(Tag) -> bool) {
        self.frameset_ok = false;
        for i in (1..self.stack.len()).rev() {
            let o = self.stack[i];
            if o.ns == Ns::Html && same(o.tag) {
                self.stack.truncate(i);
                break;
            }
            let loose = matches!(o.tag, Tag::Address | Tag::Div | Tag::P);
            if o.is_special() && !(o.ns == Ns::Html && loose) {
                break;
            }
        }
        self.close_p();
        self.open(s);
    }

    /// A table is only opened if there is room for its rows and cells, too.
    fn open_table(&mut self, s: Start) {
        if self.stack.len() + 4 > MAX_DEPTH {
            return self.insert_empty(s);
        }
        self.open(s);
        self.mode = Mode::InTable;
    }

    // ------------------------------------------------- lists of options

    /// Whether what is read is the content of a `<select>` for a script.
    fn for_select(&self) -> bool {
        (self.context.as_ref()).is_some_and(|(c, t)| *t == Tag::Select && c.element.ns == Ns::Html)
    }

    fn open_select(&mut self, s: Start) {
        if self.for_select() {
            return;
        }
        // A second start tag is as good as an end tag.
        if let Some(i) = self.stack.find(Tag::Select, Scope::Default) {
            return self.stack.truncate(i);
        }
        self.reopen();
        self.open(s);
        self.frameset_ok = false;
    }

    /// False if the field isn't to be there at all.
    fn input_ends_select(&mut self) -> bool {
        if self.for_select() {
            return false;
        }
        if let Some(i) = self.stack.find(Tag::Select, Scope::Default) {
            self.stack.truncate(i);
        }
        true
    }

    /// The option before a new one, or before a new group, is over.
    fn end_option(&mut self, new: Tag) {
        if self.stack.find(Tag::Select, Scope::Default).is_some() {
            let stays = (new == Tag::Option).then_some(Tag::Optgroup);
            self.close_implied(stays);
        } else if self.stack.last_fits(|t| t == Tag::Option) {
            self.stack.pop();
        }
    }

    // ---------------------------------------------------------- end tags

    fn end_in_body(&mut self, tag: Tag, name: String) -> Left {
        use Tag::*;
        match tag {
            Template => return self.in_head(Tok::End(tag, name)),
            Body | Html => {
                self.stack.find(Body, Scope::Default)?;
                self.mode = Mode::AfterBody;
                return (tag == Html).then_some(Tok::End(tag, name));
            }
            Form => self.end_form(),
            P => {
                if self.stack.find(P, Scope::Button).is_none() {
                    self.open_missing(P, "p");
                }
                self.close_p();
            }
            Li => self.close(Li, Scope::List),
            tag if tag.is_heading() => {
                if let Some(i) = self.stack.find_any(Tag::is_heading, Scope::Default) {
                    self.stack.truncate(i);
                }
            }
            Applet | Marquee | Object => {
                if let Some(i) = self.stack.find(tag, Scope::Default) {
                    self.stack.truncate(i);
                    self.clear_active();
                }
            }
            Br => {
                return self.start_in_body(Start {
                    tag,
                    name,
                    attrs: Attrs::new(),
                    self_closing: false,
                })
            }
            tag if tag.is_formatting() => self.end_formatting(tag, &name),
            Button | Dd | Dt | Listing | Pre | Select => self.close(tag, Scope::Default),
            tag if is_block(tag) => self.close(tag, Scope::Default),
            _ => self.end_other(tag, &name),
        }
        None
    }

    /// Close the innermost element of this name with all that is in it.
    fn close(&mut self, tag: Tag, scope: Scope) {
        if let Some(i) = self.stack.find(tag, scope) {
            self.stack.truncate(i);
        }
    }

    fn end_form(&mut self) {
        if self.has_template() {
            return self.close(Tag::Form, Scope::Default);
        }
        let form = self.form.take();
        let Some(i) = form.and_then(|f| self.stack.place_of(f)) else {
            return;
        };
        if self.stack.in_scope(i) {
            self.close_implied(None);
            // What else is open in the form stays open.
            form.into_iter().for_each(|f| self.take_out(f));
        }
    }

    fn end_other(&mut self, tag: Tag, name: &str) {
        for i in (1..self.stack.len()).rev() {
            let o = self.stack[i];
            let same = o.is(tag) && (tag != Tag::Other || self.doc.tag(o.id) == Some(name));
            if same {
                return self.stack.truncate(i);
            }
            if o.is_special() {
                return;
            }
        }
    }

    // ----------------------------------------------- formatting elements

    fn open_formatting(&mut self, s: Start) {
        let tag = s.tag;
        if tag == Tag::A {
            // Links aren't in each other.
            if let Some((_, old)) = self.last_active(Tag::A) {
                self.end_formatting(Tag::A, "a");
                if let Some(i) = self.active_place(old) {
                    self.active.remove(i);
                }
                self.take_out(old);
            }
        }
        self.reopen();
        if tag == Tag::Nobr && self.stack.find(tag, Scope::Default).is_some() {
            self.end_formatting(tag, "nobr");
            self.reopen();
        }
        let (id, open) = self.open(s);
        if open {
            self.activate(id, tag);
        }
    }

    /// The end tag of a formatting element. If other elements were opened
    /// in it that are still open, as in `<b><p></b>`, it is as if it had
    /// ended before them and begun again in each (the standard's "adoption
    /// agency").
    fn end_formatting(&mut self, tag: Tag, name: &str) {
        if let Some(o) = self.stack.last().filter(|o| o.is(tag)) {
            if self.active_place(o.id).is_none() {
                self.stack.pop();
                return;
            }
        }
        for _ in 0..8 {
            let Some((entry, id)) = self.last_active(tag) else {
                return self.end_other(tag, name);
            };
            let Some(at) = self.stack.place_of(id) else {
                self.active.remove(entry);
                return;
            };
            if !self.stack.in_scope(at) {
                return;
            }
            let block = (at + 1..self.stack.len()).find(|i| self.stack[*i].is_special());
            let Some(block) = block else {
                self.stack.truncate(at);
                self.active.remove(entry);
                return;
            };
            self.adopt(entry, at, block);
        }
    }

    /// Move the block at `block` on the stack out of the formatting element
    /// at `at`, which is number `entry` of the active ones, and put a copy
    /// of that into the block.
    fn adopt(&mut self, entry: usize, at: usize, block: usize) {
        let Active::Element(old, tag) = self.active[entry] else {
            return;
        };
        let around = self.stack[at - 1];
        let moved = self.stack[block].id;
        let mut last = moved;
        // Where the copy goes among the active ones.
        let mut mark = entry;
        // What is open in between goes on in the block as well.
        for (count, i) in (at + 1..block).rev().enumerate() {
            let node = self.stack[i];
            let mut listed = self.active_place(node.id);
            if let Some(l) = listed.filter(|_| count >= 3) {
                self.active.remove(l);
                mark -= usize::from(l < mark);
                listed = None;
            }
            let Some(l) = listed else {
                self.stack.remove(i);
                continue;
            };
            let copy = self.copy_of(node.id);
            self.active[l] = Active::Element(copy, node.tag);
            self.stack.replace(i, copy);
            if last == moved {
                mark = l + 1;
            }
            self.doc.detach(last);
            self.doc.append(copy, last);
            last = copy;
        }
        self.doc.detach(last);
        let foster = std::mem::replace(&mut self.foster, true);
        let place = self.place_in(around);
        self.foster = foster;
        self.put(last, place);

        let copy = self.copy_of(old);
        self.doc.move_children(moved, copy);
        self.doc.append(moved, copy);
        if let Some(e) = self.active_place(old) {
            self.active.remove(e);
            mark -= usize::from(e < mark);
        }
        self.active.insert(mark, Active::Element(copy, tag));
        self.take_out(old);
        if let Some(i) = self.stack.place_of(moved) {
            self.stack.insert(i + 1, copy, tag, Ns::Html);
        }
    }
}
