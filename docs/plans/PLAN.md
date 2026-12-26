# Photo Gallery: goals and design

> Record: content as of commit `26a39a84`, 2026-12-25.

What the app is for, and the design of its first goal, finding near-duplicates. What is built next, and the rules that hold for all of it, are in [ROADMAP](../ROADMAP.md), which wins where the two disagree.
Figures marked (est.) are estimates. Papers are named where a figure is theirs.

## 1. Goals and constraints

- A desktop gallery for one person's library, now 97.7 million files, with near-duplicate detection aimed at **Pinterest saves**: many crops and edits of one picture, and one picture saved in several sizes.
- **Rust** for everything that runs at scale. Windows first; Linux builds and is tested in containers (`docker/README.md`).
- **Quality over speed.** Days or weeks of processing are acceptable, and so are heavier models, exact search, several embeddings for one image and a learned verifier. What counts is that work goes on after a stop, and that the
  user's time for review is not wasted on false matches.
- A fast desktop window first, then a client for the phone (roadmap stage 5 and Later).
- **Nothing is deleted without the user asking for it.** What the user deletes goes to the Recycle Bin (RM23, RM55).

| Hardware | | What follows |
|---|---|---|
| CPU | i7-8700, 6 cores, 12 threads, AVX2, no AVX-512 | Decoding, hashing and searching compete for 6 cores |
| Memory | 64 GB | The vectors don't fit: 98 million of 512 dimensions in fp16 are 100 GB |
| GPU | RTX 2060, 6 GB, Turing | Good for inference in batches with fp16 or int8, too small to hold a vector index |
| E: | 22 TB hard disk, the library | A full read takes days, and only ordered reads are fast ([IO](../reference/IO.md)) |
| D: | 2 TB NVMe | Catalog, vectors, index and thumbnails. The room is counted under RM20 |
| C: | SATA SSD, little room | Nothing of the app's is kept here |

## 2. Lessons from earlier attempts

- The class scores of a classifier say what an object is, not whether two images are the same. A descriptor made for copies is needed.
- An image is not squashed to a square before it is embedded, and a search with two neighbours finds pairs but never groups.
- Each image gets one embedding, computed once. Comparing two is a dot product, so no model runs on pairs.

## 3. What the research says, for one machine

1. **Tiers.** Cheap steps settle the easy cases, and expensive ones see only what is uncertain (Pinterest; High-Confidence NDD; Benchmarking NDD).
2. **The big companies' pipeline shape, not their clusters.** A compressed index on one machine is enough here. LSH on dense embeddings is a poor fit (MMDS ch. 3).
3. **False matches grow with the square of the library.** A rate of 10⁻⁹ gives about 5 million false pairs at 98 million images (Benchmarking NDD §1). Thresholds are calibrated on this library at very high
   precision, and every action is reviewed first.
4. **A radius, not a fixed number of neighbours** (Pinterest §7). Most images have no duplicate, and a popular one may have 50.
5. **Near-duplicate is not transitive.** Chains, hub images and collages join unrelated groups, so groups need a splitting pass (Pinterest §4.3; Dong et al.).
6. **Candidates only against the heads of clusters,** then against close members of each. At Pinterest this found 13% more (§4.1.3), and the index gets smaller.
7. **Global descriptors fail on heavy crops,** which is the Pinterest case.
8. **The resize is part of the model.** Another resize library moves the features as much as a real change of the data (Aliased Resizing, Table 1). One antialiased resize is fixed, its version is stored with the index, and a
   change means embedding again.
9. **Decoding and reading are the bottleneck, not the model** (DALI article).

## 4. Reading the library

