---
id: "RESEARCH-008"
title: "Evaluate OCR frameworks for document text extraction (olmOCR 2 vs common baselines)"
priority: "P2"
type: "research"
area: "RESEARCH"
spec: ""
status: "todo"
created: "2026-09-30"
---

# Evaluate OCR frameworks for document text extraction (olmOCR 2 vs common baselines)

## Summary

Survey and evaluate the current OCR framework landscape for converting PDFs,
scans, and images into clean, structured text. The anchor candidate is **olmOCR 2
(`olmOCR-2-7B-1025`)**; the comparison set is the common open baselines that show
up in the same conversation (Tesseract, PaddleOCR / PaddleOCR-VL, EasyOCR, Marker,
MinerU, Surya, and general-purpose VLMs used as OCR). This is a **standalone
capability survey** — no consumer is committed yet. The output is a decision-ready
picture of what to use, when, and at what cost.

## Why this exists

Document text extraction keeps surfacing as a prerequisite for ingestion,
research evidence, and context building, but we have never written down which OCR
framework we would actually reach for or why. The space moved fast: traditional
engines (Tesseract) have been joined by layout-aware pipelines (Marker, MinerU,
PaddleOCR, Surya) and OCR-specialized VLMs (olmOCR, olmOCR 2, DeepSeek-OCR,
Chandra, dots.OCR). Benchmarks and vendor claims are marketing-heavy and
inconsistent, so the choice cannot be made from a leaderboard alone. Recording a
grounded comparison now avoids re-litigating it later and makes any future OCR
dependency an evidence-gated decision rather than a default.

## Scope

Compare the candidates on the dimensions that decide real use:

**Candidates (anchor + baselines)**

- **olmOCR 2** (`olmOCR-2-7B-1025`, built on Qwen2.5-VL-7B, RLVR-trained) — the
  primary candidate.
- Classic engines: **Tesseract**, **EasyOCR**.
- Layout/structure pipelines: **Marker**, **MinerU**, **PaddleOCR / PaddleOCR-VL**,
  **Surya**, **docling**.
- VLM-as-OCR: a general-purpose VLM baseline (e.g. Qwen2.5-VL) and, where
  reachable, hosted APIs (Mistral OCR, Gemini, GPT) as an upper reference.

**Evaluation dimensions**

- Output quality: plain text, reading order, tables, math/LaTeX, headers/footers,
  multi-column, degraded/handwritten scans.
- Output format: Markdown/HTML/LaTeX structure vs raw text.
- Deployment: local CPU vs GPU requirements, VRAM, offline vs API, batch
  throughput, licensing.
- Cost/latency at realistic page volumes (per-page cost, pages/min).
- Operability: install/runtime complexity, pipeline ergonomics, fine-tuning
  support, reproducibility.
- Fit as a general-purpose ingestion step vs a research-specific one.

Because there is no committed consumer, this is deliberately broad: the goal is a
ranked recommendation with clear tradeoffs, not one integration.

## Questions to answer

- For realistic documents (academic papers, scans, tables, math, multi-column),
  does olmOCR 2's benchmark lead hold up, and against which baselines does it
  actually matter?
- What are the hard deployment constraints (GPU/VRAM, CPU fallback, offline,
  licenses) that would disqualify a candidate regardless of quality?
- When is a cheap classic engine (Tesseract) or a layout pipeline (Marker, MinerU,
  PaddleOCR) good enough, and when is an OCR-specialized VLM worth it?
- What is the realistic per-page cost and throughput for the top candidates on
  available hardware?
- Is there a clear default recommendation, and what would trigger a different
  choice?

## Non-goals

- Committing to, integrating, or adding an OCR dependency to any product.
- Building an ingestion/retrieval pipeline on top of an OCR result.
- Training or fine-tuning an OCR model.
- Exhaustive sourcing of every OCR project in existence; the named set is the
  survey frame and may be trimmed if a candidate is clearly irrelevant.

## How to inspect and verify

- Read primary sources, not aggregator posts: olmOCR 2 blog/paper
  (`allenai.org/blog/olmocr-2`, arXiv 2510.19817) and the olmOCR-2 Hugging Face
  model card, plus each baseline's own docs/repo and its benchmark harness.
- Prefer running a **small common set of documents** through the top 3–4
  candidates on available hardware and comparing actual output, rather than
  trusting published scores. Record exact commands and captured outputs.
- Note benchmark provenance: olmOCR-Bench is authored by the olmOCR team, so treat
  its olmOCR-leading score as directionally useful, not neutral.
- Record access date, version/checkpoint, and hardware for every claim.

## Done when

- Each in-scope candidate has a short evidence-backed profile: what it is, output
  format, deployment requirements, licensing, and observed quality.
- At least the top candidates were run on a shared sample (or an explicit reason is
  recorded for why a run was not possible and only published evidence is used).
- A ranked recommendation exists with the conditions under which a different
  candidate wins, including a "do nothing / classic engine is enough" outcome if
  supported.
- Cost, latency, and deployment constraints are stated with sources.
- Any follow-up (e.g. an ingestion-integration card) is split out or explicitly
  deferred.

## Recommended verification

- Re-run at least one candidate alongside olmOCR 2 on the same page and inspect the
  raw output, not just the score.
- Confirm every published benchmark number is attributed to its source and dated.
- Confirm no product code or dependency was changed by this survey.
- Confirm the recommendation does not assume a GPU or license that the user does
  not have.

## Related Items

- `RESEARCH-003` Evaluate the external R&D department's evidence supplementation
  (external evidence intake, where document OCR could feed in)
- `RESEARCH-004` Provide the Feynman/Research-Department utility surface in `ort`
- `RESEARCH-001` Feynman research method vs `ort` (prior research-method evaluation)
- aa-studies `docs/feynman_role_for_optimization.md` (external, literature/PDF
  workflow notes)

## Notes

- Anchored on **olmOCR 2** (`olmOCR-2-7B-1025`, Oct 2025 release): a 7B VLM
  fine-tuned from Qwen2.5-VL-7B with RL from verifiable unit tests; reports roughly
  82.4 on the olmOCR-Bench overall and ships an FP8 checkpoint plus an inference
  toolkit. Treat the score as team-authored.
- "OCR base" is interpreted here as the classic/common baseline set rather than a
  single named product; adjust the candidate list if a specific "OCR base" tool was
  intended.
- Standalone survey with no committed consumer; a null/no-op recommendation is a
  valid outcome.
- Local hardware availability is a real constraint for VLM-based candidates —
  record what was actually runnable before drawing conclusions.
