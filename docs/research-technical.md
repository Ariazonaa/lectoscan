# Technical best practice for Onyxscan: quality, small files, distribution

Research of 2026-12-13. Question: what do the best scan tools do to get top image quality, small
files and wide distribution, and which of it should Onyxscan (Rust/Tauri, MIT OR Apache-2.0) build?

Sources are linked inline and listed again at the end. Licences were checked against the GitHub
API or the crates.io registry on 2026-12-13. Where a statement rests on one source or on a
non-official source, it says so.

**Effort**: S = up to 3 days, M = 1–2 weeks, L = more than 2 weeks (one developer).
**Impact**: High / Med / Low for a user scanning letters, receipts and cards to an archive.

**Licence rule used throughout**: GPL/AGPL/MPL code is read for ideas only and never copied.
Algorithms from papers and permissively licensed code (MIT, Apache-2.0, BSD, CC0, IJG) may be used.
Apache-2.0 code we copy or link keeps its NOTICE.

---

## 0. Where Onyxscan stands (from the code, `crates/onyxscan-doc`)

| Area | Today | Notes |
|---|---|---|
| Crop + deskew | `crop.rs`: paper edges on an 800 px copy, angle sweep in 0.1° steps up to ±6°, cut along the four edges; blank backs cut by width only | Plus `deskew.rs`: text lines by projection profile (±5°, coarse 0.2° then 0.02° steps at 150 dpi) where no edges are found, or after the cut when the text is still askew by 0.3° or more and runs at least 100 mm wide (not business cards, whose short lines are less exact than their edges). |
| Blank pages | `blank.rs`: local-paper comparison at 150 dpi, connected marks classified as content / lines / faint, threshold 5 mm² | Already better than a global ink-ratio test; the approach matches what unpaper's and ScanSnap's filters aim at. |
| Orientation | `orient.rs`: Tesseract OSD (`--psm 0`) first, otherwise OCR in all four turns and count plausible words | Fine. Windows OCR has no OSD, so it is the four-reading path (4× the OCR time). |
| Grey | `page.rs`: colour JPEG → 1-component grey JPEG, quality 80 | No B&W (1 bit), no automatic colour decision, no background whitening. |
| OCR | `ocr.rs`: Windows.Media.Ocr, or `tesseract` program with TSV, `--psm 3`, confidence filter | Image passed as PGM on stdin: Tesseract gets no resolution (see §3.1). |
| PDF | `pdf.rs`: PDF 1.7, JPEG embedded unchanged (DCTDecode), `/Rotate`, invisible text in an embedded glyphless Type0 font with ToUnicode (`glyphless.rs`), one `Tz` per word, space after each word; PDF/A-2u by default, or AES-256 with a password (`pdf_crypt.rs`) | PDF/A-2u done (§4.1, veraPDF in CI). Text in any script (§4.2). |

Embedding the scanner's JPEG without re-encoding is already best practice for quality: every
re-encode loses detail. The proposals below keep that rule where they can.

---

## 1. Top improvements, ranked by impact per effort

| # | Improvement | Effort | Impact | Section |
|---|---|---|---|---|
| 1 | **Done (2b):** **PDF/A-2b (and 2u) output** in our own writer: sRGB/sGrey output intent (CC0 profile, < 500 bytes), XMP with `pdfaid`, trailer `/ID`; veraPDF check in CI | S–M | High | §4.1 |
| 2 | **Tesseract quick wins**: pass `--dpi`, full-resolution input, `tessdata_best` option, Sauvola thresholding as an option, timeout; Windows: tell the user which OCR language packs are missing | S | High | §3.1, §3.2 |
| 3 | **Background whitening + bleed-through suppression** for grey/colour pages (background estimate, divide, levels) | S–M | High (cleaner pages, smaller JPEGs) | §2.3.1 |
| 4 | **Auto colour / grey / B&W per page** and a real **1-bit B&W mode** with CCITT G4 (`fax` crate, MIT) | M | High (B&W text pages several times smaller) | §2.3.3, §4.3 |
| 5 | **Test corpus + golden-image and OCR-accuracy (CER) tests**: the basis for every later quality decision | M | High | §6.1 |
| 6 | **Deskew by text lines** (projection-profile method as in Leptonica) when there are no clear paper edges or the print is askew on the paper | M | High | §2.3.2 |
| 7 | **Release pipeline**: GitHub Actions build, Tauri updater, SBOM (`cargo-cyclonedx`), `cargo-auditable`, build attestations, `cargo-deny` licence gate | M | High (trust, needed before publishing) | §5.4, §5.5 |
| 8 | **Windows code signing**: SignPath Foundation (free for OSS) or Certum Open Source certificate; Azure Artifact Signing is closed to individuals outside US/Canada | S (paperwork) – M | High (SmartScreen, Store, winget trust) | §5.1 |
| 9 | **Channels**: winget + Flathub + AUR first, Microsoft Store next | M | High (reach) | §5.2 |
| 10 | **Done:** **Unicode text layer**: glyphless Type0 font with ToUnicode (Tesseract/OCRmyPDF approach) instead of Helvetica/WinAnsi, keeping our per-word `Tz` placement | M | Med–High (ł, ő, Greek, Cyrillic searchable and copyable) | §4.2 |
| 11 | **Fuzzing the protocol parsers** (`cargo-fuzz`) and property tests (`proptest`) for frames, status, user list, TSV, JPEG header | S | Med (parsers face the network) | §6.1 |
| 12 | **English UI with Fluent** (`.ftl` files shared by Rust and JS) plus a keyboard/screen-reader pass | M | High for a public release | §6.4, §6.5 |

Next in line: punch-hole removal (S), despeckle (S), MRC "high compression" colour PDFs (L, big
size win for colour pages, §4.3), reading order for multi-column pages (S–M, §3.4), hOCR/ALTO
export (S), local crash reports (S, §6.2), tagged PDF / PDF/UA (M–L, §4.5).

---

## 2. Image processing

### 2.1 What the reference tools do and what we may take from them

