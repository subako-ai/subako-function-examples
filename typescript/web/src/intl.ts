// QuickJS has no Intl. linkedom's CSS parser (cssomnom) makes one
// Intl.NumberFormat as it loads, to print numbers in CSS values without
// grouping and with at most six decimals; this stands in for that use only.
// Imported before linkedom, so it is in place when linkedom loads.
const scope = globalThis as { Intl?: unknown };
scope.Intl ??= {
	NumberFormat: class {
		readonly #digits: number;
		constructor(_locale?: string, options?: { maximumFractionDigits?: number }) {
			this.#digits = options?.maximumFractionDigits ?? 3;
		}
		format(value: number): string {
			return String(Number(value.toFixed(this.#digits)));
		}
	},
};
