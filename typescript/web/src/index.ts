// A Subako function package that reads web pages: a URL's main content as
// Markdown, found with Mozilla's Readability (Firefox's Reader View) on a
// linkedom DOM and converted with Turndown. Requests go through the worker,
// which applies the function's network setting.
import "./intl.js";
import { Readability } from "@mozilla/readability";
import { fs, http, serve, tool } from "@subako-ai/function-sdk";
import { z } from "zod";

import { decode } from "./charset.js";
import { type El, parseDocument } from "./dom.js";
import { toMarkdown } from "./markdown.js";

const MAX_REDIRECTS = 10;
const TIMEOUT_MS = 30_000;
const DOWNLOADS = "/volume/tmp/web";
const HEADERS = {
	accept: "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.8",
	"accept-language": "en,ja;q=0.9,*;q=0.5",
	"user-agent": "Mozilla/5.0 (compatible; SubakoWeb/0.1; +https://subako.ai)",
};

type Fetched =
	| { kind: "html" | "text"; url: string; contentType: string; text: string }
	| { kind: "file"; url: string; contentType: string; path: string; bytes: number };

/**
 * GETs `url`, following redirects here so the final URL is known: relative
 * links resolve against it. Bodies are saved to the Volume, since the worker
 * returns only UTF-8 up to 256 KiB inline; text is read back and removed,
 * and anything else is left there for other tools.
 */
async function get(url: string): Promise<Fetched> {
	fs.mkdir(DOWNLOADS);
	for (let hop = 0; hop <= MAX_REDIRECTS; hop++) {
		const path = `${DOWNLOADS}/${Date.now().toString(36)}-${fileName(url)}`;
		const response = await http.request({
			url,
			headers: HEADERS,
			followRedirects: false,
			timeoutMs: TIMEOUT_MS,
			saveTo: path,
		});
		const header = response.headers["content-type"];
		const contentType = mediaType(header);
		const location = response.headers.location;
		if (response.status >= 300 && response.status < 400 && location !== undefined) {
			fs.remove(path);
			url = new URL(location, url).href;
			continue;
		}
		if (response.status < 200 || response.status >= 300) {
			fs.remove(path);
			throw new Error(`${url} answered ${response.status}`);
		}
		const bytes = fs.readBytes(path);
		const kind = classify(contentType, bytes);
		if (kind === "file") {
			// A name without an extension gets the type's, so other tools know the file.
			const extension = EXTENSIONS[contentType];
			if (extension === undefined || path.toLowerCase().endsWith(`.${extension}`)) {
				return { kind, url, contentType, path, bytes: bytes.length };
			}
			fs.writeBytes(`${path}.${extension}`, bytes);
			fs.remove(path);
			return { kind, url, contentType, path: `${path}.${extension}`, bytes: bytes.length };
		}
		fs.remove(path);
		return { kind, url, contentType: contentType || "text/html", text: await decode(bytes, header, kind === "html") };
	}
	throw new Error(`more than ${MAX_REDIRECTS} redirects from ${url}`);
}

/** The URL's last path segment, safe as a file name. */
function fileName(url: string): string {
	let segment = new URL(url).pathname.split("/").pop() ?? "";
	try {
		segment = decodeURIComponent(segment);
	} catch {
		// Kept as it is.
	}
	return segment.replace(/[^\w.-]+/g, "_").slice(-100) || "index";
}

/** `text/html; charset=utf-8` as `text/html`. */
function mediaType(header: string | undefined): string {
	return (header ?? "").split(";")[0]!.trim().toLowerCase();
}

const EXTENSIONS: Record<string, string> = {
	"application/pdf": "pdf",
	"application/msword": "doc",
	"application/vnd.openxmlformats-officedocument.wordprocessingml.document": "docx",
	"application/vnd.ms-excel": "xls",
	"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet": "xlsx",
	"application/vnd.ms-powerpoint": "ppt",
	"application/vnd.openxmlformats-officedocument.presentationml.presentation": "pptx",
	"application/epub+zip": "epub",
	"application/zip": "zip",
	"image/png": "png",
	"image/jpeg": "jpg",
	"image/gif": "gif",
	"image/webp": "webp",
};

const TEXT_TYPES = /^(text\/|application\/(json|xml|javascript|ecmascript|x-ndjson|ld\+json|rss\+xml|atom\+xml|x-yaml|yaml|toml)$|application\/[\w.-]+\+(json|xml)$)/;

function classify(contentType: string, bytes: Uint8Array): Fetched["kind"] {
	if (contentType === "text/html" || contentType === "application/xhtml+xml") return "html";
	if (TEXT_TYPES.test(contentType)) return "text";
	// No type, or a generic one: look at the start of the body.
	if (contentType === "" || contentType === "application/octet-stream") {
		const head = String.fromCharCode(...bytes.subarray(0, 512));
		if (/^\s*(<!doctype html|<html|<head|<body)/i.test(head)) return "html";
	}
	return "file";
}