| Tool | Licence | What to learn | Source |
|---|---|---|---|
| **unpaper** | GPL-2.0-only core (some files MIT/Apache/0BSD) | Fixed processing order: pre-rotate → noise filter → blur filter → black filter (dark scanner borders) → grey filter → mask detection → deskew per mask. Defaults: deskew scan range ±5°, black filter scan threshold 0.95, grey filter size 50×50, blur filter 100×100 at intensity 0.01. Read the docs, do not copy code. | [Debian man page](https://manpages.debian.org/experimental/unpaper/unpaper.1.en.html), [image-processing.md](https://sources.debian.org/src/unpaper/7.0.0-5/doc/image-processing.md), [GitHub](https://github.com/unpaper/unpaper) |
| **ScanTailor Advanced** | GPL-3.0 | Interactive pipeline: fix orientation → split pages → deskew → select content → margins → output (B&W/colour/mixed, despeckle, dewarp, "picture shape" detection to keep photos in colour while text goes 1-bit). The "mixed" output is the idea behind MRC. | [GitHub](https://github.com/ScanTailor-Advanced/scantailor-advanced), [Flathub](https://flathub.org/apps/com.github._4lex4.ScanTailor-Advanced) |
| **OCRmyPDF** | MPL-2.0 (file-level copyleft) | `--clean` runs unpaper on the OCR copy only; `--clean-final` also on the output (unpaper can move text). Tesseract page timeout 180 s, large images downsampled for OCR only. Lossy JBIG2 removed in v17 because of character substitution risk. v17.14 added RapidOCR (PP-OCR models on ONNX Runtime) as an optional engine. | [Advanced features](https://ocrmypdf.readthedocs.io/en/latest/advanced.html), [v17 notes](https://ocrmypdf.readthedocs.io/en/stable/releasenotes/version17.html), [optimizer](https://ocrmypdf.readthedocs.io/en/latest/optimizer.html) |
| **NAPS2** | GPL-2.0-or-later | Architecture: WIA/TWAIN/SANE/eSCL backends, helper processes for 32-bit drivers; same output pipeline for every backend (Onyxscan's TODO already follows this). | [GitHub](https://github.com/cyanfish/naps2) |
| **Leptonica** | BSD-2-style | Reference implementations of skew detection (Postl's differential square sum, coarse sweep then binary search to ~0.01°), background normalisation, binarisation, morphology. Permissive: algorithms and code may be studied and ported with attribution. | [skew.c docs](https://tpgit.github.io/Leptonica/skew_8c.html), [skew measurement notes](https://tpgit.github.io/UnOfficialLeptDocs/leptonica/skew-measurement.html), [GitHub](https://github.com/DanBloomberg/leptonica) |
| **archive-pdf-tools** (Internet Archive) | AGPL-3.0 | MRC: mask (Sauvola), heavily compressed foreground, downsampled background (`--bg-downsample 3`), mask in JBIG2/CCITT, background JPEG2000 or JPEG; claims 3–15× smaller than the input. Ideas only. | [docs](https://archive-pdf-tools.readthedocs.io/), [GitHub](https://github.com/internetarchive/archive-pdf-tools) |

### 2.2 Proposed page pipeline

Order matters: every step works on the output of the one before, and the OCR copy may differ from
the archive copy (as OCRmyPDF's `--clean` vs `--clean-final`).

1. Decode once (already so).
2. Find paper, deskew by edges (exists) → if no edges or low confidence, deskew by text lines (§2.3.2).
3. Blank-page test (exists).
4. Estimate background (paper colour, illumination) → whiten + suppress bleed-through (§2.3.1).
5. Decide colour / grey / B&W (§2.3.3).
6. Colour/grey: levels/contrast (§2.3.7) → encode. B&W: Sauvola (§2.3.4) → despeckle (§2.3.5) → punch holes (§2.3.6) → G4.
7. OCR on the cleaned grey image at full resolution (§3).
8. PDF (§4).

When nothing changes the pixels (no crop, no whitening, colour kept), the scanner's JPEG stays
unchanged, as today.

### 2.3 Algorithms worth implementing

#### 2.3.1 Background whitening and bleed-through suppression — S–M, High

What it does: paper becomes pure white, shading and shine-through from the back disappear, text
keeps its contrast. A flat white background also makes the JPEG noticeably smaller because the
encoder no longer spends bits on paper texture.

How (common approach in Leptonica's `pixBackgroundNorm` and OpenCV document pipelines):

- Estimate the background at low resolution (e.g. 1/8 scale): grey closing or a max filter with a
  window larger than the strokes (≈ 2–3 mm), then a blur. `blank.rs` already computes "the paper
  around a pixel" (lightest value in 2.5 mm, averaged over 5.2 mm): the same estimator can be reused.
- Divide each pixel by the background (flat-field), scale so the paper maps to 255.
- Apply a levels curve: everything lighter than a "white point" (e.g. 85–90 % of paper brightness)
  becomes 255. Shine-through is faint by nature (`blank.rs` measured it below 50 grey steps under
  the paper), so it vanishes with the paper, while print (130+ steps darker) stays.
- For colour: do it on luminance and scale the chroma with it, or per channel against the
  background colour (keeps coloured paper colour if the user wants it: option "keep paper colour").

Rust: `image` + `imageproc` (MIT): `morphology`, `filter::box_filter`/`gaussian_blur_f32`,
`integral_image`. No new dependency. Risk: pencil and very light colour text can be whitened
away; keep the white point conservative and make it a profile option.

Two-sided bleed-through removal (register front and back, subtract the mirrored back) exists in
research but needs exact registration of duplex pages; not worth it for an ADF where the simple
threshold handles typical office paper.

#### 2.3.2 Deskew by text lines — M, High

Edges fail when paper fills the scan width, when the paper is torn, or when the print itself is
askew on the paper (photocopies). Text lines are what the reader sees as "straight".

Recommended method: Postl's projection-profile method as documented for Leptonica `pixFindSkew`:
binarise a reduced copy (2× or 4×), for each candidate angle shear the image and sum black pixels
per row, score = sum of squared differences between adjacent row sums, coarse sweep in 1° steps,
then interval halving down to ~0.05°. Differential sums suppress the effect of total ink and
emphasise baselines ([Leptonica skew.c](https://tpgit.github.io/Leptonica/skew_8c.html)).
Alternative: Hough transform on connected-component bottom centres (`imageproc::hough`, MIT); more
robust on sparse text, slower to tune.

Use: run only when the edge method returns nothing or both disagree by > 0.3°; report a confidence
(peak sharpness) and skip rotation below ~0.1° to avoid a needless resample. Rotation itself:
`imageproc::geometric_transformations::rotate_about_center` with bilinear interpolation, as
`crop.rs` does now.

#### 2.3.3 Automatic colour / grey / B&W decision — S (decision) + M (B&W output), High

ScanSnap Home offers "auto colour detection"; users expect it.

Decision rule, per page, after background whitening:

- Colour if more than N mm² (e.g. 20 mm², a logo or a stamp) of pixels have chroma above a
  threshold relative to the paper colour (YCbCr or Lab distance from the background colour, not from
  neutral grey, so yellowish paper is not "colour"). Count connected areas, not single pixels, to
  ignore JPEG colour fringes around black text.
- Otherwise B&W if the grey histogram after whitening is bimodal (little mass in mid-greys, e.g.
  < 2 % of the page area between 64 and 192) and there are no large dark areas (photo test exists in
  `blank.rs`).
- Otherwise grey.

User override per profile ("always colour" etc.), and a page-level toggle in the preview.

#### 2.3.4 Adaptive binarisation (Sauvola / Wolf) — S, High (for B&W mode and as OCR input)

Global Otsu fails with uneven illumination and coloured backgrounds. Sauvola computes per pixel
T = m · (1 + k · (s/R − 1)) with local mean m and standard deviation s in a window (≈ 15 px at
300 dpi, scale with dpi), R = 128, k ≈ 0.2–0.5 (0.34 is a common compromise). With integral
images of the values and their squares, each pixel costs O(1) regardless of window size
([Shafait et al., efficient implementation](https://www-live.dfki.de/fileadmin/user_upload/import/2676_FsDkTmbEfficientImplSpie2008.pdf);
[multiscale Sauvola](https://www.lrde.epita.fr/wiki/Publications/lazzara.13.ijdar)). Wolf–Jolion
normalises contrast for low-contrast pages. Evaluations show no single classical method winning
everywhere ([DIBCO-based evaluation](https://arxiv.org/abs/2401.11831)), so make k a profile setting
("darker/lighter text"), like ScanSnap's B&W density slider.

`imageproc` 0.27 has `otsu_level`, `kapur_level` and a mean-based `adaptive_threshold`, but no
Sauvola ([docs](https://docs.rs/imageproc/latest/imageproc/contrast/index.html)): ~100 lines of
our own code on `imageproc::integral_image`.

Binarise the whitened image (§2.3.1), not the raw scan: background normalisation first makes the
threshold far more stable.

#### 2.3.5 Despeckle — S, Med

On the binary image: label connected components (`imageproc::region_labelling::connected_components`),
remove components below ~0.05–0.1 mm² that have no other ink within ~1 mm (keeps i-dots and
punctuation, removes dust). unpaper's noise filter does the same with a pixel-count limit
([man page](https://manpages.debian.org/experimental/unpaper/unpaper.1.en.html)). For grey output a
3×3 median on isolated dark specks (`imageproc::filter::median_filter`) is enough.

#### 2.3.6 Punch-hole removal — S, Med (German letters are almost always punched)

ISO 838 two-hole punching: holes 6 ± 0.5 mm diameter, 80 ± 0.5 mm apart, centred 12 ± 1 mm from
the edge ([ISO 838](https://en.wikipedia.org/wiki/ISO_838)). Search only a band 5–20 mm from each
edge for round blobs of 5–7 mm (holes show the feeder background, so they are darker or lighter
than paper), check circularity (area vs. bounding circle) and, if two are found, the 80 mm
spacing; fill with the local paper colour. The known geometry makes this far more reliable than a
generic Hough circle search.

#### 2.3.7 Contrast / levels — S, Med

After whitening: stretch so the darkest 0.5 % of ink maps to near black (`imageproc::contrast::stretch_contrast`),
optional gamma for faded print. Avoid histogram equalisation on documents: it amplifies paper noise.

#### 2.3.8 Dark border removal ("black filter") — S, Low for the iX1600

The iX1600 background is light grey and `crop.rs` already cuts to the paper. Only needed later for
flatbed or other backends that show black lids or shadows: scan inward from each edge while rows
are > 95 % dark (unpaper's black filter idea).

#### 2.3.9 Dewarp — L, Low for an ADF

Dewarping corrects curved book pages (camera, overhead scanner). Sheet-fed paper is flat; ScanTailor's
dewarping and Matt Zucker's cubic-sheet model only matter for SV600 or phone capture. Skip.

#### 2.3.10 Lossless crop — M, Med (quality)

When the paper is not rotated (angle below ~0.1°), a crop on 8/16-pixel MCU boundaries can be done
without re-encoding (jpegtran-style). Pure Rust has no lossless JPEG transform today; `turbojpeg`
bindings (libjpeg-turbo: BSD-3/IJG/zlib) offer it, at the cost of a C dependency. Alternative with
no new code: keep the JPEG uncut and set the PDF page's `/CropBox` (or a clipping path) to the
paper; the file keeps the whole scan, the viewer shows only the paper. That is zero quality loss
and trivial to implement, but slightly larger files and the cut-off area is still extractable.

### 2.4 Rust building blocks

| Crate | Licence | Use |
|---|---|---|
| [`image`](https://crates.io/crates/image) 0.25 | MIT OR Apache-2.0 | decode/encode, already used |
| [`imageproc`](https://docs.rs/imageproc) 0.27 | MIT | morphology, filters, integral images, connected components, Hough, rotation |
| [`fast_image_resize`](https://crates.io/crates/fast_image_resize) 6.2 | MIT OR Apache-2.0 | SIMD downscaling for the 150 dpi working copies |
| [`rayon`](https://crates.io/crates/rayon) 1.12 | MIT OR Apache-2.0 | pages in parallel (duplex: 2 pages at once is the minimum) |
| [`zune-jpeg`](https://crates.io/crates/zune-jpeg) 0.5 | MIT OR Apache-2.0 OR Zlib | faster JPEG decode (it is the decoder behind `image` 0.25's JPEG support) |
| [`fax`](https://crates.io/crates/fax) 0.3 | MIT | CCITT G4 encoder for 1-bit pages |
| [`mozjpeg`](https://crates.io/crates/mozjpeg) 0.10 | IJG (permissive, attribution) | smaller re-encoded JPEGs, C build dependency |
| [`jpegli`](https://crates.io/crates/jpegli) 0.1 | BSD-3-Clause | Google's encoder, "up to 35 %" better at high quality per [Google](https://opensource.googleblog.com/2024/04/introducing-jpegli-new-jpeg-coding-library.html); disputed as general claim by the [libjpeg-turbo maintainer](https://groups.google.com/g/libjpeg-turbo-users/c/RKIre8XzhjE); crate is young (2024) |

---

## 3. OCR quality

### 3.1 Tesseract: what matters

| Point | Recommendation | Effort | Source |
|---|---|---|---|
| Resolution | Tesseract "works best on images which have a DPI of at least 300 dpi". Our PGM on stdin carries no resolution; pass `--dpi <scan dpi>` so size-dependent heuristics are right. OCR the full-resolution page for the text layer (shrink only for orientation, as `orient.rs` does). | S | [ImproveQuality](https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html) |
| Models | `tessdata` (legacy + integer LSTM from best), `tessdata_best` (float, "slowest but most accurate", only base for fine-tuning), `tessdata_fast` (smaller integer net, "fastest but least accurate"; what distributions ship). Offer "best" as optional download for archive quality; measure on our corpus first (one forum report finds fast on par). | S | [Data files](https://tesseract-ocr.github.io/tessdoc/Data-Files.html), [forum](https://groups.google.com/g/tesseract-ocr/c/Wdh_JJwnw94) |
| Page segmentation | Keep `--psm 3` (default, automatic) for the text layer. OCRmyPDF: "changing the page segmentation mode will only make things worse" for most users. `--psm 6` only for the orientation readings (as now). Receipts: try `--psm 4` (single column). | – | [OCRmyPDF advanced](https://ocrmypdf.readthedocs.io/en/latest/advanced.html) |
| Binarisation | Tesseract binarises internally with Otsu; 5.0 added adaptive Otsu and Sauvola (`tesseract --print-parameters \| grep thresholding_`). Either feed our whitened grey image (§2.3.1) or set the Sauvola method for uneven backgrounds; benchmark both. | S | [ImproveQuality](https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html) |
| Borders | Remove dark scanner borders (they become junk characters); a small white margin (~10 px) helps when text touches the edge. Crop already handles both. | – | same |
| Timeout | Hard per-page timeout (OCRmyPDF: 180 s) and kill the child process; a hung Tesseract must not block the queue. | S | [OCRmyPDF advanced](https://ocrmypdf.readthedocs.io/en/latest/advanced.html) |
| Threads | `OMP_THREAD_LIMIT=1` per process and run pages in parallel processes (already so): best throughput on multi-core. | – | – |
| Outputs | `tsv` (now), plus `hocr`, `alto` and `pdf` renderers exist; hOCR/ALTO are useful as export for archives and for Paperless-ngx-style tools (§3.6). | S | [hOCR spec](https://kba.github.io/hocr-spec/1.2/), [ALTO](https://www.loc.gov/standards/alto/) |
| Dictionary | For receipts/codes disable dictionaries (`load_system_dawg=0`, `load_freq_dawg=0`) or whitelist characters; per document type, not globally. | S | [ImproveQuality](https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html) |

Windows option: bundle Tesseract (Apache-2.0, Leptonica BSD-2-style) for identical results on both
platforms, word confidences and hOCR/ALTO. `tesseract-rs` (MIT) can build it statically. Cost:
installer size plus models per language. Decide after the benchmark (§3.7).

### 3.2 Windows.Media.Ocr limits

- Language = installed Windows OCR language packs (`Language.OCR~~~de-DE~...`); not every display
  language has one. Microsoft documents listing/installing them with `Get-WindowsCapability` /
  `Add-WindowsCapability` in Windows PowerShell as administrator
  ([PowerToys Text Extractor docs](https://learn.microsoft.com/en-us/windows/powertoys/text-extractor)).
  Onyxscan should list `OcrEngine.AvailableRecognizerLanguages`, show which document languages are
  missing and offer the command (with UAC), instead of silently producing no text layer.
- `MaxImageDimension` limits the image size (value not documented on the API page; our code reads it
  and scales down, which is right) ([OcrEngine](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine)).
- Result: lines and words with boxes, **no confidence, no blocks/paragraphs, no orientation
  detection**. Hence the four-way orientation search and no low-confidence filtering on Windows.
- The newer Windows App SDK `TextRecognizer` gives confidences and polygons and is "faster and more
  accurate", but runs "exclusively on devices with a neural processing unit" (Copilot+ PCs)
  ([Microsoft Learn](https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition)). Optional
  backend when present, never the only one.

### 3.3 Local alternatives

| Engine | Licence | Strengths | Weaknesses | Fit |
|---|---|---|---|---|
| Tesseract 5 | Apache-2.0 | Mature, 100+ languages, OSD, hOCR/ALTO/TSV, confidences | Needs clean 300 dpi input; weaker on photos, receipts, low contrast | Keep as baseline |
| Windows.Media.Ocr | OS component | Zero install, fast | No confidence/layout; language packs | Keep as zero-install default on Windows |
| Windows AI TextRecognizer | OS component | Confidence, accuracy | NPU-only | Optional |
| PaddleOCR PP-OCRv5 via **RapidOCR** / ONNX | Apache-2.0 ([PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR), [RapidOCR](https://github.com/RapidAI/RapidOCR)) | Strong detection on receipts, stamps, rotated text; Latin recogniser covers German and ~30 languages ([model list](https://huggingface.co/monkt/paddleocr-onnx)); chosen by OCRmyPDF 17.14 as optional engine | ONNX Runtime (~MBs native lib), detection model + recogniser + dictionary per script; per-model licence must be checked on each model card | Best candidate for a second engine |
| [`oar-ocr`](https://crates.io/crates/oar-ocr) | Apache-2.0 | Rust pipeline for PP-OCRv5 + layout on `ort` | Young project (229 stars), one maintainer | Use as reference or dependency after review |
| [`ort`](https://github.com/pykeio/ort) | MIT OR Apache-2.0 | Rust bindings to ONNX Runtime (MIT) | Native library to ship per platform | Runtime for any ONNX model |
| [`ocrs`](https://github.com/robertknight/ocrs) | MIT OR Apache-2.0 | Pure Rust (RTen runtime), no native deps | "early preview", Latin only | Watch |
| docTR / OnnxTR | Apache-2.0 ([docTR](https://github.com/mindee/doctr)) | Good accuracy, KIE models | Python-centred; ONNX export via OnnxTR | Reference |
| Apple Vision (`VNRecognizeTextRequest`) | OS component | Excellent on macOS | macOS only | When a macOS build comes |

All of these run locally; nothing leaves the PC, which matches the README promise.

### 3.4 Layout and reading order

Copy/paste and search across columns depend on the order of words in the text layer. Tesseract
`--psm 3` returns blocks/paragraphs in a sensible order; Windows OCR returns lines only. Sort
Windows lines with a recursive XY-cut (split the page at the widest horizontal/vertical gaps, read
top-to-bottom, left-to-right per region): simple, fast, and the classic baseline that XY-Cut++
improves on ([arXiv 2504.10258](https://arxiv.org/abs/2504.10258)). Effort S–M.

### 3.5 Confidence

Tesseract TSV gives word confidence (already used to drop junk). Use it also for: a per-page
"OCR quality" figure in the UI (e.g. mean confidence weighted by word length), retry with another
preprocessing (Sauvola on/off) when it is low, and to decide whether to trust OCR-derived file names
(date/title, TODO ★). Windows OCR gives none; use the plausible-word score from `orient.rs` as proxy.

### 3.6 hOCR / ALTO export

hOCR (HTML with `bbox` and `x_wconf`) and ALTO (XML, Library of Congress) are the archive formats
for OCR results. Export as sidecar files or embed into PDF/A-3 as associated files; Tesseract writes
both natively, for Windows OCR we generate them from our `TextLine` structure (S).

### 3.7 Recommendation

Build the measurement first (§6.1: corpus + CER), then decide on bundling Tesseract on Windows or
adding PP-OCRv5 via `ort`. Keep the backend trait in `ocr.rs` so engines are swappable, and record
engine + model + version in the PDF's XMP (`xmp:CreatorTool` / custom) for later re-OCR.

---

## 4. PDF excellence

### 4.1 PDF/A — S–M, High — done (2u)

**Status (done):** every PDF without password is written as PDF/A-2u (2b until 0.1.0): header `%PDF-1.7`, trailer
`/ID`, `/OutputIntents` with `/S /GTS_PDFA1` and sRGB-v2-micro.icc (CC0, vendored in
`crates/onyxscan-doc/assets/`), uncompressed XMP with `pdfaid:part=2`, `pdfaid:conformance=U`,
`dc:title`, `xmp:CreateDate`/`ModifyDate`, `xmp:CreatorTool`, `pdf:Producer`, and an `/Info`
dictionary with the same values. The alternative per profile is a PDF with a password (standard
security handler, AES-256, `/V 5 /R 6`, Algorithm 2.B), without any PDF/A objects; the password
lives in the system's credential store. CI (`.github/workflows/pdfa.yml`) writes sample PDFs with
the `pdf_samples` example and runs veraPDF 1.30.4 (`--flavour 2u`) and qpdf on them. Still open:
a grey output intent for grey-only files (sRGB is valid for DeviceGray too).

Which part: **PDF/A-2b** (ISO 19005-2, based on PDF 1.7) as default, **2u** when every text code
maps to Unicode (true for our current WinAnsi layer and for a Type0 layer with ToUnicode). PDF/A-1
forbids JPEG2000 and object streams; PDF/A-3 only adds arbitrary attachments; PDF/A-4 (PDF 2.0) has
weaker viewer support. Requirements relevant to us, with veraPDF rule numbers:

| Requirement | PDF/A-2 rule | Our writer today | Change |
|---|---|---|---|
| Header + binary comment | 6.1.2 | present (`%PDF-1.4` + 4 high bytes) | write `%PDF-1.7` (or keep 1.4; PDF/A-2 allows it) |
| Trailer `/ID` | 6.1.3-1 "The file trailer dictionary shall contain the ID keyword" | missing | add two 16-byte IDs (hash of content + time) |
| No encryption | 6.1.3 | none | **conflicts with the TODO "PDF/A und PDF mit Passwort"**: offer one or the other |
| Fonts embedded | 6.2.11.4.1 — "fonts used exclusively with text rendering mode 3 (invisible) are exempt" | Helvetica not embedded, but only used with `3 Tr` | nothing; the invisible layer is compliant |
| Unicode mapping (level U) | 6.2.11.7.2 — exempt for fonts using WinAnsiEncoding | WinAnsi | nothing now; with a Type0 font add ToUnicode |
| Device colour spaces | 6.2.4.3 — DeviceRGB/DeviceGray only with a PDF/A output intent (or Default colour space) | DeviceRGB/DeviceGray JPEGs without intent | add `/OutputIntents` with `/S /GTS_PDFA1` and an ICC profile |
| Output intent profile | 6.2.3 — one `DestOutputProfile` object for all intents | – | embed **sRGB-v2-micro.icc (456 bytes, CC0)**; for grey-only documents sGrey (336 bytes); profiles from [Compact-ICC-Profiles](https://github.com/saucecontrol/Compact-ICC-Profiles) |
| XMP metadata | 6.6 | missing | `/Metadata` stream (uncompressed) with `pdfaid:part=2`, `pdfaid:conformance=B` or `U`, `dc:title`, `xmp:CreateDate`, `xmp:CreatorTool`, `pdf:Producer`; if an `/Info` dict is written, keep it identical |
| JPEG2000 | 6.2.8 limits (1/3/4 channels, one colour spec) | not used | keep in mind if JPX is ever added |

Rules quoted from the veraPDF wiki: [Parts 2 and 3](https://github.com/veraPDF/veraPDF-validation-profiles/wiki/PDFA-Parts-2-and-3-rules),
[Part 1](https://github.com/veraPDF/veraPDF-validation-profiles/wiki/PDFA-Part-1-rules/) (PDF/A-1 has
the same mode-3 exemption in 6.3.4 and forbids transparency).

**Validation**: run [veraPDF](https://github.com/veraPDF/veraPDF-library) (GPL-3.0 or MPL-2.0;
used as an external CLI in CI only, nothing linked or shipped) on every test PDF:
`verapdf --flavour 2u --format text out.pdf`. OCRmyPDF dropped its own veraPDF use in 17.13 in
favour of pikepdf's built-in checks, which shows that a small built-in self-check plus external
validation in CI is the practical pattern ([v17 notes](https://ocrmypdf.readthedocs.io/en/stable/releasenotes/version17.html)).

Library alternative: [`krilla`](https://github.com/LaurenzV/krilla) (MIT OR Apache-2.0) writes
PDF/A-1…4 and PDF/UA-1, tagged PDF, font subsetting, and tests its output with veraPDF in CI. Our
writer is small, tested and keeps JPEGs untouched; adding the items above is less work than
switching. Revisit krilla if tagged PDF/UA (§4.5) becomes a goal (check first that it passes JPEG
data through unchanged).

### 4.2 Text layer: Helvetica + `Tz` vs. glyphless font

**Status (done):** the text layer uses our own glyphless font (`crates/onyxscan-doc/src/glyphless.rs`,
648 bytes, built in code, no third-party font data): Type0 + CIDFontType2, Identity-H, one code
per distinct character of the document, a CIDToGIDMap sending every code to glyph 1 and a
ToUnicode map (ligatures map to their letters). Glyph 1 is a zero-area line across its cell, so it
has a bounding box: with an empty glyph PDFium (Chrome, Edge) gave zero-height character boxes and
found no text at all on turned pages. Placement is unchanged (word boxes in `pdftotext -bbox`
within 0.01 pt of the Helvetica layer). Checked with veraPDF (2u and 2b), Poppler, MuPDF, PDFium,
PDF.js and qpdf, also encrypted. Cost: about 2 KB per file with text (font, CMap, two-byte codes).

| | Onyxscan now: Helvetica, WinAnsi, not embedded, `Tz` per word | Tesseract / OCRmyPDF: "GlyphLessFont" |
|---|---|---|
| Font | Standard 14 font, nothing embedded | Tiny embedded TrueType CIDFont whose glyphs are empty; Type0, Identity-H, CIDToGIDMap, ToUnicode ([pdfrenderer.cpp](https://github.com/tesseract-ocr/tesseract/blob/main/src/api/pdfrenderer.cpp)) |
| Characters | Windows-1252 only; ł → l, Greek/Cyrillic/CJK lost | Any Unicode via ToUnicode; OCRmyPDF 17's "Occulta" font also handles zero-width marks and double-width CJK, and its fpdf2 renderer supports RTL ([OCRmyPDF advanced](https://ocrmypdf.readthedocs.io/en/latest/advanced.html)) |
| Placement | Word box → `Tz` stretch, one size and baseline per line, space after each word | Same idea: each word stretched with `Tz` to its box, words projected onto a straight baseline because viewers "get really confused during copy-paste when the baseline wanders" |
| Copy/paste | Good for Latin-1; the explicit space keeps words apart | Good for all scripts |
| PDF/A | Compliant (mode-3 exemption; WinAnsi exemption for 2u) | Compliant (embedded font, ToUnicode) |
| Risk | Viewers substitute Helvetica metrics; harmless since invisible | Tesseract's own notes: the font "isn't valid" for tools that edit fonts, Acrobat dislikes GID 0 (hence all CIDs map to GID 1) |
| Size | Smallest | + ~1 KB font per file |

Recommendation (M): switch to a Type0 glyphless font with ToUnicode when a page contains
characters outside WinAnsi (or always, for simplicity), keep our per-word `Tz` placement and line
baselines. The Tesseract font program is Apache-2.0 and may be embedded with notice, or we generate
our own minimal TrueType (one empty glyph). Keep these details that viewers rely on:

- One text object per line, words in reading order, a real space (U+0020) between words and a line
  break mapping (new `Td`/`T*` per line) so copy gives lines, not one run.
- Never put the text layer above a skewed image without the same skew: deskew the image first (our
  pipeline) or rotate the line matrix by the baseline angle (Tesseract does).
- Test with Acrobat, Edge (Chromium/PDFium), Firefox (PDF.js), SumatraPDF/MuPDF, macOS Preview,
  Evince: OCRmyPDF keeps its old "sandwich" renderer only for testing because PDF.js and Preview
  "have problems with segmenting its text output".

### 4.3 Small files

**Codecs by page type**

| Page type | Best practice | PDF filter | Encoder (licence) | Notes |
|---|---|---|---|---|
| Colour photo / mixed colour | scanner JPEG unchanged, or re-encode with a better encoder | DCTDecode | `image` (MIT), `mozjpeg` (IJG), `jpegli` (BSD-3) | quality 75–85 at 300 dpi; chroma subsampling 4:2:0 |
| Grey text | 1-component JPEG after whitening | DCTDecode | as above | whitening removes paper texture → fewer bits |
| Black text only | **1-bit** | CCITTFaxDecode (G4) or JBIG2Decode | [`fax`](https://crates.io/crates/fax) (MIT) | G4 is in every PDF reader and allowed in all PDF/A parts |
| 1-bit, smaller | JBIG2 **generic region (lossless)** | JBIG2Decode (PDF 1.4+) | C [jbig2enc](https://github.com/agl/jbig2enc) (Apache-2.0, needs Leptonica); Rust [`jbig2enc-rust`](https://crates.io/crates/jbig2enc-rust) (MIT AND Apache-2.0, small project, archived into a monorepo) | **Never symbol mode / lossy**: substitution changes digits (OCRmyPDF removed `--jbig2-lossy` in v17 for this reason) |
| Colour/grey pages with text, smallest | **MRC** (see below) | mask: CCITT/JBIG2; layers: DCT (or JPX) | own code | ABBYY/ScanSnap "high compression" style |

**MRC (mixed raster content)**, as in ITU-T T.44 and DjVu, and as the Internet Archive does it
([archive-pdf-tools](https://archive-pdf-tools.readthedocs.io/)):

1. Mask: 1-bit, full resolution (300 dpi), from Sauvola on the whitened grey image, cleaned
   (despeckle); OCR boxes can confirm what is text.
2. Foreground: the colour of the text, low resolution (e.g. 1/3–1/6), heavily compressed; only
   visible through the mask, so its artefacts do not show.
3. Background: the page with text removed (fill mask pixels with the surrounding colour, i.e.
   inpaint/blur), downsampled (1/2–1/3), JPEG.
4. PDF: draw background image; then the foreground image with the mask as `/SMask`, or as an
   `/ImageMask` stencil filled with one colour when the text is single-coloured (cheapest: black
   text = background JPEG + one stencil). Note PDF/A-1 forbids SMask (transparency); PDF/A-2 allows it.

Archive.org reports 3–15× smaller files depending on quality. Effort L (mask quality decides
everything; text must stay as sharp as the scan). Do it after B&W/G4 and whitening, which deliver
most of the win for plain letters.

**JPEG2000**: better than JPEG at low rates, allowed from PDF/A-2. Encoders: OpenJPEG (BSD-2, C,
via `openjpeg-sys`), Grok (AGPL-3.0: do not use), Kakadu (proprietary). Not worth the C dependency
for documents; MRC with JPEG backgrounds gets most of the benefit.

**Other size items**: compress content streams with Flate (`miniz_oxide`, MIT/Zlib/Apache-2.0);
object and xref streams (PDF 1.5, allowed in PDF/A-2) save a little on many-page files; don't embed
thumbnails.

### 4.4 Linearisation ("fast web view") — Low

Lets a browser show page 1 before the download finishes. Useful only for files served over HTTP;
for local and NAS files negligible. If wanted: post-process with qpdf `--linearize` (Apache-2.0)
or write linearised directly. Skip for now.

### 4.5 Tagged PDF / accessibility (PDF/UA) — M–L, Low–Med

A scanned page with an invisible OCR layer is not accessible by itself: PDF/UA-1 needs a
structure tree (paragraphs, headings), document language, title shown in the window
(`DisplayDocTitle`), the page image marked as artifact or figure with alt text, and the text in
logical order. Minimal useful step (M): `/Lang` from the OCR language, `/MarkInfo`, title in XMP,
one `P` structure element per Tesseract paragraph. Full PDF/UA is a public-sector requirement more
than a home-user one; `krilla` supports PDF/UA-1 if we ever need it. archive-pdf-tools claims
"basic PDF/UA" for its MRC output, which shows it can be combined with compression.

### 4.6 Metadata

Fill XMP and `/Info`: title (from the content-based file name, TODO ★), `CreateDate` (scan time),
`CreatorTool` = "Onyxscan x.y (ScanSnap iX1600, 300 dpi)", `Producer`, language, keywords. Search
tools (Windows Search, Paperless-ngx, Spotlight) read these.

---

## 5. Distribution and trust

### 5.1 Windows code signing and SmartScreen

Facts:

- SmartScreen reputation is per file hash and per signing certificate; "new files that are unsigned
  have no reputation by default"; EV certificates "are no longer treated specially" since 2024, so
  EV is no longer worth the price for SmartScreen. Sign everything (exe, msi, dll) with one
  certificate, SHA-256, keep the certificate (and its subject) as long as possible
  ([Eric Lawrence, Best practices for SmartScreen AppRep](https://textslashplain.com/2024/11/15/best-practices-for-smartscreen-apprep/);
  [DigiCert](https://knowledge.digicert.com/alerts/ev-signed-application-showing-microsoft-defender-smartscreen-warnings)).
- Microsoft Store: MSIX packages are signed by the Store; **MSI/EXE submissions must be signed by us**
  with a certificate chaining to the Microsoft Trusted Root Program; individual registration has
  been free since September 2025 ([Microsoft code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options),
  [Windows blog](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/)).

Options for an individual developer in Germany:

| Option | Cost | Who is named as publisher | Catch | Source |
|---|---|---|---|---|
| **Azure Artifact Signing** (formerly Trusted Signing) | $9.99/month Basic (5,000 signatures) | the individual | **"Individual developers must be located in the United States or Canada"** (organisations: EU allowed) — not available to him as a private person | [quickstart](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart), [pricing](https://azure.microsoft.com/en-us/pricing/details/artifact-signing/) |
| **SignPath Foundation** | free | "SignPath Foundation" | OSI licence without commercial dual licensing, automated CI build from the public repo, same team signs and maintains, MFA, published code-signing policy, per-release approval | [terms](https://signpath.org/terms) |
| **Certum Open Source Code Signing** (cloud, SimplySign) | listed at €69 (shop, gross; whether that is the cloud variant must be checked at checkout) | "Open Source Developer, <name>" | identity check; certificate validity shortened to max. 459 days from Feb 2026; cloud signing in CI is awkward | [Certum shop](https://shop.certum.eu/open-source-code-signing-on-simplysign.html) |
| Commercial OV certificate (Sectigo, DigiCert, SSL.com …) | ~€100–400/year (reseller prices vary) | the individual | HSM/cloud key required since 2023 | – |
| **MSIX via Microsoft Store** | free | his Store publisher name | Store installs are trusted without SmartScreen; Tauri builds only MSI/NSIS ("Currently Tauri only generates EXE and MSI installers"), MSIX must be packaged separately; unsigned direct downloads remain | [Tauri: Microsoft Store](https://v2.tauri.app/distribute/microsoft-store/) |

Recommendation: apply to **SignPath Foundation** as soon as the public repo exists (it requires a
released project, so release 0.1 unsigned with a clear README note); Certum OSS as fallback.
Tauri's signing guide covers custom sign commands for both ([Tauri: Windows signing](https://v2.tauri.app/distribute/sign/windows/)).

### 5.2 Channels

| Channel | Effort | Reach | Requirements / notes | Source |
|---|---|---|---|---|
| GitHub Releases | S | base | MSI/NSIS, AppImage, .deb, .rpm, `latest.json` for the updater, checksums, attestations | [Tauri updater](https://v2.tauri.app/plugin/updater/) |
| **winget** (`microsoft/winget-pkgs`) | S | High on Windows | PR with manifest (`wingetcreate`/Komac); automated validation installs the package, checks for malware, silent install, uninstall; SmartScreen URL reputation errors happen; unsigned installers are accepted but signed ones fail less often | [Microsoft Learn](https://learn.microsoft.com/en-us/windows/package-manager/package/repository) |
| **Microsoft Store** | M | High, trusted | EXE/MSI listing: offline WebView2 installer, silent install (`/S`, `/quiet`), code signed, publisher ≠ product name; or MSIX (Store signs) | [Tauri](https://v2.tauri.app/distribute/microsoft-store/) |
| Chocolatey | S–M | Med | community moderation + VirusTotal scan; package downloads from GitHub Releases | [moderation](https://docs.chocolatey.org/en-us/community-repository/moderation/) |
| Scoop (extras bucket) | S | Low–Med | portable zip preferred; popularity criteria for main/extras | [Scoop criteria](https://github.com/ScoopInstaller/Scoop/wiki/Criteria-for-including-apps-in-the-main-bucket) |
| **Flathub** | M | High on Linux desktops | build **from source** offline (`flatpak-cargo-generator`, `flatpak-node-generator`), no prebuilt binaries in the PR, minimal static permissions, portals mandatory where they exist, valid MetaInfo, ID `io.github.<user>.Onyxscan` | [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements), [Tauri Flatpak](https://v2.tauri.app/distribute/flatpak/) |
| **AUR** | S | Med (Arch, Manjaro, EndeavourOS) | `onyxscan-bin` (repackages the .deb) and/or `onyxscan` (builds from source) | [Tauri AUR](https://v2.tauri.app/distribute/aur/), [AUR guidelines](https://wiki.archlinux.org/title/AUR_submission_guidelines) |
| Fedora COPR / openSUSE OBS | S–M | Med | own repos with automatic builds; OBS builds for Fedora, openSUSE, Debian, Ubuntu from one spec | [COPR](https://copr.fedorainfracloud.org/), [OBS](https://openbuildservice.org/) |
| Ubuntu PPA | M | Med | Launchpad builds without network: all crates vendored | [Launchpad PPA](https://help.launchpad.net/Packaging/PPA) |
| Debian/Fedora official | L | High but slow | every crate must be packaged in the distribution | [Debian Rust team](https://wiki.debian.org/Teams/RustPackaging) |
| Homebrew (macOS, later) | S | High on macOS | casks failing Gatekeeper (unsigned/not notarised) are deprecated since Homebrew 5.0 and announced to be disabled from September 2026: needs an Apple Developer ID ($99/year) and notarisation | [Homebrew 5.0.0](https://brew.sh/2025/11/12/homebrew-5.0.0), [Acceptable casks](https://docs.brew.sh/Acceptable-Casks) |

Order: GitHub Releases → winget → AUR → Flathub → Store → the rest on demand.

### 5.3 Flatpak permissions for Onyxscan

- `--share=network`: TCP 53218/53219 and the UDP 52217 broadcast discovery work with it; no portal
  exists for raw sockets. If mDNS/DNS-SD (eSCL scanners) is added, talk to Avahi over D-Bus
  (`--system-talk-name=org.freedesktop.Avahi`) rather than opening port 5353 ourselves.
- Windowing: `--socket=wayland`, `--socket=fallback-x11`, `--share=ipc`, `--device=dri`; tray:
  `--talk-name=org.kde.StatusNotifierWatcher` (Tauri's example finish-args).
- Files: use the file chooser/document portal for "save to folder"; `--filesystem=xdg-documents`
  only if a default folder must work without asking.
- USB (later, §TODO USB backend): `--device=usb` (newer Flatpak) or the USB portal with
  `--usb=vnd:05ca` metadata (Flatpak ≥ 1.15.11); some users report "Unknown device type usb" on older
  Flatpak versions ([Flatpak permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html),
  [build-finish](https://man7.org/linux/man-pages/man1/flatpak-build-finish.1.html),
  [USB portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Usb.html),
  [forum](https://discourse.flathub.org/t/device-usb-reports-unknown-device-type-usb-error/8993)).
- Tesseract: not on the host from inside the sandbox; bundle it as a Flatpak module (Apache-2.0,
  builds from source) with `deu`/`eng` data, others as extensions or downloads.
- Autostart: the Background portal (`org.freedesktop.portal.Background`) instead of writing
  `~/.config/autostart`.

### 5.4 Reproducible builds, SBOM, licence compliance

| Item | How | Effort | Source |
|---|---|---|---|
| Reproducible builds | pinned toolchain (`rust-toolchain.toml` exists), `--locked`, `SOURCE_DATE_EPOCH`, `--remap-path-prefix` in RUSTFLAGS, no timestamps in our own outputs; compare two CI builds | M | [reproducible-builds.org: Rust](https://reproducible-builds.org/docs/rust/), [SOURCE_DATE_EPOCH](https://reproducible-builds.org/docs/source-date-epoch/) |
| Embedded dependency list | `cargo auditable build` puts the crate list into the binary; scanners (Trivy, Grype, `cargo audit bin`) read it | S | [cargo-auditable](https://github.com/rust-secure-code/cargo-auditable) |
| SBOM | `cargo cyclonedx` per release (CycloneDX JSON), plus npm SBOM for the UI tooling | S | [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo) |
| Build provenance | `actions/attest` (successor of `attest-build-provenance`), verify with `gh attestation verify`; SLSA v1.0 Build Level 2 | S | [GitHub docs](https://docs.github.com/en/actions/security-guides/using-artifact-attestations-to-establish-provenance-for-builds) |
| Licence gate | `cargo deny check licenses advisories bans` in CI with an allow-list (MIT, Apache-2.0, BSD-2/3, ISC, Zlib, Unicode-3.0, CC0, IJG …); blocks GPL/AGPL by accident (e.g. `dssim-core` is AGPL-3.0) | S | [cargo-deny](https://embarkstudios.github.io/cargo-deny/) |
| Third-party notices | `cargo about generate` → `THIRD_PARTY_NOTICES` shipped in installer and About dialog (TODO Phase 4 already mentions it) | S | [cargo-about](https://github.com/EmbarkStudios/cargo-about) |
| Vulnerabilities | `cargo audit` / `cargo deny advisories` daily; Dependabot or Renovate | S | – |

### 5.5 Auto-update best practice

The TODO already plans `tauri-plugin-updater` with signed `latest.json`. Additional points:

- Signature check with an offline-kept key (minisign-style in Tauri), HTTPS only, and the private key
  never on a developer laptop without passphrase.
- **Disable the in-app updater in packaged channels** (winget is fine; Store, Flathub, AUR, distro
  repos update themselves): a build-time feature or a `"updater": false` config per channel.
  Self-updating Flatpaks are not possible anyway (read-only `/app`).
- Ask, never force; never during a scan; show release notes; allow "skip this version".
- Staged rollout: keep `latest.json` pointing to the previous version for a day after a release, or
  publish to a "beta" channel first.
- Keep the old version runnable if the update fails (MSI/NSIS do this; for AppImage write next to
  the old file and swap).

---

## 6. Quality engineering

### 6.1 Testing strategy

| Layer | What | Tools (licence) | Effort |
|---|---|---|---|
| Protocol parsers | **Fuzz** frame decoding, SCSI sense/status, user list, VPD, discovery replies: they parse bytes from the network. One fuzz target per parser, corpus seeded from `captures/`, run 10 min per target in nightly CI | [`cargo-fuzz`](https://rust-fuzz.github.io/book/cargo-fuzz.html) (MIT/Apache, needs nightly via `cargo +nightly fuzz`) | S |
| Encoders/decoders | **Property tests**: `decode(encode(x)) == x` for frames and profiles; JPEG header parser never panics; PDF writer output always parses (`lopdf`, MIT) and xref offsets point at objects | [`proptest`](https://proptest-rs.github.io/proptest/) (MIT/Apache) | S |
| Image pipeline | **Golden images**: a corpus of real scans (private, not in the public repo; personal data) plus synthetic pages (rendered text + generated skew, shading, holes, bleed-through, noise) that can be public. Assert geometry exactly (crop box ± 2 px, angle ± 0.1°) and pixels with tolerance (SSIM or RMS via [`image-compare`](https://crates.io/crates/image-compare), MIT; not `dssim-core`, AGPL) | `insta` (Apache-2.0) for snapshots of numbers/JSON | M |
| OCR | **Character error rate** against ground-truth text per corpus page (Levenshtein distance / length); track per engine and preprocessing; fail CI on regressions above a margin | own ~50 lines | S–M |
| PDF | veraPDF on every generated test PDF; text extraction round trip (extracted text = OCR text, order preserved) with `pdftotext` (Poppler, GPL, external tool only) or `lopdf` | external CLIs | S |
| Scanner | fake scanner in `onyxscan-net` (exists); record/replay of real captures | – | – |
| UI | smoke test of the Tauri app with WebDriver (`tauri-driver`) on Windows and Linux | Tauri docs | M |

Blank-page and orientation decisions are classification problems: keep a labelled set and report
precision/recall, not only "test passes".

### 6.2 Crash reporting without telemetry — S

- Rust panics: `std::panic::set_hook` writes message, backtrace, version, OS and the last N log
  lines to a local file in the app data folder; on next start offer "Open report / copy for a GitHub
  issue". Nothing is sent automatically.
- Native crashes (WebView2, Tesseract child, drivers): out-of-process minidumps with
  [`crash-handler` + `minidumper`](https://github.com/EmbarkStudios/crash-handling) (MIT OR
  Apache-2.0); symbolicate on our side with `rust-minidump` tools from uploaded release symbols.
- "Diagnose speichern" (TODO) zips logs + reports with identity, IPs and serial numbers removed.

### 6.3 Performance budgets

The iX1600 delivers 40 ppm / 80 ipm (A4, colour, 300 dpi) per [Ricoh](https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/),
i.e. one image every 0.75 s in duplex. Budgets on a mid-range laptop (to be measured and enforced
in a benchmark test, `criterion` or simple timing in CI with a margin):

| Step | Budget per 300 dpi A4 image |
|---|---|
| decode + crop + blank + whitening + encode | ≤ 400 ms (keeps up with the scanner on one core) |
| B&W: Sauvola + despeckle + G4 | ≤ 150 ms |
| OCR (Tesseract, one core) | asynchronous, may lag; full batch done ≤ 2 s/page after the last sheet |
| PDF writing | ≤ 20 ms/page |
| UI thumbnail visible | ≤ 1 s after the image arrives |
| Memory | ≤ 300 MB for a 50-sheet duplex batch (keep JPEGs, not decoded bitmaps) |

### 6.4 Accessibility of the UI — S–M

- WebView2 exposes the DOM through UI Automation (Narrator, NVDA, JAWS); WebKitGTK exposes it via
  AT-SPI (Orca); WebKitGTK moved from ATK to AT-SPI directly
  ([WebKit bug 235942](https://bugs.webkit.org/show_bug.cgi?id=235942)). So standard semantic HTML +
  ARIA works on both.
- Checklist (WCAG 2.2 AA, [W3C](https://www.w3.org/TR/WCAG22/)): every action reachable by keyboard
  with visible focus; real `<button>`/`<input>` elements; labels on icon buttons; scan progress and
  "saved to …" in an `aria-live="polite"` region; dialogs trap focus and close with Esc; contrast
  ≥ 4.5:1 (also in the AMOLED-black theme); `prefers-reduced-motion`; page thumbnails with alt text
  ("Page 3, front, rotated 90°").
- Test: axe-core in development (MPL-2.0, dev tool only, not shipped), manual pass with NVDA and
  Orca; Tauri tray menus are native and already accessible.

### 6.5 Internationalisation for a vanilla-JS Tauri UI — M

| Option | Licence | For | Against |
|---|---|---|---|
| **Fluent** (`@fluent/bundle`, `@fluent/dom`; Rust `fluent-bundle`) | Apache-2.0 (JS), Apache-2.0 OR MIT (Rust) | same `.ftl` files in Rust (CLI, tray, notifications) and JS; plurals/gender/selectors in the translation, not in code; DOM binding via `data-l10n-id`; Weblate supports it | smaller ecosystem than i18next |
| MessageFormat 2 (`messageformat` v4) | MIT | Unicode standard, stable since CLDR 47 (March 2025) ([Unicode blog](https://blog.unicode.org/2025/03/unicode-cldr-47-release-messageformat-2.html)) | no first-class Rust runtime yet; tooling young |
| i18next | MIT | huge ecosystem | JSON with ICU plugin; Rust side would need a second system |

Recommendation: **Fluent**, files `locales/{de,en}/onyxscan.ftl` shared by `crates/onyxscan-app` and
the UI; use the built-in `Intl.DateTimeFormat`/`Intl.NumberFormat` for dates and sizes (decimal
units). Translations via [Hosted Weblate](https://hosted.weblate.org/hosting/) (free for libre
projects). Note: error messages in Rust crates are German today (`#[error("Bild nicht lesbar")]`);
move user-facing texts to Fluent IDs and keep `Display` for logs in English.

---

## 7. Licence pitfalls

| Project | Licence | Allowed use for Onyxscan |
|---|---|---|
| unpaper | GPL-2.0-only (some files MIT/Apache/0BSD) | read docs/defaults; no code |
| ScanTailor Advanced | GPL-3.0 | ideas only |
| NAPS2 | GPL-2.0-or-later | architecture ideas only |
| OCRmyPDF | MPL-2.0 | ideas; copied files would stay MPL — avoid copying |
| archive-pdf-tools | AGPL-3.0 | MRC ideas only |
| Grok (JPEG2000) | AGPL-3.0 | do not use |
| Ghostscript | AGPL-3.0 | do not bundle or link |
| `dssim-core` | AGPL-3.0 | do not use (take `image-compare`, MIT) |
| `jbig2dec` crate | GPL-3.0 | do not use (take `hayro-jbig2`, MIT OR Apache-2.0, if decoding is ever needed) |
| veraPDF | GPL-3.0 / MPL-2.0 | external CI tool only |
| Poppler (`pdftotext`) | GPL | external test tool only |
| axe-core | MPL-2.0 | dev tool only |
| Tesseract, tessdata | Apache-2.0 | bundle OK with NOTICE |
| Leptonica | BSD-2-style | OK with notice |
| jbig2enc (C) | Apache-2.0; repo also has `doc/PATENTS` | OK; lossless generic mode only |
| PaddleOCR, RapidOCR, docTR, oar-ocr | Apache-2.0 | OK; check each **model's** licence/card separately from the code |
| ONNX Runtime / `ort` | MIT / MIT OR Apache-2.0 | OK |
| `fax`, `imageproc`, `lopdf` | MIT | OK |
| `krilla`, `pdf-writer`, `ocrs`, `rten`, `fast_image_resize` | MIT OR Apache-2.0 | OK |
| `mozjpeg` | IJG | OK with attribution in docs |
| `jpegli`, OpenJPEG | BSD-3 / BSD-2 | OK |
| Compact ICC profiles | CC0-1.0 | OK, no attribution needed |
| Windows OCR language packs | OS component | use via API only, never redistribute |
| Mopria eSCL spec | confidential licence | already noted in TODO: do not redistribute |

Also: Apache-2.0 dependencies are compatible with our MIT OR Apache-2.0 dual licence, but their
NOTICE files must ship (generate with `cargo-about`). SignPath Foundation requires an OSI licence
"without commercial dual-licensing" — MIT OR Apache-2.0 qualifies.

---

## 8. Sources

Image processing
- unpaper: https://github.com/unpaper/unpaper · https://manpages.debian.org/experimental/unpaper/unpaper.1.en.html · https://sources.debian.org/src/unpaper/7.0.0-5/doc/image-processing.md
- ScanTailor Advanced: https://github.com/ScanTailor-Advanced/scantailor-advanced
- Leptonica skew: https://tpgit.github.io/Leptonica/skew_8c.html · https://tpgit.github.io/UnOfficialLeptDocs/leptonica/skew-measurement.html
- Sauvola, fast implementations: https://www-live.dfki.de/fileadmin/user_upload/import/2676_FsDkTmbEfficientImplSpie2008.pdf · https://www.lrde.epita.fr/wiki/Publications/lazzara.13.ijdar · https://arxiv.org/abs/2401.11831
- imageproc: https://docs.rs/imageproc/latest/imageproc/ · https://docs.rs/imageproc/latest/imageproc/contrast/index.html
- ISO 838: https://en.wikipedia.org/wiki/ISO_838
- Jpegli: https://opensource.googleblog.com/2024/04/introducing-jpegli-new-jpeg-coding-library.html · https://groups.google.com/g/libjpeg-turbo-users/c/RKIre8XzhjE

OCR
- Tesseract: https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html · https://tesseract-ocr.github.io/tessdoc/Data-Files.html · https://github.com/tesseract-ocr/tesseract/blob/main/src/api/pdfrenderer.cpp
- OCRmyPDF: https://ocrmypdf.readthedocs.io/en/latest/advanced.html · https://ocrmypdf.readthedocs.io/en/stable/releasenotes/version17.html · https://ocrmypdf.readthedocs.io/en/latest/optimizer.html
- Windows OCR: https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrengine · https://learn.microsoft.com/en-us/windows/powertoys/text-extractor · https://learn.microsoft.com/en-us/windows/ai/apis/text-recognition
- PaddleOCR / RapidOCR / ONNX: https://github.com/PaddlePaddle/PaddleOCR · https://github.com/RapidAI/RapidOCR · https://huggingface.co/monkt/paddleocr-onnx · https://docs.rs/crate/oar-ocr · https://github.com/pykeio/ort · https://github.com/robertknight/ocrs · https://github.com/mindee/doctr
- Reading order: https://arxiv.org/abs/2504.10258
- hOCR / ALTO: https://kba.github.io/hocr-spec/1.2/ · https://www.loc.gov/standards/alto/

PDF
- veraPDF rules: https://github.com/veraPDF/veraPDF-validation-profiles/wiki/PDFA-Parts-2-and-3-rules · https://github.com/veraPDF/veraPDF-validation-profiles/wiki/PDFA-Part-1-rules/
- veraPDF: https://github.com/veraPDF/veraPDF-library
- Compact ICC profiles: https://github.com/saucecontrol/Compact-ICC-Profiles
- krilla: https://github.com/LaurenzV/krilla
- MRC: https://archive-pdf-tools.readthedocs.io/ · https://github.com/internetarchive/archive-pdf-tools
- JBIG2: https://github.com/agl/jbig2enc · https://crates.io/crates/jbig2enc-rust · CCITT: https://crates.io/crates/fax

Distribution
- SmartScreen: https://textslashplain.com/2024/11/15/best-practices-for-smartscreen-apprep/ · https://knowledge.digicert.com/alerts/ev-signed-application-showing-microsoft-defender-smartscreen-warnings
- Artifact Signing: https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart · https://azure.microsoft.com/en-us/pricing/details/artifact-signing/
- SignPath Foundation: https://signpath.org/terms · Certum: https://shop.certum.eu/open-source-code-signing-on-simplysign.html
- Microsoft Store: https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options · https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/
- Tauri: https://v2.tauri.app/distribute/microsoft-store/ · https://v2.tauri.app/distribute/flatpak/ · https://v2.tauri.app/distribute/aur/ · https://v2.tauri.app/distribute/sign/windows/ · https://v2.tauri.app/plugin/updater/
- winget: https://learn.microsoft.com/en-us/windows/package-manager/package/repository
- Flathub/Flatpak: https://docs.flathub.org/docs/for-app-authors/requirements · https://docs.flatpak.org/en/latest/sandbox-permissions.html · https://man7.org/linux/man-pages/man1/flatpak-build-finish.1.html
- Homebrew: https://brew.sh/2025/11/12/homebrew-5.0.0 · https://docs.brew.sh/Acceptable-Casks
- Reproducible builds / SBOM: https://reproducible-builds.org/docs/rust/ · https://github.com/rust-secure-code/cargo-auditable · https://github.com/CycloneDX/cyclonedx-rust-cargo · https://docs.github.com/en/actions/security-guides/using-artifact-attestations-to-establish-provenance-for-builds · https://embarkstudios.github.io/cargo-deny/

Quality engineering
- cargo-fuzz: https://rust-fuzz.github.io/book/cargo-fuzz.html · proptest: https://proptest-rs.github.io/proptest/ · insta: https://insta.rs/
- Crash handling: https://github.com/EmbarkStudios/crash-handling
- iX1600 speed: https://www.pfu.ricoh.com/global/scanners/scansnap/ix1600/
- Accessibility: https://www.w3.org/TR/WCAG22/ · https://bugs.webkit.org/show_bug.cgi?id=235942
- i18n: https://projectfluent.org/ · https://blog.unicode.org/2025/03/unicode-cldr-47-release-messageformat-2.html · https://hosted.weblate.org/hosting/
