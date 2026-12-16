// `crypto`: the random values, and `crypto.subtle` of the Web Cryptography API. The keys and the algorithms are in
// Rust (`crypto.rs`, `crate::crypto`). This file has the conversions of the arguments and the order of the steps.
//
// The bytes of a key are in the host data of the `CryptoKey` object. A value that only the bindings can have
// (the bits for a derived key, the bytes of an unwrapped key) never resolves a promise and is never the value of
// an `await`: both read the property `then` of the value, and a script can define it on `Object.prototype`.
//
// The value of the file is a function. `$` has the internal functions of Rust, and `S` has the shared values.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { secret, expose, fail, str, num, member, seq, mix, setTimer } = S;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });
  const isObject = (v) => v !== null && (typeof v === 'object' || typeof v === 'function');

  // ---- The conversions of Web IDL ----

  // [EnforceRange]: an integer from 0 to `max`.
  const integer = (max) => (v) => {
    const n = Math.trunc(num(v));
    if (!(n >= 0 && n <= max)) throw new TypeError(`The value is not an integer from 0 to ${max}`);
    return n;
  };
  const octet = integer(0xFF), short = integer(0xFFFF), long = integer(0xFFFFFFFF);
  // `BufferSource`: an ArrayBuffer or a view of one. The conversion does not copy the bytes.
  const isBuffer = (v) => S.isArrayBuffer(v) || (ArrayBuffer.isView(v) && S.isArrayBuffer(S.viewParts(v)[1]));
  const bufferArg = (v) => {
    if (!isBuffer(v)) throw new TypeError('The data is not an ArrayBuffer and not a view of one');
    return v;
  };
  // `AlgorithmIdentifier`: an object or a string.
  const algorithmArg = (v) => (isObject(v) ? v : str(v));
  const formats = ['raw', 'spki', 'pkcs8', 'jwk'];
  const formatArg = (v) => {
    const format = str(v);
    if (!formats.includes(format)) throw new TypeError(`'${format}' is not a format of a key`);
    return format;
  };
  // The usages are the bits of a number, in the order of `USAGES` of `crypto.rs`.
  const usageNames = ['encrypt', 'decrypt', 'sign', 'verify', 'deriveKey', 'deriveBits', 'wrapKey', 'unwrapKey'];
  const usageBit = (v) => {
    const i = usageNames.indexOf(str(v));
    if (i < 0) throw new TypeError('A value of the list is not a usage of a key');
    return 1 << i;
  };
  const usagesArg = (v) => seq(v, usageBit).reduce((all, bit) => all | bit, 0);
  const usagesOf = (bits) => usageNames.filter((_, i) => bits & (1 << i));

  // ---- CryptoKey ----

  // `$.keyInfo` gives the internal slots of a key of each realm. A page can change the objects that the getters
  // `algorithm` and `usages` give, so no algorithm reads them.
  const keyInfo = (key) => {
    const info = $.keyInfo(key);
    if (info === null) throw new TypeError('The value is not a CryptoKey');
    return info;
  };
  const keyArg = (v) => { keyInfo(v); return v; };
  // The objects of the attributes of each key: an attribute gives the same object each time.
  const views = new WeakMap();
  const view = (key) => {
    const [, , bits, name, hash, length, exponent] = keyInfo(key);
    let v = views.get(key);
    if (v === undefined) {
      const algorithm = { name };
      if (exponent !== undefined) Object.assign(algorithm, { modulusLength: length, publicExponent: new Uint8Array(exponent) });
      else if (length !== undefined) algorithm.length = length;
      if (hash !== undefined) algorithm.hash = { name: hash };
      if (name === 'ECDSA') algorithm.namedCurve = 'P-256';
      views.set(key, (v = { algorithm, usages: usagesOf(bits) }));
    }
    return v;
  };
  class CryptoKey {
    constructor() { throw new TypeError('Illegal constructor'); }
  }
  mix(CryptoKey.prototype, {
    get type() { return keyInfo(this)[0]; },
    get extractable() { return keyInfo(this)[1]; },
    get algorithm() { return view(this).algorithm; },
    get usages() { return view(this).usages; },
  });
  tag(CryptoKey, 'CryptoKey');
  expose('CryptoKey', CryptoKey);
  const keyProto = CryptoKey.prototype;
  // Gives the interface of this realm to a key that Rust made.
  const newKey = (key) => Object.setPrototypeOf(key, keyProto);
  S.keys.is = (v) => $.keyInfo(v) !== null;
  S.keys.make = newKey;

  // ---- The algorithms ----

  // The conversion of a member, and the step of "normalize an algorithm" after the conversion of all members. The
  // getters of the members can change or detach a buffer, so the copy of the bytes comes after the last getter.
  const buffer = [bufferArg, (v) => S.copyBuffer(v)];
  const hash = [algorithmArg, (v) => normalize('digest', v).name];
  const value = (convert) => [convert, (v) => v];
  // A dictionary: [member, conversion, required], in the order of the conversion (the alphabetical order).
  const none = [];
  const aesCbc = [['iv', buffer, true]];
  const aesCtr = [['counter', buffer, true], ['length', value(octet), true]];
  const aesGcm = [['additionalData', buffer], ['iv', buffer, true], ['tagLength', value(octet)]];
  const aesKey = [['length', value(short), true]];
  const oaep = [['label', buffer]];
  const hashed = [['hash', hash, true]];
  const hmac = [['hash', hash, true], ['length', value(long)]];
  const hkdf = [['hash', hash, true], ['info', buffer, true], ['salt', buffer, true]];
  const pbkdf2 = [['hash', hash, true], ['iterations', value(long), true], ['salt', buffer, true]];
  const ciphers = { 'AES-CBC': aesCbc, 'AES-CTR': aesCtr, 'AES-GCM': aesGcm };
  const aes = (parameters) => ({ 'AES-CBC': parameters, 'AES-CTR': parameters, 'AES-GCM': parameters, 'AES-KW': parameters });
  // The operations with the private key of an asymmetric algorithm are not in the table
  // (docs/browser-design.md, section 12, "`crypto.subtle`").
  const operations = {
    digest: { 'SHA-1': none, 'SHA-256': none, 'SHA-384': none, 'SHA-512': none },
    encrypt: { ...ciphers, 'RSA-OAEP': oaep },
    decrypt: ciphers,
    sign: { HMAC: none },
    verify: { HMAC: none, 'RSASSA-PKCS1-v1_5': none, 'RSA-PSS': [['saltLength', value(long), true]], ECDSA: hashed },
    deriveBits: { HKDF: hkdf, PBKDF2: pbkdf2 },
    wrapKey: { 'AES-KW': none, ...ciphers, 'RSA-OAEP': oaep },
    unwrapKey: { 'AES-KW': none, ...ciphers },
    generateKey: { ...aes(aesKey), HMAC: hmac },
    importKey: { ...aes(none), HMAC: hmac, HKDF: none, PBKDF2: none, 'RSA-OAEP': hashed, 'RSASSA-PKCS1-v1_5': hashed, 'RSA-PSS': hashed, ECDSA: [['namedCurve', value(str), true]] },
    keyLength: { ...aes(aesKey), HMAC: hmac, HKDF: none, PBKDF2: none },
  };
  const ascii = (s) => s.replace(/[a-z]/g, (c) => c.toUpperCase());
  // The names ignore the case of ASCII letters.
  for (const op of Object.keys(operations)) {
    operations[op] = new Map(Object.entries(operations[op]).map(([name, parameters]) => [ascii(name), [name, parameters]]));
  }
  const nameOf = (algorithm) => {
    if (typeof algorithm === 'string') return algorithm;
    const name = member(algorithm, 'name');
    if (name === undefined) throw new TypeError('The algorithm needs a name');
    return str(name);
  };
  // "Normalize an algorithm": a new object without a prototype that has the name of the standard and the members.
  // A member that is absent is `undefined`.
  const normalize = (operation, algorithm) => {
    const given = nameOf(algorithm);
    const found = operations[operation].get(ascii(given));
    if (found === undefined) fail('NotSupportedError', `The algorithm '${given}' is not supported for this operation`);
    const [name, parameters] = found;
    const out = { __proto__: null, name };
    if (parameters.length === 0) return out;
    const dictionary = typeof algorithm === 'string' ? undefined : algorithm;
    // The conversion to the dictionary of the algorithm reads the name again.
    nameOf(algorithm);
    for (const [key, [convert], required] of parameters) {
      const v = member(dictionary, key);
      if (v !== undefined) out[key] = convert(v);
      else if (required) throw new TypeError(`The algorithm ${name} needs the member '${key}'`);
      else out[key] = undefined;
    }
    for (const [key, [, finish]] of parameters) if (out[key] !== undefined) out[key] = finish(out[key]);
    return out;
  };

  // ---- JSON Web Keys ----

  // `read(name)` gives a member that is converted. The result is the list of `Jwk` of `crypto.rs`.
  const jwkList = (read) => {
    const ops = read('key_ops');
    // An operation that is two times in the list makes the list not valid. An unknown operation has no bit.
    const bits = ops === undefined ? undefined : new Set(ops).size !== ops.length ? null : ops.reduce((all, o) => all | (usageNames.includes(o) ? 1 << usageNames.indexOf(o) : 0), 0);
    return [...['kty', 'k', 'n', 'e', 'crv', 'x', 'y', 'd', 'alg', 'use'].map(read), bits, read('ext')];
  };
  // The dictionary `JsonWebKey` of a script. The conversion reads each member in the alphabetical order.
  const jwkArg = (v) => {
    const out = { __proto__: null };
    for (const name of ['alg', 'crv', 'd', 'dp', 'dq', 'e', 'ext', 'k', 'key_ops', 'kty', 'n', 'oth', 'p', 'q', 'qi', 'use', 'x', 'y']) {
      const m = member(v, name);
      if (m === undefined) continue;
      out[name] = name === 'ext' ? Boolean(m) : name === 'key_ops' ? seq(m, 'string') : name === 'oth' ? null : str(m);
    }
    return jwkList((name) => out[name]);
  };
  // The text of a JSON Web Key that a key wrapped.
  const jwkText = (bytes) => {
    let o;
    try { o = win.JSON.parse($.textDecode(bytes, 'utf-8', false, false)); } catch { o = null; }
    if (!isObject(o)) fail('DataError', 'The data is not a JSON Web Key');
    return jwkList((name) => {
      const v = Object.hasOwn(o, name) ? o[name] : undefined;
      const ok = v === undefined || (name === 'ext' ? typeof v === 'boolean' : name === 'key_ops' ? Array.isArray(v) && v.every((x) => typeof x === 'string') : typeof v === 'string');
      if (!ok) fail('DataError', `The member '${name}' of the JSON Web Key is not valid`);
      return v;
    });
  };
  const exportKey = (format, key) => {
    const data = $.keyExport(format, key);
    if (format !== 'jwk') return data;
    const [, extractable, bits] = keyInfo(key);
    const [kty, alg, first, second] = data;
    const common = { key_ops: usagesOf(bits), ext: extractable, kty };
    return kty === 'oct' ? { ...common, k: first, alg } : kty === 'RSA' ? { ...common, n: first, e: second, alg } : { ...common, crv: 'P-256', x: first, y: second };
  };
  // `data` is a buffer, or the list of `jwkList` for the format `jwk`.
  const importKey = (format, p, data, extractable, usages) => {
    if (p.name === 'ECDSA' && p.namedCurve !== 'P-256') fail('NotSupportedError', `The curve '${p.namedCurve}' is not supported`);
    return newKey($.keyImport(format, p.name, p.hash, extractable, usages, p.length, data));
  };

  // ---- The operations ----

  const cipher = (usage, p, key, data) => {
    const parameters = p.name === 'AES-CBC' ? [p.iv] : p.name === 'AES-CTR' ? [p.counter, p.length] : p.name === 'AES-GCM' ? [p.iv, p.additionalData, p.tagLength] : [p.label];
    return $.cipher(usage, p.name, key, data, ...parameters);
  };
  // Calls `done` with the bits. PBKDF2 runs in parts of about 20 ms: after the first part, each part is a new task, so
  // that the page can paint and handle events. `reject` gets an error of a later task.
  const derive = (usage, p, key, length, done, reject) => {
    const state = $.derive(usage, p.name, key, p.hash, length, p.salt, p.name === 'HKDF' ? p.info : p.iterations);
    if (p.name === 'HKDF') return done(state);
    const step = () => {
      const bits = $.deriveStep(state);
      if (bits !== null) return done(bits);
      setTimer(false, () => { try { step(); } catch (e) { reject(e); } }, 0, []);
    };
    step();
  };
  // "Get key length": the number of bits that a derived key needs, or `null`.
  const keyLength = (p) => {
    if (p.name === 'HKDF' || p.name === 'PBKDF2') return null;
    if (p.name === 'HMAC') {
      if (p.length === 0) throw new TypeError('The length of the key is 0');
      return p.length === undefined ? (p.hash === 'SHA-384' || p.hash === 'SHA-512' ? 1024 : 512) : p.length;
    }
    if (p.length !== 128 && p.length !== 192 && p.length !== 256) fail('OperationError', 'A key of AES has 128, 192, or 256 bits');
    return p.length;
  };

  // Each function gives a promise, and an error of the function rejects it.
  let check;
  const run = (self, steps) => new Promise((resolve, reject) => { check(self); steps(resolve, reject); });
  class SubtleCrypto {
    #brand;
    static { check = (o) => { if (!isObject(o) || !(#brand in o)) throw new TypeError('Illegal invocation'); }; }
    constructor(key) {
      if (key !== secret) throw new TypeError('Illegal constructor');
    }
  }
  mix(SubtleCrypto.prototype, {
    encrypt(algorithm, key, data) {
      return run(this, (resolve) => {
        algorithm = algorithmArg(algorithm); keyArg(key); bufferArg(data);
        const p = normalize('encrypt', algorithm);
        resolve(cipher('encrypt', p, key, S.copyBuffer(data)));
      });
    },
    decrypt(algorithm, key, data) {
      return run(this, (resolve) => {
        algorithm = algorithmArg(algorithm); keyArg(key); bufferArg(data);
        const p = normalize('decrypt', algorithm);
        resolve(cipher('decrypt', p, key, S.copyBuffer(data)));
      });
    },
    sign(algorithm, key, data) {
      return run(this, (resolve) => {
        algorithm = algorithmArg(algorithm); keyArg(key); bufferArg(data);
        const p = normalize('sign', algorithm);
        resolve($.sign(p.name, key, S.copyBuffer(data)));
      });
    },
    verify(algorithm, key, signature, data) {
      return run(this, (resolve) => {
        algorithm = algorithmArg(algorithm); keyArg(key); bufferArg(signature); bufferArg(data);
        const p = normalize('verify', algorithm);
        resolve($.verify(p.name, key, S.copyBuffer(signature), S.copyBuffer(data), p.name === 'RSA-PSS' ? p.saltLength : p.hash));
      });
    },
    digest(algorithm, data) {
      return run(this, (resolve) => {
        algorithm = algorithmArg(algorithm); bufferArg(data);
        const p = normalize('digest', algorithm);
        resolve($.digest(p.name, S.copyBuffer(data)));
      });
    },
    generateKey(algorithm, extractable, keyUsages) {
      return run(this, (resolve) => {
        algorithm = algorithmArg(algorithm); extractable = Boolean(extractable);
        const usages = usagesArg(keyUsages);
        const p = normalize('generateKey', algorithm);
        resolve(newKey($.keyGenerate(p.name, p.hash, extractable, usages, p.length)));
      });
    },
    deriveKey(algorithm, baseKey, derivedKeyType, extractable, keyUsages) {
      return run(this, (resolve, reject) => {
        algorithm = algorithmArg(algorithm); keyArg(baseKey); derivedKeyType = algorithmArg(derivedKeyType); extractable = Boolean(extractable);
        const usages = usagesArg(keyUsages);
        const p = normalize('deriveBits', algorithm);
        const type = normalize('importKey', derivedKeyType);
        const size = normalize('keyLength', derivedKeyType);
        $.keyCheck('deriveKey', p.name, baseKey);
        derive('deriveKey', p, baseKey, keyLength(size), (bits) => resolve(importKey('raw', type, bits, extractable, usages)), reject);
      });
    },
    deriveBits(algorithm, baseKey, length = null) {
      return run(this, (resolve, reject) => {
        algorithm = algorithmArg(algorithm); keyArg(baseKey);
        // `optional unsigned long?`
        length = length === null ? null : num(length) >>> 0;
        derive('deriveBits', normalize('deriveBits', algorithm), baseKey, length, resolve, reject);
      });
    },
    importKey(format, keyData, algorithm, extractable, keyUsages) {
      return run(this, (resolve) => {
        format = formatArg(format);
        // `(BufferSource or JsonWebKey)`. The type must be the type of the format.
        let data = isBuffer(keyData) ? null : jwkArg(keyData);
        algorithm = algorithmArg(algorithm); extractable = Boolean(extractable);
        const usages = usagesArg(keyUsages);
        const p = normalize('importKey', algorithm);
        if ((format === 'jwk') !== (data !== null)) throw new TypeError(format === 'jwk' ? 'The data is not a JSON Web Key' : 'The data is not a buffer');
        if (data === null) data = S.copyBuffer(keyData);
        resolve(importKey(format, p, data, extractable, usages));
      });
    },
    exportKey(format, key) {
      return run(this, (resolve) => {
        format = formatArg(format); keyArg(key);
        resolve(exportKey(format, key));
      });
    },
    wrapKey(format, key, wrappingKey, wrapAlgorithm) {
      return run(this, (resolve) => {
        format = formatArg(format); keyArg(key); keyArg(wrappingKey); wrapAlgorithm = algorithmArg(wrapAlgorithm);
        const p = normalize('wrapKey', wrapAlgorithm);
        $.keyCheck('wrapKey', p.name, wrappingKey);
        const data = exportKey(format, key);
        // The object of the text has no prototype: `JSON.stringify` reads `toJSON`.
        resolve(cipher('wrapKey', p, wrappingKey, format === 'jwk' ? $.utf8Encode(win.JSON.stringify({ __proto__: null, ...data })) : data));
      });
    },
    unwrapKey(format, wrappedKey, unwrappingKey, unwrapAlgorithm, unwrappedKeyAlgorithm, extractable, keyUsages) {
      return run(this, (resolve) => {
        format = formatArg(format); bufferArg(wrappedKey); keyArg(unwrappingKey);
        unwrapAlgorithm = algorithmArg(unwrapAlgorithm); unwrappedKeyAlgorithm = algorithmArg(unwrappedKeyAlgorithm); extractable = Boolean(extractable);
        const usages = usagesArg(keyUsages);
        const p = normalize('unwrapKey', unwrapAlgorithm);
        const type = normalize('importKey', unwrappedKeyAlgorithm);
        const bytes = cipher('unwrapKey', p, unwrappingKey, S.copyBuffer(wrappedKey));
        resolve(importKey(format, type, format === 'jwk' ? jwkText(bytes) : bytes, extractable, usages));
      });
    },
  });
  tag(SubtleCrypto, 'SubtleCrypto');
  expose('SubtleCrypto', SubtleCrypto);
  const subtle = new SubtleCrypto(secret);

  const integerArrays = ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array', 'Int32Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array'];
  const hex = (bytes, from, to) => Array.from(bytes.subarray(from, to), (b) => b.toString(16).padStart(2, '0')).join('');
  class Crypto {
    #own = true;
    constructor() { if (arguments[0] !== secret) throw new TypeError('Illegal constructor'); }
    get subtle() { this.#own; return subtle; }
    getRandomValues(array) {
      this.#own;
      if (!ArrayBuffer.isView(array)) throw new TypeError('The argument is not an ArrayBufferView');
      if (!integerArrays.includes(S.typedArrayName(array))) fail('TypeMismatchError', 'The argument is not an integer typed array');
      const [, buffer, offset, size] = S.viewParts(array);
      if (size > 65536) fail('QuotaExceededError', 'The array is larger than 65536 bytes');
      new Uint8Array(buffer, offset, size).set(new Uint8Array($.randomBytes(size)));
      return array;
    }
    randomUUID() {
      this.#own;
      const b = new Uint8Array($.randomBytes(16));
      b[6] = (b[6] & 0x0F) | 0x40;
      b[8] = (b[8] & 0x3F) | 0x80;
      return `${hex(b, 0, 4)}-${hex(b, 4, 6)}-${hex(b, 6, 8)}-${hex(b, 8, 10)}-${hex(b, 10, 16)}`;
    }
  }
  tag(Crypto, 'Crypto');
  expose('Crypto', Crypto);
  const crypto = new Crypto(secret);
  S.mix(win, { get crypto() { return crypto; } });
})
