//! The bindings: the interfaces of the DOM Standard and of the HTML Standard that scripts see.
//!
//! A node is its JavaScript object (docs/browser-design.md, section 3). Thus a binding is a native function on a
//! prototype object that reads the host data of `this`. The functions that are one step of the DOM tree are in Rust.
//! The functions that are a composition of such steps are JavaScript source (`prelude.js`) that the page evaluates
//! one time for each document, before the first script of the document. The engine compiles each source one time
//! for all documents of a heap (`Vm::eval_shared_trusted_script`).

pub(crate) mod animations;
pub(crate) mod broadcast;
pub(crate) mod canvas;
pub(crate) mod collections;
pub(crate) mod convert;
pub mod compression;
pub(crate) mod cookies;
pub(crate) mod documents;
pub(crate) mod editing;
mod highlight;
mod inner_text;
mod xpath;
pub(crate) mod crypto;
pub mod digest;
pub(crate) mod drag;
pub(crate) mod events;
pub(crate) mod fonts;
pub(crate) mod frames;
pub(crate) mod globals;
pub(crate) mod idb;
mod platform;
mod url_pattern;
mod refs;
mod timing;
pub(crate) mod internals;
mod members;
mod reflect;
pub(crate) mod named;
pub(crate) mod net;
pub(crate) mod state;
pub(crate) mod navigation;
mod svg;
pub(crate) mod node;
mod open;
pub(crate) mod pointer;
pub(crate) mod offscreen;
pub(crate) mod shadow;
pub(crate) mod toplayer;
pub(crate) mod trusted;
mod sanitizer;
pub(crate) mod sheets;
mod media;
mod sockets;
mod wasm;
pub(crate) mod window;
pub(crate) mod worker;

use crate::dom::{self, DomTree, NodeId, Target};
use crate::page::Core;
use gloria_js::heap::{CONFIGURABLE, ENUMERABLE, WEC};
use gloria_js::{JsResult, NativeFn, ObjId, ObjectKind, PropKey, Value, Vm};
use html5ever::QualName;
use std::collections::HashMap;

pub(crate) type R = JsResult<Value>;

/// A native function that reads each byte of a buffer of a script counts one step for this number of bytes
/// (`Vm::tick`): the step budget of a task stops a script that gives much work to Rust.
pub(crate) const BYTES_PER_STEP: u64 = 64;

/// Counts the bytes of a text that a parser of CSS reads as steps. A parser needs more time for a byte than a copy.
pub(crate) fn count_css(vm: &mut Vm, bytes: usize) -> JsResult<()> {
    vm.tick(bytes as u64 / 2 + 1)
}

static PRELUDE: &str = include_str!("prelude.js");
/// The code of each file of `js/*.js`, which `build.rs` compiles (docs/js-engine-design.md, section 2c, "The code from
/// the build"). No engine parses or compiles the files.
static SNAPSHOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bindings.snapshot"));
/// The parts of the bindings after the prelude. Each one is a function of the internal functions, the functions
/// that Rust calls, and the values that the prelude shares.
static PARTS: &[(&str, &str)] = &[("dom.js", include_str!("dom.js")), ("streams.js", include_str!("streams.js")), ("compression.js", include_str!("compression.js")), ("net.js", include_str!("net.js")), ("common.js", include_str!("common.js")), ("indexeddb.js", include_str!("indexeddb.js")), ("trusted.js", include_str!("trusted.js")), ("platform.js", include_str!("platform.js")), ("crypto.js", include_str!("crypto.js")), ("sockets.js", include_str!("sockets.js")), ("state.js", include_str!("state.js")), ("navigation.js", include_str!("navigation.js")), ("globals.js", include_str!("globals.js")), ("cross.js", include_str!("cross.js")), ("documents.js", include_str!("documents.js")), ("highlight.js", include_str!("highlight.js")), ("xpath.js", include_str!("xpath.js")), ("transfer.js", include_str!("transfer.js")), ("editing.js", include_str!("editing.js")), ("touch.js", include_str!("touch.js")), ("custom.js", include_str!("custom.js")), ("popover.js", include_str!("popover.js")), ("sanitizer.js", include_str!("sanitizer.js")), ("shadow.js", include_str!("shadow.js")), ("canvas.js", include_str!("canvas.js")), ("media.js", include_str!("media.js")), ("svg.js", include_str!("svg.js")), ("fonts.js", include_str!("fonts.js")), ("animations.js", include_str!("animations.js")), ("worker.js", include_str!("worker.js"))];
/// The parts of the bindings of the global scope of a worker, after the prelude.
static WORKER_PARTS: &[(&str, &str)] = &[("streams.js", include_str!("streams.js")), ("compression.js", include_str!("compression.js")), ("net.js", include_str!("net.js")), ("common.js", include_str!("common.js")), ("indexeddb.js", include_str!("indexeddb.js")), ("trusted.js", include_str!("trusted.js")), ("platform.js", include_str!("platform.js")), ("crypto.js", include_str!("crypto.js")), ("sockets.js", include_str!("sockets.js")), ("canvas.js", include_str!("canvas.js")), ("fonts.js", include_str!("fonts.js")), ("worker.js", include_str!("worker.js")), ("scope.js", include_str!("scope.js"))];

/// The interfaces of the global scope of a worker that have a prototype object made by Rust.
const WORKER_INTERFACES: &[(&str, &str)] = &[
    ("EventTarget", ""),
    ("WorkerGlobalScope", "EventTarget"),
    ("DedicatedWorkerGlobalScope", "WorkerGlobalScope"),
    ("Event", ""),
    ("OffscreenCanvas", "EventTarget"),
    ("OffscreenCanvasRenderingContext2D", ""),
    ("ImageBitmap", ""),
    ("ImageBitmapRenderingContext", ""),
    ("TrustedHTML", ""),
    ("TrustedScript", ""),
    ("TrustedScriptURL", ""),
    ("CanvasGradient", ""),
    ("CanvasPattern", ""),
    ("Path2D", ""),
];

