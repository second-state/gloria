# Acceptance run with real web pages

2026-12-11, on the tree that adds frames of another origin to commit 5d89134 of `main`. All numbers come from
one run of `scripts/acceptance.py run` on this tree (the file `results.tsv` of the run), and from a second run
of two pages after the saver got the documents of their frames. They are not estimates. The section "The run
with frames of another origin" compares this run with a run of the binary of commit 5d89134 on the same day.
The section "The run with shadow trees" is the record of the run before.

The runs before these were on trees that had only a part of the work. The sections "What this work fixed" and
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
| usable with defects | 23 |
| broken | 4 |
| crash | 0 |

No load ended with a panic. Each load had its load event. One load reached the limit of 60 seconds after its load
event: `ustc-login` at 480 (see "The run with shadow trees").
13 pages have one or more script errors that no code handled.

The class of a page comes from its two PNG files. A reader looked at all 80 files of the run on commit 7be99ed.
In the run with shadow trees, 74 of the 80 files were the same as in that run, byte for byte; the reader looked
at the 6 files that were different, and no class changed. In this run, 78 of the 80 files are the same as the
files of the binary of commit 5d89134; the 2 other files are the files of `qqmail-login`, and its class changed
(see "The run with frames of another origin"). This reader was
stricter than the reader of the runs before: `python-docs`, `lobsters-login`, and `tsinghua-login` have a small
fault that the runs before did not record, so the count of correct pages is not comparable with the count of the
run before (14). No one compared the old and the new PNG files of these three pages.

The columns "Script errors" and "Load ms" give the value at 480 and at 1280. "Load ms" is the real time to the
load event on the machine of the run.

