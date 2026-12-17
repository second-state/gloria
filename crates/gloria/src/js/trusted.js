// Trusted Types (https://w3c.github.io/trusted-types/): the policies and the factory. `trusted.rs` has the trusted
// values and the check of each sink; it calls `hooks.trustedDefault` for a string in a sink that needs a trusted value.
(function ($, hooks, S) {
  'use strict';
  const { expose, needs, str, member, callOperation, secret } = S;
  const define = (C) => {
    for (const key of Object.getOwnPropertyNames(C.prototype)) {
      if (key === 'constructor') continue;
      Object.defineProperty(C.prototype, key, { ...Object.getOwnPropertyDescriptor(C.prototype, key), enumerable: true });
    }
    Object.defineProperty(C.prototype, Symbol.toStringTag, { value: C.name, configurable: true });
    expose(C.name, C);
  };
  const TYPES = ['TrustedHTML', 'TrustedScript', 'TrustedScriptURL'], MEMBERS = ['createHTML', 'createScript', 'createScriptURL'];
  // `null` and `undefined` give no text. The function of a script gets `undefined` as `this`.
  const call = (f, args) => {
    const v = callOperation(f, '', ...args);
    return v === null || v === undefined ? null : str(v);
  };

  let run;
  class TrustedTypePolicy {
    #name;
    #functions;
    constructor(key, name, functions) {
      if (key !== secret) throw new TypeError('Illegal constructor');
      this.#name = name;
      this.#functions = functions;
    }
    static {
      // The text that the default policy gives for a string in a sink. 1: the policy has no function for the kind. 2: the
      // function gave null.
      run = (policy, kind, text, sink) => {
        const f = policy.#functions[kind];
        return f === undefined ? 1 : call(f, [text, TYPES[kind], sink]) ?? 2;
      };
    }
    #create(kind, args) {
      const f = this.#functions[kind];
      needs(args, 1);
      const text = str(args[0]);
      if (f === undefined) throw new TypeError(`The options of the policy '${this.#name}' have no function '${MEMBERS[kind]}'`);
      const rest = [text];
      for (let i = 1; i < args.length; i++) rest[i] = args[i];
      return $.trustedMake(kind, call(f, rest) ?? '');
    }
    get name() { return this.#name; }
    createHTML(input) { return this.#create(0, arguments); }
    createScript(input) { return this.#create(1, arguments); }
    createScriptURL(input) { return this.#create(2, arguments); }
  }
  define(TrustedTypePolicy);

  let defaultPolicy = null;
  // The result for a string in a sink: the text of the default policy, or a number (0: there is no default policy).
  hooks.trustedDefault = (kind, text, sink) => (defaultPolicy === null ? 0 : run(defaultPolicy, kind, text, sink));

  class TrustedTypePolicyFactory {
    #emptyHTML = null;
    #emptyScript = null;
    constructor(key) { if (key !== secret) throw new TypeError('Illegal constructor'); }
    get emptyHTML() { return this.#emptyHTML ??= $.trustedMake(0, ''); }
    get emptyScript() { return this.#emptyScript ??= $.trustedMake(1, ''); }
    get defaultPolicy() { this.#emptyHTML; return defaultPolicy; }
    createPolicy(name, options = undefined) {
      this.#emptyHTML;
      needs(arguments, 1);
      name = str(name);
      const functions = MEMBERS.map((key) => {
        const f = member(options, key);
        if (f !== undefined && typeof f !== 'function') throw new TypeError(`The member '${key}' of the options is not a function`);
        return f;
      });
      // The policies of the page decide, and they keep the name.
      $.trustedPolicy(name);
      const policy = new TrustedTypePolicy(secret, name, functions);
      if (name === 'default') defaultPolicy = policy;
      return policy;
    }
    isHTML(value) { this.#emptyHTML; needs(arguments, 1); return $.trustedKind(value) === 0; }
    isScript(value) { this.#emptyHTML; needs(arguments, 1); return $.trustedKind(value) === 1; }
    isScriptURL(value) { this.#emptyHTML; needs(arguments, 1); return $.trustedKind(value) === 2; }
    getAttributeType(tagName, attribute, elementNs = '', attrNs = '') {
      this.#emptyHTML;
      needs(arguments, 2);
      [tagName, attribute] = [str(tagName), str(attribute)];
      const ns = elementNs === null ? '' : str(elementNs);
      return $.trustedSink(tagName, ns, attribute, attrNs === null ? '' : str(attrNs));
    }
    getPropertyType(tagName, property, elementNs = '') {
      this.#emptyHTML;
      needs(arguments, 2);
      [tagName, property] = [str(tagName), str(property)];
      return $.trustedSink(tagName, elementNs === null ? '' : str(elementNs), property);
    }
    // An old member that Chrome has: the sinks of the HTML elements as objects.
    getTypeMapping(ns = '') {
      this.#emptyHTML;
      if (ns !== null && str(ns) !== '') return null;
      const table = $.trustedTable(), map = {};
      for (let i = 0; i < table.length; i += 4) {
        const of = (map[table[i]] ??= { attributes: {}, properties: {} });
        of[table[i + 1] === 1 ? 'attributes' : 'properties'][table[i + 2]] = table[i + 3];
      }
      return map;
    }
  }
  define(TrustedTypePolicyFactory);
  const factory = new TrustedTypePolicyFactory(secret);
  S.mix(globalThis, { get trustedTypes() { return factory; } });
})