/// The internal functions that the bindings of a worker get. The functions for a document, for its cookies, and for
/// the page are not in the list.
const WORKER_INTERNAL: &[&str] = &[
    "mix", "replaceable", "handlers", "handler", "setHandler", "fields", "dispatch", "setEvent", "setTimer", "clearTimer", "now", "timeOrigin", "log", "url", "documentURL", "originURL", "netCheck", "netStart", "netCancel", "netPull", "netSync", "preflightCached", "preflightClear",
    "urlParse", "urlSet", "urlPattern", "urlPatternExec", "formDecode", "formEncode", "dataUrl", "utf8Encode", "encodingName", "decoderName", "textDecode", "textDecoder", "textDecoderRun", "integrity", "http", "mime",
    "multipartEncode", "multipartDecode", "blob", "blobHold", "realmBlob", "env", "sameSite", "moduleResolve", "scriptError", "errorSite", "stackNow", "randomBytes", "digest",
    "keyImport", "keyGenerate", "keyInfo", "keyCheck", "keyExport", "keyClone", "keyPack", "keyUnpack", "cipher", "sign", "verify", "derive", "deriveStep",
    "btoa", "atob", "workerCreate", "workerStart", "workerPost", "workerTerminate", "workerSend", "workerClose", "workerInfo", "workerRun", "scriptType",
    "portPipe", "portRoom", "portHome", "portLeave", "portPost", "portClose", "channelOpen", "channelPost", "channelClose", "socketOpen", "socketSend", "socketClose", "socketBuffered", "eventStream", "eventStreamPush", "codec", "compress", "compressEnd", "decompressPush", "decompressPull", "decompressEnd",
    "trusted", "trustedMake", "trustedKind", "trustedPolicy", "trustedSink", "trustedTable",
    "toStr", "toNum", "member", "callOperation", "sequence", "record",
    "canvasFile", "c2dSetTransform", "c2dTransform", "c2dMeasure", "c2dGetImageData", "c2dPutImageData", "pathRoundRect", "isPath", "pathAdd", "patternTransform",
    "isBitmap", "bitmapCreate", "bitmapFromData", "bitmapDecode", "bitmapCheck", "bitmapClone", "bitmapMove", "bitmapBytes", "bitmapMake",
    "fixedBuffer", "wasmClone", "wasmPack", "wasmUnpack",
    "isOffscreen", "offscreenCheck", "offscreenMove", "offscreenLeave", "offscreenArrive",
    "idbKey", "idbKeyLike", "idbKeyValue", "idbPathOk", "idbOpen", "idbList", "idbClose", "idbEstimate", "idbTx", "idbState", "idbPause", "idbCommit", "idbAbort",
    "idbSchema", "idbCheck", "idbPut", "idbRun", "setParent",
    "platformSecure", "clipboardPossible", "lockRequest", "lockRelease", "lockQuery", "taskNumber",
    "fontNew", "fontLoad", "fontMember", "fontDescriptor", "fontStates", "fontRules", "fontMatch", "timingStart", "timingEnd", "resourceEntries",
];

