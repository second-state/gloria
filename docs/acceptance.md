# Acceptance run with real web pages

2026-12-11, on commit 7be99ed of `main`. This tree has the corrections of the layout defects, SVG images, and
`mask-image`. All numbers come from one run of `scripts/acceptance.py run` on this tree (the file `results.tsv`
of the run). They are not estimates.

The runs before this one were on trees that had only a part of this work. The sections "What this work fixed" and
"The run with SVG images" at the end are the record of those runs. Their numbers are not the numbers of this tree.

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
| correct | 13 |
| usable with defects | 22 |
| broken | 5 |
| crash | 0 |

No load ended with a panic. No load reached the limit of 60 seconds. Each load had its load event.
13 pages have one or more script errors that no code handled.

The class of a page comes from the two PNG files of this run. A reader looked at all 80 files. This reader was
stricter than the reader of the runs before: `python-docs`, `lobsters-login`, and `tsinghua-login` have a small
fault that the runs before did not record, so the count of correct pages is not comparable with the count of the
run before (14). No one compared the old and the new PNG files of these three pages.

The columns "Script errors" and "Load ms" give the value at 480 and at 1280. "Load ms" is the real time to the
load event on the machine of the run.

| Page | Kind | URL | Class | Script errors | Load ms | First script error |
|---|---|---|---|---|---|---|
| baidu-login | login-cn | https://passport.baidu.com/v2/?login | usable with defects | 0 / 0 | 734 / 718 |  |
| weibo-login | login-cn | https://passport.weibo.com/sso/signin | usable with defects | 0 / 0 | 59 / 53 |  |
| zhihu-login | login-cn | https://www.zhihu.com/signin | usable with defects | 4 / 4 | 1421 / 1416 | Uncaught (in promise) Error: 没有获取到 'idInfo.clientId' |
| bilibili-login | login-cn | https://passport.bilibili.com/login | usable with defects | 2 / 2 | 870 / 877 | Uncaught (in promise) TypeError: The request failed: https://api.bi... |
| douban-login | login-cn | https://accounts.douban.com/passport/login | broken | 0 / 0 | 29 / 27 |  |
| gitee-login | login-cn | https://gitee.com/login | usable with defects | 0 / 0 | 479 / 434 |  |
| csdn-login | login-cn | https://passport.csdn.net/login | usable with defects | 1 / 1 | 310 / 311 | Uncaught ReferenceError: _ref1 is not defined |
| mail163-login | login-cn | https://mail.163.com/ | usable with defects | 0 / 0 | 1812 / 1798 |  |
| qqmail-login | login-cn | https://mail.qq.com/ | broken | 0 / 0 | 77 / 75 |  |
| v2ex-login | login-cn | https://www.v2ex.com/signin | correct | 0 / 0 | 394 / 389 |  |
| oschina-login | login-cn | https://www.oschina.net/home/login | usable with defects | 2 / 2 | 164 / 164 | Uncaught (in promise) TypeError: The request failed: The CORS check... |
| tsinghua-login | login-cn | https://id.tsinghua.edu.cn/ | usable with defects | 0 / 0 | 111 / 124 |  |
| ustc-login | login-cn | https://passport.ustc.edu.cn/login | broken | 0 / 0 | 26 / 26 |  |
| jd-login | login-cn | https://passport.jd.com/new/login.aspx | usable with defects | 3 / 3 | 1111 / 1056 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| cnblogs-login | login-cn | https://account.cnblogs.com/signin | usable with defects | 0 / 0 | 581 / 573 |  |
| github-login | login-intl | https://github.com/login | correct | 1 / 1 | 352 / 347 | Uncaught TypeError: Cannot read properties of undefined (reading 'c... |
| wikipedia-login | login-intl | https://en.wikipedia.org/w/index.php?title=Special:UserLogin | correct | 0 / 0 | 224 / 191 |  |
| hn-login | login-intl | https://news.ycombinator.com/login | correct | 0 / 0 | 41 / 42 |  |
| pypi-login | login-intl | https://pypi.org/account/login/ | usable with defects | 2 / 2 | 146 / 116 | Uncaught (in promise) Error: No ad placements found. |
| lobsters-login | login-intl | https://lobste.rs/login | usable with defects | 0 / 0 | 74 / 87 |  |
| sourcehut-login | login-intl | https://meta.sr.ht/login | correct | 0 / 0 | 49 / 50 |  |
| discourse-login | login-intl | https://meta.discourse.org/login | broken | 1 / 1 | 839 / 801 | Uncaught TypeError: undefined is not a function |
| osm-login | login-intl | https://www.openstreetmap.org/login | usable with defects | 2 / 2 | 201 / 203 | Uncaught ReferenceError: Worker is not defined |
| bugzilla-login | login-intl | https://bugzilla.mozilla.org/login | usable with defects | 0 / 0 | 93 / 88 |  |
| openwisp-demo-login | portal | https://demo.openwisp.io/admin/login/ | usable with defects | 0 / 0 | 149 / 156 |  |
| baidu-home | page-cn | https://www.baidu.com/ | correct | 0 / 0 | 31 / 26 |  |
| douban-top250 | page-cn | https://movie.douban.com/top250 | usable with defects | 0 / 0 | 444 / 431 |  |
| bilibili-home | page-cn | https://www.bilibili.com/ | broken | 2 / 2 | 46 / 45 | Uncaught (in promise) TypeError: Cannot read properties of null (re... |
| ruanyifeng-blog | page-cn | https://www.ruanyifeng.com/blog/ | correct | 0 / 0 | 140 / 145 |  |
| sina-news | page-cn | https://news.sina.com.cn/ | usable with defects | 7 / 7 | 3486 / 3279 | Uncaught Error: TypeError: undefined is not a function |
| people-news | page-cn | http://www.people.com.cn/ | correct | 0 / 0 | 545 / 503 |  |
| zh-wikipedia-article | page-cn | https://zh.wikipedia.org/wiki/%E7%BD%91%E9%A1%B5%E6%B5%8F%E8%A7%88%E5%99%A8 | correct | 0 / 0 | 3232 / 3593 |  |
| hn | page-intl | https://news.ycombinator.com/ | correct | 0 / 0 | 96 / 89 |  |
| wikipedia-article | page-intl | https://en.wikipedia.org/wiki/Web_browser | usable with defects | 0 / 0 | 629 / 745 |  |
| mdn-article | page-intl | https://developer.mozilla.org/en-US/docs/Web/HTML/Element/input | usable with defects | 2 / 2 | 1668 / 1785 | Uncaught TypeError: undefined is not a function |
| rust-book | page-intl | https://doc.rust-lang.org/book/ch01-00-getting-started.html | correct | 0 / 0 | 111 / 106 |  |
| rust-blog | page-intl | https://blog.rust-lang.org/ | correct | 0 / 0 | 77 / 73 |  |
| bbc-news | page-intl | https://www.bbc.com/news | usable with defects | 2 / 2 | 2685 / 2816 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| danluu-blog | page-intl | https://danluu.com/ | correct | 0 / 0 | 45 / 45 |  |
| python-docs | page-intl | https://docs.python.org/3/tutorial/introduction.html | usable with defects | 0 / 0 | 123 / 167 |  |

