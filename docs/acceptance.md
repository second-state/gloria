# Acceptance run with real web pages

2026-12-11. All numbers come from `scripts/acceptance.py run` (the file `results.tsv` of the run). They are not estimates.

## Method

1. `scripts/save-page.py NAME URL` downloads a page and its files with `curl` into `acceptance-pages/NAME/`.
   The file `manifest.tsv` gives the local file, the status, and the content type of each URL.
   Git ignores `acceptance-pages/`. Do not commit a downloaded file: the files belong to the sites.
2. The saver then loads the saved page in `gloria-ref --replay`, and it downloads the GET requests that the page
   made and that the manifest does not have. It does this for some rounds. `scripts/acceptance.py more` does it again
   after a change of the engine.
3. `gloria-ref --replay DIR` loads the page under its original URL. `ReplayNetwork` answers each request from the
   manifest. A request that the manifest does not have is a network error, and the record of the load lists it.
   The replay does not use the network.
4. `scripts/acceptance.py run` loads each page of `scripts/acceptance-pages.tsv` at 480 x 800 and at 1280 x 800.
   Each load is one process with a limit of 60 seconds. The run records the load event, the time, a panic, the
   script errors, the console errors, the requests that are not in the manifest, and one PNG file.
5. The result class of a page comes from the two PNG files only. No one compared them with a screen picture of
   another browser. The class is thus a judgment, not a measurement.

The limits of the method:

- The saver sends no cookies, no credentials, and no form. It does not log in. A page gets the content that a new
  visitor without cookies gets.
- The replay answers only GET requests. A POST request fails. 23 of the 40 pages make a POST request during the load.
- The replay adds `Access-Control-Allow-Origin: *` to each answer. A request with credentials fails the CORS check
  (3 pages).
- The clock starts at the time of the download, and the random bytes are the same in each run. A script that puts
  a random number into a URL thus makes the URL of the saved file. A URL that differs only in a number of 10 or
  more digits matches too.
- A saved page answers at once. After the load event, each pump with an open request is 1 ms of the 3000 ms
  that the run waits, and each other pump with a change is 16 ms.
- The time zone is UTC. The fonts are the fonts of the system.

## The sites that refused the download

These sites did not give the page to `curl`. The run does not have them, and no one tried to pass the check.

| Site | Answer |
|---|---|
| gitlab.com (login) | 403 |
| gitlab.gnome.org (login) | 406 |
| stackoverflow.com (login) | 403 |
| codeberg.org (login) | 403 |
| npmjs.com (login) | 403 |
| wifi-login-pages.openwisp.io, login.10086.cn, iaaa.pku.edu.cn | no answer |

The CDN of douban.com answered 418 for the main script of the login page. The page is in the run, and it is empty.

## Results

40 pages: 15 Chinese login pages, 9 international login pages, 1 login page of a portal controller (the OpenWISP
demo), 7 Chinese pages, and 8 international pages.

| Class | Pages |
|---|---|
| correct | 14 |
| usable with defects | 18 |
| broken | 8 |
| crash | 0 |

No load ended with a panic. No load ran longer than the hard limit. One load reached the limit of 60 seconds
(`ustc-login` at 480: the page asks again and again for a file that needs POST).
14 pages have one or more script errors that no code handled.

The columns "Script errors" and "Load ms" give the value at 480 and at 1280. "Load ms" is the real time to the
load event on the machine of the run.

