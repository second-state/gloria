# Acceptance run with real web pages

2026-12-11, on commit 2e38ce1 of `main`. This tree has shadow trees, web fonts (`@font-face`, with WOFF 2), the
`details` element, the CSS-wide keywords on custom properties, and frames of another origin. All numbers come from
one run of `scripts/acceptance.py run` on this tree (the file `results.tsv` of the run). They are not estimates.
The section "The run after the fixes" has the numbers of a second run, on the tree with the fixes of this work.
The section "The run for layout and paint" has the newest classes (2026-12-16).
A reader looked at all 80 PNG files of this run and gave each page its class again. The reader did not use the
classes of the runs before.

The sections from "The run with frames of another origin" to the end are the record of the runs before. Their
numbers are not the numbers of this tree.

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
   script errors, the console errors, the requests that are not in the manifest, and one PNG file. The line
   `heap` of the record has the bytes of the heap of the documents at the end and their largest value, then the
   same for the workers; the summary has the largest value in MiB. The line `layout` has the bytes of the styles
   and of the layout of the documents (`Page::layout_memory`) and their largest value. The line `images` has the
   same two numbers for the images (`Page::image_memory`).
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

Before the run, `scripts/acceptance.py more` downloaded the GET requests that the saved pages did not have: the
documents of the frames of another origin, the files of these documents, and the files that a script asks for
now that it runs further. 13 pages got 85 URLs: `bbc-news` 3, `bilibili-home` 2, `bilibili-login` 2,
`douban-top250` 12, `gitee-login` 1, `mail163-login` 6, `mdn-article` 16, `qqmail-login` 16, `v2ex-login` 8,
`wikipedia-article` 8, `wikipedia-login` 1, `zh-wikipedia-article` 9, `zhihu-login` 1. `sina-news` has the 600 URLs
that the saver permits and got none. No font file was missing: the saver reads the `url()` values of the style
sheets, so the store had the WOFF 2 files.

| Class | Pages |
|---|---|
| correct | 14 |
| usable with defects | 22 |
| broken | 4 |
| crash | 0 |

No load ended with a panic. Each load had its load event. One load reached the limit of 60 seconds after its load
event: `ustc-login` at 480 (2976 of its 3000 pumps; see "The slow load of `ustc-login`").
13 pages have one or more script errors that no code handled. No load has a `frame-blocked` record.
24 pages make a POST request during the load, and each of these requests fails: the manifest does not have its URL.
5 pages still ask for GET requests that the manifest does not have (`douban-top250`, `mail163-login`,
`qqmail-login`, `sina-news`, `v2ex-login`): each URL has a part that changes with each load, or the site did not
answer.

The class of a page comes from its two PNG files. The columns "Script errors" and "Load ms" give the value at 480
and at 1280. "Load ms" is the real time to the load event on the machine of the run.

