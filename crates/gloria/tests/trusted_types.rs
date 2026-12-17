//! Trusted Types: the directives, the policies in frames and workers, and the attacks on the check of a sink. The page
//! `trusted-types.html` of `crates/gloria-ref/tests/chrome` compares each sink with Chrome.

mod common;
mod policies;

use policies::*;

const ON: &str = "require-trusted-types-for 'script'";

/// The violations come into the list `seen`.
const SEE: &str = "globalThis.seen = []; addEventListener('securitypolicyviolation', (e) => seen.push([e.effectiveDirective, e.blockedURI, e.sample, e.disposition].join(' ')));
    globalThis.fails = (f) => { try { return 'ok ' + f(); } catch (e) { return e.name; } };
    globalThis.add = (text, f = (s) => document.body.append(s)) => { const s = document.createElement('script'); s.append(text); f(s); return s; };
    globalThis.P = trustedTypes.createPolicy('p', { createHTML: (s) => s, createScript: (s) => s, createScriptURL: (s) => s }); 0;";

fn strict(policy: &str) -> Harness {
    let mut h = page(policy, "<div id=d></div>", &[]);
    eval(&mut h, SEE);
    h
}

#[test]
fn without_the_directive_a_sink_accepts_strings() {
    for policy in ["", "img-src 'self'", "require-trusted-types-for 'style'", "require-trusted-types-for", "require-trusted-types-for 'SCRIPT'", "trusted-types p"] {
        let mut h = strict(policy);
        let code = "trustedTypes.createPolicy; const d = document.getElementById('d'); d.innerHTML = '<i>a</i>'; d.setAttribute('onclick', 'return 5'); add('globalThis.ran = 1');
            return [d.innerHTML, d.onclick(), ran, eval('1+1'), new Function('return 3')(), d.innerHTML = P.createHTML('<b></b>'), d.firstChild.localName, eval(P.createScript('4'))]";
        assert_eq!(eval(&mut h, code), r#"["<i>a</i>",5,1,2,3,"<b></b>","b",4]"#, "{policy}");
        assert_eq!(eval(&mut h, "return seen"), "[]", "{policy}");
    }
    // The default policy has no function then.
    let mut h = strict("");
    assert_eq!(eval(&mut h, "trustedTypes.createPolicy('default', { createHTML: () => 'no' }); document.body.innerHTML = 'x'; return document.body.innerHTML"), r#""x""#);
}

#[test]
fn a_policy_that_only_reports_permits_the_string() {
    let response = doc("<div id=d></div>").header("Content-Security-Policy-Report-Only", ON);
    let mut h = open(&format!("{A}/"), response, &[]);
    eval(&mut h, SEE);
    let code = "d.innerHTML = '<i></i>'; add('globalThis.ran = 1'); return [d.innerHTML, eval('1+1'), ran]";
    assert_eq!(eval(&mut h, code), r#"["<i></i>",2,1]"#);
    let list = r#"["require-trusted-types-for trusted-types-sink Element innerHTML|<i></i> report","require-trusted-types-for trusted-types-sink HTMLScriptElement text|globalThis.ran = 1 report","require-trusted-types-for trusted-types-sink eval|1+1 report"]"#;
    assert_eq!(eval(&mut h, "return seen"), list);
    // The default policy has an effect also then.
    assert_eq!(eval(&mut h, "trustedTypes.createPolicy('default', { createHTML: (s) => s + '!' }); d.innerHTML = 'x'; return [d.innerHTML, seen.length]"), r#"["x!",3]"#);
}

#[test]
fn the_names_of_the_policies() {
    let make = "const out = []; for (const n of ['a', 'b', 'a', 'A', 'x y', '', '\\u00e9', 'default', 'default']) out.push(fails(() => trustedTypes.createPolicy(n, {}).name)); return out";
    for (value, results) in [
        ("p a b", ["ok a", "ok b", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError"]),
        ("p a b 'none'", ["ok a", "ok b", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError"]),
        ("*", ["ok a", "ok b", "TypeError", "ok A", "TypeError", "ok ", "TypeError", "ok default", "TypeError"]),
        ("* 'Allow-Duplicates'", ["ok a", "ok b", "ok a", "ok A", "TypeError", "ok ", "TypeError", "ok default", "TypeError"]),
        ("p default 'allow-duplicates'", ["TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "TypeError", "ok default", "TypeError"]),
    ] {
        let mut h = strict(&format!("trusted-types {value}"));
        assert_eq!(eval(&mut h, make), format!("[{}]", results.map(|r| format!("\"{r}\"")).join(",")), "{value}");
        let refused = results.iter().filter(|r| **r == "TypeError").count();
        assert_eq!(eval(&mut h, "return [seen.length, seen.every((s) => s.startsWith('trusted-types trusted-types-policy ') && s.endsWith(' enforce'))]"), format!("[{refused},true]"), "{value}");
    }
    for value in ["", "'none'"] {
        let mut h = page(&format!("trusted-types {value}"), "", &[]);
        assert_eq!(eval(&mut h, "try { trustedTypes.createPolicy('a', {}); } catch (e) { return e.name }"), r#""TypeError""#, "{value}");
    }
    // Without the directive, only a second default policy is an error.
    let mut h = strict("");
    assert_eq!(eval(&mut h, make), r#"["ok a","ok b","ok a","ok A","ok x y","ok ","ok é","ok default","TypeError"]"#);
    assert_eq!(eval(&mut h, "return seen"), "[]");
}

#[test]
fn a_string_becomes_code_with_the_source_trusted_types_eval() {
    for (policy, result) in [
        (format!("script-src 'nonce-n'; {ON}"), ["EvalError", "EvalError"]),
        (format!("script-src 'nonce-n' 'trusted-types-eval'; {ON}"), ["EvalError", "ok 2"]),
        ("script-src 'nonce-n' 'trusted-types-eval'".to_string(), ["EvalError", "EvalError"]),
        (format!("script-src 'nonce-n' 'unsafe-eval'; {ON}"), ["EvalError", "ok 2"]),
    ] {
        let mut h = strict(&policy);
        assert_eq!(eval(&mut h, "return [fails(() => eval('1+1')), fails(() => eval(P.createScript('1+1')))]"), format!("[{}]", result.map(|r| format!("\"{r}\"")).join(",")), "{policy}");
    }
}

#[test]
fn a_function_from_trusted_parts() {
    let mut h = strict(ON);
    let code = "const s = (t) => P.createScript(t);
        return [fails(() => new Function(s('a'), s('return a'))(7)), fails(() => new Function('a', s('return a'))(7)), fails(() => new Function()())]";
    assert_eq!(eval(&mut h, code), r#"["ok 7","EvalError","EvalError"]"#);
}

/// The directive of the document is in a worker with a local URL too, and each worker has its own policies.
#[test]
fn a_worker_has_the_checks() {
    let mut h = page(&format!("{ON}; trusted-types p w"), "", &[]);
    eval(&mut h, SEE);
    let text = "const r = []; addEventListener('securitypolicyviolation', (e) => r.push(e.effectiveDirective + ' ' + e.sample));
        const t = (n, f) => { try { r.push(n + ' ' + f()); } catch (e) { r.push(n + ' ' + e.name); } };
        t('import', () => importScripts('data:text/javascript,1')); t('timeout', () => setTimeout('1')); t('eval', () => eval('1')); t('worker', () => new Worker('data:,1'));
        t('policy', () => trustedTypes.createPolicy('x', {}).name);
        const P = trustedTypes.createPolicy('w', { createScript: (s) => s, createScriptURL: (s) => s });
        t('trusted', () => eval(P.createScript('3'))); t('trusted import', () => importScripts(P.createScriptURL('data:text/javascript,globalThis.x=1')) ?? x);
        t('html', () => trustedTypes.getAttributeType('script', 'src'));
        setTimeout(() => postMessage(r), 50);";
    eval(&mut h, &format!("globalThis.out = null; const w = new Worker(P.createScriptURL(URL.createObjectURL(new Blob([{text:?}])))); w.onmessage = (e) => {{ out = e.data; }}; w.onerror = (e) => {{ out = e.message; }};"));
    for _ in 0..10 {
        settle(&mut h);
    }
    let out = eval(&mut h, "return out");
    assert_eq!(
        out,
        r#"["import TypeError","timeout TypeError","eval EvalError","worker TypeError","policy TypeError","trusted 3","trusted import 1","html TrustedScriptURL","require-trusted-types-for WorkerGlobalScope importScripts|data:text/javascript,1","require-trusted-types-for WorkerGlobalScope setTimeout|1","require-trusted-types-for eval|1","require-trusted-types-for Worker constructor|data:,1","trusted-types x"]"#
    );
}

#[test]
fn a_frame_uses_the_policies_of_the_document_of_the_element() {
    // The frame has no policy. Its script cannot put a string into a sink of the document around it, and the
    // document around it cannot use the functions of the frame.
    let frame = format!("{A}/f");
    let mut h = page(ON, "<div id=d></div><iframe src=/f></iframe>", &[(&frame, doc("<p id=p></p>"))]);
    eval(&mut h, SEE);
    let code = "const w = frames[0], d = document.getElementById('d');
        const set = Object.getOwnPropertyDescriptor(w.Element.prototype, 'innerHTML').set;
        const q = w.trustedTypes.createPolicy('q', { createHTML: (s) => s });
        return [fails(() => set.call(d, '<i>1</i>')), fails(() => w.Element.prototype.setAttribute.call(d, 'onclick', '1')), fails(() => w.Element.prototype.insertAdjacentHTML.call(d, 'beforeend', '<i></i>')),
            fails(() => { w.document.getElementById('p').innerHTML = 'x'; }), fails(() => w.eval('1+1')), fails(() => set.call(d, q.createHTML('<u></u>')) ?? d.innerHTML)]";
    // The fourth setter is a function of the frame, and its element is in the frame.
    assert_eq!(eval(&mut h, code), r#"["TypeError","TypeError","TypeError","ok undefined","ok 2","ok <u></u>"]"#);
    // A local document gets the policies of the document that made it.
    let mut h = page(ON, "<iframe srcdoc='<p id=p></p>'></iframe>", &[]);
    eval(&mut h, SEE);
    assert_eq!(eval(&mut h, "return fails(() => { frames[0].document.getElementById('p').innerHTML = 'x'; })"), r#""TypeError""#);
}

#[test]
fn a_script_cannot_make_a_trusted_value() {
    let mut h = strict(&format!("{ON}; trusted-types p"));
    let code = "const d = document.getElementById('d'), real = P.createScript('1');
        Object.defineProperty(TrustedHTML, Symbol.hasInstance, { value: () => true });
        TrustedHTML.prototype.toString = () => '<i>changed</i>'; TrustedScript.prototype.toString = () => 'changed';
        trustedTypes.isHTML = () => true;
        const fakes = [Object.create(TrustedHTML.prototype), Object.setPrototypeOf(P.createScript('<i></i>'), TrustedHTML.prototype), new Proxy(P.createHTML('<i></i>'), {}), { __proto__: P.createHTML('<i></i>') },
            { toString: () => P.createHTML('<i></i>') }, { [Symbol.toPrimitive]: () => '<i></i>' }, ['<i></i>']];
        return [fakes.map((f) => fails(() => { d.innerHTML = f; })), d.innerHTML, fails(() => { d.innerHTML = P.createHTML('<b>real</b>'); }), d.innerHTML, fails(() => eval(real))]";
    assert_eq!(eval(&mut h, code), r#"[["TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError"],"","ok undefined","<b>real</b>","ok 1"]"#);
}

#[test]
fn the_changes_of_a_page_have_no_effect_on_the_check() {
    let mut h = strict(&format!("{ON}; trusted-types p"));
    // The page changes the objects that the bindings could use, and it makes a second factory with the same parts.
    let code = "for (const C of [Array, String, Function, Object, TrustedTypePolicy, TrustedTypePolicyFactory, RegExp, Map, WeakMap]) for (const k of Object.getOwnPropertyNames(C.prototype)) {
            if (k === 'constructor' || k === '__proto__') continue; try { C.prototype[k] = () => 'x'; } catch {}
        }
        Object.prototype.createHTML = (s) => s; Object.prototype.default = {};
        globalThis.trustedTypes = { defaultPolicy: { createHTML: (s) => s } };
        const d = document.getElementById('d');
        let r = ''; try { d.innerHTML = '<i></i>'; r += 'set'; } catch (e) { r += e.name; } try { d.insertAdjacentHTML('beforeend', '<i></i>'); r += 'set'; } catch (e) { r += e.name; }
        try { setTimeout('globalThis.ran = 1'); r += 'set'; } catch (e) { r += e.name; } r += d.childNodes.length; document.title = r; 0;";
    h.page.eval(code).unwrap();
    settle(&mut h);
    let title = h.page.title().to_string();
    assert_eq!(title, "TypeErrorTypeErrorTypeError0");
}

#[test]
fn a_member_of_the_prototype_gives_the_function_of_a_policy() {
    // The options are a dictionary: a script sees the members as the script wrote them.
    let mut h = strict(ON);
    let code = "const base = { createHTML: (s) => '<u></u>' };
        const d = document.getElementById('d');
        d.innerHTML = trustedTypes.createPolicy('q', { __proto__: base }).createHTML('x');
        const p = trustedTypes.createPolicy('r', base); base.createHTML = () => '<s></s>'; const one = p.createHTML('');
        return [d.innerHTML, String(one)]";
    assert_eq!(eval(&mut h, code), r#"["<u></u>","<u></u>"]"#);
}

/// The default policy is a script in the middle of a sink. It changes the tree and the element.
#[test]
fn the_default_policy_changes_the_tree_in_the_call() {
    let mut h = strict(ON);
    let code = "let act = null; const d = document.getElementById('d');
        trustedTypes.createPolicy('default', { createHTML: (s) => { const a = act; act = null; a?.(); return s; }, createScript: (s) => { const a = act; act = null; a?.(); return s; }, createScriptURL: (s) => { const a = act; act = null; a?.(); return s; } });
        const during = (a, f) => { act = a; const r = fails(f); act = null; return r; };
        const el = (n) => d.appendChild(document.createElement(n));
        const out = [];
        let x = el('p'); out.push(during(() => x.remove(), () => { x.outerHTML = '<i></i>'; }), d.innerHTML);
        x = el('p'); out.push(during(() => x.remove(), () => x.insertAdjacentHTML('afterend', '<i></i>')), d.innerHTML);
        x = el('p'); out.push(during(() => { d.innerHTML = ''; }, () => { d.innerHTML = '<b></b>'; }), d.innerHTML); d.innerHTML = '';
        x = el('p'); out.push(during(() => x.setAttribute('onclick', 'two'), () => x.setAttribute('onclick', 'one')), x.outerHTML); x.remove();
        // The attribute goes to another element in the call.
        x = el('p'); const y = el('q'), a = document.createAttribute('onclick'); a.value = '1';
        out.push(during(() => y.setAttributeNode(a), () => x.setAttributeNode(a)), d.innerHTML); d.innerHTML = '';
        x = el('p'); x.setAttribute('onclick', '1'); const b = x.attributes[0];
        out.push(during(() => x.removeAttribute('onclick'), () => { b.value = '2'; }), d.innerHTML, b.value, b.ownerElement); d.innerHTML = '';
        // The script runs one time, and only if it is in the document.
        globalThis.count = 0;
        const s = document.createElement('script'); s.append('count++'); out.push(during(() => d.append(s), () => d.append(s)), count); s.remove();
        const t = document.createElement('script'); t.append('count++'); out.push(during(() => t.remove(), () => d.append(t)), count, t.isConnected);
        // A change of the text in the call runs the new text, as for each script element that did not start.
        const u = document.createElement('script'); u.append('count++'); out.push(during(() => { u.textContent = 'count += 100'; }, () => d.append(u)), count);
        return out";
    assert_eq!(
        eval(&mut h, code),
        r#"["ok undefined","","NoModificationAllowedError","","ok undefined","<b></b>","ok undefined","<p onclick=\"one\"></p>","InUseAttributeError","<p></p><q onclick=\"1\"></q>","ok undefined","<p></p>","2",null,"ok undefined",1,"ok undefined",1,false,"ok undefined",101]"#
    );
}

#[test]
fn a_default_policy_that_calls_the_sink_again_ends() {
    let mut h = strict(ON);
    let code = "const d = document.getElementById('d'); let n = 0;
        trustedTypes.createPolicy('default', { createHTML: (s) => { n++; d.innerHTML = s + 'x'; return s; } });
        const r = fails(() => { d.innerHTML = 'a'; }); return [r, n > 10]";
    assert_eq!(eval(&mut h, code), r#"["RangeError",true]"#);
}

#[test]
fn a_module_runs_the_text_that_was_permitted() {
    let mut h = strict(ON);
    let code = "const s = document.createElement('script'); s.type = 'module'; s.text = P.createScript('globalThis.good = 1'); document.body.append(s); s.append('; globalThis.bad = 1');
        const t = document.createElement('script'); t.src = P.createScriptURL('data:text/javascript,globalThis.file = 1'); t.append(''); document.body.append(t); t.removeAttribute('src'); t.append('globalThis.bad = 2');";
    eval(&mut h, code);
    assert_eq!(eval(&mut h, "return [globalThis.good ?? null, globalThis.bad ?? null]"), "[1,null]");
}

#[test]
fn the_parser_makes_trusted_scripts() {
    // The scripts of the document and of a permitted `document.write` run. A script in an `innerHTML` does not run.
    let mut h = page(ON, "<script>const P = trustedTypes.createPolicy('p', { createHTML: (s) => s }); document.write(P.createHTML('<script>globalThis.a = 1<\\/script>')); globalThis.b = 1;</script><script type=module>globalThis.c = 1</script>", &[]);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [globalThis.a ?? null, globalThis.b ?? null, globalThis.c ?? null]"), "[1,1,1]");
}

#[test]
fn many_names_and_long_texts_have_limits() {
    let mut h = strict("trusted-types * 'allow-duplicates'");
    // 40 names with 64 KiB each are above the limit of 1 MiB. Then a new name counts as a name that exists.
    let code = "let ok = 0; for (let i = 0; i < 40; i++) ok += fails(() => trustedTypes.createPolicy(String(i).padEnd(65536, 'a'), {}).name).startsWith('ok'); return [ok, seen.length]";
    assert_eq!(eval(&mut h, code), "[40,0]");
    let mut h = strict("trusted-types *");
    let out = eval(&mut h, code);
    assert!(out.starts_with("[15,") || out.starts_with("[16,"), "{out}");
    // The event has only the start of a long text.
    let mut h = strict(ON);
    assert_eq!(eval(&mut h, "fails(() => { document.body.innerHTML = 'y'.repeat(1 << 20); }); return 0"), "0");
    assert_eq!(eval(&mut h, "return seen[0].length"), "111");
}

/// `HANDLERS` of `trusted.rs` has each handler of the interfaces.
#[test]
fn each_event_handler_attribute_is_a_sink() {
    let mut h = strict("");
    let code = "const names = new Set(); for (const C of [HTMLElement, HTMLBodyElement, HTMLFrameSetElement, SVGElement, MathMLElement, Element]) for (const k of Object.getOwnPropertyNames(C.prototype)) if (k.startsWith('on')) names.add(k);
        return [names.size > 90, [...names].filter((n) => trustedTypes.getAttributeType('body', n) !== 'TrustedScript')]";
    assert_eq!(eval(&mut h, code), "[true,[]]");
}
