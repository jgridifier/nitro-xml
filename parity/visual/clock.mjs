// SPDX-License-Identifier: MIT
/**
 * Pin the page clock for both sides of a visual case to the harness date the Rust parity gates use
 * (`clock::pin_harness_clock`: 2026-10-03 12:00 local).
 *
 * Catches: conditional formats on `MONTH(TODAY())` (poi-ConditionalFormattingSamples sheet2 A3:A23,
 * sheet17 A3:D23) highlighting different cells each month, so a hard-gated render drifted from its
 * reference with no code change (#1265). Only `Date` is fixed; timers still run, and the product
 * itself always reads the live clock.
 */
export const HARNESS_NOW = new Date(2026, 9, 3, 12, 0, 0);

export async function pinHarnessClock(context) {
	await context.clock.setFixedTime(HARNESS_NOW);
}