### The pages whose class comes from the replay, not from the engine

- `ustc-login` (broken): the page needs the answer of a POST request before it shows its form. The two PNG files
  are empty.
- `douban-login` (broken): the saver did not get the main script (418).
- `bilibili-home` (broken): the scripts need requests with credentials, which the replay cannot answer, and a
  frame of another origin.
- `wikipedia-login` (correct): the saved page is the page "Login error" of the site, because the saver has no
  cookies. It has no form. The PNG files show this page without a visible fault.
- `baidu-login`, `csdn-login`, `zhihu-login`, `cnblogs-login`, `weibo-login` (usable with defects): the form is
  there. A QR code or a captcha is not, because it needs a POST request. `cnblogs-login` shows the error text
  of its captcha script on top of the fields.
- `douban-top250` (usable with defects): the saver did not get the pictures (418). Each picture is a box with the
  icon of a broken image and its `alt` text.

With the answers of the POST requests, these pages could have another class. The manifest has no URL of a POST
request, so the rule "answer a POST from the manifest" changed no class.

### What the PNG files show for the other pages that are not correct

Each line says what the reader saw. "The cause is not known" means: no one examined the layout dump.

- `bbc-news`: the pictures are WebP (140 files), which the engine does not decode. The box of a picture that
  failed has its `alt` text. The lines of that text are on top of each other in the small boxes, and the red
  heading "NEWS" touches the `alt` text of the main picture. The headlines and the navigation are readable. At
  1280 the main headline is in a narrow column at the left of an empty picture area.
- `discourse-login` (broken): the page shows its text for a browser that it does not support.
  `import.meta.resolve` is not implemented (checked: the source text at the position of the error).