/// The interfaces that have a prototype object made by Rust: the name and the name of the parent interface.
const INTERFACES: &[(&str, &str)] = &[
    ("EventTarget", ""),
    ("Window", "EventTarget"),
    ("Node", "EventTarget"),
    ("Document", "Node"),
    ("XMLDocument", "Document"),
    ("HTMLDocument", "Document"),
    ("DocumentFragment", "Node"),
    ("ShadowRoot", "DocumentFragment"),
    ("DocumentType", "Node"),
    ("CharacterData", "Node"),
    ("Text", "CharacterData"),
    ("Comment", "CharacterData"),
    ("ProcessingInstruction", "CharacterData"),
    ("Element", "Node"),
    ("HTMLElement", "Element"),
    ("SVGElement", "Element"),
    ("MathMLElement", "Element"),
    ("SVGGraphicsElement", "SVGElement"),
    ("SVGGeometryElement", "SVGGraphicsElement"),
    ("SVGTextContentElement", "SVGGraphicsElement"),
    ("SVGTextPositioningElement", "SVGTextContentElement"),
    ("SVGGradientElement", "SVGElement"),
    ("SVGComponentTransferFunctionElement", "SVGElement"),
    ("SVGAnimationElement", "SVGElement"),
    ("SVGSVGElement", "SVGGraphicsElement"),
    ("SVGGElement", "SVGGraphicsElement"),
    ("SVGDefsElement", "SVGGraphicsElement"),
    ("SVGSymbolElement", "SVGGraphicsElement"),
    ("SVGUseElement", "SVGGraphicsElement"),
    ("SVGSwitchElement", "SVGGraphicsElement"),
    ("SVGAElement", "SVGGraphicsElement"),
    ("SVGImageElement", "SVGGraphicsElement"),
    ("SVGForeignObjectElement", "SVGGraphicsElement"),
    ("SVGPathElement", "SVGGeometryElement"),
    ("SVGRectElement", "SVGGeometryElement"),
    ("SVGCircleElement", "SVGGeometryElement"),
    ("SVGEllipseElement", "SVGGeometryElement"),
    ("SVGLineElement", "SVGGeometryElement"),
    ("SVGPolylineElement", "SVGGeometryElement"),
    ("SVGPolygonElement", "SVGGeometryElement"),
    ("SVGTextElement", "SVGTextPositioningElement"),
    ("SVGTSpanElement", "SVGTextPositioningElement"),
    ("SVGTextPathElement", "SVGTextContentElement"),
    ("SVGLinearGradientElement", "SVGGradientElement"),
    ("SVGRadialGradientElement", "SVGGradientElement"),
    ("SVGStopElement", "SVGElement"),
    ("SVGPatternElement", "SVGElement"),
    ("SVGMarkerElement", "SVGElement"),
    ("SVGClipPathElement", "SVGElement"),
    ("SVGMaskElement", "SVGElement"),
    ("SVGFilterElement", "SVGElement"),
    ("SVGTitleElement", "SVGElement"),
    ("SVGDescElement", "SVGElement"),
    ("SVGMetadataElement", "SVGElement"),
    ("SVGStyleElement", "SVGElement"),
    ("SVGScriptElement", "SVGElement"),
    ("SVGViewElement", "SVGElement"),
    ("SVGAnimateElement", "SVGAnimationElement"),
    ("SVGAnimateMotionElement", "SVGAnimationElement"),
    ("SVGAnimateTransformElement", "SVGAnimationElement"),
    ("SVGSetElement", "SVGAnimationElement"),
    ("SVGMPathElement", "SVGElement"),
    ("SVGFEBlendElement", "SVGElement"),
    ("SVGFEColorMatrixElement", "SVGElement"),
    ("SVGFEComponentTransferElement", "SVGElement"),
    ("SVGFECompositeElement", "SVGElement"),
    ("SVGFEConvolveMatrixElement", "SVGElement"),
    ("SVGFEDiffuseLightingElement", "SVGElement"),
    ("SVGFEDisplacementMapElement", "SVGElement"),
    ("SVGFEDistantLightElement", "SVGElement"),
    ("SVGFEDropShadowElement", "SVGElement"),
    ("SVGFEFloodElement", "SVGElement"),
    ("SVGFEFuncAElement", "SVGComponentTransferFunctionElement"),
    ("SVGFEFuncBElement", "SVGComponentTransferFunctionElement"),
    ("SVGFEFuncGElement", "SVGComponentTransferFunctionElement"),
    ("SVGFEFuncRElement", "SVGComponentTransferFunctionElement"),
    ("SVGFEGaussianBlurElement", "SVGElement"),
    ("SVGFEImageElement", "SVGElement"),
    ("SVGFEMergeElement", "SVGElement"),
    ("SVGFEMergeNodeElement", "SVGElement"),
    ("SVGFEMorphologyElement", "SVGElement"),
    ("SVGFEOffsetElement", "SVGElement"),
    ("SVGFEPointLightElement", "SVGElement"),
    ("SVGFESpecularLightingElement", "SVGElement"),
    ("SVGFESpotLightElement", "SVGElement"),
    ("SVGFETileElement", "SVGElement"),
    ("SVGFETurbulenceElement", "SVGElement"),
    ("HTMLUnknownElement", "HTMLElement"),
    ("HTMLAnchorElement", "HTMLElement"),
    ("HTMLAreaElement", "HTMLElement"),
    ("HTMLBaseElement", "HTMLElement"),
    ("HTMLBodyElement", "HTMLElement"),
    ("HTMLBRElement", "HTMLElement"),
    ("HTMLButtonElement", "HTMLElement"),
    ("HTMLCanvasElement", "HTMLElement"),
    ("HTMLDetailsElement", "HTMLElement"),
    ("HTMLDialogElement", "HTMLElement"),
    ("HTMLDivElement", "HTMLElement"),
    ("HTMLFieldSetElement", "HTMLElement"),
    ("HTMLFormElement", "HTMLElement"),
    ("HTMLHeadElement", "HTMLElement"),
    ("HTMLHeadingElement", "HTMLElement"),
    ("HTMLHRElement", "HTMLElement"),
    ("HTMLHtmlElement", "HTMLElement"),
    ("HTMLIFrameElement", "HTMLElement"),
    ("HTMLImageElement", "HTMLElement"),
    ("HTMLInputElement", "HTMLElement"),
    ("HTMLLabelElement", "HTMLElement"),
    ("HTMLLIElement", "HTMLElement"),
    ("HTMLLinkElement", "HTMLElement"),
    ("HTMLMetaElement", "HTMLElement"),
    ("HTMLOListElement", "HTMLElement"),
    ("HTMLOptGroupElement", "HTMLElement"),
    ("HTMLOptionElement", "HTMLElement"),
    ("HTMLParagraphElement", "HTMLElement"),
    ("HTMLPreElement", "HTMLElement"),
    ("HTMLScriptElement", "HTMLElement"),
    ("HTMLSelectElement", "HTMLElement"),
    ("HTMLSpanElement", "HTMLElement"),
    ("HTMLStyleElement", "HTMLElement"),
    ("HTMLTableElement", "HTMLElement"),
    ("HTMLTableCellElement", "HTMLElement"),
    ("HTMLTableRowElement", "HTMLElement"),
    ("HTMLTableSectionElement", "HTMLElement"),
    ("HTMLTemplateElement", "HTMLElement"),
    ("HTMLSlotElement", "HTMLElement"),
    ("HTMLTextAreaElement", "HTMLElement"),
    ("HTMLTitleElement", "HTMLElement"),
    ("HTMLUListElement", "HTMLElement"),
    ("HTMLDataElement", "HTMLElement"),
    ("HTMLDataListElement", "HTMLElement"),
    ("HTMLDirectoryElement", "HTMLElement"),
    ("HTMLDListElement", "HTMLElement"),
    ("HTMLEmbedElement", "HTMLElement"),
    ("HTMLFontElement", "HTMLElement"),
    ("HTMLFrameSetElement", "HTMLElement"),
    ("HTMLLegendElement", "HTMLElement"),
    ("HTMLMapElement", "HTMLElement"),
    ("HTMLMenuElement", "HTMLElement"),
    ("HTMLMediaElement", "HTMLElement"),
    ("HTMLAudioElement", "HTMLMediaElement"),
    ("HTMLVideoElement", "HTMLMediaElement"),
    ("HTMLMeterElement", "HTMLElement"),
    ("HTMLModElement", "HTMLElement"),
    ("HTMLObjectElement", "HTMLElement"),
    ("HTMLOutputElement", "HTMLElement"),
    ("HTMLParamElement", "HTMLElement"),
    ("HTMLPictureElement", "HTMLElement"),
    ("HTMLProgressElement", "HTMLElement"),
    ("HTMLQuoteElement", "HTMLElement"),
    ("HTMLSourceElement", "HTMLElement"),
    ("HTMLTableCaptionElement", "HTMLElement"),
    ("HTMLTableColElement", "HTMLElement"),
    ("HTMLTimeElement", "HTMLElement"),
    ("HTMLTrackElement", "HTMLElement"),
    ("Event", ""),
    ("NodeList", ""),
    ("RadioNodeList", "NodeList"),
    ("HTMLCollection", ""),
    ("HTMLAllCollection", ""),
    ("HTMLFormControlsCollection", "HTMLCollection"),
    ("HTMLOptionsCollection", "HTMLCollection"),
    ("DOMTokenList", ""),
    ("NamedNodeMap", ""),
    ("DOMStringMap", ""),
    ("CSSRuleList", ""),
    ("CSSStyleDeclaration", ""),
    ("Attr", "Node"),
    ("CanvasRenderingContext2D", ""),
    ("CanvasGradient", ""),
    ("CanvasPattern", ""),
    ("Path2D", ""),
    ("OffscreenCanvas", "EventTarget"),
    ("OffscreenCanvasRenderingContext2D", ""),
    ("ImageBitmap", ""),
    ("ImageBitmapRenderingContext", ""),
    ("TrustedHTML", ""),
    ("TrustedScript", ""),
    ("TrustedScriptURL", ""),
];

