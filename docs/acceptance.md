# Acceptance run with real web pages

2026-12-11, on the tree after commit 6cf17d0 of `main` (CSS grid, incremental style, frames of the same origin,
the old encodings). All numbers come from `scripts/acceptance.py run` (the file `results.tsv` of the run). They
are not estimates.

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
   another browser. The class is thus a judgment, not a measurement. A page with one visible fault (a logo that
   is not there, for example) is "usable with defects".

The limits of the method:

- The saver sends no cookies, no credentials, and no form. It does not log in. A page gets the content that a new
  visitor without cookies gets.
- The saver sends only GET requests. The replay answers a request with another method from the manifest if the
  manifest has its URL. In this run, 24 of the 40 pages make a POST request during the load, and each of these
  requests fails: the manifest does not have its URL.
- The replay adds `Access-Control-Allow-Origin: *` to each answer. A request with credentials fails the CORS check
  (4 pages).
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

The CDN of douban.com answered 418 for the main script of the login page and for the pictures of the films.

## Results

40 pages: 15 Chinese login pages, 9 international login pages, 1 login page of a portal controller (the OpenWISP
demo), 7 Chinese pages, and 8 international pages.

| Class | Pages |
|---|---|
| correct | 10 |
| usable with defects | 23 |
| broken | 7 |
| crash | 0 |

No load ended with a panic. No load ran longer than the hard limit. One load reached the limit of 60 seconds
(`ustc-login` at 480: the page asks again and again for a file that needs POST).
13 pages have one or more script errors that no code handled.

The first report had 14 correct pages. The number is smaller now for two reasons that are not faults of the new
code: the box of a picture that failed now shows a symbol and the `alt` text, so an SVG logo that is not decoded
is visible, and this report counts such a page as "usable with defects".

The columns "Script errors" and "Load ms" give the value at 480 and at 1280. "Load ms" is the real time to the
load event on the machine of the run.

