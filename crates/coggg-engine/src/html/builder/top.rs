//! The modes before, after and around `<body>`.

use super::*;

impl Builder<'_> {
    pub(super) fn initial(&mut self, token: Tok) -> Left {
        let left = match token {
            Tok::Text(t) if split_space(&t).1.is_empty() => return None,
            Tok::Text(t) => Tok::Text(split_space(&t).1.to_string()),
            Tok::Comment(c) => {
                self.comment_in(self.doc.root(), c);
                return None;
            }
            Tok::Doctype(d) => {
                let id = self.doc.create(NodeData::Doctype(quirks::written(&d)));
                if d.force_quirks {
                    self.doc.odd_doctypes.insert(id);
                }
                self.doc.append(self.doc.root(), id);
                self.quirks = quirks::quirky(&d);
                self.mode = Mode::BeforeHtml;
                return None;
            }
            other => other,
        };
        self.quirks = true;
        self.mode = Mode::BeforeHtml;
        Some(left)
    }

    fn comment_in(&mut self, parent: NodeId, text: String) {
        let id = self.doc.create(NodeData::Comment(text));
        self.doc.append(parent, id);
    }

    pub(super) fn before_html(&mut self, token: Tok) -> Left {
        let (attrs, left) = match token {
            Tok::Doctype(_) => return None,
            Tok::Comment(c) => {
                self.comment_in(self.doc.root(), c);
                return None;
            }
            Tok::Text(t) if split_space(&t).1.is_empty() => return None,
            Tok::Text(t) => (Attrs::new(), Some(Tok::Text(split_space(&t).1.into()))),
            Tok::Start(s) if s.tag == Tag::Html => (s.attrs, None),
            Tok::End(tag, _) if !opens_all(tag) => return None,
            other => (Attrs::new(), Some(other)),
        };
        let html = self.element("html".into(), attrs, Ns::Html);
        self.doc.append(self.doc.root(), html);
        self.stack.push(html, Tag::Html, Ns::Html);
        self.mode = Mode::BeforeHead;
        left
    }

    pub(super) fn before_head(&mut self, token: Tok) -> Left {
        let left = match token {
            Tok::Text(t) if split_space(&t).1.is_empty() => return None,
            Tok::Text(t) => Tok::Text(split_space(&t).1.into()),
            Tok::Comment(c) => {
                self.insert_comment(c);
                return None;
            }
            Tok::Doctype(_) => return None,
            Tok::Start(s) if s.tag == Tag::Html => return self.in_body(Tok::Start(s)),
            Tok::Start(s) if s.tag == Tag::Head => {
                self.head = Some(self.open(s).0);
                self.mode = Mode::InHead;
                return None;
            }
            Tok::End(tag, _) if !opens_all(tag) => return None,
            other => other,
        };
        self.head = Some(self.open_missing(Tag::Head, "head"));
        self.mode = Mode::InHead;
        Some(left)
    }

    pub(super) fn in_head(&mut self, token: Tok) -> Left {
        let left = match token {
            Tok::Text(t) => {
                let (space, rest) = split_space(&t);
                self.insert_text(space.into());
                if rest.is_empty() {
                    return None;
                }
                Tok::Text(rest.into())
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                return None;
            }
            Tok::Doctype(_) => return None,
            Tok::Start(s) => match self.start_in_head(s) {
                Ok(left) => return left,
                Err(s) => Tok::Start(s),
            },
            Tok::End(Tag::Head, _) => {
                self.stack.pop();
                self.mode = Mode::AfterHead;
                return None;
            }
            Tok::End(Tag::Template, _) => {
                self.end_template();
                return None;
            }
            Tok::End(tag, _) if !opens_all(tag) => return None,
            other => other,
        };
        self.stack.pop();
        self.mode = Mode::AfterHead;
        Some(left)
    }

    /// `Err` if it has nothing to do with the head.
    fn start_in_head(&mut self, s: Start) -> Result<Left, Start> {
        use Tag::*;
        match s.tag {
            Html => return Ok(self.in_body(Tok::Start(s))),
            Base | Basefont | Bgsound | Link | Meta => self.insert_empty(s),
            Title | Noframes | Style | Script => self.open_text(s),
            Noscript if self.scripting => self.open_text(s),
            Noscript => {
                self.open(s);
                self.mode = Mode::InHeadNoscript;
            }
            Template => {
                self.frameset_ok = false;
                if self.open(s).1 {
                    self.active.push(Active::Marker);
                    self.mode = Mode::InTemplate;
                    self.template_modes.push(Mode::InTemplate);
                }
            }
            Head => {}
            _ => return Err(s),
        }
        Ok(None)
    }

    fn end_template(&mut self) {
        if let Some(i) = self.stack.last_of(Tag::Template) {
            self.close_template(i);
        }
    }

    fn close_template(&mut self, at: usize) {
        self.stack.truncate(at);
        self.clear_active();
        self.template_modes.pop();
        self.reset_mode();
    }

    pub(super) fn in_head_noscript(&mut self, token: Tok) -> Left {
        use Tag::*;
        let left = match token {
            Tok::Doctype(_) => return None,
            Tok::Comment(_) => return self.in_head(token),
            Tok::Text(t) => {
                let (space, rest) = split_space(&t);
                self.insert_text(space.into());
                if rest.is_empty() {
                    return None;
                }
                Tok::Text(rest.into())
            }
            Tok::Start(s) => match s.tag {
                Html => return self.in_body(Tok::Start(s)),
                Basefont | Bgsound | Link | Meta | Noframes | Style => {
                    return self.in_head(Tok::Start(s))
                }
                Head | Noscript => return None,
                _ => Tok::Start(s),
            },
            Tok::End(Noscript, _) => {
                self.stack.pop();
                self.mode = Mode::InHead;
                return None;
            }
            Tok::End(tag, _) if tag != Br => return None,
            other => other,
        };
        self.stack.pop();
        self.mode = Mode::InHead;
        Some(left)
    }

    pub(super) fn after_head(&mut self, token: Tok) -> Left {
        let left = match token {
            Tok::Text(t) => {
                let (space, rest) = split_space(&t);
                self.insert_text(space.into());
                if rest.is_empty() {
                    return None;
                }
                Tok::Text(rest.into())
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                return None;
            }
            Tok::Doctype(_) => return None,
            Tok::Start(s) => match s.tag {
                Tag::Html => return self.in_body(Tok::Start(s)),
                Tag::Body => {
                    self.open(s);
                    self.frameset_ok = false;
                    self.mode = Mode::InBody;
                    return None;
                }
                Tag::Frameset => {
                    self.open(s);
                    self.mode = Mode::InFrameset;
                    return None;
                }
                Tag::Head => return None,
                tag if for_head(tag) => return self.late_for_head(s),
                _ => Tok::Start(s),
            },
            Tok::End(Tag::Template, _) => return self.in_head(token),
            Tok::End(tag, _) if !opens_all(tag) => return None,
            other => other,
        };
        self.open_missing(Tag::Body, "body");
        self.mode = Mode::InBody;
        Some(left)
    }

    /// Something for the head came after `</head>`: it goes there all the
    /// same.
    fn late_for_head(&mut self, s: Start) -> Left {
        let Some(head) = self.head else {
            return self.in_head(Tok::Start(s));
        };
        self.stack.push(head, Tag::Head, Ns::Html);
        let left = self.in_head(Tok::Start(s));
        if let Some(i) = self.stack.place_of(head) {
            self.stack.remove(i);
        }
        left
    }

    /// In an element that holds only text.
    pub(super) fn in_text(&mut self, token: Tok) -> Left {
        if let Tok::Text(t) = token {
            self.insert_text(t);
            return None;
        }
        // Only its own end tag comes here, or the end of the page. A script
        // that the end cuts off never runs, wherever it is put later.
        if matches!(token, Tok::Eof) {
            if let Some(o) = self.stack.last().filter(|o| o.is(Tag::Script)) {
                self.doc.scripts_run.insert(o.id);
            }
        }
        self.stack.pop();
        self.mode = self.after_text;
        Some(token).filter(|t| matches!(t, Tok::Eof))
    }

    pub(super) fn in_template(&mut self, token: Tok) -> Left {
        use Tag::*;
        let mode = match &token {
            Tok::Text(_) | Tok::Comment(_) | Tok::Doctype(_) => return self.in_body(token),
            Tok::Start(s) if for_head(s.tag) => return self.in_head(token),
            Tok::End(Template, _) => return self.in_head(token),
            Tok::End(..) => return None,
            Tok::Eof => {
                let Some(i) = self.stack.last_of(Template) else {
                    self.done = true;
                    return None;
                };
                self.close_template(i);
                return Some(token);
            }
            Tok::Start(s) => match s.tag {
                Caption | Colgroup | Tbody | Tfoot | Thead => Mode::InTable,
                Col => Mode::InColumnGroup,
                Tr => Mode::InTableBody,
                Td | Th => Mode::InRow,
                _ => Mode::InBody,
            },
        };
        self.template_modes.pop();
        self.template_modes.push(mode);
        self.mode = mode;
        Some(token)
    }

    pub(super) fn after_body(&mut self, token: Tok) -> Left {
        match token {
            Tok::Text(t) if split_space(&t).1.is_empty() => return self.in_body(Tok::Text(t)),
            Tok::Comment(c) => {
                self.comment_in(self.stack[0].id, c);
                return None;
            }
            Tok::Doctype(_) => return None,
            Tok::Start(s) if s.tag == Tag::Html => return self.in_body(Tok::Start(s)),
            Tok::End(Tag::Html, _) => {
                if self.context.is_none() {
                    self.mode = Mode::AfterAfterBody;
                }
                return None;
            }
            Tok::Eof => {
                self.done = true;
                return None;
            }
            _ => {}
        }
        self.mode = Mode::InBody;
        Some(token)
    }

    pub(super) fn after_after_body(&mut self, token: Tok) -> Left {
        match token {
            Tok::Comment(c) => {
                self.comment_in(self.doc.root(), c);
                return None;
            }
            Tok::Text(t) if split_space(&t).1.is_empty() => return self.in_body(Tok::Text(t)),
            Tok::Doctype(_) => return None,
            Tok::Start(s) if s.tag == Tag::Html => return self.in_body(Tok::Start(s)),
            Tok::Eof => {
                self.done = true;
                return None;
            }
            _ => {}
        }
        self.mode = Mode::InBody;
        Some(token)
    }

    // --------------------------------------------------------- framesets

    /// Between frames there is only space.
    fn only_space(&mut self, text: &str) {
        let spaces: String = text.chars().filter(|c| space(*c)).collect();
        self.insert_text(spaces);
    }

    pub(super) fn in_frameset(&mut self, token: Tok) -> Left {
        match token {
            Tok::Text(t) => self.only_space(&t),
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Start(s) => match s.tag {
                Tag::Html => return self.in_body(Tok::Start(s)),
                Tag::Frameset => {
                    self.open(s);
                }
                Tag::Frame => self.insert_empty(s),
                Tag::Noframes => return self.in_head(Tok::Start(s)),
                _ => {}
            },
            Tok::End(Tag::Frameset, _) if self.stack.len() > 1 => {
                self.stack.pop();
                if self.context.is_none() && !self.stack.last_fits(|t| t == Tag::Frameset) {
                    self.mode = Mode::AfterFrameset;
                }
            }
            Tok::Eof => self.done = true,
            Tok::End(..) | Tok::Doctype(_) => {}
        }
        None
    }

    pub(super) fn after_frameset(&mut self, token: Tok) -> Left {
        match token {
            Tok::Text(t) => self.only_space(&t),
            Tok::Comment(c) => self.insert_comment(c),
            Tok::Start(s) if s.tag == Tag::Html => return self.in_body(Tok::Start(s)),
            Tok::Start(s) if s.tag == Tag::Noframes => return self.in_head(Tok::Start(s)),
            Tok::End(Tag::Html, _) => self.mode = Mode::AfterAfterFrameset,
            Tok::Eof => self.done = true,
            _ => {}
        }
        None
    }

    pub(super) fn after_after_frameset(&mut self, token: Tok) -> Left {
        match token {
            Tok::Comment(c) => self.comment_in(self.doc.root(), c),
            Tok::Text(t) => {
                let spaces: String = t.chars().filter(|c| space(*c)).collect();
                return self.in_body(Tok::Text(spaces));
            }
            Tok::Start(s) if s.tag == Tag::Html => return self.in_body(Tok::Start(s)),
            Tok::Start(s) if s.tag == Tag::Noframes => return self.in_head(Tok::Start(s)),
            Tok::Eof => self.done = true,
            _ => {}
        }
        None
    }
}
