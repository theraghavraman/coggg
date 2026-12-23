//! # Cognet scripts (2.0)
//!
//! Page JavaScript runs in the Boa interpreter, one context per tab. The
//! DOM, events, timers, `location`, storage and the rest of the web API
//! surface are Cognet's own: a JavaScript prelude ([`PRELUDE`]) builds them
//! on a small set of native functions (`__c_*`) that read and change the
//! engine's [`Document`] directly. Nothing here can touch files, the
//! network or other tabs: a script can only change its own page, ask for a
//! navigation, and ask for more scripts to be loaded, which the shell
//! decides about.
//!
//! The document is lent to the context for the length of each entry point
//! ([`PageScript::run`], [`PageScript::dispatch`], [`PageScript::run_timers`])
//! and handed back with an [`Outcome`] saying what happened (whether the tree
//! changed, a navigation, alerts, console output, errors).

mod modules;

use boa_engine::builtins::promise::PromiseState;
use boa_engine::{
    deadline, js_string, Context, JsArgs, JsError, JsNativeError, JsResult, JsString, JsValue,
    NativeFunction, Source,
};
use cognet_engine::css::selector::{parse_selector_list, Selector};
use cognet_engine::dom::{Document, ElementData, NodeData, NodeId};
use modules::{Modules, Progress};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The JavaScript side of the web API.
pub const PRELUDE: &str = include_str!("prelude.js");

/// Most loop iterations in one loop, and deepest recursion, before a
/// script is stopped.
pub const LOOP_LIMIT: u64 = 20_000_000;
pub const RECURSION_LIMIT: usize = 800;
/// Longest a page's scripts may work while the page loads, all together,
/// before they are stopped (2.2).
pub const LOAD_TIME_LIMIT: Duration = Duration::from_secs(10);
/// Longest one event, timer or network reply may work (2.2).
pub const EVENT_TIME_LIMIT: Duration = Duration::from_secs(4);

/// Most memory one run of a page's scripts may add, when the program uses
/// [`CountingAllocator`].
const SCRIPT_MEMORY: usize = 1536 * 1024 * 1024;

/// The system's allocator, counting what is in use so that a page script
/// can be stopped before it uses up the computer's memory.
pub struct CountingAllocator;

// SAFETY: every call goes to the system's allocator unchanged; only a
// counter is kept beside it.
unsafe impl std::alloc::GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        deadline::ALLOCATED.fetch_add(l.size(), Ordering::Relaxed);
        std::alloc::System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        deadline::ALLOCATED.fetch_add(l.size(), Ordering::Relaxed);
        std::alloc::System.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        deadline::ALLOCATED.fetch_sub(l.size(), Ordering::Relaxed);
        std::alloc::System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, new: usize) -> *mut u8 {
        deadline::ALLOCATED.fetch_add(new, Ordering::Relaxed);
        deadline::ALLOCATED.fetch_sub(l.size(), Ordering::Relaxed);
        std::alloc::System.realloc(p, l, new)
    }
}

/// Stack page scripts run on (memory is only used as it is needed).
const SCRIPT_STACK: usize = 64 * 1024 * 1024;
/// The part of it kept for work that can't check how much is left.
const STACK_RESERVE: usize = 24 * 1024 * 1024;

/// Deepest element nesting a script may leave behind (the HTML parser's own
/// limit is a little lower).
pub const MAX_SCRIPT_TREE_DEPTH: usize = cognet_engine::html::MAX_DEPTH + 40;

/// A script to run: inline text, or text fetched from `url`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptSource {
    pub url: Option<String>,
    pub text: String,
}

/// A `<script type="module">`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleSource {
    pub node: NodeId,
    /// `src`, for the host to fetch; without one, `text` is the module.
    pub src: Option<String>,
    pub text: String,
}

/// The modules in a page, and what their names mean.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageModules {
    /// The address that others in the page count from.
    pub base: String,
    /// The text of `<script type="importmap">`.
    pub import_map: Option<String>,
    pub list: Vec<ModuleSource>,
}

/// What the page sees of the world while a script runs.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub url: String,
    /// Window size in CSS px.
    pub viewport: (f32, f32),
    pub scroll_y: f32,
    /// Border boxes in document coordinates, from the last layout.
    pub rects: HashMap<NodeId, [f32; 4]>,
    /// `document.cookie` as the page may read it.
    pub cookie: String,
    /// Milliseconds since the page's scripts started.
    pub now_ms: f64,
    /// The element with focus, if any.
    pub focus: Option<NodeId>,
}

/// A network request a page script made (`fetch`, `XMLHttpRequest`).
#[derive(Clone, Debug, PartialEq)]
pub struct FetchCall {
    pub id: u64,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// `credentials: "include"` or `withCredentials`.
    pub include_credentials: bool,
}

/// The answer to a [`FetchCall`].
#[derive(Clone, Debug, PartialEq)]
pub struct FetchReply {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub content_type: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
}

/// What an entry point did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Network requests the page made, to run and answer with
    /// [`PageScript::fetch_done`].
    pub fetches: Vec<FetchCall>,
    /// The document tree or attributes changed: restyle and lay out again.
    pub mutated: bool,
    /// `location` was set: (address as written, replace).
    pub navigate: Option<(String, bool)>,
    pub reload: bool,
    /// `history.back()` (-1) / `forward()` (+1).
    pub history: Option<i32>,
    /// `history.pushState`/`replaceState` changed the address shown.
    pub url_change: Option<String>,
    pub alerts: Vec<String>,
    pub console: Vec<String>,
    pub errors: Vec<String>,
    /// For [`PageScript::dispatch`]: the page called `preventDefault()`.
    pub default_prevented: bool,
    /// Cookies the page set through `document.cookie`.
    pub set_cookies: Vec<String>,
    /// External scripts the page added (`<script src>` inserted by script):
    /// the element and its `src`.
    pub load_scripts: Vec<(NodeId, String)>,
    /// Module files to fetch; hand them to [`PageScript::module_arrived`].
    pub load_modules: Vec<String>,
    /// `<script type="module">` elements that ran, or failed.
    pub modules_done: Vec<(NodeId, bool)>,
    /// `window.scrollTo` / `scrollIntoView`: document y to scroll to.
    pub scroll_to: Option<f32>,
    /// `element.focus()`.
    pub focus: Option<NodeId>,
    /// `element.click()` on a link or submit button: run its default action.
    pub activate: Option<NodeId>,
}