| Page | Kind | URL | Class | Script errors | Load ms | First script error |
|---|---|---|---|---|---|---|
| baidu-login | login-cn | https://passport.baidu.com/v2/?login | usable with defects | 0 / 0 | 1065 / 1004 |  |
| weibo-login | login-cn | https://passport.weibo.com/sso/signin | usable with defects | 0 / 0 | 90 / 120 |  |
| zhihu-login | login-cn | https://www.zhihu.com/signin | usable with defects | 4 / 4 | 1512 / 1545 | Uncaught (in promise) Error: 没有获取到 'idInfo.clientId' |
| bilibili-login | login-cn | https://passport.bilibili.com/login | usable with defects | 2 / 2 | 951 / 936 | Uncaught (in promise) TypeError: The request failed: https://api.bi... |
| douban-login | login-cn | https://accounts.douban.com/passport/login | broken | 0 / 0 | 62 / 63 |  |
| gitee-login | login-cn | https://gitee.com/login | usable with defects | 0 / 0 | 548 / 561 |  |
| csdn-login | login-cn | https://passport.csdn.net/login | usable with defects | 1 / 1 | 535 / 545 | Uncaught ReferenceError: _ref1 is not defined |
| mail163-login | login-cn | https://mail.163.com/ | usable with defects | 0 / 0 | 2163 / 2186 |  |
| qqmail-login | login-cn | https://mail.qq.com/ | broken | 0 / 0 | 135 / 139 |  |
| v2ex-login | login-cn | https://www.v2ex.com/signin | usable with defects | 0 / 0 | 861 / 871 |  |
| oschina-login | login-cn | https://www.oschina.net/home/login | usable with defects | 2 / 2 | 239 / 246 | Uncaught (in promise) TypeError: The request failed: The CORS check... |
| tsinghua-login | login-cn | https://id.tsinghua.edu.cn/ | correct | 0 / 0 | 239 / 275 |  |
| ustc-login | login-cn | https://passport.ustc.edu.cn/login | broken (time limit at 480) | 0 / 0 | 27 / 33 |  |
| jd-login | login-cn | https://passport.jd.com/new/login.aspx | usable with defects | 3 / 3 | 1418 / 1420 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| cnblogs-login | login-cn | https://account.cnblogs.com/signin | usable with defects | 0 / 0 | 952 / 862 |  |
| github-login | login-intl | https://github.com/login | correct | 1 / 1 | 481 / 462 | Uncaught TypeError: Cannot read properties of undefined (reading 'c... |
| wikipedia-login | login-intl | https://en.wikipedia.org/w/index.php?title=Special:UserLogin | usable with defects | 0 / 0 | 670 / 406 |  |
| hn-login | login-intl | https://news.ycombinator.com/login | correct | 0 / 0 | 137 / 147 |  |
| pypi-login | login-intl | https://pypi.org/account/login/ | usable with defects | 2 / 2 | 321 / 332 | Uncaught (in promise) Error: No ad placements found. |
| lobsters-login | login-intl | https://lobste.rs/login | correct | 0 / 0 | 347 / 375 |  |
| sourcehut-login | login-intl | https://meta.sr.ht/login | correct | 0 / 0 | 194 / 178 |  |
| discourse-login | login-intl | https://meta.discourse.org/login | broken | 1 / 1 | 1327 / 1066 | Uncaught TypeError: undefined is not a function |
| osm-login | login-intl | https://www.openstreetmap.org/login | usable with defects | 2 / 2 | 340 / 670 | Uncaught ReferenceError: Worker is not defined |
| bugzilla-login | login-intl | https://bugzilla.mozilla.org/login | usable with defects | 0 / 0 | 197 / 202 |  |
| openwisp-demo-login | portal | https://demo.openwisp.io/admin/login/ | broken | 0 / 0 | 394 / 419 |  |
| baidu-home | page-cn | https://www.baidu.com/ | usable with defects | 0 / 0 | 78 / 63 |  |
| douban-top250 | page-cn | https://movie.douban.com/top250 | usable with defects | 0 / 0 | 967 / 683 |  |
| bilibili-home | page-cn | https://www.bilibili.com/ | broken | 2 / 2 | 44 / 47 | Uncaught (in promise) TypeError: Cannot read properties of null (re... |
| ruanyifeng-blog | page-cn | https://www.ruanyifeng.com/blog/ | correct | 0 / 0 | 331 / 421 |  |
| sina-news | page-cn | https://news.sina.com.cn/ | usable with defects | 7 / 7 | 3921 / 3843 | Uncaught Error: TypeError: undefined is not a function |
| people-news | page-cn | http://www.people.com.cn/ | correct | 0 / 0 | 846 / 843 |  |
| zh-wikipedia-article | page-cn | https://zh.wikipedia.org/wiki/%E7%BD%91%E9%A1%B5%E6%B5%8F%E8%A7%88%E5%99%A8 | usable with defects | 0 / 0 | 3659 / 4195 |  |
| hn | page-intl | https://news.ycombinator.com/ | usable with defects | 0 / 0 | 351 / 346 |  |
| wikipedia-article | page-intl | https://en.wikipedia.org/wiki/Web_browser | usable with defects | 0 / 0 | 948 / 1056 |  |
| mdn-article | page-intl | https://developer.mozilla.org/en-US/docs/Web/HTML/Element/input | usable with defects | 2 / 2 | 2338 / 2165 | Uncaught TypeError: undefined is not a function |
| rust-book | page-intl | https://doc.rust-lang.org/book/ch01-00-getting-started.html | correct | 0 / 0 | 300 / 342 |  |
| rust-blog | page-intl | https://blog.rust-lang.org/ | correct | 0 / 0 | 183 / 179 |  |
| bbc-news | page-intl | https://www.bbc.com/news | broken | 2 / 2 | 2989 / 3017 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| danluu-blog | page-intl | https://danluu.com/ | correct | 0 / 0 | 79 / 90 |  |
| python-docs | page-intl | https://docs.python.org/3/tutorial/introduction.html | usable with defects | 0 / 0 | 245 / 331 |  |

