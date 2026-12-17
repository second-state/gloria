//! The IDL attributes that reflect a content attribute (HTML, 2.6.1), as one table. All of them have the two native
//! functions of this file: the data of a function has its interface and its place in the table. Thus the table costs a
//! document no memory, and the engine makes a function only when a script reads it.

use super::{arg, dom_err, hook, js, opt_str, string, this_el, R};
use crate::dom::DomTree;
use crate::microsyntax::{parse_integer, parse_non_negative_integer};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::collections::HashMap;

/// The largest value of a reflected `long` and `unsigned long` (HTML, 2.6.1).
const MAX: i64 = i32::MAX as i64;

/// How an IDL attribute reads and writes its content attribute.
enum Kind {
    /// A `DOMString`.
    Str,
    /// A `DOMString` with `[LegacyNullToEmptyString]`: an assignment of null sets the empty string.
    NullEmpty,
    /// A string or null: null for no attribute. An assignment of null or undefined removes the attribute.
    Nullable,
    Bool,
    /// A `long` with its default.
    Long(i32),
    /// A `long` limited to only non-negative numbers: -1 for no attribute. An assignment of a negative value throws.
    NonNegative,
    /// An `unsigned long` limited to only positive numbers, with its default. An assignment of 0 throws.
    Positive(u32),
    /// The same with fallback: an assignment of 0 sets the default.
    PositiveFallback(u32),
    /// An `unsigned long`. The default is 0.
    Unsigned,
    /// An `unsigned long` that is clamped to a range: the default, the smallest, and the largest value.
    Clamped(u32, u32, u32),
    Url,
    /// A URL whose default is the URL of the document: `action` and `formAction`.
    UrlOrDocument,
    /// The `href` of a `base` element: the base URL is the fallback base URL of the document.
    BaseUrl,
    /// An enumerated attribute that is limited to only known values: the values, the value for no attribute, and the
    /// value for an unknown one. The match is ASCII case-insensitive, and the value is not trimmed.
    Enum(&'static [&'static str], &'static str, &'static str),
    /// A CORS settings attribute (HTML, 2.5.4): null for no attribute. An assignment of null removes the attribute.
    Cors,
    /// The `autocomplete` of a form control (HTML, 4.10.18.7, the IDL-exposed autofill value).
    Autofill,
    /// A `DOMTokenList`: the kind of the collection of `collections.rs`.
    Tokens(&'static str),
    /// An object of SVG such as an `SVGAnimatedLength`. The text has the kind of `svg.js` and its arguments: a length has
    /// its axis (0 is the width, 1 the height, 2 the diagonal of the viewport) and its default, and an enumeration has the
    /// number of its default and its values. The attribute is read-only.
    Svg(&'static str),
}

use Kind::*;

type Row = (&'static str, &'static str, Kind);

const REFERRER: Kind = Enum(
    &["no-referrer", "no-referrer-when-downgrade", "same-origin", "origin", "strict-origin", "origin-when-cross-origin", "strict-origin-when-cross-origin", "unsafe-url"],
    "",
    "",
);
const METHOD: &[&str] = &["get", "post", "dialog"];
const ENCTYPE: &[&str] = &["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"];
const POPOVER_ACTION: Kind = Enum(&["toggle", "show", "hide"], "toggle", "toggle");
const INPUT_TYPES: &[&str] = &[
    "hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time", "datetime-local", "number", "range", "color", "checkbox", "radio",
    "file", "submit", "image", "reset", "button",
];

/// The attributes of each interface: the IDL attribute, the content attribute, and the kind. A member that is not a
/// plain reflection is in `dom.js` or in another file of the bindings.
const TABLE: &[(&str, &[Row])] = &[
    ("Element", &[
        ("id", "id", Str), ("className", "class", Str), ("slot", "slot", Str), ("role", "role", Nullable),
        ("ariaAtomic", "aria-atomic", Nullable), ("ariaAutoComplete", "aria-autocomplete", Nullable), ("ariaBrailleLabel", "aria-braillelabel", Nullable),
        ("ariaBrailleRoleDescription", "aria-brailleroledescription", Nullable), ("ariaBusy", "aria-busy", Nullable), ("ariaChecked", "aria-checked", Nullable),
        ("ariaColCount", "aria-colcount", Nullable), ("ariaColIndex", "aria-colindex", Nullable), ("ariaColIndexText", "aria-colindextext", Nullable),
        ("ariaColSpan", "aria-colspan", Nullable), ("ariaCurrent", "aria-current", Nullable), ("ariaDescription", "aria-description", Nullable),
        ("ariaDisabled", "aria-disabled", Nullable), ("ariaExpanded", "aria-expanded", Nullable), ("ariaHasPopup", "aria-haspopup", Nullable),
        ("ariaHidden", "aria-hidden", Nullable), ("ariaInvalid", "aria-invalid", Nullable), ("ariaKeyShortcuts", "aria-keyshortcuts", Nullable),
        ("ariaLabel", "aria-label", Nullable), ("ariaLevel", "aria-level", Nullable), ("ariaLive", "aria-live", Nullable), ("ariaModal", "aria-modal", Nullable),
        ("ariaMultiLine", "aria-multiline", Nullable), ("ariaMultiSelectable", "aria-multiselectable", Nullable), ("ariaOrientation", "aria-orientation", Nullable),
        ("ariaPlaceholder", "aria-placeholder", Nullable), ("ariaPosInSet", "aria-posinset", Nullable), ("ariaPressed", "aria-pressed", Nullable),
        ("ariaReadOnly", "aria-readonly", Nullable), ("ariaRelevant", "aria-relevant", Nullable), ("ariaRequired", "aria-required", Nullable),
        ("ariaRoleDescription", "aria-roledescription", Nullable), ("ariaRowCount", "aria-rowcount", Nullable), ("ariaRowIndex", "aria-rowindex", Nullable),
        ("ariaRowIndexText", "aria-rowindextext", Nullable), ("ariaRowSpan", "aria-rowspan", Nullable), ("ariaSelected", "aria-selected", Nullable),
        ("ariaSetSize", "aria-setsize", Nullable), ("ariaSort", "aria-sort", Nullable), ("ariaValueMax", "aria-valuemax", Nullable),
        ("ariaValueMin", "aria-valuemin", Nullable), ("ariaValueNow", "aria-valuenow", Nullable), ("ariaValueText", "aria-valuetext", Nullable),
    ]),
    ("HTMLElement", &[
        ("title", "title", Str), ("lang", "lang", Str), ("dir", "dir", Enum(&["ltr", "rtl", "auto"], "", "")), ("inert", "inert", Bool),
        ("autofocus", "autofocus", Bool), ("accessKey", "accesskey", Str),
        ("enterKeyHint", "enterkeyhint", Enum(&["enter", "done", "go", "next", "previous", "search", "send"], "", "")),
        ("inputMode", "inputmode", Enum(&["none", "text", "tel", "url", "email", "numeric", "decimal", "search"], "", "")),
    ]),
    ("SVGElement", &[("autofocus", "autofocus", Bool)]),
    ("MathMLElement", &[("autofocus", "autofocus", Bool)]),
    ("HTMLAnchorElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("href", "href", Url), ("target", "target", Str), ("rel", "rel", Str), ("relList", "rel", Tokens("linkRel")),
        ("download", "download", Str), ("hreflang", "hreflang", Str), ("type", "type", Str), ("name", "name", Str), ("charset", "charset", Str),
        ("coords", "coords", Str), ("rev", "rev", Str), ("shape", "shape", Str),
    ]),
    ("HTMLAreaElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("href", "href", Url), ("target", "target", Str), ("rel", "rel", Str), ("relList", "rel", Tokens("linkRel")),
        ("download", "download", Str), ("alt", "alt", Str), ("coords", "coords", Str), ("shape", "shape", Str), ("noHref", "nohref", Bool),
    ]),
    ("HTMLBaseElement", &[("href", "href", BaseUrl), ("target", "target", Str)]),
    ("HTMLBodyElement", &[
        ("background", "background", Str), ("bgColor", "bgcolor", NullEmpty), ("text", "text", NullEmpty), ("link", "link", NullEmpty), ("vLink", "vlink", NullEmpty),
        ("aLink", "alink", NullEmpty),
    ]),
    ("HTMLBRElement", &[("clear", "clear", Str)]),
    ("HTMLButtonElement", &[
        ("type", "type", Enum(&["submit", "reset", "button"], "submit", "submit")), ("name", "name", Str), ("value", "value", Str), ("disabled", "disabled", Bool),
        ("formAction", "formaction", UrlOrDocument), ("formEnctype", "formenctype", Enum(ENCTYPE, "", ENCTYPE[0])),
        ("formMethod", "formmethod", Enum(METHOD, "", "get")), ("formNoValidate", "formnovalidate", Bool), ("formTarget", "formtarget", Str),
        ("popoverTargetAction", "popovertargetaction", POPOVER_ACTION),
    ]),
    ("HTMLDataElement", &[("value", "value", Str)]),
    ("HTMLDetailsElement", &[("open", "open", Bool), ("name", "name", Str)]),
    ("HTMLDialogElement", &[("open", "open", Bool)]),
    ("HTMLDirectoryElement", &[("compact", "compact", Bool)]),
    ("HTMLDivElement", &[("align", "align", Str)]),
    ("HTMLDListElement", &[("compact", "compact", Bool)]),
    ("HTMLEmbedElement", &[
        ("src", "src", Url), ("type", "type", Str), ("width", "width", Str), ("height", "height", Str), ("align", "align", Str), ("name", "name", Str),
    ]),
    ("HTMLFieldSetElement", &[("disabled", "disabled", Bool), ("name", "name", Str)]),
    ("HTMLFontElement", &[("color", "color", NullEmpty), ("face", "face", Str), ("size", "size", Str)]),
    ("HTMLFormElement", &[
        ("action", "action", UrlOrDocument), ("method", "method", Enum(METHOD, "get", "get")), ("name", "name", Str), ("target", "target", Str),
        ("acceptCharset", "accept-charset", Str), ("enctype", "enctype", Enum(ENCTYPE, ENCTYPE[0], ENCTYPE[0])),
        ("encoding", "enctype", Enum(ENCTYPE, ENCTYPE[0], ENCTYPE[0])), ("noValidate", "novalidate", Bool),
        ("autocomplete", "autocomplete", Enum(&["on", "off"], "on", "on")), ("rel", "rel", Str), ("relList", "rel", Tokens("linkRel")),
    ]),
    ("HTMLFrameSetElement", &[("cols", "cols", Str), ("rows", "rows", Str)]),
    ("HTMLHeadingElement", &[("align", "align", Str)]),
    ("HTMLHRElement", &[("align", "align", Str), ("color", "color", Str), ("noShade", "noshade", Bool), ("size", "size", Str), ("width", "width", Str)]),
    ("HTMLHtmlElement", &[("version", "version", Str)]),
    ("HTMLIFrameElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("src", "src", Url), ("name", "name", Str), ("width", "width", Str), ("height", "height", Str),
        ("srcdoc", "srcdoc", Str), ("sandbox", "sandbox", Tokens("sandbox")), ("allow", "allow", Str), ("allowFullscreen", "allowfullscreen", Bool),
        ("align", "align", Str), ("frameBorder", "frameborder", Str), ("longDesc", "longdesc", Url), ("marginHeight", "marginheight", NullEmpty),
        ("marginWidth", "marginwidth", NullEmpty), ("scrolling", "scrolling", Str),
        // The values and the default of Chrome. The HTML Standard has no `auto`, and its default is `eager`.
        ("loading", "loading", Enum(&["auto", "eager", "lazy"], "auto", "auto")),
    ]),
    ("HTMLImageElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("name", "name", Str), ("src", "src", Url), ("alt", "alt", Str), ("srcset", "srcset", Str), ("sizes", "sizes", Str),
        ("loading", "loading", Enum(&["lazy", "eager"], "eager", "eager")), ("decoding", "decoding", Enum(&["sync", "async", "auto"], "auto", "auto")),
        ("useMap", "usemap", Str), ("isMap", "ismap", Bool), ("crossOrigin", "crossorigin", Cors), ("hspace", "hspace", Unsigned), ("vspace", "vspace", Unsigned),
        ("border", "border", NullEmpty), ("align", "align", Str), ("longDesc", "longdesc", Url), ("lowsrc", "lowsrc", Url),
    ]),
    ("HTMLInputElement", &[
        ("type", "type", Enum(INPUT_TYPES, "text", "text")), ("name", "name", Str), ("defaultValue", "value", Str), ("defaultChecked", "checked", Bool),
        ("disabled", "disabled", Bool), ("readOnly", "readonly", Bool), ("required", "required", Bool), ("placeholder", "placeholder", Str),
        ("maxLength", "maxlength", NonNegative), ("minLength", "minlength", NonNegative), ("min", "min", Str), ("max", "max", Str), ("step", "step", Str),
        ("pattern", "pattern", Str), ("autocomplete", "autocomplete", Autofill), ("multiple", "multiple", Bool), ("size", "size", Positive(20)), ("src", "src", Url),
        ("alt", "alt", Str), ("accept", "accept", Str), ("capture", "capture", Str), ("webkitdirectory", "webkitdirectory", Bool), ("align", "align", Str),
        ("dirName", "dirname", Str), ("useMap", "usemap", Str), ("formAction", "formaction", UrlOrDocument), ("formEnctype", "formenctype", Enum(ENCTYPE, "", ENCTYPE[0])),
        ("formMethod", "formmethod", Enum(METHOD, "", "get")), ("formNoValidate", "formnovalidate", Bool), ("formTarget", "formtarget", Str),
        ("popoverTargetAction", "popovertargetaction", POPOVER_ACTION),
    ]),
    ("HTMLLabelElement", &[("htmlFor", "for", Str)]),
    ("HTMLLegendElement", &[("align", "align", Str)]),
    ("HTMLLIElement", &[("value", "value", Long(0)), ("type", "type", Str)]),
    ("HTMLLinkElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("href", "href", Url), ("rel", "rel", Str), ("relList", "rel", Tokens("sheetRel")), ("type", "type", Str),
        ("media", "media", Str), ("hreflang", "hreflang", Str), ("crossOrigin", "crossorigin", Cors), ("disabled", "disabled", Bool), ("integrity", "integrity", Str),
        ("sizes", "sizes", Tokens("sizes")), ("charset", "charset", Str), ("rev", "rev", Str), ("target", "target", Str),
        ("as", "as", Enum(&["fetch", "audio", "audioworklet", "document", "embed", "font", "frame", "iframe", "image", "json", "manifest", "object", "paintworklet", "report",
            "script", "serviceworker", "sharedworker", "style", "text", "track", "video", "webidentity", "worker", "xslt"], "", "")),
    ]),
    ("HTMLMapElement", &[("name", "name", Str)]),
    ("HTMLMenuElement", &[("compact", "compact", Bool)]),
    ("HTMLMetaElement", &[("name", "name", Str), ("content", "content", Str), ("httpEquiv", "http-equiv", Str), ("media", "media", Str), ("scheme", "scheme", Str)]),
    ("HTMLModElement", &[("cite", "cite", Url), ("dateTime", "datetime", Str)]),
    ("HTMLObjectElement", &[
        ("data", "data", Url), ("type", "type", Str), ("name", "name", Str), ("useMap", "usemap", Str), ("width", "width", Str), ("height", "height", Str),
        ("align", "align", Str), ("archive", "archive", Str), ("code", "code", Str), ("declare", "declare", Bool), ("hspace", "hspace", Unsigned),
        ("standby", "standby", Str), ("vspace", "vspace", Unsigned), ("codeBase", "codebase", Url), ("codeType", "codetype", Str), ("border", "border", NullEmpty),
    ]),
    ("HTMLOListElement", &[("start", "start", Long(1)), ("reversed", "reversed", Bool), ("type", "type", Str), ("compact", "compact", Bool)]),
    ("HTMLOptGroupElement", &[("disabled", "disabled", Bool), ("label", "label", Str)]),
    ("HTMLOptionElement", &[("disabled", "disabled", Bool), ("defaultSelected", "selected", Bool)]),
    ("HTMLOutputElement", &[("name", "name", Str), ("htmlFor", "for", Tokens("htmlFor"))]),
    ("HTMLParagraphElement", &[("align", "align", Str)]),
    ("HTMLParamElement", &[("name", "name", Str), ("value", "value", Str), ("type", "type", Str), ("valueType", "valuetype", Str)]),
    ("HTMLPreElement", &[("width", "width", Long(0))]),
    ("HTMLQuoteElement", &[("cite", "cite", Url)]),
    ("HTMLScriptElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("src", "src", Url), ("type", "type", Str), ("defer", "defer", Bool), ("noModule", "nomodule", Bool),
        ("charset", "charset", Str), ("crossOrigin", "crossorigin", Cors), ("integrity", "integrity", Str), ("event", "event", Str), ("htmlFor", "for", Str),
    ]),
    ("HTMLSelectElement", &[
        ("name", "name", Str), ("disabled", "disabled", Bool), ("multiple", "multiple", Bool), ("required", "required", Bool), ("size", "size", Unsigned),
        ("autocomplete", "autocomplete", Autofill),
    ]),
    ("HTMLSlotElement", &[("name", "name", Str)]),
    ("HTMLMediaElement", &[
        ("src", "src", Url), ("crossOrigin", "crossorigin", Cors), ("autoplay", "autoplay", Bool), ("loop", "loop", Bool), ("controls", "controls", Bool),
        ("defaultMuted", "muted", Bool), ("controlsList", "controlslist", Tokens("controlsList")),
    ]),
    ("HTMLVideoElement", &[
        ("width", "width", Unsigned), ("height", "height", Unsigned), ("poster", "poster", Url), ("playsInline", "playsinline", Bool),
    ]),
    ("HTMLSourceElement", &[
        ("src", "src", Url), ("type", "type", Str), ("srcset", "srcset", Str), ("sizes", "sizes", Str), ("media", "media", Str), ("width", "width", Unsigned),
        ("height", "height", Unsigned),
    ]),
    ("HTMLStyleElement", &[("media", "media", Str), ("type", "type", Str)]),
    ("HTMLTableCaptionElement", &[("align", "align", Str)]),
    ("HTMLTableCellElement", &[
        ("colSpan", "colspan", Clamped(1, 1, 1000)), ("rowSpan", "rowspan", Clamped(1, 0, 65534)), ("headers", "headers", Str),
        ("scope", "scope", Enum(&["row", "col", "rowgroup", "colgroup"], "", "")), ("abbr", "abbr", Str), ("align", "align", Str), ("axis", "axis", Str),
        ("bgColor", "bgcolor", NullEmpty), ("ch", "char", Str), ("chOff", "charoff", Str), ("height", "height", Str), ("noWrap", "nowrap", Bool),
        ("vAlign", "valign", Str), ("width", "width", Str),
    ]),
    ("HTMLTableColElement", &[
        ("span", "span", Clamped(1, 1, 1000)), ("align", "align", Str), ("ch", "char", Str), ("chOff", "charoff", Str), ("vAlign", "valign", Str), ("width", "width", Str),
    ]),
    ("HTMLTableElement", &[
        ("align", "align", Str), ("bgColor", "bgcolor", NullEmpty), ("border", "border", Str), ("cellPadding", "cellpadding", NullEmpty),
        ("cellSpacing", "cellspacing", NullEmpty), ("frame", "frame", Str), ("rules", "rules", Str), ("summary", "summary", Str), ("width", "width", Str),
    ]),
    ("HTMLTableRowElement", &[
        ("align", "align", Str), ("bgColor", "bgcolor", NullEmpty), ("ch", "char", Str), ("chOff", "charoff", Str), ("vAlign", "valign", Str),
    ]),
    ("HTMLTableSectionElement", &[("align", "align", Str), ("ch", "char", Str), ("chOff", "charoff", Str), ("vAlign", "valign", Str)]),
    ("HTMLTemplateElement", &[
        ("shadowRootMode", "shadowrootmode", Enum(&["open", "closed"], "", "")), ("shadowRootDelegatesFocus", "shadowrootdelegatesfocus", Bool),
        ("shadowRootClonable", "shadowrootclonable", Bool), ("shadowRootSerializable", "shadowrootserializable", Bool),
        ("shadowRootSlotAssignment", "shadowrootslotassignment", Enum(&["named", "manual"], "named", "named")),
    ]),
    ("HTMLTextAreaElement", &[
        ("name", "name", Str), ("disabled", "disabled", Bool), ("readOnly", "readonly", Bool), ("required", "required", Bool), ("placeholder", "placeholder", Str),
        ("rows", "rows", PositiveFallback(2)), ("cols", "cols", PositiveFallback(20)), ("maxLength", "maxlength", NonNegative), ("minLength", "minlength", NonNegative),
        ("wrap", "wrap", Str), ("autocomplete", "autocomplete", Autofill), ("dirName", "dirname", Str),
    ]),
    ("HTMLTimeElement", &[("dateTime", "datetime", Str)]),
    ("HTMLTrackElement", &[
        ("kind", "kind", Enum(&["subtitles", "captions", "descriptions", "chapters", "metadata"], "subtitles", "metadata")), ("src", "src", Url),
        ("srclang", "srclang", Str), ("label", "label", Str), ("default", "default", Bool),
    ]),
    ("HTMLUListElement", &[("compact", "compact", Bool), ("type", "type", Str)]),
    ("SVGAElement", &[
        ("referrerPolicy", "referrerpolicy", REFERRER), ("rel", "rel", Str), ("relList", "rel", Tokens("linkRel")), ("download", "download", Str),
        ("hreflang", "hreflang", Str), ("type", "type", Str),
    ]),
    ("SVGImageElement", &[("crossOrigin", "crossorigin", Cors)]),
    ("SVGScriptElement", &[("type", "type", Str)]),
    ("SVGStyleElement", &[("media", "media", Str), ("title", "title", Str), ("type", "type", Str)]),
    // The animated values of SVG (SVG 2, and Filter Effects for the filter primitives).
    ("SVGElement", &[("className", "class", Svg("string"))]),
    ("SVGGraphicsElement", &[
        ("transform", "transform", Svg("transforms")), ("requiredExtensions", "requiredExtensions", Svg("strings")),
        ("systemLanguage", "systemLanguage", Svg("strings")),
    ]),
    ("SVGAnimationElement", &[("requiredExtensions", "requiredExtensions", Svg("strings")), ("systemLanguage", "systemLanguage", Svg("strings"))]),
    ("SVGClipPathElement", &[
        ("transform", "transform", Svg("transforms")), ("clipPathUnits", "clipPathUnits", Svg("choice 1 userSpaceOnUse objectBoundingBox")),
    ]),
    ("SVGGradientElement", &[
        ("gradientTransform", "gradientTransform", Svg("transforms")), ("gradientUnits", "gradientUnits", Svg("choice 2 userSpaceOnUse objectBoundingBox")),
        ("spreadMethod", "spreadMethod", Svg("choice 1 pad reflect repeat")), ("href", "href", Svg("href")),
    ]),
    ("SVGPatternElement", &[
        ("patternTransform", "patternTransform", Svg("transforms")), ("patternUnits", "patternUnits", Svg("choice 2 userSpaceOnUse objectBoundingBox")),
        ("patternContentUnits", "patternContentUnits", Svg("choice 1 userSpaceOnUse objectBoundingBox")), ("viewBox", "viewBox", Svg("box")),
        ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect")), ("x", "x", Svg("length 0 0")), ("y", "y", Svg("length 1 0")),
        ("width", "width", Svg("length 0 auto")), ("height", "height", Svg("length 1 auto")), ("href", "href", Svg("href")),
        ("requiredExtensions", "requiredExtensions", Svg("strings")), ("systemLanguage", "systemLanguage", Svg("strings")),
    ]),
    ("SVGSVGElement", &[
        ("viewBox", "viewBox", Svg("box")), ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect")), ("x", "x", Svg("length 0 0")),
        ("y", "y", Svg("length 1 0")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
    ]),
    ("SVGSymbolElement", &[("viewBox", "viewBox", Svg("box")), ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect"))]),
    ("SVGViewElement", &[("viewBox", "viewBox", Svg("box")), ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect"))]),
    ("SVGMarkerElement", &[
        ("viewBox", "viewBox", Svg("box")), ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect")), ("refX", "refX", Svg("length 0 0")),
        ("refY", "refY", Svg("length 1 0")), ("markerWidth", "markerWidth", Svg("length 0 3")), ("markerHeight", "markerHeight", Svg("length 1 3")),
        ("markerUnits", "markerUnits", Svg("choice 2 userSpaceOnUse strokeWidth")), ("orientAngle", "orient", Svg("angle")),
        ("orientType", "orient", Svg("orient")),
    ]),
    ("SVGImageElement", &[
        ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect")), ("x", "x", Svg("length 0 0")), ("y", "y", Svg("length 1 0")),
        ("width", "width", Svg("length 0 auto")), ("height", "height", Svg("length 1 auto")), ("href", "href", Svg("href")),
    ]),
    ("SVGUseElement", &[
        ("x", "x", Svg("length 0 0")), ("y", "y", Svg("length 1 0")), ("width", "width", Svg("length 0 auto")), ("height", "height", Svg("length 1 auto")),
        ("href", "href", Svg("href")),
    ]),
    ("SVGForeignObjectElement", &[
        ("x", "x", Svg("length 0 0")), ("y", "y", Svg("length 1 0")), ("width", "width", Svg("length 0 auto")), ("height", "height", Svg("length 1 auto")),
    ]),
    ("SVGRectElement", &[
        ("x", "x", Svg("length 0 0")), ("y", "y", Svg("length 1 0")), ("width", "width", Svg("length 0 auto")), ("height", "height", Svg("length 1 auto")),
        ("rx", "rx", Svg("length 0 auto")), ("ry", "ry", Svg("length 1 auto")),
    ]),
    ("SVGMaskElement", &[
        ("x", "x", Svg("length 0 -10%")), ("y", "y", Svg("length 1 -10%")), ("width", "width", Svg("length 0 120%")),
        ("height", "height", Svg("length 1 120%")), ("maskUnits", "maskUnits", Svg("choice 2 userSpaceOnUse objectBoundingBox")),
        ("maskContentUnits", "maskContentUnits", Svg("choice 1 userSpaceOnUse objectBoundingBox")),
        ("requiredExtensions", "requiredExtensions", Svg("strings")), ("systemLanguage", "systemLanguage", Svg("strings")),
    ]),
    ("SVGFilterElement", &[
        ("x", "x", Svg("length 0 -10%")), ("y", "y", Svg("length 1 -10%")), ("width", "width", Svg("length 0 120%")),
        ("height", "height", Svg("length 1 120%")), ("filterUnits", "filterUnits", Svg("choice 2 userSpaceOnUse objectBoundingBox")),
        ("primitiveUnits", "primitiveUnits", Svg("choice 1 userSpaceOnUse objectBoundingBox")),
    ]),
    ("SVGCircleElement", &[("cx", "cx", Svg("length 0 0")), ("cy", "cy", Svg("length 1 0")), ("r", "r", Svg("length 2 0"))]),
    ("SVGEllipseElement", &[
        ("cx", "cx", Svg("length 0 0")), ("cy", "cy", Svg("length 1 0")), ("rx", "rx", Svg("length 0 auto")), ("ry", "ry", Svg("length 1 auto")),
    ]),
    ("SVGRadialGradientElement", &[
        ("cx", "cx", Svg("length 0 50%")), ("cy", "cy", Svg("length 1 50%")), ("r", "r", Svg("length 2 50%")), ("fx", "fx", Svg("length 0 50%")),
        ("fy", "fy", Svg("length 1 50%")), ("fr", "fr", Svg("length 2 0%")),
    ]),
    ("SVGLineElement", &[("x1", "x1", Svg("length 0 0")), ("y1", "y1", Svg("length 1 0")), ("x2", "x2", Svg("length 0 0")), ("y2", "y2", Svg("length 1 0"))]),
    ("SVGLinearGradientElement", &[
        ("x1", "x1", Svg("length 0 0")), ("y1", "y1", Svg("length 1 0")), ("x2", "x2", Svg("length 0 100%")), ("y2", "y2", Svg("length 1 0")),
    ]),
    ("SVGStopElement", &[("offset", "offset", Svg("offset"))]),
    ("SVGAElement", &[("href", "href", Svg("href")), ("target", "target", Svg("string"))]),
    ("SVGScriptElement", &[("href", "href", Svg("href"))]),
    ("SVGMPathElement", &[("href", "href", Svg("href"))]),
    ("SVGTextContentElement", &[("textLength", "textLength", Svg("textLength")), ("lengthAdjust", "lengthAdjust", Svg("choice 1 spacing spacingAndGlyphs"))]),
    ("SVGTextPositioningElement", &[
        ("x", "x", Svg("lengths")), ("y", "y", Svg("lengths")), ("dx", "dx", Svg("lengths")), ("dy", "dy", Svg("lengths")),
        ("rotate", "rotate", Svg("numbers")),
    ]),
    ("SVGTextPathElement", &[
        ("startOffset", "startOffset", Svg("length 2 0")), ("method", "method", Svg("choice 1 align stretch")),
        ("spacing", "spacing", Svg("choice 2 auto exact")), ("side", "side", Svg("choice 1 left right")), ("href", "href", Svg("href")),
    ]),
    ("SVGGeometryElement", &[("pathLength", "pathLength", Svg("number"))]),
    ("SVGFEBlendElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("in2", "in2", Svg("string")),
        ("mode", "mode", Svg("choice 1 normal multiply screen darken lighten overlay color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity")),
    ]),
    ("SVGFEColorMatrixElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("type", "type", Svg("choice 1 matrix saturate hueRotate luminanceToAlpha")),
        ("values", "values", Svg("numbers")),
    ]),
    ("SVGFEComponentTransferElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")),
    ]),
    ("SVGFECompositeElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("in2", "in2", Svg("string")),
        ("operator", "operator", Svg("choice 1 over in out atop xor arithmetic")), ("k1", "k1", Svg("number 0")), ("k2", "k2", Svg("number 0")),
        ("k3", "k3", Svg("number 0")), ("k4", "k4", Svg("number 0")),
    ]),
    ("SVGFEConvolveMatrixElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("orderX", "order", Svg("integerPair 0 3")),
        ("orderY", "order", Svg("integerPair 1 3")), ("kernelMatrix", "kernelMatrix", Svg("numbers")), ("divisor", "divisor", Svg("number 1")),
        ("bias", "bias", Svg("number 0")), ("targetX", "targetX", Svg("integer")), ("targetY", "targetY", Svg("integer")),
        ("edgeMode", "edgeMode", Svg("choice 1 duplicate wrap none")), ("kernelUnitLengthX", "kernelUnitLength", Svg("numberPair 0 0")),
        ("kernelUnitLengthY", "kernelUnitLength", Svg("numberPair 1 0")), ("preserveAlpha", "preserveAlpha", Svg("flag")),
    ]),
    ("SVGFEDiffuseLightingElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("surfaceScale", "surfaceScale", Svg("number 1")),
        ("diffuseConstant", "diffuseConstant", Svg("number 1")), ("kernelUnitLengthX", "kernelUnitLength", Svg("numberPair 0 0")),
        ("kernelUnitLengthY", "kernelUnitLength", Svg("numberPair 1 0")),
    ]),
    ("SVGFEDisplacementMapElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("in2", "in2", Svg("string")), ("scale", "scale", Svg("number 0")),
        ("xChannelSelector", "xChannelSelector", Svg("choice 4 R G B A")), ("yChannelSelector", "yChannelSelector", Svg("choice 4 R G B A")),
    ]),
    ("SVGFEDropShadowElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("dx", "dx", Svg("number 2")), ("dy", "dy", Svg("number 2")),
        ("stdDeviationX", "stdDeviation", Svg("numberPair 0 2")), ("stdDeviationY", "stdDeviation", Svg("numberPair 1 2")),
    ]),
    ("SVGFEFloodElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")),
    ]),
    ("SVGFEGaussianBlurElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("stdDeviationX", "stdDeviation", Svg("numberPair 0 0")),
        ("stdDeviationY", "stdDeviation", Svg("numberPair 1 0")),
    ]),
    ("SVGFEImageElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("href", "href", Svg("href")), ("preserveAspectRatio", "preserveAspectRatio", Svg("aspect")),
    ]),
    ("SVGFEMergeElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")),
    ]),
    ("SVGFEMergeNodeElement", &[("in1", "in", Svg("string"))]),
    ("SVGFEMorphologyElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("operator", "operator", Svg("choice 1 erode dilate")),
        ("radiusX", "radius", Svg("numberPair 0 0")), ("radiusY", "radius", Svg("numberPair 1 0")),
    ]),
    ("SVGFEOffsetElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("dx", "dx", Svg("number 0")), ("dy", "dy", Svg("number 0")),
    ]),
    ("SVGFESpecularLightingElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")), ("surfaceScale", "surfaceScale", Svg("number 1")),
        ("specularConstant", "specularConstant", Svg("number 1")), ("specularExponent", "specularExponent", Svg("number 1")),
        ("kernelUnitLengthX", "kernelUnitLength", Svg("numberPair 0 0")), ("kernelUnitLengthY", "kernelUnitLength", Svg("numberPair 1 0")),
    ]),
    ("SVGFETileElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("in1", "in", Svg("string")),
    ]),
    ("SVGFETurbulenceElement", &[
        ("x", "x", Svg("length 0 0%")), ("y", "y", Svg("length 1 0%")), ("width", "width", Svg("length 0 100%")), ("height", "height", Svg("length 1 100%")),
        ("result", "result", Svg("string")), ("baseFrequencyX", "baseFrequency", Svg("numberPair 0 0")),
        ("baseFrequencyY", "baseFrequency", Svg("numberPair 1 0")), ("numOctaves", "numOctaves", Svg("integer 1")), ("seed", "seed", Svg("number 0")),
        ("stitchTiles", "stitchTiles", Svg("choice 2 stitch noStitch")), ("type", "type", Svg("choice 2 fractalNoise turbulence")),
    ]),
    ("SVGFEDistantLightElement", &[("azimuth", "azimuth", Svg("number 0")), ("elevation", "elevation", Svg("number 0"))]),
    ("SVGFEPointLightElement", &[("x", "x", Svg("number 0")), ("y", "y", Svg("number 0")), ("z", "z", Svg("number 0"))]),
    ("SVGFESpotLightElement", &[
        ("x", "x", Svg("number 0")), ("y", "y", Svg("number 0")), ("z", "z", Svg("number 0")), ("pointsAtX", "pointsAtX", Svg("number 0")),
        ("pointsAtY", "pointsAtY", Svg("number 0")), ("pointsAtZ", "pointsAtZ", Svg("number 0")), ("specularExponent", "specularExponent", Svg("number 1")),
        ("limitingConeAngle", "limitingConeAngle", Svg("number 0")),
    ]),
    ("SVGComponentTransferFunctionElement", &[
        ("type", "type", Svg("choice 1 identity table discrete linear gamma")), ("tableValues", "tableValues", Svg("numbers")),
        ("slope", "slope", Svg("number 1")), ("intercept", "intercept", Svg("number 0")), ("amplitude", "amplitude", Svg("number 1")),
        ("exponent", "exponent", Svg("number 1")), ("offset", "offset", Svg("number 0")),
    ]),
];

