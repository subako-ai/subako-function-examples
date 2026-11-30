// Decodes a response body as a browser would pick its encoding: a byte order
// mark, then the content-type header's charset, then for HTML a <meta>
// charset near the start, else UTF-8. The runtime's TextDecoder knows only
// UTF-8; Shift_JIS, EUC-JP, GBK, Big5, windows-1252 and the rest come from
// the text-encoding polyfill, loaded only when a page needs it.

/** The encoding's WHATWG name, from a label such as `Shift_JIS` or `utf8`. */
function label(name: string): string {
	return name.trim().toLowerCase().replace(/^["']|["']$/g, "");
}

function sniff(bytes: Uint8Array, contentType: string | undefined, html: boolean): string {
	if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) return "utf-8";
	if (bytes[0] === 0xfe && bytes[1] === 0xff) return "utf-16be";
	if (bytes[0] === 0xff && bytes[1] === 0xfe) return "utf-16le";
	const header = /charset\s*=\s*([^;\s]+)/i.exec(contentType ?? "");
	if (header) return label(header[1]!);
	if (html) {
		// The first 1024 bytes, as Latin-1 so every byte is one character.
		const head = String.fromCharCode(...bytes.subarray(0, 1024));
		const meta = /<meta[^>]+charset\s*=\s*["']?\s*([\w.:-]+)/i.exec(head);
		if (meta) return label(meta[1]!);
	}
	return "utf-8";
}

/** The body as text, in the encoding found. */
export async function decode(bytes: Uint8Array, contentType: string | undefined, html: boolean): Promise<string> {
	const encoding = sniff(bytes, contentType, html);
	if (encoding !== "utf-8" && encoding !== "utf8") return legacy(encoding, bytes);
	try {
		return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
	} catch {
		// An HTML page that names no encoding and isn't UTF-8 is most likely windows-1252.
		const named = /charset/i.test(contentType ?? "");
		return html && !named ? legacy("windows-1252", bytes) : new TextDecoder("utf-8").decode(bytes);
	}
}

async function legacy(encoding: string, bytes: Uint8Array): Promise<string> {
	const { TextDecoder: Polyfill } = await import("text-encoding");
	let decoder;
	try {
		decoder = new Polyfill(encoding);
	} catch {
		// A label the polyfill doesn't know: UTF-8, with bad bytes replaced.
		return new TextDecoder("utf-8").decode(bytes);
	}
	return decoder.decode(bytes);
}