/// The interface of each HTML element that has an interface of its own.
const ELEMENTS: &[(&str, &str)] = &[
    ("a", "HTMLAnchorElement"),
    ("area", "HTMLAreaElement"),
    ("base", "HTMLBaseElement"),
    ("body", "HTMLBodyElement"),
    ("br", "HTMLBRElement"),
    ("button", "HTMLButtonElement"),
    ("canvas", "HTMLCanvasElement"),
    ("details", "HTMLDetailsElement"),
    ("dialog", "HTMLDialogElement"),
    ("div", "HTMLDivElement"),
    ("fieldset", "HTMLFieldSetElement"),
    ("form", "HTMLFormElement"),
    ("head", "HTMLHeadElement"),
    ("h1", "HTMLHeadingElement"),
    ("h2", "HTMLHeadingElement"),
    ("h3", "HTMLHeadingElement"),
    ("h4", "HTMLHeadingElement"),
    ("h5", "HTMLHeadingElement"),
    ("h6", "HTMLHeadingElement"),
    ("hr", "HTMLHRElement"),
    ("html", "HTMLHtmlElement"),
    ("iframe", "HTMLIFrameElement"),
    ("img", "HTMLImageElement"),
    ("input", "HTMLInputElement"),
    ("label", "HTMLLabelElement"),
    ("li", "HTMLLIElement"),
    ("link", "HTMLLinkElement"),
    ("meta", "HTMLMetaElement"),
    ("ol", "HTMLOListElement"),
    ("optgroup", "HTMLOptGroupElement"),
    ("option", "HTMLOptionElement"),
    ("p", "HTMLParagraphElement"),
    ("pre", "HTMLPreElement"),
    ("script", "HTMLScriptElement"),
    ("select", "HTMLSelectElement"),
    ("span", "HTMLSpanElement"),
    ("style", "HTMLStyleElement"),
    ("table", "HTMLTableElement"),
    ("td", "HTMLTableCellElement"),
    ("th", "HTMLTableCellElement"),
    ("tr", "HTMLTableRowElement"),
    ("tbody", "HTMLTableSectionElement"),
    ("thead", "HTMLTableSectionElement"),
    ("tfoot", "HTMLTableSectionElement"),
    ("template", "HTMLTemplateElement"),
    ("slot", "HTMLSlotElement"),
    ("textarea", "HTMLTextAreaElement"),
    ("title", "HTMLTitleElement"),
    ("ul", "HTMLUListElement"),
    ("blockquote", "HTMLQuoteElement"),
    ("caption", "HTMLTableCaptionElement"),
    ("col", "HTMLTableColElement"),
    ("colgroup", "HTMLTableColElement"),
    ("data", "HTMLDataElement"),
    ("datalist", "HTMLDataListElement"),
    ("del", "HTMLModElement"),
    ("dir", "HTMLDirectoryElement"),
    ("dl", "HTMLDListElement"),
    ("embed", "HTMLEmbedElement"),
    ("font", "HTMLFontElement"),
    ("frameset", "HTMLFrameSetElement"),
    ("ins", "HTMLModElement"),
    ("legend", "HTMLLegendElement"),
    ("listing", "HTMLPreElement"),
    ("map", "HTMLMapElement"),
    ("menu", "HTMLMenuElement"),
    ("audio", "HTMLAudioElement"),
    ("video", "HTMLVideoElement"),
    ("meter", "HTMLMeterElement"),
    ("object", "HTMLObjectElement"),
    ("output", "HTMLOutputElement"),
    ("param", "HTMLParamElement"),
    ("picture", "HTMLPictureElement"),
    ("progress", "HTMLProgressElement"),
    ("q", "HTMLQuoteElement"),
    ("source", "HTMLSourceElement"),
    ("time", "HTMLTimeElement"),
    ("track", "HTMLTrackElement"),
    ("xmp", "HTMLPreElement"),
];

/// The interface of each SVG element that has an interface of its own.
const SVG_ELEMENTS: &[(&str, &str)] = &[
    ("svg", "SVGSVGElement"),
    ("g", "SVGGElement"),
    ("defs", "SVGDefsElement"),
    ("symbol", "SVGSymbolElement"),
    ("use", "SVGUseElement"),
    ("switch", "SVGSwitchElement"),
    ("a", "SVGAElement"),
    ("image", "SVGImageElement"),
    ("foreignObject", "SVGForeignObjectElement"),
    ("path", "SVGPathElement"),
    ("rect", "SVGRectElement"),
    ("circle", "SVGCircleElement"),
    ("ellipse", "SVGEllipseElement"),
    ("line", "SVGLineElement"),
    ("polyline", "SVGPolylineElement"),
    ("polygon", "SVGPolygonElement"),
    ("text", "SVGTextElement"),
    ("tspan", "SVGTSpanElement"),
    ("textPath", "SVGTextPathElement"),
    ("linearGradient", "SVGLinearGradientElement"),
    ("radialGradient", "SVGRadialGradientElement"),
    ("stop", "SVGStopElement"),
    ("pattern", "SVGPatternElement"),
    ("marker", "SVGMarkerElement"),
    ("clipPath", "SVGClipPathElement"),
    ("mask", "SVGMaskElement"),
    ("filter", "SVGFilterElement"),
    ("title", "SVGTitleElement"),
    ("desc", "SVGDescElement"),
    ("metadata", "SVGMetadataElement"),
    ("style", "SVGStyleElement"),
    ("script", "SVGScriptElement"),
    ("view", "SVGViewElement"),
    ("animate", "SVGAnimateElement"),
    ("animateMotion", "SVGAnimateMotionElement"),
    ("animateTransform", "SVGAnimateTransformElement"),
    ("set", "SVGSetElement"),
    ("mpath", "SVGMPathElement"),
    ("feBlend", "SVGFEBlendElement"),
    ("feColorMatrix", "SVGFEColorMatrixElement"),
    ("feComponentTransfer", "SVGFEComponentTransferElement"),
    ("feComposite", "SVGFECompositeElement"),
    ("feConvolveMatrix", "SVGFEConvolveMatrixElement"),
    ("feDiffuseLighting", "SVGFEDiffuseLightingElement"),
    ("feDisplacementMap", "SVGFEDisplacementMapElement"),
    ("feDistantLight", "SVGFEDistantLightElement"),
    ("feDropShadow", "SVGFEDropShadowElement"),
    ("feFlood", "SVGFEFloodElement"),
    ("feFuncA", "SVGFEFuncAElement"),
    ("feFuncB", "SVGFEFuncBElement"),
    ("feFuncG", "SVGFEFuncGElement"),
    ("feFuncR", "SVGFEFuncRElement"),
    ("feGaussianBlur", "SVGFEGaussianBlurElement"),
    ("feImage", "SVGFEImageElement"),
    ("feMerge", "SVGFEMergeElement"),
    ("feMergeNode", "SVGFEMergeNodeElement"),
    ("feMorphology", "SVGFEMorphologyElement"),
    ("feOffset", "SVGFEOffsetElement"),
    ("fePointLight", "SVGFEPointLightElement"),
    ("feSpecularLighting", "SVGFESpecularLightingElement"),
    ("feSpotLight", "SVGFESpotLightElement"),
    ("feTile", "SVGFETileElement"),
    ("feTurbulence", "SVGFETurbulenceElement"),
];

/// The HTML elements that have the interface `HTMLElement`. Each other name has `HTMLUnknownElement`.
const PLAIN: &[&str] = &[
    "abbr", "address", "article", "aside", "b", "bdi", "bdo", "cite", "code", "dd", "dfn", "dt", "em", "figcaption", "figure",
    "footer", "header", "hgroup", "i", "kbd", "main", "mark", "nav", "noscript", "rp", "rt", "ruby", "s", "samp", "section", "small",
    "strong", "sub", "summary", "sup", "u", "var", "wbr", "search",
    // The obsolete elements that have no interface of their own (HTML, 16.3).
    "acronym", "basefont", "big", "center", "nobr", "noembed", "noframes", "plaintext", "rb", "rtc", "strike", "tt",
];

