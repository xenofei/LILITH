//! ComfyUI's own node classes for making a picture (from a text or from a picture) and for
//! enlarging one, as `/object_info` of ComfyUI 0.49.3 describes them, for
//! [`FakeComfy::set_object_info`](super::FakeComfy::set_object_info).

use serde_json::{Value, json};

/// The file names the loaders offer. A real `VAELoader` also offers `pixel_space`; here each list
/// is exactly what the test gives.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModelFiles<'a> {
    /// `UNETLoader`: `models\diffusion_models`.
    pub diffusion_models: &'a [&'a str],
    /// `CLIPLoader`: `models\text_encoders`.
    pub text_encoders: &'a [&'a str],
    /// `VAELoader`: `models\vae`.
    pub vae: &'a [&'a str],
    /// `LoraLoaderModelOnly`: `models\loras`.
    pub loras: &'a [&'a str],
    /// `UpscaleModelLoader`: `models\upscale_models`.
    pub upscale_models: &'a [&'a str],
    /// `LoadImage`: the pictures in `input`.
    pub input: &'a [&'a str],
}

/// The fake's default classes, the fifteen of a text-to-image, an image-to-image and an upscale
/// graph, and the six that Qwen-Image 2.1 needs beside them. Each has its inputs, outputs, names,
/// category and flags; tooltips, search words and the like are left out.
pub fn for_pictures(files: &ModelFiles) -> Value {
    let mut classes = default_object_info();
    let mut add =
        |name: &str, display_name: &str, category: &str, output: &[&str], input: Value| {
            classes[name] = json!({
                "input": input, "output": output, "output_name": output,
                "name": name, "display_name": display_name, "category": category,
                "output_node": false, "api_node": false,
            });
        };
    let count = json!(["INT", {"default": 1, "min": 1, "max": 4096}]);

    add(
        "UNETLoader",
        "Load Diffusion Model",
        "model/loaders",
        &["MODEL"],
        json!({"required": {
            "unet_name": [files.diffusion_models],
            "weight_dtype": [["default", "fp8_e4m3fn", "fp8_e4m3fn_fast", "fp8_e5m2"],
                             {"advanced": true}]}}),
    );
    add(
        "CLIPLoader",
        "Load CLIP",
        "model/loaders",
        &["CLIP"],
        json!({"required": {"clip_name": [files.text_encoders], "type": [TEXT_ENCODER_TYPES]},
               "optional": {"device": [["default", "cpu"], {"advanced": true}]}}),
    );
    add(
        "VAELoader",
        "Load VAE",
        "model/loaders",
        &["VAE"],
        json!({"required": {"vae_name": [files.vae]}}),
    );
    add(
        "LoraLoaderModelOnly",
        "Load LoRA",
        "model/loaders",
        &["MODEL"],
        json!({"required": {
            "model": ["MODEL"],
            "lora_name": [files.loras],
            "strength_model": ["FLOAT",
                               {"default": 1.0, "min": -100.0, "max": 100.0, "step": 0.01}]}}),
    );
    add(
        "CLIPTextEncode",
        "CLIP Text Encode (Prompt)",
        "model/conditioning",
        &["CONDITIONING"],
        json!({"required": {
            "text": ["STRING", {"multiline": true, "dynamicPrompts": true}],
            "clip": ["CLIP"]}}),
    );
    for (name, display_name, category, step) in [
        ("EmptyLatentImage", "Empty Latent Image", "model/latent", 8),
        (
            "EmptySD3LatentImage",
            "EmptySD3LatentImage",
            "model/latent/stable diffusion",
            16,
        ),
    ] {
        let side = json!(["INT", {"default": 1024, "min": 16, "max": MAX_SIDE, "step": step}]);
        add(
            name,
            display_name,
            category,
            &["LATENT"],
            json!({"required": {"width": side, "height": side, "batch_size": count}}),
        );
    }
    add(
        "KSampler",
        "KSampler",
        "model/sampling",
        &["LATENT"],
        json!({"required": {
            "model": ["MODEL"],
            "seed": ["INT", {"default": 0, "min": 0, "max": u64::MAX,
                             "control_after_generate": true}],
            "steps": ["INT", {"default": 20, "min": 1, "max": 10000}],
            "cfg": ["FLOAT",
                    {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1, "round": 0.01}],
            "sampler_name": [SAMPLERS],
            "scheduler": [SCHEDULERS],
            "positive": ["CONDITIONING"],
            "negative": ["CONDITIONING"],
            "latent_image": ["LATENT"],
            "denoise": ["FLOAT", {"default": 1.0, "min": 0.0, "max": 1.0, "step": 0.01}]}}),
    );
    add(
        "VAEDecode",
        "VAE Decode",
        "model/latent",
        &["IMAGE"],
        json!({"required": {"samples": ["LATENT"], "vae": ["VAE"]}}),
    );
    add(
        "VAEEncode",
        "VAE Encode",
        "model/latent",
        &["LATENT"],
        json!({"required": {"pixels": ["IMAGE"], "vae": ["VAE"]}}),
    );
    add(
        "LoadImage",
        "Load Image",
        "image",
        &["IMAGE", "MASK"],
        json!({"required": {"image": [files.input, {"image_upload": true}]}}),
    );
    // The two upscale-model classes and the six of Qwen-Image 2.1 are of ComfyUI's newer kind,
    // which describes a list so.
    add(
        "UpscaleModelLoader",
        "Load Upscale Model",
        "model/loaders",
        &["UPSCALE_MODEL"],
        json!({"required": {
            "model_name": ["COMBO", {"multiselect": false, "options": files.upscale_models}]}}),
    );
    add(
        "ImageUpscaleWithModel",
        "Upscale Image (using Model)",
        "image/upscaling",
        &["IMAGE"],
        json!({"required": {"upscale_model": ["UPSCALE_MODEL", {}], "image": ["IMAGE", {}]}}),
    );
    let side = json!(["INT", {"default": 512, "min": 0, "max": MAX_SIDE, "step": 1}]);
    add(
        "ImageScale",
        "Upscale Image",
        "image/upscaling",
        &["IMAGE"],
        json!({"required": {
            "image": ["IMAGE"],
            "upscale_method": [["nearest-exact", "bilinear", "area", "bicubic", "lanczos"]],
            "width": side, "height": side,
            "crop": [["disabled", "center"]]}}),
    );
    // Its growing list of reference pictures is left out: ComfyUI needs none of them.
    add(
        "TextEncodeQwenImage21",
        "Text Encode Qwen Image 2.1",
        "model/conditioning/qwen image",
        &["CONDITIONING", "CONDITIONING", "LATENT"],
        json!({"required": {
                   "clip": ["CLIP", {}],
                   "prompt": ["STRING", {"multiline": true, "dynamicPrompts": true}],
                   "negative_prompt": ["STRING", {"multiline": true, "dynamicPrompts": true}],
                   "resolution": ["INT", {"default": 1024, "min": 0, "max": 4096, "step": 32}]},
               "optional": {"vae": ["VAE", {}]}}),
    );
    add(
        "ManualSigmas",
        "ManualSigmas",
        "model/sampling/sigmas",
        &["SIGMAS"],
        json!({"required": {"sigmas": ["STRING", {"default": "1, 0.5", "multiline": false}]}}),
    );
    add(
        "KSamplerSelect",
        "KSamplerSelect",
        "model/sampling/samplers",
        &["SAMPLER"],
        json!({"required": {
            "sampler_name": ["COMBO", {"multiselect": false, "options": SAMPLERS}]}}),
    );
    add(
        "CFGGuider",
        "CFG Guider",
        "model/sampling/guiders",
        &["GUIDER"],
        json!({"required": {
            "model": ["MODEL", {}],
            "positive": ["CONDITIONING", {}],
            "negative": ["CONDITIONING", {}],
            "cfg": ["FLOAT",
                    {"default": 8.0, "min": 0.0, "max": 100.0, "step": 0.1, "round": 0.01}]}}),
    );
    add(
        "RandomNoise",
        "RandomNoise",
        "model/sampling/noise",
        &["NOISE"],
        json!({"required": {
            "noise_seed": ["INT", {"default": 0, "min": 0, "max": u64::MAX,
                                   "control_after_generate": true}]}}),
    );
    add(
        "SamplerCustomAdvanced",
        "SamplerCustomAdvanced",
        "model/sampling/custom",
        &["LATENT", "LATENT"],
        json!({"required": {
            "noise": ["NOISE", {}],
            "guider": ["GUIDER", {}],
            "sampler": ["SAMPLER", {}],
            "sigmas": ["SIGMAS", {}],
            "latent_image": ["LATENT", {}]}}),
    );
    for (class, names) in [
        (
            "TextEncodeQwenImage21",
            json!(["positive", "negative", "latent"]),
        ),
        (
            "SamplerCustomAdvanced",
            json!(["output", "denoised_output"]),
        ),
    ] {
        classes[class]["output_name"] = names;
    }
    classes["SaveImage"]["output"] = json!(["IMAGE"]);
    classes["SaveImage"]["output_name"] = json!(["images"]);
    classes
}