- A read of the whole library takes days, so everything that needs a photo's pixels is taken in one read and one decode (RM32, RM33). Embeddings are the exception: they get a run of their own (RM33).
- Files are read in the order of the drive's own table. That reaches about the disk's sequential speed, three times that of path order ([IO](../reference/IO.md)).
- **Speeds measured:** decoding with a reduced scale gives about 550 images/s on 12 threads, and SSCD in fp16 on TensorRT 1,390 images/s on this GPU. So the processor sets the pace, not the model.
- **The date taken** is compared as the time on the camera's clock. A video's UTC time is converted to this computer's zone when it is imported, and the instant is kept beside it (`analysis.taken_utc`). When the system's zone
  changes, the converted time is made again. The date modified stays an instant, and a local day begins at the instant at which the local clock first shows its midnight.

## 5. Duplicate detection tiers

| Tier | Signal | Catches | State |
|---|---|---|---|
| 0a | Hash of the file's bytes | The same file | Built |
| 0b | Hash of the decoded pixels | The same pixels with other metadata or another container | Built; what it is made of changes by RM32 |
| 1 | PDQ, 256 bits, in 4 orientations | Other sizes, recompressed copies, mirrored and turned by 90 degrees, light crops | Hashes built; the pairs leave the app in roadmap stage 3 |
| 2 | An embedding made for copy detection (SSCD) | Crops, edits, overlays, filters | Python prototypes in `eval/` |
| 3 | A verifier for uncertain pairs | Rejects false matches, confirms heavy crops | Python prototypes in `eval/` |