### The pages whose class comes from the replay, not from the engine

- `ustc-login` (broken): the page needs the answer of a POST request before it shows its form.
- `douban-login` (broken): the saver did not get the main script (418).
- `bilibili-home` (broken): the scripts need requests with credentials, which the replay cannot answer, and a
  frame of another origin.
- `baidu-login`, `csdn-login`, `zhihu-login`, `cnblogs-login`, `bilibili-login` (usable with defects): the form is
  there. A QR code or a captcha is not, because it needs a POST request. `cnblogs-login` shows the error text
  of its captcha script.
- `douban-top250` (usable with defects): the saver did not get the pictures (418). The gap above the search
  field has no known cause.

With the answers of the POST requests, these pages could have another class. The rule "answer a POST from the
manifest" changed no class in this run, because the manifest has no URL of a POST request.

### What the PNG files show for the other pages that are not correct

- `bbc-news` (broken): the text of the first articles is on one line and goes out of the page. The pictures are
  WebP (140 files), which the engine does not decode. The box of a picture that failed has its `alt` text, and
  the layout dump shows that this box is 1603 px wide in a column of 932 px: the text does not wrap, and the
  grid track gets its width. In the run before the rebase, a failed picture had no text, and the page was
  "usable with defects".
- `discourse-login` (broken): the page shows its text for a browser that it does not support.
  `import.meta.resolve` is not implemented.
- `qqmail-login` (broken), `mail163-login`: the login form is in a frame of another origin, which stays empty.
- `openwisp-demo-login` (broken): the dark layer of a consent dialog (the cookieconsent library) covers the page,
  and the dialog is not there. Checked: the layout dump has the layer `#cc--main` with the size of the viewport,
  and its child `#cc_div` has no box inside; the rules that show the dialog are `visibility: visible !important`
  on an element in a `position: fixed` parent with `visibility: hidden` and a transition of `visibility`.
  The cause is not known. The logo is an SVG picture.
- The three Wikipedia pages, `mdn-article`: black squares are in the place of the icons. The icons are a
  `background-color` with `mask-image` (365 and 56 uses in the sheets), and `mask-image` is not implemented.
  The logo is an SVG picture. `mdn-article` at 480: a grid column has the width of one letter, so the title is
  one letter for each line; the cause is not known (checked: only the PNG).
- `hn`, `python-docs`, `oschina-login`, `osm-login`, `pypi-login`, `v2ex-login`: a logo or an icon is an SVG
  picture, which the engine does not decode. The page shows the box of a failed picture.
- `bugzilla-login`, `gitee-login`, `pypi-login`: the icons are letters of a font of the page (`@font-face`), which
  the engine does not load. `bugzilla-login` shows the names of the icons (`menu`, `search`) on top of the header.
- `weibo-login`: each tab of the form has the width of one character, so its text is vertical. Checked: the
  layout dump (the tab is a flex item of 16 px in a flex container of 352 px), and the sheet has no `writing-mode`.
  The cause is not known.
- `baidu-home` at 480: the logo is not there, and the search field starts in the middle. At 1280 the page is
  correct. The cause is not known (checked: only the PNG).
- `jd-login` at 1280: the names of the other login methods are vertical below the form. The cause is not known
  (checked: only the PNG).
- `bilibili-login`: the QR code is on top of the text next to it. The cause is not known (checked: only the PNG).
- `sina-news`: some blocks of the page are empty. The page has 7 script errors. Some are errors of the page that
  other browsers have too, and some come from the scripts of advertisers that did not load.

## Root causes

In the order of the number of pages. A page can be in more than one line.

