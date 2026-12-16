// XPath: `document.evaluate`, `XPathEvaluator`, `XPathExpression`, and `XPathResult` (DOM Standard, section 8).
//
// The parser and the evaluation are in Rust (`crate::xpath`). This file calls the namespace resolver of the script, and
// it keeps the nodes of a result.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, str, num, callOperation, isNode } = S;
  const need = (args, count) => { if (args.length < count) throw new TypeError(`The method needs ${count} argument${count === 1 ? '' : 's'}`); };

  let isResult, isEvaluator, evaluate;
  const checkArgs = (node, result) => {
    if (!isNode(node)) throw new TypeError('The context is not a Node');
    if (result !== null && result !== undefined && !isResult(result)) throw new TypeError('The result is not an XPathResult');
  };
  const create = (text, resolver) => {
    text = str(text);
    if (resolver === undefined) resolver = null;
    if (resolver !== null && typeof resolver !== 'object' && typeof resolver !== 'function') throw new TypeError('The resolver is not an object');
    const [handle, ...prefixes] = $.xpathParse(text);
    const namespaces = [];
    for (const prefix of prefixes) {
      const uri = resolver === null ? null : callOperation(resolver, 'lookupNamespaceURI', prefix);
      if (uri === null || uri === undefined) fail('NamespaceError', `The prefix '${prefix}' has no namespace`);
      namespaces[namespaces.length] = str(uri);
    }
    return new XPathExpression(secret, handle, namespaces);
  };
  const run = (handle, namespaces, node, type, result) => {
    checkArgs(node, result);
    type = num(type) & 0xffff;
    const [kind, value, document] = $.xpathEval(handle, namespaces, node, type);
    return new XPathResult(secret, kind, value, document);
  };

  class XPathExpression {
    #handle; #namespaces;
    static { evaluate = (e, node, type) => run(e.#handle, e.#namespaces, node, type, null); }
    constructor(...args) {
      if (args[0] !== secret) throw new TypeError('Illegal constructor');
      [, this.#handle, this.#namespaces] = args;
    }
    evaluate(contextNode, type = 0, result = null) {
      this.#handle;
      need(arguments, 1);
      return run(this.#handle, this.#namespaces, contextNode, type, result);
    }
  }

  class XPathResult {
    #type; #value;
    // The place of the iterator, and the document with its number of changes at the evaluation.
    #next = 0; #document; #changes;
    static { isResult = (o) => o !== null && typeof o === 'object' && #type in o; }
    constructor(...args) {
      if (args[0] !== secret) throw new TypeError('Illegal constructor');
      [, this.#type, this.#value, this.#document] = args;
      if (this.#document !== null) this.#changes = $.treeChanges(this.#document);
    }
    #get(least, most = least) {
      if (this.#type < least || this.#type > most) throw new TypeError('The result has another type');
      return this.#value;
    }
    get resultType() { return this.#type; }
    get numberValue() { return this.#get(1); }
    get stringValue() { return this.#get(2); }
    get booleanValue() { return this.#get(3); }
    get singleNodeValue() { return this.#get(8, 9)[0] ?? null; }
    get invalidIteratorState() { return this.#document !== null && $.treeChanges(this.#document) !== this.#changes; }
    get snapshotLength() { return this.#get(6, 7).length; }
    iterateNext() {
      const list = this.#get(4, 5);
      if ($.treeChanges(this.#document) !== this.#changes) fail('InvalidStateError', 'The document changed after the evaluation');
      return this.#next < list.length ? list[this.#next++] : null;
    }
    snapshotItem(index) {
      const list = this.#get(6, 7);
      need(arguments, 1);
      index = num(index) >>> 0;
      return index < list.length ? list[index] : null;
    }
  }

  // The members of XPathEvaluatorBase, for a document and for an XPathEvaluator.
  const methods = (check) => ({
    createExpression(expression, resolver = null) {
      check(this);
      need(arguments, 1);
      return create(expression, resolver);
    },
    createNSResolver(nodeResolver) {
      check(this);
      if (!isNode(nodeResolver)) throw new TypeError('The value is not a Node');
      return nodeResolver;
    },
    evaluate(expression, contextNode, resolver = null, type = 0, result = null) {
      check(this);
      need(arguments, 2);
      checkArgs(contextNode, result);
      return evaluate(create(expression, resolver), contextNode, type);
    },
  });
  class XPathEvaluator {
    #ok = true;
    static { isEvaluator = (o) => { o.#ok; }; }
  }
  S.mix(XPathEvaluator.prototype, methods(isEvaluator));
  S.mix(win.Document.prototype, methods((d) => { if (!isNode(d) || $.kind(d) !== 9) throw new TypeError('Illegal invocation'); }));

  const types = ['ANY_TYPE', 'NUMBER_TYPE', 'STRING_TYPE', 'BOOLEAN_TYPE', 'UNORDERED_NODE_ITERATOR_TYPE', 'ORDERED_NODE_ITERATOR_TYPE', 'UNORDERED_NODE_SNAPSHOT_TYPE', 'ORDERED_NODE_SNAPSHOT_TYPE', 'ANY_UNORDERED_NODE_TYPE', 'FIRST_ORDERED_NODE_TYPE'];
  types.forEach((name, value) => { for (const o of [XPathResult, XPathResult.prototype]) Object.defineProperty(o, name, { value, enumerable: true }); });
  for (const C of [XPathEvaluator, XPathExpression, XPathResult]) {
    for (const key of Object.getOwnPropertyNames(C.prototype)) {
      if (key !== 'constructor') Object.defineProperty(C.prototype, key, { enumerable: true });
    }
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
    expose(C.name, C);
  }
})