What the design of pairs and groups has to keep to stands in the roadmap, under [Later](../ROADMAP.md#later).

**Tier 2, storage and search**

- The vectors, 512 dimensions in fp16, stand in a file of their own on D:, about 100 GB, and serve the exact comparison of candidates.
- They are searched exactly on the GPU, or with an index whose memory does not grow with the library ([TIER2_ANN_BAKEOFF_PLAN](TIER2_ANN_BAKEOFF_PLAN.md), and section 6 of [DATABASE](../reference/DATABASE.md) for the candidates).
- **New against old, from the first day** (Pinterest). The index is trained on a random sample spread over the library. From then on each new image searches first and is then added, so there is never a separate run of all against all.

**Tier 3, the verifier**

- A small classifier over the cosine of the embeddings, the PDQ distance, the ratio of sizes, the aspect ratios and the number of matching local features.
- Its training labels come from the review ("duplicate", "not a duplicate"). Pinterest trained on over a billion pairs; here a few thousand have to do.
- Local features are compared only for pairs in the uncertain band: DISK or ALIKED with LightGlue, then a geometric check.
- A vision model can judge what geometry can't, such as a slimming edit against another frame of one shoot ([VERIFIER](../eval/VERIFIER.md), "Same-shoot frames are different pictures"). Its answer is kept for each pair and treated like a
  review label. Whether it is worth its price against review by hand is open.

**Groups**

- Verified pairs carry a sign, "match" or "aligned but different", weighted by the verifier's margin. Groups come from them by greedy contraction (multicut), which beat union-find with a splitting pass
  ([VERIFIER](../eval/VERIFIER.md), "Shortcut and grouping"). Union-find still divides the work, since no group crosses its components.
- Each group suggests one photo to keep: the largest area that contains the others, then the best quality. An ordered list of folders overrides this, such as `originals\` before `backup\`; then the newest or the oldest.
- "Not a duplicate" is stored for the pair, which is never proposed again.

## 6. Storage

What is kept, where, and how much room it takes is in RM20's table. Thumbnails serve only the display: compression moves embeddings too much to analyse them again from there ([THUMBNAILS](../reference/THUMBNAILS.md)).

## 7. The window

Qt 6 Quick with CXX-Qt. `pg-app` and `pg-client` don't depend on it, so another client can use them.

**The review of duplicates,** still to be designed:

- a group shows the photo to keep first, then each candidate with why it matched: PDQ distance, cosine, matching features;
- two photos are compared side by side, with a slider and an overlay that lines up the crop;
- it is made for the keyboard: keep, delete, "not a duplicate".

## 8. Milestones and later features

**Near-duplicates**

- **M0. Evaluation.** The model (SSCD) and the read order are chosen. Open: the thresholds, which wait for the hand marks, and the kind of search (decision 5). The open work is in [TIER2_ANN_BAKEOFF_PLAN](TIER2_ANN_BAKEOFF_PLAN.md).
- **M3. Near-duplicates.** Embeddings and search, groups, and the review with its two answers.
- **M5. Precision.** The verifier trained on the review's labels, local features for heavy crops, and the photo to keep.

**Later.** The roadmap lists these with what each needs. What is known of them:

- Keywords and semantic search with SigLIP 2 (decision 2), and a map of similar pictures (UMAP).
- HEIC and AVIF with libheif, RAW with LibRaw (its embedded previews; ratings in XMP files beside it), JPEG XL with libjxl.
- Near-duplicate videos: sampled frames, re-encoded and trimmed copies.
- Ratings written into video files without writing gigabytes anew.
- Conversions: GIF to WebP or WebM, and JPEG XL.
- Posters of HDR videos with tone mapping (PQ, HLG).
- gallery-dl or Grabber as a source.
- Any folder opened in the grid and the viewer as it is on the disk. It has no rows in the catalog, and so no cached thumbnails, placeholders or filters.

## 9. Open decisions

2. **The runtime of the semantic model.** The model is SigLIP 2 So400m/16 NaFlex, with 256 patches and the image's own aspect ratio. TensorRT in fp16 loses precision, and the accurate ways measured 223 to 231 GPU hours for 70 million images,
   about 320 for this library ([MODELS](../eval/MODELS.md), "Why So400m loses precision on TensorRT").
3. **Mirrors in tier 2.** SSCD tolerated mirrored images on the subset, so no second embedding is planned. To be confirmed on the whole test set.
4. **Heavy crops.** If SSCD misses small crops, embeddings of regions could help, perhaps only for the heads of clusters. They multiply the size of the index.
5. **How tier 2 is searched:** exactly on the GPU, or with an index. [TIER2_ANN_BAKEOFF_PLAN](TIER2_ANN_BAKEOFF_PLAN.md) measures it.
6. **Trimming before embedding.** Trimmed borders make better embeddings (below). The embeddings' own run either follows the detection of borders or runs the detector itself.

### What the evaluation settled

1. **Mirrors:** see decision 3.
2. **Heavy crops:** one threshold for all fails, but the rank still works. So the nearest neighbours are taken by rank, and a verifier looks at those with a cosine of about 0.4 to 0.88.
3. **Borders** are trimmed before embedding, blurred bars included. That fixes letterboxed copies and changes nothing else.
4. **Turned images:** SSCD still ranks a copy at any angle in the first 10, but far below the threshold. The verifier tries a pair that doesn't match again with one image turned in steps of 45 degrees, which gave no new false match.
   These tries are to be limited, since they cost much. The orientation tag is applied everywhere.
5. **The model** is SSCD in fp16. Its input can shrink to 288 pixels at the same quality. SSCD-large, DINOv2, CLIP and int8 are dropped ([MODELS](../eval/MODELS.md)).
6. **PDQ** finds about 80% of the labelled pairs within a distance of 22, with no false one. It is a cheap first tier and never replaces SSCD.

## 10. Key references

Excerpts are in `docs/research/papers/`, and what was taken from each in [REFERENCES_LEDGER](../research/REFERENCES_LEDGER.md).

- Evolution of a Web-Scale Near Duplicate Image Detection System (Pinterest): tiers, verifier, groups, new against old.
- Benchmarking unsupervised near-duplicate image detection: very low rates of false matches, hard negatives.
- Squint Hard Enough: how PDQ behaves.
- High-Confidence Near-Duplicate Image Detection: false matches through hubs and bridges, the index of 4 blocks.
- Billion-scale similarity search with GPUs (FAISS): IVF-PQ, building a k-NN graph.
- On Aliased Resizing: the resize as part of the model.
- On the De-duplication of LAION-2B: one threshold on quantized distances fails.
- RANSAC with 2D Geometric Cliques: a fast geometric check.