| Page | Kind | URL | Class | Script errors | Load ms | First script error |
|---|---|---|---|---|---|---|
| baidu-login | login-cn | https://passport.baidu.com/v2/?login | usable with defects | 0 / 0 | 716 / 741 |  |
| weibo-login | login-cn | https://passport.weibo.com/sso/signin | usable with defects | 0 / 0 | 57 / 59 |  |
| zhihu-login | login-cn | https://www.zhihu.com/signin | usable with defects | 4 / 4 | 3167 / 3346 | Uncaught (in promise) Error: 没有获取到 `idInfo.clientId` |
| bilibili-login | login-cn | https://passport.bilibili.com/login | usable with defects | 3 / 3 | 929 / 877 | Uncaught (in promise) TypeError: The request failed: https://api.bi... |
| douban-login | login-cn | https://accounts.douban.com/passport/login | broken | 0 / 0 | 29 / 30 |  |
| gitee-login | login-cn | https://gitee.com/login | usable with defects | 0 / 0 | 428 / 446 |  |
| csdn-login | login-cn | https://passport.csdn.net/login | usable with defects | 1 / 1 | 317 / 321 | Uncaught ReferenceError: _ref1 is not defined |
| mail163-login | login-cn | https://mail.163.com/ | usable with defects | 1 / 1 | 632 / 643 | Uncaught TypeError: Cannot read properties of undefined (reading 'p... |
| qqmail-login | login-cn | https://mail.qq.com/ | usable with defects | 1 / 1 | 153 / 169 | Uncaught TypeError: Cannot read properties of undefined or null |
| v2ex-login | login-cn | https://www.v2ex.com/signin | correct | 0 / 0 | 438 / 470 |  |
| oschina-login | login-cn | https://www.oschina.net/home/login | usable with defects | 1 / 1 | 168 / 165 | Uncaught (in promise) TypeError: The request failed: The CORS check... |
| tsinghua-login | login-cn | https://id.tsinghua.edu.cn/ | usable with defects | 0 / 0 | 116 / 138 |  |
| ustc-login | login-cn | https://passport.ustc.edu.cn/login | broken | 0 / 0 | 29 / 28 |  |
| jd-login | login-cn | https://passport.jd.com/new/login.aspx | usable with defects | 3 / 3 | 1098 / 1093 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| cnblogs-login | login-cn | https://account.cnblogs.com/signin | usable with defects | 0 / 0 | 573 / 588 |  |
| github-login | login-intl | https://github.com/login | correct | 0 / 0 | 325 / 333 |  |
| wikipedia-login | login-intl | https://en.wikipedia.org/w/index.php?title=Special:UserLogin | usable with defects | 0 / 0 | 201 / 203 |  |
| hn-login | login-intl | https://news.ycombinator.com/login | correct | 0 / 0 | 42 / 46 |  |
| pypi-login | login-intl | https://pypi.org/account/login/ | usable with defects | 1 / 1 | 158 / 170 | Uncaught (in promise) Error: No ad placements found. |
| lobsters-login | login-intl | https://lobste.rs/login | correct | 0 / 0 | 73 / 74 |  |
| sourcehut-login | login-intl | https://meta.sr.ht/login | correct | 0 / 0 | 47 / 52 |  |
| discourse-login | login-intl | https://meta.discourse.org/login | broken | 1 / 1 | 795 / 820 | Uncaught TypeError: undefined is not a function |
| osm-login | login-intl | https://www.openstreetmap.org/login | correct | 2 / 2 | 198 / 211 | Uncaught ReferenceError: Worker is not defined |
| bugzilla-login | login-intl | https://bugzilla.mozilla.org/login | usable with defects | 0 / 0 | 160 / 157 |  |
| openwisp-demo-login | portal | https://demo.openwisp.io/admin/login/ | usable with defects | 0 / 0 | 179 / 179 |  |
| baidu-home | page-cn | https://www.baidu.com/ | correct | 0 / 0 | 28 / 29 |  |
| douban-top250 | page-cn | https://movie.douban.com/top250 | usable with defects | 0 / 0 | 438 / 474 |  |
| bilibili-home | page-cn | https://www.bilibili.com/ | broken | 2 / 2 | 60 / 62 | Uncaught (in promise) undefined |
| ruanyifeng-blog | page-cn | https://www.ruanyifeng.com/blog/ | correct | 0 / 0 | 149 / 151 |  |
| sina-news | page-cn | https://news.sina.com.cn/ | usable with defects | 7 / 7 | 3764 / 3691 | Uncaught Error: TypeError: undefined is not a function |
| people-news | page-cn | http://www.people.com.cn/ | correct | 0 / 0 | 533 / 550 |  |
| zh-wikipedia-article | page-cn | https://zh.wikipedia.org/wiki/%E7%BD%91%E9%A1%B5%E6%B5%8F%E8%A7%88%E5%99%A8 | correct | 0 / 0 | 3382 / 3691 |  |
| hn | page-intl | https://news.ycombinator.com/ | correct | 0 / 0 | 102 / 100 |  |
| wikipedia-article | page-intl | https://en.wikipedia.org/wiki/Web_browser | usable with defects | 0 / 0 | 641 / 775 |  |
| mdn-article | page-intl | https://developer.mozilla.org/en-US/docs/Web/HTML/Element/input | usable with defects | 0 / 0 | 5823 / 5972 |  |
| rust-book | page-intl | https://doc.rust-lang.org/book/ch01-00-getting-started.html | correct | 0 / 0 | 159 / 171 |  |
| rust-blog | page-intl | https://blog.rust-lang.org/ | correct | 0 / 0 | 118 / 117 |  |
| bbc-news | page-intl | https://www.bbc.com/news | usable with defects | 2 / 2 | 2857 / 2867 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| danluu-blog | page-intl | https://danluu.com/ | correct | 0 / 0 | 45 / 46 |  |
| python-docs | page-intl | https://docs.python.org/3/tutorial/introduction.html | usable with defects | 0 / 0 | 122 / 186 |  |

### The pages whose class changed

The run before had 13 pages correct, 23 usable with defects, and 4 broken.

| Page | Class before / now | Why |
|---|---|---|
| osm-login | usable with defects / correct | The two small boxes had a letter in the place of an icon. The icons are letters of a font of the page, which loads now. The PNG files show no fault. |
| lobsters-login | usable with defects / correct | The reader before recorded fields that go past the right edge at 480. The fields end at 474 of 480 pixels (read with `--eval`). The scroll bar of the reference backend is on top of the last 8 pixels: the page asks for a scroll bar that always shows, and the backend draws it on top of the content. This is not a fault of the page. |
| wikipedia-login | correct / usable with defects | The two badges of the footer at 1280 are small pictures in boxes of 25 x 25 pixels. The reader before did not record this. The `source` element that gives the picture has `width` and `height`, and the engine reads these attributes only from the `img` element. |