/// The state of the bindings of one document.
pub struct Js {
    protos: HashMap<&'static str, ObjId>,
    elements: HashMap<&'static str, ObjId>,
    svg_elements: HashMap<&'static str, ObjId>,
    /// The functions of the prelude that Rust calls.
    hooks: ObjId,
    /// The function that runs the task of the page (see `Page::task`).
    pub(crate) trampoline: Value,
    /// True if a `MutationObserver` observes a node. Then each change makes a record.
    pub(crate) observing: bool,
    /// True if the document has the definition of a custom element. Then each change of the tree calls the prelude.
    pub(crate) custom: bool,
    /// The names that are properties of the document, and the version of the tree that they come from.
    pub(crate) names: (u64, Vec<String>),
}

impl Js {
    pub(crate) fn proto(&self, name: &str) -> ObjId {
        *self.protos.get(name).unwrap_or_else(|| panic!("the interface {name} has a prototype"))
    }

    pub(crate) fn element_proto(&self, name: &QualName) -> ObjId {
        if name.ns == html5ever::ns!(svg) {
            return self.svg_elements.get(&*name.local).copied().unwrap_or_else(|| self.proto("SVGElement"));
        }
        if name.ns != html5ever::ns!(html) {
            return self.proto(if name.ns == html5ever::ns!(mathml) { "MathMLElement" } else { "Element" });
        }
        let local: &str = &name.local;
        match self.elements.get(local) {
            Some(p) => *p,
            None if PLAIN.contains(&local) || local.contains('-') => self.proto("HTMLElement"),
            None => self.proto("HTMLUnknownElement"),
        }
    }
}

// ---- Helpers for native functions ----

pub(crate) fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).copied().unwrap_or(Value::UNDEFINED)
}

pub(crate) fn nv(n: Option<NodeId>) -> Value {
    n.map_or(Value::NULL, NodeId::value)
}

/// The node of `this`. A value that is not a node gives a TypeError (the brand check of WebIDL).
pub(crate) fn this_node(vm: &mut Vm, this: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, this) {
        Some(n) => Ok(n),
        None => vm.type_err("Illegal invocation"),
    }
}

pub(crate) fn this_el(vm: &mut Vm, this: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, this).filter(|n| vm.is_element(*n)) {
        Some(n) => Ok(n),
        None => vm.type_err("Illegal invocation"),
    }
}

pub(crate) fn node_arg(vm: &mut Vm, v: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, v) {
        Some(n) => Ok(n),
        None => vm.type_err("The argument is not a Node"),
    }
}

pub(crate) fn opt_node_arg(vm: &mut Vm, v: Value) -> JsResult<Option<NodeId>> {
    if v.is_nullish() {
        Ok(None)
    } else {
        node_arg(vm, v).map(Some)
    }
}

pub(crate) fn string(vm: &mut Vm, v: Value) -> JsResult<String> {
    vm.to_rust_string(v)
}

/// A string argument for which `null` means the empty string.
pub(crate) fn string_or_empty(vm: &mut Vm, v: Value) -> JsResult<String> {
    if v.is_null() {
        Ok(String::new())
    } else {
        vm.to_rust_string(v)
    }
}

pub(crate) fn opt_str(vm: &mut Vm, s: Option<&str>) -> Value {
    match s {
        Some(s) => {
            let s = s.to_string();
            vm.str(&s)
        }
        None => Value::NULL,
    }
}

pub(crate) fn js(vm: &Vm) -> &Js {
    dom::state(vm).js.as_deref().expect("the VM has the bindings")
}

pub(crate) fn js_mut(vm: &mut Vm) -> &mut Js {
    dom::state_mut(vm).js.as_deref_mut().expect("the VM has the bindings")
}

/// Calls a function of the prelude.
/// Calls a function of the hooks that only some documents have. `None`: this document does not have it.
pub(crate) fn optional_hook(vm: &mut Vm, name: &str, args: &[Value]) -> JsResult<Option<Value>> {
    let hooks = js(vm).hooks;
    let key = vm.key(name);
    let f = vm.get(hooks, key, Value::obj(hooks))?;
    if f.is_undefined() {
        return Ok(None);
    }
    vm.call(f, Value::UNDEFINED, args).map(Some)
}

pub(crate) fn hook(vm: &mut Vm, name: &str, args: &[Value]) -> R {
    let hooks = js(vm).hooks;
    let key = vm.key(name);
    let f = vm.get(hooks, key, Value::obj(hooks))?;
    vm.call(f, Value::UNDEFINED, args)
}

/// The boundary hook of the engine: a function of the DOM is at its end, and a script of the page continues.
/// The reactions of custom elements that the function made run now. They are scripts of the page, thus they
/// do not run in the middle of an algorithm of the tree.
pub(crate) fn boundary(vm: &mut Vm) {
    if dom::state(vm).js.as_deref().is_some_and(|js| js.custom) {
        // A reaction reports its own error. A fatal error of the engine stops the task.
        let _ = hook(vm, "runReactions", &[]);
    }
    let _ = toplayer::popover_signals(vm);
}

pub(crate) use internals::queue_form_resets;

/// Runs the microtasks, and ends the time in which the new transactions of IndexedDB are active (HTML Standard,
/// "perform a microtask checkpoint").
pub(crate) fn run_jobs(vm: &mut Vm) -> JsResult<()> {
    gloria_js::builtins::promise::run_jobs(vm)?;
    idb::checkpoint(vm);
    Ok(())
}

/// Fills `import.meta` of a module of the page: the prelude adds `url` and `resolve`. A module of a realm without
/// bindings (a ShadowRealm) gets only `url`: a function of the bindings is an object of the realm of the document,
/// and its constructor makes code that runs with the global object of the document.
fn import_meta(vm: &mut Vm, meta: ObjId, module: &str) -> JsResult<()> {
    let url = vm.str(module);
    if vm.current_realm() != dom::state(vm).current {
        vm.data(meta, "url", url, WEC);
        return Ok(());
    }
    hook(vm, "importMeta", &[Value::obj(meta), url]).map(|_| ())
}

/// Throws a `DOMException` with this name.
pub(crate) fn dom_err<T>(vm: &mut Vm, name: &str, message: &str) -> JsResult<T> {
    let (n, m) = (vm.str(name), vm.str(message));
    let e = hook(vm, "domException", &[m, n])?;
    Err(e)
}

/// The state of the page for the document of the current realm, if the VM belongs to a page. A document that the
/// page unloaded has no state: its timers, its requests, and its navigations do nothing.
pub(crate) fn core(vm: &mut Vm) -> Option<&mut Core> {
    dom::state_mut(vm).page.as_deref_mut().filter(|c| !c.dead)
}

/// True if the document of the current realm is in quirks mode (`css::quirks`). `Core` knows the mode only after the
/// first update of the styles.
pub(crate) fn has_quirks(vm: &mut Vm) -> bool {
    core(vm).is_some() && vm.quirks_mode() == crate::dom::QuirksMode::Quirks
}

