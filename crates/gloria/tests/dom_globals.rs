//! The audit of the global object: each name that pages use often is implemented, or it is absent on purpose so
//! that a feature test of a page finds that (`typeof X === 'undefined'`). A name that is present and does nothing
//! is the bad case: a page then takes the wrong branch without a sign.
//!
//! The table is also in docs/browser-design.md, section 12. The list for the global scope of a worker is in
//! `worker_scope.rs`.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::{LogEntry, LogLevel};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Expressions that must have the type `function`.
const FUNCTIONS: &str = "
    HTMLMediaElement HTMLVideoElement HTMLAudioElement Audio TimeRanges MediaError TextTrack TextTrackList TextTrackCue TextTrackCueList VTTCue TrackEvent VideoPlaybackQuality
    document.createElement('video').canPlayType document.createElement('video').play document.createElement('video').requestVideoFrameCallback
    Event CustomEvent UIEvent MouseEvent KeyboardEvent FocusEvent InputEvent CompositionEvent PointerEvent WheelEvent
    MessageEvent ProgressEvent PopStateEvent HashChangeEvent PageTransitionEvent StorageEvent ErrorEvent PromiseRejectionEvent SubmitEvent FormDataEvent SecurityPolicyViolationEvent ReportingObserver ReportBody CSPViolationReportBody
    HTMLInputElement.prototype.showPicker HTMLSelectElement.prototype.showPicker HTMLScriptElement.supports
    TransitionEvent AnimationEvent ClipboardEvent DragEvent DataTransfer DataTransferItem DataTransferItemList
    Animation AnimationEffect KeyframeEffect AnimationTimeline DocumentTimeline AnimationPlaybackEvent CSSAnimation CSSTransition
    document.body.setPointerCapture document.body.releasePointerCapture document.body.hasPointerCapture
    document.body.animate document.body.getAnimations document.getAnimations Animation.prototype.commitStyles KeyframeEffect.prototype.setKeyframes
    EventTarget AbortController AbortSignal DOMException
    Node Element HTMLElement Document DocumentFragment Text Comment CharacterData Attr NodeList HTMLCollection DOMTokenList NamedNodeMap
    HTMLInputElement HTMLFormElement HTMLAnchorElement HTMLImageElement HTMLSelectElement HTMLTextAreaElement HTMLButtonElement
    HTMLDivElement HTMLSpanElement HTMLScriptElement HTMLStyleElement HTMLLinkElement HTMLIFrameElement HTMLTemplateElement
    XPathEvaluator XPathExpression XPathResult document.evaluate document.createExpression document.createNSResolver XPathEvaluator.prototype.evaluate
    NodeFilter TreeWalker NodeIterator MessageChannel MessagePort BroadcastChannel WebSocket EventSource CloseEvent IDBFactory IDBDatabase IDBTransaction IDBObjectStore IDBIndex IDBKeyRange IDBCursor IDBCursorWithValue IDBRequest IDBOpenDBRequest IDBVersionChangeEvent IDBRecord DOMStringList Permissions PermissionStatus navigator.permissions.query Scheduler scheduler.postTask scheduler.yield TaskController TaskSignal TaskPriorityChangeEvent PerformanceNavigationTiming PerformanceResourceTiming Performance performance.clearResourceTimings performance.setResourceTimingBufferSize performance.addEventListener Worker Worker.prototype.postMessage Worker.prototype.terminate
    XMLDocument DocumentType ProcessingInstruction DOMImplementation DOMParser XMLSerializer Range Selection AbstractRange StaticRange Highlight HighlightRegistry InputEvent.prototype.getTargetRanges
    getSelection document.getSelection document.createRange document.createProcessingInstruction
    document.implementation.createHTMLDocument document.implementation.createDocument document.implementation.createDocumentType
    CustomElementRegistry customElements.define customElements.whenDefined
    ElementInternals CustomStateSet document.body.attachInternals ElementInternals.prototype.setFormValue ElementInternals.prototype.setValidity
    MutationObserver IntersectionObserver ResizeObserver MutationRecord IntersectionObserverEntry ResizeObserverEntry ResizeObserverSize
    Image Option
    HTMLCanvasElement CanvasRenderingContext2D CanvasGradient CanvasPattern Path2D ImageData TextMetrics
    OffscreenCanvas OffscreenCanvasRenderingContext2D ImageBitmap ImageBitmapRenderingContext createImageBitmap
    OffscreenCanvas.prototype.convertToBlob OffscreenCanvas.prototype.transferToImageBitmap
    document.createElement('canvas').transferControlToOffscreen
    FontFace FontFaceSet FontFaceSetLoadEvent document.fonts.add document.fonts.check document.fonts.load
    DOMMatrix DOMMatrixReadOnly DOMPoint DOMPointReadOnly
    document.createElement('canvas').getContext document.createElement('canvas').toDataURL document.createElement('canvas').toBlob
    URL URLSearchParams URLPattern FormData Blob File FileList FileReader TextEncoder TextDecoder Headers Request Response XMLHttpRequest fetch
    WebAssembly.compileStreaming WebAssembly.instantiateStreaming WebAssembly.Module WebAssembly.Memory WebAssembly.CompileError
    ReadableStream ReadableStreamDefaultReader ReadableStreamDefaultController WritableStream WritableStreamDefaultWriter
    WritableStreamDefaultController TransformStream TransformStreamDefaultController ByteLengthQueuingStrategy CountQueuingStrategy
    ReadableStreamBYOBReader ReadableByteStreamController ReadableStreamBYOBRequest
    TextEncoderStream TextDecoderStream CompressionStream DecompressionStream
    ReadableStream.from ReadableStream.prototype.pipeTo ReadableStream.prototype.pipeThrough ReadableStream.prototype.tee
    Blob.prototype.stream
    Storage History Location
    CSSStyleDeclaration DOMRect DOMRectReadOnly VisualViewport
    setTimeout clearTimeout setInterval clearInterval requestAnimationFrame cancelAnimationFrame queueMicrotask
    requestIdleCallback cancelIdleCallback
    alert confirm prompt atob btoa structuredClone getComputedStyle matchMedia reportError
    scrollTo scrollBy scroll open close print focus blur stop postMessage
    addEventListener removeEventListener dispatchEvent
    CSS.supports CSS.escape crypto.getRandomValues crypto.randomUUID crypto.subtle.digest
    crypto.subtle.encrypt crypto.subtle.decrypt crypto.subtle.sign crypto.subtle.verify crypto.subtle.importKey crypto.subtle.exportKey
    crypto.subtle.generateKey crypto.subtle.deriveBits crypto.subtle.deriveKey crypto.subtle.wrapKey crypto.subtle.unwrapKey
    CryptoKey SubtleCrypto
    performance.now performance.mark performance.measure performance.getEntriesByType performance.getEntriesByName
    performance.getEntries performance.clearMarks performance.clearMeasures
    PerformanceObserver PerformanceEntry PerformanceMark PerformanceMeasure PerformanceObserverEntryList PerformancePaintTiming LargestContentfulPaint LayoutShift LayoutShiftAttribution
    PerformanceEventTiming EventCounts performance.eventCounts.get SVGElement
    SVGGraphicsElement SVGGeometryElement SVGTextContentElement SVGTextPositioningElement SVGGradientElement
    SVGComponentTransferFunctionElement SVGAnimationElement SVGSVGElement SVGGElement SVGDefsElement SVGSymbolElement
    SVGUseElement SVGSwitchElement SVGAElement SVGImageElement SVGForeignObjectElement SVGPathElement SVGRectElement
    SVGCircleElement SVGEllipseElement SVGLineElement SVGPolylineElement SVGPolygonElement SVGTextElement
    SVGTSpanElement SVGTextPathElement SVGLinearGradientElement SVGRadialGradientElement SVGStopElement
    SVGPatternElement SVGMarkerElement SVGClipPathElement SVGMaskElement SVGFilterElement SVGTitleElement
    SVGDescElement SVGMetadataElement SVGStyleElement SVGScriptElement SVGViewElement SVGAnimateElement
    SVGAnimateMotionElement SVGAnimateTransformElement SVGSetElement SVGMPathElement SVGFEBlendElement
    SVGFEColorMatrixElement SVGFEComponentTransferElement SVGFECompositeElement SVGFEConvolveMatrixElement
    SVGFEDiffuseLightingElement SVGFEDisplacementMapElement SVGFEDistantLightElement SVGFEDropShadowElement
    SVGFEFloodElement SVGFEFuncAElement SVGFEFuncBElement SVGFEFuncGElement SVGFEFuncRElement SVGFEGaussianBlurElement
    SVGFEImageElement SVGFEMergeElement SVGFEMergeNodeElement SVGFEMorphologyElement SVGFEOffsetElement
    SVGFEPointLightElement SVGFESpecularLightingElement SVGFESpotLightElement SVGFETileElement SVGFETurbulenceElement
    SVGNumber SVGLength SVGAngle SVGTransform SVGNumberList SVGLengthList SVGPointList SVGTransformList
    SVGPreserveAspectRatio SVGUnitTypes SVGPoint SVGMatrix SVGRect SVGAnimatedLength SVGAnimatedAngle
    SVGAnimatedLengthList SVGAnimatedNumberList SVGAnimatedTransformList SVGAnimatedRect SVGAnimatedPreserveAspectRatio
    SVGAnimatedNumber SVGAnimatedString SVGAnimatedEnumeration
    SVGGraphicsElement.prototype.getBBox SVGGraphicsElement.prototype.getCTM SVGGraphicsElement.prototype.getScreenCTM
    SVGGeometryElement.prototype.getTotalLength SVGGeometryElement.prototype.getPointAtLength SVGGeometryElement.prototype.isPointInFill
    SVGSVGElement.prototype.createSVGPoint SVGSVGElement.prototype.createSVGRect SVGSVGElement.prototype.createSVGTransform
    SVGSVGElement.prototype.setCurrentTime SVGSVGElement.prototype.pauseAnimations SVGAnimationElement.prototype.beginElement
    SVGTextContentElement.prototype.getComputedTextLength
    MediaQueryList MediaQueryListEvent CSSStyleSheet MediaList CSSRuleList CSSRule CSSStyleRule CSSNestedDeclarations CSSMediaRule CSSSupportsRule CSSKeyframesRule CSSKeyframeRule CSSFontFaceRule CSSPageRule CSSMarginRule CSSNamespaceRule CSSImportRule CSSGroupingRule CSSScopeRule CSSConditionRule CSSContainerRule CSSLayerBlockRule CSSLayerStatementRule CSSStartingStyleRule CSSCounterStyleRule CSSPositionTryRule CSSFunctionRule CSSFontFeatureValuesRule CSSFunctionDeclarations CSSPropertyRule Navigator HTMLDialogElement HTMLDetailsElement ToggleEvent CommandEvent CloseWatcher HTMLTableElement HTMLTableRowElement HTMLTableCellElement HTMLTableSectionElement
    HTMLOutputElement HTMLMeterElement HTMLProgressElement HTMLLegendElement HTMLObjectElement HTMLEmbedElement HTMLDataListElement
    HTMLTableCaptionElement HTMLTableColElement HTMLDListElement HTMLQuoteElement HTMLModElement HTMLTimeElement HTMLDataElement HTMLMapElement
    HTMLPictureElement HTMLSourceElement HTMLTrackElement HTMLParamElement HTMLMenuElement HTMLDirectoryElement HTMLFontElement HTMLFrameSetElement
    HTMLUnknownElement document.createElement('output').checkValidity document.createElement('fieldset').checkValidity
    console.log console.error console.warn console.info console.debug console.table console.group console.groupEnd console.time console.timeEnd console.assert console.trace
    navigator.sendBeacon navigator.javaEnabled
    history.pushState history.replaceState history.back history.forward history.go
    location.assign location.replace location.reload
    document.getElementById document.querySelector document.querySelectorAll document.getElementsByTagName document.getElementsByClassName
    document.getElementsByName document.createElement document.createElementNS document.createTextNode document.createComment
    document.createDocumentFragment document.createEvent document.createTreeWalker document.createNodeIterator
    document.addEventListener document.write document.writeln document.open document.close document.hasFocus
    document.importNode document.adoptNode document.elementFromPoint document.elementsFromPoint document.execCommand
    document.createAttribute document.createAttributeNS document.body.setAttributeNode document.body.setAttributeNodeNS
    document.body.attributes.getNamedItem document.body.attributes.setNamedItem document.body.attributes.setNamedItemNS
    document.body.attributes.getNamedItemNS document.body.attributes.removeNamedItem document.body.attributes.removeNamedItemNS
    document.body.getAttributeNodeNS document.body.removeAttributeNode document.lookupNamespaceURI document.lookupPrefix document.isDefaultNamespace
    document.body.getBoundingClientRect document.body.getClientRects document.body.scrollIntoView document.body.focus document.body.click
    document.body.matches document.body.closest document.body.contains document.body.insertAdjacentHTML document.body.insertAdjacentElement
    document.body.append document.body.prepend document.body.remove document.body.replaceWith document.body.cloneNode
    document.body.getAttribute document.body.setAttribute document.body.hasAttribute document.body.removeAttribute document.body.toggleAttribute
    document.body.addEventListener document.body.compareDocumentPosition document.body.getRootNode
    ShadowRoot HTMLSlotElement document.body.attachShadow document.body.getHTML document.body.setHTMLUnsafe Document.parseHTMLUnsafe
    Sanitizer document.body.setHTML ShadowRoot.prototype.setHTML Document.parseHTML
    ShadowRoot.prototype.getHTML ShadowRoot.prototype.elementFromPoint ShadowRoot.prototype.elementsFromPoint HTMLSlotElement.prototype.assign
    document.body.requestFullscreen document.exitFullscreen
    document.body.showPopover document.body.hidePopover document.body.togglePopover HTMLDialogElement.prototype.showModal HTMLDialogElement.prototype.requestClose
    document.body.classList.add document.body.classList.toggle document.body.style.setProperty document.body.style.getPropertyValue
   
    localStorage.getItem sessionStorage.setItem
    webkitRequestAnimationFrame webkitCancelAnimationFrame moveTo moveBy resizeTo resizeBy captureEvents releaseEvents
    location.ancestorOrigins.contains Screen ScreenOrientation History Location
    Navigation NavigateEvent NavigationActivation NavigationCurrentEntryChangeEvent NavigationDestination NavigationHistoryEntry NavigationPrecommitController NavigationTransition
    TrustedHTML TrustedScript TrustedScriptURL TrustedTypePolicy TrustedTypePolicyFactory trustedTypes.createPolicy trustedTypes.isHTML trustedTypes.getAttributeType
    navigation.navigate navigation.entries navigation.updateCurrentEntry Crypto Performance PerformanceTiming PerformanceNavigation
    IdleDeadline BarProp External MimeTypeArray PluginArray UserActivation HTMLDocument MathMLElement RadioNodeList
    HTMLFormControlsCollection HTMLOptionsCollection ValidityState DOMRectList StyleSheetList
    document.getElementsByTagNameNS document.clear document.captureEvents document.releaseEvents getSelection().getComposedRanges
    HTMLInputElement.prototype.setRangeText HTMLSelectElement.prototype.namedItem
    SVGStringList SVGAnimatedInteger SVGAnimatedBoolean StyleSheet CaretPosition DOMQuad WebKitCSSMatrix WebKitMutationObserver
    QuotaExceededError TextEvent document.caretPositionFromPoint document.caretRangeFromPoint
