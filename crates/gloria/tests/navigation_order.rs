//! More than one navigation in one task: which requests the page starts, and in which order.
//!
//! The expected requests are those of Chrome 159 for a server that answers after 150 ms.

mod common;

use common::{empty, ORIGIN};
use gloria::host::ScriptedResponse;

/// The code, and the requests of Chrome after the one of the page. `P` is the page. A document that shows requests
/// `/shown` with its path.
const CASES: &[(&str, &str)] = &[
    ("mk('/x','post').submit();location.href='/y'", "GET /y, GET /shown/y"),
    ("location.href='/y';mk('/x','post').submit()", "GET /y, POST /x, GET /shown/x"),
    ("ln('/x').click();location.href='/y'", "GET /x, GET /y, GET /shown/y"),
    ("location.href='/x';location.href='/y'", "GET /x, GET /y, GET /shown/y"),
    ("mk('/x','post').submit();mk('/y').submit()", "GET /y?a=1, GET /shown/y"),
    ("mk('/x','post').submit();setTimeout(()=>{location.href='/y'},0)", "POST /x, GET /y, GET /shown/y"),
    ("location.href='/x';setTimeout(()=>{location.href='/y'},0)", "GET /x, GET /y, GET /shown/y"),
    ("mk('/x','post').submit();location.hash='h'", "POST /x, GET /shown/x"),
    ("mk('/x','post').submit();history.pushState(1,'','/z')", "POST /x, GET /shown/x"),
    ("mk('/x','post').submit();ln('/y').click()", "GET /y, GET /shown/y"),
    ("location.href='/y';ln('/x').click()", "GET /y, GET /x, GET /shown/x"),
    ("location.href='/x';location.reload()", "GET /x, GET P"),
    ("mk('/x','post').submit();location.reload()", "GET P"),
    ("ln('/x').click();mk('/y').submit()", "GET /x, GET /y?a=1, GET /shown/y"),
    ("location.href='/x';location.hash='h'", "GET /x, GET /shown/x"),
    ("location.href='/x';stop()", "GET /x"),
    ("mk('/x').submit();stop()", ""),
    ("location.replace('/x');location.assign('/y')", "GET /x, GET /y, GET /shown/y"),
    ("mk('/x').submit();Promise.resolve().then(()=>{location.href='/y'})", "GET /y, GET /shown/y"),
    ("location.href='/x';history.back()", "GET /x, GET /shown/x"),
    ("location.href='javascript:void(0)';mk('/y').submit()", "GET /y?a=1, GET /shown/y"),
    ("mk('/y').submit();location.href='javascript:void(0)'", "GET /y?a=1, GET /shown/y"),
    ("mk('javascript:void(0)').submit();location.href='/y'", "GET /y, GET /shown/y"),
    ("mk('/x','post').submit();ln('javascript:void(0)').click()", "POST /x, GET /shown/x"),
    ("mk('/x','post').submit();document.write('w')", ""),
    ("location.href='/x';document.write('w')", "GET /x"),
    ("mk('/x','post').submit();document.open()", ""),
    ("history.pushState(1,'','#q');mk('/x','post').submit();history.back()", "POST /x, GET /shown/x"),
    ("history.pushState(1,'','#q');location.href='/x';history.back()", "GET /x"),
    ("const f=mk('/x','post'),b=document.createElement('button');f.append(b);b.onclick=()=>f.submit();b.click()", "POST /x, GET /shown/x"),
    ("const f=mk('/x','post'),b=document.createElement('button');f.append(b);f.onsubmit=()=>{f.submit()};b.click()", "POST /x, GET /shown/x"),
    ("const f=mk('/x','post'),b=document.createElement('button');f.append(b);b.onclick=()=>{location.href='/y'};b.click()", "GET /y, POST /x, GET /shown/x"),
    ("const f=mk('/x','post'),b=document.createElement('button');f.append(b);f.onsubmit=()=>{location.href='/y'};b.click()", "GET /y, POST /x, GET /shown/x"),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);mk('/x','post','f').submit();i.contentWindow.location.href='/y'", "GET /y, GET /shown/y"),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);mk('/x','post','f').submit();mk('/y','get','f').submit()", "GET /y?a=1, GET /shown/y"),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);mk('/x','post','f').submit();i.remove()", ""),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);mk('/x','post','f').submit();i.src='/y'", "GET /y, GET /shown/y"),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);mk('/x','post','f').submit();stop()", ""),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);mk('/x','post','f').submit();i.contentWindow.stop()", ""),
    ("const i=document.createElement('iframe');i.name='f';document.body.append(i);i.src='/x';stop()", "GET /x"),
    ("mk('/x','post').submit();document.body.innerHTML=''", "POST /x, GET /shown/x"),
    ("ln('/x').click();ln('/y').click()", "GET /x, GET /y, GET /shown/y"),
    ("mk('/x','post').submit();setTimeout(()=>stop(),0)", "POST /x"),
    ("mk('/x','post').submit();ln('#z').click()", "POST /x, GET /shown/x"),
    ("mk('#z').submit();location.href='/y'", "GET /y, GET /shown/y"),
    ("mk('/x','post').submit();fetch('/y')", "GET /y, POST /x, GET /shown/x"),
    ("mk('/x','post').requestSubmit();location.href='/y'", "GET /y, GET /shown/y"),
    ("fetch('/y').catch(()=>new Image().src='/aborted');stop()", "GET /y, GET /aborted"),
    ("location.href='/x';setTimeout(()=>stop(),0)", "GET /x"),
    ("location.href='/x';setTimeout(()=>{location.hash='h'},0)", "GET /x, GET /shown/x"),
    ("mk('/x','post').submit();location.replace('#h')", "POST /x, GET /shown/x"),
    ("location.href='/x';setTimeout(()=>{location.href='javascript:void(0)'},0)", "GET /x, GET /shown/x"),
];