/// Runs a function that needs the VM and the state of the page at the same time. The state leaves the VM for the call.
/// The function must not run a script.
pub(crate) fn with_core<T>(vm: &mut Vm, f: impl FnOnce(&mut Vm, &mut Core) -> T) -> Option<T> {
    if dom::state(vm).page.as_ref().is_none_or(|c| c.dead) {
        return None;
    }
    let mut core = dom::state_mut(vm).page.take()?;
    let r = f(vm, &mut core);
    // The function can go into the realm of another frame for a time.
    dom::sync_page(vm, &mut core);
    dom::state_mut(vm).page = Some(core);
    Some(r)
}

/// A method of an interface: the name, the number of arguments, and the function.
pub(crate) type Method = (&'static str, u32, NativeFn);
/// An attribute of an interface: the name, the getter, and the setter.
pub(crate) type Accessor = (&'static str, NativeFn, Option<NativeFn>);

/// Defines methods and attributes on the prototype of an interface. They are enumerable, as WebIDL says.
pub(crate) fn define(vm: &mut Vm, proto: ObjId, methods: &[Method], accessors: &[Accessor]) {
    for (name, length, func) in methods {
        let key = vm.key(name);
        vm.method_key(proto, key, *length, *func, WEC);
    }
    for (name, get, set) in accessors {
        vm.accessor(proto, name, *get, *set);
    }
}

fn illegal_constructor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    vm.type_err("Illegal constructor")
}

/// True for the interface of an HTML element: `HTMLElement` and the interfaces below it.
fn is_element_interface(name: &str) -> bool {
    name.starts_with("HTML") && name.ends_with("Element")
}

/// The name of the interface of the HTML element with a local name (HTML, "element interface"). A valid name of
/// a custom element is not an argument of this function.
pub(crate) fn interface_name(local: &str) -> &'static str {
    match ELEMENTS.iter().find(|(name, _)| *name == local) {
        Some((_, interface)) => interface,
        None if PLAIN.contains(&local) => "HTMLElement",
        None => "HTMLUnknownElement",
    }
}

/// `new HTMLElement()` and `new HTMLButtonElement()` (HTML, "HTML element constructors"). Only the constructor of
/// a custom element can call it, with `super()`. `I` is the place of the interface in the element interfaces of
/// `INTERFACES`: a native function does not know the function object that the script called, thus each
/// interface has a function of its own. The prelude finds the definition of `new.target`, compares the
/// interface with the definition, and gives the element (`custom.js`).
fn element_constructor<const I: usize>(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    let nt = vm.new_target;
    if nt.is_undefined() || !js(vm).custom {
        return vm.type_err("Illegal constructor");
    }
    let name = INTERFACES.iter().map(|(name, _)| *name).filter(|name| is_element_interface(name)).nth(I).expect("an element interface");
    let name = vm.str(name);
    hook(vm, "constructElement", &[nt, name])
}

macro_rules! element_constructors {
    ($($i:literal)*) => { [$(element_constructor::<$i>),*] };
}

/// One constructor function for each element interface of `INTERFACES`. `interfaces` fails if the list is longer.
const ELEMENT_CONSTRUCTORS: [NativeFn; 80] = element_constructors!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39
    40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79
);

/// `new EventTarget()`. A class of the prelude that extends `EventTarget` gets its host data here.
fn event_target_constructor(vm: &mut Vm, _this: Value, _args: &[Value]) -> R {
    if vm.new_target.is_undefined() {
        return vm.type_err("The constructor EventTarget needs 'new'");
    }
    let proto = js(vm).proto("EventTarget");
    let nt = vm.new_target;
    let o = vm.create_from_ctor(nt, proto, ObjectKind::Host(Box::new(Target::default())))?;
    Ok(Value::obj(o))
}

/// Makes the prototype object and the constructor of each interface of a list.
fn interfaces(vm: &mut Vm, anchor: ObjId, list: &[(&'static str, &'static str)]) -> HashMap<&'static str, ObjId> {
    let tag = PropKey::Symbol(vm.realm.sym_to_string_tag);
    let mut protos = HashMap::new();
    let mut ctors: HashMap<&'static str, ObjId> = HashMap::new();
    let mut element_interfaces = 0;
    for (name, parent) in list {
        let proto = vm.new_object();
        let func: NativeFn = match *name {
            name if is_element_interface(name) => {
                element_interfaces += 1;
                *ELEMENT_CONSTRUCTORS.get(element_interfaces - 1).expect("a constructor function for each element interface")
            }
            "EventTarget" => event_target_constructor,
            "Event" => events::event_constructor,
            "Text" => node::text_constructor,
            "Document" => node::document_constructor,
            "Comment" => node::comment_constructor,
            "DocumentFragment" => node::fragment_constructor,
            "Path2D" => canvas::path_constructor,
            "OffscreenCanvas" => offscreen::constructor,
            _ => illegal_constructor,
        };
        let length = match *name {
            "Event" => 1,
            "OffscreenCanvas" => 2,
            _ => 0,
        };
        let ctor = vm.make_ctor(name, length, func, proto);
        if !parent.is_empty() {
            vm.heap.set_proto(proto, Value::obj(protos[parent]));
            vm.heap.set_proto(ctor, Value::obj(ctors[parent]));
        }
        let text = vm.str(name);
        vm.heap.add_prop(proto, tag, CONFIGURABLE, text, Value::UNDEFINED);
        vm.data(anchor, name, Value::obj(proto), WEC);
        protos.insert(*name, proto);
        ctors.insert(*name, ctor);
    }
    protos
}

/// Puts the bindings of the global scope of a dedicated worker into a VM that has the state of the DOM tree
/// (the functions of the events need it; the VM has no node that a script can reach). The global object is a
/// `DedicatedWorkerGlobalScope`. The bindings have the parts that need no document.
pub fn install_worker(vm: &mut Vm) -> Result<(), String> {
    let anchor = vm.new_object();
    vm.realm.intrinsics.insert("GloriaBindings", anchor);
    let protos = interfaces(vm, anchor, WORKER_INTERFACES);
    events::install(vm, &protos);
    canvas::install(vm, &protos);
    trusted::install(vm, &protos);
    let global = vm.realm.global;
    vm.heap.set_proto(global, Value::obj(protos["DedicatedWorkerGlobalScope"]));
    vm.heap.obj_mut(global).kind = ObjectKind::Host(Box::new(Target::default()));
    vm.data(global, "self", Value::obj(global), ENUMERABLE | CONFIGURABLE);
    let trampoline = window::trampoline(vm);
    vm.data(anchor, "trampoline", trampoline, WEC);
    let all = vm.new_object();
    members::install_internal(vm, all);
    events::install_internal(vm, all);
    window::install_internal(vm, all);
    net::install_internal(vm, all);
    globals::install_internal(vm, all);
    worker::install_internal(vm, all);
    broadcast::install_internal(vm, all);
    idb::install_internal(vm, all);
    platform::install_internal(vm, all);
    sockets::install_internal(vm, all);
    compression::install_internal(vm, all);
    crypto::install_internal(vm, all);
    convert::install_internal(vm, all);
    trusted::install_internal(vm, all);
    canvas::install_internal(vm, all);
    offscreen::install_internal(vm, all);
    fonts::install_internal(vm, all);
    timing::install_internal(vm, all);
    wasm::install_internal(vm, all);
    let internal = vm.new_object();
    members::select(vm, internal, all, WORKER_INTERNAL);
    vm.data(anchor, "internal", Value::obj(internal), WEC);
    vm.track_rejections(true);
    vm.set_import_meta_hook(import_meta);
    vm.set_compile_strings_hook(crate::policy::compile_strings);
    wasm::install_hooks(vm);
    run_parts(vm, anchor, internal, protos, HashMap::new(), trampoline, WORKER_PARTS)
}

