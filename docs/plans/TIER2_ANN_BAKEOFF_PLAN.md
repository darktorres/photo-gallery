# Near-duplicates: open evaluation work

> Record: content as of commit `26a39a84`, 2026-12-25.

What has to be measured or marked by hand before the near-duplicate search is designed ([PLAN](PLAN.md) sections 5 and 9, and the roadmap's [Later](../ROADMAP.md#later)). All of it can start now. It is Python in `eval/`.
Results so far are in [VERIFIER](../eval/VERIFIER.md) and [MODELS](../eval/MODELS.md), the test set in [TEST_SET](../eval/TEST_SET.md). `<data>` is `PG_ROOT`, on this computer `D:\PhotoGallery`.

## Status

| # | Work | State |
|---|---|---|
| 1 | Hand marks on the candidates, then the verifier's decision and the groups | No run has a marks file |
| 2 | Exact search or an index, [below](#exact-search-or-an-index) | The harness and the embeddings exist. No result; every stage starts at the beginning |
| 3 | The verifier's speed | Not measured since its resampling fix |
| 4 | The runtime of the semantic model | Not chosen (PLAN section 9, decision 2) |
| 5 | Runs over the whole test set | Embeddings exist, the verifier has not run |
| 6 | Pinned model weights (`eval/weights.py`) | Built. `eval/test_weights.py` and a rerun of the figures not run |

## 1. Hand marks

- Mark pairs in the viewer (`eval/viewer.py` writes a `pair_marks.json` for each run), then tune or learn the verifier's decision from the marks. The thresholds wait for this.
- Look at the pairs whose median residual swings when a few keypoints change, about 0.3% (measured before the fix), and at the 56 pairs that the combined rule flips.
- The marks also settle the groups that are still wrong: different frames of one shoot (670 with 671) against local warps (429), and portraits of one template with different faces (the group of 12). All are in
  VERIFIER, "Shortcut and grouping".
- Mark a sample of `review_<model>.csv` (`eval/evaluate.py`) to estimate the precision on real photos.
- Put off: a learned decision between a duplicate and a variant, from features of each region and a comparison of faces (VERIFIER, "Verifier prototype, first run").

## 2. Exact search or an index

It settles decision 5 of PLAN on real SSCD embeddings, with tuned indexes and a harness that is checked first. It is bounded: no extrapolation to the whole library, no reads from E:, and hours of running, not days.

**Which indexes count.** Only one whose memory does not grow with the library can be used (RM13, RM45). So the list is settled before the run: the candidates of section 6 of [DATABASE](../reference/DATABASE.md), and USearch and FAISS in their
forms that stay on the disk. The families in the harness that hold everything in memory show what recall is possible.

**What there is**

- `<data>\eval_ann`: embeddings of the 187,806 test images and of 18,000 planted edits (`sscd_trt_fp16_trim_draft`), with `files.txt` and `planted.json`.
- `eval/ann/`: data, exact, methods, cpu_worker, metrics, charact, run, report. `eval/plant.py` makes the edits.
- Sizes (`eval/ann/data.py`): 50,000 rows with about 4,800 planted copies, 12,500 and 25,000 for the trend. One configuration searches for at most 600 s.
- An exact search on the GPU compares 10.4 billion pairs a second. All of 98 million against all is about 260 GPU hours, half of that if each pair is computed once, and 10,000 new images against all take about 95 s, without
  the reading from the disk (calculated).

**Steps,** from `eval/`, with `PG_DATA_ROOT=<data>\datasets` and `PG_WORK_DIR=<data>\eval_ann`:

1. `python -m ann.run validate charact exact`. `tune` refuses to run before `validate` passes. Its gates are SIFT1M (downloaded), the ceiling at 25,000 rows, and the GPU join against float64.
2. Decide the USearch grid. The full grid has 64 configurations: 1 exact, 9 IVF on the GPU, 27 USearch, 4 FAISS HNSW, 19 FAISS IVF, 4 NN-descent. Recommended for USearch: M 16 and 32, `ef_add` 128 and 256, f32 and i8, with f16 and M 64 as
   single points at the best setting. That is safe only if the cheapest setting with a recall of 0.999 needs neither M 64 nor `ef_add` 512, which the first results show.
3. `python -m ann.run tune`. It goes on after a stop.
4. `python -m ann.run pca finalists verify report`. The finalists are the cheapest setting of each family at 0.99, 0.995 and 0.999, built three times.
5. Check `<data>\cache\ann\report.md`: the exact ceiling at 1.0, every planted pair in the exact join, the recall of the `dups2` groups and of true duplicates with its bounds.
6. Write the result here and into PLAN's decision 5. Say that the GPU IVF times are inflated by a Python loop over the lists (`methods.gpu_ivf`), and that the processor's figures come from the Linux wheels in the container.
7. Delete `eval/bench_ann.py`, which `eval/ann/` replaces, and add the `plant` and `ann.run` lines to `eval/README.md`.

**Method**

- **Truth:** an exact fp32 join on the GPU, the first 64 of each row. Rows whose 64th neighbour is still above the floor get a radius query without a limit.
- **A required pair** is among the first 10 with a cosine of at least 0.4, and beats the row's 11th by 1e-6.
- **Scoring:** the candidates of every method are compared exactly before the rule is applied. Settings are chosen on one half of the pairs and reported on the other (`data.pair_half`).
- Processor indexes run in the `pg-eval` container (`eval/requirements.txt`), GPU methods in `<data>\venv-eval`. The Windows wheels of FAISS and USearch have no SIMD code, so their times say nothing, and a build for the
  app on Windows has to be checked for it.
- The vectors must be real. On vectors drawn from one Gaussian an index has no clusters to go by, and the result measures the generator.

## 3. The verifier's speed

- Measure DISK on TensorRT again (`eval/verify.py`, `--disk-runtime trt`): the 6.7 pairs a second are from before the fix. LightGlue still runs in PyTorch, and a runtime for it is the next lever.
- Limit the tries with turned images. `--rotations` is off by default, and when it is on every pair that doesn't match pays for them.

## 4. The semantic model's runtime

- So400m NaFlex (MODELS, "Why So400m loses precision on TensorRT"): TensorRT in fp16 loses precision. ONNX Runtime with its GELU fusion gives 84 images/s at the fidelity of PyTorch's fp16, which gives 87.
- Not run: the small test with text queries (MODELS, NaFlex).
- Its index is chosen on real vectors, which don't exist yet.

## 5. The whole test set

- `verify.py` over the k-NN pairs of all 187,806 images, hours for each run, and `verify_synth.py` after the fix.
- Whether SSCD's tolerance of mirrored images holds there (PLAN, decision 3).
- The partners of nine single-file folders of `dups2` (230, 348, 416, 417, 423, 530, 538, 540, 628): a nearest-neighbour search over the embeddings that exist, without the verifier.
