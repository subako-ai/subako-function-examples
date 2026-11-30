// HTML parsed with linkedom, plus what linkedom lacks that Readability and
// the Markdown rules use, and the clean-up both modes share.
import { parseHTML } from "linkedom";

/** linkedom's document, typed loosely: the runtime has no DOM types. */
// oxlint-disable-next-line typescript/no-explicit-any
export type Doc = any;
// oxlint-disable-next-line typescript/no-explicit-any
export type El = any;

const { document: blank } = parseHTML("<!doctype html><html><body></body></html>");

// HTMLTableElement.rows: the table's own rows, directly in it or in its
// thead, tbody and tfoot, and not a nested table's.
Object.defineProperty(Object.getPrototypeOf(blank.createElement("table")), "rows", {
	configurable: true,
	get(this: El) {
		const rows: El[] = [];
		for (const child of this.children) {
			if (child.localName === "tr") rows.push(child);
			else if (["thead", "tbody", "tfoot"].includes(child.localName)) {
				for (const row of child.children) if (row.localName === "tr") rows.push(row);
			}
		}
		return rows;
	},
});

/** Elements that are never content, in either mode. <meta> stays: Readability reads it. */
const NOT_CONTENT = "script, style, noscript, template, iframe, object, embed, canvas, dialog";

/**
 * `html` as a document at `url`: relative links and image sources made
 * absolute (after any `<base href>`), and scripts, styles and embeds removed.
 */
export function parseDocument(html: string, url: string): Doc {
	const { document } = parseHTML(html);
	let base = url;
	const href = document.querySelector("base[href]")?.getAttribute("href");
	if (href) base = absolute(href, url) ?? url;
	// Readability resolves links against these too; a browser's document has them.
	Object.defineProperty(document, "documentURI", { value: url });
	Object.defineProperty(document, "baseURI", { value: base });

	for (const element of document.querySelectorAll(NOT_CONTENT)) element.remove();
	for (const link of document.querySelectorAll("a[href]")) {
		const target = link.getAttribute("href");
		// In-page links mean nothing once the page is Markdown.
		if (target.startsWith("#")) link.removeAttribute("href");
		else if (target.trim().toLowerCase().startsWith("javascript:")) link.removeAttribute("href");
		else {
			const resolved = absolute(target, base);
			if (resolved === undefined) link.removeAttribute("href");
			else link.setAttribute("href", resolved);
		}
	}
	for (const image of document.querySelectorAll("img")) {
		// Lazy-loading pages keep the real source in a data- attribute.
		const source =
			image.getAttribute("data-src") ?? image.getAttribute("data-original") ?? image.getAttribute("src") ?? "";
		const resolved = source.startsWith("data:") ? undefined : absolute(source, base);
		if (resolved === undefined) image.removeAttribute("src");
		else image.setAttribute("src", resolved);
	}
	return document;
}

function absolute(reference: string, base: string): string | undefined {
	if (reference.trim() === "") return undefined;
	try {
		return new URL(reference.trim(), base).href;
	} catch {
		return undefined;
	}
}
