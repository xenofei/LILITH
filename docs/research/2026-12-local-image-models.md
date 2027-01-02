# Six local picture models, side by side (December 2026)

**Date:** drawn and judged on 2026-12-31 and 2027-01-01, on ComfyUI 0.49.3. Section 5 says when each licence was read.
**What this is:** AI-259 says that a local model is chosen by its pictures, not by its name. This note says what was compared for the first version of the Generate panel, what came out, and what was decided.
**What it isn't:** a ranking for everybody. One person judged 20 ideas. Somebody else, or other ideas, could come to another order.

## 1. The result

- **Qwen-Image 2.1 Turbo** was kept most often in both rounds. With objects it was ahead of every other model.
- **FLUX 3 Image Klein** was ahead for places with quick drafts. Drawn large it lost that lead.
- **Anima Turbo** was level with Qwen for characters. It is the fastest, and its licence allows any use of its drafts. For a finished picture, see the upscaler in section 5.
- **Decision (2027-01-01):** LILITH starts with Anima, and gets Qwen-Image 2.1 Turbo as a second model, with the hint that it is best for objects (IMG-112, IMG-189).

## 2. How it was done

- **20 ideas:** eight characters, six places, six objects. Each was written once and then put into every model's own prompt form (tags for Anima, sentences for the others). Prompts and seeds were fixed before the first picture and were the same for all.
- **Round 1:** quick drafts of about one megapixel, with two seeds: 240 pictures.
- **Round 2:** twelve of the ideas as large pictures of about 2.3 megapixels, with one seed: 60 pictures. There were two ways to get there: LILITH's finish (the draft is enlarged and drawn over by GleamPalette v3, an Anima model, at denoise 0.35), and the model alone, at that size from the start.
- **Judging:** one picture at a time, in a mixed order and without the model's name: keep it, or throw it away.
- **How sure:** two pictures of one idea are mostly judged alike. So the numbers below come from drawing the ideas, not the pictures, again at random: 4,000 times for round 1 and 10,000 times for round 2.

| Model | Settings |
|---|---|
| Anima Turbo 1.2 | 8 steps, CFG 1, `euler`, `simple` |
| FLUX 3 Image Klein, int8 | 16 steps, CFG 1, `er_sde`, `simple`; its own model rewrites the prompt first |
| Krea 2 Turbo, int8 | 8 steps, CFG 1, `euler`, `simple` |
| MOSS-Image SFT, int8, with the 8-step add-on at 0.7 | 8 steps, CFG 1, `euler`, `simple` |
| Qwen-Image 2.1 Turbo, int8 | 8 steps, CFG 1, `euler`, its own schedule |
| Z-Image Turbo, int8 | 8 steps, CFG 1, `res_multistep`, `simple`, shift 3 |

## 3. Round 1: quick drafts

Kept:

| Model | All (40) | Characters (16) | Places (12) | Objects (12) |
|---|---|---|---|---|
| Qwen-Image 2.1 Turbo | **25** | 7 | 6 | **12** |
| FLUX 3 Image Klein | 22 | 4 | **10** | 8 |
| Anima Turbo 1.2 | 18 | 7 | 5 | 6 |
| Krea 2 Turbo | 15 | 2 | 4 | 9 |
| MOSS-Image SFT, 8-step add-on | 13 | 4 | 3 | 6 |
| Z-Image Turbo | 11 | 1 | 6 | 4 |

- **All:** Qwen before Anima in 98 of 100 random draws, and before Krea, MOSS and Z-Image in 99 or more. Qwen and FLUX can't be told apart, nor FLUX and Anima.
- **Places:** FLUX before every other model in 99 of 100.
- **Objects:** Qwen before every other model in 96 or more of 100.
- **Characters:** Qwen and Anima are level, and both are before Krea and Z-Image in 99 or more. Three ideas were kept from no model: a dancing pair, a sitting reader, and people playing cards at a table. Several bodies and busy hands are still hard for all six.

## 4. Round 2: large pictures

Kept:

| Entry | All (12) | Characters (6) | Places (3) | Objects (3) |
|---|---|---|---|---|
| Qwen, drawn large | **10** | 4 | 3 | 3 |
| Qwen, finished | 6 | 3 | 2 | 1 |
| Anima, finished | 5 | 2 | 2 | 1 |
| Anima, finished with quality words | 4 | 2 | 2 | 0 |
| FLUX, drawn large | 3 | 1 | 2 | 0 |

- **How sure:** Qwen drawn large comes before Qwen finished in 95 of 100 random draws, before Anima finished in 97, and before the other two in 99 or more. Those four can't be told apart.
- **The finish doesn't help Qwen.** Four of its drafts that were kept in round 1 weren't kept any more after the finish, four others were won. So Qwen's profile offers large sizes and no finish.
- **Quality words in the finish** ("masterpiece, best quality" and the like) didn't help Anima. Its profile stays without them.
- **This round was a little unfair to Anima:** it always finished the first draft. In use, a person finishes the best one of several.

## 5. Time, memory and licences

Measured on a 16 GB GPU with large system RAM. Times are middle values, for one more picture once the model is loaded. Memory is everything on the card, the desktop too.

| Model | A draft | A large picture | Card, at most | Licence | Read |
|---|---|---|---|---|---|
| Anima Turbo 1.2 | 1.8 s | 15.8 s more for the finish | 12.9 GB | CircleStone Non-Commercial v1.2: the model for non-commercial use only, its pictures for any use ([text](https://huggingface.co/circlestone-labs/Anima/blob/main/LICENSE.md)). The finish's upscaler, 2x-AnimeSharpV4: CC BY-NC-SA 4.0, non-commercial; it doesn't say whether that covers the pictures ([page](https://huggingface.co/Kim2091/2x-AnimeSharpV4)) | 2026-12-24, the upscaler 2027-01-01 |
| Qwen-Image 2.1 Turbo | 3.2 s | 21.8 s (10.9 to 42.5) | 15.5 GB | Qwen Research: non-commercial use only, for research and evaluation. It doesn't say whether the pictures may be sold ([text](https://huggingface.co/Qwen/Qwen-Image-2.1-Turbo/blob/main/LICENSE)) | 2027-01-01 |
| FLUX 3 Image Klein | 3.5 s, for a new idea 8.1 s | 12.7 s | 15.5 GB | FLUX Kommunity: personal use free, commercial use under US$5M of yearly revenue, with duties ([copy](https://huggingface.co/unsloth/flux-3-image-klein-GGUF)) | 2026-12-30 |
| Krea 2 Turbo | 4.8 s | not drawn | 15.2 GB | Krea 2 community: commercial use under US$1M of yearly revenue, with duties ([text](https://www.krea.ai/krea-2-licensing)) | 2026-12-30 |
| MOSS-Image SFT, 8-step add-on | 2.0 s | not drawn | 14.8 GB | Apache-2.0 | 2026-12-30 |
| Z-Image Turbo | 2.7 s | not drawn | 14.9 GB | Apache-2.0 | 2026-12-30 |

As AI-259 says, size, age and licence are shown beside the result and decide nothing on their own.

## 6. What is open

- **FLUX and places:** far ahead as a draft (10 of 12), not as a large picture (2 of 3). Three pictures are too few to say why.
- **Qwen at 2048 × 2048:** its maker names that size, and it wasn't compared.
- **Poses, references, edits and add-ons:** not part of this comparison. Each later plan compares for its own job.
- **The finish model and the upscaler** were set before the comparison and not compared with others.
