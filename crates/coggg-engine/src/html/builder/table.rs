//! The modes in a table.

use super::*;

/// Start tags of the parts of a table. They end the cell they are in.
fn is_part(tag: Tag) -> bool {
    use Tag::*;
    matches!(
        tag,
        Caption | Col | Colgroup | Tbody | Td | Tfoot | Th | Thead | Tr
    )
}

/// End tags without a meaning in a table, or in a part of it.
fn is_stray(tag: Tag) -> bool {
    matches!(tag, Tag::Body | Tag::Html) || is_part(tag)
}

impl Builder<'_> {
    pub(super) fn in_table(&mut self, token: Tok) -> Left {
        let s = match token {
            Tok::Text(t) => {
                self.text_in_table(t);
                return None;
            }
            Tok::Comment(c) => {
                self.insert_comment(c);
                return None;
            }
            Tok::Doctype(_) => return None,
            Tok::Start(s) => s,
            Tok::End(Tag::Table, _) => {
                self.close_table();
                return None;
            }
            Tok::End(Tag::Template, _) => return self.in_head(token),
            Tok::End(tag, _) if is_stray(tag) => return None,
            Tok::End(..) => return self.before_table(token),
            Tok::Eof => return self.in_body(token),
        };
        use Tag::*;
        match s.tag {
            Caption => {
                self.back_to_table();
                self.active.push(Active::Marker);
                self.open(s);
                self.mode = Mode::InCaption;
            }
            Colgroup => {
                self.back_to_table();
                self.open(s);
                self.mode = Mode::InColumnGroup;
            }
            Col => {
                self.back_to_table();
                self.open_missing(Colgroup, "colgroup");
                self.mode = Mode::InColumnGroup;
                return Some(Tok::Start(s));
            }
            Tbody | Tfoot | Thead => {
                self.back_to_table();
                self.open(s);
                self.mode = Mode::InTableBody;
            }
            Td | Th | Tr => {
                self.back_to_table();
                self.open_missing(Tbody, "tbody");
                self.mode = Mode::InTableBody;
                return Some(Tok::Start(s));
            }
            // It doesn't belong here: the first one is over.
            Table => return self.close_table().then_some(Tok::Start(s)),
            Style | Script | Template => return self.in_head(Tok::Start(s)),
            Input if is_hidden(&s.attrs) => self.insert_empty(s),
            Form => {
                if self.form.is_none() && !self.has_template() {
                    let id = self.element(s.name, s.attrs, Ns::Html);
                    self.insert(id);
                    self.form = Some(id);
                }
            }
            _ => return self.before_table(Tok::Start(s)),
        }
        None
    }

    /// By the rules of ordinary content; what goes right into the table is
    /// put in front of it.
    fn before_table(&mut self, token: Tok) -> Left {
        self.foster = true;
        let left = self.in_body(token);
        self.foster = false;
        left
    }

    fn text_in_table(&mut self, text: String) {
        let fits = |t: Tag| t.is_table_part() || t == Tag::Template;
        let text = match text.contains('\0') {
            true => text.replace('\0', ""),
            false => text,
        };
        if self.stack.last_fits(fits) && text.chars().all(space) {
            self.insert_text(text);
        } else {
            self.before_table(Tok::Text(text));
        }
    }

    /// False if there is no table.
    fn close_table(&mut self) -> bool {
        let Some(i) = self.stack.find(Tag::Table, Scope::Table) else {
            return false;
        };
        self.stack.truncate(i);
        self.reset_mode();
        true
    }

    fn back_to_table(&mut self) {
        let stop = |t| matches!(t, Tag::Table | Tag::Template | Tag::Html);
        self.stack.close_to(stop);
    }

    fn back_to_body(&mut self) {
        let stop = |t: Tag| t.is_rows() || matches!(t, Tag::Template | Tag::Html);
        self.stack.close_to(stop);
    }

    fn back_to_row(&mut self) {
        let stop = |t| matches!(t, Tag::Tr | Tag::Template | Tag::Html);
        self.stack.close_to(stop);
    }

    pub(super) fn in_caption(&mut self, token: Tok) -> Left {
        let again = match &token {
            Tok::End(Tag::Caption, _) => false,
            Tok::Start(s) if is_part(s.tag) => true,
            Tok::End(Tag::Table, _) => true,
            Tok::End(tag, _) if is_stray(*tag) => return None,
            _ => return self.in_body(token),
        };
        let i = self.stack.find(Tag::Caption, Scope::Table)?;
        self.stack.truncate(i);
        self.clear_active();
        self.mode = Mode::InTable;
        again.then_some(token)
    }

    pub(super) fn in_column_group(&mut self, token: Tok) -> Left {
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
            Tok::Doctype(_) | Tok::End(Tag::Col, _) => return None,
            Tok::Start(s) if s.tag == Tag::Html => return self.in_body(Tok::Start(s)),
            Tok::Start(s) if s.tag == Tag::Col => {
                self.insert_empty(s);
                return None;
            }
            Tok::Start(s) if s.tag == Tag::Template => return self.in_head(Tok::Start(s)),
            Tok::End(Tag::Template, _) => return self.in_head(token),
            Tok::Eof => return self.in_body(token),
            other => other,
        };
        if !self.stack.last_fits(|t| t == Tag::Colgroup) {
            return None;
        }
        self.stack.pop();
        self.mode = Mode::InTable;
        Some(left).filter(|t| !matches!(t, Tok::End(Tag::Colgroup, _)))
    }

    pub(super) fn in_table_body(&mut self, token: Tok) -> Left {
        use Tag::*;
        match token {
            Tok::Start(s) if s.tag == Tr => {
                self.back_to_body();
                self.open(s);
                self.mode = Mode::InRow;
                None
            }
            Tok::Start(s) if s.tag.is_cell() => {
                self.back_to_body();
                self.open_missing(Tr, "tr");
                self.mode = Mode::InRow;
                Some(Tok::Start(s))
            }
            Tok::End(tag, _) if tag.is_rows() => {
                if self.stack.find(tag, Scope::Table).is_some() {
                    self.close_rows();
                }
                None
            }
            Tok::Start(ref s) if is_part(s.tag) => self.close_rows().then_some(token),
            Tok::End(Table, _) => self.close_rows().then_some(token),
            Tok::End(tag, _) if is_stray(tag) => None,
            other => self.in_table(other),
        }
    }

    /// The `<tbody>` or the like is over. False if there is none.
    fn close_rows(&mut self) -> bool {
        let any = self.stack.find_any(Tag::is_rows, Scope::Table).is_some();
        if any {
            self.back_to_body();
            self.stack.pop();
            self.mode = Mode::InTable;
        }
        any
    }

    pub(super) fn in_row(&mut self, token: Tok) -> Left {
        use Tag::*;
        match token {
            Tok::Start(s) if s.tag.is_cell() => {
                self.back_to_row();
                self.open(s);
                self.mode = Mode::InCell;
                self.active.push(Active::Marker);
                None
            }
            Tok::End(Tr, _) => {
                self.close_row();
                None
            }
            Tok::Start(ref s) if is_part(s.tag) => self.close_row().then_some(token),
            Tok::End(Table, _) => self.close_row().then_some(token),
            Tok::End(tag, _) if tag.is_rows() => {
                self.stack.find(tag, Scope::Table)?;
                self.close_row().then_some(token)
            }
            Tok::End(tag, _) if is_stray(tag) => None,
            other => self.in_table(other),
        }
    }

    /// False if there is none.
    fn close_row(&mut self) -> bool {
        let any = self.stack.find(Tag::Tr, Scope::Table).is_some();
        if any {
            self.back_to_row();
            self.stack.pop();
            self.mode = Mode::InTableBody;
        }
        any
    }

    pub(super) fn in_cell(&mut self, token: Tok) -> Left {
        use Tag::*;
        match &token {
            Tok::End(tag, _) if tag.is_cell() => {
                let i = self.stack.find(*tag, Scope::Table)?;
                self.close_cell(i);
                None
            }
            Tok::Start(s) if is_part(s.tag) => {
                let i = self.stack.find_any(Tag::is_cell, Scope::Table)?;
                self.close_cell(i);
                Some(token)
            }
            Tok::End(tag, _) if tag.is_table_part() => {
                self.stack.find(*tag, Scope::Table)?;
                let i = self.stack.find_any(Tag::is_cell, Scope::Table)?;
                self.close_cell(i);
                Some(token)
            }
            Tok::End(Body | Caption | Col | Colgroup | Html, _) => None,
            _ => self.in_body(token),
        }
    }

    fn close_cell(&mut self, at: usize) {
        self.stack.truncate(at);
        self.clear_active();
        self.mode = Mode::InRow;
    }
}

/// `<input type=hidden>` can be anywhere in a table: nobody sees it.
pub(super) fn is_hidden(attrs: &[(String, String)]) -> bool {
    let hidden = |(n, v): &(String, String)| n == "type" && v.eq_ignore_ascii_case("hidden");
    attrs.iter().any(hidden)
}
