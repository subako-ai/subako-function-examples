// Runs dist/ (npm run build first) the way the worker does, with HTTP
// answered from test/fixtures/fixtures.json.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const ROOT = join(import.meta.dirname, "..");
const META = {
	"io.modelcontextprotocol/protocolVersion": "2026-07-28",
	"io.modelcontextprotocol/clientCapabilities": {},
};

/** Calls read_url once; the result, and the Volume it ran with. */
function readUrl(args) {
	const volume = mkdtempSync(join(tmpdir(), "web-volume-"));
	const request = {
		jsonrpc: "2.0",
		id: 1,
		method: "tools/call",
		params: { _meta: META, name: "read_url", arguments: args },
	};
	const run = spawnSync(
		process.execPath,
		[join(ROOT, "test", "worker.mjs"), join(ROOT, "dist"), volume, join(ROOT, "test", "fixtures", "fixtures.json")],
		{ input: `${JSON.stringify(request)}\n`, encoding: "utf8" },
	);
	const line = run.stdout.split("\n").find((l) => l.startsWith("{"));
	assert.ok(line, `no answer: ${run.stderr}`);
	return { result: JSON.parse(line).result, volume };
}

function structured(args) {
	const { result, volume } = readUrl(args);
	assert.notEqual(result.isError, true, JSON.stringify(result.content));
	return { ...result.structuredContent, volume };
}

test("an article: redirects followed, clutter left out, links made absolute", () => {
	const page = structured({ url: "https://example.test/old-post" });
	assert.equal(page.url, "https://example.test/blog/2026/cold-starts");
	assert.equal(page.content, "article");
	assert.equal(page.site_name, "Example Blog");
	assert.equal(page.byline, "Ada Example");
	assert.equal(page.lang, "en");
	const markdown = page.markdown.text;
	assert.equal(page.markdown.truncated, false);
	assert.match(markdown, /\[the setup guide\]\(https:\/\/example\.test\/blog\/docs\/setup\.html\)/);
	// An in-page link keeps its text only.
	assert.match(markdown, / and the results below/);
	assert.doesNotMatch(markdown, /Archive of every post|Copyright|script text|color: red/);
});

test("tables, code, lists and images in GitHub-Flavored Markdown", () => {
	const markdown = structured({ url: "https://example.test/blog/2026/cold-starts" }).markdown.text;
	assert.match(
		markdown,
		/\| Runtime \| Small \| Large \|\n\| --- \| --- \| --- \|\n\| wasmtime \| 12 ms \| 48 ms \|\n\| node \| 31 ms \\\| both \|  \|/,
	);
	assert.match(markdown, /```\nfor i in \$\(seq 50\); do\n {2}\.\/run\.sh \| tail -1\ndone\n```/);
	assert.match(markdown, /^- Small modules start in \*\*tens of milliseconds\*\*\.$/m);
	assert.match(markdown, /~~seconds~~/);
	assert.match(markdown, /!\[chart\]\(https:\/\/example\.test\/img\/chart\.png\)/);
	assert.doesNotMatch(markdown, /data:image/);
});

test("the whole page, when asked for", () => {
	const page = structured({ url: "https://example.test/blog/2026/cold-starts", content: "page" });
	assert.equal(page.content, "page");
	assert.match(page.markdown.text, /\[Archive of every post\]\(https:\/\/example\.test\/archive\)/);
	assert.doesNotMatch(page.markdown.text, /script text/);
});

test("a Shift_JIS page named in a <meta>", () => {
	const page = structured({ url: "https://example.test/neko" });
	assert.equal(page.title, "吾輩は猫である");
	assert.match(page.markdown.text, /吾輩は猫である。名前はまだ無い。/);
});

test("other text comes back as it is", () => {
	const page = structured({ url: "https://example.test/api/status" });
	assert.equal(page.content, "text");
	assert.equal(page.content_type, "application/json");
	assert.equal(page.markdown.text, '{"ok":true,"calls":3918}');
});

test("a binary body is saved to the Volume, with its type's extension", () => {
	const page = structured({ url: "https://example.test/files/report" });
	assert.equal(page.content, "file");
	assert.equal(page.content_type, "application/pdf");
	assert.match(page.file.path, /^\/volume\/tmp\/web\/.+-report\.pdf$/);
	const saved = readFileSync(join(page.volume, page.file.path.replace("/volume/", "")));
	assert.equal(saved.length, page.file.bytes);
	assert.equal(saved.subarray(0, 5).toString(), "%PDF-");
});

test("Markdown written to a file, and inline output cut at max_chars", () => {
	const file = structured({
		url: "https://example.test/blog/2026/cold-starts",
		output: { type: "file", path: "/volume/data/notes/cold-starts.md" },
	});
	assert.equal(file.markdown.type, "file");
	const written = readFileSync(join(file.volume, "data/notes/cold-starts.md"), "utf8");
	assert.equal(written.length, file.markdown.chars);
	assert.match(written, /^We measured/);

	const cut = structured({ url: "https://example.test/blog/2026/cold-starts", max_chars: 1000 });
	assert.equal(cut.markdown.truncated, true);
	assert.equal(cut.markdown.text.length, 1000);
	assert.equal(cut.markdown.chars, written.length);
});

test("error statuses and redirect loops fail the call, leaving nothing behind", () => {
	for (const [url, message] of [
		["https://example.test/missing", "https://example.test/missing answered 404"],
		["https://example.test/loop", "more than 10 redirects from https://example.test/loop"],
	]) {
		const { result, volume } = readUrl({ url });
		assert.equal(result.isError, true);
		assert.equal(result.content[0].text, message);
		const downloads = join(volume, "tmp/web");
		assert.deepEqual(existsSync(downloads) ? readdirSync(downloads) : [], []);
	}
});

