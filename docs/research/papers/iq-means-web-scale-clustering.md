# Web-scale image clustering revisited

> Record: content as of commit `e2bc8948`, 2026-11-13.

Yannis Avrithis, Yannis Kalantidis, Evangelos Anagnostopoulos, Ioannis Z. Emiris (University of Athens, Yahoo Labs). Code: <http://github.com/iavr/iqm>.

Excerpts taken on 2026-11-13 from the PDF `Web-scale image clustering revisited.pdf` (9 pages), which is not kept: the abstract, §1 Introduction and §6 Discussion. The text is the PDF's text layer as is, joined into paragraphs. Figures, table bodies and display equations are left out, except where marked *transcribed*: those were copied by hand from the rendered page. Exponents are written with `^` (s^r), and `*[p. N]*` marks the PDF page.

Kept for: not cited yet; clustering 100M images on one machine, for cluster heads (PLAN §3 item 6) and grouping.

---

*[p. 1]*

Large scale duplicate detection, clustering and mining of documents or images has been conventionally treated with seed detection via hashing, followed by seed growing heuristics using fast search. Principled clustering methods, especially kernelized and spectral ones, have higher complexity and are difficult to scale above millions. Under the assumption of documents or images embedded in Euclidean space, we revisit recent advances in approximate k-means variants, and borrow their best ingredients to introduce a new one, inverted-quantized k-means (IQ-means). Key underlying concepts are quantization of data points and multi-index based inverted search from centroids to cells. Its quantization is a form of hashing and analogous to seed detection, while its updates are analogous to seed growing, yet principled in the sense of distortion minimization. We further design a dynamic variant that is able to determine the number of clusters k in a single run at nearly zero additional cost. Combined with powerful deep learned representations, we achieve clustering of a 100 million image collection on a single machine in less than one hour.

1\. Introduction N EARLY two decades ago [6], discovering duplicates among millions of web documents was the motivation behind one of the first locality sensitive hashing (LSH) schemes, later known as MinHash [7]. The same method was subsequently used to select seeds which, followed by efficient search and spatial verification, would lead to clustering and mining in collections of up to 10^5 images [10]. Many approaches followed, but problems have remained such as failing to discover infrequent documents, seed growing relying on heuristics, or more principled methods like medoid shift still being too costly to scale up [38]. Pairwise matching remains a problem that is inherently quadratic in the number of documents, and approximate nearest neighbor (ANN) search has been employed to help. Approximate k-means (AKM) is one such attempt [26], where each data point is assigned to the nearest centroid by ANN search. Binary k-means (BKM) [14] is another

Figure 1. Different k-means variants. ( ) Data points; ( ) centroids; ( ) search range; ( ) estimated cluster extent, used to dynamically determine k.

recent alternative where points and centroids are binarized and ANN search follows in Hamming space. But in this work we focus our attention on the inverse process. Observing that data points remain fixed during k-means iterations, ranked retrieval [8] chooses to search for nearest data points using centroids as queries, as illustrated in Fig. 1a. This choice dispenses the need to rebuild an index at each iteration, and requires less queries because centroids are naturally fewer than data points. Points are examined more than once and not all points are assigned to centroids; it is observed however that distortion is not influenced much. If range queries were used, this method would be very similar to mean shift [9], except that centroid displacement is not independent here. Dimensionality-recursive vector quantization (DRVQ) [1] relies on the same inverted centroid-to-data queries.

*[p. 2]*

However, search is based on ideas extended from the inverted multi-index [4]. The entire search process for all centroids resembles a propagation on a two-dimensional grid, where each cell is visited only once and all cells are assigned to centroids, defining a discrete Voronoi diagram, as illustrated in Fig. 1b. Quantization on the grid is another form of hashing, but thanks to the orthogonal construction, it is now easy to visit cells by ascending distance. As illustrated in Fig. 1c, expanding Gaussian mixtures (EGM) [2] uses a conventional data-to-centroid search, like AKM. What is special is that its probabilistic model allows an estimate of overlap between clusters and dynamic determination of the appropriate number of clusters, in contrast to Fig. 1a,b. This is a standing problem of k-means, contrary to other methods like medoid shift [31]. In this work we borrow the best ingredients from all the methods above and introduce a new k-means variant, called inverted-quantized k-means (IQ-means, or IQ-M), illustrated in Fig. 1d. Its unique properties are given below, summarizing our contributions:

1\. We adopt the subspace quantization and multi-index search of DRVQ, yielding fast centroid-to-cell search, since actual data are in fact discarded. However, search cost is governed by the length of a single priority queue for all centroids, which is the bottleneck of DRVQ. Thus, we switch to independent queries per centroid, as in ranked retrieval. Even though cells may be visited more than once, the use of multiple independent queues offers a spectacular speed-up. 2. Although centroids are arbitrary vectors, they can still be quantized on the grid. We exploit this observation to obtain as a by-product the nearest centroids to each centroid during the same centroid-to-cell search process. We use this information to estimate pairwise cluster overlaps and purge centroids between iterations. This dynamically determines k, exactly as in EGM, and is referred to as dynamic IQ-means (D-IQ-M). This is unexpected since EGM assigns data points to multiple centroids as required by its probabilistic model.

Another contribution is to revisit web-scale image clustering. To scale up, we choose a global image representation, in particular state of the art deep-learned features [20], which have been recently applied to visual search [5] and even shown to outperform local feature-based representations in low dimensions [28]. We achieve clustering of a 100 million image collection in less than one hour on a single machine, while estimating the number of clusters at the same time. Given that IQ-M time complexity depends on grid size rather than number of data points, this result opens the way to truly web-scale image clustering, given enough resources. We provide our implementation online^1.

1 <http://github.com/iavr/iqm>

The remaining text is organized as follows. Section 2 discusses related work, while sections 3, 4 present our algorithms IQ-M and D-IQ-M, respectively. Experiments follow in section 5 and conclusions are drawn in section 6.

*[p. 8]*

## 6. Discussion

By quantizing data points on a grid of two subspaces and applying inverted search from centroids to cells using multi-

indexing, we have achieved an extremely fast variant of kmeans that can be used in any application where input data lie on a Euclidean space. We have also achieved dynamic estimation of the number of clusters in a single run at nearly zero cost. Data points are extremely compressed (e.g. 26 bits per point on YFCC100M), which is a significant space improvement compared to all known methods. By using global deep learned image representation, we have applied this method to clustering 10^8 images on a single machine in less than one hour. Although the result cannot be compared to dedicated more costly mining methods, it is shown to be on par with other k-means variants that are orders of magnitude slower. In fact, the assignment step, conventionally the bottleneck of k-means, turns out to be faster than the update step in IQ-means, which leaves small margin for further improvement.

Acknowledgements. Y. Avrithis and I. Z. Emiris are partially supported by the European Social Fund and Greek National Fund through Research Funding Program ARISTEIA, project “ESPRESSO” (70/3/11893). We thank Clayton Mellina and the Flickr Vision Team for their help with CNN features and the distributed k-means experiment.