/// Puts the bindings into the current realm of a VM that has the state of the DOM tree. The global object becomes
/// the window. The realm keeps the objects of the bindings and the document: they live as long as an object of
/// the realm lives.
pub fn install(vm: &mut Vm) -> Result<(), String> {
    crate::work::install();
    let anchor = vm.new_object();
    vm.realm.intrinsics.insert("GloriaBindings", anchor);
    let protos = interfaces(vm, anchor, INTERFACES);

    node::install(vm, &protos);
    events::install(vm, &protos);
    collections::install(vm, &protos);
    canvas::install(vm, &protos);
    trusted::install(vm, &protos);
    pointer::install(vm, &protos);
    reflect::install(vm, &protos);

    // The global object is the window: an event target with the prototype `Window.prototype`.
    let global = vm.realm.global;
    vm.heap.set_proto(global, Value::obj(protos["Window"]));
    named::install(vm, &protos);
    vm.heap.obj_mut(global).kind = ObjectKind::Host(Box::new(Target::default()));
    let document = vm.document();
    let name = if vm.doc_data(document).html { "HTMLDocument" } else { "XMLDocument" };
    vm.heap.set_proto(ObjId(document.0), Value::obj(protos[name]));
    vm.data(anchor, "document", document.value(), WEC);
    // A script cannot change `document`, `window`, and `top` (Web IDL, `[LegacyUnforgeable]`). Its assignment to `self`
    // or to `frames` puts a value in the place of the window (`[Replaceable]`). The four are data properties, because a
    // read of a data property is faster.
    vm.data(global, "document", document.value(), ENUMERABLE);
    for (name, flags) in [("window", ENUMERABLE), ("self", WEC), ("frames", WEC)] {
        vm.data(global, name, Value::obj(global), flags);
    }
    frames::install(vm, &protos);
    let trampoline = window::trampoline(vm);
    vm.data(anchor, "trampoline", trampoline, WEC);

    // The prelude is a function that takes the internal functions and returns the functions that Rust calls.
    let internal = vm.new_object();
    node::install_internal(vm, internal);
    open::install_internal(vm, internal);
    members::install_internal(vm, internal);
    events::install_internal(vm, internal);
    collections::install_internal(vm, internal);
    window::install_internal(vm, internal);
    net::install_internal(vm, internal);
    globals::install_internal(vm, internal);
    documents::install_internal(vm, internal);
    editing::install_internal(vm, internal);
    highlight::install_internal(vm, internal);
    xpath::install_internal(vm, internal);
    pointer::install_internal(vm, internal);
    internals::install_internal(vm, internal);
    toplayer::install_internal(vm, internal);
    frames::install_internal(vm, internal);
    shadow::install_internal(vm, internal);
    sheets::install_internal(vm, internal);
    canvas::install_internal(vm, internal);
    offscreen::install_internal(vm, internal);
    worker::install_internal(vm, internal);
    broadcast::install_internal(vm, internal);
    idb::install_internal(vm, internal);
    platform::install_internal(vm, internal);
    cookies::install_internal(vm, internal);
    media::install_internal(vm, internal);
    sockets::install_internal(vm, internal);
    compression::install_internal(vm, internal);
    crypto::install_internal(vm, internal);
    fonts::install_internal(vm, internal);
    timing::install_internal(vm, internal);
    wasm::install_internal(vm, internal);
    refs::install_internal(vm, internal);
    animations::install_internal(vm, internal);
    svg::install_internal(vm, internal);
    convert::install_internal(vm, internal);
    sanitizer::install_internal(vm, internal);
    trusted::install_internal(vm, internal);
    vm.data(anchor, "internal", Value::obj(internal), WEC);
    vm.track_rejections(true);
    vm.set_import_meta_hook(import_meta);
    vm.set_compile_strings_hook(crate::policy::compile_strings);
    wasm::install_hooks(vm);
    vm.set_boundary_hook(Some(boundary));
    state::install_internal(vm, internal);
    navigation::install_internal(vm, internal);
    let elements = ELEMENTS.iter().map(|(local, name)| (*local, protos[name])).collect();
    run_parts(vm, anchor, internal, protos, elements, trampoline, PARTS)
}

