# The design of the browser half of Gloria

Status: written on 2026-12-11. This page describes the static pipeline: HTML to DOM tree to style to layout to
display list to picture. The page runs the scripts of a document in the engine `gloria-js`. Section 12 says what is implemented.
Section 13 lists the choices that are open.

The decisions in [design.md](design.md) apply. The terms are in [CONTEXT.md](../CONTEXT.md).

## 1. Crates

| Crate | Contents | Third-party crates |
|---|---|---|
| `gloria` | The library: DOM tree, HTML parser glue, CSS, style, layout, display list, host interfaces, the embedding API | html5ever, cssparser, selectors, precomputed-hash, encoding_rs, zune-core, zune-png, zune-jpeg, zune-bmp |
| `gloria-ref` | The reference backend: the Text interface with cosmic-text, a rasterizer for the display list with tiny-skia, PNG output, a file loader, a development command | cosmic-text, tiny-skia |
| `gloria-js` | The engine. It does not depend on `gloria`. | none |

`precomputed-hash` has one trait. The `selectors` crate needs it for the names in selectors, and it is in the tree of `selectors` in any case.

`gloria` depends on `gloria-js`: the DOM tree is in the heap of the engine, and the page runs scripts in it.
`gloria` does not depend on the crates with data (`gloria-locale-data`, `gloria-tzif`): the host gives the data (section 9).

The modules of `gloria`:

| Module | Contents |
|---|---|
| `geom` | `Rect`, `Size`, `Point`, `Edges`, `Color` |
| `host` | The host interfaces: `TextHost`, `Network`, `Clock` |
| `dom` | The DOM tree API and its storage |
| `html` | The `TreeSink` that html5ever fills |
| `css` | `values` (lengths, colors, `calc()`), `properties` (declarations, shorthands), `grid` (the values of the grid properties), `sheet` (style sheets, at-rules, media queries), `select` (the `selectors` glue), `cascade`, `ua` (the user-agent style sheet) |
| `style` | `ComputedStyle` |
| `layout` | `tree` (box tree), `block`, `inline`, `linebreak`, `flex`, `grid`, `table`, `float`, `fragment` (the result and its dump); positioned boxes and replaced sizes are in `layout/mod.rs` |
| `paint` | The display list and the function that builds it from the fragment tree |
| `image` | Image decoding: PNG, JPEG, and BMP with the zune crates; GIF, WebP, and ICO with decoders of this repository |
| `animated` | The frames of animated GIF, WebP, and APNG images (section 6, "Animated images") |
| `srcset` | The selection of the image source of an `img`: `srcset`, `sizes`, `picture` |
| `deflate` | DEFLATE with the containers of zlib and gzip: a compressor and a decompressor for data that arrives in parts (section 6, "DEFLATE and the compression streams") |
| `page` | The embedding API: `Page` |
| `url` | A resolver for relative URLs and the decoder of `data:` URLs |
| `xml` | A parser and a serializer for XML documents (`DOMParser`, `responseXML`, `XMLSerializer`) |

## 2. The pipeline

1. **Parse.** html5ever calls the `TreeSink`. The sink makes nodes through the DOM tree API.
2. **Collect style sheets.** The page reads each `<style>` element and each `<link rel=stylesheet>` in tree order.
   A linked sheet and an `@import` come through the Network interface.
3. **Style.** The cascade gives each element a `ComputedStyle`. The style is in the style slot of the node.
4. **Box tree.** Each element with `display` other than `none` makes boxes. Anonymous boxes fill the gaps.
5. **Layout.** Layout reads the box tree and makes the fragment tree. A fragment has a position and a size.
6. **Display list.** A walk of the fragment tree in paint order makes the display list.
7. **Picture.** The host draws the display list.

Each step is a pure function of the step before it and of the host interfaces. The DOM tree records each change.
The next `pump` runs only the steps that the changes need (section 5, "The incremental update"):

- Step 3 runs for the elements that a change can reach, not for the full document.
- Steps 4 and 5 run only if a new style can change the layout, or if the tree, a text, or an attribute that
  the box tree reads changed. When they run, they run for the full document.
- Step 6 runs for the full document after each change that paint can show.

All layout numbers are `f32` CSS pixels. The device pixel ratio is applied only by the host when it draws.

### Input that nests deep

No document makes the page overflow the stack of the thread. The stack guard of the engine
(`gloria::guard`; js-engine-design.md, section 5a) is the limit, and the host states the stack with
`Page::set_stack_budget`. Each step has a rule:

- **Parse.** The tree sink limits the depth of the open elements to `html::MAX_DEPTH` (512). An element that
  would be deeper becomes a child of the element at the limit, as in the usual browsers. The limit also
  applies to `innerHTML`, `DOMParser`, and `document.write`. The content of nested `template` elements counts
  from the outermost template. html5ever and the XML parser keep their own stacks.
- **DOM operations.** Serialization (`innerHTML`, `outerHTML`, `XMLSerializer`), `cloneNode`, `importNode`,
  `textContent`, `remove`, `normalize`, the selector queries, the ranges, and the GC trace are loops or walks
  with a work list: they work at each depth. `innerText` needs the layout: it throws a `RangeError` at the limit.
  `structuredClone` and `postMessage` throw a `RangeError` for a value that nests too deep.
- **Style, box tree, layout, paint, hit test.** A script can build a tree of each depth. Each recursive function of
  these steps checks the guard. At the limit, the subtree is not rendered: `style_element` gives the
  descendants no style, `Builder::element` makes no box, `layout_box` makes an empty box, and the walks of
  the fragment tree do not go deeper. `Core::update_layout` runs the style and the layout in
  `guard::fixed_depth`: the limit is seven eighths of the room of the budget below the call. Thus `pump` and a
  native function of a script cut a deep tree at the same depth, and the styles and the boxes that the page keeps
  are the same as the result of an update from nothing (test: `the_depth_of_a_rendered_tree_does_not_depend_on_the_caller`
  in `crates/gloria/tests/stack.rs`). A script whose own recursion uses more than the other eighth gets a cut
  nearer to the root, and it stays until the next change of the element.
  `style_element` keeps its large values in a second function (`style_self`), so one level of the tree uses
  approximately 0.2 KB there. `Builder::element` does the same (`open_element`, `close_element`, `pseudo_box`),
  and the box that waits for its children is in the heap. The layout functions now give the depth that a
  stack permits (embedding.md, section 9): a flex or a grid container uses more stack for each level than a block.
- **Trees that stay.** `Fragment` and `LayoutBox` have a `Drop` with a work list: the page drops a deep tree
  when the stack can be at its limit.
- **CSS.** cssparser reads nested blocks without recursion, but the `selectors` crate parses and matches a
  nested selector recursively, and Gloria cannot put the guard into that crate. Thus the limit is a count:
  a declaration or a selector with more than `css::MAX_NESTING` (32) levels of brackets is not valid, and the
  page drops it (`css::nests_too_deep`). The same function refuses a text with more than 4 levels if the free
  stack is less than 4 KB for each level. The callbacks of the selector matcher (`El::parent_element` and the
  sibling functions) return `None` at the limit, so a selector with a long chain of combinators does not match
  there. A chain of `var()` that is too long for the stack is not valid at computed-value time. An `@import`
  chain has a limit of 8.
- `scripts/stack-probe.sh` runs each case of `crates/gloria/examples/stack_probe.rs` in its own process, on
  threads with 128, 256, 1024, and 8192 KB. `tests/stack.rs` has cases on a thread with 256 KB.

## 3. The DOM tree API

A node of the DOM tree is a host object in the heap of the engine (design.md, section 5: there is only one GC).
The node is the JavaScript object: there is no wrapper and no table from nodes to objects.

**The shape.** The engine owns the heap. Thus the DOM tree has no owner of its own:

- `dom::Dom` is a name for `gloria_js::Vm`. The VM has the heap and one value of host state (`dom::DomState`:
  the document, the version, the number of live nodes).
- The DOM tree API is the trait `dom::DomTree`. Only `Vm` implements it. All functions are provided functions of the
  trait. A caller imports the trait and writes `dom.parent(n)`.
- `Page` owns the `Engine`. `Page::dom()` gives `&Dom`. A native function of the bindings gets `&mut Vm` from the
  engine and calls the same functions. Style and layout get `&Dom` or `&mut Dom`, as before.
- `dom::install(&mut Vm)` puts the state and an empty document into a VM. `dom::new_dom()` makes a VM for a test.
- A new document of the page gets a new engine. Thus the nodes and the global object of the old document go away together.
- **One heap has more than one document.** The document of `install` is the document that the page shows
  (`DomTree::document()`, `DocumentData::shown`). A script makes more documents (`DOMParser`,
  `document.implementation`, `responseXML`), and each document has one more document for the content of its
  `template` elements. Each node knows its owner document (`owner_document`, `document_of`). The state has no
  list of the documents: a document that the page does not show lives as long as a script holds one of its nodes.
- A function that makes a node has a form that names the owner document (`create_element_in`). `insert_before`
  gives a child from another document the document of its new parent (`adopt`), so each tree has one owner.
- `is_connected` is true for a node in a document that the page shows. The steps of the page use it: a script
  runs, an image loads. `in_document` is the `isConnected` of the DOM Standard: the root is a document.
  The two functions read a flag of the node ("The tables of the tree"): they do not walk to the root.

Rejected: a view `Dom<'a>` that borrows the VM. A read-only user (`Page::dom(&self)`, the hit test) and a user that
changes the tree need two view types, and each native function must make a view first.
A limit of the trait: an inherent function of `Vm` with the same name as a function of the trait wins. The compiler
reports this as an error at the call, because the types of the arguments are different.

A node handle is `NodeId`: the index of the object in the heap (a `u32`, `Copy`). `NodeId::value()` gives the
JavaScript value. `NodeId::from_value(vm, v)` gives the handle if the value is a node.

Style, layout, selector matching, paint, and the bindings use only these functions:

```rust
pub trait DomTree {
    fn document(&self) -> NodeId;
    fn version(&self) -> u64;                               // grows with each change
    fn live_nodes(&self) -> usize;                          // the nodes that the GC did not collect
    fn kind(&self, n: NodeId) -> NodeKind;                  // Document, Doctype, Element, Text, Comment, Fragment, ProcessingInstruction
    fn parent(&self, n: NodeId) -> Option<NodeId>;
    fn first_child(&self, n: NodeId) -> Option<NodeId>;
    fn last_child(&self, n: NodeId) -> Option<NodeId>;
    fn prev_sibling(&self, n: NodeId) -> Option<NodeId>;
    fn next_sibling(&self, n: NodeId) -> Option<NodeId>;
    fn children(&self, n: NodeId) -> Children<'_>;          // an iterator
    fn descendants(&self, n: NodeId) -> Vec<NodeId>;        // tree order
    fn owner_document(&self, n: NodeId) -> Option<NodeId>;
    fn document_of(&self, n: NodeId) -> NodeId;             // the owner document, or `n` if it is a document
    fn doc_data(&self, doc: NodeId) -> &DocumentData;       // HTML or XML, the content type, shown or not, the focus
    fn is_connected(&self, n: NodeId) -> bool;              // in a document that the page shows
    fn in_document(&self, n: NodeId) -> bool;               // in a document
    fn element(&self, n: NodeId) -> Option<&ElementData>;   // name: QualName, id, classes, attrs
    fn local_name(&self, n: NodeId) -> Option<&LocalName>;
    fn attr(&self, n: NodeId, name: &str) -> Option<&str>;
    fn text(&self, n: NodeId) -> Option<&str>;
    fn text_content(&self, n: NodeId) -> String;
    fn state(&self, n: NodeId) -> ElementState;             // hover, active, focus, checked, disabled
    fn style(&self, n: NodeId) -> Option<&Rc<ComputedStyle>>;   // the style slot
    fn layout_rect(&self, n: NodeId) -> Option<Rect>;           // the layout slot: the border box in page coordinates
    fn scroll_offset(&self, n: NodeId) -> Point;

    // The state of form controls. Text editing and the `value` and `checked` properties of scripts use the same state.
    fn control_value(&self, n: NodeId) -> String;           // the value that was set, or the default value
    fn set_control_value(&mut self, n: NodeId, value: &str);
    fn control_dirty(&self, n: NodeId) -> bool;
    fn reset_control(&mut self, n: NodeId);
    fn checked(&self, n: NodeId) -> bool;
    fn set_checked(&mut self, n: NodeId, on: bool);         // a radio button takes the checkedness from its group
    fn selected(&self, n: NodeId) -> bool;                  // an `option`
    fn set_selected(&mut self, n: NodeId, on: bool);
    fn form_owner(&self, n: NodeId) -> Option<NodeId>;

    // Changes.
    fn create_element(&mut self, name: QualName, attrs: Vec<Attr>) -> NodeId;
    fn create_text(&mut self, text: &str) -> NodeId;
    fn create_comment(&mut self, text: &str) -> NodeId;
    fn create_fragment(&mut self) -> NodeId;
    fn create_document(&mut self, html: bool, content_type: &str) -> NodeId;   // a document that the page does not show
    fn create_element_in(&mut self, doc: NodeId, name: QualName, attrs: Vec<Attr>) -> NodeId;   // also for the other kinds
    fn clone_node(&mut self, n: NodeId, deep: bool) -> NodeId;
    fn clone_node_in(&mut self, n: NodeId, deep: bool, doc: NodeId) -> NodeId;  // `importNode`
    fn adopt(&mut self, n: NodeId, doc: NodeId);            // gives a subtree a new owner document
    fn append_child(&mut self, parent: NodeId, child: NodeId);
    fn insert_before(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>);
    fn remove(&mut self, n: NodeId);
    fn set_text(&mut self, n: NodeId, text: &str);
    fn set_attr(&mut self, n: NodeId, name: &str, value: &str);
    fn remove_attr(&mut self, n: NodeId, name: &str) -> bool;
    fn set_state(&mut self, n: NodeId, state: ElementState, on: bool);
    fn set_style(&mut self, n: NodeId, style: Option<Rc<ComputedStyle>>);
    fn set_layout_rect(&mut self, n: NodeId, rect: Option<Rect>);
}
```

These functions do no checks of the DOM Standard (a cycle, a wrong kind of child). The bindings do the checks
before they call a function.

### The node in the heap

- The host data of a node is `dom::Node`. Its fields are private. No code outside `dom` reads them.
- `Node::trace` reports the parent, the first child, the last child, the two siblings, the owner document, the content
  of a `template`, the callbacks of the event listeners, and the objects that the bindings keep for the node
  (`JsData::slots`: `classList`, `style`, `childNodes`). A document also reports the elements with the hover, the
  active state, and the focus, the current script, and the nodes that the paused HTML parser holds.
- Thus the GC keeps a full tree alive when a script holds one node of it. It collects a removed tree that no script
  holds, also when a listener of a node refers back to the node.
- The document is a root of the GC: `install` makes a handle for it. The handle lives as long as the VM.
- The style slot and the layout slot are fields of the node data. They hold no values of the engine, so `trace` skips them.
- `Node` has a `Drop` that decreases the number of live nodes. `DomTree::live_nodes` gives the number. The tests of
  the GC read it.
- An event target that is not a node (the window, an `AbortSignal`) has the host data `dom::Target`.

### Rules for a `NodeId` in Rust

- A `NodeId` is valid while the GC can reach the node. A node in the document is reachable.
- A collection can run only when the page calls the engine (a script, a listener, a job). Code that holds a `NodeId`
  in a Rust variable during such a call must know that the node is reachable: it is in the document, or a field
  that `trace` reports refers to it. A native function is the exception: the engine keeps all values that are
  older than the call (js-engine-design.md, section 2).
- The box tree and the fragment tree hold `NodeId` values. They are valid for the version of the tree that the layout
  read. The page makes them again before it uses them after a change.

### Shadow trees

A shadow root is a `Fragment` node with shadow data (`dom::ShadowData`: the host, the mode, `delegatesFocus`,
the slot assignment, `clonable`, `serializable`). The host element refers to its shadow root, and `Node::trace`
reports the two directions. A shadow root has no parent: `parent` and `descendants` stay in one tree, so the
code that follows the DOM Standard (`querySelector`, `getElementById`, `innerHTML`, `textContent`, `Range`,
`TreeWalker`, `MutationObserver`) does not cross a shadow root and needs no check.

Three groups of functions of `DomTree` give the other views:

| View | Functions | Users |
|---|---|---|
| The tree of a node | `parent`, `children`, `descendants`, `root_of`, `containing_shadow_root` | The functions of the DOM Standard, the scopes of the style sheets |
| The composed tree: each tree with the shadow trees of its hosts | `composed_parent`, `composed_root`, `composed_contains`, `composed_descendants`, `shadow_root`, `shadow_host` | `isConnected`, `getRootNode({composed})`, the search for style sheets, frames, and custom elements, the reactions, the path of an event |
| The flat tree: the children of a host are the children of its shadow root, and the children of a slot are its assigned nodes or its fallback content | `flat_children`, `flat_parent`, `flat_parent_element`, `flat_descendants`, `assigned_slot`, `assigned_nodes` | Style inheritance, the box tree, the hit test, the hover chain, the Tab order, `autofocus`, `innerText`, the scroll containers of an element |

`innerText` is the "rendered text collection steps" of the HTML Standard (`js/inner_text.rs`; tests:
`crates/gloria-ref/tests/chrome/inner-text.html`, 105 cases of Chrome). For a shadow host, it runs on the children of the host in the node tree, with the boxes that the flat tree
gives them. A child in a slot gives its text; a line break is between two children
whose slots are in different blocks. A child without a slot has no box and gives nothing. The text of the shadow
tree, with the fallback content of a slot, is never in the result: a script must not read a closed shadow tree
through its host. An element that the page does not show gives its text content.

- **Slot assignment.** The DOM tree assigns the slots when a change can alter them: a child of a host comes or
  goes, a `slot` attribute or the `name` of a slot changes, a slot comes into or goes out of a shadow tree, and
  `slot.assign()`. Each element and each text node keeps its slot, and each slot keeps its nodes. A change of an
  assignment is a `Change::Flat(host)`, and the slot goes into the list of slot signals of the document. The
  page gives the list to the prelude before the microtasks run, and the prelude dispatches `slotchange` in a
  microtask.
- **The hosts.** `attachShadow` accepts the element names of the DOM Standard and the valid custom element
  names (`dom::SHADOW_HOSTS`, `is_custom_name`). A definition with `disabledFeatures: ['shadow']` gives a
  `NotSupportedError`, also for a customized built-in element.
- **Closed trees.** `element.shadowRoot` is `null` for a closed tree, and `composedPath()` hides the nodes of a
  closed tree from a listener outside of it.
- **The box tree.** `Builder::children` reads `flat_children`. A `slot` element has `display: contents` in the
  user-agent sheet, so it makes no box and its assigned nodes inherit through it. A child of a host that has no
  slot is not in the flat tree: it has no style and no box, and `getComputedStyle` gives empty values for it.
- **Events.** The path of an event goes from a node to its assigned slot, then to the parent, and from a shadow
  root to its host. An event that is not composed stops at the root of the tree of its target. Each item of the
  path sees the target and the related target of its own tree (`events::Retarget`; each step of the path
  costs constant time). A host is at the target phase for the listeners of its tree. After the dispatch, `target`
  is the target that the outermost tree saw. The events that the page makes for the pointer, the keyboard, the
  focus, and `input` are composed. `document.activeElement` is the host, and `shadowRoot.activeElement` is the
  element in the tree. A host with `delegatesFocus` gives the focus to the first element of its flat tree that
  can have it. The host matches `:focus` while an element of its shadow tree has the focus.
- **Forms.** A `label` finds its control, and a control finds its labels, in the tree of the node. The `form`
  attribute of a control in a shadow tree names no form. A control in a shadow tree is not in `form.elements`
  of a form outside of the tree, and it is not submitted with that form.
- **The fragment of a URL** (`#id`, `:target`) finds only an element of the document tree.
- **Limits.** The Tab order is the order of the flat tree: a `tabindex` larger than zero is not local to its
  shadow tree. `ElementInternals.shadowRoot` gives the shadow root also when a script attached it before the
  element had its definition. An `id` reference from SVG (`use`, `url(#id)`) searches the document tree only.

### The cost

The read of a node is an index into the object area, a test of the object kind, and a checked downcast of the
host data (one virtual call). Measured on 2026-12-11 with `cargo run --release -p gloria-ref --example layout_time`
(style, layout, and the display list of one full page, mean of 200 rounds, Apple M-series):

| Page | `Vec<Node>` | Nodes in the heap |
|---|---|---|
| `article.html` | 462 us | 521 us |
| `chinese.html` | 351 us | 394 us |
| `login.html` | 396 us | 437 us |

### The tables of the tree

A script reads the tree in a loop while it changes the tree. An operation that walks the document for each
call makes such a loop quadratic. The tree keeps these tables, so that an operation has the cost that it has in
a usual browser (the times are in `docs/performance.md`, "The DOM tree in a loop of a script"; the tests are
`crates/gloria/tests/dom_time.rs`):

- **The flags of a node.** `in_doc` is true if the root of the node is a document. `connected` is true if the
  shadow-including root is a document. `insert_before`, `remove`, and `attach_shadow` keep them
  (`dom::set_tree_flags`). All nodes of one tree have the same flags, so a change of the parent walks the tree
  below the node only when the tree goes into a document or out of a document. `is_connected` and `in_document`
  read the flag. A new place that changes the parent of a node must call `set_tree_flags`.
- **The ids of a document.** `DocumentData::ids` has the elements of the tree of the document by their id.
  `set_tree_flags` and the functions that change an attribute keep it. `element_by_id` reads the table. If
  more than one element has the id, a walk finds the first one in tree order. The nodes of the table are not
  roots: each one is in the tree of the document. `getElementById` of a fragment walks the fragment.
- **The `name` and `form` attributes of a document.** `DocumentData::names` and `DocumentData::form_refs` have
  the elements of the tree of the document by the value of the attribute (`dom::Table`). The same functions
  keep them, with the same rules as for the ids. Each table has a set for each value, so a removal does not
  search a list (many controls have one name). A read of `form.x` gets the elements with the name or the id
  `x` from the tables, and it selects the first listed element in tree order whose form owner is the form: a
  read of `form.appendChild` does not walk the document. `form.elements` walks only the form if no element of
  the document has a `form` attribute with the id of the form (`forms::owned_by_form`); else it walks the
  document. A form that is not in the tree of a document walks its tree.
- **The names of a document.** A read of `document.x` asks first for an element with the name `x`. The
  bindings keep the list of the names for one `names_version`. The version grows only when a `form`, `img`,
  `embed`, `iframe`, or `object` element with a name comes into a tree, goes out of a tree, or gets another
  name (`dom::names_after_move`). An insertion of a tree looks for such an element only after the first one
  exists in the heap.
- **The names of a window.** A read of `window.x`, or of a global variable that does not exist, asks the tables of
  the ids and of the names. Most names are in no table, so the read does not walk the document (section 12, "The
  names of a window").
- **The nodes of a live collection.** A collection keeps the nodes that its last reads found
  (`collections::Cache`): the first nodes in tree order, or all of them. A read of `list[i]` continues the
  walk from the last node that the cache has, and `list.length` walks to the end. The cache is for one
  `structure_version` (insertions and removals) or, for a collection that reads an attribute
  (`getElementsByClassName`, `getElementsByName`, `links`, `form.elements`), for one `version`. The GC does
  not trace the cache: at the same version, each node is in the tree of the root of the collection. A new
  kind of collection that reads an attribute must use `version` in `collections::cache_version`.
  A read of `list.length` after each change of the tree walks the collection again, as in a usual browser.
  The cache has the places of the nodes too (`collections::place_of`): `option.index`, `row.rowIndex`,
  `row.sectionRowIndex`, and `cell.cellIndex` read them.
- **The selected option.** Each `option` keeps its selectedness, and a `select` without `multiple` keeps its
  selected option (`dom/options.rs`). The changes of the list and of the attributes `selected`, `disabled`,
  `multiple`, and `size` keep the two, so `option.selected` and `select.value` need no walk. "No option" is a state:
  after `selectedIndex = -1`, a drop-down list shows no option until its list changes, as in Chrome. An option
  of a `select` in a `select` belongs only to the inner one. New code that selects an option calls
  `options::set_option`, `select_only`, or `settle`, and it never writes `ElementData::selected`.
- **The walks to the root.** `appendChild` reads the ancestors of the parent only when the new child has
  children (the check that the child does not contain the parent). That walk, and the walks of `contains`,
  `compareDocumentPosition`, `getRootNode`, and `closest`, count as steps of the task
  (`node::count_ancestors`, 3 steps for one ancestor): the step budget ends a script that makes them long.
  A new native function that walks from a node to its root must count the walk.

`Page::check_incremental` compares the flags, the tables of the ids, of the names, and of the `form`
attributes, and the selected options with a walk of the tree (`dom::check_tree_tables`).

## 4. HTML parsing

- `html::parse_document(text, &mut Dom)` runs html5ever with a `TreeSink` that calls the DOM tree API.
- The sink limits the depth of the open elements to 512 (`html::MAX_DEPTH`; section 2, "Input that nests deep").
- html5ever decodes character references and reports the quirks mode. `Dom::quirks_mode()` returns it.
- The content of a `<template>` is a separate `Fragment` node. Style and layout do not read it. Its owner is not the
  document of the element: each document has one more document that owns the content of its templates
  (`DomTree::template_owner`), as the HTML Standard says. The page does not show that document.
- **Declarative shadow roots.** A `template` element with `shadowrootmode="open"` or `"closed"` becomes a shadow
  root of its parent (the hooks `allow_declarative_shadow_roots` and `attach_declarative_shadow` of html5ever).
  The parser puts the content into the shadow root, and the `template` element is not in the tree.
  `shadowrootdelegatesfocus`, `shadowrootclonable`, and `shadowrootserializable` set the flags. If the parent
  cannot be a host or has a shadow root already, the element stays a normal `template`. The parser of a
  document, `document.write`, `setHTMLUnsafe`, and `Document.parseHTMLUnsafe` do this. `innerHTML`,
  `insertAdjacentHTML`, and `DOMParser` do not: there the element stays a `template`. A later `attachShadow` with
  the same mode on a host with a declarative shadow root empties the root and returns it.
  `getHTML({serializableShadowRoots, shadowRoots})` writes the shadow roots as `template` elements; `innerHTML`
  and `outerHTML` never write them.
- The parser stops at a `<script>` element (`DocumentParser::step`). The page runs the script and continues the parse (section 9, "Scripts").
- **`document.write` is re-entrant.** The parser is in `page::Core`, so the native function reaches it while the
  script runs. Each script of the parser has a queue for the text that it writes (`enter_script`, `leave_script`).
  A call puts its text into the queue of the innermost script, and the parser reads the queue before the call
  returns (`step_written`). Thus the script sees the new nodes. An inline script in the text runs in the call,
  with a queue of its own in front. A script with `src` in the text stops the parser (`block_on`): the text that
  is not read goes to the front of the input when the script that wrote it ends, and the page loads and runs
  the script before the parser reads more.
- **`document.open` and a parser that a script controls** (`js/open.rs`; tests: `tests/document_open.rs`,
  `tests/document_open_review.rs`, `document-open.html` and `parser-records.html` of `crates/gloria-ref/tests/chrome`).
  - `document.write` without a parser of the page opens the document, as the standard says. `open()` removes the nodes, the
    listeners of the window, of the document, and of the old nodes, and the parse that waits. The window, its variables, and
    its timers stay. It cancels the navigation of the document, but not its requests.
  - `DocumentParser::opened` makes the new parser. It has no end of its input: `step` gives `ParseStep::Input`, and
    `Page::advance` waits. `close()` ends it. If nothing loads, `close()` dispatches `readystatechange`, `DOMContentLoaded`,
    `load`, and the `load` of the `iframe` element in the call (`open::complete`); else the page does it when the resources
    are there.
  - A script with a file in the text blocks the parser until it ran. A script with `defer`, `async`, or `type=module`
    does not block it.
  - A script with a file that did not block the parser, and a module, cannot replace the document with `write`
    (`FrameCore::ignore_writes`). A listener of `beforeunload`, `pagehide`, or `unload` cannot open the document
    (`ignore_opens`). `open()` does nothing while a script of a parser runs.
  - A script of another document of the same origin can open the document of a frame. The document gets the URL and the
    base URL of the caller, and a reload loads its old URL (`FrameCore::reload_url`). The function runs in the realm of the
    document that it changes. A caller of another origin gets a `SecurityError`, and a document that went away does not change.
  - The text that the parser cannot read yet counts in the budget of the messages. Above the limit `write` does nothing.
  - A document without a window (`createHTMLDocument`) has its parser in `DocumentData::opened`. Its scripts do not run.
  - Each event in these functions can open the document again. The code compares `FrameCore::opens` after each event.
  - The differences from Chrome: the document around a frame gets its own `load` after the task, not in the call of `close()`;
    the URL of the document of the top frame does not change; an image that loads delays `close()`; a script with a `data:` URL
    in the text runs after the task; html5ever reads a character reference with a semicolon only with the next character.
- **The records of the parser.** The sink notes each change of the tree while a script has a `MutationObserver`
  (`ParserChange`), and `node::parser_records` makes the records after the step. Text that the tokenizer gives in
  parts is one record.
- html5ever gives the sink only a shared reference to itself, so the sink must own the VM that it changes, but
  a native function has only `&mut Vm`. A step of the parser swaps the VM of the page with a second VM that the
  parser owns (`std::mem::swap`), and swaps them back after the step. The page makes the second VM one time.
- `html::parse_into` parses text into a document that the page does not show (`DOMParser`). Its scripts are
  marked as started: they do not run when a script moves them into the document of the page.
- The scripts of a fragment (`innerHTML` and the functions like it) are marked as started too, also in the contents
  of `template` elements (`js::node::stop_scripts`). A copy of a script has the mark of the script
  (`DomTree::clone_one`). Thus a copy does not run a script that its source must not run.
- XML: `xml::parse_into` is a parser that does not validate. It reads elements, attributes, text, CDATA sections
  (as text nodes), comments, processing instructions, the five predefined entities, numeric character
  references, and namespaces by prefix. It skips the internal subset of a document type declaration. It keeps
  its own stack, so the depth of the input has no limit. `xml::parse_fragment` is the same parser for the
  content of an element (the XML fragment parsing algorithm, section 12). Text that is not well-formed gives a document with one
  `parsererror` element (the namespace that Firefox uses) and the line and the column of the error.
  `xml::serialize` writes a node as XML and adds the namespace declarations that the text needs.
- The page finds the `<title>` element, the `<style>` elements, the `<link rel=stylesheet>` elements, and `<base href>` after the parse.
- The input is a `&str`. The page decodes the bytes of a document before the parse (`navigate::decode_bytes`, section 9):
  UTF-8, UTF-16, and the legacy encodings with `encoding_rs`.

## 5. The style system

### Parsing

- A media query reads the width, the height, the aspect ratio, the resolution, the orientation,
  `prefers-reduced-motion`, `prefers-color-scheme`, `prefers-contrast`, and `hover`, `any-hover`, `pointer`, and
  `any-pointer` (they follow `Page::set_touch_points`); other features have a fixed answer. A
  length and a number can be a math function ("The math functions"). The range form has one limit or two. Conditions with `and`, `or`, `not`, and
  nested parentheses are read (Media Queries 4, section 3). The answer of a feature that the engine does not know is
  unknown (`Feature::Unknown`): `not (foo)` is false too, and `(foo) or (width)` is true. A query that is not valid is
  `not all`. `MediaQueryList.media` and `MediaList` give the text of the query in one form.
- A `MediaQueryList` gives `change` (`MediaQueryListEvent`) when its answer is not the answer of the last frame
  (CSSOM View, section 4.2; `Page::media_events`, `hooks.mediaUpdate` in `js/dom.js`). The step runs only after a
  change of the device: the size or the pixel ratio of the viewport, `Page::set_reduced_motion`,
  `Page::set_color_scheme`, `Page::set_contrast`, or `Page::set_touch_points`. It is after the scroll events and before the animation frame callbacks, in the order in
  which the script made the lists. A list with a listener stays alive, as in Chrome; a list without one goes away.
  The tests are `crates/gloria/tests/media_query_list.rs`.
- cssparser makes the tokens. `css::sheet` parses rules: style rules, `@media`, `@import`, `@font-face`
  (section 6, "Web fonts"), `@supports` (the condition is evaluated with the property parser), `@keyframes` and
  `@-webkit-keyframes`, `@layer` (the section "Cascade layers"), `@scope` (the section "Scoped rules"), `@property` (the section
  "Registered custom properties"), `@container` (the section "Container queries"), `@starting-style` (the section
  "Transitions and animations"), `@counter-style` (the section "Counter styles"), `@font-feature-values`, `@function`
  (the section "Functions in values"), and `@position-try` (section 6, "Anchor positioning"). Other at-rules are skipped.
- The `selectors` crate parses and matches selectors. `css::select` implements `selectors::Element` for `(&Dom, NodeId)`.
- A declaration that does not parse is dropped. This is the rule of CSS for unknown properties and values.
- A shorthand is expanded to longhands at parse time.
- A declaration that contains `var()` is kept as text with its references (`css::vars::VarText`). It is substituted and
  parsed at cascade time. A reference with bad syntax (`var(a)`) drops the declaration. The section "The limits of
  `var()`" has the rules.
- A presentational attribute is read with the microsyntaxes of HTML (`crate::microsyntax`; HTML Standard, sections
  2.3.4 and 15): the rules for parsing integers, non-negative integers, dimension values, and legacy font sizes.
  Each other place of the browser that reads a number from an HTML attribute (`tabindex`, `colspan`, `maxlength`,
  `size`, `start`, the size of a canvas, `srcset`) uses the same module. The tests are `crates/gloria/tests/microsyntax.rs`.
- The reflected IDL attributes with a number type (HTML Standard, section 2.6.1) parse with the same module: the
  table `TABLE` of `js/reflect.rs` has a row for each reflected attribute, and `Kind` has the kinds of the standard: `Long`,
  `NonNegative` (a `long` limited to only non-negative numbers), `Unsigned`, `Positive` (limited to only positive numbers,
  with or without fallback), and `Clamped`. A getter gives the default for a value outside of the range of its kind,
  and a setter throws an `IndexSizeError` where the standard says so. `tabIndex` has the default of section 6.6.3.
  The tests are `crates/gloria/tests/dom_reflect_numbers.rs`.

### The cascade

The order, from low to high:

1. user-agent declarations
2. author declarations (in order of the cascade layer, then of specificity, then of the scoping proximity, then of
   source order)
3. the `style` attribute
4. the animations of CSS, then the animations of scripts
5. author `!important` declarations, then the `style` attribute `!important`
6. user-agent `!important` declarations
7. transitions

The cascade gives the animator the properties that have an `!important` declaration (`cascade::important`,
`animate::Important`), and an animation does not change them. An element without animations or transitions does no
work for it. As in Chrome, such a property shows its base value if an animation names it, also while a transition of it
runs, and a transition does not start for a property that an animation changes at that time.

Presentational attributes (`width`, `height`, `bgcolor`, `align`, `border`, `cellpadding`, `cellspacing`, `color`, `hidden`,
`frameborder` of an `iframe`) are author declarations with specificity 0.
There is no user style sheet.

### The shorthand `all`

`all` is one declaration (`Decl::All`), not one for each longhand. It accepts only the CSS-wide keywords, and it does not
change `direction`, `unicode-bidi`, and the custom properties (`properties::all_sets`). A style starts with the
values of `unset`. Thus `cascade::apply_all` drops the declarations below the last `all` of an element; `unset` needs no more
work, `initial` and `inherit` copy the values of the other half of the properties, and `revert` and `revert-layer`
filter the declarations with `rollback_bound`. A page without `all` does one test for each declaration.

A declaration block keeps `all` as one item. `cssText` gives `all: unset; color: red;`, where Chrome writes each
longhand. `all` in a keyframe has no effect, as in Chrome. The tests are `crates/gloria/tests/css_all.rs` and
`all.html` and `important-effects.html` of `crates/gloria-ref/tests/chrome`.

### Cascade layers

`@layer` is done (CSS Cascade 5, section 6.4; tests: `crates/gloria/tests/css_layers.rs`,
`tests/pages/cascade-layers.html`).

- **The parser.** `css::sheet` reads the block form (`@layer a { }`), the anonymous block (`@layer { }`), the
  statement (`@layer a, b.c;`), nested blocks, and `@import url(x) layer(name)` and `layer` without a name. A
  sheet has the name of each of its layers (`Stylesheet::layer_names`) and its layer declarations in the order
  of the text (`layer_decls`). A style rule and an `@keyframes` rule have the index of their layer. A segment of an
  anonymous layer is unique: it starts with U+0000, which no identifier has. A CSS-wide keyword in a name makes
  the rule not valid.
- **Imports.** The page gives an imported sheet the layer of its `@import` rule (`Stylesheet::import_layers`,
  `enter_layers`). The names of the sheet are below that layer (`layer_prefix`), and its rules without a layer
  are in it. The imported sheets share the prefix, so a long name does not grow with the number of imports. The
  sheet also gets the place of the `@import` rule in the text of the importing sheets (`import_path`).
- **The order.** `RuleSet::new` sorts the layer declarations of all sheets by their place in the text: an imported
  sheet comes before the importing sheet in the list of the sheets, but its declarations come after the
  declarations of the importing sheet before the `@import` rule. It makes a tree of the layers of each origin
  (`LayerTree`) from the declarations whose `@media` rules match, and it gives each layer a number: the sub-layers
  of a layer come before the layer, in the order of their first declaration, and the rules without a layer come
  last. Each rule set has its own
  tree, so the document and each shadow tree have their own layer order. The adopted sheets come after the sheets
  of the elements of their tree, so their new layers come last.
- **The key.** The number of the layer is in the cascade key after the level, the tree rank, and the flag of the
  `style` attribute, and before the specificity. An `!important` declaration has the bitwise complement of the
  number: there an earlier layer wins, and a layer wins over the rules without a layer. The cascade compares
  numbers only. The declarations of the `style` attribute have no layer.
- **`@keyframes`.** A rule of a later layer wins over a rule of an earlier layer with the same name, and a rule
  without a layer wins over both. `@font-face` rules do not use the layer order.
- **`revert` and `revert-layer`** (sections 7.3.4 and 7.3.5). The cascade keeps the key of each declaration. If the
  last value of a longhand or of a custom property is one of these keywords, `roll_back` takes the last value
  before it whose key is below the bound of `rollback_bound`: `revert` removes the origin of the declaration (in
  the author origin also the presentational hints), and `revert-layer` removes the layer of the declaration. If
  no value remains, the property takes the value of `unset`. In a keyframe, `revert` and `revert-layer` act as
  `unset`.
- **Changes.** A change of a sheet makes a new rule set, so the layer order is calculated again with the rules.
- **The CSSOM.** `js/globals.js` makes a `CSSLayerBlockRule` (`name`, `cssRules`), a `CSSLayerStatementRule`
  (`nameList`), and a `CSSImportRule` (`layerName`) from the text of a rule. The rules in a block are made at the
  first read of `cssRules`.
- **Limits.** Two `style` elements with the same text in one shadow tree have one sheet: their anonymous layers are
  one layer. `CSS.supports('at-rule(@layer)')` is false: `at-rule()` is not implemented.

### Scoped rules

`@scope` is done (CSS Cascade 6, section 2.5; tests: `crates/gloria/tests/css_scope.rs`, with the values of Chrome).

- **The parser.** `sheet::Scope` has the selectors of the start, the selectors of the limits (`to (...)`), and the
  `@scope` rule around it. Each style rule has its innermost scope. `select::parse_scoped_selectors` parses the
  selectors in an `@scope` rule, the limits, and the start in another `@scope` rule: `:scope` and `&` are the scoping
  root, and a selector can start with a combinator. A selector without `:scope` and without `&` gets the part
  `:where(:scope) ` at its front, so it does not match the root itself. A prelude with a selector that is not valid
  or that has a pseudo-element makes the rule not valid. The declarations directly in the block are a rule for the
  root without specificity.
- **The scoping roots.** An element has a list of roots for each scope: itself and its ancestors that match the start,
  without the roots below which it or an ancestor of it is a limit. `cascade::ScopeRoots` makes the list of an
  element from the list of its parent, and it keeps the lists for the pass. Thus the work for an element is the
  number of its roots, also for `@scope` rules in `@scope` rules. An element shares the list of its parent, and a new
  root is one item before it. `ScopeRoots` has a limit for its items. Above it, the pass makes the lists again, and the bytes of the
  old lists stay in the meter of the pass. An element has at most 64 roots for one rule
  (`MAX_SCOPE_ROOTS`): the nearest ones. The cascade examines the roots only for a rule whose index key fits the
  element, so a page without `@scope` does nothing.
- **The proximity.** The rule applies with the nearest root with which its selector matches. The number of steps to this
  root is in the cascade key between the specificity and the order: the nearest root wins, and each scoped rule wins
  over a rule without a scope with the same specificity.
- **A scope without a start.** The root is the parent element of the `style` or `link` element, the host for an element
  at the top of a shadow tree, and the root element or the host for an adopted sheet. The list of the sheets of a rule
  set has this node (`cascade::Sheets`), so a move of the element makes a new rule set.
- **Shadow trees.** The host can be a root, with `:host` in the start or without a start. For `::slotted()` the
  element of the scope is the slot, and for `::part()` it is the host.
- **Changes.** `Features::add_scope` records the names of the start and of the limits with the reach of a subtree.
- **The CSSOM.** `CSSScopeRule` has `start`, `end`, and the members of `CSSGroupingRule`. The declarations directly in
  the block are a `CSSNestedDeclarations` object in `cssRules`.
- **In a style rule.** The start of an `@scope` rule in a style rule has nested selectors. `&` in its block is the scoping
  root, not the style rule.

### Nested rules

CSS Nesting 1 is done (`css/nest.rs`, `css/sheet.rs`; tests: `crates/gloria/tests/css_nesting.rs`, with the values of
Chrome).

- **The parser.** The block of a style rule is read as the block of a group rule (`RuleParser::nested`). A style rule in
  it, also in a nested `@media`, `@supports`, `@container`, `@layer`, `@scope`, or `@starting-style` rule, is a rule of the
  sheet with its own selectors, in the order of the text. The other at-rules are not valid there. The declarations between
  two nested rules, and the ones directly in a nested group rule, are a rule with the selectors of the style rule itself,
  also with its pseudo-element and with the specificity of each of its selectors.
- **`&`.** A nested selector can start with a combinator, and a selector without `&` starts with `&`. `Nest::resolve` puts
  `:is(the list of the parent rule)` into the place of each `&`. Outside of a style rule `&` is `:scope` without a
  specificity. `&` does not match a pseudo-element: the selectors of the parent with a pseudo-element, `::slotted()`, or
  `::part()` are not in the list, and they do not count for the specificity.
- **The specificity.** `nest::weight` calculates it with the largest one of the parent list, and the rule keeps it
  (`StyleRule::weights`). The specificity in the selector of the crate `selectors` is wrong for a list with `&` in it.
- **The cost.** The selectors do not multiply: each `&` shares the list of the parent. The matching must not multiply too:
  with `& & {` at each level, one element would read the outer list 2^n times. A list goes into the selector only if it has
  no combinator, at most 256 simple selectors with all its lists, and at most 8 lists in lists. Otherwise `&` is the pseudo-class `PseudoClass::Nested`, and the matcher keeps its answer for (the list, the
  element, the element of `:scope`, the host) in `NestedAnswers` for the pass. Then the work for one nested rule is at most
  the work for a rule `a b`: the number of the elements, times the ancestors of one.
- **The index.** A selector with `&` as its subject is in the lists of the parent selectors (`index_keys`, at most 64
  alternatives). A nested rule whose parent is `:host` is also a rule for the host (`lists_host`).
- **Changes.** `Features::scan` reads the parent lists in a selector as the lists of `:is()`. It reads a list of
  `PseudoClass::Nested` one time for each reach.
- **Limits.** A style rule has at most 64 style rules around it (`MAX_STYLE_NESTING`); a deeper rule is dropped. `&` of a
  rule that has more than 8 levels does not match the host of a shadow tree.

In `querySelector`, `querySelectorAll`, `matches`, and `closest`, `:scope` is the element of the call
(`Matcher::set_scope`). The work of the matcher counts as steps of the task (`node::select`, `select::with_steps`): one
step for 16 bytes of the selectors for each element, and one step for each move from one element to another. When no
step is left, the matcher finds no more elements and the task ends. The cascade does not count steps.

The rules of all sheets whose media query matches are in one `RuleSet`. The page keeps the rule set until a style
sheet changes or a media query has a new answer (`RuleSet::set_device`). Each selector is in a list of the rule set: the list of the
id, of the first class, of the element name, or of the first attribute of its rightmost compound selector. A
compound selector without one of these, and with an `:is()` or a `:where()`, is in the list of each alternative,
if each alternative has one of these. All other selectors are in the list of the other selectors. An element
tests only the lists of its id, of its classes, of its name, and of its attributes, and the other selectors. Its
pseudo-elements use the same candidates. The documents of a thread share one parsed user agent sheet (`ua::sheet`).
The matcher has a Bloom filter with the names, the ids, and the classes of the ancestors of the element, and it
rejects a selector that needs an ancestor that is not in the filter (not in quirks mode). There is no style
sharing: two elements with the same rules and the same parent style each compute their style.

For each element the cascade:

1. collects the matching rules of the rule set, in cascade order;
2. sorts the declarations;
3. computes the custom properties (`css::custom`: inherited from the parent, then the declared ones, with `var()` substitution and cycle detection; the section "Registered custom properties" has the rules for a registered one);
4. starts from the inherited properties of the parent and the initial values of the others;
5. applies each declaration in order. `inherit`, `initial`, and `unset` are resolved here, and `revert` and
   `revert-layer` roll back first (the section "Cascade layers"). `font-size` is applied first, because `em`
   lengths of other properties need it.

**The groups of a style.** Each element, each text box, and each anonymous box makes a `ComputedStyle`, so its size
is a cost of each page. The properties that most elements do not set are in three groups: `InheritedStyle`
(`style.inherited`), `RareStyle` (`style.rare`), and `RarerStyle` (`style.rare.rarer`, for the properties that almost
no element sets). A group is a `Shared` value: the styles share it until one of them changes a property, and that
style gets a copy then. A child shares the inherited group of its parent. The properties of the last two groups
read and write as fields of the style. A new property that most elements do not set goes into a group: into the
structure and into its part of `same_layout`; a list, a string, or a shared value in it is a `List`, a `Text`, or a `Kept`
(section 9, "The layout limit"). Code that
writes a property of a group in a loop compares the values first, because each write makes the copy
(`Prop::apply` does this). The test `a_style_is_small` has the limits of the sizes.

### The style sheets of shadow trees

Each tree has its own rule set. `Core::collect` reads the `style` and `link` elements of the composed tree, and
each sheet knows the shadow root that contains it (`DocSheet::scope`). `cascade::Scopes` has one `RuleSet` for each
shadow root with a sheet; shadow roots with the same sheets share one rule set, so 100 copies of a component
parse and index their rules one time.

- A rule of a tree matches only the elements of that tree. A combinator does not cross a shadow root.
- The matcher is the `selectors` crate; there is no second matcher. The crate parses `:host`, `:host()`,
  `::slotted()`, and `::part()`, and `El` answers its hooks (`containing_shadow_host`, `assigned_slot`,
  `is_part`, `imported_part`, `exported_part`).
- A rule set puts each selector into one of four lists by its rightmost compound: the elements of the tree, the
  host (`:host`), the slotted nodes (`::slotted()`), or the parts (`::part()`). An element reads the lists that
  can apply to it: the list of its own tree, the host list of its shadow tree, the slotted lists of the trees of
  its slots (a slot can be in a slot of an inner tree), and the part lists of the trees around its host
  (`part`, and `exportparts` for the trees further out).
- **The order.** The cascade key is the level, the tree rank, the `style` attribute, the cascade layer, the
  specificity, and the source order. For normal declarations a rule of an outer tree wins against a rule of an inner tree; for
  `!important` declarations the inner tree wins (CSS Scoping). Thus a rule of the document for a host wins
  against `:host`, and a rule of the document for a slotted element wins against `::slotted()`. The cascade
  follows at most 64 levels of slots or parts (`MAX_SCOPES`).
- **The host is featureless.** In the sheet of its shadow tree, only `:host`, `:host()`, and pseudo-elements
  match the host: `div:host` and `:host:hover` do not match (write `:host(:hover)`). This is the rule of the
  standard and of the crate.
- **`:host-context(S)`.** The crate has no such selector. The parser rewrites it to
  `:host(:host-context(S))`, and the pseudo-class `:host-context` of Gloria matches when the host or an ancestor
  of the host in the flat tree matches `S`. `S` is one compound selector.
- Inherited properties and custom properties go along the flat tree: a slotted node inherits from its slot,
  and the first elements of a shadow tree inherit from the host.
- **`adoptedStyleSheets`.** A document and a shadow root have a list of the sheets that a script made
  (`new CSSStyleSheet()`, `replaceSync`, `replace`, `insertRule`, `deleteRule`). The list is an array behind a
  `Proxy` that tells the page each change. The page gets the media query and the text of each sheet
  (`DomTree::set_adopted_sheets`, `Change::Sheets`), and `Core::collect` puts them after the sheets of the
  elements of the tree. The shadow roots with the same text share one parsed sheet. `@import` in such a sheet
  is ignored. Libraries that test for the feature (Lit) use it in the place of one `style` element in each
  shadow tree.
- An `animation-name` finds its `@keyframes` first in the sheets of the tree of the element, then in the
  document. `@font-face` has no scope: a rule of a shadow tree is a rule of the document (section 6, "Web fonts").
- **The incremental update.** `Features` records the names that `:host()`, `:host-context()`, `::slotted()`, and
  `::part()` selectors read. A change of an attribute or of a state of a host restyles the host; if a
  `:host()` rule reads the name, the shadow tree is in the reach. A `Change::Flat(host)` restyles the subtree of
  the host in the flat tree. A change of the children of a shadow root restyles the subtree of the host. A
  change of the sheets of a shadow tree makes the hosts with those sheets restyle roots.
  `tests/incremental.rs` (`shadow_trees`) makes random changes of slots, parts, hosts, and sheets and calls
  `Page::check_incremental`.

### The sheet objects

A script reads and changes the rules of a sheet with a `CSSStyleSheet` (`js/globals.js`; tests:
`crates/gloria/tests/link_sheets.rs`). `sheet` of a `style` element and of a `link` element gives the object, and
`styleSheets` of a document and of a shadow root has the sheets of both in the order of the tree. The value of
`styleSheets` is a `StyleSheetList`.

- A `style` element has a number (`dom::sheet_number`). Each change of its children or of its text, and each insertion
  into a document, makes a new number. Thus the element gets a new sheet, and the changes of a script in the old sheet go
  away, also if the new text is the old text.
- `cssRules` is a `CSSRuleList`: a live view of the array that the bindings keep (`Kind::Rules`). No script gets the
  array. `replaceSync` keeps the list.
- `media` of a sheet is a `MediaList`. A change goes to the page and not to the `media` attribute, and a new value of the
  attribute takes its place. A sheet of a file that the document must not read keeps the queries of the attribute.
- `styleSheet` of a `CSSImportRule` is the sheet of its file, or `null` before the file is there. Its `ownerRule` is the
  rule, and its `media` is the list of the rule. Rust finds the slot with the path of the `@import` rules from the
  sheet of the element on (`Core::import_sheet`). The element keeps the changed rules of each imported sheet
  (`dom::SheetEdit`), and `Core::edit_imports` gives them to the slot again after each new parse of the sheet
  around it. A change of a sheet with an `@import` rule loads the file again (from the HTTP cache, if there is one).

- A `link` element has a sheet when its file is complete. It is `null` before that, after a load that failed, for
  an element that is not in a document, and with the `disabled` attribute. An alternative sheet
  (`rel="alternate stylesheet"`) loads and has its object, as in Chrome, but it does not block the scripts and the
  rendering.
- **The style sheet sets** (CSSOM, section 6.2; HTML Standard, section 4.6.7; `Core::apply_sheet_sets`; tests:
  `crates/gloria/tests/link_sheets.rs`). A sheet of the document tree without a title applies. A sheet with a title
  applies only if the title is the preferred name: the value of the last `<meta http-equiv=default-style>`, or else
  the title of the first sheet with a title that is not an alternative sheet. The name stays when that sheet goes
  away. An alternative sheet applies only if it has a title and a script removed the `disabled` attribute of its
  element (the "explicitly enabled" flag, `ElementData::explicitly_enabled`); such a removal enables a sheet with
  another title too. A sheet keeps the title and the `alternate` keyword of the time when it came: a later change of
  the `title` attribute changes nothing, as in Chrome. A sheet that does not apply stays in `styleSheets`, and its
  `disabled` is false, as in Chrome. The sheets of the shadow trees have no sets. The HTTP header `Default-Style`
  is not read.
- Rust keeps the text of the file of each `link` element (`SheetSlot::file`). The object parses it at the first read
  of the rules. `#source` of the object is the number of the load: a new load gives a new object, and an old object
  changes nothing in the document.
- Rust has the text of each rule of a changed sheet in a list (`js/sheets.rs`, `RuleTexts`). The sheet object, the
  element (`dom::set_sheet_edit`), and the documents and shadow roots that adopt the sheet share one list. A call of
  `insertRule` or `deleteRule` gives Rust one text, so its work does not grow with the number of rules; before, each
  call made the text of the sheet again, and 10000 calls were above the step budget of a task.
- The page joins the list one time in the next update and parses the text into a slot of its own
  (`Core::edited_slot`) with the URL of the file as the base URL. The slot of the file stays, so the page does not
  load the file again.
- **The slots.** Each sheet and each `@import` file has a slot (`Core::slots`). A change of a text, of a media query, or
  of the rules makes a new sheet in a new slot. After each change `Core::free_unused_slots` marks the slots that the
  sheets of the document, their imports, and the open loads use, and the others are free for the next sheets. Thus
  a script that changes a sheet in a loop does not make the page grow. A slot gets more than one file in its life, so
  the number of a load (`SheetFile::id`) is not the number of its slot. The tests are the unit tests of
  `page.rs` and `crates/gloria/tests/sheet_rules.rs`. An update after a change parses the full text of the sheet:
  a script that reads the layout after each `insertRule` pays for all rules each time.
- **The document reads only a file that it may read.** The file is readable if each URL of its request has the origin
  of the document, or if the element has `crossorigin` and the CORS check passed. Else each read and each change of
  the rules gives a `SecurityError`, and Rust keeps no text (CSSOM, section 6.1, the origin-clean flag). `href` is the
  URL of the element, not the target of a redirect.
- `disabled` of a sheet takes its rules away and keeps the sheet in the list. The attribute of the element does not
  change. `disabled` of a `link` element is the attribute: it removes the sheet.

### The rule objects

Each rule of a sheet has an object of the class of CSSOM, also the rules in the block of another rule (`js/globals.js`,
`css/rule_text.rs`; tests: `crates/gloria/tests/rule_objects.rs`, with the values of Chrome).

- **The parser.** `css::rule_text` finds the rules in a text for a place: a sheet, a style rule, an `@scope` rule, or an
  `@keyframes` rule. The place decides which items are valid and what a selector can have. For each rule it gives the
  kind, the text, and the normal forms of the parts of the prelude. A rule that is not valid has no object. The
  cascade does not use this parser: it reads the texts of the rules.
- **The state is the text.** A rule object keeps the source text of its rule, its parts, and the objects of the rules in
  its block. The rules in a block are made at the first read, so a deep nest makes no recursion. A change makes the
  text of the rule and of each rule around it again, and it goes to the page through `#splice` or `ruleChanged`. Thus
  a change of a rule in a block costs the length of the rule at the top level.
- **`cssText`** has the normal form with the white space of Chrome: one line for a rule without rules in its block,
  and else one line for each rule with two spaces.
- **A style rule** keeps the declarations at the start of its block in `style`. The declarations after a rule are a
  `CSSNestedDeclarations` object in `cssRules`. `selectorText` gives a relative selector with `&` (`> b` is `& > b`).
  `&` in a child rule follows a change of the selector of its parent, because the page reads the new text.
- **`insertRule`** takes one valid rule for the place, or declarations in a style rule and in an `@scope` rule.
  `@import`, `@namespace`, and the rules that a style rule cannot have give a `HierarchyRequestError`.
  In a sheet the order is `@import`, `@namespace`, and the other rules.
- **The steps.** Each native function that gives a text of a script to a parser of CSS counts one step for two bytes
  (`js::count_css`): the rule objects, the style objects, `CSS.supports`, and the selectors of `matches` and
  `querySelector`. The new text of a rule counts one step for 16 bytes.
- **A removed rule** stays usable. Its `parentRule` and its `parentStyleSheet` are `null`, and it changes nothing.
- **`CSSFontFaceRule.style`** has the descriptors, and the `style` of a keyframe has no `!important` and no property of an
  animation but `animation-timing-function` (`declarations::BlockKind`).
- **An `@page` rule** has its declarations before its `CSSMarginRule` objects (`name`, `style`). They change nothing: the
  engine does not print.
- **A `CSSFunctionRule`** has `name`, `getParameters()`, and `returnType`. The declarations in its block are
  `CSSFunctionDeclarations` objects. The interface of their `style` is `CSSStyleDeclaration`, not `CSSFunctionDescriptors`.
- **A `CSSFontFeatureValuesRule`** has `fontFamily` and one map for each block (`styleset`, `swash`, and the others). Each
  operation of a map reads the text of the rule and makes a new one (`$.featureValues`, `$.featureValuesSet`). The order of the
  names is the order of the text; Chrome has no fixed order. `set` with too many numbers or with an empty list changes nothing.
- **Not implemented:** the descriptor `size` of `@page`. Chrome drops an `@import` rule with
  a `supports()` condition that is false; here the rule stays, and its `styleSheet` is `null`.
  `@page` and `@namespace` have objects, and they change nothing on the page. `@document` is a plain `CSSRule`.

### The incremental update

**The changes.** The DOM tree keeps a list of its changes since the last update (`dom::Change`): an attribute with
its old value, the old state of an element, the parent of a child that came or went, a text node, a form control.
After 512 changes, and for a new document, the list says only that all can be different.

**The elements that need new styles.** `css::invalidate` reads the selectors of the rule set one time. For each
class, id, attribute, state bit, and kind of structural pseudo-class it knows if a selector reads it, and if it is
only in the compound selector of the subject or also at the left of a combinator. From the changes it gives the
roots of the new pass:

| Change | Elements that get new styles |
|---|---|
| A class, an id, an attribute, or a state that no selector reads (and not `style`, not a presentational attribute) | None |
| The same, and selectors read it only in the subject | The element; then its descendants, level by level, while a style is different |
| The same, and a selector reads it at the left of a combinator | The element and all its descendants, and the later siblings that a run of sibling combinators reaches (see "The runs of sibling combinators"). For a state, see "The spread of a state" |
| The `style` attribute | The element; then its descendants while a style is different |
| A child comes or goes | The new child and its descendants. The parent, if a selector has `:empty`. The other children on the side that a structural pseudo-class reads (`:nth-child()`, `:first-child`, and the others) that match the key of its compound selector. The later siblings of the place that a run of sibling combinators reaches. All children of the root element (the first `body` gives its `overflow` to the viewport) |
| A text changes | The parent, if a selector has `:empty`, `:placeholder-shown`, or `:checked` |
| The value, the checkedness, the custom validity, or a constraint attribute (`required`, `pattern`, `min`, `max`, `step`, and the others) of a form control, and a selector has `:valid`, `:invalid`, `:in-range`, or `:out-of-range` | The control, the buttons of its radio button group, the `fieldset` elements around it, and its form. A child that comes or goes gives new styles to the `fieldset` and `form` elements around it, and to the elements of "The form owners" |
| A thing that an argument of `:has()` reads changes (see below) | The anchors that the change can reach. An anchor of `:has()` in the compound selector of the subject gets a new style; an anchor of `:has()` at the left of a combinator gets new styles for its descendants too (and, with `+` or `~`, for its later siblings), with the keys of "The spread of a state" |
| An effect changes an inherited property | The descendants of the element |
| The layout gives a container another size | The elements that read the size ("Container queries") |

**The anchors of `:has()`.** `Features` collects the things that the arguments of `:has()` read (`HasFeatures`), as
for a selector whose subject is each compound selector of the argument, and the relations of the arguments: below
the anchor (`:has(a)`, `:has(> a)`), the later siblings (`:has(+ a)`, `:has(~ a)`), and the later siblings with
their descendants (`:has(~ a b)`). The matcher marks each element on which it evaluates `:has()`
(`ElementData::has_anchor`, through `apply_selector_flags` of the crate `selectors`): one bit for the compound selector of the
subject, one bit for a compound selector at the left of a combinator. The marks stay. A change gives first the
elements whose match of an argument can be different, with the rules of the table. From each such element the
invalidation walks to the elements whose search reaches it: the ancestors, the previous siblings, or the previous
siblings of the ancestors, after the relations. For an element whose descendants can match differently (a
selector list with a combinator in an argument, `:dir()`, `:lang()`, `:disabled`), the elements below it are candidates
too. A child that comes or goes makes its parent, the ancestors, and the other children candidates. Only a
candidate with a mark gets a new style. An element without a mark did not evaluate `:has()` because another part
of the selector did not match, and a change of that part has its own invalidation. A `:has()` in a list that the
matcher reads as a selector of its own (a nested rule, `:host-context()`, the prelude of `@scope`), at the left of a
combinator, gives the subtree of each anchor new styles. Tests: `crates/gloria/tests/has_invalidation.rs` and the
`:has()` cases of `incremental.rs`.

**The runs of sibling combinators.** A run is a sequence of compound selectors with `+` or `~` between them
(`invalidate::Run`). `Features` records for each run its reach (the number of its `+` combinators, or all later
siblings with a `~`), the key of the compound selector at its right end (as in "The spread of a state"), and if a
combinator follows it. A child that comes or goes, or a change at an element that a selector reads at the left of a
combinator, gives new styles to the later siblings of the place within the reach of a run that match the key of the
run; with a combinator after the run, also to their descendants. `Change::Remove` records the next element sibling
of the child that went. If that sibling went too, its own removal records the place. Blink has the same rule (sibling
invalidation sets). The key of the compound selector of a structural pseudo-class selects the children that get new
styles in the same way: an insertion into a list gives no new style to the items for `details > summary:first-of-type`
of the style sheet of the engine. `Features` records also the side that the pseudo-class reads (`invalidate::Side`):
`:first-child` reaches only the first element after the place, `:last-child` only the last element before it,
`:only-child` both, `:nth-child()` and `:first-of-type` the elements after it, and `:nth-last-child()` and
`:last-of-type` the elements before it. A selector that reads the value of a control (`features.value`) reaches the
parent of a child that came or went only if the parent is a `textarea`, a `select`, or an `optgroup`. A change in a
tree that is not in the document is not recorded: the insertion of the tree gives it new styles. A removal takes the
changes of the nodes that left the document out of the list (`dom::forget_changes`), so the list keeps no removed node
alive. Tests:
`crates/gloria/tests/tree_invalidation.rs`, and the cases "runs of sibling combinators" and `batched_tree_changes` of
`incremental.rs`.

**The form owners.** In a document with a `form` attribute, only a control whose `form` attribute names an id of the
subtree that came or went, and a form whose id is such an id or the value of a `form` attribute of the subtree, can
get another form owner or other controls (`dom::form_names`). A control without a `form` attribute has its form owner
among its ancestors: the forms around the place get new styles. These controls, their forms, and the radio buttons
with the names of their radio buttons get new styles, and so do the radio buttons of the document with the names of
the radio buttons of the subtree. A change of `id` or of `form` uses the same rule. `Change::Remove` records the
names, because the subtree is not in the document at the update. Tests:
`tree_invalidation.rs` and `form_cases` of `incremental.rs`.

**The spread of a state.** A state at the left of a combinator (`.card:hover .title`, `.group:focus-within label`)
and a `:has()` at the left of a combinator record two keys (`invalidate::Key`): an id, a class, a name, `:host`, or
the items of an `:is()` of its compound selector, and the same of the subject of the selector. A key is a necessary
condition. A change at an element that does not match the first key of any such selector gives a new style to the
element only. Else the descendants (and, with `+` or `~`, the later siblings and their descendants) that match a
second key get new styles. A selector without a second key gives new styles to all of them. `:focus-within` is the
state `FOCUS_WITHIN`: the tree sets it on the element with the focus and on its ancestors in the composed tree, also
when a node with the focus in it comes or goes (`dom::focus_within`). Thus a child that comes or goes without the
focus gives no new style for `:focus-within`. Tests: `crates/gloria/tests/state_invalidation.rs` and `focus_cases`
of `incremental.rs`.

The pass computes the styles of all elements when: the list of changes is not known; a selector has
`:nth-child(... of S)`, or a part that the analysis does not know; another case of the list here applies to the
things that the arguments of `:has()` read; a selector has a validity pseudo-class, and an attribute that selects the candidates for
constraint validation or the groups changed (`type`, `name`, `disabled`, `readonly`), or a child came or went
in a `select`; a child of the document changed; a style sheet, the viewport, or `prefers-reduced-motion`
changed. A change of the font size of the root element computes the styles of all its descendants.

If a style is different only in properties that a child does not inherit (`ComputedStyle::same_for_children`), only
the children that can read such a property get new styles (`Cx::reads_all`): a child with an explicit `inherit` of
such a property (`ComputedStyle::reads_parent`), with an effect, or with a `position-try` fallback. A new place that
gives a child a value of its parent must be in one of these two functions.

A pass for a part of the document keeps the object of a style whose value did not change. If the changes are known,
need a pass for all elements, and need no layout, the pass is a partial pass from the root element with all
descendants: it keeps the fragment tree when no style changed in a layout property. The `Animator` drops
the effects of an element only when the element has no box or is not in the document.

**Layout or not.** `ComputedStyle::same_layout` compares the old and the new style. The styles have the same layout
if they are different only in: `color`, the border colors, the radii, the background properties, `opacity`,
`visibility`, `z-index`, the outline, `box-shadow`, `text-shadow`, the text decorations,
`clip-path`, the transform properties, `object-position`, `cursor`, `pointer-events`, and the transition and
animation properties. Each other property counts as a layout property. If all new styles of a pass have the same
layout, the fragment tree stays. `tree::patch_styles` gives each fragment of an element its new style, and makes
again the styles that the tree builder made from an old style (text boxes, anonymous boxes, markers). Then only
the display list is built again. Layout runs when: a style is different in another property; the style of a
pseudo-element changed; an element gets or loses its style (`display: none`); the tree, a text, or the value of a
form control changed; an attribute other than `class`, `id`, and `style` changed; `content` reads the attribute
that changed; a check box changed; a new style finds no fragment. A new value of a text control without
`field-sizing: content` keeps the fragment tree, because the size and the baselines of such a control do not come from
its value: the page lays out only the content of the control again (`Core::relayout_controls`,
`layout::relayout_control`).

**The steps.** A script can change a style and read the layout in a loop. `Core::update_layout` counts the work as steps
of the task: 32 for each new style (`STEPS_PER_STYLE`), and 16 for each fragment and for each question for the
widths of a content (`STEPS_PER_BOX`, `work::boxes`). `Core::measure_text` counts the text of a text control.

**What is not incremental.** Layout is for the full document when it runs, but it keeps the box tree (section 6, "The
box tree between passes") and the intrinsic widths of the boxes that did not change (section 6, "The intrinsic widths
between passes"). The display list is for the full
document, and the dirty region is the full viewport. There is no style sharing.

**The check.** `Page::check_incremental` (for tests) computes all styles, the layout, and the display list again
from nothing and compares them with the state of the page, the kept box tree with the new box tree, and each kept
intrinsic width with the width of that update. `crates/gloria/tests/incremental.rs` makes random
changes on each page of `crates/gloria-ref/pages` and `crates/gloria/tests/pages` and on small pages for each kind
of selector, and calls the check. `GLORIA_INCREMENTAL_ROUNDS=50` makes the search longer.

### Computed values

- A length is absolute (`px`) after the cascade. `math::UNITS` has the table of the units. `ch` is 0.5 em, and `ic` is 1 em; `rch` and
  `ric` are the same parts of the font size of the root element. `ex` and `cap` are the x-height and the height of the
  capital letters of the first font of the element (`TextHost::metrics`, `cap_height`), and `rex` and `rcap` are the
  ones of the root element (`values::FontUnit`). Most elements have no such unit, so the cascade does not ask the host at
  first: the properties get their values with 0.5 em and 0.7 em. If a value read one of these units, the cascade gets
  the metrics and applies the declarations again (`take_font_read`). `Containers::reads_fonts` says that a document has
  such a value: a font that arrives then makes all styles old (`Core::update_layout`). A media query, the presentation
  attributes of SVG, the `font` of a canvas, and the style of a highlight in the paint use 0.5 em and 0.7 em. The units of a container are in the section "Container queries". `lh` is the line height of the element, and `rlh` is the one of the root element; for `line-height: normal`
  they are 1.2 times the font size. In `font-size` and `line-height`,
  `em` and `lh` read the parent.
- A value that can hold a percentage is `LP { px, percent, more }`. `calc()` with lengths and percentages reduces to
  this value ("The math functions").
- `currentColor` is resolved at the time of use for borders, outlines, text decorations, and shadows. This is also the
  rule for a color expression with `currentColor` in it (see "Colors").
- `line-height` keeps a number as a number, so that it inherits as a factor.
- `display` is changed for floats, for absolutely positioned boxes, for flex items, and for the root element (CSS 2.2 section 9.7).
  A child of an element with `display: contents` reads the `display` of the box above that element: in a flex
  or grid container it is a flex item or a grid item.

### The math functions

`css::math` has the functions of CSS Values 4, section 10: `calc()`, `min()`, `max()`, `clamp()` (also with `none`),
`round()` with the four strategies, `mod()`, `rem()`, `sin()`, `cos()`, `tan()`, `asin()`, `acos()`, `atan()`,
`atan2()`, `pow()`, `sqrt()`, `hypot()`, `log()`, `exp()`, `abs()`, `sign()`, and the constants `e`, `pi`, `infinity`,
`-infinity`, and `NaN`. The tests are `crates/gloria/tests/css_math.rs`.

- **The type.** The parser makes a tree and checks its type: the exponents of the length, the angle, the time, and the
  percentage. Thus `calc(100vw / 1px)` is a number, and `calc(1px * 1px)` does not parse. Each property that takes a
  number, an integer, a length, a percentage, an angle, or a time takes a math function of that type.
- **The range.** The result of a function goes into the range of the property: `width: calc(-5px)` is 0px, and
  `z-index: calc(1.5)` is 2. NaN is zero. An infinite length is 33554432px, as in Chrome. This is the limit of
  each length, also without a math function, of a percentage with its base, of the height of a line, and of a font size with
  `font-size-adjust` (`values::limit_px`): the layout can add such lengths, and no sum is infinite or not a number.
- **Percentages.** The layout knows the base of a percentage, so the computed value must be a function of the base.
  `LP` holds `px + percent * base` with one lower and one upper limit (`min()`, `max()`, `clamp()` of one percentage and
  lengths), or with one step (`round()`, `mod()`, `rem()` of a percentage and a length). Each other function of the base
  is a formula: `abs(10% - 5px)`, `min(50% + 10px, 100% - 20px)`, `calc(1px * sign(10% - 5px))`. A column of
  a table whose width is a formula is an `auto` column. An animation between two lengths that are not linear makes a
  formula for each frame (`math::combine`).
- **The owner of a formula.** The limits, the step, and the formula are in `LP::more`, behind a shared pointer. The length
  owns them. There is no table of formulas: in a table, the formulas of a hostile frame remove or replace the
  formulas of the page, and the page gets wrong lengths, also with a text of another origin. A copy of a style
  shares the formula. A length without these parts pays one pointer that is null, and `LP` is not `Copy`. The pointer is a
  `Kept`, so the formula counts one time in the layout budget of the document (section 9, "The layout limit"), and the foreign documents have one half of that limit. A formula has at most 256 parts and
  48 levels: its `Clone`, `Drop`, and `PartialEq` then need a small stack. With more, the value does not parse. A result of
  an animation above the limits changes at the middle.
- **Negative results.** A calculation with a percentage can give a negative length in the layout. Code that reads a property
  without negative lengths calls `LP::resolve_positive`.
- **The text.** A specified value is the simplified calculation (section 10.12 and 10.13): `calc(2px + 1em)` gives
  `calc(1em + 2px)`, and `calc(1px + 2px)` gives `calc(3px)`.
- A component of a color uses the same functions (`math::calculate`) with its own list of steps ("Colors").
- `progress()`, `random()`, `sibling-index()`, and `sibling-count()` are parts of the tree ("Functions in values").
- **Not implemented.** The typed arithmetic of two percentages.

### Colors

`css::color` parses and calculates the colors of CSS Color 4 and the two functions of CSS Color 5.

| Form | State |
|---|---|
| Names, hex numbers, `transparent`, `currentColor` | done |
| The system colors of CSS Color 4 and the old names of CSS 2 | done, with one value for a light and one for a dark color scheme |
| `rgb()`, `rgba()`, `hsl()`, `hsla()` with commas and without commas, `hwb()` | done |
| `lab()`, `lch()`, `oklab()`, `oklch()` | done |
| `color()` with `srgb`, `srgb-linear`, `display-p3`, `display-p3-linear`, `a98-rgb`, `prophoto-rgb`, `rec2020`, `xyz`, `xyz-d50`, `xyz-d65` | done |
| `none` as a component; the math functions in a component | done |
| `color-mix()` with two colors, in each space of the table and in `hsl` and `hwb`, with the four hue methods | done |
| The relative color syntax: `rgb(from <color> ...)` and the same for each other function | done |
| `light-dark()` | done; only with two colors, not with two images |
| `contrast-color()` | done; white or black |
| `color-mix()` with more than two colors, `color-contrast()`, `device-cmyk()`, `@color-profile` | do not parse |

- The conversions follow the sample code of CSS Color 4 (`conversions.js`). The matrices in `css/color.rs` are copies
  of the matrices of that file. The unit tests compare the two matrices of each pair, and they compare known
  colors (the red of sRGB in XYZ, Lab, Oklab, Display P3, and so on).
- A computed color is `CssColor`: `currentColor`, an sRGB color with 8 bits for each channel (the old forms: a name, a
  hex number, `rgb()`, `hsl()`, `hwb()`), a color with its color space (`AbsColor`: three numbers, the alpha, and the
  components that are `none`), or an expression with `currentColor` in it.
- The parser calculates each part of a color that has no `currentColor`: `rgb(from red g r b)` is a color after the
  parse. An expression with `currentColor` stays as a tree (`color::Node`), and each use calculates it with the color of
  the element. Thus the value follows a change of `color`, and it inherits as an expression. For the `color` property,
  `currentColor` is the inherited color, and the cascade calculates the expression.
- `light-dark()` and a system color are nodes of the specified value only. `CssColor::in_scheme` replaces them in the
  cascade with the color for the used color scheme of the element (see "The color scheme").
- A component expression of a relative color is a list of steps in postfix order, not a tree: a long `calc()` makes no
  deep recursion. One component has at most 256 steps. The nesting of color functions has the limit of each
  declaration value (`css::MAX_NESTING`).
- A channel keyword is a number: `r`, `g`, and `b` of `rgb()` are from 0 to 255; `s`, `l`, `w`, and `b` of `hsl()` and
  `hwb()` are from 0 to 100; a hue is a number of degrees. A channel keyword alone gives a `none` of the origin color to
  the result; in a calculation such a channel is zero. The result of `rgb()`, `hsl()`, and `hwb()` with `from` is a
  color of `color(srgb ...)`, and its components have no limits.
- `color-mix()` changes the two colors to the interpolation space, keeps a `none` in the component of the same
  category (CSS Color 4, section 12.2), makes the hue of a gray `none`, and mixes the components with the alpha as a
  factor. A sum of the percentages that is less than 100% makes the alpha smaller.
- **The display list has sRGB colors with 8 bits.** `CssColor::resolve` makes them. A color that is not in the sRGB
  gamut goes through the gamut mapping of CSS Color 4, section 13.2.2: the chroma in Oklch decreases until the clipped
  color has no visible difference from the color. A lightness of 1 or more is white. The engine does not clip the
  components independently, because that changes the hue.
- `getComputedStyle` gives the used value of a color property. An sRGB color of the old forms is `rgb(r, g, b)` or
  `rgba(r, g, b, a)`. Each other color keeps its space: `lab(...)`, `lch(...)`, `oklab(...)`, `oklch(...)`, or
  `color(<space> ...)`. A number has at most five digits after the point. `ComputedStyle::color` is an sRGB color;
  `ComputedStyle::color_wide` keeps the color with its space for the serialization.
- The limits: a transition or an animation of a color interpolates in sRGB with 8 bits. A gradient interpolates its
  stops in sRGB. An SVG paint (`fill`, `stroke`, `stop-color`) takes each color without `currentColor` in an
  expression; `fill: color-mix(in srgb, currentColor, red)` does not parse. A canvas takes all forms, and it
  serializes `fillStyle` as an sRGB color.

### The color scheme

CSS Color Adjustment 1. The tests are `crates/gloria/tests/color_scheme.rs`; their values are the ones of Chrome.

- The host states the preference of the user with `Page::set_color_scheme`. The start value is `Light`. The answer of
  `prefers-color-scheme` is this value (`css::sheet::Device`).
- `color-scheme` is inherited. `ColorSchemes::is_dark` gives the used color scheme of an element: the preference of the
  user if the list has it, else the one scheme that the list has. `normal` is the list of the first
  `<meta name=color-scheme>` element of the document, or `light` without one. Thus a page that does not know the dark
  color scheme is light for each user. The computed value keeps `light`, `dark`, and `only`; it drops other names.
- `ComputedStyle::inherited.dark` is the used color scheme. The cascade calculates it before the other properties
  (step 3 of `apply_declarations`), because `light-dark()` and the system colors need it. It is a property of paint.
- The text of the root element is white in the dark scheme: the initial value of `color` is `CanvasText`. An element
  with another color scheme than its parent keeps the color that it inherits, as in Chrome.
- The style sheet of the engine gives the controls and the links their colors with `light-dark()`. The page paints
  the track of a slider and of a gauge, the list of a `select`, the validation message, and the thumbs of the scroll
  bars in the color scheme of their element. Code that paints a control with a color of its own reads `inherited.dark`.
- The canvas has the color scheme of the root element: white, or `#121212` (`paint::build::canvas_color`).
- The document of a frame prefers the used color scheme of its `iframe` element (`frames::prefs_of`). Its canvas is
  transparent if the two color schemes are the same, else it is opaque.
- `prefers-contrast` is only an answer for a style sheet (`Page::set_contrast`): the page changes no color.

### Properties

Round 1 (this round):

`display`, `position`, `top`, `right`, `bottom`, `left`, `float`, `clear`, `box-sizing`, `width`, `height`, `min-width`,
`min-height`, `max-width`, `max-height`, `margin-*`, `padding-*`, `border-*-width`, `border-*-style`, `border-*-color`,
`border-*-radius`, `background-color`, `background-image` (`url()`, the six gradient functions, and their old forms with `-webkit-`), `background-position`, `background-size`,
`background-repeat`, `background-origin`, `background-clip`, `background-attachment`, `border-image-source`, `border-image-slice`, `border-image-width`, `border-image-outset`, `border-image-repeat`, `color`, `opacity`, `visibility`, `overflow-x`, `overflow-y`, `z-index`, `font-family`, `font-size`,
`font-weight`, `font-style`, `font-stretch` (also with the name `font-width`), the six `font-variant-*` properties, `font-kerning`, `font-feature-settings`,
`font-variation-settings`, `font-optical-sizing`, `font-size-adjust`, the three `font-synthesis-*` properties, `line-height`, `text-align`, `text-align-last`, `text-justify`, `text-decoration-line`, `text-decoration-style`,
`text-decoration-color`, `text-decoration-thickness`, `text-decoration-skip-ink`, `text-underline-offset`, `text-transform`, `tab-size`, `hyphenate-character`,
`line-clamp`, `-webkit-line-clamp`, `-webkit-box-orient`,
`white-space-collapse`, `text-wrap-mode`, `text-wrap-style`, `interpolate-size`, `letter-spacing`, `word-spacing`, `text-indent`, `vertical-align`, `list-style-type`, `list-style-position`,
`list-style-image`, `flex-direction`,
`flex-wrap`, `flex-grow`, `flex-shrink`, `flex-basis`, `justify-content`, `align-items`, `align-self`, `align-content`,
`row-gap`, `column-gap`, `column-count`, `column-width`, `column-fill`, `column-span`, `column-height`, `column-wrap`, the gap decorations (`column-rule-*`, `row-rule-*`, `rule-overlap`; section 6, "Gap decorations"), `margin-trim`, `break-before`, `break-after`, `break-inside`, `orphans`, `widows`, `text-box-trim`, `text-box-edge`, `hanging-punctuation`, `order`, `table-layout`, `border-collapse`, `border-spacing`, `caption-side`, `cursor`,
`outline-width`, `outline-style`, `outline-color`, `outline-offset`, `box-shadow`, `text-shadow`, `clip-path`, `shape-outside`, `shape-margin`, `shape-image-threshold`, `object-view-box`, the `corner-*-shape` properties, `border-shape`, the `mask` properties, the `-webkit-mask-box-image-*` properties, `-webkit-box-reflect`, `image-orientation` (section 6, "Masks and shapes"), `clip`, `filter`,
`backdrop-filter`, `mix-blend-mode`, `isolation` (section 6, "Filters and blend modes"), `transform`, `transform-origin`,
`perspective`, `perspective-origin`, `transform-style`, `backface-visibility` (section 7, "3D transforms"),
`translate`, `rotate`, `scale`, `content`, `word-break`,
`overflow-wrap`, `line-break`, `hyphens`, `text-overflow`, `user-select`, `touch-action`, `scroll-behavior`, `overscroll-behavior`, `scroll-snap-type`, `scroll-snap-align`,
`scroll-snap-stop`, `scroll-padding`, `scroll-margin` (section 6, "Scroll snapping and smooth scrolling"), `contain`, `content-visibility`,
`contain-intrinsic-width`, `contain-intrinsic-height`, `will-change`, `overflow-clip-margin` (section 6, "Containment"), `zoom` ("Zoom" below), `-webkit-text-fill-color`, `accent-color`, `caret-color`, `-webkit-touch-callout`, `appearance`, `resize`, `field-sizing`, `scrollbar-width`, `scrollbar-color`, `scrollbar-gutter`, `pointer-events`, `object-fit`, `object-position`, `image-rendering`, `aspect-ratio`, `counter-reset`,
`counter-increment`, `counter-set`, `quotes`, `transition-property`, `transition-duration`, `transition-delay`,
`transition-timing-function`, `transition-behavior`, `animation-name`, `animation-duration`, `animation-delay`, `animation-timing-function`,
`animation-iteration-count`, `animation-direction`, `animation-fill-mode`, `animation-play-state`, and the custom properties.

`content` is `normal`, `none`, or a list of strings, `counter()`, `counters()`, `open-quote`, `close-quote`,
`no-open-quote`, `no-close-quote`, and `url()` images. `list-style-type` is `none`, a string, the name of a counter
style, or `symbols()` ("Counter styles" below).

A length can be `min()`, `max()`, or `clamp()`. If one argument has a percentage, the computed value keeps the other
arguments as limits (`LP::lo` and `LP::hi`), and layout compares them when it knows the base. If two or more arguments
have a percentage, the computed value is a formula ("The math functions").

The logical properties map to the physical properties for the writing mode and the direction of the element:
`margin-`, `padding-`, `inset-`, and `border-` with `inline`, `block`, `inline-start`, `inline-end`, `block-start`, and
`block-end` (for the border also with `-width`, `-style`, and `-color`), `inline-size`, `block-size` and their `min-`
and `max-` forms, `overflow-inline`, `overflow-block`, and the four `border-start-start-radius` forms.
The parser gives the longhands for `horizontal-tb` and `direction: ltr`, and the declaration records that its name
is flow-relative (`Declaration::logical`). The cascade computes `writing-mode` and `direction` first; then it puts
each such longhand in the place of the physical longhand for the element (`Prop::physical`). The rollback of
`revert` runs after that change, so a `revert` of `margin-left` finds a declaration of `margin-inline-start` only
if that is the left side for the element. `getComputedStyle` gives a flow-relative name the value of its physical
property. The style sheet of the user agent has the margins of the blocks as `margin-block` and `margin-inline`.

`direction` and `unicode-bidi` (with all six values) are properties. The `dir` attribute, `bdi`, `bdo`, and the
elements that isolate their content get the rules of the user agent of the HTML Standard, section 15.3.5.
`:dir()` uses the directionality of the HTML Standard (`crate::direction`): `dir=auto` takes the direction of the
first strong character of the text, and `bdi` without `dir` is `auto`. A change of text or of a value below an element
with `dir=auto` restyles that element (`Invalidation::auto_dir`). The tests are `crates/gloria/tests/bidi_style.rs`.

`transform` has the functions of CSS Transforms 2 of two and three dimensions. The computed value of a function of
three dimensions is the function of two dimensions with the same matrix, if there is one (`TransformOp::simple`):
`translateZ(0)` and `translate3d(x, y, 0)` are `translate()`. Thus they have the code and the display list of two
dimensions. The matrix of a box is the product of `translate`, `rotate`, `scale`, and the list of `transform`, in this
order, around `transform-origin`. The three properties are lists with one function; an empty list is `none`.
A percentage in a translation and in `transform-origin` is a part of the border box. Section 7, "3D transforms",
has the rules for the third dimension.

The pseudo-elements: `::before`, `::after`, `::marker` (the color and the font properties, and `content`),
`::placeholder` (on `input` and `textarea`), `::selection` (the color and the background color), `::first-letter`, `::first-line` ("The first line" below), `::highlight(name)` (section 7, "The highlights of scripts"), `::file-selector-button`
(section 12), `::-webkit-scrollbar` with its parts (section 6, "Overflow and scrolling"), and `::details-content`. The cascade computes the style of a
pseudo-element only on an element that can use it, and only if a selector of an active rule has that pseudo-element.

More properties, which the survey of CSS found: `animation-composition`, `background-blend-mode`, `background-position-x`,
`background-position-y`, the old flexible box (`-webkit-box-align`, `-webkit-box-direction`, `-webkit-box-flex`,
`-webkit-box-ordinal-group`, `-webkit-box-pack`), `box-decoration-break`, `empty-cells`, `-webkit-text-security`,
`-webkit-text-stroke-width`, `-webkit-text-stroke-color`, `-webkit-user-drag`, `initial-letter`, `text-autospace`, `baseline-source`,
`ruby-overhang`, `text-decoration-inset`, the motion path (section 7), and the geometry of SVG
(`cx`, `cy`, `x`, `y`, `r`, `rx`, `ry`, `d`; `svg::inline::fill_geometry` gives them the attributes of the element).
`-webkit-text-security` masks each character, also for the copy, the text search, and `innerText`: no text of the box goes to
another place in clear. `String(getSelection())` is the exception: it gives the characters of the tree.
`properties::WEBKIT_ALIASES` has the names with the prefix `-webkit-`: the ones of Chrome.

Small properties (tests: `crates/gloria/tests/small_props.rs`, and `small-props.html` of `crates/gloria-ref/tests/chrome`):

- `caret-shape`: `block` and `underscore` have the width of the next character, or of a space after the last one. The block is
  below the text. In text from right to left, the block covers the next character; in Chrome it is at the right of the
  caret. `caret-animation: manual` stops the blink (`Page::caret_stays`).
- `reading-flow` and `reading-order` change only the order of the Tab key. The layout of a flex container and of a grid
  writes its items in their order into `Gaps::reading`, and only if the property asks for it. `input::focus::focus_order` sorts the children
  of such a container. A positive `tabindex` has no effect in it. `sequential_focus_order` is for hosts: it does not
  know the layout, and it gives the order without these properties.
- `overlay` (section 12, "The top layer").
- `color-interpolation` has an effect on the gradients of SVG: `linearRGB` mixes the stops in linear light.
- `-webkit-user-modify` makes an element editable without `contenteditable` (`editing::editable_state`). The attribute is a
  presentational hint for the property: a hint has a value that a page cannot write (`UserModify`), because `isContentEditable`
  follows only the attribute.
- The parts of `transform-origin` and `perspective-origin` with the prefix `-webkit-` (`Prop::is_part`) change one value of the
  other property. They have no computed value, no transition, and no animation, as in Chrome.
- `border-spacing` is a shorthand of `-webkit-border-horizontal-spacing` and `-webkit-border-vertical-spacing`.

A border or an outline that is not zero has at least one device pixel, and its other widths are rounded down to device pixels
(CSS Values 4, "snap a length as a border width"). An animated width is rounded in the same way (`ComputedStyle::snap_lines`).

The shorthands: `margin`, `padding`, `border`, `border-top`, `border-right`, `border-bottom`, `border-left`, `border-width`,
`border-style`, `border-color`, `border-radius`, `border-image`, `background`, `font`, `font-variant`, `font-synthesis`, `flex`, `flex-flow`, `gap`, `overflow`, `list-style`,
`outline`, `text-decoration`, `text-emphasis`, `text-box`, `inset`, `transition`, `animation`, `columns`, `offset`, `-webkit-mask-box-image`, and the ones of the gap decorations
(`rule`, `column-rule`, `row-rule`, `rule-width`, `rule-inset`, `column-rule-inset-cap`, and the others).
`page-break-inside` and `-webkit-column-break-inside` are names of `break-inside`, and `-webkit-column-break-before`
and `-webkit-column-break-after` are names of `break-before` and `break-after`. `page-break-before` and
`page-break-after` are old shorthands of them, with `always` as the name of `page`.

Grid: `display: grid` and `inline-grid`, `grid-template-columns`, `grid-template-rows`, `grid-template-areas`,
`grid-auto-columns`, `grid-auto-rows`, `grid-auto-flow`, `grid-row-start`, `grid-row-end`, `grid-column-start`,
`grid-column-end`, `justify-items`, `justify-self`, and the shorthands `grid-template`, `grid`, `grid-row`, `grid-column`,
`grid-area`, `place-items`, `place-self`, `place-content`. A track list has lengths, percentages, `fr`, `min-content`,
`max-content`, `auto`, `minmax()`, `fit-content()`, line names, and `repeat()` with a number, `auto-fill`, or `auto-fit`.
The parser expands a `repeat()` with a number. `grid-template-columns` and `grid-template-rows` take `subgrid` with
its line names: `[a]` lists and `repeat()` with a number or with `auto-fill`. `gap: normal` is a value of its own
(`LP::NORMAL`): it is zero, but a subgrid with this value has the gap of its parent.

**The properties that are missing.** The order is the order of their use on web pages. `CSS.supports` is false for each.

- Without an effect in Gloria: `text-rendering`, `-webkit-font-smoothing`, `-webkit-tap-highlight-color`,
  `text-size-adjust`, `print-color-adjust`, `overflow-anchor` (there is no scroll anchoring), `forced-color-adjust`, `color-rendering`,
  `buffered-rendering`, `dynamic-range-limit`, `-webkit-locale`, `-webkit-rtl-ordering`, `font-language-override`,
  `app-region`, `window-drag`, `speak`, `hyphenate-limit-chars` (there is no dictionary), `interactivity` and the `interest-delay` properties.
- A subsystem that Gloria does not have: the view transitions (`view-transition-*`), the animations of a scroll
  (`animation-timeline`, `animation-range-*`, `scroll-timeline-*`, `view-timeline-*`, `timeline-*`, `animation-trigger`,
  `trigger-scope`), the scroll markers (`scroll-marker-group`, `scroll-target-group`, `scroll-initial-target`), the paged
  media (`page`, `size`, `page-orientation`), and MathML (`math-depth`, `math-shift`, `math-style`).
- With an effect, and the Text interface does not give what they need. `font-palette` with `@font-palette-values` needs the
  color tables of the font: the host draws the glyphs, and `TextHost` has no color glyphs. `font-variant-emoji` needs the choice
  between the text font and the emoji font for one character: the host selects the fallback font. `text-spacing-trim` needs to
  know if the font has the features `halt` and `chws`: without them, Chrome trims nothing, and the page cannot ask the host.
- With an effect, and the layout does not have it: `text-fit`. It needs a second layout of the lines with another font size.
- With an effect: `flex-line-count`, `frame-sizing`, `scroll-axis-lock`, and `-webkit-text-combine`.

**The survey.** `crates/gloria-ref/tests/chrome/survey/values.js` has sample values for each property of Chrome, and samples of
selectors, at-rules, and media queries. `css_survey.rs` compares the text of each specified value, each computed value, and each
answer of `CSS.supports` with Chrome. `survey/accepted.txt` has each difference that stays, with its reason. A
new property or a new value needs a sample there.

### The style objects of the CSSOM

`CSSStyleDeclaration` has three kinds: the `style` attribute of an element, the `style` of a style rule
(`CSSStyleRule`), and the computed style. The names of the properties are the names of the engine: a name with
`-webkit-` gives the standard property, and `webkitTransform` is `transform`.

As in Chrome, each style object has an own member for each property (`properties::member_names`): `for (name in element.style)`
gives the names.

**Declaration blocks.** `css::declarations::Block` is the declaration block of CSSOM, section 6.6, for the first two
kinds. A block has only longhands: a shorthand goes into its longhands when a script sets it. Thus
`style.marginTop` has a value after `style.margin = '1px'`, `length` counts four properties, and
`removeProperty('margin')` removes four. Each read and each write parses the text of the attribute or of the rule;
the block does not stay. A write that changes nothing does not write the attribute.

- **The text of a value** keeps the units and the names of the author, in one form (`css::serialize`): lower-case
  keywords, `0px` for `0`, `rgb(255, 0, 0)` for `#f00`, one space between the components, and double quotes. The
  parser of the longhands gives the text of each component (`properties::parse_with_sources`). A math function
  gives its simplified calculation (`math::text`). The text of a custom property does not change.
- **`var()`.** A shorthand with `var()` has no longhand values. The longhands read as an empty string, the
  shorthand reads as its text, and `cssText` writes the shorthand one time, before the longhands that override it.
  The state of the block is its text, so `removeProperty` of one longhand of such a shorthand has no effect.
- **`cssText`** puts the longhands together again: the shorthands with the most longhands first (CSSOM, section
  6.7.2). A shorthand is not used when a longhand between its longhands has the same logical property group
  (`margin-inline-start` between `margin-top` and `margin-left`), or when the priorities are different.

**Shorthands.** `properties::SHORTHANDS` lists all shorthands, and `serialize::shorthand_text` gives the text of each
one from the texts of its longhands, for the three kinds. The result is an empty string if the shorthand cannot
represent the longhands: lists of different lengths in `background`, sides with different borders in `border`, or
one CSS-wide keyword between other values. A new shorthand must be in the list and in the function, and a new
longhand must have a text in `computed_text` (`js/collections.rs`) or in `serialize::Computed`. The test
`a_computed_style_gives_each_longhand` fails if a longhand has none.

**The computed style** has each longhand, with the flow-relative names, in alphabetical order. The custom
properties are not in the enumeration; `getPropertyValue('--x')` gives them. The names with a prefix are at the end. `cssText` is empty, and a write throws
a `NoModificationAllowedError`. The resolved value (CSSOM, section 9) of these properties is the used value when the
element has a box:

| Property | Used value |
|---|---|
| `width`, `height` | The size of the content box, or of the border box for `box-sizing: border-box`. An inline box that is not replaced has the computed value. |
| `margin-*`, `padding-*` | The length. An `auto` margin has the space that it takes. The rows and the groups of a table have the computed value. |
| `top`, `right`, `bottom`, `left` of an absolute or fixed box | The length. `auto` is the distance from the margin box to the containing block. |
| The same for a relative box | The length. `auto` is the negative of the other side, or `0px`. |
| The same for a sticky box | The length of a percentage. `auto` stays. |

The layout writes the used margins and offsets into the fragment (`BoxFrag::margin`, `BoxFrag::inset`; `flip.rs` turns
them for a vertical writing mode). A new layout mode that gives space to `auto` margins must write them there.
`layout::boxes::Boxes` has the fragments of each element, sorted by node. The page makes the list at the first read
after a layout (`Core::boxes`), and the bytes are in the layout limit. A pseudo-element has the computed values.

An element in an element with `display: none` has no style slot: the cascade does not compute the styles of the
descendants of such an element (`Cx::clear`), as Blink and WebKit do not. The page makes its style and the styles of the elements
around it when a script asks (`Core::style_of`, `RuleSet::hidden_style`). It keeps at most 1000 of them, for one version of
the tree, of the styles, and of the time of the animations, and each counts as steps. They count for the layout limit
(section 9): if a read does not fit, the page drops the kept ones and makes the style one time more, so each read gives its
value; if one style and the styles around it do not fit, the read gives no value, and the page refuses the document in its
next pass. These styles have no transitions, no
animations of CSS, and no containers. They have the effects of the animations of scripts (`Animator::sample`), as in Chrome: an
animation of a script keeps its target. The style in the slot of an element with `display: none` has no effects, so
`Core::style_of` adds these effects to it too. A new reader of a style must handle an element without a style: a reader for a
script calls `Core::style_of`, and another reader takes the element as an element without a box (tests:
`crates/gloria/tests/display_none_styles.rs`).

`min-width` and `min-height` give `auto` only for an item of a flex container or of a grid, and `0px` for each other
element. A keyword that is an alias has the name of the engine in a computed value: `start` in `align-items` is
`flex-start`.

**Rules.** The text of a rule is its state (`#text` of `CSSRule` in `js/globals.js`). The `style` object of a
`CSSStyleRule` keeps the rule and reads the declarations from that text (`hooks.ruleBlock`). A write changes the text
of the rule, and then the text of the sheet (`hooks.setRuleBlock`). The rules in the block stay, after the
declarations. `selectorText` has a setter; text that is not a selector list changes nothing.

The tests are `crates/gloria/tests/cssom_style.rs`.

### Zoom

`zoom` (CSS Viewport 1, section 5) makes each length of an element and of its descendants larger. `crates/gloria/src/zoom.rs`
has the code.

- **The cascade.** `Cx::compute` takes the zoom out of the style of the parent (`ComputedStyle::without_zoom`), computes
  the style with the lengths of the style sheet, and multiplies each length by the zoom (`apply_zoom`). Thus `em`, `rem`,
  `lh`, the viewport units, the container units, `inherit`, and the keywords have the correct factor.
  `ComputedStyle::used_zoom` is the product of the zooms, from 0.0001 to 10000. A page without `zoom` does one comparison
  for each style. The computed value of a registered custom property has no zoom. The box records its text decoration
  after the zoom (`ComputedStyle::decorate`), so a descendant with another zoom keeps the thickness of the line.
- **The list of the lengths** is in `scale_lengths`. A new property with a length must be in it.
- **The layout and the paint** read lengths that have the zoom. Only a natural size of an image, of a `canvas`, and of
  a form control, and a length in a gradient get the factor there. A drawing of an inline `svg` element gets the zoom as
  one: the styles in it have none.
- **Scripts.** `getComputedStyle`, `offset*`, `client*`, `scroll*`, and `ResizeObserver` give the lengths without the zoom
  of the element. `getBoundingClientRect`, `getClientRects`, and the coordinates of the events are in the pixels of the
  viewport. `getComputedStyle(el).zoom` is the value of the element.
- **Limits.** The content of an `iframe` in a zoom keeps its size: the box is larger, and the document in it has more
  space. An SVG file without a `viewBox` does not scale. A keyframe or a transition cannot change `zoom`.

The tests are `crates/gloria/tests/zoom.rs`.

### `CSS.supports` and `@supports`

`css::sheet::supports_declaration` gives the answer for one declaration. It is true only if the parser accepts the
declaration and layout or paint reads the value. The parser accepts some values that the engine does not implement, so
that the other declarations of a fallback stay: `css::properties::has_effect` has the list of these values, and
`supports` is false for them. The list now: `hyphens: auto`,
a gradient in `list-style-image`, a list of `filter` or `backdrop-filter` with `url()`, and the values of `break-before`,
`break-after`, and `break-inside` that are not for columns (the values for pages and regions).
`text-combine-upright: digits` does not parse.
For the font properties, the answer depends on the host (section 6, "Font properties").
A property that the engine does not know does not parse, so the answer is false (`ruby-merge`, and so on).
When you map a new value to another value in the parser, add it to the list.

`css::sheet::supports_condition` evaluates a condition (CSS Conditional 3, section 6). A function that the engine does
not know is false, so `not foo(x)` is true; a text that is not a condition is false.

- `selector(S)` is true if `S` is one complex selector and each part of it has an effect (`select::has_effect`). It is
  false for a pseudo-element without a style slot (`PseudoElement::Other`), for `:visited` and the pseudo-classes of
  `select::NEVER` (`:playing`, for example), which match no element, and for an alternative of `:is()` that is not valid.
  `:user-valid` and `:user-invalid` read `ElementState::USER_VALIDITY`, which a change by the user or a submission sets.
- `font-format(name)` is true for a format that the page reads (`TextHost::font_formats`, and WOFF 2).
- `font-tech()` is false: the `TextHost` does not say what its fonts can do. `at-rule()` is false.

**Comparison with Chrome.** `crates/gloria-ref/tests/chrome/` has small pages whose scripts write rectangles and computed
values as lines of text. `chrome.py` writes the lines of Chrome, and `chrome_pages.rs` compares the lines of Gloria with them.

**The first line.** `::first-line` gives a block container the style of its first formatted line (CSS Pseudo-Elements 4,
section 2.1). The rules are the rules of Chrome:

- The properties that apply are in `cascade::first_line_takes`: the color, the background, the font, the text decoration,
  the text shadow, the spacing of letters and words, `line-height`, `text-transform`, `visibility`, and the custom
  properties. `opacity`, `box-shadow`, and `vertical-align` are only in the computed value.
- The slot `Pseudo::FirstLine` of an element has the style that its content inherits on that line
  (`Cx::first_line`). For a block container with such a rule, it is the style of the rule. For an inline element on that
  line, the cascade computes the declarations of the element again with the slot of the parent: a font size in `em`
  grows, and a color of the element stays. A block in normal flow without a rule of its own gives the slot of its parent to its content.
  The slots `LineBefore`, `LineAfter`, and `LineLetter` have the styles of the other pseudo-elements on that line.
- A change of a slot that changes only the paint needs no layout (`ComputedStyle::same_layout`).
- `getComputedStyle(e, '::first-line')` gives the style with all declarations that apply. The slot is not in it.
- A transition or an animation of an inline element does not show on a first line with a style.
- Section 6, "The first line", has the layout.

### Container queries

`css/container.rs` has the container queries of CSS Conditional 5: `container-type` (`normal`, `inline-size`, `size`),
`container-name`, `container`, `@container` with size features and `style()`, and the units `cqw`, `cqh`, `cqi`, `cqb`,
`cqmin`, and `cqmax`. The tests are `crates/gloria/tests/container_queries.rs`; the expected values come from Chrome.

- **The condition.** The size features are `width`, `height`, `inline-size`, `block-size`, `aspect-ratio`, and
  `orientation`, with `min-`, `max-`, and the range syntax. A length can be a math function; `em` is the font size of
  the container. `style(--x: 1)` compares the tokens of the two values, or the computed values of a registered property;
  `style(--x)` and a range (`style(--x > 5)`) are there too. An unknown part makes the query false, also with `not`.
- **The container.** It is the nearest ancestor in the flat tree that has the name and each axis that the query reads.
  An element is not its own container, but it is the container of its pseudo-elements. A box of a table, an inline box,
  and an element without a box are no containers for a size query. Each element with a style is one for `style()`.
  `Cx::levels` has the containers around the element in work, and each level keeps the answers of its queries.
- **The units.** A unit reads the nearest container that has its axis. `cqi` and `cqb` follow the writing mode of the
  element. Without a container, the base is the small viewport.
- **The loop.** A query needs the layout, and the layout needs the styles. `Core::update_pass` computes the styles with
  the sizes of the last layout (`Containers::sizes`; a size that is not known makes the query false), and then the
  layout. `Containers::update` reads the new sizes from the fragment tree, in steps of 1/64 px. Only the elements that
  read a size that changed (`Containers::readers`) get new styles, and layout runs again only if a new style can change
  it (`ComputedStyle::same_layout`).
- **The end of the loop.** Size containment keeps the content of a container from its size, so each pass makes at least
  one more nested level final. An update has at most 16 passes after the first one (`MAX_PASSES`). The next update
  continues with containers that nest deeper: until then, their content has the styles for the sizes of the pass before.
  Thus one update costs at most 17 layouts of the document, and no work is exponential in the depth. A document without
  a reader of a size has one pass, and one without a container does no work for the containers.
- **Transitions.** The passes of one update are one style change event. `Animator::begin_update` keeps the style before
  the update of each element that gets a style more than one time: a transition starts from that style, and a transition
  or an animation that only a pass in the middle wanted gives no event.
- **Containment.** `container-type` has no code of its own in the layout: `ComputedStyle::containment` gives the bits for
  size containment and for style containment (section 6, "Containment").
- **The zoom.** A query and a container unit read the size of the content without the `zoom` of the container, and `em` in
  a query is the font size without it. The length of a container unit then gets the zoom of its element.
- **The formatting context.** A container has an independent formatting context: it contains its floats, and the
  margins of its content do not collapse through it. It does not break between columns. As in Chrome, it has no layout
  containment: it is not the containing block of its `absolute` and `fixed` boxes (the standard removed this).
- **The CSSOM.** `CSSContainerRule` has `containerName`, `containerQuery`, and `conditionText`; for a list of conditions
  the first two are empty. A `@keyframes` rule and an `@property` rule in `@container` have effect without the condition.

Not implemented: `scroll-state()` and `container-type: scroll-state` (the query is false, and the value does not parse);
`style()` with a property that is not a custom property (false, as in Chrome); `CSSContainerRule.conditions`.

### Registered custom properties

`css/registered.rs` has CSS Properties and Values API Level 1: the `@property` rule and `CSS.registerProperty`. The tests
are `crates/gloria/tests/css_property.rs`; the expected values come from Chrome.

- **The registry.** The rule set of the document has the registrations (`cascade::RuleSet`, `registered::Registry`): the
  `@property` rules whose media queries match, then the registrations of the scripts. The last one for a name wins, and a
  later cascade layer wins. An `@property` rule in the sheet of a shadow tree registers nothing, as in Chrome. A
  registration of a script stays while the document lives. A document without a registration does no work for this.
- **The syntax.** All data types of the standard, `|`, `+`, `#`, identifiers, and `*`. A rule or a call with a syntax that
  is not valid, with an initial value that is not valid for the syntax, or with an initial value that depends on an
  element (`em`, `rem`, `lh`, a container unit, `var()`) registers nothing.
- **The computed value.** `ComputedStyle::custom` keeps the computed value as text: a length is in pixels, a math function
  has its result, and a color has its serialization. `var()` puts this text into a declaration. A value that is not valid
  for the syntax is `unset`. A property with `inherits: false` has its initial value in each element without a
  declaration (`Registry::reset_own`). The map of an element keeps the map that its children get (`CustomMap::child`): the children of the elements with one map get the same map, so the memory does not grow with the number of the children. A new registry makes a new one. A length in an initial value follows the size of the viewport.
- **The units of the font.** A value with `em` needs the font size of the element, and the font size can need a custom
  property. `Cx::font_units` first calculates the font size without the registered properties that have such a unit, then
  the line height, and then these properties. If the font size reads one of them, the two are in a cycle: the
  declaration of the font size and the value of the property are not valid.
- **Transitions and animations.** `Animator::restyle` calculates the custom properties first (`compile_custom`,
  `compose_custom`). If an effect changes one, the cascade makes the style of the element again with the new values
  (the argument `again`), so a declaration with `var()` follows the animation, also in another custom property and in a
  keyframe. The base style of the element stays without the effects: a transition of `width` goes to the width without
  the transition of `--x`. `tick` asks for a new style of an element whose custom properties changed
  (`dom::request_restyle`), because descendants can inherit them. A property without a registration changes at the middle of an animation, and
  it has no transition. `transition-property: all` does not name the custom properties, as in Chrome.
- **The values between two values.** Numbers, lengths, percentages, angles, times, resolutions, integers, colors (in
  sRGB), transform functions, and lists with the same number of items. Other values change at the middle, and they have a
  transition only with `allow-discrete`. Two transform lists with different functions become matrices.
- **The limits.** A sheet has at most 4096 `@property` rules, and the scripts of a document register at most 4096
  properties (a `RangeError` above this). The registrations of the scripts count in the Blob budget.

Not implemented: the absolute URL in the computed value of `<url>` and `<image>` (`var()` makes the URL absolute where the
declaration uses it); the lengths in a computed `<image>` keep their units, as in Chrome; `iterationComposite:
'accumulate'` for a custom property; `composite: 'accumulate'` for a transform list is `add`.

### The limits of `var()`

`css::vars` has the substitution, and `css::custom` has the values of the custom properties of one element. The input is
not trusted: without limits, `--a1: var(--a0) var(--a0); --a2: var(--a1) var(--a1); ...` doubles at each step.

- **The parse.** A sheet parses the text of a value one time into a flat list of operations: text, a reference with the
  index after its fallback, and "no value". The cascade runs the list. It does not read the text again, and it has no
  recursion, so the length of a chain of properties has no limit.
- **One value per property.** An element finds the value of each custom property one time, with a list in the place
  of calls (`Customs::resolve`). Thus the time does not grow with the number of the paths between the properties. Each
  property of a cycle has no value. A fallback that does not run makes no cycle, as in Chrome.
- **One value** has at most 2 MiB (`MAX_VALUE_BYTES`, the number of Chrome). A declaration with a longer text is not
  valid. A longer result of a substitution is invalid at computed-value time, so the fallback of a reference to it runs.
- **Two texts stay two tokens.** `--a: x` and `var(--a)px` give `x/**/px`, as in Chrome.
- **Shared texts.** The map of a style has `Rc<str>` names and `Text` values. A property whose full value is one reference shares
  the text. An element with its own custom property copies the map, not the texts.
- **The memory.** The map is a `Kept` and each value is a `Text`, so each counts one time in the layout budget when the
  code makes it (section 9, "The layout limit"). The values that the keyframes and the transitions of an element hold are
  such texts too. Without room the pass stops.
- **The work of one pass.** The meter counts the bytes that the substitution makes or gives to a parser
  (`meter::text`): declarations, fallbacks of `env()`, keyframes, conditions with `style()`, and registered properties (one byte
  for the parser of a syntax counts as 16). After 256 MiB in one pass, a result with more than 1 KiB has no value. A result up to 1 KiB
  always works, so a page with usual values has no limit. A value of a registered list has at most 16384 items.

`env()` knows the variables `safe-area-inset-*`, `safe-area-max-inset-*`, and `keyboard-inset-*`. Their value is `0px`,
because the host gives a viewport without a cut and without its keyboard. For each other name, the fallback is the value.
The tests are `crates/gloria/tests/css_var_limits.rs`. They read the
counters of the memory and of the work (`gloria::work::items_done`).

### Functions in values

The functions of CSS Values 5 and of CSS Mixins 1 that read the element, the page, or a rule. The values of Chrome are in
`crates/gloria-ref/tests/chrome/functions*.html`, and the updates, the limits, and the attacks are in
`crates/gloria/tests/css_functions.rs`.

**The functions that make text.** `attr()`, `if()`, and the functions of `@function` (`css/functions.rs`) run in the
substitution of `var()`. `vars::VarText` compiles them one time into its flat list of operations, so they have the limits of
"The limits of `var()`". The parser of the property gets the result.

- `attr(<name> <type>?, <fallback>?)` has the types `raw-string`, `number`, `%`, each unit, and `type(<syntax>)`. Without a
  type the value is a string, and an attribute that is not there is the empty string. An attribute with a `type()` can have
  `var()` and `attr()`; a cycle has no value. A name with a namespace is not valid.
- The work has limits for each kind: 32 calls and 128 locals in each other (`MAX_CALLS`, `MAX_LOCALS`), and the counts
  `CALL_WORK`, `OP_WORK`, and `OP_BYTES` in the meter. After the limit of the meter the functions have no value.
- The table of the attribute names that the sheets read is a table of the thread, so it has hashes and no text of a page.
- `if(<condition>: <value>; else: <value>)` has the conditions `style()`, `media()`, and `supports()` with `not`, `and`, and
  `or`. A `style()` condition reads the custom properties of the element itself. Only the branch that applies runs. The
  marks of the URL rule go from the condition to the value. In a range, a zero without a unit is a number and a length.
- `@function --name(--a <type>: <default>, ...) returns <type> { ... }` has local custom properties, `result`, `@media`, and
  `@supports`. A function sees the parameters and the locals of its callers (the dynamic scope). A default value sees the
  other parameters, but not the locals of its function: a call has one `Frame` for the parameters and one in it for the
  body. A call without an argument for a parameter that has no default value is not valid. An `@container` in the
  block is skipped. A function belongs to the tree of its sheet: a shadow tree sees also the functions of the trees around it.
- **The URL rule** (CSS Values 5, "attr() security"). The data of an attribute must not go into a URL, or a sheet sends the
  secrets of a page to a server. `functions::mark` puts a mark around the data: a comment with the character U+FFFF. A text of
  a page with this character is not valid, so a page cannot write a mark or end one. The marks stay in the
  custom properties, in the registered properties, and in the values of an animation. A declaration is not valid at
  computed-value time if a URL has a marked part: `url()`, `src()`, `image()`, and a string in `image-set()`
  (`has_tainted_url`). The test uses the bytes of the marks, because a string without an end hides a mark from the
  tokens. The parser of a property, a comparison, and a script get the text without the marks (`without_marks`). New code that
  gives a text of a custom property to one of them calls that function.

**The functions that make a number.** `css::math` has them as parts of a calculation.

- `progress(<value>, <start>, <end>)` is a number.
- `sibling-index()` and `sibling-count()` count the elements of the tree of the element.
- `random(<key>?, <min>, <max>, <step>?)` hashes a seed, the key, and the element. The key has `auto`, `element-scoped`, a
  name, and `fixed <number>`. The seed is a number of the host's entropy for each document. Thus a number stays until the
  document goes away, and the numbers of Gloria are not the numbers of Chrome.
- **The place of the element.** `math::with_element` gives the parser the place of the element (`math::Place`) and the name of
  the property. Without it the functions do not parse: a media query, an initial value of `@property`, a canvas. A sheet
  parses a declaration with a placeholder. A declaration with such a function keeps its text (`Decl::WithVar`), and the cascade
  parses it for each element.
- The computed value has the number. Chrome does the same, but not in `repeat()`.
- The functions with lengths in relative units in a number (`progress(1em, 0px, 10px)`) use a font size of 16px.

**The updates.** `functions::ATTRS` has the names of the attributes that a sheet reads: a change of one of them restyles the
element. With `sibling-index()` or `sibling-count()` a change of the children restyles each child of the parent. A condition
`media()` follows the device, as a media query does. The cascade reads the facts of an element only if a text has one
of these functions (`functions::in_use`).

**The limits.** At most 32 functions and attributes can wait for another one, and a function that calls itself has no value.
Each call counts 256 bytes in the work of the pass, so functions that double their calls end at the limit of the pass. With
more than 4096 names of attributes, a change of each attribute restyles its element.

### Counter styles

`css/counter.rs` has CSS Counter Styles Level 3: the `@counter-style` rule, `symbols()`, the predefined styles, and
the text of a counter value. The tests are `tests/counter_style.rs`, `tests/pages/counter-styles.html`, and
`crates/gloria-ref/pages/counters.html`.

**The rule.** `@counter-style name { ... }` has the descriptors `system` (`cyclic`, `numeric`, `alphabetic`,
`symbolic`, `additive`, `fixed` with a first value, `extends` with a name), `symbols`, `additive-symbols`, `negative`,
`prefix`, `suffix`, `range`, `pad`, `fallback`, and `speak-as`. A descriptor that is not valid is dropped, and the
last valid declaration of a descriptor wins. A rule defines no counter style if its system does not have its
symbols: one symbol or more for `cyclic`, `symbolic`, and `fixed`, two or more for `numeric` and `alphabetic`, one
additive symbol or more for `additive`, and no symbol for `extends`. The weights of `additive-symbols` must go
down. A page cannot define `decimal`, `disc`, `square`, `circle`, `disclosure-open`, `disclosure-closed`, `none`,
or a CSS-wide keyword. The rule set keeps the rules by name (`RuleSet::counter_style`): the rule of the last layer
wins, and in one layer the last rule wins, as for `@keyframes`. A rule in an `@media` rule that does not match is
not there. `speak-as` is parsed and kept; the engine has no speech.

**The values.** `list-style-type`, `counter()`, and `counters()` take a name or `symbols()`
(`style::CounterStyle`). Each identifier is a valid name: a name without a rule is `decimal`. The name of a
predefined style has no case, and the computed value has it in lower case; the name of a rule of a page has case.
`symbols()` has a system (`cyclic`, `numeric`, `alphabetic`, `symbolic`, `fixed`; the default is `symbolic`) and
strings; its suffix is a space. `counter()` and `counters()` give the representation without the prefix and the
suffix. A marker has the prefix, the representation, and the suffix of the style of the list item, also when a
fallback style gives the representation. A marker outside of the line does not have the space at the end of its
suffix: the gap between the marker and the content is in its place.

**The algorithm.** `counter::resolve` follows `extends` to the style with the algorithm; a descriptor that a style
does not have comes from the style that it extends. `Resolved::represent` is "generate a counter representation"
of the standard: a value outside of the range, a value without a representation in the system, and a
representation above the length limit use the fallback style. The systems with a sign (`symbolic`, `alphabetic`,
`numeric`, `additive`, and the Chinese styles) get the absolute value. The length of `pad` counts characters, not
grapheme clusters.

**The predefined styles.** They are rules too: the module parses a text of `@counter-style` rules one time for
each thread (`counter::predefined`). The styles are `decimal`, `decimal-leading-zero`, `arabic-indic`, `armenian`,
`upper-armenian`, `lower-armenian`, `bengali`, `cambodian`, `khmer`, `cjk-decimal`, `devanagari`, `georgian`,
`gujarati`, `gurmukhi`, `hebrew`, `kannada`, `lao`, `malayalam`, `mongolian`, `myanmar`, `oriya`, `persian`,
`lower-roman`, `upper-roman`, `tamil`, `telugu`, `thai`, `tibetan`, `lower-alpha`, `lower-latin`, `upper-alpha`,
`upper-latin`, `lower-greek`, `hiragana`, `hiragana-iroha`, `katakana`, `katakana-iroha`, `disc`, `circle`,
`square`, `disclosure-open`, `disclosure-closed`, `cjk-earthly-branch`, `cjk-heavenly-stem`, `japanese-informal`,
`japanese-formal`, `korean-hangul-formal`, `korean-hanja-informal`, `korean-hanja-formal`, `simp-chinese-informal`,
`simp-chinese-formal`, `trad-chinese-informal`, `trad-chinese-formal`, `cjk-ideographic`, and `ethiopic-numeric`.
The Japanese and Korean styles are additive styles, as in the standard. The Chinese styles and `ethiopic-numeric`
have an algorithm of the standard (sections 7.2 and 7.3): only the text of the predefined styles can name their
systems. The Chinese styles have the range -9999 to 9999; a value outside of it uses `cjk-decimal`.
The paint draws `disc`, `circle`, and `square` as shapes for a marker outside of the line.

**The scope of a name.** A name is in the scope of a tree, with the same order as the name of an `@keyframes`
rule (`Scopes::counter_style`): for a style of an element, the rules of the tree of the element come first, then
the rules of its own shadow tree (for a host with a `:host` rule), then the rules of the document. The engine
does not record which tree a declaration came from, so this differs from the standard in two cases: a name in a
style of the document for a host finds a rule of the shadow tree of that host first, and a style of a shadow tree
finds a rule of the document when the trees between them have no rule with the name.

**The CSSOM.** `CSSCounterStyleRule` has `name` and one attribute for each descriptor. The rule object keeps the
text of the rule with its valid descriptors; Rust reads a descriptor from the text and makes the text with a new
value (`$.counterRule`, `$.counterRuleGet`, `$.counterRuleSet`). A setter changes nothing if the value is not
valid, if `system` gets another algorithm, or if the rule defines no counter style with the value. A rule that
defines no counter style is a `CSSCounterStyleRule` too.

**Changes.** A change of a rule makes a new rule set: all styles and the layout run again.

**Limits for input that is not trusted.**

| Limit | Value | Behaviour above the limit |
|---|---|---|
| The representation of one value (`MAX_REPRESENTATION`) | 120 characters, without the prefix and the suffix | the fallback style gives the value |
| One symbol, a prefix, a suffix (`MAX_SYMBOL_CHARS`) | 120 characters | the descriptor is not valid |
| The symbols of one descriptor, the ranges, the strings of `symbols()` (`MAX_SYMBOLS`) | 4096 | the descriptor or the function is not valid |
| The `@counter-style` rules of one sheet (`MAX_COUNTER_STYLE_RULES`) | 1024 | the sheet keeps the first rules |
| The steps of `extends`, and the fallback steps for one value (`MAX_CHAIN`) | 32 | the style is `decimal` |

A style in a cycle of `extends` extends `decimal`. A fallback that names a style that had no representation for
the value ends at `decimal`. The functions that follow `extends` and the fallback are loops, not recursion. A
repetition is counted before the text is made, so a large value makes no large string.

**Not implemented.** An image as a symbol (the descriptor is not valid). `speak-as` has no effect. `local()` and
other forms of level 4 of the standard. `CSS.supports('at-rule(@counter-style)')` is false: `at-rule()` is not
implemented.

### Transitions and animations

`crate::animate` has the `Animator` of the page. It holds each transition and each animation that runs. An effect
is a transition or an animation.

**The values.** A timing function is `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier()`,
`steps()`, `step-start`, `step-end`, or `linear()` with stops (CSS Easing 2; at most 4096 stops). The properties with values that the
engine interpolates are in `animate::ANIMATABLE`: `opacity`, the sizes, the offsets, the margins, the paddings, the
border widths and colors, the radii, `background-color`, `color`, the outline, `font-size`, `line-height`,
`letter-spacing`, `word-spacing`, `text-indent`, `text-decoration-thickness`, `text-underline-offset`, the gaps, `column-count` (an integer), `column-width`, the width
and the color of the column rule, the flex factors, `box-shadow`, `text-shadow`,
`transform`, `transform-origin`, `translate`, `rotate`, `scale`, `perspective`, `perspective-origin`,
`object-position`, `border-spacing`, `filter`, `backdrop-filter`, `visibility`, and the numbers, the lengths, and the colors of SVG (section 6, "SVG").
Two lists of `stroke-dasharray` repeat up to the same length (at most 1000 items). Two filter lists are interpolated function by function if their functions are
the same in the same order; the shorter list (also `none`) gets the missing functions with their initial values
(Filter Effects 1, section 14.1). Other lists, and a list with `url()`, change at the middle. Colors are interpolated in sRGB with the alpha multiplied in. Two `transform` lists with the same
functions are interpolated function by function, and a shorter list gets identity functions. Other lists become
matrices: each matrix is a rotation, a shear, and a scale, and these parts are interpolated. If a translation of
such a list has a percentage, the value changes at the middle. `auto`, a content keyword, and a length with the
limits of `min()` or `max()` have no values between them and another value ("The sizes with a keyword" has the
exception). `visibility` is `visible` for the full time when one end is `visible`.

**The sizes with a keyword** (CSS Values 5, sections 10 and 11; `style::CalcSize`; tests:
`crates/gloria/tests/sizing_keywords.rs`, `tests/animation.rs`, `tests/pages/calc-size.html`).
`width`, `height`, their minimums and maximums, and `flex-basis` take `calc-size(<basis>, <calculation>)`. The basis is
`auto` (not for a maximum), `min-content`, `max-content`, `fit-content`, `stretch`, `content` (only for `flex-basis`),
`any`, or a length; the calculation is a length with the keyword `size`, which is the size that the
basis gives. The computed value is `calc-size(basis, size * a + b)` with a number `a` and a length `b`
(`Size::Calc`); with the basis `any` or a length it is a length. Thus a length (`a` is zero) and a `calc-size()`
have values between them, and two `calc-size()` values with the same basis too. Two different bases have none.

- The layout finds the size of the basis as for the keyword, then it calculates. `size` is the size of the box
  that `box-sizing` names. A result below zero is zero. `min-width`, `max-width`, `min-height`, and `max-height`
  apply after the calculation.
- On the block axis each basis is `auto`: `size` is the height of the content (`LayoutCx::auto_height`).
- `calc-size(auto, ...)` on a box whose `auto` size is the size of a stretch has that size as `size`: the width of
  a block in normal flow, the width and the height of an absolutely positioned box with two offsets, the width of
  an item of a column flex container, and the height of an item in the one line of a row flex container with a
  definite height. In each other place `auto` is the size of the content: a grid item with `calc-size()` does not
  stretch, and a flex item in a line that has its size from the items does not stretch.
- For a minimum with the basis `auto`, `size` is the automatic minimum of a flex item, and zero for each other box. The values
  of Chrome are in `crates/gloria-ref/tests/chrome/calc-size-limits.html`.
- `interpolate-size: allow-keywords` (inherited; initial value `numeric-only`): for these seven properties, the
  effects read `auto` and each content keyword as `calc-size(<keyword>, size)`
  (`animate::keyword_size`). A transition or an animation between a length and such a keyword then has values
  between its ends: `calc-size(auto, size * (1 - p) + L * p)`. The property changes no layout.
- The limits: the calculation must have the form `size * a + b`. `size` in `min()`, `max()`, `clamp()`, or a
  divisor, a product of two `size`, and `calc-size()` as a basis do not parse. A basis that is a length with the
  limits of `min()` or `max()` keeps them only if the calculation is `size`. A replaced element, a table, and a table cell read `calc-size()` as `auto`.
  `composite: add` of the Web Animations API does not add two `calc-size()` values.

**Transitions.** The cascade gives the style of an element to `Animator::restyle` if the style has a transition
with a time or the name of an animation, or if the element has an effect. `restyle` compares each property of
`ANIMATABLE` with the style before the change. That style is the result of the cascade of the last pass, without
the effects. A property whose value changed, and that `transition-property` names (also with `all` or with a
shorthand), starts a transition if the two values have values between them and the duration plus the delay is
more than zero. A property with a transition that runs starts the new transition from its value of now. If the
new end is the start of the old transition, the new transition is shorter: it takes the part of the duration that
the old transition used (CSS Transitions, section 3.1).

**Discrete transitions** (CSS Transitions 2, section 2.2). `transition-behavior` is a list of `normal` and
`allow-discrete`; the `transition` shorthand has it in each item. With `allow-discrete`, a transition starts also
between two values that have no values between them: a property that is not in `ANIMATABLE` (`float`,
`text-align`, `border-top-style`, `display`, and each other longhand except the transition and animation
properties), and two values of a property of `ANIMATABLE` that do not interpolate (`width: auto` and a length). The
value changes at the middle of the transition, after the timing function. Such a transition is a transition as
each other one: it has the four events, an `Animation` object (`CSSTransition`), and the faster reverse. The
`Animator` holds its two values as the two styles that have them (`animate::Value::Discrete`), and it compares
them with `Prop::same`. With `transition-property: all`, `restyle` compares each longhand only if the style has
`allow-discrete` or the element has a transition that runs.

`display` is the exception (CSS Display 4, section 2.9): between `none` and another value, the box shows while
the progress is between 0 and 1. Thus an element that changes to `display: none` with a transition of `display`
keeps its box until the end, and an element that changes from `none` gets its box after the delay. The rules:

- The cascade gives an element whose style has `display: none` to `restyle` only if the element had a box and
  `Animator::keeps_box` is true: the style asks for a transition of `display` with `allow-discrete`, or one runs.
  If the style with the effects has `display: none` too, the element loses its effects, and no event tells it
  (`transitionrun` included). An element with `display: none` in the style of the cascade has no animations of
  `animation-name`.
- A change of `display` by an effect has the damage `Inherit`: the descendants of a box without `display` have
  no styles, so the cascade runs for them when the box comes or goes.
- `overlay` keeps an element that closed in the top layer (section 12, "The top layer").

**The starting style** (`@starting-style`; CSS Transitions 2, section 3.3). An element that has no style before a
change (its first style, or the style after a time without a box) starts no transition, because it has no value
to start from. `@starting-style` gives that value. The parser reads the rule in two forms: with style rules in
its block, and in the block of a style rule with declarations (the form of CSS Nesting; section 5, "Nested
rules"). A style rule of the two forms is a `StyleRule` with `starting: true`. Such a rule
has its place in the cascade as each other rule (the specificity, the order, the layer, `@media`, `@supports`),
but the cascade skips it. For an element that has transitions with a time, no box before the pass, and no base
style in the `Animator`, the cascade runs a second time with these rules (`Cx::starting`), and it gives the result
to `restyle` as the style before the change. The parent of the starting style is the style of the parent after
the change. The rule set knows if it has such a rule (`RuleSet::has_starting`), so a page without one does no
second cascade. An element with a box that a transition of `display` keeps has a style before the change: a
change back does not read the starting style. The rules of the shadow trees apply as their other rules do.
`CSSStartingStyleRule` has `cssRules`, also in a style rule.

**Animations.** `animation-name` makes one animation for each name that has an `@keyframes` rule in a style sheet
whose media query matches. The last rule with a name wins. An animation stays while the name stays, so a change of
another property does not start it again. A keyframe is the style of the cascade with the declarations of the
keyframe; `var()` and `em` are resolved for the element. `!important` declarations and the animation properties in
a keyframe are dropped, but `animation-timing-function` in a keyframe is the timing function from that keyframe to
the next one. A property without a keyframe at 0% or at 100% uses the value of the style of the cascade there.
A property that is not in `ANIMATABLE` takes the value of the nearer keyframe (it changes at the middle);
`display`, `position`, and `float` in a keyframe are dropped. The delay (also negative), the iteration count (also
a fraction and `infinite`), the direction, the fill mode, and the play state are those of CSS Animations Level 1.
An animation wins over a transition of the same property, and the transition does not start while the animation runs.
A transition that runs already waits while the animation changes the property. The cascade pass that ends the
animation compares the end value of the transition with the value of the style, as it does without an animation.
An animation that stops with the time asks for a cascade pass of an element whose transition waited (`Element::waits`).

**The style slot.** The style slot of an element holds the style with the effects, and the children inherit from
it. `getComputedStyle`, layout, and paint read the slot, so they see the animated values. The `Animator` keeps the
style of the cascade (the base style) of each element that has an effect.

**Pseudo-elements.** `::before`, `::after`, and `::marker` have transitions and animations. The thing that has
effects is an element or one of these three pseudo-elements of an element (`animate::Who`: the node and the
`Part`). Each one has its own style slot, its own base style, its own running transitions, and its own effect
stack.

- The cascade gives the style of the pseudo-element to `Animator::restyle` after the style of its element, with
  the style of the element as the parent. A pseudo-element without a box (no `content`, `display: none`, an
  element without a box, a list item that is no list item any more) loses its effects of CSS, and no event tells
  it. A pseudo-element has no starting style (`@starting-style`) and no transition of `display`.
- `tick` writes the style of the pseudo-element into its slot. A partial cascade pass and `tick` give the
  fragment tree the new style of `::before` and `::after` without a layout, if only paint properties changed
  (`Restyled::pseudo_paint`). A change of the style of `::marker` runs layout: the tree builder makes the style
  of the marker box from the slot, and it reads only the text properties.
- The events go to the element. Their `pseudoElement` is `::before`, `::after`, or `::marker`, and it is the
  empty string for the element.
- `getComputedStyle(element, '::before')` reads the slot of the pseudo-element (also `::after`, `::marker`, and
  the forms with one colon). A pseudo-element without a style slot gets its style in the call (`RuleSet::pseudo_style`):
  the rules that match it, and the inherited values of the element. `width` and `height` are used values if the
  pseudo-element has a box (`Boxes::of_pseudo`). The text of an argument that is not a pseudo-element gives
  empty values, and an argument without a colon gives the style of the element.
- For a grid, `grid-template-columns` and `grid-template-rows` give the tracks of the layout with the implicit tracks
  (`BoxFrag::tracks`, `Boxes::tracks`). A shorthand gives the template of the style, if it has one, as in Chrome.

**Time.** The time of the effects is the time of the Clock at the last `Animator::tick`, with the precision of the
times of scripts (`Core::script_clock`; section 9, "The precision of time"): a script reads the sample through the
computed styles and `elapsedTime`. `Page::pump` calls `tick`
one time, after the timers and before the animation frame callbacks. `tick` makes the events, removes the
transitions that ended, and writes the style with the effects into the slot of each element with an effect. It
finds the damage of each property whose value changed, which says which stages must run again:

| Damage | Properties whose value changed | What runs |
|---|---|---|
| `Paint` | `opacity`, `transform`, `transform-origin`, `translate`, `rotate`, `scale`, `perspective-origin`, `backface-visibility`, `background-color`, the border colors, the radii, the outline, `box-shadow`, `filter`, `backdrop-filter` | The display list. The fragments of the element get the new style (`tree::patch_styles`): layout does not run |
| `Layout` | The other properties that are not inherited | Layout and the display list |
| `Inherit` | An inherited property (`color`, `visibility`, `font-size`, and so on), `text-decoration-color`, and `display` | The cascade for the descendants of the element. Then the display list, if the old and the new style have the same layout (`color`, `visibility`); if not, layout and the display list |

While an effect runs, `Pump::next_timer` is not later than the time of `tick` plus 16 ms. While all effects are in
their delay, it is the end of the first delay. A paused animation and an animation that ended ask for nothing, so
a page without a running effect does not wake the host.

**Events.** `transitionrun`, `transitionstart`, `transitionend`, `transitioncancel` (`TransitionEvent` with
`propertyName` and `elapsedTime`), `animationstart`, `animationiteration`, `animationend`, and `animationcancel`
(`AnimationEvent` with `animationName` and `elapsedTime`). The two interfaces have `pseudoElement`. They bubble. `elapsedTime` is in seconds. The page
dispatches them in `pump`: after `tick`, and after the update of the style that started an effect. A `cancel` event
is not sent for an element that lost its box or left the document.

**Reduced motion.** `Page::set_reduced_motion(true)` makes `(prefers-reduced-motion: reduce)` match, in style
sheets and in `matchMedia`. The page still runs each effect: a style sheet turns them off with the media query.

**The Web Animations API.** `Animation`, `AnimationEffect`, `KeyframeEffect`, `AnimationTimeline`,
`DocumentTimeline`, `AnimationPlaybackEvent`, `CSSAnimation`, `CSSTransition`, `Element.animate`,
`Element.getAnimations`, `Document.getAnimations`, `ShadowRoot.getAnimations`, and `document.timeline` are in
`js/animations.js` and `js/animations.rs`. The model is Web Animations Level 1, with the two interfaces of CSS
Animations 2 and CSS Transitions 2.

- *One model.* A transition, an animation of CSS, and an animation of a script are the same thing in the
  `Animator` (`animate::Anim`): the playback state of Web Animations (`animate/timing.rs`: the start time, the hold
  time, the playback rate, and the pending task) and an effect with its timing and its keyframes. The cascade makes
  and changes the first two kinds (`Animator::restyle`); the bindings make and change all of them. The `Animator`
  of a document is the one place that has the state. The `Animation` object of a script holds a handle
  (`AnimHandle`), and the bindings read each value from Rust.
- *The objects.* `getAnimations` makes the `CSSAnimation` or `CSSTransition` object of an effect of the cascade at
  the first read, and it gives the same object later. A script can pause such an animation, set its time and its
  rate, change its timing (`updateTiming`), and give it new keyframes (`setKeyframes`). A timing property that a
  script set stays when the style changes that property, and keyframes of a script stay when the `@keyframes` rule
  changes (CSS Animations 2, section 4). `animation-play-state` wins over an earlier `play` or `pause`. An
  animation that a script canceled does not start again while the element names it. When the style ends an
  animation, the object stays: it is idle, and a script can play it.
- *The lifetime.* The bindings keep the object of an animation while the animation is relevant (its effect is
  current or in effect) or has a pending task, and until the events of its last frame went out. Thus
  `el.animate(...).onfinish = f` works with no other reference. Rust drops an animation that is not relevant when
  no object holds its handle.
- *The time.* The time of `document.timeline` is the time of the last `Animator::tick` in milliseconds from the
  time origin of the document, so each animation of a frame reads the same time. It comes from the times of
  scripts (section 9, "The precision of time"). If no animation runs, the time follows the Clock. A pending play or
  pause task runs in the next `tick`: `ready` settles there, and the start time is the time of that frame. A
  `DocumentTimeline` of a script has its own origin time.
- *Keyframes.* The two forms (a sequence of keyframes, and one object with lists of values), `offset`, `easing`
  for each keyframe, and `composite` (`replace`, `add`, `accumulate`). The bindings read the object of a script one
  time, in the order of the specification, and they keep the text of each value. Rust parses the text as a
  declaration and computes it for the target in each cascade pass for the target (`Animator::compile`), so `em`,
  `inherit`, and `var()` follow the element. A value that does not parse is dropped. A shorthand sets its
  longhands. A missing keyframe at 0 or at 1 uses the underlying value.
- *The composite operations.* `add` and `accumulate` combine the underlying value and the value of a keyframe
  (`animate::combine`; the test `add_and_accumulate_combine_each_kind_of_value` has one case for each row). A
  value that has no sum replaces the underlying value.

  | Kind of value | `add` | `accumulate` |
  |---|---|---|
  | A number (`opacity`, the flex factors, `column-count`), a length or a percentage (the sizes, the offsets, the margins, the spacings, `font-size`), a pair (`transform-origin`, `translate`, `object-position`, `border-spacing`, a radius) | The sum | The sum |
  | `line-height` | The sum of two numbers or of two lengths | The same |
  | A length, a number, or a list of lengths of SVG (`cx`, `stroke-width`, `stroke-dasharray`) | The sum item by item | The same |
  | A color | The sum of the channels with the alpha multiplied in. Each channel stops at its largest value | The same |
  | `scale` | The product | The sum of the distances from 1 |
  | `rotate` | The sum of the angles if the axes are the same; if not, the rotation of the keyframe and then the underlying rotation | The same |
  | `transform` | The list of the keyframe goes after the underlying list | The sum function by function, if the two lists have the same functions in the same order; the shorter list gets identity functions. A scale adds the distances from 1 |
  | `box-shadow`, `text-shadow` | The two lists together | The sum shadow by shadow; the shorter list gets shadows that show nothing |
  | `filter`, `backdrop-filter` | The two lists together | The sum function by function, if the functions are the same in the same order; the shorter list gets functions with their initial values. A function whose initial value is 1 adds the distances from 1 |
  | `auto`, a keyword, a length with the limits of `min()` or `max()`, `visibility`, a property without values between its values, an `inset` shadow with a shadow that is not `inset`, a `matrix()` with `accumulate`, `url()` in a filter list | The value of the keyframe | The value of the keyframe |

- *`iterationComposite`.* The member of the options of `animate` and of `KeyframeEffect`, and the attribute of
  `KeyframeEffect`, are `replace` or `accumulate` (Web Animations Level 2). With `accumulate`, each iteration
  starts from the end of the iteration before it: the two keyframes around the progress get the value of the
  last keyframe of the property, one time for each iteration before the current one, with the sum of the
  `accumulate` column. A missing keyframe at 1 has the underlying value. Rust calculates the sum of N
  iterations in one step (`animate::scaled`), so a large iteration count costs nothing. An animation of CSS has
  `replace`.
- *The effect stack.* The effects of an element apply in the composite order: its transitions (by the time of
  their start, then by the name of the property), its animations of CSS (by the place of the name in
  `animation-name`), then the other animations by the order in which they were made. An animation of CSS whose
  effect a script moved to another element sorts with the animations of scripts there. `getAnimations` of a
  document gives the animations of CSS in the tree order of the elements that name them.
- *Replacement.* A finished animation of a script that fills forwards is removed when later animations of its
  target set each of its properties (`Animator::remove_replaced`): `replaceState` is `removed`, and a `remove` event
  goes out. `persist` keeps it. `commitStyles` writes the values of the effect stack up to the animation into the
  `style` attribute.
- *The frame.* `Page::pump` calls `tick`, then it updates the styles, then it gives the changes to the bindings
  (`hooks.animationsUpdate`) in two tasks: the first settles the `ready` and `finished` promises, and the second
  dispatches the `finish`, `cancel`, and `remove` events in the order in which Rust recorded them. Thus the reactions of the
  promises run before the events, and the events run before the animation frame callbacks. A call of `finish` or
  `cancel` settles the promises in the call, and its event waits for the frame. No callback of a script runs in
  `tick` or in a cascade pass: the `Animator` only records the changes (`animate::Notes`).
- *Pseudo-elements.* The `pseudoElement` member of the options of `animate` and of `KeyframeEffect`, and the
  attribute of `KeyframeEffect`, select `::before`, `::after`, or `::marker` of the target as the thing that the
  effect changes ("Pseudo-elements" above). The forms `:before` and `:after` become `::before` and `::after`, and
  the names have no case. An effect of a script shows only if the pseudo-element has a box; it has its timing
  and its events without one. Each other pseudo-element selector that parses (`::first-letter`, `::first-line`,
  `::selection`) keeps its value: the effect has its timing, and it shows nothing. A `CSSAnimation` or
  `CSSTransition` object of a pseudo-element has the element as the `target` of its effect and the selector as
  `pseudoElement`. `getAnimations()` of an element gives the animations of the element only; with `subtree:
  true`, and for a document and a shadow root, the list has the animations of the pseudo-elements too. In the
  order of the animations of CSS, an element comes before its `::marker`, its `::before`, and its `::after`,
  and these come before its children. `commitStyles` of an animation of a pseudo-element throws a
  `NoModificationAllowedError`.
- *The other documents.* An animation belongs to the document of the realm that made it. Rust takes that document
  from the caller, and a handle works only in its document (a `TypeError` in another one). The target can be an
  element of another document of the same origin (a frame, or a document of `DOMParser`): the animation has its
  timing and its events, and it shows nothing there. `document.getAnimations()` gives only the animations whose
  target is in the tree of that document.
- *The limits.* A document has at most 65536 animations with an `Animation` object (`MAX_SCRIPT_ANIMATIONS`), and
  an effect has at most 4096 keyframes (`MAX_KEYFRAMES`): a `RangeError` above them. The keyframes that Rust holds
  for an animation of a script count in the Blob budget of the page (section 9), with the part of the foreign
  documents; a `RangeError` without room. These are the declarations. The styles that the cascade makes from the
  keyframes for a target count for the layout limit (section 9, "The layout limit", "The styles of the
  animator"). A call that must read all animations counts them as steps of its task.
- *The incremental update.* A change of an animation asks for a new style of its target (`dom::request_restyle`),
  and `tick` gives the damage as it does for the effects of CSS, so an animation of a paint property runs no
  layout. When a cascade pass changes an animation of CSS whose effect is on another element, the page runs one
  more pass for that element in the same update (`Animator::take_stale`).

Not implemented in the Web Animations API: `ScrollTimeline`, `ViewTimeline`, and the group effects (they are not
defined); effects on the pseudo-elements other than `::before`, `::after`, and `::marker`
(`pseudoElement` keeps its value, and the effect has its timing but shows nothing);
`getKeyframes` of an animation of CSS gives only the keyframes of the rule, without the keyframes that the
specification adds at 0% and at 100%. The API is not in the global scope of a worker.

Not implemented: the special steps of `content-visibility` (it changes as the other discrete properties);
`display` in a keyframe; `animation-timeline`;
interpolation of gradients
(they change at the middle of an animation, and they have a transition only with `allow-discrete`). A length in `em` in a keyframe uses the font
size of the style of the cascade, also when the keyframe sets the font size. A change of an inherited property by
an effect starts a transition of that property on a descendant that has a transition for it, as the specification
says.

## 6. The layout model

### The box tree

`layout::tree` makes one box for each element that has a `display` other than `none`, and one text box for each text node.
It makes anonymous boxes:

- A block container that has block-level children and inline-level children wraps each run of inline-level children in an anonymous block box.
- A block in an inline box splits the inline box into parts (`Builder::split_inline`; CSS 2.2, section 9.2.1.1). The first
  part has the margin, the border, and the padding of the start, and the last part has those of the end
  (`LayoutBox::cut`); with `box-decoration-break: clone` each part has both. A first or last part without content stays
  only if its side has an edge: then it makes a line. An inline box that ends directly after a forced line break ends on the
  line of the break. The page `inline-split.html` of `crates/gloria-ref/tests/chrome` has the cases.
- A table gets the anonymous row groups, rows, and cells that CSS 2.2 section 17.2.1 requires.
- The text of a flex container becomes an anonymous flex item.
- `::before` and `::after` with a `content` list make a box. Each run of text is a text box and each image is a replaced box.
- A list item with a marker gets a marker box. The marker is a shape, text, or an image. With `list-style-position: inside`
  the marker is text or an image at the start of the first line. A marker outside of the line is beside the first line. If
  the item has no line, the marker has a line of its own: the item is then at least one line high (`layout_contents`).
- The builder keeps the counters while it walks the tree (CSS Lists Level 3, section 4): each element applies
  `counter-reset`, then `counter-increment`, then `counter-set`. A counter is in scope for the element that makes it, the
  descendants, and the later siblings with their descendants. `ol`, `ul`, `menu`, and `dir` reset the `list-item` counter
  (`start` and `reversed` of `ol` give the value), a list item increments it, and `value` of `li` sets it.
  The number of a marker is the value of `list-item`. The builder also keeps the depth of the quotation marks.
- A block container with a `::first-letter` style gets an inline box or a float around the first letter of its first
  text, with the punctuation next to the letter. Content that is not text before the letter stops the search.

**The first line.** An element with a `::first-line` style gives it to one block container (`Builder::mark_first_line`): its
own box, or the first box in normal flow in it, and so on, until a box has inline content. A table, a flex container, a grid, and
an inline block end the search. An empty first block has no line, and then no line gets the style. `LayoutBox::line`
has the style of a box on that line, and the text if `text-transform` gives another one. `layout/inline/first.rs` makes
the units of such a paragraph two times: first with the styles of the line, and after the first line again with the
usual styles. `resume` finds the place in the new units: it counts the units that are not text, and then it compares the
offsets of the text. An atomic inline and a float have one layout. The content of the line is in an inline box
with the role `first-line` and without a node; its background and its decorations are those of the line.
`text-wrap-style: balance` does not balance a paragraph whose first line has a style.

A box has a `ComputedStyle`, an optional `NodeId`, a kind, and children.

### The box tree between passes

The page keeps the box tree of the last layout pass (`Core::kept_boxes`). The next pass builds again only the boxes of
the elements that can have other boxes (`tree::update`), and it lays out the full tree.

**The changed nodes.** Two lists give them. `Core::note_box_changes` reads the changes of the tree (`dom::Change`): the
node of an attribute, a text, a value, a slot assignment, or a custom element, the element of a state that the box tree
reads (not the hover, active, or focus state), and the parent of a child that came or went. A change of `class`, `id`,
or `style` gives only new styles. `DomTree::set_style` and `set_pseudo_style` record each element that gets another
style object (`dom::StyleLog::boxes`), also a style with the same values: the boxes hold the style objects, and
`tree::patch_styles` finds a fragment by the address of its style.

**The elements that the builder walks again.** `tree::targets` maps each changed node to an element: a text to its
parent in the flat tree, and a shadow root to its host. An element below an element whose boxes read their descendants
(`::first-letter`, `::first-line`, `select`) gives the outermost such element. A `fieldset` and a ruby container read
the places of their children: their children give them. An element in another such element needs no walk of its own.
`tree::find` finds the box of each element in the tree. The builder walks the element again only if its old box is one
box and its new boxes are one box of the same kind, `display`, and level (`same_place`): then the anonymous boxes around
it stay correct. A part of an inline box with a block in it is not alone. Else the walk is for the element around it in
the flat tree, without `display: contents`, and so on for at most 8 rounds. The walk takes the box of each child
from the old box if the child and its subtree did not change, the child has one box, and the box is not a part of an
inline box (`take_children`); the walk does not go into that child. Some elements read or change the boxes of their
children (`reuses_children`): a shadow host, the elements of `reads_descendants` and `arranges_children`, and the form
controls, `details`, `legend`, and the media elements. A box with content from other elements in it (`outside`: a first
letter or a first line, also of the old style) gives no child box either. Their walk builds all boxes again. A child
that came from another place is a changed node too, because the tree forgets the changes in its subtree. The new box
takes the place of the old one; then `outside` of the boxes on the path and the `order` of all boxes are new, and the records of the styles without an
element of the old boxes go away (`sweep`).

**The tree from nothing.** The pass builds the tree from nothing in these cases, and then it does not keep a tree whose
build found one of the first five:

| Case | Reason |
|---|---|
| A counter or a quotation mark shows (`Builder::read_counter`) | The text depends on all elements before the box |
| An element is in the top layer | Its boxes are not at its place in the tree |
| A box has a writing mode that is not `horizontal-tb` (`modes`) | The boxes have copies of the styles |
| The style sheets have an anchor function | The boxes of the anchors have two parents (`share`) |
| The stack guard stopped the walk, or a new walk goes deeper than the last build | The tree would be different |
| The root element or the document changed, `lang` changed, the list of changes is not known | Each box can be different |
| A full pass of the cascade, a new viewport or device, new fonts, a new image, a scroll bar that takes space, other rules or another base URL | The same as for the kept intrinsic widths |
| More than 256 elements to walk, or more than 4096 new style objects | A build from nothing costs less |

**The memory.** Each box holds the bytes of the computed styles of its element (`LayoutBox::held`), and each record of a
style without an element holds its bytes (`Derived::bytes`). They give the bytes back to the meter when they go away. A
layout pass counts the kept tree in its meter, and `Core::boxes_charge` holds its bytes after the pass. A refused pass
drops the tree. The nodes keep the computed styles, so each style of an element must have an owner in the count after each
pass:

- An element without a box of its own (`display: none`, `display: contents`) has a style too. The box of the nearest
  element around it that has a box holds its bytes (`Builder::pending`). Each change of such an element builds the boxes of
  that element again, so the count follows. The root box holds the bytes that no other box holds. If the root element has
  no box, there is no tree, and the bytes are in the charge of the results (`Core::layout_charge`).
- The builder makes and drops the box of some elements (an annotation container of ruby, for example). A box that goes
  away in the walk of an element leaves the bytes of its styles in the count (`styles_stay` in `tree.rs`), and the box
  of that element holds them.
- A tree that the page does not keep goes away before the count of the pass ends. Its boxes leave the bytes of the
  styles in the count (`Boxes::end`), and the charge of the results holds them until the next pass builds the tree from
  nothing.

New code that drops a box of an element outside of the walk, and that does not build the boxes of the element again,
drops it in `styles_stay` and gives the bytes to another owner. A debug build compares the bytes of all styles that a
build from nothing counted with the bytes that its boxes hold. The cases of `crates/gloria/tests/layout_memory.rs` add
elements in many tasks: without an owner, the limit does not see the styles of the earlier tasks. The tree is not a root of the collector: `Page::forget_removed_nodes` takes the nodes that left the
document out of the boxes. A new document drops the tree.

**The check.** `Page::check_incremental` brings the kept tree up to date and compares it with a build of the styles of the
update from nothing (`tree::compare`), and the bytes of each tree with the count of the page. The tree of the page is
not the reference: after a change without a layout it waits for the next pass. The cases of `the_kept_box_tree` in
`crates/gloria/tests/incremental.rs` have each kind of box that depends on other elements, and
`the_kept_boxes_of_children` changes the element around children that the walk takes.

### The fragment tree

Layout returns fragments. A fragment has a border box rectangle. The position is relative to the border box of the parent fragment.
One inline box can make more than one fragment (one for each line), and one block box in a multi-column container
can make one fragment for each column ("Multi-column layout").
A fragment is one of: box, line, text, replaced content (image, form control), list marker.
A layout tree dump prints the fragment tree. The tests compare this text.

A container can lay out one child more than one time: a flex container lays out a column item for its content
height and then for its used size, and a stretched item of a row or of a grid area has a second layout.
`LayoutCx::layout_box` keeps its results for one layout pass. The key is the box, the content-box width, the
containing block, the height (`BoxHeight`), and the mode (and, for a subgrid, the tracks that it got from its parent). The table stores a result at the second layout with the same
key, so a box with one layout makes no copy of its fragment. A grid item that can get a second layout with the
height of its row (it has a percentage height, or it stretches and shares the row with another item or is in a grid
with a definite height or a grid that can get a second layout) is an exception: the boxes that
it lays out store their results at the first layout (`LayoutCx::layout_box_keeping`), so that its second layout
gets them without a layout. Without the table, the time for nested containers
grows exponentially with the depth. `tests/layout_time.rs` has 40 nested levels of each layout mode. It does not measure time: it compares the number of
the fragments of boxes that the layout makes (`gloria::work::boxes`) for 6 levels and for 12 levels.
The layout has three modes: the usual one, a layout that only measures (it does not record the positioned boxes),
and a layout for an intrinsic width (in addition, the inline content does not place its floats).

### The intrinsic widths between passes

A table, a flex container, and a grid ask for the intrinsic widths of their children in each layout pass. The page
keeps the results of `LayoutCx::intrinsic_in` for the next pass (`layout/kept.rs`; `Core::widths`). The key is the
element, the kind of the box, the definite height, and the state of the layout around the box that the result reads
(`LayoutCx::context`: in an item, the base of the percentage heights, and the state of a cell). A result that did not
read that state is the result for each state (`ANY_CONTEXT`; `LayoutCx::read_context` records a read). The table of
one pass has the same key, so a result does not depend on the order of the questions. Only a block, a flex container, a grid,
a table, a cell, a caption, and an orthogonal box in a horizontal flow have an entry; the root box, a box without
an element, and a part of a cut box do not.

| Input of a width | What the page does |
|---|---|
| A change of the tree, of an attribute, of a text, or of a value | The entries of the node and of its ancestors in the composed tree and in the flat tree go away (`Core::forget_kept`). An inserted node and a shadow host with other assigned nodes lose the entries of their subtrees too. A change of `lang` clears the table. A change of the hover, active, or focus state only does not remove an entry |
| A new style of an element in a layout property, or any new style of its pseudo-elements | `DomTree::set_style` and `set_pseudo_style` record the element (`dom::StyleLog`); the next layout pass removes the entries of the element and of its ancestors. More than 4096 such elements clear the table |
| The viewport, the device, the quirks mode, the direction of the document, the loaded fonts | A change clears the table (`page::KeptFacts`) |
| A new image, a font rule, a font of a script, a video size, a scroll bar that takes space | The table is cleared |
| A counter, a quotation mark, the text of a marker from a counter, `::first-letter`, `::first-line`, a copy for `position-try-fallbacks` | The box and the boxes around it have no entry (`LayoutBox::outside`, `tree::mark_outside`) |
| Anchor positioning | A box that it places, and a box with an anchor function, have no entry. An intrinsic width does not lay out the absolutely positioned boxes that read the places of anchors |
| The tracks of a subgrid, a shape image, the trim of a box around the box, the places of anchors, the stack guard | The result stays only for the pass (`LayoutCx::unkept`, `guard::stops`) |

The table counts in the layout limit: the layout pass counts its bytes in the meter, and `Core::kept_charge` holds
them after the pass. A refused pass clears the table. The table is not a root of the collector:
`Page::forget_removed_nodes` removes the entries of the nodes that left the document.

### Block layout

- A block formatting context (BFC) places block-level boxes from top to bottom.
- Margins collapse as in CSS 2.2 section 8.3.1: siblings, parent with first child, parent with last child, and an empty block with itself.
  The margins of the root element do not collapse.
  The top margin of a box is known before the layout of its content: a function reads the styles of the first-child chain.
- These boxes make a new BFC: the root, floats, absolutely positioned boxes, inline-blocks, table cells, table captions,
  flex items, boxes with `overflow` other than `visible`, multi-column containers, and boxes with `column-span: all`.
- Widths follow CSS 2.2 section 10.3. Heights follow section 10.6. `box-sizing`, `min-*`, and `max-*` apply.

### Floats

- Each BFC has a float context: the list of the margin boxes of its floats.
- A float goes as high and as far to its side as the rules of section 9.5.1 permit.
- A line box becomes shorter next to a float, or next to its `shape-outside` ("Masks and shapes"). A box that makes a new BFC goes next to the floats or below them.
- `clear` moves a box below the floats. The height of a BFC root includes its floats.
  A `br` element with `clear` (the property or the attribute of HTML) moves the next line below the floats.
- The max-content width of a block container has its floats (`float::FloatRun`): the floats in a row add their
  widths, and the line or the box with a BFC after them goes next to them. A float or a box with `clear` starts a
  new row. The min-content width is the widest of the floats and of the words.
- The min-content and the max-content widths of inline content come from one list of its units, without lines
  (`layout/inline/intrinsic.rs`): the function breaks the lines at the width 0 and at an infinite width with the
  line breaker of `layout_inline` ("Inline layout"), and it adds the widths of each line as `build_line` does. An
  atomic inline gets a second layout only if its max-content width is not its min-content width. Floats, tabs, soft
  hyphens, ruby, `::first-line`, cloned inline boxes, hanging punctuation, `text-autospace`, and the spaces of
  `break-spaces` need more rules for the widths of a line: such content gets a layout of its lines at the width 0 and
  one at an infinite width. Content with the breaks of `overflow-wrap: anywhere` gets only the layout at the width 0.
  A change of the widths of a line in `build_line` changes `line_width` of the module too.

### Inline layout

- An inline formatting context has a list of items: text, the start and the end of an inline box, atomic inlines
  (inline-block, replaced element, form control), forced breaks, floats, and the places of absolutely positioned boxes.
- White space is collapsed or kept as `white-space-collapse` says, and `text-wrap-mode` says if the lines wrap
  (CSS Text 4, section 3). `white-space` is the shorthand of the two, and `text-wrap` is the shorthand of
  `text-wrap-mode` and `text-wrap-style`. `layout::linebreak::SpaceMode` has the four facts that the layout reads.

  | `white-space-collapse` | spaces | line feeds | `white-space` with `wrap` | with `nowrap` |
  |---|---|---|---|---|
  | `collapse` | collapse | are spaces | `normal` | `nowrap` |
  | `preserve` | stay | break the line | `pre-wrap` | `pre` |
  | `preserve-breaks` | collapse | break the line | `pre-line` | |
  | `preserve-spaces` | stay | are spaces | | |
  | `break-spaces` | stay, see below | break the line | `break-spaces` | |

- `break-spaces`: each preserved space is a unit of its own (`Unit::Space` with `solid`). It takes room on its
  line, so it does not stay after the end of a line that is full, and a line can break after each space, also
  between two spaces. A line does not break between a word and the first space after it. The spaces are in the
  min-content width. With `text-wrap-mode: nowrap` the value is `preserve`.
- The preserved spaces and tabs at the end of a line that can wrap hang (CSS Text 4, section 4.3.2, phase II;
  `build_line` in `layout/inline.rs`, `TextLayout::new` in `input/text.rs` for a `textarea`; tests:
  `tests/hanging_spaces.rs`, `tests/pages/hanging-spaces.html`):
  - At a soft line break they always hang: they have no part in the alignment, in the justification, and in the
    width of the content. Before a forced line break and at the end of the block they hang only if they do not fit,
    so the max-content width has them, and the min-content width does not have them.
  - The space of `pre` (the lines do not wrap) and of `break-spaces` does not hang. A border or a padding between a
    space and the end of the line stops the hanging.
  - The spaces take the room between the text and the end of the line, and no more (the specification permits this).
    Thus they are not overflow. Spaces that do not have their full width are a text fragment of their own, and a
    caret or a selection in them is at the end of the line (`TextLeaf::scaled` in `editing/geom.rs`).
  - Not done: U+3000 and the other space separators do not hang in the inline layout. U+3000 hangs in a `textarea`.
- `text-autospace: normal` (CSS Text 4, section 8.1; `layout/inline/autospace.rs`): one eighth of the font size is between an
  ideograph and a letter or a digit of another script. The space is `Unit::Soft`, and it goes away at the end of a line. The
  initial value is `no-autospace`, as in Chrome. There is no space between the base of a ruby and the text after it.
- `baseline-source` (CSS Inline 3, section 4.2.1): a box in a line gives its first or its last baseline. Each layout mode
  records the last one in `BoxFrag::end_baseline`. `vertical-align` is its shorthand: it sets the initial value.
  Limit: a block container whose last child is a flex container gives its first baseline.
- `initial-letter` (CSS Inline 3, section 7) has an effect on `::first-letter` only, as in Chrome. The cascade calculates the font
  size and the line height from the metrics of the two fonts (`InitialBox`): the capital goes from the top of the capitals of
  the first line to the baseline of the last line. The box is a float (`DerivedPart::Initial` of `layout/tree.rs`) with the
  height of its lines. With `raise` or with a smaller number of lines, the first line of the block starts lower.
  The tests are `crates/gloria/tests/text_lines.rs` and `initial-letter.html` of `crates/gloria-ref/tests/chrome`. The differences
  from Chrome: `getClientRects` of a range gives the rectangle of the large letter (Chrome gives the small one), a word that is wider
  than the room next to the letter goes below the letter, and a block formatting context is as high as the letter.
- `text-wrap-style: balance` (CSS Text 4, section 5.2; `balanced_widths` in `layout/inline.rs`; tests:
  `tests/text_balance.rs`, `tests/pages/text-balance.html`, and `text-wrap-balance.html` of
  `crates/gloria-ref/tests/chrome`, with 400 random paragraphs): the lines of a paragraph have about the same width.
  A forced line break ends a paragraph, and each paragraph is balanced alone. The rules are the rules of Chrome.
  - The limit is 6 lines (`kMaxLinesForBalance` of Chrome): a paragraph with more lines has the lines of `auto`.
  - First the score of `pretty` (below) selects the breaks, with two differences: the last line scores the square of
    its free space as the other lines do, and the score applies to each paragraph, also if its last line is long.
  - If the score does not apply, the layout finds the smallest width with which the paragraph has the number of
    lines that it has in the full width, and it breaks the lines in that width. The score does not apply to content
    with a cloned inline box, with fewer than three or more than 1000 break opportunities (`SCORE_BREAKS`; Chrome
    has no upper limit), or with the content that `pretty` does not score, and if its result has another number of
    lines. The search is the bisection of Chrome (`ParagraphLineBreaker`): units of 1/64 pixel, a start at 80 percent
    of the average width of the lines, and a precision of one pixel. Each try reads the parts of the paragraph one time (`count_lines`), and it stops at the
    line after the last one. `gloria::work::items_done` counts the parts. `count_lines` breaks the lines with the
    line breaker of the loop of `layout_inline` (see below).
  - The box and the alignment keep the full width.
  - The lines are the lines of `auto` also if a float is next to the paragraph, below its first line, or in it, and
    if a word is wider than the line. The min-content and the max-content widths do not read the property. The
    lines of a text control are not balanced.
- `text-wrap-style: pretty` (CSS Text 4, section 5.2; `pretty_widths` in `layout/inline.rs`; tests:
  `text-wrap-pretty.html` of `crates/gloria-ref/tests/chrome`, with 400 random paragraphs) has the rules of Chrome
  (`ScoreLineBreaker` of Blink), so a page has the lines that it has in Chrome:
  - Only the last lines of a paragraph change: the first line from which the paragraph ends in at most 4 lines starts
    them. They change only if the last line of `auto` has one word and is shorter than a third of its room, and if
    these lines have three break opportunities at least.
  - The breaks have the lowest score. A line other than the last one scores the square of its free space. Each line
    costs `4 * width * font size` (zero for justified text), and the break before the last word costs 10000, and
    four times that for the last line. The search is the one of Chrome, with its order, its pruning, and `f32`
    numbers, so equal scores select the same breaks. The end of a line in the score is the end of its text: the end
    edges of the inline boxes that close at the end of a line do not count. The start edges of the inline boxes that
    open at the start of a line count. The result must have the number of lines of `auto`.
  - The layout gives each changed line the width of its content as a limit, so the loop of `layout_inline` breaks it
    at the selected place. The end edges of the inline boxes that close at the end of such a line can be outside of the
    line box, as in Chrome. The box and the alignment keep the full width.
  - The lines are the lines of `auto` next to a float, with a `::first-line` style, with a cloned inline box in the
    content (as in Chrome), and with a tab, a soft hyphen, a ruby, hanging punctuation, `text-autospace`,
    `break-spaces`, or more than 1000 break opportunities in the last lines.
- `text-wrap-style: stable` is the layout of `auto`: the page does not keep the lines before a caret.
- The end edges of the inline boxes that close right after a word are on the line of the word, so they must fit there
  (`closing_edges`; tests: `text-wrap-auto.html` of `crates/gloria-ref/tests/chrome`).
- An inline box with `box-decoration-break: clone` has its start edge again at the start of each line after its first
  line, and its end edge takes room only on the line where the box closes, as in Chrome: the end edge of a part before
  a line break does not have to fit (tests: `box-decoration-clone.html` and `text-wrap-pretty-clone.html` of
  `crates/gloria-ref/tests/chrome`).
- The line breaker (`layout/inline/breaker.rs`) has the decisions of the line breaks. Three loops use it: the loop of
  `layout_inline`, `count_lines` (for `balance` and `pretty`), and `intrinsic::lines` (the intrinsic widths).
  `Breaker::new` starts a line: the indent (`text_indent`, with `hanging` and `each-line`), the room of the cloned
  inline boxes that are open, and the mark of `hanging-punctuation` at the start of the first line. `Breaker::step`
  reads one unit. It adds the room of the unit, it records the last place where the line can end, and it says if the
  line ends before the unit. It has the edges of the inline boxes (`closing_edges`), the tabs (`tab_width`), the
  spaces of `break-spaces`, the hyphen of a soft hyphen, the marks of `hanging-punctuation` at the end of a line, the
  space of `text-autospace`, and the ruby pairs. A new rule for a break goes there, not into a loop.
  - The loops keep their own cases. A forced line break and a float go to the loop before `step`. The loop of
    `layout_inline` places the floats (`FloatCtx::line_band` gives the room of the line), and it gets a unit that does
    not fit and has no place to end before it (`Step::Over`): it moves the line below a float or cuts a word for
    `overflow-wrap`. `count_lines` stops at a float. A `::first-line` style changes the units, not the rules: the loop
    of `layout_inline` makes new units after the first line, and the other two do not read such content.
  - `pretty_widths` reads a paragraph in one line with its own rules: it keeps the lines of `auto` for content with a
    tab, a soft hyphen, a ruby, a cloned inline box, hanging punctuation, `text-autospace`, or `break-spaces`, and its
    number of lines must be the number of `count_lines`.
- Break opportunities come from the Unicode Line Breaking Algorithm: `crate::linebreak` is UAX 14 of Unicode 17.0.0
  with the rules LB2 to LB31. The tailorable rules have their default behavior: the rules for numbers (LB25), for
  the clusters of the Brahmic scripts (LB28a), for emoji and regional indicators (LB30a, LB30b), and for quotation
  marks next to East Asian characters (LB15a, LB15b, LB19a). `scripts/gen-linebreak-tables.py` writes the table from
  the files of `scripts/get-ucd.sh`: the Line_Break class of each character after rule LB1, East_Asian_Width for the
  quotation rules, and the parts of some classes that one rule reads (General_Category Pi and Pf of a quotation mark,
  the dotted circle, an Extended_Pictographic code point that is not assigned). One character is one byte.
  `tests/linebreak_conformance.rs` runs `LineBreakTest.txt` of the UCD; all 19338 tests pass. The algorithm is one
  loop with a context of a fixed size, not recursion.
- There is no dictionary. The characters of the class SA (Thai, Lao, Khmer, Myanmar) are letters (rule LB1): a run of
  them breaks only at its spaces and at U+200B. `hyphens: auto` is `manual`, and `CSS.supports` is false for it.
- The layout collects the text of an inline formatting context after the white space processing and gives it to
  the algorithm in one piece (`layout::linebreak::Finder`), so a break opportunity follows the text, not the
  elements: the boundary of an inline box does not make an opportunity and does not remove one. A collapsed space
  is one U+0020. A forced line break ends the text. An atomic inline ends it too: a line can break before and after
  an atomic inline, also next to a character that forbids a break (U+00A0 too), but not next to a character of the
  classes GL (other than U+00A0), WJ, and ZWJ (CSS Text 3, section 5.1). A character of the classes BK and NL
  (U+000B, U+0085, U+2028, U+2029) forces a line break with each `white-space`.
  A word is the text between two opportunities; the min-content width reads the same words.
- `white-space` decides if a line can break at an opportunity: the text of a character decides for the place
  before it, and the text of a space decides for the place after that space.
- The properties change the class of a character before the algorithm runs (`layout::linebreak::Tailor`; CSS Text 3,
  sections 5.2 and 5.3):
  - `word-break: break-all`: a letter or a digit (AL, HL, NU) is an ideograph (ID). `keep-all`: no opportunity
    between two typographic letter units (letters, digits, ideographs, and their marks). `break-word` is `normal` with
    `overflow-wrap: anywhere`.
  - `line-break: strict`: a small kana or a prolonged sound mark (CJ) is NS, so it does not start a line. The other
    values: it is ID. `auto` is `normal`.
  - `line-break: normal` and `loose`, if the content language is Chinese or Japanese: an opportunity is before
    U+301C and U+30A0.
  - `line-break: loose`: an opportunity is before an iteration mark (U+3005, U+303B, U+309D, U+309E, U+30FD, U+30FE),
    between two inseparable characters (IN), and before U+2010 and U+2013 after an ideograph. If the content
    language is Chinese or Japanese: also before the centered punctuation marks (U+30FB, U+FF1A, U+FF1B, U+FF65,
    U+203C, U+2047 to U+2049, U+FF01, U+FF1F), before a suffix, and after a prefix (PO and PR with East_Asian_Width
    A, F, or W). The layout gives these characters the class ID.
  - `line-break: anywhere`: each character is ID, but the classes that join characters to one typographic character
    unit stay (combining marks, emoji modifiers, regional indicators, Hangul jamo, the Brahmic classes).
  - The content language is the nearest `lang` attribute in the flat tree. It is Chinese or Japanese if the value
    starts with `zh` or `ja`. The box tree reads it only for a text with a character that depends on it.
- `hyphens: manual` (and `auto`): U+00AD is a break opportunity (class BA). It is never drawn. If a line ends after
  it, the word shows the text of `hyphenate-character` at its end (`auto` is U+002D), and the hyphen must fit on the line if the line has another place to end.
  The min-content width has the hyphen. `hyphens: none`: U+00AD is not an opportunity.
- `overflow-wrap: anywhere` and `break-word` permit a break between two typographic character units when a word is
  longer than the line and the line has no other place to end. A combining mark, an emoji modifier, and the two sides
  of U+200D do not separate. `anywhere` gives these breaks to the min-content width, and `break-word` does not.
- Not done: `white-space-trim`, `word-break: auto-phrase`, and the hyphens of `text-wrap-style: pretty` (Gloria has no `hyphens: auto`).
- A `textarea` breaks its lines at the same opportunities (`layout::linebreak::plain_breaks`, `input::text::wrap`):
  each paragraph of its value goes through the algorithm with the tailoring of `word-break`, `line-break`, and
  `hyphens` of the control. The white space is preserved, and the spaces at the end of a line stay on that line and hang.
  With `overflow-wrap` other than `normal` (the style of the user agent has `break-word`), a word that is wider
  than the box breaks between two clusters. A line of a text control is a byte range of the value, so the
  caret, the selection, and the hit test read the same lines. The place after the last character of a line
  that ends at an opportunity is the start of the next line: the End key stops before that character.

**Tabs, alignment, and the indent.**

- A preserved tab is a unit and a text fragment of its own (`linebreak::TAB`). The line that it is on gives it its
  width (`breaker::tab_width`): it ends at the next tab stop. The stops start at the start edge of the content of the
  block container, and their distance is `tab-size`: a length, or a number of spaces with their `letter-spacing` and
  `word-spacing`. A tab that would be narrower than one half of a `0` goes to the stop after that. No text item
  has a tab. A tab has the level of its paragraph (UAX 9, rule L1).
- `text-align-last` aligns the last line and each line before a forced line break.
- `text-justify`: `auto` gives space to the spaces and to each ideograph, kana, and hangul character, `inter-word`
  only to the spaces, and `inter-character` to each character. The space after a character is `TextFrag::spread`,
  and the display list has it in `letter_spacing`. The content before a tab keeps its width.
- `text-indent` has `hanging` (the indent is on all other lines) and `each-line` (also after a forced line break).
- `text-transform` has `full-width` and `full-size-kana` (`layout/kana.rs`).
- Not done: the tab stops of a text control (a tab has the width that the font gives it), and
  `text-align: justify-all`. The last one does not parse.

**`hanging-punctuation`** (`layout/inline/hanging.rs`; CSS Text 3, section 9.2). A mark at the edge of a line is outside
of the line box: it does not count for the line breaks, for the alignment, for the justification, and for the intrinsic
widths. `first` is an opening bracket or a quote at the start of the first line of a block container, and `last` is a
closing one at the end of its last line. `force-end` is a stop or a comma at the end of each line, and `allow-end` only
if it does not fit. One mark hangs at each edge. A border, a padding, or a margin of an inline box between the mark and
the edge stops it. Chrome does not have the property, so the tests follow the text of the standard. A mark that hangs
counts for the scrollable overflow of the box. The property has no effect in a text control.

**`text-box-trim`** (`layout/trim.rs`; CSS Inline 3, section 5). The first line of a block container with
`text-box-trim: trim-start` has no space above its text, and the last line with `trim-end` has no space below it.
`trim-both` is both. `text-box-edge` (inherited) says where the text starts and ends: the ascent and the descent of the
font (`auto` and `text`), the height of the capital letters (`cap`, `TextHost::cap_height`), the x-height (`ex`), or
the baseline (`alphabetic`). The shorthand is `text-box`.

- `layout_inline` moves the first line up with its floats and its positioned boxes, and it makes the content shorter
  after the last line. The distance is from the baseline of the line to the edge in the style of the block container, so a
  high image or a large `line-height` on the line can overflow the box.
- The trim of a container goes to its first and to its last child in normal flow, if that child is a block container
  without a border and a padding at that edge (`LayoutCx::trim`). The edge is the one of the block with the line. A child
  without lines ends the search. The trim of a container is in the key of `layout_box`.
- The trim of an inline box changes the height of its content area (its background and its border), not the line.
- It has no effect on a flex container, a grid, a table, and a `fieldset`.
- The results are the results of Chrome (`crates/gloria-ref/tests/chrome/text-box.html`). Not done: a multi-column
  container trims only its first and its last column, and the balanced height has the space below the last line.

**`line-clamp`** (`layout/clamp.rs`; CSS Overflow 4, section 5). `display: -webkit-box` with
`-webkit-box-orient: vertical` and a `-webkit-line-clamp` is a block container that makes a formatting context (the
cascade gives it `flow-root`, as Chrome does). The standard `line-clamp` does the same for each block container.
After the layout of the content, `clamp::apply` finds the line with the number, also in the blocks that share the
formatting context. If content with a height is after the line, the boxes end after the line, and the line gets an
ellipsis (`inline::put_ellipsis`). The margins after the line go away, and a float does not make the box higher.
The lines after the clamp stay for `-webkit-line-clamp`: they overflow the box, and `overflow: hidden` hides them.
`line-clamp` removes them. Without a clamp, `-webkit-box` is a flex container with one axis.
A line in a float, a flex container, a table, or another formatting context does not count.
`line-clamp` with a string or with `no-ellipsis` does not parse. The tests are `crates/gloria/tests/text_props.rs`.
  A `textarea` with `white-space: pre` or `nowrap`, or with `wrap=off`, does not wrap its lines. A text control reads
  nothing more of `white-space`, and a soft hyphen shows no hyphen.
  The tests are in `crates/gloria/tests/interaction_edit.rs`.
  The tests are `crates/gloria/tests/linebreak_layout.rs`, the unit tests of the two modules, and
  `crates/gloria-ref/pages/linebreak.html`.
- The Text interface measures each word. The measurements are cached for one layout.
- For the max-content width of the container, an atomic inline has its own max-content width. For the
  min-content width, it has its min-content width.
  For the max-content width, a percentage in `max-width` of an image is `none` (CSS Sizing 3, section 5.2.1).
- The height of a line box comes from `line-height` and `vertical-align` (CSS 2.2 section 10.8).
  The numbers are those of Chrome (the page `line-metrics.html` of `crates/gloria-ref/tests/chrome`):
  - The ascent, the descent, and the gap of a font are whole device pixels (`ComputedStyle::line_metrics`), and the space
    that `line-height` puts above the text too (`ComputedStyle::leading_above`). The space below has the rest. A line
    height is in units of 1/64 pixel (`layout_unit`). The canvas and SVG read the exact metrics.
  - `sub` goes down by 1/5 of the font size of the parent and one device pixel, and `super` goes up by 1/3 and one.
  - An inline box with `top`, `bottom`, `text-top`, or `text-bottom` goes to its edge with all its content
    (`inline::Subtree`). The highest box with `top` or `bottom` makes the line higher, and the others go to the edges after
    it. A box in such a box goes to an edge of that box, not of the line.
  - A check box and a radio button have their baseline at the border box, not at the margin box.
- `text-align`: `left`, `right`, `center`, `justify`, `start`, `end`.
- `text-overflow: ellipsis`: if the content of a line is wider than the line and `overflow-x` of the block
  container is not `visible`, the end of the content goes away and U+2026 comes after it. A text fragment keeps the
  characters that fit, and an atomic inline that does not fit goes away. The first character of the line always
  stays. The ellipsis has the style of the block container. With `text-overflow: "…"` the string of the page (its first 512
  characters) is in the place of U+2026. The text of a text control has no ellipsis. `scrollWidth` has the full width of
  the content (`BoxFrag::flow_end`): scripts compare it with `clientWidth` to know if the text has an ellipsis.
  The content of a paragraph from right to left overflows at the left: there the left part of the content goes
  away, and the ellipsis is at the left end of the line. The cut is visual: a text fragment loses the characters
  on the side of the cut, which are its last characters if the fragment and the cut have the same direction, and
  its first characters if not (Latin text in a paragraph from right to left loses its start).
- Bidirectional text: `crate::bidi` is the Unicode Bidirectional Algorithm (UAX 9, Unicode 17.0.0) with all rules
  (P2 and P3, X1 to X10, W1 to W7, N0 to N2, I1 and I2, L1 and L2). `scripts/gen-bidi-tables.py` writes its tables from
  the files of `scripts/get-ucd.sh`. `tests/bidi_conformance.rs` runs `BidiTest.txt` and `BidiCharacterTest.txt`
  of the UCD; all cases pass. The algorithm uses loops and stacks of fixed depth, not recursion.
- Inline layout runs the algorithm on each paragraph of an inline formatting context. A forced break ends a
  paragraph. The base level comes from `direction` of the block container, or from the first strong character for
  `unicode-bidi: plaintext`. An inline box adds the controls of CSS Writing Modes 3, section 2.4.2 (`embed`,
  `isolate`, `bidi-override`, `isolate-override`, `plaintext`). An atomic inline is U+FFFC.
  The layout does not run the algorithm if no character of the context is from right to left and no box has
  `direction: rtl` with a `unicode-bidi` other than `normal`: such a layout is the same as before.
- A word with two levels becomes two units, and each part is measured. The line breaker works in logical order.
  For each line, rule L1 sets the level of the trailing white space, and rule L2 puts the leaves of the line in visual
  order. An inline box gets one fragment for each sequence of its leaves that are next to each other in visual order.
  The start edge (margin, border, padding) of a box is on the fragment with its first content in logical order, and
  the end edge on the fragment with its last. The start edge of a box with `direction: rtl` is its right edge.
- `text-align: start` and `end`, `text-align-last: auto` with `justify`, and `text-indent` follow the direction of the paragraph.
- A text fragment and a text item have one level. `rtl` is true for an odd level: the text is in logical order, and the
  host draws it from right to left (section 7, "The display list").
- A text control lays out its value with the same algorithm (`input::text::visual_runs`), and its alignment
  follows `direction`. The caret moves in logical order: the arrow keys move to the next or the previous character in
  the string, not to the left or to the right on the screen.
- A box with `direction: rtl`: the flex row starts at the right; the cross axis of a flex column starts at the right;
  the first column of a grid, of a table, and of a multi-column container is at the right; `justify-self: start` is the right side of a grid area;
  a block box whose margins are over-constrained gives the free space to its left margin; the list marker is at the right
  of the list item; the content of a scroll container overflows to the left ("Overflow and scrolling").
- An absolutely positioned box in a containing block with `direction: rtl` (CSS 2.2, section 10.3.7): if `left`,
  `width`, and `right` do not agree, `left` is ignored; a box with two `auto` margins that is too wide overflows
  at the left. If `left` and `right` are `auto`, the box is at its static position, and the direction of the
  block that has the static position decides the side: in a block from right to left, the right margin edge of
  the box is at the right edge of the content, or at the place in the line where the box is in logical order
  (`AbsPending::anchor`). The grid area of an
  absolutely positioned child of a grid from right to left counts its column lines from the right.
- The initial containing block has the principal direction of the document ("Overflow and scrolling"): a root
  element that is narrower than the viewport is at the right, and the rules above apply to the boxes whose
  containing block is the viewport.
- The symbols of list markers (`disc`, `circle`, `square`, `disclosure-open`, `disclosure-closed`) have the sizes and the
  places of Chrome (`layout/marker.rs`; tests: `tests/list_markers.rs`). They come from the ascent of the font in whole device
  pixels. The page paints them: no font needs a glyph. A disclosure symbol is a triangle that points to the block end (open)
  or to the inline end (closed). A symbol in the line is a box (`Control::Symbol`) with the margins of Chrome. A marker with
  text has its full text with the suffix, and an image has a space of 7 device pixels.
- The text of a list marker outside of the list item is one paragraph with the direction of the marker
  (`inline::marker_runs`): each run of one level is a text fragment, and the fragments are in visual order. The
  marker `1.` of a list from right to left shows as `.1`. A marker in the line is text of the line.
- A box with `position: relative` and with `left` and `right`: `right` wins if the containing block is from
  right to left (CSS 2.2, section 9.4.3). A float and a spanner of a multi-column container use `left`.
- Not done for `rtl`: the caret of a text control moves in logical order, not in visual order (the caret of the
  selection of a document and `Selection.modify` with `left` and `right` are visual, section 7).
  The tests are `crates/gloria/tests/bidi_layout.rs`, `tests/rtl_scroll.rs`, `tests/pages/rtl-*.html`, and
  `crates/gloria-ref/pages/bidi.html`.

### The alignment keywords

One type has the values of the six properties of CSS Box Alignment: `style::align::Alignment`, a keyword with `safe`,
`unsafe`, or `legacy`. The layout reads the keyword with these rules. They are the rules of Chrome
(`crates/gloria-ref/tests/chrome/alignment.html`).

- `start` and `end` are sides of the container. `flex-start` and `flex-end` are sides of the flex container, so
  `wrap-reverse` and the reverse directions change them; a grid has no difference between the two. The computed value
  has the names `flow-start` and `flow-end`. `self-start` and `self-end` are sides of the item.
- `left` and `right` are values of the inline axis only. In a column flex container they are `start`.
- With `safe`, an item that is larger than its space is at `start`. Without a keyword it overflows on the two sides.
  `space-around` and `space-evenly` without free space are `start`, and `space-between` is `flow-start`.
- `last baseline` aligns the last baselines of the items of a line or of a row, and puts the group at the end.
- `align-content` has no effect on a block container.

### Flex layout

The algorithm of CSS Flexible Box Layout Level 1 section 9, in full: `order`, flex base sizes, hypothetical main sizes,
line collection, the resolution of flexible lengths with the freeze loop, cross sizes, `align-content`, `justify-content`,
`align-items` and `align-self` (also `baseline`, as `flex-start` for column containers), `auto` margins, `gap`, the reverse directions,
and `wrap-reverse`. The tests are `tests/flex_sizes.rs` and `crates/gloria-ref/tests/flex_grid.rs`; their expected
values are the values of Chrome. The second test reads `flex_grid_cases.txt`: the HTML of 297 cases and the rectangles
that Chrome gives to their elements. `flex_grid.py` writes the rectangles with headless Chrome.

- **The automatic minimum size** (`min-width: auto`, section 4.5) is the content size suggestion, clamped by the specified size.
- **An item with a ratio** (a replaced element, or a box with `aspect-ratio`; `LayoutCx::ratio`). If its cross size is
  definite (`flex::item_cross`: a size of the style, or the stretch in the one line of a container with a definite
  cross size), the ratio gives its flex base size and its automatic minimum size (`flex::transferred`). Thus an image of
  100 by 50 pixels in a row with the height 30 is 60 pixels wide.
- **A container that shrinks to fit** (`flex::intrinsic`, section 9.9). An item gives its min-content and max-content
  contributions. A flex basis that is a length limits them, as in Chrome: an item that cannot grow has not more than its
  hypothetical size, and an item that cannot shrink has not less.
- **Definite and indefinite heights** (section 9.8). `layout_box` gets a `BoxHeight`. `Fixed` is a height that the
  caller decided and that the percentages in the content read: the stretch, and the main size of an item in a column if
  the container has a definite height or the item has a definite flex basis. `Loose` is the main size of an item in
  another column: the percentages in the content are `auto`. `Content` is the height of the content without the
  `height` of the style: the content size suggestion of an item in a column. `Style` is each other box.
- **The second layout.** An item that stretches has a second layout with its definite height, also if the height does
  not change, when its content reads the height (`LayoutCx::reads_height`: a percentage on the block axis, or an item
  with a ratio in a flex container). The intrinsic width of a box reads its height too, for an image with
  `height: 100%` (`LayoutCx::intrinsic_in`).

The differences from Chrome that the comparison found, and the reason for each one:

- `align-items: baseline` in a column is `flex-start`, as in the standard. Chrome aligns the left margins of the items.
- The intrinsic width of a column container with `flex-wrap: wrap` and a definite height is the width of one line
  of items, not the sum of its lines: the standard gives this size as an algorithm that needs a layout for each width.
- `flex-basis: content` is `max-content`. An `input` with `type=checkbox` does not stretch.
- A box with `aspect-ratio` and a percentage height without a base grows with its content, as with `height: auto`.
  Chrome does not let it grow.
- `justify-self` and `justify-items` have no effect on a block box in normal flow (CSS Box Alignment 3, section 6.1).
- The rectangle of a `br` element is empty.

### Grid layout

`layout::grid` is CSS Grid Layout Level 1 with `gap`, and `subgrid` of Level 2. The steps:

1. **The explicit grid.** The track lists and the areas give the explicit tracks and the names of the lines. An area
   gives the names `name-start` and `name-end`. `repeat(auto-fill)` and `repeat(auto-fit)` fill the content box when its
   size is definite (also from `max-height`); if not, they repeat one time. The empty tracks of `auto-fit` collapse, with their gutters.
2. **Placement** (section 8 of the specification). A line is a number (also negative), a name, a number with a name, or
   a span (also to a named line). An item with a line before the first explicit line makes implicit tracks before the
   explicit grid. The auto-placement is the algorithm of section 8.5 with its cursor, for `row` and `column`, sparse and
   `dense`. `order` changes the order of the items.
3. **Track sizing** (section 11): the initial sizes, the intrinsic sizes from the items with the distribution of the
   extra space of an item that spans more than one track (in the order of the span), the items that cross a flexible track,
   the maximization of the tracks, the size of one `fr`, and the stretch of `auto` tracks. The columns come first. Then
   each item gets a fragment at the width of its columns, and the height of the fragment sizes the rows. The rows of a
   container with `height: auto` are sized with the max-content constraint; `min-height` and `max-height` then give a
   definite size if the content does not fit them. A percentage in the rows or in the row gap then reads the height that
   the rows gave to the container. If the width of an item can come from the height of its area (an image with
   `height: 50%`, a box with `aspect-ratio`), the columns get their sizes one more time with the heights of the areas,
   and the rows after them (section 11.1, steps 3 and 4; `grid::set_area_heights`).
4. **Alignment.** `justify-content` and `align-content` put the tracks into the content box. `justify-self` and
   `align-self` (from `justify-items` and `align-items`) put an item into its area; `stretch` gives the item the size of
   the area; `auto` margins take the free space. The items of one row with `baseline` share a baseline. A replaced
   element stretches only with `stretch` in its own property or in `justify-items`, and its ratio gives the other size. A
   box with `aspect-ratio` that stretches on the inline axis gets its height from the ratio.
5. **Positioned children.** A child with `position: absolute` and a grid position has its grid area as its containing
   block, if the grid container is its containing block. A line that is `auto` is the padding edge of the container.

**Subgrid** (CSS Grid Layout Level 2, section 9). A grid item that is a grid container can have `subgrid` for its
columns, for its rows, or for the two axes. On such an axis the box has no tracks of its own.

- The box is a subgrid only if it is an item in flow of a grid container (`sub_axes`). For each other box (the child
  of a block or of a flex container, a box with `position: absolute`) the value is `none`.
- The explicit grid of the axis is the tracks of the parent that the area of the subgrid covers. It has no implicit
  tracks: an item with a position out of this grid goes to the last track on that side, and a span ends at the last
  line. A subgrid without a span in its grid position covers the tracks that its line names or its areas give.
- A line has the names of the line of the parent (also the `-start` and `-end` names of the areas of the parent), the
  names of the subgrid, and the names of the areas of the subgrid.
- The grid that owns the tracks sizes them. `column_spans` and `row_spans` collect the contributions: an item of a
  subgrid gives its contribution to the tracks that it covers, as an item of the outer grid does. An item at the
  first or the last line of the subgrid needs more space: the margin, the border, and the padding of the subgrid on
  that side. The subgrid is also an item without content, with these sizes. For the rows, `row_spans` places the items
  of the subgrid, finds its columns, and lays out each item at the width of its columns.
- The subgrid fills its area on a subgridded axis: the alignment and the `width`, `height`, `min-` and `max-` sizes of
  its style do not apply. The parent gives it the positions of the tracks (`SubAxis`, `LayoutCx::set_subgrid`) before
  the layout. The number of this record is a part of the key of `layout_box`.
- The area of an item of the subgrid ends at the content box of the subgrid.
- The gap of a subgrid with `gap: normal` is the gap of its parent. If the subgrid has its own gap, the tracks stay,
  and each side of an area that has a gutter moves by one half of the difference between the two gaps. An item needs
  this half more (or less) space in the track sizing.
- A subgrid in a subgrid gets the tracks of the grid that owns them, not the areas of the subgrid between the two.
- The time: the outer grid visits each level of its subgrids one time for the columns and one time for the rows, and
  each subgrid has one layout for each layout of its parent. `tests/layout_time.rs` has 40 levels of subgrids.

The limits of subgrid: the baseline alignment does not go through a subgrid (the items of a subgrid and the items
of its parent share no baseline); a gap of a subgrid with a percentage is zero while the tracks get their sizes; the
placement in a subgrid for the track sizing reads no `repeat(auto-fill)` of the other axis with its definite size.

The other limits: the repetition of the column sizing does not go into a subgrid; `align-items: stretch` is the same
value as `normal` in `ComputedStyle`, so a replaced element and a box with a ratio do not stretch with it; the baseline
alignment is only for the block axis and for items that span one row; a percentage column or column gap in a container
that shrinks to fit is `auto` or zero for the width of the container; an area that only named lines make (`foo-start`, `foo-end`) works for `grid-area: foo`, but not as a full named area.

### Multi-column layout

`layout::multicol` is CSS Multi-column Layout Level 1. A block container with a `column-count` or a `column-width`
that is not `auto` is a multi-column container. It makes a new block formatting context.

**The columns.** `multicol::columns` is the pseudo-algorithm of section 3: `column-count` gives the number of the
columns; `column-width` gives the largest number of columns of that width that fit; with the two properties the count
is the largest number. `column-gap: normal` is 1em. The used count is at most 1000. The first column is at the
start of the inline direction: at the right edge of the content box for `direction: rtl`.

**The strip.** The container lays out its content one time, as one block formatting context that has the width of a
column and no end. The block layout and the inline layout do not know about columns. Then the container finds three
kinds of places in the fragment tree of the strip (`collect`):

- An atom does not break: a line box, a replaced box, a float, a box that clips its
  overflow, a box with a transform or with a filter (`filter`, `backdrop-filter`), and each box that is not a block
  container in normal flow (a flex container, a grid, a table, a multi-column container). The top border and the
  top padding of a block are one atom with the
  first line of the block. Atoms that overlap (a float and the lines next to it) are one atom.
- A slice breaks at each position: the part of a block that has no content (a block with a height and no children,
  the bottom padding).
- The other places are the margins between boxes. A column does not start in a margin, so a margin at a break goes away.

**The breaks.** `Strip::fill` puts the breaks for columns of one height: a column ends before the atom that does not
fit, or in a slice at the height, or in a margin. An atom that is higher than a column stays in its column and its
end is outside of the column; the next content starts the next column. `break-before: column` and
`break-after: column` (also `always` and `all`) put a break at the edge of the box.

Some breaks are bad (CSS Fragmentation 3, section 4.4; `Appeal`). From the worst to the best:

1. A break between two boxes with `break-before` or `break-after` `avoid` or `avoid-column`, or in a box with
   `break-inside: avoid` or `avoid-column`. The value of the first or of the last child counts for its parent too.
2. A break with fewer than `orphans` lines of a block before it in the column (in a later column of the block, the
   larger one of `orphans` and `widows`).
3. Each other break.

If the content fits up to a bad break, `Strip::best` takes the last better place in the column. If there is none, the bad
break stays: a box with `break-inside: avoid` that is higher than a column breaks. If fewer than `widows` lines of a
block are after a break, more lines go to the next column, but the `orphans` stay. `break-before: column` and
`break-after: column` win against `avoid`. The rules are the rules of Chrome: the page
`crates/gloria-ref/tests/chrome/breaks.html` has 431 lines, and the result is the same.

- `column-fill: balance` (the initial value): `Strip::balance` finds a height with which the content needs
  no more columns than the count and has no bad break. As Chrome, it starts with the height of an equal division
  (`Strip::equal`: the forced breaks divide the content first), and it adds the smallest height that one of the
  columns needs for more content. It tries at most 64 heights; then it tries 16 heights by halves. Each try is a run of `fill` with at
  most count + 1 columns. The content has no second layout.
- A container with a `height` or a `max-height` has columns that are not higher. The content that does not fit makes
  more columns in the inline direction, outside of the content box. For `direction: rtl` these columns are at the
  left of the content box, and a container that scrolls reaches them with a negative scroll offset ("Overflow and
  scrolling").
- `column-fill: auto` with a height fills each column to the height. Without a height, the content is in the first column.
- A container makes at most 1000 columns. The content after the last break stays in the last column.

**The parts.** `Cutter::cut` cuts the fragment tree at the breaks. A fragment that is in one column moves to it whole.
A block that has a break in it becomes one fragment for each of its columns: the first has the role `block`, the
others the role `block-part`. A part has the border and the padding only at an end of the box
(`box-decoration-break: slice`). A part that is not the last one ends at the height of the column. The children of
the fragment of the container are the parts in the order of the columns; the container has no fragment for a column.
The layout slot of a node has the bounds of all parts of its box, so `getBoundingClientRect` gives the bounds.
The static position of a positioned box is in the column that has its place in the strip.

**`column-span: all`.** A block-level box in flow with this value divides the columns into rows, if it is in the block
formatting context of the content of the container (a child, or a descendant through blocks that make no formatting
context). In the strip, the box only records its place (`LayoutCx::spanners`). The content before the place is a row
of balanced columns; then the container lays out the box at the width of its content box, with margins that do not
collapse; then the next row starts. A block around the box has parts in the two rows. `layout_box` takes the list of
places away for the box that it lays out, so a box in a float, in an inline-block, or in a flex item is not a
spanning box. A box with this value always makes a block formatting context.

**The rows of columns.** With a `column-height`, or with `column-wrap: wrap` and a height or a `max-height`, the content
that does not fit into the columns makes a new row of columns below the first one (`Wrapping`; CSS Multi-column Layout 2).
`row-gap` is between the rows, and `normal` is 1em. Each row is as high as `column-height`; the columns of the last row are
balanced. `column-wrap: nowrap` keeps the columns in one row. A spanning box that does not fit below the columns of a row
starts the next row. The step to a later row is a division, and a container has at most 1000 columns in all its rows.

**The rules.** "Gap decorations" below has them.

**Intrinsic widths.** The min-content width of a container is the min-content width of its content (not more than
`column-width`), and the max-content width is the max-content width of its content (not less than `column-width`);
with a `column-count`, each is that width for each column, and the gaps.

**The limits for input that is not trusted.** The count and the number of columns have the limit of 1000. The search
for the balanced height has at most 80 steps, and the search for better breaks reads at most 256 Ki places for one container
(`MAX_PLACES`): after them, a column ends where the content does not fit. Each part of a box is a fragment, so the layout meter counts it; the lists of
the atoms, of the slices, and of the columns count too. `collect` and `cut` recurse for each level of blocks in the
strip: with a low stack, a block does not break (`stack_probe.rs`, the cases `layout-deep-multicol*`). A container in
a container has one layout for each layout of its parent (`tests/layout_time.rs`).

The limits of multi-column layout:

- A flex container, a grid, a table, a multi-column container, and a box that clips its overflow do not break
  between columns. A box with a transform or with a filter does not break.
- `break-before`, `break-after`, and `break-inside` have an effect only for columns: the values for pages and regions
  parse and do nothing (`CSS.supports` is false for them).
- `orphans` and `widows` count the line boxes that are children of one block. If `widows` is larger than the number of
  lines of a column, a block that starts at the top of a later column can have other breaks than in Chrome.
- The lines keep the width that they have in the strip. A float is next to the lines that are next to it in the
  strip, also when a break is between them. A box with `position: relative` breaks at its moved position.
- The radii of a border apply to each part of a box. A background image starts again in each part.
- A list item with an outside marker is not a multi-column container.
- A margin after the last box of a row does not make balanced columns higher.
- `column-span` has no effect on a box whose parent is an inline box. The floats before a spanning box do not move
  the lines after it.
- A percentage in `column-gap` of a container with an intrinsic width is zero for that width.

The tests are `crates/gloria/tests/multicol.rs`, the pages `tests/pages/multicol-*.html`, and
`crates/gloria-ref/pages/multicol.html`.

### Gap decorations

The rules in the gaps of a grid, a flex container, and a multi-column container are CSS Gap Decorations 1
(`layout/gaps.rs`, `paint/build/gaps.rs`, `style/rules.rs`). `column-rule-*` has the rules between columns, and `row-rule-*` has
the rules between rows. Each has `width`, `style`, `color`, `break`, `visibility-items`, and four insets
(`inset-cap-start`, `inset-cap-end`, `inset-junction-start`, `inset-junction-end`). `rule-overlap` says which rules are on top.

- The layout makes a list of the gaps of the two axes (`Gaps`). A gap has pieces: a piece is between two gaps of the other axis. A
  piece records the gap before it and after it, if an item goes across it, and if an item is at each side.
  The list is in a fragment without a size, the first child of the container (`BoxContent::Gaps`). A container whose rules do
  not show has no list.
- The paint joins the pieces (`runs`) and puts a border item with one side into the middle of each gap, above the background
  of the container and below its items. The display list has no new item. The rules take no events.
- A change of the width, the style, the color, the break, or the insets needs only a paint.
- `rule-break: normal` joins the pieces, but not across an item that covers the gap. `none` makes one line, and `intersection` ends the
  line at each crossing. The row rules of columns go through the crossings, and the column rules end at them.
- `rule-visibility-items`: `normal` is `all` in a grid and in a flex container, and `between` in columns.
- An inset is from the end of the content (`cap`) or from a crossing (`junction`). A percentage is a part of the crossing gap.
  `overlap-join` puts the end into the middle of the crossing gap, and it adds one half of the width of the crossing rule.
- `width`, `style`, and `color` are lists with `repeat(N, ...)` and one `repeat(auto, ...)` (`GapList`). `GapList::values` gives the values for
  all gaps in one pass. A list has at most 10000 values, and an interpolation makes at most 1000.
- A grid with more than 2^18 cells has no rules (`MAX_CELLS`). The same is true for a multi-column container: the number of its
  rows multiplied by the number of its columns.

A gap without a distance has no rule in a grid and in a flex container, as in Chrome. The differences from Chrome: the last row of columns
that forced breaks fill, the rows before a spanning box that starts the next row (Chrome makes the rules longer), and a hidden track of `auto-fit`.

The tests are `crates/gloria/tests/box_decorations.rs` (the rectangles are the pixels of Chrome) and the pages
`gap-rule-values.html` and `column-rows.html` of `crates/gloria-ref/tests/chrome`.

### `margin-trim`

`margin-trim: block`, `block-start`, and `block-end` have an effect in a block container with block-level children
(`LayoutCx::layout_flow`), as in Chrome. The margins before the first child with a size and after the last one are zero, also the margins that
collapse with them from the descendants. The margins of floats and of positioned boxes stay. The margins of a container with
`block-start` do not collapse with the margins of its children. The computed margins of the children do not change. The test is
the page `margin-trim.html` of `crates/gloria-ref/tests/chrome`.

### Vertical writing

`writing-mode` (`horizontal-tb`, `vertical-rl`, `vertical-lr`, `sideways-rl`, `sideways-lr`), `text-orientation`
(`mixed`, `upright`, `sideways`), and `text-combine-upright` (`none`, `all`) are CSS Writing Modes 4
(`crates/gloria/src/writing/`, `layout/flip.rs`, `layout/tree.rs`). The three properties are inherited. The old
values `tb`, `tb-rl`, `tb-lr`, `lr`, `lr-tb`, `rl`, `rl-tb`, and `sideways-right` are aliases.

**One layout code for all writing modes.** The layout of a formatting context works in the logical space of its
writing mode (`writing::Mode`): x is the inline axis and y is the block axis. The block, inline, flex, grid,
table, and multi-column code has no case for a writing mode. Two steps connect the logical space to the screen:

- Before the layout, `tree::modes` gives each box of a vertical formatting context a copy of its style in which
  each physical property is in the place of the property of the same logical side (`writing::logical_style`).
  For `vertical-rl`, `margin-right` is in the place of `margin-top`, `height` is in the place of `width`, and
  `overflow-y` is in the place of `overflow-x`. `aspect-ratio` is inverted, and the two lengths of
  `border-spacing` change places. The copy records its writing mode (`ComputedStyle::space`) and the style that
  it comes from (`ComputedStyle::physical`). A box of a horizontal formatting context keeps the style of the
  cascade. One copy serves all boxes with the same style, and its bytes are in the layout meter.
- After the layout, `flip::reframe` changes each rectangle, border, and padding of the fragment tree to the
  physical space, and each fragment gets the style of the cascade again. Thus the paint, the hit test, the
  scroll ranges, `getBoundingClientRect`, and the incremental update of paint properties read physical
  fragments with the usual styles. `BoxFrag::flow` keeps the writing mode of the content of a box, and
  `TextFrag::flow` keeps the form of a text. `reframe` uses a list of work, not recursion.

The maps of a mode (`Mode::rect_out`, `rect_in`, `sides_in`, `sides_out`):

| Mode | The inline axis | The block axis |
|---|---|---|
| `vertical-rl`, `sideways-rl` | from top to bottom | from right to left |
| `vertical-lr` | from top to bottom | from left to right |
| `sideways-lr` | from bottom to top | from left to right |

`direction: rtl` turns the inline axis, as in a horizontal line. A percentage of `width` is a part of the
physical width of the containing block, and a percentage of a margin or of a padding is a part of its inline
size (CSS Writing Modes 4, section 7.2). A replaced box keeps its physical size: the layout reads its intrinsic
sizes with the axes exchanged.

**The principal writing mode** (`direction::principal_mode`) comes from the `body` element, or from the root
element if no `body` element is there (section 8 of the specification). The viewport, the initial containing
block, and the box of the root element have it. The fragment of the viewport keeps the size of the viewport, and
the content overflows at the block end: a `vertical-rl` document scrolls to the left with negative offsets
("Overflow and scrolling"). `scrollIntoView` reads the writing mode of the element.

**Orthogonal flows.** A block container, a flex container, a grid, or a table whose writing mode is not the
writing mode of the formatting context around it gets a second box in `tree::modes`: `BoxKind::Orthogonal`
with the style for the outer mode, around the box itself with the style for its own mode. For a table cell and a
caption, the second box is around the content of the cell, so that the table still reads the cell.
`LayoutCx::layout_orthogonal` lays out the inner box in its own space and changes the result to the outer space.

- The two modes have different inline axes (`vertical-rl` in `horizontal-tb`): the size of the outer box on the
  outer inline axis is the block size of the flow, so `auto` is the size of the content (`orthogonal_width`).
  The inline size that is available to the flow is the block size of the containing block if that is definite,
  and the size of the viewport on that axis if not (section 7.3.1). The inline size of the flow shrinks to fit.
  The intrinsic sizes of the outer box are the same number: the block size of the flow at that inline size.
- The two modes have the same inline axis (`vertical-lr` in `vertical-rl`): the box has the sizes that it has
  without the change (`layout::parallel`), and only the order of its lines and the form of its text change.
- An inline box with another writing mode than its parent has the computed `display: inline-block`
  (section 3.1). In a horizontal line, the bottom margin edge of a vertical box is on the baseline. In a
  vertical line, the center of the box is on the baseline, if that is the center line.
- The baseline of a line of `vertical-rl` and `vertical-lr` is the center line of the text, unless `text-orientation` is
  `sideways` (`inline::is_central`). Thus an image is in the middle of the column. In a line of `vertical-lr`, the block
  start is the side under the text (`over_side` of `build_line`).
- An absolutely positioned box is laid out in the space of the box that has its static position, and the
  result changes to the space of its containing block (`resolve_abs`).

**Text.** `writing::text_flow` gives each character of a vertical line one of the forms of `TextFlow`:

- `Upright`: the character stands. This is the form of a character with the Unicode property
  Vertical_Orientation `U`, `Tu`, or `Tr` for `text-orientation: mixed`, and of each character for `upright`.
  A cell has the height of the font size plus `letter-spacing`; a mark and a character after a zero width joiner
  are in the cell of the character before them (`writing::cells`). Upright text is from left to right
  (section 5.1). The Text interface is not asked for the length of upright text.
- `Sideways`: the text is a horizontal line that is turned 90 degrees clockwise. This is the form of the other
  characters for `mixed`, and of each character for `text-orientation: sideways` and for `sideways-rl`.
- `SidewaysLeft`: the text is turned 90 degrees counter-clockwise, and it goes up. This is the form of each
  character for `sideways-lr`.

The table of Vertical_Orientation is `writing/tables.rs` (UAX 50, Unicode 17.0.0). `scripts/gen-vertical-tables.py`
writes it from `VerticalOrientation.txt` and `UnicodeData.txt` of `scripts/get-ucd.sh`. The inline layout makes
one text fragment for each run of one form, so a word with ideographs and Latin letters is two fragments.
The side of the ascenders of a line is the right side for `vertical-rl` and `vertical-lr`, and the left side for
`sideways-lr`.

`text-combine-upright: all` in a vertical line: `tree::modes` puts the text of each text node into an
inline-block with horizontal text, the width of 1 em, and the line height of 1 em. The paint makes a text that
is wider than 1 em narrower with a scale transform. In a horizontal line the property has no effect.

**The text items.** The host contract for `DisplayItem::Text` with `flow` (`docs/embedding.md` has the same):

| `flow` | `origin` | How the host draws |
|---|---|---|
| `Horizontal` | The left end of the baseline. | As before. |
| `Sideways` | The top end of the baseline. The baseline is vertical. | The horizontal text, turned 90 degrees clockwise around `origin`. |
| `SidewaysLeft` | The bottom end of the baseline. | The horizontal text, turned 90 degrees counter-clockwise around `origin`. |
| `Upright` | The middle of the top side of the first cell. | Each cell below the cell before it, with the glyph in the middle of the cell. The step is `size + letter_spacing`. |

`width` is the length of the text along its line. With `rtl`, sideways text is from right to left on its turned
baseline, as in a horizontal line. A host that has the vertical glyphs of a font (the `vert` feature) uses them
for upright text. `gloria::writing::orientation` gives the property of a character and `writing::cell_starts`
gives the cells, for a host that has no vertical glyphs: the reference backend turns a `Tr` character (a
bracket, a long vowel mark) in its cell, and it moves the ideographic comma and full stop to the top right.

**Decorations, the selection, and the caret.** An underline is at the left of vertical text and an overline is at
the right (at the right and at the left for `sideways-lr`). The highlight of the selection and the caret of an
editing host follow the line: the caret of a vertical line is a horizontal bar. `editing::geom::Map` works in
the plane of the writing mode of each line (`Mode::plane_in`), in which the line is horizontal. In a vertical
line, the keys of the vertical axis move along the line, and the keys of the horizontal axis move to the next
line and to the line before it (`input/select.rs`).

**Other parts.** A multi-column container in a vertical formatting context has its columns one below the other,
and the rule between two columns is horizontal. The first length of `border-spacing` stays the horizontal
distance. `ResizeObserverSize` gives the inline size and the block size for the writing mode of the element.

The limits:

- The form controls (`input`, `select`, `textarea`, `button`) are horizontal: the style sheet of the user agent
  gives them `writing-mode: horizontal-tb` with `!important`. A control in a vertical line is an orthogonal flow.
- The engine reads no vertical metrics of a font. The advance of an upright character is the font size, and the
  center line of upright text is the middle between the ascent and the descent of the font. The glyph for
  vertical text and its place in the cell are the work of the host.
- `text-combine-upright`: only `none` and `all`. The cell is one text node: text in two elements is two cells,
  and the white space at the ends of the text node is in the cell. The text of a cell does not break.
- The baseline of the box of an orthogonal flow in a vertical line is its center line, not a baseline of its
  content. A fragment keeps no baseline after the change to the physical space, so a later stage reads none.
- The available inline size of an orthogonal flow is not limited by the size of a scroll container around it,
  and a multi-column container does not get columns from an orthogonal flow (section 7.3.2, the two last rules).
- `Selection.modify` with `left` and `right` moves along the line in a vertical line, and with `line` it moves
  to the next line of the block.
- A wheel event keeps its axes: a vertical wheel does not scroll a `vertical-rl` document on the horizontal axis.
- The flow-relative values of `caption-side` are not done. `text-align` has
  `start` and `end`; `left` is the top end of a vertical line, and the bottom end for `sideways-lr`.
- `glyph-orientation-vertical` is not done.

The tests are `crates/gloria/tests/vertical.rs`, the unit tests of `writing/mod.rs`, the pages
`tests/pages/vertical-*.html`, the case `orthogonal_flows` of `tests/layout_time.rs`, and
`crates/gloria-ref/pages/vertical.html`.

### Ruby and emphasis marks

Ruby is CSS Ruby Annotation Layout 1. The emphasis marks and `text-underline-position` are CSS Text Decoration 3.
The host draws an annotation and a mark as usual text items: the host interface does not change. All places are
in the logical space of the line, so the rules are the same for horizontal and for vertical lines: the over side is
the right side of a vertical line.

**The box tree** (`layout/ruby.rs`). `display` has `ruby`, `ruby-base`, `ruby-text`, `ruby-base-container`, and
`ruby-text-container`. The tree builder gives the children of a `ruby` box to `ruby::pairs` after it made them:

- A segment is a row of bases and the levels of annotations after it. Annotation n of a level belongs to base n.
  Consecutive `rt` children of the `ruby` element are one level, and each `rtc` element is one level.
- A base with annotations is a `BoxKind::RubyPair`: the first child is the base, an inline box, and the other
  children are the annotations, block containers with the display `ruby-text`. A base without an annotation is usual
  inline content. An annotation without a base gets an empty base.
- Text that is not in a ruby box is an anonymous base. Text in an `rtc` is an anonymous annotation. If it is the
  only content of the `rtc`, it spans all bases of its segment: the base of its pair contains the pairs of the bases.
- White space at the ends of a `ruby` element and before an annotation goes away, and white space between two bases
  or two segments stays. The white space at the two ends of a base or of an annotation goes away in the inline layout.
- A replaced element or a form control with a ruby display is usual inline content.
- Ruby boxes without a `ruby` box around them get an anonymous one. The content of a ruby box is inline-level: the
  cascade changes `block` to `inline-block` there (`fix_display`). A `ruby` element that is a float or the item of
  a flex container has `display: block ruby`: a block container with one anonymous `ruby` box.

**The inline layout** (`layout/inline/ruby.rs`). The text of a base is text of the line: the units of the base are
between `Unit::PairOpen` and `Unit::PairClose`, and the selection, the caret, and the break opportunities read it as
all other text.

- `place_pairs` lays out each annotation with its max-content width. The width of a pair is the width of its widest
  part. The narrower parts get `Unit::Gap` units as `ruby-align` says. A justification opportunity is at each space
  and at the two sides of each wide character (`linebreak::is_wide`); Latin text has none, so it is in the middle.
- `ruby-overhang: auto` (the initial value): an annotation that is wider than its base goes over the text next to the pair, and
  not over an annotation, another box, or the end of the line. The part is at most the room next to the base, one half of the
  font size of the annotation, and one half of the width of the text (`ruby::overhang`).
- The line breaks before a pair if the text permits a break before the first character of the base. It does not
  break in a pair. A forced line break in a base or in an annotation does nothing.
- The annotations do not change the height of the line if `line-height` of the `ruby` element has room for the
  base and the annotations. If not, the box gets the missing room, first at the top (`Extent::room`). An annotation
  can thus be in the room of the line before: equal lines do not overlap (CSS Ruby 1, section 3.4).
- `ruby-position`: `over`, `under`, and `alternate` (the initial value), which puts each level at the side opposite
  to the level before it. Two levels at one side go outward in the order of the levels.
- Each ruby box is isolated for the bidirectional algorithm. A `PairOpen` has the level of the text around the
  pair, so that the reordering moves each pair alone.
- In `editing::geom`, the line of an annotation knows the block of its base (`Line::base`). The arrow keys go along
  the line of the base, and the pointer can put the caret into an annotation.

**The emphasis marks** (`layout/inline/emphasis.rs`). A run of text with `text-emphasis-style` has a `Mark`: the
text of the mark and a style with one half of the font size and the color `text-emphasis-color`. Each mark is a text
fragment without a node, a child of the fragment of its text, in the middle of its character. The paint draws the
marks after the text; the hit test and the selection do not see them.

- Each typographic character unit has one mark, but not the spaces, the control characters, the characters without
  an assignment, and the punctuation (the categories Z, Cc, Cf, Cn, and P). The symbols that the specification
  names (`#`, `%`, `&`, `@`, U+00A7, U+00B6, and others) have a mark.
- A mark in vertical text is upright. The cell of `text-combine-upright` has one mark.
- `text-emphasis-position`: the engine reads `over` and `under` in horizontal lines and in the `sideways` modes, and
  `left` and `right` in vertical lines. The style sheet of the user agent gives `under right` for `lang=zh`.
- The marks need room in the line by the same rule as the annotations. In a ruby pair, a mark at the side of an
  annotation is outside of the annotation.

**`text-underline-position`** changes only the paint (`paint::build::text_items`). `under` puts the underline below
the descent in horizontal lines. In vertical lines, the underline is at the left side for `under` and `left`, and at
the right side for `right`; the overline is then at the left side.

The limits:

- `ruby-merge` and `ruby-position: inter-character` are not done: they do not parse.
- An annotation with the same text as its base shows (the specification hides it).
- `rtc` and `rbc` give only their styles to their content. They have no fragment, so their borders, their
  backgrounds, and `getBoundingClientRect` show nothing.
- An annotation that spans bases is outside of the other levels at its side, also if its level comes first. The
  line does not break between the bases that it spans.
- `writing-mode` of a `ruby` or `rb` element has no effect. An `rt` element with another writing mode is an
  orthogonal flow.
- `text-underline-position: from-font` is not done.
- A string of `text-emphasis-style` draws its first typographic character unit only.

The tests are `crates/gloria/tests/ruby.rs`, the pages `tests/pages/ruby-*.html` and `emphasis.html`, the cases
`layout-deep-ruby*` of the stack probe, and `crates/gloria-ref/pages/ruby.html`.

### Fieldset and legend

A `fieldset` makes a block formatting context, and an inline `fieldset` has the layout of an inline-block. Its
rendered legend is the first `legend` child that does not float and is in the flow (HTML Standard, section 15.3.13;
`layout/fieldset.rs`; tests: `tests/pages/fieldset-legend.html`, `crates/gloria/tests/fieldset.rs`).

- The tree builder gives the box two children: the legend, and an anonymous box with the other content. The anonymous
  box is a flex container, a grid, or a multi-column container if the `fieldset` is one. It has the properties of
  `ComputedStyle::fieldset_content`; a new property of a container that the layout reads must be in that list.
- The legend shrinks to fit the content width. `auto` margins and `justify-self` (the `align` attribute) move it.
  Its middle is at the middle of the border at the block start, but it does not go out of the box. The border area
  grows to the height of the legend and its margin after it. The margin before it has no effect, as in Chromium.
- A height of the style includes the part of the legend that is below the border.
- `BoxFrag::border` has the space of the legend, so `clientTop` and the containing block of absolute boxes start
  below it. `BoxContent::Fieldset` has the place of the legend.
- The paint (`fieldset_box` in `paint/build.rs`) starts the shadow, the background, and the border in the middle of the
  legend. A `PushClipPolygon` item gives the border its gap. The outline and the hit test use the full box.
- `overflow` clips the content and not the legend. Limit: the place of the legend in `getBoundingClientRect`
  moves when the content of the `fieldset` scrolls.

### Table layout

`layout/table.rs` is the algorithm of CSS Tables 3 with the rules of Chrome where the draft leaves a choice. The columns are
in `table/columns.rs`, the rows in `table/rows.rs`, and the collapsed borders in `table/borders.rs`. The pages
`table-*.html` of `crates/gloria-ref/tests/chrome` compare the rectangles with Chrome.

**The grid.** A table makes a grid from its row groups, rows, and cells. A cell does not span rows of the next row
group. `rowspan="0"` spans to the end of the row group (HTML, "the algorithm for growing downward-growing cells"). The rows
that are children of the table make one row group with the rows next to them. A column in which no cell starts and whose
`col` has no width is redundant: it has no width and no spacing. `table-layout: fixed` keeps each column.

**One box.** A table is one box with its captions (`layout::table::TableBox` has the rectangle of the grid, if it is not the
full box). `getBoundingClientRect` gives the box with the captions. The border and the background are around the grid.

**The widths.**

- Each column gets a minimum, a maximum, and a percentage from its cells and its `col` element (`Columns::add_cells`). The
  cells with `colspan` come after the others, the ones with the smaller span first (`spread`).
- The width of a table is never less than the minimum of its columns and of its captions. `auto` is the width that fits
  (`used_width`). `distribute` gives the width to the columns: the minimums, then the percentages, the fixed widths, and
  the `auto` columns.
- `table-layout: fixed` has an effect only if the table has a width. The widths come from the columns and from the cells of
  the first row (`fixed_widths`).
- The percentages of the columns make the box around a table larger, but not in a cell, in a flex container, or in a grid
  (`outward`, `LayoutCx::in_item`).

**The heights.**

- The first layout of a cell gives its natural height (`BoxHeight::Measure`). The rows take the heights of their cells, then
  the cells with `rowspan` add theirs (`fit_tall`). If the table, a row group, or a row is higher, `grow_sections` and
  `grow_rows` give the free space to the percentages, then to the rows without a height, then to all rows.
- A cell gets a second layout with its used height if something in it reads that height (`Done::finish`). A percentage
  height in a cell has this base only if the table, the row, or the cell has a height (`CellBase`).
- The baseline of a row comes from its cells with `vertical-align: baseline`. A row without such a cell has the bottom of
  the content of its cells. The last row gives the baseline for `last baseline`; the baseline of an `inline-block` does not
  read the tables in it.
- The block layout, a flex container, and a grid measure a box with the height `auto` and then with the final height. The
  results of `layout_box` are kept, so a nested table does not get a time that grows exponentially (`tests/layout_time.rs`).

**`visibility: collapse`.** A collapsed row has no height and no spacing after it. A collapsed column gets its width, the
cells get their heights, and then the table becomes narrower. The cells get a new layout with the new width, but the rows
keep their heights.

**Collapsed borders.** Each edge between two cells has one border (CSS 2.2, section 17.6.2): `hidden` wins, then the wider
border, then the style, then the cell before the row, the row group, the column, the column group, and the table. A half of
the border is in each cell (`Borders::of_cell`). The border of the table is a half of the widest border at each side, and its
padding has no effect. The paint draws the lines of `TableBox::lines` above the backgrounds. The lines have the colors, so a
new color of such a border asks for a layout (`ComputedStyle::same_layout`).

**The paint.** The background of a column, a column group, a row, and a row group shows only behind the cells, and an image
has its place in the rectangle of that part (`Builder::part_background`, `column_backgrounds`). The pointer hits a cell or
the table, never a row or a column.

**For scripts.** `clientWidth` and `clientHeight` of a table contain its borders and its captions, as in Chrome. The offsets
and the client sizes read the used borders, and these are a half of the collapsed borders (`table_border` in `js/window.rs`).
A table or a cell is the `offsetParent` of a box only if that box has `position: static`.

**The differences from Chrome that stay:**

- Chrome rounds each length to 1/64 px. A table whose width comes from a small percentage can differ by some tenths of a
  pixel.
- In Chrome, a cell without a border after the last column with a border can read the border of the next row. Gloria does not
  do this.
- The joins of collapsed borders with equal widths and styles and different colors, the dashes, and the halves of `double`,
  `ridge`, and `outset` borders can have other pixels. The borders that a collapsed row has at the next row do not show.
- A column without a cell whose width is less than 1/64 px can have the height 0 here and the height of the rows in Chrome.
- `min-width` of a `colgroup` element with `col` elements has no effect on these columns.
- A table with a caption that stretches in a grid area and that has `max-height` does not add the height of its caption.
- A cell whose content is in an orthogonal flow, and a table that breaks between columns or pages, have the limits of
  "Vertical writing" and "Multi-column layout".

### Quirks mode

A document without a doctype is in quirks mode, and a document with the doctype of XHTML 1.0 Transitional or Frameset
is in limited quirks mode (`Dom::quirks_mode`). The sources are the Quirks Mode Standard and the HTML Standard,
section 15. Chrome 159 decides where it differs from them: the pages `quirks-*.html` and `limited-quirks.html` of
`crates/gloria-ref/tests/chrome` compare the two. Limited quirks mode has only the quirk of the line height.
The layout reads the mode from `layout::Canvas`, and its rules are in `layout/quirks.rs`.

**The margins.** The margins of the engine sheet for `p`, `h1` to `h6`, `ul`, `ol`, `dir`, `menu`, `dl`, `blockquote`,
`pre`, `listing`, `plaintext`, `xmp`, and `form` go away at the start of the body and of a cell. The margins of `figure`
and `hr` stay.

- Such a margin has the unit `__qem` in `css/ua.rs`. The unit is an `em`, and only the engine sheet can have it. The
  style has a mark for each such margin (`ComputedStyle::quirk`, `QuirkBits`). A declaration of the page takes the mark
  away, also with the same length. `getComputedStyle` gives the margin.
- `block::Margin` keeps the marked margins apart from the others. At the start of the body or of a cell, only the
  others stay, through each chain of first children.
- At the end of a cell, the bottom margins of `p`, `pre`, `listing`, `plaintext`, and `xmp` go away. The margins of the
  other elements stay: the standard says that they go away too, but Chrome keeps them.
- A box that its margins collapse through has the mark of its top margin for the two margins.
- A `form` has a top margin of 0 with the mark and a bottom margin of 1em.

**The heights.**

- The root element fills the viewport, and the body fills the root element, if `height` is `auto` and the box is in
  flow. `min-height` and `max-height` apply. Content that is higher makes the box higher.
- A percentage height reads the next height around it: a block with `height: auto` gives the height of its containing
  block to its content (`LayoutCx::base_through`). A cell, a box out of flow, a flex container, a grid, and a
  multi-column container do not give it. The limits of a replaced element, the offsets of a relative box, and `stretch`
  do not read such a height (`LayoutCx::base_passed`).

**The line height.** In the two quirks modes, the `line-height` of an inline box and of the block container has an
effect on a line only if the box has text of its own there, or a border or a padding at its start or its end
(`layout/inline/quirk.rs`). A `br` counts only in a box without other content on the line. A list item always counts.

**The tables.**

- A table does not inherit the font, `white-space`, `line-height`, and `text-align`. Its color is the color of the body:
  the engine sheet has the internal value `-internal-body-color`, and a change of the color of the body gives each
  element a new style.
- The `height` of a cell has its padding and its border, and it is a minimum.
- The `nowrap` attribute and a width of a cell in pixels make that width the minimum of the cell.
- The percentages in a cell read the used height of the cell if the table, the row, or the cell has a height.

**The controls and the images.** Each `input` except `type=image`, and `textarea`, have `box-sizing: border-box`. An
`img` with `align=left` or `align=right` has a margin of 3px on the side of the text. An image that failed keeps a box
for its `width` and its `height`, also with `alt=""`, and one of the two stands for both.

**The values.** In a style sheet, in a `style` attribute, and in the CSSOM, some longhands accept a length without a
unit and a color without `#`. `css/quirks.rs` has the two lists of Chrome. It changes the text of the value before the
parser reads it, so a property parser does not know the mode. `border`, `background`, `outline-width`, `flex-basis`, the
logical properties, and the values in a math function accept no such value.

**Selectors and scrolling.** Classes and ids match without case. `:hover` and `:active` alone match only a link (the
`selectors` crate). The body has the scroll offset of the viewport (section 6, "Overflow and scrolling"), and
its `scrollWidth` and `scrollHeight` are those of the document if it does not scroll by itself.

**Not in Chrome 159**, so not in Gloria: one row for `rowspan="0"`; the end of a text decoration at a table (the
decoration goes into the table in each mode).

**The differences from Chrome that stay:**

- A root element that floats or that is out of flow fills nothing here.
- A body with only a box that its margins collapse through gives the root element another height.
- An item of a grid with `align-items: start` and a percentage in it can have another height.
- `*:hover` matches each element here. In Chrome it matches only a link.
- `font-size` keywords have one table: the second table of Chrome for quirks mode is not here.
- Chrome gives a table the new color of the body one restyle late after a script changes it. Gloria does not.

The other tests are `crates/gloria/tests/quirks.rs`, `quirks_mode` of `tests/incremental.rs`, and `quirks_mode` of
`tests/layout_time.rs`.

### Positioned layout

- `relative`: the box moves after layout.
- `sticky`: the box stays in flow, and layout does not move it. `layout::sticky::update` finds the offset of each
  sticky box for the scroll offsets of now (CSS Positioned Layout Level 3, section 3.4): `top`, `right`, `bottom`,
  and `left` keep the border box in the scrollport of the nearest scroll container (or of the viewport), and the
  margin box stays in the containing block. The containing block that a scroll container makes is its scrollable
  area. A table row and a row group are not containing blocks, so a sticky cell stays in its table.
  The offset is in the fragment (`BoxFrag::sticky`). Paint, the hit test, the boxes of the controls, and
  `getBoundingClientRect` add it (`Fragment::origin`). The layout tree dump shows the place in flow.
- `absolute`: the containing block is the padding box of the nearest positioned ancestor, or the initial containing block.
  Widths and heights follow sections 10.3.7 and 10.6.4. The static position is used when both offsets are `auto`.
  The static position of a block-level box after the content of a line is below that line; the static position
  of an inline-level box is after the content, on the line. In a flex container, the static position is the place of
  the box as the only item: `justify-content` and `align-self` apply (CSS Flexbox 1, section 4.1). In a grid, it is
  the place that `justify-self` and `align-self` give in the content box, or in the padding box if the grid is the
  containing block. `AbsPending` keeps a point and the part of the box that is at this point (`anchor`: 0 for the
  start edge, 0.5 for the center, 1 for the end edge). The available width goes from this point to the edge of the
  containing block.
- An inline box that is positioned or that has a filter is a containing block too (`inline::place_contained`). The
  block goes from the start of the first fragment of the inline box to the end of its last fragment, and its size is
  not less than zero. The boxes out of flow are children of the first fragment. An inline box without a line is an
  empty box at the static position. If a block breaks the inline box into parts, the part with the box out of flow
  counts.
- `fixed`: the containing block is the viewport. The display list marks the item as fixed, so that it does not scroll.
- A box with a transform (`transform`, `translate`, `rotate`, or `scale`), with `perspective` or `transform-style:
  preserve-3d`, or with `filter` or `backdrop-filter`
  (not `none`) is the containing block of its `absolute` and `fixed` descendants, as a positioned box is (CSS
  Transforms 1, section 2; Filter Effects 1, section 6). For the root element, only a transform does this
  (`LayoutCx::abs_container`, `ComputedStyle::contains_fixed`). A `fixed` box in such a box
  scrolls with it, and `getBoundingClientRect` follows the scroll. A transform that starts or ends needs a layout
  only if the element has such descendants (`layout::transform_moves_boxes`). A list with `url()` makes a containing block too: the value is not `none`. In a grid container with
  a transform or a filter, a child with grid lines has its grid area as its containing block.
  The fragment of a fixed box in a positioned box that the viewport contains is a child of that box, so that it
  paints in the stacking context of that box.
- `min-width` and `max-width` with `fit-content` use the width that is available in the containing block
  (CSS Sizing 3, section 2.1).

### Anchor positioning

The values are in `style/anchor.rs`, and the layout is in `layout/anchor.rs` (CSS Anchor Positioning 1). The pages
`anchor.html` and `anchor-2.html` of `crates/gloria-ref/tests/chrome` have the rectangles of Chrome. The lines of
`anchor-2.html` need real frames in Chrome, because a frame records the last successful option: `chrome.py` does not
write that file. The other tests are in `crates/gloria/tests/anchor.rs`.

**The properties.** `anchor-name`, `anchor-scope`, `position-anchor`, `position-area`, `position-try` with its two
longhands, and `position-visibility` are in `AnchorStyle`, a block that only a style with one of them has. `anchor()` and
`anchor-size()` are in the formula of a length (`math::AnchorFn`). The cascade keeps them, because only the layout knows
the anchors. For a box that is not absolutely positioned, the cascade replaces each function with its fallback
(`cascade::finish_anchors`). Without a fallback, the property has its initial value.

**The anchor.** The positioned boxes of a containing block get their places after the layout of its content
(`LayoutCx::resolve_abs_in`). `anchor::Index` then finds the fragments with a name below the containing block, and it has a
table by the name, the scope, and the tree. The index of an inner containing block refers to the index around it, and its
bytes are in the layout meter. The last fragment with the name counts, as in Chrome. A positioned box is an anchor only for the boxes after it. The implicit
anchor is the element that opened the popover. An inline element has the rectangle around its fragments, and the
transforms between the anchor and the containing block count.

**The place.** `position-area` gives the cell of the grid that the edges of the containing block and of the anchor make.
The insets and the `auto` margins apply in this cell, and the self-alignment puts the box beside the anchor
(`anchor::Align`). The box moves to stay in the containing block. `align-self` and `justify-self` also apply to a box
without an anchor if it has the two insets of the axis. `anchor-center` is a value of these two properties.

**The options.** Each item of `position-try-fallbacks` is a copy of the box with another style (`anchor::Alts`): the layout
keeps its results for the address of a box. The copies share their children (`tree::Kids`). The first option that does
not leave its cell wins. If no option fits, the box has its own style. `getComputedStyle` gives the values of the option.
The state of a box (`AnchorState`) is in `page::Core`. The option of the last frame stays while it fits.

**The scroll offsets.** A scroll makes no layout. The fragment has the list of the scroll containers between the box and
its default anchor (`AnchorFrag`), and `layout::sticky::update` moves the box with the code that moves a sticky box. If
the option does not fit at the new place, the next update makes a layout. `position-visibility` is in the same function:
the paint and the hit test do not see a hidden box.

**The limits for input that is not trusted.** A box has at most 64 options. The options of one layout make at most
1 Mi fragments, and the search for the anchors visits at most 1 Mi fragments. Each lookup of a name counts in the second
number (`anchor_walk`). After that, a box has its own style or no anchor. At most 64 scroll containers and 64 scopes of `anchor-scope` count.

**Not implemented, and differences.**

- `anchor-size()` in `calc-size()`.
- `CSSPositionTryDescriptors`: the `style` of a `CSSPositionTryRule` is a `CSSStyleDeclaration`.
- Only the default anchor moves the box when a container scrolls. A box that names two anchors follows the default one.
- A pseudo-element with an anchor does not keep its last option.
- A transform of an anchor in vertical writing does not count.

### The content keywords of a size

`width`, `min-width`, `max-width`, and `flex-basis` take `min-content`, `max-content`, `fit-content`, and
`fit-content(<length-percentage>)` (CSS Sizing 3, section 3.2; `style::Size`, `LayoutCx::keyword_width`;
tests: `crates/gloria/tests/sizing_keywords.rs`, `tests/pages/size-keywords.html`).

- `fit-content` is the max-content width, but not more than the available width and not less than the min-content
  width. `fit-content(L)` has the limit `L` in the place of the available width. `L` is a width of the box that
  `box-sizing` names, and a percentage in `L` is a part of the width of the containing block.
- A block, a float, an inline-block, an absolutely positioned box, and a grid item get the width of the keyword.
- In a row, the keyword of `width` or `flex-basis` of a flex item is its flex base size, and the keyword of
  `min-width` or `max-width` is its minimum or maximum. The available width of `fit-content` is the width of the
  container.
- The min-content and the max-content contribution of a box to its container read the keywords of the three
  properties (`LayoutCx::outer_intrinsic`). A flex container reads also the keyword of `flex-basis` of an item in
  a row.
- On the block axis a keyword is the height of the content. For `height` and for `flex-basis` in a column this is `auto`, but
  the computed value stays the keyword, so a flex item or a grid item with `height: min-content` does not stretch.
  `min-height` and `max-height` read the height of the content in `LayoutCx::clamp_height_in`, as in Chrome.
  `fit-content()` is the initial value there. A box whose container decides its height
  (the stretch, two offsets), and a container that needs its height before its content, make one more layout for the content
  (`LayoutCx::clamp_forced`): `BoxHeight::Content` gives it without the limits. With a ratio, the keyword names the height
  from the ratio. A grid with a definite height differs from Chrome, which takes the stretched rows as the content.
- `stretch` (CSS Sizing 4, also for `height`, `min-height`, and `max-height`; `-webkit-fill-available` is an alias)
  gives the margin box the size of the containing block. An `auto` margin is zero, and the collapse of margins has
  no effect on the size. The size is definite when the containing block has a definite size on the axis, so a
  percentage in the box has a base. If not, the value is the initial value of its property, as a percentage is.
  `LayoutCx::width_of` and `height_of` give the content-box size of a length, a percentage, and `stretch`.
  - The containing block of a flex item is the content box of the container, also in a container with more than one
    line. If the container has no definite cross size, the cross size of the item is `auto`, and `align-self:
    stretch` applies. The containing block of a grid item is its grid area.
  - An absolutely positioned box has the space between its offsets. An offset that is `auto` is zero, as for the
    width that shrinks to fit; the static position does not make the space smaller.
  - A block that makes its own formatting context has the space between the floats, as with `width: auto`.
  - A replaced element reads `stretch`, and its ratio gives the other size.
  - For the min-content and the max-content contributions, `stretch` is `auto` (or no limit).
  The tests are in `sizing_keywords.rs` and `tests/pages/size-stretch.html`.
- Not done: the content keywords for a replaced element (they are `auto`); each keyword for a table cell and for a
  column of a table; `flex-basis: content` (it is `max-content`); the function `stretch()`.

### Overflow and scrolling

- Each box fragment records its scrollable overflow rectangle. The rectangle has the place that the transform of a
  child gives to that child. A change of a transform runs no layout: the page calculates the rectangles again.
- The scrollable overflow of a scroll container has the padding at the end of its content (CSS Overflow 3, section 2.2;
  `Fragment::flow_area`). The content is the margin boxes of the children in the flow, without the offset of
  `position: relative`; for a block container also the collapsed margin at the end (`BoxFrag::flow_end`); for a grid, its
  tracks; for a multi-column container, its columns. Content that overflows a child has no padding after it. The page
  `scroll-size.html` of `crates/gloria-ref/tests/chrome` compares the sizes with Chrome.
- `overflow: hidden`, `scroll`, `auto`, `clip` clip the content to the padding box.
- `ComputedStyle::scrolls` is true for a scroll container (`hidden`, `scroll`, `auto`), and `clips_overflow` is true for
  `clip` too. A box with `clip` is not a scroll container: it makes no BFC, it keeps its baseline and its automatic
  minimum size, and a script cannot scroll it. `clip` can be on one axis only. If the other axis scrolls, `visible`
  becomes `auto`, and the axis with `clip` stays at zero.
- `overflow-clip-margin` moves the edge of the clip of `overflow: clip` on both axes and of paint containment
  (`Builder::clip_of`). It has no effect on a scroll container.
- The page keeps a scroll offset for the viewport and for each scroll container (by `NodeId`). The display list applies the offsets.
- The scroll origin is the start of the content (CSSOM View, section 4, "scrolling area"). The content of a box
  from left to right overflows to the right: the offset `x` is from zero to a positive number, and content at the
  left of the padding box cannot be reached. The content of a box with `direction: rtl` overflows to the left:
  `x` is from a negative number to zero, and content at the right of the padding box cannot be reached.
  `paint::build::ScrollRange` is the range of a box (`overflow_range`, `scroll_range`, `viewport_range`). The code
  that applies an offset subtracts it from the place of the content; it has no case for the direction.
- The content of a box with a vertical writing mode overflows at its block end and at its inline end: at the left
  and at the bottom for `vertical-rl` (`x` is from a negative number to zero), at the right and at the bottom for
  `vertical-lr`, at the right and at the top for `sideways-lr`. With `direction: rtl` the inline end is the other
  side of the vertical axis (`overflow_sides` in `paint/build.rs`).
- The direction of the viewport and of the initial containing block is the principal direction of the document
  (`direction::principal`): the computed `direction` of the `body` element, or of the root element if there is no
  `body` element (CSS Writing Modes 4, section 8). The box of the root element keeps its own direction.
- After each layout the page records the range of each box whose content overflows (`Core::scroll_areas`), and it
  puts the offset of each scroll container into its range. A write of `scrollLeft`, `scrollTop`, and `scrollTo`
  makes the layout current and puts the value into the range; an element that is not a scroll container keeps
  the offset zero. `scrollWidth` and `scrollHeight` are the client size plus the size of the range, also for a
  box with `overflow: visible`.
- Each change of a scroll offset gives a `scroll` event and a `scrollend` event in the next frame, one time for each
  scroll container (CSSOM View, section 13.1; `Page::scroll_events`). `Core::scroll_node` and `Core::scroll_to` are
  the only functions that write an offset, and they record the container (`Core::scrolled`): a scroll of a script, of
  the user, of the host, and a layout that puts an offset into its range. The events come in the order of the first
  changes, after the timers and before the animations and the animation frame callbacks. The event of the viewport
  is at the document and bubbles; the event of an element does not bubble. A scroll in a listener waits for the
  next frame. While a finger scrolls, `scrollend` waits until the finger leaves. Chrome gives the same lists, except
  that Chrome gives `scrollend` after its animation for a scroll of the wheel. The tests are `crates/gloria/tests/scroll_events.rs`.
- A text control scrolls its text with the scroll offset of its element, so `scrollTop`, `scrollHeight`, the scroll
  bars, the wheel, a finger, and the scroll events work as for another scroll container. The text is not in the fragment
  tree: the paint calculates the range (`Page::paint_text_controls`, `Core::text_ranges`), and
  `Core::measure_text` does it for a script that reads or writes the offset. An empty control has the range of its
  placeholder. `paint::build::range_of` gives the range of a fragment with this one. A `textarea` with
  `overflow: visible` computes to `auto`. An `input` has no scroll bar. The caret moves the offset at the next paint;
  Chrome moves it in the call of the script. The values are the values of Chrome
  (`crates/gloria-ref/tests/chrome/textarea.html`); `clientWidth` of an `input` has its padding, and in Chrome it has not.
- `Core::show_rect` (`scroll.rs`) is the one function that scrolls so that a place shows. `scrollIntoView`, the focus, a
  fragment, the caret, and the text search use it. It moves each scroll container around the element, from the inside
  to the outside, and then the viewport. It follows the containing blocks: a container that does not move the element
  does not scroll, and the viewport does not scroll for a box with `position: fixed`.
  - `block` and `inline` of `scrollIntoView` take `start`, `center`, `end`, and `nearest`; the defaults are `start` and
    `nearest`. The axes are the ones of the element, as in Chrome.
  - The focus and the text search move a place to the center if no part of it shows, and to the nearest edge if a part
    shows. `focus()` scrolls before the `focus` event, and `preventScroll` stops it. A popover or a dialog that closes
    gives the focus back without a scroll.
  - The documents around a frame scroll at the next `pump` (`Page::show_around`); in Chrome they scroll in the call. A
    script moves only the documents with the origin of its frame. The focus of the user and the caret move each document
    in which the frame has the focus. In Chrome, `scrollIntoView` in a frame of another origin
    scrolls the page too, and `focus()` there does nothing before an action of the user.
  - The transforms of the ancestors do not change the place.
  - The values are the values of Chrome (`crates/gloria-ref/tests/chrome/show-element.html`); the tests for frames are
    in `crates/gloria/tests/show_element.rs`.
- The viewport has the `overflow` of the root element, or of the first `body` child of an `html` root if the root has
  `visible` (CSS Overflow 3, section 3.3). The body keeps its own if the root or the body has containment, or if the body
  has no box. `visible` is `auto` for the viewport, and `clip` is `hidden`. The box of the element has `visible`: it does
  not clip, it does not scroll, and it makes no formatting context.
  - The cascade records it in `ComputedStyle::overflow_of_viewport` (`gives_overflow` of `css/cascade.rs`).
    `overflow_x` and `overflow_y` stay the computed values for `getComputedStyle`. The layout, the paint, and the input
    read `used_overflow`, `scrolls`, and `clips_overflow`. The code for the viewport reads `cascade::viewport_overflow`.
  - In standards mode, `scrollTop` and the members like it are those of the viewport only for the root element. In quirks
    mode, the body has them if it does not scroll by itself, and the root element has the offset 0
    (`$.viewportElement`).
- An element that is not a scroll container now keeps its offset, as in Chrome, and the offset has no effect
  (`DomTree::scroll_offset`). The offset is there again when the element scrolls again. The scrollable overflow of a
  scroll container has the border box of each box in its flow, also of a box without an area. Another box without an
  area does not count. The values are the values of Chrome (`crates/gloria-ref/tests/chrome/viewport-overflow.html`).
- The display list has the scroll bars (`Builder::bars` in `paint/build/parts.rs`). They are overlay scroll bars:
  they take no space in layout, and they are above the content of their box. An axis with `overflow: scroll` always
  has a track and a thumb. An axis with `overflow: auto` has a thumb if the content is larger than the box. `hidden`
  and `clip` have no bar. The viewport has the bars of its own `overflow` (above).
- A bar is 6 pixels thick, 2 pixels from the edge of the padding box, with round ends. The length of the thumb is
  the part of the content that shows (20 pixels or more), and its place is the scroll offset.
- A page can give the bars its own style ("The scroll bars with a style of the page", below).
- `scrollbar-width: none` and a `::-webkit-scrollbar` rule with `display: none` or a zero `width` or `height` hide
  the bars. `scrollbar-width: thin` makes them 4 pixels thick. `Page::set_scrollbars(false)` removes all bars for a
  host that draws its own.
- `scrollbar-color` gives the colors of the thumb and of the track. The track then shows also for `overflow: auto`. These
  bars take no space, so `scrollbar-gutter` has no effect on the layout.
- **The scroll bars with a style of the page** (`crates/gloria/src/bars.rs`). A rule for `::-webkit-scrollbar` that matches an
  element gives it scroll bars that take space, as in Chrome. `scrollbar-width` and `scrollbar-color` win over the rule.
  - The thickness is the `width` (the vertical bar) or the `height` (the horizontal bar) of `::-webkit-scrollbar`, with its
    limits. `auto` is 16 pixels, and a percentage is zero.
  - The space is between the border and the padding. The box tree gives the box a derived style with the space in
    `ComputedStyle::bars` (`DerivedPart::Bars`), and `border_widths` adds it. Thus the padding box, the percentages of the
    children, and `clientWidth` do not have it. The paint of the border and of the background uses `BoxFrag::own_border`.
  - The layout does not know the overflow before its end. `Core::layout_pass` reads the bars that show from the fragment
    tree (`Bars::settle`) and runs the layout again if the space changed, at most 8 times (`bars::MAX_PASSES`). The two bars go
    away together if the content fits without them. A bar that went away one time in an update stays when it comes back, so a
    layout that does not settle ends.
  - `scrollbar-gutter` reserves the space of these bars. `direction: rtl` puts the vertical bar at the left.
  - The parts are `-button`, `-thumb`, `-track`, `-track-piece`, `-corner`, and `::-webkit-resizer`. The states after a part are
    `:hover`, `:active`, `:enabled`, `:disabled`, `:horizontal`, `:vertical`, `:start`, `:end`, `:increment`, `:decrement`,
    `:no-button`, and `:corner-present`. `:single-button`, `:double-button`, and `:window-inactive` parse and match no part: the bars
    of the engine have no buttons of their own, and the host does not say if its window is active. A bar has the four buttons of
    WebKit with `display: block`; the page selects them with the states.
  - The styles of the parts have no style slot. The page makes them before a paint (`bars::Look`, `Core::show_bars`) and keeps
    them while the styles and the states are the same. Their bytes count for the layout limit. The paint and the hit test
    read one geometry (`styled_bars` in `paint/build/parts.rs`). A press on a button scrolls by 40 pixels.
  - Not done: the bars of the viewport and of a text control take no space (Chrome gives them space). The parts have no
    transitions, as in Chrome.
  - The values are the values of Chrome (`crates/gloria-ref/tests/chrome/scrollbar-parts.html`). The tests of the paint and of
    the input are in `crates/gloria/tests/scrollbar_parts.rs`.
- The user drags the thumb, and a press on the track scrolls by 0.875 of the scrollport, as in Chrome
  (`input/parts.rs`). The margins of a bar are a part of it. The press gives `pointerdown` and `mousedown` to the
  element, and no `click`. It moves no focus and no selection, and a listener that cancels `mousedown` does not stop
  it. A finger does not hit a bar: it scrolls the content. A press that stays on the track does not repeat.
  The two scrolls are scrolls of the user: they move the offset at once, also with `scroll-behavior: smooth`. While the
  user holds the thumb, the container does not snap and `scrollend` waits (`Page::holds_scroll`). A press on the track
  is a scroll with a direction for scroll snapping.
- A scroll container with `resize` has a handle of 15 by 15 pixels in the corner at the bottom side and at the end
  side (`Builder::parts`). A `textarea` has `resize: both`, and an `input` has no handle. A drag with the mouse or with a
  finger writes `width` and `height` into the `style` attribute, as Chrome does. The border box does not get smaller than
  the handle. The limits of the style (`min-width` and the others) apply in the layout and not to the new value.
- `paint::build::parts::find_parts` finds a part with the hit test of the paint order, so a transform, a clip, and a box
  above the part apply. During a drag, the document that has the part gets the pointer events, also when the
  pointer is over another frame (`Page::part_frame`). A new part that the user drags is a variant of `Part` and of
  `PartDrag`.
- The tests are `crates/gloria/tests/ui_props.rs`.

### Scroll snapping and smooth scrolling

`scroll.rs` has CSS Scroll Snap 1 and the smooth scrolls of CSSOM View. The tests are
`crates/gloria/tests/scroll_snap.rs`; the numbers are the results of Chrome.

- **One function.** `Core::move_scroll` is the scroll of a script (`scrollTo`, `scrollTop`, `scrollIntoView`), of the
  focus, of a fragment, and of a key. It puts the end of the scroll into the range and at a snap position. Then it
  writes the offset, or it starts a smooth scroll. The wheel, a finger, and `Page::scroll_to` write the offset at
  once, and they call `Core::user_scrolled`.
- **The areas.** The walk goes through the flat tree of the container, and it stops at an inner scroll container. An
  area is the border box after the transforms, with `scroll-margin`. The snapport is the scrollport without
  `scroll-padding`. The viewport has the properties of the root element; the properties of `body` do not go to it.
- **The snap position.** A scroll to a position ends at the nearest snap position. A scroll by a distance ends at a
  position in its direction, and `scroll-snap-stop: always` stops only such a scroll. `proximity` snaps if the
  position is nearer than a third of the snapport (the value of Chrome). An area that is larger than the snapport
  has each offset at which it fills the snapport as a snap position. An area must show on the other axis after the snap.
- **The user.** A container with snap positions follows the wheel, the finger, and the thumb of its scroll bar. 150 ms after the last scroll it
  goes to a snap position with a smooth scroll (`scroll::REST`). `scrollend` waits for the end.
- **A change of the layout** keeps the areas of each container (`Core::snap_again`): the offset follows the area. A
  container that did not scroll goes to its nearest snap position.
- **A smooth scroll** has the clock of the host, and `Page::pump` moves the offset. The time is between 50 ms and 1.5
  seconds: it grows more slowly than the distance. A script that reads `scrollTop` in the scroll gets the offset of
  the last frame. Each other scroll of the container ends it. The scroll gives a `scroll` event for each frame and one
  `scrollend`. `scroll-behavior` does not change the scroll of the user.
- **`overscroll-behavior`** `contain` and `none` are the same: the rest of a wheel or of a finger does not go to the
  containers around the box, and for the viewport of a frame it does not go to the document around the frame. The
  page has no effect at the end of a scroll range, so it does not tell the host the value of the top document.
- **The cost.** A page without `scroll-snap-type` does one test for each scroll container after a layout.

### Replaced elements

- `<img>`: the natural size comes from the decoded image and the pixel density of its source (see "Images" below).
- The sizes follow CSS 2.2 sections 10.3.2 and 10.6.2 with the intrinsic ratio. `object-fit` is `fill`, `contain`, `cover`, `none`, or `scale-down`. `object-position` puts the image in the content box.
- `aspect-ratio` replaces the intrinsic ratio of a replaced element, unless the value has `auto` and the content has a ratio.
  A box that is not replaced, with a ratio and an `auto` height, gets its height from its width; the content can make it
  taller if `overflow` is `visible`. A float, an inline-block, or an absolutely positioned box with a ratio, a definite
  height, and an `auto` width gets its width from its height, and so does a block in normal flow. The width is not less
  than the min-content width, unless the box clips its content or has a `min-width`. `min-height` and `max-height` limit
  an `auto` width through the ratio (`LayoutCx::limit_by_ratio`). The ratio is for the box that `box-sizing` names.
- `<canvas>` is a replaced box with the size of its bitmap: its `width` and `height` attributes, or 300 by 150 pixels
  (see "Canvas" below). The attributes are not presentational hints: they give the natural size and the ratio.
- `<video>` shows its frame (see "Media elements" below), or its `poster` before the first play (tests:
  `crates/gloria/tests/poster.rs`). The natural size of the box is the size of the video, and before the metadata the size of
  the poster. `object-fit` is `contain` in the style sheet of the user agent. The page loads the poster as the image of a style: with the policy of the document,
  and without an event for the element. Without a picture, the box is empty: 300 by 150 pixels, or its attributes.
- `<object>` is an empty box of 300 by 150 pixels or of its attributes.
- `<svg>` is a replaced box that shows a drawing (see "SVG" below).

### Images

**Formats.** `image::decode` gives 8-bit RGBA pixels. The first bytes of the data give the format, as the image
patterns of the MIME Sniffing standard say. The URL and the `Content-Type` header do not.

| Format | Decoder | Notes |
|---|---|---|
| PNG | zune-png | All color types and bit depths. A palette becomes colors. 16-bit samples lose their low byte. An animated PNG (APNG) shows its frames ("Animated images" below). |
| JPEG | zune-jpeg | Baseline and progressive; grayscale, YCbCr, CMYK, and YCCK. The orientation of the Exif data turns the image. |
| BMP | zune-bmp | |
| GIF | `animated.rs` | The frames on the logical screen, with the transparent color and with interlacing ("Animated images" below). |
| WebP | `webp.rs` | Lossy, lossless, and the extended format with an alpha plane. An animation shows its frames ("Animated images" below). |

| ICO, CUR | `ico.rs` | An `img` element shows the largest image of the file; of two images with one size, the one with more bits. |

No published `zune-*` crate decodes AVIF, so the engine does not decode it. An image of such a format is an image that
failed. An SVG file is an image: the engine draws it (see "SVG" below).

**ICO.** The decoder is code of this repository. An entry is a PNG file, or a BMP image without its file header with 1, 4, 8,
16, 24, or 32 bits. The mask of the entry gives the transparent pixels, except in an image with 32 bits that has alpha values.
An entry with another compression does not decode. The decoder reads at most 256 entries, and it tries at most 4: the best one
first. The size of an image has the limit of `image.rs` before the decoder allocates. The files of `crates/gloria/tests/ico/`
come from `make.py` of that directory, and the pixels of the test come from Chrome 159 (`crates/gloria/tests/icons.rs`).

**WebP.** No published `zune-*` crate decodes WebP, so the decoder is code of this repository (`webp.rs`,
`webp/vp8.rs`, `webp/vp8l.rs`, `webp/tables.rs`), as the decoders of GIF, Brotli, and WOFF 2 are.

- The container (WebP Container Specification): the simple lossy format (`VP8 `), the simple lossless format
  (`VP8L`), and the extended format (`VP8X`). The decoder does not read the `ICCP`, `EXIF`, and `XMP ` chunks, and
  it skips each chunk that it does not know. For an animation (`ANMF`), `image::decode` gives the first frame at its
  offset on a transparent canvas, and `animated.rs` reads the other frames ("Animated images" below). The size of a
  picture must be the size of the canvas, and a frame must be in the canvas.
- The lossy format is a key frame of VP8 (RFC 6386): the boolean decoder, 1 to 8 token partitions, segments, each
  intra prediction mode, the inverse DCT and the inverse Walsh-Hadamard transform, and the simple and the normal
  loop filter. The decoder makes the Y, U, and V planes without the loop filter, then it filters them (the intra
  prediction reads pixels that the filter did not change).
- The conversion to RGB uses the integer formulas of the reference decoder (libwebp): BT.601 with the limited
  range, and the "fancy" upsampling of the chroma planes (9/16, 3/16, 3/16, 1/16 of the four nearest samples).
  So the pixels of a lossy picture are equal to the pixels that `dwebp -nodither` gives. The reference decoder
  can add noise to hide bands (dithering); this decoder does not.
- The alpha plane of a lossy picture (`ALPH`): no compression or lossless compression, and the four filters
  (none, horizontal, vertical, gradient). The pixels are not premultiplied.
- The lossless format (RFC 9649): prefix codes, the color cache, backward references, the entropy image (more
  than one group of prefix codes), and the four transforms (predictor, color, subtract green, color indexing).
  A lossless picture whose header says that it has no alpha values is opaque.
- Data that ends early: the picture has the rows that the data has, and the other rows are transparent. A lossy
  picture counts rows of 16 pixels. Data that is not valid in another way gives an image that failed.

The data is not trusted:

- The decoder refuses a picture, a canvas, or a frame with more than 64 * 1024 * 1024 pixels (the limit of
  `image.rs`) before it allocates.
- No function of the decoder calls itself. The lossless format has images in an image, but the depth is 1.
- The input bounds each loop: a loop ends when the picture is complete or when the reader passes the end of the data.
- Working memory at the peak for N pixels, with the 4 N bytes of the result: 4 N bytes and the images of the
  transforms (about 0.75 N bytes if the file has each of them with the smallest block) for a lossless picture; 5.5 N bytes for a lossy picture, with an alpha plane
  or without one (the planes are 1.5 N bytes; the decoder of the alpha plane writes into the buffer of the result).
- The prefix codes of the lossless format: a file can state 65536 groups of 5 codes. A code uses 2 bytes for each
  symbol that it has, and the file must give the length of each symbol, so the size of the file bounds this
  memory. The fast table of a code has 512 bytes;
  the decoder makes these tables only if the picture has 4096 pixels or more for each group (or for 16 groups or
  fewer), so they are at most 0.63 N bytes or 41 KB.
- A bitmap is allocated with zero bytes and the decoder does not write the rows that the data does not have. So a
  small file that states a large size does not make the decoder write a large buffer.

`docs/performance.md` has the measured time and memory. The tests are `crates/gloria/tests/webp.rs`; the files
of `crates/gloria/tests/webp/` come from `make.py` of that directory, and each has the pixels of the reference
decoder as a PNG file.

**Animated images.** GIF, WebP (`ANMF`), and APNG files with two frames or more show their frames as in Chrome
(`crates/gloria/src/animated.rs`; tests: `crates/gloria/tests/animated_images.rs`). zune-png gives no frame of an APNG file
by its number, so `animated.rs` reads the `acTL`, `fcTL`, and `fdAT` chunks. For each frame it makes a PNG file with the
header of the file, the size of the frame, the `PLTE` and `tRNS` chunks, and the data of the frame, and zune-png decodes that
file.

- A canvas with the size of the picture gets the frames in order. Each play starts with a transparent canvas, so the first
  frame has the pixels of `image::decode`. The background color of a GIF file and of the `ANIM` chunk is not used: Chrome
  does not use it.
- The disposal of a frame changes its rectangle after the frame shows. GIF: 0 and 1 keep the pixels, 2 clears them, and 3
  and 4 bring back the pixels from before the frame. WebP: the disposal bit clears the rectangle. APNG: `dispose_op` 0, 1,
  and 2. A frame that brings back the pixels from before it, without a frame before it, clears its rectangle.
- The blend: a GIF frame goes over the canvas, and a transparent index keeps the pixel under it. WebP and APNG: the frame
  goes over the canvas with its alpha (the "OVER" operation of the PNG specification, without premultiplied colors), or it
  replaces the pixels of its rectangle ("do not blend" of WebP, `blend_op` 0 of APNG). Over a transparent pixel, a frame
  keeps its own color and alpha.
- The delay: GIF has hundredths of a second, WebP milliseconds, and APNG a fraction (a denominator of 0 is 100). A delay of
  10 ms or less is 100 ms, for each format (`DeferredImageDecoder::FrameDurationAtIndex` of Chromium).
- The number of plays, as in Chromium: a GIF file without the NETSCAPE2.0 extension plays one time, and a loop count of N
  plays N + 1 times. The loop count of WebP and `num_plays` of APNG are the number of plays. 0 means no end. At the end, the
  last frame stays.
- An APNG file whose `IDAT` picture is not a frame (its first `fcTL` chunk comes after the `IDAT` chunk) does not show that
  picture. A file with an `acTL` chunk after the `IDAT` chunk is a still image.
- A frame that is not valid, or a frame of WebP or APNG that is not in the canvas, stops the animation at the frame before it.
  A GIF frame that is larger than the logical screen is cut.

*The time.* The frames advance with the clock of the host. `Pictures::show` starts an animated image when a part of the
viewport shows it for the first time, and `Page::pump` calls `Pictures::tick`, which makes the next frame of each animated image
whose time came. `Pump::next_timer` has the time of the next frame only while the image shows: an image outside of the
viewport, an image without a box, and the images of a page that the host does not show (`Page::set_visible`) do not wake the
host, and their frames do not advance. After a pause the next frame comes, and its delay starts at that time: the page does not
make the frames that it did not show. A new frame needs no style, no layout, and no paint: `tick` puts the id of the new frame
into the items of the display list (`DisplayItem::Image` and the layers of a mask).

*The ids.* The first frame has the id of the file, because each play gives it the same pixels. Each other frame gets a new
id (`Pictures::new_id`), and the pixels of the frame before it go away. Thus an id never names other pixels.

*The memory.* The page keeps the file and the frame that shows, and the pixels of the rectangle of that frame if its disposal
brings them back. It does not keep the other frames: it decodes each frame when its time comes. The next frame uses the
buffer of the frame that shows; a copy is necessary only while a canvas reads the frame. Before the decode of a frame, the
page takes its work (`animated::Frame::work`) from the budget of the images, as for a first decode (`Pictures::reserve`). A
frame without room stops the animation, and the host gets `PageEvent::ImageOutOfMemory`. A frame that does not show can lose its
pixels as other images do; the animation then starts again when the image shows again. The reader of the frames keeps no
list: it reads one frame from its place in the file, so a file with 10000 frames needs no memory for them.

*What uses the frame that shows.* `img`, the images of CSS (backgrounds, `list-style-image`, masks, `border-image`, and
generated content), `drawImage`, `createPattern`, and `createImageBitmap` (as in Chrome; the HTML standard says the first
frame). An animated image shows all its pixels: it gets no smaller form ("The size of the pixels" below). These uses keep the
frame that shows when the page reads them: the icon of a mask of one color (`build::tints`), `shape-outside`, and the
pictures in a drawing of SVG. `prefers-reduced-motion` does not stop an animated image, as in Chrome.

**The memory of images.** One picture of 6000 by 4000 pixels has 96 MB of pixels, and a page can show hundreds. So the
images of a page have a budget (`crates/gloria/src/pictures.rs`): `Page::set_image_limit(bytes)`, with the default
`budget::DEFAULT_IMAGE_BYTES` (256 MiB). `Page::image_memory()` gives the bytes now and the largest value. The foreign
documents hold at most one half.

*What counts.* Each thing owns a `Charge`:

- The file of each image with its URL, and the document of each SVG file with the pictures in it.
- The decoded pixels of `img`, of the images of CSS (backgrounds, masks, `border-image`, `image-set()`, list markers, and
  generated content), of posters, and of `input type=image`.
- The drawings of SVG, and the copies of the canvases that the display list shows.
- The memory of a decoder while it works, also for an icon and for `createImageBitmap` of a Blob (`Header::work`).
- An icon until the host takes it.

An `ImageBitmap` and the source of a pattern are in the budget of the canvases. The document of an `svg` element is in the
layout limit.

*The size comes first.* `image::header` reads the size from the head of the file, and no decoder allocates before the check
of that size and of the budget. The natural size, the box, and the `load` event need no pixels.

*The pixels come late.* After the paint, `Pictures::show` walks the display list. It decodes each image that a part of the
viewport shows and that has no pixels. An image outside of the viewport or outside of a clip gets none. The walk follows the
transforms, and a blur or a shadow makes the clip larger. Below a projection and below an SVG filter, each image counts as
an image that shows.

*The pixels go away.* Above one half of the limit, the page frees the pixels of the images that do not show, the oldest use
first. They come again from the file when the image shows again, with the same id. The pixels that the current display list
shows stay: the page frees nothing that the viewport shows, so no picture flickers. An animated SVG file and a canvas have
their own rules ("Drawings" and "Canvas" below).

*The size of the pixels.* An image that shows smaller than its pixels gets a form with fewer pixels: each side is divided by
2, 4, 8, 16, 32, or 64, and each new pixel is the average of a block, with premultiplied colors. The form has at least one
pixel for each pixel of the device, so a new device pixel ratio, a zoom, or a transform can ask for a larger form. The form
has its own id, and the `source` of the item is in its pixels. The result is at least as good as the full picture: a host
that reads four pixels for each pixel of the screen skips the other ones, and the picture then has false patterns. These cases
use all pixels:

- A picture with less than 1 MiB of pixels.
- An item that shows less than one half of a side of the picture (a sheet of icons): an average would mix two icons.
- `image-rendering: pixelated` and `crisp-edges`, and an item in a projection.
- `drawImage`, `createPattern`, `createImageBitmap`, and `image` and `feImage` of SVG.
- An animated image: the next frame goes onto the full pixels of the frame that shows.

No decoder makes the small form directly: `zune-jpeg` has no scaled decoding. So the decoder needs the memory of the full picture
while it works, and the gain is the time after it.

*Above the limit.* There are three cases. In each of them the host gets one `PageEvent::ImageOutOfMemory` for each document, and
the log gets one `Error` line. The page works as before without the image, so the event is not `OutOfMemory`: a host that
leaves the page at that event keeps this page.

- The file has no room, or the decoder of the image needs more than the limit even for the smallest form: the image failed. It
  gets an `error` event and the box of a file that the page cannot decode. The files hold at most three quarters of the limit,
  so what shows has room for its pixels.
- The pixels of an image that shows have no room now: the image keeps its box and its natural size, `Page::image` gives
  `None`, and the next paint tries again. `drawImage` draws nothing.
- A picture in an SVG file has no room: the file failed.

*The files that nothing uses.* A script can load images without an end. When the files need more than three quarters of their
part, or when an image had no room, the page searches the documents for the images that no element of the tree and no style
uses (`Page::forget_images`). It forgets them until the images hold one half of the limit. The images that a script gave
to an element are the last ones, because the element can be outside of the tree. Such an element has no natural size after
that, and `drawImage` loads the image again.

*Files that are not valid.* A file whose decoder needs at most 1 MiB, and each ICO file, decodes when it arrives: a file that is not
valid gets an `error` event. A larger file gets its `load` event after its header. If its data is not valid, it has
its box and shows nothing, and `drawImage` throws an `InvalidStateError`. `decode()` of such an `img` resolves.

*The ids.* An id never names other pixels, also after a navigation. `docs/embedding.md`, section 3.2, has the rules for a
host.

*Measured* (macOS, `gloria-ref --replay`, 1280 x 800, the largest footprint of the process): people-news 121 MiB before and
60 MiB after; the other nine pages that were measured did not change by more than 9 MiB, because their images are small. A page
with 200 JPEG photos of 3000 by 2000 pixels (0.27 MB each) in boxes of 300 by 200, with a scroll to its end: 4678 MiB before and
154 MiB after. The largest
value of `Page::image_memory` of the 48 saved pages, with a scroll of each page to its end, is 162 MiB (pypi-login, one picture in its
decoder); the next is 98 MiB (oschina-login), and 41 pages need less than 20 MiB. With a limit of 32 MiB and two device pixels for each CSS pixel, three of these pages have
an image that does not show.

The tests are `crates/gloria/tests/image_memory.rs`.

**The source of an `img`.** `srcset::select` gives the URL and the pixel density of the source that an `img` shows:

1. If the parent is a `picture`, the `source` elements before the `img` come first, in order. A `source` is skipped
   if it has no `srcset`, if its `media` does not match, or if its `type` is a format that the engine does not
   decode (`image::decodes_type`). So a page that gives AVIF first, WebP second, and JPEG last shows the WebP.
2. If no `source` gives a candidate, the candidates are the `srcset` of the `img`, and its `src` with the density 1.
3. A candidate with a `w` descriptor has the density `w / source size`. The source size is the length of the first
   entry of `sizes` whose media condition matches. Without such an entry it is the width of the viewport.
4. The candidate with the smallest density that is not less than the device pixel ratio of the `Viewport` wins.
   If there is none, the candidate with the largest density wins.

The page loads only the source that the element shows. The natural size of the image is its size in pixels divided
by the density: an image of 200 pixels with the descriptor `2x` is 100 CSS pixels wide. `naturalWidth`,
`naturalHeight`, and `currentSrc` give the same values to scripts. `img.width` and `img.height` give the size of
the content box of a rendered image (HTML Standard, section 4.8.4.4). For an image that is not rendered, they give
the `width` and `height` attributes, else the natural size, else 0: the standard does not name the attributes, but
Chrome and Firefox read them (tests: `tests/dom_img_size.rs`). `width` and `height` of an `input type=image`
follow the same rules (section 4.10.5.1.20); an `input` of another type gives 0, as in Chrome and Firefox. A change of the viewport, of the device pixel
ratio, or of one of the attributes selects again; if the new source is not loaded, the page loads it and the element
gets a `load` or an `error` event. `input type=image` and the images of CSS have only one URL.

**The box of an `img`** (HTML standard, section 15.4.3):

| State of the image | Box |
|---|---|
| Decoded | A replaced box with the natural size and ratio. |
| No source, or the load is not complete | With a `width` or a `height` in the style: an empty replaced box of that size. Without: a box with the `alt` text. |
| The load or the decoding failed, and `alt=""` | An empty inline box. It has no size, also with `width` and `height`. |
| Failed, without a `width` and a `height` | A box with the broken-image icon and the `alt` text. |
| Failed, with a `width` or a `height` | A box of that size with the icon and the `alt` text. The box clips its content (`overflow: hidden`). |

The broken-image icon is 16 by 16 pixels with a gap of 4 pixels after it. Gloria draws it with `Rect`, `Border`,
and `Line` items. An image that is loading shows no icon.

The `width` and `height` attributes of an `img` give the declaration `aspect-ratio: auto W / H` (a presentational
hint). A box with a width from CSS and `height: auto` thus has its final height before the image loads.
If the `source` element that gives the image of a `picture` has `width` or `height`, its attributes are used in the
place of the attributes of the `img` (`srcset::dimension_source`).

**Lazy loading** (`crates/gloria/src/lazy.rs`; HTML Standard, "lazy loading attributes"; tests:
`crates/gloria/tests/lazy_loading.rs`, `lazy.html` of `crates/gloria-ref/tests/chrome`). An `img` or an `iframe` with
`loading="lazy"` loads its source only when its box is within 1250 px of the viewport, on each side. This is the value of
Chrome for a fast connection. A box around the element that clips its content (`ComputedStyle::clips_overflow`) must be
within the same margin. The rules:

- `Core::collect` lists the `img` elements of the document that wait, and `Page::sync_frames` lists the `iframe` elements.
  The lists are not roots of the collector: they are written again after each change of the tree, and the check reads
  only live nodes.
- After the update of each frame, `Page::pump` calls `Page::lazy_loads`. It compares the boxes of the last layout with the
  viewport only if the layout changed (`Core::layout_count`) or a scroll offset changed (`Core::scroll_node`,
  `Core::scroll_to`). A scroll makes no layout. The transforms are not applied.
- An element without a box (`display: none`, also in an element outside of the document) does not load. A box with
  `visibility: hidden` loads.
- An `img` element whose source the page has already loaded shows it at once (the list of available images). A new source
  of a lazy element waits again. The element records the source that it may load (`ElementData::lazy_source`).
- A waiting image is not complete, has no natural size, and has an empty `currentSrc`, as in Chrome. `decode()` waits for
  the load; it does not start it. `drawImage` draws nothing and does not start the load.
- A change of `loading` to another value starts the load of a waiting element, also outside of the document
  (`Core::loading_changed`).
- The load of a lazy image does not delay the `load` event of the document, as in Chrome (`Load::lazy`). A lazy frame that
  waits does not delay it either, and its element gets no `load` event. A frame that loads delays it.
  The request of a lazy load is open, so `Page::is_loading` is true while it runs.
- A frame with `srcdoc`, or without a URL, does not wait. A frame that loads later goes through `load_frame`, with the
  checks of its URL and of its sandbox. A frame whose element left the document does not load.
- `img.loading` reflects the attribute with the values `lazy` and `eager`. `iframe.loading` has the values of Chrome:
  `auto`, `eager`, and `lazy`, with the default `auto`.
- In a frame, the margin is around the viewport of the frame. The HTML Standard uses the viewport of the page.

`decoding` is read as an attribute (`img.decoding`).

`image-rendering` is an inherited property. `pixelated` and `crisp-edges` give `Sampling::Nearest` in the `Image`
item; `auto`, `smooth`, and `high-quality` give `Sampling::Smooth`. It applies to `img`, to background images, to
list marker images, and to the images of `content`.

### Font properties

A `FontQuery` has the families, the weight, and the style. The other font properties are in the group
`inherited.font` (`style/font.rs`). If one of them does not have its initial value, `font::font_of` gives the host a
`FontSettings` (`TextHost::font_with`): the width, the OpenType features, the axes, the optical size, and the synthesis.
A page that does not use them makes no settings, and a host that does not implement `font_with` ignores them.

- `font-kerning` and the `font-variant-*` properties become features. `font-feature-settings` is last in the list, so
  it has priority.
- `TextHost::font_abilities` says which parts the host reads. `CSS.supports` is false for a property whose part the host
  does not read (`properties::FONT_ABILITIES`). The abilities are those of the last page that the thread made.
- The functions of `font-variant-alternates` (`styleset(a)`, `swash(b)`, and the others) name numbers of an
  `@font-feature-values` rule (`css/feature_values.rs`). The cascade finds them and keeps the features in the style
  (`Alternates::features`): `ss01`, `cv01`, `swsh` with `cswh`, `salt`, `ornm`, `nalt`. The rules of the shadow tree of the
  element are before the rules of the document. The page does not know which font the host selects for a character: the first
  family of `font-family` that has a rule gives the numbers for all the text. A function has at most 100 names, and the
  rules of a tree have at most 10,000 names.
- `font-stretch` selects a face of the page (`@font-face` with `font-stretch`) before the style and the weight
  (`font::rank`), so it has an effect also if the host does not read the width of its own fonts.
- `font-size-adjust` is in the page: the x-height of `TextHost::metrics` gives a factor for the size. `PageText` gives
  such text a font id of its own (from 2^31), and `PageText::finish` writes the font and the size of the host into
  the display list. The computed `font-size` stays. `from-font` has no effect on the first font.
- `font-synthesis` is not a longhand of `font`. The other properties are: `font` gives them their initial values.
- The font of a 2D context of a canvas uses only the families, the weight, and the style.

The reference backend reads the width, the features, and the synthesis. cosmic-text has no interface for the axes, and
it makes no bold glyphs. The backend makes small capitals with 0.7 of the size for a font without `smcp` or `c2sc`.
The tests are `crates/gloria/tests/font_props.rs`, `crates/gloria-ref/tests/render.rs`, and the page
`crates/gloria-ref/pages/text.html`.

### Web fonts

`css/font_face.rs` parses an `@font-face` rule: `font-family`, `src` (`url()` with `format()`, and `local()`),
`font-weight` (one weight or a range), `font-style`, `unicode-range`, and `font-display`. A rule without a family or
without a source is dropped. `font.rs` has the faces of a document (`FontSet`) and the Text interface that the page
uses (`PageText`). The engine does not read a font file: the host gets the bytes.

- **The scope.** A document has one list of faces: the rules of the sheets of the document, then the rules of the
  sheets of each shadow tree in tree order. A rule of a shadow tree is thus known in the full document, as CSS
  Scoping says. A frame is a document: it has its own list, and it does not get the fonts of its parent.
  Two rules with the same descriptors are one face.
- **A font loads when text uses it.** After each layout, `FontSet::scan` reads the text fragments of the fragment
  tree (a list of work, not recursion). For each text it takes the families of the style before the first generic
  family, and for each family the faces whose weight and style fit best (CSS Fonts Level 4, section 5.2). A face
  whose `unicode-range` has a character of the text starts its load. Text without a box asks for no font.
  The value of a text control is not a text fragment, so it does not start a load.
- **The source.** The page takes the first `src` entry whose format the host reads (`TextHost::font_formats`).
  An entry without `format()` gets its format from the extension of its path (`.ttf`, `.otf`, `.woff`, `.woff2`); an
  entry whose format is not known is tried if the host reads a format. `local()` is never used: the page does
  not ask the host for a font of the system by name, which also gives a page no list of the installed fonts.
  If one file fails (the request, or the bytes), the page asks for the next entry that the host can use.
  The page decodes a WOFF 2 file itself (`woff2.rs`) for a host that reads TrueType and OpenType files but not
  WOFF 2: such a host gets the font file that the WOFF 2 file contains, of not more than 8 MiB.
- **The request.** The request has `ResourceKind::Font`. It is in CORS mode with the credentials mode
  `same-origin` (CSS Fonts Level 4, section 4.8.2): a request to another origin has the `Origin` header and no
  cookies, and its response needs `Access-Control-Allow-Origin` with the origin or `*`. A `data:` URL is a font
  file without a request. The `load` event of the window waits for the fonts that started before it.
- **The host.** The page gives the bytes and the descriptors of the rule to `TextHost::add_font`. The host answers
  with a `WebFontId`, or it refuses the bytes. From then on, each `FontQuery` of that document has the ids of the
  fonts for its families in `web_fonts`: only the faces with the best fit, a family of the query before the next
  one, and in one family the later rule first. The host does not match weights or families of web fonts: it uses
  the fonts of the list, in order, for the characters that they have and that are in their ranges.
  A font belongs to one document. `PageText` gives a query only the fonts of the document of the current frame,
  and it calls `TextHost::remove_font` when the rule goes away, when the document goes away, and when the page
  is dropped. Thus a font of one page never draws the text of another page.
- **`font-display`.** There is no block period: text always shows in the fallback font while its file loads, and
  layout runs again when the host has the font. `auto`, `block`, and `swap` take the font whenever it arrives.
  `fallback` takes it only in the first 3100 ms after the start of the request, and `optional` only in the
  first 100 ms. The clock of the host gives the time.
- **A font that fails.** The file did not arrive, the response did not allow the origin, the host refused the
  bytes, or a limit stopped it: the text keeps the fallback font, the console log gets one warning, and the
  page does not ask again for that face.
- **The limits.** The input is not trusted. The numbers are for a device with a small memory: an icon font and
  a text font in a few weights fit, a set of CJK fonts does not.

  | Limit | Value |
  |---|---|
  | `@font-face` rules of one sheet, and of one document (`MAX_FONT_FACE_RULES`) | 256 |
  | Size of one font file (`MAX_FONT_FILE_BYTES`); the page cancels the request at this size | 2 MiB |
  | Font files that one document asks for (`MAX_FONT_FILES`) | 16 |
  | Sum of the sizes of the font files of one document (`MAX_FONT_BYTES`) | 8 MiB |

  The host parses the file, so the host has the limits for the content of a file. The reference backend makes
  a WOFF file into a font file of not more than 8 MiB (`gloria_ref::woff::MAX_SFNT_BYTES`).
- **The reference backend.** `CosmicText` reads TrueType and OpenType files, and WOFF 1 files: `woff.rs` makes the
  font file that a WOFF file contains, with `zune-inflate` for the tables. It gets the font of a WOFF 2 file from the
  page, which decodes it. The database of cosmic-text gets
  each face under a private name that no style can select. cosmic-text keeps the bytes of a face that it
  shaped, so `remove_font` does not free them in the reference backend.

**The CSS Font Loading API.** `FontFace`, `FontFaceSet` (`document.fonts`), and `FontFaceSetLoadEvent` are in
`js/fonts.js` and `js/fonts.rs`. A face of a script is a face of the `FontSet` of its document, as the face of a
rule is: each face has a number (`font::FaceId`), and the `FontFace` object of a script holds a handle of its face.

- **The source.** A string is a list of `url()` entries with the grammar of `src`; the base URL of the document
  resolves a relative URL. A string without a `url()` entry is a syntax error: `local()` is never used, as for a
  rule. An ArrayBuffer, a SharedArrayBuffer, or a view is the data of a font: the constructor gives a copy of the
  bytes to `TextHost::add_font` at once, and the status is `loaded` or `error` when the constructor returns.
- **The descriptors.** `css/font_face.rs` checks each value with the grammar of its descriptor
  (`valid_descriptor`): `style`, `weight`, `stretch`, `unicodeRange`, `featureSettings`, `variationSettings`,
  `display`, `ascentOverride`, `descentOverride`, and `lineGapOverride`. A value that does not match makes the face
  fail in the constructor (status `error`, each attribute the empty string, `loaded` rejected with a `SyntaxError`),
  and a setter throws a `SyntaxError`. The family is the text of the script, as it is. An attribute gives the text
  that the script gave. The engine reads the family, the weight, the style, the ranges, and `display`; the host gets
  the family, the weight, the style, and the ranges with the bytes.
- **The set.** `document.fonts` has the faces of the rules of the document first, in the order of the rules, then
  the faces that a script added, in the order of `add`. A face of a rule ("CSS-connected") gets its object when a
  script reads the set; the set reads the faces of the rules after the style is current. `add` of such a face
  throws `InvalidModificationError`, and `delete` gives false. A face of a script that is in the set takes part in
  the font matching of its document as the face of a later rule does: `FontSet` gives the host its font in the
  same list, and a face that waits loads when text uses it. A face that leaves the set leaves the font matching.
  The iterators of the set are iterators of a copy of its list.
- **The states.** Rust changes the state of a face; the page calls `hooks.fontsUpdate` at the next `pump` after a
  change (`Core::fonts_changed`, after the update of style and layout). The hook settles the promises of the
  faces, updates the lists of the set (CSS Font Loading, section 2.4), and fires the events. The set is `loaded`
  when no face of the set loads and the document is complete; `ready` is then resolved. The set fires `loading`
  when it switches to `loading` because a face of the set loads, and then `loadingdone` and `loadingerror` when it
  switches back. A switch that only waited for the document fires no event.
- **`check` and `load`.** The font is a value of the `font` property (`css::cascade::canvas_font`); a keyword
  that each property has, `!important`, and a value that does not parse give a `SyntaxError`. The faces are the
  faces of the set that the font matching of the layout selects (`FontSet::matching`): for each family before
  the first generic family, the faces with the best fit, whose ranges have a character of the text. `check` is true
  if each such face is loaded; `load` loads them.
- **The memory.** A face of a script has a record in Rust while its object lives: the collector frees the
  handle, and the next new face removes the records of the freed handles and their fonts from the host. A
  document has at most 1024 such faces at one time (`MAX_SCRIPT_FACES`). The data of a face counts in the Blob
  budget ("The memory of messages and of Blob objects", section 9) while the host has its font: the data is
  binary data of a script that the page keeps outside of the heap, as the bytes of a Blob are. Above the budget
  or above the number of faces, the constructor throws a `RangeError`. Data larger than one font file
  (`MAX_FONT_FILE_BYTES`) makes the face fail. A face from a URL has the limits of the files of a document, and
  its request is the request of a rule (CORS mode, the credentials mode `same-origin`).
- **Not implemented.** A setter of a face of a rule changes the text that the script reads, not the rule. A change
  of `unicodeRange` after the host has the font does not reach the host. The set of a document that a script
  made keeps a list only: it is always `loaded`, and `check` and `load` find no face. `new FontFaceSet()` throws a
  `TypeError`.
- **Workers.** The global scope of a worker has the API too (`self.fonts`, `FontFace`): its set has only the
  faces that its scripts add, it does not wait for a document, and its faces are for the text of its canvases
  (`crates/gloria/tests/worker_canvas.rs`).

The tests are `crates/gloria/tests/fonts.rs` (with `FixedText::with_web_fonts`), `crates/gloria/tests/font_loading.rs`,
and `crates/gloria-ref/tests/web_fonts.rs`; the page is `crates/gloria-ref/pages/fonts.html`. Its font, "Gloria Blocks",
is a font of this repository: the test makes its bytes.

### SVG

No permitted crate reads SVG. The engine has its own reader, renderer, and rasterizer in `crates/gloria/src/svg/`.
A drawing is an RGBA image of the page, like a decoded PNG. The display list has no item for SVG, and the host
interfaces did not change: the host draws an `Image` item.

| File | Content |
|---|---|
| `xml.rs` | The XML reader for an SVG file. It has no recursion. It does not load a DTD or an external entity. |
| `style.rs` | Lengths, colors, paints, transforms, and the presentation attributes. |
| `sheet.rs` | The styles of an SVG file that has CSS. |
| `path.rs` | Path data with all commands, arcs, the basic shapes, and the change of curves to lines. |
| `stroke.rs` | The outline of a stroke: caps, joins, the miter limit, and dashes. |
| `raster.rs` | The rasterizer: 16 lines for each row of pixels and an exact part of each pixel in the row. The fill rules are `nonzero` and `evenodd`. It has layers, masks, and gradients. |
| `render.rs` | The walk through the tree of a document. |
| `text.rs` | The layout of `text`, `tspan`, and `textPath`. |
| `server.rs` | Patterns, the `image` element, and the conditions (`systemLanguage`). |
| `marker.rs` | The vertices of a path and the markers on them. |
| `filter.rs` | The `filter` element: `Renderer::graph` reads it into an `SvgFilter`, and `SvgFilter::run` applies it. |
| `inline.rs` | The `svg` element of an HTML document, and the store of the drawings of a page. |

**The two sources.** One renderer draws the two:

1. An SVG file. It is an image in each place for an image: `img`, `srcset` and `picture`, `background-image`,
   `list-style-image`, `content: url()`, `input type=image`, and a `data:` URL. The page takes a response as an SVG
   file if the image decoders do not know the first bytes and the bytes are an XML document with the root `svg`.
   The content type has no effect. The natural size comes from `width`, `height`, and `viewBox` (CSS Images 3,
   section 5.2): a file with only a `viewBox` has a ratio and no size, and a file with nothing is 300 by 150.
   An image with only a ratio is as wide as its containing block lets it be, also if it floats or is an
   inline-block or an absolute box (CSS 2.2, section 10.3.2). It adds no width to a box that shrinks to fit: its
   min-content width and its max-content width are the width that `min-width` or `min-height` gives, or zero. So an
   icon of this kind that is alone in a float is not visible, and one next to a text of 120 pixels is 120 pixels wide.
   CSS Sizing 3, section 5.1, gives it the width of the initial containing block as its max-content width. Chrome does
   not do that, and neither does Gloria: pages are made for the browsers that people use, and the text of the
   specification makes the float as wide as the page. A percentage in `width` gives a max-content width of 300 pixels,
   or the width from the ratio if the height is definite. An item that stretches in a row of a flex container with a
   definite height has the width from the ratio. The results were compared with headless Chrome for 24 kinds of
   containers and 19 styles of the element. An `svg` element with only a `viewBox` has the same rules. As a
   background, the image has the size of `contain`. The file has its own style sheets (`<style>`); the styles of the page do not apply in it
   ("The styles of a file").
2. An `svg` element in an HTML document. It is a replaced inline box. The `width` and `height` attributes are
   presentational hints, and the `viewBox` gives the ratio. The cascade of the page computes the styles of the
   elements in it: the presentation attributes are presentational hints, and the rules of the document, the
   `style` attribute, `:hover`, `currentColor`, and inheritance from HTML apply. A `style` element in an `svg`
   element is a style sheet of the document. The SVG properties are `fill`, `stroke`, `fill-opacity`,
   `stroke-opacity`, `stroke-width`, `stroke-linecap`, `stroke-linejoin`, `stroke-miterlimit`, `stroke-dasharray`,
   `stroke-dashoffset`, `fill-rule`, `clip-rule`, `stop-color`, `stop-opacity`, `text-anchor`, `dominant-baseline`,
   `alignment-baseline`, `baseline-shift`, `marker-start`, `marker-mid`, `marker-end`, `paint-order`,
   `vector-effect`, `shape-rendering`, `mask-type`, `transform-box`, `color-interpolation`, `color-interpolation-filters`, `flood-color`, `flood-opacity`, and
   `lighting-color`. A computed style keeps the text of their values. The font properties,
   `letter-spacing`, `word-spacing`, `direction`, and `text-transform` are the ones of CSS; a number without a unit
   is a number of pixels in their attributes. `clip-path`, `mask`, and `filter` are the properties of CSS. Of `clip-path` and
   `mask`, only the form `url(#id)` has an effect on an element in an `svg` element.
   `transform`, `translate`, `rotate`, `scale`, and `transform-origin` apply to the elements in an `svg` element
   (`Renderer::css_transform`): the result is flat, and the attribute `transform` gives the value if no declaration
   does. The user agent style sheet gives the shapes the origin `0 0`, and these styles share one group of rare
   properties (`ComputedStyle::share_svg`). The percentages use the size of the viewport (`transform-box: view-box`, the
   initial value) or the bounding box of the element (`fill-box`, `content-box`). `border-box` and `stroke-box` are not done.
   A reference (`use`, a paint, a clip path, a mask, a marker, a filter) can name an element of another `svg` element of the same
   document, also one with `display: none`. In a shadow tree, it names an element of the same shadow tree, as in
   Chrome. The elements in an element with `display: none` have no style slot in the tree. The store computes the
   styles of the ones that a drawing shows (`RuleSet::hidden_styles`) one time for each version of the tree and of
   the rules, for at most 20 000 elements.

**The styles of a file.** The cascade of the page (`css/`) computes the styles of an SVG file too. `svg/sheet.rs` makes a
document of its own for the file: a DOM tree in a new heap, without bindings, so no script can run and no rule starts a
request. The results are the computed styles, and `inline::spec_of` reads them as for an `svg` element of a page. So a
file has each selector, `@layer`, `@media`, `@supports`, `@scope`, `@property`, nested rules, `var()`, and the math functions, and
a new feature of CSS needs no code for files.

- Only a file with CSS has this document: a `style` element, a `style` attribute, or a presentation attribute with a
  function (`calc()`, `var()`, `light-dark()`, and the others; not `url()`, `rgb()`, and `hsl()`). For the other files, `style::apply_attributes`
  reads the attributes. The document of a file costs 0.5 ms and 400 KB, and 1000 elements cost 2 ms more. The old small parser of
  selectors needed less, but it had 4 kinds of selectors and no at-rule. The document goes away after the cascade if the file has no animation.
- The user agent style sheet of a file has only the rules for SVG (`ua::svg_sheet`).
- The viewport of the media queries and of `vw` is the box of the image in CSS pixels, as in Chrome. `prefers-color-scheme` is the used
  color scheme of the element that shows the image; if `color-scheme` is `normal` for it and for the page, it is the
  scheme that the user prefers. The scheme changes nothing else in the file: `light-dark()` and `currentColor` follow
  `color-scheme` of the file. The other media features have the values of the page.
- One file can thus have more than one look (`inline::Look`). `Css::device_of` gives a feature that the sheets do not
  read a fixed value, so the images of most files share one document. A look stays while a drawing of it shows, and it
  holds a `Charge` of the layout limit. The charge has the texts of the custom properties, the lists, the pseudo-elements, and the
  keyframes too. All looks of a page have at most one quarter of the limit (`LOOK_PART`), so the drawings and the boxes keep their room.
  Without room, and while the drawings wait, the image shows the first look: the
  natural size and the light scheme. A file in a file and a file in a canvas always show this look.
- The natural size comes from the attributes only. `display` has no effect on the root element. `background-color` of the root fills the
  image, and `transform` of the root moves the content, as in Chrome. Not done: `background-image`, the border, and `clip-path` of the root.
- Not done: a `foreignObject`.

*Animations in a file.* A file with `@keyframes` or `@starting-style` keeps the document of its styles (`sheet::Styler`) in its look
while an animation runs. The document has an `Animator` of its own (section 5, "Transitions and animations").

- The time starts at the first paint of the file, and all images of the file share it, as in Chrome. The animations of SVG
  (`animate`) have the same time, and they run on the result of CSS.
- `Store::look` moves the animations at a paint (`Css::step`). Only the nodes whose style changed get new properties.
  The store asks for the next frame only for a drawing that the viewport shows (`inline::Shown`): not for one below the
  viewport, in a box that clips it, or in a frame that does not show. An image that shows again continues at the
  time of the file. An animation with `steps()` asks only for the time of its next step (`Animator::next_wake`).
- `prefers-reduced-motion` has the value of the page.
- The document of the styles is in the `Charge` of its look. A new animation, a keyframe, and each frame of an effect cost steps
  (`Animator::frame_steps`). A frame is in "The work of a page": a heavy file gets fewer frames.
- A canvas and a file in a file show the file without its CSS animations.

*The copies of `use`.* A copy inherits from its `use` element only the properties that the element does not declare.
A drawing has only the properties whose value is not the one of the parent. So `InheritedStyle::declared` has one bit for each
property (`Prop::drawing_bit`) that an element declares with the value of its parent, and `inline::spec_of` keeps it. A new inherited
property of a drawing needs a bit and a line in `ComputedStyle::same_drawing`.

*Differences from Chrome that stay.* A selector matches the original element, not its copy in a `use` element, and an animation
runs on the original. Chrome does not draw a link in a link. Chrome ignores
the `clip-path` of a `clipPath` that names itself, and the `mask` of the content of a `mask` that names it; here the element does not show.

The tests are `crates/gloria/tests/svg_css.rs` and `tests/svg_css_review.rs`. The colors of `svg_css/cases.txt` and of
`svg_css_review/random.txt` (random files of `chrome.py`) are the ones of Chrome.

**Drawings.** The paint asks the store of the page (`svg::inline::Store`) for a drawing of a source at the size of
its box in device pixels. The store keeps a drawing by its source and its size, so a new size or a new device pixel
ratio makes a new drawing. For an `svg` element, each paint builds the tree of the element again and compares it
with the last one; a change drops the drawings of the element. After the paint, the store frees each drawing that
the display list does not show. The pixels of a drawing are in the limit of the images ("The memory of images"), and they
stay while the display list names the drawing.
The base image of an SVG file (`Page::image` with the id that the layout uses) is empty; the items of the display
list name the drawings.

**What the renderer draws.** `svg` (also inside another), `g`, `a`, `switch`, `image`, `path`, `rect` with
round corners, `circle`, `ellipse`, `line`, `polyline`, `polygon`, `use` with `defs` and `symbol`, `viewBox` with
`preserveAspectRatio`, the `transform` attribute with all functions, `fill`, `fill-rule`, `fill-opacity`, `stroke`
and its properties, `opacity` of a group, `mix-blend-mode`, `isolation`, `display`, `visibility`, `linearGradient` and `radialGradient`
(`gradientUnits`, `gradientTransform`, `spreadMethod`, and `href` to another gradient), `clipPath`
(`clipPathUnits`, `clip-rule`, and a clip path on a clip path), `mask` (the luminance or the alpha of its content in
its region), `pattern`, `marker`, `filter`, `paint-order`, `vector-effect: non-scaling-stroke`, the CSS colors, and lengths
with units and percentages.

- **`pattern`.** The renderer draws one tile into its own buffer with the resolution of the drawing, and the buffer
  is the paint of the shape. The origin of the content is the corner of the tile, as in Chrome. All attributes are
  done, and `href` to another pattern. The content outside of the tile does not show (`overflow` has no effect).
- **`marker`.** `orient` (`auto`, `auto-start-reverse`, an angle), `markerUnits`, `viewBox`, `refX` and `refY` with
  keywords, and `overflow` are done. The curves of one arc have no vertex between them. Not done: `context-fill` and
  `context-stroke`.
- **`image`.** In an SVG file, only a `data:` URL has a picture: the engine decodes it when it reads the file, and no
  other URL starts a request. In an `svg` element, the page loads the file as it loads the file of an `img` element:
  with the security policies, the referrer policy, the cache, and the `load` and `error` events. The element is an
  image source of a canvas with the origin-clean flag of its file. An SVG file as the picture is drawn at the size
  that the page shows, with its own ids and with the fonts of the host. An SVG file without a `viewBox` keeps its
  ratio; Chrome stretches it for `slice`. Not done: `image-rendering`.
- **`filter`.** All primitives of Filter Effects 1 are done: `feBlend`, `feColorMatrix`, `feComponentTransfer`,
  `feComposite`, `feConvolveMatrix`, `feDiffuseLighting`, `feDisplacementMap`, `feDropShadow`, `feFlood`,
  `feGaussianBlur`, `feImage` (a picture, not an element), `feMerge`, `feMorphology`, `feOffset`,
  `feSpecularLighting`, `feTile`, and `feTurbulence`, with `filterUnits`, `primitiveUnits`, the subregions, the named
  results, and `color-interpolation-filters` (linear colors at the start). The element goes into a buffer with the
  resolution of the drawing. An element with a turn gets a straight buffer, and the result turns. A filter without a
  primitive or without an area hides the element, and a reference to an element that is not there has no effect. The
  edge of a filter region is at whole pixels; Chrome makes a soft edge. Not done: `BackgroundImage`, `FillPaint`,
  `StrokePaint` (the input is then the result before it), `edgeMode` of `feGaussianBlur` (as in Chrome), and
  `kernelUnitLength`.
- **`shape-rendering`.** `crispEdges` and `optimizeSpeed` draw a shape without soft edges: a pixel is in the shape if its
  middle is in it (`raster::scan`). A line thinner than one pixel gets one pixel and less opacity. A clip path and text
  keep soft edges. All this is as in Chrome. `geometricPrecision` is `auto`.
- **`outline`.** Each element can have an outline, and the focus ring is one (`svg/outline.rs`). It is a rectangle around the bounding
  box with the strokes, in the coordinates of the element and after its content. The clip path of the element makes the box
  smaller. The opacity, the filters, and the clip path do not apply to the outline. All this is as in Chrome. The outline of an `a`
  or `tspan` element in a text is one box around its text, also for more than one line. `groove`, `ridge`, `inset`, and `outset` are `solid`.
- **Conditions.** `systemLanguage` reads the languages of the page (`NavSettings::accept_language`). An element with
  `requiredExtensions` does not show. `switch` shows its first child that the engine can draw and whose conditions
  are true: it skips a `foreignObject`.

**Text.** The shapes of the glyphs come from `TextHost::outline`, as for a canvas. A host without outlines (the
default of the interface) shows no text in a drawing; the other shapes show. `text.rs` makes runs: the host shapes a
run as one piece, so kerning and ligatures apply in it. A character with a position in `x`, `y`, `dx`, or `dy`, with
a rotation, or on a path starts a run of its own. Done: the position lists of `text` and `tspan` (the index counts
UTF-16 code units of the text after the white space rules), `rotate`, `textPath` with `href`, `startOffset`, and
`pathLength`, `text-anchor` for each chunk, `dominant-baseline`, `alignment-baseline`, `baseline-shift`,
`letter-spacing`, `word-spacing`, `textLength` with `lengthAdjust`, `xml:space` and `white-space`, text from right
to left with the bidirectional algorithm, a fill and a stroke with a paint server (the bounding box is the one of
the full text), and text in a `clipPath`. The engine asks for outlines at font sizes from 4 to 1000 pixels and
scales the result for another size. The text of an `svg` element uses the web fonts of the document, and the page
loads them for it. An SVG file has only the fonts of the host: a document must not give its fonts to a file of
another origin, and a file loads nothing. Not done: `writing-mode`, `unicode-bidi`, `text-decoration`, a color glyph
(it has no outline), `side` and `method` of `textPath`, and the opacity of a `tspan`.

**What it does not draw.** Each of these shows nothing; none of them is a wrong shape:

- `foreignObject`.
- A script in an SVG file, and each event handler attribute of a file: they never run.
- A reference to another file (`use href="icons.svg#a"`, `fill="url(other.svg#g)"`, `@import`, an external entity).
  An SVG image starts no request.

**SVG animations.** `animate`, `set`, `animateTransform`, and `animateMotion` run in an `svg` element and in an SVG file
(`svg/smil/`). Nothing runs for a drawing without such an element.

- A `Timeline` has the time of one outermost `svg` element or of one file. The time starts at the first paint of the
  element or of the file, and it follows the clock of the page with a precision of 0.1 ms. The store keeps the timeline
  while the element is in the document, also when a script changes the content. An animation starts again only if its
  timing attributes change.
- `begin` and `end` are lists of offsets, `indefinite`, and times of other animations (`a.end + 0.2s`), also in a
  circle. `Timeline::advance` runs the ends of the intervals in the order of their times. `dur`, `repeatCount`,
  `repeatDur`, `max`, `restart`, and `fill` are done.
- The values are `values`, `from`, `to`, and `by`, with `keyTimes`, `keySplines`, `calcMode`, `additive`, and
  `accumulate` (`svg/smil/value.rs`). Two values have values between them if the text around their numbers is the same
  (`path::template`), or if they are colors. Path data needs the same commands. Other values change at the middle.
- At a paint, the timeline gives a copy of the document with the animated values in the attributes and in the
  presentation properties. The store compares it with the last one, and a new picture gets a new drawing. The page asks
  for the next frame after 16 ms, or it sleeps until the next change if no value moves (`Store::wake`). It does not wake for a
  drawing that the viewport does not show.
- All uses of a file on a page have one time. A canvas, and a file as the picture of another SVG document, show the
  file without its animations.
- `pauseAnimations`, `unpauseAnimations`, `animationsPaused`, `setCurrentTime`, `getCurrentTime`, `beginElement`,
  `endElement`, and their forms with an offset are done. `getCurrentTime` starts a timeline for an element without one.
- The hit test finds a shape at its animated place. The DOM functions do not: `animVal`, `getBBox`, `getCTM`, and
  `getComputedStyle` give the values without the animation.
- Not done: the events (`begin="click"`, `beginEvent`, and the others), `repeat(n)`, `min`, `wallclock()`, `keyPoints`
  without `keyTimes`, the key times of `animateMotion` with a path and without `keyPoints`, values between a
  length and a percentage, `animate` of the `filter` and `mask` elements that only an HTML box uses, and an animation that
  names an element of another `svg` element.

The tests are `crates/gloria/tests/svg_animation.rs`.

CSS animations and transitions apply to an `svg` element of a document and to an SVG file ("Animations in a file"). `fill`, `stroke`, `stop-color`,
the opacities, `stroke-width`, `stroke-miterlimit`, `stroke-dasharray`, and `stroke-dashoffset` have values between two
values (`animate::svg_value`). Two lists of dashes need the same number of values and the same units. The geometry
properties of CSS (`cx`, `cy`, `x`, `y`, `r`, `rx`, `ry`, `d`) have values between two values too. A transition
starts at the value of the attribute (`svg::inline::fill_geometry`).

**The SVG DOM.** Each element has its interface (`js/mod.rs`, `SVG_ELEMENTS`), and `js/svg.js` has the members. A member
that reads one attribute (`SVGAnimatedLength`, `SVGAnimatedEnumeration`, and the others; also the members of the filter
primitives) is a row of the table in `js/reflect.rs` with `Kind::Svg`: `kinds` in `js/svg.js` makes its object.

- The attribute of the element is the state. An object of `baseVal` reads the attribute at each access, and a change
  writes the attribute. `animVal` is the same object as `baseVal`. `viewBox.baseVal` is a `DOMRect`, `SVGPoint` is
  `DOMPoint`, and `SVGMatrix` is `DOMMatrix`, as Geometry Interfaces says. The matrix of an `SVGTransform` is a copy.
- A list (`points`, `transform`, `x` of a text) keeps its items while the text of the attribute is the same.
- The geometry (`getBBox`, `getCTM`, `getScreenCTM`, `getTotalLength`, `getPointAtLength`, `isPointInFill`,
  `isPointInStroke`, and the places of the characters of a text) is in `svg/geometry.rs`. The page makes a small
  document for one element (`inline::Store::branch`): the elements around the element without their other children, the
  element, its descendants if the answer needs them, and the targets of `use` and `textPath`. Thus a loop over the
  elements does not copy the drawing for each one. The page keeps the lines of the last `path`, `polyline`, or
  `polygon` that a script measured, for a loop over its points.
- `getBoundingClientRect` and `getClientRects` of an element in an `svg` element give its bounding box without the
  stroke. `getCTM` goes to the nearest viewport, and the matrix of an `svg` element has its own `viewBox`, as in Chrome.
- The work is steps of the task: the elements, the points, the characters, and a part of the bytes of the attributes
  (`Geometry::steps`). A script can read the places of at most 4096 characters of one text.
- Not done: `getIntersectionList`, `getEnclosureList`,
  `checkIntersection`, `checkEnclosure`, the assignment `list[i] = item`, and the zoom of a drawing
  (`currentScale` is 1).
- A list reads its attribute again only when the version of the tree changed (`$.svgVersion`), and it keeps the text of
  each item. `getAttribute` and `setAttribute` count a value of 64 bytes or more as steps. Thus a loop over a list costs
  what it reads. A member of an SVG interface needs an element of SVG as `this` (`svg_el` in `js/svg.rs`).

**Links.** An `a` element of SVG with `href` or `xlink:href` is a link, also with an empty value.
`navigate::link_href` is the one function that decides if an element is a link, in HTML and in SVG. The click, the Enter
key, the focus, the drag, `:link`, and the cursor ask it, and `Page::follow_link` does the rest: the checks of the sandbox, the target,
`download`, the referrer, and the `javascript:` URLs are the ones of HTML. The user agent style sheet gives such a link
the cursor and no color, as Chrome does. An animation of `href` changes the drawing and not the link.

- An element of a drawing has no box. It takes the focus if the drawing shows it (`svg::inline::rendered`), so not in
  `defs`, and not with `display: none` or `visibility: hidden`. `Core::svg_rect` gives its place: the scroll to the
  focus and to a fragment use it.
- The focus ring is the `outline` of the element ("What the renderer draws").
- A link in the copy of a `use` element is a link too. The copy has no nodes in Gloria: the `use` element is the target of the
  events, and it has the focus, as a shadow host in Chrome. The hit test gives the link around the shape at the point
  (`Page::link_in_copy`), and the Enter key follows the first link in the copy (`svg::inline::Copies`). The page gives the
  link to the dispatch of its own `click` event (`DocumentData::copied_link`), so an event of a script follows no link of a copy.
- Not done: the listeners of an original element do not run for its copies. Thus a listener that cancels the clicks on a link does
  not cancel the click on a copy. A drag that starts on a copy gives no link. `document.links` has no element of SVG, and the element has no `click()`, as in Chrome.

The tests are `crates/gloria/tests/svg_links.rs`.

**The hit test.** The target of a pointer event and of `elementFromPoint` is the shape that shows last at the point
(`Renderer::hit`). The hit test of the page asks for the shape when the point is in the content box of an outermost `svg`
element (`PaintInput::shape`), and `Core::hit_path` gives the element after the boxes. `pointer-events` has each value
of SVG 2 except `bounding-box`; for an HTML box, each value except `none` is like `auto`. A text takes the point in the
boxes of its characters, and an `image` in its box. A `use` element is the target for what it shows. A clip path counts;
a mask does not. An `svg` element takes each point of its box that no shape takes. The store keeps the document of the
last hit test until the tree or a style changes. The tests of the two parts are `crates/gloria/tests/svg_dom.rs`.

**The limits for input that is not trusted.** All numbers are constants in `svg/`.

| Limit | Value | Effect |
|---|---|---|
| The bytes of a file | 16 MiB | The image fails. |
| The nodes and the depth of a file | 100 000 and 512 | The image fails. |
| The attributes of one element of a file | 256 | The image fails. |
| Entities of the internal subset | 64, each 1024 bytes, and 1 MiB for all references; the text of an entity is not parsed again | More are ignored. The image fails above 1 MiB. |
| The pixels of one drawing | 8 388 608, and 8192 on a side | A larger box gets a drawing with fewer pixels, and the host scales it. |
| The pixels of all drawings of a page | 48 MiB of pixels (192 MiB of memory), and one half for the foreign documents | A drawing over the limit does not show. |
| The elements that one drawing visits (a `use` counts each time) | 200 000 | The rest does not show. |
| The segments of one path, and the points of one drawing | 500 000 and 4 000 000 | The rest does not show. |
| The steps of one drawing: the sides on each line, a part of each pixel that a fill, a layer, or a picture changes, and each read of an element | 400 000 000 (1 to 2 seconds) | The rest does not show. |
| The steps of all drawings of a page, with the documents of the `svg` elements | 400 000 000, and 100 000 more for each millisecond | The new drawings wait ("The work of a page"). |
| The steps of the filters of the HTML boxes in one paint of a frame | 1 600 000 000, and one half for a foreign document | The other boxes show without their filters. |
| The bytes of the documents of the `svg` elements | The layout limit of the page (section 9) | The element does not show. |
| The characters of the text, and the values of the position lists | 200 000 (a `use` counts each time) | The rest does not show. |
| The markers and the `image` elements | They count as elements that the drawing visits. | The rest does not show. |
| The pictures of a file, and their pixels with the ones of the files in it | 64 and 64 MiB of pixels | The other pictures do not show. |
| SVG files in SVG files | 4 | A deeper file does not show. The counters of a drawing count for all files in it. |
| The tile of a pattern | 2048 pixels on a side | A larger tile is drawn with fewer pixels. |
| The primitives of a filter, the inputs of `feMerge` | 64 and 64 | The rest has no effect. |
| The values of a kernel and of a transfer table, the octaves of `feTurbulence` | 1024, 1024, 9 | `feConvolveMatrix` gives no picture; the other values are ignored. |
| The pixels of a buffer of a filter, and of all its buffers | 8 388 608 and 64 MiB of pixels | A larger buffer has fewer pixels; above the sum, the element does not show. |
| The steps of a filter | They count as steps of the rasterizer, with a cost for each primitive (`SvgFilter::cost`). | The element does not show. |
| The animations of a document, and the numbers in their values | 4000 and 1 000 000 | The rest does not run. A value with more numbers changes without values between. |
| The times in a list of an animation, its values, and the segments of a motion path | 256, 1000, and 20 000 | More times are ignored; an animation with more values has no effect. |
| The bytes and the numbers that the animations of a document read and write in one frame | 16 000 000 | The other animations have no effect in the frame. |
| The work of the timelines: each interval that ends looks at all animations of the document | 1 000 000 for a timeline and 8 000 000 for a paint | The timeline runs behind its clock. It stops if it makes no progress. |
| Open references (`use`, clip path, mask, pattern, marker, filter) | 24 | The reference does not show. A reference to an element around itself shows nothing. |
| Layers at one time (groups with opacity, a clip path, or a mask, and the tiles of patterns) | 64, with 64 MiB of pixels | A deeper group does not show. |
| The stops of a gradient, the length of a chain of `href` of gradients | 256 and 8 | |
| The numbers of a dash list, the functions of a transform, and the bytes of a value of a property of SVG | 64, 256, and 1024 | |
| The bytes of the style sheets of a file. A run of more than 1000 letters does not count: it is the data of a font. | 1 MiB | The sheet has no effect. |
| The bytes of the parsed style sheets of a file, and of their rule set | 32 MiB | A sheet that does not fit has no effect. If the rule set does not fit, no sheet has an effect. |
| The steps of the cascade of a file, with the files in it (`select::with_steps`). The parts of a calculation count too. | 200 000 000 | The other rules do not apply. |
| The steps of the cascade of all files that a page loads (`FILE_STYLE_LIMIT`), and 100 000 more for each millisecond | 1 600 000 000, and one half for the foreign documents | A file gets the steps that are left, and at least 4 000 000. |
| The bytes of the styles of a file | 96 MiB | The other elements have only their attributes. |

**The work of a page.** The limit of one drawing is not enough: a page can have many drawings, and an animation makes a
new one for each frame.

- Each element has a cost (`Document.costs`: its attributes, its text, and its children). New code of the renderer that
  reads an element calls `Renderer::visit` or `Renderer::read`, also when the element shows nothing.
- The store adds the steps of each drawing to `Store::load`, one number for the origin of the page and one for the
  foreign documents. The number goes down with the clock. Above the limit a new drawing waits: its place shows
  the last picture or nothing, and the store asks for a paint at the time when there is room. Thus a heavy animation
  has fewer frames, and the other tasks of the page run. The foreign documents have one half of the limit.
- The drawings that wait take turns (`Store::turn`): the one that waits longest goes first. A heavy animation thus does not stop
  another drawing, and its last picture shows until the new one is there.
- The wake time and the work of the filters are per frame (`Store::painted`): the paint of one frame does not take the
  ones of another frame away.
- The work that a script starts (`getBBox`, `drawImage` of an SVG file, `getCurrentTime`) is steps of its task.
- The document of an `svg` element holds a `Charge` of the layout limit, with the copies of the elements that it uses.

The recursive functions (`render::node`, the clip path, and the bounds) call
`guard::stack_low()`. The XML reader and the copy of an `svg` element have no recursion. `scripts/stack-probe.sh` has the cases `svg-*`.

**The elements for HTML boxes.** `filter: url(#f)`, `mask: url(#m)`, and `clip-path: url(#c)` of a box name elements of
the document. The user space is the border box of the box: its corner is the origin, the percentages are parts of its
size, and `zoom` scales it. "Masks and shapes" and "Filters and blend modes" have the rules.

The attack tests of an independent review are in `crates/gloria/tests/svg_review.rs`. Its random test makes hostile drawings
(`GLORIA_SVG_ROUNDS` and `GLORIA_SVG_SEED` select the number and the start): a new element or attribute goes into its lists.
The tests are `crates/gloria/src/svg/` (unit tests in each file and `tests.rs`), `crates/gloria/tests/svg.rs`, and
the page `crates/gloria-ref/pages/svg.html` with its test in `crates/gloria-ref/tests/pages.rs`.

### Masks and shapes

**Masks.** `mask-image`, `mask-position`, `mask-size`, `mask-repeat`, `mask-origin`, `mask-clip`, `mask-composite`,
`mask-mode`, and the shorthand `mask` are done (CSS Masking 1, section 7), also with the prefix `-webkit-`. The mask
applies to the box and to all that its stacking context paints. A layer is an image file or a gradient. The values
`source-over`, `source-in`, `source-out`, and `xor` of `-webkit-mask-composite` become `add`, `intersect`, `subtract`,
and `exclude`: a mask has only one channel, so the results are the same. The boxes of SVG (`fill-box`, `stroke-box`,
`view-box`) become the boxes of CSS.

- `Builder::group_mask` makes the items of each layer with the code of the background layers, from the bottom layer to
  the top layer. The group of the box (`PushEffect`, section 7) has them in its field `mask`. Thus a host draws one
  group for the filters, the mask, the opacity, and the blend mode, and a host that does not know the field shows the
  box without the mask.
- A layer `none` is not there. An image that failed covers nothing: if no layer has an item, the paint does not walk
  the box. A hit test does not read the mask.
- An icon needs no group: a box with a background color, without a background image, a border, or content, and with one
  image file as its mask (`build::tints`). The store makes an image in the background color with the alpha of the file
  (for an SVG file: a drawing at the size of the tile), and the box shows it as its background.
- A layer has at most 4096 tiles, and the items of the mask count for the layout limit of the document.

**A `mask` element** (`mask: url(#m)`) is a layer with one image: the store makes the coverage of the box and of what
overflows it (`svg::inline::Source::Cover`), and the host draws it as each other layer. The attributes of the element
give the place and the region, so `mask-position`, `mask-size`, and the other properties of the place have no effect,
as in Chrome. `mask-mode` selects the luminance or the alpha; `match-source` reads `mask-type`. A name without a
`mask` element is a transparent layer, as in Chrome.

**A `clipPath` element** (`clip-path: url(#c)`) is one more layer of the mask, with the operator `intersect`. A name
without a `clipPath` element has no effect. `url()` with a reference box does not parse. `CSS.supports` is true for a
name of the document (`#id`) and false for another file. A hit test does not read this clip path.

**The tree of a name.** A name in `filter`, `mask`, or `clip-path` is a name of the tree of the box (its shadow tree or the
document), not of the tree of the style sheet, as in Chrome (tests: `tests/svg.rs`). There is no search in the document after
the search in the shadow tree: Chrome has none. Thus a box that a `::slotted()` or `:host` rule selects uses the elements of
the document. The box of a pseudo-element has no node, so the paint finds its element with the address of its style
(`Builder::owner`).

`mask-clip: text`, the other operators of `-webkit-mask-composite`, and `mask-border` do not parse.

**Basic shapes.** `crates/gloria/src/shape.rs` has the shapes of `clip-path` and `shape-outside`: `inset()`,
`rect()`, `xywh()`, `circle()`, `ellipse()`, `polygon()`, `path()`, `shape()`, and the reference boxes. `css/shape.rs`
is the parser. `Shape::outline` gives a rounded rectangle or a polygon in page coordinates. A path becomes a polygon
with at most 65536 points, and all its contours are in one polygon (`shape::join`). Two shapes with the same
structure have values between them (`shape::mix`). In `shape()`, the words `from start`, `from end`, and
`from origin` of a control point do not parse.

**`shape-outside`.** The lines next to a float go around its shape with `shape-margin` (`FloatShape::extent`,
`FloatCtx::line_band`). A line asks for the part of the shape between its top and the height of its strut. A line
whose first word does not fit goes down to the first place with room, in steps of at least one pixel
(`FloatCtx::next_line`). A box that makes a block formatting context, `clear`, and another float use the margin box.
The corners of `margin-box` grow with the margin as the specification says; the corners of Chrome do not grow. A shape with more than 4096 points is the margin box. A float in a vertical formatting context has no shape.

**An image in `shape-outside`.** The shape is the pixels whose alpha is above `shape-image-threshold`. The image fills the
content box, and each row of pixels gives one interval (`shape::ImageRows`, `FloatShape::of_rows`). A gradient is read at one
point for each pixel (`paint::build::gradient_rows`); one layout reads at most 2^23 points, and then a float has its margin
box. The page keeps the rows of a file for each threshold (`page::ShapeRowsCache`), not for each float. The place of the text tells
a script which pixels are transparent. Thus the page loads the file with CORS, as in Chrome, and a file that the page loaded
without CORS has no shape (the attack test is in `tests/box_shapes.rs`). The difference to Chrome: a file of another origin
that the same document shows as a usual image has no shape, also if its server gives the permission.

**`object-view-box`** has `inset()`, `rect()`, and `xywh()`. The part of the image is in the place of the image: it gives the
natural size and the ratio (`LayoutCx::viewed_size`), and `object-fit` and `object-position` use it.

**`corner-shape` and `border-shape`** (CSS Borders 4). `style/edge.rs` has the values, and `paint/edge.rs` makes the polygons.
A box without them, or with `corner-shape` and no `border-radius`, has the usual items.

- `Edge` has the outer line of the box. The other lines (the inner edge, a spread of a shadow, an outline) are that line
  with each part moved across its direction (`move_contour`). A part that is smaller than the distance makes a loop that goes
  the other way, and `untangle` removes it. It does this for contours with at most 256 points.
- A corner is a superellipse with at most 33 points. In a hollow corner, the width of the left border is the distance where
  the curve is horizontal, as in Chrome.
- The display list has no new item. The background, the shadows, and the border are rectangles in `PushClipPolygon`, and the
  blur of a shadow is a group with a filter. The four sides of a border with different colors meet in a line across the
  middle of the corner.
- `border-shape` with one shape is a line of the width of the top border along the shape. With two shapes, the border is the
  area between them. The color is the one of the top border, and the line is solid, as in Chrome. The layout does not read
  the shape.
- The clip of `overflow` and the hit test read the polygons. The hit test does not go over the border box.
- The limits: a line has at most 8192 points. `untangle` makes at most 2^20 comparisons for one line (`MAX_COMPARED`). The work
  of the polygons counts as steps of the hit test (`Edge::steps`), and each shadow and each layer asks for the limit of the
  display list.
- Not done: the reference boxes of `clip-path` and `shape-outside` with a `corner-shape` (they have round corners); the styles
  `groove`, `ridge`, `inset`, and `outset` are solid on such a box; `border-image` has no clip.

The tests are `tests/box_shapes.rs` and `corner-shapes.html`, `border-shapes.html`, `shape-images.html`, and
`object-view-box.html` of `crates/gloria-ref/tests/chrome`.

**`image-set()`** is in each property with an image, also as `-webkit-image-set()`. The cascade selects the option
(`style::select_option`): the smallest density that is not less than the density of the device, without the options
whose `type()` the engine does not decode. The page loads only that file. The computed value keeps all options.
The density divides the natural size in a background, a mask, and a border image, but not in `list-style-image`.
`image-set()` in `content` and in `cursor` is not implemented.

**`image-orientation`** has only the value `from-image`: the decoder turns a JPEG file by its Exif data. The value
`none` does not parse.

The tests are `crates/gloria/tests/masks.rs`, `tests/shapes.rs`, and `a_mask_multiplies_the_group` in
`crates/gloria-ref/tests/render.rs`.

**`-webkit-mask-box-image`.** The image has the parts of a border image (`style::BoxImage`), and `Builder::box_image_layer` paints it with the
code of the border images into one more layer of the mask. The layer is added to the layers of `mask-image`. The shorthand
always has `fill`.

**`-webkit-box-reflect`.** The paint puts the items of the stacking context two times into the list: first in a `PushTransform` with the
mirror matrix, then in their place (`paint/build/reflect.rs`). The mask of the reflection is a group in the transform. The filters of the
box apply before the reflection; its opacity, its mask, and its clip apply to the two pictures. The reflection takes no events and no space. An inline box has
none. Reflections in reflections double the items for each level, so all reflections of a display list have at most 20000 items
(`MAX_REFLECTED`): above the limit, a box has no reflection.

`auto` in the width of a border image and of a mask image is the size of the slice, also for a gradient, as in Chrome.

### Containment

`contain`, `content-visibility`, `contain-intrinsic-size`, and `will-change` (CSS Containment 2, CSS Sizing 4, CSS Will
Change 1). The results are the ones of Chrome.

- **One function.** `ComputedStyle::containment` gives the kinds of containment of a box from `contain` and
  `content-visibility`, and from `container-type`, for the kind of the box: an inline box, a row, and a ruby box have
  only style containment, and a table and a cell have no size containment. The layout and the paint read only this
  function. A new property that contains a box adds its bits there.
- **Size.** `ComputedStyle::contained_size` gives the width and the height in place of the content, in the space of the
  style. The layout reads it through `LayoutCx::contained`, in `compute_intrinsic` (the widths), `auto_height`, and
  `content_height` (the heights), so each layout mode has it. The content gets its layout as usual. `aspect-ratio` does
  not grow with the content. A replaced element has no natural size and no natural ratio; a `canvas` keeps the ratio
  of its attributes. The rows and the columns of a text control are not content. A grid keeps its fixed tracks and its
  gaps, and a multi-column container keeps the width of its columns: such a box has a copy without content
  (`LayoutBox::empty`), and the size of the copy is the size in place of the content. An explicit
  `contain-intrinsic-size` wins over the copy.
- **Layout.** The box makes a BFC and a stacking context, it contains its `absolute` and `fixed` boxes, it has no
  baseline, and its content is not in the scrollable overflow of the boxes around it.
- **Paint.** The same, but the box keeps its baseline, and it clips its content at the padding box.
- **Style.** The content shows the value of a counter from outside until it changes the counter. The change makes a new
  counter in the element that starts at 0. After the element, the counters and the level of the quotation marks are as
  before it (`Counters::enter_children`, `leave_children`).
- **`content-visibility: hidden`** adds each kind of containment, and the box tree gives the content no boxes. Thus the
  layout and the paint do no work for the content. A script gets no rectangle for it (Chrome gives the rectangle of a
  layout that it makes for this), `focus()` does nothing for it, and `innerText` is empty.
- **`content-visibility: auto`** adds layout, style, and paint containment. The engine never skips the content: each
  function that reads the geometry, the focus order, and the anchors of the document would need a layout of the
  skipped content, and the layout is not incremental. `contain-intrinsic-size` has an effect only with size
  containment, and its `auto` has no effect: the engine does not keep the last size.
- **`will-change`** does only what the standard asks for: a property that makes a stacking context or a containing
  block with a value other than the initial one does so when the list names it (`WillChange::new` has the names).
- `Element.checkVisibility()` is in `js/window.rs` (`check_visibility`).

The tests are `crates/gloria/tests/containment.rs`.

### Filters and blend modes

`filter`, `backdrop-filter`, `mix-blend-mode`, and `isolation` are done (Filter Effects 1 and 2, Compositing and
Blending 1). `style::FilterFn` is the computed value of a function, `css::properties::parse_filters` reads a list, and
`crate::filter` has the pixel operations. The tests are `crates/gloria/tests/filters.rs`, the unit tests of
`filter.rs`, `an_effect_group_filters_and_blends_its_items` in `crates/gloria-ref/tests/render.rs`, and the page
`crates/gloria-ref/pages/filters.html` with its test `filters_page` in `crates/gloria-ref/tests/pages.rs`.

**The values.** A list is `none` or one or more of `blur()`, `brightness()`, `contrast()`, `drop-shadow()`,
`grayscale()`, `hue-rotate()`, `invert()`, `opacity()`, `saturate()`, `sepia()`, and `url()`. An amount is a number
or a percentage; without an argument it is 1 (`blur()` is 0px, `hue-rotate()` is 0deg). A negative amount or a
negative blur makes the declaration invalid. The computed value clamps `grayscale`, `invert`, `opacity`, and `sepia`
to 1, gives the amounts as numbers and `hue-rotate` in degrees, and resolves `currentColor` of `drop-shadow`.
`mix-blend-mode` has the 16 blend modes of Compositing and Blending 1, and `plus-lighter` (`BlendMode::PlusLighter`: the sum of the
premultiplied colors). `plus-lighter` is not a value of `background-blend-mode`.

**`url()`.** The parser accepts a reference to an SVG `filter` element, so that the other declarations of a fallback
stay. `paint_filters` gives a name of the document to the store (`svg::inline::Store::filter`), and the result is the
function `paint::Filter::Svg` with the graph of the filter, the origin of its user space, and the zoom. The graph holds
no node: a host applies it with `filter::apply`, and it draws the group without the filter if it does not know it. A
list that names an element that is not there has no effect. `CSS.supports` is false for a name in another file. The
filters of one paint have a limit for their work (`MAX_FILTER_WORK`, 1 600 000 000 steps): the next boxes show
without their filters. A filter can read each pixel of the group, so the layer must be the full one: `filter::reach`
gives at least `filter::EVERYWHERE` for it. `ctx.filter` of a canvas ignores `url()`. The value is not `none`, so the box is still a stacking context and a containing block (section 6,
"Positioned layout"; Filter Effects 1, section 6).

**Stacking contexts.** `filter` and `backdrop-filter` other than `none`, `mix-blend-mode` other than `normal`, and
`isolation: isolate` make a stacking context (`ComputedStyle::is_stacking_context`).

**The display list.** A stacking context with effects gets one `PushEffect` group (section 7). The group has the
filters, the backdrop, the blend mode, and the opacity of the box, in the order of the specifications: the filters
first, then the clip of `clip-path` (it is around the group), then the mask, then the opacity, then the blend mode. A stacking context
without effects gets a group only if one of its boxes has a blend mode: a stacking context is an isolated group
(Compositing and Blending 1, section 3.2), so the blend mode blends only with the items of the stacking context. The
blur of `drop-shadow()` is a standard deviation of one half of its length, as for `box-shadow`.

**The pixel operations.** `filter::apply` changes an RGBA image with a list of functions and with the matrix from the
coordinates of the items to the pixels of the image. The canvas uses it, and
the reference backend uses it for the groups. A host can use it, or it can map the functions to the filters of its
graphics library (`filter::color_matrix` gives the matrix of each color function). The functions operate in sRGB
(the specification says that `color-interpolation-filters` does not apply to them). Each function clamps its result,
so a list applies one function after the other. The blur is a Gaussian kernel below a standard deviation of 2
device pixels, and three box blurs in each direction from 2 pixels (`feGaussianBlur` permits this approximation).
At the edge of a shape, the result is within 3 % of the Gaussian function (`a_blur_is_near_the_gaussian_function`
in `filter.rs`). A blur of `filter` reads transparent black outside of the image; a blur of
`backdrop-filter` reads the pixels of the image mirrored at its edges (`edgeMode="mirror"`, Filter Effects 2).

**The backdrop.** The reference backend copies the layer below the group: the pixels of the nearest open group, or
of the page. Thus the group of an ancestor with `opacity` below 1, a filter, a backdrop filter, or a blend mode ends
the backdrop, as the backdrop root of Filter Effects 2 does. The filtered copy shows inside the border box with its
radii.

**Limits.** These limits are for input that is not trusted:

| Limit | Value | What happens above it |
|---|---|---|
| Functions of a list that the display list and the canvas use (`filter::MAX_FILTERS`) | 32 | The functions after the 32nd are dropped |
| Pixels of an image that `filter::apply` changes (`filter::MAX_PIXELS`) | 8 388 608 | The image stays without the filter; a canvas draws the shape without the filter and writes a warning |
| Standard deviation of a blur, in device pixels (`filter::MAX_STD_DEV`) | 341.3 (a reach of 1024 pixels) | The blur has this value |
| Offset of a drop shadow, in device pixels (`filter::MAX_OFFSET`) | 4096 | The offset has this value |
| Bytes of the text of `ctx.filter` (`canvas::MAX_FILTER_BYTES`) | 4096 | The value is ignored |

The work of `apply` is linear in the number of pixels: the box blur has the same cost for each radius, and the
kernel below 2 pixels has at most 13 values. The costs of
a canvas are in the table of "Canvas", "The work of a draw".

**Not implemented.**

- `url()` with a name in another file.
- `mask-border`.
- The reference backend: `clip-path` and `mask` do not end a backdrop, and a group that only isolates a blend
  mode ends it (the specification does not end it there). The filter of a group sees only the pixels
  of the viewport, so a blur at the edge of the viewport does not get the content outside of it.
- The hit test does not change with a filter (the specification says the same).

### Canvas

`HTMLCanvasElement` and `CanvasRenderingContext2D` are implemented. The engine draws into an RGBA bitmap with the
rasterizer of SVG (`svg/raster.rs`, `svg/stroke.rs`, `svg/path.rs`): the `gloria` crate has one rasterizer.

| File | Content |
|---|---|
| `canvas/mod.rs` | The context (`Context`): the bitmap, the drawing state and its stack, the current path, the limits, and the origin-clean flag. The gradient, the pattern, and the `Path2D` object. |
| `canvas/paint.rs` | The sources of color (a color, a gradient, an image), the 26 composite and blend operators, the shadow, and the mask of a clipping region. |
| `canvas/path.rs` | The transform (`Mat`, 64-bit floats), the path with its limit, and the point-in-path test. |
| `js/canvas.rs` | The native functions. `picture` is the one function that gives the pixels of an image source with its flag. |
| `canvas/png.rs` | The PNG writer with DEFLATE compression. |
| `js/canvas.js` | `ImageData`, `TextMetrics`, `DOMMatrix`, `DOMPoint`, and the members that are simpler in JavaScript. |

**The objects in the heap.** The context is a host object. The canvas element holds it in a slot of its node
(`SLOT_CANVAS`), and the context holds the element, so the two live together: `getContext('2d')` gives the same
object each time. A gradient, a pattern, and a `Path2D` are host objects too. `getContext` gives `null` for each
other context type.

**The bitmap.** 8 bits for each channel, RGBA, not premultiplied: the bytes of `getImageData` are the bytes of the
bitmap, and `putImageData` followed by `getImageData` gives the same bytes. The bitmap is an `Rc<Vec<u8>>`: a
pattern or a draw of the canvas on itself takes a reference, and the next change makes a copy. A context makes its
bitmap at the first call that changes a pixel. A canvas that a library makes only to test for the feature, or a
canvas that a script never draws on, costs no pixel memory. A read (`getImageData`, `toDataURL`) of a context
without a bitmap gives transparent black and makes no bitmap. A context with `alpha: false` is the exception: it
shows opaque black before the first draw, so it makes its bitmap at once. A change of the `width` or the `height`
attribute (also to the same value) frees the bitmap and gives the context its default state.

**The transform and the paths.** The current path is in the coordinates of the bitmap: each point goes through the
transform at the call that adds it. A `Path2D` is in user coordinates. A curve becomes lines with a tolerance of
0.02 pixels at the scale of the transform.

**Text.** `fillText` and `strokeText` need the shapes of the glyphs, and the display list has no item that a canvas
can use. Thus `TextHost` has the function `outline` (section 8, "Text"). The engine fills or strokes the outline
with the rasterizer, so a gradient, a pattern, a shadow, a clip, and each operator work for text as for a path.
`font` takes the `font` shorthand of CSS through the parser of the cascade; a relative size or weight uses the
computed style of the element (10 pixels for an element that is not in the document). `measureText` uses
`TextHost::measure` and `metrics`. A host without `outline` gets one warning in the console log, the text draws
nothing, and `measureText` still works.

**The image sources.** `drawImage` and `createPattern` take an `img` element or an `image` element of SVG (a decoded image file or an SVG file),
a `canvas` element, and nothing else. An SVG file is drawn at the size of the draw, so it stays sharp. An `img`
that is not complete draws nothing; an `img` that failed throws `InvalidStateError`. Other objects throw `TypeError`.

**Paint.** A canvas with a bitmap is a replaced box with the content `BoxContent::Canvas`. The display list gets an
`Image` item, as for an SVG drawing: `svg::inline::Store::request_canvas` gives an image id for the node and the
version of its bitmap, and the page copies the pixels into that image after the build of the list. A draw makes a
new version, thus a new id: a host that keeps textures by id sees the change, and the store frees the old image
when the list does not name it. The display list has no new item, and the host interface for paint did not change.
`object-fit` and `object-position` apply. A draw sets only `canvas_epoch` of the page; `Page::update` then builds the
display list again. Style and layout do not run. A call that changes no pixel asks for no paint.

**The origin-clean flag.** The page does no CORS check (section 9), so a script must not read the pixels of an image
of another origin. The rule:

1. A load of an image is foreign if its URL, or a URL of a redirect on its way, or the URL of its response has an
   origin that is not the origin of the document (`Load.foreign`, `Core::other_origin`). A `data:` URL is not foreign.
   The `crossorigin` attribute changes nothing. A document with an opaque origin (a sandboxed frame) has only foreign
   images, apart from `data:` URLs.
2. `drawImage` with a foreign image clears the flag of the canvas. A draw with a pattern of a foreign image does it
   too. A canvas without the flag is a foreign source for another canvas, and a pattern keeps the flag that its
   source had at `createPattern`.
3. `getImageData`, `toDataURL`, and `toBlob` of a canvas without the flag throw `SecurityError`.
4. The flag does not come back. A clear, `reset()`, and a new size keep it: the standard permits to set the flag
   again at a new size, and the engine does not, because that is the smaller rule.
5. An element of a frame of another origin is not reachable (section 9, "Frames"), so it cannot be a source.
   `frames::with_document_of` gives the image of an element of a same-origin frame with the flag of its own document.

The attack tests are `crates/gloria/tests/canvas_security.rs`.

**The limits for input that is not trusted.** A page gives the sizes, the paths, and the counts. Each limit has one
warning in the console log for each context (`Warn`).

| Limit | Value | Over the limit |
|---|---|---|
| The pixels of one bitmap | 16 777 216 (4096 by 4096), and 16 384 for a side | The canvas has no bitmap: each draw does nothing, a read gives transparent black, `toDataURL()` gives `data:,`, and `toBlob` gives `null`. The box keeps the size of the attributes. |
| The bytes of the canvases of one page (bitmaps, masks of clipping regions, images of patterns, the fonts that the scripts set) | 256 MiB, or the smaller number of `Page::set_canvas_limit` | The context that asks loses its context: `isContextLost()` is true and each draw does nothing, until a new size. No event `contextlost` goes out. `createPattern` throws an `InvalidStateError`. `Page::canvas_memory` gives the bytes in use. |
| The part of those bytes that the canvases of all foreign documents hold together (see "The memory of frames") | One half of the limit of the page: 128 MiB, or one half of the number of `Page::set_canvas_limit` | The same as for the limit of the page. |
| The work of the draws of one task (see "The work of a draw") | The step budget of the task (`Page::set_step_budget`): 5 units of work are one step | The task stops with the error of the step budget. A draw that is not complete stays in the bitmap. |
| The pixels of an `ImageData` | 16 777 216 | `RangeError` |
| The segments of a path | 200 000 | The path drops the segments over the limit. |
| The points of one shape after the curves became lines, the stroke, and the dashes | 2 000 000 | The shape is not drawn. |
| The work of the rasterizer for one shape | 400 000 000 lines (one side of the shape on one line of the rasterizer) | The page draws a part of the shape. |
| The items of a dash list | 1024 | `setLineDash` does nothing. |
| The saved states | 1024 | `save()` does nothing. |
| The color stops of a gradient | 1024 | `addColorStop` does nothing. |
| The bytes of a text | 65 536 | The text is not drawn or measured. |
| The bytes of the text of `font` (`canvas::MAX_FONT_BYTES`) | 4096 | The value is ignored, as a value that does not parse is. |
| The buffer of a shadow | 32 Mi cells, and a blur margin of 1024 pixels | The shadow is not drawn. |

The states of a context share one font (`canvas::Font` in an `Rc`): `save()` copies no text. A font that a
script sets owns a `Charge` of the budget of the canvases for its text and for the list of its families; a font
that does not fit is ignored. Before these two rules, 1000 calls of `save()` with a font text of 200 000 bytes
held 178 MiB that no limit counted.

No function of the canvas recurses, so `stack_probe.rs` has no case for it. The tests are
`crates/gloria/tests/canvas_limits.rs`.

**The memory of objects that a script dropped.** The collector counts objects, and a pattern or a context is one
object with many bytes. Thus the page asks the collector to run (`Vm::request_gc`) when the canvases hold more than
half of the limit, again after each 32 MiB more, and when a context or a pattern got no memory
(`js::canvas::collect_if_much_memory`). The half of the foreign documents has the same rule. Without the request, a page that makes one pattern of a large canvas for
each frame comes to the limit.

**The cost that stays.** The image of the display list is a second copy of the bitmap of a canvas that shows
(`Page::image`); the limit of the images counts it ("The memory of images"), and the limit of 256 MiB does not. Each draw of a canvas that shows copies the bitmap one time
at the next paint.

**The memory of frames.** The limit of 256 MiB is one number for all documents of a page (`budget::Budget`; the
messages and the Blob objects have a budget of the same type, see section 9, "The memory of messages and of Blob
objects"). A
document is a foreign document if a frame shows it and its origin is not the origin of the document of the page
(`frames::foreign_document`). A document with a sandboxed origin is a foreign document. A document that the page
unloaded is a foreign document also. The canvases of all foreign documents together hold at most one half of the
limit. The bytes of a foreign document must fit in the half and in the limit. The bytes of a document with the
origin of the page must fit in the limit only. Thus a frame of another origin cannot make a context of the page
lose its bitmap while the page holds less than one half of the limit. The half follows `Page::set_canvas_limit`.
`Page::canvas_memory` is the total; the host has no number for the half.

- A context keeps the class of the document whose script made it (`Context::foreign`), and each bitmap and each
  mask of the context has that class. A pattern has the class of the document whose script called
  `createPattern`. A script moves a node only between documents of one origin, so a move does not change the
  class.
- A navigation of a frame makes a new document with its own class. The canvases of the old document keep their
  class until the collector frees them.
- A navigation of the page makes a new engine. The canvases of the old page and of its frames go away with the old
  engine, and their bytes go back to the two counters. The frames of the new page get their class from the origin
  of the new document.
- The request for a collection (see "The memory of objects that a script dropped") has the same rule for the half
  of the foreign documents: over one half of the half, and again after each 16 MiB more.

The tests are `crates/gloria/tests/canvas_frames.rs`.

**The work of a draw.** One call of a context is one step of the interpreter, and it can change 16 777 216
pixels. Thus each call counts its work (`canvas::paint::Work`), and `js::canvas::done` gives the work to the task
as steps (`Vm::tick`, as the matcher of RegExp does). A task that only draws stops at its step budget with the
usual error. A context gets the work that the task has left before each call. The rasterizer and the loops over
the pixels stop when the task has no work left, so one draw does not run much longer than the budget.

The unit of work is about one nanosecond of a release build on the machine of the measurement (Apple M-series,
2026-12-11). `WORK_PER_STEP` is 5. The costs are constants of `canvas/paint.rs`:

| Work | Units |
|---|---|
| One side of a shape on one line of the rasterizer | 16 |
| One pixel that a draw changes | 8, and 8 more for a gradient, 10 or 20 more for an image or a pattern (without and with the filter), 10 more for a blend mode |
| One pixel of a bitmap for a draw with an operator that changes all pixels | 8 |
| One value of one pass of the blur of a shadow (6 passes at most) | 4 |
| One pixel of the mask of a clipping region | 2 |
| One pixel of the buffer of `filter`: the conversion, and each function | 16, and 12 for a color function, 96 for `blur()`, 32 for `drop-shadow()` (`filter::*_WORK`) |
| One point of the lines of a path, and of a stroke | 8; 32 for a stroke with dashes |
| A copy of bytes (a new bitmap, `getImageData`, `putImageData`, the copy of a bitmap that a pattern holds) | 1 for 16 bytes |
| One byte of the pixels of a PNG or JPEG file (`toDataURL`, `toBlob`) | 3 |
| One command of the outlines of a text, and one byte of the text | 8 |

The measurement (release build, a bitmap of 4096 by 4096 pixels, time for one step of the work that the call
counts): the draws are between 2.0 ns and 7.2 ns for one step. A loop of the interpreter is between 2.0 ns and
3.9 ns for one step; a loop that only calls a slow native function (`String(Math.sqrt(n))`) is 31 ns. With the
default budget of 200 000 000 steps, `for (;;) {}` stops after 0.39 s, and a task that only draws stops after
0.45 s to 1.2 s. The attack of the review (40 calls of `fillRect` on the largest bitmap with a conic gradient, the
operator `copy`, and a shadow) stops after 1.2 s; before, it ran 49.8 s.

What the work does not count: the time of the host for the outlines of a text, and the fixed cost of a call. A
context without alpha reads each pixel of its bitmap after each draw; the work counts this (1 unit for 16
bytes), so many small draws on a large context without alpha use the budget faster.

The tests are `the_work_of_a_draw_counts_for_the_step_budget_of_a_task` in `crates/gloria/tests/canvas_limits.rs`
and `the_step_budget_of_a_task_stops_a_script_that_only_draws` in `crates/gloria/tests/canvas_review.rs`.

**The filter.** `filter` takes `none` or a list of the filter functions of CSS (section 6, "Filters and blend
modes"). A value that does not parse changes nothing, and the getter gives the last text that parsed. A length in
`em` uses the font of the `canvas` element, and `currentColor` is its color; the lengths do not use the transform.
A list with `url()` draws as `none`. A fill, a stroke, an image, and a text with a filter go through a buffer
(HTML, "Drawing model"): the context draws the shape into the buffer, applies the filter, and then draws the buffer
with the shadow, `globalAlpha`, the operator, and the clipping region. The buffer has the box of the shape and the
reach of the filter, inside the bitmap and the reach around it. A buffer of more than `filter::MAX_PIXELS` pixels
is not made: the context draws the shape without the filter and writes a warning. `clearRect` and `putImageData`
have no filter. The tests are `filters` in `crates/gloria/tests/canvas_draw.rs` and
`a_filter_with_a_very_large_reach_draws_without_the_filter` in `canvas_limits.rs`.

**The PNG file.** `canvas/png.rs` writes the file of `toDataURL` and `toBlob`. The encoder of `zune-png` stores the
pixels without compression: a canvas of 300 by 150 pixels then gives a string of 240 000 characters, and the
scripts of six saved pages that read each character of that string used more steps than the budget of a task.
The writer gives each row the filter `Up`, and it compresses the rows with the compressor of the page
(`deflate::compress`; "DEFLATE and the compression streams").

**The JPEG file.** `canvas/jpeg.rs` writes the file for `image/jpeg` (baseline, JFIF), because pages make a photo
smaller with it before they send the photo. The quality, the default of 0.92, the tables, and the chroma samples are the ones of
Chrome, so the error of the pixels is the same: 7.05 and 7.12 (mean square) for one test picture of 400 by 300 pixels. The file
has the Huffman tables of the standard, and Chrome calculates the tables for each picture: the file of Gloria was 9 % larger
for the default quality, 14 % for 0.8, and 34 % for 0.5 (2026-12-17). A transparent pixel is black.

**`OffscreenCanvas` and `ImageBitmap`.** `canvas/bitmap.rs` has the state, and `js/offscreen.rs` has the
bindings. A document and a dedicated worker have the same interfaces; a worker has no `canvas` element.

- An `ImageBitmap` is a host object with pixels that do not change, a size, the origin-clean flag, and a part of
  the budget of the canvases. `createImageBitmap` takes an `img` element (also an SVG image), a `canvas`
  element, an `OffscreenCanvas`, an `ImageBitmap`, an `ImageData`, and a `Blob`. Each source except the last two
  goes through `js::canvas::picture`, so the bitmap has the origin-clean flag of its source. The image file of a
  `Blob` decodes in a later task, with the decoder and the limits of the images of a page; the work counts as
  steps of that task. `resizeQuality: 'pixelated'` takes the nearest pixel; each other quality is bilinear.
  `imageOrientation: 'flipY'` turns the rows over. The decoder turns a JPEG file by its Exif data, so
  `from-image` and `none` give the same bitmap. `premultiplyAlpha` and `colorSpaceConversion` are checked and change nothing: a
  bitmap keeps its pixels without premultiplied alpha, and the only color space is sRGB.
- An `ImageBitmap` is an image source of `drawImage`, `createPattern`, and `createImageBitmap`. A closed bitmap
  throws `InvalidStateError`.
- An `OffscreenCanvas` object is an event target that keeps its state (`bitmap::Offscreen`) in a slot. A script
  cannot make that state, so the slot is the brand check. `getContext('2d')` gives an
  `OffscreenCanvasRenderingContext2D`: it has the host data (`canvas::Context`), the native functions, and the
  functions of `canvas.js` of `CanvasRenderingContext2D`. The context has no element: `currentColor` is black,
  the font is `10px sans-serif`, a relative length is relative to that font, and a viewport unit is 0.
- `getContext('bitmaprenderer')` of a `canvas` element and of an `OffscreenCanvas` gives an
  `ImageBitmapRenderingContext` (`bitmap::Renderer`). `transferFromImageBitmap` takes the pixels and the part of
  the budget of the bitmap, without a copy, and closes the bitmap. A canvas has one context: `getContext` with the
  type of another context gives `null`. Each other type gives `null`; WebGL is not implemented.
- `transferToImageBitmap` gives the pixels of the canvas to a new bitmap without a copy, and the canvas is
  transparent black after the call. `convertToBlob` writes PNG and JPEG, as `toBlob` does.
- The limits of the size of a canvas element apply to an `OffscreenCanvas` and to a bitmap. A bitmap for which
  the page has no memory fails with `InvalidStateError`; a canvas without memory draws nothing and tells the
  console log. `close()` and the collector give the memory back. A worker counts for the page; a foreign
  document and its workers hold at most one half.

**The placeholder.** `transferControlToOffscreen` puts a `bitmap::Placeholder` into the slot of the `canvas`
element and gives a new `OffscreenCanvas`. The two share a `bitmap::Surface`. The element then has no context
(`getContext` throws `InvalidStateError`), and a script cannot set its `width` or `height`.

- **The rule of the frame.** A context that changed its bitmap offers the bitmap to the surface (`report`,
  `output_changed`). The offer is a reference to the pixels, not a copy; the next draw takes the offer back
  before it changes a pixel. At the end of each task (`Page::after_task`, and the end of a whole task of a
  worker), `Core::commit_surfaces` turns each offer into the frame of the placeholder. Thus the element shows
  the bitmap as it was at the end of the last task that drew, never a part of a task: a task of a worker that
  runs in slices shows nothing until its last slice ends. The standard commits a frame in the "update the
  rendering" steps of the event loop of the canvas; here each task is such a step.
- A new frame asks the page for paint only. The element keeps the size of its attributes, and the frame has
  the size of the `OffscreenCanvas`: the image is scaled to the box. The standard changes the natural size of
  the element to the size of the frame; this is not done.
- The frame holds its pixels in the budget of the canvases, for the document of the placeholder. While the
  context does not draw, the frame and the bitmap are the same allocation, and the budget counts it two times.
  A frame for which the page has no memory does not show, and the console log gets a warning.
- The frame has the origin-clean flag of the bitmap. `drawImage` of the placeholder draws the frame, and
  `toDataURL` reads it, with that flag.
- The frame stays when the `OffscreenCanvas` or its worker goes away.

**Messages.** `serialize` and `deserialize` of `js/prelude.js` know the two objects (`structuredClone`,
`postMessage` of a window, a worker, and a port).

- A clone of an `ImageBitmap` in one heap shares the pixels and the part of the budget. A transfer moves them to
  a new object and closes the first one. For another heap, the pixels go as bytes of the message (they count in
  the budget of the messages while they wait), and the receiver makes a bitmap in its heap; Rust checks the
  size against the bytes and the limits (`$.bitmapMake`). A message for a window of another origin has the
  pixels as text. The state of a history entry does not take a bitmap (`DataCloneError`): a state is text that
  a later document reads. A `BroadcastChannel` takes a bitmap.
- Rust refuses a bitmap that is not origin-clean and a closed bitmap in each of these paths with
  `DataCloneError` (`sendable` in `offscreen.rs`). The bindings cannot skip the check: the functions that give
  pixels or a second object for a message do it.
- An `OffscreenCanvas` only moves. A canvas with a context throws `InvalidStateError`, and a detached canvas
  throws `DataCloneError`. In one heap the state moves to a new object. For another heap the state (the size and
  the surface) goes into a record of the page (`worker::Hub::surfaces`, `Transit`), and the message has the
  number of the record. The number is not a fact: `Hub::accept` keeps only the numbers of records that the
  sender made, and `Hub::surface_arrive` gives a record only to the global scope that has the message in its
  current task, and only one time. A record that no queue names goes away (`sweep_surfaces`). The page has at
  most `worker::MAX_SURFACES` records. No pixel is in a record: a canvas with a context does not move.
- A window of another origin and a `BroadcastChannel` take no transfer, thus no `OffscreenCanvas`.

**The fonts of a worker.** The text of a context uses the fonts of the host and the web fonts of the global
scope of the context: the faces of the `@font-face` rules and of `document.fonts` in a document, and the faces
of `self.fonts` in a worker ("Web fonts", "The CSS Font Loading API"). The global scope of a worker has its own
`font::FontSet`; the page puts it into the `Text` interface while a task of the worker runs.

**Not implemented.**

- `fontKerning`, `fontStretch`, `fontVariantCaps`, `textRendering`, `drawFocusIfNeeded`: not defined.
  `letterSpacing` and `wordSpacing` are implemented. `direction` changes only the meaning of `start` and `end`.
- `imageSmoothingQuality` keeps its value, and each quality is bilinear.
- `toDataURL` and `toBlob` write PNG and JPEG. Each other type (WebP) gives PNG: the standard asks for this when a type is not supported.
- WebGL and `captureStream` are not defined. `getContext` gives `null` for `webgl`, `webgl2`, and `webgpu`.
- An `ImageData` is not an image source of `drawImage` (`TypeError`). `VideoFrame` is not defined.
- `requestAnimationFrame` is not in the global scope of a worker: a worker draws its frames from timers and
  messages.
- A frame of an `OffscreenCanvas` does not change the natural size of its placeholder.
- The color space is sRGB with 8 bits. `colorSpace` of the settings is `srgb`; `display-p3` is not supported.
- The string argument of `DOMMatrix` reads `matrix`, `matrix3d`, `translate`, `scale`, `rotate`, and `skew` with
  lengths in pixels. Another function throws `SyntaxError`.
- The events `contextlost` and `contextrestored` do not go out.

The tests are the unit tests of `crates/gloria/src/canvas/`, `crates/gloria/tests/canvas_*.rs`, and the page
`crates/gloria-ref/pages/canvas.html` with its test in `crates/gloria-ref/tests/pages.rs`.

### Media elements

The module is `crates/gloria/src/media.rs` (the state of an element), with `media/stage.rs` (the work of `Page::pump`),
`media/file.rs` (the bytes), and `media/webvtt.rs` (the parser). The bindings are `js/media.js` and `js/media.rs`, and the
control bar is `input/media.rs`. The tests are `crates/gloria/tests/media.rs`, `media_tracks.rs`, `media_controls.rs`, and
`media_review.rs`. The order of the events and the failures were measured in Chrome with files that a script made.

**The parts of the page and of the host.** `gloria` decodes no media. The host gives the optional interface `MediaHost`
(section 8, "Media"). Without it, a page works as in a browser that supports no format: `canPlayType` gives the empty
text, each `source` element gets an `error` event, `networkState` is 3 or `error.code` is 4, `play()` rejects with
`NotSupportedError`, and the page makes no request for media.

**The page makes the requests.** The host reads the bytes from a `MediaFile`. The reasons:

- The policies need no second implementation: `media-src` of the Content-Security-Policy, mixed content, CORS,
  `Cross-Origin-Resource-Policy`, the referrer, the cookies, the sandbox, and the resource timing apply as for each other
  load (`Core::admit`, `csp::Kind::Media`). The flag for the canvas comes from the same check.
- A `blob:` URL and a `data:` URL work without code of the host.
- A host needs no second network stack, and the bytes have one budget.

The cost is a copy of the bytes, and a host cannot give its URL to a player of the operating system that loads the file
itself.

**The requests.** The first request has `Range: bytes=0-`. The page reads as far as the host needs: 256 KiB after the place
that the host reads for an element that rests, and 4 MiB for an element that plays or that has `preload=auto`. Then
the page cancels the request, and it makes a new one with a later range when the host comes near the end. A host that reads
a place without bytes gets `MediaRead::Wait`, and the page asks for this place. A server that ignores the range sends the
file from its start, and the page drops the bytes before the place. The page refuses a response whose `Content-Range`
does not start at the place that it asked for, and a later part that comes from another origin than the first one: a
server could else mix its bytes with the file of another server. A file whose connection ends early more than 32 times fails with `error.code` 2.

**The state machine.** The state of an element is in its node (`dom::media`). The tree does not know the page: a change of
the tree or of an attribute leaves a note in the record (`media::noted`) and in the list of the document. `media::flush`
does the work of the notes. Each native function of the bindings calls it first, so a script sees the new state in the
same task. The events are in a queue for each element, and `Page::media_task` dispatches them. A new load
removes the queue of the old one. An element that goes to a document that no page shows (the content of a `template`, a document of
`DOMParser`) stops at once, and its player closes: no stage looks at such a document. An element is in the list of the active elements only while something can happen to it:

- an element that plays wakes the page at its next frame (if it shows), its next cue, its next `timeupdate` (250 ms),
  and the end of the file;
- an element that rests costs no wake, and the page does not poll its player. An error of such a player shows at the next `play()`.

**The autoplay policy.** Without a user activation, `play()` and `autoplay` work only for a muted element. The page does
not know if a file has sound. Else `play()` rejects with `NotAllowedError`. An
element that started muted and that a script makes loud without an activation pauses. The first user activation of the
document permits all later sounds. A document in a sandbox without `allow-scripts` plays nothing.

**The frames.** `MediaHost::frame` gives RGBA pixels. Each frame is an image of `Pictures` with a new id, so it is in
the image budget, and the old frame goes away. The page asks for a frame only if the last display list shows the
element, or if a callback of `requestVideoFrameCallback` waits. The box shows the frame with `object-fit`. Before the first
frame, and before the first play with a `poster`, the box shows the poster.

**The canvas.** A `video` is a source of `drawImage`, `createPattern`, and `createImageBitmap` through
`js::canvas::picture`. An element without a frame draws nothing, and `createImageBitmap` rejects with
`InvalidStateError`. The frames of a file of another origin make the canvas not origin-clean, unless the element has
`crossorigin` and the server permits it. The text of a `MediaEvent::Error` can have bytes of the file, so `error.message` has it
only under the same condition; else the message is `Format error` or `Decode error`.

**The control bar.** An `audio` element with `controls` is a box of 300 by 54 pixels, and without it the element has
`display: none !important`. A `video` element with `controls` has a bar of 40 pixels at its lower edge. It shows while the video is
paused, and for 3 seconds after an action of the user. The bar has the play button, the position and the duration, the time line, and the
mute button. A click on the picture starts and pauses the video. A tap on a video without a bar only shows the bar. The keys
are Space and Enter (play and pause), the left and right arrows (5 seconds), the up and down arrows (the volume), Home,
End, and M (mute). The element is focusable. `controlsList` is reflected and has no effect: the bar has no button for a download or for the full screen.

**The text tracks.** A `track` element loads its file when its mode is not `disabled`. `default` gives the mode `showing`.
The request has the mode `same-origin`, or `cors` with the `crossorigin` attribute of the media element. A host can follow a
redirect itself: the page then checks the origin of the response too. The parser of WebVTT reads
the cues with their settings, at most 20,000 cues and 4 MiB. A file of a `data:` URL or of a `blob:` URL has the same limit, and its
bytes are in the Blob budget until the parser reads them. `getCueAsHTML` makes the tree of the tags. The events are
`enter` and `exit` at the cues, then `cuechange` at the track and at its element. The page
paints the cues of the tracks with the mode `showing` and the kind `captions` or `subtitles` over a `video` (at most 32), above the bar, with `line`,
`position`, `size`, and `align`. It paints them as plain text on a dark background: at most 64 lines of 1000 characters, from the
first 256 KiB of the text of each cue.

**The limits.**

| Thing | Limit |
|---|---|
| The players of a page | 64 (`media::MAX_PLAYERS`); the foreign documents have at most 32. An element above the limit waits as with `preload=none`, and its `play()` fails. |
| The bytes of the files | 64 MiB (`Page::set_media_limit`, `Page::media_memory`); the foreign documents have at most one half. A file without room first forgets the parts before the places that the last poll of the host read. Then a server with ranges gets a new request when the host read a half of the bytes ahead; with another server the file forgets the parts that it needs last. Without room for one part, it fails with `error.code` 2. A file above 16 MiB forgets the parts before its position. |
| The frames | The image budget |
| The size of a frame | 16384 pixels for each side. The number of the bytes must be `width * height * 4`, or the page drops the frame. |
| A time of the host | A position that is not finite or that is negative does not count. A duration that is NaN or negative is infinite: a stream without an end. The page wakes at most every 4 ms for a frame, a cue, or the end. |
| A place in a file | Less than 2^53. A read at a later place gives `MediaRead::End`. |
| `played` | 1024 parts |

**Not implemented.**

- Media Source Extensions, EME, WebAudio, WebCodecs, picture-in-picture, remote playback, `setSinkId`, and `captureStream`: the
  names are not defined. `srcObject` takes only `null`.
- `loading`, and the counters with the prefix `webkit`.
- The tags of a cue have no style in the paint. `::cue`, the `STYLE` blocks, the regions, and vertical cues have no effect.
- A media file that the user opens as a document is a download.
- `AudioTrackList` and `VideoTrackList` (Chrome does not have them).

### Brotli and WOFF2

The engine has its own Brotli decompressor and its own WOFF2 decoder, because no crate that the project permits
decodes Brotli. The page decodes the WOFF2 file of an `@font-face` rule with it ("Web fonts"). The host
decodes the content encoding of a response (`docs/embedding.md`); a host that sends `Accept-Encoding: br` can call
`gloria::brotli::decompress`.

**Brotli** (`brotli.rs`). `brotli::decompress(input, max_output)` decodes one full stream of RFC 7932 and gives
the bytes or an error. The static dictionary is the file `brotli/dictionary.bin` (122784 bytes; `NOTICE.md` has
its source), and a unit test compares its CRC-32 with the value of RFC 7932, Appendix A.

- The input is not trusted. The decoder does not panic and does not recurse. Each malformed stream gives an error.
- The output is one vector that grows with the bytes that the stream makes. The header of a meta-block states its
  length; the decoder compares that length with the limit before it decodes the meta-block. A window size or a
  length in a header does not make the decoder allocate. A copy reads from the output, so there is no window buffer.
  The decoder makes room in the vector only for bytes that it then appends (at most 4096 literals at a time), and
  the capacity of the vector is never more than `max_output`.
- The working memory is all that the decoder allocates and that is not the output. It is less than 1.4 MB for each
  input, and the decoder needs no limit that refuses a valid stream. The largest part is the lookup tables of the
  prefix codes. One meta-block has at most 256 literal codes, 256 insert-and-copy codes, and 256 distance codes,
  with alphabets of 256, 704, and at most 520 symbols. An entry of a table has 16 bits. A code has a root table of
  256 entries and second tables that are as large as its longest codes need; the largest tables of a full code
  with `n` symbols have at most `n + 376` entries (630, 1080, and 896 for the three alphabets). The ignored unit
  test `largest_tables` calculates these numbers from all histograms of code lengths. The decoder reserves
  `n + 376` entries for each code that the header of a meta-block declares, and it uses the buffers again for the
  next meta-block.
- Measured: `tests/brotli.rs` builds a valid stream of 213726 bytes that declares 256 block types in each
  category and 256 codes in each group, each code with the lengths that give the largest tables. The working
  memory for it is 1365056 bytes. Before the change of 2026-12-11 an entry had 32 bits and the vectors of the
  tables grew by doubling: the same stream needed 4237576 bytes. (An older text said 25 MB; that was an estimate
  and it was wrong.) The streams of the reference encoder in `tests/brotli/` need 5612 to 45168 bytes.
- Bytes after the end of the stream are an error.
- Not supported: the large window of Brotli (a window of more than 16 MB, which is not in RFC 7932) gives
  `Error::Unsupported`; a shared dictionary; a stream that arrives in parts (the caller gives all bytes in one call).

**WOFF2** (`woff2.rs`). `woff2::decode(input, max_output)` converts a WOFF2 file to an SFNT file (TrueType or
OpenType). It reads the header, the table directory (known tags and tags of 4 bytes, UIntBase128 lengths), and the
Brotli stream; it reverses the `glyf` and `loca` transform and the `hmtx` transform; and it calculates the
checksum of each table and `checkSumAdjustment` of the `head` table.

- The tables of the result keep the order of the WOFF2 file. The records of the directory are in the order of
  the tags. Each glyph of a `glyf` table that the decoder makes starts at a multiple of 4 bytes.
- The limit `max_output` is for the output of the Brotli stream and for the result. The decoder adds the lengths
  of the directory and compares the sum with the limit before it decodes the stream.
- A file has at most 128 tables (`woff2::MAX_TABLES`). The glyph count is a number of 16 bits. Each step of a loop
  reads bytes of the input, so the size of the input limits the work.
- The decoder does not compare the lengths that the directory states for the original `glyf`, `loca`, and `hmtx`
  tables with the tables that it makes, and it does not use `totalSfntSize` or the `length` field of the header.
- Not supported: a font collection (the flavor `ttcf`) gives `Error::Unsupported`. The decoder ignores the
  metadata block and the private data block. The old WOFF format (version 1, zlib) is a different format.

The tests are `crates/gloria/tests/brotli.rs` (streams of the reference encoder, streams that the test builds for
each transform of the dictionary, a stream that asks for the largest working memory, truncated input, random
bytes), `crates/gloria/tests/woff2.rs` (a WOFF2 writer
for the tests, each kind of glyph, changed files), and `crates/gloria-ref/tests/woff2_font.rs` (cosmic-text loads
and draws the decoded font). `docs/performance.md` has the speed and the code size.

### DEFLATE and the compression streams

`deflate.rs` has DEFLATE (RFC 1951) with the containers of zlib (RFC 1950) and gzip (RFC 1952). The code is code
of this repository: `zune-inflate` decodes only a buffer that is complete, and no crate of the list compresses.
`CompressionStream`, `DecompressionStream`, and the PNG writer of a canvas use the module. The module is public: a
host can decode `Content-Encoding: gzip` and `deflate` with `deflate::Decompressor` or `deflate::decompress`.

**The compressor** (`deflate::Compressor`: `write` for each part of the data, `finish` at the end).

- It finds matches with hash chains and one step of lazy evaluation, with the numbers of level 6 of zlib (at most
  128 places in a chain). It writes each block in the smallest of the three forms: stored, fixed codes, or
  dynamic codes. A block ends after 16384 symbols.
- The memory is constant: a buffer of 256 KiB, hash chains of 256 KiB, and the symbols of one block.
- It gives the bytes of the blocks that are complete. It does not flush at the end of a part: the stream of the
  data does not depend on the sizes of the parts.
- The header of gzip has no time, no name, and the operating system 255 (not known).

**The decompressor** (`deflate::Decompressor`: `push` gives input, `pull` gives output, `finish` ends the stream).

- The input is not trusted. The decoder does not panic and does not recurse. The window is 32 KiB.
- `pull` takes a limit for the output and a limit for the input of the call. It stops at the first limit, and the
  next call continues. Thus the work of one call has a limit, and the caller decides when the data is made.
- A step that needs more input than the decoder has puts its bits back. The decoder keeps the input that it did
  not read (at most the header of one dynamic block, some hundred bytes, more than the caller gave).
- Each of these is an error: a block type 3, a stored length that does not agree with its complement, lengths
  that are not a prefix code, a code that is not complete (except the two cases that zlib permits), a distance
  before the start of the data, a wrong header, a wrong checksum (Adler-32, CRC-32, and the length of gzip), and
  bytes after the end of the stream. A second member of a gzip file is bytes after the end.
- The header of gzip can have the extra field, the name, the comment, and its CRC; the decoder checks the CRC.

**The streams** (`js/compression.js`, `js/compression.rs`). `CompressionStream` and `DecompressionStream` are
transform streams (`js/streams.js`) with the formats `deflate`, `deflate-raw`, and `gzip`. Each other format
(`brotli` and `zstd` also) gives a TypeError from the constructor: the page has a Brotli decompressor, but no
Brotli compressor, and the two classes take the same formats.

- A chunk that is not a buffer or a view of a buffer gives a TypeError, and the stream has that error.
- Data that is not valid, a wrong checksum, the end of the input before the end of the stream (at the close),
  and bytes after the end of the stream give a TypeError, and the two sides have that error.
- A decompression bomb: one call of Rust makes at most 64 KiB (and one match). Before the stream gives a part to
  its readable side, it waits until that side wants a chunk. Thus the data is made when a reader takes it, and
  the memory of a stream that no one reads is one part and the queue of its input.
- The work counts as steps of the task: one step for each byte that the compressor reads, and one step for each
  4 bytes that the decompressor reads or makes. A script that reads a bomb in a loop stops at the step budget.
- The states of the streams of one page hold at most 64 MiB (`MAX_CODEC_BYTES`; a compressor counts as 600 KiB
  and a decompressor as 200 KiB, and the input that a decompressor did not read counts with its bytes). The
  constructor throws a RangeError above that, and a write to a `DecompressionStream` whose bytes do not fit makes
  the stream fail with a RangeError. The foreign documents (`frames::foreign_document`) hold at most one half
  of the limit, so a frame of another origin cannot take the streams of the page. A stream that ended or failed
  holds nothing, and a stream that no script holds is garbage: the constructor asks for a collection each time
  the states grow into the next eighth of the limit, and when the limit stops it.
- The compressor gives no chunk for a part of the data that does not complete a block. The standard does not
  ask for a chunk for each write.

The tests are the unit tests of `deflate.rs` (each change of one bit of a stream, each truncation, streams of
zlib), `crates/gloria/tests/compression.rs` (streams of `zlib` and of `gzip`, streams of the compressor that
these tools read, the bomb, the budget, the errors), and `crates/gloria/tests/streams.rs`.
`cargo run --release -p gloria --example deflate_tool` compresses and decompresses a file for a comparison with
a reference tool. `docs/performance.md` has the speed and the ratio.

### Form controls

Form controls are drawn by Gloria, not by the host. The style sheet of the engine gives each control the computed style
of Chrome, so the sizes, the baselines, and the effect of author CSS are the ones of Chrome.

| Control | Layout | Paint |
|---|---|---|
| `input` text types, `password` | inline-block, the width comes from `size` (default 20 characters) | value or placeholder; a password shows bullets |
| `input` `submit`, `button`, `reset`; `<button>` | inline-block, the size comes from the label | the label, centered |
| `checkbox`, `radio` | a box of 13 by 13 pixels without a padding and without a border | a box or a circle, with a mark when `checked` or `indeterminate` |
| `select` | inline-block, the width comes from the widest option | the selected option and an arrow; a list box shows its options |
| `textarea` | inline-block, the size comes from `cols` and `rows` | the text, with `white-space: pre-wrap` |
| `range` | a box of 129 by 16 pixels | a track, its part below the value, and a round thumb (`input/slider.rs`) |
| `color` | a box of 50 by 27 pixels | a swatch with the color of the value |
| `progress` | a replaced box of 10em by 1em without a ratio, with `vertical-align: -0.2em` | a track and the value part (`input/gauge.rs`) |
| `meter` | the same, 5em by 1em | a track and the value part, in the color of its region |
| `label` | an inline box | none |

**The sizes** (`layout/controls.rs`).

- The width of a text field is `a * (size - 1) + m`, rounded up. `a` is the average width of a character of the font
  (`TextHost::average_width`), and it is not less than its rounded value. `m` is the ascent, and it is not less than `a`.
  The width of a `textarea` is `a * cols`, rounded up, and 16 pixels for a scroll bar.
- Some fonts have an average width that is not correct (the list `ZERO_WIDTH`, from Chrome). For them, `a` and `m` are
  the width of "0".
- The line of an `input` has at least the normal line height, and it is in the middle of the box. It can be higher than the box.
- A drop-down list has the normal line height, also if the author sets `line-height`. Its text has a distance of 4 pixels from
  the start side and 12 pixels from the end side (`tree::MENU_PADDING`).
- An `input` is a scroll container for the engine, because its text scrolls. A script reads `overflow: clip`, as in Chrome, and
  its `clientWidth` does not have the padding.

**The baselines.** A text field has the baseline of its line, and a `textarea` has its bottom margin edge. A check box, a radio
button, and a slider have their bottom border edge. A color well has the bottom of its swatch. A button without content has
the bottom of its content box in a line, and its bottom border edge in a flex container.

**The look** (`theme.rs`, `paint/build/controls.rs`). The computed border of a text field is `2px inset`, and the one of a
button is `2px outset`. The page does not paint them as long as the author declares no property of the background or of the
border: it paints a line of 1 pixel with a radius of 2 pixels. The colors are the colors of Chrome on macOS for a control at
rest, below the pointer, during a press, and disabled, in the two color schemes.

- `ComputedStyle::authored` says if the author declared such a property. The cascade sets it from the level of the
  declaration that wins, so a value that is the same as the default counts too. `revert` gives the look back.
- The properties are `background-*` without `background-repeat`, `border-*`, and `border-image-*`. `box-shadow` counts for a
  text field and a `textarea`.
- A check box, a radio button, and a slider keep their look with each of these properties.
- A list box always has the look of its style.
- `outline-style: auto` is a ring of 2 pixels with round corners, for each `outline-width`.

**Differences from Chrome.**

- The `font-family` of a control is `Arial, sans-serif`. Chrome has only `Arial`. A device without Arial gets the sans-serif font.
- A date or time type is a text field without parts, so its size is not the size of Chrome.
- Chrome rounds the metrics of a font in device pixels. The engine rounds them in CSS pixels, so on a screen with a density of
  2 a text field is 6 pixels wider.
- The font that the system uses for the user interface (`system-ui`) can have another average width.
- The button of a file control has no look for the pointer.
- A list box shows its scroll bar only if its options need it, and the bar takes no space.
- A `progress` or a `meter` with a background or a border of the author is flat, and the value part keeps its color.

**The gauges.** A `progress` without a `value` attribute shows a part in the middle that does not move: an animation
would ask the host for frames without an end. The color of a `meter` is green in the region with the optimum, yellow
in the region beside it, and red in the region after that (HTML Standard, section 4.10.14). The bar goes along the
inline axis of the element, from the start side. There are no
`::-webkit-progress-*` and `::-webkit-meter-*` pseudo-elements.

**`accent-color`** gives the color of a progress bar, of a slider, and of a checked checkbox or radio button that is
not disabled. If the contrast of the color with white (or with black, in the dark scheme) is less than 3, the control has
the look of the other color scheme, as in Chrome. A `meter` does not read it: its colors have a meaning. The property
does not animate.

**`appearance`.** The style sheet of the engine gives the controls `auto`, and each keyword except `none` is `auto`.
`none` removes what the page draws in the box of a control, and the CSS of the box stays:

- A `select` has no arrow.
- A checkbox or a radio button is a box without content: 0 by 0 pixels and its border. It has no mark and no accent color.
- A slider has no track. Its thumb stays.
- A gauge is flat: the value part fills the height of the content box. If the box has a background, that background is
  the track.


## 7. The display list

The display list is a `Vec<DisplayItem>` in paint order. All coordinates are CSS pixels in the coordinate space of the page,
after scroll offsets. A frame of a transition or an animation that changes only paint properties builds the display list
again from the same fragment tree: the fragments of the element get the new style, and layout does not run (section 5,
"Transitions and animations"). The items:

```rust
pub enum DisplayItem {
    Rect { rect: Rect, color: Color, radii: Radii },
    Border { rect: Rect, widths: Edges, colors: [Color; 4], styles: [BorderStyle; 4], radii: Radii },
    Gradient { rect: Rect, radii: Radii, gradient: Gradient },
    Shadow { rect: Rect, radii: Radii, offset: Point, blur: f32, spread: f32, color: Color, inset: bool },
    Text { origin: Point, text: String, font: FontId, size: f32, color: Color, letter_spacing: f32, word_spacing: f32, width: f32, rtl: bool, flow: TextFlow },
    Line { from: Point, to: Point, width: f32, color: Color, style: BorderStyle },   // text decorations
    Image { rect: Rect, image: ImageId, source: Rect, radii: Radii, sampling: Sampling },   // one tile; repeat makes more items
    PushClip { rect: Rect, radii: Radii },
    PushClipPolygon { points: Vec<Point>, even_odd: bool },                          // `PopClip` ends it
    PopClip,
    PushTransform { matrix: [f32; 6] },
    PopTransform,
    PushOpacity { opacity: f32, bounds: Rect },
    PopOpacity,
    PushBlur { radius: f32, bounds: Rect },
    PopBlur,
    PushEffect { bounds: Rect, opacity: f32, filters: Vec<Filter>, blend: BlendMode, backdrop: Option<Box<Backdrop>>, mask: Option<Box<GroupMask>> },
    PopEffect,
}
```

- `origin` of a text item is the left end of the baseline. The text is one run with one font selection and one direction.
  If `rtl` is true, the text is in logical order, and the host draws each character from right to left, also a Latin
  letter (`bdo dir=rtl`), and with the mirrored glyph of a bracket (UAX 9, rule L4). The first character is at the
  right end. The `TextHost` interface has no direction: the width of a run does not depend on its direction.
  The item carries the string, not glyphs: the host shapes the string at paint time with the same font selection that measured it.
  The item also carries the width that layout used.
  `flow` is `Horizontal` for all text of a horizontal line. The text of a vertical line has another value, and
  then `origin` and `width` have another meaning (section 6, "Vertical writing", "The text items").
- An image item refers to a decoded image by `ImageId`. `Page::image(id)` returns the RGBA pixels. The host can cache its own form of the image.
  `source` is in pixels of the image, and `rect` is in CSS pixels: an image with a pixel density of 2 has a `source`
  that is two times as large as its `rect`. `sampling` is `Sampling::Smooth` or `Sampling::Nearest` (`image-rendering`):
  it says how the host finds the color of a device pixel when the image is drawn larger or smaller than its pixels.
  `Smooth` is a filter that mixes the pixels around the point (the reference rasterizer uses a bilinear filter).
  `Nearest` takes the nearest pixel, so each pixel of the image stays a sharp rectangle.
- The push and pop items are balanced.
- `-webkit-gradient()` is a linear gradient between its two points, or a radial gradient around the center of its second circle: the
  display list has no gradient between two circles with different centers.
- A gradient item has all the data that a host needs. The builder resolves the keywords, the lengths, and the color
  hints of CSS:

  ```rust
  pub struct Gradient { pub shape: GradientShape, pub stops: Vec<(f32, Color)>, pub repeating: bool }
  pub enum GradientShape {
      Linear { start: Point, end: Point },                       // position 0 is at `start`, position 1 is at `end`
      Radial { center: Point, radius_x: f32, radius_y: f32 },    // position 1 is on the ellipse with these radii
      Conic { center: Point, angle: f32 },                       // position 0 is `angle` degrees clockwise from the top; 1 is one turn
  }
  ```

  The points are in the coordinates of `rect`. The stops are in ascending order. A position can be less than 0 or more
  than 1. Two stops can have the same position: the color changes sharply there. Before the first stop and after the
  last stop the color stays, unless `repeating` is true: then the part from the first stop to the last stop repeats
  in the two directions. A color between two stops is a linear mix with premultiplied alpha. A color hint of CSS
  becomes seven stops on its curve, so a host has only linear parts.

- A shadow of `text-shadow` is a copy of the text item and of its decoration lines, with the color of the shadow and
  at the offset of the shadow. The copies are before the text item; the first shadow of the list is the last copy.
  A shadow with a blur is in a group: `PushBlur { radius, bounds }`, the copies, `PopBlur`. The host draws the group
  into a separate layer and blurs the layer with a Gaussian function with a standard deviation of `radius / 2`.
  `bounds` is the box of the text before the blur. The reference rasterizer uses three box blurs for the Gaussian
  function, and it blurs after the current clip, not before it. A host that cannot blur can draw the group without
  the blur: the shadow is then sharp.
- `clip-path` makes a clip around all the items of the box and of its descendants. A box, `inset()`, `circle()`, and
  `ellipse()` give a `PushClip`: a circle or an ellipse is a rounded rectangle with radii of half its size.
  `polygon()`, `path()`, and `shape()` give a `PushClipPolygon` with the points in page coordinates. `PopClip`
  ends the two kinds of clip. A box with a `clip-path` is a stacking context.
- `clip: rect()` clips an absolutely positioned box and its descendants (`build::rect_clip`). It makes no stacking
  context, so each positioned descendant that paints in another context gets the clip too. The text for a screen
  reader of many pages uses it.
- A stacking context with `filter`, `backdrop-filter`, `mix-blend-mode`, or a mask is a group: `PushEffect`, its items,
  `PopEffect` (section 6, "Filters and blend modes"). The host does these steps:
  1. It starts a new transparent layer.
  2. If `backdrop` is not `None`: it copies the layer below, applies `backdrop.filters` to the copy, and draws the
     copy into the new layer inside `backdrop.rect` with `backdrop.radii`.
  3. It draws the items of the group into the new layer.
  4. It applies `filters` to the layer, in order.
  5. If `mask` is not `None`: it multiplies the layer by the coverage of the mask. It draws the items of each
     `MaskLayer` into a transparent layer of its own, takes the alpha value (or the luminance, if `luminance` is
     true), and combines the layers in the order of the list with `composite`.
  6. It multiplies the layer by `opacity`.
  7. It composites the layer into the layer below with `blend`, through the clips that are open at the push.

  `paint::Filter` has the functions with lengths in CSS pixels: `Blur` has the standard deviation, and
  `DropShadow` has the offset, the standard deviation, and an sRGB color. `paint::BlendMode` has the 16 blend
  modes. A group with no filters, an opacity of 1, and `Normal` isolates the blend modes of its items. The box of
  the group has no `PushOpacity`: the group has the opacity. A host that does not know the item draws the items
  without the effects. `crate::filter::apply` is the software form of step 4.

### Backgrounds

`Builder::background` paints the background of a box. The color is first, with the clip of the last layer. Then the
layers come from the last to the first: the first layer of the list is the top layer. Each background longhand is a
list (`style::Layers`); a list that is shorter than `background-image` repeats.

For each layer, `background-clip` gives the box that shows the layer, and `background-origin` gives the positioning
area. `background-attachment: fixed` makes the viewport the positioning area, so the image does not move in a
scroll. `local` makes the area the scroll extent of a scroll container, moved by its scroll offset; the clip is then
the padding box. `background-size` gives the size of one tile in the area. A gradient has no natural size: `auto`,
`cover`, and `contain` give it the size of the area. `background-repeat: round` changes the size so that a whole
number of tiles fills the area. `space` puts the tiles that fit at equal distances; if only one tile fits,
`background-position` gives its place.

An inline box with more than one line has one background: the positioning area is the box on one line, and each
fragment shows its part (`fragment::Slice`; `box-decoration-break: slice`). If a block breaks the inline box, the
part before the block and the part after it have a background each.

Each tile is one `Image` or `Gradient` item. A `PushClip` with the clip box surrounds the tiles if a tile goes
outside of the box or the box has round corners. One gradient tile that covers the clip box is one item with the
shape of the box, and no clip. One layer makes 4096 tiles at most.

### Text as a clip

`background-clip: text` shows a background only in the glyphs of the box. It needs no display item of its own: the clip
is a `PushClipPolygon` item with the outlines of the glyphs, which the host gives with `TextHost::outline`, as for a
canvas. `paint/text_clip.rs` converts the outlines to lines and joins all contours to one polygon: a line goes from the
first point to each contour and back, and the rule `nonzero` cancels the two ways. `Builder::text_shape` collects the
text. The tests are `crates/gloria/tests/text_clip.rs`, and `a_text_clip_has_the_shape_of_the_text` in
`crates/gloria-ref/tests/pages.rs`.

- The clip has the text of the box, of its descendants in the flow, and of its floats, with their decoration lines. The
  text of an absolute box and of a box with a transform is not in it, as in Chromium.
- Each layer has its own clip. The color has the clip of the last layer. `text` is also a value in the shorthand.
- A host without outlines (`None`) gets the text in one color: the background color, the middle between the ends of the
  gradient, or for a picture the color of the text without its transparency. Thus the text can be read.
- The work for one display list has a limit: 1048576 points and 1048576 visits of a fragment. Above the limit of the
  points, the text has one color. The points count as bytes of the list (the layout limit).
- A run from right to left goes to `outline` with U+202E before it.
- Limits: a glyph without an outline (a color emoji) is not in the clip. `border-area` does not parse.

`-webkit-text-fill-color` is the color of the glyphs, also in a text control. `currentcolor` is the initial value. The
decoration lines, the shadows, the emphasis marks, and the caret use `color`. A `webkit`-cased name of a style object
(`webkitTextFillColor`) is the name with `-webkit-`.

### Text decorations

`ComputedStyle::decorations` has one `Decoration` for each box with a decoration around the text (at most 8): the
lines, the style, the color, the thickness, the offset, and the font size of that box. Thus the line of a box has one
place and one thickness across its children. `paint/decoration.rs` makes the items:

- The thickness is a whole number of pixels: `auto` and `from-font` are one tenth of the font size. A percentage is a
  part of the font size.
- The underline starts one half of its thickness below the baseline, or at `text-underline-offset`. The overline ends
  at the top of the text. The middle of the line through the text is one third of the ascent above the baseline.
- The underline and the overline are below the text in the paint order, and the line through the text is above it.
- `solid`, `double`, `dotted`, and `dashed` are `Line` items (`double` is two of them). `wavy` is a `Rect` item in a
  `PushClipPolygon` with the shape of the wave. A wave with more than 4096 steps is a straight line.
- `text-decoration-skip-ink`: the underline has gaps where a glyph crosses it. The page reads the glyphs from
  `TextHost::outline`, so a host without outlines gets a line without gaps. `auto` has no gaps below text with
  ideographs, kana, or hangul. `Core::ink` keeps the gaps of 1024 texts. Upright text and an overline have no gaps.
- `text-decoration-inset` moves the ends of the lines of a box (`layout/inline/insets.rs` writes `TextFrag::insets` after the
  layout of the lines): the start is at the first piece of the box, and the end is at its last piece. `auto` is one half of
  the thickness, from 1px to 2px. Limit: an inline box that a block cuts has the insets at each part.
- The shape of a wave is not in the clip of `background-clip: text`.

The sizes are the ones of Chrome. The tests are in `crates/gloria/tests/text_props.rs`.

### Border images

`border-image` has no display item of its own. `paint/border_image.rs` calculates the pieces: a part of the image and
its place on the page. `Builder::paint_border_image` makes one `Image` or `Gradient` item for each piece, in the place
of the `Border` item. Without an image that can show (`none`, a load that failed or is not at its end), the box has the
border of its style. The tests are the unit tests of the module and `crates/gloria/tests/border_image.rs`.

- The area is the border box and the outset. A number of the width and of the outset is a multiple of the used width of
  the border. Thus a box with `border-style: none` shows an image only if `border-image-width` has a length, a
  percentage, or `auto`.
- A gradient, and an SVG file that has only a ratio, get their size from the area. The engine draws an SVG file one
  time, with one scale that gives the corners their size, and each piece shows a part of that drawing.
- A piece of a gradient whose size is not the size of its region is in a `PushTransform` item.
- An edge has 1000 tiles at most, and the middle has 64 by 64. With more tiles, the tiles get larger.
- The fragments of an inline box show parts of one border image (`fragment::Slice`).
- The page loads the image as it loads a background image (`ComputedStyle::image_urls`): the same `Referer`, Fetch
  Metadata, and cache.
- Limits: the image does not follow `border-radius` (the standard says so) and does not animate. The collapsed borders
  of a table show it too. `-webkit-border-image` is the same property, so the middle needs `fill`.
- A text control with a `::selection` style draws the selected text as a separate text item with the color of that style,
  and the rectangle of the selection has the background color of that style. A placeholder has the color and the font of
  `::placeholder`.

Paint order follows CSS 2.2 appendix E: for each stacking context, the background and borders of the root, the children with
negative `z-index`, the block backgrounds in flow, the floats, the inline content, the positioned descendants with `z-index: auto` or 0, and the children with positive `z-index`.
Two positioned boxes with the same `z-index` paint in tree order, also if the layout places one of them later
(an `absolute` box after its siblings). `LayoutBox.order` has that order: the items of a flex container and of a
grid count in their order after the `order` property.
A transform has no effect on an inline box (CSS Transforms 1, "transformable element").
`opacity` less than 1, a transform, a `clip-path`, a mask, and a `z-index` on a positioned box make a stacking context.

### The motion path

`offset-path`, `offset-distance`, `offset-rotate`, `offset-anchor`, `offset-position`, and the shorthand `offset` are done (CSS Motion
Path 1; `style/motion.rs`; tests: `motion-path.html`, `offset-paths.html`, and `offset-values.html` of
`crates/gloria-ref/tests/chrome`). A `path()` starts at the top left corner of the border box. `ray()`, the basic shapes, and
the boxes are in the coordinates of the containing block, and `offset-position` is there too. A corner has the direction of the line that ends there, as in Chrome. `url()` does not parse.

The matrix comes after `scale` and before the list of `transform` (`paint::build::offset_matrix`), and
`svg::style::MotionSpec` has it for an element of SVG. The elements of one rule share the path and its lines. A path gives a
box a transform, so it makes a stacking context and a containing block (`ComputedStyle::has_transform`).

A route that is not a `path()` reads the boxes of the containing block (`ComputedStyle::moves_around`). The layout knows them
only after the place of the box: the pass for the overflow gives them to the fragment (`BoxFrag::around`), and `Core::around`
has them for a script that asks for a rectangle. New code that calculates the transform of a box gives them to
`transform_matrix`.

The known differences to Chrome: an inline box as the containing block has another place, and a place on an ellipse differs by
at most 0.2 pixels.

### 3D transforms

The code is in `matrix.rs` (the matrices), `paint/space.rs` (the order of the planes), and `paint/build.rs`
(`Builder::context_3d`). The tests are `crates/gloria/tests/transforms_3d.rs`, whose numbers are the results of
Chrome, and `crates/gloria-ref/pages/transforms.html`.

- **The cost for a page without a third dimension is zero.** A box goes into the code of three dimensions only if one
  of its functions has no form of two dimensions, or if the box or its parent has `perspective` or `transform-style:
  preserve-3d`. Each other box has the `PushTransform` item of two dimensions.
- **The children of a space.** `perspective` and `preserve-3d` apply to the children in the flat tree; an element
  with `display: contents` is not a level. The cascade records this in the style of the child
  (`ComputedStyle::in_space`), because a fragment can be a child of another box than its element.
- **The used value of `transform-style`** is `flat` if a property draws the box and its descendants as one picture:
  `opacity` below 1, `filter`, `backdrop-filter`, `mix-blend-mode`, `isolation`, `clip-path`, `clip`, a mask, and
  `overflow` that is not `visible` (`ComputedStyle::preserves_3d`).
- **The item.** The projection of a turned plane without a perspective is an affine map, so its item is
  `PushTransform`. Only a matrix with a perspective makes `PushProjection`: a matrix of 3 by 3 numbers, the bounds of
  the items, and the nearest affine map for a host that cannot draw a projection.
- **A 3D rendering context** starts at a box whose used value is `preserve-3d` and whose parent is not in one. The
  builder puts the items of each box of the context into planes (`paint::space::Plane`). The items of a box are in
  more than one plane if a child paints between them. `space::order` puts the planes in order: it compares two
  planes at the center of the area that they have in common on the page, and the paint order decides for two planes
  with the same depth. With more than 64 planes, the depth of the centers decides.
- **Planes that intersect are not cut.** Chrome cuts them; here, one plane is above the other in its full area.
- **`backface-visibility: hidden`** removes a plane whose back is to the viewer. A child of a `preserve-3d` box with
  this value is a plane also without a transform.
- **A point behind the viewer** (`W <= 0`) does not show and takes no pointer event. A distance of `perspective`
  below 1 pixel is 1 pixel.
- **The geometry.** `paint::build::Map` maps a box to the page for `getBoundingClientRect`, `Page::boxes`, and the
  popups; new code that follows the transforms of the ancestors uses it. The scrollable overflow has the bounds of the
  planes (`fragment::planes`). A box of the top layer is a child of the viewport: the space and the transforms of its
  parent do not apply to it.
- **The hit test and the parts.** Each plane has its own result of the hit test and of the search for a scroll bar or a
  resize handle (`Plane::found`, `Plane::parts`), and the nearest plane to the viewer wins.
- **Interpolation.** `rotate3d()` with one axis interpolates the angle; two axes take the short way between the two
  rotations. `perspective()` interpolates the inverse of the distance. Other lists become matrices, whose parts are
  those of CSS Transforms 2, section 13.

### The hit test

`paint::build::hit_test` finds the box at a point with the code that builds the display list. The builder walks the
fragments in paint order and makes no items; the last fragment that contains the point is the result. Thus the hit
test follows stacking contexts, `z-index`, positioned boxes, and floats exactly as paint does.

- A box takes the point in its border box, with the border radii. A text fragment takes it in its rectangle.
- A clip of `overflow` hides the parts of the descendants outside of the padding box.
- A transform maps the point with the inverse of its matrix. A matrix without an inverse hits nothing. The planes of
  a 3D rendering context have the order of their depth ("3D transforms").
- A box with `pointer-events: none` or `visibility: hidden` does not take the point; its descendants can.
- A box with an opacity of zero takes the point.
- If only the viewport has the point, the result is the root element.

- The root element is below each other box, also below a box with a negative `z-index`.
- A box without a node belongs to the element around it. The box of an absolutely positioned pseudo-element is in the
  fragment of its containing block: `build::pseudo_owner` finds its element, so a click on a card that the `::after` of a
  link covers goes to the link.

`elementsFromPoint` of a document and of a shadow root gives each element at the point, from the top
(`build::hit_list`). The builder keeps each fragment at the point in place of the last one only, and an `svg` element
gives each shape. The rules are the ones of Chrome: the text of an element does not put the element into the list, a
pseudo-element is its element, two equal entries after each other are one entry, and the last entry is the root
element. A shadow root also gives the elements around its host. Chrome gives the planes of a 3D rendering context in
the order of the document; Gloria gives them in the order of their depth, as CSSOM View says. A shadow root that is not
connected gives no element. The fragments that a search visits count as steps of the task. The tests are
`crates/gloria/tests/elements_from_point.rs`.

`Page::hit_test`, `document.elementFromPoint`, the hover state, and the pointer events use it. The wheel scrolls the
scroll containers that are ancestors of the result in the fragment tree. A box with `overflow: hidden` or
`overflow: clip` on an axis does not scroll on that axis for the user; a script can scroll only a box with
`overflow: hidden`. The viewport has its own `overflow` (section 6, "Overflow and scrolling").

A pointer move tests the point before its events, for their target. Its default action sets the hover state from a
second test after the listeners, but only if a listener changed a fact that the test reads (`Core::hit_facts`: the
version of the tree and of the states, the layout, the styles, the scroll offsets, and the visual viewport). Else the
first result is the result. A new input of the hit test that a script can change must be in `HitFacts`.

### Touch

`InputEvent::Touch` is one finger that changed. `crates/gloria/src/input/touch.rs` has the fingers and the gesture,
`input/pointer.rs` has the capture and the events of the borders, and `js/touch.js` has `Touch`, `TouchList`, and
`TouchEvent`. The tests are `crates/gloria/tests/touch.rs` and `crates/gloria/tests/input_review.rs` (the attack
tests of an independent review).

A finger belongs to the document that it touched, also when it moves out of the frame. `touches` has only the
fingers of that document: a document of another origin does not see that the user touches the page at another place.
The page keeps the numbers of a finger (`TouchState`). The document keeps its nodes (`DocumentData::pointers`), so
a navigation cannot leave a handle of an old heap.

| Step of the user | Events at the element |
|---|---|
| A finger comes | `pointerover`, `pointerenter`, `pointerdown`, `touchstart` |
| It moves more than 10 px | `gotpointercapture` (before the first event after `pointerdown`), `pointermove`, `touchmove` |
| The page starts to scroll | `pointercancel`, `lostpointercapture`, `pointerout`, `pointerleave`, `touchcancel`; then only `scroll`, and `scrollend` at the end |
| It leaves | `pointerup`, `lostpointercapture`, `pointerout`, `pointerleave`, `touchend` |
| It was a tap | `mouseover`, `mouseenter`, `mousemove`, `mousedown`, `mouseup`, `click` (with `pointerType` `touch`) |

- **The tap.** One finger that moves 10 px or less. The page does not give moves below this distance to the
  document, as Chrome does. The page gives the tap to itself as the events of a pointer, so the focus, the caret, a
  control, and the list of a `select` do what they do for a click. It looks for the element again, because a listener
  can have changed the tree. The events go only to the document that the finger touched: if a listener moved a frame
  below the finger, the tap ends without a click. Thus a page cannot make a click of the user in a frame of another
  origin. A canceled `touchstart` or `touchend` stops the tap. A canceled `pointerdown` stops
  only the mouse events. The tap is one user activation, at `touchend`: the events of the pointer after it are no
  second one. The hover state stays at the element until the next tap or the next scroll, as on a phone.
- **The double tap** (`input/gesture.rs`; tests: `tests/double_tap.rs`). Two taps in 300 ms and 100 px zoom the page to the
  block at the point, and two more go back to the smallest scale. The block is the nearest ancestor with a block box; a
  frame is one block. The numbers are the ones of `AnimateDoubleTapZoom` of Chrome: a margin of 5 px, at most the scale 1,
  and at least 1.2 times the smallest scale. There is no animation. The two taps give no mouse event and no `click`.
  Such a page gives one tap its `click` after the 300 ms. Only a page with a layout viewport that is wider than the
  screen, with a range for the scale, and with `touch-action` that permits it has this zoom. Each other page gives the
  `click` at once, and its second fast tap gives `dblclick`.
- **The long press** (tests: `tests/context_menu.rs`). One finger that stays in its 10 px for 500 ms. The time comes from
  `Clock`, and `Page::pump` does the work (`Page::touch_tick`). `InputEvent::Touch` has no time, so the page cannot see
  that an `End` is late. Thus the first `pump` after the 500 ms only marks the press, and a `pump` at least 16 ms later
  starts it (`LATE_END_TIME`). An `End` between the two is a tap: a slow frame of the host gives no menu. The section
  "The context menu" has the events. The release gives `pointerup` and `touchend`, and no `click`. Until then the finger
  does not scroll. It extends the selection by words, or it drags an element with `draggable=true`. A canceled
  `touchstart` stops the long press, and a finger on a slider has none.
- **`dblclick`.** `detail` of `mousedown`, `mouseup`, and `click` is the number of the fast presses at one place: 500 ms
  and 6 px for the mouse, 300 ms and 20 px for a finger. After the second `click`, the page dispatches `dblclick`.
- **The scroll.** After the first `touchmove` that no listener canceled, the page decides. It scrolls if there is
  one finger, `touchstart` was not canceled, `touch-action` permits the direction, and something at the place has a
  range on the axis. The scroll has one axis (the axis of the larger distance), it starts after the 10 px, and it
  keeps its scroll container until the finger leaves. The order of the search is: the open list of a `select`,
  the scroll containers and the text controls from the innermost one, the viewport, and then the documents around
  the frame. The first one that can move in the direction is the result. If none can move, the first one with a
  range is the result: a finger at the end of a list scrolls nothing. If nothing has a range, the events go on.
- **The pinch** (tests: `tests/pinch_zoom.rs`). A second finger ends the tap. If the device has a touch screen, the page
  can zoom, and `touch-action` permits `pinch-zoom`, two fingers zoom the visual viewport after one of them moved
  10 px: the documents get `pointercancel` and `touchcancel`. The point in the middle of the fingers stays below them. When one finger leaves, the
  other one scrolls on both axes. If a listener canceled a `touchstart` or the first `touchmove`, the events of the two
  fingers go to the document. The elements around the `iframe` count for `touch-action`, because the pinch zooms the page.
- A drag along a slider moves its thumb. A drag across it scrolls.
- The inertia is the work of the host: it knows the speed of the finger and the frame rate of the display. It reads
  `Page::touch_scrolls` before the `End` and sends `Wheel` events after it.
- Chrome goes on with `touchmove` events that a listener cannot cancel while it scrolls. Gloria sends `touchcancel`
  at the start of the scroll, as older browsers did: a page then has one end for each touch.
- **`touch-action`** has `auto`, `none`, `manipulation`, `pan-x`, `pan-y`, the four directions, and `pinch-zoom`. For a
  scroll, the used value is the intersection of the values from the target to the nearest scroll container. For a zoom,
  it is the intersection of the values of all elements around the target. `auto` alone permits the double-tap zoom.
- **Passive listeners.** A listener of `touchstart`, `touchmove`, `wheel`, or `mousewheel` of the window, the document,
  the root element, or the body is passive if its options do not say `passive` (DOM Standard, "default passive
  value"). An event handler (`window.ontouchmove`) is passive there too, and its result `false` does nothing.
- **The capture.** The element under the finger captures the pointer before `pointerdown`. `setPointerCapture`,
  `releasePointerCapture`, and `hasPointerCapture` work for a finger and for the mouse while a button is down. A
  number of a pointer of another document gives `NotFoundError`. The capture of the mouse ends at the edge of the
  frame that has the element.
- **The borders.** `pointerover`, `pointerenter`, `pointerout`, `pointerleave`, and the same events of the mouse
  come before the move that made them. The enter events go to at most 256 elements, and the page skips them if
  nothing listens.
- **The touch screen of the device.** `Page::set_touch_points` gives `navigator.maxTouchPoints` and the media features
  `pointer`, `any-pointer` (`coarse`), `hover`, and `any-hover` (`none`). A document has `TouchEvent`, `Touch`, `TouchList`,
  and the handlers `ontouchstart`, `ontouchmove`, `ontouchend`, and `ontouchcancel` only if the number was not 0 when the
  page made it: pages use `'ontouchstart' in window` to find a phone. Without the setting, a finger gives the
  pointer events and the mouse events and no touch events.
- `getCoalescedEvents` (only in a secure context) gives a list with the event itself for a trusted `pointermove`.
  `getPredictedEvents` gives an empty list.
- Not implemented: the size and the pressure of a finger, the zoom with one finger after a tap, and the animation
  of a zoom.

### The visual viewport

The layout viewport is the rectangle in which the page has its layout and its fixed boxes. The visual viewport is the
part of it that the screen shows (`crates/gloria/src/visual.rs`; tests: `tests/pinch_zoom.rs`). Its scale changes with the
pinch, the double tap, and `Page::set_page_scale`. A change of the scale does not change the layout. Only the document of the
page has a visual viewport of its own; a frame always has the scale 1, so it cannot see the zoom of the page.

`View` is the one conversion between the two spaces. The page converts at its boundary: `handle_event`, `hit_test`,
`TextInputState`, `PickerRequested`, `ContextMenu`, `selection_ends`, and `drag_over` have coordinates of the screen. All
other code works in the layout viewport. A new function of `Page` with a place must use `View::point_in_page` or
`View::rect_on_screen` (`Page::on_screen` for a place in a frame).

- **Paint.** If the scale is not 1 or the offset is not 0, all items of the display list are in one `PushTransform`.
  The size of the glyphs comes from the transform, so the text is sharp. The raster of an SVG drawing follows the scale in
  steps of 1, 2, and 4. The scroll bars of the document are at the edges of the screen, and their size does not change.
- **The scroll of the user** moves the visual viewport first (`Core::pan`), and then the layout viewport. A scroll of a
  script moves only the layout viewport, as in Chrome.
- **The coordinates of a script** are the ones of the layout viewport: `clientX`, `getBoundingClientRect`, and `pageX`.
  `visualViewport` has `offsetLeft`, `offsetTop`, `pageLeft`, `pageTop`, `width`, `height`, and `scale`.
- **The keyboard.** `Page::set_keyboard_height` makes the visual viewport lower. The layout does not change.
- **The numbers of the host.** A place, a distance, or a size that is not a finite number is 0 (`visual::number`), or it
  would stay in an offset. A new function of `Page` that takes a place gets the same check from `View::point_in_page`.

**The touch screen decides.** The viewport tag, the fallback of 980 pixels, the pinch, and the double tap have an effect
only if `Page::set_touch_points` gave a number that is not 0. Chrome on a desktop computer ignores the tag too. Without a
touch screen, the layout viewport has the size of the host, and the scale of `Page::set_page_scale` has the limits 1 and
5. The page keeps the tag (`Core::used_tag` decides if it has an effect). Thus a change of the number applies the rule
again, and the window gets `resize` if the layout viewport changed.

**The viewport tag** (`visual/tag.rs`; tests: `tests/meta_viewport.rs`). The last `<meta name=viewport>` of the document of
the page gives the size of the layout viewport and the limits of the scale. The rules are the ones of Chrome on Android, and
the tests have numbers that Chrome gave.

| Property | Values |
|---|---|
| `width` | `device-width`, `device-height`, or a number from 1 to 10000. The height follows the form of the screen. |
| `initial-scale`, `minimum-scale`, `maximum-scale` | A number from 0.1 to 10. A text without a number is 0.1. Without limits in the tag, the limits are 0.25 and 5. `minimum-scale` alone does not go above 5. |
| `user-scalable` | `no` and a number between -1 and 1 forbid each zoom of the user. |
| `interactive-widget` | `resizes-visual` (default), `resizes-content` (the keyboard makes the layout viewport lower too), `overlays-content` (the keyboard changes nothing). |

- Only a comma and white space separate two properties. A semicolon is a part of the value, as in Chrome.
- A page without a width and without a scale gets the size of the screen. With `Page::set_wide_fallback`, it gets a width
  of 980 pixels at the scale that fits.
- The smallest scale shows the full layout viewport: the visual viewport is never larger.
- A change by a script has its effect at the next update, or when the script reads `innerWidth`. The window gets `resize`,
  and then `visualViewport` gets it. The scale of the user stays, unless the new tag has another `initial-scale`. If a script
  removes the tag, the viewport stays.
- The property `height` is not implemented: in Chrome it changes the height of the layout viewport.
- Chrome also makes the smallest scale smaller if the content is wider than the layout viewport, and it starts at that
  scale. Gloria does not: the page scrolls.

### The context menu

`input/menu.rs`; tests: `tests/context_menu.rs`. A long press, a press of the secondary button, and the context-menu key
(or Shift+F10) dispatch `contextmenu`, a trusted `PointerEvent`. `button` is 2 for the mouse and -1 for the others, as in
Chrome. If no listener cancels it, the host gets `PageEvent::ContextMenu` with the link, the image, the selected text, and
the state of the control. The page has no menu of its own.

- **A long press** on a link or on an image gives only the menu. `-webkit-touch-callout: none` stops this menu. On text,
  it selects the word, and a text control and an editing host get the focus. `user-select: none` stops the selection. A
  press on the selection keeps it. A finger on a place with none of these gives the event and no menu.
- **A draggable element** (`draggable=true`) starts its drag when the finger moves after the long press: `dragstart`,
  `pointercancel`, `touchcancel`, and then the operation of the section "Drag and drop". A link, an image, and the
  selection have no drag with a finger.
- **The secondary button** moves the focus and the caret to the point before the event. A press on the selection
  keeps it.
- **The key** uses the caret, the middle of the element with the focus, or the start of the selection.

Security: the event goes only to the document at the point. The facts go only to the host, because the link can be in a
frame of another origin. A menu and a selection come only if the element that got the event is still at the point after the
listeners: a page cannot put another link below the finger. A long press is no user activation. Its release is one, as
for each finger.

### The selection of a document

The user selects text of a document outside of the text controls (`crates/gloria/src/editing/`, `input/select.rs`;
tests: `crates/gloria/tests/selection_user.rs`). The state is in Rust: each document has an anchor and a focus
(`DocumentData.selection`), and each is a boundary point (a node and an offset). `window.getSelection()` is a view
of that state: a change by the user shows in the object, and a change by a script shows on the screen. A document
has one selection, and a selection has at most one range. A change of the tree moves the two boundary points as it
moves the boundary points of a live range.

`editing::geom::Map` connects the boundary points to the fragment tree. It is temporary: the page builds it for one
question, and it is not in the layout meter. A text fragment knows the bytes of its text node (`TextFrag.src`), and
a forced line break makes an empty text fragment that marks the end of its line.

- A point gives a boundary point (`Map::position_at`): the line whose vertical range is nearest to the point in the
  nearest block, then the place in the line whose edge is nearest. In a run from right to left the offset grows to
  the left. A point in the left half of a replaced box is the place before the box. A block that breaks between
  columns has one fragment for each column, and the map reads each of them.
- A range gives rectangles (`Map::range_parts`): one part for each text fragment that the range touches, and one
  part for each replaced box in the range. The parts of a line that wraps are in each of its lines.
- The keys move the focus of the selection: by a character, by a word, to the edge of the line,
  and to the line above or below at the same horizontal place. The line below the last line of a column is the
  first line of the next column.
- The left and the right arrow key move by one place on the screen (`Map::visual_step`): the next place of the
  line on that side, also in text of the other direction. At the end of a line the move goes to the start of
  the next line in the order of the text, or to the end of the line before; the direction of the block says
  which. The moves by a word and to the edge of a line use the direction of the element: `right` is forward in
  an element from left to right.
- A boundary point at a change of the direction of the text has two places on the line. Its place is in the
  fragment that has the direction of the block (`Map::text_place`). Thus each place of a line between two
  characters has a boundary point. Not done: the end of a line whose last fragment has the other direction
  has its place at the end of that fragment, not at the edge of the line.
- `Selection.modify(alter, direction, granularity)` moves the focus with the same functions (`Map::moved`;
  `$.selModify` in `js/editing.rs`). `alter` is `move` or `extend`. `direction` is `forward`, `backward`
  (the order of the text), `left`, or `right` (the screen). `granularity` is `character`, `word`, `line`,
  `lineboundary`, `paragraph`, `paragraphboundary`, or `documentboundary`. The keywords are not
  case-sensitive, and another word changes nothing (`sentence` and `sentenceboundary` are not implemented).
  A paragraph is the lines of one block. `paragraph` goes to the next paragraph at the same horizontal place;
  without a next paragraph it goes to the edge of the paragraph. A move by a character from a range goes to
  the end of the range on that side. In an editing host the focus stays in the host. A document of another
  frame has no layout in the call, so the call changes nothing there. The call counts as steps of the task
  for each line of the document.

The input of the user:

| Input | Result |
|---|---|
| A press of the primary button | A collapsed selection at the point. The `selectstart` event comes first; if a listener cancels it, the selection does not change. |
| A press with the Shift key (`Page::set_modifiers`) | The focus of the selection moves to the point. |
| A move while the button is down | The focus moves to the point. The anchor stays. |
| Two presses, three presses | The word at the point, the block at the point. A drag after that selects by words or by blocks. |
| Shift with an arrow key, Home, or End | The focus moves. Ctrl or Alt moves by a word. |
| Ctrl+A or Meta+A, `Page::select_all` | All of the document, or all of the editing host or text control with the focus. |

A press on the selection and a press on a link, an image, or a draggable element start no new selection: a move can
start a drag ("Drag and drop", below).

A press in a text control, on a label, or on an element with `user-select: none` starts no selection. A press in a
text control collapses the selection of the document. A drag does not leave the document of the press: the frames
of a page have their own selections.

`user-select`: `none` starts no selection in the element, paints no highlight on it, and leaves its text out of
the text that the host reads. `all` makes the element one piece: a press selects all of it. `contain` keeps a
selection that starts in the element in the element; an editing host has this value. `text` and `auto` select as
usual. `auto` takes the used value of the parent. The property is not inherited. The names `-webkit-user-select`,
`-moz-user-select`, and `-ms-user-select` are aliases.

Paint: the page gives the builder of the display list the selected part of each text fragment
(`paint::build::SelectionPaint`). The highlight is a `Rect` item behind the text. If a `::selection` rule gives a
color for the text, the builder adds a clip of the selected part and the same text item again in that color. The
background color of `::selection` replaces the color of the highlight. A selected replaced box has a `Rect` item
with a transparent color above it. No new kind of display item exists. A change of the selection asks for paint
only.

Events: `selectstart` at the node of the start (it bubbles, and a script can cancel it). `selectionchange` at the
document, one time in the `pump` after one or more changes, also for a change by a script. If a script changes the
selection late in a `pump`, `Pump::next_timer` asks for the next call at once: that call has the event and the paint.

The handles of a selection: the host draws them (`input/handles.rs`; tests: `tests/selection_handles.rs`).
`Page::selection_ends` gives the caret rectangle of each end on the screen, and `Page::move_selection_end` moves one
end to the text at a point. The two work for the selection that `selected_text` gives, so also for a text control and for
a frame. The moved end stays in its editing host and in its element with `user-select: contain`.

The clipboard: `Page::copy`, `cut`, and `paste` (and Ctrl+C, Ctrl+X, Ctrl+V) act in the document that gets the keys.
Each dispatches a `ClipboardEvent` (`copy`, `cut`, `paste`) at the element with the focus or at the body, with a
`DataTransfer` (`js/transfer.js`). The data has `text/plain` and `text/html`. If no listener cancels a `copy` event,
the text and the HTML of the selection go to the clipboard; if a listener cancels it, the data that the listener
put into the `DataTransfer` goes to the clipboard. The `DataTransfer` of a `paste` event is read-only. After the
dispatch the object gives no data. A script cannot start one of these events with data of the clipboard: the
events come only from the functions of `Page` that the host calls for the user.
One object holds at most 16 Mi characters of text and 1024 items (a file of the clipboard is not implemented: `paste` gives text and HTML).
The HTML of a selection is the serialization of its nodes with the inline elements around its start; it has no
`script` element.

### The highlights of scripts

The CSS Custom Highlight API is done: `Highlight`, `HighlightRegistry`, `CSS.highlights`, and `::highlight(name)`
(`crates/gloria/src/highlight.rs`, `js/highlight.js`, `js/highlight.rs`; tests: `crates/gloria/tests/highlights.rs`,
`highlights.html` of `crates/gloria-ref/tests/chrome`).

- The objects of the script have the ranges and the priorities. A change sets a mark in Rust. Before the next paint,
  `Page::pump` calls `hooks.syncHighlights`, and the bindings give all highlights to `DocumentData::highlights`. A change of
  a range by a script changes `DomState::range_edits`, and the page paints again. The number of a highlight is its place in
  the list, so a highlight with a name that matches no rule stays in the list, with an empty name.
- A highlight changes no layout, and the cascade gives it no style slot. `highlight::show` finds the fragments of the
  text of each range with `Map::covered`. `RuleSet::highlight` computes the style of a highlight only for the elements of that
  text. Each document keeps its result for one layout and one set of styles (`Core::highlights`, a field of the frame), and
  its bytes count for the layout limit.
- A highlight inherits each of its properties from the same highlight of the parent element. These properties apply:
  `color`, `-webkit-text-fill-color`, `background-color`, `text-decoration` and its longhands, `text-underline-offset`, and
  `text-shadow`. Without a color, the text keeps the color below the highlight.
- The order of the layers is the priority, and then the order of the registry. The builder paints the backgrounds of
  all layers, the shadows, the text, and the decoration lines of the layers. It draws each part of the text one time, in
  a clip, with the color of the top layer that has a color. The decoration lines and the emphasis marks of the text take
  this color too. The selection is above the highlights.
- A range does not show if it is collapsed, if a node of it is outside of the document, or if an offset of a
  `StaticRange` is larger than its node.
- Limits for input that is not trusted: the work of one paint has a limit (`highlight::MAX_WORK`), and the ranges after the
  limit do not show. The paint does not search the index of a child: a live range names the child before its end
  (`ranges::Mark`). A name with more than 1024 units matches no rule. `highlightsFromPoint()` counts its work as steps.
- `highlightsFromPoint()` gives the highlights at a point, the top one first. It reads the text of a shadow tree only
  if the option `shadowRoots` has its root.
- Not done: `text-emphasis-color` and `stroke` of a highlight, and the text of a text control. `Highlight.type` has no effect.

### Drag and drop

`crates/gloria/src/input/drag.rs`, `js/drag.rs`, and `js/transfer.js` (HTML Standard, section 6.11); tests:
`crates/gloria/tests/drag.rs`. One operation runs at a time. Its state and its data are in Rust (`drag::Operation`): the
data is text and bytes, and each event gets a new `DataTransfer` object in the realm of its document.

**The start.** A press of the primary button can start a drag, and a move by a distance starts it:

| The press is on | Distance | `dragstart` goes to | Data |
|---|---|---|---|
| The selection of the document | 3px | The text node | `text/html`, `text/plain` |
| The selection of the text control with the focus, not of a password field | 3px | The control | `text/plain` |
| An element with `draggable=true` | 3px | The element | None: a listener of `dragstart` gives it |
| An `img` with a source | 5px | The image | `text/uri-list`, `text/html` |
| An `a` with a URL | 40px | The link | `text/uri-list`, `text/plain`, `text/html` |

The first row that matches wins, then the nearest element. In an editing host only the selection and an element with
`draggable=true` are draggable. A listener that cancels `mousedown`, `pointerdown`, or `dragstart` stops the drag. After
`dragstart` the page dispatches `pointercancel`; the operation gets the events of the mouse until its end, so no
`mousemove`, `mouseup`, or `click` comes. A release on the selection without a drag collapses the selection.

**The steps.** For each move, and each 350 ms without a move: `drag` at the source; if the pointer is over another
element, `dragenter` at the new element and `dragleave` at the old one; then `dragover`. A canceled `dragover` takes the
drop with `dropEffect`, if `effectAllowed` permits it. Without a listener:

| Element | Takes | `inputType` |
|---|---|---|
| A text control that the user can change | `text/plain`, or the first URL | `insertFromDrop` |
| An editing host | `text/html` (cleaned as for a paste), or the text | `insertFromDrop` |
| A file control | One file, or more with `multiple` | `input` and `change` events |

A selection of a text control or of an editing host moves: the source gets the input events `deleteByDrag` first. The
Ctrl key or the Alt key (`Page::set_modifiers`) copies. A drop of a selection on itself does nothing.

**The end.** The release of the button gives `drop` (or `dragleave` if the place takes no drop) and then `dragend` with
the operation that the drop did. The Escape key and `InputEvent::PointerCancel` end the operation without a drop. If the
document of the source goes away, the operation ends without events at the source. If the document of the page goes
away, the heap goes away too: the operation forgets its nodes (`Operation::forget_nodes`). A listener can remove each
node of the operation, so a step keeps the nodes that it uses after an event in `Operation::held`. The related target of
`dragenter` and `dragleave` is an element of the same document, not only of the same frame.

**The data.** `DataTransfer` has `items`, `files`, `types`, `getData`, `setData`, and `clearData`. A listener of
`dragstart` writes the data, a listener of `drop` reads it, and the other events are in the protected mode: a script sees
the kinds and the types. After the dispatch the object has no data. The data of a drag counts in the Blob budget of
the document of the source; without room, no drag starts.

**Other origins.** A drag that started in the page goes only to documents with the origin of its document, as in Chrome: a
page cannot get data out of a frame of another origin, or put data into it, with a drag of the user. Such a document gets
no event. A sandboxed frame has its own origin. A drop from outside of the page goes to the document at its place.

**From outside.** `Page::drag_over`, `drag_leave`, and `drop_content` ([embedding.md](embedding.md), section 4.7). Without
a listener and without a control that takes the data, nothing occurs: the page does not navigate to a dropped file or URL.

Not implemented: a drag out of the page, an image of the drag (`setDragImage` checks its arguments and does nothing), the
caret at the place of the drop, the scroll at the edge of a scroll container, a drag of a link with a finger, the file of a dragged
image, and `webkitGetAsEntry`.

### The clipboard for scripts

`navigator.clipboard` has `readText`, `writeText`, `read`, and `write`, and `ClipboardItem` has the types `text/plain`
and `text/html` (`js/editing.js`, `js/editing.rs`; tests: `crates/gloria/tests/clipboard_api.rs`). Only a secure context
has these names. Each function gives a promise. Rust makes each decision (`clipboard_allowed`), and it reads the facts
from `Core`, not from the bindings. A call without permission gives a `NotAllowedError`:

- **The secure context.** The URL of the document and of each document around it is potentially trustworthy
  (`frames::secure_context`). `isSecureContext` has the same value. A `srcdoc` document has the URL of its parent, also
  with a sandboxed origin, and a worker has the value of its owner. One function decides about a URL (`policy::potentially_trustworthy`; Secure
  Contexts, section 3.1): the schemes `https` and `wss`, and the hosts `localhost`, `*.localhost`, `127.0.0.0/8`, and
  `[::1]` with `http` or `ws`.
- **The origin.** The document has the origin of the page. A frame of another origin and a sandboxed frame without
  `allow-same-origin` get no access, also after a click of the user in the frame. The `allow` attribute that gives a
  frame this permission in other browsers is not implemented.
- **The action of the user.** The user acted in the document less than five seconds ago, as for a picker.
- **The host.** A read needs the permission of the host: `Clipboard::allow_script_read` refuses it by default. There is
  no permission prompt of the page. A page without a clipboard of the host permits the read of its own data.

`write` takes one item. The values of an item can be promises, for example the body of a request. The permission is
the permission at the call, so Rust counts the calls that it permitted: at most 8 calls wait in one document, and each
gives one write. A write has at most 16 MiB, and it replaces the text and the HTML. `read` gives the HTML as the
`paste` event gives it: the page does not remove the elements that run code. The `clipboardchange` event, images, and
the custom formats are not implemented.

### Editing hosts

The user edits the content of an element with `contenteditable`, and of a document in design mode
(`crates/gloria/src/editing/commands.rs`, `input/rich.rs`, `js/editing.rs`, `js/editing.js`; tests:
`crates/gloria/tests/contenteditable.rs`, `crates/gloria-ref/pages/editable.html`).

The states of the attribute are `true` (also the empty string), `false`, `plaintext-only`, and inherit (no
attribute, or another value). `isContentEditable` and `contentEditable` reflect them. `document.designMode = 'on'`
makes each node of the document editable that has no `false` state around it. An editing host is an editable
element whose parent is not editable. An editing host is a focusable area, and the Tab key visits it. The page
paints a caret at a collapsed selection in the editing host with the focus, and the caret blinks as in a text
control. `Page::text_input_state` reports the editing host: `node` is the host, `value` is its text as the user
sees it, and `kind` is `Multiline` unless `inputmode` says more. In design mode the document needs no focus.

An edit is one task with three steps (`js::editing::edit`):

1. The `beforeinput` event at the editing host. A listener can cancel it; then nothing changes.
2. The change of the tree. The code reads the selection again after the event. It changes the tree with the
   functions of `js::node`, so each change is a `dom::Change` and a mutation record. No script runs in this step:
   a MutationObserver gets its records after the task, and a custom element reaction waits in its queue.
3. The `input` event at the editing host.

The events are `InputEvent` objects. `getTargetRanges()` of a `beforeinput` event has one `StaticRange`: the range
that the edit changes (for a deletion at a collapsed selection: the content that goes away). The `input` event
and the history events have no ranges. The events of a paste (`insertFromPaste`), of a drop (`insertFromDrop`), and of a replacement
(`insertReplacementText`) have `data` null and a `dataTransfer` object with the plain text (`text/plain`) and the
HTML (`text/html`) of the content (Input Events, section 5.1.3). The object is in the read-only mode. The HTML
is the HTML of the clipboard before the page removes the elements that run code: it is data for the listener.
The other events have `dataTransfer` null. The events of a text control have the text in `data`, and
`dataTransfer` is null.

The input of the user and its `inputType`:

| Input | `inputType` | Change |
|---|---|---|
| Text (`InputEvent::Text`) | `insertText` | The text replaces the selection. |
| A composition (`InputEvent::Composition`) | `insertCompositionText` | The text of the composition is in the document, and it replaces the text of the composition before it. A listener cannot cancel it. |
| Text in a composition session (`InputEvent::Text`) | `insertCompositionText` | The text that the user accepted replaces the text of the composition. A listener cannot cancel it. |
| The end of a composition without text (`InputEvent::CompositionEnd`, a key) | `deleteCompositionText` | The text of the composition goes away. |
| Backspace, Delete | `deleteContentBackward`, `deleteContentForward` | The selection, or one place before or after the caret. At the edge of a block the two blocks join. |
| The same with Ctrl or Alt | `deleteWordBackward`, `deleteWordForward` | One word. |
| The same with Meta | `deleteSoftLineBackward`, `deleteSoftLineForward` | To the edge of the line. |
| Enter | `insertParagraph` | The block of the caret splits into two blocks of the same element. Inline content directly in the host: the rest of the line goes into a new `div`. |
| Shift+Enter, and Enter in a `plaintext-only` host | `insertLineBreak` | A `br` element (a line feed where `white-space` keeps line feeds). |
| Ctrl+B, Ctrl+I, Ctrl+U (or Meta) | `formatBold`, `formatItalic`, `formatUnderline` | See "The formats" below. |
| Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z, `Page::undo`, `Page::redo` | `historyUndo`, `historyRedo` | See "The history" below. |
| `Page::cut`, Ctrl+X | `deleteByCut` | The selection goes to the clipboard and away. |
| `Page::paste`, Ctrl+V | `insertFromPaste` | See "The paste" below. |
| `Page::replace_text` | `insertReplacementText` | The text replaces the selection: the word of a spelling correction or of a suggestion of the keyboard of the host. |

The arrow keys, Home, and End move the caret through the elements of the host, by the same
functions as the selection of a document. The caret does not leave the host.

Rules of the changes:

- A space that would not show (at the start or the end of a line, or after a space) becomes a no-break space.
  The next text changes a no-break space before the caret back to a space. Where `white-space` is `pre` or
  `pre-wrap`, the text goes in as it is.
- An empty block and an empty host keep a `br` element, so that they have a line for the caret. A line break at
  the end of a block has a second `br` element for the same reason. The next text removes that element.
- An element that the user cannot edit in a host (`contenteditable="false"`), a replaced element, and a form
  control are one piece: the caret goes around it, and one key removes it.
- A link in a host is text: it does not get the focus, and a click does not follow it. A link in a part that the user
  cannot edit is a usual link.
- A selection whose two ends are not in one editing host is not edited.
- A `plaintext-only` host takes text and line breaks only: a format does nothing, and HTML goes in as its text.

The formats. A format command with a selection puts each selected text node into a `b`, `i`, or `u` element
(`s`, `sub`, and `sup` for the commands of a script). If
all of the selected text has the format (by an element of the format, or by its computed style), the command
takes the format away: it splits the `b`, `strong`, `i`, `em`, `u`, or `ins` element around the text. A format
that comes only from a style sheet stays. With a collapsed selection, the next text that the user types gets the
format; a move of the caret cancels this.

The history (`commands::EditState`, in `DocumentData`). An entry is the content of the host as HTML, with the
selection as paths of child numbers, before an edit. An undo parses the HTML as `innerHTML` does, so the nodes
of the host are new nodes after an undo. Characters that the user types one after the other are one entry, and so
are deletions; a move of the caret, a press of the pointer, and a change of the format end the entry. If a script
changed the content since the last edit, the history does not apply, and the entries go away. The limits: 100
entries and 4 MiB for each of the two lists of a host, 1 MiB for one entry (a larger host has no history), and
the histories of 8 hosts for one document.

The paste. The data is the HTML of the clipboard if the host gives it (`Clipboard::read_html`) and the editing
host is not `plaintext-only`; otherwise it is the text, with a line break for each line feed. The page parses
the HTML with the fragment parser in the context of the host, so a `script` element does not run (as with
`innerHTML`). Then `commands::sanitize` removes what `innerHTML` would run or load later: the elements `script`,
`style`, `link`, `meta`, `base`, `iframe`, `frame`, `frameset`, `object`, `embed`, `applet`, `noscript`,
`template`, and `title`; the SVG elements `script`, `foreignObject`, `use`, `animate`, and `set`; each attribute
whose name starts with `on`; `srcdoc`; and each URL attribute whose value starts with `javascript:`,
`vbscript:`, or `data:text/html`.

The editing commands. `document.execCommand(name, showUI, value)` does one edit at the selection of that document
and returns true if the selection is in an editing host. It dispatches the `input` event and no `beforeinput`
event, as other browsers do. `insertHTML` does not sanitize: the script already has the DOM. The names do not
depend on the case.

| Command | `inputType` of the `input` event |
|---|---|
| `insertText` | `insertText` |
| `insertHTML` | `insertHTML` |
| `delete`, `forwardDelete` | `deleteContentBackward`, `deleteContentForward` |
| `insertParagraph`, `insertLineBreak` | the same names |
| `bold`, `italic`, `underline` | `formatBold`, `formatItalic`, `formatUnderline` |
| `strikeThrough`, `subscript`, `superscript` | `formatStrikeThrough`, `formatSubscript`, `formatSuperscript` |
| `foreColor`, `backColor`, `hiliteColor`, `fontName` | `formatFontColor`, `formatBackColor`, `formatBackColor`, `formatFontName`; `data` is the value |
| `fontSize`, `unlink`, `formatBlock`, `insertImage` | the empty string |
| `createLink` | `insertLink`; `data` is the URL |
| `removeFormat` | `formatRemove` |
| `insertOrderedList`, `insertUnorderedList`, `insertHorizontalRule` | the same names |
| `indent`, `outdent` | `formatIndent`, `formatOutdent` |
| `justifyLeft`, `justifyCenter`, `justifyRight`, `justifyFull` | `formatJustifyLeft`, `formatJustifyCenter`, `formatJustifyRight`, `formatJustifyFull` |
| `undo`, `redo` | `historyUndo`, `historyRedo` |
| `selectAll` | none: the command selects the editing host of the selection, or the body |
| `styleWithCSS`, `useCSS`, `defaultParagraphSeparator` | none: the command sets a state of the document |

The commands for formats and blocks (`editing/format.rs`, `format::Command`). Each one is one edit: one `input`
event and one step of the history. A `plaintext-only` host takes none of them (`execCommand` gives false).

- `strikeThrough`, `subscript`, and `superscript` are formats as `bold` is: the elements are `s`, `sub`, and
  `sup` (`strike` and `del` count as `s`). `subscript` takes `superscript` away, and the reverse.
- `foreColor`, `fontName`, and `fontSize` put each selected text node into a `font` element with `color`,
  `face`, or `size`. `backColor` and `hiliteColor` make a `span` element with `background-color`. A color must
  be a color of CSS; a hexadecimal color without the number sign gets one; another value makes the command give
  false. `fontSize` takes a number from 1 to 7 (a larger number is 7), or a number with a sign that is relative
  to 3. With a collapsed selection these commands change nothing.
- `createLink` puts the selected text into `a` elements with the URL in `href`, and it takes the old links of
  that text away. `unlink` takes the `a` elements away; with a collapsed selection in a link, it takes that link
  away. `insertImage` replaces the selection with an `img` element.
- A value of a script (a URL, a color, a font name) goes into an attribute of a new element with the functions
  of the tree, never into HTML text. Thus markup in a value makes no element, and a `javascript:` URL in a
  link is content, as it is in the content of `innerHTML`: the command runs nothing.
- `removeFormat` takes the format elements of the editing specification away from the selected text (`b`, `i`,
  `font`, `span`, `code`, and the others of `format::FORMAT_ELEMENTS`). A link and a block stay.
- `styleWithCSS` with a value that is not `false` makes the format commands write `span` elements with a
  declaration (`font-weight: bold`, `color`, `font-family`, `font-size` with a keyword), and `indent` a `div`
  element with `margin-left: 40px`. A command takes away a `span` element that has the declaration of its
  format. `useCSS` is the old name with the opposite value.
- The block commands work on the blocks of the selection (`format::blocks`): the nearest block around each line.
  Inline content that is directly in the host goes into a new block first, one block for each line. The element
  of a new block is `div`, or `p` after `defaultParagraphSeparator` with the value `p`; `insertParagraph` uses
  the same name.
- `formatBlock` takes `address`, `blockquote`, `dd`, `div`, `h1` to `h6`, `p`, and `pre`, with or without angle
  brackets. A block with one of these names (or `dt`) becomes the new element, without its attributes. Another
  block (a list item, for example) keeps its element, and its content goes into the new element.
- `insertUnorderedList` and `insertOrderedList` make each block an `li` element; blocks that are next to each
  other share one list. If each block is an item of a list of that kind, the command takes the list away: the
  items become blocks, and the list splits. An item of a list of the other kind moves into a list of the new kind.
- `indent` puts the blocks into a `blockquote` element, and an item of a list into a list in its list.
  `outdent` moves a block out of the nearest `blockquote` element (or `div` element of `styleWithCSS`), and an
  item out of its list: an item of a list in a list becomes an item of the outer list, and an item of an
  outer list becomes a block.
- The `justify` commands set `text-align` in the `style` attribute of each block and remove its `align` attribute.
- `insertHorizontalRule` replaces the selection with an `hr` element. A block that the caret is in splits.
- After a block command, a boundary point of the selection that was in a replaced element is in the new element.

`queryCommandSupported` is true for these names and false for each other name. `copy`, `cut`, and `paste` are
not commands here: `execCommand` gives false for them, because only the user starts a clipboard action
(`Page::copy`, `cut`, `paste`). `queryCommandEnabled` is true if the command can work now. `queryCommandState`
is true if the selected text has the format of a format command (by an element, or by its computed style), if
the first block of the selection is an item of a list of the kind of a list command, if its computed
`text-align` is the alignment of a `justify` command, and for `styleWithCSS` if the state is on.
`queryCommandValue` gives the state as the text `true` or `false` for the commands with a state. For
`foreColor`, `backColor`, `hiliteColor`, `fontName`, and `fontSize` it gives the computed value at the first text of
the selection: a color as `rgb()` (for the background: the first color behind the text that is not
transparent), the first font family, and the number from 1 to 7 of the font size. For `formatBlock` it gives the
name of the block, and for `defaultParagraphSeparator` `div` or `p`. It gives the empty string for the others.
`queryCommandIndeterm` is false. A page with a frame of the same origin in design mode can call the commands
of the document of the frame; a deletion at a collapsed selection then removes one character of a text node,
because the script has no layout of the other document.

### The events of a composition

A composition session is the time from the first `InputEvent::Composition` with text to its end
(`input::Ime`; `Page::compose`, `Page::finish_composition` in `input/editing.rs`). A text control and an editing
host have the same events in the same order (UI Events, section 3.8.5). The target is the element with the focus.

| Input of the host | Events |
|---|---|
| The first `Composition` | `keydown`, `compositionstart`, `beforeinput`, `compositionupdate`, the change, `input`, `keyup` |
| The next `Composition` | `keydown`, `beforeinput`, `compositionupdate`, the change, `input`, `keyup` |
| `Text` in a session | `keydown`, `beforeinput`, `compositionupdate`, the change, `input`, `compositionend`, `keyup` |
| `CompositionEnd`, or `Composition` with an empty text | the same, with `deleteCompositionText` |

- The events are `CompositionEvent` objects. `data` of `compositionstart` is the selected text; `data` of the
  others is the text of the composition, and `compositionend` has the text that stays (the empty string after an
  end without text).
- `compositionupdate` comes only if the text is not the text of the event before it.
- The input events have `insertCompositionText` or `deleteCompositionText`, and `isComposing` is true. A
  listener cannot cancel them.
- The key events have the key `Process` and the key code 229. `isComposing` is true for the events between
  `compositionstart` and `compositionend`. The page makes them only if the host sent no `KeyDown` for the input.
- A listener that cancels `compositionstart` stops the session: the text of the input method does not show, and
  no other event comes until the next `Composition`.
- A `KeyDown` of the host, and a move of the focus, end the session without text. Thus a host sends the text
  that the user accepted before it sends the key.
- The text of a composition has a line under it. In a text control the text is not in the value; in an editing
  host it is in the document, and `paint_selection` gives the builder of the display list the range
  (`TextMark::underline`). The line is the same in the two places.

The tests are `crates/gloria/tests/composition_events.rs`.

Not implemented: the commands `insertBrOnReturn`, `enableObjectResizing`, `enableInlineTableEditing`,
`enableAbsolutePositionEditor`, `contentReadOnly`, `decreaseFontSize`, `increaseFontSize`, and `heading`
(other browsers removed them or never had them); a value format for the text that the user types next at a
collapsed selection; and spelling. A text control in an editing host edits as a text control.

## 8. The host interfaces

There are five host interfaces. Locale data is an interface of the engine (`gloria_js::LocaleData`); the page passes it on.

### Text

```rust
pub struct FontId(pub u32);

pub struct FontQuery<'a> {
    pub families: &'a [String],   // in order; generic names are "serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui"
    pub weight: u16,              // 100 to 900
    pub italic: bool,
    pub web_fonts: &'a [WebFontId],   // the fonts of the page for these families; the first one that has a character draws it
}

pub struct WebFontId(pub u32);
pub struct FontFormats(pub u8);   // a set of NONE, SFNT, WOFF, WOFF2
pub struct WebFontFace<'a> { pub family: &'a str, pub weight: (u16, u16), pub italic: bool, pub unicode_ranges: &'a [(u32, u32)] }
pub enum FontError { NotSupported, Invalid }

pub struct FontMetrics { pub ascent: f32, pub descent: f32, pub line_gap: f32, pub x_height: f32 }

pub struct Glyph { pub id: u32, pub x: f32, pub y: f32, pub advance: f32, pub cluster: u32, pub face: u32 }

pub trait TextHost {
    /// Selects a font. The same query must return the same id. The host does the fallback for characters that the first family does not have.
    fn font(&mut self, query: &FontQuery) -> FontId;
    /// The metrics of the first font of the selection at this size, in CSS pixels.
    fn metrics(&mut self, font: FontId, size: f32) -> FontMetrics;
    fn cap_height(&mut self, font: FontId, size: f32) -> f32 { self.metrics(font, size).ascent }
    /// The width of one character of a text field: the advance of the letter x in the first font.
    fn average_width(&mut self, font: FontId, size: f32) -> f32 { self.measure(font, size, "x") }
    /// The advance width of the text on one line, in CSS pixels. The text has no line breaks.
    fn measure(&mut self, font: FontId, size: f32, text: &str) -> f32;
    /// The positions of the glyphs. The default returns an empty list: then the host shapes the string again at paint time.
    fn shape(&mut self, font: FontId, size: f32, text: &str) -> Vec<Glyph> { Vec::new() }
    /// The formats of font files that `add_font` reads. The default is the empty set: the page loads no web font.
    fn font_formats(&self) -> FontFormats { FontFormats::NONE }
    /// Adds a font file of a page. The default is `Err(FontError::NotSupported)`.
    fn add_font(&mut self, face: &WebFontFace, bytes: &[u8]) -> Result<WebFontId, FontError>;
    /// Removes a font: its document or its rule went away. The default does nothing.
    fn remove_font(&mut self, font: WebFontId) {}
    /// The outline of a text on one line, for the text of a canvas. The default is `None`.
    fn outline(&mut self, font: FontId, size: f32, text: &str, letter_spacing: f32, word_spacing: f32) -> Option<Vec<OutlineCommand>> { None }
}

pub enum OutlineCommand { MoveTo(f32, f32), LineTo(f32, f32), QuadTo(f32, f32, f32, f32), CurveTo(f32, f32, f32, f32, f32, f32), Close }
```

`outline` is the one function that the canvas added. The coordinates are CSS pixels, the origin is the left end
of the baseline, and y grows down. The page fills the outline with the rule `nonzero`. A wrapper around a
`TextHost` must forward `outline`: the default of the trait hides a missing forward.

The three functions for web fonts have defaults, so a host without them compiles and shows the fonts that it has.
Section 6, "Web fonts", has the rules.

### Paint

**Decision: the host walks the display list. There is no painter trait in `gloria`.** Reasons:

- The display list is data. The host can draw it on another thread, keep it for a scroll, compare two lists, or change it to the commands of a GPU.
- Gloria does not call the host during paint. Thus the host cannot observe a half-made state, and a host error cannot stop a layout.
- A painter trait would fix one drawing model (immediate mode). A list fits both immediate drawing and retained scenes.
- The cost is one `match` in the host. `gloria-ref` shows it: `gloria_ref::render(&DisplayList, &ImageSource, &mut FontSystem, viewport) -> Pixmap`.

### Network

```rust
pub struct RequestId(pub u32);
pub struct Request { pub url: String, pub method: String, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub kind: ResourceKind }
pub enum ResourceKind { Document, StyleSheet, Image, Script, Font, Other }
pub enum NetworkEvent {
    Response { status: u16, headers: Vec<(String, String)>, url: String },   // the URL after redirects
    Data(Vec<u8>),
    Done,
    Error(String),
}

pub trait Network {
    /// Starts a request. The function returns immediately.
    fn start(&mut self, id: RequestId, request: Request);
    fn cancel(&mut self, id: RequestId);
    /// Returns the next event that is ready, or `None`. The function does not block.
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)>;
    /// A network stream for a `WebSocket` (section 9, "WebSocket and EventSource"). The default refuses it.
    fn open_stream(&mut self, id: RequestId, target: &StreamTarget) -> bool;
    fn write_stream(&mut self, id: RequestId, bytes: &[u8]) -> usize;
}
```

There is no async runtime. The page calls `poll` in `pump`. The host tells the program when to call `pump` again
(for example, its socket loop calls `pump` after it queues an event). A host that reads local files answers in the first `poll`.

URLs: `gloria` resolves a relative URL against the base URL with a small resolver for hierarchical URLs. It also decodes `data:` URLs itself.
The URL of an image in a style sheet is relative to the URL of the sheet, for each property, also in a list of layers
and in a keyframe (`Stylesheet::resolve_urls`). A URL that comes from a custom property is relative to the sheet of the
declaration that uses `var()`, because a custom property is only text (tests: `crates/gloria/tests/css_urls.rs`).

### Clock

```rust
pub trait Clock {
    /// Monotonic time in milliseconds.
    fn now(&self) -> f64;
}
```

The page owns the timer queue. `Page::pump` runs the timers that are due and returns the time of the next timer. The host sleeps until
that time or until an input or network event comes. The timers of scripts, the animation frames, the caret, a refresh, and the
transitions and animations of CSS make timers. While a transition or an animation runs, the time is 16 ms after the time of the
current `pump` (section 5, "Transitions and animations").
The engine has its own `gloria_js::Clock` (wall time and time zone) for `Date`; the host sets it in the engine setup (section 9).
The page puts that clock on the grid of 0.1 ms of the page after the setup (section 9, "The precision of time").

### Media

`MediaHost` is optional: a host gives it with `Page::set_media_host`. It has the decoders, the clock of a player, and the output
of the sound. The trait is in `host.rs`, and [embedding.md](embedding.md), section 3.9, is the guide. Section 6, "Media elements", has the
reasons for the form of the interface. The page calls each function in `Page::pump` or in a call of a script, and
no function blocks. A player of a page is one `PlayerId`, and the page calls `close` for each player that `open` accepted.

### What the interaction adds to the host interfaces

- `Clock::unix_time` gives the wall time in seconds. Cookies use it. It has a default implementation.
- `Clipboard` is an interface that a host can give with `Page::set_clipboard`: `read_text` and `write_text`, the same
  for HTML, and `allow_script_read` for `navigator.clipboard`.
  Without it, the page keeps the text of a copy in the page, so copy and paste work in one page.
  `read_html` and `write_html` have default implementations (no HTML): a host that keeps formats implements them.
  The page calls `write_text` and then `write_html` for one copy.
- The page makes timers now: the caret of a text control changes each 530 ms, and a `Refresh` waits for its time.
  `Pump::next_timer` gives the next of these times.
- The page follows redirects itself. A host that follows redirects gives the last URL in `NetworkEvent::Response`; the page
  uses that URL as the URL of the document. For a request of a script (`fetch`, `XMLHttpRequest`, the script of a
  worker, `importScripts`), a last URL of another origin gets the checks of a redirect to that origin: the mode
  `same-origin` fails, the mode `no-cors` gives an opaque response, and the mode `cors` needs the CORS headers. The page puts `Cookie`, `Referer`, `Origin`, `User-Agent`, `Accept`, and
  `Accept-Language` into a request. The host must not add cookies of its own.
- `host::ScriptedNetwork`, `host::ScriptedResponse`, and `host::ManualClock` are a network and a clock in memory for tests.
  They are in `gloria` and not in `gloria-ref`, because the tests of `gloria` use them and `gloria` does not depend on `gloria-ref`.
  `gloria-ref` exports them again.

## 9. The embedding API

```rust
pub struct Viewport { pub width: f32, pub height: f32, pub device_pixel_ratio: f32 }   // CSS pixels

pub struct Hosts { pub text: Box<dyn TextHost>, pub network: Box<dyn Network>, pub clock: Box<dyn Clock>, pub entropy: Box<dyn Entropy> }

impl Page {
    pub fn new(hosts: Hosts, viewport: Viewport) -> Page;
    pub fn navigate(&mut self, url: &str);                       // starts a document request
    pub fn load_html(&mut self, html: &str, base_url: &str);     // parses now; sub-resources load in `pump`
    pub fn pump(&mut self) -> Pump;                              // network events, timers, style, layout, display list
    pub fn is_loading(&self) -> bool;
    pub fn handle_event(&mut self, event: InputEvent);
    pub fn display_list(&self) -> &DisplayList;
    pub fn take_dirty(&mut self) -> Option<Rect>;                // the region that changed since the last call
    pub fn image(&self, id: ImageId) -> Option<&Image>;
    pub fn set_viewport(&mut self, viewport: Viewport);
    pub fn viewport(&self) -> Viewport;
    pub fn scroll_offset(&self) -> Point;
    pub fn scroll_to(&mut self, x: f32, y: f32);
    pub fn scroll_by(&mut self, dx: f32, dy: f32);
    pub fn set_scrollbars(&mut self, on: bool);                  // the scroll bars in the display list; on at the start
    pub fn set_reduced_motion(&mut self, reduce: bool);          // the answer of `(prefers-reduced-motion: reduce)`
    pub fn set_color_scheme(&mut self, scheme: ColorScheme);     // the answer of `prefers-color-scheme`; `Light` at the start
    pub fn set_contrast(&mut self, contrast: Contrast);          // the answer of `prefers-contrast`
    pub fn set_touch_points(&mut self, points: u32);             // the fingers that the touch screen sees; 0 at the start
    pub fn touch_scrolls(&self) -> bool;                         // a finger scrolls now
    pub fn content_size(&self) -> Size;
    pub fn title(&self) -> &str;
    pub fn url(&self) -> &str;
    pub fn dom(&self) -> &Dom;
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeId>;
    pub fn cursor_at(&self, x: f32, y: f32) -> Cursor;           // `style::Cursor`; never `Auto`
    pub fn dump_layout(&self) -> String;
}

pub struct Pump { pub needs_paint: bool, pub next_timer: Option<f64>, pub loading: bool }

pub enum InputEvent {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: PointerButton },
    PointerUp { x: f32, y: f32, button: PointerButton },
    PointerLeave,
    PointerCancel,                                               // a press that does not end in a click
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
    Touch { id: u32, x: f32, y: f32, phase: TouchPhase },        // one finger: Start, Move, End, Cancel
    KeyDown { key: Key, modifiers: Modifiers },
    KeyUp { key: Key, modifiers: Modifiers },
    Text(String),                                                // committed text from the keyboard or the input method
}
```

- A finger is `InputEvent::Touch` (section 7, "Touch"). A host that sends a finger as `PointerDown` and `PointerUp`
  still works.
- `set_viewport` keeps the text control with the focus in view: a host makes the viewport smaller for its on-screen keyboard.
- [embedding.md](embedding.md) is the guide for the author of a host: the contract of each host interface, the loop, and an example program.
- `handle_event` dispatches the DOM events of the input, and then it does the default action of the event if no listener
  canceled it (see "Scripts" and "Interaction and navigation").
- The dirty region is the full viewport after each change in this round.
- The order in `pump`: the network events, the timers of scripts, the scroll events, the transitions and animations of CSS (they get the
  time of the Clock, and their events are dispatched), the animation frame callbacks, then style, layout, and the
  display list.

### Interaction and navigation

```rust
impl Page {
    // The on-screen keyboard.
    pub fn text_input_state(&self) -> Option<TextInputState>;    // `Some` while a text control or an editing host has the focus
    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>);
    // The focus.
    pub fn focused(&self) -> Option<NodeId>;
    pub fn focus_element(&mut self, node: Option<NodeId>, ring: bool);
    pub fn focus_next(&mut self, backward: bool) -> bool;
    // The default actions. The DOM event dispatch calls them after the listeners of an event.
    pub fn activate(&mut self, target: NodeId);                  // the activation behavior of the nearest ancestor that has one
    pub fn default_key_action(&mut self, key: &Key, modifiers: Modifiers) -> bool;
    pub fn submit_form(&mut self, form: NodeId, submitter: Option<NodeId>);
    pub fn reset_form(&mut self, form: NodeId);
    pub fn follow_link(&mut self, link: NodeId);
    pub fn insert_text(&mut self, text: &str);
    pub fn select_all(&mut self) -> bool; pub fn copy(&mut self) -> bool;   // false: nothing was selected or copied
    pub fn cut(&mut self) -> bool; pub fn paste(&mut self) -> bool;         // false: no text control or editing host took it
    // The selection of the document that gets the keys (section 7, "The selection of a document").
    pub fn selected_text(&mut self) -> String; pub fn selected_html(&mut self) -> String;
    pub fn clear_selection(&mut self);
    pub fn set_modifiers(&mut self, modifiers: Modifiers);       // the modifier keys for the pointer events that come next
    pub fn document_selection(&self) -> Option<(Pos, Pos)>;      // the anchor and the focus in the document of the page
    pub fn set_document_selection(&mut self, selection: Option<(Pos, Pos)>);
    pub fn undo(&mut self) -> bool; pub fn redo(&mut self) -> bool;         // false: the history has no edit
    pub fn set_text_selection(&mut self, node: NodeId, anchor: usize, focus: usize);
    pub fn validation_message(&self) -> Option<(NodeId, &str)>;
    pub fn set_picked_files(&mut self, node: NodeId, files: Vec<PickedFile>) -> bool;   // the files of a picker of the host
    pub fn cancel_picker(&mut self, node: NodeId) -> bool;                              // the user selected no file
    pub fn set_picked_value(&mut self, node: NodeId, value: &str) -> bool;   // the value of a picker of the host
    // A drag from outside of the page (section 7, "Drag and drop").
    pub fn drag_over(&mut self, x: f32, y: f32, content: &DragContent) -> DropEffect;
    pub fn drag_leave(&mut self);
    pub fn drop_content(&mut self, x: f32, y: f32, content: DragContent) -> DropEffect;
    // Navigation.
    pub fn take_events(&mut self) -> Vec<PageEvent>;             // the events since the last call
    pub fn can_go_back(&self) -> bool; pub fn can_go_forward(&self) -> bool;
    pub fn go_back(&mut self); pub fn go_forward(&mut self); pub fn reload(&mut self); pub fn stop(&mut self);
    pub fn history(&self) -> (Vec<&str>, usize);                 // the URLs and the index of the current entry
    pub fn cookies(&self) -> &CookieJar; pub fn cookies_mut(&mut self) -> &mut CookieJar;
    pub fn set_cookies(&mut self, cookies: CookieJar);           // a host that keeps cookies between two runs
    pub fn settings(&self) -> &NavSettings; pub fn settings_mut(&mut self) -> &mut NavSettings;
}

pub struct TextInputState {
    pub node: NodeId,
    pub rect: Rect,                      // the border box of the control in the viewport
    pub caret: Rect,                     // the caret in the viewport; the host keeps it above its keyboard
    pub kind: TextInputKind,             // Text, Password, Email, Number, Tel, Url, Search, Multiline
    pub enter_key_hint: EnterKeyHint,    // Enter, Done, Go, Next, Previous, Search, Send
    pub value: String,
    pub selection: (usize, usize),       // anchor and focus, byte offsets in `value`
}

pub struct NavSettings { pub user_agent: String, pub accept_language: String, pub max_redirects: u32 }

#[non_exhaustive]
pub enum PageEvent {
    NavigationStarted { url: String },
    Redirected { from: String, to: String },
    NavigationCommitted { url: String, status: u16 },            // status 0: an error page of the engine
    NavigationAborted { url: String },                           // 204, 205, `stop`, or content that has no document
    UrlChanged { url: String },
    TitleChanged { title: String },
    LoadFinished { url: String },
    LoadFailed { url: String, error: String },
    UnsupportedContent { url: String, content_type: String },    // `Download` follows, if the page permits it
    Download(Box<Download>),                                     // a file for the host: the name, the type, and the bytes or the request
    DownloadBlocked { url: String, reason: String },             // the sandbox, or too many files
    PrintRequested { origin: String },                           // a script called `window.print()`
    FullscreenRequested { origin: String },                      // the answer is `Page::set_fullscreen`
    FullscreenEnded,                                             // the page left the full screen
    PageInfoChanged,                                             // read `page_info` again: the icons, the theme color, the manifest
    IconLoaded { url: String, ok: bool },                        // the end of `request_icon`
    FindUpdated(FindResult),                                     // the result of the text search changed (section 12, "The text search")
    OpenUrlRequest { url: String },                              // a scheme that the page does not load, for example `mailto:`
    FrameBlocked { url: String, reason: String },                // a frame did not load a document (section 9, "Frames")
    UnsupportedEncoding { url: String, encoding: String },       // the page read the bytes as windows-1252
    ScriptError { message: String, url: String, line: Option<u32>, column: Option<u32>, stack: Option<String> },
    OutOfMemory { url: String },                                 // a task ended at the heap limit, or a document is above the layout limit
    ImageOutOfMemory { url: String },                            // an image does not show, because it is above the image limit
    TextInputChanged,                                            // read `text_input_state` again
    ValidationFailed { node: NodeId, problem: ValidationProblem, message: String },   // the first problem of the control
    PickerRequested { node: NodeId, kind: PickerKind, value: String, rect: Rect },   // Date, Month, Week, Time, DateTimeLocal, Color, Files { multiple, accept }
}
```

- `Pump` has the field `text_input_changed`. It is true when the result of `text_input_state` is not the result of the
  pump before. The event `TextInputChanged` says the same thing.
- `InputEvent` has `Composition { text, cursor }` and `CompositionEnd` for an input method. The composition shows in the
  control with a line under it and is not in the value. `Text` commits text and ends a composition. Section 7,
  "The events of a composition", has the events.
- The modules: `input` (the focus, the edit operations, the layout and paint of the text of a control, the other controls),
  `forms` (the form owner, the entry list, the validation, reset), and `navigate` (requests, redirects, cookies, decoding,
  the session history, the events).
- The page lays out and paints the text of a text control itself (`input::text`): it needs the place of each byte offset
  for the caret, the selection, and the hit test, and the text scrolls in the control. The layout tree keeps one text child
  in the control only for the baseline. The display list builder does not paint the children of such a control; it puts
  the items of the page into the clip of the padding box.
- `field-sizing: content` gives a text control the size of its value, or of its placeholder if the value is empty, and at
  least 1 pixel for the caret. The text child then has the full text (`Control::Content` of `layout/tree.rs`). A drop-down
  list has the width of its selected option, and a list box has all its rows. The attributes `size`, `cols`, and `rows` have
  no effect.
- A form control with `display: block` and `width: auto` has its own width, not the width of its container.
- The drop-down list of a `select` and the message of the validation are items that the page adds at the end of the
  display list, in viewport coordinates. The host draws nothing of its own for them.
- `navigate::decode_bytes` is the only function that makes text from the bytes of a document. It has UTF-8, UTF-16, and
  windows-1252, and it uses `encoding_rs` for the encodings with data tables (GBK, gb18030, Big5, Shift_JIS, EUC-KR, and
  the others). A style sheet or a script that is not valid UTF-8 uses the encoding of the document
  (`navigate::decode_subresource`); the page does not read the `charset` of its response or `@charset`.
  `document.characterSet` gives the encoding. A form in a document with a legacy encoding sends
  `application/x-www-form-urlencoded` entries in that encoding; `multipart/form-data` and `text/plain` stay UTF-8.
  `TextDecoder` and `TextDecoderStream` decode each encoding of the Encoding Standard with the stream decoders of
  `encoding_rs` (`text_decoder_run` in `js/net.rs`; tests: `tests/net_text_decoder.rs`). The decoder is host data
  of the engine: it keeps at most the bytes of one character. The query of a link is always UTF-8.
- Subresource Integrity (`net/integrity.rs`; tests: `tests/net_integrity.rs`). The `integrity` attribute of a
  `script` element and of a `link` element with a style sheet, and the `integrity` option of `fetch`, give
  integrity metadata: digests with SHA-256, SHA-384, or SHA-512. The digests of the strongest algorithm decide,
  and metadata without a known algorithm asks for no check. The check is in Rust. The page reads the metadata of
  an element when it starts the request (`Load.integrity`); a later change of the attribute changes nothing.
  A resource that fails the check did not load: the element gets an `error` event, the console log gets an error,
  and `fetch` rejects with a TypeError. With metadata, the promise of `fetch` waits for the body, so a script gets
  no status and no header of a response that fails. An opaque response has no integrity: a resource of another
  origin needs a CORS check, or a script could learn the bytes of a file that it must not read (it tries digests).
  Thus the `crossorigin` attribute of `script` and of `link` with a style sheet asks for CORS mode
  (`Load.cors`, `cors_mode` in `page.rs`): a request to another origin has the `Origin` header, `anonymous` sends
  no cookie to another origin, `use-credentials` sends them, and the response needs `Access-Control-Allow-Origin`
  (`Page::cors_ok`). The page makes the CORS check for the last response only, not for each redirect on the way.
  The `crossorigin` attribute of an image changes nothing. Import maps have no `integrity`.
- Referrer Policy (`navigate::ReferrerPolicy`, `navigate::referrer_with`; tests: `tests/net_referrer.rs`). The
  eight policies of the standard are done; the default is `strict-origin-when-cross-origin`. The policy of a
  document is the last known token of the `Referrer-Policy` header of its response (`Core.referrer_policy`), or
  the policy of a `<meta name=referrer>` element of the document (`Core::policy`; with more than one such
  element, one of them decides). The `referrerpolicy` attribute of `a`, `area`, `img`, `script`, `link`, and
  `iframe`, `rel=noreferrer` of a link, and the `referrerPolicy` option of `fetch` set the policy of one request.
  The policy is a decision of security: Rust calculates the `Referer` header and `document.referrer` from the
  URL and the policy of the document in `Core`. The bindings give only the policy of the request and a
  referrer that Rust accepts only if it is a URL of the origin of the document (`net_start`). A worker has the
  default policy. Not implemented: the `Referrer-Policy` header of a redirect and of the script of a worker, the
  policy of an `about:` document from the document that made it, and `referrerpolicy` of an image whose URL
  another element loaded first.
- Content Security Policy, mixed content, the blocked ports, `X-Content-Type-Options`, and
  `Cross-Origin-Resource-Policy` ("The security policies", below).
- Fetch Metadata (`navigate::add_fetch_metadata`; tests: `tests/net_fetch_metadata.rs`). Each request to a URL
  that is potentially trustworthy (HTTPS, or HTTP to this device) has `Sec-Fetch-Dest`, `Sec-Fetch-Mode`, and
  `Sec-Fetch-Site`; a navigation of the top frame that the user started has `Sec-Fetch-User: ?1` (a navigation
  without a document that asked, or in the 5 seconds after an input event of the user). Rust writes the headers
  and removes each header of a script with such a name. The site is the largest value of the URLs on the way of
  the request (`navigate::Relation`): `Load.site` and `PendingNav.site` keep it for the redirects that Rust
  follows, and `net.js` gives the URLs of the redirects of a `fetch`. A document with an opaque origin sends
  `cross-site`. The destinations are `document`, `iframe`, `style`, `image`, `script`, `font`, `worker`, and
  `empty`. A navigation that the host starts while the page shows a document counts as a navigation of that
  document: `Page::navigate` does not tell the two apart.
- The body of a response in parts (`net_pull` and `Core::fetch_event` in `js/net.rs`; `fromParts` in
  `js/streams.js`; tests: `tests/net_body_parts.rs`). The host gives the body as `NetworkEvent::Data` events, and
  the page keeps the bytes of a request of a script in Rust (`FetchLoad.data`). The stream of `response.body`
  asks for a part only when a reader wants one: `$.netPull` gives the bytes that the page has, or it records
  that the script waits, and then the next `Data` event goes to the script as one task. The stream is a readable byte stream, so a BYOB reader gets the bytes of a
  part in its own buffer. So the chunks of the
  stream are the parts of the network, and bytes that no reader wants stay in Rust, not in the queue of the
  stream. The host interface cannot stop a response. Thus, after the first read in parts, the bytes that wait
  are in the budget of the messages (`budget::Charge`), and a request whose bytes do not fit fails with a
  network error. A body that no script reads in parts is as before: `text()`, `json()`, and the other functions
  get all bytes at the end, and its bytes are in no budget. A cancel of the stream stops the request.
  An opaque response and a response with integrity metadata give no part. `XMLHttpRequest` (asynchronous)
  reads each part at once: each part gives `readystatechange` with the state 3 and a `progress` event, and
  `responseText` has the text until now. The total of a `progress` event is the `Content-Length` of the
  response, or 0 without one.

### Scripts

The page runs the scripts of its document in the engine of the document. A host does not call the engine.

```rust
impl Page {
    /// Gives each engine its host data. The page makes one engine for each document.
    pub fn set_engine_setup(&mut self, setup: Box<dyn FnMut(&mut gloria_js::Engine)>);
    pub fn set_dialogs(&mut self, dialogs: Box<dyn Dialogs>);     // alert, confirm, prompt
    pub fn set_step_budget(&mut self, steps: u64);                // for one task; 0 is no limit
    pub fn set_heap_limit(&mut self, bytes: usize);               // the heap of the documents; 0 is no limit
    pub fn set_worker_heap_limit(&mut self, bytes: usize);        // the heap of each worker; 0 is no limit
    pub fn heap_memory(&mut self) -> HeapMemory;                  // the bytes now, the peak, the limits, and the part of the foreign documents
    pub fn set_worker_limit(&mut self, workers: usize);           // the workers of the page; the default is 8
    pub fn set_message_limit(&mut self, bytes: usize);            // the messages that wait and the request bodies; the default is 128 MiB
    pub fn message_memory(&self) -> usize;
    pub fn set_blob_limit(&mut self, bytes: usize);               // Blob objects, `blob:` URLs, and the text of sheet files; the default is 256 MiB
    pub fn blob_memory(&self) -> usize;
    pub fn set_history_limit(&mut self, bytes: usize);            // the states of the session history; the default is 32 MiB
    pub fn history_memory(&self) -> usize;
    pub fn stream_memory(&self) -> usize;                         // the states of the compression streams
    pub fn set_layout_limit(&mut self, bytes: usize);             // styles, fragment trees, display lists; the default is 256 MiB
    pub fn layout_memory(&self) -> (usize, usize);                // the bytes now, and the largest value
    pub fn set_image_limit(&mut self, bytes: usize);              // files, pixels, and drawings of images; the default is 256 MiB
    pub fn image_memory(&self) -> (usize, usize);                 // the bytes now, and the largest value
    pub fn memory_peaks(&self) -> (usize, usize);                 // the largest values of the two numbers
    pub fn take_log(&mut self) -> Vec<LogEntry>;                  // the console, and the errors of the page
    pub fn eval(&mut self, source: &str) -> Result<String, String>;
    pub fn dispatch_event(&mut self, target: NodeId, event: DomEvent) -> bool;
    pub fn dispatch_window_event(&mut self, event: DomEvent) -> bool;
    pub fn gc(&mut self) -> usize;                                // for tests
}
```

- **Engine setup.** `gloria` has no locale data and no time zone data. The host gives them in the setup function
  (`Engine::set_locale_data`, `Engine::set_clock`, `Engine::set_time_zone_data`). `gloria_ref::engine_setup()` uses
  `gloria-locale-data` and `gloria-tzif`. Without the setup, `Intl` has only the root locale and a named time zone gives an error.
- **A task** is one script, one callback of a timer, one dispatch of an event from the page, or one `eval`. The page runs
  the microtasks at the end of each task and after each listener that the page called. A task that uses more steps than
  the budget stops. The console log gets an error line (`LogLevel::Error`), and the page continues with the next task.
- **The order of scripts.** The parser stops at a classic script without `defer` and `async`, and it runs the script
  before it parses more. A script with `src` loads through `Network` (`ResourceKind::Script`). `defer` scripts and module
  scripts run after the parse, in document order. `async` scripts run when their load is complete. A script that a script
  puts into the document runs at once if it is inline. One with `src` is prepared at that time (`prepare_script`): it
  runs after the task, also if the task removes it, and not if the task moves it to another document. It runs in the
  realm of its document. The scripts with `async = false` run in the order of their insertion. Two loops start and run
  these scripts (`Page::frame_work`, `Page::run_in_order`), and a loop never runs in itself: the stack does not grow. Then come `readystatechange`, `DOMContentLoaded`, and, when the
  style sheets, the images, and the scripts are complete, `load` and `pageshow`.
- **Modules.** The module loader of the page does not wait. For a file that the page does not have, it notes the URL
  and answers `ModuleData::Pending`. The engine goes on with the other imports of the graph, so the page learns
  about each file that it can request at the same time. After the task, the page requests each file as it requests
  each other resource (`Pending::Module`): the request has the cookies and the `Referer` header, and the page follows
  its redirects. When a file is complete, the page puts it into the module map of the document and runs
  `Vm::continue_module_loads` as a task. The engine links and evaluates a graph that is complete in a job of that task.
  The name of a module is its URL after redirects. A file of another origin needs `Access-Control-Allow-Origin`
  with `*` or the origin of the document; this check is also for a module script with `src`. The next deferred
  script waits while the page loads the graph of a module script. An error of the load, the link, or the
  evaluation of a module script goes to `window.onerror`, as an error of a classic script does.
  `importValue` of a `ShadowRealm` and `import()` in the code of its `evaluate` load through the module map of the
  document that made the `ShadowRealm`, with the origin of that document (tests: `a_shadow_realm_imports_through_the_page`
  in `crates/gloria/tests/dom_modules.rs`). A relative specifier resolves against the script that made the
  `ShadowRealm`; the proposal for the HTML Standard uses the base URL of the document. Chrome has no `ShadowRealm`.
  `import.meta` of a module of a `ShadowRealm` has only `url`. It has no `resolve`: that function is an object of the
  realm of the document, and its constructor gives the code of the `ShadowRealm` the global object of the document.
- **Timers.** `setTimeout` and `setInterval` use `Clock`. `pump` runs the timers that are due, in the order of their times,
  and then the callbacks of `requestAnimationFrame`, before style and layout. `Pump::next_timer` includes them. A timer
  that is nested more than 5 levels has a delay of 4 ms or more. A delay is a whole number of milliseconds:
  `setTimeout` converts it with ToInt32 (`setTimeout(f, 0.5)` has the delay 0), and `AbortSignal.timeout` throws a
  `TypeError` for a value outside of 0 to 2^53 - 1.
- **Events before default actions.** `handle_event` dispatches the DOM events first. A listener that calls
  `preventDefault` stops the default action:

  | Input | DOM events | Default action |
  |---|---|---|
  | pointer move | the events of the borders, `pointermove`, then the same for the mouse: `mousemove` | the hover state, the selection drag |
  | pointer down | `pointerdown`, `mousedown` | the focus (`blur`, `focusout`, `focus`, `focusin`), the selection, the list of a `select` |
  | pointer up | `pointerup`, `mouseup`, then `click` | `Page::activate` after `click`: a link, a button, a label, `details` |
  | wheel | `wheel` | the scroll |
  | touch | section 7, "Touch" | the tap, the scroll |
  | key down | `keydown` | `default_key_action`: Tab, the keys of a control, implicit submission, the scroll |
  | key up | `keyup` | none |
  | text | `beforeinput` | the text goes into the control; then `input` |

  Text that comes while no key is down (an on-screen keyboard) has `keydown` before `beforeinput` and `keyup` after
  `input`. The key is `Unidentified`, and `keyCode` is 229. A listener cannot cancel this text with `keydown`.

  A check box and a radio button change before the `click` listeners run, and a canceled `click` puts the old state back.
  After the `click` they get `input` and `change`. A text control gets `change` before its `blur`. A form gets `reset`
  (cancelable), `invalid` on each control that is not valid, and `submit` (cancelable) before the page makes the request.
- **Functions of a script call the page.** `click()` dispatches a `click` with its activation behavior. The `click()` of an
  element whose `click()` runs already does nothing. `focus()` and
  `blur()` move the focus of the page. `select()`, `setSelectionRange()`, `selectionStart`, and `selectionEnd` use the
  selection of the text control (in UTF-16 code units). `form.reset()` uses `forms::reset`. `checkValidity()`,
  `reportValidity()`, `validity`, and `setCustomValidity()` use `forms::validate`; `reportValidity()` shows the message of
  the page. `location.href`, `location.assign()`, `location.replace()`, `location.reload()`, and `history.go()` do their
  work after the current task ends. A `javascript:` URL runs as one task in the document, and the page does not navigate.
- **A submission runs in the call of the script** (`forms::submit`; tests: `crates/gloria/tests/form_submit_call.rs`,
  `crates/gloria-ref/tests/chrome/form-events.html`). `form.submit()`, `form.requestSubmit()`, and `click()` of a submit
  button dispatch the events, construct the entry list, and make the request before they return. Only the navigation
  waits for the end of the task (`Action::Send`). Thus a script can remove the form or clear a password after the call.
  The request counts in the budget of the messages while it waits.
- **One task can navigate more than one time** (`Page::plan_navigation`; tests: `crates/gloria/tests/navigation_order.rs`,
  with the requests of Chrome). A submission is a planned navigation of its target frame: a newer submission, a newer
  navigation of the frame, and `window.stop()` take it away before it sends a request. Thus a button whose listener calls
  `form.submit()` sends the form one time. `location.href` and a link start their request, and a newer navigation cancels it.
  A navigation to a fragment and a `javascript:` URL end no other navigation.
- **`window.stop()`** ends the navigations, the planned submissions, `fetch`, and `XMLHttpRequest` of the document and of
  the frames in it (`Page::stop_loading`). The images, the style sheets, the scripts, and the parser go on.
- **The target of a navigation** is the frame that has the name at the time of the call (`frames::target_frame`). It reads
  the `iframe` elements of now, because a script often adds a frame and navigates it in the same task.
- **The text of a `Selection`** is the text that the user sees, as in Chrome (`editing::shown_text`): with the line breaks of
  the blocks and `text-transform`, with the marks of `-webkit-text-security`, and without hidden text. The text of a
  `Range` is the text of the nodes. The test is `crates/gloria-ref/tests/chrome/selection-text.html`.
- **`elementFromPoint` and `elementsFromPoint`** give no element for a point out of the viewport. The rounded point decides
  (`Core::point_of_script`).
- **The positions of errors.** The engine records a position for each function call, each `new`, each read of a
  property, and each statement (js-engine-design.md, section 4a). The page gives the engine the URL of each script.
  For an inline script it also gives the line of the `script` element in the text of the document: html5ever
  tells the tree sink the line of each token, and the sink records the line in the element
  (`DomTree::source_line`). Thus the line of an error in an inline script is a line of the document. html5ever
  gives no column, so a column in the first line of an inline script counts from the start of the script text.
  An event handler attribute is compiled as a script at the line of its element.
  `window.onerror(message, source, lineno, colno, error)`, the `ErrorEvent`, `error.stack`, the reason of an
  `unhandledrejection` event, `PageEvent::ScriptError`, and `LogEntry::pos` have these positions.
  `console.error(error)` writes the stack, and `console.trace()` writes the active calls.
  The limits: text that `document.write` adds changes the line count of the parser, and a script that a script
  makes has the URL of the document and lines that start at 1.
- **A new document** gets a new engine with a new global object. The timers, the listeners, and all objects of the old
  document go away with the old engine.
- **The console log and the script errors have limits.** A line of the console log, and the message, the URL, and
  the stack of a script error, have at most 64 KiB (`page::LOG_LINE_BYTES`); the end of a longer text goes away, and
  the text says how many bytes. The lines that wait for `take_log` hold at most 8 MiB and 100 000 lines
  (`LOG_BYTES`, `LOG_LINES`): above that, the oldest half goes away, and one line says how many. The host gets at
  most 256 `PageEvent::ScriptError` for one task. The tests are `tests/hardening_workers.rs`.

### The bindings are trusted code

A large part of the bindings is JavaScript (`crates/gloria/src/js/*.js`, 353 KB). It runs in the realm of the
scripts of the page. Two rules keep a script out of it. The tests are `tests/bindings_hardening.rs`,
`tests/hardening_frames.rs`, `tests/hardening_net_dom.rs`, and `tests/hardening_workers.rs`.
`tests/trusted_review.rs` has the attack tests of an independent review.

**Rule 1: the bindings do not see what a script changes in the objects of the start.** The page compiles each
file of the bindings as trusted code (`Vm::eval_shared_trusted_script`), and it guards each object of the realm after the
last file (`Vm::guard_realm` in `js::run_parts`). js-engine-design.md, section 2c, has the mechanism. The effect:

- A method, an accessor, or a constructor that a script replaced, removed, or added on a built-in object, on an
  interface, or on the window is for the scripts only. The bindings call the function of the start.
- A lexical declaration of a script (`let Promise`) does not hide a global name for the bindings.
- A script sees its own changes, as the standards say.

The first test of `tests/bindings_hardening.rs` keeps the rule for new code: it puts a reporting function in the
place of each function and each accessor of the built-in objects and the interfaces (and an accessor on
`Object.prototype` for each identifier of the files of the bindings), it runs a broad set of operations, and it
fails if a function of the bindings called one of them. Without the guard, the test reports 99 functions.
Add the operations of a new binding to `OPERATIONS` of that test. The last test of the file does the same in the
global scope of a worker (`WORKER_OPERATIONS`).

The documents of a heap share the compiled code of the bindings, and most functions compile at their first call
(js-engine-design.md, section 2c, "One compilation for all realms"). The objects, the variables, and the template
objects belong to one document. `tests/realm_size.rs` has limits for the bytes of a new document, a frame, and a
worker. The engine does not parse the bodies of the inner functions of a file at its load (js-engine-design.md,
section 2c, "The bodies of inner functions"). Thus a syntax error in such a body does not stop the load: the test
`each_file_of_the_bindings_parses_in_full` (`js/mod.rs`) parses each file in full, and it fails.

The first empty document of a page (the one that `Page::new` makes) gets its bindings when something needs them
(`Page::bindings`): the first task in it, for example a script of `Page::eval`, an event that a host dispatches, or
a callback of the page. A page that navigates before that installs the bindings one time for each load, not two
times. The parts of `Page::pump` that only tell objects of the bindings about a change (`MediaQueryList`,
`visualViewport`) and `Page::dispatch_event` do nothing in that document: no script ran in it, so no object and no
listener can get the change. The bindings that a later install makes are the bindings of a new document at that
time (for example `TouchEvent` follows `Page::set_touch_points`). The tests are `tests/first_document.rs`; they count
the installs with `gloria::work::installs`. A new part of `pump` that runs a task in each document must not run it
in that document, or each load installs the bindings two times again.

**Rule 2: a native function does not trust a value from the bindings for a decision of security.** The identity
of the caller comes from `page::Core`, not from an argument (`Hub::owned`, `Hub::accept`, `End::claim`,
`frames::can_read`). `$.netStart` checks the method, the header names, the header values, and the scheme of the
URL itself (`js/net.rs`): a request never has a line break in a header, and a document of the web never requests
a `file:` URL.

What rule 1 does not cover (the author of a binding must know it):

- An object that a script makes or gets is not guarded: an instance of an interface, a subclass, a dictionary.
  A script can give it an own property with each name. Thus the bindings read internal state of an instance from
  a private name or from a `WeakMap` of the bindings, never from a public property (`blobType` in `net.js` is the
  model: `blob.type` of a `Blob` with an own `type` property is text of the script). A node is such an object
  too. The bindings read the state of a node with `$.kind`, `$.isHtml`, `$.attr`, `$.control`, `$.collection`,
  and the getters of the start that the prelude shares (`S.parentOf`, `S.connected`, `S.ownerOf`, `S.nodeNameOf`,
  `S.localNameOf`, `S.firstOf`, `S.lastOf`, `S.nextOf`, `S.previousOf`, `S.childNodesOf`, `S.childrenOf`,
  `S.parentElementOf`, `S.nodeValueOf`, `S.dataOf`, `S.textOf`, and the setters `S.setDataOf` and `S.setTextOf`).
  They call a method of a node through `S.tree` (`contains`, `clone`, `position`, `root`, `insertBefore`,
  `appendChild`, `replaceChild`, `removeChild`, `attributeNames`, `clientRects`, `boundingRect`) or through its
  interface (`P('Text').splitText.call(n, offset)`). A collection (`NodeList`, `HTMLCollection`, `DOMTokenList`,
  `NamedNodeMap`) is such an object too: the bindings read it with `S.listLength`, `S.listItem`, and
  `S.listArray`, not with `length`, an index, or its iterator. The other objects of the bindings that a script
  holds give their state through a function of their class that reads the private names: `rangeState` for a
  `Range` (`documents.js`; it is also the brand check), `S.reasonOf` for an `AbortSignal`, `imageParts` for an
  `ImageData`, `ruleText` for a `CSSRule`. A method of such an object that calls another method of it uses the
  method of the prototype (`Range.prototype.setStart.call(this, ...)`). The first test of
  `tests/bindings_hardening.rs` gives the nodes and the other objects of its operations an own property for each
  member of their prototypes (`own` in `SWEEP`), and it fails if a function of the bindings reads or calls one of
  them. A conversion of a value of a script (a `Headers` object as `HeadersInit`, a `URL` object as a string)
  reads the members of that value: the standards say so. A buffer source of a script is not such a value: the
  bindings read a view with `S.viewParts` (the getters of the start), check its type with `S.typedArrayName`,
  check a buffer with `S.isArrayBuffer` and `S.isSharedBuffer`, and copy the bytes with `S.copyBuffer`.
- `x instanceof Blob` tells nothing about `x`. Use a brand check with a private name (`#x in o`) or the host data.
- The data of a guarded `Map`, `Set`, or array that a script can reach is not kept. No list of the bindings that
  holds a decision is reachable from a script.
- A callback of a script (a listener, a `then` function of a thenable of the script, a getter of a dictionary of
  the script, a custom element reaction) runs where the standard says. The tree can be different after it:
  a native function that called one checks its nodes again.
- The bindings do not see a property that a script added to `Object.prototype` in their internal work. A
  conversion of a value of a script sees it (the next paragraph).
- A function of the bindings that writes a public property of `this` or of an argument checks the object
  first (`node(this)` in `dom.js`). An instruction of trusted code writes to the kept copy also: without the
  check, `CharacterData.prototype.appendData.call(Object.prototype, 'x')` gave each object a `data` property
  for the bindings. The last test of `tests/trusted_review.rs` calls each function with a guarded object as
  `this` and as an argument.
- A native function that the bindings call does not write to a kept copy (js-engine-design.md, section 2c,
  "What a native function writes"). The bindings change a guarded object with an assignment.
- The named properties of a window, of a document, of a form, and of a collection do not show for the bindings
  (`get_own` in `js/named.rs`, `node_get_own` and `named_shows` in `js/collections.rs`): an `img` with the name `createTextNode` is
  `document.createTextNode` for a script, and it is not the function that `append` calls.

**The conversions of a value of a script.** A Web IDL conversion of a value that a script gave sees the objects of
the script as the script sees them: ToString calls the `toString` that the script put on `Object.prototype`, a
member of a dictionary can come from `Object.prototype`, and a sequence uses the iterator of the script. The
bindings are trusted code, so a conversion uses the conversion operations of `js/convert.rs`. Each operation
runs in the view of the scripts (`Vm::in_script_view`, js-engine-design.md, section 2c). `prelude.js` shares them
in `S`:

| Helper | Web IDL |
|---|---|
| `str(v)`, `usv(v)`, `num(v)` | `DOMString`, `USVString`, the first step of the number types (ToNumber) |
| `member(dictionary, name)` | a member of a dictionary; `undefined` and `null` are an empty dictionary |
| `seq(v, kind)`, `$.sequence(v, kind)` | `sequence<T>`; `$.sequence` gives `null` for an object without an iterator (a union with a record) |
| `record(v, kind)` | `record<K, V>`: the `[key, value]` entries |
| `callOperation(object, name, ...args)` | call a user object's operation (a callback interface: `acceptNode`) |
| `eventType`, `eventInit` | the arguments of the constructor of `Event` for a subclass |

`kind` converts each element when the iterator gives it, before the next step of the iterator: `'string'`,
`'strings'` (a sequence of strings), or a function of the bindings that converts or checks one element (an
interface type, a union: `blobPart` in `net.js`). The operation calls the function, and it runs as trusted code.
The result of an operation is a primitive value, a value that the object of the script gave, or a new array of
Rust. A method of a callback interface does not go back to the bindings: `callOperation` reads it and calls it.
Thus the bindings never call a function of a script in the place of a function of the start. The rules for the
author of a binding:

- Convert each argument and each member at the entry of a function, in the order of Web IDL, before the function
  changes its state. Use the converted value after that point, also in an error message.
- Never give a value of the bindings to a conversion operation: a getter, an iterator, or a `toString` of the
  script gets it. A dictionary that the bindings give to a constructor that converts it has no prototype
  (`{ __proto__: null, ... }`; `event_init` in `events.rs` makes the dictionaries of the events of Rust so), and
  the bindings make their own `MessageEvent` objects with `messageEvent` of `common.js`. The constructors of the
  events read a dictionary of Rust without the conversion operations (`rustInit` in `prelude.js`): no script has
  it, and a pointer move makes many events.
- A native function converts its arguments in the mode of its caller. Thus a value of a script that the bindings
  give to a native function is converted in JavaScript first.
- The first test of `tests/bindings_hardening.rs` gives each converted value its members and its iterator as own
  properties (`D`, `L`, `pair`). A report from that test is a conversion of a value of the bindings.

The attack tests are `tests/conversions.rs`: a `toString`, a getter, or an iterator changes the tree, removes the
node, replaces the built-in functions, or throws in the middle of a conversion. `the_conversions_of_the_bindings_see_what_a_script_changed`
in `tests/trusted_review.rs` has a case for each kind of conversion.

**Custom element reactions run at the boundary.** A reaction (`connectedCallback`, `disconnectedCallback`,
`adoptedCallback`, `attributeChangedCallback`, and the reactions of a form: `formAssociatedCallback`,
`formDisabledCallback`, `formResetCallback`) does not run in the algorithm of the tree that caused it. The
native function records it (`hooks.customReaction` puts it in a queue, and the function calls
`Vm::request_boundary`), and the engine calls `js::boundary` when control goes back to a script: after the
native function that the script called, or before the next instruction of the script if a function of the
bindings made the change. A getter or a setter of the bindings (`fieldset.disabled = true`) is such a function:
the engine calls the hook when it returns to the instruction of the script (`run_nested`). `Page::run_task` runs
what is left at the end of a task. This is the
`[CEReactions]` rule of the HTML Standard. Before, a `disconnectedCallback` ran in the middle of `insertBefore`
and moved the reference node, and the tree got a cycle.

### The heap limit

A script of a page is not trusted, and it controls how much memory the heap holds. The engine counts the bytes
of its heap and stops at a limit (`docs/js-engine-design.md`, section 2b). The page sets the limit of each engine
that it makes. The tests are `crates/gloria/tests/heap_limit.rs`.

- **One limit for the documents.** `Page::set_heap_limit(bytes)`; the default is `DEFAULT_HEAP_LIMIT` (512 MiB).
  The document of the page, the documents of its frames, and the documents that a script makes are in one heap,
  so they have the limit together. A navigation makes a new heap: the count starts again, and the limit stays.
- **The foreign documents hold at most one half** ("The part of the foreign documents" below).
- **One limit for each worker.** `Page::set_worker_heap_limit(bytes)`; the default is
  `DEFAULT_WORKER_HEAP_LIMIT` (256 MiB). Each worker has its own heap. The workers of a page hold at most the
  number of workers (`Page::set_worker_limit`, 8 by default) times this limit.
- **The defaults come from a measurement.** The largest heap of a saved page of the acceptance run was 333 MiB
  (`mdn-article`), and the largest heap of a worker was 46 MiB (`bbc-news`); `docs/acceptance.md` says how to
  run the pages, and the summary has the peak of each page. The default of the page is approximately 1.5 times
  its number. The default of a worker is larger than its number needs: a Blob object of 50 MiB that a worker
  makes from a typed array needs 150 MiB of heap while the constructor runs (the typed array, the copy, and
  the bytes of the Blob object), and the limit of the Blob objects is 256 MiB. A host on a small device sets smaller numbers: then a large page of the web ends its tasks.
- **The nodes count.** A node is host data in the heap (`dom::Node::owned_bytes`): its text, its attributes, its
  listeners, and its part of its computed styles. The DOM tree tells the heap when a text or an attribute
  becomes larger (`Vm::note_host_bytes`), and each collection calculates the size again.
- **At the limit.** An ArrayBuffer, a typed array, or a string that does not fit throws a RangeError, as it
  does for the limits of the standard. Each other allocation ends the task. The script cannot catch this end.
  The host gets `PageEvent::OutOfMemory { url }` (the URL of the document of the task), the console log gets
  an error line, and the page runs its next task. A task of a worker that ends in this way gives the `Worker`
  object of the owner an `error` event, as a task that is longer than the step budget does; the page does not
  get `OutOfMemory` for a worker.
  A task of a worker that runs in slices has a budget of 10 000 000 000 steps ("Workers"), so the heap limit is
  the limit that stops a worker that keeps memory: the task ends in the slice that fills the heap.
- **Why a new event.** `ScriptError` is an error of a script that a handler of the page can cancel, and the page
  continues correctly after it. A task that ended at the limit left the documents with their memory: the next
  task can end in the same way, and the page cannot repair this. The host must know the difference: it can
  navigate away, or close the view.
- **After the end** the values of the script are live. The engine gives the heap a small extra part, so that
  the next task can drop them. A page that does not drop them ends each task that allocates.

**Not in the limit.** The limit is for the heap of the engine. These parts of a page are not in it:

| Memory | Its limit |
|---|---|
| The computed styles, the box tree, the fragment tree, the display list, and the documents of the `svg` elements | `Page::set_layout_limit` ("The layout limit" below) |
| The text that the host shaped, and the glyphs that it keeps | None in the page: the host owns this memory |
| The bitmaps of the canvases | `Page::set_canvas_limit` |
| The images: the files, the decoded pixels, and the drawings of SVG | `Page::set_image_limit` (section 6, "The memory of images"); 64 * 1024 * 1024 pixels for one image |
| The bodies of responses, and the cache of the files of modules | None |
| The HTTP cache | The limit of the `HttpCache` of the host ("The HTTP cache"). It is not a part of a page |
| The messages that wait, the bodies of requests that the host did not send, and the data of `blob:` URLs | `Page::set_message_limit`, `Page::set_blob_limit` ("The memory of messages and of Blob objects") |
| The states of the session history | `Page::set_history_limit` ("The budget of the session history") |
| The state of the compression streams | Its own limit (section 6, "DEFLATE and the compression streams") |
| The style sheets and the names of elements and attributes | None |
| The URL of each document and of each entry of the session history | 2 MiB for one URL ("The length of a URL" below); 50 entries in the session history of one frame (`navigate::MAX_HISTORY_ENTRIES`), and 2 MiB of URLs and referrers in these entries (`navigate::MAX_HISTORY_TEXT_BYTES`) |
| The temporary data of a native function, and the free blocks that the system allocator keeps | `docs/js-engine-design.md`, section 2b, "The slack" |

**The part of the foreign documents.** The foreign documents of a page (`frames::foreign_core`: the documents
of the frames whose origin is not the origin of the document of the page) hold at most one half of the heap
limit together, as for the other budgets. The document of the page and the documents of its origin have the
heap limit minus what the foreign documents hold. The number follows `Page::set_heap_limit`; the host has no
other setter. `Page::heap_memory()` gives `foreign_bytes`, `foreign_peak`, and `foreign_limit`.
The tests are `s18` and `s26` to `s35` of `crates/gloria/tests/frames_review.rs`.

- **How.** The realm of a foreign document is a guest realm of the engine (`dom::create_frame_realm`,
  `Vm::create_realm_in`; `docs/js-engine-design.md`, section 2b, "The guest part"). The origin of a document
  does not change, and each new document of a frame has a new realm, so the page decides one time for each
  realm. The heap has no owner for each value: it counts the bytes that it grows by while a guest realm is
  current, and each full collection calculates the count again from the realm of each object.
- **What is charged to whom.** A value counts for the document whose realm is current when the value is made:
  the values of its scripts, its nodes (also the nodes that the parser makes, and the nodes of a document of
  `DOMParser`), its code, its property names, and the realm of each `ShadowRealm` that it makes. The realm of
  a frame with its built-in objects and its bindings is 5 MiB, and it counts for the document of the frame.
  A frame that a foreign document makes is foreign if its document is foreign: an `about:blank` frame, a frame
  of a third origin, and a sandboxed frame are; a frame that shows a document of the origin of the page is
  not, and the foreign document runs no script in it.
- **At the limit** the result is the result for the heap limit, for the foreign document only: a RangeError
  for a buffer or a string, and the end of the task with `PageEvent::OutOfMemory { url }` for each other
  allocation. The extra part after such an end is one quarter of the part, so the foreign documents hold at
  most five eighths of the heap limit and the reserve (below), and the documents of the origin of the page
  keep the rest.
- **A task of a foreign document does not start** while the foreign documents hold five eighths of the limit
  and the reserve of their part (`Page::run_task`, `Vm::guest_heap_full`, `Heap::guest_task_room`; the
  reserve is one sixteenth of the part, 2 MiB at most). The page collects first if the count can have
  garbage. The host gets `OutOfMemory` for the task. The reason: the heap limit ends a task at a safepoint of
  the interpreter, and the Rust code of a task puts memory into the heap before that. Without this rule each
  task of a frame added the memory of one native function. A frame in this state runs no script, so it
  cannot drop its values: the page removes the frame or navigates it, and the next collection frees the realm.
- **Why the reserve.** A task ends at the safepoint after the allocation that went above the limit, so the
  values that a frame keeps can be above five eighths by one allocation. Without the reserve such a frame
  could not start the task that drops its values. Whether it could start depended on some kilobytes: the
  size of the realm and of the bindings of the frame (`s31`; measured: 42,024,298 bytes against
  41,943,040). A task that starts in the reserve and allocates ends at its next safepoint, so a frame grows
  into the reserve by one allocation for each task at most, and the reserve is the bound. `s35` of
  `frames_review.rs` fills the part with items of 32 KiB and 512 KiB, with a base of 0 and 300 KiB.
- **The styles.** A node owns its computed styles, and no task runs in the cascade. The cascade of a foreign
  document makes at most the styles that fit in the part (`Core::style_room`), and it tells the heap the
  bytes of the styles that it made. A foreign document whose styles do not fit shows nothing, as a document
  above the layout limit does ("The layout limit"). The count of the heap has the garbage of the foreign
  documents between two collections, so a foreign document that holds almost all of its part can lose its
  layout until the next change; the documents of the origin of the page do not have this rule.
- **Messages.** A message from a foreign document goes as text (`Page::deliver_messages`), and the text is in
  the budget of the messages, which has its own half for the foreign documents. The page makes the value of a
  message in the realm of the document that gets it, so the value counts for that document. It is garbage
  after the listeners, unless a listener keeps it: a page that keeps each message of a frame fills its own
  part. A host with a small heap limit also sets a small message limit.
- **Workers.** A worker has a heap of its own with the heap limit of a worker, so the workers of a foreign
  document take nothing from the heap of the documents. Their number is at most one half of the worker limit.

Measured with a limit of 160 MiB (the part is 80 MiB, and 100 MiB with the extra part), a page with one frame
of another origin, release build. Before the part existed, the frame filled the heap to 176 MB in 5 tasks, and
the page got a RangeError for a buffer of 8 MiB. Now, after 8 tasks of the frame that make values without end:

| The frame makes | The foreign documents hold at the end | The page then makes a buffer of 32 MiB and 100 000 objects |
|---|---|---|
| Arrays, objects, strings, closures, generators, listeners, entries of a Map or of a WeakMap, promise jobs | 94 MiB to 96 MiB | Yes |
| Nodes that are not in the document, `innerHTML`, documents of `DOMParser` | 81 MiB to 92 MiB | Yes |
| Elements in the document (the styles count) | 100 MiB to 102 MiB (131 MiB before the rule for the styles) | Yes |
| Property names, registered symbols, shapes, code of `new Function` | 92 MiB to 99 MiB | Yes |
| `ShadowRealm` objects (5 MiB each, made in one native function) | 101 MiB | Yes |
| Buffers of 1 MiB (the script gets a RangeError) | 79 MiB | Yes |
| The same in an `about:blank` frame or with a frame of a third origin in the frame | 94 MiB to 96 MiB | Yes |
| `location.hash` with 4 MiB of text, 20 times in each task (measured before the limit of a URL; now each is a `SyntaxError`) | 108 MiB (172 MiB before the rule for the start of a task) | Yes |
| Messages of 1 MiB to the page, 400 in each task; the listener of the page keeps nothing | 19 MiB; the heap of the page had 69 MiB at most | Yes |
| The same, and the listener of the page keeps each message | 5 MiB; the page fills its own part | No: the page holds the values |

What the part does not stop:

- The memory of one native function ("The slack" in the design of the engine). The count has it, and the next
  task of a foreign document does not start.
- No collection frees a property name (`docs/js-engine-design.md`, section 7). The names that a foreign
  document made stay in the count of the foreign documents after the frame went away.
- A full collection frees the shapes of a document that went away (`docs/js-engine-design.md`, section 3, "The
  collection of shapes"). Before, they stayed in the count of the foreign documents: the 20 frames of another
  origin that `s34` adds and removes left 13.0 MB, and each navigation of a foreign frame left 73 KB. Now the
  count goes back to its value before the frames (`s34`).
- The URL of a document is the name of its scripts in the engine. Before, the name was an interned property
  name, and a frame that changed its fragment 2000 times kept 2.3 MB more in its part (`s33`). Now the name
  is a string of the code that the collection frees with the code.
- A document of the origin of the page that a foreign document loads in a frame. Its values count for the
  page. The foreign document selects the URL, and it runs no script in it.
- The memory outside of the heap (the table above), which has its own limits.

A host on a small device also sets a limit of the operating system for its process: the limits of the page do
not bound each kind of memory, as the table shows.

### The precision of time

A script must not read a clock with a high precision. With such a clock a script measures how long an operation
takes: the decode of an image of another origin, a cache hit, or an access to memory. That is a timing side
channel. The page gives each time that a script reads with a precision of 0.1 ms (100 microseconds; High
Resolution Time, "coarsen time", for a document that is not cross-origin isolated). The documents of the page, of
the foreign frames, and of the workers use the same rule.

`crate::script_time` has the clock of the scripts (`ScriptTime`, one for each page in `Core::time`). It has two
properties:

- **One grid.** Each time that a script reads is a whole number of steps of 0.1 ms of the Clock of the host. The
  time origin of a document or of a worker is a step too. If each time origin had its own grid, two documents
  would have two grids with an offset, and a script that reads the two clocks would get a precision of about
  0.1 / N ms with N documents.
- **Edges that move.** With a floor to the grid, the edges of the steps are at fixed places. A script spins until
  the time changes; then it is at an edge. It counts the turns of a loop until the next edge, and the count tells
  the place of the clock in a step with the precision of one turn (about 1 microsecond). Thus the edge of each
  step moves by an amount from 0 to 0.1 ms, as in Chromium for a context that is not cross-origin isolated. A hash
  of the number of the step and of a secret of the page gives the amount (`ScriptTime::step_at`). The secret
  comes from the Entropy interface of the host when the page starts. A script does not know the amounts, so the
  count between two edges does not tell where the clock is in a step. The edge of step `k` stays in step `k` of a
  plain grid, so the clock does not go back.

The parts of the page that give a time:

- `Core::now` is the one function that gives a script a time: the time since the time origin, in whole steps.
  `performance.now()`, `event.timeStamp`, the argument of an animation frame callback, the marks and the
  measures, `timeRemaining()` of `requestIdleCallback`, and `console.time` use it.
- The transitions and the animations sample at `Core::script_clock` (the time origin plus `Core::now`). Thus the
  computed value of a running transition and `elapsedTime` do not show a finer time. The page asks the host for
  the next frame at the start of the step of the next sample (`ScriptTime::wake_for`). The other internal times
  of the page (the timers, the caret, the activation of the user) use the Clock of the host.
- `performance.timeOrigin` is a constant of the global scope: the wall clock of the engine minus `Core::now`
  (`Core::time_origin_wall`). The bindings read it one time.
- The clock of the engine (`Date`, `Temporal.Now`) is the step of the clock of the scripts plus the offset of the
  wall clock of the host setup from the Clock of the host, floored to a step (`script_time::EngineClock`). All
  engines of the page share the offset. A change of the offset by more than 1 ms is a change of the wall clock,
  and the engines take the new offset. The page puts this clock in the place of the clock that the host set in
  its engine setup. `Date` gives whole milliseconds.
- A delay of a timer is a whole number of milliseconds ("Scripts", "Timers", above). A timer with a fraction of a
  millisecond would let a script count the timers that ran and read a finer time.

### The length of a URL

A URL has at most 2 MiB (`net::url::MAX_URL_LEN`, the limit of Chromium). The page keeps the URL of each
document and of each history entry, and a script controls its length. The URL parser checks the length: a URL
that is longer is failure (`ParseError::TooLong`), so each operation fails as the standard says for a URL that
does not parse. A `data:` URL has no limit, because an image can be a long `data:` URL
(`toDataURL`). Two other places check the length of a text that does not go through the parser (the path of a
local file of the reference backend, a `data:` URL): `Page::navigate_with` and the network of the page
(`SharedNetwork::start`). The test is `a_url_that_is_longer_than_2_mib_is_not_a_url` in
`crates/gloria/tests/dom_url.rs`.

| A URL longer than 2 MiB in | Result |
|---|---|
| `new URL`, `URL.canParse`, `new Request`, `fetch`, `new Worker` | `TypeError`, `false`, `TypeError`, a rejected promise with a `TypeError`, a `SyntaxError` DOMException |
| `XMLHttpRequest.prototype.open` | A `SyntaxError` DOMException |
| `history.pushState`, `history.replaceState` | A `SecurityError` DOMException |
| `location.href`, `location.assign`, `location.replace`, `location.hash`, and the other setters | A `SyntaxError` DOMException (a document whose base URL is not a URL gives the text to the navigation, which does nothing) |
| A link, a form, `window.open` of a frame, the navigation of a frame | The navigation does nothing |
| The `src` attribute of a frame | The frame shows `about:blank` |
| A request of the page (an image, a style sheet, a script) | A network error; the host does not get the request |

### The layout limit

A script controls how many elements a document has, and one node of the DOM tree gives more bytes of style and
of layout than it has bytes in the heap. So the heap limit alone does not bound the memory of a page. Measured
before this limit and before the groups of a style (section 5), with `gloria-ref` on macOS (the resident memory after each stage, for a document with
100 000 `p` elements that a script made; the heap had 1.1 KiB for each element):

| Stage | Resident memory for each `p` element |
|---|---|
| The computed style of the element (2128 bytes; the system allocator gives 2560) | 2.6 KiB |
| The box tree, with the computed style of the text box | 3.2 KiB |
| The fragment tree | 0.7 KiB |
| The display list | 0.15 KiB |

The page also had the results of two passes in memory at the same time: the old fragment tree kept the old
styles while the cascade made the new styles. A script that added `p` elements without end, with a heap limit
of 256 MiB, ended at 3.5 GiB of resident memory. The table at the end of this section has the other cases.

The code is `crates/gloria/src/layout/meter.rs`, `budget.rs`, and `Core::update_layout` in `page.rs`. The tests
are `crates/gloria/tests/layout_memory.rs`.

- **One limit for the documents.** `Page::set_layout_limit(bytes)`; the default is
  `budget::DEFAULT_LAYOUT_BYTES` (256 MiB). `Page::layout_memory()` gives the bytes that the results hold now
  and their largest value. The limit is a `budget::Budget`, as for the canvases, the messages, and the Blob
  objects: the document of the page and the documents of its frames have the limit together, and each document
  owns a `Charge` for its results.
- **What counts.** The computed styles with their groups, lists, texts, and maps of custom properties, whoever
  keeps them; the boxes; the fragments with their text; the units of the inline layout (one for each word and
  each space); the table of the widths of words; the copies of fragments that `layout_box` keeps; the display
  items with their text and their gradient stops; the parsed style sheets with their rules and selectors; the rule
  sets that the page makes from them.
- **The styles count themselves.** The code is `crates/gloria/src/count.rs`. Each allocation of a style counts
  its bytes when the code makes it, and it gives them back when it goes away (`Drop`). These are the allocations:
  a `ComputedStyle` and the block of a group (`count::Fixed`), a shared value (`Kept<T>`, in the place of
  `Rc<T>`), a shared list (`List<T>`, in the place of `Rc<[T]>`), and a shared string (`Text`, in the place of
  `Rc<str>`). A value in a `Kept` or a `List` states the bytes that it owns in a `String`, a `Vec`, or a `Box`
  (`count::Deep`). The owners have no part in the count: a list that 1000 styles share is one allocation, and it
  counts one time. So the count does not need to know who keeps a style: the style of a removed node that a
  script keeps, the styles of the animator, the styles of the boxes, and the styles that a script read for an
  element without a box are all in the count while they live. The estimate that was here before counted a list
  for each style that did not inherit it, and it lost the styles that no pass reached: 8 tests of a review
  (`layout_count_review2.rs`) failed with it.
- **The counter of a document.** Each document has a `count::Counter`, and the styles of an SVG file have one
  (`svg::sheet::Styler`). A counter changes the layout budget directly, so `Page::layout_memory()` is the bytes
  that exist now. The page makes the counter of a document the current counter of the thread while it works for
  the document (`count::enter`, `enter_document`). A new allocation takes the current counter. A copy takes the
  counter of its source. An allocation that the code makes with no current counter counts nothing. Only the
  values of the thread are made that way: the initial style, the style sheet of the engine, and the other tables
  (`count::outside`).
- **The values of a sheet count as the other values do.** The page parses each style sheet of a document with the
  counter of that document as the current counter (`Core::install_sheet`: the sheets of `style` and `link`
  elements, the sheets that a script makes, `insertRule`, `@keyframes`, `@property`), and it makes its rule sets
  that way too. The cascade parses a `style` attribute with the counter of the document. So a `Kept`, a `List`,
  or a `Text` of a declaration counts when the parser makes it, and a style that has the declaration shares it. The
  value lives as long as the sheet or one style has it, and it is in the count for that time. Before this rule, a
  value of a sheet had no count ("the sheet owns it"), and a style kept such a value after its sheet went away:
  40 elements held 4 000 000 bytes of texts of old parses, and the count had 77 811 bytes. The name of a custom
  property and the text of its value are `Text` values in a declaration, in a map, in the registry, and in the
  animator, for the same reason. The tree of a color with `currentColor` is a `Kept` (`CssColor::Expr`).
- **The parser of a sheet stops at the limit.** The parser asks `count::full()` after each rule, each keyframe,
  and each declaration: it is true if the budget is above its limit for the document of the current counter (for
  a foreign document: also if the foreign documents hold more than their half). Then the parser drops the rest
  of the sheet. So the count goes above the limit by at most one declaration, or by one at-rule without a block
  of rules (`@font-face`, `@counter-style`, `@function`, `@position-try`). The value of a custom property and a
  value with `var()` have at most 2 MiB (`vars::MAX_VALUE_BYTES`); each other value is at most as large as its
  text in the sheet. The unit test `the_parser_of_a_sheet_stops_when_its_counter_is_full` of `count.rs` has
  sheets whose values count 5 MB: with a limit of 1 MiB they count the limit and less than two values more.
  A selector list and a value become much larger than their text: `*,` is 2 bytes, and its selector is 98. Thus the
  parser makes an estimate from the tokens of a prelude or of a value before it parses them (`css::bytes`:
  `prelude_fits`, `value_fits`), and it stops if the estimate does not fit. The estimate of a value is not above
  the memory of the value, so it refuses no document that has room
  (`the_estimate_of_a_value_is_below_its_memory`). The rule set stops at the limit too.
  The declarations of a `style` attribute go away after the cascade of their element, so they do not count. One
  attribute needs no more than the limit of the document (`count::fits_alone`).
  - *A stop is a fact that stays.* The counter records each answer "true" of `count::full()`
    (`Counter::take_cut`), and a pass that counts its bytes ends (`meter::over`). The page reads the record after
    the parse of a sheet (`Core::parse_sheet`) and after the read of a style without a box (`Core::style_of`). It
    does not ask `count::full()` again in the place of the record. The reason: the parser stops in the block of a
    keyframe or of an `@position-try` rule, the rule parser of cssparser then drops the block because input is
    left, and the keyframe drops an important declaration. The values go out of the count, the counter has room,
    and the parser reads the rest of the sheet. Before this rule the page installed such a sheet: with 31 to 34 of
    44 limits, a document showed with an animation without its first keyframe or with a box at a wrong place, and
    the host got no event. A `style` attribute had the same defect when an important declaration of a sheet
    replaced the value at which the parser stopped: `getComputedStyle` of an element without a box gave a style
    without the declarations after the stop. So the rule for new code: a caller of a parser that can stop reads
    `take_cut` or runs in a meter. The parsers of the CSSOM (`insertRule`, `replaceSync`, `css/rule_text.rs`)
    run in a native function with no current counter, so they never stop.
- **A refused document has no parsed sheet.** A sheet that the parser cut has no reader, so the page drops the
  parsed form of each sheet of the document at once (`Core::drop_sheets`): the rules, the keyframes, the
  `@property` rules, the rule set of the document, the rule sets of its shadow trees, and the styles that the
  SVG store made with them. A refusal for another reason does the same (`Core::free_document`). Before this
  rule, a refusal freed the styles and kept the sheets, and the parser did not stop: a frame of another origin
  with a sheet above the limit stayed above the limit after its refusal, and the page then refused its own
  document too, for as long as the frame lived. With a limit of 1 MiB the page counted 18 322 bytes before the
  script of the frame and 3.0 to 3.6 MB after it. With the default limits, 10 `link` sheets with custom
  properties of 1 MiB in a foreign frame counted 335 608 156 bytes, and the page showed nothing. Now the page
  counts 10 665 bytes after the refusal in both cases, and the document of the page shows. The tests are
  `crates/gloria/tests/layout_sheets_refused.rs` and `layout_count_review4.rs`.
  - *The text stays.* The page does not keep a second copy of the text of a sheet. The text is the content of
    the `style` element, the rule texts of a script (`js/sheets.rs`: the sheet of a script, and the rules that a
    script gave to the sheet of an element or of an import), or the text of the file of a `link` element or of
    an `@import` rule (`page::SheetFile`). The file keeps its text also if the document must not read it (a file
    of another origin without a CORS check): before this rule the page dropped that text after the parse. So
    each sheet can be parsed again without the network.
  - *The text of a file is in the Blob budget.* A `SheetFile` owns a `Charge` of the Blob budget for the bytes of
    its text (`Core::sheet_file`; "The memory of messages and of Blob objects" below), and the foreign documents
    hold at most one half of that budget. The bytes of the response of a sheet count there while they arrive
    (`Load::copy`), and the text takes their place. A response without room stops: the page cancels the request,
    the sheet does not load, its `link` element gets an `error` event, the console log gets an error, and the
    resource timing has a failed load. The text is not in the layout count, because a refusal does not free it:
    the document needs it to come back. The text of a `style` element is in the heap of the engine, and the rule
    texts of a script are in the layout count, so no text counts two times. Before this rule no budget had the
    text of the files: a frame of another origin with 10 sheets of 30 MiB of comments made the process grow by
    338 MiB with no refusal. Now it keeps 4 of the files, and the process grows by 128 MiB. The test is
    `the_text_of_a_sheet_file_counts_in_the_blob_budget` of `crates/gloria/tests/layout_sheets_refused.rs`.
    The key by which the page finds the slot of a sheet again (`page::SheetKey`) shares the rule texts of a
    script. Before this rule it held one more copy of them, in no budget. The key of a `style` element that no
    script changed has one copy of the text of the element.
  - *The sheets of an SVG file are in the memory of the file.* A file can stay longer than the document whose pass
    reads it. Thus its sheets do not count for a document: the file has a counter of its own with a limit of
    32 MiB (`svg::sheet::MAX_PARSED_BYTES`), a sheet above it has no effect, and the bytes are a part of the
    image budget. If the rule set does not fit, no sheet of the file has an effect: a part of the rules would give a
    wrong picture. A drawing with an animation keeps its rule set, and it counts with the styles of the drawing. Before this rule a file with 0.8 MB of selectors `*` held 39 MB that no
    budget had, and its parse and its rule set needed 106 MB.
  - *The media queries of a slot are text.* A slot keeps the text of the `media` attribute and of the `@import` rules
    above the sheet, and each parse of the sheet parses them too (`MediaList::parse_all`). So a list counts with
    its sheet, and a refused document counts nothing for it. Before this rule the list of a `media` attribute had no
    count: 100 `style` elements with a list of 240 KB made the process grow by 537 MB.
  - *The font set has its rules without a count.* The faces keep their `@font-face` rules after the sheet went away,
    so that a font does not load again. `FontSet::release_rules` puts copies without a count in their place, with at
    most 64 KB for a document. A refusal drops the rules after that size.
  - *The slots stay.* A slot keeps its file, its imports, and the arguments of its parse (`page::SheetSource`).
    The sheet objects, the rule objects, and the rule texts of the scripts do not change: `document.styleSheets`,
    `cssRules`, `insertRule`, `deleteRule`, `adoptedStyleSheets`, and `CSS.registerProperty` work in a refused
    document as before, because their state is text. `getComputedStyle` gives no value, and a rectangle is zero.
  - *A new sheet waits.* While the document has no parsed sheet (`Core::sheets_out`), `Core::install_sheet`
    records the arguments and parses nothing. The loads of the `@import` rules of such a sheet start when the
    page parses it.
  - *The page parses the sheets again when it tries again.* The pass after the next change
    (`Core::restore_sheets`) parses each sheet that waits, in the order of the document, with the counter of the
    document. If the parser stops again, the document has no parsed sheet again and stays refused. So the work
    of one attempt is at most a parse up to the limit, and the count is at most the limit and one declaration.
  - *The room of a new sheet.* One function makes room before the parser reads the text of a sheet:
    `Core::make_room`, which `Core::install_sheet` calls for each new parsed form. These are all ways to a new
    form: the text of a `style` element in the document or in a shadow tree (also from the parser of the document
    and from `document.write`), its `media` attribute, the file of a `link` element or of an `@import` rule when
    its load ends, a `data:` URL, the rules that a script gave to a sheet of an element, of a `link`, or of an import
    (`insertRule`, `deleteRule`, a change of a rule object), and a sheet of `adoptedStyleSheets` of the document or
    of a shadow root (`replace`, `replaceSync`, a new list). The parse after a refusal (`Core::restore_sheets`) has
    no old form and no results. The function frees:
    - the parsed forms that the document does not have after the change, with the sheets that they import. `Core::collect`
      first reads the key of each sheet that the document has now. An old sheet whose key no element and no root has
      is in `Core::stale`. A `link` whose rules changed again adds the form of the older change, and an import with
      new rules adds the sheets that its old rules import. A form that another shadow tree uses stays;
    - the rule set of the document, and the rule set of each shadow tree, that has one of these forms, and the styles
      that the SVG store made;
    - the results of the layout, the kept box tree, and the styles that the page kept for the reads of a script.
      The pass that follows computes all styles, and it frees these results before its cascade.

    So this is the rule: *the parser has the room that the limit leaves beside the styles of the document, the
    display list that the page shows, the kept widths, and the parsed forms that the document has after the
    change.* The styles of the nodes and of the animator stay, with the values of the old sheet that they have:
    the pass reads them as the styles before the change, and it starts the transitions from them. They go away
    when the cascade gives each element its new style ("The room of a pass" below). No path parses a new form
    beside the old form of the same sheet or beside the results of the layout. The test
    `each_way_to_a_new_form_of_a_sheet_near_the_limit_gives_no_refusal` of `layout_count_review6.rs` has a document
    for each way, with a sheet of 300 KB and a limit of its count and 150 000 bytes.
    - *Before this rule* only `collect` of a pass made room, and only for a `style` element and a sheet of a script
      of the document. A script that read a sheet object in the task of the new text (`link.sheet`, the
      `styleSheet` of an import rule), a sheet of a shadow tree, a second change of the rules of a `link`, new rules
      of an import, and a `link` with a `data:` URL had the new form beside the old form and the results, and the
      page refused a document that fits.
    - *A native function makes room too.* The code of a task that reads a style, a rectangle, or the element at a
      point calls `Core::update_layout` first, and that pass makes the rule set and the layout again. A reader of
      `Core::rules` or of the fragment tree that does not call it gets no value until the pass, in the place of a
      value of the old sheet (`the_reads_after_a_read_of_a_sheet_object_get_the_new_sheet`).
    - *The form of the file of a `link` goes away.* A `link` whose rules a script changed has two slots: the slot of
      its file, and the slot with the rules of the script. No code reads the rules of the first one while the second
      one is there. So the page frees the parsed forms of the file and of the sheets that the file imports before it
      parses the first form with the rules of the script (`Core::rest_file`). The slot keeps the text of the file.
      A file of an import that arrives later is not parsed. A script can take its change back
      (`sheet.disabled = true`, and then `false`): the page parses the file and its imports again, without a request
      (`Core::wake_file`). Before this rule such a sheet was in the memory and in the count two times, and the first
      change of a `link` near the limit refused the document. The tests are in `crates/gloria/tests/layout_link_edits.rs`.
    - *An import gets the rules of its file again.* `disabled = false` of the sheet object of an `@import` rule takes the
      change of the script back: the page parses the file of the import again (`Core::undone_imports`), and it loads the
      sheets that this file imports. The rules that a script gave to such a sheet come back when its file arrives: the
      next pass reads the changes of the document again. Before this rule the import stayed without rules.
  - *A sheet that does not fit is a refusal.* If the parser stops, the page refuses the document, and the host
    gets the event. An older form of the page started such a document from nothing without a report. That start
    dropped the styles before the change: a change of a style in the same task started no transition, a
    transition that turned ran on to its old end, a kept `Animation` object said `running` in place of `idle`,
    and a script got a `layout-shift` entry. No state of the page goes away without a report now. Measured with
    the page of `layout_count_review5.rs` (it counts 1 661 547 bytes; a sheet counts 359 290 bytes, and the
    styles of 300 elements share all its values): with a limit of the count and 150 000 bytes, four changes of a
    sheet give no refusal, parse 4 sheets as a page with room does, and a script sees no difference. The page
    refuses the document only with a limit below the count of the document at rest.
  - *The counter knows the origin before the first parse.* `collect` tells the counter if the document is a
    foreign document, as `count_styles` does. The first `collect` of a document of a frame runs in the parse of
    the document, before its first pass, and a counter that does not know the origin has the half of the foreign
    documents. Without this, the parser stopped for a frame of the origin of the page whose sheet counts more
    than one half of the limit.
- **What a sheet counts.** The code is `crates/gloria/src/css/bytes.rs` and the `Tally` of `count.rs`.
  - *The rules.* A `Stylesheet` and a `RuleSet` each have a `count::Tally`: a number of bytes in the counter of
    the document. The parser adds the bytes of each rule when it makes the rule: the place in the list, the
    selectors, the declarations, the names, and the lists of the at-rules around it. The numbers go back when the
    sheet or the rule set goes away. A shared part (`Kept`: a media list, a scope, a container condition, the
    declarations of a keyframe) counts itself.
  - *The selectors.* The crate `selectors` makes them, so the code walks through each selector and adds the sizes of
    its components and of the lists in it (`bytes::list_bytes`). The names are atoms of `string_cache`, which many
    selectors share: a long name counts one time for each sheet.
  - *The rule set.* `RuleSet::new` adds the bytes of its index while it makes the index, and it stops at the limit.
    At the end the number becomes the exact one. The pass refuses the document if a new rule set did not fit.
  - *The test.* `crates/gloria/src/sheet_memory.rs` compares the count of approximately 65 kinds of sheets with the
    growth of a process, and it measures the largest memory of a parse with a limit. Each kind has a process of its
    own. `crates/gloria/tests/layout_sheet_rules.rs` does it for a page: `style`, `link`, `@import`, and a shadow tree.
  - *The memory of a parse.* The largest memory of a parse with a limit of 4 MiB is below 12 MiB for each kind. The
    vectors of the parser grow by a factor of 2, and the old block and the new one live at the same time.
  - *A value that the parser drops can refuse a document.* The estimate comes before the parse, so a very long value
    that is not valid, or a long condition of `@supports`, records a stop if its estimate does not fit.
  - *What does not count.* A native function parses with no current counter (`insertRule`, `CSS.supports`,
    `querySelector`), and it drops the result; the rules that stay are parsed again in `install_sheet`.
  - *The size of usual sheets.* `bootstrap.min.css` 5.3.3 (233 KB, 2540 rules, 7243 declarations) counts 2.9 MB with
    its rule set. A sheet of 337 KB with many shorthands (23 600 declarations) counts 8.7 MB. A host with a small
    limit must leave room for the sheets of its pages.
  - *Before this rule* the count had only the values that a style can share. The growth of the process for one sheet,
    with a growth of the count of 0: 200 000 rules `.a1{color:red}` (3.7 MB of text) made 196 MB; one rule with
    2 000 000 selectors `*` (4 MB) made 595 MB; `:is()` with 2 000 000 selectors (4 MB) made 213 MB; 2000 rules
    with 1000 shadows each (8 MB) made 237 MB. Nothing refused such a document.
- **The values that a script registers.** `CSS.registerProperty` and the keyframes of `animate()` are in the Blob
  budget (section 5), and a native function makes them with no current counter: they do not count two times.
- **A pass counts what it makes.** The meter is a value of the thread, as the stack limit is: the page starts it
  before a pass of the cascade or of the layout, and stops it after the pass. A box and a fragment add their
  bytes when the pass makes them (`LayoutBox::new`, `Fragment::new`) and subtract them when the pass drops them
  (`Drop`). The limit of a pass is the room that the budget has, and a style that the pass makes takes its
  bytes away from that room (`meter::style_made`). At the end of a layout pass the tables are gone, and the
  number of the meter is the bytes of the results and of the box tree that the page keeps (section 6, "The box
  tree between passes"): the document owns `Charge` values of that size. A frame of an animation runs in a
  meter too (`Animator::tick`), so it stops when its styles do not fit.
- **The largest value.** The largest value of the budget is the largest count that the page kept. An allocation
  above the limit does not change it: the pass that made the allocation stops, and the page refuses the
  document.
- **Equal lists are one list.** A new style of an element takes the object of each list, text, map, and group
  that is equal to the one of the old style of its slot (`ComputedStyle::keep_lists`). Without it, each frame of
  an animation and each pass of the cascade would give an element its own copy of a value that its children
  share with the old style. This rule is for the memory only; the count is correct without it.
  A pass for all elements does not use the rule: each element gets a new style, and a child takes the lists of
  the new style of its parent. An old list has the values of the sheet that made it. With the rule in such a
  pass, the styles kept the texts of a sheet after a new text took its place, and the new sheet had an equal
  text for each of them: 359 290 bytes two times in the page of `layout_count_review5.rs`, until the page made
  the styles from nothing.
- **The room of a pass.** A new style of an element exists while the slot has the old style, because the transitions
  start from the old style. So a pass needs room for the styles of the changed elements a second time. It does not
  need the old results of the layout: they go away when the room is needed.
  - *A pass for all elements* drops the fragment tree and the box tree before its cascade. Layout runs after it.
  - *A pass for a part of the document* (`Core::restyle_roots`) keeps the two trees, because layout often does not run
    after it. The pass gives them to the meter (`meter::with_spare`). When a new style does not fit, the meter frees
    them one time, and layout runs after the pass, as for a pass for all elements. If each style fits, the pass takes
    the trees back.
  - *A layout pass that updates the kept box tree* makes the new boxes of the changed elements while their old boxes
    live (`tree::update`). If the pass does not fit, it drops the tree and the kept widths, and it runs one time more
    with a new tree. The page refuses the document only if that pass does not fit.

  A pass with room does the same work as before, and a script sees no difference. A document near the limit does more
  work for a change: a layout after the cascade, and at most one layout more.
  Measured as the limit that a run needs, in percent of the largest count of the document after a frame, with 50 and
  400 items of 6 elements:

  | Change | Before | Now |
  |---|---|---|
  | A custom property of the root element | 129 % | 102 % |
  | The font size of the root element | 124 % | 102 % |
  | A class of the body that changes each item | 132 % | 111 % |
  | One element of four is new | 108 % | 102 % |
  | All elements are new | 147 % | 102 % |

  The step of the measurement is 2 %. The tests are in `crates/gloria/tests/layout_update_room.rs`. A frame of an
  animation (`Core::frame_room`) does not free the trees.
- **A collection before a refusal.** An animation that a script canceled, or that ended, lives while its object
  lives, and the engine frees an object without a reference only in a collection. Its keyframes and values are
  in the count. When a pass does not fit and the animator has such an animation (`Animator::has_garbage`), the
  page refuses the document without a report, `Page::pump` collects the heap between two stages
  (`Page::collect_for_layout`), and the pass runs again. The host gets the event only if that pass does not fit.
  The page does not collect two times for one pass.
- **Above the limit the pass stops.** `meter::over()` is true from then on. The cascade makes no more styles,
  the tree builder makes no more boxes, `layout_box` makes an empty fragment, and the inline layout makes no
  more units and no more lines. So the rest of the pass needs little time and little memory. The display list
  has the same rule: the builder counts its items at each fragment and at each row of background tiles
  (`Builder::full`), and it stops.
- **One tree at a time.** The page drops the old fragment tree before a pass of the cascade for the full
  document and before each layout pass. Before this rule, the peak was two times the results.
- **The document above the limit shows nothing.** The page drops the results of the pass. The document has no
  fragment tree: its display list is empty, each node has no box, and a script reads zero for each rectangle.
  Each node loses its style and the styles of its pseudo-elements, and the animator loses its kept styles
  (`dom::forget_styles`, `Animator::forget_styles`). The parsed sheets go away too ("A refused document has no
  parsed sheet" above). `Core::free_document` is the one function that frees what a document counts: in the
  tests, a refused document counts 0 bytes. The count does not need the rule for the styles. It is there because the
  document shows nothing, so its styles have no reader, and their bytes are room that the other documents of
  the page can use. A node that leaves the document loses its style for the same reason (`dom::set_tree_flags`):
  no code reads it, and a script can keep the node for a long time. A document that leaves its frame (the
  `iframe` element left its document, or the frame got another document) loses the styles of its nodes at once
  too (`Page::unload_frame`, `install_frame_document`): the engine frees its nodes only in a collection, a script
  can keep the document, and an effect of another document can keep one of its nodes. Before this rule, a page
  that showed one frame after the other had 44 refusals in 60 rounds with a limit of 3/2 of its count with one
  frame. The text search of the host reads the
  styles (section 12, "The text search"), so it finds no text in such a document.
  The console log gets an error line, and the host gets `PageEvent::OutOfMemory { url }` with the URL of the
  document. The event comes one time when the state starts, not for each pass. The scripts continue: the heap
  is not full.
- **A read of a style without a box.** The styles that the page makes for a script (`Core::style_of`; section 5)
  count themselves, and no pass is active then. If the budget is above its limit after a read, the page drops the
  styles that it kept for the earlier reads and makes the style one time more. If the budget is above its limit
  again, the read gives no value, and the next pass refuses the document, so the host gets the event. Before this
  rule such a read gave the empty string without an event.
- **The page tries again after a change.** A change of the document, of a style sheet, or of the viewport
  starts a new pass in the next `Page::pump`. That pass parses the sheets again and computes all styles. If the
  document fits, the page shows it. A refused document has no rule set that says which changes need new styles,
  so each change of the tree, of an attribute, or of a state starts the pass. A script that reads the layout in
  the same task gets no new pass: a loop that adds elements and reads `offsetHeight` would start a pass of the
  size of the limit for each read. Without a change, a frame parses nothing and computes nothing: the test
  `a_refused_document_parses_no_sheet_in_a_frame_without_a_change` counts 0 parses in 300 frames of a refused
  document with timers and an animation of CSS (`work::sheets`), and at most 5 parses for 50 changes in one
  task.
  - *More room starts an attempt.* The page records the room that the budget had for the document at a refusal
    (`Core::room_without`: the room, and the bytes that the document counted at that moment). Each `Page::pump`
    starts an attempt for a refused document if the room is larger now (`Core::retry_fits` in `animate::sample`):
    the host set a larger limit, or another document of the page gave memory back. An attempt that does not fit
    records its room, so the next attempt needs more room than that. Before this rule only a document with a
    running animation came back: a document without one stayed empty after `Page::set_layout_limit` with a larger
    number, until its next change (30 of 30 frames in the tests
    `a_refused_document_without_an_animation_comes_back_after_...` of `layout_count_review6.rs`; 1 and 2 frames now).
  - *A frame of an animation tries again only with more room.* A frame that can change a style of a refused
    document starts no attempt of its own. The document is the same, so
    an attempt with the same room does not fit. Before this rule, a document with an animation and a limit of 0
    to 750 bytes above its count at rest fitted when the page made it from nothing, and it did not fit in the
    next frame, which makes a new style while the slot has the old one. The page showed and refused it in turns:
    58 events in 100 frames, and a parse of each sheet for each turn. Now the host gets one event, and the
    frames parse nothing. A change of the tree, of a sheet, or of the viewport starts an attempt as before; if the
    document then fits only between two frames, the next frame refuses it again, with a new event for that change.
- **The foreign documents hold at most one half** (`frames::foreign_core`), as for the other budgets. A frame
  of another origin above its half shows nothing, and the document of the page keeps its layout.
  The document that makes the value that does not fit is the document that the page refuses
  (`Budget::is_over`): a foreign document, if the foreign documents together hold more than one half or the page
  holds more than the limit; a document of the origin of the page, if the page holds more than the limit. The
  refusal frees what that document counts, at once for a sheet and in the same pass for styles and results. So
  after each parse and each pass the foreign documents hold at most one half, the other foreign documents keep
  what they have, and the documents of the origin of the page have at least the other half. A document of the
  origin of the page is refused only if these documents together need more than the limit less the bytes of the
  foreign documents. The documents of the origin of the page share their part without a rule: a frame of that
  origin can take the room of the document of the page.
- **The copies of a display list.** The list of a frame is in the list of each frame around it, and the frame
  of the parent keeps one more copy. A document that has `d` frames around it counts its own items
  `2 * d + 1` times, and no document counts the items of another document (`paint::build::build_within`).
  Thus a foreign frame pays for all copies of its items.
- **The heap has a part of the styles too.** `dom::Node::owned_bytes` counts the style of a node divided by the
  number of the owners of the style object. The cascade does not ask the heap: the heap count has the garbage
  between two collections, and a page with much garbage would lose its layout. The cascade of a foreign
  document is the exception: its styles must fit in the part of the heap of the foreign documents
  ("The heap limit", "The part of the foreign documents").
- **The default comes from a measurement.** The largest value of `Page::layout_memory` in the acceptance run (`docs/acceptance.md`; 40 pages at two
  widths) is 107 MiB (mdn-article); the next is 20 MiB (wikipedia-article), and a login page has 0.1 MiB to
  6 MiB. The default is 2.4 times the largest value. The times of `update_time` (`docs/performance.md`) did
  not change: the differences between the medians of five runs before and after are below the differences
  between two runs.

What the count does not have, and why the resident memory is above the sum of the limits:

- The count is an estimate from the sizes of the types. The system allocator rounds up (a computed style: 2128
  bytes to 2560 on macOS, before the groups of a style), keeps free blocks, and a list keeps room for elements that it does not have.
- The lists of the cascade for one element (the declarations that match), and the lists of the layout for one
  container (the flex items, the tracks of a grid, the cells of a table). Their size follows the number of
  the children, which the boxes bound.
- The old and the new style of each element that a partial pass of the cascade changes, until the fragment
  tree gets the new styles.
- The segments of one part of a text (`inline::TEXT_PART`, 64 KiB) before they become units.
- The display items of the text controls and of the list of a `select`.
- The images and the drawings of SVG (`Page::set_image_limit`), and the
  bitmaps of the canvases (`Page::set_canvas_limit`).
- The names and the URLs that the slot of an imported sheet keeps, and the parsed sheets of a native function ("What
  a sheet counts" above).
- The exact size of the curves of `offset-path`. The layout gives the box of a shape after the count of the value, so the
  value counts the largest number of bytes that its lines can have (`Line::most_bytes` of `style/motion.rs`). For
  `polygon()` and for lines this is the memory. A curve has 8 to 32 parts and counts 32, so a value with small curves counts
  up to 2.5 times its memory. Before this rule the count was 9 times the bytes of the list of the shape: 3.4 times the
  memory of a polygon, one third of the memory of a list of arcs, and 0 for `circle()`, `ellipse()`, `inset()`, and a box,
  which have up to 2.9 KB of lines.

**Measured.** `gloria-ref --heap-limit 256 --layout-limit 256`, 480 x 800, macOS, the largest resident memory
of the process (`/usr/bin/time -l`). Each script runs a loop without an end, so the first limit ends it.
"Before" is the commit before this limit, with `--heap-limit 256`.

| The script, in a loop without an end | Before, MiB | After, MiB |
|---|---|---|
| `innerHTML` with 500 `p` elements for each new `div` | 3572 | 636 |
| `appendChild` of `p` elements with text | 3611 | 635 |
| `cloneNode(true)` of a `div` with 500 `p` elements | 3469 | 636 |
| `div` elements without content | 2721 | 632 |
| `p` elements with `::before` and `::after` | 12832 | 629 |
| List items with markers | 5042 | 640 |
| `span` elements in one block | 3510 | 639 |
| `span` elements, one in the other | 3434 | 636 |
| One text node that the script makes two times longer | 2952 | 383 |
| The same, one word, with `overflow-wrap: anywhere` (the script ends with a RangeError) | 6011 | 205 |
| `textContent` of one `p` that the script makes two times longer | 1515 | 383 |
| Tables with 20 rows of 50 cells | 3665 | 638 |
| Tables with one row of 1000 cells | 3672 | 636 |
| Grid containers with items | 3683 | 638 |
| Flex containers with items | 3682 | 635 |
| Flex containers, one in the other | 3803 | 635 |
| `input` elements | 6634 | 630 |
| `img` elements | 2029 | 642 |
| `svg` elements | 2065 | 634 |
| `svg` elements with a large size | 1989 | 753 |
| `canvas` elements | 2877 | 631 |
| Elements with shadow trees | 2353 | 629 |
| `p` elements in a frame of another origin (`sandbox`) | 3502 | 470 |
| `p` elements in a frame of the same origin | 3483 | 634 |
| Documents of `DOMParser` (they have no layout) | 299 | 299 |
| `p` elements, and a read of `offsetHeight` after each 500 | 2294 | 744 |
| 2000 `p` elements in each task of a timer | 2654 | 685 |
| Boxes with a background of tiles of 1 pixel | 92477 | 680 |
| `p` elements, and a rule with 2000 shadows for the box and for the text | 133732 | 571 |
| `p` elements with a custom property, and 200 000 characters in a custom property of the root | 88919 | 576 |
| `p` elements, and a rule with 200 000 characters in `font-family` | 66082 | 730 |
| `p` elements, and a rule with a `data:` URL of 200 000 characters in `background-image` | no end in 240 s | 575 |
| `p` elements, and a rule with 200 000 characters in `content` of `::before` | no end in 240 s | 741 |

In each row of the column "After" but two, the host got `PageEvent::OutOfMemory`. The row of the long word ends
with a RangeError for the string. The row of the timer has a heap peak of 284 MiB: the limit of the heap is
soft between two tasks. The process starts at 135 MiB for an empty page with the fonts of the system, and the
heap at its limit holds 256 MiB, so the layout and the allocator have the rest. A loop that puts each new
`div` into the last `div` has no row: the time for each `appendChild` grows with the depth, and the process
had 79 MiB after 40 seconds.

### Frames (`<iframe>`)

The code is `frames.rs`, `js/frames.rs`, and the parts of `page.rs`, `navigate.rs`, and `dom.rs` that this section
names. The tests are `tests/frames.rs` (the behavior), `tests/frames_security.rs` (each way to bring a document of
another origin into a frame), and `tests/frames_cross_origin.rs` (the attacks on a frame of another origin).

**The security rule.** A page has one engine and one heap. Each frame has its own realm and its own document in
that heap (`Vm::create_realm`). The engine has no check at an object operation: a script that holds an object of
another realm can do each operation on it. Thus the rule is: **a script gets an object of another document only
if the two documents have the same origin.** The native functions of the bindings enforce the rule. The script of
the bindings (`prelude.js` and the other files of a realm) is not a part of the barrier: a script of the page can
change the built-in objects that it uses.

Each document has an origin (`page::DocOrigin`, in `Core.origin`): the scheme, the host, and the port of its URL,
or an opaque origin. An opaque origin is the same as no other origin. `srcdoc` and the first `about:blank`
document take the origin of the document that has the `iframe` element. An `about:` document that a navigation
makes takes the origin of the document that asked for the navigation (`Page::about_asker`): the document of
the element for `src`, the document of the script for `location`, a link, a form, and `window.open`. Its
history entry keeps that origin (`HistoryEntry::about_origin`), and a traversal to the entry makes a document
of that origin. Thus a document of another origin cannot make a document with the origin of the document
around its frame. A `sandbox` attribute without `allow-same-origin` gives a new opaque origin.

Two functions make the decisions (`frames.rs`):

- `frames::can_read(vm, id)`: true if the document that runs has the origin of the document of the frame `id`.
- `frames::frame_window(vm, id)`: the window of a frame for the script that runs. It is the one function that
  gives a window to a script. If `can_read` is true, the result is the global object of the document. If not,
  the result is the **cross-origin window** of the frame: an object of the realm of the reader (`js/cross.js`)
  that knows only the id of the frame. No object of the other document is in it or behind it. A document that
  the page unloaded gets nothing.

Each path between two documents uses them:

| The path | What a document of another origin gets |
|---|---|
| `iframe.contentWindow`, `window[i]`, `frames`, `parent`, `top`, `window.open(url, name)`, `MessageEvent.source` | the cross-origin window (`frame_window`) |
| `iframe.contentDocument`, `getSVGDocument` | `null` |
| `window.frameElement` | `null` |
| A property of the window with the `name` of a frame | the element or the window that `frame_window` gives; a name on a cross-origin window throws |
| `postMessage` | the sender makes the text of the structured clone, and the receiver makes its own objects from the text |
| An error that a script of the other document throws | nothing: each task runs in one realm, and `ScriptError`, `onerror`, and `unhandledrejection` go to the realm of the script |
| `Function.prototype.caller`, `arguments.callee`, `error.stack` | no function of the other realm calls a function of this realm; script text without a file has the URL of its own document as its name |
| Module files, import maps | each document has its own table (`AllModuleFiles`) |
| `blob:` URLs | only a document of the origin that made the URL reads it |
| `BroadcastChannel` | nothing: a message goes only to the channels of the origin of the sender (section 9, "BroadcastChannel") |
| `WebSocket`, `EventSource` | the `Origin` header and the cookies of the document of the frame; the connection closes with the document (section 9, "WebSocket and EventSource") |
| `indexedDB` | the key is the origin of the document; an opaque origin gets a `SecurityError` (section 9, "IndexedDB") |
| `navigator.locks`, `navigator.storage` | the same key: a document of another origin does not see the locks and the sizes of this one (section 9, "Web Locks, the storage manager, and the permissions") |
| `localStorage`, `sessionStorage` | the key is the origin of the document; a document with an opaque origin has a store of its own that the page does not save. This is also true for the document of the page (a `data:` URL, for example): its store goes away at the next navigation. The documents of local files share one store |
| Cookies | the URL of the document; a frame of another site is a cross-site context for `SameSite` |
| `fetch`, `XMLHttpRequest`, the `Referer` and `Origin` headers | the origin and the URL of the document of the frame |
| Pointer and key events, the focus, the selection, hit tests | an event goes to one document; the document around a frame sees the `iframe` element only |

**The cross-origin window.** A script of another origin can read `window`, `self`, `frames`, `location`,
`closed`, `length`, `top`, `parent`, `opener` (always `null`), and the child frames by index. It can call
`postMessage`, `close`, `focus`, and `blur` (the last three do nothing). It can set `location` and
`location.href`, and it can call `location.replace`. Each other operation throws a `SecurityError`
`DOMException` of the realm of the reader. The prototype is `null`. The functions and the accessors are
functions of the realm of the reader. The native functions behind it (`$.xInfo`, `$.xWindow`, `$.xPost`,
`$.xNavigate` in `js/frames.rs`) take the id of a frame; each of them is safe for each caller and each id.

**Messages across origins.** `postMessage` to a cross-origin window puts a `CrossMessage` (the text, the origin
of the sender, and the target origin) into `Core.messages`. `Page::pump` gives each message to the realm of the
receiver in a task of its own (`Page::deliver_messages`). The page compares the target origin with the origin of
the document that the frame shows at that time. `event.origin` comes from `Core.origin` of the sender, and
`event.source` comes from `frame_window`: a script cannot forge the two. At most 1024 messages wait, and a
message has at most 16 MiB; the page drops the others and writes a warning. A message that waits is in the budget
of the page for the messages ("The memory of messages and of Blob objects" below): the page drops a message that
does not fit, with the same warning. An `ArrayBuffer` of the transfer list
is detached in the sender. A `MessagePort` cannot go to another origin: `postMessage` throws a `DataCloneError`.

**Which documents a frame loads.** `Core::frame_url_allowed` (`frames.rs`) is the one function that decides if a
frame may load a URL. It allows `about:blank`, `about:srcdoc`, and a `data:`, `blob:`, `http:`, or `https:` URL. It refuses each
other URL: `file:`, `about:` with another path, and a URL that does not parse. Each way to give
a frame a document goes through it:

| The way | The place of the check |
|---|---|
| The attribute `src`, also when a script changes it | `Page::load_frame`, before the frame gets a realm |
| `location`, a link, a form, `window.open(url, name)`, a `target`, a refresh | `Page::navigate_with`, before the request |
| `location` of a cross-origin window | `Page::navigate_other`, then `Page::navigate_with` |
| A redirect that the page follows | `Page::document_event`, before the next request |
| A redirect that the host followed (the response has another URL) | `Page::document_event`; the document gets the origin of the URL of the response |
| `history.pushState` in a frame | the prelude compares the origin; `js/state.rs` calls `Core::url_has_own_origin` |
| Each new document of a frame | `Page::commit` calls the check one more time |

**The documents of `data:` and `blob:` URLs** (tests: `crates/gloria/tests/local_urls.rs`).

- The document of a `data:` URL has an opaque origin.
- The document of a `blob:` URL has the origin of the document that asked, and that document must have the origin of the
  document that made the URL (`Core::blob_of`). It is in a secure context if that document is in one. `document.cookie`
  is empty, the requests have cookies and no `Referer`, and `history.replaceState` changes only the fragment.
- The two documents have a copy of the policies of the document that asked, and `frame-src` must permit the URL.
- The sandbox of the frame gives the two an opaque origin.
- The session history keeps the origin (`HistoryEntry::about_origin`), so a step back shows a `blob:` document again.

A navigation that a rule refuses unloads the frame: the old document goes away, and the frame shows nothing.
The page writes a warning to the console log, emits `PageEvent::FrameBlocked { url, reason }`, and dispatches a
`load` event at the `iframe` element, so that a script cannot tell why the frame is empty. `contentWindow` and
`contentDocument` of such a frame are `null`, and the window of the parent has no property for it. The reasons:

| `reason` | The cause |
|---|---|
| `the URL of the document does not parse` | `frame_url_allowed` |
| `a frame does not show a document with this scheme` | `frame_url_allowed`: `file:` and the others |
| `no document of this origin has the blob: URL` | `Page::navigate_with`: a script revoked the URL, or a document of another origin asked |
| `a response cannot send a frame to a document without a response` | a redirect to a `data:` or a `blob:` URL |
| `the frame has too many frames around it` | the depth limit, 8 (`MAX_FRAME_DEPTH`) |
| `the page has too many frames` | the limit for one page: 32 (`DEFAULT_FRAMES`), or the number that the host set (`Page::set_frame_limit`, at most 256). The frames that foreign documents make (`frames::foreign_document`) are at most one half of the limit |
| `the frame would show the document of a frame around it` | a frame whose URL is the URL of one of its ancestors |
| `the X-Frame-Options header of the response forbids the frame` | `DENY`, or a value that the page does not know |
| `the X-Frame-Options header of the response permits only a frame in a document of its origin` | `SAMEORIGIN`, and one of the documents around the frame has another origin |
| `the frame-ancestors directive of the response forbids the frame` | `Content-Security-Policy`: one of the documents around the frame is not in the source list |
| `the Content Security Policy of the document around the frame does not permit it` | `frame-src`, `child-src`, or `default-src` of the document around the frame |
| `a document that came with HTTPS does not load content with HTTP (mixed content)` | the URL of the frame, or the URL of a redirect, has no TLS ("The security policies") |
| `the sandbox attribute of the frame does not allow a new view` | `window.open` in a document without `allow-popups` (`Page::hand_to_host`). The frame keeps its document; `url` is the URL of the new view |
| `a new view of a sandboxed frame must keep the sandbox, and the page cannot give the sandbox to the host` | `window.open` in a document with `allow-popups` and without `allow-popups-to-escape-sandbox` (`Page::hand_to_host`). The frame keeps its document; `url` is the URL of the new view |
| `the sandbox attribute of the frame does not allow a URL for another program` | a navigation of a frame to a scheme that the page does not load (`tel:`, the scheme of an application), from a sandboxed document without the tokens of the custom protocols (`Page::hand_to_host`). The frame keeps its document |

**Who navigates which frame** (`Page::may_navigate`). A document navigates its own frame and each frame in it.
It navigates another frame only if it has the origin of the document of that frame or of the document around
that frame. It navigates the top frame if it has the origin of the page, or if the user did an action in the
frame not more than 5 seconds before (`ACTIVATION_MS`; a pointer event or a key event that the page routed into
the frame). A refused navigation is a warning in the console log; the frames stay as they are. A `javascript:`
URL for the window of another origin does not run.

**A navigation that waits** (`page::Later`, `Page::run_later`). A navigation to a `javascript:`, `about:`, or
`data:` URL, and each navigation of another frame, waits until the page handles no event. The record names the
frame, and it names the document that asked (`page::Asker`: the id of the document, its origin, and its URL).
The frame can show another document when the navigation runs. Thus:

- A document that went away navigates nothing: a navigation that a document asked for in its own frame runs
  only if the frame still shows that document.
- The script of a `javascript:` URL runs only if the document of the frame has the origin of the document that
  asked. If a script gives the URL to the `Location` object or to the `open` function of another window, the policies of the
  document of that script must permit it too (`policy::caller_permits_url`).
- The request of the navigation is a request of the document that asked (`Page::nav_initiator`): the `Referer`
  header, the `Origin` header, and the `SameSite` rule for the cookies use the URL of that document. A frame of
  another site that navigates the top frame sends a cross-site request. The URL of an `about:` document for
  this is the URL that gives its origin, not its base URL: a `base` element sets the base URL to each URL.

**The URL of a document and the session history.** The cookies, the storage, and the requests of a document
use its URL (`Core::origin_url`). Thus each change of the URL keeps the origin: `history.pushState` (the native
function checks it for each frame), a navigation to a fragment, and a traversal in one document
(`Page::traverse` checks it). `Page::commit` changes the session history before the first script of the new
document runs. If not, a script of the parser that calls `history.back()` acts on the entries of the old
document, and the new document gets the URL and the state of an entry of the old document.

**The joint session history.** The top frame and its frames have one list of steps (HTML Standard, section 7.4.1;
`crates/gloria/src/joint.rs`; tests: `crates/gloria/tests/joint_history.rs`). Each frame keeps its own entries
(`NavState::entries`), and each entry has a step (`HistoryEntry::step`). The entry of a frame for a step is its
newest entry that is not newer than the step. The current step is the newest step of the current entries.

- A new entry of a frame (a navigation, `history.pushState`, a navigation to a fragment) removes the entries of all
  frames after the current step (`Page::clear_forward`), and it gets the next step. A replacement keeps the step.
  The first entry of a frame gets the current step: a new frame adds no step.
- `history.length` in each document is the number of steps (`Page::joint_place`; `Core::history_length`). A
  `pushState` changes it in the call. `navigation.entries()` stays the list of the frame, with only the entries of the
  origin of the document.
- `history.back()`, `forward()`, and `go()` in any document, `navigation.traverseTo()`, and `Page::go_back` and
  `go_forward` of the host go to a step (`Page::apply_step`). Each frame goes to its entry for the step, the top frame
  first. A frame in a frame that gets another document is not changed: it goes away with the old document.
- A frame with the `sandbox` attribute changes only its own entries, the entries of its frames, and the entries of
  the top frame if the attribute permits a navigation of the top frame (HTML Standard, "allowed by sandboxing to
  navigate"). Otherwise the traversal does nothing. There is no check of the origin: a document of another origin
  changes the entries of other documents with `history.back()`, as in the standard and in Chrome. It gets no URL and
  no state of them.
- A frame that goes away with its `iframe` element takes its steps away (HTML Standard, "destroy a child
  navigable"). Chrome keeps the steps, and a traversal to them changes nothing.
- The frames of a document that goes away keep their entries in the current entry of the document
  (`HistoryEntry::saved`, `Page::saved`; `Page::save_children` in `Page::commit`). A traversal back to the document
  gives each new frame the entries of the frame with the same name (`navigate::FrameName`), and the frame loads its
  entry for the step of the traversal (`Page::restore_frame`). The HTML Standard has no way yet to find the frame of a
  nested history in a new document. The name is the way of Chrome: the `name` attribute of the element when it got its
  frame, if no other frame of the document has that name, or else the place of the frame in the frames that the
  document made. A frame that a script made has no name: it keeps no entries, and it gets none, because a script can
  make it at another place the next time (tests: `crates/gloria/tests/joint_history.rs`). A frame whose entry is an `about:` document loads its `src`. A reload and a replacement
  of the document show the frames from the start; their steps go away (Chrome keeps the steps). If a redirect gives
  the entry a document of another origin, the frames of that document get no saved entries (`HistoryEntry::enter`).
  The URLs of the saved entries have at most 8 MiB together (`joint::MAX_SAVED_TEXT_BYTES`); above that the oldest
  saved entries go away.

More rules:

- `Core::origin_url` gives the URL for the cookies, the storage, `fetch`, and the module requests of a document
  that has no URL of its own origin (`about:blank`, `srcdoc`, a sandboxed document).
- `document.domain` has a getter only. An assignment does nothing (it throws in strict mode). No script can
  change an origin.
- A `javascript:` URL in `src` does not run. The frame shows `about:blank`, and the log gets a warning.
- `sandbox` (`page::Sandbox`; `HTMLIFrameElement.sandbox` is a `DOMTokenList`). Without `allow-same-origin` the
  document has an opaque origin. Without `allow-scripts` the page runs no script of the document: no `script`
  element, no event handler attribute, and no `javascript:` URL. The page enforces `allow-forms`,
  `allow-modals` (also for the question of `beforeunload`), `allow-popups`, `allow-popups-to-escape-sandbox`,
  `allow-top-navigation`, `allow-top-navigation-by-user-activation`, and `allow-downloads`. A sandboxed document navigates only its
  own frame, the frames in it, and, with a token, the top frame. The frames in the frame get the same limits.
  `frames::frame_sandbox` is the one function that gives the flags of a new document of a frame: the attribute
  that the element has when the document comes, with the flags of the document around the frame. Each path that
  installs a document calls it: a change of `src` or `srcdoc`, `location`, a `target`, and a reload.
  Without `allow-scripts` the document also does not refresh (`meta http-equiv=refresh` and the `Refresh` header;
  the "sandboxed automatic features" flag). A refresh never runs a `javascript:` URL.
  `Page::hand_to_host` is the one function that gives a URL to the host (`PageEvent::OpenUrlRequest`), and it
  checks the sandbox of the document that asks. A new view (`window.open`) needs `allow-popups` and
  `allow-popups-to-escape-sandbox`: the host cannot give the sandbox to the new view. A URL of another scheme from
  a frame (HTML Standard, "hand-off to external software") needs `allow-popups`, `allow-top-navigation`,
  `allow-top-navigation-to-custom-protocols`, or `allow-top-navigation-by-user-activation` with an action of the
  user; a navigation of the top frame passed `Page::may_navigate` first. For a navigation of another frame the
  document that asks is the current document (`Page::navigate_other`). For `window.open` it is the entry document:
  the realm of the code that called the function of the bindings (`Vm::cross_realm_caller`), so `parent.open()`
  in a sandboxed frame has the sandbox of the frame. The other tokens are parsed and not used. A document with `allow-scripts` and `allow-same-origin` reaches the
  window of its parent of the same origin, so the other limits do not hold against it; the HTML Standard has
  the same warning.
- `X-Frame-Options` and `frame-ancestors` of `Content-Security-Policy` (`navigate::frame_forbidden`) look at each
  document around the frame (`Page::ancestor_origin_urls`). `frame-ancestors` is used in place of
  `X-Frame-Options`. "The security policies" has the sources and the other directives; `frame-src` of the document
  around the frame decides about each URL of the frame.
- A frame whose URL is the URL of one of its ancestors does not load.
- `Page::frame_stats` counts the frames, the realms, the nodes, and the timers. The time to make frames grows
  in proportion to their number: 14 ms for each frame, 0.45 s for the default of 32 frames and 3.5 s for 256 frames (a release build on the machine of
  the measurement). With `GLORIA_GC_STRESS` the time grows with the square of the number, so a test of the
  limit sets a small limit (`Page::set_frame_limit`).
- The process is the second barrier: the host runs Gloria in a process of its own. All origins of a page are in
  one address space, so the rule above does not stop an attack that reads memory through a timing side channel.

**The structure.**

- `dom::DomState` has an entry for each realm (`FrameEntry`: the document node, the bindings, and the `FrameCore`).
  The engine calls `RealmHooks::entered` when the realm changes (also when a function of one frame calls a
  function of another frame), and the hook swaps the entry. Thus `DomTree::document()` and `js::core` always give
  the document of the realm that runs.
- `page::FrameCore` has the state of one document: the URL, the phase of the load, the scripts, the style sheets,
  the results of style and layout, the scroll position, the timers, and the requests. The macro `frame_core!`
  declares it and the function that swaps it with the fields of `Core`.
- `Core.frames` is the list of the frames (`FrameRec`). The frame 0 is the page. `Page::in_frame(id, f)` runs a
  function of `Page` for the document of a frame: the load, the pump stages, style, layout, and the default
  actions are the same code for each document.
- A navigation of a frame makes a new realm and a new document. The old `FrameCore` is marked `dead`: the native
  functions of an old window do nothing (no timer, no request, no navigation). A full GC frees the old realm
  and its nodes when no script holds an object of it (`Page::frame_stats` counts the realms and the nodes).
- The page of a new document still gets a new engine. All frames go away with the old engine.
- The frames share the joint session history of the page (see "The joint session history" above).

**The load.** `src` starts a document request with the frame as the initiator, the cookies of the URL of the
document, and the URL of the parent as the referrer (only the origin, if the frame has another origin). `srcdoc` parses its text with the URL `about:srcdoc`. A frame without `src`
gets an empty document at once. The `load` event of the `iframe` element comes after the `load` event of the
window of the frame, and the `load` event of the parent waits for each frame. The host gets the navigation events
of the page only; an event of a frame that the host gets is `FrameBlocked`, `ScriptError`, `StorageChanged`,
`OpenUrlRequest`, `UnsupportedEncoding`, or `ValidationFailed`.

**Scripts.** `contentWindow`, `contentDocument`, `window[i]`, `window.frames`, a property with the `name` of the
frame, `length`, `parent`, `top`, `frameElement`, and `self`. `window.postMessage` makes the message again in the
realm of the target; `event.source` is the window of the caller, `event.origin` is its origin, and a
`targetOrigin` that is not the origin of the target drops the message. Between two origins these give the
cross-origin window, `null`, or a message as text (see the rule above).

**Targets.** `target` and `formtarget` with the name of a frame, `_self`, `_parent`, or `_top` navigate that
frame (`Page::navigate_target`). A name that no frame has, and `_blank`, navigate the frame of the link.
`window.open(url, name)` with the name of a frame navigates the frame and returns its window.

**Layout, paint, and input.**

- The `iframe` box is a replaced box of 300 by 150 CSS pixels or of its attributes and its CSS size. Its content
  box is the viewport of the child document. A change of the box is a `resize` in the frame. If a listener of that event
  changes the document around the frame, `Page::update` makes its layout again (at most 3 times).
- The display list has no new item. The builder of the parent emits `PushClip` (the content box), `PushTransform`
  (the place of the box), the items of the child, `PopTransform`, and `PopClip`. The canvas of a child is
  transparent if its root element and its `body` have no background.
- `Page::route_event` sends a pointer event into the frame under the point and a key event into the frame with
  the focus. A wheel event that the frame does not use scrolls the parent. `Tab` goes through the elements of a
  frame at the place of its `iframe` element. `Page::text_input_state` gives the rectangle in the viewport of
  the page.

**Not implemented.**

- A window proxy for a document of the same origin. `contentWindow` is then the global object of the document.
  After a navigation of the frame it is another object, and the old object stays the window of the old document.
- One identity for a cross-origin window. Each realm has its own object for the window of a frame. Thus two
  documents of one origin get two objects for the same window of another origin, and the two are not `===`.
- A `MessagePort` in a message to a window of another origin. A name of a frame as a property of a cross-origin
  window (it throws). The `storage` event.
- A frame with a `file:` document. `document.contentType` of a frame with a text file (it is `text/html`).
- The content of `noscript` in a frame whose sandbox stops the scripts.
- The check of the focus: `element.focus()` in a frame does not move the keyboard to the frame, so a frame
  cannot take the keys of the user. The dialogs (`alert`, `confirm`, `prompt`) of a frame of another origin go
  to the host without the origin of the frame.
- `unload`, `pagehide`, and `beforeunload` events when a frame goes away.
- A sandboxed new view. `PageEvent::OpenUrlRequest` has no sandbox flags, so the host cannot give them to the
  new view. `window.open` in a document with `allow-popups` and without `allow-popups-to-escape-sandbox` opens
  nothing: the host gets `FrameBlocked`, and `open()` returns `null`.
- `<base target>`, the attributes `loading` and `csp` of `iframe`, the features of `allow` other than `fullscreen`, and the elements
  `frame`, `frameset`, `object`, and `embed`.
- `Page::cursor_at` does not look into a frame.
- A page with a `file:` URL shows only `srcdoc` and `about:blank` frames. They take the opaque origin of the page.
- A `srcdoc` frame makes the realm of its first `about:blank` document and then the realm of its document; the
  GC frees the first one.

### Workers

A dedicated worker (`new Worker(url)`) is done. `SharedWorker`, `ServiceWorker`, and `Worklet` are not defined.
The code is `crates/gloria/src/worker.rs` (the page side), `js/worker.rs` (the native functions), `js/worker.js`
(the `Worker` interface), and `js/scope.js` (the global scope of a worker). The tests are `tests/worker_*.rs`.

**One engine for each worker, on the thread of the page.** A worker has an engine of its own with a heap of its
own. It does not run on a thread of its own: `Page::pump` runs the tasks of the workers after the tasks of the
documents and before the update of the style. Thus the host interfaces do not change, a host needs no thread,
and the page stays single-threaded. The cost is that a worker does not make a page faster: a task of a worker
keeps the page from its next task, as a task of the page does.

**A long task of a worker runs in slices.** A worker often does its work in one long task (a proof of work, a
hash). Such a task must not stop the page, and it must come to its end. Thus these tasks of a worker run in
slices: the classic script, the callback of a timer, the event of a request (`fetch`, `XMLHttpRequest`), and the
`message` event of the global scope (`crates/gloria/src/worker_task.rs`; tests: `tests/worker_long.rs`):

- One call of `pump` runs the tasks of one worker for the steps of one slice
  (`Page::set_worker_budget`; the default is 1 000 000 steps, about 5 ms on the machine of the measurements).
  A task that needs more is suspended in the engine (`gloria_js::Vm::call_sliced`,
  docs/js-engine-design.md, section 5b), and the next call of `pump` continues it. A slice is not longer than
  the step budget of a task of the page.
- While a task is suspended, `Pump::next_timer` is the current time: the host calls `pump` again without a
  sleep. Between two slices the page runs its own tasks and one slice of each other worker.
- While a task of a worker is suspended, the worker runs no other task: its timers, its other messages, the
  events of its requests, the events of its own workers, and the messages of its ports wait in their queues.
  The limits of the queues do not change.
- One whole task has a budget (the default is 10 000 000 000 steps, about 45 s of work on the machine of the
  measurements). A task that uses more ends: the `Worker` object of the owner gets an `error` event with the
  message `A task of the worker used more steps than the budget of a task. The page stopped the task.`
  The worker lives. It runs its next task, and its timers run.
- The engine cannot suspend a run while a native function is in it: a callback of `map` or `sort`, a getter,
  a trap of a proxy, `eval`, a listener that is a bound function. Such a part runs on to the next point where
  the run can suspend. After the end of its slice it has the step budget of a task of the page
  (`Page::set_step_budget`); a part that uses more ends the task with the same `error` event. Thus one call of
  `pump` runs at most one slice and one step budget for each worker.
- `terminate()`, a navigation, and the removal of the frame drop the engine of the worker with its suspended
  task. `close()` in a task lets the task run to its end.
- The order of the tasks of one worker in one call of `pump`: the task that is suspended, the script, the events
  of the requests, the timers that are due (in the order of their times), and then the messages. When the slice
  has no steps left, or a task is suspended, the other tasks wait for the next call. A timer that repeats does
  not start again while its last call is suspended.

The page dispatches the `message` event in steps (`js::events::Steps`): it calls each listener from the host
side, then it runs the microtasks (`Vm::run_jobs_sliced`), then it reports the rejected promises. Thus the call
of a listener is the outermost run of the engine, and the engine can suspend it. An async listener suspends
also after an `await`, and the handler of a promise reaction suspends if it is a function of the script.
In the same way, the page calls the function of a timer itself (`hooks.timerCall`), and it compiles the classic
script (`Vm::compile_script_at`) and runs it with `Vm::run_program_sliced`. For the event of a request, the
bindings run in a short part, and then the microtasks (the reactions of `fetch`) run in slices.

Not in slices: a module script and its imports (the engine cannot suspend the evaluation of a module), the
events of the `Worker` objects of a worker of a worker, and the task that gives a `MessagePort` its message from
another heap. Each of these tasks has the step budget of a task of the page, and it ends with the same `error`
event above that budget. The listeners of a `MessagePort` and of an `XMLHttpRequest` run in a timer task or in
the task of a request, but the dispatch is a native function: they are parts that cannot suspend. A worker
still does not make a page faster: all engines share one thread.

**The parts.**

| Part | What it has |
|---|---|
| `worker::Hub` (`page::Core::workers`) | One record for each worker: its owner, its state (`Loading`, `Ready`, `Running`, `Closing`, `Dead`), the messages for the worker, and the messages and errors for the owner. The native functions change only the records. |
| `worker::WorkerVm` (`Page::workers`) | The engine of a worker, and the `FrameCore` of its global scope: timers, requests, origin, URL. |
| `Page::in_worker` | Makes a worker the current context: the engine of the worker takes the place of the engine of the page, and its `FrameCore` takes the place of the one of the top document. `Page::task`, `run_timers`, `net_event`, and `flush_requests` then work for the worker. `Page::worker` is `Some` in that time, and `Page::lend` and `after_task` do not touch nodes, the focus, or frames. |
| `Page::run_workers` | The stage of `pump`: it ends the workers whose owner went away, makes the engines of the workers whose script came, runs the timers and the messages, gives each owner its events, and does the work for the GC. |

The page makes the engine of a worker when the script came, not in the constructor. A page without a worker
pays nothing: `run_workers` returns at once.

**The bindings.** `js::install_worker` evaluates the parts of the bindings that need no document: `prelude.js`,
`net.js`, `common.js`, `worker.js`, and `scope.js`. `dom.js`, `state.js`, `globals.js`, and the other parts are for
a document only. The worker gets the internal functions of a fixed list (`WORKER_INTERNAL` in `js/mod.rs`): the
functions for nodes, for cookies, for storage, and for frames are not in it. `S.dom` is false in a worker. A new
part that a worker loads must not use `document`.

**The global scope** is a `DedicatedWorkerGlobalScope`: `self`, `postMessage`, `close`, `importScripts`,
`location` (`WorkerLocation`), `navigator` (`WorkerNavigator`), `name`, `origin`, `isSecureContext`, the handler
attributes (`onmessage`, `onmessageerror`, `onerror`, `onunhandledrejection`, `onrejectionhandled`, `ononline`,
`onoffline`, `onlanguagechange`), the timers, `queueMicrotask`, `structuredClone`, `reportError`, `fetch`,
`XMLHttpRequest`, `URL`, `Blob`, `FormData`, `TextEncoder`, `crypto`, `performance`, `console`, `atob`, `btoa`,
`MessageChannel`, `BroadcastChannel`, `WebSocket`, `EventSource`, `AbortController`, `EventTarget`, `Event`, and `Worker`.
`tests/worker_scope.rs` has the lists of the names that are implemented and of the names that are absent on
purpose. A worker has no document, no node, no storage, and no `document.cookie`. `console` writes to the console
log of the page.

**The script.**

- The owner loads the script with the fetch algorithm of `net.js` in the mode `same-origin`. Thus the request
  has the `Referer` header and the cookies of the owner, it follows redirects, and a redirect to another origin
  fails. A classic worker sends the credentials to its origin; a module worker uses the `credentials` option.
- The URL must have the origin of the owner, or it is a `data:` URL. If not, the constructor throws
  `SecurityError`. A `blob:` URL of the owner works; the constructor starts the load, so a script can revoke
  the URL after the constructor.
- A response from a server must have a status of 200 to 299 and a JavaScript MIME type. The text is UTF-8.
- `type: 'module'` runs the script as a module. The files of its imports go through the module loader of the
  page as requests of the worker. The worker has a module map of its own.
- `importScripts` loads each script in the call: the page waits for the network, as it does for a synchronous
  `XMLHttpRequest`. The request has the mode `no-cors`, so a script of another origin loads, as with a `script`
  element. An error of such a script goes to the caller as `NetworkError` without the text of the error.
  For a script of another origin that did not load, the `NetworkError` has no status, no MIME type, and no
  network error of the response: the worker cannot read that response.
  A relative URL has the URL of the script of the worker as its base.
- `worker-src` of the owner decides about the script, and the worker has the policies of the response ("The
  security policies").

**Messages.** `postMessage` makes the records of the structured clone (`serialize` in `prelude.js`) and sends
them as JSON text, with the bytes of each `ArrayBuffer` beside the text (`pack`, `unpack`). No value of one heap
goes to the other heap. An `ArrayBuffer` in the transfer list is detached in the sender, and the receiver gets
a new buffer with the bytes. The page copies the bytes of each buffer two times (out of one heap, and into the
other), with or without a transfer.
A message that the owner sends before the script of the worker ran waits. The messages keep their order.
A message that the receiver cannot read gives a `messageerror` event: a Blob of the message that does not fit in
the Blob budget of the page (`tests/blob_clone.rs`).

**Message ports.** A `MessagePort` in the transfer list goes to the other heap. The two ports of a channel
share a state object while they are in one heap. When one port goes to another heap, the hub makes a pipe with
two ends (`worker::End`): each port object knows the number of its end, `postMessage` gives the message to the
page, and `Page::give_port_messages` gives each end its messages in a task of the global scope that has the port
(`hooks.portMessage`). Thus two workers can talk through a channel that the page made, and a port can go to a
worker and come back. The messages that waited at a port go with the port. When one end closes, or its global
scope goes away, the page tells the other port after its last message, and the pipe goes away. A message that
no script gets (a worker that ended, a full queue) closes the ports that are in it.
An end that no script can get closes also (`Hub::sweep_ends`): its port object left a global scope and went
into no message, or the message with the end waits at an end that is lost also. The second case is a port that
a script sent through its own channel.
Limits: a page has at most 512 pipes (`MAX_ENDS`); a transfer above that throws `DataCloneError`. A worker that
has a port of a pipe is not freed by the GC, and a port object with a pipe is not freed while the pipe is open:
a script must call `close()`, or the document must go away. A port that moves from a document to a frame of the
same heap after it became an end keeps its messages only while the first document lives.

**Errors.** The `Worker` object of the owner gets an `error` event for: a script that did not load (a plain
`Event`), an error or a rejected promise that no code of the worker handled (an `ErrorEvent` with the message,
the URL, the line, and the column; `error` is `null`, because the object stays in the heap of the worker), and a
task that was longer than its budget. If no listener cancels the event, the owner reports the error as its
own: the host gets `PageEvent::ScriptError` with the URL of the script of the worker, and the console log gets
a line. For a worker of a worker, the error goes to the outer worker first.

**The limits.**

| Limit | Value | What happens above it |
|---|---|---|
| The workers of a page, with the workers of all frames | 8 (`worker::DEFAULT_WORKERS`), or the number of `Page::set_worker_limit` (at most 64; 0 starts no worker) | The constructor does not throw. The object gets an `error` event, and the console log gets a line. |
| A worker of a worker | One level (`MAX_WORKER_DEPTH`): a worker of a document makes workers, and those make none | The same |
| The workers of the foreign documents together | One half of the limit of the page. A document is foreign if a frame shows it and its origin is not the origin of the document of the page (`frames::foreign_document`); its workers are foreign also | The same |
| The messages that wait for one receiver (a worker, an owner, or a port of a pipe) | 1024 messages and 64 MiB (`MAX_QUEUE`, `MAX_QUEUE_BYTES`) | `postMessage` throws `QuotaExceededError` |
| The messages that wait in all queues of the page | 128 MiB (`budget::DEFAULT_MESSAGE_BYTES`), or the number of `Page::set_message_limit`. The foreign documents and their workers together get one half | The same |
| The name of a worker (`new Worker(url, { name })`) | Its bytes count in the budget of the messages while the worker lives | The constructor gives a worker that fails with an `error` event |
| The message ports between two heaps | 512 pipes (`MAX_ENDS` is 1024 ends). The foreign documents and their workers together make at most 256 | `postMessage` throws `DataCloneError` |
| The steps of one task that runs in slices (the script, a timer, the event of a request, a `message` event of the global scope) | 10 000 000 000 (`worker_task::DEFAULT_TASK`), or the number of `Page::set_worker_budget` | The task ends with an `error` event (see above) |
| The steps of each other task, and of a part of a task that cannot suspend | The step budget of the page | The same |
| The steps of the tasks of one worker in one `pump` | 1 000 000 (`worker_task::DEFAULT_SLICE`), or the number of `Page::set_worker_budget` | The task continues in the next `pump` |

Measured in a release build on the machine of the other measurements
(`cargo run --release -p gloria-ref --example worker_time`): 6.1 ms from the constructor to the first message
of a worker with a `data:` URL, and 2.4 MB of memory for a worker that lives (5501 heap items; the engine of a
page has 22000). Most of the start time is the compilation of the bindings: each engine compiles them again.
Thus the default limit is small. A page creation takes the same time as before the workers (31 to 32 ms for the
two engines of the measurement).

**The end of a worker.**

- `terminate()` ends the worker at once: the messages that wait in the two directions are dropped, and the
  request for the script stops.
- `close()` in the worker ends it after the current task. That task runs to its end, and its messages go to
  the owner. No later task runs, and the timers and the requests stop.
- A worker ends when its owner goes away: the document of the page or of a frame is replaced, the frame is
  removed, or the outer worker ends. The page cancels its requests.
- The GC (HTML Standard, "protected worker" and "permissible worker", as far as a script can see it): the
  owner holds the `Worker` object while the worker can send a message. That is: the script loads, a message
  waits, the worker has a timer or a request, a port of a pipe, an open `BroadcastChannel`, a `WebSocket` that
  is not closed, a `securitypolicyviolation` event that waits, or a worker of its own. When the worker has no work, the owner holds the object with a weak reference. If no script has the
  object, the GC frees it; then no message can go to the worker, and the page ends the worker in the next `pump`
  after the collection.

**Security.** A worker has the origin of the document that made it. A worker from a `data:` URL has an opaque
origin of its own. The rules:

- A worker and its owner have no object in common: a message is text and bytes, and an error is four values.
- A native function for a port finds the end by its number and by the identity of the caller (`Hub::at_home`).
- The number of an end that the bindings give to the page is not a fact. The bindings are JavaScript of the
  global scope, and a script can replace `JSON.stringify` or `Array.prototype.map` under them. Thus the page
  records for each end which global scope let it go (`End::sender`), it takes an end into a message only from
  that global scope (`Hub::accept`), and only the receiver of the message makes the port object, in the task
  of the message (`End::claim`, `Page::deliver`). A new native function that takes the number of an end, or
  the id of a worker, must check it against the identity of the caller in Rust.
- A native function finds a worker by its id and by the identity of the caller (`Hub::owned`): a document
  cannot post to, or end, the worker of another document.
- The events of a worker go only to the document that made it. If that document is not there, they are dropped.
- The requests of a worker are requests of its origin: the same CORS checks, cookies, and `Origin` header as
  for a document of that origin. A worker in a frame of another site is a third party, as the frame is.
- A sandboxed document without `allow-same-origin` has an opaque origin: it makes a worker only from a `data:`
  URL. A `blob:` URL of such a document is refused also; a browser permits it.

`tests/worker_security.rs` has the attack tests. A new native function for a worker must be in `WORKER_INTERNAL`
on purpose, and a new way from a worker to its owner needs a test there.
The URL of the script of a worker gives the worker its origin for requests. Thus the script must come from the
origin of the owner also when the host followed a redirect (section 8, "The host interfaces").
`tests/worker_review.rs` has the attack tests of an independent review. Its measurements (a release build, the
machine of the other measurements, the default limits): 8 workers whose tasks do not end kept one `pump` for
6.6 s when their scripts started, and for 3.2 s after that (0.4 s for one step budget). The scripts and the timers
run in slices now, and the same measurement (`measure_the_longest_pump`) gives 93 ms for the first `pump` (with
the start of the 8 engines) and 16 ms after that. The review measured two
kinds of memory without a limit for the page: 8 workers and 16 ports with 60 MiB in each queue held 1500 MiB, and
a worker that made 4 `blob:` URLs of 50 MiB and ended left 401 MiB. The two budgets of the next paragraph are the
answer, and the two measurements are tests with exact numbers now.

**The memory of messages and of Blob objects.** A page has five budgets for memory that its scripts control
(`crates/gloria/src/budget.rs`): the canvases (section 6, "Canvas"), the messages that wait, the Blob objects
with the `blob:` URLs and the text of the files of the style sheets ("The layout limit" below, "The text of a file
is in the Blob budget"), the states of the session history ("The budget of the session history" below), and the images
(section 6, "The memory of images"). A `Budget` has the bytes that the page holds now and a limit. Each thing that holds bytes
owns a `Charge`, and the bytes go back when the `Charge` drops. Thus the number of a budget is always the sum of
the things that exist, and no code path gives bytes back by hand. The foreign documents and their workers
together hold at most one half of each limit (`frames::foreign_document`, `worker::Rec::foreign`), so a frame of
another origin cannot take the memory that the page needs.

| | The messages that wait | Blob objects and `blob:` URLs |
|---|---|---|
| The default limit | 128 MiB (`budget::DEFAULT_MESSAGE_BYTES`) | 256 MiB (`budget::DEFAULT_BLOB_BYTES`) |
| The host sets it | `Page::set_message_limit` | `Page::set_blob_limit` |
| The host reads the bytes | `Page::message_memory` | `Page::blob_memory` |
| What counts | The text and the ArrayBuffer bytes of each message in the queue of a worker, of the owner of a worker, and of an end of a pipe (`worker::Queue`); the text of each error of a worker that waits for its owner; the text of each message for a window of another origin (`CrossMessage`); the text and the bytes of each message of a `BroadcastChannel` that waits (one time for all its receivers), and the name of each open channel; the messages of a `WebSocket` that wait for the script, the message of the server that is not complete, and the frames that the host did not take; the line and the event of an `EventSource` that are not complete; the body of each request of `fetch`, `XMLHttpRequest`, and `sendBeacon` until the first event of the request (`FetchLoad::body`); the copy of the body of a `keepalive` exchange for the fetch after the document went away, until the request ends (`KeptFetch`) | The bytes of each Blob object and File object; for each `blob:` URL, the copy of the bytes, the text of the URL, and the text of the type; the data of each `FontFace` whose source is binary data, while the host has its font (section 6, "Web fonts") |
| When the bytes go back | The page takes the message out of the queue for its task; the receiver ends or closes its channel; the page navigates. A body: the host gives the first event of the request, or the request ends or is canceled | The collector frees the Blob object or the `FontFace` object; `revokeObjectURL`; the global scope that made the URL goes away |
| Above the limit | `postMessage` throws `QuotaExceededError`, as it does for a full queue. A message for a window of another origin does not go, and the console log gets a warning. A request does not go to the host: `fetch` rejects with a `TypeError`, an `XMLHttpRequest` gets a network error, and `sendBeacon` gives false | The script gets a `RangeError` ("The page has no memory for the Blob"), as it does for an ArrayBuffer that the engine cannot make: the `Blob`, `File`, and `FontFace` constructors, `slice`, and `createObjectURL` throw; the promise of `blob()` of a response is rejected; `response` of an `XMLHttpRequest` with the type `blob` throws; `toBlob` calls its callback with `null` |
| The side that pays | The sender: a worker and its owner are foreign together, and so are the two ends of a pipe | The global scope whose script made the object |

The rule for the bodies of requests: `net_start` reads the size of the body (`Vm::array_buffer_len`), makes all
checks that can refuse the request, and takes the `Charge` before it copies the bytes. Thus one Blob object as the
body of many requests counts one time for each request, and a script cannot make Rust copy more than the budget.
The `Charge` goes back with the first event of the request: then the host sent the body. A `keepalive` request
has also its own limit of 64 KiB for the open bodies of a document (`KEEPALIVE_BYTES`, Fetch Standard). Its
second copy of the body (`KeptFetch`) has its own `Charge`, which goes back when the request ends or when the
document goes away (then `KEPT_BYTES` limits the requests that go on).

**The budget of the session history.** The states of `history.pushState` and `history.replaceState` have a budget
of their own: `Page::set_history_limit`, `Page::history_memory`, and `budget::DEFAULT_HISTORY_BYTES` (32 MiB). The
foreign documents get one half, as for the other budgets. The session history of the page stays when the page
navigates. If the states were in the budget of the messages, the states of an earlier site could make the
`fetch` and the `postMessage` of the next site fail, and the next site can be the login page of a network. The
default has room for two states of the largest size: a `replaceState` holds the old state and the new state until
the page does the action after the task. Usual pages keep states of a few KiB.

| | The states of the session history |
|---|---|
| What counts | The JSON text of the two states of each entry of the session history of each frame (`history.state`, and the state of the Navigation API), and of each state that waits for the end of its task (`navigate::HistoryState`) |
| When the bytes go back | The entry goes away: a push removes the entries after the current entry, the oldest entry above 50 entries, an entry whose state a push discarded (below), the frame goes away |
| Above the limit | The push first removes the oldest entries of other documents of its frame that have a state. `pushState` and `replaceState` throw a `DataCloneError` only if the states of the current document and the new state do not fit |
| The side that pays | The document whose script called the function |

The rules:

- A state is the JSON text of the structured clone (`js/state.js`). A state of more than 16 MiB
  (`navigate::MAX_STATE_BYTES`; Firefox has the same limit) throws a `DataCloneError`: the HTML Standard
  serializes the state with StructuredSerializeForStorage, and that operation throws this error. The size check
  comes before the check of the URL, as in the standard. Rust makes the check: `$.state('push')` gives the reason.
- The joint session history of a page has at most 50 steps (`navigate::MAX_HISTORY_ENTRIES`; Firefox
  `browser.sessionhistory.max_entries` and Chrome have 50). A new step above the limit removes the oldest step
  (`Page::limit_steps`), as Firefox and Chrome do. A frame whose oldest entry has that step, and that has no entry for
  the next step, keeps the entry, and the entry gets the next step. Each new entry goes through `add_entry`: `pushState`, a navigation
  to a fragment, and the commit of a document. A traversal that waits for its response gets the new index of its
  entry; if its entry went away, the document gets a new entry (`Page::remove_entries`). This is also true for
  the entries after the current entry that a new entry removes.
- The URLs and the referrers of the entries of one frame have at most 2 MiB together
  (`navigate::MAX_HISTORY_TEXT_BYTES`; `Page::limit_history_text`). One URL can have 2 MiB, so 50 entries held
  100 MiB in each frame that no budget counted. Above the limit the oldest entries before the current entry go
  away, as above 50 entries. Each change of the URL of an entry checks the limit: a new entry, `replaceState`, a
  navigation to a fragment, and a commit. The queue of the actions of a task drops the pushes that this limit
  removes (`queue_state`). Usual entries have less than 1 KiB: the limit removes entries only for long URLs.
- A push without room removes entries, not only their states. The HTML Standard lets a user agent limit the
  number of states in the session history of a page, and its rule for that limit removes an entry; it has no
  entry that loses its state. Thus the budget removes the oldest entries of other
  documents of the frame that have a state, as the limit of 50 entries removes the oldest entries. The entries
  without a state stay: they hold no budget. The entries of the current document stay: the document uses them.
- How: before each task of a frame, the page puts the states of the entries of the other documents of the frame
  into `Core::history_old` (weak references, the oldest first; `NavState::old_states`). The native function
  (`make_room` in `js/state.rs`) discards these states (`HistoryState::discard`) until the new state fits; it
  discards nothing if the new state does not fit after all of them. For a foreign document whose part is full,
  it skips the states of the other documents: they make no room in that part. The text and the bytes go at
  once. The page removes the entries with a discarded state before it does the actions of the frame
  (`Page::drop_discarded_entries` in `frame_work`). A script of another frame that calls `pushState` of a frame
  uses the list of the last task of that frame; an entry that went away since then is not in it, and an entry
  that came since then is not discarded. A traversal of that frame can go to an entry with a discarded state
  before the frame does its actions: that entry stays as the current entry, without a state.
- A navigation keeps the index of its entry while the page dispatches `beforeunload`, `pagehide`, and `unload`.
  Thus `frame_work` keeps the `PushState` actions and the removal of the discarded entries until the events end
  (`NavState::unloading`). If the document goes away, its actions go away with it.
- The native function takes the `Charge` of a state before the action goes into the queue of the task, so a
  loop of `pushState` in one task is in the budget. The queue keeps only the actions that have an effect
  (`queue_state` in `js/state.rs`). An action goes before the traversals that the task started, as in the HTML Standard: the
  document has its new entry at once, and the traversal goes from there. A `replaceState` directly after a `replaceState` changes that action, a
  `replaceState` directly after a `pushState` drops the state of the push, and of a run of `pushState` actions
  only the last 50 stay. The host gets one `UrlChanged` event for a run of `replaceState` calls in one task.
  The `replaceState` drops the state of that action before it takes its `Charge`, so a second `replaceState` in
  one task has the room of the first. If the new state does not fit, the state of the action stays.
- The states of the current document count until the page removes their entries after the task. Thus a loop of
  10 000 `pushState` calls with 1 MiB stores 31 states with the default limit, and the next calls throw a
  `DataCloneError`; a loop with states of 100 KiB keeps 50 entries and stays below 6 MiB (`tests/memory_review.rs`).
- The entries, the action, and the document (`Core::nav_state`) share one copy of a state (`Rc<HistoryState>`).
- The session history of a frame goes away with the frame (`Page::destroy_frame`). The saved entries of the frames of
  a document that went away (see "The joint session history") keep their states, and the states stay in the budget.
- `navigation.updateCurrentEntry()`, `navigate()`, and `reload()` have the same rules: a state without room is a
  `DataCloneError`, and the old state stays. The old state goes away before the budget looks for room.

What the two budgets do not count:

- A message in the queue of a `MessagePort` whose other port is in the same heap, a message of `postMessage` to a
  window of the same origin, and a message that a port object got and did not dispatch. These are objects of the
  heap of the engine.
- The bytes of a Blob object while a script reads them (`arrayBuffer()`, `FileReader`, a request body): the copy is an
  ArrayBuffer of the heap.
- The count of the bytes of a Blob object comes from the bindings, which are JavaScript. A script that replaces
  the built-in functions under them can make the count too small. It gets nothing from that: the bytes are in an
  ArrayBuffer of the heap, and a script can make such a buffer without a Blob object. The bytes of a `blob:` URL
  are in Rust, and Rust counts them.
- The heap of an engine: it has its own limit ("The heap limit" below).

The rules:

- A Blob object has its own copy of its bytes (a `Uint8Array` in a private field). `slice` copies. `createObjectURL`
  copies the bytes into `Core.blobs`, so a URL and its Blob object count two times, which is what the page holds.
- The structured clone of a Blob object (HTML Standard, section 2.7) in one heap (`structuredClone`, a port of the
  same heap, `postMessage` to a window of the same origin) does not copy the bytes: a Blob does not change, so the
  copy keeps the same `Uint8Array` and the same host object of `$.blobHold`, and the budget has the bytes one time.
  Each realm has its own `Blob` class. A Blob object of a frame of the same origin is found with `$.realmBlob`: Rust
  enters the realm of the object, checks its origin, and calls `hooks.blobParts` of that realm.
- A Blob object that goes to another heap (a worker, a port of a pipe, a `BroadcastChannel`) gives its bytes to
  the message as one more buffer (`packData` in `common.js`), and the budget of the messages counts them. A message
  for a window of another origin and the state of a history entry hold the bytes as base64 text (`$.btoa` and
  `$.atob` read and make an ArrayBuffer: no string has one character for each byte). The receiver makes
  a new Blob object, and the bytes count in the Blob budget of the receiver. If the receiver has no room for them,
  the message gives a `messageerror` event; `history.pushState` throws the `RangeError`.
- The copies of one Blob object in one heap share their bytes, so a script can make many copies for no memory. A
  message with all the copies has the bytes one time for each copy. Thus the page reads the size of the buffers of
  a message before it copies them (`js::worker::message`, `Vm::array_buffer_len`). A message, or the list of
  messages that wait in a port that goes to another heap, that is larger than one queue (`MAX_QUEUE_BYTES`) gives
  `QuotaExceededError`, and Rust copies none of its bytes (`tests/blob_review.rs`).
- One File object can be the value of many entries of a `FormData`. The multipart body of the entries goes into
  the heap, so `net::entries_of` checks the room of the heap before it copies each entry (a `RangeError`).
- A Blob object keeps a host object with its `Charge` (`$.blobHold`, `js/net.rs`). The collector counts objects,
  not bytes. Thus the page asks the collector to run when the Blob objects hold more than one half of the limit,
  and again after each eighth of the limit more (`budget::much_memory`; the canvases have the same rule).
  Without the request, a loop that makes and drops Blob objects comes to the limit.
- A `blob:` URL belongs to the global scope whose script made it (`BlobUrl::doc`). `Core::release` removes the URLs
  of a document of a frame when the frame shows another document or goes away, and the URLs of a worker when the
  worker ends (File API, "Lifetime of blob URLs"). A navigation of the page removes all of them.
- An element or a frame can load a `blob:` URL (`Core::request_with`). The copy of the bytes for a request counts in the
  budget (`Load::copy`) until the request ends, because many elements can have the same URL. The requests start after the task of the
  script, and a script can revoke the URL in that task. Thus the page keeps the revoked URLs until the end of the next
  `pump`: at most 100 with at most 8 MiB (`Core::keep_revoked`). Chrome does not show an image whose URL the script revoked in the same
  task; Gloria shows it.
- A port that goes to another heap takes the messages that it got and did not dispatch into the queue of its end
  (`Hub::leave_end`). The budget and the limits of the queue check them. If they are over a limit, the end
  closes with its messages, and the `postMessage` that moves the port throws `QuotaExceededError`.
  `packData` in `common.js` makes the text of the message before a port moves: a text that is too long throws a
  `RangeError` while each port is still with its owner.
- `postMessage` asks for the pipes of the ports of its transfer list before `serialize` moves a port or detaches
  an ArrayBuffer (`pipesReady` in `common.js`, `$.portRoom`). Thus a call that throws `DataCloneError` at the limit
  of the pipes leaves each object with its owner. A call that throws `QuotaExceededError` does not: the page knows
  the size of the message only after `serialize`, and the ports of that message close.

The defaults: in the 80 loads of the acceptance run (`docs/acceptance.md`; 40 pages at two widths), 14 pages
use one of the two kinds of memory. The largest numbers are 403 157 bytes of messages that wait (`zhihu-login`;
then `douban-top250` with 254 743 and `bbc-news` with 123 730) and 1 012 482 bytes of Blob objects and `blob:`
URLs (`bbc-news`; then `osm-login` with 974 661). The record of `gloria-ref --events` has the line `@memory` with
the two numbers of `Page::memory_peaks`. The defaults are more than 250 times these numbers: 128 MiB of
messages is two full queues of one receiver, and 256 MiB of Blob objects is the limit of the canvases.
The tests are `crates/gloria/tests/memory_limits.rs`.

**The heap.** The two budgets of this section do not count the heap of an engine: an ArrayBuffer, a string, or
an object that a script keeps. The heap has its own limit ("The heap limit" below), and that section has the
measurements of scripts that fill the heap.

**The canvas of a worker.** A worker has `OffscreenCanvas`, `OffscreenCanvasRenderingContext2D`, `ImageBitmap`,
`ImageBitmapRenderingContext`, `createImageBitmap`, `Path2D`, `CanvasGradient`, `CanvasPattern`, `ImageData`,
`DOMMatrix`, `DOMPoint`, and the CSS Font Loading API (`self.fonts`, `FontFace`). Section 6, "Canvas", has the
rules: the frame of a placeholder comes at the end of a whole task of the worker, a canvas moves between heaps
as a record of the page, and the bitmaps of a worker count in the budget of the canvases of the page. A worker
loads the file of a `FontFace` with a request of its own, in CORS mode, as a document does; Rust tells the
bindings of the worker the new state in a task of the worker (`Page::worker_fonts`). The host removes the
fonts of a worker when the worker goes away.

**Not implemented.** `SharedWorker`, `ServiceWorker`, `Worklet`, `requestAnimationFrame` in a worker, `FileReaderSync`, `SharedArrayBuffer` between a worker and its owner
(the message has a copy of the bytes), the `Service-Worker-Allowed` and `Referrer-Policy` headers
of the script, and the events `online`, `offline`, and `languagechange` in a worker (the handler attributes exist,
and the page does not dispatch the events there).

### The security policies

The pure code is in `crates/gloria/src/csp.rs` (the parser and the match of Content Security Policy Level 3) and in
`crates/gloria/src/policy.rs` (the decisions with the facts of `page::Core`, the reports, mixed content, the ports, and the checks of
a response). The tests are `tests/csp.rs` (each place), `tests/csp_security.rs` (the attack tests),
`tests/mixed_content.rs`, `tests/sockets_security.rs`, and `tests/policy_review.rs` (the attack tests of an independent review).

**One decision for each request.** `policy::check` has the order of the Fetch Standard ("main fetch"): the
report-only policies, `upgrade-insecure-requests`, mixed content, and the policies. It can change `http` to
`https`, or it refuses the request. These functions call it:

| Request | Function |
|---|---|
| Script, module, style sheet, `@import`, image, poster, font | `Core::request_with`; `Core::admit_load` for each URL of a redirect |
| A `data:` URL of these resources | `Core::admit_data`, and the module loader |
| `fetch`, `XMLHttpRequest`, `sendBeacon`, `EventSource`, the script of a worker, `importScripts` | `$.netCheck` for each URL, also of a redirect. `$.netStart` makes the decision again without a report: the bindings do not decide |
| A `keepalive` request whose document went away | `Core::kept_step`, with the policies of the document |
| `WebSocket` | `Core::start_socket`, with the `http` or `https` form of the URL |
| The document of a navigation, of a frame, and of a form | `Page::permitted` (`Core::admit_document`) |

A request that the policies refuse fails as a request without a response does: the element gets `error`, and `fetch`
rejects with a TypeError. The console log has the reason; the script does not get it.

**The ports.** `page::SharedNetwork` is the one way to the Network interface. It refuses each request and each
network stream to a port of the list of the Fetch Standard ("port blocking", for example 25 and 6667).

**Mixed content** (Mixed Content Level 2). The rule is for a document or a worker that came with HTTPS, for a
document in such a document, and for a worker of such a document (`Core::is_secure`). A document that came with HTTP has no such rule.

- The page blocks a request with `http:` or `ws:`.
- The page gives an image the scheme `https`: `img src`, `input type=image`, a `poster`, and the images of styles. It does
  not try `http` when that fails. These images are blocked: the source comes from `srcset` or from a `picture`
  element, the host of the URL is an IP address, or the document has `block-all-mixed-content`.
- A URL of the device itself is permitted: `localhost`, `*.localhost`, `127.0.0.0/8`, and `[::1]`
  (`policy::potentially_trustworthy`).
- The navigation of the page and a form submission are not mixed content. The document of a frame is.

**Content Security Policy.** A document has a list of policies (`csp::Policies`): the ones of the headers
`Content-Security-Policy` and `Content-Security-Policy-Report-Only` (each header and each item of its list is a
policy), and the ones of the `meta` elements in `head`. Each policy must permit a thing. No function removes a policy, so
a change of a `meta` element has no effect. `page::Core` and the document in the heap share the list.

| Directive | What it controls | If the policy does not have it |
|---|---|---|
| `default-src` | The directives below whose third column names it | No limit |
| `script-src-elem` | `script` elements, modules, `import()`, `importScripts`, and `javascript:` URLs | `script-src`, `default-src` |
| `script-src-attr` | Event handler attributes | `script-src`, `default-src` |
| `script-src` | `eval`, the Function constructors, and a string for `setTimeout` and `setInterval` (`'unsafe-eval'`) | `default-src` |
| `script-src` | The compilation of WebAssembly (`'wasm-unsafe-eval'` or `'unsafe-eval'`) | `default-src` |
| `style-src-elem` | `style` elements, `link rel=stylesheet`, `@import` | `style-src`, `default-src` |
| `style-src-attr` | `style` attributes | `style-src`, `default-src` |
| `img-src` | Images of elements and of styles, posters | `default-src` |
| `font-src` | `@font-face` and `FontFace` | `default-src` |
| `connect-src` | `fetch`, `XMLHttpRequest`, `sendBeacon`, `WebSocket`, `EventSource` | `default-src` |
| `frame-src` | Each URL of a frame, also when the frame navigates itself | `child-src`, `default-src` |
| `worker-src` | The script of a worker | `child-src`, `script-src`, `default-src` |
| `base-uri` | The `base` element | No limit |
| `form-action` | The URL of a form submission and its redirects | No limit |
| `frame-ancestors` | The documents around a frame (header only; "Frames") | No limit |
| `sandbox` | The flags of the `sandbox` attribute, also for the page (header only) | No flag |
| `upgrade-insecure-requests` | `http` becomes `https` for each request of the document and of the documents in it. A link: only to the host of the document | |
| `block-all-mixed-content` | Mixed content: the page does not upgrade images | |
| `media-src`, `object-src`, `manifest-src` | Nothing: the page does not load media, plug-ins, or a manifest. The page parses them | |
| `report-uri`, `report-to` | Nothing: the page sends no report over the network | |

- The sources: `'none'`, `'self'`, `*`, schemes, hosts with `*.`, ports, and paths, nonces, hashes,
  `'unsafe-inline'`, `'unsafe-eval'`, `'strict-dynamic'`, `'unsafe-hashes'`, `'report-sample'`, and
  `'wasm-unsafe-eval'`. The path of a source does not count after a redirect.
- A source that is not valid matches nothing, so the policy does not permit more. A directive that the page does not know has no effect, as
  the standard says. Each of the two gives a warning in the console log. More policies than the limit (`MAX_POLICIES`,
  `MAX_POLICY_BYTES`) become one policy that permits nothing.
- Inline code: `policy::inline_ok` gives the decision before a script, an event handler attribute, or a `javascript:` URL runs.
  The cascade reads the `style` attribute with `policy::style_text`. A script can set a style with the CSSOM
  (`element.style`, `insertRule`, `adoptedStyleSheets`); `setAttribute('style', …)` needs the permission.
- Strings as code: the page sets the hook `Vm::set_compile_strings_hook` of the engine. The engine throws the `EvalError` of the hook.
  The text of the host (`Page::eval`) does not go through a policy.
- WebAssembly: `policy::compile_wasm` is the hook `Vm::set_wasm_compile_hook` ("WebAssembly" below).
- The nonce (`dom::ElementPolicy`): if a policy came with a header, the `nonce` attribute of an element becomes empty when the
  element comes into the document. The IDL attribute gives the value. Thus no selector and no `outerHTML` has it. An element with
  two attributes of one name, or a `script` element with `<script` or `<style` in an attribute, has no nonce for a policy.
- A document without a response (`about:blank`, `about:srcdoc`) has a copy of the policies of the document that
  asked for it. The session history keeps the copy. A worker with a `data:` or `blob:` URL has a copy of the policies of
  its owner, and each other worker has the policies of its response.
- A document that the page makes around a response (an image, a text, an error) keeps only `sandbox`: the server wrote no HTML.
- A violation gives a line in the console log and a `securitypolicyviolation` event in a task of its own: at the
  element of inline code, or at the document or the worker. The blocked URL is the URL before the redirects, so a
  script does not learn the target. If a frame navigates itself to another origin and `frame-src` of the document
  around it refuses the URL, that document gets only the origin of the URL. At most 200 events wait (`MAX_VIOLATIONS`).

**Trusted Types** (`js/trusted.rs`, `js/trusted.js`; tests: `tests/trusted_types.rs`, `trusted-types.html` of
`crates/gloria-ref/tests/chrome`). With `require-trusted-types-for 'script'`, a sink takes only a trusted value.

- `TrustedHTML`, `TrustedScript`, and `TrustedScriptURL` are host data: the kind and the text. A script cannot change
  them, and an object with a changed prototype has the kind of its host data.
- `trusted::accept` is the one check. It reads the policies of the current global scope and of the owner document of the
  element: a function of a frame without the directive does not go around the directive of another document.
  Without the directive, the check is one test of a flag.
- For a string, the check calls the default policy (`hooks.trustedDefault`). Without a text from it, each policy gives a
  violation (`trusted-types-sink`), and a policy that enforces gives a `TypeError`.
- The default policy is a script in the middle of a sink. The sink reads the tree again after the check.
- A `script` element keeps a digest of the last text that a permitted sink or the parser gave to it
  (`ElementPolicy::script`). If the content is different at the insertion, the check runs for the content. The element runs
  the text that the check gave. A refused element is not "already started".
- The table of the event handler attributes is `HANDLERS` of `trusted.rs`. A test compares it with the interfaces.
- `trusted-types` gives the names that `createPolicy` accepts. Rust keeps the names of a document or a worker
  (at most 1 MiB; above it, each name counts as a name that exists).
- `'trusted-types-eval'` permits `eval` of a trusted value if the directive is there.
- Differences: `new Function` accepts trusted parts, as the standard says, and Chrome refuses them. A script that the parser
  made and that a script moves into the document for the first time counts as not trusted. `createParserOptions` is not done.

**The reports of violations** (`js/common.js`; tests: `tests/reporting.rs`, `reporting.html` of `crates/gloria-ref/tests/chrome`).
`ReportingObserver` gives the violations of a document or of a worker to its scripts as reports of the type `csp-violation`.

- `Page::give_violations` makes the report in the task of the `securitypolicyviolation` event, from the same facts. Thus an observer learns
  nothing that the event does not say, and a frame of another origin gives no report to the documents around it.
- A document keeps its last 100 reports for an observer with `buffered`. Each observer gets its list in a task of its own.
- Differences from Chrome: Chrome gives one report for equal violations, and it has the report at once, before the task of the event.
- Gloria makes no report of the types `deprecation`, `intervention`, and `integrity-violation`: the types name changes and features of
  Chrome that Gloria does not have. The page sends no report over the network.

**The checks of a response.** `X-Content-Type-Options: nosniff` refuses a script without a JavaScript MIME type and
a style sheet without `text/css`. A worker always needs the JavaScript MIME type. `Cross-Origin-Resource-Policy` refuses a
response of a request in the mode `no-cors` (also a redirect). Without a public suffix list, `same-site` uses the rule of the cookies.

**Not implemented.**

- Reports over the network and `Cross-Origin-Opener-Policy` (with `Cross-Origin-Embedder-Policy`).
- The directive `sandbox` of the response of a worker.
- The modules that a script imports count as requests that the parser did not insert, so `'strict-dynamic'` permits them.
- The page checks an event handler attribute when it uses the handler for the first time, not when the attribute
  changes. The event of the violation comes then.

### WebAssembly

The engine has the object `WebAssembly` (`docs/js-engine-design.md`, section 5c). The page adds the web parts (`js/wasm.rs`,
`hooks.wasmSource` of `js/net.js`) in documents and in dedicated workers. The tests are `crates/gloria/tests/wasm_page.rs`.

- `compileStreaming` and `instantiateStreaming` take a `Response` or a promise for one. The page checks the private state of the
  response: it is not opaque, its status is from 200 to 299, and its header `Content-Type` is `application/wasm` without a parameter. Each failure
  is a `TypeError`. The engine compiles when all bytes are there. A `Response` of another document (of a frame) is not a `Response` here.
- The policies: the directive `script-src` (or `default-src`) must have `'wasm-unsafe-eval'` or `'unsafe-eval'`. If not, the
  compilation gives a `WebAssembly.CompileError`, and the document gets a violation with the blocked URL `wasm-eval`. The realm of the function
  decides which document has the policies. `WebAssembly.validate` needs no permission: its bytes do not run.
- A `WebAssembly.Module` can be cloned. In one heap the two objects share the code. A message to another heap (a worker, a
  `BroadcastChannel`) has the bytes, and the receiver compiles them in its task. The policies of the receiver do not apply, as the standard
  says. A document of another origin gets the event `messageerror`, because it is in another agent cluster. The session history and
  IndexedDB refuse a module with a `DataCloneError`. No other object of WebAssembly can be cloned.
- The buffer of a memory does not move: the transfer list of a message gives a `TypeError` before another object moves.
- The memories, the tables, and the code count for the heap limit of the page and for the part of the foreign documents ("The heap limit").
- **Not implemented:** shared memories, and `import` of a `.wasm` file.

### BroadcastChannel

`BroadcastChannel` (HTML Standard, section 9.5) is done for the documents of the page, the documents of its frames,
and the dedicated workers. The code is `crates/gloria/src/broadcast.rs` (the records and the delivery),
`js/broadcast.rs` (the native functions), and `js/common.js` (the interface). The tests are
`tests/broadcast_channel.rs` and `a_broadcast_channel_of_a_worker_does_not_cross_an_origin` in
`tests/worker_security.rs`.

**The rule.** A message goes to each other open channel of the page with the same name and the same origin. The
sender does not get its own message. Another channel of the same global scope gets it. The key is the origin
(`DocOrigin::same`), as for `localStorage`. An opaque origin is the same only as itself: a sandboxed document
without `allow-same-origin` and a worker from a `data:` URL share channels only with their own global scope.

**The records.** Each channel is a record of Rust (`broadcast::Channels`, in `page::Core::channels`): the name, the
origin, and the global scope (`worker::Home`). The channel object knows only the number of its record. The native
functions take the origin and the global scope from `page::Core` of the caller, never from an argument. The number
of a channel that the bindings give is not a fact: `postMessage` and `close` act only on a channel of the global
scope of the caller.

**The messages.**

- `postMessage` makes the records of the structured clone (`serialize`) and gives the text and the bytes of the
  ArrayBuffer objects to Rust, as a message to a worker does. No value goes from one realm or one heap to another.
  The message has no transfer list, so a `MessagePort` in it throws `DataCloneError`.
- Rust puts one entry for each receiver into one queue of the page, in the order of the creation of the receivers.
  All receivers share one copy of the message.
- `Page::give_broadcasts` (a stage of `pump`, after the workers) gives each entry to the global scope of its
  channel in a task of its own. `hooks.broadcast` makes the value in the realm of the receiver and dispatches a
  `message` event: a `MessageEvent` with `data` and `origin`; `source` is `null`, and `ports` is empty. The origin
  is the origin of the sender in `page::Core`. If the receiver cannot make the value, the event is `messageerror`.
  No script can make such a message, so no test reaches `messageerror`.
- A message that a task of a `pump` sends waits for the next `pump`. At most 1024 tasks of channels run in one
  `pump`; the other messages wait in their order.
- A worker in a task that runs in slices gets its messages after the task. Its later messages wait behind them.
- A message that waits goes away when its channel closes, when the global scope of the channel goes away
  (`Core::release`: the frame shows another document or goes away, or the worker ends), and when the page
  navigates. A worker that called `close()` gets no message.
- A channel of a document that is not active (its frame shows another document) sends and gets nothing.

**The limits.**

| Limit | Value | What happens above it |
|---|---|---|
| The open channels of a page | 1024 (`broadcast::MAX_CHANNELS`). The foreign documents and their workers together get 512 | The constructor throws `QuotaExceededError` |
| The messages that wait for one channel | 1024 messages and 64 MiB (`worker::MAX_QUEUE`, `MAX_QUEUE_BYTES`) | `postMessage` throws `QuotaExceededError`, and no channel gets the message |
| The bytes of the messages that wait | The budget of the messages ("The memory of messages and of Blob objects" above). A message counts one time for all its receivers, and the sender pays. The name of each open channel counts also | The same |
| The work of Rust for one call | `postMessage`: one step for each open channel, and one step for each 64 bytes of the names that it compares. `close`: one step for each open channel, and one step for each message in the queue of the page if a message waits for the channel (`Channels::post_steps`, `close_steps`) | The step budget ends the task |

**The GC.** The bindings of a global scope hold each open channel (`channels` in `common.js`). Thus the GC does not
free a channel that has a listener and is not closed. The GC also does not free an open channel without a
listener: it lives until `close()` or until its global scope goes away. A worker with an open channel is not freed
by the GC ("The end of a worker" above).

**Not implemented.** A partition of the channels by the site of the top document (a storage key with the top
site): a frame of the origin A in a frame of the origin B shares the channels of A with a document of A.

### IndexedDB

IndexedDB (Indexed Database API 3.0) is done for documents and for dedicated workers. The databases are in Rust:
`crates/gloria/src/idb/` (`mod.rs`: connections, transactions, and events; `store.rs`: object stores, indexes, and
the undo list; `key.rs`: keys; `record.rs`: key paths; `snapshot.rs`: the bytes for a host). The native functions are
in `js/idb.rs`, and the interfaces are in `js/indexeddb.js`. The tests are `tests/indexed_db.rs`,
`tests/indexed_db_security.rs`, and `tests/indexed_db_review.rs` (the attack tests of an independent review). `tests/idb/cases.js` has cases for the order of the events, the exceptions, and the
results. `tests/idb/chrome.py` runs the same cases in headless Chrome and writes `tests/idb/cases.txt`: Gloria must
give the same lines, in a document and in a worker.

**The origin.** The key of the databases is the origin of the document in `page::Core`, as for `localStorage`. There
is no partition by the site of the top document: a frame of the origin A in a page of the origin B has the databases
of A. (The HTTP cache has such a partition, because the time of a load tells one site about another site. A
database gives its data only to its own origin.) A document with an opaque origin gets a `SecurityError`. The local
files of the top frame share one key (`file://`), as they share one `localStorage`.

**The numbers are not facts.** An object of a script has private numbers: a connection, a transaction, an object
store. `State::tx_of` and `State::check` compare each number with the page and the document of the caller. A number
of another global scope does nothing.

**Keys.** A key is a string of bytes, and the order of the bytes is the order of the standard (`key::Key`). The
conversion of a value of a script to a key has its own stack in the heap: a deep key needs no stack of the thread.
A key has at most 4 MiB and at most 2000 levels of arrays; a larger one is a `DataError`. The bindings hold a key as a string
with one character for each byte, so a comparison of two keys in the bindings needs no call of Rust.

**Values.** A value is the text and the buffers of the structured clone for another heap (`packData` in
`common.js`), as a message of a `BroadcastChannel` is. Rust reads the key paths from the text (`record::Clone`), so no script of
the page runs between the clone and the key. A key generator writes its number into the text. The object of the
value is made when the event of its request comes.

**Transactions.** A transaction starts when no earlier transaction with a common object store writes, or when both
only read (`store::Live`). Each request has one event in the queue of the page. `Page::run_databases` (a stage of
`pump`) runs one task for each event: the task does the operation, makes the result, and dispatches the event. Thus
only one result is in memory. An upgrade transaction does its operations in the call
of the script, because `createIndex` and `deleteObjectStore` come after the operations before them; the lists of its
results that wait share the limit of 64 MiB with the keys of the requests that wait. A transaction changes the records at once and keeps an undo list
(`store::Log`); an abort reads the list backwards.

A transaction without a request ends at once when it can start, and then the next one can start. `State::start_free` does this
in a loop: a script selects the length of such a chain, so a recursion could fill the stack.

**The work.** The work of an operation counts as steps of its task. An operation runs in `State`, which has no VM, so the
bindings give it the steps that the task has left (`fuel::Fuel`, `with_fuel` in `js/idb.rs`). Each read of the text of a
value counts its bytes. The length of the text is no limit for the work: a key path with many names can read one object
again and again, and the values of a `multiEntry` array can share one large array. Each change of a record or of an entry of an
index counts 16 steps, and an operation counts its work before it changes something. An operation that has too few steps
ends the task, and the transaction aborts. A new loop over records, entries, or text must count in the `Fuel`. `load` has a
limit for its work too, in proportion to the number of its bytes (`LoadError::TooLarge`).

**The entries of an index.** An index keeps the keys of each record (`store::Entries`). The end of a record and an abort
read this list and not the value. The bytes of the list belong to the record in that index, so they leave the quota
with it.

**The end of a transaction.** A new transaction is active until the microtasks of the task are complete
(`js::run_jobs` calls `idb::checkpoint`). A transaction without a request commits by itself. An event goes to the request, the transaction, and the connection
(`dom::Target::parent`). An exception in a listener aborts the transaction (`EventData::threw`), and an
error event that no listener cancels does so too. If the step budget stops a task of a transaction, the transaction
aborts. When a document goes away, its transactions abort and its connections close. The GC does not close a
connection: only `close` and the end of the document or of the worker do it.

**The limits.**

| Limit | Value | What happens above it |
|---|---|---|
| The bytes of the databases of an origin: the keys, the values, and the index entries, with a part for each | 64 MiB (`Databases::set_quota`) | The request fails with `QuotaExceededError` |
| The bytes of all databases. The documents that are foreign in their page write at most one half | 256 MiB (`Databases::set_limit`) | The same |
| The databases of an origin, the object stores of a database, and the indexes of an object store | 256, 1024, 256 | `open` fails, or the method throws `QuotaExceededError` |
| The connections of a page, with the requests for a connection | 1024; the foreign documents get 512 | `open` throws `QuotaExceededError` |
| The transactions and the requests of a page that are not at their end. A transaction counts one more for each 16 object stores of its scope | 65536 and 1048576; the foreign documents get one half | The method throws `QuotaExceededError` |
| The bytes of the keys of the requests that wait, and of the results that wait, for one `Databases` handle | 64 MiB; the foreign documents get one half | The method throws `QuotaExceededError` |
| The keys of one value in one index | The room in the quota | The request fails with `QuotaExceededError` |
| The length of a name | 4096 code units | The method throws `QuotaExceededError` |
| The tasks of databases in one `pump` | 1024, and no new task after 20 million steps | The other events wait for the next `pump` |

A worker in a task that runs in slices gets its events after the task.

**The host.** The databases are in memory (`gloria::idb::Databases`, a handle). Each page has its own handle until the host gives
it one (`Page::set_databases`). Two pages with one handle share the databases, the `versionchange` events, and the order of the
transactions. `PageEvent::DatabasesChanged` names an origin after a transaction that changed something.
`Databases::snapshot` gives the complete transactions of an origin as bytes with a version number of the format, and
`load` reads them. `load` checks each byte and changes nothing if the bytes are damaged. The engine does not write a
file.

**Two decisions about Chrome.** A key path that finds the value `undefined` is a `DataError`, also with a key
generator: Chrome and Firefox do this, and the standard puts a number there. `getAllRecords` and the dictionary argument of
`getAll` and `getAllKeys` are done, as in the standard.

**Not implemented.**

- The `relaxed` and `strict` durability are the same: the host decides when it saves.
- A snapshot has all databases of an origin. There is no snapshot of one change.

### Web Locks, the storage manager, and the permissions

**`navigator.locks`** (Web Locks) is there in a secure context, for documents and for dedicated workers. The state is in
Rust (`crates/gloria/src/locks.rs`, `page::Core::locks`); `js/platform.js` has the promise and the callback of each
request.

- A lock belongs to an origin and a name. Rust reads the origin and the global scope of the caller from `page::Core`.
  The key of the databases is the key of the locks too: there is no partition for the top frame, as for
  `localStorage`. A document with an opaque origin gets a `SecurityError`.
- The requests of one name get their locks in their order: an exclusive lock alone, or shared locks together. The modes,
  `ifAvailable`, `steal`, `signal`, and `query` are done. The order of the callbacks is the order of Chrome for the
  cases of `tests/platform.rs`.
- Each answer is a task of the global scope of the request (`Page::give_locks`). The result of `query` is in the same
  order as the other answers. A worker in a task that runs in slices gets its answers after that task.
- The locks and the requests of a global scope end with it. A worker with a lock or a request stays alive.
- The number of a request that a script could give to Rust is not a fact: `lockRelease` ends only a request of the
  global scope of the caller. The `clientId` is 16 random bytes for each global scope.
- A name is a list of code units, so two names with different surrogates are two names. The requests of one name share
  one key, and a comparison of two names is a comparison of two pointers.
- The locks belong to one page. Two pages of one host do not see the locks of each other, also when they share a
  `Databases` handle.
- The limit is 8192 locks, requests, and answers for a page. The foreign documents and their workers get one half. Above the limit a
  request gets a `QuotaExceededError`. The names count in the budget of the messages. Each call counts the list of
  the requests and the bytes of the name as steps. `query` counts the names that it copies, and it asks the heap for their room.

**`navigator.storage`** is there in a secure context. `estimate` gives the bytes of the IndexedDB databases of the origin
and their quota. It does not count `localStorage`, as Chrome does not count it. `persist` (documents only) and `persisted` give
false: the host decides how long it keeps the data, and the page cannot promise it. A document with an opaque origin gets a
`TypeError`. `getDirectory` is not defined.

**`navigator.permissions.query`** knows the permissions of the features that Gloria has. Each other name is a `TypeError`,
as the standard says for a permission that the browser does not support. The answers do not change, so a
`PermissionStatus` gets no `change` event.

| Name | Answer |
|---|---|
| `clipboard-read` | `prompt` in a document that can use the clipboard (section 7, "The clipboard for scripts"): the host decides about each read. `denied` in each other global scope |
| `clipboard-write` | `granted` in such a document: a write needs an action of the user, and no question. `denied` in each other global scope |
| `persistent-storage` | `denied` |

The tests are `crates/gloria/tests/platform.rs` and `tests/platform_review.rs` (the attack tests of an independent review).

### The Cookie Store

`cookieStore` is there in a secure context, for documents (`js/cookies.rs`, `js/platform.js`; tests: `tests/cookie_store.rs`,
`cookie-store.html` of `crates/gloria-ref/tests/chrome`). It uses the cookie jar of the page:

- Rust takes the URL, the origin, and the site of the document from `page::Core`. A list has the cookies of `document.cookie`:
  an `HttpOnly` cookie is not in a list and not in an event, and `set` and `delete` do not change one.
- `set` makes a cookie with `Secure`, `SameSite=Strict`, and the path `/`. The jar takes it from `http://localhost` too: a
  connection to this device is secure, as in Chrome.
- A document with an opaque origin gets a `SecurityError`, and a document whose frame left gets an `InvalidStateError`.
- The first read of `cookieStore` makes a watcher (`cookies::Watcher`) with the cookies that the document sees. Each function that
  changes the jar calls `Core::cookies_changed`, which compares the two lists. `pump` looks too: a cookie expires, and the host
  can change the jar. At most 1000 changes wait, and each change is one `change` event in a task of its own. The changes that
  wait for documents of another origin than the page are at most one half, so a frame cannot hide the changes from the page.
- The result of an operation comes in a task after the events of the operation (`Note::Done`).

Differences from Chrome: the URL of an operation is the URL of the document now, not the URL at its start
(`history.pushState` changes it). `expires` has a precision of one second. `partitioned` is always false, because the jar has
no partitions. A worker has no `cookieStore`, as a dedicated worker in Chrome, and `CookieStoreManager` needs a service worker.

### The scheduler and the navigation entry

**`scheduler`** (Prioritized Task Scheduling) has `postTask` and `yield`, for documents and for workers, with
`TaskController`, `TaskSignal` (with `any`), and `TaskPriorityChangeEvent`. The queues are in `js/platform.js`. Each priority
has two queues: the continuations of `yield` run before the tasks of `postTask`. One task of the page runs one task of the
scheduler: `S.soon` makes a timer with no delay and no nesting, so the limit of 4 ms does not apply. The priorities give
the order among the tasks of the scheduler only; they do not move a task before a timer or an event.
`yield` takes the priority and the signal of the task of the scheduler that runs, also after an `await` in the same
task of the page (`$.taskNumber`). After an `await` that ends in a later task, `yield` has the priority `user-visible`:
the engine does not carry the scheduling state through a promise.
A change of a priority goes through the dependent signals with a list, not with calls: a chain of signals has no limit.

**`PerformanceNavigationTiming`**: `performance.getEntriesByType('navigation')` of a document has one entry. The
type and the status come from `Core::navigation`, which `Page::commit` writes. The times of the events of the document are the times that
`performance.timing` shows, and they come from `Core::now`. The page does not record the times of the request, the sizes, the protocol, and the
number of redirects: these attributes are 0 or empty. A `PerformanceObserver` gets the entry after the `load`
event. The interface inherits from `PerformanceResourceTiming` ("Resource timing" below).

The tests are `crates/gloria/tests/platform.rs`.

### Resource timing

`performance.getEntriesByType('resource')` has an entry for each HTTP resource that the document or the worker loaded
(Resource Timing). The module is `crates/gloria/src/resource_timing.rs`, the native functions are in `js/timing.rs`, and the buffer and the
interfaces are in `js/common.js`. The tests are `crates/gloria/tests/resource_timing.rs`; their facts come from Chrome.

- A `Record` follows one request through its redirects. A load of the page has it in `Load::timing`, a fetch of a script in
  `Timings::open`, and a navigation that the `src` attribute of a frame started in `PendingNav::timing`. When the request
  ends, `Record::entry` makes the entry.
- **Rust decides what a script learns.** It uses the origin of the document in `page::Core` and the headers of the network. A
  resource of another origin shows its URL, its start, and its end. `Timing-Allow-Origin` must permit the document in each
  response on the way; then the times, the sizes, and `deliveryType` show too. The status and the type of the content need a response that the
  script can read: the same origin, or CORS. After a redirect from another origin to a third one, the origin of the
  request is `null`. A failed check of CORS, `nosniff`, or `Cross-Origin-Resource-Policy` is a network error: the entry has no status.
- If the host followed a redirect itself, the page did not see each response, so it hides the details.
- A sheet that the document must not read (another origin without CORS) loads its files without entries, as in Chrome. The
  page keeps the hashes of the URLs of such a sheet (`HiddenFiles`). An entry of the same URL in another sheet goes away too. If such a
  sheet has a `url()` in a custom property, in the initial value of an `@property` rule, or next to `var()`, no file of a sheet has an entry.
- A document gets no entry for a navigation that its frame started itself, and no entry of the document in the frame.
- The times are times of `Core::script_clock` (the grid of 0.1 ms).
- The page gives the entries to the bindings when a script reads them. Before that, Rust keeps at most 250 entries and
  1 MiB of URLs; then the bindings get them in a task, and the memory counts in the heap. The buffer has 250 entries at the
  start. The event `resourcetimingbufferfull` and the second buffer follow section 4.5 of the standard.
- The host does not tell the times of the connection and the protocol: `domainLookupStart` to `requestStart` are the start of the
  last request, and `nextHopProtocol` is empty. `transferSize` is the size of the body and 300 bytes.
- The connection of an `EventSource` gets its entry at its end. `serverTiming`, `contentEncoding`, `workerStart` with a value, and the
  entries of `WebSocket` (it has none in the standard) are not there.

### The metrics of a page

The performance timeline of a document has the entries that a library for page metrics reads: `paint` (Paint Timing),
`largest-contentful-paint`, `layout-shift` (Layout Instability), `event`, and `first-input` (Event Timing). The module is
`crates/gloria/src/metrics.rs`, the native functions are in `js/timing.rs`, and the interfaces, the observers, and the buffers are in
`js/common.js`. The tests are `crates/gloria/tests/page_metrics.rs` and `metrics.html` of `crates/gloria-ref/tests/chrome`.

**The time of a paint.** `pump` makes the display list, and `paintTime` is the end of that work. `presentationTime` is the
time at which the host took the list (`Page::display_list`). The next `pump` makes the entries. If an observer waits for them,
`Pump::next_timer` is the current time one time, so that the next `pump` comes soon. If the host does not take a list, the facts of
the next paint replace the facts of that list.

**The cost.** `Core::measure_paint` walks the fragment tree of a document after a paint, and only for one of three reasons:

1. The document did not have its first content.
2. The search for the largest content is not at its end. It ends at the first press, the first key, or the first scroll of the user.
   Without a new layout, a new style, or a new image, there is no walk.
3. An observer wants the layout shifts.

**The entries.**

- `first-paint`: a background, a border, a shadow, or a content shows. `first-contentful-paint`: a text, an image, an `svg` element, or a canvas
  with a bitmap shows. The content of a frame belongs to the frame.
- `largest-contentful-paint`: the candidates are the text of each block container and each image (`img`, `poster`, `input type=image`, and a
  background). The size is what shows in the viewport, and an image has at most its natural size. An image that covers the
  viewport and an image with less than 0.05 bits for each pixel are not candidates. Each candidate counts one time.
- `layout-shift`: the page compares the start corner of each box and of each text with the last paint that the host took. A
  move of less than 3 pixels, a transform, a scroll, and a box without a look and without children do not count. The value is the area
  of the old and the new rectangles in the viewport times the largest distance. `sources` has the five largest moves.
- `event`: an event of the user in the list `metrics::EVENTS`. Its duration ends at the next paint, with a step of 8 ms. The press of a pointer, its
  release, and its `click` are one interaction with one `interactionId`, and a key is one. `first-input` is the first event of an
  interaction. `performance.eventCounts` and `performance.interactionCount` count all of them.

**What a script learns.** The entries of a document are in the `Core` of its frame, so a document gets no entry of another
document. An entry gives a node only while it is in the tree of the document, and not in a shadow tree. The paint time of an image that the
document must not read has a step of 4 ms.

**The limits.** 150 entries of each type wait in Rust, and 150 entries of `event`, `layout-shift`, and `largest-contentful-paint` stay
for an observer with `buffered: true`. The places of the boxes count in the layout limit. The search for the largest content ends after
10000 images.

**The differences from Chrome:**

- The page finds layout shifts only while an observer of `layout-shift` exists. An entry from before it is not in the buffer. The new
  observer compares the next paint with the boxes of now.
- The text in a text control and in a `select` is content, but it is no candidate for the largest content.
- `longtask` and `long-animation-frame` are not there. A task of the page is one part of the work of the thread of the host, so the page
  cannot measure the time in which that thread is busy. `PerformanceObserver.supportedEntryTypes` does not name them.
- `element`, `visibility-state`, and `navigationId` are not there.

### The Navigation API

`window.navigation` (HTML Standard, "The navigation API") is done for documents. The interfaces and the algorithm of the event
`navigate` are in `js/navigation.js`, and the native functions are in `js/navigation.rs` (`$.nav`). The tests are
`crates/gloria/tests/navigation_api.rs` (documents, the user, and the attacks) and `navigation.html` of
`crates/gloria-ref/tests/chrome` (one document, 66 lines of Chrome).

**One session history.** The entries are in Rust (`navigate::NavState`). Each entry has `EntryFacts`: the key, the id, the state
of `history.pushState`, and the state of the Navigation API. `Core::history` (`HistoryView`) is the copy for scripts. It
shares the `EntryFacts`, and a `pushState` changes it at once, before the page does the action after the task. The page
writes the copy again before each task of the frame and after the actions (`NavState::show`). The bindings keep one
`NavigationHistoryEntry` object for each visible entry, and they read the list again only if its version changed.

**What a script sees.** `navigation::visible` selects the entries next to the current entry whose origin is the origin of
the document (`page::DocOrigin`). It stops at the first entry of another origin, in each direction, as the standard says. A document
with an opaque origin, and the first `about:blank` document of a frame, have no entries, no activation, and no events. The key and the id are random
(UUID), and the page makes them at the first read. `traverseTo` finds a key only in the visible list.

**The event.** A document that did not read `window.navigation` gets no event and costs nothing (`c.navigation.api`).
Each navigation asks one time:

| The navigation | Who asks |
|---|---|
| `navigation.navigate()`, `navigation.reload()`, `history.pushState()`, `history.replaceState()` | `fire` in `navigation.js`, in the call |
| A navigation to a fragment: `location`, `navigation.navigate()`, a link, the host, another document | `toFragment` in `navigation.js`, in the call; for a link of the user, the host, and another document in a task of the page |
| A link, a form, `location`, a download, a reload of the host | `Page::navigate_event`, before `beforeunload` |
| A step in the session history | `Page::navigate_event`, when the page does the step: after `beforeunload` if the document changes |

The hook gives one of four numbers (`navigate::Verdict`): go on, stop, a listener took the navigation (`intercept()`), or a
`precommitHandler` runs first. After a `precommitHandler` the bindings start the navigation again with `announced`, and it gets
no second event. If a listener took the navigation, the page makes an entry for the document that stays.
`Page::nav_settled` does the scroll and the focus at the end.

**The rules of security.**

- A navigation that a document of another origin asks for gives no event, but the change of a fragment does
  (`NavStart::outside`). The navigations of the host with a URL (`Page::navigate`) are such navigations too.
- `canIntercept` uses the rule of `history.pushState` for the URL (`Core::url_has_own_origin`). The native function checks it again.
- `userInitiated` comes from the event of the page, not from a script: a `click()` gives `false`.
- The user can always leave. A listener can cancel a traversal only in the document of the page, and only one time for each action of the user
  (`Core::navigation_spent`). A traversal that a `precommitHandler` holds counts as canceled. A traversal of a script in one document
  is always cancelable.
- The state of `navigate()` goes to the next document only if that document has the origin of the document that asked, also after a
  redirect. It goes away if no document comes (status 204). A replacement keeps the key of the entry only in one origin.
- `navigation.navigate()` with a `javascript:` URL fails with a `NotSupportedError`, as in Chrome.
- An event that a script made cannot take a navigation (`recordOf`).
- `sourceElement` does not show a node of a shadow tree.

**The differences from Chrome:**

- The state of `navigate(url, { state })` and `reload({ state })` goes to the next document, as the standard says. Chrome 159 loses it.
- A navigation to a fragment that a document of another origin asks for (`frames[0].location.href = '...#x'`) is done
  in a task of the page after the task of the script, because the cross-origin window knows only the id of the frame.
  Chrome does it in the call.
- The text of `navigateerror.message` has the text of the error. Chrome has only `Uncaught`.
- `hasUAVisualTransition` is always `false`.

### WebSocket and EventSource

`WebSocket` (WebSockets Standard, RFC 6455) and `EventSource` (HTML Standard, "Server-sent events") are done for
documents and for dedicated workers. The pure code is in `net/websocket.rs` and `net/event_stream.rs`. The
records and the delivery of the sockets are in `crates/gloria/src/sockets.rs`, the native functions in `js/sockets.rs`,
and the interfaces in `js/sockets.js`. The tests are `tests/websocket.rs`, `tests/event_source.rs`, and
`tests/sockets_security.rs` and `tests/sockets_review.rs` (the attack tests).

**The layer that does the WebSocket protocol.** The page does the handshake, the frames, and the limits over a network
stream of the host (`Network::open_stream`, `write_stream`). The host does TCP and TLS. The reasons:

- The limits and the checks of the protocol are security code. In the page there is one implementation with tests.
- The first host has little code. It needs a connection for HTTP anyway, and two small functions more.
- The page must make the `Origin` header and the cookies. A host that gets only a URL and a list of headers can
  change them.

The disadvantage: a host cannot use the WebSocket of a platform library. `docs/embedding.md`, section 3.3, has the contract.

**The sockets.** Each `WebSocket` is a record of Rust (`sockets::Sockets`, in `page::Core::sockets`): the global scope
(`worker::Home`), the state of the protocol, and the bytes that wait. The object knows only the number of its record. The native functions
take the origin, the cookies, and the global scope from `page::Core` of the caller, and a number of a socket of
another global scope has no effect.

- The request has the `Origin` header (`null` for an opaque origin), the cookies of the `http` or `https` form of the
  URL with the rules of `SameSite`, and the Fetch Metadata headers with the mode `websocket` and the destination `empty`.
  It has no `Referer` and no extension. `Set-Cookie` of the response goes into the jar.
- `send` puts a frame into the queue, and `pump` gives the queue to the host after the tasks. Thus `bufferedAmount`
  does not go down in a task. Each frame has a new mask from the `Entropy` interface.
- The socket answers only the last ping that waits.
- Each event is a task of its own. The events wait in one queue of the page in their order, and at most 1024 tasks run
  in one `pump` (`Page::give_socket_events`). A worker in a task that runs in slices gets its events after the task.
- A connection that fails gives `error` and then `close` with the code 1006. The console log has the reason, and the
  script does not get it: a script must not learn what is in a network.
- The time limits: 120 s for the handshake, 10 s for the Close frame of the server after the host took the one of the page, and 2 s for the end of the
  stream after it.

**EventSource.** The connection is a request of `fetching` in `net.js` with the mode `cors`: the cookies, the CORS
checks, the redirects, the referrer policy, and the Fetch Metadata headers are the ones of each request. Its cache mode is
`no-store`, and Rust gives it no partition of the HTTP cache. The differences:

- `$.netStart` gets the flag `stream`. Rust then takes a place of the
  connections of the page.
- The header `Last-Event-ID` starts no CORS preflight, as in Chromium. A script cannot set it: it comes from the stream.
- The request does not make `Page::is_loading` true. A host that waits for the end of the load would wait for all time.
- An end of the stream and an error of the network start the reconnection after the reconnection time (3 s, or the
  value of `retry`, and at least 100 ms). After more than one failure the time doubles, up to 60 s. A status that is not 200, another MIME type, a
  CORS error, and a request that the policies of the page refuse end the source (`readyState` 2).
- The last event ID stays when a new connection starts, also for an event without a field `id`.

**The limits.**

| Limit | Value | What happens above it |
|---|---|---|
| The open connections of a page (both interfaces) | 64 (`sockets::MAX_CONNECTIONS`). The foreign documents and their workers together get 32 | The connection fails |
| The bytes of the messages that wait for the script, of the message that is not complete, and of the frames that the host did not take | The budget of the messages. Each message has 64 bytes more, so an empty message counts too | The connection fails; the server gets the code 1009 or 1001 |
| One message, and the messages that wait for one socket in each direction | 64 MiB (`worker::MAX_QUEUE_BYTES`) | The same |
| The response of the handshake | 64 KiB | The same |
| The line and the event of an `EventSource` that are not complete | The budget of the messages | The source ends |
| The last event ID of an `EventSource` | The events of a stream share one text of the ID (`Rc<str>`, and one string of the engine) | A short event does not copy a long ID |

**The rules of security.**

- A document that came with HTTPS opens no connection without TLS, except to the device itself (`localhost`,
  `127.0.0.1`, `[::1]`). The rule reads also the documents around a frame and the owner of a worker
  (`Core::is_mixed_content`). `connect-src` and the list of the blocked ports are for both interfaces ("The security
  policies").
- The connections close when their global scope goes away (`Core::release`), when a worker calls `close()`, and when
  the page navigates. The server of a `WebSocket` gets a Close frame with the code 1001. No later event reaches a script.

**Not implemented.** The extension `permessage-deflate`; `WebSocketStream`; the delay
between two handshakes with one server (RFC 6455, section 4.1).

### The HTTP cache

The code is `crates/gloria/src/net/cache.rs`. The tests are `crates/gloria/tests/net_cache.rs` and the unit tests
of the module. The rules are those of RFC 9111 for a private cache and of the Fetch Standard for the cache modes.

**The decision.** The cache is in the engine, and it is in memory. The host makes an `HttpCache` and gives a clone
to each page (`Page::set_http_cache(Some(cache))`). All clones are one cache, so the pages of a host share the
stored responses, and the cache lives longer than a page. A page without a cache sends each request to the Network
interface, as before. `gloria` does not write to disk. A host that keeps the cache between runs reads
`HttpCache::records()` when it wants (at its end, or on a timer) and gives each record to `HttpCache::restore` at
the next start. A record is plain data (`CacheRecord`). There is no trait for the host to implement.

The reasons:

- The rules of the cache are rules of the web platform (the partition, the cache modes of `fetch`, the reload).
  A cache in each host would do them in a different way, or not at all.
- The page does its checks on a response (CORS, integrity, the origin of the bytes). The cache is before these
  checks, so it must be in the page.
- A cache in memory is sufficient for the first use (the login page of a network). A host with a disk adds
  persistence with two functions.

**The place in the page.** `page::SharedNetwork` is the one way from the page to the Network interface. The layer
of the cache (`cache::Layer`) is in it:

- `start` asks the layer first. The layer answers from the cache, or it lets the request go to the host. It adds
  the headers of a conditional request.
- `poll` gives each event of the host to the layer. The layer stores a response while the page reads it. For a
  304 response, the page gets the events of the stored response and not the 304.
- A response of the cache is the same three events as a response of the host: `Response`, `Data`, `Done`. The
  page does not know the source. Thus each check of a response runs for a stored response too: the CORS check of
  `fetch`, the integrity check, the check of the origin of the bytes of an image or a font, the rules for the
  document of a frame (`X-Frame-Options`), and a check of `X-Content-Type-Options` when the page gets one. The
  page builds the conditional request as each request, so it has the `Referer` header of the referrer policy and
  the `Sec-Fetch-*` headers.

Each kind of load goes through `SharedNetwork`: documents, style sheets, scripts, the files of modules, images,
fonts, `fetch`, `XMLHttpRequest`, and the script of a worker. A `keepalive` request whose document went away does
not use the cache.

**The key.** The key of a stored response is (the partition, the method, the URL without its fragment). The method
is `GET` or `HEAD`; the two have different responses.

A key has more than one stored response if the server sends `Vary` (RFC 9111, section 4.1). If the `Vary` header
of a response names request headers, the cache keeps the values of those headers in the request with the
response. A request gets a stored response only if it has the same values. If more than one stored response
matches, the request gets the one that came last.

- A new response takes the place of each stored response that its request can get. A stored response for other
  values stays. A new response without `Vary` takes the place of all of them.
- A 304 response updates only the stored response that the conditional request selected.
- A key has at most 8 stored responses (`MAX_VARIANTS`). Above that, the least recently used response of the
  key goes away. Thus a script cannot make the search of a key slow with many values of a header.
- Each stored response counts its own bytes, has its own mark of a foreign document, and has its own place in
  the order of use. The byte limits and the half part of the foreign documents apply to each one.
- An unsafe request removes each stored response of the key.
- `Vary: *` is not stored.

**The partition.** The partition is the origin of the document of the top frame of the page that sends the
request (`cache::partition_of`, from `Core::top_url`): scheme, host, and port. The request for the document of
the top frame is in the partition of its own URL. A frame, a worker, and each resource are in the partition of
the document of the top frame. Rust reads the partition from `Core`. A script does not name it.

- The usual key of browsers is the site (the scheme and the registrable domain). Gloria has no public suffix
  list, so it cannot calculate the site: `a.co.uk` and `b.co.uk` would be one site. The origin is a smaller
  partition, and it is correct without the list. The cost: `www.example.com` and `app.example.com` do not share
  stored responses.
- A page whose top document has no HTTP origin (`file:`, `data:`, `about:blank`, `load_html` with such a base)
  does not use the cache.

**The timing side channel.** A response of the cache comes faster than a response of the network, and a script
can measure that. What the partition protects: a page of site B cannot learn if the user was at a page of site A
that loaded a URL. B gets only responses that a page with a top document of the origin of B stored
(`attack_a_site_cannot_see_the_stored_response_of_another_site`). The unsafe request of B does not remove a
response of the partition of A. What the partition does not protect:

- All documents in one page tree share a partition. A frame of site C in a page of A can learn which URLs the
  page of A, or another frame in it, loaded. The key has no frame origin.
- A document can measure its own partition: which of its resources are stored.
- The removal of the least recently used response is for the whole cache. A site that fills the cache removes
  the responses of other sites. That costs requests. It can also tell a site that its own response went away,
  which is a weak signal about the activity of other sites.
- The reduced precision of the time of the scripts ("The precision of time") makes the measurement slower. It
  does not stop it.

**Freshness.** The age of a response and its freshness lifetime are those of RFC 9111, section 4.2:

| Input | Rule |
|---|---|
| `Cache-Control: max-age=N` | The lifetime is N seconds. It wins over `Expires`. A value that is not a number is 0 |
| `s-maxage`, `proxy-revalidate` | Ignored: they are for a shared cache |
| `Expires` | The lifetime is `Expires` minus `Date`. A value that is not a date is in the past |
| `Last-Modified`, without the two above | The heuristic: one tenth of `Date` minus `Last-Modified`, at most 24 hours, and only for the statuses 200, 203, 204, 300, 301, 308, 404, 405, 410, 414, 501 |
| Nothing | The lifetime is 0 |
| `Age`, `Date` | The age at the arrival is the larger of `Age` plus the time of the request, and the arrival time minus `Date`. The time in the cache adds to it |
| `no-store` (response or request) | Not stored |
| `no-cache` (response) | Stored. Each use needs a validation |
| `must-revalidate` | A stale response is not used: not in its `stale-while-revalidate` time, not in its `stale-if-error` time, and not for `max-stale` |
| `private`, `public` | The cache is private: it stores the two. They permit the storage of the response to a request with `Authorization` |
| `immutable` | A reload does not validate the response while it is fresh |
| `stale-while-revalidate=N` | For N seconds after the lifetime, the page gets the stale response at once, and the layer sends one request for the next response. The page gets no event of that request |
| `stale-if-error=N` (response) | For N seconds after the lifetime: if the request for the next response ends with a network error or with the status 500, 502, 503, or 504, the page gets the stale response (RFC 5861, section 4). The page gets no header of the error. Only in the mode `default`, and not with `no-cache` in the response |
| `max-stale=N` (request of a script) | The cache answers with a response that is stale for less than N seconds. Without a number: with each stale response. Not with `no-cache` or `must-revalidate` in the response |
| `min-fresh=N` (request of a script) | The cache answers only with a response that stays fresh for N seconds more |

A response of the cache has an `Age` header with its current age.

A `HEAD` request without a stored response of its own gets the headers of the stored response of `GET`, without
a body, when the cache can answer without the server (RFC 9111, section 4). A stale response of `GET` does not
start a validation with `HEAD`: the request goes to the server as a usual request, and its response is the
stored response of `HEAD`. A response of `HEAD` is never the answer to `GET`.

**The clock.** The times are the time of day of the Clock interface (`Clock::unix_time`, in seconds). The cache
does not use the time of the scripts, which has a reduced precision and a secret offset. The monotonic time of
the Clock starts at 0 for each page, so it cannot be the time of a cache that more than one page uses. If the
host moves the time of day back, a response stays fresh for a longer time; a negative time counts as 0.

**Validation.** A stale response with an `ETag` header gets a request with `If-None-Match`; with a
`Last-Modified` header, `If-Modified-Since`. A stale response without the two gets a usual request.

- A 304 response updates the stored headers (RFC 9111, section 3.2) and the times of the record. The page gets
  the stored status, the new headers, and the stored body.
- A 304 response does not change these stored headers: the names that start with `Content-` or `X-Content-`,
  `X-Frame-Options`, and the headers of one connection. Thus a 304 response cannot change the type of the body,
  the `Content-Security-Policy`, or `X-Content-Type-Options` of the stored response.
- The cache does not store `Set-Cookie`: a stored response does not set a cookie a second time. The page gets the
  `Set-Cookie` headers of a 304 response one time, with the answer to that request.
- Each other response to the conditional request takes the place of the stored response. If the cache cannot
  store it, the stored response goes away; after a 5xx response it stays.

**What the cache stores.** The response of a `GET` or `HEAD` request with an HTTP URL, if all of these are true:

- The status is one of the list of the heuristic above, or the response has `max-age` or `Expires`. The status is
  not 206 and not 304.
- The response and the request do not have `no-store`. The response does not have `Vary: *`.
- The request has no `Authorization` header, or the response has `public` or `private`.
- The request has no `Range` header ("Ranges").
- The URL of the response is the URL of the request. A host that follows a redirect itself reports another URL;
  the cache does not know the responses on the way, so it stores nothing. The page follows redirects itself with
  the usual hosts, and then each response of the chain is a response of its own (a 301 response is stored).
- The response is not larger than the entry limit.

**Ranges.** The decision: the cache stores only full responses. It does not store a 206 response, and it does
not combine parts (RFC 9111, sections 3.3 and 3.4). A page reads a range mostly for media, and Gloria has no
media element; the parts of one body with their validators need a structure that the first uses do not pay for.

- A `GET` request in the mode `default` with one `Range` header that has one range of bytes (`bytes=0-99`,
  `bytes=100-`, `bytes=-100`) gets a 206 response from a full stored response, if that response is fresh, has
  the status 200, and has no `Content-Encoding`. The answer has the stored headers, the `Content-Range` of the
  part, and the `Content-Length` of the part.
- Each other request with a `Range` header goes to the server: more than one range, a range that the body does
  not have, a stale stored response, each other cache mode, and a request with `If-Range` (a conditional request
  of the script). The cache does not read the response to such a request.
- A request without a range never gets a part: the cache makes a 206 response only in the first case.
- A 206 response to a request without a range (a server that is not correct) goes to the page. It is not stored,
  and it does not remove the stored full response. A 304 response does not change `Content-Range` or the status
  of a stored response.

A request with a method that is not `GET`, `HEAD`, `OPTIONS`, or `TRACE` removes the stored responses for its
URL, and for the URLs of `Location` and `Content-Location` of the same origin, when its response has a status
from 200 to 399 (RFC 9111, section 4.4). It removes them only in its own partition.

**The cache modes.** `Request.cache` and the `cache` member of the init of `fetch` have the six values of the
Fetch Standard. `net.js` gives the mode to `$.netStart`; Rust reads the partition from `Core`.

| Mode | Stored response that is fresh | Stale | None | Stores |
|---|---|---|---|---|
| `default` | The cache answers | Validation, or a usual request | A request | Yes |
| `no-store` | A request | A request | A request | No |
| `reload` | A request | A request | A request | Yes |
| `no-cache` | Validation | Validation | A request | Yes |
| `force-cache` | The cache answers | The cache answers | A request | Yes |
| `only-if-cached` | The cache answers | The cache answers | A network error | No request |

- `only-if-cached` needs the mode `same-origin`: the constructor of `Request` throws a `TypeError` if not.
  Without a cache, the request is a network error.
- A request with `no-store` or `reload` gets `Pragma: no-cache` and `Cache-Control: no-cache`, and a request with
  `no-cache` gets `Cache-Control: max-age=0`, if the script did not set the header. This is also true for a page
  without a cache: a cache of the host or of the network reads them.
- A request of a script in the mode `default` with a conditional header (`If-None-Match` and the others) or with
  `Cache-Control: no-store` does not use the cache: the script gets the 304 response. With `Cache-Control:
  no-cache` or `max-age=0`, or `Pragma: no-cache`, it is a `no-cache` request.
- `XMLHttpRequest` and the resources of a document have the mode `default`.
- A reload (`Page::reload`, `location.reload()`, `history.go(0)`) requests the document in the mode `no-cache`.
  The resources of the document that the reload shows validate their stored responses too
  (`Core::revalidate`); a fresh response with `immutable` needs no request.
- A step in the session history (`go_back`, `history.back()`) requests the document in the mode `force-cache`.

**The limits.** The bytes of the cache do not count in the budgets of a page ("The memory of messages and of
Blob objects"): the cache lives longer than a page, and more than one page uses it. It has its own limits.

| Limit | Default | Setter |
|---|---|---|
| The bytes of all stored responses | 64 MiB (`DEFAULT_CACHE_BYTES`) | `HttpCache::with_limit`, `set_limit` |
| The bytes of one stored response | 8 MiB (`DEFAULT_ENTRY_BYTES`), and at most the limit of the cache | `set_entry_limit` |
| The responses that foreign documents stored | One half of the limit of the cache | None |

- A stored response counts its body, its headers, its key, and 256 bytes. `HttpCache::memory()` gives the
  numbers.
- Above a limit, the cache removes the least recently used response. A use is a store or an answer.
- A foreign document is a document of a frame whose origin is not the origin of the document of the page, and
  its workers (`frames::foreign_core`, `js::worker::foreign`). A response that a foreign document stores has a
  mark. The marked responses hold at most one half of the limit: above it, the least recently used marked
  response goes away. Thus a frame of another origin cannot remove more than one half of the responses of the
  page with responses of its own. A response that the page stores again loses the mark.
- The layer collects the body of a response before it stores it. That copy is at most the entry limit for each
  open request, and no budget counts it.

**The event.** `PageEvent::FromCache { url, validated }` tells the host that a response came from the cache.
`gloria-ref --cache` gives its page a cache, and the record of `--events` has the line `from-cache`.

**Not implemented.**

- A conditional request with the `ETag` values of all stored responses of a key, when none matches the request.
- The storage of a 206 response and the combination of parts ("Ranges" has the decision). The answer to a
  request with more than one range.
- The request directives `only-if-cached` and `stale-if-error` of `Cache-Control` (the cache mode
  `only-if-cached` of `fetch` is there). `stale-if-error` for the request that `stale-while-revalidate` sends.
- The update of a stored `GET` response from the headers of a `HEAD` response.
- The frame origin in the key.
- The Cache API of service workers (`caches`) is another thing. It is not defined.

### The CORS-preflight cache

The code is `crates/gloria/src/preflight.rs`. The tests are `crates/gloria/tests/net_preflight_cache.rs` and the
unit tests of the module. The rules are those of the Fetch Standard, section 4.9, with the limits of Chrome.

- A page has one cache (`Core::preflights`). The documents, the frames, and the workers of the page share it. It
  stays when the page navigates. It is in memory, and the host does not see it.
- The key of an entry is (the partition, the origin of the document, the URL, the credentials mode), and an entry
  has one method or one header name. The partition is the partition of the HTTP cache: the origin of the document
  of the top frame (`cache::partition_of`). Rust makes the key from `Core` (`Core::preflight_key`). A script does
  not name a part of it.
- Only Rust adds an entry. `fetching` of `net.js` marks the exchange of a preflight for `$.netStart`. Rust makes
  the key when the preflight starts, checks the response itself (`preflight::check`: the CORS check, the status,
  the methods, and the header names), and adds the methods and the header names of
  `Access-Control-Allow-Methods` and `Access-Control-Allow-Headers`. The response of a request that is not a
  preflight adds nothing. Thus a script of one origin cannot make a request of another origin skip its preflight.
- Before a preflight, `net.js` asks `$.preflightCached`. The request goes without a preflight if an entry permits
  its method (or the method is CORS-safelisted) and an entry permits each CORS-unsafe header name. An entry with
  credentials permits a request without credentials too. `*` is a wildcard only without credentials, so a
  response with credentials adds no `*` entry.
- A network error of a CORS request with a preflight removes the entries of its URL (`$.preflightClear`, "clear
  cache entries"): a preflight that fails, and a request that fails after a preflight or after an entry.
- The max-age is the value of `Access-Control-Max-Age` in seconds, at most 7200 (2 hours, as Chrome). Without the
  header, or with a value that is not one delta-seconds value, it is 5 seconds. The max-age 0 adds no entry. An
  entry expires with the Clock of the host.
- The cache has at most 256 entries (`MAX_ENTRIES`). When the cache is full, a new entry removes the expired
  entries, and then the oldest entry. Thus one response with many header names cannot make the cache large. The page keeps no entry for a URL of
  more than 2048 bytes or for a name of more than 256 bytes.
- The page keeps no entry for an opaque origin or for a request whose `Origin` is `null` after a redirect across
  two origins: all such origins have the same serialization.
- A `keepalive` request whose document went away does not use the cache (`crate::keepalive`).

## 10. The reference backend

- `gloria_ref::CosmicText` implements `TextHost` with a cosmic-text `FontSystem` and the fonts of the system.
- `gloria_ref::render` draws a display list into a tiny-skia `Pixmap` at a device pixel ratio.
- `gloria_ref::FileNetwork` implements `Network` for local files and answers in the first `poll`. A `WebSocket` with the scheme
  `ws` gets a TCP connection of the standard library (`tests/websocket.rs`); there is no TLS, so `wss` fails.
- `gloria_ref::SharedText` is a `CosmicText` that the page and the rasterizer share. The font ids in the display list come from the
  instance that measured the text, so the two must be the same instance.
- `gloria_ref::media::RawMedia` implements `MediaHost` for a trivial format without compression and without sound. The command
  uses it, and `crates/gloria-ref/pages/media.html` makes files of this format.
- `gloria_ref::load_page` loads a document and pumps the page until no request is open. `gloria_ref::render_page` draws the viewport.
- The development command: `cargo run -p gloria-ref -- page.html --width 480 --height 800 --scale 2 --out page.png`.
  `--dump` prints the layout tree. `--shown` prints the result of `Page::shown_html`. `--full` makes the picture as high as the page.
- `--do STEPS` runs input steps before the picture: `click X,Y`, `dblclick`, `down`, `up`, `move`, `drag X,Y X,Y`, `type TEXT`,
  `rightclick X,Y`, `tap X,Y`, `doubletap X,Y`, `longpress X,Y`, `swipe X,Y X,Y`, `pinch X,Y FACTOR`, `touch ID start|move|end|cancel X,Y`, `compose TEXT`, `key NAME`, `pick VALUE`, `files PATH...`, `dropfile X,Y PATH...`, `droptext X,Y TEXT`, `wheel X,Y DY`, `wait MS`, `back`, `forward`, `reload`, `shot FILE.png`. A `;` is between two steps.
  Example: `--do "click 240,238; type li@example.com; key Tab; type secret12; shot before.png; key Enter; shot after.png"`.
  `--touch` states a touch screen before the load. `--wide` calls `Page::set_wide_fallback`.
  The clock of the command moves only with `wait`. `gloria_ref::run_script` is the same function for tests.
- The command loads the page with a `file:` URL through `FileNetwork`. `FileNetwork` ignores the method and the query of a
  request, so a form of a local page can submit to a local file.

## 11. Stable and not stable

Nothing is stable before the first host uses it. [embedding.md](embedding.md), section 11, has the table for a host.
The order of expected change, from low to high:

| Part | State |
|---|---|
| The `TextHost`, `Network`, `Clock` traits | Expected to stay. `shape` and the `Glyph` type can change when the display list carries glyphs. |
| `DisplayItem` | New variants will come (glyph runs). A host must ignore the variants that it does not know. The enum is `#[non_exhaustive]`. |
| `Page` | Functions will be added. `DomEvent`, `LogEntry`, and `set_engine_setup` are new and can change. |
| `PageEvent`, `TextInputState` | New variants and fields will come. `PageEvent` is `#[non_exhaustive]`. |
| The default action functions of `Page` | Their names stay. `handle_event` dispatches the DOM events and then calls them. A host calls `handle_event`. |
| The DOM tree API | The signatures stay. The nodes are host objects in the heap of the engine (`dom.rs`). |
| The modules `css`, `style`, `layout` | Internal. They are public only for tests and tools. |
| The layout tree dump | It changes when layout changes. Only the tests of this repository read it. |

## 12. What is implemented

The tests: `crates/gloria/tests/style.rs` (the parser and the cascade), `crates/gloria/tests/layout.rs` with the pages and the layout
tree dumps in `crates/gloria/tests/pages/`, and `crates/gloria-ref/tests/` (the rasterizer and three full pages).

Implemented:

- HTML: the html5ever tree builder with scripting off, quirks mode, `template`, `<style>`, `<link rel=stylesheet>` with `media`,
  `<base href>`, `<title>`. A document is decoded as UTF-8, UTF-16, or a legacy encoding (section 9).
- CSS: all of section 5. `@import` loads through the Network interface, to a depth of 8. `data:` URLs do not use the Network interface.
- Layout: block layout with margin collapsing; floats and `clear`; inline layout with the `white-space` modes, `text-align`
  (with `justify`), `text-indent`, `vertical-align`, `letter-spacing`, `word-spacing`, `overflow-wrap`, `word-break`, inline-block;
  flex layout (all of Flexbox Level 1 except `visibility: collapse` and the `content` keyword of `flex-basis`);
  grid layout (section 6, "Grid layout"; the tests are the three `grid-*.html` pages and `gloria-ref/pages/grid.html`);
  multi-column layout (section 6, "Multi-column layout"; the tests are `tests/multicol.rs`, the three `multicol-*.html`
  pages, and `gloria-ref/pages/multicol.html`); vertical writing modes (section 6, "Vertical writing"; the tests are
  `tests/vertical.rs`, the four `vertical-*.html` pages, and `gloria-ref/pages/vertical.html`); ruby, emphasis marks, and
  `text-underline-position` (section 6, "Ruby and emphasis marks"; the tests are `tests/ruby.rs` and `gloria-ref/pages/ruby.html`); tables with automatic and fixed layout,
  `colspan`, `rowspan`, captions, `col`; `relative`, `absolute`, `fixed`, and `sticky` boxes; `overflow`; `text-overflow: ellipsis`; `img` with PNG, JPEG, BMP, GIF, WebP, ICO, and the frames of animated GIF, WebP, and APNG images, with `srcset`, `sizes`, and `picture`
  (section 6, "Images"; the tests are `tests/images.rs` and `gloria-ref/pages/images.html`);
  list markers with counter styles, strings, and images; generated content with counters and quotation marks;
  `aspect-ratio`; `::first-letter`; the form controls `input`, `button`, `select`, `textarea`;
  bidirectional text with `direction`, `unicode-bidi`, `dir`, `bdi`, `bdo`, and `:dir()` (section 6, "Inline layout").
- Paint: stacking contexts and `z-index`, the paint order of CSS 2.2 appendix E, background color, background layers with images and linear, radial, and conic gradients (section 7, "Backgrounds"),
  borders with radii, box shadows (outer and inset, with a spread), outlines with `outline-offset`, text shadows, `clip-path` with the basic shapes, masks, text and its decoration lines, images with `object-fit` and `object-position`, clips, `opacity`, transforms of two and three dimensions (section 7, "3D transforms"),
  `filter`, `backdrop-filter`, `mix-blend-mode`, and `isolation` (section 6, "Filters and blend modes").
- Transitions and animations of CSS (section 5, "Transitions and animations"; the tests are `crates/gloria/tests/animation.rs`
  and the page `gloria-ref/pages/spinner.html`).
- The page: loading, `pump`, the viewport scroll offset, scroll containers with scroll bars, the hit test in paint order (section 7), cursor, hover, active, focus, the toggle of check boxes and radio buttons.

Not implemented. The style system ignores the declaration, or the stage does the simpler thing that is given here:

- For vertical writing modes, the parts that are not done are in section 6, "Vertical writing". For bidirectional
  text, the parts of `direction: rtl` that are not done are in section 6, "Inline layout". The line breaker has no dictionary: no hyphenation of words, and no breaks in Thai, Lao, Khmer,
  and Myanmar text without spaces.
- For fonts: `font-variant-emoji`, `font-palette`, `font-language-override`, and the
  metrics of `font-size-adjust` other than `ex-height`. Font collections in WOFF 2, `local()`, the parts of the CSS Font Loading API in section 6,
  "Web fonts", the descriptors `font-feature-settings`, `ascent-override`, and `size-adjust`, and a font for the value of
  a text control (section 6, "Web fonts").
- A generic `monospace` family does not make the default font size 13px.
- Multi-column layout: the parts in the list at the end of section 6, "Multi-column layout" (a flex container, a
  grid, and a table do not break between columns).
- The parts of transitions and animations in the list at the end of section 5, "Transitions and animations".
- The parts of filters in the list of section 6, "Filters and blend modes" (`url()` with a name in another file, for example), and the parts of masks and
  shapes in the list of section 6, "Masks and shapes".
- `transform-box` has an effect only for an element of SVG. The reference box of the transform of an HTML box is the
  border box.
- A radial gradient with a size of zero shows a very small shape, not the special pictures of CSS for a zero width or
  height.
- `resize` of an `iframe`.
  `scrollbar-color` has no transition.
- `::target-text`, `::spelling-error`, `::grammar-error`, and `::search-text` parse and have no effect (`CSS.supports` is false
  for them). `::marker` uses only the color, the font properties, and `content`.
  `::first-letter` does not apply across two text boxes, and `position` does not apply to it.
- `content` on an element (not a pseudo-element).
  The marker of `list-style-image` has the natural size of the image.
- `aspect-ratio` does not change the automatic minimum size of a flex item or a grid item, and it does not give a width to a
  block in normal flow.
- Canvas, not supported: the list of section 6, "Canvas" (WebGL, for example).
- Images, not supported: the parts of SVG in the list of section 6, "SVG" (`foreignObject`, for example); the frames of an
  animated image in a drawing of SVG, in `shape-outside`, and in the icon of a mask of one color (section 6, "Animated
  images"); AVIF (no published `zune-*` crate decodes it); JPEG XL and HEIC (browsers do
  not show them without a setting). An image of a format that is not supported shows as an image that failed, and a
  `source` with such a `type` is skipped.
- Images, limits: color profiles are not applied. `loading="lazy"` has one margin of 1250 px; Chrome uses a larger one on a slow connection. The `width` and `height`
  attributes of a `source` do not give a ratio. The Exif orientation always applies. The decoder has a limit of 64 million pixels for one image, and it decodes each image at the load.
- The URL parser does IDNA (UTS 46) only in part (`net/url.rs`, "Known gaps").
- Style is incremental, and layout is skipped for a change of paint properties (section 5, "The incremental update").
  Layout is not incremental: when it runs, it runs for the full document. The display list is built for the full
  document, and the dirty region is the full viewport. There is no style sharing.
- A change that an argument of `:has()` reads gives new styles to all marked anchors that it reaches; a page with a universal
  `:has()` subject (`:has(.x)` without another part) marks each element, so the ancestors of the change all get new styles.

### Scripts and the DOM bindings

The bindings are native functions on the prototypes of the node classes (`crates/gloria/src/js/*.rs`) and JavaScript
source that the engine evaluates when it makes a document (`js/prelude.js`). The state that a native function needs
from the page is `page::Core`; it is in the host state of the VM while a task runs.

The lists of `page::Core` hold nodes outside of the heap: the elements with animations, the targets of the event
records, the scripts that wait, and the others of `Core::held_nodes`. While a task runs, they are roots of each
collection (`page::task_roots`, the roots hook of the engine). Thus a native function can record a node in such a
list, and the script can remove the node and collect in the same task. At the end of the task,
`Page::forget_removed_nodes` takes the nodes that left the document out of the lists. The lists of the `Page` itself
(the input, the drag) are not in the host state: `Page::pin_held_nodes` pins them at the start of each task, and the
code that records such a node in a task pins it (`DocumentData::pinned`). The tests are `tests/removed_nodes.rs`.

The tests: `crates/gloria/tests/dom_*.rs` (`dom_heap`, `dom_smoke`, `dom_scripts`, `dom_interaction`) and
`crates/gloria-ref/tests/script_page.rs`. All tests of `gloria` and `gloria-ref` pass with `GLORIA_GC_STRESS=1`.

Implemented:

- `EventTarget`, `Event` and its subclasses (`CustomEvent`, `UIEvent`, `MouseEvent`, `PointerEvent`, `WheelEvent`,
  `KeyboardEvent`, `InputEvent`, `FocusEvent`, `SubmitEvent`, `ErrorEvent`), capture and bubble, `once`, `passive`,
  `signal`, `on*` properties and `on*` attributes, `AbortController`, `AbortSignal`.
- `Node`, `Document`, `DocumentFragment`, `Element`, `HTMLElement` and the class of each HTML element (section 12), `Text`, `Comment`,
  `CharacterData`, `Attr`, `DOMTokenList`, `NodeList`, `HTMLCollection` (live), `NamedNodeMap`, `DOMStringMap`
  (`dataset`), `DOMRect`, `DOMException`, `MutationObserver`.
- `Attr` objects (`js/collections.rs`; the tests are `tests/dom_attr.rs`): `document.createAttribute`,
  `document.createAttributeNS` ("validate and extract" of the DOM Standard), `setAttributeNode`, `setAttributeNodeNS`,
  `getAttributeNodeNS`, `removeAttributeNode`, `attributes.getNamedItemNS`, `setNamedItem`, `setNamedItemNS`,
  `removeNamedItem`, `removeNamedItemNS`, and `ownerElement`. An attribute of an element has one
  `Attr` object (`JsData::attrs`). An `Attr` object without an element keeps its value and its node document: after
  `createAttribute`, and after the element removes the attribute (`collections::attr_removed`).
  `Attr` inherits from `Node`, but an `Attr` object is not a node of the tree (`NodeId`): it is host data of its own
  (`collections::AttrRef`), with its own `JsData` for its listeners and its `childNodes`. Each function of `Node` checks
  for an `Attr` object first (`attr_this` in `js/node.rs`): it has no parent and no children, `nodeValue` and
  `textContent` are its value, an insertion of it or into it throws a `HierarchyRequestError`, and
  `compareDocumentPosition` has the steps for attributes. `$.kind` gives 2, so `S.isNode` is true for it.
- `lookupNamespaceURI`, `lookupPrefix`, and `isDefaultNamespace` (`js/node.rs`) read the namespace declarations of
  the tree: the attributes in the XMLNS namespace that the XML parser or `setAttributeNS` makes.
- An attribute of the tree has a namespace, a prefix, and a local name (`dom::Attr`; DOM, section 4.9.2; the tests
  are `tests/dom_attr_ns.rs`). The namespace and the local name identify the attribute in its element. The functions
  with a qualified name (`getAttribute`, `setAttribute`, `hasAttribute`, `removeAttribute`, `toggleAttribute`,
  `getAttributeNode`, `getNamedItem`, `removeNamedItem`) find the first attribute whose qualified name is the name,
  after the change to lower case for an HTML element in an HTML document (`ElementData::find_qualified`). The
  functions with a namespace argument find the namespace and the local name (`ElementData::find_ns`). The engine
  reads the attributes of HTML, CSS, and SVG without a namespace (`ElementData::attr`, `DomTree::attr`): an
  attribute with a namespace has no meaning for HTML, it is not a class, an id, or a presentational hint, and
  `dataset` does not show it. A change of an attribute (`dom::Change::Attr`) has its namespace for the incremental
  style. `MutationRecord.attributeNamespace` and the fourth argument of `attributeChangedCallback` are the namespace.
  `outerHTML` writes the names `xml:`, `xmlns:`, and `xlink:` for the attributes of these namespaces (HTML, section
  13.3). An attribute selector without a namespace prefix matches only an attribute without a namespace;
  `[*|name]` matches each namespace (Selectors 4, section 6.1; `select.rs`, `attr_matches`).
- The names of `createElement`, `createElementNS`, `createAttribute`, `createAttributeNS`, `setAttribute`,
  `setAttributeNS`, `toggleAttribute`, and `createDocumentType` follow the rules of the DOM Standard of 2025 ("valid
  element local name", "valid attribute local name", "valid namespace prefix", "valid doctype name";
  `js/node.rs`, `documents.js`). The forbidden white space is ASCII white space.
- `innerHTML`, `outerHTML`, `insertAdjacentHTML`, `textContent`, `innerText`, `querySelector`, `querySelectorAll`,
  `matches`, `closest`, `getElementById`, `getElementsBy*`, the reflected attributes, `style` (section 5, "The style objects of the CSSOM"),
  `getComputedStyle`, `classList`, the form control properties (`value`, `checked`, `selected`, `selectedIndex`, `form`,
  `elements`, `validity`).
- `getClientRects` gives one rectangle for each fragment of the box, in the order of the content: one for each line
  of an inline element, and one for each column of a block that breaks. A block in an inline element splits the
  box of that element, and the border box of the block is one of the rectangles (`layout::boxes::Boxes::rects`).
  `getBoundingClientRect` is the smallest rectangle around the ones that have an area. `offsetLeft` and `offsetTop`
  are the offsets of the first rectangle, and `offsetWidth` and `offsetHeight` are the size of the bounds of all. The
  client sizes of an inline box are zero. `elementFromPoint` reads the fragments, so a point next to the text of a
  line is not in the element. A `Range` gives the rectangles of each element that it has in full (not of an element in
  such an element) and, for each text node, one rectangle for the part of each fragment that is in the range
  (`editing::geom::Map::text_parts`). A collapsed range in a text gives one rectangle without a width. The tests are
  `crates/gloria/tests/inline_rects.rs`.
- An inline box in a line without content has an empty rectangle at the place where its text would start: jQuery reads
  `getClientRects().length` to know if an element shows. A `br` element has the rectangle of its line break, but its
  offsets and sizes (`offsetTop`, `offsetHeight`) are zero, as in Chrome (tests:
  `crates/gloria-ref/tests/chrome/empty-inline.html`).
- **The names of a window** (HTML Standard, "Named access on the Window object"; `js/named.rs`). The prototype of
  `Window.prototype` is the named properties object (`WindowProperties`), and its prototype is
  `EventTarget.prototype`. It is a host object that calculates its properties at each read: the window of the first
  child frame whose `iframe` element has the name; if there is none, the element with the id, or the `embed`, `form`,
  `img`, or `object` element with the name; or a live `HTMLCollection` if more than one element matches. An element
  in a shadow tree gives no name.
  - A global variable, a property of the window, and a member of `Window`, `EventTarget`, or `Object.prototype` win.
    An assignment makes a property of the window. A `var` declaration hides the element also before the first
    assignment.
  - The bindings do not see the names. The search for a property that wins runs no script: a proxy on the prototype
    chain hides nothing.
  - The object is not extensible, so `Object.defineProperty` and `Object.setPrototypeOf` of it fail. `Object.keys` and
    `for-in` do not give the names. The inline caches of the engine do not look past a host object with hooks, so
    they hold no name and no method of `EventTarget.prototype` that a script reads through the window.
  - The cross-origin window (section 9, "Frames") does not give the names of its document. The name of a frame is
    the `name` attribute of its element: a document that sets `window.name` does not change the window around it.
  - A frame of another origin gives its cross-origin window by name. The HTML Standard gives no property for such a
    frame; the usual browsers give the window if the name is the `name` attribute of the element, and pages use it
    for `postMessage`.
  - The window of a document that the page unloaded has no names.

  The tests are `crates/gloria/tests/window_named.rs` (the second part has the attack tests) and
  `crates/gloria/tests/dom_time.rs`.
- The rectangles of `getBoundingClientRect`, `getClientRects`, `Range`, `IntersectionObserver`, `offsetX`, and `offsetY`
  have the transforms: the bounds of the transformed box (`js::window::place`). The walk follows the containing
  blocks, so a box out of flow moves only with the scroll containers that contain it. `offsetLeft`, `offsetWidth`,
  and `ResizeObserver` have the values of the layout. The place of a text control for the input is the transformed
  top left corner with the size of the layout: the caret is not correct in a box with a rotation or a scale.
- Layout values: `getBoundingClientRect`, `offset*`, `client*`, `scroll*`, `elementFromPoint`, `elementsFromPoint`, `scrollTo`,
  `scrollIntoView`, `checkVisibility`, `matchMedia`, `innerWidth`, `innerHeight`. A read makes the style and the layout current.
  An element that is not connected, or that is in a document that the page does not show, has no box: its
  rectangle is zero, and it has no offset parent (`DomTree::layout_rect`; a layout empties the layout slots of
  its document only; tests: `crates/gloria/tests/dom_geometry_no_box.rs`).
- `window`: timers, `requestAnimationFrame`, `queueMicrotask`, `console`, `alert`, `confirm`, `prompt`, `location`,
  `history` (`length`, `go`, `back`, `forward`), `navigator`, `performance.now`, `atob`, `btoa`, `structuredClone`.
- `document.write` while the parser runs a script (the script sees the new nodes; section 4), `document.currentScript`,
  `document.readyState`, `activeElement`.
- More than one document (`js/documents.js`, `js/documents.rs`; the tests are `tests/dom_documents.rs`):
  `document.implementation` (`createHTMLDocument`, `createDocument`, `createDocumentType`), `DOMParser` for
  `text/html` and the XML types, `XMLSerializer`, `importNode`, `adoptNode`, the adoption of a node that a script
  inserts into another document, `XMLDocument`, `ProcessingInstruction`, `XMLHttpRequest.responseXML` and the
  response type `document`, and a document of its own for the content of the `template` elements.
- The XML serialization of DOM Parsing (`xml::serialize`; the tests are `tests/xml_serialize.rs`): `XMLSerializer`,
  and the getters of `innerHTML` and `outerHTML` of a node of an XML document. The serializer keeps the namespace
  prefix map of the standard. A namespace without a declared prefix gets a declaration; an attribute in such a
  namespace gets a generated prefix (`ns1`, `ns2`, ...). A redundant declaration is not written, and the `xml`
  prefix is never declared. `innerHTML` and `outerHTML` require well-formed XML: a node that XML cannot show (a
  comment with `--`, a character that XML does not allow, a local name with `:`) gives an `InvalidStateError`.
  `XMLSerializer` does not check. Two steps are not in the standard, and they follow Chrome and Firefox (DOM
  Parsing, issue 44): "generate a prefix" skips a prefix that the prefix map or the element has already, and the
  prefix that an element declares for itself goes into its local prefixes map. Thus an element never declares one
  prefix two times. The serializer uses a work list, not recursion.
- The XML fragment parsing algorithm (HTML, 13.4; `xml::parse_fragment`; the tests are `tests/xml_fragment.rs`):
  the setters of `innerHTML` and `outerHTML`, `insertAdjacentHTML`, and `Range.createContextualFragment` parse XML
  when the context element is in an XML document (`parse_fragment_for` in `js/node.rs`). The parser starts with
  the namespaces that are in scope on the context element: for the element and each ancestor element, its
  `xmlns` attributes and the prefix and namespace of its name (DOM, "locate a namespace"). A context that is not
  an element is a `body` element of the HTML namespace. The input is content (XML 1.0, production 43): no
  document type declaration and no XML declaration. Input that is not well-formed throws a "SyntaxError"
  DOMException, and the tree does not change. The scripts of the fragment do not run. `setHTMLUnsafe` always
  parses HTML, as the standard says.
- `XMLHttpRequest.send` of a document sends the whole document: HTML text for an HTML document and XML text
  without "require well-formed" for an XML document (`$.serializeDocument`; XHR, "send()"). The default
  `Content-Type` is `text/html;charset=UTF-8` or `application/xml;charset=UTF-8` (the test is
  `a_request_sends_a_document` in `tests/net_xhr.rs`).
- `Range` (the boundary points, `selectNode`, `selectNodeContents`, `collapse`, the comparisons, `cloneContents`,
  `extractContents`, `deleteContents`, `insertNode`, `surroundContents`, `createContextualFragment`, `toString`,
  `getBoundingClientRect`, `getClientRects`) and `Selection` (`getSelection()`, one range, `addRange`,
  `removeAllRanges`, `selectAllChildren`, `collapse`, `extend`, `setBaseAndExtent`, `containsNode`,
  `deleteFromDocument`, `toString`). `AbstractRange` is the parent of `Range` and `StaticRange`. A `StaticRange`
  keeps the four values of its `StaticRangeInit`; a doctype or an `Attr` object as a container throws an
  `InvalidNodeTypeError`. `InputEvent.getTargetRanges()` gives the ranges of `targetRanges`; the events of the
  text controls of the page have no target ranges.
- The sanitizer: `Sanitizer`, `setHTML` of `Element` and `ShadowRoot`, `Document.parseHTML`, and the option `sanitizer` of
  `setHTMLUnsafe` and `Document.parseHTMLUnsafe` (`sanitizer.rs`, `js/sanitizer.rs`, `js/sanitizer.js`; tests: `tests/sanitizer.rs`,
  `sanitizer.html` of `crates/gloria-ref/tests/chrome`). The default lists, the checks, and the results of the methods are those of Chrome.
  - A `Sanitizer` object is a host object with its configuration. An object of another realm of the heap keeps its configuration.
    The names count in the heap, and the loops over them count as steps.
  - The walk (`sanitize`) runs in Rust on the new fragment, before a node goes into a tree that a script sees. It reads the
    content of `template` elements and the shadow trees too. It has no recursion, and it moves each node at most one time.
  - A safe method (`setHTML`, `parseHTML`) examines fixed lists first. It always removes the elements `script`, `iframe`, `frame`,
    `object`, `embed`, `base`, and `use` and `script` of SVG, the event handler attributes of `js::trusted::HANDLERS`, and the `javascript:`
    URLs of the links, the forms, and the animations of `href`. No configuration can keep them. A safe method is no sink of
    Trusted Types, and it does not change a `script` element.
  - The parser makes a declarative shadow root only if the configuration keeps the `template` element and its attribute
    `shadowrootmode`, as in Chrome.
  - An attribute `on…` that is not in `HANDLERS` is no event handler: an event with its name does not run it. The sanitizer keeps it.
  - Not done: the lists of `processingInstructions` have no effect in HTML text, because the parser makes a comment from `<?x>`. Chrome 159 makes a
    processing instruction. The other new members that put HTML into the tree (`appendHTML`, `streamHTML`, and the others) are not there.
- The network interfaces (`js/net.js`, `js/net.rs`; the tests are `tests/dom_url.rs`, `tests/net_fetch.rs`,
  `tests/net_fetch_rules.rs`, `tests/net_xhr.rs`):
  - `URL`, `URLSearchParams`, `FormData`, `Blob`, `File`, `FileList`, `FileReader`, `TextEncoder`, `TextDecoder`,
    `URL.createObjectURL`.
  - `URLPattern` (`net/url_pattern.rs`, `js/url_pattern.rs`; tests: `tests/url_pattern.rs`, `url-pattern.html` of
    `crates/gloria-ref/tests/chrome`). Rust has the parser, the expressions, and the match. The regular expression engine runs
    directly, and its steps are steps of the task. The bytes of a pattern count in the heap. Differences from Chrome: `ignoreCase`
    has an effect only for the path, the search, and the hash, as the standard says, and an object with a user name matches. The
    search of an object loses one `?`, and a host with a Punycode label that is not valid throws.
  - `fetch`, `Request`, `Response`, `Headers`, the body functions (`text`, `json`, `arrayBuffer`, `bytes`, `blob`,
    `formData`), `body` as a `ReadableStream`, a `ReadableStream` as the body of a new `Response`, an `AbortSignal`, the redirect modes, the credentials modes with the cookie jar of the page,
    `Referer` and `Origin`, `data:` and `blob:` URLs.
  - The CORS protocol of the Fetch Standard: the CORS check, the preflight, the CORS-preflight cache (section 9,
    "The CORS-preflight cache"), the exposed response headers, the opaque response of the mode `no-cors`, and the
    `null` origin after a redirect across two origins.
  - `XMLHttpRequest`: asynchronous and synchronous, the events, `timeout`, `withCredentials`, `upload` (the
    events only), and the response types `text`, `json`, `arraybuffer`, `blob`.
  - `navigator.sendBeacon`, `onLine`, `language`, `languages`, `cookieEnabled`; `document.cookie`.
  - `keepalive` (`fetch` with `keepalive: true`, and each beacon). The bodies of the `keepalive` requests of one
    document that are not complete are at most 64 KiB (`js::net::KEEPALIVE_BYTES`; the preflight of such a request
    holds the bytes of its body too). Above it `sendBeacon` gives false and `fetch` rejects with a `TypeError`.
    `netStart` counts the bytes of the body itself. When the document goes away, its `keepalive` requests go on
    (`Core::end_fetch`; `crate::keepalive`): the page drops their events and does not store the cookies of their
    responses. The script of the document does not run any more, so `net.js` gives `netStart` the state of the
    fetch of each `keepalive` exchange (`KeptFetch`), and the page continues the fetch in Rust with the rules of
    `net.js`: the request after a CORS preflight, and the redirects (at most 20; the CORS check, the response
    tainting, the preflight of a new origin, the `Origin` header, the credentials, and the change of the method).
    The requests of the documents that went away are at most 32 for a page, with at most 256 KiB of bodies
    (`KEPT_REQUESTS`, `KEPT_BYTES`). The documents of one origin hold at most one half of each, so one site does
    not take the place of the beacons of the next sites. A kept fetch ends 30 seconds after its document went
    away (`KEPT_MS`, the Clock of the host). The page cancels a request above these limits.
  - The body of each request is in the budget of the messages until the host gives the first event of the
    request (section 9, "The memory of messages and of Blob objects"). Without room the request does not go:
    `fetch` rejects with a `TypeError`, an `XMLHttpRequest` gets a network error, and `sendBeacon` gives false.
  A network event of such a request is one task of the page. The `load` event of the window does not wait for it.
- The Streams Standard (`js/streams.js`; the tests are `tests/streams.rs`). The table shows what the page has.

  | Part | State |
  |---|---|
  | `ReadableStream` with a default controller: the constructor, `locked`, `cancel`, `getReader`, `tee`, `pipeTo`, `pipeThrough`, `values`, `for await`, `ReadableStream.from` | implemented |
  | `ReadableStreamDefaultReader`, `ReadableStreamDefaultController` | implemented |
  | `WritableStream`, `WritableStreamDefaultWriter`, `WritableStreamDefaultController` (`signal`, `error`) | implemented |
  | `TransformStream`, `TransformStreamDefaultController`, with backpressure and with `cancel` of the transformer | implemented |
  | `pipeTo` and `pipeThrough` with `preventClose`, `preventAbort`, `preventCancel`, and `signal` | implemented |
  | `ByteLengthQueuingStrategy`, `CountQueuingStrategy` | implemented |
  | `TextEncoderStream`, `TextDecoderStream` | implemented |
  | `CompressionStream`, `DecompressionStream` (section 6, "DEFLATE and the compression streams") | implemented |
  | `Blob.stream()`, `Response.body`, `Request.body` | implemented: a byte stream of `Uint8Array` chunks of at most 64 KiB (the body of a `fetch` response: the parts that the network sends); a BYOB reader can read it |
  | `new Response(stream)` with `text`, `json`, `arrayBuffer`, `bytes`, `blob`, `formData`, and `clone` | implemented |
  | Readable byte streams: `type: 'bytes'`, `autoAllocateChunkSize`, `ReadableByteStreamController`, `ReadableStreamBYOBReader` (`read` with `min`), `ReadableStreamBYOBRequest` (`respond`, `respondWithNewView`), `getReader({ mode: 'byob' })`, the tee of a byte stream | implemented (the tests are `tests/byte_streams.rs`) |
  | A `ReadableStream` as the body of a `Request` (`duplex: 'half'`) | not implemented: the constructor throws a TypeError |
  | The body of a `fetch` response in parts while the network sends it | implemented (section 9, "The body of a response in parts") |
  | A stream of another document (of a frame) as the body of a `Response`, or as the destination of `pipeTo` and `pipeThrough` | not implemented: a TypeError (`pipeTo` gives a promise that rejects) |
  | The transfer of a stream with `postMessage`, `structuredClone` of a stream | not implemented: `DataCloneError` |
  | `WebSocketStream`, the stream of a `File` from the disk | not defined |

  A byte stream takes the buffer of each view that it gets (`enqueue`, `read` of a BYOB reader,
  `respondWithNewView`): the buffer of the script is then detached, as the standard says (TransferArrayBuffer;
  `transferToFixedLength` of the start). The queue of a byte stream holds ArrayBuffer objects of the heap, so the
  heap limit counts its bytes ("The heap limit" in section 9); the limit of the compression streams is for their
  memory of Rust only.

  The first write to a transform stream waits for the first read of its readable side: the high water mark of
  that side is 0, as the standard says. A page that awaits a write before it reads thus waits without an end,
  in this page as in each browser.
- Loading (the tests are `tests/dom_loading.rs`): `load` and `error` at a `link` with a style sheet and at an
  `img`, also for elements that a script inserts; each `img` gets one event for each source (`Core::note_image`; the
  comparison with Chrome is `crates/gloria-ref/tests/chrome/image-events.html`), and the images of `innerHTML` and of
  `cloneNode` load also outside of the tree, but not the images of a paste before its clean-up; `new Image()`, `img.complete`, `naturalWidth`, `naturalHeight`,
  `img.decode()`; `img.currentSrc`, `srcset`, `sizes`, `loading`, and `decoding` (the tests are `tests/images.rs`); `base href` for the scripts of the parser; `noscript` is not shown (scripts are on); the
  content of a `template` is inert; module scripts with static imports, JSON modules, `import()`, and
  `import.meta.url`, `import.meta.resolve`, and import maps. The page asks for the file of a module one time.
- The state of the page (`js/state.js`, `js/state.rs`, `storage.rs`; the tests are `tests/dom_state.rs`):
  `localStorage` and `sessionStorage` (for each origin, with a quota of 5 MiB of UTF-16 code units),
  `history.pushState`, `replaceState`, `state`, `popstate`, `hashchange` (the joint session history keeps
  50 steps, a state has at most 16 MiB, and the states have a budget: section 9, "The budget of the session
  history"), the setters of `location`,
  `location.replace` with its own navigation kind, `window.open`, `window.close`, `beforeunload` (the host asks
  the user only if the document has the sticky activation: an input event of the user came into it), `pagehide`,
  `unload`, `pageshow`, `visibilitychange`, `document.referrer`, the `pattern` attribute in the validation of a
  submission, and the `inputType` of deletions, of a paste, and of a cut.
- `isTrusted` is true for each event that the page makes, also when a function of the bindings dispatches it: such a
  function uses `S.dispatch`, never `dispatchEvent`. The event of `element.click()` is not trusted. A navigation to a
  fragment gives `popstate` (the state is `null`) and then `hashchange`; a step in the session history gives
  `hashchange` only if the two URLs differ only in the fragment, as in Chrome; `location.hash = text` does nothing if the
  document has the fragment already (tests: `crates/gloria/tests/event_trusted.rs`).
- A navigation to a fragment of the document is done in the call (HTML Standard, "navigate to a fragment"):
  `location.hash`, `location.href`, `assign`, `replace`, `navigation.navigate()`, and `click()` of a link
  (`S.fragmentNavigation` and `toFragment` in `js/navigation.js`, `fragment_link` in `js/events.rs`). The event
  `navigate`, the new entry, the URL, `history.length`, `:target`, the scroll offset, and `popstate` change before the
  call returns, and `hashchange` comes in a task of its own, as in Chrome. `$.state('push')` with `fragment` sets the
  target (`Core::set_target`) and scrolls (`Core::scroll_to_fragment`). A target in a closed `details` element or in
  `hidden=until-found` content waits for the page: `beforematch` and `toggle` are events, so `Page::reveal` shows it
  after the task, and then the page scrolls. A link of the user, a navigation of the host, and a navigation that
  another document asks for go through the same function in a task of the page (`Page::navigate_with`). A
  navigation to a fragment does not end a navigation to another document, and it gives no `beforeunload`, as in
  Chrome. A traversal to an entry of the same document stays asynchronous. The first `about:blank` document of a
  frame has no entry: its navigations to a fragment and its `history.pushState` replace the entry, as in Chrome (HTML
  Standard, "URL and history update steps"). The tests are
  `crates/gloria/tests/fragment_navigation.rs`; the lines of Chrome are in the test.
- A `popstate` listener that navigates to a fragment calls itself, as in Chrome. The limit of nested native calls ends
  that recursion with a `RangeError` (`tests/input_review.rs`). Another navigation that a listener of these events
  asks for runs after both events, not in them (`Core::acting`). The page does at most 100 actions
  (`MAX_ACTIONS`) after one task, and at most 1000 in one call of `pump` (`MAX_PUMP_ACTIONS`); the others wait for the
  next `pump`. The second limit is necessary because an action can make a task (the `hashchange` event of a navigation
  to a fragment), and each task does the actions after it (`tests/history_review.rs`). The timers have their own limit: one call of `pump` starts at
  most 1000 timer callbacks (`MAX_PUMP_TIMERS`), and it starts no more after their steps reach the step budget of
  one task (`Page::timers_left`). A script can make timers without a limit, so without it one call does not return to
  the host. The timers that do not run stay due, and `Pump::next_timer` is the current time (tests:
  `crates/gloria/tests/dom_scripts.rs`). The actions of a listener of `beforeunload`,
  `pagehide`, or `unload` run in the event, in one loop, and a navigation has no effect then (`Page::unload_events`).
  The actions from before the event wait, so the last navigation of a script wins (tests:
  `crates/gloria/tests/actions_review.rs`). A method that dispatches a
  trusted event checks the interface of `this`, and `initEvent` makes an event not trusted (tests:
  `crates/gloria/tests/input_review.rs`).

Not implemented:

- In the network interfaces: a way to stop the network while a script does not read the body of a response
  (the host interface has none); a stream as the body of a request; `integrity` of an import map; the cookies of the response of a `keepalive` request whose document went away;
  the `Referrer-Policy` header
  of a redirect; `statusText` of a network response (the host interface has no status text).
- The names in the column "absent on purpose" of the table below.
- Documents of a script: an XML document has no `CDATASection` nodes (a CDATA section is a text node), and no
  validation.
- `adoptNode` of an `Attr` object of an element does not change its node document: the node document of such an
  object is the node document of its element. A type selector matches an XHTML element of an XML document without regard to the case of its name.
  The entities of the internal subset of a document type declaration are not defined.
- `Range` is live (`crates/gloria/src/dom/ranges.rs`): a change of the tree or of a text moves its boundary points
  (DOM Standard, sections 4.2.3, 4.10, and 4.11). The boundary points of `Range` and `StaticRange` are host data. Each
  document has a weak list of its live ranges (`DocumentData::ranges`), so the ranges of a frame do not cost the page
  anything. The range knows its document and its number in the list (`RangeData::home`), and an entry with another number
  is old. An adoption moves the ranges to the list of the new document (`ranges::after_adopt`). A boundary point in an
  element keeps the child before it, so an insertion does not change the range: the offset comes from a cache for one
  version of the tree. A removal reads each live range of the document one time (`ranges::for_each`), and this work and the
  walk from a boundary point to the removed node count as steps of the task. The box of a range has the full box of each text node that the range
  touches: the offsets in a text node do not make it smaller.
- `Selection`: the selection has at most one range. The selection of a text control stays separate
  (`selectionStart`), and it gives no `selectionchange` event. `Selection.modify` is in section 7.
- A script of a document that the page parses now reads `history.length` without the entry of that document.
- `structuredClone`, the state of `history.pushState`, and each `postMessage` use one implementation of the
  structured clone algorithm (`serialize` and `deserialize` in `js/prelude.js`). It copies primitive values, plain
  objects, arrays, `Date`, `RegExp`, `Map`, `Set`, `ArrayBuffer`, typed arrays, `DataView`, Error objects,
  `DOMException`, the wrapper objects of primitive values, and cycles. Two views of one buffer share one buffer in
  the copy. `Blob` and `File` objects are copied with their type, their name, their time, and their bytes (see
  "The memory of messages and of Blob objects" in section 9). The geometry interfaces (`DOMRect`, `DOMPoint`, `DOMMatrix`,
  `DOMQuad`, and the read-only ones), `ImageData`, and `QuotaExceededError` are copied too (`S.cloned` in `js/prelude.js`
  has the list). A `CryptoKey` is copied with its bytes, its usages, and
  its `extractable` flag ("`crypto.subtle`" in this section). A function, a symbol, a DOM node, `FormData`, and
  each other platform object give `DataCloneError`. An object with the members or the prototype of a Blob is not a
  Blob: the clone reads the private state of the object. The transfer list moves `ArrayBuffer` objects and
  message ports.
- The page keeps the state of a history entry as text: the record list of the clone as JSON. Thus a `Map`, a
  `Date`, and a cycle are correct states, and a later document of the entry reads the same value.
- `MessageChannel` and `MessagePort` work in the one thread of the page. A message is a task. A port starts with
  `start()` or with an assignment to `onmessage`. A port that moves in a transfer list takes the messages that
  wait in it. `window.postMessage` sends to the same window or to the window of a frame (section 9, "Frames").
  `BroadcastChannel` sends to the channels of the origin in the documents and the workers of the page (section 9,
  "BroadcastChannel").
- The `storage` event does not fire: a page is one document, and the event is for the other documents of an origin.
- A `beforeunload` handler that returns a text does not ask the user: only `preventDefault()` and `returnValue` do.
- The back-forward cache: a document that comes back is loaded again (`pageshow` has `persisted` false).
- `HTMLScriptElement.supports` is true for `classic`, `module`, and `importmap`. There are no speculation rules.
- An import map (`<script type="importmap">` with its text in the document) gives the URL of a module specifier
  (`ModuleFiles::resolve` in `page.rs`; the tests are `tests/dom_modules.rs`). `imports` and `scopes` are
  implemented, with the keys that end with `/` and with the entries that block a specifier (a value that is not
  a URL). A scope applies to a module if the URL of the module is the URL of the scope or starts with it.
  A specifier that is not a URL and that no map has is an error: a relative specifier starts with `/`, `./`, or `../`.
  `import.meta.resolve(specifier)` gives the URL that `import` loads for the specifier in that module, and it
  throws a TypeError where `import` fails. The two use one function. The engine calls the page for the content
  of `import.meta` (`Vm::set_import_meta_hook`; `hooks.importMeta` in `js/net.js`).
  The URL of an inline module is the base URL of the document. The position of an error in it has that URL too.
  Not implemented: `integrity` and a map with `src` (the console log gets a warning with the text
  `not implemented`). A later import map adds only the specifiers that the maps before do not have; the standard
  also ignores a new entry for a specifier that a module resolved already. Two inline modules of one document
  share one `import.meta` object: the engine keeps one object for each module URL.
  The page does not check the MIME type of the file of a module.
  A module script that fails to load gets no `error` event at its element: the error goes to `window.onerror`.
  A module script runs in a task, so the GC does not collect while the body of the module runs.
- An image loads when its `src` or `srcset` attribute changes (`img.src`, `setAttribute`, `new Image()`), also when
  the element is not in the document.
- A `meta` element with `http-equiv="refresh"` that a script puts into the document, or whose attributes a script
  sets while it is in the document, starts the refresh after the task.
- An `iframe` shows a document of each origin. For a frame of another origin, `contentDocument` is `null` and
  `contentWindow` is the cross-origin window. The `sandbox` attribute is implemented. Section 9, "Frames", has
  the rule and the list of what is not implemented.
- Custom elements (`js/custom.js`; the tests are `tests/dom_custom_elements.rs` and `tests/custom_builtin.rs`):
  `customElements.define`, `get`, `getName`, `whenDefined`, and `upgrade` for autonomous custom elements and for
  customized built-in elements, `new` of a defined class, and the reactions `connectedCallback`,
  `disconnectedCallback`, `adoptedCallback`, and `attributeChangedCallback` with `observedAttributes`. A reaction
  runs before the function of the DOM that caused it returns (`node::record` calls the prelude). The parser does
  not run a script, so the page upgrades the elements of the parser before each script and at the end of the
  parse (`Page::upgrade_custom_elements`).
  - **Customized built-in elements.** `define(name, C, { extends })` makes a definition whose elements have the
    local name of `extends`. `extends` must be the name of an HTML element with an interface: a valid name of a
    custom element and a name with the interface `HTMLUnknownElement` give a `NotSupportedError`.
  - **The "is value".** An element keeps the name of its definition in Rust (`ElementData::is_value`,
    `dom::is_value`). The HTML parser and the XML parser read it from the `is` attribute of the tag.
    `createElement` and `createElementNS` read it from the `is` member of their options, and such an element has
    no `is` attribute. `new C()` gives the name of the definition. The value does not change after that: a
    script that sets, changes, or removes the `is` attribute changes no definition. A copy (`cloneNode`,
    `importNode`) has the value of its node. `innerHTML`, `outerHTML`, and `getHTML` write `is="value"` for an
    element with a value and without the attribute. The XML serializer does not write it.
  - **The lookup.** A definition applies to an HTML element if its local name is the local name of the element,
    and if the name of the definition is that local name (an autonomous custom element) or the "is value" of the
    element (`lookup` in `custom.js`). `:defined` does not match an HTML element that has a valid custom element
    name or an "is value" and that has no definition.
  - **The constructor.** `super()` runs the HTML element constructor steps. Each element interface has a native
    constructor function of its own (`element_constructor` in `js/mod.rs`), and the function gives the prelude
    the name of its interface. An autonomous definition must call `HTMLElement`; a customized built-in
    definition must call the interface of the element that it extends (`interface_name`). Each other call is a
    TypeError. The check reads no object of the page: a script that changes the prototype of an interface or of
    a class does not change the result. The element gets the `prototype` of `new.target`, or the prototype of
    the interface if that value is not an object.
  - **The form.** A customized built-in element is not a form-associated custom element. It has the behavior
    of the element that it extends in a form, it gets no form reaction, and `attachInternals` gives a
    `NotSupportedError` for each element with an "is value".
  - **`adoptedCallback`.** `node::insert` and `adoptNode` tell the prelude when a node gets another document
    (`node::adopted`, `hooks.customAdopted`). The reaction is in the queue after the `disconnectedCallback` of
    the removal and before the `connectedCallback` of the insertion. The custom elements in the content of a
    `template` element that moves get no `adoptedCallback`.
  - The reactions of all elements are in one queue. The standard has one queue for each element, so the order
    of the reactions of two elements can be different when a reaction changes the tree.
  Not implemented: `formStateRestoreCallback` (the page restores no state of a form). The pseudo-class
  `:defined` reads the state `ElementState::CUSTOM_DEFINED`, which the prelude sets when an element gets its definition.
- `attachInternals`, `ElementInternals`, `CustomStateSet`, and form-associated custom elements (`js/custom.js`,
  `js/internals.rs`; the tests are `tests/form_associated.rs`). The state of an element is in the element
  (`dom::CustomData`): the submission value, the validity flags, the validation message, the validation anchor,
  and a copy of the custom states. Thus `forms.rs` reads a form-associated custom element as it reads the other
  controls: the entry list, constraint validation, `form.elements`, the disabled state (`disabled` and a disabled
  `fieldset`), and `:disabled`. `:state(name)` matches an element whose `states` has the name.
  The copy of the custom states is a set: a `:state()` rule does not walk the states of an element.
  - The reactions `formAssociatedCallback`, `formDisabledCallback`, and `formResetCallback` go into the queue of the
    custom element reactions. The prelude compares the form owner and the disabled state of an element after each
    change of the tree that can change them (`formChange` in `custom.js`): an insertion or a removal of the element
    or of an ancestor, a change of `form`, `disabled`, or an `id`, and a new first `legend` of a `fieldset`. A move
    is a removal and an insertion, so an element that moves from one form to another gets `null` first.
    `form.reset()` and a reset button queue `formResetCallback` (`js::queue_form_resets`).
  - The cost: the checks run only after a definition with `formAssociated`. An insertion or a removal checks the
    elements of the subtree that moved. A change of an `id` checks the form-associated custom elements that have a
    `form` attribute (`tests/dom_time.rs`). The search for the form of a `form` attribute reads the table of the ids
    (`forms::form_owner`). If more than one element has the id, the search walks the document, and the walk counts
    as steps of the task (`tests/form_associated_review.rs`).
  - The constructor of an element that an upgrade constructs can use `setFormValue` and the other members, as the
    constructor of `new C()` can.
  - The validation anchor of `setValidity` counts only while it is a shadow-including descendant of the element
    (`forms::validation_anchor`). A script can move the anchor after the call, also into another document: then the
    element gets the focus and the message, as an element without an anchor does.
  - The "is value" exists only for `document.createElement(name, { is })` of an element without a definition.
  - The `ARIAMixin` members of `ElementInternals` that are strings keep their values; the page has no accessibility
    tree. The members that refer to elements are in "The ARIA properties" below.
- Shadow DOM: `attachShadow`, `ShadowRoot`, `HTMLSlotElement`, `assignedSlot`, `getHTML`, `setHTMLUnsafe`,
  `Document.parseHTMLUnsafe`, declarative shadow roots, and the style and event rules of shadow trees (section 3,
  "Shadow trees"; section 5, "The style sheets of shadow trees").
- `window.open` with the name of a frame navigates the frame and returns its
  window. With another name it gives the URL to the host (`PageEvent::OpenUrlRequest`) and returns `null`.

### The global object: implemented, or absent on purpose

A name that a page uses is in one of two groups. The first group does its work. The second group is not defined,
so the feature test of a page (`typeof X === 'undefined'`, `'X' in window`) gives the true answer. A name that is
present and does nothing is not permitted: a page then takes the wrong branch without a sign.
`crates/gloria/tests/dom_globals.rs` has the full lists and checks each name.

`crates/gloria/tests/interfaces.rs` compares each global name, each member of each interface, and each reflected
attribute of each element with Chrome: in a document of a secure context, in a document without one, and in a worker.
`interfaces/survey.js` writes the text, `interfaces/chrome.py` makes the text of Chrome (`chrome.txt`), and
`interfaces/accepted.txt` has the differences that stay. Each group of that file has its reason, and the groups of the
missing things are in the order of their use on pages. A new member needs no line there: the test fails if a line has
no difference any more. The pages `members-*.html` in `crates/gloria-ref/tests/chrome/` compare the behavior of the
members: the results, the errors, and the order of the events.

| Group of names | Implemented | Absent on purpose |
|---|---|---|
| Events | `Event`, `CustomEvent`, `UIEvent`, `MouseEvent`, `KeyboardEvent`, `FocusEvent`, `InputEvent`, `CompositionEvent`, `PointerEvent`, `WheelEvent`, `TextEvent`, `document.createEvent` with the `init` functions of the events, `TouchEvent`, `Touch`, `TouchList`, and `ontouchstart` (only on a device with a touch screen: section 7, "Touch"), `setPointerCapture`, `SubmitEvent`, `FormDataEvent`, `ErrorEvent`, `TransitionEvent`, `AnimationEvent`, `ToggleEvent`, `CommandEvent`, `CloseWatcher`, `ProgressEvent`, `MessageEvent`, `PopStateEvent`, `HashChangeEvent`, `PageTransitionEvent`, `StorageEvent`, `PromiseRejectionEvent`, `SecurityPolicyViolationEvent`, `ClipboardEvent`, `DragEvent`, `DataTransfer`, `DataTransferItem`, `DataTransferItemList`, `AbortController` | `TouchEvent` and `ontouchstart` on a device without a touch screen |
| Nodes and traversal | The node and element classes, `NodeFilter`, `TreeWalker`, `NodeIterator`, `XPathEvaluator`, `XPathExpression`, `XPathResult`, `MutationObserver` (also `WebKitMutationObserver`), `MutationRecord`, `HTMLDocument`, `RadioNodeList`, `HTMLFormControlsCollection`, `HTMLOptionsCollection`, `ValidityState`, `CaretPosition`, `document.caretPositionFromPoint`, `document.caretRangeFromPoint`, `MathMLElement`, `ResizeObserver`, `IntersectionObserver` (both give real notifications after each layout), `ResizeObserverEntry`, `ResizeObserverSize`, `IntersectionObserverEntry` (with its constructor), `Range`, `StaticRange`, `AbstractRange`, `Highlight`, `HighlightRegistry` (`CSS.highlights`), `Selection`, `getSelection`, `document.createRange`, `DOMParser`, `XMLSerializer`, `document.implementation`, `document.createAttribute`, `document.createAttributeNS`, `setAttributeNode`, `removeAttributeNode`, `getAttributeNodeNS`, `attributes.setNamedItem`, `attributes.removeNamedItem`, `lookupNamespaceURI`, `lookupPrefix`, `isDefaultNamespace`, `XMLDocument`, `ProcessingInstruction`, `customElements` and `CustomElementRegistry` (autonomous custom elements and customized built-in elements; `createElement` and `createElementNS` with the `is` member), `ShadowRoot`, `HTMLSlotElement`, `attachShadow`, `attachInternals`, `ElementInternals`, `CustomStateSet`, `getHTML`, `setHTMLUnsafe`, `Document.parseHTMLUnsafe`, `SVGElement` and the interface of each SVG element, the filter primitives too (section 6, "The SVG DOM"), `HTMLDialogElement`, `HTMLDetailsElement`, the rows and the cells of a table (`rows`, `cells`, `tBodies`, `insertRow`, `insertCell`, and the others), the interface of each HTML element of the standard (`HTMLOutputElement`, `HTMLMeterElement`, `HTMLProgressElement`, `HTMLLegendElement`, `HTMLObjectElement`, `HTMLEmbedElement`, `HTMLDataListElement`, `HTMLTableCaptionElement`, `HTMLTableColElement`, `HTMLDListElement`, `HTMLQuoteElement`, `HTMLModElement`, `HTMLTimeElement`, `HTMLDataElement`, `HTMLMapElement`, `HTMLPictureElement`, `HTMLSourceElement`, `HTMLTrackElement`, `HTMLParamElement`, `HTMLMenuElement`, `HTMLDirectoryElement`, `HTMLFontElement`, `HTMLFrameSetElement`, and the others) | `HTMLMarqueeElement` and `HTMLFrameElement` (a `marquee` and a `frame` element are `HTMLUnknownElement`) |
| Style | `getComputedStyle`, `matchMedia`, `MediaQueryList`, `MediaQueryListEvent`, `element.style`, `CSS.supports`, `CSS.escape`, `CSSStyleSheet`, `MediaList`, `CSSRuleList`, `CSSRule`, and `CSSStyleRule` (with `style` and `selectorText`) for a `style` element and a `link` element (`style.sheet`, `link.sheet`, section 5, "The sheet objects", `document.styleSheets`, `shadowRoot.styleSheets`, `insertRule`, `deleteRule`, `cssRules`) and for a sheet of a script (`new CSSStyleSheet()`, `replaceSync`, `replace`, `adoptedStyleSheets` of a document and of a shadow root), the rule classes of the cascade layers (`CSSLayerBlockRule` with `name`, `CSSLayerStatementRule` with `nameList`), `CSSFunctionRule`, `CSSFunctionDeclarations`, `CSSFontFeatureValuesRule`, `CSSImportRule` with `href`, `media`, `layerName`, `supportsText`, and `styleSheet`, `CSSStartingStyleRule`, `CSSScopeRule` with `start` and `end`, `CSSConditionRule` with `conditionText`, `CSSMediaRule` with `media` (`MediaList`), `CSSSupportsRule`, `CSSNestedDeclarations`, `CSSKeyframesRule`, `CSSKeyframeRule`, `CSSFontFaceRule`, `CSSPageRule`, `CSSMarginRule` with `name` and `style`, `CSSNamespaceRule` (section 5, "The rule objects"), `CSSContainerRule` with `containerName` and `containerQuery`, `CSSGroupingRule` with `cssRules`, `insertRule`, and `deleteRule`, `CSSCounterStyleRule` with `name` and the descriptors, `CSSPositionTryRule` with `name` and `style`, `CSSPropertyRule`, `CSS.registerProperty`, `FontFace`, `FontFaceSet` (`document.fonts`), `FontFaceSetLoadEvent` (section 6, "Web fonts"), the Web Animations API: `Animation`, `AnimationEffect`, `KeyframeEffect`, `AnimationTimeline`, `DocumentTimeline` (`document.timeline`), `AnimationPlaybackEvent`, `CSSAnimation`, `CSSTransition`, `element.animate`, `getAnimations` of an element, a document, and a shadow root (section 5, "Transitions and animations") | `ScrollTimeline`, `ViewTimeline`, `GroupEffect`, `SequenceEffect` |
| Network | `fetch`, `XMLHttpRequest`, `URL`, `URLPattern`, `FormData`, `Blob`, `navigator.sendBeacon`, `MessageChannel`, `MessagePort`, `BroadcastChannel`, `WebSocket`, `CloseEvent`, `EventSource` (section 9, "WebSocket and EventSource"), and the others of the list above | `navigator.serviceWorker` |
| Streams | `ReadableStream`, `ReadableStreamDefaultReader`, `ReadableStreamDefaultController`, `ReadableStreamBYOBReader`, `ReadableByteStreamController`, `ReadableStreamBYOBRequest`, `WritableStream`, `WritableStreamDefaultWriter`, `WritableStreamDefaultController`, `TransformStream`, `TransformStreamDefaultController`, `ByteLengthQueuingStrategy`, `CountQueuingStrategy`, `TextEncoderStream`, `TextDecoderStream`, `CompressionStream`, `DecompressionStream`, `Blob.stream()`, `Response.body` | `WebSocketStream` |
| WebAssembly | `WebAssembly` with `validate`, `compile`, `instantiate`, `compileStreaming`, `instantiateStreaming`, `Module`, `Instance`, `Memory`, `Table`, `Global`, `Tag`, `JSTag`, `Exception`, `CompileError`, `LinkError`, `RuntimeError` (section 9, "WebAssembly") | `WebAssembly.promising`, `WebAssembly.Suspending`, `WebAssembly.SuspendError` |
| Workers | `Worker` (a dedicated worker, classic or module; section 9, "Workers"). The names of the global scope of a worker are in `tests/worker_scope.rs` | `SharedWorker`, `ServiceWorker`, `Worklet`, `CSS.paintWorklet` |
| State | `localStorage`, `sessionStorage`, `history`, `location`, `document.cookie`, `indexedDB` with the `IDB` interfaces and `DOMStringList` (section 9, "IndexedDB"), `navigator.storage` and `navigator.locks` with `StorageManager`, `LockManager`, and `Lock` (only in a secure context), `cookieStore` with `CookieStore` and `CookieChangeEvent` (only in a secure context; section 9, "The Cookie Store"), `navigator.permissions` with `Permissions` and `PermissionStatus` (section 9, "Web Locks, the storage manager, and the permissions") | `caches`, `openDatabase`, `CookieStoreManager` |
| Window | `Window`, `Location` with `ancestorOrigins`, `History`, `navigation` with `Navigation`, `NavigateEvent`, and the other six interfaces (section 9, "The Navigation API"), `Screen`, `ScreenOrientation`, `BarProp`, `External`, `UserActivation`, `PluginArray` and `MimeTypeArray` (empty lists), `PerformanceTiming`, `PerformanceNavigation`, the timers, `requestAnimationFrame`, `requestIdleCallback`, `postMessage` (to the same window and to the window of a frame), `open`, `close`, `print` ("Printing" below), `scrollTo`, `scrollIntoView`, `getClientRects`, `window.self`, `top`, `parent`, `frames`, `length`, `frameElement`, `visualViewport` and `VisualViewport` (the notes below), `navigator.clipboard`, `Clipboard`, and `ClipboardItem` (only in a secure context: section 7, "The clipboard for scripts"), `iframe.contentWindow`, `iframe.contentDocument`, `iframe.sandbox`, the cross-origin window and its `location` for a frame of another origin (section 9), `name`, `status`, `navigator` and its interface `Navigator`, `performance` and its interface `Performance` (`now`, `mark`, `measure`, `getEntries`, `timing`, `setResourceTimingBufferSize`, `clearResourceTimings`), `PerformanceObserver`, `PerformanceNavigationTiming`, `PerformanceResourceTiming` (section 9, "Resource timing"), `PerformancePaintTiming`, `LargestContentfulPaint`, `LayoutShift`, `LayoutShiftAttribution`, `PerformanceEventTiming`, `EventCounts` (section 9, "The metrics of a page"), `scheduler` with `Scheduler`, `TaskController`, `TaskSignal`, and `TaskPriorityChangeEvent` (section 9, "The scheduler and the navigation entry"), `crypto.getRandomValues`, `crypto.randomUUID`, `crypto.subtle`, `SubtleCrypto`, and `CryptoKey` ("`crypto.subtle`" below), `console`, `reportError` | `SharedWorker`, `Notification`, `navigator.geolocation`, `navigator.connection`, `navigator.userAgentData`, `navigator.vibrate`, `navigator.wakeLock`, `navigator.getBattery`, `mediaDevices`, `credentials`, `share`, `PerformanceLongTaskTiming` |
| Sanitizer | `Sanitizer`, `Element.setHTML`, `ShadowRoot.setHTML`, `Document.parseHTML` ("The sanitizer" above) |
| Reports | `ReportingObserver`, `ReportBody`, `CSPViolationReportBody` (section 9, "The reports of violations") |
| Trusted Types | `trustedTypes`, `TrustedHTML`, `TrustedScript`, `TrustedScriptURL`, `TrustedTypePolicy`, `TrustedTypePolicyFactory` (section 9, "Trusted Types") |
| Media | `Image`, `Option`, `HTMLMediaElement`, `HTMLVideoElement`, `HTMLAudioElement`, `Audio`, `TimeRanges`, `MediaError`, `VideoPlaybackQuality`, `TextTrack`, `TextTrackList`, `TextTrackCue`, `TextTrackCueList`, `VTTCue`, `TrackEvent` (section 6, "Media elements") | `AudioContext`, `MediaSource`, `MediaKeys`, `MediaStream`, `VideoFrame`, `RemotePlayback`, `PictureInPictureWindow` |
| Canvas | `HTMLCanvasElement` (`getContext`, `toDataURL`, `toBlob`), `CanvasRenderingContext2D`, `CanvasGradient`, `CanvasPattern`, `Path2D`, `ImageData`, `TextMetrics`, `DOMMatrix` (in a document also `WebKitCSSMatrix`), `DOMMatrixReadOnly`, `DOMPoint`, `DOMPointReadOnly`, `DOMRect`, `DOMRectReadOnly`, `DOMQuad`, `OffscreenCanvas` (`getContext`, `convertToBlob`, `transferToImageBitmap`), `OffscreenCanvasRenderingContext2D`, `ImageBitmap`, `createImageBitmap`, `ImageBitmapRenderingContext`, `canvas.transferControlToOffscreen`; in a document and in a worker (section 6, "Canvas") | `WebGLRenderingContext`, `WebGL2RenderingContext`, `canvas.captureStream`, `drawFocusIfNeeded`, the events `contextlost` and `contextrestored` |
| Old browsers | `document.all`, `document.compatMode`, `document.characterSet`, `document.defaultView`, `navigator.javaEnabled()` (false), `document.execCommand()` and the `queryCommand` functions (section 7, "Editing hosts", has the list of the commands; each other command gives false), `window.event` | `attachEvent`, `ActiveXObject`, `XDomainRequest` |

Notes on the table:

- `canvas.getContext('2d')` gives the 2D context, and `getContext('bitmaprenderer')` gives an
  `ImageBitmapRenderingContext` (section 6, "Canvas"). For each other type it gives `null`, which is the answer of the
  standard for a context that is not supported.
- A `script` element that a script made has the "force async" flag of the standard (`dom::force_async`): `async` is true, and
  the script runs when its file is there. After `script.async = false`, the scripts run in the order in which they came
  into the document (`ScriptMode::InOrder` in `page.rs`; tests: `tests/dom_scripts.rs`).
- A script of the parser waits for the style sheets before it, because it can read the styles
  (`Core::sheets_block_scripts`; tests: `tests/script_sheets.rs`). This is true for a script without a file, for a script
  with a file, for `defer`, for a module, and for a script of `document.write`. The sheet must come from the parser
  (a `link` or a `style` element with `@import`), and its media queries must match. An `async` script does not wait.
- The setter of `document.domain` checks the name and changes nothing: each origin of Gloria is origin-keyed, as in
  Chrome.
- `document.all` is an `HTMLAllCollection` with the `[[IsHTMLDDA]]` slot (`HostObject::html_dda`, `Vm::new_html_dda`): it is
  false in a condition, and an old page reads `document.all.name` (tests: `crates/gloria-ref/tests/chrome/document-all.html`).
- `IntersectionObserver` clips a target only with the root, not with the scroll containers between them.
- `requestIdleCallback` runs its callback in a task of a timer: the page has no idle period of its own.
- `visualViewport` has the part of the layout viewport that the screen shows (section 7, "The visual viewport"). `height`
  follows the on-screen keyboard of the host (`Page::set_keyboard_height`, `Page::set_viewport`). The page dispatches the events at the end of a `pump`
  (`Page::visual_viewport_events`): `resize` after a change of the size in CSS pixels, and `scroll` after a change of
  `pageLeft` or `pageTop`, also by a script. Chrome dispatches `scroll` there only when a zoomed viewport moves in the
  page. Gloria dispatches it for each scroll, so a listener that reads `pageTop` gets the new value. `scrollend` does
  not go to this object. The tests are `crates/gloria/tests/visual_viewport.rs`.
- `new CSSStyleSheet()` makes a sheet for `adoptedStyleSheets` of a document or of a shadow root (section 5,
  "The style sheets of shadow trees"). The options `media` and `disabled` of the constructor work; `baseURL` does not.
- The element interfaces are in `js/mod.rs` (`INTERFACES`, `ELEMENTS`, and `PLAIN`), and their members are in
  `js/dom.js`. An `object` or an `embed` element loads no content:
  `contentDocument`, `contentWindow`, and `getSVGDocument()` give `null`. The `fieldset`, `object`, and `output` elements are barred from constraint validation:
  `willValidate` is false, `checkValidity()` gives true, and `setCustomValidity` shows only in `validity.customError`.
  The `form` getter of a `label` gives the form owner of its labeled control, of an `option` the form owner of its
  `select` element, and of a `legend` the form owner of its parent `fieldset` element. The default value override
  of an `output` element is in the bindings; the reset of a form resets it (`js::internals::queue_form_resets`).
  The tests are `tests/dom_elements.rs`.
- The popovers, the dialogs, the commands of the buttons, and `CloseWatcher` are in "The top layer" below.
- `requestFullscreen`, `exitFullscreen`, `fullscreenElement`, and `fullscreenEnabled` are in "The Fullscreen API" below.
- `crypto` takes its bytes from the `Entropy` interface of the host (docs/embedding.md, section 3.8). The same
  interface gives the seed of `Math.random`, the boundary of a multipart body, the names of `blob:` URLs, the keys
  of `crypto.subtle.generateKey`, and the seed of RSA-OAEP.
- `crypto.subtle` is the next part. The promise of `digest` resolves in a microtask: the page computes the digest at
  the call. `btoa` and `atob` are native functions.
  Measured in a release build for 100 kB (`tests/dom_hash.rs`): MD5 in the script of a page 25 ms, SHA-256 in
  the script of a page 91 ms, `btoa` and then `atob` 3 ms.
- `NodeIterator` does not move its reference node when a script removes that node.
- An error that no code of the page handles, and a promise that is rejected without a handler, give
  `PageEvent::ScriptError` and a line in the console log. Both have the URL, the line, and the column
  ("The positions of errors" in section 9).

### The top layer

HTML Standard, sections 4.10.6 (the commands), 4.11.4 (`dialog`), 6.3 (`inert`), 6.10 (the close watchers), and 6.12
(popovers); CSS Positioned Layout 4, "Top Layer". The state is in Rust (`crates/gloria/src/toplayer.rs`,
`DocumentData.top`), and the algorithms that call scripts are in `js/popover.js`. The expected logs of the tests are the
logs of Chrome 159. The tests are `crates/gloria/tests/popover.rs` and `tests/dialog_modal.rs`.

**The list.** Each document has a list of the elements of its top layer: the modal dialogs and the popovers that show
(`auto`, `hint`, `manual`). A hint popover whose parent is an auto popover is in the list of the auto popovers. An
element that goes out of the tree leaves the list without events, and the popovers over it leave it too. A popover that
a listener shows while another popover hides goes away too, as in Chrome. A script controls the length of the list, so
an operation for one element does not read the full list (`toplayer::Ordered`); a list for the bindings counts as steps.

**The source.** `source` of a `ToggleEvent` and of a `CommandEvent` is the element that the listener can see: a button in
a closed shadow tree gives the host of the tree.

**The style.** An element of the top layer has the state `MODAL` or `POPOVER_OPEN` (`ElementState`). The cascade gives
it `position: absolute` in place of `static` and `relative`, `display: block` in place of `contents`, and the style of
its `::backdrop`. The default styles are in `css/ua.rs`, as in the standard.

**The boxes.** `tree::build_all` puts the boxes of the top layer into a list of their own (`Boxes::top`): the box of a
backdrop, then the box of its element. The viewport lays them out after the document, so no ancestor clips them, and
no transform or opacity of an ancestor applies. Their `order` starts at `TOP_ORDER`: the paint and the hit test put them
over each `z-index` of the document. A press on a backdrop has the element of the backdrop as its target.

**Inert content.** `toplayer::is_inert` is the one check: the `inert` attribute of an element or of an ancestor in the
flat tree, and all elements outside of the topmost modal dialog. An inert element is not in the hit test, it cannot
have the focus, and it loses the focus at the next update of the layout. An element that loses its box loses the focus
too. A script can still call `click()`. `toplayer::InertNodes` has the answers for many nodes: the hit test reads each
ancestor one time.

**The focus.** A popover moves the focus only to an element with `autofocus`. A dialog gives the focus to such an element,
or to its first element that can have it, or to itself. The focus goes back to the element that had it. The Tab key
goes from the button of a popover into the popover, and then to the element after the button
(`input::focus::sequential_focus_order`). The focus of a document is an element of that document: `set_focus` does nothing
for an element that moved to another document.

**The close requests.** The Escape key goes to the page as `keydown`, then to a drop-down list, and then to the last group
of the close watchers (`Page::close_request`). A popover, a dialog that permits it (`closedby`), and an object
`CloseWatcher` each have a watcher. A new group needs an action of the user, so one press closes all things that a
script opened without one. `cancel` can be canceled only one time for each action of the user. The host has no other
close request: a host with a button "back" sends the Escape key.

**The light dismiss.** A press that starts and ends outside of a popover hides it after `mouseup` and before `click`. A
press on its button does not. A dialog with `closedby=any` closes in the same way, and the press gives no `click`.

**The commands.** `commandfor` and `command` work for `show-popover`, `hide-popover`, `toggle-popover`, `show-modal`,
`close`, `request-close`, and for a name that starts with `--` (only the event). A button of a form with a command and
without a `type` does nothing, as in Chrome.

**The implicit anchor.** The element that opened a popover (the button, or `source` of `showPopover`) is the implicit
anchor of the popover (section 6, "Anchor positioning").

**The end of a dialog or of a popover** (CSS Positioned Layout 4, section 3.3). An element that closes keeps its place in the top
layer while a transition of `overlay` with `allow-discrete` runs. It has the state `LEAVING` in this time (`toplayer::leave`): `:modal` and
`:popover-open` do not match, the element is inert, and the pointer does not hit it or its backdrop. The rules of the engine for the layer use
the pseudo-classes `:-internal-modal-layer` and `:-internal-popover-layer`, which a page cannot write. After each cascade
pass, `toplayer::settle` takes out the elements whose style has `overlay: none`. A page cannot set `overlay`: the value is
`auto` only in the top layer. An element leaves at once if no style of the thread has `allow-discrete`
(`properties::has_discrete_transitions`), and an element leaves the full screen at once.

Not implemented: the attribute `anchor`, and the interest invokers (`interestfor`). `:autofill` parses and matches nothing. `:lang()` does not read `<meta http-equiv=content-language>`.

### The Fullscreen API

Fullscreen API Standard. The state is in Rust (`crates/gloria/src/fullscreen.rs`), and the promises are in `js/popover.js`. The
tests are `crates/gloria/tests/fullscreen.rs`.

**The host.** Only the host has a screen. `Page::set_fullscreen_supported` is off by default, and `fullscreenEnabled` is
false then. A request gives `PageEvent::FullscreenRequested` with the origin of the document that asked, and it waits for
`Page::set_fullscreen`. More requests before the answer give no event. If the page is on the full screen, the next request
needs no answer.

**A request** needs each of these conditions, or the promise gets a `TypeError` and the element gets `fullscreenerror`:

- The element is an HTML element that is not a `dialog`, or the element `svg` or `math`. It is in the document and is not an
  open popover. The page examines this again at the answer.
- The user did something in the document in the last 5 seconds. One action permits one request or one picker (`Core::picker_spent`).
- Each `iframe` around the document permits it (`fullscreen::enabled`): the feature `fullscreen` of `allow`, or
  `allowfullscreen`. Without them, only a document of the same origin has the feature. The page reads the attributes at
  the time of the request.
- At most 256 calls wait.

**The elements.** The element is in the top layer of its document (`TopKind::Fullscreen`) and matches `:fullscreen`. Each `iframe` around its
document is on the full screen of its own document too. The root element only matches `:fullscreen`: its box stays the
box of the document, under the top layer. The popovers that do not contain the element hide.
`fullscreenElement` of a document or a shadow root gives the element that this tree can see.

The visual viewport has its smallest scale on the full screen, so that the screen shows the full element. It stays the
smallest one when the size of the screen or the viewport tag changes, until the user zooms. The zoom of the user before
the full screen comes back at the end.

**The end.** `exitFullscreen` takes the topmost element away, and the next element shows. If it was the last one, the document
around the frame leaves too. An element that leaves the document, a document that goes away, the host, and the Escape
key end it. The script gets no `keydown` for that key, so it cannot stop the user. `PageEvent::FullscreenEnded` tells the host.

**The order.** `Page::fullscreen_steps` runs before the animation frames of a `pump`. The promise settles, and then the
events `fullscreenchange` come, from the outer document to the inner one.

Not done: the `Permissions-Policy` header, the names with the prefix `webkit`, and `:fullscreen` for the host of a shadow tree
that has the element.

### Printing

`window.print()` gives `PageEvent::PrintRequested` with the origin of the document (tests: `crates/gloria/tests/print.rs`). The
host prints, or it ignores the event: then nothing happens, and no script gets an event. `Page::begin_print` and
`Page::end_print` dispatch `beforeprint` and `afterprint` at the window of each document.

- A call before the `load` event waits for it. More calls in that time are one request.
- One action of the user permits one request, and a page gets one without an action (`Page::print_spent`). Thus a listener of
  `afterprint` cannot ask without an end.
- A sandboxed document needs `allow-modals`.

Not done: `@media print`, `@page`, the break of the layout into pages, and a request to print only the document of a frame.

### The ARIA properties

`Element` and `ElementInternals` have `ARIAMixin`: `role`, the strings (`ariaLabel` and the others), and the properties that refer to
elements (`ariaLabelledByElements`, `ariaDescribedByElements`, `ariaControlsElements`, `ariaOwnsElements`, `ariaFlowToElements`,
`ariaDetailsElements`, `ariaErrorMessageElements`, `ariaActiveDescendantElement`). They are in `js/custom.js` and `js/refs.rs`. The tests are
`crates/gloria/tests/aria.rs`; `tests/aria/elements.txt` has the results of Chrome.

- The elements that a script set are in the element (`dom::ElementData::references`). The attribute gets the empty text. Each
  later write or removal of the attribute in the tree removes them. `popoverTargetElement` and `commandForElement` use the same functions.
- The getter gives only elements in the tree of the element or in a tree around it (a shadow-including ancestor). Thus a property
  does not give an element of a shadow tree to the code outside. An element that comes back into the scope shows again.
- The collector keeps the elements of such a property as long as the element lives. The references of the standard are weak; a script sees
  the difference only with `WeakRef` and `FinalizationRegistry`.
- Without such elements, the getter finds the IDs of the attribute in the tree of the element. It walks the tree one time for more than two IDs.
- A getter gives the same frozen array until the list changes.
- Two differences from Chrome: `ElementInternals` has the same rule for the scope (HTML Standard, "reflecting content attributes in
  IDL attributes"), and a list keeps an element that is in it two times. The page has no accessibility tree, so the values have no
  other effect.

### XPath

`document.evaluate`, `createExpression`, `createNSResolver`, `XPathEvaluator`, `XPathExpression`, and `XPathResult` are done
for XPath 1.0 (`crates/gloria/src/xpath/`, `js/xpath.rs`, `js/xpath.js`). The tests are `tests/xpath.rs`. The two
pages in `tests/xpath/` write one line for each case, and the two text files have the lines of Chrome. After a
change of a page, run it in Chrome and write its text file again. The test names each case with another result.

**The parts.** `xpath::parse` makes the syntax tree of a text and the list of its prefixes. The bindings ask the
resolver of the script for the namespace of each prefix, one time, after the parse and before the evaluation.
`xpath::eval` calculates the value. It calls no script, so the tree does not change while it runs. A node set is a list
of `Item` (a node, or an attribute of an element) in document order without a double entry.

**HTML documents.** A name without a prefix is the name of an HTML element. The names of HTML elements match without the
case of the ASCII letters, also with a prefix. An element of another namespace (`svg`) or without a namespace needs a prefix
or `local-name()`. The name of an attribute of an HTML element matches in lower case, as `getAttribute` reads it: `@ID` finds
`id`. With a prefix, the case of an attribute counts. In an XML document, a name without a prefix has no namespace, and
the case counts.

**The result.** An iterator is invalid when a node, an attribute, or a text of its document changed
(`DocumentData::tree_changes`). A snapshot keeps its nodes.

**The limits.** An expression has at most 64 KiB and 128 levels of parentheses, predicates, and calls: more is a
RangeError. A list of operators or of steps has no depth. Each node that the evaluation visits is a step of the task, and
each expression that it calculates for a node too. The bytes of the texts count. `Eval::held` counts the bytes of the lists and of
the texts that are in memory: they must fit below the heap limit (`Vm::heap_room`). `id()` uses `dom::id_element`, which
counts the walk that it needs for a shadow tree or for an ID that two elements have: a native function that finds an
element by its ID uses it too. `tests/dom_review.rs` has the attack tests of an independent review. Its random expressions are
compared with the results of Chrome (`tests/dom_review/xpath.txt`).

**The time.** `//a` is one walk of the tree: the parser makes `descendant::a` from the two steps if no predicate reads the
position. For many context nodes, a walk of an axis stops where another walk was before. Thus `//div//span`,
`//a/ancestor::div`, and `//a/following::b` visit each node one time. Two node sets are compared with a table of their texts.
An expression that reads a set for each node (`//a[. = //b]`) has the product of the two sizes.

**The differences from Chrome.**

- A set has the document order for each result type. Chrome does not sort the result of a reverse axis or of a union.
- The text of a number has the shortest digits and no exponent (XPath 1.0, section 4.2). Chrome gives six digits.
- `string-length`, `substring`, and `translate` count the characters of Unicode (section 3.6), not UTF-16 units.
- An exception of the resolver goes to the caller. Chrome gives a `NamespaceError`.
- An `Attr` object without an element cannot be the context: `NotSupportedError`.
- The root of a path that starts at an attribute is the document (XPath 1.0, section 2). In Chrome, the attribute is the root.

The namespace axis is always empty, as in Chrome. A variable (`$x`) is an empty string: the interfaces give no
variables.

### `crypto.subtle`

The functions of the Web Cryptography API for a page that derives a key from a password, or that encrypts a password
with the public key of its server. A document and a worker have them. `js/crypto.js` has the conversions and the order of
the steps, `js/crypto.rs` has the keys, and `crates/gloria/src/crypto/` has the algorithms. All of it is code of this
repository without `unsafe`.

| Algorithm | Operations | Formats of a key |
|---|---|---|
| SHA-1, SHA-256, SHA-384, SHA-512 | `digest` | |
| AES-CBC, AES-CTR, AES-GCM | `encrypt`, `decrypt`, `wrapKey`, `unwrapKey`, `generateKey`, `importKey`, `exportKey` | `raw`, `jwk` |
| AES-KW | `wrapKey`, `unwrapKey`, `generateKey`, `importKey`, `exportKey` | `raw`, `jwk` |
| HMAC | `sign`, `verify`, `generateKey`, `importKey`, `exportKey` | `raw`, `jwk` |
| PBKDF2, HKDF | `deriveBits`, `deriveKey`, `importKey` | `raw` (import only) |
| RSA-OAEP | `encrypt`, `wrapKey`, `importKey`, `exportKey` | `spki`, `jwk` (public keys only) |
| RSASSA-PKCS1-v1_5, RSA-PSS | `verify`, `importKey`, `exportKey` | `spki`, `jwk` (public keys only) |
| ECDSA with P-256 | `verify`, `importKey`, `exportKey` | `raw`, `spki`, `jwk` (public keys only) |

**No private asymmetric keys.** The operations with a private key of RSA or of a curve (`decrypt` and `unwrapKey` with
RSA-OAEP, `sign` with RSA and ECDSA, ECDH, the generation of a key pair, the format `pkcs8`, and a JSON Web Key with
`d`) reject with `NotSupportedError`. They need arithmetic with big numbers in constant time and a review, and the
repository has neither. The arithmetic of `bignum.rs` and `ecdsa.rs` has branches that depend on the exponent and on the
scalar, so it must not get a secret one. The curves P-384 and P-521 are not supported, and a point in the
compressed form is a `DataError`.

**What is constant time.** "Constant time" here means: no branch and no memory address depends on the secret. No
test measures it, and the compiler gives no guarantee.

- AES is bitsliced: it calculates the S-box with logic operations, and it has no table. The key schedule, CBC, CTR, GCM,
  and the key wrap use it. GHASH uses integer multiplications and no table.
- SHA, HMAC, HKDF, and PBKDF2 have no branch that depends on the data. The lengths are not secret.
- The comparison of a tag, of a MAC, and of the check value of the key wrap reads all bytes (`crypto::equal`).
- The check of the padding of AES-CBC is not protected against a padding oracle: the API itself tells a script that the
  padding is not valid (`OperationError`).
- RSA and ECDSA work with public values and are not constant time. RSA-OAEP has one secret, the padded message. The
  exponentiation has branches on the exponent, which is public, and the multiplication has no branch on the message.
- The conversions of a key to and from base64url, hexadecimal, and JSON are not constant time.
- The engine does not clear the memory of a key when it frees the key.

**A key.** A `CryptoKey` object is a host object, and the bytes of the key are only in its host data. Each operation
reads the algorithm, the usages, and the `extractable` flag from there. The objects that the attributes `algorithm` and
`usages` give are copies: a script can change them, and the key does not change. A script gets the bytes only from
`exportKey` and `wrapKey`, and both need the flag. The structured clone gives a key to another document, to a worker,
to a channel, and to the state of the history. The flag and the usages stay. In one heap the clone is a new object. For another
heap the bytes are in a buffer of the message, and no script gets that buffer; Rust checks them when they arrive
(`unpack`). The bits for a derived key and the bytes of a wrapped key never resolve a promise inside of the bindings:
a promise reads `then` of its value, and a script can define `then` on `Object.prototype`.

**The arguments.** The conversion of a dictionary reads its members in the alphabetical order, and it copies the bytes of
each buffer after the last getter. The copy of the data comes after that. A getter that detaches a buffer gives an
empty buffer, not an error of the memory. The name of an algorithm ignores the case of ASCII letters only. A secret key
without a usage is a `SyntaxError`, and this check is the last one: an error of the length or of the data comes first.
A number of a JSON Web Key with a leading zero byte is a `DataError` (RFC 7518, section 2).

**The work.** Each operation counts its work as steps of the task, with the costs of `js/crypto.rs` (one step is about 5 ns).
An AES-CBC encryption has 150 steps for each block, so the default budget is sufficient for about 20 MB in one task.
The conversion of a JSON Web Key has one step for each byte of its texts, and each use of a key counts the copy of its
bytes. All operations except PBKDF2 run in the call. PBKDF2 runs in parts of 4 000 000 steps (about 25 000 iterations, 20 ms),
or of half the step budget if that is less. The first part runs in the call, and each other part is a new task of a timer. The
page can paint and handle events between them, and a new document stops the work. `clearTimeout` and
`cancelIdleCallback` stop only the timers of scripts (`clearScriptTimer` in `prelude.js`): a script that clears each id
does not stop a derivation, the message of a port, or the time limit of a request. A salt counts one time, not for each block of the
result. `cargo test --release -p gloria --lib -- --ignored --nocapture crypto::tests::times` prints the times.

**The limits.** A modulus of RSA has 512 to 16384 bits, and an exponent has at most 33 bits and is odd and more than 1: each other key is a
`DataError`. The results and the keys count for the heap limit (a `RangeError`).

**Secure contexts.** The standard defines `crypto.subtle` only in a secure context. Gloria defines it in each document and
in each worker, as it did for `digest`: the first use is the login page of a network, and such a page often has the scheme `http:`.

The tests are the unit tests of `crypto/*.rs` (the official vectors, with their sources), `tests/subtle.rs`, the
attack tests of `tests/subtle_security.rs`, and the tests of an independent review (`tests/subtle_review.rs`).

### Downloads

The page writes no file. `PageEvent::Download` gives a file to the host (`crates/gloria/src/download.rs`; tests:
`crates/gloria/tests/downloads.rs` and the unit tests of the module). Three things make this event:

- **A link with a `download` attribute** (`a`, `area`, and `a` of SVG) with a `data:` URL, with a `blob:` URL of the origin
  of the document, or with a URL of this origin (`Page::download_link`). The page does not navigate. For another
  origin the attribute has no effect, and the link navigates, as in Chrome.
- **A response of a navigation with `Content-Disposition: attachment`**, or with a type that is not known. The parameter
  `filename*` (RFC 8187) is better than `filename`. A value of `filename` can be UTF-8 bytes or the escapes of a URL.
- **A response of a navigation that the page cannot show.** `UnsupportedContent` comes first.

Rules:

- The document stays, and the session history does not change. A navigation ends with `NavigationAborted`. The other
  events of a navigation in a frame stay in the page, but `Download` goes to the host from each frame.
- A response with a status of 400 or more is not a file. The header has no effect then.
- **The bytes.** `data` has the bytes for `blob:`, for `data:`, and for the response of a form with POST. A second POST can
  repeat an action of the server, so the page reads this response, up to 64 MiB. For a GET request the page stops the
  load at the headers, and `request` has the URL, the cookies, and the headers for the request of the host.
- **A `blob:` URL** gives its bytes at the time of the click (`Action::SaveBlob`): most pages revoke the URL after
  `click()`. The host shares the bytes (`FileData`), and they stay in the Blob budget until the host drops them. The bytes
  of a `data:` URL and of a response count there too. A `data:` URL without room gives no file.
- **The name** is never a path. `clean_name` replaces the characters of a path and the characters that Windows does not
  permit. It removes each control character and each mark of the direction, so `gpj.exe` cannot look like another type. A name has at
  most 200 bytes and keeps its extension. A name without an extension gets one for a type of the list in `extension_of`.
- **The limit.** One action of the user permits 10 files (`Page::set_download_limit`). Without an action in the last 5
  seconds, the page gives one file. Only an action of the user and `Page::navigate` start the count again, so a page
  that navigates itself gets no more files. The page knows the answer before it parses a `data:` URL, because a script
  can click a link with a long URL in a loop.
- **The sandbox.** A document without `allow-downloads` gets no file, and it cannot use the navigation of another frame
  for it (`Asker::no_downloads`). `DownloadBlocked` gives the reason.

Not done: the encoded words of RFC 2047 in `filename`, and a document from a `blob:` URL (a link without `download`).

### The icons and the theme color

`Page::page_info` gives a host what the document of the top frame says about its look in the frame of a browser
(`crates/gloria/src/icons.rs`; tests: `crates/gloria/tests/icons.rs`).

- `Core::collect` reads the `link` and `meta` elements of the document in its walk. The elements of a shadow tree and of a
  frame do not count. `PageEvent::PageInfoChanged` comes when the result is different, also after a change of the device.
- **The icons.** `rel` has `icon` (also in `shortcut icon`), `apple-touch-icon`, or `apple-touch-icon-precomposed`. An icon
  is not in the list if its `media` does not match, or if its `type` is a type that the engine does not decode. A page
  with the scheme `http:` or `https:` and without `rel=icon` has `/favicon.ico` of its server. The host selects the icon.
- **The theme color** is the first `<meta name=theme-color>` with a color whose `media` matches.
- **The manifest** is the URL of the first `<link rel=manifest>`. The page does not read the file.
- **The schemes.** The URL of an icon or of the manifest has the scheme `http`, `https`, `data`, or the scheme of the
  document: a page of the network gives the host no `file:` URL and no `javascript:` URL.
- **The load.** The page loads an icon only after `Page::request_icon`. The request is the request of an `img` element: the
  directive `img-src`, mixed content, the blocked ports, the cookies with their `SameSite` rules, `crossorigin`,
  `referrerpolicy`, the HTTP cache, and the headers are the same. The load does not hold the `load` event, and it has no
  entry in the performance timeline, so no script sees it.
- **The image.** An ICO file gives the smallest image that has the wanted size, or its largest image. An SVG file gives a
  drawing with the wanted size. `decode_icon` refuses a file above 4 MiB and an image above 1024 pixels for each side.
- **The limits.** The page reads 64 elements with 1 MiB of text. At most 16 icons load or wait for `take_icon`.

### The text search

`Page::find` is the "find in page" function of a browser (`crates/gloria/src/find.rs`; tests: `crates/gloria/tests/find.rs`
and the unit tests of the module). The rules of the text are the results of `window.find` of Chrome 159 for the list of
cases in the first test.

**The text.** The walk follows the flat tree with the styles of the last layout, and it keeps its own stack.

- The text of one inline formatting context is one piece. A block, a float, a box that is out of the flow, an inline block,
  `br`, a ruby annotation, a kept line break, and an element that is one piece (`img`, `svg`, `canvas`, `iframe`, `select`) end it.
- White space collapses as in the layout. The soft hyphen and the characters without a width do not count.
- The search reads the values and the placeholders of the text controls, the labels of the buttons, and the options of a list
  box. It does not read the value of a password field, the list of a closed `select`, generated content, the text of an SVG
  drawing, and the content of an `inert` element. Chrome finds the text of an SVG drawing.
- It reads the content of `hidden=until-found` and of a closed `details` element. It does not read other content without a box.

**The comparison.** The two texts go through one function (`fold`): NFKD, no accents, one case, hiragana for katakana, and
straight quotation marks. With `match_case` it is NFD with the case and the accents, and `text-transform` applies. A match has
whole characters of the source. `whole_word` uses letters, digits, and marks. A letter of Chinese or Japanese is a
word of its own, because there is no dictionary.

**The order.** The matches of a document come first, then the matches of its frames, in the order of the frames. The active
match is a place in the folded text of one document, not a node. When the page changes, the search reads the changed document
again: the same part of the same node stays active, or the next match.

**The start.** A new search starts at the active match of the search before, else at the selection, else at the start of
the page. It does not start at the first match that the viewport shows.

**The limits.** One call has 1 Mi steps: each node, each byte of text, and a part of the length of the text to find for each
candidate. Then `FindResult::complete` is false, and `pump` continues and asks for its next call. The page keeps at most
100000 matches and 400000 parts (`FindResult::limited`). The text to find has at most 4096 bytes after the folding. The marks of
the paint count for the layout limit. `Core::mark_matches` starts at the active match and goes to both sides, until the
work or one eighth of the free memory of the layout limit is used. Then only the matches around the active match have a
highlight.

**The paint.** A match has a background and a text color in a clip above the selection and the highlights of scripts. The active
match is orange, and the others are yellow. A match in an element with the dark color scheme has dark yellow and white text.
The page paints the matches of a text control with its text (`input::text::paint_marks`).

**The view.** The active match scrolls to the center of each scroll container that does not show it, of the viewport, and of
the viewports of the frames around it. Before this, `Page::reveal` runs the "ancestor revealing algorithm" of the HTML
Standard: a trusted `beforematch` event, then the `hidden` attribute goes away, and a closed `details` element gets `open`. The
navigation to a fragment uses the same function.

**What a script sees.** Scripts see the scroll, `beforematch`, and the changed attributes, as in Chrome. They see no other
sign: the search changes no selection, no focus, and no style. `Page::end_find(true)` selects the active match,
as Chrome does when the user closes its find bar. The numbers go only to the host, because they tell about frames of other origins.

`window.find` is not defined: no standard has it.

### The shown HTML

`Page::shown_html` gives a host the content of the page for a program that reads, for example an agent or a converter
(`crates/gloria/src/shown.rs`; tests: `crates/gloria/tests/shown.rs`). The result is HTML with a small set of elements.

**The walk** follows the flat tree with the styles of the last layout, and it keeps its own stack. The result has the content
that scripts made, and the content of each shadow tree, also of a closed one.

- It does not have content with `display: none`, text with `visibility: hidden`, content that `content-visibility: hidden` skips,
  and the content of a closed `details` element. The marks of `-webkit-text-security` stay marks.
- It has text that is there but is hard to see: `opacity: 0`, a place outside of the viewport, the color of the background. Many
  pages show such text after a scroll. A host must not take the result for what a user saw.
- It does not have generated content, the text of an SVG drawing, and the content of frames. The program that reads does not see
  from which origin a text comes, so a frame must not be in the text of the page.
- `text-transform` does not apply: a reader wants the text of the author.

**The elements.** The elements with a meaning for a reader keep their names (`KEPT`). Another element is a `div` if its box is a
block, and only its content is in the result if not. `role=heading` is a heading, and `role=button` is a button. A line break that
the page keeps is a `br` outside of a `pre`.

**The attributes.** `href` of a link is the absolute URL. A `javascript:` URL is not there: that link is text. `alt` of an image,
`role`, and the `aria-label` of a link and of a button stay. A control has its type and its name in `aria-label`: from
`aria-label`, its label, `title`, `placeholder`, or `name`. It never has its value.

**The limit.** The caller gives a number of bytes. The walk starts no node above it, and each element gets its end tag. One text
node or one attribute can go above the limit. A document that the page refused at the layout limit gives nothing.

### Interaction, forms, and navigation

The tests: `crates/gloria/tests/interaction_*.rs` (85 tests with `FixedText`, `ScriptedNetwork`, and `ManualClock`), the unit
tests of `input/edit.rs`, and the script test in `crates/gloria-ref/tests/pages.rs`.

Implemented:

- The focus: the focusable areas, the order of Tab and Shift+Tab with `tabindex`, the focus by a pointer press on the nearest
  focusable ancestor, `autofocus`, labels (`for` and nesting), `:focus`, `:focus-visible`, `:focus-within`, a focus ring in
  the user agent sheet, and the scroll of the viewport that shows the element. A press on an element does not scroll
  the viewport, because the element is already below the finger or the pointer (`Page::focus_by_press`). A text control
  is the exception: it must come above the on-screen keyboard.
- The selection of a document by the user, `user-select`, `::selection`, the `selectstart` and `selectionchange`
  events, and the `copy`, `cut`, and `paste` events (section 7, "The selection of a document"; tests:
  `crates/gloria/tests/selection_user.rs`).
- Editing hosts: `contenteditable`, `document.designMode`, the keys that edit, the input events, undo and redo, the
  editing commands, and the paste (section 7, "Editing hosts"; tests: `crates/gloria/tests/contenteditable.rs`).
- Text controls: committed text, composition, the caret by grapheme cluster and by word, Home and End, lines in a text area,
  the selection by Shift and by a drag, a word by two presses and all by three presses, select all, Backspace and Delete,
  copy, cut, and paste, `maxlength`, `readonly`, `disabled`, `placeholder`, the mask of a password, horizontal scroll in a
  one-line field, vertical scroll in a text area, a caret that blinks, and Enter as implicit submission.
  - `text-align` moves each line that is narrower than the content box. `start` and `end` follow the `direction`
    of the control. A line that is wider than the box starts at the left edge, so the control scrolls. The
    placeholder has the same place.
  - Undo and redo (`input/history.rs`; tests: `crates/gloria/tests/interaction_undo.rs`). Each text control has a
    history of its states: the value and the selection before each edit. Ctrl+Z or Meta+Z takes back an edit, and
    Ctrl+Y, Ctrl+Shift+Z, or Meta+Shift+Z does it again. A host with its own menu calls `Page::undo` and
    `Page::redo`. The `input` event has the `inputType` `historyUndo` or `historyRedo`.
    Characters that the user types one after the other are one entry, and so are deletions one after the other;
    a move of the caret ends the entry. A new edit removes the entries for redo.
    The history is for the edits of the user: when a script or a reset changes the value, the history of the
    control is empty again, because its entries do not agree with the value.
    The limits: 100 entries and 1 MiB of text for one control (the oldest entries go away first), and the
    histories of 16 controls for one page.
- The slider of `input type=range` (`input/slider.rs`; tests: `crates/gloria/tests/interaction_range.rs`). The page
  paints a track and a thumb into the content box, so the size, the margin, and the border of the author apply.
  - A press of the primary button puts the thumb below the pointer and starts a drag. The drag follows the pointer
    also outside of the box. Each change of the value fires an `input` event. The release fires a `change` event if
    the value is not the value at the press.
  - The keys: the arrows move by one step, Page Up and Page Down by the larger of one step and one tenth of the
    range, Home and End go to the limits. A key that changes the value fires `input` and `change`. A slider with
    `step=any` moves by one hundredth of its range.
  - The value sanitization algorithm puts each new value into the range and on a step. The default actions run
    after the listeners of `mousedown` and `keydown`, and a listener can cancel them.
  - A slider with `direction: rtl` goes from right to left: the smallest value is at the right end, and the left
    arrow makes the value larger.
  - Not implemented: a vertical slider and the ticks of a `datalist`.
- Other controls: check boxes, radio groups with arrow keys, buttons, `select` as a drop-down list and as a list box,
  `details` and `summary` (see below), `disabled` on a control and on a `fieldset`.
  The drop-down list has a row with the `label` of each `optgroup` before the first option of the group, in a bold
  font. The row is not an option: the pointer and the arrows do not select it. The options of a group start
  12 pixels to the right. An `optgroup` without options has no row.
- The date and time types (`date`, `month`, `week`, `time`, `datetime-local`) are text fields
  (`input/picker.rs`; tests: `crates/gloria/tests/interaction_pickers.rs`).
  - The user types the value in the format of the standard (`2024-02-29`, `13:45`). While the text is not a value
    of the type, the value of the control is empty and `validity.badInput` is true. At the commit (the control
    loses the focus), the text becomes the value: text that is not a value goes away, and a local date and time
    gets its normalized form.
  - The Up key and the Down key step the part of the value at the caret by one. A part goes around in its range,
    and a new year or month keeps the day in the month. The year does not go around. The keys do not read `min`,
    `max`, and `step`: the validation shows a value outside of them.
- The color well of `input type=color` shows its value as a swatch. The user changes the value only with a picker of the host.
- The picker of the host. Gloria is a library and has no picker. When the user activates a date field or a color
  well (a click, or the Space key or the Enter key on a color well), and no listener canceled the `click` event, the
  host gets `PageEvent::PickerRequested { node, kind, value, rect }`. `rect` is in the viewport of the page, also
  for a control in a frame. The host gives the result to `Page::set_picked_value(node, value)`: the page runs the
  value sanitization algorithm, sets the value, and fires `input` and `change`. The function changes nothing and
  returns false for a control that went away, that is disabled, or that is `readonly`, and for a value that is not
  a value of the type. The request needs a user activation of the document in the last 5 seconds, so `click()`
  of a script alone opens no picker.
- `showPicker()` of `input` and `select` (tests: `crates/gloria/tests/show_picker.rs`). Rust makes the checks of the standard in their
  order (`js::window::show_picker`): a control that the user can change, the origin, the action of the user, and the box of a `select`.
  In a document whose origin is not the origin of the page, only the file type and the color type have a picker.
  The call uses the action of the user (`Core::picker_spent`), also for a control without a picker. The page opens the picker after the
  task (`Page::show_picker`): a date field without a box opens none, and a `select` opens its list. A script can change the
  type after the call, so the page examines the type again.
- `details`: the element is open if it has the `open` attribute (`HTMLDetailsElement.open`).
  - Boxes: the box tree (`Builder::details_children`) gives the first `summary` child its box first. The other
    children (elements and text) are in a box with the style of `::details-content` (`Pseudo::DetailsContent`). The style sheet of
    the engine gives that box `content-visibility: hidden` if the element is not open: then the children get no box. Content
    without a box takes no space, gets no pointer event, and cannot have the focus, because the hit test and
    `is_focusable` read the layout. The cascade still gives that content its styles, so `getComputedStyle` shows the values
    of the rules. The children inherit from `::details-content` (`DomTree::details_content`). The box can have transitions and
    animations (`animate::Part::DetailsContent`). The standard uses a shadow tree of the user agent for this, and the engine
    does not make this tree. Not done: `::details-content:hover` and `::details-content::before`.
    The tests are `crates/gloria/tests/scrollbar_parts.rs` and `crates/gloria-ref/tests/chrome/details-content.html`.
  - The marker: the first `summary` is a list item with `list-style: disclosure-closed inside`, or
    `disclosure-open` (the rules of the user agent). `list-style: none` and `display: block` of a page remove it.
  - An element without a `summary` child shows a summary of the user agent with the text "Details". That summary
    has no element. A click with the `details` element itself as the target opens or closes it. Limit: a click on
    text that is a direct child of an open element without a `summary` also closes it, and the keyboard cannot
    reach this summary.
  - A click on the first `summary`, or Enter or Space when it has the focus, changes the `open` attribute at the
    end of the dispatch of the `click` event, if no listener canceled it.
  - Each change of the `open` attribute puts the element into a list of the document (`dom::details_after_open`).
    A later task dispatches one `toggle` event (`ToggleEvent` with `oldState` and `newState`) for each element whose
    state is different from the state before the first change. Not implemented: the `toggle` event for an element
    that the parser made with the `open` attribute.
  - The `name` attribute: when an element opens, the other open elements of its tree with the same name close.
    An open element that gets a name, or that comes into a tree, closes if its group has an open element.
    Limit: the engine examines only the node that came, not its descendants.
- Validation: `required`, `minlength`, `maxlength`, `pattern`, `min`, `max`, `step`, and the types `email` and `url`; a
  message at the first control that is not valid; `novalidate` and `formnovalidate`. `forms::problems` gives each
  constraint that a control does not satisfy, and `ValidityState` has one flag for each.
  - `pattern` (`forms::pattern_mismatch`): the page compiles `^(?:pattern)$` with the flag `v` and runs the regular
    expression engine directly (`gloria_js::regexp::Regex`). No object of a script takes part, so a script that
    changes `RegExp.prototype` does not change the result. A pattern that does not compile is ignored. Limits: a
    pattern of more than 16 KiB is ignored, and a match that needs more than 1,000,000 steps of the engine counts
    as a match. The thread keeps the 8 patterns that it compiled last.
  - The numbers (`forms/number.rs`): the types `date`, `month`, `week`, `time`, `datetime-local`, `number`, and
    `range` convert their value to a number and back. `min`, `max`, and `step` use the numbers: the step base is
    the `min` attribute, then the `value` attribute, then the default of the type. A time control whose maximum is
    less than its minimum has a range through midnight. A number is on a step if it is on it to 9 decimal digits,
    so `0.3` with the step `0.1` is valid. `stepUp()`, `stepDown()`, `valueAsNumber`, and `valueAsDate` use the same
    functions. A year after 275760 has no number.
  - `:valid`, `:invalid`, `:in-range`, and `:out-of-range` read the same functions (`forms::is_valid`,
    `forms::in_range`). A `form` is not valid if one of its controls is not valid, and a `fieldset` if one of its
    descendants is not valid. The cascade runs the pattern of a control when it matches such a selector.
  - `input.list` gives the `datalist` element. The page shows no suggestions.
- Values: the value of an `input` gets the value sanitization algorithm of its type (`forms::sanitize`) when a script
  sets it, when the type changes, and when a script or the entry list reads it (`forms::value`). A change of the
  state of the `type` attribute runs the steps of section 4.10.5 (`forms::type_changed`): the value modes `value`,
  `default`, `default/on`, and `filename`, the dirty value flag, and the cursor of a control that becomes a text
  control (tests: `crates/gloria/tests/dom_input_type_change.rs`). The `value` setter of a text control sets the
  dirty value flag also for the same value; a different value puts the text entry cursor at the end of the text
  (tests: `crates/gloria/tests/dom_value_setter.rs`). A radio button that is checked after a change
  of its checkedness, its `checked` attribute (while it is not dirty), its name, its `form` attribute, its type, or
  its tree unchecks the other buttons of its group (`dom::radio_changed`, `forms::uncheck_group`; tests:
  `crates/gloria/tests/dom_radio_group.rs`). The loss of the checkedness does not make a button dirty. An element
  that gets or loses an id, or that comes into the document or goes out of it with an id, can give a button with a
  `form` attribute another form owner: the rule runs for the checked buttons whose `form` attribute names the id
  (`dom::radios_after_id`; the table of the `form` attributes gives them, so the change does not walk the
  document). The `form` attribute applies only to a control that is connected, and it names a form of the document
  of the control; a control that is not connected has its nearest `form` ancestor as its form owner
  (`forms::form_owner`; tests: `crates/gloria/tests/dom_form_owner.rs`). A form reset sets the dirty value flag and
  the dirty checkedness flag of each `input` to false, and the value and the checkedness come from the attributes
  (`DomTree::reset_control_value`); of two buttons of one group with the `checked` attribute, the last in tree order
  stays checked. The text that the
  user types in a number field stays, and text that is not a number gives the empty value and `badInput`. A range
  control clamps its value and puts it on a step. A color control accepts each CSS color and gives `#rrggbb`; the
  `alpha` and `colorspace` attributes are not implemented.
- Submission: the entry list, GET and POST, the three encoding types, `formaction`, `formmethod`, `formenctype`, the
  `form` attribute, image buttons, reset.
- The event `formdata` (`FormDataEvent`; tests: `crates/gloria/tests/form_data_event.rs`). `new FormData(form)` and each submission construct
  the entry list in Rust, put it into a `FormData`, and dispatch the event (`constructList` in `js/net.js`). The submission sends the
  list after the listeners. While the event runs, the form submits nothing, and `new FormData(form)` gives `InvalidStateError`
  (`js::net::constructing`; the state ends with the task). The method `dialog` gives the event too, as the standard says; Chrome gives none.
  A listener can remove the form, and its actions can run other tasks: the page holds the form and the button until the submission
  ends (`Page::holding`).
- Form-associated custom elements take part in the entry list, in validation, and in reset (section 12, "Scripts and
  the DOM bindings").
- Navigation: links, fragments with `:target`, cookies on documents and sub-resources, redirects (301, 302, 303, 307, 308),
  the `Refresh` header and `<meta http-equiv=refresh>`, text and image responses, error pages, the session history with
  scroll offsets (at most 50 entries for each frame; a new entry above the limit removes the oldest entry).

Not implemented:

- The suggestions of a `datalist`. The labels of `optgroup` in a list box (`size` or `multiple`).
- A drag does not scroll the drop-down list.
- A file control has a button and the names of its files, or the text "No file chosen" (`Builder::file_control`; tests:
  `crates/gloria/tests/file_button.rs`). `::file-selector-button` (also `::-webkit-file-upload-button`) gives the style of
  the button, and `getComputedStyle` reads it. The width is 34 characters, as in Chrome. Limits: a state after the
  pseudo-element (`::file-selector-button:hover`) does not parse, and the button has no transitions and no animations.
- The grapheme clusters are an approximation: combining marks, variation selectors, zero-width joiners, regional indicator
  pairs, and Hangul are handled; the full table of UAX 29 is not there.
- Reload and history traversal of an entry that came from a POST send a GET. The values of a form are not restored.
- The public suffix list: a cookie for a public suffix is not rejected.
- The messages of the validation are English text in the engine. A host can read `PageEvent::ValidationFailed` and show its own.

### The files of a file control

`crates/gloria/src/input/picker.rs`, `dom::ControlFile`, and `S.files` of `js/net.js`; tests:
`crates/gloria/tests/file_control.rs` and `tests/file_review.rs` (attacks). The page has no picker and reads no file: the host does both.

- The request: `PageEvent::PickerRequested` with `PickerKind::Files { multiple, accept }`. It needs a user activation
  of the document, so `input.click()` opens a picker only in or after an event of the user. One action of the user gives
  one request, for each kind of picker (`Core::picker_spent`). The control can be hidden, or it can be out of the tree:
  then `rect` is empty.
- **A late answer.** `Page::file_requests` has the last 16 requests. The collector keeps their nodes, so no other node
  gets the id of a control that asked. An answer goes only to the document that asked: a control that moved to another
  document gets nothing, and an id of the heap of an earlier document gets nothing.
- The answer: `Page::set_picked_files(node, files)`, or `Page::cancel_picker(node)` for the `cancel` event. The files
  replace the old ones. The `accept` attribute is a hint for the picker: the page does not compare the files with it, as
  in other browsers.
- **No path.** The engine gets bytes and a name. The page removes each part of the name before the last `/` or `\`.
  `input.value` is `C:\fakepath\name`, and `webkitRelativePath` is empty.
- **One copy.** The host gives the bytes as a `Vec`. The vector becomes the block of an ArrayBuffer of the heap, and the
  `File` object, the file control, and each `FormData` use that buffer. No script gets the buffer. The submission of a form
  makes the only copy: the body of the request. The entry list names the `File` object and its buffer
  (`FormFile::selected`). Many controls can have the same files, so the body has a limit: it counts in the budget of the
  messages (`NavRequest::held`) until the response comes.
- **The limit.** The bytes count in the budget of the Blob objects of the document (`Page::set_blob_limit`): a foreign
  document has at most one half. They also count for the heap limit. A selection above a limit changes nothing.
- A script can set `input.files` to a `FileList` (of another control, or of a `DataTransfer`), and `input.value` to the
  empty text. These changes give no event.
- The control shows a button and the name of the file, or the number of the files.

The attributes `capture` and `webkitdirectory` are only properties (`input.capture`): the host gets files, not a directory.

Not implemented: `webkitEntries`.

## 13. Open choices

Each choice has two good answers. The recommended answer is used now.

1. **Text items carry strings (now) or glyphs.** Strings keep the display list small and let the host cache shaped runs.
   Glyphs make sure that layout and paint agree and let the host skip shaping. Recommended: strings now; add a glyph run item when
   the first host shows that shaping at paint time is too slow or disagrees with layout.
2. **Who decodes images: Gloria with zune (now) or the host.** Gloria needs the intrinsic size in any case. Decoding in Gloria gives
   one behavior on all hosts. A host with a hardware decoder would prefer to decode itself. Recommended: Gloria decodes; add an
   optional host decoder later.
3. **Form controls: drawn by Gloria (now) or by the host.** Gloria's drawing gives the same look on all hosts and lets author CSS style the controls.
   Host drawing gives the look of the platform and the keyboard of the platform. Recommended: Gloria draws; the host supplies only the
   on-screen keyboard through a focus notification (to be designed with text input).
4. **Scroll offsets in the display list (now) or scroll layers.** With offsets in the list, each scroll needs a new list (cheap: only step 6 runs).
   With layers, the host scrolls without Gloria, which is smoother on a slow device, but the host must compose layers. Recommended: offsets now.
5. **One `f32` unit (CSS pixels, now) or fixed-point layout units.** `f32` is simple and fast on the target machines. Fixed point (1/64 pixel) gives