Web fonts changed the look of 4 more pages, and their class is the same: `pypi-login`, `gitee-login`, and
`tsinghua-login` show their icons, and `bugzilla-login` shows its text font (its icon font does not load, see
"Root causes").

### The pages whose class comes from the replay, not from the engine

- `ustc-login` (broken): the page needs the answer of a POST request before it shows its form. The two PNG files
  are empty.
- `douban-login` (broken): the saver did not get the main script (418).
- `bilibili-home` (broken): the scripts need requests with credentials, which the replay cannot answer. The page
  shows only its logo.
- `wikipedia-login`: the saved page is the page "Login error" of the site, because the saver has no cookies. It
  has no form.
- `baidu-login`, `csdn-login`, `zhihu-login`, `cnblogs-login`, `weibo-login`, `qqmail-login` (usable with
  defects): the form is there. A QR code or a captcha is not, because it needs a POST request or a request that
  the saved page does not have. `cnblogs-login` shows the error text of its captcha script on top of the fields.
- `douban-top250` (usable with defects): the saver did not get the pictures (418). Each picture is a box with the
  icon of a broken image and its `alt` text. The frame of the advertiser is an empty box with the default border
  of a frame.

With the answers of the POST requests, these pages could have another class.

### What the PNG files show for the other pages that are not correct

Each line says what the reader saw. "The cause is not known" means: no one examined the layout.

- `bbc-news`: the pictures are WebP (140 files), which the engine does not decode. The box of a picture that
  failed has its `alt` text. The lines of that text are on top of each other in the small boxes (the boxes have
  `line-height: 0`), and the red heading "NEWS" is on top of the `alt` text of the main picture. The headlines and
  the navigation are readable. At 1280 the main headline is in a narrow column at the left of an empty picture area.
- `discourse-login` (broken): the page shows its text for a browser that it does not support.
  `import.meta.resolve` is not implemented.
  A later tree has `import.meta.resolve` (one load of this page, not a full run): the script error
  `undefined is not a function` is gone, and the class stays "broken". The page still shows the same text: its
  check of the browser needs `CSS.supports("(color: hsl(from white h s l))")` (the relative color syntax) and
  `CSS.supports("(grid-template-rows: subgrid)")`, and the two give false.
  The tree of 2026-12-12 has the relative color syntax and subgrid, and the two checks give true. In a run of all
  40 pages on that tree, the page shows its login form at the two widths: the heading, the two text fields, the
  login button, and the buttons of the two login services. The class is "usable with defects", and the cause of
  the defects is the replay, not the engine: the page now asks for files that the store does not have. They are
  the script with the SVG icons (the buttons have no icons), the logo for a narrow viewport (a box with a border
  at 480), and two POST requests. The page has 2 script errors at each width, and each one is a request that is
  not in the store. `scripts/acceptance.py more` downloads the two files. The same run and a run of the commit
  before the two features have the same counts of errors for the other 39 pages. Their PNG files are equal except
  for `mdn-article` (a banner has its background from `color-mix()` now) and `pypi-login` (no difference that a
  reader sees).
- `mail163-login`: the page shows its QR panel, and the QR code is larger than the layer on top of it (the cause
  is not known). The document of the login frame loads. A script of the frame stops with
  `Cannot read properties of undefined (reading 'prototype')`: the script reads `arguments.callee.caller`, and the
  engine gives `undefined` (checked: the source text at the position of the error).
- `qqmail-login`: the frame shows the panel "quick login" with its links. The middle tab of the three tabs of the
  page has no text (the cause is not known).
- `openwisp-demo-login`: the consent dialog shows on its dark layer at the two widths. At 480, a strip of 15 px at
  the left edge is not below the dark layer. The cause is not known.
- `wikipedia-article` at 1280: the page has a horizontal scroll bar. A table at the end of the article is 2193 px
  wide: its links have `white-space: nowrap`, and the engine does not end a line at the space between two such
  links (checked with `--eval` and with a page of three links). The box of the video has no picture: `video` has
  no poster.
- `mdn-article`: the section "Try it" has its heading, its tabs, and the button "Reset"; the editors and the
  output are empty. The icons of the browsers have gaps of different widths. A strip below the banner at the top
  is empty. The cause is not known.
