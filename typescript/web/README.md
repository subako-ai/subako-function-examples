# web

A Subako function package that reads web pages: it fetches a URL and returns its main content as Markdown, without the navigation, ads and footers around it. It finds that content with Mozilla's [Readability](https://github.com/mozilla/readability), the library behind Firefox's Reader View, on a [linkedom](https://github.com/WebReflection/linkedom) DOM, and converts it with [Turndown](https://github.com/mixmark-io/turndown). Written in TypeScript with [@subako-ai/function-sdk](https://github.com/subako-ai/subako-function-sdk-typescript), starting from [subako-function-template-typescript](https://github.com/subako-ai/subako-function-template-typescript).

## Function

### `read_url`

| Input | |
| --- | --- |
| `url` | The https URL to read |
| `content` | Optional. `"article"` (the default) keeps only the main content; `"page"` converts the whole page, for listings, link collections and other pages without one main article. When no article can be found, the whole page is converted |
| `output` | Optional. `{"type": "inline"}` (the default) returns the Markdown; `{"type": "file", "path": "/volume/data/page.md"}` writes it to the Volume instead. Missing directories are created |
| `max_chars` | Optional. Inline Markdown stops after this many characters, 40,000 by default and at most 200,000 |

```json
{ "url": "https://github.com/mozilla/readability" }
```

returns

```json
{
  "url": "https://github.com/mozilla/readability",
  "content_type": "text/html",
  "content": "article",
  "title": "GitHub - mozilla/readability: A standalone version of the readability lib",
  "byline": null,
  "site_name": "GitHub",
  "published_time": null,
  "lang": "en",
  "excerpt": "A standalone version of the readability lib. Contribute to mozilla/readability development by creating an account on GitHub.",
  "markdown": {
    "type": "inline",
    "text": "A standalone version of the readability library used for [Firefox Reader View](https://support.mozilla.org/kb/firefox-reader-view-clutter-free-web-pages).\n\n## Installation\n\nReadability is available on npm:\n\n```\nnpm install @mozilla/readability\n```\n...",
    "chars": 7327,
    "truncated": false
  }
}
```

- `url` is the final URL, after redirects. Relative links and image sources in the Markdown are made absolute against it.
- `content` says what came back: `"article"` or `"page"` for HTML, `"text"` for other text, and `"file"` for a body saved to the Volume.
- `title`, `byline`, `site_name`, `published_time`, `lang` and `excerpt` are Readability's, from the page's `<meta>` tags and its content. They are `null` when the page doesn't say.
- `markdown.chars` is the length of the whole Markdown. `truncated` is `true` when the inline text stops at `max_chars`; read such pages into a file instead.

### What comes back for other responses

- **Other text**, such as JSON, XML, RSS or plain text, comes back as it is, with `content: "text"`.
- **PDFs, images, Office documents** and other binary bodies are saved under `/volume/tmp/web/`, named after the URL and given the type's extension when the URL lacks it. They come back as `file: {"path", "bytes"}` with `content: "file"`, ready for [anydoc](../../rust/anydoc/) or [ocr](../../rust/ocr/).
- **Error statuses** fail the call with the status, such as `https://example.com/nope answered 404`.

## The Markdown

GitHub-Flavored Markdown:

- **Tables** become GFM tables. The first row is the header, cells that span columns are followed by empty ones, and lists and line breaks in cells become `<br>`. A table that holds other tables is treated as layout, and its cells become paragraphs.
- **Code:** every `<pre>` becomes a fenced block. The language comes from a `language-`, `lang-` or `highlight-source-` class.
- **Links** lose their `title` attributes, and links with no text, such as icon buttons, are dropped. Links within the page keep only their text.
- **Images** keep absolute sources. Lazy-loaded images use their `data-src`, and `data:` images are left out.
- `<del>`, `<s>` and `<strike>` become `~~strikethrough~~`, and checkboxes in list items become `[ ]` and `[x]`.

Scripts, styles, `<noscript>`, `<iframe>` and other embeds are removed before anything else.

## Encodings

A page's encoding is found as a browser finds it: a byte order mark, then the `charset` in the `content-type` header, then a `<meta>` charset in the first 1024 bytes, and otherwise UTF-8. The runtime's `TextDecoder` knows only UTF-8, so Shift_JIS, EUC-JP, GBK, Big5, windows-1252 and the other WHATWG encodings are decoded with the [text-encoding](https://github.com/inexorabletash/text-encoding) polyfill.

## Limits

- **JavaScript doesn't run**, so pages that build their content in the browser come back mostly empty. Server-rendered pages, which most articles, documentation and blogs are, work.
- Requests go through the Subako worker, so only hosts the function's network setting allows can be read.
- Readability, which was written for browsers, works on a simpler DOM here. It finds the main content of articles, documentation, READMEs and encyclopedia pages well. On listings, such as a news site's front page, use `content: "page"`.

## How it works

- `src/index.ts` follows redirects itself, up to 10, so it knows the final URL. It saves every body to the Volume, because the worker returns only UTF-8 up to 256 KiB inline. Text is read back and removed; anything else stays.
- `src/dom.ts` parses HTML with linkedom and adds `HTMLTableElement.rows`, which linkedom lacks. It also removes scripts and embeds and makes links absolute.
- `src/markdown.ts` configures Turndown's browser build, which converts the DOM it is given instead of bundling a DOM of its own, and holds the rules above.
- `src/charset.ts` picks and decodes the encoding.
- `src/intl.ts` stands in for the one `Intl.NumberFormat` that linkedom's CSS parser makes as it loads, since QuickJS has no `Intl`.

Measured with `subako function run` on an M-series Mac, a call takes about 1 to 2 seconds for an article, a README or a Wikipedia page, and about 7 seconds for a 600 KB Shift_JIS page holding a whole novel. The QuickJS bytecode is about 4 MB, half of it the encoding tables, and the package 1.8 MB.

## Build

```sh
npm install
npm run typecheck
npm test                                # builds dist/, then runs test/ with HTTP from test/fixtures
npm run pack                            # packs dist/ into web.tar.gz
subako function create web.tar.gz
```

To read the real web with the function worker's own runtime, run the built package with the Subako CLI. `--volume` keeps what it writes:

```sh
subako function run dist read_url '{"url": "https://en.wikipedia.org/wiki/WebAssembly", "max_chars": 2000}'
subako function run --volume /tmp/volume dist read_url '{"url": "https://arxiv.org/pdf/1706.03762"}'
```

`test/worker.mjs` runs the module under Node's WASI instead, answering HTTP from a fixtures file, or with `curl` when none is given.

## Licenses

Readability is under the Apache License 2.0, text-encoding under the Unlicense or the Apache License 2.0, linkedom under the ISC license, and Turndown under the MIT license.
