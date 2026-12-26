# The restyle: what is open

> Record: content as of commit `26a39a84`, 2026-12-25.

The new look is built, with seven styles for the filter panel that can be switched while the app runs. Its rules are in [WINDOW](../reference/WINDOW.md). What is left are choices of the owner and a few small things. The file goes when they are made.

## The owner chooses

| Question | Today |
|---|---|
| **Which filter style stays?** The other six go with their code, words and tests; the stored setting stays readable | Seven, "One line per filter" by default |
| "Close" as a word or as × at the top right of the panels | The word, with a tooltip |
| The bar while the app opens: 22 or 24 px high, and its brighter blue | 24 px, `#4a90e2` |
| "Clear filters" as an × in a narrow window | Always the words |
| The top bar keeps 120 px for the path and measures the count by the folder's total | So |
| The line icons in the viewer's rating bar for similar images, border mark and turns | So. Verdicts, fix and stars are signs as before |
| A dot for unread on the failed files of an inbox entry too | On entries only |
| A clear edge around the name field in "Save view" | Only while it has the keys |
| The reason in a box of its own when the catalog can't be opened | Plain text |

## Small things

- **The log's font:** it asks for `monospace`. Planned is Consolas, Menlo, then `monospace`, from Rust (`monoFamily`).
- **The log's scroll bar** is one of its own, where every other list but the grid has `SlimScrollBar`. It moves to that, or the rule gets an exception.
- **The log keeps the newest line in view** when its details open. No test covers it.
- **A test for sizes, gaps and corners,** as there is one for colours (`crates/desktop-shared/src/qml_text.rs`).
- **The narrow status bar** gives up width at two fixed widths, not step by step as the top bar does.
- **Never looked at in a real window:** a resize by hand with the photo held in place; the pointer and the tooltips on Windows.