- `oschina-login`: the logo is a WebP picture: the page shows the icon of a broken image and the `alt` text.
- `pypi-login`: at 1280 the search field of the header is a box of 37 px, and its placeholder and its icon are on
  top of each other. The field has `width: 300px` and `max-width: 100%`, and its form is an item of a flex
  container. In the measurement of the max-content width of the form, the engine calculates the percentage from
  a width of zero (checked with `--eval` and with a page of one field).
- `bugzilla-login`: the names of the icons (`menu`, `search`) are on top of the header. The icons are ligatures of
  a font file of 3.1 MB, and the page loads a font file of 2 MB or less (`font::MAX_FONT_FILE_BYTES`).
- `tsinghua-login` at 1280: the mark after the language name is a bar, not a triangle. The mark is a box without
  a size, with a dashed top border and transparent side borders.
- `gitee-login` at 1280: the page has a horizontal scroll bar. The card has `left: 50%` and a transform that moves
  it back. The scrollable overflow of the page has the place of the card before the transform (checked with `--eval`).
- `jd-login` at 1280: the page has a horizontal scroll bar. A positioned box of the banner has `width: 1520px`,
  and no box around it clips. No one examined if another browser shows the scroll bar too.
- `baidu-login` at 1280: a picture of a phone is on top of the title of the panel and of the edge of the QR code.
  The cause is not known.
- `zhihu-login` at 480: the card is cut at the left edge. The cause is not known. At 1280 the page has no fault
  other than the QR code.
- `bilibili-login`: the QR code is on top of the text next to it. The script draws the code on a `canvas`
  element. `getContext('2d')` gives no context, so the script makes a table, and it gives the table a margin
  that it calculates from a width of zero.
- `sina-news`: a block of 1000 x 90 px below the navigation is an empty box with a border. It is a frame with
  `frameborder="0"`; the engine does not read this attribute. At 1280 the controls of the search are below the
  search field, and the second picture of the slide show is below the first one (the cause is not known). The
  page has 7 script errors. Some are errors of the page that other browsers have too, and some come from the
  scripts of advertisers that did not load.
- `python-docs` at 1280: the list of languages is 259 px wide, and the controls at the right of the header are in
  a second row on top of the rule. The cause is not known.

## Root causes

In the order of the number of pages. A page can be in more than one line. Only causes in the engine are in the
table.

| # | Cause | Pages | Which pages |
|---|---|---|---|
| 1 | Layout faults without a known cause | 8 | baidu-login, mail163-login (the QR code), mdn-article, openwisp-demo-login (480), python-docs, qqmail-login (the tab), sina-news, zhihu-login (480) |
| 2 | WebP pictures are not decoded | 2 | bbc-news, oschina-login (the logo) |
| 3 | `Worker` is not defined | 2 | zhihu-login, osm-login (script errors; the PNG files show no fault from it) |
| 4 | The lines of the `alt` text of a picture that failed are on top of each other with `line-height: 0` | 1 | bbc-news |
| 5 | No line break at the space between two boxes with `white-space: nowrap` | 1 | wikipedia-article |
| 6 | A percentage in `max-width` of a form control, in the measurement of a max-content width | 1 | pypi-login |
| 7 | The scrollable overflow does not have the transform of a box | 1 | gitee-login |
| 8 | `frameborder` is not read | 1 | sina-news |
| 9 | `width` and `height` of the `source` element of a `picture` are not read | 1 | wikipedia-login (the two Wikipedia articles have the same footer, below the first 800 pixels) |
| 10 | `caller` of a function is `undefined` | 1 | mail163-login |
| 11 | A font file larger than 2 MB does not load | 1 | bugzilla-login |
| 12 | A dashed border of a box without a size is not a triangle | 1 | tsinghua-login |
| 13 | `canvas` has no 2D context | 1 | bilibili-login |
| 14 | `import.meta.resolve` is not implemented | 1 | discourse-login |
| 15 | `video` shows no poster | 1 | wikipedia-article |

Line 3 and line 14 come from the text of the errors. Lines 5 to 11 come from an examination of the saved page
with `--eval` and of the source of the engine.

Four causes of the run before are not in the table: a frame of another origin stays empty, the fonts of a page
are not loaded, a custom property with the value `initial`, and `HTMLDetailsElement` is not defined. The work
since that run took them away.

Causes that are not in the engine:

- The replay: POST (24 pages make one), requests that fail the CORS check of the replay (4 pages), and files that
  the saver did not get.
- Errors of the page that other browsers have too: `csdn-login` (a name without a declaration in strict mode),
  `sina-news` (a string with a wrong escape, and code that needs a file of an advertiser).
- Scripts that examine the browser (`zhihu-login`, `jd-login`, `baidu-login`). Their code is not readable.

### The slow load of `ustc-login`

