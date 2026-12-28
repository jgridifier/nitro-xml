// SPDX-License-Identifier: MIT
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { keyTurns } from '../lazy/key-turns.js';

/** A document with a selection: the first letter to run replaces it, which takes the engine a moment. */
const editor = () => {
	const turns = keyTurns();
	const st = { text: 'Plain text', selected: false, turns };
	st.type = async (ch) => {
		const turn = turns.next();
		for (let wait; (wait = turns.ahead(turn)); ) await wait;
		if (!st.selected) return void (st.text += ch);
		const release = turns.hold(turn);
		await new Promise((r) => setTimeout(r, 2));
		st.text = ch;
		st.selected = false;
		release();
	};
	return st;
};

test('letters typed fast over a selection made a moment before all arrive', async () => {
	// Catches: Shift+Home then "Solo" at full speed leaving "o": every letter waited for the selection, and then each one replaced it.
	const ed = editor();
	const release = ed.turns.hold(ed.turns.next());
	const typed = [...'Solo'].map(ed.type);
	await new Promise((r) => setTimeout(r, 2));
	ed.selected = true;
	release();
	await Promise.all(typed);
	assert.equal(ed.text, 'Solo');
});

test('a caret move pressed after held letters waits for them, not they for it', { timeout: 2000 }, async () => {
	// Catches: End pressed while a selection replace runs waiting for the letters before it, and they for End: no key ever arrives again.
	const ed = editor();
	ed.selected = true;
	const typed = [...'ab'].map(ed.type);
	const end = ed.turns.hold(ed.turns.next());
	const after = ed.type('c');
	await Promise.all(typed);
	assert.equal(ed.text, 'ab');
	end();
	await after;
	assert.equal(ed.text, 'abc');
});