impl Outcome {
    fn merge(&mut self, o: Outcome) {
        self.mutated |= o.mutated;
        self.fetches.extend(o.fetches);
        if o.navigate.is_some() {
            self.navigate = o.navigate;
        }
        self.reload |= o.reload;
        if o.history.is_some() {
            self.history = o.history;
        }
        if o.url_change.is_some() {
            self.url_change = o.url_change;
        }
        self.alerts.extend(o.alerts);
        self.console.extend(o.console);
        self.errors.extend(o.errors);
        self.default_prevented |= o.default_prevented;
        self.set_cookies.extend(o.set_cookies);
        self.load_scripts.extend(o.load_scripts);
        self.load_modules.extend(o.load_modules);
        self.modules_done.extend(o.modules_done);
        if o.scroll_to.is_some() {
            self.scroll_to = o.scroll_to;
        }
        if o.focus.is_some() {
            self.focus = o.focus;
        }
        if o.activate.is_some() {
            self.activate = o.activate;
        }
    }
}

/// Keyboard and pointer details of an event the shell dispatches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventInit {
    pub key: String,
    pub client_x: f32,
    pub client_y: f32,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

struct Host {
    doc: Document,
    env: Env,
    out: Outcome,
    /// Inline `<script>` elements inserted by script, to run next.
    pending_inline: Vec<String>,
    /// Modules inserted by script.
    pending_modules: Vec<ModuleSource>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

fn host<R>(f: impl FnOnce(&mut Host) -> JsResult<R>) -> JsResult<R> {
    HOST.with(|h| {
        let mut b = h.borrow_mut();
        match b.as_mut() {
            Some(host) => f(host),
            None => Err(JsNativeError::typ()
                .with_message("the page is not available")
                .into()),
        }
    })
}

fn type_err(msg: &str) -> JsError {
    JsNativeError::typ().with_message(msg.to_string()).into()
}

fn arg_str(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    Ok(args
        .get_or_undefined(i)
        .to_string(ctx)?
        .to_std_string_escaped())
}

fn arg_id(h: &Host, args: &[JsValue], i: usize) -> JsResult<NodeId> {
    let v = args.get_or_undefined(i).as_number().unwrap_or(-1.0);
    if v < 0.0 || v.fract() != 0.0 || (v as usize) >= h.doc.nodes.len() {
        return Err(type_err("not a node"));
    }
    Ok(NodeId(v as usize))
}

fn s(v: &str) -> JsValue {
    JsValue::from(JsString::from(v))
}

fn array(values: impl IntoIterator<Item = JsValue>, ctx: &mut Context) -> JsValue {
    boa_engine::object::builtins::JsArray::from_iter(values, ctx).into()
}

fn ids_array(ids: &[NodeId], ctx: &mut Context) -> JsValue {
    array(ids.iter().map(|id| JsValue::from(id.0 as f64)), ctx)
}

fn strings_array(v: &[String], ctx: &mut Context) -> JsValue {
    array(v.iter().map(|x| s(x)), ctx)
}

fn parse_sel(sel: &str) -> JsResult<Vec<Selector>> {
    parse_selector_list(sel).ok_or_else(|| {
        JsNativeError::syntax()
            .with_message(format!("'{sel}' is not a valid selector"))
            .into()
    })
}

fn visible_children(doc: &Document, id: NodeId) -> Vec<NodeId> {
    doc.node(id)
        .children
        .iter()
        .copied()
        .filter(|&c| !doc.is_generated(c))
        .collect()
}

fn matching(doc: &Document, root: NodeId, sels: &[Selector], first: bool) -> Vec<NodeId> {
    let mut out = Vec::new();
    for n in doc.descendants(root).into_iter().skip(1) {
        if doc.element(n).is_none() || doc.is_generated(n) {
            continue;
        }
        if sels.iter().any(|s| s.matches(doc, n)) {
            out.push(n);
            if first {
                break;
            }
        }
    }
    out
}

/// Whether `id` is in the document (not detached).
fn connected(doc: &Document, id: NodeId) -> bool {
    doc.contains(doc.root(), id)
}

/// Inserting a `<script>` runs it (inline now, `src` once loaded).
fn note_inserted_scripts(h: &mut Host, id: NodeId) {
    if !connected(&h.doc, id) {
        return;
    }
    for n in h.doc.descendants(id) {
        if h.doc.tag(n) != Some("script") {
            continue;
        }
        let el = h.doc.element(n).unwrap();
        let module = is_module(el.attr("type"));
        if el.attr("data-cognet-ran").is_some() || !(module || runnable_type(el.attr("type"))) {
            continue;
        }
        if !module && el.attr("nomodule").is_some() {
            continue;
        }
        let src = el.attr("src").map(str::to_string);
        h.doc.set_attr(n, "data-cognet-ran", "");
        if module {
            let text = h.doc.text_content(n);
            h.pending_modules.push(ModuleSource { node: n, src, text });
            continue;
        }
        match src {
            Some(src) => h.out.load_scripts.push((n, src)),
            None => {
                let text = h.doc.text_content(n);
                h.pending_inline.push(text);
            }
        }
    }
}

/// `<script type="module">`.
pub fn is_module(t: Option<&str>) -> bool {
    t.is_some_and(|t| t.trim().eq_ignore_ascii_case("module"))
}

/// Classic scripts only: no modules, no data blocks.
pub fn runnable_type(t: Option<&str>) -> bool {
    match t.map(|t| t.trim().to_ascii_lowercase()) {
        None => true,
        Some(t) => matches!(
            t.as_str(),
            "" | "text/javascript"
                | "application/javascript"
                | "text/ecmascript"
                | "application/ecmascript"
                | "application/x-javascript"
                | "text/jscript"
        ),
    }
}

macro_rules! native {
    ($ctx:expr, $name:literal, $len:expr, $f:expr) => {
        $ctx.register_global_builtin_callable(
            js_string!($name),
            $len,
            NativeFunction::from_fn_ptr($f),
        )
        .expect("register native");
    };
}

fn register_natives(ctx: &mut Context) {
    native!(ctx, "__c_nodeType", 1, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        Ok(JsValue::from(match &h.doc.node(id).data {
            NodeData::Element(_) => 1,
            NodeData::Text(_) => 3,
            NodeData::Comment(_) => 8,
            NodeData::Document => 9,
            NodeData::Doctype(_) => 10,
        }))
    }));
    native!(ctx, "__c_tag", 1, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        Ok(match h.doc.tag(id) {
            Some(t) => s(t),
            None => JsValue::null(),
        })
    }));
    native!(ctx, "__c_parent", 1, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        Ok(JsValue::from(h.doc.parent(id).map_or(-1.0, |p| p.0 as f64)))
    }));
    native!(ctx, "__c_children", 1, |_, a, ctx| {
        let ids = host(|h| {
            let id = arg_id(h, a, 0)?;
            Ok(visible_children(&h.doc, id))
        })?;
        Ok(ids_array(&ids, ctx))
    });
    native!(ctx, "__c_text", 1, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        Ok(match &h.doc.node(id).data {
            NodeData::Text(t) | NodeData::Comment(t) => s(t),
            NodeData::Document | NodeData::Doctype(_) => JsValue::null(),
            NodeData::Element(_) => s(&h.doc.text_content(id)),
        })
    }));
    native!(ctx, "__c_setText", 2, |_, a, ctx| {
        let text = arg_str(a, 1, ctx)?;
        host(|h| {
            let id = arg_id(h, a, 0)?;
            match &mut h.doc.nodes[id.0].data {
                NodeData::Text(t) | NodeData::Comment(t) => *t = text,
                NodeData::Element(_) => h.doc.set_text_children(id, &text),
                _ => {}
            }
            h.out.mutated = true;
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_getAttr", 2, |_, a, ctx| {
        let name = arg_str(a, 1, ctx)?.to_ascii_lowercase();
        host(|h| {
            let id = arg_id(h, a, 0)?;
            Ok(match h.doc.element(id).and_then(|e| e.attr(&name)) {
                Some(v) => s(v),
                None => JsValue::null(),
            })
        })
    });
    native!(ctx, "__c_setAttr", 3, |_, a, ctx| {
        let name = arg_str(a, 1, ctx)?.to_ascii_lowercase();
        let value = arg_str(a, 2, ctx)?;
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '=' || c == '>') {
            return Err(JsNativeError::error()
                .with_message(format!("'{name}' is not a valid attribute name"))
                .into());
        }
        host(|h| {
            let id = arg_id(h, a, 0)?;
            let old = h
                .doc
                .element(id)
                .and_then(|e| e.attr(&name))
                .map(str::to_string);
            if old.as_deref() != Some(value.as_str()) {
                h.doc.set_attr(id, &name, &value);
                h.out.mutated = true;
            }
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_removeAttr", 2, |_, a, ctx| {
        let name = arg_str(a, 1, ctx)?.to_ascii_lowercase();
        host(|h| {
            let id = arg_id(h, a, 0)?;
            if h.doc.element(id).and_then(|e| e.attr(&name)).is_some() {
                h.doc.remove_attr(id, &name);
                h.out.mutated = true;
            }
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_attrNames", 1, |_, a, ctx| {
        let names = host(|h| {
            let id = arg_id(h, a, 0)?;
            Ok(h.doc
                .element(id)
                .map(|e| e.attrs.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>())
                .unwrap_or_default())
        })?;
        Ok(strings_array(&names, ctx))
    });
    native!(ctx, "__c_create", 1, |_, a, ctx| {
        let tag = arg_str(a, 0, ctx)?.to_ascii_lowercase();
        if tag.is_empty() || tag.starts_with(':') || tag.contains(char::is_whitespace) {
            return Err(JsNativeError::error()
                .with_message(format!("'{tag}' is not a valid tag name"))
                .into());
        }
        host(|h| {
            let id = h.doc.create(NodeData::Element(ElementData {
                tag,
                attrs: Vec::new(),
            }));
            Ok(JsValue::from(id.0 as f64))
        })
    });
    native!(ctx, "__c_createText", 2, |_, a, ctx| {
        let text = arg_str(a, 0, ctx)?;
        let comment = a.get_or_undefined(1).to_boolean();
        host(|h| {
            let id = h.doc.create(if comment {
                NodeData::Comment(text)
            } else {
                NodeData::Text(text)
            });
            Ok(JsValue::from(id.0 as f64))
        })
    });
    native!(ctx, "__c_insert", 3, |_, a, _| host(|h| {
        // insert(parent, child, before | -1)
        let parent = arg_id(h, a, 0)?;
        let child = arg_id(h, a, 1)?;
        if h.doc.contains(child, parent) {
            return Err(JsNativeError::error()
                .with_message("HierarchyRequestError: the new child contains the parent")
                .into());
        }
        if matches!(
            h.doc.node(parent).data,
            NodeData::Text(_) | NodeData::Comment(_)
        ) {
            return Err(type_err(
                "HierarchyRequestError: text nodes have no children",
            ));
        }
        h.doc.detach(child);
        let before = a.get_or_undefined(2).as_number().unwrap_or(-1.0);
        if before >= 0.0 && (before as usize) < h.doc.nodes.len() {
            let b = NodeId(before as usize);
            if h.doc.parent(b) != Some(parent) {
                return Err(type_err("NotFoundError: the reference node is not a child"));
            }
            h.doc.insert_before(parent, child, b);
        } else {
            // Keep a generated ::after last.
            let after = h
                .doc
                .node(parent)
                .children
                .iter()
                .copied()
                .find(|&c| h.doc.generated_pseudo(c) == Some("after"));
            match after {
                Some(g) => h.doc.insert_before(parent, child, g),
                None => h.doc.append(parent, child),
            }
        }
        h.out.mutated = true;
        note_inserted_scripts(h, child);
        Ok(JsValue::undefined())
    }));
    native!(ctx, "__c_scrollTop", 1, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        Ok(JsValue::from(
            h.doc.scroll.get(&id).copied().unwrap_or(0.0) as f64
        ))
    }));
    native!(ctx, "__c_setScrollTop", 2, |_, a, ctx| {
        let v = a.get_or_undefined(1).to_number(ctx)?;
        host(|h| {
            let id = arg_id(h, a, 0)?;
            // Layout keeps it within the content; until then it reads back
            // as set.
            h.doc.scroll.insert(
                id,
                if v.is_finite() {
                    v.max(0.0) as f32
                } else {
                    0.0
                },
            );
            h.out.mutated = true;
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_detach", 1, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        if h.doc.parent(id).is_some() {
            h.doc.detach(id);
            h.out.mutated = true;
        }
        Ok(JsValue::undefined())
    }));
    native!(ctx, "__c_clone", 2, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        let deep = a.get_or_undefined(1).to_boolean();
        let copy = if deep {
            let src = h.doc.clone();
            h.doc.import(&src, id)
        } else {
            let data = h.doc.node(id).data.clone();
            h.doc.create(data)
        };
        Ok(JsValue::from(copy.0 as f64))
    }));
    native!(ctx, "__c_qs", 2, |_, a, ctx| {
        let sel = arg_str(a, 1, ctx)?;
        let sels = parse_sel(&sel)?;
        host(|h| {
            let root = arg_id(h, a, 0)?;
            Ok(JsValue::from(
                matching(&h.doc, root, &sels, true)
                    .first()
                    .map_or(-1.0, |n| n.0 as f64),
            ))
        })
    });
    native!(ctx, "__c_qsa", 2, |_, a, ctx| {
        let sel = arg_str(a, 1, ctx)?;
        let sels = parse_sel(&sel)?;
        let ids = host(|h| {
            let root = arg_id(h, a, 0)?;
            Ok(matching(&h.doc, root, &sels, false))
        })?;
        Ok(ids_array(&ids, ctx))
    });
    native!(ctx, "__c_matches", 2, |_, a, ctx| {
        let sel = arg_str(a, 1, ctx)?;
        let sels = parse_sel(&sel)?;
        host(|h| {
            let id = arg_id(h, a, 0)?;
            Ok(JsValue::from(
                h.doc.element(id).is_some() && sels.iter().any(|s| s.matches(&h.doc, id)),
            ))
        })
    });
    native!(ctx, "__c_byId", 1, |_, a, ctx| {
        let want = arg_str(a, 0, ctx)?;
        host(|h| {
            let found = h
                .doc
                .descendants(h.doc.root())
                .into_iter()
                .find(|&n| h.doc.element(n).and_then(|e| e.id()) == Some(want.as_str()));
            Ok(JsValue::from(found.map_or(-1.0, |n| n.0 as f64)))
        })
    });
    native!(ctx, "__c_innerHTML", 2, |_, a, _| host(|h| {
        let id = arg_id(h, a, 0)?;
        let outer = a.get_or_undefined(1).to_boolean();
        Ok(s(&if outer {
            h.doc.outer_html(id)
        } else {
            h.doc.inner_html(id)
        }))
    }));
    native!(ctx, "__c_setInnerHTML", 2, |_, a, ctx| {
        let html = arg_str(a, 1, ctx)?;
        host(|h| {
            let id = arg_id(h, a, 0)?;
            for c in visible_children(&h.doc, id) {
                h.doc.detach(c);
            }
            let (frag, kids) = cognet_engine::html::parse_fragment(&html);
            for k in kids {
                let copy = h.doc.import(&frag, k);
                h.doc.append(id, copy);
                // Scripts inserted with innerHTML never run (as in other
                // browsers); mark them so appendChild doesn't run them later.
                for n in h.doc.descendants(copy) {
                    if h.doc.tag(n) == Some("script") {
                        h.doc.set_attr(n, "data-cognet-ran", "");
                    }
                }
            }
            h.out.mutated = true;
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_insertHTML", 3, |_, a, ctx| {
        // insertAdjacentHTML: where = 0 beforebegin, 1 afterbegin, 2 beforeend, 3 afterend
        let html = arg_str(a, 2, ctx)?;
        host(|h| {
            let id = arg_id(h, a, 0)?;
            let wh = a.get_or_undefined(1).as_number().unwrap_or(2.0) as i32;
            let (frag, kids) = cognet_engine::html::parse_fragment(&html);
            let parent = match wh {
                0 | 3 => match h.doc.parent(id) {
                    Some(p) => p,
                    None => return Ok(JsValue::undefined()),
                },
                _ => id,
            };
            let reference: Option<NodeId> = match wh {
                0 => Some(id),
                1 => visible_children(&h.doc, id).first().copied(),
                3 => {
                    let sibs = h.doc.node(parent).children.clone();
                    sibs.iter()
                        .position(|&c| c == id)
                        .and_then(|i| sibs.get(i + 1).copied())
                }
                _ => None,
            };
            for k in kids {
                let copy = h.doc.import(&frag, k);
                match reference {
                    Some(r) => h.doc.insert_before(parent, copy, r),
                    None => h.doc.append(parent, copy),
                }
            }
            h.out.mutated = true;
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_docIds", 0, |_, _, ctx| {
        let ids = host(|h| {
            let d = &h.doc;
            let html = d.document_element();
            let head = html.and_then(|x| {
                d.node(x)
                    .children
                    .iter()
                    .copied()
                    .find(|&c| d.tag(c) == Some("head"))
            });
            Ok([Some(d.root()), html, head, d.body()]
                .iter()
                .map(|o| o.map_or(-1.0, |n| n.0 as f64))
                .collect::<Vec<_>>())
        })?;
        Ok(array(ids.into_iter().map(JsValue::from), ctx))
    });
    native!(ctx, "__c_rect", 1, |_, a, ctx| {
        let r = host(|h| {
            let id = arg_id(h, a, 0)?;
            Ok(h.env.rects.get(&id).copied().map(|r| (r, h.env.scroll_y)))
        })?;
        Ok(match r {
            Some((r, sy)) => array(
                [r[0], r[1] - sy, r[2], r[3], r[1]]
                    .into_iter()
                    .map(|v| JsValue::from(v as f64)),
                ctx,
            ),
            None => JsValue::null(),
        })
    });
    native!(ctx, "__c_env", 1, |_, a, ctx| {
        let key = arg_str(a, 0, ctx)?;
        host(|h| {
            Ok(match key.as_str() {
                "url" => s(&h.env.url),
                "width" => JsValue::from(h.env.viewport.0 as f64),
                "height" => JsValue::from(h.env.viewport.1 as f64),
                "scrollY" => JsValue::from(h.env.scroll_y as f64),
                "cookie" => s(&h.env.cookie),
                "now" => JsValue::from(h.env.now_ms),
                "focus" => JsValue::from(h.env.focus.map_or(-1.0, |n| n.0 as f64)),
                _ => JsValue::undefined(),
            })
        })
    });
    native!(ctx, "__c_fetch", 6, |_, a, ctx| {
        // fetch(id, url, method, [k, v, k, v…], body | null)
        let id = a.get_or_undefined(0).as_number().unwrap_or(0.0) as u64;
        let url = arg_str(a, 1, ctx)?;
        let method = arg_str(a, 2, ctx)?;
        let mut headers = Vec::new();
        if let Some(obj) = a.get_or_undefined(3).as_object() {
            let len = obj
                .get(js_string!("length"), ctx)?
                .as_number()
                .unwrap_or(0.0) as u32;
            let mut i = 0;
            while i + 1 < len.min(200) {
                let k = obj.get(i, ctx)?.to_string(ctx)?.to_std_string_escaped();
                let v = obj.get(i + 1, ctx)?.to_string(ctx)?.to_std_string_escaped();
                headers.push((k, v));
                i += 2;
            }
        }
        let body = match a.get_or_undefined(4) {
            v if v.is_null_or_undefined() => None,
            v => Some(v.to_string(ctx)?.to_std_string_escaped()),
        };
        let include_credentials = a.get_or_undefined(5).to_boolean();
        host(|h| {
            if h.out.fetches.len() < 100 {
                h.out.fetches.push(FetchCall {
                    id,
                    url,
                    method,
                    headers,
                    body,
                    include_credentials,
                });
            }
            Ok(JsValue::undefined())
        })
    });
    native!(ctx, "__c_out", 3, |_, a, ctx| {
        // Requests from the page to the shell.
        let kind = arg_str(a, 0, ctx)?;
        let v = arg_str(a, 1, ctx)?;
        let flag = a.get_or_undefined(2).to_boolean();
        let num = a.get_or_undefined(1).as_number();
        host(|h| {
            match kind.as_str() {
                "log" => {
                    if h.out.console.len() < 500 {
                        h.out.console.push(v.chars().take(2000).collect());
                    }
                }
                "error" => {
                    if h.out.errors.len() < 200 {
                        h.out.errors.push(v.chars().take(2000).collect());
                    }
                }
                "alert" => h.out.alerts.push(v.chars().take(500).collect()),
                "navigate" => h.out.navigate = Some((v, flag)),
                "reload" => h.out.reload = true,
                "history" => h.out.history = num.map(|n| n as i32),
                "url" => {
                    h.out.url_change = Some(v.clone());
                    h.env.url = v;
                }
                "cookie" => {
                    h.out.set_cookies.push(v.clone());
                    // Visible to the page right away (name=value only).
                    let pair = v.split(';').next().unwrap_or("").trim().to_string();
                    if let Some((name, _)) = pair.split_once('=') {
                        let mut parts: Vec<String> = h
                            .env
                            .cookie
                            .split("; ")
                            .filter(|c| !c.is_empty() && !c.starts_with(&format!("{name}=")))
                            .map(str::to_string)
                            .collect();
                        parts.push(pair);
                        h.env.cookie = parts.join("; ");
                    }
                }
                "scroll" => h.out.scroll_to = num.map(|n| n as f32),
                "focus" => {
                    if let Some(n) = num.filter(|n| *n >= 0.0) {
                        h.out.focus = Some(NodeId(n as usize));
                        h.env.focus = Some(NodeId(n as usize));
                    }
                }
                "activate" => {
                    if let Some(n) = num.filter(|n| *n >= 0.0) {
                        h.out.activate = Some(NodeId(n as usize));
                    }
                }
                _ => {}
            }
            Ok(JsValue::undefined())
        })
    });
}

/// One tab's scripting context.
pub struct PageScript {
    ctx: Context,
    /// Everything the page logged, newest last (kept short).
    pub console: Vec<String>,
    /// Uncaught errors, newest last.
    pub errors: Vec<String>,
    /// When the page's scripts must be done, while the page loads.
    deadline: Option<Instant>,
    load_limit: Duration,
    event_limit: Duration,
    stopped: bool,
    modules: Rc<Modules>,
    /// The page's modules still to run, in order, and those that scripts
    /// inserted, which run as they come: address and element.
    queue: VecDeque<(String, NodeId)>,
    loose: Vec<(String, NodeId)>,
    /// Inline modules seen so far.
    inline: usize,
    /// `DOMContentLoaded` and `load` wait for the page's modules.
    loading: bool,
}

impl Default for PageScript {
    fn default() -> Self {
        Self::new()
    }
}

impl PageScript {
    pub fn new() -> PageScript {
        let modules: Rc<Modules> = Rc::default();
        let mut ctx = Context::builder()
            .module_loader(modules.clone())
            .build()
            .expect("a script context");
        ctx.runtime_limits_mut()
            .set_loop_iteration_limit(LOOP_LIMIT);
        ctx.runtime_limits_mut()
            .set_recursion_limit(RECURSION_LIMIT);
        register_natives(&mut ctx);
        if let Err(e) = ctx.eval(Source::from_bytes(PRELUDE)) {
            panic!("Cognet's script prelude failed: {e}");
        }
        PageScript {
            ctx,
            console: Vec::new(),
            errors: Vec::new(),
            deadline: None,
            load_limit: LOAD_TIME_LIMIT,
            event_limit: EVENT_TIME_LIMIT,
            stopped: false,
            modules,
            queue: VecDeque::new(),
            loose: Vec::new(),
            inline: 0,
            loading: false,
        }
    }

    /// Use other time limits (tests).
    pub fn set_time_limits(&mut self, load: Duration, event: Duration) {
        self.load_limit = load;
        self.event_limit = event;
    }

    /// The scripts ran past their time limit and were stopped. Nothing of
    /// this page's runs any more.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// Lend `doc` to the context, run `f`, then any inline scripts it
    /// inserted and the promise jobs, and take `doc` back.
    ///
    /// Runs on a stack of its own size on every system, with a limit well
    /// before its end, so deep recursion is an error and not a crash.
    fn enter(
        &mut self,
        doc: &mut Document,
        env: Env,
        f: impl FnOnce(&mut Context) -> JsResult<JsValue>,
    ) -> (Option<JsValue>, Outcome) {
        stacker::grow(SCRIPT_STACK, || {
            let before = deadline::set_stack_room(SCRIPT_STACK - STACK_RESERVE);
            let r = self.enter_on_stack(doc, env, f);
            deadline::restore_stack(before);
            r
        })
    }

    fn enter_on_stack(
        &mut self,
        doc: &mut Document,
        env: Env,
        f: impl FnOnce(&mut Context) -> JsResult<JsValue>,
    ) -> (Option<JsValue>, Outcome) {
        if self.stopped {
            return (None, Outcome::default());
        }
        let until = self
            .deadline
            .unwrap_or_else(|| Instant::now() + self.event_limit);
        deadline::set(Some(until));
        deadline::set_memory_room(Some(SCRIPT_MEMORY));
        let lent = std::mem::take(doc);
        HOST.with(|h| {
            *h.borrow_mut() = Some(Host {
                doc: lent,
                env,
                out: Outcome::default(),
                pending_inline: Vec::new(),
                pending_modules: Vec::new(),
            })
        });
        let mut errors = Vec::new();
        let value = match f(&mut self.ctx) {
            Ok(v) => Some(v),
            Err(e) => {
                errors.push(describe(&e, &mut self.ctx));
                None
            }
        };
        if let Err(e) = self.ctx.run_jobs() {
            errors.push(describe(&e, &mut self.ctx));
        }
        // Inline scripts the page inserted run now, in order (bounded).
        for _ in 0..50 {
            let next = HOST.with(|h| {
                h.borrow_mut()
                    .as_mut()
                    .map(|h| std::mem::take(&mut h.pending_inline))
                    .unwrap_or_default()
            });
            if next.is_empty() || deadline::was_hit() {
                break;
            }
            for text in next {
                if let Err(e) = self.ctx.eval(Source::from_bytes(&text)) {
                    errors.push(describe(&e, &mut self.ctx));
                }
                let _ = self.ctx.run_jobs();
            }
        }
        if deadline::was_hit() {
            self.stopped = true;
            errors.push(
                "The page's scripts took too long or too much memory and were stopped".into(),
            );
        }
        deadline::set(None);
        deadline::set_memory_room(None);
        if self.stopped {
            // Nothing of the page runs again: give its memory back.
            self.ctx = Context::default();
        }
        let mut host = HOST.with(|h| h.borrow_mut().take()).expect("host");
        *doc = std::mem::take(&mut host.doc);
        if host.out.mutated && doc.limit_depth(MAX_SCRIPT_TREE_DEPTH) {
            errors.push(
                "The page built elements nested too deeply; the innermost are not shown".into(),
            );
        }
        host.out.errors.extend(errors);
        for m in std::mem::take(&mut host.pending_modules) {
            match self.add_module(&m) {
                Ok(a) => self.loose.push((a, m.node)),
                Err(e) => host.out.errors.push(e),
            }
        }
        if !self.stopped {
            host.out.load_modules.extend(self.modules.take_wanted());
        }
        self.console.extend(host.out.console.iter().cloned());
        self.errors.extend(host.out.errors.iter().cloned());
        let keep = |v: &mut Vec<String>| {
            if v.len() > 500 {
                v.drain(..v.len() - 500);
            }
        };
        keep(&mut self.console);
        keep(&mut self.errors);
        (value, host.out)
    }

    /// Run the page's scripts in document order, then fire
    /// `DOMContentLoaded` and `load`.
    pub fn run(&mut self, doc: &mut Document, env: Env, scripts: &[ScriptSource]) -> Outcome {
        let modules = PageModules {
            base: env.url.clone(),
            ..Default::default()
        };
        self.run_page(doc, env, scripts, &modules)
    }

    /// Run the page's scripts in document order, then its modules once their
    /// files are here, then fire `DOMContentLoaded` and `load`.
    pub fn run_page(
        &mut self,
        doc: &mut Document,
        env: Env,
        scripts: &[ScriptSource],
        modules: &PageModules,
    ) -> Outcome {
        self.deadline = Some(Instant::now() + self.load_limit);
        self.modules.set_base(&modules.base);
        self.loading = true;
        let mut total = Outcome::default();
        if let Some(map) = &modules.import_map {
            let mut lines = String::new();
            let (_, out) = self.enter(doc, env.clone(), |ctx| {
                let v = call_global(ctx, "__cognet_importMap", &[s(map)])?;
                lines = v.to_string(ctx)?.to_std_string_lossy();
                Ok(v)
            });
            total.merge(out);
            self.modules.set_import_map(&lines);
        }
        total.merge(self.run_all(doc, env.clone(), scripts));
        if total.navigate.is_none() {
            for m in &modules.list {
                match self.add_module(m) {
                    Ok(a) => self.queue.push_back((a, m.node)),
                    Err(e) => total.errors.push(e),
                }
            }
            total.load_modules.extend(self.modules.take_wanted());
            total.merge(self.advance(doc, env));
        }
        self.deadline = None;
        total
    }

    /// Note a module of the page, and return the address it is known by.
    fn add_module(&mut self, m: &ModuleSource) -> Result<String, String> {
        if let Some(src) = &m.src {
            return self.modules.want_from_page(src);
        }
        self.inline += 1;
        let base = self.modules.base();
        let address = format!("{base}#cognet-inline-{}", self.inline);
        let modules = self.modules.clone();
        // Parsing needs the same room as running.
        stacker::grow(SCRIPT_STACK, || {
            let before = deadline::set_stack_room(SCRIPT_STACK - STACK_RESERVE);
            modules.arrived(&address, &base, &m.text, &mut self.ctx);
            deadline::restore_stack(before);
        });
        Ok(address)
    }

    /// Run the modules whose files are all here.
    fn advance(&mut self, doc: &mut Document, env: Env) -> Outcome {
        let mut total = Outcome::default();
        if self.ctx.has_waiting_imports() {
            let (_, out) = self.enter(doc, env.clone(), |ctx| {
                ctx.retry_imports();
                Ok(JsValue::undefined())
            });
            total.merge(out);
        }
        for (address, node) in std::mem::take(&mut self.loose) {
            if !self.run_module(doc, &env, &address, node, &mut total) {
                self.loose.push((address, node));
            }
        }
        while let Some((address, node)) = self.queue.pop_front() {
            if !self.run_module(doc, &env, &address, node, &mut total) {
                self.queue.push_front((address, node));
                return total;
            }
            if total.navigate.is_some() {
                self.queue.clear();
                self.loading = false;
                return total;
            }
        }
        if std::mem::take(&mut self.loading) {
            let (_, out) = self.enter(doc, env, |ctx| call_global(ctx, "__cognet_loaded", &[]));
            total.merge(out);
        }
        total
    }

    /// Run a module if everything it needs is here. Returns whether it is
    /// done with, for better or worse.
    fn run_module(
        &mut self,
        doc: &mut Document,
        env: &Env,
        address: &str,
        node: NodeId,
        total: &mut Outcome,
    ) -> bool {
        match self.modules.progress(address) {
            Progress::Waiting => return false,
            Progress::Failed(e) => {
                self.errors.push(e.clone());
                total.errors.push(e);
                total.modules_done.push((node, false));
                return true;
            }
            Progress::Ready => {}
        }
        let Some(module) = self.modules.get(address) else {
            return true;
        };
        let (v, out) = self.enter(doc, env.clone(), |ctx| {
            let done = module.load_link_evaluate(ctx);
            ctx.run_jobs()?;
            match done.state() {
                PromiseState::Rejected(e) => Err(JsError::from_opaque(e)),
                _ => Ok(JsValue::undefined()),
            }
        });
        total.merge(out);
        total.modules_done.push((node, v.is_some()));
        true
    }

    /// A module file from [`Outcome::load_modules`] arrived: the address it
    /// was found at, and its text; or why it didn't.
    pub fn module_arrived(
        &mut self,
        doc: &mut Document,
        env: Env,
        address: &str,
        file: Result<(String, String), String>,
    ) -> Outcome {
        if self.stopped {
            return Outcome::default();
        }
        self.deadline = Some(Instant::now() + self.load_limit);
        match file {
            Err(e) => self.modules.failed(address, &e),
            Ok((found_at, text)) => {
                let modules = self.modules.clone();
                stacker::grow(SCRIPT_STACK, || {
                    let before = deadline::set_stack_room(SCRIPT_STACK - STACK_RESERVE);
                    modules.arrived(address, &found_at, &text, &mut self.ctx);
                    deadline::restore_stack(before);
                });
            }
        }
        let mut total = Outcome {
            load_modules: self.modules.take_wanted(),
            ..Default::default()
        };
        total.merge(self.advance(doc, env));
        self.deadline = None;
        total
    }

    /// Whether the page's modules are still arriving.
    pub fn waits_for_modules(&self) -> bool {
        self.loading && !self.stopped
    }

    fn run_all(&mut self, doc: &mut Document, env: Env, scripts: &[ScriptSource]) -> Outcome {
        let mut total = Outcome::default();
        let mut env = env;
        for sc in scripts {
            let (_, out) = self.enter(doc, env.clone(), |ctx| eval_script(ctx, sc));
            if let Some(u) = &out.url_change {
                env.url = u.clone();
            }
            let mut out = out;
            if let Some(u) = &sc.url {
                for e in out.errors.iter_mut() {
                    *e = format!("{u}: {e}");
                }
            }
            total.merge(out);
            if total.navigate.is_some() {
                break;
            }
        }
        total
    }

    /// Run more scripts later (ones the page inserted with `src`).
    pub fn run_more(&mut self, doc: &mut Document, env: Env, scripts: &[ScriptSource]) -> Outcome {
        let mut total = Outcome::default();
        for sc in scripts {
            let (_, out) = self.enter(doc, env.clone(), |ctx| eval_script(ctx, sc));
            total.merge(out);
        }
        total
    }

    /// Dispatch a DOM event at `target` (bubbling through its ancestors
    /// to `document` and `window`). `default_prevented` in the result says
    /// whether the shell should skip the default action.
    pub fn dispatch(
        &mut self,
        doc: &mut Document,
        env: Env,
        target: NodeId,
        kind: &str,
        init: &EventInit,
    ) -> Outcome {
        let args = [
            JsValue::from(target.0 as f64),
            s(kind),
            s(&init.key),
            JsValue::from(init.client_x as f64),
            JsValue::from(init.client_y as f64),
            JsValue::from(
                (init.shift as i32)
                    | (init.ctrl as i32) << 1
                    | (init.alt as i32) << 2
                    | (init.meta as i32) << 3,
            ),
        ];
        let (v, mut out) = self.enter(doc, env, |ctx| call_global(ctx, "__cognet_dispatch", &args));
        if v.is_some_and(|v| v.to_boolean()) {
            out.default_prevented = true;
        }
        out
    }

    /// Run timers that are due at `env.now_ms`.
    pub fn run_timers(&mut self, doc: &mut Document, env: Env) -> Outcome {
        let now = JsValue::from(env.now_ms);
        self.enter(doc, env, |ctx| {
            call_global(ctx, "__cognet_runTimers", &[now])
        })
        .1
    }

    /// Answer a page's network request (`Err` is a network error the page
    /// sees as a rejected promise).
    pub fn fetch_done(
        &mut self,
        doc: &mut Document,
        env: Env,
        id: u64,
        reply: Result<FetchReply, String>,
    ) -> Outcome {
        let args: Vec<JsValue> = match &reply {
            Ok(r) => {
                let mut flat = Vec::new();
                for (k, v) in &r.headers {
                    flat.push(s(k));
                    flat.push(s(v));
                }
                let arr = boa_engine::object::builtins::JsArray::from_iter(flat, &mut self.ctx);
                vec![
                    JsValue::from(id as f64),
                    JsValue::from(r.status as f64),
                    s(&r.status_text),
                    s(&r.url),
                    s(&r.content_type),
                    s(&r.body),
                    arr.into(),
                    JsValue::null(),
                ]
            }
            Err(e) => vec![
                JsValue::from(id as f64),
                JsValue::from(0),
                s(""),
                s(""),
                s(""),
                s(""),
                JsValue::null(),
                s(e),
            ],
        };
        self.enter(doc, env, |ctx| {
            call_global(ctx, "__cognet_fetchDone", &args)
        })
        .1
    }

    /// When the next timer is due (page milliseconds), if any.
    pub fn next_timer(&mut self) -> Option<f64> {
        if self.stopped {
            return None;
        }
        // A page could replace this function with a slow one.
        deadline::set(Some(Instant::now() + self.event_limit));
        let v = call_global(&mut self.ctx, "__cognet_nextTimer", &[]);
        self.stopped |= deadline::was_hit();
        deadline::set(None);
        let v = v.ok()?;
        let n = v.as_number()?;
        (n >= 0.0).then_some(n)
    }

    /// Whether the page wants to know when the window scrolls (`scroll`)
    /// or changes size (`resize`).
    pub fn window_listens(&mut self, kind: &str) -> bool {
        if self.stopped {
            return false;
        }
        deadline::set(Some(Instant::now() + self.event_limit));
        let v = call_global(&mut self.ctx, "__cognet_windowListens", &[s(kind)]);
        self.stopped |= deadline::was_hit();
        deadline::set(None);
        v.is_ok_and(|v| v.to_boolean())
    }

    /// Dispatch `scroll` or `resize` to the window.
    pub fn window_event(&mut self, doc: &mut Document, env: Env, kind: &str) -> Outcome {
        self.enter(doc, env, |ctx| {
            call_global(ctx, "__cognet_windowEvent", &[s(kind)])
        })
        .1
    }

    /// Whether `node` itself has a listener or handler for `kind`.
    pub fn listens(&mut self, doc: &mut Document, env: Env, node: NodeId, kind: &str) -> bool {
        if self.stopped {
            return false;
        }
        let args = [JsValue::from(node.0 as f64), s(kind)];
        let (v, _) = self.enter(doc, env, |ctx| call_global(ctx, "__cognet_listens", &args));
        v.is_some_and(|v| v.to_boolean())
    }

    /// Whether the page registered any listener or inline handler for
    /// `kind` (so the shell can skip dispatching when nobody listens).
    pub fn has_listeners(&mut self) -> bool {
        call_global(&mut self.ctx, "__cognet_hasListeners", &[])
            .map(|v| v.to_boolean())
            .unwrap_or(true)
    }

    /// Evaluate an expression against the page (for tests and the
    /// headless `--eval` option). Returns its value as text.
    pub fn eval(&mut self, doc: &mut Document, env: Env, code: &str) -> (String, Outcome) {
        let (v, out) = self.enter(doc, env, |ctx| ctx.eval(Source::from_bytes(code)));
        let text = match v {
            Some(v) => v
                .to_string(&mut self.ctx)
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default(),
            None => out.errors.last().cloned().unwrap_or_default(),
        };
        (text, out)
    }
}

fn call_global(ctx: &mut Context, name: &str, args: &[JsValue]) -> JsResult<JsValue> {
    let f = ctx.global_object().get(JsString::from(name), ctx)?;
    match f.as_callable() {
        Some(f) => f.call(&JsValue::undefined(), args, ctx),
        None => Err(type_err("prelude function missing")),
    }
}

/// Run a classic script; what it imports counts from its own address.
fn eval_script(ctx: &mut Context, script: &ScriptSource) -> JsResult<JsValue> {
    let source = Source::from_bytes(script.text.as_bytes());
    match &script.url {
        Some(u) => ctx.eval(source.with_path(std::path::Path::new(u))),
        None => ctx.eval(source),
    }
}

fn describe(e: &JsError, ctx: &mut Context) -> String {
    let _ = ctx;
    let s = e.to_string();
    s.lines().next().unwrap_or("").chars().take(500).collect()
}

/// Every classic `<script>` of a document in order: inline text, or the
/// `src` to fetch. Marks them as run.
pub fn collect_scripts(doc: &mut Document) -> Vec<(NodeId, Option<String>, String)> {
    let mut out = Vec::new();
    for n in doc.descendants(doc.root()) {
        let Some(el) = doc.element(n) else { continue };
        if el.tag != "script" || el.attr("data-cognet-ran").is_some() {
            continue;
        }
        if !runnable_type(el.attr("type")) || el.attr("nomodule").is_some() {
            continue;
        }
        let src = el
            .attr("src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let text = if src.is_some() {
            String::new()
        } else {
            doc.text_content(n)
        };
        out.push((n, src, text));
    }
    for (n, _, _) in &out {
        doc.set_attr(*n, "data-cognet-ran", "");
    }
    out
}