/// Define the attributes of the table. The index of the interface is the data of its functions.
pub(crate) fn install(vm: &mut Vm, protos: &HashMap<&'static str, ObjId>) {
    for (i, (interface, rows)) in TABLE.iter().enumerate() {
        let names: Vec<_> = rows.iter().map(|row| (vm.key(row.0), !matches!(row.2, Svg(_)))).collect();
        vm.keyed_accessors(protos[interface], &names, get, set, Value::int(i as i32));
    }
}

/// The element `this` and the row of the function that runs. An object of another interface is a TypeError.
fn row(vm: &mut Vm, this: Value) -> JsResult<(crate::dom::NodeId, &'static Row)> {
    let data = vm.callee_data();
    let (interface, at) = (data[0].as_int().expect("an index"), data[2].as_int().expect("an index"));
    let (interface, rows) = &TABLE[interface as usize];
    let el = this_el(vm, this)?;
    let name = &vm.element(el).expect("an element").name;
    let has = match *interface {
        "Element" => true,
        "HTMLElement" => name.ns == html5ever::ns!(html),
        "SVGElement" => name.ns == html5ever::ns!(svg),
        "MathMLElement" => name.ns == html5ever::ns!(mathml),
        interface => {
            // A base interface (`SVGGraphicsElement`) has the members for each interface that inherits from it.
            let (wanted, mut at) = (js(vm).proto(interface), Some(js(vm).element_proto(name)));
            while let Some(proto) = at.filter(|p| *p != wanted) {
                at = vm.heap.proto_of(proto).as_obj();
            }
            at.is_some()
        }
    };
    if !has {
        return vm.type_err("Illegal invocation");
    }
    Ok((el, &rows[at as usize]))
}