`ustc-login` at 480 needs 60 s for its 3000 pumps; at 1280 it needs 28 s. The load event comes after 29 ms.
A profile of 8 s of the load at 480 (`sample`) shows where the time goes: the page does not get the answer of its
POST request, and then its code throws the same `TypeError` again and again. In 20 s the page wrote 160894 lines
with this error to the console log. Of the 5524 samples of the main thread, 1521 have `Heap::collect_from` (the GC)
at the top of the stack, and 1426 have `Vm::run` (the interpreter). The page is slow because its own code runs without an end. One part
is a property of the engine: a collection is due after a constant allocated amount (`GC_THRESHOLD`), and each
collection marks the full heap. Thus the cost of the GC for each allocated object grows with the size of the live heap.

## The run after the fixes

The second run is on the tree with the fixes of the table below, with the same saved pages. For `mail163-login`,
`scripts/acceptance.py more` got 11 more URLs first, because the script of its frame runs further now (96 URLs on 13
pages in total). A reader looked at the 15 PNG files that are different from the files of the first run.

| Class | First run | After the fixes |
|---|---|---|
| correct | 14 | 18 |
| usable with defects | 22 | 18 |
| broken | 4 | 4 |
| crash | 0 | 0 |

`gitee-login`, `pypi-login`, `wikipedia-login`, and `tsinghua-login` changed from "usable with defects" to "correct".
No load ended with a panic, and each load had its load event. `ustc-login` at 480 reached the limit of 60 seconds
again. 12 pages have a script error that no code handled (`mail163-login` has none now). The record has 56
script errors; the first run had 58.

| Fix | Pages | The test |
|---|---|---|
| The scrollable overflow has the transform of a box | gitee-login: no horizontal scroll bar at 1280 | `dom_acceptance.rs`, `a_transform_moves_the_scrollable_overflow` |
| A percentage of an atomic inline is not resolved in a max-content measurement | pypi-login: the search field is 300 px wide | `tests/pages/percent-in-max-content.html` |
| The size attributes of the `source` element of a `picture` | wikipedia-login: the badges of the footer have their size | `style.rs`, `a_source_element_gives_the_size_of_the_image` |
| A dashed side of a border ends at the diagonals of its corners (reference backend) | tsinghua-login: the mark is a triangle | `gloria-ref/tests/render.rs`, `a_dashed_side_ends_at_its_corners` |
| The space decides the line break after it | wikipedia-article: no horizontal scroll bar at 1280 | `tests/pages/nowrap-after-space.html`, a unit test in `linebreak.rs` |
| `frameborder` | sina-news: the frames of advertisers have no border | `style.rs`, `the_frameborder_attribute` |
| `caller` of a sloppy function | mail163-login: no script error in the frame; a click on the corner of the panel shows the password form | `gloria-js/tests/engine.rs`, `caller_of_a_sloppy_function` |
| `importNode` upgrades the custom elements of the copy | mdn-article: the editors of "Try it" show their code | `dom_custom_elements.rs`, `import_node_upgrades_the_copy` |
| `keydown` and `keyup` for text without a key | qqmail-login: the label on top of the field goes away when the user types (checked with `--do`; the PNG files of the run do not show it) | `dom_interaction.rs`, `text_without_a_key_has_key_events` |

What the pages that changed still show:

- `wikipedia-article`: the box of the video has no picture.
- `sina-news`: the controls of the search are below the search field at 1280, and the second picture of the
  slide show is below the first one.
- `mdn-article`: the output of "Try it" is empty. The page makes the URL of the output frame with
  `CompressionStream`, which is not defined, and the URL has a random part that a replay cannot have.
  The tree of 2026-12-12 has `CompressionStream`. In a run of this page on that tree, the page has 0 script
  errors, and it asks for the documents of its 27 output frames at `*.mdnplay.dev` (`runner.html` with a `state`
  parameter). Each of the 54 `state` values of the two widths is base64 text of a `deflate-raw` stream, and zlib
  1.2.12 decompresses each one to the JSON text of the example. The output is still empty: the store has no
  file of `mdnplay.dev`. `scripts/acceptance.py more` can download them only if the host answers a GET request
  for these URLs; no one did that download.
- `mail163-login`: the QR code is larger than the layer on top of it.

Causes of the first table that are open: lines 1 to 4 (without `mdn-article` in part), and lines 11 and 13 to 15.
For line 4, no one compared with another browser: the `alt` text inherits `line-height: 0` from the page.
For line 11, the limit of 2 MB for a font file is a limit for input that is not trusted; a larger limit is a
decision of the owner.

