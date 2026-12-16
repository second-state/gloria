// The survey of the interfaces: lines of text about the global names, the interface objects, and the elements.
// Chrome (`chrome.py`) and Gloria (`tests/interfaces.rs`) run it in a document and in a worker.
//
// A line is `NAME HEAD | ITEM ...`. An item is:
//   name(2)      a method with the length 2
//   name:r       an accessor with a getter only; `rw` has both functions
//   NAME=1       a constant
//   name:type    another data property with the type of its value
// `!ewc` after an item has its attributes (enumerable, writable, configurable) if they are not those of Web IDL.
function surveyInterfaces() {
    'use strict';
    const lines = [];
    const language = new Set((`Object Function Array Number parseFloat parseInt Infinity NaN undefined Boolean String Symbol Date Promise RegExp Error
        AggregateError EvalError RangeError ReferenceError SyntaxError TypeError URIError SuppressedError DisposableStack AsyncDisposableStack
        globalThis JSON Math Intl ArrayBuffer Atomics Uint8Array Int8Array Uint16Array Int16Array Uint32Array Int32Array BigUint64Array
        BigInt64Array Uint8ClampedArray Float16Array Float32Array Float64Array DataView Map BigInt Set Iterator WeakMap WeakSet WeakRef Proxy Reflect
        FinalizationRegistry decodeURI decodeURIComponent encodeURI encodeURIComponent escape unescape eval isFinite isNaN SharedArrayBuffer
        Temporal ShadowRealm WebAssembly`).split(/\s+/));
    const own = (o) => new Set(Reflect.ownKeys(o));
    const flags = (d, names) => ('enumerable' in d && d.enumerable ? 'e' : '') + (names && d.writable ? 'w' : '') + (d.configurable ? 'c' : '');
    const text = (key) => typeof key === 'symbol' ? '@@' + key.description.replace('Symbol.', '') : key;
    const item = (object, key) => {
        const d = Reflect.getOwnPropertyDescriptor(object, key), name = text(key);
        const not = (usual, names) => flags(d, names) === usual ? '' : '!' + flags(d, names);
        if (d.get || d.set) {
            return name + ':' + (d.get ? 'r' : '') + (d.set ? 'w' : '') + not('ec', false);
        }
        if (typeof d.value === 'function') {
            return name + '(' + d.value.length + ')' + not(typeof key === 'symbol' ? 'wc' : 'ewc', true);
        }
        if (typeof d.value === 'number') {
            return name + '=' + d.value + not('e', true);
        }
        return name + ':' + (d.value === null ? 'null' : typeof d.value) + not('ewc', true);
    };
    const items = (object, skip) => Reflect.ownKeys(object).filter((k) => !skip.has(text(k))).map((k) => item(object, k)).sort().join(' ');
    const isInterface = (name, v) => typeof v === 'function' && /^[A-Z]/.test(name) && 'prototype' in v;
    const skipStatic = new Set(['length', 'name', 'prototype', 'arguments', 'caller']);
    const skipMember = new Set(['constructor', '@@toStringTag']);

    // The names of the global object: the interfaces have lines of their own.
    const interfaces = new Map();
    const globals = [];
    for (const key of own(globalThis)) {
        if (typeof key !== 'string' || language.has(key) || /^survey/.test(key)) {
            continue;
        }
        const d = Reflect.getOwnPropertyDescriptor(globalThis, key);
        if (isInterface(key, d.value)) {
            interfaces.set(key, d.value);
            if (flags(d, true) !== 'wc') {
                globals.push(key + '!' + flags(d, true));
            }
        } else {
            globals.push(item(globalThis, key));
        }
    }
    lines.push('(global) | ' + globals.sort().join(' '));
    for (const name of ['CSS', 'console']) {
        if (globalThis[name]) {
            lines.push('(' + name + ') | ' + items(globalThis[name], skipMember));
        }
    }
    for (const [name, v] of [...interfaces].sort((a, b) => a[0] < b[0] ? -1 : 1)) {
        const up = Object.getPrototypeOf(v);
        const p = v.prototype, parent = up === Function.prototype ? '' : ' < ' + up.name;
        const above = Object.getPrototypeOf(p);
        // The name of the constructor, the tag, and the chain of the prototypes follow from the name.
        let odd = '';
        const tag = Object.getOwnPropertyDescriptor(p, Symbol.toStringTag);
        if (v.name !== name) odd += ' name:' + v.name;
        if (!tag || tag.value !== name) odd += ' tag:' + (tag ? String(tag.value) : 'none');
        const usual = parent ? up.prototype : Object.prototype;
        if (above !== usual) odd += ' above:' + (above && above.constructor ? above.constructor.name : above);
        let call = 'new';
        try {
            Reflect.construct(v, [], function () {}.prototype ? v : v);
        } catch (e) {
            call = /llegal constructor/.test(e.message) ? '' : 'new';
        }
        lines.push(name + parent + (call ? ' new(' + v.length + ')' : '') + odd + ' | ' + [items(v, skipStatic), items(p, skipMember)].join(' | '));
    }
    const instances = { location: globalThis.location, navigator: globalThis.navigator };
    if (typeof document === 'object') {
        Object.assign(instances, { document, event: new Event('x'), history, screen });
        if (window.performance) instances.performance = performance;
    }
    for (const name in instances) {
        const list = items(instances[name], skipMember);
        if (list) lines.push('(own ' + name + ') | ' + list);
    }
    return lines.join('\n');
}