pub(super) fn default_object_info() -> Value {
    json!({
        "EmptyImage": {
            "input": {"required": {
                "width": ["INT", {"default": 512}], "height": ["INT", {"default": 512}],
                "batch_size": ["INT", {"default": 1}], "color": ["INT", {"default": 0}]}},
            "output": ["IMAGE"], "output_name": ["IMAGE"], "name": "EmptyImage",
            "display_name": "EmptyImage", "category": "image", "output_node": false,
            "api_node": false,
        },
        "SaveImage": {
            "input": {"required": {
                "images": ["IMAGE"], "filename_prefix": ["STRING", {"default": "ComfyUI"}]}},
            "output": [], "output_name": [], "name": "SaveImage", "display_name": "Save Image",
            "category": "image", "output_node": true, "api_node": false,
        },
    })
}

/// ComfyUI's `MAX_RESOLUTION`.
const MAX_SIDE: u32 = 16384;

/// `CLIPLoader`'s `type`.
#[rustfmt::skip]
const TEXT_ENCODER_TYPES: &[&str] = &[
    "stable_diffusion", "stable_cascade", "sd3", "stable_audio", "mochi", "ltxv", "pixart",
    "cosmos", "lumina2", "wan", "hidream", "chroma", "ace", "omnigen2", "qwen_image",
    "hunyuan_image", "flux2", "ovis", "longcat_image", "cogvideox", "lens", "pixeldit",
    "ideogram4", "boogu", "krea2", "joyimage", "mage", "minimax", "yue2", "flux3", "moss_image",
    "fibo2", "pan2",
];