";

/// Expressions that must have the type `object` and not be null.
const OBJECTS: &str = "
    window self globalThis top parent frames document navigator screen location history navigation navigation.currentEntry navigation.activation performance console
    localStorage sessionStorage crypto crypto.subtle CSS customElements
    document.documentElement document.head document.body document.defaultView
    document.styleSheets document.adoptedStyleSheets document.forms document.images document.links document.scripts document.documentElement.style document.body.dataset
    document.body.classList document.body.attributes document.body.childNodes document.body.children performance.timing
    navigator.languages visualViewport indexedDB scheduler trustedTypes navigator.permissions document.createElement('iframe').sandbox document.fonts document.fonts.ready
    screen.orientation location.ancestorOrigins navigator.plugins navigator.mimeTypes navigator.userActivation menubar toolbar locationbar
    clientInformation external document.anchors document.embeds document.plugins document.applets document.body.part
";

/// Expressions that must have the type `string`, `number`, or `boolean`.
const VALUES: &str = "
    string:document.fonts.status string:document.compatMode string:document.characterSet string:document.readyState string:document.title string:document.cookie
    string:document.referrer string:document.domain string:document.URL string:document.visibilityState string:document.contentType
    string:navigator.userAgent string:navigator.language string:navigator.platform string:navigator.vendor string:navigator.appName
    string:navigator.appVersion string:navigator.product string:location.href string:name string:status string:origin
    boolean:document.fullscreenEnabled boolean:document.fullscreen boolean:navigator.onLine boolean:navigator.cookieEnabled boolean:document.hidden boolean:isSecureContext boolean:closed
    number:innerWidth number:innerHeight number:outerWidth number:devicePixelRatio number:scrollX number:scrollY number:pageYOffset
    number:screen.width number:screen.height number:screen.availWidth number:screen.colorDepth number:length number:history.length
    number:navigator.maxTouchPoints number:navigator.hardwareConcurrency number:performance.timeOrigin
    number:document.timeline.currentTime number:document.documentElement.clientWidth number:document.body.offsetHeight number:Node.ELEMENT_NODE number:NodeFilter.SHOW_ELEMENT
    string:document.lastModified string:document.dir string:document.bgColor string:history.scrollRestoration string:navigator.productSub
    boolean:crossOriginIsolated boolean:originAgentCluster boolean:navigator.webdriver number:screenLeft number:screenTop