// A line for each element name: the interface, the default of each property of the interface, and how the property reflects
// an attribute. The properties of `HTMLElement`, `SVGElement`, and `Element` are in the lines of `b` and `desc`.
function surveyElements() {
    'use strict';
    const lines = [];
    const html = (`a abbr acronym address applet area article aside audio b base basefont bdi bdo bgsound big blink blockquote body br button
        canvas caption center cite code col colgroup command content data datalist dd del details dfn dialog dir div dl dt element em embed
        fencedframe fieldset figcaption figure font footer form frame frameset geolocation h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe image img input ins
        isindex kbd keygen label layer legend li link listing main map mark marquee math menu menuitem meta meter multicol nav nextid nobr
        noembed noframes nolayer noscript object ol optgroup option output p param permission picture plaintext portal pre progress q rb rbc rp rt rtc
        ruby s samp script search section select selectedcontent shadow slot small source spacer span strike strong style sub summary sup svg
        table tbody td template textarea tfoot th thead time title tr track tt u ul var video wbr xmp x-y unknown`).split(/\s+/);
    const svg = (`a animate animateMotion animateTransform circle clipPath defs desc ellipse feBlend feColorMatrix feComponentTransfer feComposite
        feConvolveMatrix feDiffuseLighting feDisplacementMap feDistantLight feDropShadow feFlood feFuncA feFuncB feFuncG feFuncR
        feGaussianBlur feImage feMerge feMergeNode feMorphology feOffset fePointLight feSpecularLighting feSpotLight feTile
        feTurbulence filter foreignObject g image line linearGradient marker mask metadata mpath path pattern polygon polyline
        radialGradient rect script set stop style svg switch symbol text textPath title tspan use view unknown`).split(/\s+/);
    const words = (`auto ltr rtl true false yes no on off get post dialog text search tel url email password date month week time datetime-local number
        range color checkbox radio file submit image reset button hidden eager lazy sync async high low anonymous use-credentials no-referrer
        no-referrer-when-downgrade same-origin origin strict-origin origin-when-cross-origin strict-origin-when-cross-origin unsafe-url
        subtitles captions descriptions chapters metadata none hard soft row col rowgroup colgroup manual hint show hide toggle sentences words characters
        user environment decimal numeric plaintext-only until-found open closed enter done go next previous send application/x-www-form-urlencoded
        multipart/form-data text/plain disc circle square show-modal close request-close toggle-popover show-popover hide-popover hover interest left right center
        top middle bottom scroll slide alternate up down`).split(/\s+/);
    const base = document.baseURI.replace(/[^/]*$/, '');
    const show = (v) => {
        if (v === null || typeof v === 'number' || typeof v === 'boolean' || v === undefined) return String(v);
        if (typeof v === 'string') return JSON.stringify(v.split(base).join('BASE/'));
        if (typeof v === 'function') return 'function';
        return Object.prototype.toString.call(v).slice(8, -1);
    };
    const attributes = (e) => e.getAttributeNames().map((n) => n + '=' + show(e.getAttribute(n))).join(',');
    const read = (e, name) => {
        try {
            return show(e[name]);
        } catch (x) {
            return 'throws ' + x.name;
        }
    };
    // The attribute and the value that a write of `v` gives.
    const write = (make, name, v) => {
        const e = make();
        try {
            e[name] = v;
        } catch (x) {
            return 'throws ' + (x.name || 'nothing');
        }
        return attributes(e) + ' ' + read(e, name);
    };
    const describe = (make, name) => {
        const start = read(make(), name);
        const word = write(make, name, 'Zq7'), number = write(make, name, 7);
        const attribute = /^([a-z:_-]+)=/i.exec(word) || /^([a-z:_-]+)=/i.exec(number);
        if (!attribute) {
            return name + '=' + start;
        }
        const a = attribute[1], of = (v) => {
            const e = make();
            e.setAttribute(a, v);
            return read(e, name);
        };
        const label = a === name ? '' : '>' + a;
        const head = name + '=' + start + label + ':';
        if (word === `${a}="" true`) {
            return head + 'boolean' + (write(make, name, false) === ' false' ? '' : write(make, name, false));
        }
        if (word === `${a}="0" 0` || word.startsWith('throws') || number === `${a}="7" 7`) {
            return head + 'number[' + [-1, 0, 2147483648, 100000].map((v) => write(make, name, v)).join(';') + '][' +
                ['-1', '0', ' +5px', '1.5', '99999', '2147483648', 'x', ''].map(of).join(';') + ']';
        }
        if (word === `${a}="Zq7" "BASE/Zq7"`) {
            return head + 'url[' + of('') + ';' + of(' x ') + ']';
        }
        if (word === `${a}="Zq7" "Zq7"`) {
            return head + 'string' + (write(make, name, null) === `${a}="null" "null"` ? '' : '[null ' + write(make, name, null) + ']');
        }
        const found = words.filter((w) => of(w.toUpperCase()) === JSON.stringify(w));
        return head + 'enum[' + word.split(' ').pop() + ';empty ' + of('') + ';null ' + write(make, name, null) + ';' + found.join(',') + ']';
    };
    const seen = new Set();
    const line = (kind, name, make) => {
        const e = make();
        let p = Object.getPrototypeOf(e);
        const c = p.constructor.name;
        const all = [];
        if (!seen.has(c) || name === 'b' || name === 'desc') {
            seen.add(c);
            const stop = new Set(name === 'b' || name === 'desc' ? ['Node'] : ['HTMLElement', 'SVGElement', 'Element']);
            for (; p && !stop.has(p.constructor.name); p = Object.getPrototypeOf(p)) {
                for (const key of Object.getOwnPropertyNames(p)) {
                    const d = Object.getOwnPropertyDescriptor(p, key);
                    if (!d.get || key.startsWith('on')) continue;
                    all.push(d.set && !/^(inner|outer|text)/.test(key) ? describe(make, key) : key + '=' + read(make(), key));
                }
            }
        }
        lines.push(kind + ' ' + name + ' ' + c + ' | ' + all.sort().join(' | '));
    };
    for (const name of html) line('html', name, () => document.createElement(name));
    for (const name of svg) line('svg', name, () => document.createElementNS('http://www.w3.org/2000/svg', name));
    return lines.join('\n');
}