#[test]
fn the_navigations_of_one_task() {
    let mut wrong = Vec::new();
    for (code, chrome) in CASES {
        for in_load in [true, false] {
            let mut h = empty();
            let page = format!("{ORIGIN}/p");
            let (start, end) = if in_load { ("", "") } else { ("setTimeout(()=>{", "},50)") };
            h.net.respond("GET", &page, ScriptedResponse::html(&format!(
                "<!DOCTYPE html><body><script>const mk=(a,m,t)=>{{const f=document.createElement('form');f.action=a;f.method=m||'get';if(t)f.target=t;f.innerHTML='<input name=a value=1>';document.body.append(f);return f}};
                const ln=(h)=>{{const a=document.createElement('a');a.href=h;document.body.append(a);return a}};
                if(!sessionStorage.k){{sessionStorage.k=1;addEventListener('load',()=>{{{start}{code}{end}}})}}</script>"
            )));
            let paths = ["/x", "/y", "/y?a=1", "/x?a=1"].map(|path| format!("{ORIGIN}{path}"));
            for url in &paths {
                for method in ["GET", "POST"] {
                    h.net.respond(method, url, ScriptedResponse::html("<script>new Image().src='/shown'+location.pathname</script>"));
                    h.net.hold(method, url);
                }
            }
            h.page.navigate(&page);
            for i in 0..20 {
                h.page.pump();
                h.clock.advance(20.0);
                if i == 12 {
                    paths.iter().for_each(|url| ["GET", "POST"].iter().for_each(|method| h.net.release(method, url)));
                }
            }
            let seen: Vec<String> = h.net.take_requests().iter().skip(1).map(|r| format!("{} {}", r.method, r.url.replace(ORIGIN, "").replace("/p", "P"))).collect();
            if seen.join(", ") != *chrome {
                wrong.push(format!("{code}\n  Chrome: {chrome}\n  Gloria: {} (load: {in_load})", seen.join(", ")));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differences\n{}", wrong.len(), wrong.join("\n"));
}