";

/// Names that are absent on purpose: the feature is not implemented, and a page can find that out.
/// `ScrollTimeline` and the others here have no partial object in their place.
/// `navigator.storage`, `navigator.locks`, `navigator.clipboard`, `cookieStore`, and their interfaces are different:
/// they are implemented, but only a secure context has them. The page of this test is `http://portal.test`, which
/// is not a secure context, so they are absent here. `platform.rs`, `clipboard_api.rs`, and `cookie_store.rs` test
/// them in a secure context. `CookieStoreManager` is not implemented.
const ABSENT: &str = "
    SharedWorker ServiceWorker Worklet CSS.paintWorklet WebSocketStream Notification caches
    ScrollTimeline ViewTimeline GroupEffect SequenceEffect
    navigator.storage navigator.locks StorageManager LockManager Lock cookieStore CookieStore CookieChangeEvent CookieStoreManager
    navigator.serviceWorker navigator.geolocation navigator.clipboard Clipboard ClipboardItem navigator.mediaDevices navigator.credentials navigator.share
    WebGLRenderingContext WebGL2RenderingContext
    CanvasRenderingContext2D.prototype.drawFocusIfNeeded
    document.createElement('canvas').captureStream
    MediaSource AudioContext speechSynthesis MediaKeys MediaStream document.createElement('video').requestPictureInPicture document.createElement('video').captureStream
    attachEvent document.attachEvent ActiveXObject XDomainRequest
    jQuery $ chrome opera safari
    showModalDialog openDatabase
    TouchEvent Touch TouchList ontouchstart document.ontouchstart document.body.ontouchstart
    SVGAnimationElement.prototype.getStartTime SVGAnimationElement.prototype.getSimpleDuration
    MimeType Plugin SVGSVGElement.prototype.getIntersectionList SVGSVGElement.prototype.checkIntersection
    HTMLMarqueeElement HTMLFrameElement