| Page | Kind | URL | Class | Script errors | Load ms | First script error |
|---|---|---|---|---|---|---|
| baidu-login | login-cn | https://passport.baidu.com/v2/?login | usable with defects | 0 / 0 | 1921 / 2543 |  |
| weibo-login | login-cn | https://passport.weibo.com/sso/signin | usable with defects | 0 / 0 | 921 / 1122 |  |
| zhihu-login | login-cn | https://www.zhihu.com/signin | usable with defects | 4 / 4 | 2197 / 1789 | Uncaught (in promise) Error: 没有获取到 'idInfo.clientId' |
| bilibili-login | login-cn | https://passport.bilibili.com/login | usable with defects | 2 / 2 | 1067 / 1162 | Uncaught (in promise) TypeError: The request failed: https://api.bi... |
| douban-login | login-cn | https://accounts.douban.com/passport/login | broken | 0 / 0 | 52 / 51 |  |
| gitee-login | login-cn | https://gitee.com/login | usable with defects | 1 / 1 | 656 / 656 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| csdn-login | login-cn | https://passport.csdn.net/login | usable with defects | 1 / 1 | 768 / 726 | Uncaught ReferenceError: _ref1 is not defined |
| mail163-login | login-cn | https://mail.163.com/ | usable with defects | 0 / 0 | 2520 / 2497 |  |
| qqmail-login | login-cn | https://mail.qq.com/ | broken | 0 / 0 | 107 / 115 |  |
| v2ex-login | login-cn | https://www.v2ex.com/signin | correct | 0 / 0 | 837 / 860 |  |
| oschina-login | login-cn | https://www.oschina.net/home/login | correct | 2 / 2 | 241 / 510 | Uncaught (in promise) TypeError: The request failed: The CORS check... |
| tsinghua-login | login-cn | https://id.tsinghua.edu.cn/ | correct | 0 / 0 | 256 / 280 |  |
| ustc-login | login-cn | https://passport.ustc.edu.cn/login | broken (time limit at 480) | 0 / 0 | 27 / 32 |  |
| jd-login | login-cn | https://passport.jd.com/new/login.aspx | broken | 2 / 2 | 1470 / 1486 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| cnblogs-login | login-cn | https://account.cnblogs.com/signin | usable with defects | 0 / 0 | 506 / 516 |  |
| github-login | login-intl | https://github.com/login | correct | 1 / 1 | 514 / 498 | Uncaught TypeError: Cannot read properties of undefined (reading 'c... |
| wikipedia-login | login-intl | https://en.wikipedia.org/w/index.php?title=Special:UserLogin | usable with defects | 0 / 0 | 441 / 422 |  |
| hn-login | login-intl | https://news.ycombinator.com/login | correct | 0 / 0 | 154 / 142 |  |
| pypi-login | login-intl | https://pypi.org/account/login/ | usable with defects | 2 / 2 | 318 / 317 | Uncaught (in promise) Error: No ad placements found. |
| lobsters-login | login-intl | https://lobste.rs/login | correct | 0 / 0 | 367 / 398 |  |
| sourcehut-login | login-intl | https://meta.sr.ht/login | correct | 0 / 0 | 185 / 176 |  |
| discourse-login | login-intl | https://meta.discourse.org/login | broken | 1 / 1 | 1060 / 1053 | Uncaught TypeError: undefined is not a function |
| osm-login | login-intl | https://www.openstreetmap.org/login | broken | 2 / 2 | 431 / 403 | Uncaught ReferenceError: Worker is not defined |
| bugzilla-login | login-intl | https://bugzilla.mozilla.org/login | correct | 0 / 0 | 200 / 201 |  |
| openwisp-demo-login | portal | https://demo.openwisp.io/admin/login/ | broken | 0 / 0 | 395 / 382 |  |
| baidu-home | page-cn | https://www.baidu.com/ | usable with defects | 0 / 0 | 57 / 58 |  |
| douban-top250 | page-cn | https://movie.douban.com/top250 | usable with defects | 0 / 0 | 1060 / 991 |  |
| bilibili-home | page-cn | https://www.bilibili.com/ | broken | 2 / 2 | 44 / 44 | Uncaught (in promise) TypeError: Cannot read properties of undefine... |
| ruanyifeng-blog | page-cn | https://www.ruanyifeng.com/blog/ | correct | 0 / 0 | 235 / 370 |  |
| sina-news | page-cn | https://news.sina.com.cn/ | usable with defects | 7 / 7 | 10395 / 10263 | Uncaught Error: TypeError: undefined is not a function |
| people-news | page-cn | http://www.people.com.cn/ | correct | 0 / 0 | 1223 / 1228 |  |
| zh-wikipedia-article | page-cn | https://zh.wikipedia.org/wiki/%E7%BD%91%E9%A1%B5%E6%B5%8F%E8%A7%88%E5%99%A8 | usable with defects | 0 / 0 | 8224 / 8167 |  |
| hn | page-intl | https://news.ycombinator.com/ | correct | 0 / 0 | 348 / 352 |  |
| wikipedia-article | page-intl | https://en.wikipedia.org/wiki/Web_browser | usable with defects | 0 / 0 | 1173 / 1267 |  |
| mdn-article | page-intl | https://developer.mozilla.org/en-US/docs/Web/HTML/Element/input | usable with defects | 2 / 2 | 1725 / 1724 | Uncaught TypeError: undefined is not a function |
| rust-book | page-intl | https://doc.rust-lang.org/book/ch01-00-getting-started.html | usable with defects | 0 / 0 | 316 / 364 |  |
| rust-blog | page-intl | https://blog.rust-lang.org/ | correct | 0 / 0 | 200 / 213 |  |
| bbc-news | page-intl | https://www.bbc.com/news | usable with defects | 2 / 2 | 3049 / 3046 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| danluu-blog | page-intl | https://danluu.com/ | correct | 0 / 0 | 79 / 106 |  |
| python-docs | page-intl | https://docs.python.org/3/tutorial/introduction.html | correct | 0 / 0 | 317 / 374 |  |