/// Evaluates the prelude and the parts after it, and keeps the state of the bindings.
fn run_parts(vm: &mut Vm, anchor: ObjId, internal: ObjId, protos: HashMap<&'static str, ObjId>, elements: HashMap<&'static str, ObjId>, trampoline: Value, parts: &[(&str, &'static str)]) -> Result<(), String> {
    vm.set_code_snapshot(SNAPSHOT);
    // The native functions that the prelude calls at its start need the state of the bindings.
    let svg_elements = SVG_ELEMENTS.iter().filter_map(|(local, name)| Some((*local, *protos.get(name)?))).collect();
    dom::state_mut(vm).js = Some(Box::new(Js { protos, elements, svg_elements, hooks: internal, trampoline, observing: false, custom: false, names: (u64::MAX, Vec::new()) }));
    // The text of the bindings has no name. Without this, it gets the name of the last script of the engine:
    // in a frame, that is the URL of another document, and `error.stack` shows it to the scripts of the frame.
    let mark = vm.gc_mark();
    let hooks = match vm.eval_shared_trusted_script(PRELUDE).and_then(|f| vm.call(f, Value::UNDEFINED, &[Value::obj(internal)])) {
        Ok(h) => h.as_obj().ok_or("the prelude does not return an object")?,
        Err(e) => {
            let (name, message) = vm.error_info(e);
            return Err(format!("the prelude failed: {name:?}: {message}"));
        }
    };
    vm.data(anchor, "hooks", Value::obj(hooks), WEC);
    js_mut(vm).hooks = hooks;
    let key = vm.key("shared");
    let shared = vm.get(hooks, key, Value::obj(hooks)).unwrap_or(Value::UNDEFINED);
    let mut size = vm.heap_bytes();
    for (name, source) in parts {
        let result = vm.eval_shared_trusted_script(source).and_then(|f| vm.call(f, Value::UNDEFINED, &[Value::obj(internal), Value::obj(hooks), shared]));
        if let Err(e) = result {
            let (error, message) = vm.error_info(e);
            return Err(format!("{name} failed: {error:?}: {message}"));
        }
        // The start of a file makes much garbage. After a collection the next file uses its slots, so the heap stays
        // small. A collection reads the full heap: the limit keeps the time of a frame in a large heap small.
        if vm.heap_bytes() > size + size / 16 {
            vm.collect_after(mark, &[Value::obj(hooks), shared]);
            size = vm.heap_bytes();
        }
    }
    // From here, the bindings do not see what a script of the page changes in the objects that exist now.
    vm.guard_realm();
    keep_all_files(vm)
}

/// Put the code of each file of the bindings, for documents and for workers, into the table of the thread. Only the
/// first install of a thread compiles: the files that it did not run. Without this, the first worker of a thread
/// compiled the files that only a worker uses, and a page could measure if an earlier page of the thread had a
/// worker (docs/js-engine-design.md, section 2c, "One compilation for each thread").
fn keep_all_files(vm: &mut Vm) -> Result<(), String> {
    for (name, text) in std::iter::once(&("prelude.js", PRELUDE)).chain(PARTS).chain(WORKER_PARTS) {
        if vm.keep_thread_code(text).is_err() {
            return Err(format!("{name} does not compile"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Most functions of the bindings compile at their first call (docs/js-engine-design.md, section 2c). The load
    /// of a file finds each syntax error. This test finds an error of the compiler in a function that no test calls.
    #[test]
    fn each_function_of_the_bindings_compiles() {
        let mut e = gloria_js::Engine::new();
        let prelude = [("prelude.js", super::PRELUDE)];
        let files = super::PARTS.iter().chain(super::WORKER_PARTS).chain(&prelude);
        for (name, text) in files {
            assert!(e.vm().eval_shared_trusted_script(text).is_ok(), "{name}");
            let count = e.vm().compile_shared_code();
            assert!(count.is_ok(), "{name}: {count:?}");
        }
        assert!(e.vm().compile_shared_code().unwrap() > 3000);
    }

    /// The engine does not parse the bodies of the inner functions of a file at its load (docs/js-engine-design.md,
    /// section 2c, "The bodies of inner functions"). This test parses each file in full, so it finds each syntax
    /// error, and it checks the names that the parser collected from each skipped body.
    #[test]
    fn each_file_of_the_bindings_parses_in_full() {
        let prelude = [("prelude.js", super::PRELUDE)];
        let mut skipped = 0;
        for (name, text) in super::PARTS.iter().chain(super::WORKER_PARTS).chain(&prelude) {
            match gloria_js::parser::check_skipped_bodies(text) {
                Ok(n) => skipped += n,
                Err(e) => panic!("{name}: {e}"),
            }
        }
        assert!(skipped > 3000, "{skipped}");
    }

    /// The first install of a thread puts each file of the bindings into the table of the thread, also the files
    /// that only a worker uses. Thus the start of a worker does not depend on an earlier page of the thread.
    #[test]
    fn the_first_install_keeps_each_file() {
        std::thread::spawn(|| {
            let prelude = [("prelude.js", super::PRELUDE)];
            let files: Vec<_> = super::PARTS.iter().chain(super::WORKER_PARTS).chain(&prelude).collect();
            assert!(files.iter().all(|(_, text)| !gloria_js::Vm::has_thread_code(text)));
            let hosts = crate::page::Hosts { text: Box::new(crate::host::FixedText::new()), network: Box::new(crate::host::ScriptedNetwork::new()), clock: Box::new(crate::host::ManualClock::new()), entropy: Box::new(crate::host::TestEntropy::new()) };
            let mut page = crate::page::Page::new(hosts, crate::page::Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
            page.load_html("<!doctype html><p>text</p>", "http://site.test/");
            page.pump();
            for (name, text) in &files {
                assert!(gloria_js::Vm::has_thread_code(text), "{name}");
            }
        })
        .join()
        .unwrap();
    }

    /// The build compiles each file of the bindings (`build.rs`), so the first install of a thread decodes the code
    /// and compiles no file (docs/js-engine-design.md, section 2c, "The code from the build").
    #[test]
    fn the_first_install_compiles_no_file() {
        std::thread::spawn(|| {
            let hosts = crate::page::Hosts { text: Box::new(crate::host::FixedText::new()), network: Box::new(crate::host::ScriptedNetwork::new()), clock: Box::new(crate::host::ManualClock::new()), entropy: Box::new(crate::host::TestEntropy::new()) };
            let mut page = crate::page::Page::new(hosts, crate::page::Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
            page.load_html("<!doctype html><p>text</p><script>new Worker('data:text/javascript,postMessage(1)')</script>", "http://site.test/");
            for _ in 0..5 {
                page.pump();
            }
            let prelude = [("prelude.js", super::PRELUDE)];
            for (name, text) in super::PARTS.iter().chain(super::WORKER_PARTS).chain(&prelude) {
                assert!(gloria_js::Vm::has_thread_code(text), "{name}");
            }
            assert_eq!(gloria_js::Vm::thread_code_compiles(), 0);
        })
        .join()
        .unwrap();
    }

    /// The code of each file in the snapshot of the build is the code of a new compile. This test finds a field that
    /// the encoding loses, and an `Atom` that the decoder does not change.
    #[test]
    fn the_snapshot_of_each_file_is_its_compile() {
        let prelude = [("prelude.js", super::PRELUDE)];
        let mut e = gloria_js::Engine::new();
        e.vm().set_code_snapshot(super::SNAPSHOT);
        let mut count = 0;
        for (name, text) in super::PARTS.iter().chain(super::WORKER_PARTS).chain(&prelude) {
            match e.vm().compare_snapshot_code(text) {
                Ok(n) => count += n,
                Err(e) => panic!("{name}: {e}"),
            }
        }
        assert!(count > 1000, "{count}");
    }

    /// The engines of a thread compile the bindings one time, and the next engine copies the code into its heap
    /// (docs/js-engine-design.md, section 2c, "One compilation for each thread"). This test finds an `Atom` that the
    /// copy does not change.
    #[test]
    fn the_copy_of_each_file_is_its_compile() {
        let prelude = [("prelude.js", super::PRELUDE)];
        let files: Vec<_> = super::PARTS.iter().chain(super::WORKER_PARTS).chain(&prelude).collect();
        let mut first = gloria_js::Engine::new();
        for (name, text) in &files {
            assert!(first.vm().eval_shared_trusted_script(text).is_ok(), "{name}");
        }
        let mut next = gloria_js::Engine::new();
        let mut count = 0;
        for (name, text) in &files {
            match next.vm().compare_thread_code(text) {
                Ok(n) => count += n,
                Err(e) => panic!("{name}: {e}"),
            }
        }
        assert!(count > 1000, "{count}");
    }
}
