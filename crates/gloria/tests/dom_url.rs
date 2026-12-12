//! The interfaces that a script uses without the network: `URL`, `URLSearchParams`, `FormData`, `Blob`, `File`,
//! `FileReader`, `TextEncoder`, and `TextDecoder`.

mod common;

use common::{harness, Harness};

fn page() -> Harness {
    harness("<!doctype html><title>t</title><body><form id=f><input name=user value=li><input name=code value='a b'><input type=checkbox name=off><button name=go value=1>Go</button></form></body>")
}

/// The JSON text of the value of an expression.
fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Runs the body of an async function. The result is the JSON text of its value, or `ERROR name`.
fn run(h: &mut Harness, body: &str) -> String {
    let code = format!("globalThis.__r = 'pending'; (async () => {{ {body} }})().then((v) => {{ __r = JSON.stringify(v); }}, (e) => {{ __r = 'ERROR ' + (e && e.name); }}); 0");
    h.page.eval(&code).unwrap_or_else(|e| panic!("{body}: {e}"));
    // A `FileReader` reads in a task of a timer.
    for _ in 0..20 {
        h.settle();
        if h.page.eval("String(__r)").unwrap() != "pending" {
            break;
        }
        h.clock.advance(1.0);
    }
    h.page.eval("String(__r)").unwrap()
}