";

fn names(list: &str) -> Vec<&str> {
    list.split_ascii_whitespace().collect()
}

#[test]
fn each_usual_global_is_implemented_or_absent() {
    let mut h = harness("<!doctype html><title>t</title><body><p>text</p></body>");
    let mut wrong = Vec::new();
    let mut kind = |expr: &str| h.page.eval(&format!("(() => {{ try {{ const v = {expr}; return v === null ? 'null' : typeof v; }} catch (e) {{ return 'throws ' + e.name; }} }})()")).unwrap();
    for expr in names(FUNCTIONS) {
        let found = kind(expr);
        if found != "function" {
            wrong.push(format!("{expr}: {found}, not a function"));
        }
    }
    for expr in names(OBJECTS) {
        let found = kind(expr);
        if found != "object" && found != "function" {
            wrong.push(format!("{expr}: {found}, not an object"));
        }
    }
    for item in names(VALUES) {
        let (want, expr) = item.split_once(':').unwrap();
        let found = kind(expr);
        if found != want {
            wrong.push(format!("{expr}: {found}, not a {want}"));
        }
    }
    for expr in names(ABSENT) {
        let found = kind(expr);
        if found != "undefined" && found != "throws ReferenceError" {
            wrong.push(format!("{expr}: {found}, not absent"));
        }
    }
    assert!(wrong.is_empty(), "{} names are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_feature_tests_of_pages_get_true_answers() {
    let mut h = harness("<!doctype html><title>t</title><body><p>text</p></body>");
    let out = eval(
        &mut h,
        "return ['ontouchstart' in window, 'onclick' in window, 'onpointerdown' in window, 'attachEvent' in document, 'addEventListener' in document,
                 'transform' in document.documentElement.style, 'noSuchProperty' in document.documentElement.style, 'querySelector' in document,
                 'content' in document.createElement('template'), 'IntersectionObserver' in window, 'fetch' in window, 'Promise' in window,
                 typeof document.all, document.all === undefined, document.createElement('canvas').getContext('webgl'),
                 window === window.self, window === window.top, window === window.parent, window === frames, document.defaultView === window,
                 document.compatMode, document.characterSet, CSS.supports('display', 'flex'), CSS.supports('display: nope'), CSS.supports('(display: flex) and (not (display: nope))'),
                 CSS.supports('no-such-property', '1'), CSS.escape('1a.b c'), document.execCommand('copy'), navigator.javaEnabled()];",
    );
    assert_eq!(
        out,
        r#"[false,true,true,false,true,true,false,true,true,true,true,true,"undefined",false,null,true,true,true,true,true,"CSS1Compat","UTF-8",true,false,true,false,"\\31 a\\.b\\ c",false,false]"#
    );
}