| # | Cause | Pages | Which pages |
|---|---|---|---|
| 1 | SVG pictures are not decoded (`img` and `background-image`) | 11 | the three Wikipedia pages, hn, python-docs, oschina-login, osm-login, pypi-login, v2ex-login, discourse-login, openwisp-demo-login |
| 2 | A frame of another origin stays empty (`PageEvent::FrameBlocked`) | 9 | qqmail-login and mail163-login (the login form); bilibili-home; bbc-news, bilibili-login, douban-top250, gitee-login, sina-news, v2ex-login (frames of advertisers and of other services) |
| 3 | Layout faults without a known cause | 6 | weibo-login, baidu-home, jd-login, bilibili-login, mdn-article (480), openwisp-demo-login |
| 4 | `mask-image` is not implemented | 4 | the three Wikipedia pages, mdn-article |
| 5 | Shadow DOM is not implemented (`attachShadow`, `ShadowRoot`) | 4 | github-login, pypi-login, mdn-article, oschina-login |
| 6 | The fonts of a page are not loaded (`@font-face`) | 3 | bugzilla-login, gitee-login, pypi-login |
| 7 | `Worker` is not defined | 2 | zhihu-login, osm-login |
| 8 | WebP pictures are not decoded; the `alt` text of a failed picture makes a grid track too wide | 1 | bbc-news |
| 9 | `import.meta.resolve` is not implemented | 1 | discourse-login |

The pages of line 1 come from the PNG files and from the content types in the manifests. The pages of line 2
come from the console lines of the run. Line 5: three pages come from the source text at the position of the
error, and `oschina-login` names `ShadowRoot` in its error.

The causes of the first report that `main` now implements: CSS grid, frames of the same origin (the QR code of
`baidu-login` is in one), and the decoder for GBK (`jd-login` is readable).

The time to the load event of the two slow pages of the first report, at 480:

| Page | Before the rebase (all styles for each change) | After the rebase (incremental style) |
|---|---|---|
| zh-wikipedia-article | 8224 ms | 3659 ms |
| sina-news | 10395 ms | 3921 ms |

The branch had an index of the rules for the cascade. `main` has the same index (`RuleSet`, with a filter for
the ancestors), so the rebase dropped the index of the branch. A time "with and without the index of the branch
on `main`" does not exist: the two do the same work.

Causes that are not in the engine:

- The replay: POST (24 pages make one), requests with credentials (4 pages), and files that the saver did not get.
- Errors of the page that other browsers have too: `csdn-login` (a name without a declaration in strict mode),
  `sina-news` (a string with a wrong escape, and code that needs a file of an advertiser).
- Scripts that examine the browser (`zhihu-login`, `jd-login`, `baidu-login`). Their code is not readable.

## What this work fixed

The first run (before any fix, with fewer saved files) had 1 crash, 1 load at the time limit, and 20 pages with
script errors.

| Fix | Pages in the first run |
|---|---|
| The GC freed an image that waited for its `load` event (panic in `heap.rs`) | 1 |
| `PerformanceObserver` and the User Timing entries were not defined | 4 |
| `SVGElement` was not defined, and an SVG element had no `style` and no `dataset` | 4 |
| `style.sheet`, `document.styleSheets`, `CSSStyleSheet`, `insertRule` | 4 |
| The table API (`rows`, `cells`, `insertRow`, and the others) | 2 |
| `HTMLDialogElement`, `:defined`, import maps, `Navigator` | 1 each |
| `link.disabled` did not take the sheet away (`rust-book` had the colors of all its themes) | 1 |
| `error.stack` counted the column from the start of the line each time. A file of one long line made a page slow. | 1 (baidu-login) |

Two faults were in the runner, not in the engine. `ReplayNetwork` gave the events of a request in the same
`Page::pump`, so a page that asks again after each answer kept one pump busy without an end. The runner did not
move the clock when a page changed in each pump (`people-news`).

Each fix has a test: `crates/gloria/tests/dom_acceptance.rs`, `dom_loading.rs`, `dom_modules.rs`, `style.rs`,
and the unit tests of `bytecode.rs` and `replay.rs`. `dom_acceptance.rs` calls `Page::check_incremental` after
the new kinds of changes.

## How to run it again

```sh
cargo build --release -p gloria-ref
scripts/acceptance.py save      # downloads the pages that the store does not have
scripts/acceptance.py run       # writes acceptance-pages/_results/
```