#[test]
fn url_search_params_reads_and_writes_a_query() {
    let mut h = page();
    // The usual line of a login page.
    assert_eq!(js(&mut h, "return typeof new URLSearchParams(location.search).get('x');"), r#""object""#);
    let out = js(
        &mut h,
        "const p = new URLSearchParams('?a=1&b=x+y&a=2&c=%C3%A9&d');
         const first = [p.get('a'), p.getAll('a'), p.get('b'), p.get('c'), p.get('d'), p.get('none'), p.has('b'), p.has('a', '3'), p.size];
         p.append('e', 'a&b=c'); p.set('a', '9'); p.delete('d');
         return [first, p.toString(), [...p.keys()], [...p].length, String(p) === p.toString()];",
    );
    assert_eq!(out, r#"[["1",["1","2"],"x y","é","",null,true,false,5],"a=9&b=x+y&c=%C3%A9&e=a%26b%3Dc",["a","b","c","e"],4,true]"#);
    let out = js(
        &mut h,
        "const fromPairs = new URLSearchParams([['z', '1'], ['a', '2'], ['z', '0']]);
         fromPairs.sort();
         const fromRecord = new URLSearchParams({ q: 'a b', n: 5 });
         const seen = [];
         fromRecord.forEach((value, name) => seen.push(name + '=' + value));
         let bad = '';
         try { new URLSearchParams([['a']]); } catch (e) { bad = e.name; }
         return [fromPairs.toString(), fromRecord.toString(), seen, bad, new URLSearchParams().toString(), new URLSearchParams('a=1').toString(), Object.prototype.toString.call(fromPairs)];",
    );
    assert_eq!(out, r#"["a=2&z=1&z=0","q=a+b&n=5",["q=a b","n=5"],"TypeError","","a=1","[object URLSearchParams]"]"#);
}

#[test]
fn url_gives_and_sets_the_parts() {
    let mut h = page();
    let out = js(
        &mut h,
        "const u = new URL('https://user:pw@Example.test:8443/a/b/../c?x=1&y=2#top');
         return [u.href, u.protocol, u.username, u.password, u.host, u.hostname, u.port, u.pathname, u.search, u.hash, u.origin, String(u), JSON.stringify(u)];",
    );
    assert_eq!(
        out,
        r##"["https://user:pw@example.test:8443/a/c?x=1&y=2#top","https:","user","pw","example.test:8443","example.test","8443","/a/c","?x=1&y=2","#top","https://example.test:8443","https://user:pw@example.test:8443/a/c?x=1&y=2#top","\"https://user:pw@example.test:8443/a/c?x=1&y=2#top\""]"##
    );
    let out = js(
        &mut h,
        "const u = new URL('../x?q=1', 'http://a.test/b/c/d');
         const first = u.href;
         u.searchParams.append('r', '2 3');
         const second = [u.search, u.href];
         u.search = '?z=9';
         const third = [u.searchParams.get('z'), u.searchParams.get('q'), u.searchParams === u.searchParams];
         u.hash = 'h'; u.pathname = '/p q'; u.port = '81'; u.protocol = 'https'; u.hostname = 'b.test';
         const fourth = u.href;
         u.href = 'http://c.test/?k=v';
         return [first, second, third, fourth, u.searchParams.get('k')];",
    );
    assert_eq!(out, r##"["http://a.test/b/x?q=1",["?q=1&r=2+3","http://a.test/b/x?q=1&r=2+3"],["9",null,true],"https://b.test:81/p%20q?z=9#h","v"]"##);
    let out = js(
        &mut h,
        "let bad = [];
         for (const f of [() => new URL('/relative'), () => new URL('http://'), () => { new URL('http://a.test/').href = 'no'; }]) { try { f(); bad.push('ok'); } catch (e) { bad.push(e.name); } }
         return [bad, URL.canParse('/x', 'http://a.test'), URL.canParse('x'), URL.parse('x'), URL.parse('http://a.test').href, new URL('/x', location.href).origin === location.origin, typeof webkitURL];",
    );
    assert_eq!(out, r#"[["TypeError","TypeError","TypeError"],true,false,null,"http://a.test/",true,"function"]"#);
}

#[test]
fn form_data_has_the_entries_of_a_form() {
    let mut h = page();
    let out = js(
        &mut h,
        "const form = document.getElementById('f');
         const d = new FormData(form);
         const first = [...d].map((e) => e.join('='));
         const withButton = [...new FormData(form, form.querySelector('button'))].length;
         d.append('user', 'wu'); d.set('code', 'z'); d.append('file', new Blob(['abc'], { type: 'text/plain' }));
         const file = d.get('file');
         d.delete('off');
         let bad = '';
         try { new FormData(document.body); } catch (e) { bad = e.name; }
         return [first, withButton, d.getAll('user'), d.get('code'), d.has('none'), d.get('none'), file instanceof File, file.name, file.size, [...d.keys()], bad, new URLSearchParams(new FormData(form)).toString()];",
    );
    assert_eq!(out, r#"[["user=li","code=a b"],3,["li","wu"],"z",false,null,true,"blob",3,["user","code","user","file"],"TypeError","user=li&code=a+b"]"#);
}

#[test]
fn text_encoder_and_text_decoder_convert_text() {
    let mut h = page();
    let out = js(
        &mut h,
        "const bytes = new TextEncoder().encode('a\u{e9}\u{4e2d}\u{1f600}');
         const into = new Uint8Array(4);
         const r = new TextEncoder().encodeInto('a\u{4e2d}\u{4e2d}', into);
         const d = new TextDecoder();
         const stream = new TextDecoder();
         const parts = stream.decode(bytes.subarray(0, 2), { stream: true }) + '|' + stream.decode(bytes.subarray(2, 7), { stream: true }) + '|' + stream.decode(bytes.subarray(7));
         let fatal = '';
         try { new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array([0xff])); } catch (e) { fatal = e.name; }
         let label = '';
         try { new TextDecoder('no-such'); } catch (e) { label = e.name; }
         return [[...bytes], [r.read, r.written], d.decode(bytes), d.decode(bytes.buffer), parts, d.decode(new Uint8Array([0xff])), fatal, label,
                 d.encoding, new TextDecoder('latin1').encoding, new TextDecoder('utf-16le').decode(new Uint8Array([0x2d, 0x4e])),
                 d.decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])), new TextDecoder('utf-8', { ignoreBOM: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])).length, d.decode()];",
    );
    assert_eq!(
        out,
        "[[97,195,169,228,184,173,240,159,152,128],[2,4],\"a\u{e9}\u{4e2d}\u{1f600}\",\"a\u{e9}\u{4e2d}\u{1f600}\",\"a|\u{e9}\u{4e2d}|\u{1f600}\",\"\u{fffd}\",\"TypeError\",\"RangeError\",\"utf-8\",\"windows-1252\",\"\u{4e2d}\",\"a\",2,\"\"]"
    );
}

#[test]
fn blob_file_and_file_reader_hold_bytes() {
    let mut h = page();
    let out = run(
        &mut h,
        "const b = new Blob(['ab', new Uint8Array([99, 100]), new Blob(['e'])], { type: 'Text/Plain' });
         const f = new File([b, '!'], 'n.txt', { type: 'text/x', lastModified: 5 });
         const read = (how, blob) => new Promise((ok) => { const r = new FileReader(); const seen = []; r.onloadstart = r.onprogress = (e) => seen.push(e.type); r.onloadend = () => ok([r.result, r.readyState, seen]); r[how](blob); });
         const reader = new FileReader();
         reader.readAsText(b);
         const state = reader.readyState;
         reader.abort();
         return [b.size, b.type, await b.text(), await b.slice(1, 3).text(), b.slice(-2, undefined, 'a/b').type, new Uint8Array(await b.arrayBuffer()).length,
                 f.name, f.size, f.type, f.lastModified, f instanceof Blob, await f.text(),
                 await read('readAsText', b), (await read('readAsDataURL', b))[0], new Uint8Array((await read('readAsArrayBuffer', b))[0]).length, state, reader.readyState, reader.result,
                 Object.prototype.toString.call(f), FileReader.DONE];",
    );
    assert_eq!(
        out,
        r#"[5,"text/plain","abcde","bc","a/b",5,"n.txt",6,"text/x",5,true,"abcde!",["abcde",2,["loadstart","progress"]],"data:text/plain;base64,YWJjZGU=",5,1,2,null,"[object File]",2]"#
    );
}

// A URL that is longer than 2 MiB (`MAX_URL_LEN`, the limit of Chromium) is not a URL for the page: each
// operation fails as for a URL that does not parse, and nothing goes to the network or into the history.
// Before the limit, `new URL` gave the URL, and `pushState` and `location` kept 2 MiB in the history.
#[test]
fn a_url_that_is_longer_than_2_mib_is_not_a_url() {
    let mut h = page();
    h.page.eval("var long = 'http://portal.test/?' + 'a'.repeat(2 << 20); var caught = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }; 0").unwrap();
    let out = js(
        &mut h,
        "const xhr = new XMLHttpRequest();
         return [caught(() => new URL(long)), URL.canParse(long), URL.canParse(long.slice(0, (2 << 20) - 64)), caught(() => new URL('#' + 'b'.repeat(2 << 20), location.href)),
                 new URL('data:text/plain,' + 'a'.repeat(3 << 20)).href.length, caught(() => new Request(long)), caught(() => xhr.open('GET', long)),
                 caught(() => history.pushState(null, '', long)), caught(() => history.replaceState(null, '', '#' + 'b'.repeat(2 << 20))),
                 caught(() => { location.href = long; }), caught(() => location.assign(long)), caught(() => { location.hash = 'b'.repeat(2 << 20); }),
                 caught(() => new Worker(long)), history.length, location.href];",
    );
    assert_eq!(out, r#"["TypeError",false,true,"TypeError",3145744,"TypeError","SyntaxError","SecurityError","SecurityError","SyntaxError","SyntaxError","SyntaxError","SyntaxError",1,"http://portal.test/"]"#);
    assert_eq!(run(&mut h, "try { await fetch(long); return 'fetched'; } catch (e) { return e.name; }"), r#""TypeError""#);
    // A link and a frame: the link does not navigate, and the frame shows `about:blank`.
    h.page.eval("const a = document.createElement('a'); a.href = long; document.body.appendChild(a).click(); const f = document.createElement('iframe'); f.src = long; document.body.appendChild(f); 0").unwrap();
    h.settle();
    assert_eq!(js(&mut h, "return [location.href, history.length, document.querySelector('iframe').contentWindow.location.href]"), r#"["http://portal.test/",1,"about:blank"]"#);
    assert!(h.net.requests().iter().all(|r| r.url.len() < 1 << 20), "a request with a long URL went to the network");
    // A URL below the limit works.
    assert_eq!(js(&mut h, "history.pushState(null, '', long.slice(0, 1 << 20)); return location.href.length"), "1048576");
}
