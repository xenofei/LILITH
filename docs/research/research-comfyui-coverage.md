# ComfyUI add-ons and LILITH's coverage of them (December 2026)

**Research date:** 2026-12-21.
**ComfyUI checked:** a v0.42.1 install read without changes (frontend 1.55.18, built-in Manager 4.2.2), and upstream **v0.49.0** (released 2026-12-15) through its public source and release notes.
**Plans checked:** the spec (`docs/superpowers/specs/2026-10-12-lilith-design.md`), the roadmap (`docs/superpowers/plans/2026-10-12-roadmap.md`), the glossary and the add-on library design behind roadmap rows N55 and N56 (owner decision 2026-12-15).
**Method:** a catalogue of what ComfyUI accepts, a re-audit of the plans against it, four specialist reviews (generation quality, hub and library, competing front-ends, UX), a frontier check of local and hosted models, and two independent final audits. Where a final audit disagreed with an earlier finding, the final audit wins.
**Tags:**
- `[verified]`: checked at a primary source (ComfyUI source or release notes, docs.comfy.org, a model card, a provider's own docs, a leaderboard page).
- `[secondary]`: a third-party article or forum only.
- `[unverified]`: an inference, or something no source settled.

**What this change does and doesn't do.** It adds new spec rules and backlog rows, and it applies the owner decisions of 2026-12-21 (provisional) listed in section 6. No other rule or roadmap row that records an owner decision was changed. Section 7 lists what still waits on the owner: nothing, as of the third round.

---

## 0. Summary

1. **ComfyUI absorbed most of its ecosystem in 2025–26.** Background removal, SAM 3 segmentation, depth and normals, colour tools, step caching, guidance patches, LoRA training and extraction, compositing, loops and switches, and 116 built-in subgraph blueprints are now core. The Manager ships inside core but stays off until ComfyUI starts with `--enable-manager`. [verified]
2. **The pickle risk moved from core to node packs.** Core opens every non-safetensors model with `torch.load(weights_only=True)`, safe on PyTorch 2.6 or later. The risk is packs that load pickles their own way: ultralytics (used by Impact Subpack's YOLO detectors) loads `.pt` files with `weights_only=False` unless `ULTRALYTICS_SAFE_LOAD=1` is set. [verified]
3. **LILITH's plans cover the heart of image generation:** checkpoints and split models, LoRA lists, control layers, inpaint and outpaint, SAM 3.1 selection, BiRefNet cut-outs, SeedVR2 upscaling, workflow import, templates and a hub-backed add-on library. Much of the advanced work lands in the M1b image plans. The architecture (a form that builds the graph, with the graph one click away) matches every competing ComfyUI front-end surveyed.
4. **31 contradictions** were found: 18 inside the plan documents, one between a private reference page and the plans, and 12 between research notes and an earlier audit. Section 3 says how each was resolved.
5. **The biggest feature gaps** are an automatic face-and-hand detail pass and a hires-style refine pass. Both can be built from models the plans already use (SAM 3.1, the frame system, exact paste-back), with no new node pack. This change adds them as IMG-186 and IMG-187.
6. **The local frontier moved after the October research.** FLUX 3 Image Klein, MOSS-Image, Ming-Image 0.2, MiniMax H3-Image, Ideogram 4.6 and Fibo 2.0 are new open-weight families. By owner decision (2026-12-21, provisional), FLUX 3 Image Klein replaces FLUX.2 klein 4B as IMG-113's profile; the others are bench candidates (roadmap N60).
7. **New in this change:** IMG-183 to IMG-188, CORE-183 to CORE-187, AI-257, APP-167, the reservation of `doc.references.*` (IMG-144), the retag of IMG-017 and IMG-078 to M1b, roadmap rows N59 and N60, a note on N54, eight glossary terms, and the owner decisions of 2026-12-21 (provisional) in section 6.

---

## 1. What can be added to ComfyUI (as of v0.42.1 and v0.49.0)

### 1.1 Model folders

Core registers **27 folder keys**; 25 are model folders under `models/`, and `custom_nodes` and `datasets` are not model folders ([folder_paths.py](https://github.com/comfyanonymous/ComfyUI/blob/master/folder_paths.py)). No folder was added between v0.42.1 and v0.49.0. Core matches files only by extension inside a folder, so a file in the wrong folder raises no error: it is simply invisible to the loader that could use it. [verified]

| Folder | What goes there | Status |
|---|---|---|
| `checkpoints/` | All-in-one models; also SAM 3/3.1 and LTX-2.x | current |
| `diffusion_models/` (old `unet/`) | The image or video model alone; also the RT-DETR v4 detector | current; main route for 2025–26 families |
| `text_encoders/` (old `clip/`) | CLIP, T5 and LLM encoders (Qwen3, Qwen3-VL, Gemma, Mistral) | current |
| `vae/`, `vae_approx/` | VAEs; tiny TAE decoders for previews | current |
| `loras/` | LoRA and LyCORIS-family adapters | current |
| `embeddings/` | Textual inversions | in practice SD 1.5 and SDXL only |
| `controlnet/` (also reads `t2i_adapter/`) | ControlNets, T2I-Adapters, Control-LoRAs, union models | current for SDXL, FLUX.1, SD3.5, Qwen-Image |
| `model_patches/` | Control patches for new families (Z-Image Fun ControlNet, Qwen DiffSynth, Anima LLLite, USO, SUPIR) | current, growing |
| `clip_vision/`, `style_models/` | Image encoders; FLUX.1 Redux | current; FLUX.1 era |
| `upscale_models/`, `latent_upscale_models/` | About 40 pixel-upscaler architectures through spandrel; model-specific latent upscalers | current |
| `background_removal/` | BiRefNet (BiRefNet-v2 from v0.48.0) | new in core |
| `geometry_estimation/` | Depth Anything 3, MoGe 1/2/3 | new in core |
| `detection/` | MediaPipe face landmarker; SAM 3D Body (a human mesh and pose model, not a detector) | new in core |
| `frame_interpolation/`, `optical_flow/` | FILM and RIFE; RAFT for VOID video object removal and Video Deflicker (from v0.46.0) | new in core |
| `audio_encoders/` | wav2vec2, Whisper, MERT | new in core |
| `photomaker/`, `gligen/`, `hypernetworks/`, `configs/`, `diffusers/`, `classifiers/` | legacy or unused | legacy |

Node packs add their own folders when installed: Impact Subpack `ultralytics/bbox` and `ultralytics/segm`, Impact Pack `sams/` and `onnx/`, BiRefNet_ll `BiRefNet/`, InstantID `instantid/` and `insightface/`, facerestore_cf `facerestore_models/` and `facedetection/`. ComfyUI-GGUF registers its own keys (`unet_gguf`, `clip_gguf`) over the same directories, and only its loader nodes list `.gguf` files. The whole tree can also be moved with `--base-directory` and `--models-directory`, besides `extra_model_paths.yaml`. [verified]

### 1.2 Base-model families

Most pre-2025 families (SD 1.5, SDXL and its descendants, SD3.x, Stable Cascade) and LTX-2.x ship as single checkpoints; almost every 2025–26 family ships split into a diffusion model, an LLM-style text encoder and a shared VAE ([supported_models.py](https://raw.githubusercontent.com/comfyanonymous/ComfyUI/master/comfy/supported_models.py)). [verified] A shared VAE doesn't make add-ons interchangeable: `flux2-vae` serves FLUX.2, FLUX 3, Ideogram 4.6 and RMBG 3.0, and their LoRAs don't cross over.

| Family | Ships as | Text encoder | Add-on notes |
|---|---|---|---|
| SDXL, Pony V6, Illustrious, NoobAI | checkpoint | CLIP-L + CLIP-G | one architecture; LoRAs load across the line but work best on their own base; NoobAI's v-prediction branch needs v-prediction sampling ([ModelSamplingDiscrete](https://docs.comfy.org/built-in-nodes/ModelSamplingDiscrete.md)) [verified] |
| Pony V7 | not SDXL | — | flow-matching transformer; Pony V6 LoRAs don't carry over [secondary] |
| FLUX.1 family | split | CLIP-L + T5-XXL | mostly shared LoRAs; Chroma uses T5-XXL only |
| FLUX.2 Dev, FLUX.2 Klein 4B/9B, FLUX 3 Klein | split | Mistral-3 24B; Qwen3-4B/8B; Qwen3-VL-4B | separate add-on ecosystems ([FLUX 3 Klein](https://docs.comfy.org/tutorials/flux/flux-3-klein)) [verified] |
| Z-Image Base / Turbo | split | Qwen3-4B | one architecture; LoRA transfer between them is unsourced [unverified] |
| Qwen-Image (Edit, 2512, Layered), Qwen-Image 2.1 | split | Qwen2.5-VL-7B; Qwen3-VL | 2.1 is a separate key set |
| Krea 2 RAW / Turbo | split | Qwen3-VL-4B | Krea says RAW-trained LoRAs work on Turbo ([Krea 2](https://docs.comfy.org/tutorials/image/krea/krea-2)) [verified] |
| Anima | split | Qwen3 0.6B | Cosmos-Predict2-derived in ComfyUI's source ([Anima](https://docs.comfy.org/tutorials/image/anima/anima)) [verified] |
| Ideogram 4.6 open weights | split | Qwen3-VL-8B | non-commercial; ComfyUI 0.48.0 or later ([Ideogram 4.6](https://docs.comfy.org/tutorials/image/ideogram/ideogram-4-6)) [verified] |

### 1.3 Adapters

Core's weight-adapter code implements **LoRA, LoHa, LoKr, OFT, BOFT and GLoRA**, with DoRA as a `dora_scale` flag on top, plus full-weight "diff" patches. There is no IA3. Control-LoRAs go in `controlnet/`, not `loras/` ([weight_adapter](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/weight_adapter/__init__.py); [controlnet.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/controlnet.py)). [verified]

`LoraLoader` has separate model and text-encoder strengths (ComfyUI's own name for the value), each from −100 to 100; negative values are how slider LoRAs push a trait the other way. `LoraLoaderModelOnly` suits new families, whose LoRAs usually train only the diffusion model. "Load LoRA (Model)" and "Load LoRA (Text Encoder)" were added in v0.40.0 ([nodes_lora_stack.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy_extras/nodes_lora_stack.py)). Core **hooks** apply a LoRA to one prompt or region with a strength scheduled across steps ([nodes_hooks.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy_extras/nodes_hooks.py)). [verified]

Speed LoRAs are a usage category: SDXL-Lightning ships 2-, 4- and 8-step LoRAs and a 1-step model, and Hyper-SD covers 1 to 16 steps ([SDXL-Lightning](https://huggingface.co/ByteDance/SDXL-Lightning); [Hyper-SD](https://huggingface.co/ByteDance/Hyper-SD)). DMD2's code is CC BY-NC-SA 4.0 and its weights CC BY-NC 4.0 ([DMD2](https://github.com/tianweiy/DMD2)). [verified]

### 1.4 Control and reference

Five loading paths: `controlnet/` (classic, union and DiT ControlNets, T2I-Adapters, Control-LoRAs); `model_patches/` (the 2025–26 Fun and DiffSynth controls, Anima LLLite, USO, SUPIR); `style_models/` with `clip_vision/` (FLUX.1 Redux); edit models whose references enter as latents (FLUX.1 Kontext, FLUX.2 and OmniGen2 through `ReferenceLatent`, HiDream-E1 through `InstructPixToPixConditioning`; only Qwen-Image-Edit also passes the image into its vision-language encoder); and node-pack identity adapters. ComfyUI_IPAdapter_plus and ComfyUI_InstantID have been maintenance-only since 2025-04-14 and cover SD 1.5, SDXL and Kolors; IP-Adapter patches the MODEL, while ControlNet changes the conditioning ([IPAdapter_plus](https://github.com/cubiq/ComfyUI_IPAdapter_plus)). [verified] InsightFace models are reported to be licensed for non-commercial research only [secondary].

### 1.5 Finishing, detection and quality patches in core

- **Upscaling and restoration:** spandrel 0.4.2 (ESRGAN, RCAN, SwinIR, HAT, DAT, PLKSR, GFPGAN, RestoreFormer, LaMa); CodeFormer needs the non-commercial `spandrel_extra_arches`; SeedVR2 natively with tiled VAE; SUPIR as a model patch ([spandrel](https://github.com/chaiNNer-org/spandrel)). [verified]
- **Background removal:** BiRefNet in `background_removal/`; RMBG 3.0 is a diffusion-style model under CC BY-NC 4.0, needing ComfyUI 0.46 or later ([RMBG 3.0](https://docs.comfy.org/tutorials/utility/rmbg-3-0.md)). [verified]
- **Segmentation and detection:** SAM 3 and 3.1 find every instance of a typed noun such as "hand" ([SAM 3 paper](https://arxiv.org/abs/2511.16719)); RT-DETR v4's classes include `person` but not face or hand; MediaPipe face landmarks and masks. YOLO face and hand detectors remain pack territory (Impact Subpack). [verified]
- **Guidance and speed:** APG, CFG-Zero\*, RescaleCFG, TCFG, NAG, PAG, SAG, FreeU, PerpNeg, Differential Diffusion; the Beta, Align-Your-Steps, GITS and OptimalSteps schedulers; EasyCache and LazyCache; `ColorTransfer`; and `TextGenerate`, which runs a vision-language model inside ComfyUI. APG reduces oversaturation at high CFG ([APG](https://arxiv.org/abs/2410.02416)); NAG restores negative prompts on few-step models ([NAG](https://arxiv.org/abs/2505.21179)); EasyCache skipped 21 of 40 steps on Flux Kontext in its author's test ([PR #9496](https://github.com/Comfy-Org/ComfyUI/pull/9496)). These pay off on many-step models with real CFG and add little on 4–8-step distilled models. [verified]

### 1.6 File formats and pickle safety

Core scans `.ckpt .pt .pt2 .bin .pth .safetensors .pkl .sft`. It opens safetensors as data and every other format with `torch.load(weights_only=True)` ([comfy/utils.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/utils.py)). That mode had a code-execution hole, CVE-2025-32434, fixed in PyTorch 2.6.0 ([NVD](https://nvd.nist.gov/vuln/detail/cve-2025-32434)). [verified]

The remaining risk is in packs:
- **ultralytics** (8.4.x) sets `weights_only=False` whenever its caller leaves the argument out; safe loading is opt-in through `ULTRALYTICS_SAFE_LOAD=1`. [verified: installed package source]
- **Impact Subpack's** `torch.load` wrapper passes the caller's arguments through on the first try and checks its `model-whitelist.txt` only after an `UnpicklingError` ([Impact Subpack](https://github.com/ltdrdata/ComfyUI-Impact-Subpack)). So a YOLO `.pt` loaded through Subpack is fully unpickled whatever the whitelist says. [verified]
- The standard YOLO face and hand detectors exist only as `.pt` pickles ([HF API](https://huggingface.co/api/models/Bingsu/adetailer)). [verified]
- Pickle scanners are evidence, not proof: one vendor reported three picklescan bypasses ([JFrog](https://jfrog.com/blog/unveiling-3-zero-day-vulnerabilities-in-picklescan/)). [verified]
- **TAEF1:** the Hugging Face taef1 repository has only diffusers-format weights, which the previewer can't load, and `madebyollin/taesd` publishes only `.pth` files. Core loads TAESD with `weights_only=True`, and its finder accepts `taef1_decoder.*` with any supported extension, so a local conversion to safetensors would also load. [verified]

CORE-185 turns this into the suite's policy.

### 1.7 Quantized formats

Core loads fp8 (e4m3fn and e5m2, "fp8_scaled"), NVFP4, MXFP8, int8 tensorwise, int8 "convrot", and convrot W4A4, W4A8 and W6A8 natively; v0.47.0 added w3 and w5 formats ([quant_ops.py](https://raw.githubusercontent.com/comfyanonymous/ComfyUI/master/comfy/quant_ops.py)). [verified] Many official Comfy-Org repackages now use them, though Krea 2 Turbo and the FLUX.2 Klein files ship fp8. GGUF needs ComfyUI-GGUF; SVDQuant 4-bit needs ComfyUI-nunchaku (v1.2.1, now `nunchux-ai/ComfyUI-nunchaku`); bitsandbytes NF4 is legacy.

### 1.8 Custom nodes and the Manager

- **Manager v4 ships inside core** as a pip package: install `manager_requirements.txt`, then start with `--enable-manager` ([Manager install](https://docs.comfy.org/manager/install)). [verified]
- It installs from the Comfy Registry: semver, immutable versions and a security scan ([Registry overview](https://docs.comfy.org/registry/overview.md)). Manager's `security_level` and `network_mode` gate installs; git-URL and pip installs are off by default, and its loopback test gates only those. [verified]
- **Refusing a Registry version marked Flagged** shipped in Manager 4.3 (2026-09-18, [PR #3299](https://github.com/Comfy-Org/ComfyUI-Manager/pull/3299)). ComfyUI v0.42.1 pins Manager 4.2.2, which has no Flagged check at all; upstream master pins 4.7. The latest versions of rgthree, KJNodes, Easy-Use, VideoHelperSuite and comfyui_controlnet_aux were all Flagged on 2026-12-21 ([Registry API](https://api.comfy.org/nodes/comfyui-kjnodes)), and the registry gives no reason. [verified]
- Core flags: `--disable-all-custom-nodes`, `--whitelist-custom-nodes`, `--disable-partner-nodes`, and `--offline` (`--disable-api-nodes` is now its deprecated alias) ([cli_args.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/cli_args.py)). `comfy-cli` adds `install-deps --workflow`, snapshots and `bisect` ([comfy-cli](https://github.com/Comfy-Org/comfy-cli)). [verified]
- New packs should use the V3 node API (`io.ComfyNode`, `comfy_entrypoint`); docs say future node features land only there ([V3 migration](https://docs.comfy.org/custom-nodes/v3_migration)). [verified]
- Several packs are frozen or archived: IPAdapter_plus, Essentials and InstantID (maintenance-only), Comfyroll (untouched since July 2024), TiledDiffusion, ComfyUI-MultiGPU, TeaCache. [verified, except the MultiGPU archive month: unverified]

### 1.9 Workflows, subgraphs, blueprints and apps

Workflows exist as canvas "UI" JSON and flat "API" JSON. Core save nodes embed both in PNG, AVIF, EXR, animated PNG and WebP, and MP4/WebM (core has no static WebP save), unless ComfyUI starts with `--disable-metadata` ([workflow metadata](https://docs.comfy.org/development/api-development/workflow-metadata)). Subgraphs (frontend 1.24.3 or later) replace group nodes; subgraph blueprints (frontend 1.27.7 or later) live in `user/default/subgraphs/`, and **116** ship in core's `blueprints/` folder ([subgraph docs](https://docs.comfy.org/interface/features/subgraph)). App Mode, App Builder and ComfyHub (March 2026) turn a workflow into a simple form ([App Mode](https://docs.comfy.org/interface/app-mode)); the App Mode file format is unconfirmed. [verified except the format]

### 1.10 Prompt helpers

Core supports `(text:1.2)` weighting and `embedding:name`. The `{a|b|c}` random choice is the frontend extension `Comfy.DynamicPrompts`: it applies only to widgets that declare `dynamicPrompts: true`, and **API-format jobs posted to `/prompt`, LILITH's route, get no `{}` resolution and no comment stripping** ([CLIPTextEncode](https://docs.comfy.org/built-in-nodes/ClipTextEncode)). Core doesn't read `[a:b:step]`, `<lora:…>` or `__wildcard__` files. `__x__` expands only inside Impact Pack's wildcard nodes; if the pack is missing those nodes fail validation, and literal pass-through happens only when `__x__` is typed into a core text box. [verified] So the suite must resolve wildcard and choice syntax itself before it posts a job (IMG-162).

### 1.11 Settings

`extra_model_paths.yaml`; directory overrides (including `--previews-directory` and `--models-directory`); per-component precision flags; attention backends; `--cache-ram` (now the default); the dynamic-VRAM family (`--lowvram` does nothing while dynamic VRAM is on); previews (server default `none`); `--fast` (documented as potentially quality-deteriorating); the user folder (`comfy.settings.json`, `user.css`, `workflows/`, `subgraphs/`, `comfy.templates.json`); and Manager's own config and snapshots. [verified]

### 1.12 Training and making

Core trains LoRAs natively with experimental nodes and a `datasets/` folder ([TrainLoraNode](https://docs.comfy.org/built-in-nodes/TrainLoraNode)); no tested-family list or VRAM needs are published. Core can also extract a LoRA from two models (saved to `output/loras/`), merge models block by block and save checkpoints. External trainers (kohya sd-scripts, musubi-tuner, OneTrainer, ai-toolkit, SimpleTuner, diffusion-pipe) were all active within two months of 2026-12-21. [verified]

---

## 2. Coverage result

"Lands in" is the spec tag or roadmap row; plans 5a–6b and the M1b image plans aren't written yet, so a row means the documents place it there, not that a task exists.

| Item | Status | Lands in |
|---|---|---|
| Checkpoints, split model files, previews | covered | 6a; Qwen and FLUX.2 in M1b |
| Model inventory states | covered | built (4a), CORE-164 |
| Pickle handling | partly: pickles are never parsed and their download is `exec`, but nothing covered packs that load them unsafely | CORE-185 (this change) |
| LoRA list, trigger words | covered | 6a (IMG-107) |
| Separate model and text-encoder strengths | was missing | IMG-184 records them (this change) |
| Slider LoRAs, speed-LoRA presets | partly | unplaced |
| Embeddings, VAE override | partly | VAE override per run: IMG-185 (this change) |
| Quantized formats | partly | 6a profiles; no choice by VRAM |
| Family checks | partly; header metadata in 4a, fingerprint was M1b (IMG-109) | 6a: family fit and the fingerprint (section 6) |
| ControlNet and preprocessor layers | by profile | Z-Image 6a; SDXL M1b |
| References, IP-Adapter, face identity | partly | M1b; roadmap N57 for characters, on models' built-in reference support (section 6) |
| Regional prompts | covered | M1b (IMG-017 and IMG-078 retagged in this change) |
| Instruction edit; img2img, inpaint, outpaint | covered | M1b; 6a |
| Hires fix / refine pass | was missing | IMG-187 (this change) |
| Detailer (detect, crop, redraw) | was partly covered by "Fix marked" and the repair loop | IMG-186 (this change) |
| YOLO detectors, face restore | missing | not recommended (CORE-185 keeps detectors pickle-free by default) |
| SAM 3.1 select, BiRefNet, LaMa remove brush, Depth Anything 3 | covered | 6a |
| Guidance patches (APG, NAG, PAG, FreeU) | missing | unplaced (recommendation 15) |
| Sampler, scheduler, shift, CFG, steps, CLIP skip per run | was profile-only | IMG-185 (this change) |
| X/Y grid over settings, prompt autocomplete | missing | unplaced |
| Wildcards | partly | M1b (IMG-162) |
| Snapshots | snapshot before every update, one-click restore | 6a (CORE-166, section 6) |
| Subgraphs, blueprints, App Mode | partly / missing | M1b / unplaced |
| Workflow import, templates | covered | 6a recall; M1b Graph tab |
| `extra_model_paths.yaml` | was partly covered: the inventory read only `<root>\models\` | 6a (CORE-164, section 6) |
| Hub import, recreate | covered in roadmap N56 | its own plan directly after 6b (IMG-110, section 6) |
| LoRA training | N18, "consider (owner: yes, after spike)" | M1.5 row's backlog |
| Model merging, LoRA extraction | missing, unplaced | use the ComfyUI tab |

The plans also hold about 25 image capabilities no external reference mentions: the edge-coherence pass, refine-edge brushes, transparent output, workflow-on-a-layer, the critique-and-repair loop, "Fix marked", seamless tiles (N54) and the character and style kits.

---

## 3. Contradictions and how each was resolved

"This change" means a new rule or row, or an edit to a rule that records no owner decision. "Owner decision 2026-12-21" means the owner approved the change (provisional, section 6).

| # | Contradiction | Resolution |
|---|---|---|
| C1 | Hub import is Later in the spec (IMG-110, module map) but 6b or its own plan in the roadmap (N56) | Owner decision 2026-12-21 (provisional): its own plan, directly after 6b |
| C2 | Family mismatch: IMG-109 warns; N55 hides | Owner decision 2026-12-21 (provisional): the three-state family-fit rule |
| C3 | The "no pickle without a yes" rule vs pickle-only files the plans need (YOLO detectors, TAEF1) | This change: CORE-185 |
| C4 | The add-on library (6a) needs family detection scheduled for M1b | This change: IMG-183's fields; owner decision 2026-12-21 (provisional): IMG-109 moves to 6a |
| C5 | Recreate from copied generation data (N56) vs no A1111 metadata in M1 (IMG-027) | Owner decision 2026-12-21 (provisional): IMG-027's exception for recreate |
| C6 | IMG-017 and IMG-078 tagged M1.5, but regional prompts moved to M1b (IMG-150) | This change: both retagged `[M1b]` |
| C7 | "LoRA stacks" at two milestones | Owner decision 2026-12-21 (provisional): the bare mention is removed from M1b, with no new M1b stack features |
| C8 | Library kinds shown in 6a before the operations that use them | Owner decision 2026-12-21 (provisional): storage-only, labelled "used from M1b" |
| C9 | Wildcards have two homes | Owner decision 2026-12-21 (provisional): one kind, the Libraries `wildcard` resource shown in the add-on library |
| C10 | Templates and recreate need per-run settings the spec didn't expose | This change: IMG-185 |
| C11 | The recipe had no field for per-run overrides | This change: IMG-185 and IMG-140's new sub-bullet |
| C12 | M1a tool shapes carry M1b features | This change for `doc.references.*` (IMG-144); owner decision 2026-12-21 (provisional) for IMG-142's fields |
| C13 | `extra_model_paths.yaml` breaks the inventory | Owner decision 2026-12-21 (provisional): CORE-164 reads its folders from 6a |
| C14 | Model card covers never from a hub vs opt-in hub sample pictures | Owner decision 2026-12-21 (provisional): CORE-165's carve-out |
| C15 | Roadmap row 6a's backlog omits N55, which targets 6a | Owner decision 2026-12-21 (provisional): N55 added |
| C16 | N18 had no row | Fixed: the M1.5 row's backlog names N18 with its verdict unchanged |
| C17 | A private planning index ordered the plans differently from the roadmap | Outside this repo; the roadmap governs |
| C18 | A private reference page said a LILITH "Training module" exists | The page meant the Claude plugin's training guide; the suite has only N18. Outside this repo |
| C19 | "Weight" vs "strength" for LoRAs | Owner decision 2026-12-21 (provisional): "strength" everywhere |
| C20 | An earlier audit said pickles are refused | Not so: they are only never parsed. CORE-185 closes the gap |
| C21 | An earlier audit put SDXL ControlNet in M1a | SDXL control is M1b (IMG-180) |
| C22 | Model merging and LoRA extraction were said to be Later | No document places them; use the ComfyUI tab |
| C23 | Differential Diffusion was filed as a model patch | It is a core node |
| C24 | Face restore placed in M1b | Specialists don't recommend it: a region detail pass on the profile's own model keeps the style, and CodeFormer is non-commercial (information only) |
| C25 | One note read a cu128 PyTorch from pin files on an install that ran cu130 | Pin files can disagree with the installed build; CORE-186 flags it |
| C26 | Two counts of a private workflow library | Outside this repo |
| C27 | Known detector hashes: prompt or not | Owner decision 2026-12-21 (provisional): curated known hashes load without a per-file yes (CORE-185) |
| C28 | Detailer placement | M1b operation (IMG-186) |
| C29 | Refine-pass placement | 6a two-pass field, tiled refine in M1b (IMG-187) |
| C30 | Region-scoped LoRAs in core | Core hooks support them; no M1b stack feature is planned (section 6) |
| C31 | App Mode file format | Unverified; spike before planning an import |

---

## 4. Ranked recommendations

Priority and cost are the specialists' estimates (S: hours to a day; M: several days; L: a week or more). GQ = generation quality, HUB = hub and library, FE = competing front-ends, UX = UX and accessibility.

| # | Improvement | By | Priority | Target | Status |
|---|---|---|---|---|---|
| 1 | One family-fit rule | HUB, UX, FE | must | 6a | owner decision 2026-12-21 (section 6) |
| 2 | Header fingerprint in 6a, using ComfyUI's detection keys ([model_detection.py](https://raw.githubusercontent.com/comfyanonymous/ComfyUI/master/comfy/model_detection.py)) | HUB | must | 6a | owner decision 2026-12-21: IMG-109 in 6a |
| 3 | Architecture (hard) and lineage (soft), each with source and confidence; your tag wins; re-identifying never overwrites your fields. Only Civitai's `baseModel` or you can tell Pony, Illustrious and NoobAI apart ([Civitai enums](https://civitai.com/api/v1/enums)) | HUB, UX | must | 6a | IMG-183 |
| 4 | A second hash of the tensor bytes, plus derived AutoV2 and A1111 LoRA hashes; a "same weights" duplicate state | HUB | must | 6a | hash: CORE-183; the `same_weights` state: owner decision 2026-12-21 |
| 5 | Never write into model files ([SwarmUI #26](https://github.com/mcmonkeyprojects/SwarmUI/issues/26)) | HUB | must | 6a | CORE-184 |
| 6 | Exact add-on record in recipes and templates | HUB, UX, FE | must | 6a | IMG-184, for templates by owner decision 2026-12-21 |
| 7 | Per-run sampler, scheduler, shift, CFG, steps, CLIP skip and VAE | GQ, FE, UX | must | 6a | IMG-185 |
| 8 | Pickle and detector policy | all four | must | 6a | CORE-185 |
| 9 | The spec text fixes C1–C19 in one change | HUB | must | 6a | C6, C10, C11 and part of C12 here; the rest by owner decision (section 6) |
| 10 | Region detail pass (Fooocus found regions by text: [Fooocus #3281](https://github.com/lllyasviel/Fooocus/discussions/3281)) | GQ, FE, UX | must | M1b | IMG-186 |
| 11 | Refine pass; community denoise ranges conflict, so measure | GQ, FE | must | 6a; tiled M1b | IMG-187 |
| 12 | Recreate parser for Civitai resources, A1111 infotext and embedded ComfyUI JSON ([Civitai model versions](https://developer.civitai.com/site/reference/model-versions)) | HUB, FE | must | N56's plan | owner decision 2026-12-21: IMG-188, in the hub plan |
| 13 | Hand, face and text checks as QA data | GQ | should | 6a declares; M1b | later plan |
| 14 | Colour match at paste-back (core `ColorTransfer`) | GQ | should | 6a | later plan |
| 15 | Guidance-patch field per profile (APG or RescaleCFG for SDXL; NAG for distilled models) | GQ | should | 6a field | later plan |
| 16 | Speed-LoRA presets that offer their settings | GQ, UX | should | 6a | later plan |
| 17 | Per-profile inpaint routes using installed inpaint ControlNets and LLLite patches | GQ | should | M1b | later plan |
| 18 | Speed options as profile data after an A/B (INT8 attention, EasyCache for many-step profiles only) | GQ, FE | should | 6a spike | later plan |
| 19 | Draft lane on NVFP4 variants (N22 made concrete) | GQ | should | M1b | later plan |
| 20 | X/Y/Z grid over any recipe field, inside the 64-prompt agent cap | FE | should | M1b | later plan |
| 21 | Wildcard syntax resolved by the suite (section 1.10) | FE | should | M1b | later plan |
| 22 | Prompt-box tooling (autocomplete, weight keys, token counter, `<lora:…>` paste parsing) | FE | should | 6a or 6b | later plan |
| 23 | Snapshot before every ComfyUI or pack update, with one-click restore | FE | should | 6a | owner decision 2026-12-21: CORE-166 in 6a |
| 24 | Trigger words as linked prompt chips | UX | should | 6a | later plan |
| 25 | A non-expert strength control: slider plus typed field, the two values behind "More", ranges below zero | UX, HUB | should | 6a | later plan |
| 26 | A layered Generate panel with plain labels | UX | should | 6a | later plan |
| 27 | Plain wording for owner-facing labels | UX | should | 6a, DF | later plan |
| 28 | Model and add-on cards with family, kind, format safety, size, licence, source | UX, HUB | should | 6a; N56 | later plan |
| 29 | Hub hygiene: free-only and takedown-aware updates, hash-verified downloads, licence snapshots | HUB | should | N56's plan | later plan |
| 30 | Disk and duplicates view, Trash only; read sidecar files as untrusted hints | HUB | should | 6a | later plan |
| 31 | Opt-in smoke-test strip on import | HUB, UX | should | N56's plan | later plan |
| 32 | Plain import and recreate summaries; Qt accessibility | UX | should | 6a; N56 | later plan |
| 33 | Region refinements from Krita AI's model ([Krita regions](https://docs.interstice.cloud/regions/)) | FE, UX | should | M1b | later plan |
| 34 | Doctor flags pin files that disagree with the installed torch build | GQ | should | 6a | CORE-186 |
| 35 | Vary subtle/strong, compare wipe/overlay, describe-this-picture, a chime, a pose editor, App Mode import | FE | could | various | compare wipe: owner decision 2026-12-21 (APP-167); the rest later |
| 36 | Advisory quality ranking, only if it beats chance on 50 marked pictures | GQ | could | 6b, M1b–M1.5 | later plan |
| 37 | Native LoRA-training spike for N18 | GQ | could | M1.5 | later plan |
| 38 | BLAKE3 hash, favourites, OpenModelDB, an out-of-process pickle scanner | HUB | could | Later | later plan |

The specialists' "not recommended" list (Nunchaku, a global `--fast`, face restore, unofficial hub archives, InstantID/PuLID/PhotoMaker for now, T2I-Adapter, GLIGEN, hypernetworks) is their view only. The owner has since decided (2026-12-21, provisional) that character references rely on models' built-in reference support, with InstantID, PuLID and PhotoMaker not planned for now (section 6).

---

## 5. Frontier check (2026-12-21)

### 5.1 Local open weights

Leaderboards read 2026-12-21: [Artificial Analysis open-weights text-to-image](https://artificialanalysis.ai/image/leaderboard/text-to-image/open-weights), [Artificial Analysis editing](https://artificialanalysis.ai/image/leaderboard/editing) and [Arena text-to-image](https://arena.ai/leaderboard/text-to-image) (updated 2026-12-16). [verified]

| Family | Params | Licence | ComfyUI needed | AA open T2I Elo | 16 GB fit [unverified] |
|---|---|---|---|---|---|
| Ming-Image 0.2 Design | 6B | MIT | class present in 0.42.1; whether 0.2 loads there is unverified | 1093 (1st) | DiT yes; its 12.8 GB text encoder is heavy |
| MiniMax H3-Image | 33.1B | MiniMax H3 Image Community License | 0.45.0 | 1064; top open editor (AA editing 1130) | doubtful (nvfp4 DiT 12.5 GB) |
| Qwen-Image 2.1 | 7.1B | Qwen Research License (non-commercial) | 0.37 | 1045; Arena's best open model | DiT yes; edits are tight |
| FLUX 3 Image Klein | 5.6B | FLUX Kommunity License, free under $5M yearly revenue, gated ([BFL](https://bfl.ai/blog/flux-3-image-klein)) | 0.41.0 | 1038 | yes |
| Fibo 2.0 | 8.1B | CC BY-NC 4.0 | 0.43.0 | 1036 | likely |
| Z-Image Turbo | 6B | Apache-2.0 | core | 935 | yes (measured in M0, IMG-111) |
| FLUX.2 klein 4B | 4B | Apache-2.0 | core | 835 | yes |
| MOSS-Image | 5.08B | Apache-2.0 | 0.42.0 (0.43.0 for its edit LoRA) | not listed | yes |
| Krea 2 Turbo | 12.8B | Krea 2 Community License, gated | core | not listed | nvfp4 file only |
| Anima | 2B | CircleStone Labs Non-Commercial License | core | not listed | yes |
| Ideogram 4.6 dev | 9.3B | non-commercial, gated ([Comfy docs](https://docs.comfy.org/tutorials/image/ideogram/ideogram-4-6)) | 0.48.0 | not listed | unverified |

- FLUX 3 Image Klein beats FLUX.2 klein 4B by about 200 Elo on text-to-image and 128 on editing. By owner decision (2026-12-21, provisional) it is now IMG-113's profile, with FLUX.2 klein 4B kept only as the Apache-2.0 fallback for projects meant for release.
- No public source gives speed or VRAM figures for the new families on a 16 GB card, so the bench is the only way to know.
- Upscaling: SeedVR2's nvfp4 builds (3B 2.0 GB, 7B 4.8 GB; Apache-2.0) suit NVFP4-capable cards; NVIDIA's PiD 1.5 decodes a latent at 4× but is non-commercial.
- Local helper models: ComfyUI's core `TextGenerate` node already hosts Gemma 4, Qwen3.5 and Qwen3-VL with image input, so a local judge could run inside ComfyUI rather than as a second process ([Comfy Gemma 4](https://docs.comfy.org/tutorials/llm/gemma4/gemma4)). [verified node support; the fit is an inference]
- ComfyUI v0.49.0 adds core **Seamless Tiling** and **Seamless Tiling (VAE)** nodes for the Flux, Ideogram, Krea, MOSS, Qwen-Image, Z-Image and MiniMax families, which serve N54's seamless-tile mode ([releases](https://github.com/Comfy-Org/ComfyUI/releases)). [verified release note; the fit for N54 is an inference]

Version gates, upstream releases ([releases](https://github.com/Comfy-Org/ComfyUI/releases)): 0.43.0 MOSS edit and control, Fibo 2.0; 0.44.0 P-H3-Image, the MiniMax-H3 latent upscaler; 0.45.0 MiniMax H3-Image, RelayVSR; 0.46.0 SenseNova U1.6, RMBG 3.0, Video Deflicker; 0.47.0 w3 and w5 quant formats; 0.48.0 Ideogram 4.6, BiRefNet-v2; 0.49.0 Seamless Tiling, core Chat nodes. Any move goes through ARCH-065's version-move checks.

### 5.2 Hosted (information only)

Read 2026-12-21 at the [Artificial Analysis text-to-image board](https://artificialanalysis.ai/image/leaderboard/text-to-image), the [Artificial Analysis editing board](https://artificialanalysis.ai/image/leaderboard/editing) and [arena.ai](https://arena.ai/leaderboard/text-to-image) (updated 2026-12-16). [verified]

- OpenAI's GPT Image 2.5 and 2.6 (Sunburst and Flare) lead both boards at every tier; `gpt-image-2` shuts down 2027-02-10 ([OpenAI deprecations](https://developers.openai.com/api/docs/deprecations)).
- Behind them: Google's Nano Banana 3 (`gemini-nano-banana-3`, announced 2026-12-08; hard masks, transparency, $0.0336 per 1K image), Microsoft's MAI-Image-2.7 (first on AA editing, but a preview on Azure Foundry), and Meta's Muse Image 2 ($0.01 per image).
- BFL's FLUX 3.1 Image (generally available 2026-12-03; $0.015–0.03 per 1K image; async with 1-hour result URLs; up to 10 references and 32 bounding boxes) was the best-value Western API ([BFL docs](https://docs.bfl.ml)).
- Announced shutdowns: `gemini-2.5-flash-image` on 2027-03-15; OpenRouter's catalog kept Google's preview image IDs listed six months past their shutdown, so a first-party shutdown date is the one to trust.
- Not usable for the suite: Midjourney (no official API), Reve (public API wound down 2026-08-14), Adobe Firefly API (enterprise only).
- AI-033's choice of one or two direct hosted image APIs is an owner decision (2026-10-21) that plan 6b carries out. The owner decided (2026-12-21, provisional) that plan 6b re-chooses them against the current leaders above and may bring OpenRouter images earlier; the providers aren't picked here.
- For AI-034's capability vocabulary, the frontier models now differ on: mask kind (hard, guided or painted), region boxes, markup edits, transparent output, vector and GIF output, layer split, maximum references, whether a seed is honoured (best probed, not read from a catalog) and watermarking.

---

## 6. Owner decisions 2026-12-21 (provisional)

The owner approved these proposals "for now" on 2026-12-21 (items 13 to 16 in a second round and items 17 to 24 in a third round, the same day). Each edited rule or row carries "(owner decision 2026-12-21, provisional)", and the add-on library design behind N55 and N56 was amended to match.

1. **Family fit (C2, recommendation 1).** An add-on of another architecture is hidden, behind a visible "Show other families (n)" switch; one of another lineage is shown with a warning chip and ranked lower; one of unknown family is shown with an "unknown" badge and never suggested automatically; an add-on already in a stack is kept, with a warning. In IMG-109 (a sub-bullet, from plan 6a with IMG-183's fields), N55, the glossary ("Family fit") and the add-on library design. This replaces N55's "hides add-ons that don't fit" and IMG-109's "warns but doesn't block".
2. **IMG-027's exception for recreate (C5).** The hub plan may read A1111 and Civitai generation text when recreating a hub picture, for its resources, strengths, prompt and settings, into a template or a new run; importing another tool's settings anywhere else stays out.
3. **The hub plan's slot (C1).** Hub import (N56) is its own plan, directly after 6b. IMG-110 is retagged `[M1a]`; in the module map and Appendix A, only the `imports` module's pickle scanning stays Later; the order of work and rows 6b and N56 say so.
4. **Snapshot before every update (recommendation 23).** CORE-166 moves to plan 6a (`[M1a]`): before every ComfyUI or node-pack update made through the suite, a snapshot, restorable in one click. CORE-130's sub-bullet and Appendix A's Later list follow; CORE-166's question before each restore is kept.
5. **Compare wipe (recommendation 35).** APP-158 held both views in one rule, so only the wipe moves: it is the new APP-167 (`[M1a]`, plan 6a), and APP-158's pixel-difference view stays Later.
6. **Hub sample pictures on model cards (C14).** CORE-165 gains a carve-out: with the hub sample-pictures opt-in (N56, under ARCH-122) a card may also show the hub's pictures; the local cover stays the card's own.
7. **The inventory and the misplaced state (C13).** From plan 6a, CORE-164's inventory also reads every folder `extra_model_paths.yaml` lists, capability states come from that whole inventory, and a fifth state, **misplaced** (the new rule CORE-187), marks a file whose header keys show a kind its folder's loader can't use; it shows beside the Model inventory line in Diagnostics, and nothing is moved. Appendix F and G still describe plan 4a's built inventory until then.
8. **N18 in the M1.5 row (C16).** This was a missing reference, not a change: the M1.5 row's backlog names N18 with its verdict exactly as it stands, "consider (owner: yes, after spike)".
9. **"Strength" everywhere (C19).** For an add-on's effect, LoRAs included: IMG-107, N55, N56, the glossary (Character, Template and a new "Strength (add-on)" row, with "weight" under Avoid) and the add-on library design. "Weight" stays the word for prompt weighting such as `(text:1.2)`. The new rules IMG-184 and CORE-184 use "strength".
10. **Storage-only kinds in 6a (C8).** Wildcard lists, SDXL ControlNets, upscalers and detailer models are kinds plan 6a's library stores but doesn't use yet, labelled "used from M1b" (N55 and the design).
11. **AI-033's providers.** Plan 6b re-chooses its one or two direct hosted image APIs against the current leaders (section 5.2) and may bring OpenRouter images earlier. Noted in AI-033 and row 6b; no provider is picked here.
12. **Character references (N57).** Character references rely on each model's built-in reference support; InstantID, PuLID and PhotoMaker are not planned for now. Recorded in N57 and the design as the owner's decision.
13. **Known detector hashes (C27).** A detector file whose SHA-256 is on the suite's curated known-hash list loads without a per-file yes; any other pickle still needs one yes per SHA-256. The owned ComfyUI launch always sets `ULTRALYTICS_SAFE_LOAD=1`, and the suite still never writes Impact Subpack's whitelist (CORE-185; the add-on library design's pickle non-goal amended to match).
14. **FLUX 3 Image Klein replaces FLUX.2 klein 4B (P14).** IMG-113, the M1b profile table, IMG-149, the `image.edit` row, the licence notes and N57's model list. Its licence is the FLUX Kommunity License (free commercial use under $5M annual revenue, research and non-commercial use allowed; gated), and it needs ComfyUI 0.41 or later. FLUX.2 klein 4B stays only as the Apache-2.0 fallback for projects meant for release.
15. **No bare "LoRA stacks" in M1b (P15).** The mention is removed from IMG-149's first-SDXL-plan bullet, the roadmap's M1b image row and the order of work; no M1b stack feature replaces it.
16. **The standing model-refresh rule (P16).** AI-257 (with roadmap N59, since no plan owns it): every hosted and local model entry carries `last_verified`, a source, a status (`current`, `preview`, `deprecated`, `shut_down`), a shutdown date once announced and a replacement; read-only daily and weekly checks only flag; first-party shutdown dates win over catalog dates; defaults are re-checked every 30 days and the rest every 60 (AI-021 amended to match); a default the suite ships or suggests changes only after a side-by-side on your machine with your blind pick and the licence read and dated (beside AI-232, which still lets you set any default yourself); a model only available for payment is never a local profile's default.

17. **IMG-109's fingerprint in 6a (C4, recommendation 2).** IMG-109 is retagged `[M1a]`; plan 6a reads only the header's tensor names and shapes with ComfyUI's detection keys. IMG-149's M1b bullet is struck through with a pointer, the M1b image row drops it, CORE-164's "from M1b" now says plan 6a, and row 6a's backlog names it.
18. **The recreate parser (recommendation 12).** IMG-188, in the hub plan directly after 6b: Civitai's resource lists, A1111 and Forge infotext and embedded ComfyUI JSON, resolved by hub id and then by hash, with every unresolved item listed and nothing guessed. N56 points to it.
19. **The `same_weights` state.** Two files with one weights hash (CORE-183) and different SHA-256s; a sixth inventory state beside CORE-164's, reported and never acted on.
20. **Wildcards as one kind (C9).** Stored as the Libraries `wildcard` resource (IMG-162) and shown inside the add-on library; the glossary's Add-on row says so.
21. **IMG-142's M1b fields (C12).** `references` and the edit compositing mode are "reserved; rejected until M1b".
22. **N55 in row 6a's backlog (C15).**
23. **Templates carry the exact add-on record (recommendation 6).** IMG-184 and N55.
24. **CORE-109 names the pickle ask.** Its list of your own actions that ask now includes CORE-185's one yes per SHA-256 for a pickle-format model.

---

## 7. Needs the owner's decision

Nothing is open. Every finding that touched an owner decision was decided on 2026-12-21 (provisional) and is listed in section 6.

---

## 8. Unverified and open items

- Speed and VRAM on a 16 GB card for FLUX 3 Klein, MOSS, Ming 0.2, H3-Image, Ideogram 4.6 and Fibo 2.0: none published.
- Whether Ming-Image 0.2 loads on ComfyUI 0.42.1.
- The v0.47.0 quant formats: one check lists them as W3A8 and W5A8, another confirmed only "w3 and w5".
- Whether `ULTRALYTICS_SAFE_LOAD=1` leaves Impact Subpack's detectors working (CORE-185's spike).
- Krea 2's commercial terms (sources conflict); Ideogram 4.6 dev's terms (Comfy's docs say non-commercial, a secondary source says free under $1M revenue); SenseNova U1.6, RMBG 3.0 and JoyCaption licences beyond what is stated above.
- Whether FLUX.2 LoRAs work on FLUX 3 Klein: undocumented.
- The App Mode file format (C31).
- Z-Image LoRA transfer between Base and Turbo; Pony V7's architecture and the InsightFace licence (secondary sources only); the ComfyUI-MultiGPU archive month; Nodes 2.0's "experimental" status.
- Hosted: the FLUX 3.1 endpoint path (BFL's pages conflict); whether Nano Banana 3's 4K and 8K are native; OpenAI per-image prices (derived from per-token prices); Seedream 5.5 IDs and US availability; Muse Image 2's resolution and failed-run billing; Kling Image 4.0's list price; Recraft's model-ID spelling.
- Not checked: NanoGPT, Replicate, Runware and Hugging Face Inference Providers image catalogs.

---

## Sources

Primary, read 2026-12-21 unless dated otherwise:
- ComfyUI source: [folder_paths.py](https://github.com/comfyanonymous/ComfyUI/blob/master/folder_paths.py), [nodes.py](https://github.com/comfyanonymous/ComfyUI/blob/master/nodes.py), [supported_models.py](https://raw.githubusercontent.com/comfyanonymous/ComfyUI/master/comfy/supported_models.py), [model_detection.py](https://raw.githubusercontent.com/comfyanonymous/ComfyUI/master/comfy/model_detection.py), [comfy/utils.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/utils.py), [weight_adapter](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/weight_adapter/__init__.py), [lora.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/lora.py), [controlnet.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/controlnet.py), [quant_ops.py](https://raw.githubusercontent.com/comfyanonymous/ComfyUI/master/comfy/quant_ops.py), [cli_args.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy/cli_args.py), [nodes_hooks.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy_extras/nodes_hooks.py), [nodes_lora_stack.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy_extras/nodes_lora_stack.py), [nodes_model_patch.py](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy_extras/nodes_model_patch.py), [releases](https://github.com/Comfy-Org/ComfyUI/releases), [QUANTIZATION.md](https://github.com/comfyanonymous/ComfyUI/blob/master/QUANTIZATION.md).
- docs.comfy.org: [Manager install](https://docs.comfy.org/manager/install), [Registry overview](https://docs.comfy.org/registry/overview.md), [V3 migration](https://docs.comfy.org/custom-nodes/v3_migration), [workflow metadata](https://docs.comfy.org/development/api-development/workflow-metadata), [subgraphs](https://docs.comfy.org/interface/features/subgraph), [App Mode](https://docs.comfy.org/interface/app-mode), [CLIPTextEncode](https://docs.comfy.org/built-in-nodes/ClipTextEncode), [TrainLoraNode](https://docs.comfy.org/built-in-nodes/TrainLoraNode), [Partner Nodes](https://docs.comfy.org/tutorials/partner-nodes/overview), and the model tutorials for [FLUX 3 Klein](https://docs.comfy.org/tutorials/flux/flux-3-klein), [Krea 2](https://docs.comfy.org/tutorials/image/krea/krea-2), [Anima](https://docs.comfy.org/tutorials/image/anima/anima), [Ideogram 4.6](https://docs.comfy.org/tutorials/image/ideogram/ideogram-4-6), [MOSS-Image](https://docs.comfy.org/tutorials/image/moss-image/moss-image.md), [MiniMax H3-Image](https://docs.comfy.org/tutorials/image/minimax/minimax-h3-image), [RMBG 3.0](https://docs.comfy.org/tutorials/utility/rmbg-3-0.md), [SeedVR2](https://docs.comfy.org/tutorials/utility/seedvr2.md), [PiD](https://docs.comfy.org/tutorials/image/nvidia/pid-latent-upscale.md).
- Comfy Registry API ([example](https://api.comfy.org/nodes/comfyui-kjnodes)); [ComfyUI-Manager PR #3299](https://github.com/Comfy-Org/ComfyUI-Manager/pull/3299); [comfy-cli](https://github.com/Comfy-Org/comfy-cli).
- Packs: [Impact Subpack](https://github.com/ltdrdata/ComfyUI-Impact-Subpack), [Impact Pack](https://github.com/ltdrdata/ComfyUI-Impact-Pack), [IPAdapter_plus](https://github.com/cubiq/ComfyUI_IPAdapter_plus), [InstantID](https://github.com/cubiq/ComfyUI_InstantID), [ComfyUI-GGUF](https://github.com/city96/ComfyUI-GGUF), [spandrel](https://github.com/chaiNNer-org/spandrel).
- Security: [NVD CVE-2025-32434](https://nvd.nist.gov/vuln/detail/cve-2025-32434), [JFrog on picklescan](https://jfrog.com/blog/unveiling-3-zero-day-vulnerabilities-in-picklescan/).
- Models and papers: [SDXL-Lightning](https://huggingface.co/ByteDance/SDXL-Lightning), [Hyper-SD](https://huggingface.co/ByteDance/Hyper-SD), [DMD2](https://github.com/tianweiy/DMD2), [Bingsu/adetailer](https://huggingface.co/api/models/Bingsu/adetailer), [SAM 3](https://arxiv.org/abs/2511.16719), [APG](https://arxiv.org/abs/2410.02416), [NAG](https://arxiv.org/abs/2505.21179), [EasyCache PR #9496](https://github.com/Comfy-Org/ComfyUI/pull/9496), [BFL FLUX 3 Image Klein](https://bfl.ai/blog/flux-3-image-klein), [Krea 2](https://github.com/krea-ai/krea-2).
- Hubs: [Civitai enums](https://civitai.com/api/v1/enums), [Civitai model versions](https://developer.civitai.com/site/reference/model-versions).
- Leaderboards: [AA open-weights T2I](https://artificialanalysis.ai/image/leaderboard/text-to-image/open-weights), [AA T2I](https://artificialanalysis.ai/image/leaderboard/text-to-image), [AA editing](https://artificialanalysis.ai/image/leaderboard/editing), [Arena T2I](https://arena.ai/leaderboard/text-to-image), [Arena edit](https://arena.ai/leaderboard/image-edit).
- Hosted providers: [OpenAI deprecations](https://developers.openai.com/api/docs/deprecations), [BFL docs](https://docs.bfl.ml), [Google AI Studio docs](https://aistudio.google.com/docs).
- Front-ends: [Krita AI Diffusion releases](https://github.com/Acly/krita-ai-diffusion/releases), [Krita AI regions](https://docs.interstice.cloud/regions/), [Fooocus #3281](https://github.com/lllyasviel/Fooocus/discussions/3281), [SwarmUI #26](https://github.com/mcmonkeyprojects/SwarmUI/issues/26).

Secondary: [gpuwerk local image models](https://gpuwerk.com/blog/local-image-generation-models/) (updated 2026-12-07); [Pony V7 wiki entry](https://github.com/cemini23/uncensored-image-gen-wiki/blob/main/wiki/entities/models/pony-v7.md); [nomadoor on ID transfer](https://comfyui.nomadoor.net/en/ai-capabilities/id-transfer/); [Z-Image issue #169](https://github.com/Tongyi-MAI/Z-Image/issues/169).