What the PNG files show for the pages that are not correct:

- `discourse-login`: the page shows its text for a browser that it does not support. `import.meta.resolve` is not implemented.
- `jd-login`: the text is not readable. The page is GBK, and the decoder for GBK is not implemented.
- `qqmail-login`, `mail163-login`: the login form is in an `iframe`, and an `iframe` is an empty box.
- `bilibili-home`: empty. The scripts need requests with credentials and `iframe.contentWindow`.
- `douban-login`: empty. The saver did not get the main script (see above).
- `ustc-login`: empty. The page needs the answer of a POST request.
- `osm-login`: the text is there, but the form controls are not visible, and the layout is wrong. The cause is not known.
- `openwisp-demo-login`: a dark layer covers the page. The cause is not known.
- The three Wikipedia pages and `mdn-article`: black squares are in the place of the icons, and the side
  panels are in the flow of the page.
- `bbc-news`, `douban-top250`, `baidu-home` (480), `weibo-login`, `bilibili-login`, `rust-book`, `gitee-login`,
  `pypi-login`: parts of the layout are in the wrong place, or an inline box has a black background.
- `baidu-login`, `csdn-login`, `zhihu-login`, `cnblogs-login`: the form is there. The QR code or the captcha is not,
  because it needs a POST request.

## Root causes

In the order of the number of pages. A page can be in more than one line.

| # | Cause | Pages | Which pages |
|---|---|---|---|
| 1 | Layout and paint (CSS grid, masks of icons, and causes that are not known). From the PNG files only. | 14 | the three Wikipedia pages, mdn-article, bbc-news, douban-top250, baidu-home, weibo-login, bilibili-login, rust-book, gitee-login, pypi-login, osm-login, openwisp-demo-login |
| 2 | Shadow DOM is not implemented (`attachShadow`, `ShadowRoot`) | 4 | github-login, pypi-login, mdn-article, oschina-login |
| 3 | An `iframe` is an empty box, and `contentWindow` is not defined | 4 | qqmail-login, mail163-login, gitee-login, bilibili-home |
| 4 | Each change of the document makes the styles of all elements again; a script that reads the layout in a loop is slow | 2 | zh-wikipedia-article (8.2 s to the load event), sina-news (10.4 s) |
| 5 | `Worker` is not defined | 2 | zhihu-login, osm-login |
| 6 | The decoder for GBK is not implemented | 1 | jd-login |
| 7 | `import.meta.resolve` is not implemented | 1 | discourse-login |
| 8 | React reports that the document is not the document of the server (errors 418 and 423). The cause is not known. | 1 | bbc-news |

Causes that are not in the engine:

- The method: POST is not replayed (23 pages make one; `ustc-login` is broken because of it), requests with
  credentials (3 pages), and a file that the saver did not get (9 pages have a script that did not load).
- Errors of the page that other browsers have too: `csdn-login` (a name without a declaration in strict mode),
  `sina-news` (a string with a wrong escape, and code that needs a file of an advertiser).
- Scripts that examine the browser (`zhihu-login`, `jd-login`, `baidu-login`). Their code is not readable.

## What this run fixed

The first run had 1 crash, 1 load at the time limit, and 20 pages with script errors. The first run had fewer
saved files, so the two runs are not the same test.

| Fix | Pages in the first run |
|---|---|
| The GC freed an image that waited for its `load` event (panic in `heap.rs`) | 1 |
| `PerformanceObserver` and the User Timing entries were not defined | 4 |
| `SVGElement` was not defined, and an SVG element had no `style` and no `dataset` | 4 |
| `style.sheet`, `document.styleSheets`, `CSSStyleSheet`, `insertRule` | 4 |
| The table API (`rows`, `cells`, `insertRow`, and the others) | 2 |
| `HTMLDialogElement`, `:defined`, import maps, `Navigator` | 1 each |
| The cascade tested each element against each rule. It now has an index of the rules. | zh-wikipedia-article: 11.1 s to 3.9 s in the same state of the store |
| `error.stack` counted the column from the start of the line each time. A file of one long line made a page slow. | 1 (baidu-login) |

Two faults were in the runner, not in the engine. `ReplayNetwork` gave the events of a request in the same
`Page::pump`, so a page that asks again after each answer kept one pump busy without an end. The runner did not
move the clock when a page changed in each pump (`people-news`).

Each fix has a test: `crates/gloria/tests/dom_acceptance.rs`, `dom_loading.rs`, `dom_modules.rs`, `style.rs`,
and the unit tests of `bytecode.rs` and `replay.rs`.

## How to run it again

```sh
cargo build --release -p gloria-ref
scripts/acceptance.py save      # downloads the pages that the store does not have
scripts/acceptance.py run       # writes acceptance-pages/_results/
```