- `qqmail-login` (broken), `mail163-login`: the login form is in a frame of another origin, which stays empty.
  `mail163-login` shows its QR code panel; the QR code is larger than the layer on top of it.
- `openwisp-demo-login`: the consent dialog shows on its dark layer at the two widths. At 480, a strip of 15 px at
  the left edge is not below the dark layer. The cause is not known.
- `wikipedia-article` at 1280: the page has a horizontal scroll bar, and nothing in the first viewport is wider
  than the viewport. The cause is not known. At 480 the page has no visible fault.
- `mdn-article`: the section "Try it" has its heading and no content (the example is a custom element with a
  shadow tree). The icons of the browsers have gaps of different widths, and the line "Baseline" starts with a
  list marker; the script of that line fails with `HTMLDetailsElement is not defined`. At 480 the page has a
  horizontal scroll bar.
- `oschina-login`: the logo is a WebP picture: the page shows the icon of a broken image and the `alt` text.
- `osm-login`: two small boxes have a letter in the place of an icon. The cause is not known.
- `pypi-login`: at 1280 the search field of the header is a box of 37 px, and its placeholder and its icon are on
  top of each other. The cause is not known. The logo of the header shows.
- `bugzilla-login`, `gitee-login`, `pypi-login`, `tsinghua-login`: the icons are letters of a font of the page
  (`@font-face`), which the engine does not load. `bugzilla-login` shows the names of the icons (`menu`,
  `search`) on top of the header. `tsinghua-login` has small marks in the header at 1280.
- `gitee-login`, `jd-login` at 1280: the page has a horizontal scroll bar. The cause is not known.
- `baidu-login` at 1280: a picture of a phone is on top of the title of the panel and of the edge of the QR code.
  The cause is not known.
- `zhihu-login` at 480: the card is cut at the left edge. The cause is not known.
- `bilibili-login`: the QR code is on top of the text next to it. The script draws the code on a `canvas`
  element. `getContext('2d')` gives no context, so the script makes a table, and it gives the table a margin
  that it calculates from a width of zero.
- `sina-news`: a block of the page is an empty box, and at 1280 the controls of the search are below the search
  field. The page has 7 script errors. Some are errors of the page that other browsers have too, and some come
  from the scripts of advertisers that did not load.
- `python-docs` at 1280: the list of languages is 258 px wide, and the controls at the right of the header are in
  a second row on top of the rule. The cause is not known.
- `lobsters-login` at 480: the two fields go past the right edge of the viewport. The cause is not known.

## Root causes

In the order of the number of pages. A page can be in more than one line.

| # | Cause | Pages | Which pages |
|---|---|---|---|
| 1 | Layout faults without a known cause | 14 | baidu-login, bbc-news, gitee-login, jd-login, lobsters-login (480), mail163-login, mdn-article (480), openwisp-demo-login (480), osm-login, pypi-login, python-docs, sina-news, wikipedia-article, zhihu-login (480) |
| 2 | A frame of another origin stays empty (`PageEvent::FrameBlocked`) | 9 | qqmail-login and mail163-login (the login form); bilibili-home; bbc-news, bilibili-login, douban-top250, gitee-login, sina-news, v2ex-login (frames of advertisers and of other services) |
| 3 | Shadow DOM is not implemented (`attachShadow`, `ShadowRoot`) | 4 | github-login, pypi-login, mdn-article, oschina-login |
| 4 | The fonts of a page are not loaded (`@font-face`) | 4 | bugzilla-login, gitee-login, pypi-login, tsinghua-login |
| 5 | `Worker` is not defined | 2 | zhihu-login, osm-login |
| 6 | WebP pictures are not decoded | 2 | bbc-news, oschina-login (the logo) |
| 7 | `import.meta.resolve` is not implemented | 1 | discourse-login |
| 8 | `canvas` has no 2D context | 1 | bilibili-login |
| 9 | `HTMLDetailsElement` is not defined | 1 | mdn-article |

Line 2 comes from the lines `frame-blocked` of the run. Line 3: for `github-login`, `mdn-article`, and
`pypi-login`, the source text at the position of the first script error calls `attachShadow`; the error of
`oschina-login` names `ShadowRoot`. Only `mdn-article` has a visible fault from it (the section "Try it").
`github-login` is correct in the PNG files: the error stops a script, and the form is there.
Line 5 and line 7 come from the text of the errors.