| Page | Kind | URL | Class | Script errors | Load ms | First script error |
|---|---|---|---|---|---|---|
| baidu-login | login-cn | https://passport.baidu.com/v2/?login | usable with defects | 0 / 0 | 732 / 711 |  |
| weibo-login | login-cn | https://passport.weibo.com/sso/signin | usable with defects | 0 / 0 | 60 / 57 |  |
| zhihu-login | login-cn | https://www.zhihu.com/signin | usable with defects | 4 / 4 | 3027 / 3081 | Uncaught (in promise) Error: 没有获取到 `idInfo.clientId` |
| bilibili-login | login-cn | https://passport.bilibili.com/login | usable with defects | 2 / 2 | 927 / 911 | Uncaught (in promise) TypeError: The request failed: https://api.bi... |
| douban-login | login-cn | https://accounts.douban.com/passport/login | broken | 0 / 0 | 31 / 30 |  |
| gitee-login | login-cn | https://gitee.com/login | usable with defects | 0 / 0 | 485 / 418 |  |
| csdn-login | login-cn | https://passport.csdn.net/login | usable with defects | 1 / 1 | 322 / 315 | Uncaught ReferenceError: _ref1 is not defined |
| mail163-login | login-cn | https://mail.163.com/ | usable with defects | 1 / 1 | 578 / 612 | Uncaught TypeError: Cannot read properties of undefined (reading 'p... |
| qqmail-login | login-cn | https://mail.qq.com/ | usable with defects | 1 / 1 | 150 / 153 | Uncaught TypeError: Cannot read properties of undefined or null |
| v2ex-login | login-cn | https://www.v2ex.com/signin | correct | 0 / 0 | 402 / 397 |  |
| oschina-login | login-cn | https://www.oschina.net/home/login | usable with defects | 1 / 1 | 170 / 160 | Uncaught (in promise) TypeError: The request failed: The CORS check... |
| tsinghua-login | login-cn | https://id.tsinghua.edu.cn/ | usable with defects | 0 / 0 | 120 / 132 |  |
| ustc-login | login-cn | https://passport.ustc.edu.cn/login | broken | 0 / 0 | 29 / 28 |  |
| jd-login | login-cn | https://passport.jd.com/new/login.aspx | usable with defects | 3 / 3 | 1114 / 1110 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| cnblogs-login | login-cn | https://account.cnblogs.com/signin | usable with defects | 0 / 0 | 577 / 580 |  |
| github-login | login-intl | https://github.com/login | correct | 0 / 0 | 351 / 341 |  |
| wikipedia-login | login-intl | https://en.wikipedia.org/w/index.php?title=Special:UserLogin | correct | 0 / 0 | 215 / 192 |  |
| hn-login | login-intl | https://news.ycombinator.com/login | correct | 0 / 0 | 42 / 43 |  |
| pypi-login | login-intl | https://pypi.org/account/login/ | usable with defects | 1 / 1 | 153 / 136 | Uncaught (in promise) Error: No ad placements found. |
| lobsters-login | login-intl | https://lobste.rs/login | usable with defects | 0 / 0 | 73 / 75 |  |
| sourcehut-login | login-intl | https://meta.sr.ht/login | correct | 0 / 0 | 53 / 50 |  |
| discourse-login | login-intl | https://meta.discourse.org/login | broken | 1 / 1 | 841 / 831 | Uncaught TypeError: undefined is not a function |
| osm-login | login-intl | https://www.openstreetmap.org/login | usable with defects | 2 / 2 | 203 / 212 | Uncaught ReferenceError: Worker is not defined |
| bugzilla-login | login-intl | https://bugzilla.mozilla.org/login | usable with defects | 0 / 0 | 97 / 94 |  |
| openwisp-demo-login | portal | https://demo.openwisp.io/admin/login/ | usable with defects | 0 / 0 | 165 / 157 |  |
| baidu-home | page-cn | https://www.baidu.com/ | correct | 0 / 0 | 29 / 30 |  |
| douban-top250 | page-cn | https://movie.douban.com/top250 | usable with defects | 0 / 0 | 456 / 452 |  |
| bilibili-home | page-cn | https://www.bilibili.com/ | broken | 2 / 2 | 59 / 56 | Uncaught (in promise) undefined |
| ruanyifeng-blog | page-cn | https://www.ruanyifeng.com/blog/ | correct | 0 / 0 | 146 / 148 |  |
| sina-news | page-cn | https://news.sina.com.cn/ | usable with defects | 7 / 7 | 3638 / 3367 | Uncaught Error: TypeError: undefined is not a function |
| people-news | page-cn | http://www.people.com.cn/ | correct | 0 / 0 | 558 / 520 |  |
| zh-wikipedia-article | page-cn | https://zh.wikipedia.org/wiki/%E7%BD%91%E9%A1%B5%E6%B5%8F%E8%A7%88%E5%99%A8 | correct | 0 / 0 | 3199 / 3614 |  |
| hn | page-intl | https://news.ycombinator.com/ | correct | 0 / 0 | 103 / 95 |  |
| wikipedia-article | page-intl | https://en.wikipedia.org/wiki/Web_browser | usable with defects | 0 / 0 | 613 / 753 |  |
| mdn-article | page-intl | https://developer.mozilla.org/en-US/docs/Web/HTML/Element/input | usable with defects | 0 / 0 | 2654 / 2694 |  |
| rust-book | page-intl | https://doc.rust-lang.org/book/ch01-00-getting-started.html | correct | 0 / 0 | 105 / 114 |  |
| rust-blog | page-intl | https://blog.rust-lang.org/ | correct | 0 / 0 | 82 / 79 |  |
| bbc-news | page-intl | https://www.bbc.com/news | usable with defects | 2 / 2 | 2796 / 2831 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| danluu-blog | page-intl | https://danluu.com/ | correct | 0 / 0 | 48 / 45 |  |
| python-docs | page-intl | https://docs.python.org/3/tutorial/introduction.html | usable with defects | 0 / 0 | 128 / 166 |  |

### The pages whose class comes from the replay, not from the engine

- `ustc-login` (broken): the page needs the answer of a POST request before it shows its form. The two PNG files
  are empty.