| Page | Kind | URL | Class | Script errors | Load ms | First script error |
|---|---|---|---|---|---|---|
| baidu-login | login-cn | https://passport.baidu.com/v2/?login | usable with defects | 0 / 0 | 722 / 725 |  |
| weibo-login | login-cn | https://passport.weibo.com/sso/signin | usable with defects | 0 / 0 | 58 / 59 |  |
| zhihu-login | login-cn | https://www.zhihu.com/signin | usable with defects | 4 / 4 | 3067 / 3014 | Uncaught (in promise) Error: 没有获取到 `idInfo.clientId` |
| bilibili-login | login-cn | https://passport.bilibili.com/login | usable with defects | 3 / 3 | 914 / 895 | Uncaught (in promise) TypeError: The request failed: https://api.bi... |
| douban-login | login-cn | https://accounts.douban.com/passport/login | broken | 0 / 0 | 31 / 30 |  |
| gitee-login | login-cn | https://gitee.com/login | correct | 0 / 0 | 428 / 442 |  |
| csdn-login | login-cn | https://passport.csdn.net/login | usable with defects | 1 / 1 | 304 / 309 | Uncaught ReferenceError: _ref1 is not defined |
| mail163-login | login-cn | https://mail.163.com/ | usable with defects | 0 / 0 | 1924 / 1930 |  |
| qqmail-login | login-cn | https://mail.qq.com/ | usable with defects | 1 / 1 | 151 / 156 | Uncaught TypeError: Cannot read properties of undefined or null |
| v2ex-login | login-cn | https://www.v2ex.com/signin | correct | 0 / 0 | 403 / 398 |  |
| oschina-login | login-cn | https://www.oschina.net/home/login | usable with defects | 1 / 1 | 160 / 159 | Uncaught (in promise) TypeError: The request failed: The CORS check... |
| tsinghua-login | login-cn | https://id.tsinghua.edu.cn/ | correct | 0 / 0 | 116 / 143 |  |
| ustc-login | login-cn | https://passport.ustc.edu.cn/login | broken | 0 / 0 | 28 / 27 |  |
| jd-login | login-cn | https://passport.jd.com/new/login.aspx | usable with defects | 3 / 3 | 1104 / 1044 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| cnblogs-login | login-cn | https://account.cnblogs.com/signin | usable with defects | 0 / 0 | 577 / 580 |  |
| github-login | login-intl | https://github.com/login | correct | 0 / 0 | 367 / 348 |  |
| wikipedia-login | login-intl | https://en.wikipedia.org/w/index.php?title=Special:UserLogin | correct | 0 / 0 | 215 / 196 |  |
| hn-login | login-intl | https://news.ycombinator.com/login | correct | 0 / 0 | 40 / 41 |  |
| pypi-login | login-intl | https://pypi.org/account/login/ | correct | 1 / 1 | 162 / 155 | Uncaught (in promise) Error: No ad placements found. |
| lobsters-login | login-intl | https://lobste.rs/login | correct | 0 / 0 | 73 / 73 |  |
| sourcehut-login | login-intl | https://meta.sr.ht/login | correct | 0 / 0 | 52 / 52 |  |
| discourse-login | login-intl | https://meta.discourse.org/login | broken | 1 / 1 | 840 / 799 | Uncaught TypeError: undefined is not a function |
| osm-login | login-intl | https://www.openstreetmap.org/login | correct | 2 / 2 | 214 / 214 | Uncaught ReferenceError: Worker is not defined |
| bugzilla-login | login-intl | https://bugzilla.mozilla.org/login | usable with defects | 0 / 0 | 159 / 170 |  |
| openwisp-demo-login | portal | https://demo.openwisp.io/admin/login/ | usable with defects | 0 / 0 | 191 / 185 |  |
| baidu-home | page-cn | https://www.baidu.com/ | correct | 0 / 0 | 29 / 27 |  |
| douban-top250 | page-cn | https://movie.douban.com/top250 | usable with defects | 0 / 0 | 434 / 461 |  |
| bilibili-home | page-cn | https://www.bilibili.com/ | broken | 2 / 2 | 59 / 58 | Uncaught (in promise) undefined |
| ruanyifeng-blog | page-cn | https://www.ruanyifeng.com/blog/ | correct | 0 / 0 | 141 / 154 |  |
| sina-news | page-cn | https://news.sina.com.cn/ | usable with defects | 7 / 7 | 3630 / 3378 | Uncaught Error: TypeError: undefined is not a function |
| people-news | page-cn | http://www.people.com.cn/ | correct | 0 / 0 | 528 / 523 |  |
| zh-wikipedia-article | page-cn | https://zh.wikipedia.org/wiki/%E7%BD%91%E9%A1%B5%E6%B5%8F%E8%A7%88%E5%99%A8 | correct | 0 / 0 | 3196 / 3638 |  |
| hn | page-intl | https://news.ycombinator.com/ | correct | 0 / 0 | 106 / 102 |  |
| wikipedia-article | page-intl | https://en.wikipedia.org/wiki/Web_browser | usable with defects | 0 / 0 | 614 / 756 |  |
| mdn-article | page-intl | https://developer.mozilla.org/en-US/docs/Web/HTML/Element/input | usable with defects | 0 / 0 | 5937 / 6249 |  |
| rust-book | page-intl | https://doc.rust-lang.org/book/ch01-00-getting-started.html | correct | 0 / 0 | 162 / 157 |  |
| rust-blog | page-intl | https://blog.rust-lang.org/ | correct | 0 / 0 | 123 / 119 |  |
| bbc-news | page-intl | https://www.bbc.com/news | usable with defects | 2 / 2 | 2819 / 2927 | Uncaught TypeError: Cannot read properties of undefined (reading 'l... |
| danluu-blog | page-intl | https://danluu.com/ | correct | 0 / 0 | 46 / 45 |  |
| python-docs | page-intl | https://docs.python.org/3/tutorial/introduction.html | usable with defects | 0 / 0 | 119 / 172 |  |

