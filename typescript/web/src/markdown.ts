// HTML to GitHub-Flavored Markdown with Turndown, plus rules for what it
// leaves to plugins or does differently: tables, strikethrough and task
// lists, every <pre> as code (Turndown takes only <pre><code>), links without
// titles, and list items marked with one space.
import TurndownService from "turndown/lib/turndown.browser.es.js";

import type { El } from "./dom.js";

const turndown = new TurndownService({
	headingStyle: "atx",
	codeBlockStyle: "fenced",
	bulletListMarker: "-",
	emDelimiter: "*",
	hr: "---",
});

turndown.addRule("strikethrough", {
	filter: ["del", "s", "strike"],
	replacement: (content: string) => `~~${content}~~`,
});

turndown.addRule("taskListItem", {
	filter: (node: El) => node.nodeName === "INPUT" && node.getAttribute("type") === "checkbox" && node.closest("li"),
	replacement: (_content: string, node: El) => (node.hasAttribute("checked") ? "[x] " : "[ ] "),
});

// An image without a source (a data: URL, or none) leaves its alt text.
turndown.addRule("imageWithoutSource", {
	filter: (node: El) => node.nodeName === "IMG" && !node.getAttribute("src"),
	replacement: (_content: string, node: El) => node.getAttribute("alt") ?? "",
});

// Links without their title attributes, which mostly repeat the text, and
// none at all for links with nothing in them, such as icon buttons.
turndown.addRule("link", {
	filter: (node: El) => node.nodeName === "A" && node.getAttribute("href"),
	replacement: (content: string, node: El) => {
		const text = content.trim();
		if (text === "") return "";
		const href = node.getAttribute("href").replace(/[()]/g, (c: string) => `\\${c}`);
		return `[${text}](${href})`;
	},
});

/** The language a code block names in its or its wrapper's class. */
function language(pre: El): string {
	const classes = [pre, pre.firstElementChild, pre.parentNode]
		.map((node) => node?.getAttribute?.("class") ?? "")
		.join(" ");
	const match = /(?:^|\s)(?:language-|lang-|highlight-source-|brush:\s*)([\w+#-]+)/.exec(classes);
	return match?.[1] ?? "";
}

// Every <pre> is a fenced code block, with its text as it is: Turndown's own
// rule takes only <pre><code>, and sites such as GitHub use bare <pre>.
turndown.addRule("codeBlock", {
	filter: "pre",
	replacement: (_content: string, node: El) => {
		const code = node.textContent.replace(/\n$/, "");
		// A fence longer than any run of backticks in the code.
		const longest = Math.max(2, ...(code.match(/`+/g) ?? []).map((run: string) => run.length));
		const fence = "`".repeat(longest + 1);
		return `\n\n${fence}${language(node)}\n${code}\n${fence}\n\n`;
	},
});

// List items marked with one space, not Turndown's three.
turndown.addRule("listItem", {
	filter: "li",
	replacement: (content: string, node: El) => {
		const parent = node.parentNode;
		let marker = "-";
		if (parent?.nodeName === "OL") {
			const start = Number.parseInt(parent.getAttribute("start") ?? "1", 10);
			const index = [...parent.children].filter((child: El) => child.nodeName === "LI").indexOf(node);
			marker = `${(Number.isFinite(start) ? start : 1) + index}.`;
		}
		const body = content
			.replace(/^\n+/, "")
			.replace(/\n+$/, "\n")
			.replace(/\n/gm, `\n${" ".repeat(marker.length + 1)}`);
		const next = node.nextSibling && !/\n$/.test(body) ? "\n" : "";
		return `${marker} ${body}${next}`;
	},
});

/** The table a row or cell belongs to. */
function tableOf(node: El): El | null {
	let parent = node.parentNode;
	while (parent !== null && parent.nodeName !== "TABLE") parent = parent.parentNode;
	return parent;
}

/** A table that holds tables is layout: its cells become plain blocks. */
function isLayout(table: El | null): boolean {
	return table === null || table.querySelector("table") !== null;
}

function span(cell: El): number {
	const value = Number.parseInt(cell.getAttribute("colspan") ?? "1", 10);
	return Number.isFinite(value) && value > 1 ? Math.min(value, 100) : 1;
}

function cells(row: El): El[] {
	return [...row.children].filter((cell: El) => cell.nodeName === "TD" || cell.nodeName === "TH");
}

turndown.addRule("tableCell", {
	filter: ["th", "td"],
	replacement: (content: string, node: El) => {
		if (isLayout(tableOf(node))) return `\n\n${content}\n\n`;
		const text = content
			.trim()
			.replace(/\n+/g, "<br>")
			.replace(/\|/g, "\\|");
		// A spanned cell is followed by empty ones, so the columns line up.
		return `${text} |${"  |".repeat(span(node) - 1)} `;
	},
});

turndown.addRule("tableRow", {
	filter: "tr",
	replacement: (content: string, node: El) => {
		const table = tableOf(node);
		if (isLayout(table)) return content;
		const rows: El[] = table.rows;
		const columns = Math.max(...rows.map((row) => cells(row).reduce((sum, cell) => sum + span(cell), 0)));
		const own = cells(node).reduce((sum, cell) => sum + span(cell), 0);
		let line = `| ${content.trim()}${" |".repeat(Math.max(0, columns - own))}`;
		// GFM's first row is always the header.
		if (rows[0] === node) line += `\n|${" --- |".repeat(columns)}`;
		return `\n${line}`;
	},
});

turndown.addRule("tableSection", {
	filter: ["thead", "tbody", "tfoot"],
	replacement: (content: string) => content,
});

turndown.addRule("tableCaption", {
	filter: "caption",
	replacement: () => "",
});

turndown.addRule("table", {
	filter: "table",
	replacement: (content: string, node: El) => {
		if (isLayout(node)) return `\n\n${content}\n\n`;
		if (node.rows.length === 0) return "";
		const caption = node.querySelector("caption")?.textContent.trim();
		return `\n\n${caption ? `${caption}\n\n` : ""}${content.trim()}\n\n`;
	},
});

/** The element's content as Markdown. */
export function toMarkdown(element: El): string {
	return turndown
		.turndown(element)
		.replace(/\n{3,}/g, "\n\n")
		.trim();
}