- `douban-login` (broken): the saver did not get the main script (418).
- `bilibili-home` (broken): the scripts need requests with credentials, which the replay cannot answer, and
  the document of a frame of another origin, which the saved page does not have.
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
- `mdn-article`: the section "Try it" has its heading, its tabs, and the button "Reset"; the editors and the
  output are empty. The field "Filter" of the sidebar has no border and no background, and the list shows
  through it: the colors of the page come from custom properties that the engine computes wrongly (root cause
  8). The icons of the browsers have gaps of different widths, and the line "Baseline" starts with a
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
| 3 | The fonts of a page are not loaded (`@font-face`) | 4 | bugzilla-login, gitee-login, pypi-login, tsinghua-login |
| 4 | `Worker` is not defined | 2 | zhihu-login, osm-login |
| 5 | WebP pictures are not decoded | 2 | bbc-news, oschina-login (the logo) |
| 6 | `import.meta.resolve` is not implemented | 1 | discourse-login |
| 7 | `canvas` has no 2D context | 1 | bilibili-login |
| 8 | A custom property with the value `initial` is not the guaranteed-invalid value | 1 | mdn-article |
| 9 | `HTMLDetailsElement` is not defined | 1 | mdn-article |
| 10 | `iframe.sandbox` is not defined | 1 | mdn-article |

Line 2 comes from the lines `frame-blocked` of the run. Line 4 and line 6 come from the text of the errors.
Line 8: the page has the `light-dark()` polyfill of csstools, which sets a custom property to `initial` to make
`var()` take its fallback. The engine keeps the word `initial` as the value, so `--color-border-primary` computes
to `initial #51565d` and the colors that use it are not valid (checked with `--eval` on the saved page and with a
page of three rules). Line 10: the source text at the position of the one script error of the page reads
`iframe.sandbox.toString()`. Lines 8 and 10 were in the run on commit 7be99ed too: the missing shadow trees hid
them. "Shadow DOM is not implemented" was line 3 of that run, with 4 pages; it is not a cause now.

Three causes of the document before are not in the table now. The corrections of the layout took them away:
"a picture with `max-width: 100%` in a float without a width has the width 0" (`pypi-login`), the narrow boxes of
the pictures of the two Wikipedia pages at 480, and the dark layer without a dialog of `openwisp-demo-login`.
`zh-wikipedia-article` and `baidu-home` are correct now, and `bbc-news` and `openwisp-demo-login` are usable with
defects (they were broken).

The time to the load event of the two slow pages, at 480: `zh-wikipedia-article` 3217 ms, `sina-news` 3346 ms.

Causes that are not in the engine:

- The replay: POST (24 pages make one), requests that fail the CORS check of the replay (4 pages), and files that
  the saver did not get.
- Errors of the page that other browsers have too: `csdn-login` (a name without a declaration in strict mode),
  `sina-news` (a string with a wrong escape, and code that needs a file of an advertiser).
- Scripts that examine the browser (`zhihu-login`, `jd-login`, `baidu-login`). Their code is not readable.

## The run with frames of another origin

The baseline is a run of the binary of commit 5d89134 on the same day and the same saved pages: 13 pages
correct, 22 usable with defects, 5 broken, no crash, and 12 pages with script errors.

A frame of another origin was an empty box in the baseline (`frame-blocked` in the record). In this run, no
page has a `frame-blocked` record: the baseline had 20 at 1280 on 9 pages (`bbc-news`, `bilibili-home`,
`bilibili-login`, `douban-top250`, `gitee-login`, `mail163-login`, `qqmail-login`, `sina-news`, `v2ex-login`).
The page now asks for the document of each such frame. The saved pages did not have these documents, because
the engine of the saver never asked for them. Thus, in the first run, each of these frames shows the error page
of the replay, and 78 of the 80 PNG files are the same as in the baseline.