## The run for layout and paint

2026-12-16. A reader looked at the PNG files of all 40 pages at the two widths, before and after eight fixes of the
layout and of the paint. Two runs of `scripts/acceptance.py run` used the same saved pages and did not use the
network: one with the tree before the fixes (0567513) and one with the tree after them (7260705). The store was read
only (`--store` named a directory of links). The comparison of the two records gives:

- All 80 loads have their load event in the two runs. No load ended with a panic or at a time limit.
- No load has another number of script errors, of console lines, or of requests that the manifest does not have.
  12 pages have a script error that no code handled.

| Class | Before | After |
|---|---|---|
| correct | 18 | 23 |
| usable with defects | 19 | 14 |
| broken | 3 | 3 |
| crash | 0 | 0 |

`baidu-login`, `qqmail-login`, `wikipedia-login`, `sina-news`, and `bbc-news` changed from "usable with defects" to
"correct".

The causes, in the order of the fixes:

| Cause | Pages | The test |
|---|---|---|
| The paint put each absolutely positioned box after the other positioned boxes with the same `z-index`, not in the order of the tree | qqmail-login | `tests/positioned.rs` |
| A box with a transform did not contain its fixed boxes | baidu-login, gitee-login | `tests/positioned.rs` |
| `getBoundingClientRect` did not have the transform of a box | none that the PNG files show; found during the fix above | `tests/positioned.rs` |
| The max-content width of a line did not have the floats of the line | sina-news, wikipedia-login, mail163-login | `tests/pages/float-intrinsic.html` |
| The style sheet of the engine did not clip an `svg` element, so a grid row was as high as the drawing, and the picture below covered the heading | bbc-news | `tests/pages/svg-minimum.html` |
| `clip` was not implemented: the text for a screen reader showed as one pixel | github-login, wikipedia-login, wikipedia-article (the PNG files of the three changed; the reader saw the pixel on wikipedia-login) | `tests/paint.rs`, `tests/style.rs` |
| An inline box with a position was not the containing block of its absolute boxes | mail163-login | `tests/pages/inline-containing-block.html` |
| The shadow of a box at a fractional place showed at the edges of the box (reference backend) | mdn-article | `gloria-ref/tests/render.rs`, `a_shadow_has_the_pixels_of_its_box` |
| Each line of an inline box painted the full background image | zh-wikipedia-article | `tests/paint.rs`, `the_background_image_of_an_inline_box_is_cut_into_its_lines` |

What is open:

- `wikipedia-article`: `video` shows no poster.
- `bugzilla-login`: the limit of 2 MB for a font file is a decision of the owner.
- `openwisp-demo-login` at 480: the dark layer is a fixed box with no `left`, so its place is its static position,
  15 px from the edge. This is not a fault of the engine: a small page with the same rules has the box at 15 px in
  Chrome too.
- `python-docs` at 1280: the `select` of the languages is as wide as its longest option. A page of the reader with
  such a `select` has 270 px in Chrome and 278 px in Gloria.
- The other faults come from the replay or from a fixed width of the page.