Three causes of the document before are not in the table now. The corrections of the layout took them away:
"a picture with `max-width: 100%` in a float without a width has the width 0" (`pypi-login`), the narrow boxes of
the pictures of the two Wikipedia pages at 480, and the dark layer without a dialog of `openwisp-demo-login`.
`zh-wikipedia-article` and `baidu-home` are correct now, and `bbc-news` and `openwisp-demo-login` are usable with
defects (they were broken).

The time to the load event of the two slow pages, at 480: `zh-wikipedia-article` 3232 ms, `sina-news` 3486 ms.

Causes that are not in the engine:

- The replay: POST (24 pages make one), requests that fail the CORS check of the replay (4 pages), and files that
  the saver did not get.
- Errors of the page that other browsers have too: `csdn-login` (a name without a declaration in strict mode),
  `sina-news` (a string with a wrong escape, and code that needs a file of an advertiser).
- Scripts that examine the browser (`zhihu-login`, `jd-login`, `baidu-login`). Their code is not readable.

## What this work fixed

This section and the next one are the record of the runs before this one.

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

## The run with SVG images

The engine now draws SVG itself (`docs/browser-design.md`, section 6, "SVG"), and `mask-image` shows a background
color in the shape of an SVG file. The second run used the same saved pages. The comparison of the two files
`results.tsv` gives:

- No load has another result for the load event, the time limit, or the number of script errors.
- 51 of the 80 PNG files are different.
- 5 loads have more requests that the manifest does not have (19 lines for 17 URLs). Each of them is an SVG file
  of a `mask-image` that the engine did not ask for before. These icons show nothing. `scripts/acceptance.py more`
  downloads them; this run did not use the network.

SVG pictures were the cause of a visible fault on 11 pages. The SVG pictures of all 11 pages draw now (checked: the
PNG files of each page at one width or at two):

| Page | What shows now | Class |
|---|---|---|
| wikipedia-login | The logo, and the icons (`mask-image`) | correct (was: usable with defects) |
| hn | The logo and the vote arrows | correct (was: usable with defects) |
| python-docs | The logo | correct (was: usable with defects) |
| v2ex-login | The logo, and the icons of the other login methods | correct (was: usable with defects) |
| wikipedia-article, zh-wikipedia-article | The logo, and the icons (`mask-image`). A layout fault at 480 is left. | usable with defects |
| osm-login | The picture of the globe with its gradients, and the logos of the login services | usable with defects |
| pypi-login | The logo of the footer. The logo of the header has the width 0 (a layout fault). | usable with defects |
| oschina-login | The icons of the login services. The logo is WebP. | usable with defects |
| discourse-login | The logo. The page still shows its text for a browser that it does not support. | broken |
| openwisp-demo-login | The logo. The dark layer still covers the page. | broken |

`mask-image` was the cause of black squares on 4 pages (the three Wikipedia pages and `mdn-article`). No page has
a black square now. `mdn-article` also shows the icons of the browsers, which are SVG files with gradients.

The PNG files of other pages are different too. The new PNG files of `github-login`, `lobsters-login`,
`sourcehut-login`, `rust-blog`, `gitee-login`, and `zhihu-login` show a logo, and the one of `rust-book` shows its
icons (checked: only the new PNG files at 1280). These pages keep their class.

Not checked: no one compared a drawing with the picture of another browser. Text in an SVG picture does not show
(the engine does not draw it); no page of the run has a visible gap from this, as far as the PNG files show.

## How to run it again

```sh
cargo build --release -p gloria-ref
scripts/acceptance.py save      # downloads the pages that the store does not have
scripts/acceptance.py run       # writes acceptance-pages/_results/
```

## The layout defects that this run no longer has

Each line has a small page in `crates/gloria/tests/pages/` or a test.

| Page | Cause | Test |
|---|---|---|
| bbc-news | `min-width: fit-content` was the max-content width | `fit-content-limits` |
| bbc-news (480) | a child of `display: contents` in a grid was not a grid item | `contents-items` |
| weibo-login, jd-login | an inline block had its min-content width in the max-content width of its line | `inline-block-intrinsic` |
| mdn-article (480) | a media query with `calc()` did not parse | `tests/style.rs` |
| openwisp-demo-login | `clear` on `br`; a fixed box in a fixed box; floats in the measure pass of a flex item | `br-clear`, `fixed-in-fixed` |
| the Wikipedia pages | a picture with `max-width: 100%` made the table around it as narrow as one letter | `image-max-width-percent` |

`baidu-home` at 480 was not a defect: the page has a width of 1250 px, and the viewport shows its left part.