fn get(vm: &mut Vm, this: Value, _: &[Value]) -> R {
    let (el, (name, attr, kind)) = row(vm, this)?;
    if let Tokens(kind) = kind {
        let kind = vm.str(kind);
        return hook(vm, "tokens", &[this, kind]);
    }
    if let Svg(kind) = kind {
        let (name, attr, kind) = (vm.str(name), vm.str(attr), vm.str(kind));
        return hook(vm, "svgAttribute", &[this, name, attr, kind]);
    }
    if let Autofill = kind {
        let hidden = vm.is_html(el, "input") && vm.attr(el, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"));
        let value = vm.attr(el, attr).map_or(String::new(), |v| autofill_value(v, hidden));
        return Ok(vm.str(&value));
    }
    let value = vm.attr(el, attr).map(str::to_string);
    if let Some(v) = &value {
        vm.tick(v.len() as u64 / 32)?;
    }
    let text = value.as_deref();
    let integer = text.and_then(parse_non_negative_integer).filter(|n| *n <= MAX);
    Ok(match kind {
        Str | NullEmpty => vm.str(text.unwrap_or("")),
        Nullable => opt_str(vm, text),
        Bool => Value::bool(text.is_some()),
        Long(default) => Value::num(text.and_then(parse_integer).filter(|n| (-MAX - 1..=MAX).contains(n)).unwrap_or(*default as i64) as f64),
        NonNegative => Value::num(integer.unwrap_or(-1) as f64),
        Positive(default) | PositiveFallback(default) => Value::num(integer.filter(|n| *n > 0).unwrap_or(*default as i64) as f64),
        Unsigned => Value::num(integer.unwrap_or(0) as f64),
        Clamped(default, low, high) => {
            let n = text.and_then(parse_non_negative_integer);
            Value::num(n.map_or(*default as i64, |n| n.clamp(*low as i64, *high as i64)) as f64)
        }
        Url | UrlOrDocument | BaseUrl => {
            let Some(core) = super::core(vm) else { return Ok(vm.str(text.unwrap_or(""))) };
            // The URL parser reads each byte of the two texts.
            let work = (core.base_url.len() + text.map_or(0, str::len)) as u64;
            let url = match (kind, text) {
                (Url, None) => String::new(),
                (UrlOrDocument, None | Some("")) => core.url.clone(),
                (BaseUrl, _) => {
                    let base = core.fallback_base.as_ref().filter(|_| core.url.starts_with("about:")).unwrap_or(&core.url);
                    parse_url(base, text.unwrap_or(""))
                }
                (_, text) => parse_url(&core.base_url, text.unwrap_or("")),
            };
            vm.steps += work;
            vm.str(&url)
        }
        Enum(values, missing, invalid) => {
            let known = text.map(|t| values.iter().find(|v| v.eq_ignore_ascii_case(t)).unwrap_or(invalid));
            vm.str(known.unwrap_or(missing))
        }
        Cors => opt_str(vm, text.map(|t| if t.eq_ignore_ascii_case("use-credentials") { "use-credentials" } else { "anonymous" })),
        Autofill | Tokens(_) | Svg(_) => unreachable!("the kind has its own result"),
    })
}

/// The URL of an attribute, or its text if the URL is not valid (HTML, 2.6.1).
fn parse_url(base: &str, text: &str) -> String {
    use crate::net::url::Url;
    let base = Url::parse(base, None).ok();
    Url::parse(text, base.as_ref()).map_or_else(|_| text.to_string(), |u| u.href())
}

/// ToString and ToNumber in the view of the scripts: a value of a script has the methods that the script gave it.
fn text_of(vm: &mut Vm, v: Value) -> JsResult<String> {
    let v = if v.is_string() { v } else { vm.in_script_view(|vm| vm.to_str(v))? };
    string(vm, v)
}

/// The Web IDL conversion to `long`.
fn long_of(vm: &mut Vm, v: Value) -> JsResult<i32> {
    vm.in_script_view(|vm| vm.to_int32(v))
}

/// The text for an attribute that can be a sink of Trusted Types (`HTMLScriptElement.src`).
fn sink_text(vm: &mut Vm, el: crate::dom::NodeId, name: &str, attr: &str, v: Value) -> JsResult<String> {
    let input = super::trusted::Input::read(vm, v, false)?;
    super::trusted::property(vm, el, name, attr, input)
}

fn set(vm: &mut Vm, this: Value, args: &[Value]) -> R {
    let (el, (name, attr, kind)) = row(vm, this)?;
    let v = arg(args, 0);
    let text = match kind {
        // The sinks of Trusted Types.
        Str | Url if matches!(*name, "src" | "srcdoc" | "data" | "codeBase") => Some(sink_text(vm, el, name, attr, v)?),
        Str | Url | UrlOrDocument | BaseUrl | Enum(..) | Autofill | Tokens(_) => Some(text_of(vm, v)?),
        NullEmpty => Some(if v.is_null() { String::new() } else { text_of(vm, v)? }),
        Nullable | Cors => if v.is_nullish() { None } else { Some(text_of(vm, v)?) },
        Bool => vm.to_boolean(v).then(String::new),
        Long(_) => Some(long_of(vm, v)?.to_string()),
        NonNegative => {
            let n = long_of(vm, v)?;
            if n < 0 {
                return dom_err(vm, "IndexSizeError", &format!("The value of {name} is negative"));
            }
            Some(n.to_string())
        }
        Positive(default) | PositiveFallback(default) => {
            let n = long_of(vm, v)? as u32;
            if n == 0 && matches!(kind, Positive(_)) {
                return dom_err(vm, "IndexSizeError", &format!("The value of {name} is 0"));
            }
            Some(if n >= 1 && n as i64 <= MAX { n } else { *default }.to_string())
        }
        Unsigned => Some(Some(long_of(vm, v)? as u32).filter(|n| *n as i64 <= MAX).unwrap_or(0).to_string()),
        Clamped(default, ..) => Some(Some(long_of(vm, v)? as u32).filter(|n| *n as i64 <= MAX).unwrap_or(*default).to_string()),
        Svg(_) => unreachable!("the attribute has no setter"),
    };
    match text {
        Some(text) => super::node::set_attribute(vm, el, attr, &text)?,
        None => super::node::remove_attribute(vm, el, attr)?,
    }
    Ok(Value::UNDEFINED)
}

/// The autofill field names of the category Normal (HTML, 4.10.18.7.1).
const FIELDS: &[&str] = &[
    "name", "honorific-prefix", "given-name", "additional-name", "family-name", "honorific-suffix", "nickname", "username", "new-password", "current-password",
    "one-time-code", "organization-title", "organization", "street-address", "address-line1", "address-line2", "address-line3", "address-level4", "address-level3",
    "address-level2", "address-level1", "country", "country-name", "postal-code", "cc-name", "cc-given-name", "cc-additional-name", "cc-family-name", "cc-number",
    "cc-exp", "cc-exp-month", "cc-exp-year", "cc-csc", "cc-type", "transaction-currency", "transaction-amount", "language", "bday", "bday-day", "bday-month",
    "bday-year", "sex", "url", "photo",
];

/// The field names of the category Contact.
const CONTACT_FIELDS: &[&str] =
    &["tel", "tel-country-code", "tel-national", "tel-area-code", "tel-local", "tel-local-prefix", "tel-local-suffix", "tel-extension", "email", "impp"];

/// The IDL-exposed autofill value of an `autocomplete` attribute (HTML, 4.10.18.7.1). `hidden`: the control is a hidden
/// input, which cannot have `on` or `off`.
fn autofill_value(text: &str, hidden: bool) -> String {
    // The longest list has seven tokens.
    let mut tokens: Vec<String> = text.split_ascii_whitespace().take(8).map(str::to_ascii_lowercase).collect();
    let all = tokens.join(" ");
    let mut last = tokens.pop();
    if last.as_deref() == Some("webauthn") && !tokens.is_empty() {
        last = tokens.pop();
    }
    let Some(field) = last else { return String::new() };
    if field == "on" || field == "off" {
        return if tokens.is_empty() && all == field && !hidden { field } else { String::new() };
    }
    if CONTACT_FIELDS.contains(&&*field) {
        tokens.pop_if(|t| ["home", "work", "mobile", "fax", "pager"].contains(&&**t));
    } else if !FIELDS.contains(&&*field) {
        return String::new();
    }
    tokens.pop_if(|t| t == "shipping" || t == "billing");
    tokens.pop_if(|t| t.starts_with("section-"));
    if tokens.is_empty() { all } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::autofill_value;

    #[test]
    fn the_autofill_value_has_only_known_tokens_in_their_order() {
        for (text, value) in [
            ("ON", "on"), ("off", "off"), ("", ""), ("foo", ""), ("email", "email"), ("  Shipping   Street-Address ", "shipping street-address"),
            ("section-a billing work tel", "section-a billing work tel"), ("work section-a tel", ""), ("home name", ""), ("username webauthn", "username webauthn"),
            ("webauthn", ""), ("on email", ""), ("a b c d e f g h i name", ""),
        ] {
            assert_eq!(autofill_value(text, false), value, "{text}");
        }
        assert_eq!(autofill_value("on", true), "");
    }
}