| Page | Class | Script errors | What the reader saw |
|---|---|---|---|
| baidu-login | correct | 0 / 0 | The phone picture has its place; the title and the QR code show. Before: the picture was on top of the two. |
| weibo-login | usable with defects | 0 / 0 | The QR code is missing (replay). |
| zhihu-login | usable with defects | 5 / 5 | The QR code is missing (replay). The card is cut at 480: the page gives it a fixed width. |
| bilibili-login | usable with defects | 3 / 3 | The QR code has the state "expired" (replay). |
| douban-login | broken | 0 / 0 | The store has no main script (418). |
| gitee-login | correct | 0 / 0 | The form is complete. |
| csdn-login | usable with defects | 1 / 1 | The QR code does not load (replay). |
| mail163-login | usable with defects | 0 / 0 | A message about a network error is on top of the first field (replay). The layout has no fault. |
| qqmail-login | correct | 2 / 2 | The three tabs have their text. Before: the middle tab was empty. |
| v2ex-login | correct | 0 / 0 | The form is complete. |
| oschina-login | correct | 1 / 1 | The form and the logo are complete. |
| tsinghua-login | correct | 0 / 0 | The form is complete. |
| ustc-login | broken | 0 / 0 | The page needs the answer of a POST request. The picture is empty. |
| jd-login | usable with defects | 3 / 3 | A horizontal scroll bar shows at 1280: the page gives its banner a width of 1520 px. |
| cnblogs-login | usable with defects | 0 / 0 | The error text of the captcha script is on top of the fields (replay). |
| github-login | correct | 0 / 0 | The form is complete. |
| wikipedia-login | correct | 0 / 0 | The badges of the footer are side by side. Before: one was below the other. |
| hn-login | correct | 0 / 0 | The two forms are complete. |
| pypi-login | correct | 1 / 1 | The form is complete. |
| lobsters-login | correct | 0 / 0 | The form is complete. |
| sourcehut-login | correct | 0 / 0 | The form is complete. |
| discourse-login | usable with defects | 2 / 2 | The logo at 480 and the icons are missing (not in the store). |
| osm-login | correct | 1 / 1 | The form is complete. |
| bugzilla-login | usable with defects | 0 / 0 | The names of the icons show as text: the font file is larger than 2 MB. |
| openwisp-demo-login | usable with defects | 0 / 0 | At 480, a strip of 15 px at the left is not below the dark layer. |
| baidu-home | correct | 0 / 0 | The search field and the links are complete. |
| douban-top250 | usable with defects | 0 / 0 | The pictures are missing (418). |
| bilibili-home | broken | 2 / 2 | Only the logo shows: the scripts need requests with credentials. |
| ruanyifeng-blog | correct | 0 / 0 | The text and the pictures are complete. |
| sina-news | correct | 8 / 8 | The search controls are in one row, and one slide shows. Before: a control and a slide were below. |
| people-news | correct | 0 / 0 | The text and the pictures are complete. |
| zh-wikipedia-article | correct | 0 / 0 | The article is complete. The icons of the links in the references no longer show twice. |
| hn | correct | 0 / 0 | The list is complete. |
| wikipedia-article | usable with defects | 0 / 0 | The box of the video has no picture: `video` has no poster. |
| mdn-article | usable with defects | 0 / 0 | The output of "Try it" is empty (not in the store). The thin lines between the entries of a list are gone. |
| rust-book | correct | 0 / 0 | The text is complete. |
| rust-blog | correct | 0 / 0 | The list is complete. |
| bbc-news | correct | 3 / 3 | The heading "NEWS" is complete. Before: the main picture covered a part of it. |
| danluu-blog | correct | 0 / 0 | The list is complete. |
| python-docs | usable with defects | 0 / 0 | At 1280, the controls of the header are in two rows. |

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

## The run with WebP images

2026-12-12. The engine now decodes WebP (`docs/browser-design.md`, section 6, "Images"). Two runs used the same
saved pages and did not use the network: one with the tree before the decoder and one with the tree after it. The
store was read only (`--store` named a directory of links, and the results went into `target/`). The comparison
of the two runs gives:

- No load has another result for the load event, the time limit, or the number of script errors. 79 of the 80
  loads end with the load event in the two runs (`ustc-login` at 480 ends at the time limit).
- The requests that the manifest does not have are the same lines in the two runs. None of them is a WebP file.
- 4 of the 80 PNG files are different: the two of `bbc-news` and the two of `oschina-login`.

The store has 142 WebP files: 140 of `bbc-news` and 2 of `oschina-login` (141 simple lossy files and 1 file of
the extended format). The decoder gives each of the 142 files the same pixels as `dwebp -nodither` of
libwebp 1.6.0 (a comparison of each byte).

| Page | What shows now | Class |
|---|---|---|
| bbc-news | The pictures of the articles, at the two widths. The red heading "NEWS" is behind the top edge of the main picture; no one examined this layout. | usable with defects |
| oschina-login | The logo. The PNG files show no fault. | correct (was: usable with defects) |

A reader looked at the two new PNG files of `bbc-news` and at the new PNG file of `oschina-login` at 480. Root
cause 2 of the table above ("WebP pictures are not decoded") is gone. Root cause 4 (the `alt` text with
`line-height: 0`) is still in the engine, but no picture of `bbc-news` in the first 800 pixels fails now.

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