For the two mail pages, `scripts/acceptance.py more qqmail-login mail163-login` downloaded the documents of the
frames and their files (GET requests only; 16 URLs and 6 URLs). The rows of the two pages in the table come from
a run after that. The other 7 pages have frames of advertisers, of a chat, and of a captcha; no one downloaded
their documents, and their classes did not change.

| Page | Class before / now | Script errors before / now (each width) | What changed |
|---|---|---|---|
| qqmail-login | broken / usable with defects | 0 / 1 | The login form is in a frame of another origin. The frame shows the panel "quick login" with its links. A click on the link for the password login shows the two fields and the button, and text that the reader typed with `--do` went into the first field. The QR code is a gray box: it needs a request that the saved page does not have. The placeholder of the field stays visible behind the text (no known cause). The script error is in the frame, after a script of the frame did not load (the saved page does not have it). |
| mail163-login | usable with defects / usable with defects | 0 / 1 | The document of the login frame loads. A script of the frame stops with `Cannot read properties of undefined (reading 'prototype')`, so the frame does not show the form with the password. No one examined the cause. The PNG files show the QR panel of the page, as before. |
| mdn-article | usable with defects / usable with defects | 1 / 0 | The script that stopped at `toString` runs to its end. The 26 live samples of the article are now `mdn-live-sample-result` elements with a frame of another origin in a shadow tree. The saved page does not have the documents of these frames. The PNG files did not change: the samples are below the first 800 pixels. |
| bilibili-home | broken / broken | 2 / 2 | One error is new: the page waits for a message of its frame, and the saved page does not have the document of the frame. |

What the run does not show: a login. The saver sends no cookies and no form, so no saved page has the answer
of a login request. The tests `a_login_form_in_a_frame_of_another_origin` and
`attack_42_the_page_does_not_see_the_input_of_the_frame` (`crates/gloria/tests/frames_cross_origin.rs`) show the
click, the text, and the POST request of a form in a frame of another origin with a scripted network.

## The run with shadow trees

The run on commit 7be99ed is the baseline: 13 pages correct, 22 usable with defects, 5 broken, no crash, and 13
pages with script errors. Shadow DOM was a root cause on 4 pages. This run has the same classes and 12 pages with
script errors. 74 of the 80 PNG files did not change.

| Page | Script errors before / now (each width) | What changed |
|---|---|---|
| github-login | 1 / 0 | The script that stopped at `attachShadow` runs. The PNG files did not change: the form was there before. |
| oschina-login | 2 / 1 | The error `ShadowRoot is not defined` is gone. The PNG files did not change. The other error is the CORS check of the replay. |
| pypi-login | 2 / 1 | The banner of the fundraiser shows at the bottom of the viewport. Its script makes a shadow tree and gives it a sheet with `replaceSync` and `adoptedStyleSheets`. The other error is an error of the script of an advertiser. |
| mdn-article | 2 / 1 | The page has 77 hosts with an open shadow root, with 26 element names (counted with `--eval` at 1280). The header shows the buttons for the search, the theme, the language, and the sidebar. "Try it" shows its tabs and the button "Reset". The banner at the top shows. |
| weibo-login | 0 / 0 | The text has the font of the page. A rule with the selector list `html,:host` was not valid before, so the page had the default font. |

What stops the 4 pages from being correct:

- `mdn-article`: root causes 8, 9, and 10. No one examined why the editors of "Try it" are empty.
- `pypi-login`: the font of the icons (root cause 3) and the search field of the header (no known cause).
- `oschina-login`: the WebP logo (root cause 5).
- `github-login` was correct and is correct.

`ustc-login` at 480 reached the limit of 60 seconds in this run, 2 pumps before the end of its 3000 pumps. In the
baseline run the same load ended after 59853 ms. The scripts of the page run timers in each pump. With a limit of
100 seconds, the binary of commit 7be99ed needed 63.1 s and 62.4 s for this load, and the binary of this tree
needed 62.7 s: the time did not change, and the load is at the limit on the machine of the run.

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
