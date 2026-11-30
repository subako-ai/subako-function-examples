// Runs the built package as the function worker does: /package is
// dist/assets, /volume a directory, stdin and stdout the process's own.
// subako_http answers from a fixtures file when one is given, and otherwise
// fetches for real with curl.
//
// node test/worker.mjs <dist> <volume> [fixtures.json]
//
// A fixtures file maps URLs to responses: {"status", "headers", "body"} with
// the body as text, or "file" naming a file beside the fixtures file.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { WASI } from "node:wasi";

process.removeAllListeners("warning");
const [dist, volume, fixturesPath] = process.argv.slice(2);
const fixtures = fixturesPath === undefined ? undefined : JSON.parse(readFileSync(fixturesPath, "utf8"));
const wasi = new WASI({
	version: "preview1",
	args: ["module"],
	env: {},
	preopens: { "/package": join(dist, "assets"), "/volume": volume },
	returnOnExit: true,
});

/** The worker's answer: the body inline when it is UTF-8 up to 256 KiB, or in the file asked for. */
function respond(request, status, headers, body) {
	if (request.output?.type === "file") {
		const file = join(volume, request.output.path.replace(/^\/volume\//, ""));
		mkdirSync(dirname(file), { recursive: true });
		writeFileSync(file, body);
		return { ok: { status, headers, body: { type: "file", path: request.output.path, bytes: body.length } } };
	}
	if (body.length > 256 * 1024) return { error: { kind: "too_large", message: "the body is over 256 KiB" } };
	try {
		const text = new TextDecoder("utf-8", { fatal: true }).decode(body);
		return { ok: { status, headers, body: { type: "inline", text } } };
	} catch {
		return { error: { kind: "not_text", message: "the body is not UTF-8" } };
	}
}

function fromFixtures(request) {
	const fixture = fixtures[request.url];
	if (fixture === undefined) return respond(request, 404, { "content-type": "text/plain" }, Buffer.from("not found"));
	const body =
		fixture.file === undefined ? Buffer.from(fixture.body ?? "") : readFileSync(join(dirname(fixturesPath), fixture.file));
	return respond(request, fixture.status ?? 200, fixture.headers ?? {}, body);
}

function fromNetwork(request) {
	const out = join(volume, ".curl-body");
	const args = ["-sS", "-D", "-", "-o", out, "-X", request.method, "--max-time", "30"];
	if (request.follow_redirects !== false) args.push("-L");
	for (const [name, value] of Object.entries(request.headers)) args.push("-H", `${name}: ${value}`);
	args.push(request.url);
	let head;
	try {
		head = execFileSync("curl", args, { encoding: "utf8" });
	} catch (error) {
		return { error: { kind: "connection", message: String(error.stderr || error.message).trim() } };
	}
	// The last block of headers is the final response's.
	const blocks = head.trim().split(/\r?\n\r?\n/);
	const lines = blocks[blocks.length - 1].split(/\r?\n/);
	const headers = {};
	for (const line of lines.slice(1)) {
		const colon = line.indexOf(":");
		if (colon <= 0) continue;
		const name = line.slice(0, colon).trim().toLowerCase();
		const value = line.slice(colon + 1).trim();
		headers[name] = name in headers ? `${headers[name]}, ${value}` : value;
	}
	return respond(request, Number(lines[0].split(" ")[1]), headers, readFileSync(out));
}

let memory;
let pending = new Uint8Array();
const subako_http = {
	request(ptr, len) {
		const request = JSON.parse(new TextDecoder().decode(new Uint8Array(memory.buffer, ptr, len)));
		const answer = fixtures === undefined ? fromNetwork(request) : fromFixtures(request);
		pending = new TextEncoder().encode(JSON.stringify(answer));
		return pending.length;
	},
	read_response(ptr, len) {
		new Uint8Array(memory.buffer, ptr, len).set(pending.subarray(0, len));
		return 0;
	},
};
const module = await WebAssembly.compile(readFileSync(join(dist, "module.wasm")));
const instance = await WebAssembly.instantiate(module, { ...wasi.getImportObject(), subako_http });
memory = instance.exports.memory;
process.exitCode = wasi.start(instance);
