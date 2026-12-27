#!/bin/sh
# Fetch the editors that `crates/coggg-shell/tests/editors.rs` tries CoGgg
# with, and make a page of each:
#
#   scripts/get-editors.sh /tmp/editors
#   COGGG_EDITORS=/tmp/editors cargo test -p coggg-shell --test editors
#
# They come from npm (Node.js 18 or later) and are no part of CoGgg.
set -eu
[ $# -eq 1 ] || { echo "usage: $0 FOLDER" >&2; exit 1; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
mkdir -p "$out/build"
cd "$out/build"
[ -f package.json ] || npm init -y >/dev/null
npm install --no-audit --no-fund esbuild@0.28 quill@2.0.3 trix@2.1 \
  prosemirror-example-setup@1 prosemirror-schema-basic@1 prosemirror-schema-list@1 \
  prosemirror-state@1 prosemirror-view@1 prosemirror-model@1 \
  lexical@0.54 @lexical/rich-text@0.54 @lexical/history@0.54 @lexical/list@0.54 @lexical/html@0.54

cat > pm.js <<'E'
import {EditorState} from "prosemirror-state"; import {EditorView} from "prosemirror-view"; import {Schema, DOMParser} from "prosemirror-model"; import {schema} from "prosemirror-schema-basic"; import {addListNodes} from "prosemirror-schema-list"; import {exampleSetup} from "prosemirror-example-setup";
const s = new Schema({nodes: addListNodes(schema.spec.nodes, "paragraph block*", "block"), marks: schema.spec.marks});
window.view = new EditorView(document.querySelector("#editor"), {state: EditorState.create({doc: DOMParser.fromSchema(s).parse(document.querySelector("#content")), plugins: exampleSetup({schema: s})})});
window.model = () => view.state.doc.toString();
E
cat > lex.js <<'E'
import {createEditor, $getRoot, FORMAT_TEXT_COMMAND, UNDO_COMMAND} from "lexical"; import {registerRichText, HeadingNode, QuoteNode} from "@lexical/rich-text"; import {registerHistory, createEmptyHistoryState} from "@lexical/history"; import {ListNode, ListItemNode, registerList, INSERT_UNORDERED_LIST_COMMAND} from "@lexical/list"; import {$generateHtmlFromNodes} from "@lexical/html";
const editor = createEditor({namespace: "x", nodes: [HeadingNode, QuoteNode, ListNode, ListItemNode], onError: (e) => { throw e; }, theme: {text: {bold: "b"}}});
editor.setRootElement(document.querySelector("#editor")); registerRichText(editor); registerHistory(editor, createEmptyHistoryState(), 300); registerList(editor);
window.editor = editor;
window.model = () => editor.read(() => $generateHtmlFromNodes(editor).replace(/ (style|dir|class|value)="[^"]*"/g, "").replace(/<\/?span>/g, ""));
document.querySelector("#bold").onclick = () => editor.dispatchCommand(FORMAT_TEXT_COMMAND, "bold");
document.querySelector("#list").onclick = () => editor.dispatchCommand(INSERT_UNORDERED_LIST_COMMAND, undefined);
E
for e in pm lex; do
  node_modules/.bin/esbuild $e.js --bundle --outfile="$out/$e.js" --format=iife
done
cp node_modules/quill/dist/quill.js node_modules/quill/dist/quill.snow.css \
  node_modules/trix/dist/trix.umd.min.js node_modules/trix/dist/trix.css "$out"
cat node_modules/prosemirror-view/style/prosemirror.css \
  node_modules/prosemirror-menu/style/menu.css \
  node_modules/prosemirror-example-setup/style/style.css > "$out/pm.css"

cat > "$out/pm.html" <<'E'
<!doctype html><meta charset=utf-8><link rel=stylesheet href=pm.css><style>.ProseMirror{height:300px}</style><h1>ProseMirror</h1><div id=editor></div><div style="display:none" id=content><p>First paragraph</p></div><script src=pm.js></script>
E
cat > "$out/quill.html" <<'E'
<!doctype html><meta charset=utf-8><link rel=stylesheet href=quill.snow.css><h1>Quill</h1><div id=editor style="height:300px"><p>First paragraph</p></div><script src=quill.js></script><script>window.quill = new Quill("#editor", {theme: "snow"}); window.model = () => quill.getSemanticHTML().replaceAll("&nbsp;", " ");</script>
E
cat > "$out/lex.html" <<'E'
<!doctype html><meta charset=utf-8><style>.b{font-weight:bold} #editor{border:1px solid #888;min-height:300px;padding:8px}</style><h1>Lexical</h1><button id=bold>Bold</button><button id=list>List</button><div id=editor contenteditable></div><script src=lex.js></script>
E
cat > "$out/trix.html" <<'E'
<!doctype html><meta charset=utf-8><link rel=stylesheet href=trix.css><h1>Trix</h1><input id=x type=hidden value="<div>First paragraph</div>"><trix-editor input=x></trix-editor><script src=trix.umd.min.js></script><script>window.model = () => x.value;</script>
E
