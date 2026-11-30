// Turndown's browser build, which converts the DOM it is given instead of
// bundling a DOM of its own.
declare module "turndown/lib/turndown.browser.es.js" {
	import TurndownService from "turndown";
	export default TurndownService;
}

// The WHATWG encodings polyfill, used for pages that aren't UTF-8.
declare module "text-encoding" {
	export class TextDecoder {
		constructor(label?: string, options?: { fatal?: boolean });
		decode(input?: Uint8Array): string;
	}
}