/// The names that a document has only in a secure context.
#[test]
fn a_secure_context_gives_its_names() {
    let mut h = common::empty();
    h.page.load_html("<!doctype html><body>", "https://secure.test/");
    let out = eval(&mut h, "return [typeof navigator.clipboard, typeof Clipboard, typeof ClipboardItem, isSecureContext];");
    assert_eq!(out, r#"["object","function","function",true]"#);
    let out = eval(&mut h, "return [typeof navigator.storage.estimate, typeof navigator.locks.request, typeof StorageManager, typeof LockManager, typeof Lock];");
    assert_eq!(out, r#"["function","function","function","function","function"]"#);
    let out = eval(&mut h, "return [typeof cookieStore.get, typeof CookieStore, typeof CookieChangeEvent];");
    assert_eq!(out, r#"["function","function","function"]"#);
}

/// The names that a document has only on a device with a touch screen (`Page::set_touch_points`).
#[test]
fn a_touch_screen_gives_the_names_of_the_touch_events() {
    let mut h = common::empty();
    h.page.set_touch_points(2);
    h.page.load_html("<!doctype html><body>", &format!("{ORIGIN}/"));
    let out = eval(&mut h, "return [typeof TouchEvent, typeof Touch, typeof TouchList, ontouchstart, document.ontouchmove, document.body.ontouchend, document.body.ontouchcancel, navigator.maxTouchPoints, document.createEvent('TouchEvent') instanceof TouchEvent];");
    assert_eq!(out, r#"["function","function","function",null,null,null,null,2,true]"#);
}

#[test]
fn a_tree_walker_and_a_node_iterator_visit_the_nodes() {
    let mut h = harness("<!doctype html><body><div id=r><p id=a>one<b id=b>two</b></p><!--c--><ul id=u><li id=x>x</li><li id=y>y</li></ul></div></body>");
    let out = eval(
        &mut h,
        "const root = document.getElementById('r');
         const name = (n) => n === null ? null : n.id || n.nodeValue || n.nodeName;
         const all = document.createTreeWalker(root);
         const every = []; while (all.nextNode()) every.push(name(all.currentNode));
         const back = []; while (all.previousNode()) back.push(name(all.currentNode));
         const elements = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT, { acceptNode: (n) => n.id === 'u' ? NodeFilter.FILTER_REJECT : n.id === 'a' ? NodeFilter.FILTER_SKIP : NodeFilter.FILTER_ACCEPT });
         const some = []; while (elements.nextNode()) some.push(name(elements.currentNode));
         const w = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
         const steps = [w.firstChild(), w.nextSibling(), w.lastChild(), w.previousSibling(), w.parentNode(), w.parentNode(), w.parentNode(), w.currentNode].map(name);
         const text = document.createNodeIterator(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_COMMENT, (n) => n.nodeValue === 'x' ? 2 : 1);
         const texts = []; for (let n; (n = text.nextNode());) texts.push(n.nodeValue);
         const last = [name(text.previousNode()), name(text.previousNode()), text.pointerBeforeReferenceNode];
         return [every, back, some, steps, texts, last, w.root === root, w.whatToShow];",
    );
    assert_eq!(
        out,
        r#"[["a","one","b","two","c","u","x","x","y","y"],["y","x","x","u","c","two","b","one","a","r"],["b"],["a","u","y","x","u","r",null,"r"],["one","two","c","y"],["y","c",true],true,1]"#
    );
}

#[test]
fn the_observers_of_the_layout_report_real_changes() {
    let mut h = harness(&format!(
        "{}<div id=box style='width:100px;height:40px;padding:5px'>box</div><div style='height:900px'></div><div id=low style='height:50px'>low</div>
         <script>
           var log = [];
           const box = document.getElementById('box'), low = document.getElementById('low');
           const ro = new ResizeObserver((entries, o) => {{ for (const e of entries) log.push('resize ' + e.contentRect.width + 'x' + e.contentRect.height + ' ' + e.borderBoxSize[0].inlineSize + ' ' + (o === ro)); }});
           ro.observe(box);
           const io = new IntersectionObserver((entries) => {{ for (const e of entries) log.push('see ' + e.target.id + ' ' + e.isIntersecting + ' ' + e.intersectionRatio); }}, {{ threshold: [0, 1] }});
           io.observe(box); io.observe(low);
         </script>",
        common::PLAIN
    ));
    h.settle();
    assert_eq!(eval(&mut h, "return log.splice(0);"), r#"["resize 100x40 110 true","see box true 1","see low false 0"]"#);
    // Nothing changed: no callback.
    h.settle();
    assert_eq!(eval(&mut h, "return log.splice(0);"), "[]");
    // A new size, and a scroll that shows the other element.
    h.page.eval("box.style.width = '150px'; 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return log.splice(0);"), r#"["resize 150x40 160 true"]"#);
    h.page.eval("scrollTo(0, 2000); 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return log.splice(0);"), r#"["see box false 0","see low true 1"]"#);
    // After `disconnect` and `unobserve` there are no callbacks.
    h.page.eval("ro.disconnect(); io.unobserve(low); io.unobserve(box); box.style.width = '10px'; scrollTo(0, 0); 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log, io.rootMargin, io.thresholds];"), r#"[[],"0px 0px 0px 0px",[0,1]]"#);
    assert_eq!(eval(&mut h, "try { new IntersectionObserver(() => {}, { threshold: 2 }); } catch (e) { return e.name; }"), r#""RangeError""#);
}

#[test]
fn the_observers_give_instances_of_the_entry_interfaces() {
    let mut h = harness(&format!(
        "{}<div id=box style='width:100px;height:40px'>box</div>
         <script>
           var got = [];
           const box = document.getElementById('box');
           const own = (o, name) => Object.hasOwn(o, name);
           new ResizeObserver((entries) => {{
             const e = entries[0], s = e.borderBoxSize[0];
             got.push(['resize', e instanceof ResizeObserverEntry, s instanceof ResizeObserverSize, own(e, 'target'), own(s, 'inlineSize'), e.target === box,
                       e.borderBoxSize === e.borderBoxSize, Object.isFrozen(e.contentBoxSize), s.inlineSize, s.blockSize, Object.prototype.toString.call(e),
                       Object.prototype.toString.call(s), e.contentRect.width]);
           }}).observe(box);
           new IntersectionObserver((entries) => {{
             const e = entries[0];
             got.push(['intersection', e instanceof IntersectionObserverEntry, own(e, 'target'), e.target === box, e.isIntersecting, e.intersectionRatio,
                       e.boundingClientRect.width, e.rootBounds !== null, typeof e.time, Object.prototype.toString.call(e)]);
           }}).observe(box);
           new MutationObserver((records) => {{
             const r = records[0];
             got.push(['mutation', r instanceof MutationRecord, own(r, 'type'), r.type, r.addedNodes instanceof NodeList, r.addedNodes.length, r.addedNodes[0].nodeName,
                       r.removedNodes.length, r.removedNodes.item(0), r.previousSibling.nodeName, r.nextSibling, Object.prototype.toString.call(r),
                       Object.getOwnPropertyNames(MutationRecord.prototype).sort().join()]);
           }}).observe(box, {{ childList: true }});
           box.append(document.createElement('i'));
         </script>",
        common::PLAIN
    ));
    h.settle();
    assert_eq!(
        eval(&mut h, "return got;"),
        r##"[["mutation",true,false,"childList",true,1,"I",0,null,"#text",null,"[object MutationRecord]","addedNodes,attributeName,attributeNamespace,constructor,nextSibling,oldValue,previousSibling,removedNodes,target,type"],["resize",true,true,false,false,true,true,true,100,40,"[object ResizeObserverEntry]","[object ResizeObserverSize]",100],["intersection",true,false,true,true,1,100,true,"number","[object IntersectionObserverEntry]"]]"##
    );
    // The constructors: only `IntersectionObserverEntry` has one.
    let out = eval(
        &mut h,
        "const box = document.getElementById('box');
         const init = { time: 5, rootBounds: null, boundingClientRect: { x: 1, width: 10, height: 20 }, intersectionRect: { width: 3 }, isIntersecting: 1,
                        intersectionRatio: 0.5, target: box };
         const e = new IntersectionObserverEntry(init);
         const made = [e.time, e.rootBounds, e.boundingClientRect.x, e.boundingClientRect.height, e.boundingClientRect instanceof DOMRectReadOnly,
                       e.intersectionRect.width, e.isIntersecting, e.intersectionRatio, e.target === box, e.boundingClientRect === e.boundingClientRect,
                       new IntersectionObserverEntry({ ...init, rootBounds: { width: 7 } }).rootBounds.width];
         const errors = [];
         for (const f of [() => new IntersectionObserverEntry(), () => new IntersectionObserverEntry({ ...init, time: undefined }),
                          () => new IntersectionObserverEntry({ ...init, target: document }), () => new IntersectionObserverEntry({ ...init, time: NaN }),
                          () => new IntersectionObserverEntry({ ...init, boundingClientRect: 5 }), () => new ResizeObserverEntry(box), () => new ResizeObserverSize(),
                          () => new MutationRecord(), () => Object.getOwnPropertyDescriptor(MutationRecord.prototype, 'type').get.call({}),
                          () => Object.getOwnPropertyDescriptor(IntersectionObserverEntry.prototype, 'target').get.call({})]) {
           try { f(); errors.push('no error'); } catch (x) { errors.push(x.name); }
         }
         // The members are read in the order of Web IDL.
         const order = [];
         const spy = {};
         for (const name of Object.keys(init)) Object.defineProperty(spy, name, { get() { order.push(name); return init[name]; } });
         new IntersectionObserverEntry(spy);
         return [made, errors, order];",
    );
    assert_eq!(
        out,
        r#"[[5,null,1,20,true,3,true,0.5,true,true,7],["TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError"],["boundingClientRect","intersectionRatio","intersectionRect","isIntersecting","rootBounds","target","time"]]"#
    );
}

#[test]
fn an_error_of_a_script_reaches_the_host() {
    let mut h = common::empty();
    h.net.respond(
        "GET",
        &format!("{ORIGIN}/page"),
        ScriptedResponse::html(
            "<!doctype html><body><button id=b>b</button>
             <script src='app.js'></script>
             <script>document.getElementById('b').addEventListener('click', () => { undefinedFunction(); });</script>
             <script>(async () => { await null; throw new RangeError('later'); })(); Promise.reject(new Error('handled')).catch(() => {});</script>",
        ),
    );
    h.net.respond("GET", &format!("{ORIGIN}/app.js"), ScriptedResponse::new(200, "text/javascript", b"var ok = 1;
new URLSearchParamz(location.search);
var notReached = 1;"));
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    // The line of an inline script is a line of the document.
    let errors = |h: &mut Harness| -> Vec<(String, String, Option<u32>)> {
        h.page.take_events().into_iter().filter_map(|e| if let PageEvent::ScriptError { message, url, line, .. } = e { Some((message, url, line)) } else { None }).collect()
    };
    assert_eq!(
        errors(&mut h),
        [
            ("Uncaught ReferenceError: URLSearchParamz is not defined".to_string(), format!("{ORIGIN}/app.js"), Some(2)),
            ("Uncaught (in promise) RangeError: later".to_string(), format!("{ORIGIN}/page"), Some(4)),
        ]
    );
    let log: Vec<LogEntry> = h.page.take_log().into_iter().filter(|e| e.level == LogLevel::Error).collect();
    assert_eq!(log[0].text, format!("Uncaught ReferenceError: URLSearchParamz is not defined ({ORIGIN}/app.js:2:1)"));
    assert_eq!(log[0].pos, Some(gloria_js::SourcePos { file: format!("{ORIGIN}/app.js"), line: 2, column: 1 }));
    assert_eq!(log[1].text, format!("Uncaught (in promise) RangeError: later ({ORIGIN}/page:4:38)"));
    // An error in a listener.
    h.click_id("b");
    h.settle();
    assert_eq!(errors(&mut h), [("Uncaught ReferenceError: undefinedFunction is not defined".to_string(), format!("{ORIGIN}/page"), Some(3))]);
    // A page that handles its errors: the host gets no event.
    h.page
        .eval("globalThis.seen = []; onerror = (message, source) => { seen.push(message + ' @ ' + source.split('/').pop()); return true; }; onunhandledrejection = (e) => { seen.push('rejection ' + e.reason); e.preventDefault(); }; 0")
        .unwrap();
    h.page.eval("setTimeout(() => { throw new Error('caught by the page'); }, 0); Promise.reject('r'); 0").unwrap();
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(eval(&mut h, "return seen;"), r#"["rejection r","Uncaught Error: caught by the page @ page"]"#);
    assert_eq!(errors(&mut h), []);
}

#[test]
fn the_small_globals_do_their_work() {
    let mut h = harness("<!doctype html><title>t</title><body></body>");
    let out = eval(
        &mut h,
        "const a = crypto.getRandomValues(new Uint8Array(32)), b = crypto.getRandomValues(new Uint32Array(8));
         const id = crypto.randomUUID();
         let bad = '';
         try { crypto.getRandomValues(new Float32Array(2)); } catch (e) { bad = e.name; }
         globalThis.got = [];
         addEventListener('message', (e) => got.push([e.data.n, e.origin, e.source === window]));
         postMessage({ n: 1 }, '*'); postMessage({ n: 2 }, 'http://else.test'); postMessage({ n: 3 }, location.origin);
         requestIdleCallback((deadline) => got.push(['idle', deadline.didTimeout, deadline.timeRemaining() > 0]));
         cancelIdleCallback(requestIdleCallback(() => got.push('canceled')));
         status = 5;
         const t = performance.timing;
         return [new Set(a).size > 8, a !== b, b.some((n) => n > 65535), /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id), id !== crypto.randomUUID(), bad,
                 status, t.navigationStart > 0, t.domLoading >= t.navigationStart, t.loadEventStart >= t.domInteractive, t.domInteractive > 0, got.length];",
    );
    assert_eq!(out, r#"[true,true,true,true,true,"TypeMismatchError","5",true,true,true,true,0]"#);
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(eval(&mut h, "return got;"), format!(r#"[[1,"{ORIGIN}",true],[3,"{ORIGIN}",true],["idle",false,true]]"#));
}

#[test]
fn an_assignment_to_a_property_of_style_changes_the_element() {
    // The inline cache of the engine must not take the write: the object calculates its properties.
    let mut h = harness("<!doctype html><body><div id=a style='height:50px'>a</div><div id=b data-x=1>b</div></body>");
    let out = eval(
        &mut h,
        "const a = document.getElementById('a'), b = document.getElementById('b');
         for (const el of [a, b, a, b]) { el.style.width = '77px'; el.style.color = 'red'; el.dataset.y = '2'; }
         a.style.marginTop = '3px';
         const read = (el) => [el.style.width, el.style.color, el.dataset.y];
         return [a.getAttribute('style'), b.getAttribute('style'), b.getAttribute('data-y'), read(a), read(b), a.getBoundingClientRect().width, Object.keys(b.dataset)];",
    );
    assert_eq!(out, r#"["height: 50px; width: 77px; color: red; margin-top: 3px;","width: 77px; color: red;","2",["77px","red","2"],["77px","red","2"],77,["x","y"]]"#);
}

#[test]
fn crypto_subtle_digest_gives_the_standard_digests() {
    let mut h = harness("<!doctype html><body></body>");
    h.page
        .eval(
            "globalThis.out = [];
             const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');
             const abc = new TextEncoder().encode('abc');
             (async () => {
               out.push(hex(await crypto.subtle.digest('SHA-1', abc)));
               out.push(hex(await crypto.subtle.digest({ name: 'sha-256' }, abc.buffer)));
               out.push(hex(await crypto.subtle.digest('SHA-384', new DataView(abc.buffer))).slice(0, 16));
               out.push(hex(await crypto.subtle.digest('SHA-512', new Uint8Array([0, 97, 98, 99]).subarray(1))).slice(0, 16));
               try { await crypto.subtle.digest('MD5', abc); } catch (e) { out.push(e.name); }
               try { await crypto.subtle.digest('SHA-256', 'abc'); } catch (e) { out.push(e.name); }
               out.push(crypto.subtle.digest('SHA-256', abc) instanceof Promise);
             })();",
        )
        .unwrap();
    h.settle();
    assert_eq!(
        h.page.eval("out.join(' ')").unwrap(),
        "a9993e364706816aba3e25717850c26c9cd0d89d ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad \
         cb00753f45a35e8b ddaf35a193617aba NotSupportedError TypeError true"
    );
}
