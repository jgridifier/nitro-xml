<!-- SPDX-License-Identifier: MIT -->
# Equations

PowerPoint's **Insert > Equation** (#1441) works the way Office's equation editor does: you type the equation as
linear text and it builds up as you type. The same text goes in through the engine command, so an agent writes an
equation as plain text and gets a real Office equation back.

## Typing an equation

| Type | Builds |
| --- | --- |
| `a/b` | a fraction; `(a+b)/2` stacks `a+b` over 2 |
| `x^2`, `x_i`, `x_i^2` | scripts |
| `√x`, `√(n&x)`, `∛x` | roots |
| `∑_(k=0)^n▒k`, `∫_0^1▒f(x)dx` | sums and integrals with their limits (`▒` starts the body) |
| `(…)`, `[…]`, `{…}`, `|…|` | brackets that grow with their content |
| `■(a&b@c&d)` | a matrix (`&` between columns, `@` between rows) |
| `sin⁡x`, `lim┬(n→∞)⁡a_n` | functions, upright, with a limit under the name |
| `x̂`, `x̅` | accents (type the combining character after the letter) |
| `"if "` | plain text |
| `\alpha`, `\pm`, `\infty`, `\le`, `\to` | symbols, from Office's Math AutoCorrect list |

`〖…〗` groups without drawing brackets. `\` before a structure character takes it as typed (`\/` is a slash).
Anything the editor cannot build stays as typed text instead of becoming a wrong equation.

## From code and agents

- `insert.equation={"linear":"x=(-b±√(b^2-4ac))/2a"}` adds a text box holding the equation, centred on the slide (give
  `x` and `y` for its centre), and selects it. `{"builtin":"Quadratic Formula"}` takes one of the gallery's equations.
- `equation.edit={"linear":"E=mc^2"}` changes the selected equation.
- An equation shape's text is its linear text: `set_shape_text` (agent kit) or typing in it changes the equation.
- `applyEdit({ command: "addEquation", slideIndex: 0, linear: "e^(iπ)+1=0", x: 480, y: 270 })` adds one to any slide
  without touching the selection (`x`, `y` are its centre in px; `builtin` works here too), and
  `{ command: "setEquation", slideIndex, elementId, linear }` changes one. The agent kit has them as `add_equation` and
  `set_equation`, and edit scripts take them as `addEquation` and `setEquation` ops.

SmartArt has the same pair: `addSmartArt` (`layout`: blockList, verticalBlockList, process, cycle, orgChart or venn;
`items`: strings, or `{ text, level }` for sub-items; or `text` with a tab per level) and `setSmartArt` (new `items`,
`text` or `layout` for an existing diagram), refused with `smartart_layout`, `smartart_empty`, `smartart_too_many` or
`smartart_not_selected`.

Refusals: `equation_empty`, `equation_too_long` (over 4000 characters), `equation_builtin`, `equation_not_selected`,
and `id_in_use` when `addEquation` or `addSmartArt` is given an id the slide already has.

## In the file

The save writes the equation as Office Math (`a14:m` holding `m:oMathPara`) in the Choice of an `mc:AlternateContent`,
as PowerPoint does, with the linear text in the Fallback for apps that have no equations. An equation made in desktop
PowerPoint opens as one: its linear text is what you edit. One the model does not fully cover (a pre-script, a custom
separator) is drawn but kept as it is, not rewritten.

## In Word

Word documents show their equations built up on the page: fractions sit across the line, scripts and limits are set
smaller, brackets grow with what they hold, and an equation on its own line (`m:oMathPara`) is centred unless the
paragraph says otherwise. **Insert > Equation** works in Word too: it puts the equation at the cursor (on its own line,
displayed, when the paragraph is empty; inline otherwise), and with the cursor beside an equation the dialog opens on
it and Update changes it. From code: `insert.equation={"linear":"…"}` and `equation.edit={"linear":"…"}`, or the
`insertEquation` / `editEquation` commands with `blockIndex` and `offset`. Typing around an equation keeps it in place
when the document is saved. The equation is laid out by the engine's own typesetter (`typeset`, drawn as SVG), so the
page reserves exactly the room it draws in, and assistive tech reads it as its linear text. One the reader cannot make
sense of still shows as a marker, and the file keeps it as it was.

The engine is `nitro-xml-render/src/math`, shared by PowerPoint and Word.
