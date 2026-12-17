// The HTML Sanitizer API (https://wicg.github.io/sanitizer-api/): the class `Sanitizer` and the conversions. A `Sanitizer`
// object is a host object of `sanitizer.rs`, which has its configuration. `shadow.js` and `documents.js` use
// `S.sanitizerOf`.
(function ($, hooks, S) {
  'use strict';
  const { expose, needs, str, member, seq } = S;
  const HTML = 'http://www.w3.org/1999/xhtml';
  const isDictionary = (v) => v === null || v === undefined || typeof v === 'object' || typeof v === 'function';
  const list = (v, convert) => (v === undefined ? undefined : seq(v, convert));
  // A name of a configuration: `[name, namespace]`. The empty string is the null namespace.
  const nameOf = (v, missing) => {
    if (!isDictionary(v)) return [str(v), missing];
    const name = member(v, 'name');
    if (name === undefined) throw new TypeError("The dictionary needs the member 'name'");
    const text = str(name), ns = member(v, 'namespace');
    return [text, ns === undefined ? missing : ns === null ? '' : str(ns)];
  };
  const attribute = (v) => nameOf(v, '');
  const element = (v) => nameOf(v, HTML);
  const elementWithAttributes = (v) => {
    const item = element(v);
    if (!isDictionary(v)) return item;
    item[2] = list(member(v, 'attributes'), attribute);
    item[3] = list(member(v, 'removeAttributes'), attribute);
    return item;
  };
  const instruction = (v) => {
    if (!isDictionary(v)) return [str(v), ''];
    const target = member(v, 'target');
    if (target === undefined) throw new TypeError("The dictionary needs the member 'target'");
    return [str(target), ''];
  };
  // The members of `SanitizerConfig` in the order of Web IDL, with the conversion of an item. `null`: the member is a boolean.
  const MEMBERS = [['attributes', attribute], ['comments', null], ['dataAttributes', null], ['elements', elementWithAttributes], ['javascriptURLs', null],
    ['processingInstructions', instruction], ['removeAttributes', attribute], ['removeElements', element], ['removeProcessingInstructions', instruction],
    ['replaceWithChildrenElements', element]];
  // `allow`: the configuration permits what it does not name (comments, `data-*` attributes, and others).
  const make = (config, allow, prototype) => {
    if (config === undefined) return $.sanitizerMake(null, allow, prototype);
    if (!isDictionary(config)) {
      if (str(config) !== 'default') throw new TypeError("The sanitizer must be 'default', a configuration, or a Sanitizer object");
      return $.sanitizerMake(null, allow, prototype);
    }
    const parts = MEMBERS.map(([name, convert]) => {
      const v = member(config, name);
      return convert !== null ? list(v, convert) : v === undefined ? undefined : Boolean(v);
    });
    return $.sanitizerMake(parts, allow, prototype);
  };
  const nameObject = ([name, ns]) => ({ name, namespace: ns === '' ? null : ns });
  const shown = (kind, v) => {
    if (kind === null) return v;
    if (kind === instruction) return v.map(([target]) => ({ target }));
    return v.map((item) => {
      const out = nameObject(item);
      if (item[2] !== undefined) out.attributes = item[2].map(nameObject);
      if (item[3] !== undefined) out.removeAttributes = item[3].map(nameObject);
      return out;
    });
  };
  const change = (sanitizer, args, method, convert) => {
    if (!$.isSanitizer(sanitizer)) throw new TypeError('Illegal invocation');
    needs(args, 1);
    return $.sanitizerChange(sanitizer, method, convert(args[0]));
  };

  class Sanitizer {
    constructor(configuration = undefined) {
      const { prototype } = new.target;
      return make(configuration, true, isDictionary(prototype) && prototype ? prototype : Sanitizer.prototype);
    }
    get() {
      const parts = $.sanitizerGet(this), out = {};
      MEMBERS.forEach(([name, kind], i) => { if (parts[i] !== undefined) out[name] = shown(kind, parts[i]); });
      return out;
    }
    allowElement(element) { return change(this, arguments, 'allowElement', elementWithAttributes); }
    removeElement(name) { return change(this, arguments, 'removeElement', element); }
    replaceElementWithChildren(name) { return change(this, arguments, 'replaceElementWithChildren', element); }
    allowAttribute(name) { return change(this, arguments, 'allowAttribute', attribute); }
    removeAttribute(name) { return change(this, arguments, 'removeAttribute', attribute); }
    allowProcessingInstruction(target) { return change(this, arguments, 'allowProcessingInstruction', instruction); }
    removeProcessingInstruction(target) { return change(this, arguments, 'removeProcessingInstruction', instruction); }
    setComments(allow) { return change(this, arguments, 'setComments', Boolean); }
    setDataAttributes(allow) { return change(this, arguments, 'setDataAttributes', Boolean); }
    setJavascriptURLs(allow) { return change(this, arguments, 'setJavascriptURLs', Boolean); }
    removeUnsafe() {
      if (!$.isSanitizer(this)) throw new TypeError('Illegal invocation');
      return $.sanitizerChange(this, 'removeUnsafe', undefined);
    }
  }
  for (const key of Object.getOwnPropertyNames(Sanitizer.prototype)) {
    if (key !== 'constructor') Object.defineProperty(Sanitizer.prototype, key, { enumerable: true });
  }
  Object.defineProperty(Sanitizer.prototype, Symbol.toStringTag, { value: 'Sanitizer', configurable: true });
  expose('Sanitizer', Sanitizer);

  // The `Sanitizer` object of the dictionary `SetHTMLOptions` or `SetHTMLUnsafeOptions`. `null`: the dictionary does not name
  // one, and Rust uses the default configuration for a safe method and no configuration for an unsafe one.
  S.sanitizerOf = (options, safe) => {
    const v = member(options, 'sanitizer');
    return v === undefined ? null : $.isSanitizer(v) ? v : make(v, !safe, Sanitizer.prototype);
  };
})
