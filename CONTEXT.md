# Terms

Use one name for one concept. Read this page before you write documents or code.

| Name | Definition | Do not use |
|---|---|---|
| Gloria | This browser engine. The crate name is `gloria`. | |
| engine | The JavaScript engine. The crate name is `gloria-js`. | virtual machine, VM (type names in code are an exception) |
| value | One JavaScript value. It has 64 bits. It is a number or a tagged reference. | |
| heap | The memory that the engine manages. Objects and strings are in the heap. | |
| GC | The collection of the heap. There is only one GC. | garbage collector |
| shape | The list of the properties of an object and the slot of each property. Objects with the same structure share one shape. | hidden class, map |
| inline cache | A bytecode instruction records the shape and the slot that it saw last. The next time, it reads the slot directly. | IC (names in code are an exception) |
| bytecode | The instructions that the compiler makes. The interpreter runs them. Later, the baseline JIT compiles them to machine code. | |
| register | One cell that holds a value during one call of a function. | |
| host | The program that uses the engine. The browser is a host. The test runner is a host. | embedder |
| host object | An object that the host puts into the heap, for example a node of the DOM tree. The GC can scan it. | |
| host interface | A trait that Gloria defines and the host implements: text, paint, network, clock. | |
| top layer | The list of the elements that a document shows over its other content: modal dialogs and popovers (`crates/gloria/src/toplayer.rs`). | overlay, popup layer |
| network stream | The bytes of one TCP connection, with or without TLS, that the host gives for a `WebSocket` (`Network::open_stream`). | byte stream (the Streams Standard uses that name), socket, channel |
| reference backend | An implementation of the host interfaces that comes with Gloria. It paints a page to an image on a development machine. | |
| baseline JIT | A compiler that changes each bytecode instruction to machine code. It does not speculate on types. | |
| Test262 | The official test suite of ECMAScript. | |
| test runner | `crates/test262`. It runs Test262 and makes a report. | |
| report | The result file that the test runner saves. | |
| not implemented | A feature for which the engine returns `Unsupported`. The test runner counts it as a failure. | |
| effect | A transition or an animation of CSS that an element has. The `Animator` of a page holds the effects. | tween |
| worker | A dedicated worker of the HTML Standard: a script with a global scope and an engine of its own. The page runs its tasks on the thread of the page. | web worker, thread, background script |
| owner (of a worker) | The document, or the worker, whose script made the worker. The events of the worker go to the `Worker` object of the owner. | parent, creator |
| budget | The bytes of one kind that a page holds now, and their limit (`budget::Budget`). A page has five: the canvases, the messages that wait, the Blob objects with the `blob:` URLs, the states of the session history, and the images. | quota, pool, cap |
| foreign document | A document that a frame shows, and whose origin is not the origin of the document of the page. The foreign documents and their workers together get one half of each budget. | third-party document, cross-origin frame |
| logical space | The coordinates in which the layout of a formatting context works: x is the inline axis and y is the block axis of its writing mode (`writing::Mode`). For `horizontal-tb` it is the physical space. | logical coordinates, flow space, abstract space |
| orthogonal flow | The content of a box whose writing mode is not the writing mode of the formatting context around it. The box is `BoxKind::Orthogonal` around the box of the content. | island, rotated box |
| upright, sideways | The two forms of a character in a vertical line: it stands, or it is turned 90 degrees with its line (`writing::TextFlow`). | rotated text, vertical glyph (for the form) |
| finger | One touch of the screen from its start to its end. The host gives it a number (`InputEvent::Touch`), and the page gives it a pointer. | touch point (`navigator.maxTouchPoints` is an exception), contact |
| tap | A finger that leaves the screen near the place where it came. It makes a `click`. | press, click |
| long press | A finger that stays at one place for 500 ms. It asks for a context menu. | hold, tap and hold |
| pinch | Two fingers that change the scale of the page. | zoom gesture |
| layout viewport | The rectangle in which the document of the page has its layout and its fixed boxes (`Core::viewport`). | |
| visual viewport | The part of the layout viewport that the screen shows, with a scale (`visual::View`). | zoom window |
| base, annotation | The text of ruby, and the small text next to it. The elements are `rb` and `rt`. | ruby text (for the annotation), furigana |
| pair | A base and its annotations (`BoxKind::RubyPair`). A line does not break in a pair. | ruby column, ruby segment (a segment is a row of pairs) |
| level | The annotations of one segment at one place: a row of `rt` elements, or one `rtc` element. | |
| emphasis mark | A small sign next to a character (`text-emphasis`). | accent mark, boten |