/** An excerpt as one line of at most 300 characters. */
function brief(text: string | null | undefined): string | null {
	const line = (text ?? "").replace(/\s+/g, " ").trim();
	if (line === "") return null;
	return line.length > 300 ? `${line.slice(0, 299)}…` : line;
}

interface Page {
	content: "article" | "page";
	markdown: string;
	title: string | null;
	byline: string | null;
	site_name: string | null;
	published_time: string | null;
	lang: string | null;
	excerpt: string | null;
}

function readHtml(html: string, url: string, mode: "article" | "page"): Page {
	const document = parseDocument(html, url);
	const lang: string | null = document.documentElement?.getAttribute("lang") || null;
	const pageTitle: string | null = document.title?.trim() || null;
	if (mode === "article") {
		// Readability changes the document it reads, so it gets its own copy.
		const article = new Readability<El>(document.cloneNode(true), { serializer: (node: El) => node }).parse();
		if (article?.content) {
			return {
				content: "article",
				markdown: toMarkdown(article.content),
				title: article.title || pageTitle,
				byline: article.byline || null,
				site_name: article.siteName || null,
				published_time: article.publishedTime || null,
				lang: article.lang || lang,
				excerpt: brief(article.excerpt),
			};
		}
	}
	// No article found, or the whole page asked for.
	return {
		content: "page",
		markdown: toMarkdown(document.body ?? document.documentElement),
		title: pageTitle,
		byline: null,
		site_name: null,
		published_time: null,
		lang,
		excerpt: null,
	};
}

const markdownOutput = z.discriminatedUnion("type", [
	z.object({
		type: z.literal("inline"),
		text: z.string(),
		chars: z.number().describe("the whole Markdown's length"),
		truncated: z.boolean().describe("true when text stops at max_chars"),
	}),
	z.object({ type: z.literal("file"), path: z.string(), chars: z.number() }),
]);

const readUrl = tool({
	name: "read_url",
	description:
		"Read a web page: fetch an https URL and return its main content as Markdown, with navigation, ads and other clutter left out (Mozilla's Readability, as in Firefox's Reader View). Plain text, JSON and other text responses come back as they are; PDFs, images and other binary files are saved to the Volume instead. JavaScript doesn't run, so pages that build their content with scripts come back mostly empty.",
	input: z.object({
		url: z.string().describe("the https URL to read"),
		content: z
			.enum(["article", "page"])
			.default("article")
			.describe(
				'"article" (the default) keeps only the main content; "page" converts the whole page, for listings, link collections and other pages without one main article. An article that can\'t be found falls back to the page',
			),
		output: z
			.discriminatedUnion("type", [
				z.object({ type: z.literal("inline") }),
				z.object({
					type: z.literal("file"),
					path: z.string().describe("Volume path for the Markdown, such as /volume/tmp/page.md"),
				}),
			])
			.default({ type: "inline" })
			.describe('{"type": "inline"} (the default) returns the Markdown; {"type": "file", "path": ...} writes it to the Volume'),
		max_chars: z
			.number()
			.int()
			.min(1000)
			.max(200_000)
			.default(40_000)
			.describe("inline output stops after this many characters; write long pages to a file instead"),
	}),
	output: z.object({
		url: z.string().describe("the final URL, after redirects"),
		content_type: z.string(),
		content: z
			.enum(["article", "page", "text", "file"])
			.describe(
				'"article" or "page" for HTML, as converted; "text" for other text returned as it is; "file" for a body saved to the Volume',
			),
		title: z.string().nullable().optional(),
		byline: z.string().nullable().optional(),
		site_name: z.string().nullable().optional(),
		published_time: z.string().nullable().optional(),
		lang: z.string().nullable().optional(),
		excerpt: z.string().nullable().optional(),
		markdown: markdownOutput.optional(),
		file: z
			.object({ path: z.string(), bytes: z.number() })
			.optional()
			.describe("where a body that isn't text was saved; convert documents with anydoc and images with ocr"),
	}),
	run: async ({ url, content, output, max_chars }) => {
		const fetched = await get(url);
		if (fetched.kind === "file") {
			return {
				url: fetched.url,
				content_type: fetched.contentType,
				content: "file" as const,
				file: { path: fetched.path, bytes: fetched.bytes },
			};
		}
		const page = fetched.kind === "html" ? readHtml(fetched.text, fetched.url, content) : undefined;
		const text = page?.markdown ?? fetched.text;
		let markdown: z.infer<typeof markdownOutput>;
		if (output.type === "file") {
			const directory = output.path.slice(0, output.path.lastIndexOf("/"));
			if (directory !== "") fs.mkdir(directory);
			fs.writeText(output.path, text);
			markdown = { type: "file", path: output.path, chars: text.length };
		} else {
			markdown = {
				type: "inline",
				text: text.slice(0, max_chars),
				chars: text.length,
				truncated: text.length > max_chars,
			};
		}
		if (page === undefined) {
			return { url: fetched.url, content_type: fetched.contentType, content: "text" as const, markdown };
		}
		const { markdown: _, ...metadata } = page;
		return { url: fetched.url, content_type: fetched.contentType, ...metadata, markdown };
	},
});

serve([readUrl]);
