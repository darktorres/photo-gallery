# A second reverse image search

> Record: content as of commit `26a39a84`, 2026-12-25.

Another free search beside Yandex ([REVERSE_SEARCH](../reference/REVERSE_SEARCH.md)). Nothing is built. It is under Later in the [roadmap](../ROADMAP.md) and waits for the owner's choice.

**Fixed:** nothing paid; the photo is uploaded to the engine's own page and the answer is read, as with Yandex. The photo goes out without its details (stage 1).

| Engine | What to expect. Not tried here |
|---|---|
| **SauceNAO** | Free key with a daily limit, or its form. For anime and drawings |
| **IQDB** | A form and a plain page. For anime and drawings. The simplest |
| Ascii2d | A form and a plain page. Japanese drawings |
| TinEye's page | A form and a plain page. Good at the same picture in other sizes. May be limited |
| Google Lens, Bing, Baidu | Pages built by script, with strong checks for robots. Bing's interface for programs ended in August 2025 |
| Karma Decay | Only what was posted on Reddit |

**The owner decides:**

1. Which engine, if any. SauceNAO and IQDB look best to begin with.
2. Whether reading an engine's page without its leave is accepted, as it was for Yandex.
3. Whether every photo may be sent, or only those the user picks for it.

**Then:** the chosen engine is tried with a made-up picture: how it takes the upload, what can be read without script, when it asks for a captcha, and its terms and limits. The result goes into [REVERSE_SEARCH](../reference/REVERSE_SEARCH.md) before anything is built. No test with many requests without asking. Its check for a captcha must not look for a word anywhere in the answer, as Yandex's does ([OPEN_ITEMS](OPEN_ITEMS.md)).