/// `sampler_name` of `KSampler` and `KSamplerSelect`.
#[rustfmt::skip]
const SAMPLERS: &[&str] = &[
    "euler", "euler_cfg_pp", "euler_ancestral", "euler_ancestral_cfg_pp", "heun", "heunpp2",
    "exp_heun_2_x0", "exp_heun_2_x0_sde", "dpm_2", "dpm_2_ancestral", "lms", "ab3", "dpm_fast",
    "dpm_adaptive", "dpmpp_2s_ancestral", "dpmpp_2s_ancestral_cfg_pp", "dpmpp_sde",
    "dpmpp_sde_gpu", "dpmpp_2m", "dpmpp_2m_cfg_pp", "dpmpp_2m_sde", "dpmpp_2m_sde_gpu",
    "dpmpp_2m_sde_heun", "dpmpp_2m_sde_heun_gpu", "dpmpp_3m_sde", "dpmpp_3m_sde_gpu", "ddpm",
    "lcm", "ipndm", "ipndm_v", "deis", "cfgpp_ud10_ab", "res_multistep", "res_multistep_cfg_pp",
    "res_multistep_ancestral", "res_multistep_ancestral_cfg_pp", "gradient_estimation",
    "gradient_estimation_cfg_pp", "er_sde", "seeds_2", "seeds_3", "sa_solver", "sa_solver_pece",
    "ddim", "uni_pc", "uni_pc_bh2",
];

/// `KSampler`'s `scheduler`.
#[rustfmt::skip]
const SCHEDULERS: &[&str] = &[
    "simple", "sgm_uniform", "karras", "exponential", "ddim_uniform", "beta", "normal",
    "linear_quadratic", "kl_optimal",
];
