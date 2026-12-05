# Reverse image search: free engines besides Yandex

> Record: content as of commit `3ad3fb27`, 2026-12-04.
>
> **Status:** options gathered, nothing built. No engine other than Yandex is in the tree. Every fact about an
> engine below is from a web search or memory, not measured here, unless a row says otherwise.

## Goal

Find a second free reverse image search engine for the photo gallery, to sit beside Yandex. Yandex is the only one
the app uses today (`crates/yandex`, described in `docs/reference/REVERSE_SEARCH.md`).

## Constraints (from the user)

- **No paid options.** That rules out the TinEye API, Google Cloud Vision web detection, Bing (its API is retired
  anyway), Lenso.ai's paid tier, and PimEyes or FaceCheck (face search, paid).
- **The integration pattern is the Yandex one**: upload the photo to the engine's own web endpoint, then parse the
  results page or its JSON. An official API is not required and was not the criterion.

## Criteria for each option

1. Does it have an upload endpoint that a plain HTTP client can call?
2. Are the results parseable without JavaScript (server-rendered HTML, or JSON in the page)?
3. How much anti-bot friction shows up, such as captchas or cookie checks? (Yandex's `yandex.com` showed a captcha
   after a few dozen requests in automated tests. The user reports `yandex.ru` avoided it. Not verified here.)
4. What do the terms of use say about automated access? Every option that is not an official free API is scraping,
   which likely breaks its terms. The same applies to Yandex, which the user has already accepted.

## Options

| Engine | Free? | Official API | Expected pattern | Notes (unverified unless marked) |
|---|---|---|---|---|
| **IQDB** | Yes | No | Form upload, HTML results | Strong for anime and art. Simplest flow expected. Terms not checked. |
| **SauceNAO** | Yes, with a free API key | Yes (key, limits) | Form upload, HTML results; or the API | Free key confirmed by an archived page; daily quota **not confirmed**. Check saucenao.com's API section before building. |
| **Ascii2d** | Yes | No | Form upload, HTML results | Japanese anime and illustration search. Not checked. |
| **Google Lens** | Yes (web) | No public Lens API | JavaScript-heavy upload | Expected strong bot detection. Lens results via third-party tools are scraping. |
| **Bing Visual Search** | Yes (web) | **Retired 2025-08-11** | JavaScript-heavy upload | Web-only. Likely captcha-prone. |
| **TinEye (web)** | Yes (web) | Paid | Upload form, HTML results | Good at exact and near-duplicate matches. Free web search may be capped. The API is out of scope (paid). |
| **Baidu Images** | Yes (web) | No | Upload endpoint, JS-heavy | May need a China-region connection. Likely hard. |
| **Karma Decay** | Yes | No | Reddit only | Only finds Reddit reposts. Narrow use. |
| **Reverse.photos** and browser extensions | Yes | No | Aggregators | Send the photo to several engines at once, so each engine still gets the query. |

Sources for the list: [AlternativeTo: Reverse Image Search category](https://alternativeto.net/category/online-services/reverse-image-search) and [Top 5 Best Free Reverse Image Search Engines (2024)](https://www.free-power-point-templates.com/articles/top-5-best-free-reverse-image-search-engines). The second is from 2024, so the list may be out of date.

## Non-scraping alternative

**Self-hosted perceptual hashing** (pHash, dHash or similar) over the user's own library. It is free, runs locally,
and sends nothing outside the machine. It finds near-duplicates among the user's own photos, not copies on the web.
It is not a substitute for web search, but it has no terms-of-service issue and no privacy cost.

## Open decisions for the user

1. **Which engine, if any, to add?** The expected best starting points are IQDB and SauceNAO, for the reasons in the
   table. Not decided.
2. **Accept scraping terms?** Each web-only engine needs this. Yandex is already in the app on the same basis.
3. **Privacy.** Every web engine receives the photo. Does the user accept that for private photos, or should the
   search only run on photos the user chooses?
4. **Perceptual hashing.** Build it as well, or instead?

## Known issues that affect this work

- `crates/yandex/src/parse.rs:21` checks for the text `showcaptcha` in the whole response body. A successful
  response that only contains that text is reported as a captcha. This is a known open finding in
  `docs/plans/SECURITY_FLOW_REVIEW.md` (around lines 896–905 and 1195–1201). It could explain the error the user
  saw on `yandex.com`. Any second engine should not copy this check.
- `docs/reference/REVERSE_SEARCH.md`: the `.ru` behaviour is still unmeasured. The user's report that `.ru` works has
  not been verified.

## Next steps (when the user asks for them)

1. Pick the engine or engines from the open decisions.
2. Probe each chosen engine with a **synthetic** test image (per the project's rule for image checks), in a scratch
   directory. Record the upload and results flow, what is parseable without JavaScript, and any captcha or cookie
   checks. Do not run a volume test without asking.
3. Check the chosen engine's terms and, for SauceNAO, its free quota, before any integration.
4. Record measured results in `docs/reference/REVERSE_SEARCH.md`, in the engine's own section.
